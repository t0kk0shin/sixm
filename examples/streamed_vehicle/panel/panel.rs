//! Local fingerprint survey. Calls the normal loader once. No game bytes go to disk.
//! Uses the entire initial upload, including its header, without assuming a format.
use std::sync::{
    OnceLock,
    atomic::{AtomicUsize, Ordering::Relaxed},
};
use std::time::Instant;
mod codec;
mod probe;
pub(crate) mod queue;
static COUNT: AtomicUsize = AtomicUsize::new(0);
const LIMIT: usize = 220_000;

mod fit;
mod paint;
mod patch;
mod seams;
mod skin;
mod source;
mod tern;
mod triangles;
pub(crate) use fit::Replacement;

/// A portable, immutable fit profile. One can serve several loader threads.
/// This path has no dependency on a graphics device, player ABI or process addresses.
pub struct Fitter(fit::Trial);
pub struct MeshPair {
    pub name: String,
    pub vertices: Vec<u8>,
    /// None preserves the complete original index block.
    pub indices: Option<Vec<u8>>,
    pub changed: usize,
}
impl Fitter {
    pub fn from_cache(root: &std::path::Path, profile: &str) -> Option<Self> {
        fit::parse(root, profile).map(Self)
    }
    pub fn transform(&self, vertices: &[u8], indices: &[u8]) -> Option<MeshPair> {
        let r = self.0.pair(vertices, indices)?;
        Some(MeshPair {
            name: r.name,
            vertices: r.data,
            indices: r.indices,
            changed: r.changed,
        })
    }
}

pub(crate) fn stage(
    out: &mut [u8],
    placed: Option<bool>,
    source: usize,
    target: (u64, u64),
    read: impl FnOnce(&mut [u8]) -> bool,
) -> (bool, Option<Replacement>) {
    static START: OnceLock<Option<(Instant, bool, u64)>> = OnceLock::new();
    let Some((origin, survey, begin)) = *START.get_or_init(|| {
        let survey = std::env::var("SIXM_PANEL_SURVEY").as_deref() == Ok("1");
        if !survey && std::env::var_os("SIXM_TERN_BIND").is_none() {
            return None;
        }
        Some((Instant::now(), survey, 42000))
    }) else {
        return (read(out), None);
    };
    let Some(placed) = placed else {
        return (read(out), None);
    };
    let t = origin.elapsed().as_millis() as u64;
    let inspect = survey
        && (begin..=begin + 43000).contains(&t)
        && (96..=16 * 1024 * 1024).contains(&out.len())
        && COUNT.load(Relaxed) < LIMIT;
    let trial = fit::active(t).filter(|a| a.wanted(out.len()));
    if !inspect && trial.is_none() {
        return (read(out), None);
    }
    let mut scratch = vec![0u8; out.len()];
    if !read(&mut scratch) {
        out.fill(0);
        return (false, None);
    }
    let hash = blake3::hash(&scratch);
    let replacement = trial.and_then(|a| {
        if let Some(part) = a.matching(out.len(), hash) {
            tracing::info!(part, placed, "Tern loader source");
        }
        a.consider(&scratch, hash, target)
    });
    if inspect {
        let ordinal = COUNT.fetch_add(1, Relaxed);
        layout(&scratch, &hash);
        let (left, right) = neighbours(source, out.len(), ordinal);
        let format = describe(&scratch);
        tracing::info!(ordinal,ms=t,bytes=out.len(),key=%hash.to_hex(),left,right,format=%format,"panel fingerprint");
    }
    out.copy_from_slice(&scratch);
    (true, replacement)
}

// Keep relations local to one loader thread. Never write process addresses
// or raw buffers to a diagnostic log.
fn neighbours(source: usize, length: usize, ordinal: usize) -> (i64, i64) {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    thread_local! {static RECENT:RefCell<VecDeque<(usize,usize,usize)>>=const{RefCell::new(VecDeque::new())};}
    RECENT.with_borrow_mut(|recent| {
        let end = source.saturating_add(length);
        let left = recent
            .iter()
            .rev()
            .find(|r| r.1 == source)
            .map_or(-1, |r| r.2 as i64);
        let right = recent
            .iter()
            .rev()
            .find(|r| r.0 == end)
            .map_or(-1, |r| r.2 as i64);
        if recent.len() >= 96 {
            recent.pop_front();
        }
        recent.push_back((source, end, ordinal));
        (left, right)
    })
}

fn describe(b: &[u8]) -> String {
    use codec::{Grid, num};
    let mut info;
    let ty = num(b, 0).unwrap_or_default();
    if (0x80000001..=0x8001ffff).contains(&ty) {
        let a = num(b, 4).unwrap_or_default();
        let c = num(b, 8).unwrap_or_default();
        return format!("indices-{} {a} {c}", ty & 0x7fffffff);
    }
    let area;
    if let Some(g) = Grid::new(b) {
        let lo = g.low.map(|n| (n * 1000.).round() as i32);
        let hi = g.high().map(|n| (n * 1000.).round() as i32);
        info = format!("packed {lo:?} {hi:?}");
        // Emit *derived* layout metrics only, to tell a count from an offset.
        let mut payloads = Vec::new();
        for i in (4..0x60).step_by(4) {
            let word = num(b, i).unwrap_or_default() as usize;
            if word >= 96 && word <= b.len() {
                payloads.push(format!("{i:x}={word}"));
            }
        }
        if !payloads.is_empty() {
            info.push_str(&format!(" offsets({})", payloads.join(",")));
        }
        let mut bits = 0;
        for i in (0..0x60).step_by(4) {
            if num(b, i) != Some(0) {
                bits += 1;
            }
        }
        info.push_str(&format!(" fields={bits}"));
        area = b.len() - 0x80;
    } else if b.starts_with(&[0x63, 0x30]) {
        info = String::from("plain");
        area = b.len().saturating_sub(0x60);
    } else if b.starts_with(&[0x42, 0x40]) {
        return "other-packed".to_owned();
    } else {
        return String::from("unclassified");
    }
    // Only log plausible counts and their inferred record stride; no corner data.
    if area > 0 {
        for i in (2..0x60).step_by(2) {
            if let Some(bytes) = b.get(i..i + 2) {
                let n = u16::from_le_bytes([bytes[0], bytes[1]]) as usize;
                if n > 2 && (8..=64).contains(&(area / n)) && area % n < 32 {
                    let (stride, pad) = (area / n, area % n);
                    info.push_str(&format!(" {i:x}:{n}x{stride}+{pad}"));
                }
            }
        }
    }
    info
}

fn layout(b: &[u8], digest: &blake3::Hash) {
    use std::collections::HashMap;
    static LAB: OnceLock<HashMap<String, String>> = OnceLock::new();
    let table = LAB.get_or_init(|| {
        let mut names = HashMap::new();
        let Some(root) = std::env::var_os("LOCALAPPDATA") else {
            return names;
        };
        let path = std::path::PathBuf::from(root).join("SixM-panel-study.txt");
        if let Ok(data) = std::fs::read_to_string(path) {
            for row in data.lines().take(300) {
                if let Some((key, label)) = row.split_once(' ') {
                    if key.len() == 64
                        && label.len() <= 12
                        && label.chars().all(|c| c.is_ascii_alphanumeric())
                    {
                        names.insert(key.to_owned(), label.to_owned());
                    }
                }
            }
        }
        names
    });
    let Some(label) = table.get(digest.to_hex().as_str()) else {
        return;
    };
    probe::process(b, label);
}
