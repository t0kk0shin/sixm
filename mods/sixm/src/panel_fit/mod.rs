//! Same-size hood fitting, independent of the loader. This first fit targets
//! the upper sheet of the Tulip hood, in metres, with Z up.
//!
//! Prepare a [Fitter] once from an authored surface already placed in donor
//! coordinates. After matching a complete donor pair, call [Fitter::fit] on
//! the two packed blocks. Use both returned blocks together. On `None`, keep
//! both originals. The caller owns pairing, identity checks and installation.
#![forbid(unsafe_code)]

mod packed;
mod patch;
mod seams;
#[cfg(test)]
mod tests;

use packed::{Layout, Mesh};
use patch::{Patch, edges};
use std::collections::{BTreeMap, BTreeSet};

/// One XYZ position in donor space.
pub type Point = [f32; 3];
/// Three indices, counter-clockwise as seen from above.
pub type Triangle = [usize; 3];

/// Immutable source surface. One instance can serve multiple loading threads.
pub struct Fitter {
    faces: Vec<[Point; 3]>,
}

/// Complete replacement blocks with the donor layout and counts.
#[derive(Debug, PartialEq, Eq)]
pub struct Fit {
    pub points: Vec<u8>,
    pub triangles: Vec<u8>,
}

fn unit(n: Point) -> Option<Point> {
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    (len.is_finite() && len > 1e-12).then(|| n.map(|x| x / len))
}

fn normal([a, b, c]: [Point; 3]) -> Option<Point> {
    let [x, y, z] = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let [u, v, w] = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    unit([y * w - z * v, z * u - x * w, x * v - y * u])
}

fn area(a: Point, b: Point, c: Point) -> f64 {
    let [[x, y, _], [u, v, _], [r, s, _]] = [a, b, c].map(|p| p.map(f64::from));
    (u - x) * (s - y) - (v - y) * (r - x)
}

fn weights(p: Point, [a, b, c]: [Point; 3]) -> Option<Point> {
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

fn mix(v: [Point; 3], w: Point) -> Point {
    std::array::from_fn(|j| v[0][j] * w[0] + v[1][j] * w[1] + v[2][j] * w[2])
}

impl Fitter {
    /// Supply an upward-facing insert in donor coordinates, up to 1,500 faces.
    /// Indices are zero-based. Prepare once and reuse for each matched detail level.
    pub fn new(points: &[Point], triangles: &[Triangle]) -> Option<Self> {
        if !(3..=4500).contains(&points.len())
            || !(1..=1500).contains(&triangles.len())
            || points
                .iter()
                .flatten()
                .any(|v| !v.is_finite() || v.abs() > 4.)
        {
            return None;
        }
        let mut faces = Vec::with_capacity(triangles.len());
        for &[i, j, k] in triangles {
            let [a, b, c] = [*points.get(i)?, *points.get(j)?, *points.get(k)?];
            if area(a, b, c) <= 1e-8 {
                return None;
            }
            faces.push([a, b, c]);
        }
        Some(Self { faces })
    }

    // The central seam is duplicated between the donor halves. Blend the
    // strip between the source and the fenders without disturbing the rim.
    fn seam(&self, [x, y, z]: Point) -> Point {
        let r = x.abs();
        let side = if x < 0. { -1. } else { 1. };
        let q = [side * r.clamp(0.0261, 0.5795), y.clamp(0.9041, 2.0212), 0.];
        for &[a, b, c] in &self.faces {
            if (0..2).any(|i| {
                q[i] < a[i].min(b[i]).min(c[i]) - 1e-5 || q[i] > a[i].max(b[i]).max(c[i]) + 1e-5
            }) {
                continue;
            }
            if let Some(w) = weights(q, [a, b, c]) {
                let blend = |a: f32, b: f32, t: f32| {
                    let u = ((t - a) / (b - a)).clamp(0., 1.);
                    u * u * (3. - 2. * u)
                };
                let k = blend(0.745, 0.595, r) * blend(0.72, 0.91, y) * blend(2.255, 2.015, y);
                return [x, y, z + k * (mix([a, b, c], w)[2] - z)];
            }
        }
        [x, y, z]
    }

    /// Accept the packed position/attribute block and the matching cluster
    /// block. A mismatch or an insert that loses every whole source face
    /// returns `None`. No part of either input is changed.
    pub fn fit(&self, points: &[u8], triangles: &[u8]) -> Option<Fit> {
        let layout = Layout::read(points)?;
        let mesh = Mesh::read(triangles, layout.count)?;
        let original = points[128..128 + layout.count * 8]
            .as_chunks::<8>()
            .0
            .iter()
            .map(|&b| layout.point(b))
            .collect::<Vec<_>>();
        let Sheets {
            parts: sheets,
            totals,
            used,
            rim,
        } = select(&mesh, &original)?;
        let mut xyz = original.clone();
        let mut movable = vec![false; layout.count];
        for (i, &p) in original.iter().enumerate() {
            let centre = p[0].abs() < 0.001 && (0.755..2.20).contains(&p[1]);
            let inside = used[i] > 0 && totals[i] == used[i] && !rim.contains(&i);
            movable[i] = inside && (0.001..0.748).contains(&p[0].abs());
            if inside || (used[i] > 0 && centre) {
                xyz[i] = self.seam(p);
            }
        }
        let mut out = Fit {
            points: points.to_vec(),
            triangles: triangles.to_vec(),
        };
        let mut originals = 0;
        for sheet in &sheets {
            // Triangle references are local to one cluster. Stitch separately
            // on each side of its boundaries.
            for (group, cluster) in mesh.clusters.iter().enumerate() {
                let ids = sheet
                    .iter()
                    .copied()
                    .filter(|i| cluster.faces.contains(i))
                    .collect::<Vec<_>>();
                if ids.len() < 8 {
                    continue;
                }
                for island in components(&mesh.faces, &ids)
                    .into_iter()
                    .take_while(|a| a.len() >= 8)
                {
                    let Some((ids, patch)) = disk(&island, &mesh, &original, &totals, self) else {
                        continue;
                    };
                    let map = patch.vertex_map(&original);
                    if map.len() != patch.v.len() {
                        return None;
                    }
                    let anchors = patch.anchors();
                    let mut samples = Vec::new();
                    let mut next = Vec::with_capacity(map.len());
                    for (j, &p) in patch.v.iter().enumerate() {
                        if j < patch.ring.len() {
                            next.push(xyz[map[j]]);
                            continue;
                        }
                        let slot = map[j];
                        if used[slot] != totals[slot] {
                            return None;
                        }
                        let (from, w) = ids.iter().find_map(|&i| {
                            let f = mesh.faces[i];
                            Some((f, weights(p, f.map(|k| original[k]))?))
                        })?;
                        samples.push((slot, from, w));
                        next.push(if anchors.contains(&j) {
                            p
                        } else {
                            self.seam(mix(from.map(|k| original[k]), w))
                        });
                    }
                    // Quantize before accepting a patch. Keep the existing
                    // island if even one thin face would collapse or fold.
                    let rounded = next
                        .iter()
                        .map(|&p| Some(layout.point(layout.encode(p)?)))
                        .collect::<Option<Vec<_>>>()?;
                    if patch.f.iter().any(|t| {
                        let [a, b, c] = t.map(|i| rounded[i]);
                        area(a, b, c) <= 1e-8
                    }) {
                        continue;
                    }
                    for (slot, from, w) in samples {
                        layout.paint(points, &mut out.points, slot, from, w)?;
                    }
                    for j in patch.ring.len()..map.len() {
                        xyz[map[j]] = next[j];
                        if anchors.contains(&j) {
                            movable[map[j]] = false;
                        }
                    }
                    for (&face, &id) in patch.f.iter().zip(&ids) {
                        mesh.write(&mut out.triangles, group, id, face.map(|j| map[j]))?;
                    }
                    originals += patch.originals;
                }
            }
        }
        if originals == 0 || triangles == out.triangles {
            return None;
        }
        let result = Mesh::read(&out.triangles, layout.count)?;
        let faces = || sheets.iter().flatten().map(|&i| result.faces[i]);
        seams::relax(&mut xyz, faces(), &movable)?;
        for (i, p) in xyz.iter_mut().enumerate() {
            if *p == original[i] {
                continue;
            }
            if used[i] == 0 || !(0.320..=0.712).contains(&p[2]) {
                return None;
            }
            let start = 128 + 8 * i;
            let bytes = layout.encode(*p)?;
            let skip = if p[..2] == original[i][..2] { 6 } else { 0 };
            out.points[start + skip..start + 8].copy_from_slice(&bytes[skip..]);
            *p = layout.point(out.points[start..start + 8].try_into().ok()?);
        }

        self.verify_and_shade(
            &layout,
            &mut out.points,
            &xyz,
            &original,
            faces(),
            originals,
        )?;
        Some(out)
    }

    fn verify_and_shade(
        &self,
        layout: &Layout,
        points: &mut [u8],
        xyz: &[Point],
        original: &[Point],
        faces: impl Iterator<Item = Triangle>,
        originals: usize,
    ) -> Option<()> {
        // Verify the actual output, independent of slot numbers. Each
        // original source triangle may count at most once.
        let mut bank = BTreeSet::new();
        for &face in &self.faces {
            if let [Some(a), Some(b), Some(c)] = face.map(|p| layout.encode(p)) {
                let mut key = [a, b, c];
                key.sort_unstable();
                bank.insert(key);
            }
        }
        let mut recovered = 0;
        let mut sums = vec![[0.; 3]; layout.count];
        let encoded = points[128..128 + layout.count * 8].as_chunks::<8>().0;
        for face in faces {
            let mut key = face.map(|i| encoded[i]);
            key.sort_unstable();
            recovered += usize::from(bank.remove(&key));
            let tri = face.map(|i| xyz[i]);
            let n = normal(tri)?;
            if n[2] <= 0. {
                return None;
            }
            let [a, b, c] = tri;
            let weight = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]))
                .max(1e-10)
                .sqrt();
            for i in face {
                for j in 0..3 {
                    sums[i][j] += n[j] * weight;
                }
            }
        }
        if recovered < originals {
            return None;
        }
        for i in 0..layout.count {
            if xyz[i] != original[i] {
                layout.normal(points, i, sums[i])?;
            }
        }
        Some(())
    }
}

// Count ownership over the entire donor. A slot referenced by a wheel,
// underside or neighbouring cluster cannot be reclaimed by the insert.
struct Sheets {
    parts: Vec<Vec<usize>>,
    totals: Vec<usize>,
    used: Vec<usize>,
    rim: BTreeSet<usize>,
}

fn select(mesh: &Mesh, original: &[Point]) -> Option<Sheets> {
    let mut totals = vec![0; original.len()];
    let mut selection = vec![];
    for (i, &f) in mesh.faces.iter().enumerate() {
        for j in f {
            totals[j] += 1;
        }
        let face = f.map(|i| original[i]);
        if face.iter().all(|&[x, y, z]| {
            x.abs() <= 0.77 && (0.62..=2.43).contains(&y) && (0.33..=0.608).contains(&z)
        }) && normal(face).is_some_and(|n| n[2] > 0.77)
        {
            selection.push(i);
        }
    }
    if selection.len() > 2200 {
        return None;
    }
    let mut sheets = vec![];
    let mut total = 0.;
    for sheet in components(&mesh.faces, &selection).into_iter().take(6) {
        let surface = sheet
            .iter()
            .map(|&i| {
                let [a, b, c] = mesh.faces[i].map(|i| original[i]);
                area(a, b, c) * 0.5
            })
            .sum::<f64>();
        if surface > 0.20 {
            total += surface;
            sheets.push(sheet);
        }
    }
    // Reject other panels and incomplete top sheets.
    if !(1.90..2.35).contains(&total) || !(2..=4).contains(&sheets.len()) {
        return None;
    }
    let mut border = BTreeSet::new();
    let mut used = vec![0; original.len()];
    for &i in sheets.iter().flatten() {
        for (x, y) in edges(mesh.faces[i]) {
            used[x] += 1;
            if !border.remove(&(y, x)) && !border.insert((x, y)) {
                return None;
            }
        }
    }
    let rim = border
        .into_iter()
        .flat_map(|(x, y)| [x, y])
        .collect::<BTreeSet<_>>();
    Some(Sheets {
        parts: sheets,
        totals,
        used,
        rim,
    })
}

fn components(faces: &[Triangle], ids: &[usize]) -> Vec<Vec<usize>> {
    let mut linked = BTreeMap::<(usize, usize), Vec<usize>>::new();
    for &i in ids {
        for (a, b) in edges(faces[i]) {
            linked.entry((a.min(b), b.max(a))).or_default().push(i)
        }
    }
    let mut unseen = ids.iter().copied().collect::<BTreeSet<_>>();
    let mut parts = vec![];
    while let Some(start) = unseen.pop_first() {
        let mut q = vec![start];
        let mut chunk = vec![];
        while let Some(i) = q.pop() {
            chunk.push(i);
            for (a, b) in edges(faces[i]) {
                if let Some(v) = linked.get(&(a.min(b), a.max(b))) {
                    q.extend(v.iter().filter(|j| unseen.remove(*j)));
                }
            }
        }
        parts.push(chunk)
    }
    parts.sort_by_key(|a| std::cmp::Reverse(a.len()));
    parts
}

/// Some coarse sheets meet at a single vertex or contain an aperture.
/// Retain their thin perimeter. Recover a connected disk from complete
/// interior vertex fans, without borrowing references from adjacent groups.
fn disk(
    ids: &[usize],
    m: &Mesh,
    points: &[Point],
    totals: &[usize],
    src: &Fitter,
) -> Option<(Vec<usize>, Patch)> {
    let attempt = |q: &[usize]| {
        let mut a = Patch::new(q, &m.faces, points, totals)?;
        a.fill(src)?;
        if a.f.len() != q.len() {
            return None;
        }
        let before = q
            .iter()
            .map(|&id| {
                let [a, b, c] = m.faces[id].map(|i| points[i]);
                area(a, b, c)
            })
            .sum::<f64>();
        let after =
            a.f.iter()
                .map(|t| {
                    let [x, y, z] = t.map(|j| a.v[j]);
                    area(x, y, z)
                })
                .sum::<f64>();
        (before > 0.001 && (after - before).abs() <= 5e-6).then_some(a)
    };
    let mut candidate = None;
    if let Some(a) = attempt(ids) {
        if a.has_source() || a.free.len() < 3 {
            return Some((ids.to_vec(), a));
        }
        candidate = Some((ids.to_vec(), a));
    }
    let mut fans = BTreeMap::<usize, Vec<usize>>::new();
    for &j in ids {
        for k in m.faces[j] {
            fans.entry(k).or_default().push(j);
        }
    }
    fans.retain(|k, fs| fs.len() >= 3 && totals[*k] == fs.len());
    if fans.len() < 3 {
        return candidate;
    }
    let mut attempts = 0;
    for pass in 0..4 {
        let cut = fans
            .keys()
            .copied()
            .filter(|&k| {
                let [x, y, _] = points[k];
                match pass {
                    0 => true,
                    1 => x.abs() < 0.69 && (0.77..2.2).contains(&y),
                    2 => y < 2.05,
                    _ => x.abs() < 0.57,
                }
            })
            .collect::<Vec<_>>();
        let pool = cut
            .iter()
            .flat_map(|x| fans[x].iter().copied())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        for core in components(&m.faces, &pool) {
            if core.len() < 8 || core.len() == ids.len() {
                continue;
            }
            attempts += 1;
            if let Some(a) = attempt(&core)
                && a.has_source()
            {
                return Some((core, a));
            }
            if attempts >= 6 {
                return candidate;
            }
        }
    }
    candidate
}
