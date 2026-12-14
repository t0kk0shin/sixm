//! Retriangulate a connected set of faces inside one cluster. Retain the
//! directed perimeter and reuse only slots owned entirely by this patch.
use super::{Fitter, Point as V, Triangle as Tri, area, weights};
use std::collections::{BTreeMap, BTreeSet};

type Edge = (usize, usize);
const TINY: f64 = 1e-9;
pub(super) fn edges([x, y, z]: Tri) -> [Edge; 3] {
    [(x, y), (y, z), (z, x)]
}
fn key(i: usize, j: usize) -> Edge {
    (i.min(j), i.max(j))
}
fn distance_sq(a: V, b: V) -> f64 {
    (a[0] as f64 - b[0] as f64).powi(2) + (a[1] as f64 - b[1] as f64).powi(2)
}
fn middle(a: V, b: V) -> V {
    std::array::from_fn(|j| (a[j] + b[j]) * 0.5)
}
fn quality([a, b, c]: [V; 3]) -> f64 {
    area(a, b, c) / (distance_sq(a, b) + distance_sq(b, c) + distance_sq(c, a)).max(TINY)
}
fn opposite([a, b, c]: Tri, x: usize, y: usize) -> Option<usize> {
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
/// One closed cycle, including the implicit edge back to the first point.
fn cycle(edges: impl Iterator<Item = Edge>) -> Option<Vec<usize>> {
    let mut next = BTreeMap::new();
    for (a, b) in edges {
        if next.insert(a, b).is_some() {
            return None;
        }
    }
    let mut x = *next.keys().next()?;
    let mut ring = Vec::with_capacity(next.len());
    loop {
        ring.push(x);
        x = next.remove(&x)?;
        if x == ring[0] {
            break;
        }
    }
    (next.is_empty() && ring.len() >= 3).then_some(ring)
}

#[derive(Default)]
pub(super) struct Patch {
    boundary: Vec<Edge>,
    pub v: Vec<V>,
    pub f: Vec<Tri>,
    pub ring: Vec<usize>,
    pub free: Vec<usize>,
    sources: Vec<Tri>,
    pinned: BTreeSet<Edge>,
    pub originals: usize,
}

impl Patch {
    pub fn new(ids: &[usize], faces: &[Tri], points: &[V], totals: &[usize]) -> Option<Self> {
        if !(7..=128).contains(&ids.len()) {
            return None;
        }
        let mut rim = BTreeSet::new();
        let mut used = BTreeMap::new();
        for &id in ids {
            for (x, y) in edges(faces[id]) {
                if !rim.remove(&(y, x)) && !rim.insert((x, y)) {
                    return None;
                }
                *used.entry(x).or_insert(0usize) += 1;
            }
        }
        let interior = |i: &usize| !rim.iter().any(|&(a, b)| a == *i || b == *i);
        let mut free = used
            .keys()
            .copied()
            .filter(interior)
            .filter(|x| used[x] == totals[*x])
            .collect::<Vec<_>>();
        if free.is_empty() {
            return None;
        }
        if let Some(ring) = cycle(rim.iter().copied())
            && free.len() + ring.len() == used.len()
            && free.len() * 2 + ring.len() == ids.len() + 2
        {
            let v = ring.iter().map(|&j| points[j]).collect::<Vec<_>>();
            if let Some(f) = ears((0..ring.len()).collect(), &v) {
                let boundary = (0..ring.len()).map(|i| (i, (i + 1) % ring.len())).collect();
                return Some(Self {
                    boundary,
                    ring,
                    v,
                    f,
                    free,
                    ..Self::default()
                });
            }
        }

        // A cut-out may leave several rings. Remove complete interior fans
        // one at a time, retriangulating just the resulting hole each time.
        let mut f = ids.iter().map(|&i| faces[i]).collect::<Vec<_>>();
        free.retain(|x| {
            let around = f
                .iter()
                .filter(|t| t.contains(x))
                .flat_map(|&t| edges(t))
                .filter(|(a, b)| a != x && b != x);
            let Some(fill) = cycle(around).and_then(|ring| ears(ring, points)) else {
                return false;
            };
            f.retain(|t| !t.contains(x));
            f.extend(fill);
            used.remove(x);
            true
        });
        if free.len() < 3 || f.len() + free.len() * 2 != ids.len() {
            return None;
        }
        let ring = used.into_keys().collect::<Vec<_>>();
        let local = |i| ring.binary_search(&i).ok();
        let mut boundary = Vec::new();
        for (a, b) in rim {
            boundary.push((local(a)?, local(b)?));
        }
        for i in f.iter_mut().flatten() {
            *i = local(*i)?;
        }
        let v = ring.iter().map(|&j| points[j]).collect();
        Some(Self {
            boundary,
            v,
            f,
            ring,
            free,
            ..Self::default()
        })
    }

    pub fn has_source(&self) -> bool {
        !self.sources.is_empty()
    }

    fn room(&self) -> usize {
        self.free.len() + self.ring.len() - self.v.len()
    }

    fn near(&self, x: V) -> Option<usize> {
        self.v.iter().position(|&p| distance_sq(p, x) < 1e-13)
    }
    // Reject a source point very close to a boundary. That produces a
    // narrow triangle and a visible crease when the car deforms.
    fn inside(&self, p: V) -> bool {
        let mut winding = 0i32;
        for &(i, j) in &self.boundary {
            let (a, b) = (self.v[i], self.v[j]);
            let d = distance_sq(a, b);
            if d <= TINY {
                return false;
            }
            let t = (((p[0] - a[0]) as f64 * (b[0] - a[0]) as f64
                + (p[1] - a[1]) as f64 * (b[1] - a[1]) as f64)
                / d)
                .clamp(0., 1.);
            let q = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t as f32);
            if distance_sq(q, p) < 0.000025 {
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
        let z = opposite(self.f[l], x, y)?;
        let w = opposite(self.f[r], x, y)?;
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

    /// Flip an unpinned diagonal only if the worse of its two faces improves.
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
            || tri.iter().any(|&p| {
                self.near(p).is_none() && self.v.iter().any(|&q| distance_sq(p, q) < 0.000009)
            })
        {
            return false;
        }
        let mut face = [0; 3];
        // A failed diagonal must leave no points, faces or pins behind.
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
            }
            true
        } else {
            self.v.truncate(save.0);
            self.f = save.1;
            self.pinned = save.2;
            false
        }
    }

    /// Use original faces first. Midpoint refinement supplies smaller
    /// triangles for tapered cells near the silhouette.
    pub fn fill(&mut self, src: &Fitter) -> Option<()> {
        let mut lo = [f32::INFINITY; 2];
        let mut hi = [f32::NEG_INFINITY; 2];
        for p in &self.v {
            for j in 0..2 {
                lo[j] = lo[j].min(p[j]);
                hi[j] = hi[j].max(p[j]);
            }
        }
        let mut queue = Vec::new();
        for &t in &src.faces {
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
                // Only XY determines the triangulation. The caller assigns seam heights.
                if self.inside(q) && self.insert(q).is_some() {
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
            if let Some((i, _)) = free.iter().enumerate().min_by(|(_, a), (_, b)| {
                distance_sq(points[**a], p).total_cmp(&distance_sq(points[**b], p))
            }) {
                map.push(free.swap_remove(i));
            }
        }
        for _ in 0..8 {
            let mut changed = false;
            for i in self.ring.len()..map.len() {
                for j in i + 1..map.len() {
                    let (a, b) = (points[map[i]], points[map[j]]);
                    if distance_sq(self.v[i], a) + distance_sq(self.v[j], b)
                        > distance_sq(self.v[i], b) + distance_sq(self.v[j], a) + 1e-9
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
