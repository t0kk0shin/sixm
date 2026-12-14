//! Optional stock chassis experiment. The server chooses the exact object. A
//! matched car is hidden only after a successful draw, with physics left alone.
//! No position, seat command or file path is accepted from a remote script.
use crate::{net, objects, world};
use larp_mod_api::{Args, Guid, Mod, game, natives as n};
use larp_net::{Client, streams::Downloads};
use std::{
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

#[derive(Clone)]
struct Binding {
    stream: Weak<Downloads>,
    id: u32,
    owner: u32,
    digest: String,
}
static CURRENT: Mutex<Option<Binding>> = Mutex::new(None);

pub(crate) fn binding(client: &Client, args: &[serde_json::Value]) {
    let [id, owner, key] = args else { return };
    let (Some(id), Some(owner), Some(digest), Some(stream)) = (
        id.as_u64(),
        owner.as_u64(),
        key.as_str(),
        client.downloads.as_ref(),
    ) else {
        return;
    };
    let (Ok(id), Ok(owner)) = (u32::try_from(id), u32::try_from(owner)) else {
        return;
    };
    if id == u32::MAX
        || owner == 0
        || digest.len() != 64
        || !digest.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return;
    }
    let entry = Binding {
        stream: Arc::downgrade(stream),
        id,
        owner,
        digest: digest.to_owned(),
    };
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(entry);
}

#[derive(Default)]
pub(super) struct Chassis {
    pub active: bool,
    seat: bool,
    sent: bool,
    seen: Option<(u32, Guid, Instant)>,
    hidden: Option<(u32, Guid)>,
    last: Option<[f32; 4]>,
    spin: f32,
    steer: f32,
    travelled: f32,
    next_log: Option<Instant>,
    offset: f32,
    seated: bool,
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
        let current = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let binding =
            current.filter(|p| p.stream.ptr_eq(&Arc::downgrade(downloads)) && p.digest == hash);
        if !self.sent {
            let event = if self.observer {
                "sixm-vehicle:sync"
            } else {
                "sixm-vehicle:spawn"
            };
            if net::with_local_vehicle_client(|c| c.emit(event, vec![])).is_some() {
                self.sent = true;
                m.log(&format!("vehicle drive: requested {event}"));
            }
        }
        let b = binding?;
        let (id, owner) = (b.id, b.owner);
        let (car, ours) = net::with_local_vehicle_client(|client| {
            client.with_view(|v| {
                let o = v.objects.get(&id)?;
                let ours = v.id == Some(owner);
                if o.owner != owner || (!ours && !self.observer) || o.street.is_some() {
                    return None;
                }
                let (car, model) = objects::paint_vehicle(v, id)?;
                (model == world::DEFAULT_CAR).then_some((car, ours))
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
            m.log(&format!(
                "vehicle drive: bound server object #{id} owner={owner} local={ours}"
            ));
        }
        let at = game::coords(m, car)?;
        let rotation = world::rotation(m, car)?;
        let yaw = rotation.z.to_radians();
        let pitch = rotation.x.to_radians();
        let roll = rotation.y.to_radians();
        let (sin, cos) = yaw.sin_cos();
        let pose = [at.x, at.y, at.z + self.offset, yaw];
        if !pose.into_iter().chain([pitch, roll]).all(f32::is_finite) {
            return None;
        }
        if let Some(old) = self.last {
            let dx = pose[0] - old[0];
            let dy = pose[1] - old[1];
            let forward = dy * cos - dx * sin;
            if dx.hypot(dy) < 4. {
                self.travelled += forward.abs();
                self.spin = (self.spin + forward / 0.364).rem_euclid(2. * std::f32::consts::PI);
                let delta = pose[3] - old[3];
                if forward.abs() > 0.008 {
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
        if self.next_log.is_none_or(|t| now >= t) {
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
            m.log(&format!("vehicle drive: id={id} driver={seat} at={:.3},{:.3},{:.3} yaw={:.2} pitch={:.2} roll={:.2} height={h:?} speed={:.2} travel={:.2} spin={:.3} steer={:.3}",
                at.x,at.y,at.z,rotation.z,rotation.x,rotation.y,vel.x.hypot(vel.y),self.travelled,self.spin,self.steer));
        }
        Some((pose, [pitch, roll, self.spin, self.steer]))
    }
}
