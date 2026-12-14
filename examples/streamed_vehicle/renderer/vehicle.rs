//! Private SixM vehicle renderer. Opt in for a local session only.
//! Draws original geometry with the world's camera, depth and HDR colour, using D3D12.
//! The source of the pose is the public mod API, never a raw address in the title.
mod gpu;
mod mesh;
mod motion;
mod wheels;

use std::{
    ffi::c_void,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU32, AtomicU64, Ordering::Relaxed},
    },
    time::Instant,
};
use windows::{Win32::Graphics::Direct3D12::ID3D12Resource, core::Interface};

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Frame {
    car: [f32; 4],
    angles: [f32; 4],
    camera: [f32; 4],
    options: [f32; 4],
    flags: u32,
    shot: u32,
    digest: [u8; 32],
    object: u32,
    epoch: u32,
    surface: [f32; 4],
    response: [f32; 4],
    switches: [u32; 2],
}
const _: () = assert!(std::mem::size_of::<Frame>() == 152);
static HISTORY: Mutex<motion::History> = Mutex::new(motion::History::new());
fn trace() -> bool {
    static TRACE: OnceLock<bool> = OnceLock::new();
    *TRACE.get_or_init(|| std::env::var("SIXM_VEHICLE_TRACE").as_deref() == Ok("1"))
}
static LAST_PRESENT: AtomicU64 = AtomicU64::new(0);
static STATUS: AtomicU32 = AtomicU32::new(0);
#[derive(Default)]
struct Model {
    init: OnceLock<()>,
    input: OnceLock<Mutex<Option<mesh::Mesh>>>,
    renderer: OnceLock<Option<gpu::Pass>>,
}
type Key = [u8; 32];
type Models = std::collections::BTreeMap<Key, std::sync::Arc<Model>>;
static MODELS: Mutex<Models> = Mutex::new(Models::new());
static LAST_DRAW: Mutex<Option<(Key, u32, u32)>> = Mutex::new(None);

fn model(digest: Key) -> Option<std::sync::Arc<Model>> {
    let mut all = MODELS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = all.get(&digest) {
        return Some(entry.clone());
    }
    // A small persistent set avoids retiring any resource still in a command list.
    if all.len() >= 3 || digest == [0; 32] {
        return None;
    }
    let entry = std::sync::Arc::new(Model::default());
    all.insert(digest, entry.clone());
    Some(entry)
}

fn prepare(digest: Key) {
    let Some(entry) = model(digest) else { return };
    entry.init.get_or_init(|| {
        let worker=entry.clone();
        let job=std::thread::Builder::new().name("vehicle-prepare".into()).spawn(move||{
            use std::fmt::Write;
            let started=Instant::now();
            let dir=std::env::var_os("SIXM_VEHICLE_CACHE").map(std::path::PathBuf::from)
                .or_else(||std::env::var_os("LOCALAPPDATA").map(|p|std::path::PathBuf::from(p).join("larp/mods-data/sixm/stream-cache")));
            let mut key=String::with_capacity(64);
            for b in digest {let _=write!(key,"{b:02x}");}
            let m=dir.and_then(|d|mesh::Mesh::read(&d.join(&key))
                .map_err(|reason|tracing::warn!(reason,"vehicle lab: invalid asset")).ok());
            let decode_us=started.elapsed().as_micros() as u64;
            let ready=m.is_some() && gpu::warm_up();
            tracing::info!(ready,decode_us,prepare_us=started.elapsed().as_micros() as u64,asset=%&key[..12],"vehicle lab: worker complete");
            let _=worker.input.set(Mutex::new(if ready{m}else{None}));
        });
        if job.is_err(){let _=entry.input.set(Mutex::new(None));}
    });
}

pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("SIXM_VEHICLE_LAB").as_deref() == Ok("1"))
}
pub fn submit(f: Frame) -> u32 {
    if !enabled() {
        return 0;
    }

    static LAST_SHOT: AtomicU32 = AtomicU32::new(0);
    if f.shot != 0 && LAST_SHOT.swap(f.shot, Relaxed) != f.shot {
        crate::capture::key();
    }
    let valid = f.flags & 1 != 0
        && f.car
            .into_iter()
            .chain(f.angles)
            .chain(f.camera)
            .chain(f.options)
            .chain(f.surface)
            .chain(f.response)
            .all(|v| v.is_finite() && v.abs() < 1e5);
    if valid {
        prepare(f.digest);
    }
    HISTORY
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .update(valid.then_some(f), Instant::now());
    if trace() && valid {
        tracing::info!(present=crate::queue::presented()+1,car=?f.car,angles=?f.angles,cam=?f.camera,pitch=f.options[0],"vehicle sample");
    }
    if !valid {
        STATUS.store(0, Relaxed);
        return 0;
    }
    let status = STATUS.load(Relaxed);
    if status == 2
        && *LAST_DRAW.lock().unwrap_or_else(|e| e.into_inner())
            != Some((f.digest, f.object, f.epoch))
    {
        return 1;
    }
    // A paused game or a long frame is not evidence of a missed draw.
    // Only restore the stock mesh if frames actually went by without us.
    if status == 2 && crate::queue::presented().saturating_sub(LAST_PRESENT.load(Relaxed)) > 2 {
        return 1;
    }
    status
}
type V = [f32; 3];
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn head(v: [f32; 4]) -> V {
    [v[0], v[1], v[2]]
}
fn row(v: V, w: f32) -> [f32; 4] {
    [v[0], v[1], v[2], w]
}
// Project the same conservative box as the shader. Near-plane crossings use
// the full viewport. No dispatch is spent on a full frame for a distant car.
fn crop(params: &gpu::Params, size: [u32; 2]) -> [f32; 4] {
    let full = [0., 0., size[0] as f32, size[1] as f32];
    let mut lo = [full[2], full[3]];
    let mut hi = [0.0f32; 2];
    let ex = params[8][3] + 0.82;
    let ey = params[9][0] + 0.86;
    for x in [-ex, ex] {
        for y in [-ey, ey] {
            for z in [-0.41, params[9][1] + 0.22] {
                let p = sub([x, y, z], head(params[0]));
                let w = dot(p, head(params[3]));
                if w < 0.04 {
                    return full;
                }
                for k in 0..2 {
                    let e = params[k + 1];
                    let sign = if k == 0 { 1. } else { -1. };
                    let t = (0.5 + sign * 0.5 * dot(p, head(e)) * e[3] / w) * size[k] as f32;
                    lo[k] = lo[k].min(t);
                    hi[k] = hi[k].max(t);
                }
            }
        }
    }
    for k in 0..2 {
        lo[k] = (lo[k].floor() - 3.).max(0.);
        hi[k] = (hi[k].ceil() + 3.).min(size[k] as f32);
    }
    [
        lo[0],
        lo[1],
        (hi[0] - lo[0]).max(1.),
        (hi[1] - lo[1]).max(1.),
    ]
}
fn local(f: Frame, p: V) -> V {
    let (s, c) = f.car[3].sin_cos();
    let (x, y) = (c * p[0] + s * p[1], c * p[1] - s * p[0]);
    let (s, c) = f.angles[0].sin_cos();
    let (y, z) = (y * c + p[2] * s, p[2] * c - y * s);
    let (s, c) = f.angles[1].sin_cos();
    [x * c - z * s, y, x * s + z * c]
}
fn basis(f: Frame, rr: Option<crate::rr::View>) -> (V, V, V, V) {
    let (a, b) = f.camera[3].sin_cos();
    let (p, q) = f.options[0].sin_cos();
    let right = [b, a, 0.];
    let up = [a * p, -b * p, q];
    let forward = [-a * q, b * q, p];
    let pos = head(f.camera);
    if let Some(v) = rr {
        // RR uses a negated camera translation and a backward Z row. Do
        // not flip individual axes against a different tick on camera cuts.
        return (
            v.position.map(|v| -v),
            head(v.view_to_world[0]),
            head(v.view_to_world[1]),
            head(v.view_to_world[2]).map(|x| -x),
        );
    }
    (pos, right, up, forward)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw(
    list: &crate::host::HostList,
    state: &mut crate::draw::State,
    out: *mut c_void,
    depth: *mut c_void,
    color: *mut c_void,
    render: [u32; 2],
    upscale: [u32; 2],
    proj: Option<[[f32; 4]; 4]>,
    jitter: [f32; 2],
    pre: f32,
) {
    let rr = crate::rr::vehicle_view();
    let view = rr.map(|v| (v.position.map(|x| -x), head(v.view_to_world[2]).map(|x| -x)));
    let Some(selection) = HISTORY
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .select(Instant::now(), view)
    else {
        return;
    };
    let f = selection.frame;
    let rr = rr.filter(|_| selection.use_view);
    let _ = STATUS.compare_exchange(0, 1, Relaxed, Relaxed);
    // SAFETY: DLSS evaluated successfully. All three resources are borrowed from this list.
    let (Some(out), Some(depth), Some(color)) = (unsafe {
        (
            ID3D12Resource::from_raw_borrowed(&out),
            ID3D12Resource::from_raw_borrowed(&depth),
            ID3D12Resource::from_raw_borrowed(&color),
        )
    }) else {
        return;
    };
    let (eye, right, up, forward) = basis(f, rr);
    let d = sub(eye, head(f.car));
    let (sx, sy, da, db) = proj.map_or((1.1, 1.8, 0.0, 0.1), |m| {
        (m[0][0], m[1][1], m[2][2], m[3][2])
    });
    let scale = rr
        .map(|v| v.scale)
        .filter(|s| s.iter().all(|k| (0.12..12.0).contains(k)) && f.flags & 8 == 0)
        .unwrap_or([sx, sy]);
    static DONE: AtomicU64 = AtomicU64::new(0);
    let id = DONE.fetch_add(1, Relaxed);
    if trace() {
        let raw = selection.latest;
        tracing::info!(id,present=crate::queue::presented()+1,eye=?eye,forward=?forward,up=?up,right=?right,
            scale=?scale,latest=?raw.car,car=?f.car,angles=?f.angles,cam=?raw.camera,
            age=selection.age,behind=selection.behind,error=selection.error,raw_error=selection.raw_error,
            view=selection.use_view,"vehicle motion");
    }
    if id == 0 || id % 300 == 59 {
        // SAFETY: the corresponding live texture resources are borrowed above.
        let fmt = |r: &ID3D12Resource| unsafe {
            let f = r.GetDesc();
            (f.Width, f.Height, f.Format.0, f.Flags.0)
        };
        tracing::info!(id,car=?f.car,cam=?f.camera,pitch=f.options[0],rr=?rr.map(|v|(v.position,v.view_to_world,v.scale)),
            delta=?d,forward=?forward,projection=?proj,jitter=?jitter,pre,flags=f.flags,
            textures=?[fmt(depth),fmt(color),fmt(out)],"vehicle lab: frame");
    }
    if dot(d, d) > 150.0 * 150.0
        || dot(d, forward) > 6.0
        || render.contains(&0)
        || upscale.contains(&0)
    {
        return;
    }
    let Some(entry) = model(f.digest) else {
        STATUS.store(4, Relaxed);
        return;
    };
    let Some(input) = entry.input.get() else {
        return;
    };
    let Some(pass) = entry.renderer.get_or_init(|| {
        let mesh = input.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        let built = gpu::Pass::create(list, &mesh);
        if built.is_none() {
            tracing::warn!("vehicle lab: D3D12 initialization failed")
        }
        built
    }) else {
        STATUS.store(4, Relaxed);
        return;
    };
    let mut v: gpu::Params = [[0.; 4]; 14];
    v[0] = row(local(f, d), f.options[1]);
    v[1] = row(local(f, right), scale[0]);
    v[2] = row(local(f, up), scale[1]);
    v[3] = row(local(f, forward), f32::from_bits(pass.index_start));
    v[4] = [
        render[0] as f32,
        render[1] as f32,
        upscale[0] as f32,
        upscale[1] as f32,
    ];
    v[5] = [da, db, jitter[0], jitter[1]];
    let [hour, wet, cloud, speed] = f.surface;
    let hour_angle = (hour - 12.) * std::f32::consts::PI / 12.;
    let sun = [-hour_angle.sin(), 0.48, (hour_angle.cos() * 0.88).max(0.12)];
    v[6] = row(local(f, sun), f32::from_bits(f.flags));
    v[7] = [f.options[2], pre, hour, cloud];
    v[8] = row(local(f, [0., 0., 1.]), pass.extent[0]);
    v[9] = [pass.extent[1], pass.extent[2], f.angles[2], f.angles[3]];
    v[10] = crop(&v, upscale);
    v[11] = [
        f32::from_bits(pass.vertex_stride),
        f32::from_bits(pass.texture_table),
        pass.pivots[0][1],
        pass.pivots[2][1],
    ];
    v[12] = [
        f.response[0],
        f.switches[0] as f32,
        f.switches[1] as f32,
        wet,
    ];
    v[13] = [f.response[1], f.response[2], speed, f.response[3]];
    if trace() && id % 30 == 0 {
        tracing::info!(id,object=f.object,epoch=f.epoch,effects=?v[12],response=?v[13],surface=?f.surface,"vehicle environment");
    }
    if pass.dispatch(
        list,
        state,
        depth,
        color,
        out,
        &v,
        [v[10][2] as u32, v[10][3] as u32],
    ) {
        *LAST_DRAW.lock().unwrap_or_else(|e| e.into_inner()) = Some((f.digest, f.object, f.epoch));
        LAST_PRESENT.store(crate::queue::presented() + 1, Relaxed);
        STATUS.store(2, Relaxed);
    } else {
        STATUS.store(3, Relaxed);
    }
}
