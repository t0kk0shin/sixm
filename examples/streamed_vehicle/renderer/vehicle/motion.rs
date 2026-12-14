//! Match the vehicle sample to the view that was actually rendered. The mod and
//! the graphics queue do not advance in lockstep. Smoothing the latest world
//! coordinate would leave the car trailing whenever the camera accelerates.
use super::{Frame, V, dot, head, sub};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const WINDOW: Duration = Duration::from_millis(180);
const CAP: usize = 32;

#[derive(Clone, Copy)]
struct Sample {
    frame: Frame,
    at: Instant,
    forward: V,
}

fn mod_forward(f: Frame) -> V {
    let (a, b) = f.camera[3].sin_cos();
    let (p, q) = f.options[0].sin_cos();
    [-a * q, b * q, p]
}

pub struct History(VecDeque<Sample>);

pub struct Selection {
    pub latest: Frame,
    pub frame: Frame,
    pub age: f32,
    pub behind: f32,
    pub error: f32,
    pub raw_error: f32,
    pub use_view: bool,
}

fn metric(eye: V, forward: V, s: Sample) -> (V, V) {
    let pos = sub(eye, head(s.frame.camera));
    let angle = sub(forward, s.forward);
    (pos, angle)
}
fn err((p, v): (V, V)) -> f32 {
    dot(p, p) + 16. * dot(v, v)
}
fn arc(a: f32, b: f32, t: f32) -> f32 {
    a + t
        * ((b - a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI)
}
fn mix(a: Frame, b: Frame, t: f32) -> Frame {
    let mut r = if t < 0.5 { a } else { b };
    for i in 0..3 {
        r.car[i] = a.car[i] + (b.car[i] - a.car[i]) * t;
        r.angles[i] = if i == 2 {
            a.angles[i] + (b.angles[i] - a.angles[i]) * t
        } else {
            arc(a.angles[i], b.angles[i], t)
        };
    }
    r.car[3] = arc(a.car[3], b.car[3], t);
    r.angles[3] = a.angles[3] + (b.angles[3] - a.angles[3]) * t;
    r
}
impl History {
    pub const fn new() -> Self {
        Self(VecDeque::new())
    }
    pub fn update(&mut self, frame: Option<Frame>, at: Instant) {
        let Some(frame) = frame else {
            self.0.clear();
            return;
        };
        // Never mix unrelated cars, a warm-up pose or teleport endpoints.
        if self.0.back().is_some_and(|s| {
            let d = sub(head(frame.car), head(s.frame.car));
            dot(d, d) > 36.
                || frame.flags != s.frame.flags
                || frame.digest != s.frame.digest
                || frame.object != s.frame.object
                || frame.epoch != s.frame.epoch
                || at.saturating_duration_since(s.at) > WINDOW
        }) {
            self.0.clear();
        }
        if self.0.len() == CAP {
            self.0.pop_front();
        }
        self.0.push_back(Sample {
            frame,
            at,
            forward: mod_forward(frame),
        });
    }
    pub fn select(&self, at: Instant, view: Option<(V, V)>) -> Option<Selection> {
        let &last = self.0.back()?;
        let age = at.saturating_duration_since(last.at);
        if age > Duration::from_millis(250) {
            return None;
        }
        let mut out = Selection {
            latest: last.frame,
            frame: last.frame,
            age: age.as_secs_f32() * 1000.,
            behind: 0.,
            error: 0.,
            raw_error: 0.,
            use_view: false,
        };
        let Some((eye, forward)) = view.filter(|_| last.frame.flags & 4 == 0) else {
            return Some(out);
        };
        let mut newer = last;
        let mut spread = metric(eye, forward, last);
        let mut best = err(spread);
        out.raw_error = best.sqrt();
        // Walk backwards so ties (e.g. a fixed roadside camera) prefer now.
        for (i, &older) in self.0.iter().rev().enumerate().skip(1) {
            if best < 1e-8 || at.saturating_duration_since(older.at) > WINDOW {
                break;
            }
            let e = metric(eye, forward, older);
            let dp = sub(spread.0, e.0);
            let dv = sub(spread.1, e.1);
            let length = err((dp, dv));
            // Interpolate only along a continuous camera move. A cut may
            // match an endpoint but cannot match a fictitious view between them.
            let t = if (0.000001..9.).contains(&length) {
                ((dot(spread.0, dp) + 16. * dot(spread.1, dv)) / length).clamp(0., 1.)
            } else {
                1.
            };
            let d = err((
                sub(spread.0, dp.map(|v| v * t)),
                sub(spread.1, dv.map(|v| v * t)),
            ));
            if d + 1e-8 < best {
                best = d;
                out.behind = i as f32 - 1. + t;
                out.frame = if t >= 1. {
                    older.frame
                } else {
                    mix(newer.frame, older.frame, t)
                };
            }
            spread = e;
            newer = older;
        }
        out.error = best.sqrt();
        out.use_view = best < 9.;
        if !out.use_view {
            out.frame = last.frame;
            out.behind = 0.;
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(x: f32) -> Frame {
        Frame {
            car: [x, 4., 0., 0.],
            camera: [x, 0., 0., 0.],
            flags: 1,
            ..Frame::default()
        }
    }
    fn eye(x: f32) -> Option<(V, V)> {
        Some(([x, 0., 0.], [0., 1., 0.]))
    }
    #[test]
    fn delayed_camera_uses_matching_chassis() {
        let mut h = History::new();
        let t = Instant::now();
        for i in 0..6 {
            h.update(Some(at(i as f32)), t);
        }
        let s = h.select(t, eye(3.)).unwrap();
        assert_eq!((s.frame.car[0], s.behind), (3., 2.));
        assert!((h.select(t, eye(4.25)).unwrap().frame.car[0] - 4.25).abs() < 1e-5);
        assert_eq!(h.select(t, None).unwrap().frame.car[0], 5.);
    }
    #[test]
    fn shortest_arc_crosses_zero() {
        assert!((arc(0.1, std::f32::consts::TAU - 0.1, 0.5)).abs() < 1e-5);
        assert!((arc(3., -3., 0.5).abs() - std::f32::consts::PI).abs() < 1e-5);
    }
    #[test]
    fn fixed_camera_does_not_lag_and_resets_drop_old_poses() {
        let mut h = History::new();
        let t = Instant::now();
        h.update(Some(at(0.)), t);
        h.update(
            Some(Frame {
                camera: at(0.).camera,
                ..at(1.)
            }),
            t,
        );
        assert_eq!(h.select(t, eye(0.)).unwrap().frame.car[0], 1.);
        h.update(Some(at(16.)), t);
        assert_eq!(h.select(t, eye(0.)).unwrap().frame.car[0], 16.);
        assert!(!h.select(t, eye(0.)).unwrap().use_view);
        assert!(h.select(t + Duration::from_millis(251), None).is_none());
        h.update(None, t);
        assert!(h.select(t, None).is_none());
    }
    #[test]
    fn no_blend_across_camera_cuts() {
        let mut h = History::new();
        let t = Instant::now();
        h.update(Some(at(0.)), t);
        h.update(
            Some(Frame {
                camera: at(8.).camera,
                ..at(1.)
            }),
            t,
        );
        assert_eq!(h.select(t, eye(0.)).unwrap().frame.car[0], 0.);
        assert_eq!(h.select(t, eye(4.)).unwrap().frame.car[0], 1.);
    }
}
