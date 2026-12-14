//! Local-only vehicle preview bridge. Only calls a named, optional export of our own player.
//! No remote control, binary patches or game archives. Coordinates come from the mod API.
use crate::{net, world};
use larp_mod_api::{Args, Mod, game, natives as n};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
mod chassis;
pub(crate) use chassis::observe;

#[derive(Clone, Copy, Default, Debug)]
#[repr(C)]
struct Frame {
    car: [f32; 4],     // ground position and yaw in radians
    angles: [f32; 4],  // pitch, roll, signed wheel travel in metres, steering
    camera: [f32; 4],  // eye and yaw
    options: [f32; 4], // camera pitch, exposure, shadow offset, reserved
    flags: u32,
    shot: u32,
    digest: [u8; 32],
    object: u32,
    epoch: u32,
    surface: [f32; 4],  // game hours, wetness, overcast, speed
    response: [f32; 4], // body health, local impact vector, brake
    switches: [u32; 2], // lights, doors and engine, broken parts
}

type SendFrame = extern "C" fn(Frame) -> u32;
pub(crate) struct Session {
    send: SendFrame,
    control: Option<PathBuf>,
    next: Instant,
    previous: String,
    car: Option<[f32; 4]>,
    gains: [f32; 2],
    flags: u32,
    shot: u32,
    ready: u32,
    count: u64,
    expected: Option<String>,
    selected: Option<Box<str>>,
    digest: [u8; 32],
    connected: Option<std::sync::Arc<larp_net::streams::Downloads>>,
    chassis: chassis::Chassis,
}
impl Session {
    pub(crate) fn start(m: &Mod) -> Option<Self> {
        if std::env::var("SIXM_VEHICLE_LAB").as_deref() != Ok("1") {
            return None;
        }
        let control = std::env::var_os("SIXM_VEHICLE_CONTROL").map(PathBuf::from);
        let expected = std::env::var("SIXM_VEHICLE_HASH").ok();
        let cache = std::env::var_os("SIXM_VEHICLE_CACHE")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("LOCALAPPDATA")
                    .map(|p| PathBuf::from(p).join("larp/mods-data/sixm/stream-cache"))
            })?;
        if cache != m.data_dir().join("stream-cache") {
            m.log("vehicle stream: player and mod cache paths must match");
            return None;
        }
        // The stock path is a reference for A/B tests. It never calls into the
        // optional renderer and never sends the success code that hides the body.
        extern "C" fn stock(_: Frame) -> u32 {
            0
        }
        let send: SendFrame = if std::env::var("SIXM_VEHICLE_NATIVE").as_deref() == Ok("1") {
            m.log("vehicle lab: stock rendering only, custom pass disabled");
            stock
        } else {
            // SAFETY: the main executable outlives this mod. This is the local lab's versioned
            // renderer extension with the repr(C) Frame ABI agreed between the two builds.
            unsafe {
                let player = GetModuleHandleW(std::ptr::null());
                if player.is_null() {
                    return None;
                }
                let Some(proc) = GetProcAddress(player, c"SixMVehicleFrameV2".as_ptr().cast())
                else {
                    m.log("vehicle lab: this player does not provide the renderer extension");
                    return None;
                };
                std::mem::transmute::<unsafe extern "system" fn() -> isize, SendFrame>(proc)
            }
        };
        m.log("vehicle lab: waiting for private world");
        Some(Self {
            send,
            control,
            next: Instant::now(),
            previous: String::new(),
            car: None,
            gains: [1.0, 0.0],
            flags: 0,
            shot: 0,
            ready: 0,
            count: 0,
            expected,
            selected: None,
            digest: [0; 32],
            connected: None,
            chassis: chassis::Chassis::default(),
        })
    }
    pub(crate) fn tick(&mut self, m: &Mod) {
        let now = Instant::now();
        let local = net::with_local_vehicle_client(|c| c.downloads.clone()).flatten();
        if local.is_none() || !world::screen_faded_in(m) {
            if local.is_none() {
                self.connected = None;
                self.selected = None;
                self.chassis.reset(m);
            }
            self.chassis.restore(m);
            if self.ready > 0 {
                (self.send)(Frame::default());
                self.ready = 0;
                self.car = None;
                self.previous.clear();
            }
            return;
        }
        let Some(current) = local else { return };
        if !self
            .connected
            .as_ref()
            .is_some_and(|d| std::sync::Arc::ptr_eq(d, &current))
        {
            self.chassis.reset(m);
            self.selected = None;
            self.previous.clear();
            self.ready = 0;
            self.flags = 0;
            self.car = None;
            (self.send)(Frame::default());
            self.connected = Some(current.clone());
            // The hash comes from this verified connection. Pinning is optional
            // with a single required vehicle. Ambiguous catalogues stay stock.
            let Some(hash) = current.vehicle(self.expected.as_deref()) else {
                m.log("vehicle stream: no unique required vehicle matched this connection");
                return;
            };
            let Some((size, received, us)) = current.verified(&hash) else {
                return;
            };
            for (i, b) in self.digest.iter_mut().enumerate() {
                let Ok(value) = u8::from_str_radix(&hash[i * 2..i * 2 + 2], 16) else {
                    return;
                };
                *b = value;
            }
            m.log(&format!("vehicle stream: verified {} size={size} received={received} reused={} time_us={us}", &hash[..12], size-received));
            self.selected = Some(hash);
        }
        let Some(hash) = self.selected.as_deref() else {
            return;
        };
        if current.verified(hash).is_none() {
            self.chassis.reset(m);
            self.selected = None;
            (self.send)(Frame::default());
            return;
        }
        self.ready = self.ready.saturating_add(1);
        if self.ready < 35 {
            return;
        }
        let Some(ped) = game::player_ped(m) else {
            return;
        };
        let Some(p) = game::coords(m, ped) else {
            return;
        };
        let Some(cam) = m
            .call(n::GET_FINAL_RENDERED_CAM_COORD, &Args::new())
            .map(|r| r.vector())
        else {
            return;
        };
        let Some(rot) = m
            .call(n::GET_FINAL_RENDERED_CAM_ROT, &Args::new().int(2))
            .map(|r| r.vector())
        else {
            return;
        };
        let camera = [cam.x, cam.y, cam.z, rot.z];
        // A wide or cinematic shot is valid for an already bound server car.
        // The distance check protects only camera-relative placement.
        if crate::tp::busy()
            || (!self.chassis.active
                && ((cam.x - p.x).hypot(cam.y - p.y) > 28.0 || (cam.z - p.z).abs() > 15.0))
        {
            self.chassis.restore(m);
            (self.send)(Frame::default());
            return;
        }
        if !camera.iter().all(|v| v.is_finite()) || !rot.x.is_finite() {
            return;
        }
        let poll = now >= self.next;
        if poll {
            self.next = now + Duration::from_millis(125);
            let line = match &self.control {
                Some(path) => std::fs::read_to_string(path).unwrap_or_default(),
                None => "watch 0 0 -0.391 0 19 0 1 0".to_owned(),
            };
            if line != self.previous && line.len() < 1024 {
                self.previous = line.clone();
                let mut words = line.split_whitespace();
                let op = words.next().unwrap_or("off");
                let args = words.map(str::parse::<f32>).collect::<Result<Vec<_>, _>>();
                let Ok(a) = args else { return };
                if a.iter().any(|v| !v.is_finite() || v.abs() > 20000.) {
                    return;
                }
                if op == "bonnet" && self.chassis.active {
                    if std::env::var("SIXM_VEHICLE_NATIVE").as_deref() == Ok("1")
                        && std::env::var("SIXM_HOOD_CAMERA").as_deref() == Ok("1")
                    {
                        self.chassis.bonnet = match a.as_slice() {
                            [1.] => Some(true),
                            [0.] => Some(false),
                            _ => None,
                        };
                    }
                    return;
                }
                if op == "vantage" && self.chassis.active {
                    if std::env::var("SIXM_VEHICLE_NATIVE").as_deref() == Ok("1")
                        && std::env::var("SIXM_HOOD_CAMERA").as_deref() == Ok("1")
                        && game::in_any_vehicle(m, ped) == Some(false)
                        && let Some([x, y, _, yaw]) = self.car
                        && let [right, forward] = a.as_slice()
                        && right.abs() <= 5.0
                        && (2.85..=6.5).contains(forward)
                        && (x - p.x).hypot(y - p.y) < 12.0
                    {
                        let (sn, cs) = yaw.sin_cos();
                        let (tx, ty) =
                            (x + right * cs - forward * sn, y + right * sn + forward * cs);
                        let aim = (yaw + std::f32::consts::PI - right.atan2(forward - 1.5))
                            .to_degrees()
                            .rem_euclid(360.);
                        m.log(&format!("vehicle inspection: ground position {tx:.2}, {ty:.2} suggested heading {aim:.2}"));
                        crate::tp::ask_ground(tx, ty);
                    }
                    return;
                }
                if !matches!(op, "drive" | "park" | "watch" | "roads" | "probe" | "face") {
                    self.chassis.reset(m);
                }
                match (op, a.as_slice()) {
                    ("drive" | "park" | "watch", [_, _, offset, _, ..])
                        if self.connected.is_some() =>
                    {
                        self.chassis.start(op == "drive", *offset, op == "watch");
                        // Keep local controls while waiting for the exact bound object.
                        self.car = Some([p.x, p.y, p.z - 8., 0.]);
                    }
                    ("roads", _) => {
                        m.log(&format!(
                            "vehicle roads: standing {:.2},{:.2},{:.2} heading={:?}",
                            p.x,
                            p.y,
                            p.z,
                            world::heading(m, ped)
                        ));
                        let mut nearby = Vec::new();
                        for x in -3..=3 {
                            for y in -3..=3 {
                                let at = larp_mod_api::Vector3::new(
                                    p.x + x as f32 * 47.,
                                    p.y + y as f32 * 47.,
                                    p.z,
                                );
                                if let Some(car) = world::closest_vehicle(m, at, 42., 0)
                                    && !nearby.contains(&car)
                                    && let Some(q) = game::coords(m, car)
                                {
                                    nearby.push(car);
                                    let v = world::velocity(m, car);
                                    m.log(&format!("vehicle roads: sample {:.3},{:.3},{:.3} heading={:?} speed={:.1}",q.x,q.y,q.z,world::heading(m,car),v.x.hypot(v.y)));
                                }
                            }
                        }
                        return;
                    }
                    ("probe", _) => {
                        // Only inspect the public model catalogue. An unregistered key must never be spawned.
                        let custom = 0x7369786d_67743372u64;
                        m.log(&format!(
                            "vehicle probe: catalogue stock={:?} lab-key={:?}",
                            world::model_validity(m, world::DEFAULT_CAR),
                            world::model_validity(m, custom)
                        ));
                        return;
                    }
                    ("travel", [x, y, ..]) if game::in_any_vehicle(m, ped) == Some(false) => {
                        self.flags = 0;
                        self.car = None;
                        crate::tp::ask_ground(*x, *y);
                    }
                    ("face", [heading, ..]) if game::in_any_vehicle(m, ped) == Some(false) => {
                        let _ = world::set_heading(m, ped, *heading);
                        return;
                    }
                    ("off", _) => {
                        self.flags = 0;
                        self.car = None;
                    }
                    ("place", [range, right, height, yaw, ..]) => {
                        let h = m
                            .call(
                                n::GET_ENTITY_HEIGHT_ABOVE_GROUND,
                                &Args::new().guid(ped).bool(false),
                            )
                            .map(|r| r.float())
                            .filter(|v| v.is_finite() && (0.3..1.9).contains(v))
                            .unwrap_or(0.96);
                        let (sin, cos) = rot.z.sin_cos();
                        self.car = Some([
                            cam.x - sin * range + cos * right,
                            cam.y + cos * range + sin * right,
                            p.z - h + height,
                            rot.z + yaw.to_radians(),
                        ]);
                        m.log(&format!(
                            "vehicle lab: player=({:.3},{:.3},{:.3}) height={h:.3} heading={:?}",
                            p.x,
                            p.y,
                            p.z,
                            world::heading(m, ped)
                        ));
                    }
                    ("world", [x, y, z, yaw, ..]) => {
                        self.car = Some([*x, *y, *z, yaw.to_radians()])
                    }
                    ("adjust", [forward, right, height, yaw, ..]) => {
                        if let Some(c) = self.car.as_mut() {
                            let (sin, cos) = rot.z.sin_cos();
                            c[0] += -sin * forward + cos * right;
                            c[1] += cos * forward + sin * right;
                            c[2] += height;
                            c[3] += yaw.to_radians();
                        }
                    }
                    _ => {
                        m.log("vehicle lab: ignored invalid control");
                        return;
                    }
                }
                if self.car.is_some() {
                    self.gains = [
                        a.get(4).copied().unwrap_or(1.).clamp(0.001, 200.),
                        a.get(5).copied().unwrap_or(0.).clamp(-1., 1.),
                    ];
                    self.flags = 1 | a.get(6).copied().unwrap_or(0.) as u32;
                }
                self.shot = a.get(7).copied().unwrap_or(0.) as u32;
                m.log(&format!(
                    "vehicle lab: {} pose={:?} camera={camera:?} pitch={} flags={} shot={}",
                    op, self.car, rot.x, self.flags, self.shot
                ));
            }
        }
        let mut angles = [0.; 4];
        let mut matched = false;
        if self.chassis.active {
            if let Some((pose, a)) = self.chassis.frame(m, ped, &current, hash, now) {
                self.car = Some(pose);
                angles = a;
                matched = true;
            } else {
                self.chassis.restore(m);
                self.car = Some([p.x, p.y, p.z - 8., 0.]);
            }
        }
        let effects = self.chassis.effects;
        let status = (self.send)(Frame {
            digest: self.digest,
            object: if matched { effects.object } else { 0 },
            epoch: effects.epoch,
            surface: effects.surface,
            response: effects.response,
            switches: effects.switches,
            car: self.car.unwrap_or_default(),
            camera,
            options: [rot.x, self.gains[0], self.gains[1], 0.],
            flags: if self.chassis.active && !matched {
                0
            } else {
                self.flags
            },
            shot: self.shot,
            angles,
        });
        if self.chassis.active {
            self.chassis.render_result(m, matched && status == 2)
        }
        if self.count.is_multiple_of(180) {
            m.log(&format!(
                "vehicle lab: frame {} status={status} camera={camera:?} pitch={}",
                self.count, rot.x
            ));
        }
        self.count += 1;
    }
}
