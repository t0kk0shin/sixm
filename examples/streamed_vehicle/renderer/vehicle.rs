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
}
static HISTORY: Mutex<motion::History> = Mutex::new(motion::History::new());
fn trace() -> bool {
    static TRACE: OnceLock<bool> = OnceLock::new();
    *TRACE.get_or_init(|| std::env::var("SIXM_VEHICLE_TRACE").as_deref() == Ok("1"))
}
static LAST_PRESENT: AtomicU64 = AtomicU64::new(0);
static STATUS: AtomicU32 = AtomicU32::new(0);
static RENDERER: OnceLock<Option<gpu::Pass>> = OnceLock::new();
static INPUT: OnceLock<Mutex<Option<mesh::Mesh>>> = OnceLock::new();

fn prepare() {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        let job = std::thread::Builder::new()
            .name("vehicle-prepare".into())
            .spawn(|| {
                let started = Instant::now();
                let path = std::path::PathBuf::from(
                    std::env::var_os("SIXM_VEHICLE_FILE").unwrap_or_default(),
                );
                let m = mesh::Mesh::read(&path)
                    .map_err(|reason| tracing::warn!(reason, "vehicle lab: invalid file"))
                    .ok();
                let decode_us = started.elapsed().as_micros() as u64;
                let ready = m.is_some() && gpu::warm_up();
                tracing::info!(
                    ready,
                    decode_us,
                    prepare_us = started.elapsed().as_micros() as u64,
                    "vehicle lab: worker complete"
                );
                let _ = INPUT.set(Mutex::new(if ready { m } else { None }));
            });
        if job.is_err() {
            let _ = INPUT.set(Mutex::new(None));
        }
    });
}

pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("SIXM_VEHICLE_LAB").as_deref() == Ok("1")
            && std::env::var_os("SIXM_VEHICLE_FILE").is_some()
    })
}
pub fn submit(f: Frame) -> u32 {
    if !enabled() {
        return 0;
    }
    if f.flags & 1 != 0 {
        prepare();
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
            .all(|v| v.is_finite() && v.abs() < 1e5);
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
    for x in [-1.92, 1.92] {
        for y in [-3.02, 3.02] {
            for z in [-0.41, 1.86] {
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
    let Some(input) = INPUT.get() else { return };
    let Some(pass) = RENDERER.get_or_init(|| {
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
    let mut v: gpu::Params = [[0.; 4]; 12];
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
    v[6] = row(local(f, [-0.54, 0.59, 0.6]), f32::from_bits(f.flags));
    v[7] = [f.options[2], pre, 0., 0.];
    v[8] = row(local(f, [0., 0., 1.]), 0.);
    v[9] = f.angles;
    v[10] = crop(&v, upscale);
    v[11] = [
        f32::from_bits(pass.vertex_stride),
        f32::from_bits(pass.texture_table),
        pass.pivots[0][1],
        pass.pivots[2][1],
    ];
    if pass.dispatch(
        list,
        state,
        depth,
        color,
        out,
        &v,
        [v[10][2] as u32, v[10][3] as u32],
    ) {
        LAST_PRESENT.store(crate::queue::presented() + 1, Relaxed);
        STATUS.store(2, Relaxed);
    } else {
        STATUS.store(3, Relaxed);
    }
}
