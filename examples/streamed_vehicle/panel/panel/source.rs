//! A face view of the original Tern coupe. Keep the actual triples and
//! their source vertex identity through fitting. No sampled displacement.
use super::codec::{self, V};
use std::collections::BTreeMap;
pub type Tri = [usize; 3];

pub fn area(a: V, b: V, c: V) -> f64 {
    let [[x, y, _], [u, v, _], [r, s, _]] = [a, b, c].map(|p| p.map(f64::from));
    (u - x) * (s - y) - (v - y) * (r - x)
}
pub fn weights(p: V, [a, b, c]: [V; 3]) -> Option<[f32; 3]> {
    let det = area(a, b, c);
    if det < 1e-10 {
        return None;
    }
    let w = [
        area(b, c, p) / det,
        area(c, a, p) / det,
        area(a, b, p) / det,
    ];
    w.iter().all(|q| *q >= -2e-5).then(|| w.map(|x| x as f32))
}
pub fn mix(v: [V; 3], w: [f32; 3]) -> V {
    std::array::from_fn(|j| v[0][j] * w[0] + v[1][j] * w[1] + v[2][j] * w[2])
}
#[derive(Default)]
pub struct Originals {
    pub faces: Vec<[V; 3]>,
    pub slots: Vec<[V; 3]>,
}
impl Originals {
    pub fn add(&mut self, points: [V; 3], mat: u32) -> Option<()> {
        if !points.iter().all(|&[x, y, z]| {
            x.abs() < 0.89 && (0.84..=2.045).contains(&y) && (0.50..0.89).contains(&z)
        }) {
            return Some(());
        }
        let [a, b, c] = points;
        if !codec::face(a, b, c).is_some_and(|n| n[2] > 0.75) {
            return Some(());
        }
        if mat == 0x002248fa {
            if self.faces.len() >= 1500 {
                return None;
            }
            self.faces.push(points);
        } else if mat == 0x011f1812
            && points
                .iter()
                .all(|p| (1.11..1.39).contains(&p[1]) && (0.396..0.58).contains(&p[0].abs()))
        {
            if self.slots.len() >= 200 {
                return None;
            }
            self.slots.push(points);
        }
        Some(())
    }
    /// Scale the two longitudinal axes as a unit across both halves. The
    /// leading and trailing edges of the insert leave room for a blend strip.
    pub fn place(&self, lift: f32) -> Option<Skin> {
        if self.faces.len() < 130 || !(0.010..=0.125).contains(&lift) {
            return None;
        }
        let mut out = Skin::default();
        let mut unique = BTreeMap::new();
        for face in &self.faces {
            let half = if face.iter().any(|p| p[0] < 0.) {
                -1.
            } else {
                1.
            };
            let tri = face.map(|v| {
                let [x, y, z] = v;
                let v = [
                    x * 0.713 + 0.026 * half,
                    0.904 + (y - 0.85) * 0.939,
                    z - 0.238 + lift,
                ];
                let k = v.map(|p| (p * 100000.).round() as i32);
                *unique.entry(k).or_insert_with(|| {
                    out.points.push(v);
                    out.points.len() - 1
                })
            });
            let [a, b, c] = tri.map(|j| out.points[j]);
            if area(a, b, c) > 1e-8 {
                out.faces.push(tri)
            }
        }
        Some(out)
    }
}
#[derive(Default)]
pub struct Skin {
    pub points: Vec<V>,
    pub faces: Vec<Tri>,
}
impl Skin {
    /// Interpolate strictly inside a triangle from the server file.
    pub fn at(&self, p: V) -> Option<V> {
        self.faces.iter().find_map(|tri| {
            let side = tri.map(|j| self.points[j]);
            let [a, b, c] = side;
            if p[0] < a[0].min(b[0]).min(c[0]) - 0.00001
                || p[0] > a[0].max(b[0]).max(c[0]) + 0.00001
                || p[1] < a[1].min(b[1]).min(c[1]) - 0.00001
                || p[1] > a[1].max(b[1]).max(c[1]) + 0.00001
            {
                return None;
            }
            Some(mix(side, weights(p, side)?))
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn abc_stays_on_the_authored_surface() {
        let s = Skin {
            points: vec![[0., 0., 0.2], [1., 0., 1.2], [0., 1., 2.2]],
            faces: vec![[0, 1, 2]],
        };
        assert!((s.at([0.5, 0.125, 39.]).unwrap()[2] - 0.95).abs() < 1e-6);
        assert!(s.at([0.9, 0.8, 0.]).is_none());
    }
}
