//! A bounded triangulation of a single open sheet. The perimeter is fixed.
//! The donor's internal edges are discarded. Insert whole source faces
//! before filling any spare vertices. Vertex and face budgets are exact.
use super::{
    codec::V,
    source::{Skin, Tri, area, weights},
};
use std::collections::{BTreeMap, BTreeSet};
pub type Edge = (usize, usize);
const TINY: f64 = 1e-9;
pub fn edges([x, y, z]: Tri) -> [Edge; 3] {
    [(x, y), (y, z), (z, x)]
}
fn key(i: usize, j: usize) -> Edge {
    (i.min(j), i.max(j))
}
fn dist(a: V, b: V) -> f64 {
    (a[0] as f64 - b[0] as f64).powi(2) + (a[1] as f64 - b[1] as f64).powi(2)
}
fn middle(a: V, b: V) -> V {
    std::array::from_fn(|j| (a[j] + b[j]) * 0.5)
}
fn quality([a, b, c]: [V; 3]) -> f64 {
    area(a, b, c) / (dist(a, b) + dist(b, c) + dist(c, a)).max(TINY)
}
fn opp([a, b, c]: Tri, x: usize, y: usize) -> Option<usize> {
    [a, b, c].into_iter().find(|&i| i != x && i != y)
}
fn crosses(a: V, b: V, c: V, d: V) -> bool {
    area(a, b, c) * area(a, b, d) < -1e-17 && area(c, d, a) * area(c, d, b) < -1e-17
}
fn ears(mut a: Vec<usize>, points: &[V]) -> Option<Vec<Tri>> {
    if !(3..=128).contains(&a.len()) {
        return None;
    }
    // Ear clipping handles concave borders, including collinear edge samples.
    let mut result = Vec::with_capacity(a.len() - 2);
    while a.len() > 3 {
        let mut best = None;
        let mut q = 0.;
        for j in 0..a.len() {
            let f = [a[(j + a.len() - 1) % a.len()], a[j], a[(j + 1) % a.len()]];
            let tri = f.map(|i| points[i]);
            let score = quality(tri);
            if score <= q || area(tri[0], tri[1], tri[2]) <= TINY {
                continue;
            }
            if a.iter()
                .any(|i| !f.contains(i) && weights(points[*i], tri).is_some())
            {
                continue;
            }
            q = score;
            best = Some((j, f));
        }
        let (j, f) = best?;
        result.push(f);
        a.remove(j);
    }
    let end: Tri = a.try_into().ok()?;
    if quality(end.map(|i| points[i])) <= 0. {
        return None;
    }
    result.push(end);
    Some(result)
}
pub struct Patch {
    boundary: Vec<Edge>,
    pub v: Vec<V>,
    pub f: Vec<Tri>,
    pub ring: Vec<usize>,
    pub free: Vec<usize>,
    sources: Vec<Tri>,
    pinned: BTreeSet<Edge>,
    pub originals: usize,
    pub subdivisions: usize,
    pub covered: f64,
}
impl Patch {
    pub fn new(ids: &[usize], faces: &[Tri], points: &[V], totals: &[usize]) -> Option<Self> {
        if !(7..=128).contains(&ids.len()) {
            return None;
        }
        let mut rim = BTreeSet::new();
        let mut used = BTreeMap::new();
        for &id in ids {
            let f = *faces.get(id)?;
            for (x, y) in edges(f) {
                if !rim.remove(&(y, x)) && !rim.insert((x, y)) {
                    return None;
                }
                *used.entry(x).or_insert(0usize) += 1;
            }
        }
        let mut next = rim.iter().copied().collect::<BTreeMap<_, _>>();
        if next.len() != rim.len() || next.len() < 3 || next.len() > 125 {
            return None;
        }
        let (&start, _) = next.first_key_value()?;
        let mut ring = vec![start];
        let mut x = start;
        loop {
            x = next.remove(&x)?;
            if x == start {
                break;
            }
            ring.push(x);
        }
        if !next.is_empty() {
            return None;
        }
        for j in &ring {
            used.remove(j)?;
        }
        if used.is_empty()
            || used.iter().any(|(j, &n)| totals.get(*j) != Some(&n))
            || used.len() * 2 + ring.len() != ids.len() + 2
        {
            return None;
        }
        let free = used.into_keys().collect::<Vec<_>>();
        let v = ring
            .iter()
            .map(|&j| points.get(j).copied())
            .collect::<Option<Vec<_>>>()?;
        let mut p = Self {
            boundary: (0..ring.len()).map(|j| (j, (j + 1) % ring.len())).collect(),
            v,
            f: Vec::new(),
            ring,
            free,
            sources: vec![],
            pinned: BTreeSet::new(),
            originals: 0,
            subdivisions: 0,
            covered: 0.,
        };
        p.f = ears((0..p.ring.len()).collect(), &p.v)?;
        Some(p)
    }
    /// A meshlet can wrap a cut-out or split at a corner. Each complete
    /// fan has one local cycle even where the outer boundary has several.
    /// Remove only self-contained stars, preserving all directed borders.
    pub fn from_fans(ids: &[usize], faces: &[Tri], points: &[V], totals: &[usize]) -> Option<Self> {
        if !(7..=128).contains(&ids.len()) {
            return None;
        }
        let mut rim = BTreeSet::new();
        let mut used = BTreeMap::new();
        let mut work = Vec::with_capacity(ids.len());
        for &id in ids {
            let f = *faces.get(id)?;
            for (x, y) in edges(f) {
                if x >= points.len() || !rim.remove(&(y, x)) && !rim.insert((x, y)) {
                    return None;
                }
                *used.entry(x).or_insert(0usize) += 1;
            }
            work.push(f);
        }
        let boundary = rim
            .iter()
            .flat_map(|&(a, b)| [a, b])
            .collect::<BTreeSet<_>>();
        let mut free = Vec::new();
        for (&x, &n) in &used {
            if boundary.contains(&x) || totals.get(x) != Some(&n) {
                continue;
            }
            let mut next = BTreeMap::new();
            let mut nc = 0;
            for &f in work.iter().filter(|t| t.contains(&x)) {
                let (a, b) = edges(f).into_iter().find(|&(a, b)| a != x && b != x)?;
                nc += 1;
                if next.insert(a, b).is_some() {
                    return None;
                }
            }
            if nc < 3 {
                continue;
            }
            let start = *next.keys().next()?;
            let mut y = start;
            let mut ring = Vec::with_capacity(nc);
            loop {
                ring.push(y);
                y = next.remove(&y)?;
                if y == start {
                    break;
                }
            }
            if !next.is_empty() {
                continue;
            }
            let Some(fill) = ears(ring, points) else {
                continue;
            };
            work.retain(|t| !t.contains(&x));
            work.extend(fill);
            free.push(x);
        }
        if free.len() < 3 || work.len() + free.len() * 2 != ids.len() {
            return None;
        }
        for x in &free {
            used.remove(x)?;
        }
        let ring = used.into_keys().collect::<Vec<_>>();
        let local = |x| ring.binary_search(&x).ok();
        let mut boundary = Vec::new();
        for (x, y) in rim {
            boundary.push((local(x)?, local(y)?));
        }
        for f in &mut work {
            for x in f {
                *x = local(*x)?;
            }
        }
        let v = ring.iter().map(|&x| points[x]).collect();
        Some(Self {
            boundary,
            v,
            f: work,
            ring,
            free,
            sources: vec![],
            pinned: BTreeSet::new(),
            originals: 0,
            subdivisions: 0,
            covered: 0.,
        })
    }
    fn room(&self) -> usize {
        self.free.len() + self.ring.len() - self.v.len()
    }
    fn near(&self, x: V) -> Option<usize> {
        self.v.iter().position(|&p| dist(p, x) < 1e-13)
    }
    // Reject a source point very close to a boundary. That produces a
    // narrow triangle and a visible crease when the car deforms.
    fn inside(&self, p: V) -> bool {
        let mut winding = 0i32;
        for &(i, j) in &self.boundary {
            let (a, b) = (self.v[i], self.v[j]);
            let d = dist(a, b);
            if d <= TINY {
                return false;
            }
            let t = (((p[0] - a[0]) as f64 * (b[0] - a[0]) as f64
                + (p[1] - a[1]) as f64 * (b[1] - a[1]) as f64)
                / d)
                .clamp(0., 1.);
            let q = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t as f32);
            if dist(q, p) < 0.000025 {
                return false;
            }
            if a[1] <= p[1] && b[1] > p[1] && area(a, b, p) > 0. {
                winding += 1
            }
            if b[1] <= p[1] && a[1] > p[1] && area(a, b, p) < 0. {
                winding -= 1
            }
        }
        winding == 1
    }
    fn insert(&mut self, p: V) -> Option<usize> {
        if let Some(i) = self.near(p) {
            return Some(i);
        }
        if self.room() == 0 {
            return None;
        }
        let j = self.f.iter().position(|f| {
            edges(*f)
                .into_iter()
                .all(|(x, y)| area(self.v[x], self.v[y], p) > TINY)
        })?;
        let [a, b, c] = self.f[j];
        let i = self.v.len();
        self.v.push(p);
        self.f[j] = [a, b, i];
        self.f.extend([[b, c, i], [c, a, i]]);
        Some(i)
    }
    fn flipped(&self, x: usize, y: usize, l: usize, r: usize) -> Option<(Tri, Tri)> {
        let z = opp(self.f[l], x, y)?;
        let w = opp(self.f[r], x, y)?;
        if area(self.v[z], self.v[w], self.v[y]) <= TINY
            || area(self.v[w], self.v[z], self.v[x]) <= TINY
        {
            return None;
        }
        Some(([z, w, y], [w, z, x]))
    }
    /// Retain the incoming asset's diagonals when the local frame permits.
    fn force_edge(&mut self, a: usize, b: usize) -> bool {
        for _ in 0..self.f.len() {
            // Most edges already exist. An allocation and ordered map per
            // iteration cost more than a scan of at most 128 triangles.
            if self.f.iter().any(|f| f.contains(&a) && f.contains(&b)) {
                self.pinned.insert(key(a, b));
                return true;
            }
            let mut candidate = None;
            let mut best = (usize::MAX, usize::MAX);
            for (l, &f) in self.f.iter().enumerate() {
                for (x, y) in edges(f) {
                    if x >= y
                        || (x, y) >= best
                        || !crosses(self.v[a], self.v[b], self.v[x], self.v[y])
                        || self.pinned.contains(&(x, y))
                    {
                        continue;
                    }
                    let Some(r) = self.f.iter().position(|&t| edges(t).contains(&(y, x))) else {
                        continue;
                    };
                    let Some((u, v)) = self.flipped(x, y, l, r) else {
                        continue;
                    };
                    if crosses(self.v[a], self.v[b], self.v[u[0]], self.v[u[1]]) {
                        continue;
                    }
                    best = (x, y);
                    candidate = Some((l, r, u, v));
                }
            }
            let Some((l, r, u, v)) = candidate else {
                return false;
            };
            self.f[l] = u;
            self.f[r] = v;
        }
        false
    }
    fn improve(&mut self) {
        // Group-local indices are seven bits. Iterate the same directed
        // edges in lexicographic order without rebuilding a tree per sweep.
        let n = self.v.len();
        if n > 128 || self.f.len() > 128 {
            return;
        }
        let mut table = vec![u8::MAX; n * n];
        for _ in 0..16 {
            let mut order = [0u128; 128];
            let mut edited = [false; 128];
            let mut change = false;
            table.fill(u8::MAX);
            for (i, &t) in self.f.iter().enumerate() {
                for (x, y) in edges(t) {
                    table[x * n + y] = i as u8;
                    if x < y {
                        order[x] |= 1u128 << y;
                    }
                }
            }
            for (x, mut bits) in order.into_iter().enumerate().take(n) {
                while bits != 0 {
                    let y = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let l = table[x * n + y] as usize;
                    let r = table[y * n + x] as usize;
                    if r == u8::MAX as usize
                        || edited[l]
                        || edited[r]
                        || self.pinned.contains(&(x, y))
                    {
                        continue;
                    }
                    let Some((a, b)) = self.flipped(x, y, l, r) else {
                        continue;
                    };
                    let q = |t: Tri| quality(t.map(|i| self.v[i]));
                    if q(a).min(q(b)) > q(self.f[l]).min(q(self.f[r])) + 1e-9 {
                        self.f[l] = a;
                        self.f[r] = b;
                        edited[l] = true;
                        edited[r] = true;
                        change = true;
                    }
                }
            }
            if !change {
                break;
            }
        }
    }
    fn source(&mut self, tri: [V; 3], level: usize) -> bool {
        let needed = tri.iter().filter(|&&p| self.near(p).is_none()).count();
        if needed > self.room()
            || tri
                .iter()
                .any(|&p| self.near(p).is_none() && self.v.iter().any(|&q| dist(p, q) < 0.000009))
        {
            return false;
        }
        let mut face = [0; 3];
        let save = (self.v.len(), self.f.clone(), self.pinned.clone());
        for (j, p) in tri.into_iter().enumerate() {
            let Some(i) = self.insert(p) else {
                self.v.truncate(save.0);
                self.f = save.1;
                return false;
            };
            face[j] = i;
        }
        let exact = |t: Tri| t.iter().all(|x| face.contains(x));
        if edges(face).into_iter().all(|(a, b)| self.force_edge(a, b))
            && self.f.iter().copied().any(exact)
        {
            self.sources.push(face);
            if level == 0 {
                self.originals += 1
            } else {
                self.subdivisions += 1
            }
            self.covered += 0.5 * area(tri[0], tri[1], tri[2]);
            true
        } else {
            self.v.truncate(save.0);
            self.f = save.1;
            self.pinned = save.2;
            false
        }
    }
    /// Use original faces first. One midpoint refinement supplies smaller
    /// triangles for tapered cells near the silhouette.
    pub fn fill(&mut self, src: &Skin) -> Option<()> {
        let mut lo = [f32::INFINITY; 2];
        let mut hi = [f32::NEG_INFINITY; 2];
        for p in &self.v {
            for j in 0..2 {
                lo[j] = lo[j].min(p[j]);
                hi[j] = hi[j].max(p[j]);
            }
        }
        let mut queue = Vec::new();
        for face in &src.faces {
            let t = face.map(|j| src.points[j]);
            if (0..2).any(|j| t.iter().all(|a| a[j] < lo[j]) || t.iter().all(|a| a[j] > hi[j])) {
                continue;
            }
            queue.push(t)
        }
        for level in 0..=2 {
            if self.room() < 3 {
                break;
            }
            let mut missed = vec![];
            queue.sort_by(|[a, b, c], [u, v, w]| area(*u, *v, *w).total_cmp(&area(*a, *b, *c)));
            for t in queue {
                if self.room() == 0 {
                    break;
                }
                let [a, b, c] = t;
                if area(a, b, c) < 0.00009 || quality(t) < 0.022 {
                    continue;
                }
                if t.iter().all(|&p| self.inside(p)) && self.source(t, level) {
                    continue;
                }
                if level == 2 {
                    continue;
                }
                let (d, e, f) = (middle(a, b), middle(b, c), middle(c, a));
                for t in [[a, d, f], [d, b, e], [f, e, c], [d, e, f]] {
                    if (0..2)
                        .all(|j| t.iter().any(|a| a[j] > lo[j]) && t.iter().any(|a| a[j] < hi[j]))
                    {
                        missed.push(t)
                    }
                }
            }
            queue = missed;
        }
        self.improve();
        while self.room() != 0 {
            let mut order = self.f.clone();
            order.sort_by(|a, b| {
                let size = |t: Tri| {
                    let [x, y, z] = t.map(|i| self.v[i]);
                    area(x, y, z)
                };
                size(*b).total_cmp(&size(*a))
            });
            let mut ok = false;
            for face in order {
                if self
                    .sources
                    .iter()
                    .any(|s| s.iter().all(|e| face.contains(e)))
                {
                    continue;
                }
                let [a, b, c] = face.map(|j| self.v[j]);
                let q = std::array::from_fn(|k| (a[k] + b[k] + c[k]) / 3.);
                // A border strip can lie beyond the source projection.
                // Only the seam uses a barycentric transition in that case.
                let x = src.at(q).unwrap_or(q);
                if self.inside(x) && self.insert(x).is_some() {
                    ok = true;
                    break;
                }
            }
            if !ok {
                return None;
            }
            self.improve();
        }
        if self
            .sources
            .iter()
            .any(|s| !self.f.iter().any(|t| t.iter().all(|v| s.contains(v))))
        {
            return None;
        }
        Some(())
    }
    pub fn anchors(&self) -> BTreeSet<usize> {
        self.sources.iter().flatten().copied().collect()
    }
    pub fn vertex_map(&self, points: &[V]) -> Vec<usize> {
        // Assign movable slots to the closest source positions to keep
        // donor vertex attributes local. The geometry still comes from src.
        let mut map = self.ring.clone();
        let mut free = self.free.clone();
        for &p in &self.v[self.ring.len()..] {
            if let Some((i, _)) = free
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| dist(points[**a], p).total_cmp(&dist(points[**b], p)))
            {
                map.push(free.swap_remove(i));
            }
        }
        for _ in 0..8 {
            let mut changed = false;
            for i in self.ring.len()..map.len() {
                for j in i + 1..map.len() {
                    let (a, b) = (points[map[i]], points[map[j]]);
                    if dist(self.v[i], a) + dist(self.v[j], b)
                        > dist(self.v[i], b) + dist(self.v[j], a) + 1e-9
                    {
                        map.swap(i, j);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        map
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn open_square_keeps_inner_and_outer_perimeters() {
        // A 5 x 5 sheet with one complete cell removed.
        let points = (0..25)
            .map(|i| [(i % 5) as f32, (i / 5) as f32, 0.6])
            .collect::<Vec<_>>();
        let mut faces = Vec::new();
        for y in 0..4 {
            for x in 0..4 {
                let a = 5 * y + x;
                if a != 6 {
                    faces.extend([[a, a + 1, a + 6], [a + 6, a + 5, a]]);
                }
            }
        }
        let mut totals = vec![0; 25];
        for &j in faces.iter().flatten() {
            totals[j] += 1;
        }
        let ids = (0..faces.len()).collect::<Vec<_>>();
        assert!(Patch::new(&ids, &faces, &points, &totals).is_none());
        let mut patch = Patch::from_fans(&ids, &faces, &points, &totals).unwrap();
        assert!(!patch.inside([1.3, 1.6, 0.55]));
        assert!(patch.inside([2.5, 1.5, 0.55]));
        let src = Skin {
            points: vec![[2.2, 0.6, 0.66], [3.25, 0.6, 0.63], [2.2, 1.4, 0.62]],
            faces: vec![[0, 1, 2]],
        };
        patch.fill(&src).unwrap();
        assert_eq!(patch.originals, 1);
        assert_eq!(patch.f.len(), faces.len());
        assert_eq!(patch.v.len(), points.len());
        let map = patch.vertex_map(&points);
        let perimeter = |faces: &[Tri]| {
            let mut out = BTreeSet::new();
            for &t in faces {
                for (a, b) in edges(t) {
                    if !out.remove(&(b, a)) {
                        assert!(out.insert((a, b)));
                    }
                }
            }
            out
        };
        assert_eq!(
            perimeter(&faces),
            perimeter(
                &patch
                    .f
                    .iter()
                    .map(|t| t.map(|i| map[i]))
                    .collect::<Vec<_>>()
            )
        );
    }
    #[test]
    fn retained_incoming_diagonal_and_fixed_rim() {
        let p = vec![
            [0., 0., 0.5],
            [1., 0., 0.5],
            [1., 1., 0.5],
            [0., 1., 0.5],
            [0.2, 0.4, 0.5],
            [0.5, 0.15, 0.5],
            [0.4, 0.7, 0.5],
            [0.87, 0.45, 0.5],
        ];
        let f = vec![
            [0, 1, 5],
            [1, 7, 5],
            [7, 1, 2],
            [7, 2, 6],
            [6, 2, 3],
            [3, 4, 6],
            [3, 0, 4],
            [0, 5, 4],
            [4, 5, 6],
            [5, 7, 6],
        ];
        let mut totals = vec![0usize; p.len()];
        for &i in f.iter().flatten() {
            totals[i] += 1
        }
        let mut out = Patch::new(&(0..10).collect::<Vec<_>>(), &f, &p, &totals).unwrap();
        let src = Skin {
            points: vec![
                [0.12, 0.18, 0.6],
                [0.79, 0.14, 0.6],
                [0.82, 0.85, 0.6],
                [0.18, 0.73, 0.6],
            ],
            faces: vec![[0, 1, 2], [0, 2, 3]],
        };
        out.fill(&src).unwrap();
        assert_eq!(out.f.len(), 10);
        assert_eq!(out.v.len(), 8);
        assert_eq!(out.originals, 2);
        assert_eq!(out.ring, [0, 1, 2, 3]);
        assert_eq!(out.v[0..4], p[0..4]);
        assert!(
            out.f
                .iter()
                .all(|&[a, b, c]| area(out.v[a], out.v[b], out.v[c]) > 0.)
        );
        let mut ids = out.vertex_map(&p);
        ids.sort_unstable();
        assert_eq!(ids, (0..8).collect::<Vec<_>>());
        totals[5] += 1;
        assert!(Patch::new(&(0..10).collect::<Vec<_>>(), &f, &p, &totals).is_none());
    }
}
