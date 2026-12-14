//! Blend the transition triangles without touching authored vertices or
//! the donor perimeter. All operations are scalar height corrections. The
//! projected arrangement and each retained Tern triangle are invariant.
use super::{codec::V, source::Tri};
#[derive(Clone, Copy)]
struct Face {
    ids: Tri,
    dx: [f64; 3],
    dy: [f64; 3],
}
impl Face {
    fn new(ids: Tri, p: &[V]) -> Option<Self> {
        let [a, b, c] = ids.map(|i| p[i].map(f64::from));
        let d = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if d <= 1e-10 {
            return None;
        }
        let dx = [b[1] - c[1], c[1] - a[1], a[1] - b[1]].map(|s| s / d);
        let dy = [c[0] - b[0], a[0] - c[0], b[0] - a[0]].map(|s| s / d);
        Some(Self { ids, dx, dy })
    }
    fn limit(&self, z: &mut [f64], free: &[bool], reference: &[V]) {
        let h = self.ids.map(|i| z[i]);
        let dot = |a: [f64; 3]| a[0] * h[0] + a[1] * h[1] + a[2] * h[2];
        let (x, y) = (dot(self.dx), dot(self.dy));
        if x * x + y * y <= 0.64 {
            return;
        }
        let slope = x.hypot(y);
        let mut grad = [0f64; 3];
        for (j, &i) in self.ids.iter().enumerate() {
            if free[i] {
                grad[j] = (x * self.dx[j] + y * self.dy[j]) / slope;
            }
        }
        let l2 = grad.into_iter().map(|v| v * v).sum::<f64>();
        if l2 < 1e-9 {
            return;
        }
        let k = 0.62 * (slope - 0.80) / l2;
        for (j, &i) in self.ids.iter().enumerate() {
            if free[i] {
                let want = reference[i][2] as f64;
                z[i] = (z[i] - (k * grad[j]).clamp(-0.015, 0.015)).clamp(want - 0.10, want + 0.10);
            }
        }
    }
}
pub(super) fn relax(
    p: &mut [V],
    triangles: impl Iterator<Item = Tri>,
    free: &[bool],
) -> Option<usize> {
    if p.len() != free.len() {
        return None;
    }
    let mut parts = Vec::new();
    let mut edges = Vec::new();
    for f in triangles {
        if !f.iter().any(|&j| free[j]) {
            continue;
        }
        let Some(face) = Face::new(f, p) else {
            continue;
        };
        parts.push(face);
        for (a, b) in super::patch::edges(f) {
            edges.push((a.min(b), a.max(b)));
        }
    }
    edges.sort_unstable();
    edges.dedup();
    let weighted = edges
        .iter()
        .map(|&(a, b)| {
            let d = (p[a][0] - p[b][0]).hypot(p[a][1] - p[b][1]);
            (a, b, (d as f64).max(0.002).recip())
        })
        .collect::<Vec<_>>();
    let mut active = edges
        .into_iter()
        .flat_map(|(a, b)| [a, b])
        .filter(|&j| free[j])
        .collect::<Vec<_>>();
    active.sort_unstable();
    active.dedup();
    let mut z = p.iter().map(|v| v[2] as f64).collect::<Vec<_>>();
    let mut votes = vec![[0f64; 2]; p.len()];
    for iter in 0..24 {
        if iter < 12 {
            for &v in &active {
                votes[v] = [0., 0.];
            }
            for &(x, y, w) in &weighted {
                for (i, j) in [(x, y), (y, x)] {
                    if free[i] {
                        votes[i][0] += z[j] * w;
                        votes[i][1] += w;
                    }
                }
            }
            for &i in &active {
                let base = p[i][2] as f64;
                let [value, mass] = votes[i];
                if mass > 0. {
                    z[i] = (z[i] * 0.31 + 0.62 * value / mass + base * 0.07)
                        .clamp(base - 0.09, base + 0.09);
                }
            }
        }
        for t in &parts {
            t.limit(&mut z, free, p)
        }
        for t in parts.iter().rev() {
            t.limit(&mut z, free, p)
        }
    }
    let mut changed = 0;
    for &i in &active {
        if !z[i].is_finite() {
            return None;
        }
        let next = z[i].clamp(0.33, 0.705) as f32;
        if (p[i][2] - next).abs() > 1e-5 {
            p[i][2] = next;
            changed += 1;
        }
    }
    Some(changed)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_sliver_relaxes_without_moving_the_fixed_rim() {
        let mut p = [
            [0., 0., 0.51],
            [1., 0., 0.51],
            [1., 1., 0.53],
            [0., 1., 0.53],
            [0.6, 0.005, 0.6],
        ];
        let edges = p;
        let t = [[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]];
        assert_eq!(
            relax(&mut p, t.into_iter(), &[false, false, false, false, true]),
            Some(1)
        );
        assert_eq!(p[..4], edges[..4]);
        assert_eq!(p[4][..2], edges[4][..2]);
        assert!((p[4][2] - 0.51).abs() < 0.005);
        let fitted = p;
        assert_eq!(relax(&mut p, t.into_iter(), &[false; 5]), Some(0));
        assert_eq!(p, fitted);
    }
}
