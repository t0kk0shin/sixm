//! Pure, same-size Tern panel fitting for an opt-in local trial.
//! The source never changes. The only output is a new private upload.
use super::{
    codec::{self, V, num},
    probe,
    tern::Surface,
};
use std::{
    path::PathBuf,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

struct Profile {
    name: String,
    vertex_key: blake3::Hash,
    index_key: blake3::Hash,
    vertex_bytes: usize,
    index_bytes: usize,
    count: usize,
    faces: usize,
    references: usize,
    clusters: usize,
}
pub(super) struct Trial {
    asset: Surface,
    mesh: Option<super::source::Skin>,
    plans: Vec<Profile>,
    amount: f32,
}
pub(crate) struct Replacement {
    pub name: String,
    pub target: (u64, u64),
    pub data: Vec<u8>,
    pub indices: Option<Vec<u8>>,
    pub changed: usize,
}
struct Pending {
    slot: usize,
    target: (u64, u64),
    data: Vec<u8>,
}
fn read_trial(root: PathBuf, tag: &str) -> Option<Trial> {
    if tag.len() > 100
        || !tag.starts_with("tern-")
        || !tag.ends_with(".ready")
        || !tag
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || b"-_.".contains(&v))
    {
        return None;
    }
    let filename = root.join(tag);
    let metadata = std::fs::symlink_metadata(&filename).ok()?;
    if !metadata.is_file() || metadata.len() > 8192 {
        return None;
    }
    let source = std::fs::read_to_string(&filename).ok()?;
    parse(&root, &source)
}
// Legacy numeric profiles select only the height experiment. A label
// cannot change whether the caller receives replacement triangle bytes.
fn mode(line: &str) -> Option<(bool, f32)> {
    let (is_mesh, number) = match line.strip_prefix("mesh ") {
        Some(value) => (true, value),
        None => (false, line),
    };
    let amount = number.parse::<f32>().ok()?;
    (0.01..=if is_mesh { 0.125 } else { 0.26 })
        .contains(&amount)
        .then_some((is_mesh, amount))
}
#[test]
fn explicit_mesh_mode_is_bounded() {
    assert_eq!(mode("0.072"), Some((false, 0.072)));
    assert_eq!(mode("mesh 0.072"), Some((true, 0.072)));
    assert_eq!(mode("0.26"), Some((false, 0.26)));
    for malformed in [
        "",
        "0",
        "mesh 0.126",
        "mesh NaN",
        "profile 0.072",
        "mesh 0.072 extra",
        "inf",
    ] {
        assert_eq!(mode(malformed), None);
    }
}
pub(super) fn parse(root: &std::path::Path, source: &str) -> Option<Trial> {
    if source.len() > 8192 {
        return None;
    }
    let mut lines = source.lines();
    let sha = lines.next()?;
    let key = lines.next()?;
    let (authored, amount) = mode(lines.next()?)?;
    let mut plans = Vec::new();
    for row in lines {
        let mut words = row.split_ascii_whitespace();
        let name = words.next()?;
        let vertex_key = blake3::Hash::from_hex(words.next()?).ok()?;
        let index_key = blake3::Hash::from_hex(words.next()?).ok()?;
        let [
            vertex_bytes,
            index_bytes,
            count,
            faces,
            references,
            clusters,
        ]: [usize; 6] = words
            .map(|s| s.parse::<usize>())
            .collect::<Result<Vec<_>, _>>()
            .ok()?
            .try_into()
            .ok()?;
        if plans.len() >= 4
            || vertex_key == index_key
            || plans.iter().any(|p: &Profile| {
                p.name == name
                    || p.vertex_key == vertex_key
                    || p.vertex_key == index_key
                    || p.index_key == vertex_key
            })
            || name.len() > 16
            || !name.bytes().all(|c| c.is_ascii_alphanumeric())
            || !(3..=65535).contains(&count)
            || !(1..=65535).contains(&faces)
            || !(count..=150000).contains(&references)
            || !(1..=1024).contains(&clusters)
            || !(128 + 12 * count..=4 * 1024 * 1024).contains(&vertex_bytes)
            || !(96..=1024 * 1024).contains(&index_bytes)
        {
            return None;
        }
        plans.push(Profile {
            name: name.to_owned(),
            vertex_key,
            index_key,
            vertex_bytes,
            index_bytes,
            count,
            faces,
            references,
            clusters,
        });
    }
    if plans.is_empty() {
        return None;
    }
    let asset = Surface::verified(root, sha, key)?;
    let mesh = if authored {
        Some(asset.original.place(amount)?)
    } else {
        None
    };
    tracing::info!(
        parts = plans.len(),
        authored,
        amount,
        source = "verified stream cache",
        "Tern local panel trial ready"
    );
    Some(Trial {
        mesh,
        asset,
        plans,
        amount,
    })
}
pub(super) fn active(elapsed: u64) -> Option<&'static Trial> {
    static TRIAL: OnceLock<Trial> = OnceLock::new();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    static TAG: OnceLock<Option<String>> = OnceLock::new();
    if let Some(active) = TRIAL.get() {
        return Some(active);
    }
    let tag = TAG
        .get_or_init(|| std::env::var("SIXM_TERN_BIND").ok())
        .as_ref()?;
    let next = NEXT.load(Relaxed);
    if elapsed < next
        || NEXT
            .compare_exchange(next, elapsed.saturating_add(150), Relaxed, Relaxed)
            .is_err()
    {
        return None;
    }
    let root = std::env::var_os("LOCALAPPDATA")?;
    if let Some(trial) = read_trial(PathBuf::from(root), tag) {
        let _ = TRIAL.set(trial);
    }
    TRIAL.get()
}
thread_local! {static PENDING:std::cell::RefCell<Option<Pending>>=const{std::cell::RefCell::new(None)};}
impl Trial {
    pub fn matching(&self, len: usize, key: blake3::Hash) -> Option<&str> {
        self.plans
            .iter()
            .find(|p| {
                (p.vertex_bytes == len && p.vertex_key == key)
                    || (p.index_bytes == len && p.index_key == key)
            })
            .map(|p| p.name.as_str())
    }
    pub fn wanted(&self, len: usize) -> bool {
        let wanted = self
            .plans
            .iter()
            .any(|p| p.vertex_bytes == len || p.index_bytes == len);
        if !wanted {
            PENDING.with_borrow_mut(|x| *x = None);
        }
        wanted
    }
    pub fn consider(&self, b: &[u8], key: blake3::Hash, target: (u64, u64)) -> Option<Replacement> {
        let prev = PENDING.with_borrow_mut(|cell| cell.take());
        if let Some(slot) = self
            .plans
            .iter()
            .position(|p| p.vertex_bytes == b.len() && p.vertex_key == key)
        {
            PENDING.with_borrow_mut(|cell| {
                *cell = Some(Pending {
                    slot,
                    target,
                    data: b.to_vec(),
                })
            });
            return None;
        }
        let Pending { slot, target, data } = prev?;
        let plan = self.plans.get(slot)?;
        if b.len() != plan.index_bytes || key != plan.index_key || target.1 == 0 {
            return None;
        }
        self.output(plan, data, b, target)
    }
    pub fn pair(&self, vertices: &[u8], indices: &[u8]) -> Option<Replacement> {
        if !self
            .plans
            .iter()
            .any(|p| p.vertex_bytes == vertices.len() && p.index_bytes == indices.len())
        {
            return None;
        }
        let v = blake3::hash(vertices);
        let i = blake3::hash(indices);
        let plan = self.plans.iter().find(|p| {
            p.vertex_bytes == vertices.len()
                && p.index_bytes == indices.len()
                && p.vertex_key == v
                && p.index_key == i
        })?;
        self.output(plan, vertices.to_vec(), indices, (0, 0))
    }
    fn output(
        &self,
        plan: &Profile,
        mut data: Vec<u8>,
        b: &[u8],
        target: (u64, u64),
    ) -> Option<Replacement> {
        if let Some(shape) = &self.mesh {
            let counts = [plan.count, plan.faces, plan.references, plan.clusters];
            let result = super::skin::rebuild(&mut data, b, &plan.name, counts, shape);
            if result.is_none() {
                tracing::info!(part=%plan.name,"Tern matched both uploads but mesh transfer declined");
            }
            let (changed, indices) = result?;
            return Some(Replacement {
                name: plan.name.clone(),
                target,
                data,
                changed,
                indices: Some(indices),
            });
        }
        let changed = fit(plan, &mut data, b, &self.asset, self.amount);
        if changed.is_none() {
            tracing::info!(name=%plan.name,"Tern matched both uploads but layout or fit declined");
        }
        Some(Replacement {
            name: plan.name.clone(),
            target,
            data,
            changed: changed?,
            indices: None,
        })
    }
}
fn smooth(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn rise([x, y, z]: V, asset: &Surface, amount: f32) -> f32 {
    if x.abs() >= 0.68 || !(0.82..=2.06).contains(&y) || z <= 0.405 || z >= 0.70 {
        return 0.;
    }
    let t = ((y - 0.82) / 1.24).clamp(0., 1.);
    let s = x / 0.68;
    // Preserve the seam and the outer perimeter. Map the streamed Tern
    // crown relative to the chord between its leading and trailing edges.
    let chord = asset.height(0., 0.) * (1. - t) + asset.height(0., 1.) * t;
    let crown = asset.height(s, t) - chord;
    let blend = (1. - smooth(0.42, 1., s.abs()))
        * smooth(0., 0.27, t)
        * (1. - smooth(0.65, 1., t))
        * smooth(0.405, 0.49, z)
        * (1. - smooth(0.60, 0.70, z));
    (amount + crown * 1.25).clamp(0., 0.29) * blend
}
pub(super) fn store_oct(n: V, base: u32) -> Option<u32> {
    let [x, y, z] = codec::normal(n)?;
    let r = 1. / (x.abs() + y.abs() + z.abs());
    let (mut u, mut v) = (x * r, y * r);
    if z < 0. {
        (u, v) = ((1. - v.abs()).copysign(u), (1. - u.abs()).copysign(v));
    }
    let enc = |s: f32| (s * 511. + 512.).round().clamp(1., 1023.) as u32;
    Some((base & 0xfff00000) | enc(u) | (enc(v) << 10))
}
fn fit(p: &Profile, b: &mut [u8], indices: &[u8], asset: &Surface, amount: f32) -> Option<usize> {
    if b.len() != p.vertex_bytes || indices.len() != p.index_bytes {
        return None;
    }
    let (n, c, f, r) = (p.count, p.clusters, p.faces, p.references);
    let layout = super::triangles::Layout::new(b)?;
    if layout.order != 2 || layout.count != n {
        return None;
    }
    let grid = layout.grid;
    let normal_at = num(b, 8)? as usize;
    if probe::count(b)? != n || normal_at & 127 != 0x21 || normal_at >> 7 != 128 + n * 8 {
        return None;
    }
    let normal_at = normal_at >> 7;
    if normal_at + 4 * n > b.len()
        || num(indices, 0)? as usize & 0xffff != c
        || num(indices, 4)? as usize != f
        || num(indices, 8)? as usize != r
    {
        return None;
    }
    let at = 12 + 16 * c + 4 * f;
    let end = at + 2 * r;
    if !(12..=28).contains(&indices.len().checked_sub(18 * c + 4 * f + 2 * r)?) {
        return None;
    }
    let mut seen = vec![false; n];
    for pair in indices.get(at..end)?.chunks_exact(2) {
        let j = u16::from_le_bytes([pair[0], pair[1]]) as usize;
        *seen.get_mut(j)? = true;
    }
    if seen.contains(&false) {
        return None;
    }
    let mut changed = 0;
    let mut peak = 0f32;
    for i in 0..n {
        // In this packed representation the first reported component is
        // vehicle height and the last one is lateral. Oct normals are XYZ.
        let [z, y, x] = grid.get(b, i)?;
        let pos = [x, y, z];
        let lift = rise(pos, asset, amount);
        if lift < 0.00001 {
            continue;
        }
        let at = 128 + 8 * i;
        // Leave every non-height bit untouched, including the split Y.
        let q = grid.quantize([z + lift, grid.low[1], grid.low[2]])?;
        b.get_mut(at + 6..at + 8)?.copy_from_slice(&q[6..8]);
        let a = normal_at + i * 4;
        let original = num(b, a)?;
        let normal = codec::oct(original);
        let d: [f32; 3] = std::array::from_fn(|k| {
            let mut left = pos;
            let mut right = pos;
            left[k] -= 0.001;
            right[k] += 0.001;
            (rise(right, asset, amount) - rise(left, asset, amount)) * 500.
        });
        if d[2] < -0.90 {
            return None;
        }
        let w = normal[2] / (1. + d[2]);
        let edited = store_oct([normal[0] - w * d[0], normal[1] - w * d[1], w], original)?;
        b.get_mut(a..a + 4)?.copy_from_slice(&edited.to_le_bytes());
        changed += 1;
        peak = peak.max(lift);
    }
    tracing::info!(name=%p.name,n,c,f,r,changed,peak,"Tern verified pair fit");
    (changed >= 3 && changed < n / 4 && peak > 0.005).then_some(changed)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oct_preserves_other_attributes() {
        for x in -3..=3 {
            for y in -3..=3 {
                for z in -3..=3 {
                    let Some(v) = codec::normal([x as f32, y as f32, z as f32]) else {
                        continue;
                    };
                    let packed = store_oct(v, 0xbed4_3299).unwrap();
                    assert_eq!(packed >> 20, 0xbed);
                    assert!(codec::dot(v, codec::oct(packed)) > 0.99995);
                }
            }
        }
    }
}

#[cfg(test)]
mod safeguards {
    use super::*;
    fn assemble() -> Option<(Trial, Vec<u8>, Vec<u8>)> {
        let Ok(root) = std::env::var("TEST_ROOT") else {
            return None;
        };
        let sha = std::env::var("TEST_SHA").unwrap();
        let key = std::env::var("TEST_KEY").unwrap();
        let asset = Surface::verified(std::path::Path::new(&root), &sha, &key).unwrap();
        let n = 64usize;
        let mut points = vec![0u8; 128 + 12 * n];
        let mut idx = vec![0u8; 416];
        points[0..2].copy_from_slice(&[0x42, 0x40]);
        points[8..12].copy_from_slice(&((((128 + 8 * n) as u32) << 7) | 0x21).to_le_bytes());
        for (j, k) in [
            -1.0f32,
            -3.,
            -0.5,
            0.,
            2. / 16777215.,
            6. / 16777215.,
            2. / 65535.,
        ]
        .into_iter()
        .enumerate()
        {
            points[96 + 4 * j..100 + 4 * j].copy_from_slice(&k.to_le_bytes());
        }
        points[108..112].copy_from_slice(&2u32.to_le_bytes());
        let g = codec::Grid::new(&points).unwrap();
        for i in 0..n {
            let pos = if i < 8 {
                [0.52, 1.3, 0.08 * i as f32]
            } else {
                [0.21, 0.1, 0.8]
            };
            points[128 + 8 * i..136 + 8 * i].copy_from_slice(&g.quantize(pos).unwrap());
            points[128 + 8 * n + 4 * i..132 + 8 * n + 4 * i]
                .copy_from_slice(&(0xae080200u32).to_le_bytes());
            idx[284 + 2 * i..286 + 2 * i].copy_from_slice(&(i as u16).to_le_bytes());
        }
        for (j, k) in [0x8000_0001u32, 64, 64].into_iter().enumerate() {
            idx[j * 4..4 + j * 4].copy_from_slice(&k.to_le_bytes());
        }
        let part = Profile {
            name: "test".to_owned(),
            vertex_key: blake3::hash(&points),
            index_key: blake3::hash(&idx),
            vertex_bytes: points.len(),
            index_bytes: idx.len(),
            count: n,
            faces: 64,
            references: 64,
            clusters: 1,
        };
        Some((
            Trial {
                asset,
                plans: vec![part],
                mesh: None,
                amount: 0.12,
            },
            points,
            idx,
        ))
    }
    #[test]
    fn one_altered_byte_cancels_the_whole_pair() {
        let Some((t, b, mut i)) = assemble() else {
            return;
        };
        let original = b.clone();
        assert!(t.pair(&b, &i[..i.len() - 1]).is_none());
        assert!(t.consider(&b, blake3::hash(&b), (9, 7)).is_none());
        i[409] ^= 1;
        assert!(t.pair(&b, &i).is_none());
        assert!(t.consider(&i, blake3::hash(&i), (10, 8)).is_none());
        i[409] ^= 1;
        assert!(t.consider(&i, blake3::hash(&i), (10, 9)).is_none());
        assert_eq!(b, original);
        let mut bad = b.clone();
        bad[390] ^= 1;
        assert!(t.consider(&bad, blake3::hash(&bad), (9, 7)).is_none());
        assert!(t.consider(&i, blake3::hash(&i), (10, 9)).is_none());
    }
    #[test]
    fn only_height_and_octahedral_bits_can_change() {
        let Some((t, b, i)) = assemble() else {
            return;
        };
        assert!(t.consider(&b, blake3::hash(&b), (9, 7)).is_none());
        let p = t.consider(&i, blake3::hash(&i), (10, 8)).unwrap();
        let portable = t.pair(&b, &i).unwrap();
        assert_eq!(portable.data, p.data);
        assert!(portable.indices.is_none());
        assert_eq!(p.changed, 8);
        assert_eq!(p.target, (9, 7));
        assert_eq!(p.data.len(), b.len());
        assert_eq!(&b[..128], &p.data[..128]);
        for i in 0..64 {
            let pos = 128 + 8 * i;
            let norm = 128 + 8 * 64 + 4 * i;
            assert_eq!(b[pos..pos + 6], p.data[pos..pos + 6]);
            assert_eq!(
                num(&b, norm).unwrap() >> 20,
                num(&p.data, norm).unwrap() >> 20
            );
            if i >= 8 {
                assert_eq!(b[pos..pos + 8], p.data[pos..pos + 8]);
                assert_eq!(num(&b, norm), num(&p.data, norm));
            }
        }
    }
}
