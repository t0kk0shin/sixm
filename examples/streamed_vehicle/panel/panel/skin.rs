//! Fit a verified Tern sheet into available surface islands.
use super::{
    codec::{self, V},
    triangles::{Layout, Triangles},
};
use super::{
    patch::Patch,
    source::{Skin, Tri},
};
use std::collections::{BTreeMap, BTreeSet};

fn area(a: V, b: V, c: V) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
fn inside([x, y, z]: V) -> bool {
    x.abs() <= 0.77 && (0.62..=2.43).contains(&y) && (0.33..=0.608).contains(&z)
}
fn connections(faces: &[[usize; 3]], ids: &[usize]) -> Vec<Vec<usize>> {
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
fn edges([a, b, c]: [usize; 3]) -> [(usize, usize); 3] {
    [(a, b), (b, c), (c, a)]
}
/// Some coarse sheets meet at a single vertex or contain an aperture.
/// Retain their thin perimeter. Recover a connected disk from complete
/// interior vertex fans, without borrowing references from adjacent groups.
fn disk(
    ids: &[usize],
    m: &Triangles,
    points: &[V],
    totals: &[usize],
    src: &Skin,
) -> Option<(Vec<usize>, Patch)> {
    let attempt = |q: &[usize]| {
        let mut a = Patch::new(q, &m.faces, points, totals)
            .or_else(|| Patch::from_fans(q, &m.faces, points, totals))?;
        a.fill(src)?;
        if a.f.len() != q.len() {
            return None;
        }
        Some(a)
    };
    let mut candidate = None;
    if let Some(a) = attempt(ids) {
        if a.originals + a.subdivisions > 0 || a.free.len() < 3 {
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
        for core in connections(&m.faces, &pool) {
            if core.len() < 8 || core.len() == ids.len() {
                continue;
            }
            attempts += 1;
            if let Some(a) = attempt(&core)
                && a.originals + a.subdivisions > 0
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
fn upward(points: &[V], f: Tri) -> bool {
    let [a, b, c] = f.map(|j| points[j]);
    [a, b, c].into_iter().all(inside) && codec::face(a, b, c).is_some_and(|n| n[2] > 0.77)
}
fn amount(a: f32, b: f32, t: f32) -> f32 {
    let x = ((t - a) / (b - a)).clamp(0., 1.);
    x * x * (3. - 2. * x)
}
fn placed(p: V, s: &Skin) -> V {
    // The metal outside the Tern panel is common with the fenders.
    // Keep it continuous. The centre-line occurs in both donor halves.
    let [x, y, z] = p;
    let r = x.abs();
    let q = [
        if x < 0. { -1. } else { 1. } * r.clamp(0.0261, 0.5795),
        y.clamp(0.9041, 2.0212),
        0.,
    ];
    let Some(a) = s.at(q) else { return p };
    let k = amount(0.745, 0.595, r) * amount(0.72, 0.91, y) * amount(2.255, 2.015, y);
    [x, y, z + k * (a[2] - z)]
}
fn encode(g: &super::triangles::Group, which: usize, table: &[usize], face: Tri) -> Option<u32> {
    let local = table.get(g.base..g.end)?;
    let mut packed = (which as u32) << 21;
    for (i, x) in face.iter().enumerate() {
        let j = local.iter().position(|p| p == x)?;
        if j >= 128 {
            return None;
        }
        packed |= (j as u32) << (i * 7);
    }
    Some(packed)
}
pub(super) fn rebuild(
    b: &mut [u8],
    idx: &[u8],
    name: &str,
    counts: [usize; 4],
    source: &Skin,
) -> Option<(usize, Vec<u8>)> {
    let start = std::time::Instant::now();
    let layout = Layout::new(b)?;
    if layout.order != 2 {
        return None;
    }
    let m = Triangles::new(idx, layout.count)?;
    if [
        layout.count,
        m.faces.len(),
        m.references.len(),
        m.groups.len(),
    ] != counts
    {
        return None;
    }
    let original = (0..layout.count)
        .map(|i| layout.point(b, i))
        .collect::<Option<Vec<_>>>()?;
    let mut totals = vec![0usize; layout.count];
    let mut selected = Vec::new();
    for (i, &f) in m.faces.iter().enumerate() {
        for j in f {
            totals[j] += 1
        }
        if upward(&original, f) {
            selected.push(i)
        }
    }
    if selected.len() > 2200 {
        return None;
    }
    let mut surfaces = vec![];
    let mut area_total = 0.;
    let mut counts = vec![0usize; layout.count];
    for v in connections(&m.faces, &selected).into_iter().take(6) {
        let area_sum = v
            .iter()
            .map(|&i| {
                let [x, y, z] = m.faces[i].map(|j| original[j]);
                area(x, y, z) * 0.5
            })
            .sum::<f32>();
        if area_sum > 0.20 {
            for &i in &v {
                for j in m.faces[i] {
                    counts[j] += 1
                }
            }
            surfaces.push(v);
            area_total += area_sum;
        }
    }
    if !(1.90..2.35).contains(&area_total) || !(2..=4).contains(&surfaces.len()) {
        return None;
    }
    let mut fixed = vec![false; layout.count];
    let mut remap = Vec::new();
    let mut xyz = original.clone();
    let mut selected_faces = Vec::new();
    let mut out = idx.to_vec();
    let mut rewritten = 0usize;
    let mut changed_words = 0usize;
    let mut source_faces = 0usize;
    let mut split_faces = 0usize;
    let mut covered = 0f64;
    let mut inserted = 0usize;
    let mut inserted_area = 0.;
    let mut tried = 0;
    let mut batches = 0;
    let mut border = BTreeSet::<(usize, usize)>::new();
    for &j in surfaces.iter().flatten() {
        for (x, y) in edges(m.faces[j]) {
            if !border.remove(&(y, x)) {
                border.insert((x, y));
            }
        }
    }
    let rim = border
        .into_iter()
        .flat_map(|(x, y)| [x, y])
        .collect::<BTreeSet<_>>();
    for (i, &p) in original.iter().enumerate() {
        let centre = p[0].abs() < 0.001 && (0.755..2.20).contains(&p[1]);
        if counts[i] > 0 && (centre || (totals[i] == counts[i] && !rim.contains(&i))) {
            xyz[i] = placed(p, source);
        }
    }
    for sheet in &surfaces {
        selected_faces.extend_from_slice(sheet);
        for (gi, g) in m.groups.iter().enumerate() {
            let ids = sheet
                .iter()
                .copied()
                .filter(|&j| (g.first..g.last).contains(&j))
                .collect::<Vec<_>>();
            if ids.len() < 8 {
                continue;
            }
            for island in connections(&m.faces, &ids)
                .into_iter()
                .take_while(|v| v.len() >= 8)
            {
                tried += 1;
                let Some((island, mut patch)) = disk(&island, &m, &original, &totals, source)
                else {
                    tracing::info!(
                        part = name,
                        gi,
                        count = island.len(),
                        "Tern retained donor perimeter"
                    );
                    continue;
                };
                let map = patch.vertex_map(&original);
                if map.len() != patch.v.len() {
                    return None;
                }
                let a0 = island
                    .iter()
                    .map(|&i| {
                        let [a, b, c] = m.faces[i].map(|j| original[j]);
                        super::source::area(a, b, c)
                    })
                    .sum::<f64>();
                let a1 = patch
                    .f
                    .iter()
                    .map(|&f| {
                        let [a, b, c] = f.map(|j| patch.v[j]);
                        super::source::area(a, b, c)
                    })
                    .sum::<f64>();
                if (a1 - a0).abs() > 0.000005 || a0 <= 0.001 {
                    continue;
                }
                // Quantization is part of the fit. If a narrow island cannot
                // keep its winding on this grid, retain its existing topology.
                let anchors = patch.anchors();
                let mut rounded = Vec::new();
                let mut texture = Vec::new();
                // Point ownership and the texture projection refer to the
                // same donor triangle. Do not read an earlier edited cell.
                for (j, pos) in patch.v.iter_mut().enumerate() {
                    let p = *pos;
                    let mut next = p;
                    if j < patch.ring.len() {
                        next = xyz[map[j]];
                    } else {
                        let (from, weights) = island.iter().find_map(|&i| {
                            let tri = m.faces[i];
                            let side = tri.map(|q| original[q]);
                            Some((tri, super::source::weights(p, side)?))
                        })?;
                        texture.push(super::paint::Sample {
                            to: map[j],
                            from,
                            weights,
                        });
                        if !anchors.contains(&j) {
                            next = placed(
                                super::source::mix(from.map(|q| original[q]), weights),
                                source,
                            );
                        }
                    }
                    *pos = next;
                    rounded.push(layout.projected(next)?);
                }
                if patch.f.iter().any(|t| {
                    let [a, b, c] = t.map(|i| rounded[i]);
                    super::source::area(a, b, c) <= 1e-8
                }) {
                    tracing::info!(part = name, gi, "Tern retained thin boundary island");
                    continue;
                }
                for j in patch.ring.len()..patch.v.len() {
                    let i = map[j];
                    if counts[i] != totals[i] {
                        return None;
                    }
                    fixed[i] = anchors.contains(&j);
                    xyz[i] = patch.v[j];
                    inserted += 1;
                }
                for (&f, &i) in patch.f.iter().zip(&island) {
                    let tri = f.map(|x| map[x]);
                    let w = encode(g, gi, &m.references, tri)?;
                    let at = m.at + 4 * i;
                    if codec::num(idx, at)? != w {
                        changed_words += 1
                    }
                    out.get_mut(at..at + 4)?.copy_from_slice(&w.to_le_bytes());
                }
                remap.extend(texture);
                batches += 1;
                inserted_area += a1 * 0.5;
                rewritten += island.len();
                source_faces += patch.originals;
                split_faces += patch.subdivisions;
                covered += patch.covered;
            }
        }
    }
    tracing::info!(
        part = name,
        tried,
        batches,
        source_faces,
        split_faces,
        covered,
        area_total,
        inserted_area,
        inserted,
        rewritten,
        changed_words,
        "Tern skin assembled"
    );
    #[cfg(test)]
    eprintln!(
        "tries {tried} batches {batches} words {changed_words} raw {source_faces} split {split_faces}"
    );
    if changed_words < 7 || source_faces + split_faces == 0 {
        return None;
    }
    let adjusted = super::paint::transfer(b, layout.count, &remap)?;
    let verify = Triangles::new(&out, layout.count)?;
    if verify.references != m.references || verify.faces.len() != m.faces.len() {
        return None;
    }
    let adjustable = (0..layout.count)
        .map(|i| {
            !fixed[i]
                && counts[i] > 0
                && totals[i] == counts[i]
                && !rim.contains(&i)
                && original[i][0].abs() > 0.001
                && original[i][0].abs() < 0.748
        })
        .collect::<Vec<_>>();
    let blended = super::seams::relax(
        &mut xyz,
        selected_faces.iter().map(|&j| verify.faces[j]),
        &adjustable,
    )?;
    let (lo, hi) = layout.extent();
    let mut changed = 0;
    let mut peak = 0f32;
    let mut min_height = f32::INFINITY;
    let mut max_height = f32::NEG_INFINITY;
    for (j, p) in xyz.iter_mut().enumerate() {
        if *p == original[j] {
            continue;
        }
        if counts[j] == 0
            || !(0.320..=0.712).contains(&p[2])
            || !(0..3).all(|k| lo[k] <= p[k] && p[k] <= hi[k])
        {
            return None;
        }
        let at = 128 + 8 * j;
        let q = layout.encoded(*p)?;
        if p[0] == original[j][0] && p[1] == original[j][1] {
            b.get_mut(at + 6..at + 8)?.copy_from_slice(&q[6..8]);
        } else {
            b.get_mut(at..at + 8)?.copy_from_slice(&q);
        }
        *p = layout.point(b, j)?;
        min_height = min_height.min(p[2]);
        max_height = max_height.max(p[2]);
        peak = peak.max((p[2] - original[j][2]).abs());
        changed += 1;
    }
    // Independent post-encoding proof. Recover canonical triangles solely
    // from the finished buffers, then compare to the placed incoming mesh.
    let mut bank = BTreeSet::new();
    for t in &source.faces {
        let [Some(a), Some(b), Some(c)] = t.map(|j| layout.encoded(source.points[j])) else {
            continue;
        };
        let mut id = [a, b, c];
        id.sort_unstable();
        bank.insert(id);
    }
    let mut recovered = 0;
    for &j in &selected_faces {
        let mut id = [[0u8; 8]; 3];
        for (k, i) in verify.faces[j].iter().enumerate() {
            id[k].copy_from_slice(b.get(128 + 8 * i..136 + 8 * i)?);
        }
        id.sort_unstable();
        if bank.remove(&id) {
            recovered += 1;
        }
    }
    if recovered < source_faces {
        tracing::info!(
            part = name,
            source_faces,
            recovered,
            "Tern source validation declined"
        );
        return None;
    }
    let mut sum = vec![[0f32; 3]; layout.count];
    let mut n = 0;
    let mut steep = 0;
    let mut min_cos = 1f32;
    for &i in &selected_faces {
        let [a, b0, c] = verify.faces[i].map(|j| xyz[j]);
        let norm = codec::face(a, b0, c)?;
        if norm[2] <= 0. {
            tracing::info!(part = name, i, "Tern panel folded after quantization");
            return None;
        }
        min_cos = min_cos.min(norm[2]);
        if norm[2] < 0.40 {
            steep += 1;
        }
        // Narrow stitching faces must not dominate the reflection.
        let weight = area(a, b0, c).max(1e-10).sqrt();
        for j in verify.faces[i] {
            for k in 0..3 {
                sum[j][k] += norm[k] * weight
            }
        }
        n += 1;
    }
    for i in 0..layout.count {
        if counts[i] == 0 || xyz[i] == original[i] {
            continue;
        }
        let at = layout.plane + 4 * i;
        let w = super::fit::store_oct(sum[i], codec::num(b, at)?)?;
        b.get_mut(at..at + 4)?.copy_from_slice(&w.to_le_bytes());
    }
    tracing::info!(
        part = name,
        changed,
        peak,
        min_height,
        max_height,
        n,
        min_cos,
        recovered,
        steep,
        adjusted,
        blended,
        elapsed_us = start.elapsed().as_micros() as u64,
        "Tern authored panel"
    );
    Some((changed, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: usize = 7;
    const H: usize = 11;
    const SIDE: usize = W * H;
    const N: usize = 2 * SIDE;
    const F: usize = 4 * (W - 1) * (H - 1);
    fn fixture() -> (Vec<u8>, Vec<u8>, Skin) {
        let mut b = vec![0; 128 + N * 12];
        b[..2].copy_from_slice(&[0x42, 0x40]);
        b[8..12].copy_from_slice(&((((128 + 8 * N) as u32) << 7) | 0x21).to_le_bytes());
        for (j, x) in [
            -1f32,
            0.,
            0.,
            f32::from_bits(2),
            2. / 16777215.,
            3. / 16777215.,
            1. / 65535.,
        ]
        .into_iter()
        .enumerate()
        {
            b[96 + 4 * j..100 + 4 * j].copy_from_slice(&x.to_le_bytes());
        }
        let lay = Layout::new(&b).unwrap();
        let mut idx = vec![0; 48 + 4 * F + 2 * N];
        let word =
            |out: &mut [u8], j: usize, v: u32| out[j..j + 4].copy_from_slice(&v.to_le_bytes());
        word(&mut idx, 0, 0x80000002);
        word(&mut idx, 4, F as u32);
        word(&mut idx, 8, N as u32);
        word(&mut idx, 32, SIDE as u32);
        let mut src = Skin::default();
        let mut face = 0;
        for g in 0..2 {
            for j in 0..H {
                for x in 0..W {
                    let local = j * W + x;
                    let i = local + g * SIDE;
                    let p = [
                        (g as f32 - 1.) * 0.70 + x as f32 * 0.70 / 6.,
                        0.71 + j as f32 * 0.151,
                        0.52,
                    ];
                    b[128 + 8 * i..136 + 8 * i].copy_from_slice(&lay.encoded(p).unwrap());
                    word(&mut b, lay.plane + 4 * i, 0xbba80200);
                    let at = 44 + 4 * F + 2 * i;
                    idx[at..at + 2].copy_from_slice(&(i as u16).to_le_bytes());
                    if j + 1 < H && x + 1 < W {
                        for [a, b, c] in [
                            [local, local + 1, local + W],
                            [local + 1, local + 1 + W, local + W],
                        ] {
                            word(
                                &mut idx,
                                44 + face * 4,
                                ((g << 21) | (c << 14) | (b << 7) | a) as u32,
                            );
                            face += 1;
                        }
                    }
                }
            }
            let k = src.points.len();
            for j in 0..7 {
                for i in 0..5 {
                    let n = k + j * 5 + i;
                    src.points.push([
                        0.7 * (g as f32 - 1.) + 0.048 + i as f32 * 0.151,
                        0.836 + j as f32 * 0.205,
                        0.56 + (i.min(4 - i) as f32) * 0.024,
                    ]);
                    if i < 4 && j < 6 {
                        src.faces.extend([[n, n + 1, n + 6], [n, n + 6, n + 5]]);
                    }
                }
            }
        }
        (b, idx, src)
    }
    #[test]
    fn verified_coupe_into_two_disks() {
        let Ok(root) = std::env::var("TEST_ROOT") else {
            return;
        };
        let sha = std::env::var("TEST_SHA").unwrap();
        let key = std::env::var("TEST_KEY").unwrap();
        let s =
            super::super::tern::Surface::verified(std::path::Path::new(&root), &sha, &key).unwrap();
        let (mut b, idx, _) = fixture();
        let incoming = s.original.place(0.072).unwrap();
        let (_, out) = rebuild(&mut b, &idx, "checked", [N, F, N, 2], &incoming).unwrap();
        assert_ne!(out, idx);
    }
    #[test]
    fn both_sides_take_server_triangles_and_the_rim_is_fixed() {
        let (mut b, idx, src) = fixture();
        let old = b.clone();
        assert!(rebuild(&mut b, &idx, "counts", [N, F - 1, N, 2], &src).is_none());
        let (num, new) = rebuild(&mut b, &idx, "two", [N, F, N, 2], &src).unwrap();
        assert!(num > 55 && num < N);
        assert_eq!(new.len(), idx.len());
        assert_eq!(&new[..44], &idx[..44]);
        assert_eq!(&new[44 + 4 * F..], &idx[44 + 4 * F..]);
        let lay = Layout::new(&b).unwrap();
        let topo = Triangles::new(&new, N).unwrap();
        assert!(
            topo.faces
                .iter()
                .zip(Triangles::new(&idx, N).unwrap().faces)
                .filter(|(a, b)| **a != *b)
                .count()
                > 190
        );
        for i in 0..N {
            assert_eq!(codec::num(&b, lay.plane + 4 * i).unwrap() >> 20, 0xbba);
            if i % W == 0 || i % W == W - 1 || i % SIDE < W || i % SIDE >= SIDE - W {
                let before = lay.point(&old, i).unwrap();
                let after = lay.point(&b, i).unwrap();
                if before[0].abs() < 0.001 && (0.755..2.2).contains(&before[1]) {
                    let peer = if i < SIDE {
                        i + SIDE - W + 1
                    } else {
                        i - SIDE + W - 1
                    };
                    assert_eq!(after, lay.point(&b, peer).unwrap());
                    assert_eq!(after[..2], before[..2]);
                } else {
                    assert_eq!(after, before);
                }
            }
        }
        let count = topo
            .faces
            .iter()
            .filter(|f| {
                src.faces.iter().any(|s| {
                    f.iter().all(|&i| {
                        let p = lay.point(&b, i).unwrap();
                        s.iter().any(|&j| {
                            p.iter()
                                .zip(src.points[j])
                                .all(|(u, v)| (u - v).abs() < 0.00002)
                        })
                    })
                })
            })
            .count();
        eprintln!(
            "Source triangles independently recovered: {count}/{}",
            src.faces.len()
        );
        assert!(count >= 70);
    }
}
