//! Optional stock chassis experiment. The server chooses the exact object. A
//! matched car is hidden only after a successful draw, with physics left alone.
//! No position, seat command or file path is accepted from a remote script.
use crate::{net, objects, world};
use larp_mod_api::{Args, Guid, Mod, game, natives as n};
use larp_net::{PlayerState, streams::Downloads};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

static TARGET: AtomicU32 = AtomicU32::new(u32::MAX);
static OWN: Mutex<Option<(u32, Guid, PlayerState)>> = Mutex::new(None);

/// Reuse the exact sample SixM just sent to the server. Only the selected
/// local vehicle pays for the copy. Remote vehicles use the received state.
pub(crate) fn observe(id: u32, guid: Guid, s: PlayerState) {
    if TARGET.load(Relaxed) == id {
        *OWN.lock().unwrap_or_else(|e| e.into_inner()) = Some((id, guid, s));
    }
}

fn climate(w: larp_net::World) -> [f32; 3] {
    let weather = |hash| match world::weather_index(hash) {
        Some(2) => [0., 0.36],     // clouds
        Some(3 | 4) => [0., 0.84], // overcast or fog
        Some(5) => [0.5, 0.82],
        Some(6..=8) => [1., 1.],
        _ => [0., 0.],
    };
    let [wet, cover] = if let Some(s) = w.weather_segment {
        let a = weather(s.from);
        let b = weather(s.to);
        std::array::from_fn(|i| a[i] + s.fraction() * (b[i] - a[i]))
    } else {
        weather(w.weather)
    };
    [w.day_seconds() as f32 / 3600., wet, cover]
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Effects {
    pub surface: [f32; 4],
    pub response: [f32; 4],
    pub switches: [u32; 2],
    pub object: u32,
    pub epoch: u32,
}
impl Default for Effects {
    fn default() -> Self {
        Self {
            surface: [14.58, 0., 0., 0.],
            response: [1., 0., 1., 0.],
            switches: [0; 2],
            object: 0,
            epoch: 0,
        }
    }
}
impl Effects {
    fn sample(&mut self, s: PlayerState, last: Option<PlayerState>, yaw: f32) {
        let (sin, cos) = yaw.sin_cos();
        self.surface[3] = s.speed.clamp(0., 180.);
        let lights = u32::from(s.lights.unwrap_or_default().sanitized().flags);
        let brake = s.driver_inputs.map_or(0., |d| d.brake_byte() as f32 / 255.);
        self.switches[0] = lights
            | (u32::from(s.doors) << 8)
            | (u32::from(s.flags & larp_net::flags::ENGINE != 0) << 16);
        self.response[3] = brake;
        if let Some((health, broken)) = crate::damage::vehicle_condition(&s) {
            if health < self.response[0] - 0.0001
                && let Some(old) = last
            {
                let dx = old.velocity[0] - s.velocity[0];
                let dy = old.velocity[1] - s.velocity[1];
                let impact = dx.hypot(dy);
                if impact.is_finite() && impact > 0.02 {
                    self.response[1] = (dx * cos + dy * sin) / impact;
                    self.response[2] = (dy * cos - dx * sin) / impact;
                }
            }
            self.response[0] = health;
            self.switches[1] = broken;
        }
    }
}

#[derive(Default)]
pub(super) struct Chassis {
    pub active: bool,
    seat: bool,
    sent: Option<Instant>,
    saved: Option<PlayerState>,
    pub effects: Effects,
    seen: Option<(u32, Guid, Instant)>,
    hidden: Option<(u32, Guid)>,
    last: Option<[f32; 4]>,
    distance: f32,
    steer: f32,
    travelled: f32,
    next_log: Option<Instant>,
    offset: f32,
    seated: bool,
    pub bonnet: Option<bool>,
    last_request: Option<Instant>,
    observer: bool,
}
fn visibility(m: &Mod, car: Guid, show: bool) -> bool {
    m.call(
        n::SET_ENTITY_VISIBLE,
        &Args::new().guid(car).bool(show).bool(false),
    )
    .is_some()
}
impl Chassis {
    pub fn start(&mut self, seat: bool, offset: f32, observer: bool) {
        self.active = true;
        self.offset = offset.clamp(-2., 1.);
        self.seat = seat;
        self.observer = observer;
    }
    pub fn restore(&mut self, m: &Mod) {
        if let Some((id, g)) = self.hidden.take() {
            if world::exists(m, g)
                && world::model_of(m, g) == Some(world::DEFAULT_CAR)
                && objects::seat_vehicle(id).is_none_or(|v| v == g)
            {
                if !visibility(m, g, true) {
                    self.hidden = Some((id, g));
                    return;
                }
                m.log(&format!("vehicle drive: restored stock body #{id}"));
            }
        }
    }
    pub fn reset(&mut self, m: &Mod) {
        self.restore(m);
        TARGET.store(u32::MAX, Relaxed);
        *OWN.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let hidden = self.hidden;
        *self = Self {
            hidden,
            ..Self::default()
        };
    }
    pub fn render_result(&mut self, m: &Mod, ok: bool) {
        let Some((id, g, _)) = self.seen else {
            self.restore(m);
            return;
        };
        if !ok || self.hidden != Some((id, g)) {
            self.restore(m)
        }
        if ok && self.hidden.is_none() && visibility(m, g, false) {
            self.hidden = Some((id, g));
            m.log(&format!(
                "vehicle drive: custom renderer on #{id}, stock collision retained"
            ));
        }
    }
    pub fn frame(
        &mut self,
        m: &Mod,
        ped: Guid,
        downloads: &Arc<Downloads>,
        hash: &str,
        now: Instant,
    ) -> Option<([f32; 4], [f32; 4])> {
        let bonnet = self.bonnet.take();
        let old_id = self.seen.map(|x| x.0);
        if !self.observer
            && old_id.is_none()
            && self
                .sent
                .is_none_or(|t| now.duration_since(t) > Duration::from_secs(3))
            && net::with_local_vehicle_client(|c| c.emit("sixm-vehicle:spawn", vec![])).is_some()
        {
            self.sent = Some(now);
            m.log("vehicle drive: requested sixm-vehicle:spawn");
        }
        let (id, owner, epoch, car, ours, state, weather) =
            net::with_local_vehicle_client(|client| {
                if !client
                    .downloads
                    .as_ref()
                    .is_some_and(|d| Arc::ptr_eq(d, downloads))
                {
                    return None;
                }
                client.with_view(|v| {
                    let usable = |o: &larp_net::NetObject| {
                        o.vehicle_asset.as_deref() == Some(hash)
                            && o.model == world::DEFAULT_CAR
                            && o.street.is_none()
                            && o.tag == 0
                            && o.kind == larp_net::ObjectKind::Vehicle
                    };
                    let o = old_id
                        .and_then(|id| v.objects.get(&id))
                        .filter(|o| usable(o))
                        .or_else(|| {
                            v.objects
                                .values()
                                .find(|o| usable(o) && (self.observer || v.id == Some(o.owner)))
                        })?;
                    let (car, model) = objects::paint_vehicle(v, o.id)?;
                    if model != o.model {
                        return None;
                    }
                    let ours = v.id == Some(o.owner);
                    let state = if ours {
                        OWN.lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .as_ref()
                            .filter(|(id, g, _)| *id == o.id && *g == car)
                            .map(|(_, _, s)| *s)
                    } else {
                        v.object_states.get(&o.id).map(|(s, _)| *s)
                    };
                    let weather = v
                        .world
                        .map(|(w, at)| climate(w.advanced(now.saturating_duration_since(at))));
                    Some((o.id, o.owner, o.owner_epoch, car, ours, state, weather))
                })
            })??;
        if !world::exists(m, car) || world::model_of(m, car) != Some(world::DEFAULT_CAR) {
            return None;
        }
        if self.seen.is_none_or(|(i, g, _)| (i, g) != (id, car)) {
            self.restore(m);
            self.seen = Some((id, car, now));
            self.last = None;
            self.seated = false;
            self.last_request = None;
            self.travelled = 0.;
            self.distance = 0.;
            self.steer = 0.;
            self.saved = None;
            self.effects = Effects {
                object: id,
                epoch,
                ..Effects::default()
            };
            m.log(&format!(
                "vehicle drive: bound server object #{id} owner={owner} local={ours}"
            ));
        }
        if self.effects.epoch != epoch {
            self.effects.epoch = epoch;
            self.saved = None;
            *OWN.lock().unwrap_or_else(|e| e.into_inner()) = None;
            m.log(&format!(
                "vehicle drive: owner change id={id} epoch={epoch} local={ours}"
            ));
        }
        TARGET.store(if ours { id } else { u32::MAX }, Relaxed);
        let at = game::coords(m, car)?;
        let rotation = world::rotation(m, car)?;
        let yaw = rotation.z.to_radians();
        let pitch = rotation.x.to_radians();
        let roll = rotation.y.to_radians();
        let (sin, cos) = yaw.sin_cos();
        // A chassis offset follows the local up axis on cambers and ramps.
        let (sp, cp) = pitch.sin_cos();
        let (sr, cr) = roll.sin_cos();
        let pose = [
            at.x + self.offset * (cos * sr + sin * sp * cr),
            at.y + self.offset * (sin * sr - cos * sp * cr),
            at.z + self.offset * cp * cr,
            yaw,
        ];
        if let Some(climate) = weather {
            self.effects.surface[..3].copy_from_slice(&climate);
        }
        if let Some(sample) = state
            && self.saved.is_none_or(|s| s.seq != sample.seq)
        {
            let was = self.effects;
            self.effects.sample(sample, self.saved, yaw);
            if was.switches != self.effects.switches
                || (was.response[0] - self.effects.response[0]).abs() > 0.0001
            {
                m.log(&format!("vehicle effects: id={id} lights={} parts={} health={:.4} impact={:.2},{:.2} brake={:.2}",
                    self.effects.switches[0]&255,self.effects.switches[1],self.effects.response[0],
                    self.effects.response[1],self.effects.response[2],self.effects.response[3]));
            }
            self.saved = Some(sample);
        }
        let steering = state
            .and_then(|s| s.driver_inputs)
            .map(|d| d.steer.clamp(-1., 1.) * 0.54)
            .filter(|v| v.is_finite());
        if let Some(target) = steering {
            self.steer += 0.56 * (target - self.steer);
        }
        if !pose.into_iter().chain([pitch, roll]).all(f32::is_finite) {
            return None;
        }
        if let Some(old) = self.last {
            let dx = pose[0] - old[0];
            let dy = pose[1] - old[1];
            let forward = dy * cos - dx * sin;
            if dx.hypot(dy) < 4. {
                self.travelled += forward.abs();
                self.distance += forward;
                if self.distance.abs() > 50000. {
                    self.distance = 0.;
                }
                let delta = pose[3] - old[3];
                if steering.is_none() && forward.abs() > 0.008 {
                    let target = (2.457 * delta.sin().atan2(delta.cos()) / forward)
                        .atan()
                        .clamp(-0.52, 0.52);
                    self.steer += 0.22 * (target - self.steer);
                }
            }
        }
        self.last = Some(pose);
        let took = now.saturating_duration_since(self.seen?.2);
        if self.seat
            && ours
            && !self.seated
            && took > Duration::from_millis(950)
            && took < Duration::from_secs(10)
        {
            if world::vehicle_of(m, ped) == Some(car) && world::ped_in_seat(m, car, -1) == Some(ped)
            {
                self.seated = true;
                world::set_engine(m, car, true);
                m.log(&format!("vehicle drive: confirmed driver on #{id}"));
            } else if self
                .last_request
                .is_none_or(|t| now.saturating_duration_since(t) > Duration::from_secs(2))
                && game::in_any_vehicle(m, ped) == Some(false)
                && world::seat_occupant(m, car, -1) == Some(None)
                && game::coords(m, ped).is_some_and(|p| p.distance(at) < 10.)
                && world::velocity(m, car).z.abs() < 1.0
            {
                self.last_request = Some(now);
                let ok = world::put_in(m, ped, car, -1);
                m.log(&format!("vehicle drive: requested seat #{id}, sent={ok}"));
            }
        }
        if let Some(open) = bonnet
            && ours
            && !self.observer
            && old_id == Some(id)
            && ((self.seated
                && world::vehicle_of(m, ped) == Some(car)
                && world::ped_in_seat(m, car, -1) == Some(ped))
                || (!self.seat
                    && game::in_any_vehicle(m, ped) == Some(false)
                    && game::coords(m, ped).is_some_and(|p| p.distance(at) < 10.)
                    && world::seat_occupant(m, car, -1) == Some(None)))
            && world::velocity(m, car).distance(larp_mod_api::Vector3::new(0., 0., 0.)) < 0.08
        {
            world::set_door(m, car, 4, open);
            m.log(&format!(
                "vehicle inspection: bonnet request open={open} id={id}"
            ));
        }
        if self.next_log.is_none_or(|t| now >= t) {
            if std::env::var("SIXM_HOOD_CAMERA").as_deref() == Ok("1") {
                let angle = larp_mod_api::script::vehicle::get_vehicle_door_angle_ratio(m, car, 4);
                m.log(&format!("vehicle inspection: bonnet angle={angle:?}"));
            }
            self.next_log = Some(now + Duration::from_millis(500));
            let h = m
                .call(
                    n::GET_ENTITY_HEIGHT_ABOVE_GROUND,
                    &Args::new().guid(car).bool(false),
                )
                .map(|v| v.float());
            let vel = world::velocity(m, car);
            let seat = world::vehicle_of(m, ped) == Some(car)
                && world::ped_in_seat(m, car, -1) == Some(ped);
            m.log(&format!("vehicle drive: id={id} driver={seat} at={:.3},{:.3},{:.3} yaw={:.2} pitch={:.2} roll={:.2} height={h:?} speed={:.2} travel={:.2} distance={:.3} steer={:.3}",
                at.x,at.y,at.z,rotation.z,rotation.x,rotation.y,vel.x.hypot(vel.y),self.travelled,self.distance,self.steer));
        }
        Some((pose, [pitch, roll, self.distance, self.steer]))
    }
}
