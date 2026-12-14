//! Local-only vehicle preview bridge. Only calls a named, optional export of our own player.
//! No remote control, binary patches or game archives. Coordinates come from the mod API.
use crate::{net, world};
use larp_mod_api::{Args, Mod, game, natives as n};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

#[derive(Clone, Copy, Default, Debug)]
#[repr(C)]
struct Frame {
    car: [f32; 4],     // ground position and yaw in radians
    angles: [f32; 4],  // pitch, roll, wheel spin, steering
    camera: [f32; 4],  // eye and yaw
    options: [f32; 4], // camera pitch, exposure, shadow offset, reserved
    flags: u32,
    shot: u32,
}

type SendFrame = extern "C" fn(Frame) -> u32;
pub(crate) struct Session {
    send: SendFrame,
    control: PathBuf,
    next: Instant,
    previous: String,
    car: Option<[f32; 4]>,
    gains: [f32; 2],
    flags: u32,
    shot: u32,
    ready: u32,
    count: u64,
    expected: Option<String>,
    connected: Option<std::sync::Arc<larp_net::streams::Downloads>>,
}
impl Session {
    pub(crate) fn start(m: &Mod) -> Option<Self> {
        if std::env::var("SIXM_VEHICLE_LAB").as_deref() != Ok("1") {
            return None;
        }
        let control = PathBuf::from(std::env::var_os("SIXM_VEHICLE_CONTROL")?);
        let expected=std::env::var("SIXM_VEHICLE_HASH").ok();
        if let Some(hash)=&expected {
            if hash.len()!=64 || !hash.bytes().all(|x|x.is_ascii_hexdigit()) {return None;}
            let cache=m.data_dir().join("stream-cache").join(hash);
            if PathBuf::from(std::env::var_os("SIXM_VEHICLE_FILE")?)!=cache {
                m.log("vehicle stream: renderer should only open the pinned cache item");
                return None;
            }
        }
        // SAFETY: the main executable outlives this mod. This is the local lab's versioned
        // renderer extension with the repr(C) Frame ABI agreed between the two builds.
        let send = unsafe {
            let player = GetModuleHandleW(std::ptr::null());
            if player.is_null() {
                return None;
            }
            let Some(proc) = GetProcAddress(player, c"SixMVehicleFrameV1".as_ptr().cast()) else {
                m.log("vehicle lab: this player does not provide the renderer extension");
                return None;
            };
            std::mem::transmute::<unsafe extern "system" fn() -> isize, SendFrame>(proc)
        };
        m.log("vehicle lab: found player v1, waiting for private world");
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
            connected: None,
        })
    }
    pub(crate) fn tick(&mut self, m: &Mod) {
        let now = Instant::now();
        if !net::joined() || !world::screen_faded_in(m) {
            if !net::joined() { self.connected=None; }
            if self.ready > 0 {
                (self.send)(Frame::default());
                self.ready = 0;
                self.car = None;
                self.previous.clear();
            }
            return;
        }
        if let Some(hash)=&self.expected {
            let Some(current)=net::with_client(|c|c.downloads.clone()).flatten() else {return};
            if !self.connected.as_ref().is_some_and(|d|std::sync::Arc::ptr_eq(d,&current)) {
                let Some((size,received,us))=current.verified(hash) else {return};
                self.connected=Some(current);
                m.log(&format!("vehicle stream: verified {} size={size} received={received} reused={} time_us={us}", &hash[..12], size-received));
            }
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
        // Avoid positioning the car at the camera of a transition shot.
        if (cam.x-p.x).hypot(cam.y-p.y)>28.0 || (cam.z-p.z).abs()>15.0 {
            return;
        }
        if !camera.iter().all(|v| v.is_finite()) || !rot.x.is_finite() {
            return;
        }
        let poll = now >= self.next;
        if poll {
            self.next = now + Duration::from_millis(125);
            let line = std::fs::read_to_string(&self.control).unwrap_or_default();
            if line != self.previous && line.len() < 1024 {
                self.previous = line.clone();
                let mut words = line.split_whitespace();
                let op = words.next().unwrap_or("off");
                let args = words.map(str::parse::<f32>).collect::<Result<Vec<_>, _>>();
                let Ok(a) = args else { return };
                if a.iter().any(|v| !v.is_finite() || v.abs() > 20000.) {
                    return;
                }
                match (op, a.as_slice()) {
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
        let status = (self.send)(Frame {
            car: self.car.unwrap_or_default(),
            camera,
            options: [rot.x, self.gains[0], self.gains[1], 0.],
            flags: self.flags,
            shot: self.shot,
            ..Frame::default()
        });
        if self.count.is_multiple_of(180) {
            m.log(&format!(
                "vehicle lab: frame {} status={status} camera={camera:?} pitch={}",
                self.count, rot.x
            ));
        }
        self.count += 1;
    }
}
