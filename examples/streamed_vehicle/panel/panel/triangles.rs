//! Bounded, little-endian vehicle mesh readers. Data stays in the loader.
use super::codec::{self, Grid, V, num};
#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub count: usize,
    pub plane: usize,
    pub grid: Grid,
    pub order: u32,
}
impl Layout {
    pub fn new(bytes: &[u8]) -> Option<Self> {
        let grid = Grid::new(bytes)?;
        let order = num(bytes, 0x6c)?;
        if order > 2 {
            return None;
        }
        let word = num(bytes, 8)?;
        if word & 127 != 0x21 {
            return None;
        }
        let plane = (word >> 7) as usize;
        if plane < 152 || plane > bytes.len() || !(plane - 128).is_multiple_of(8) {
            return None;
        }
        let count = (plane - 128) / 8;
        if count > 65535 || plane + count * 4 > bytes.len() {
            return None;
        }
        Some(Self {
            count,
            plane,
            grid,
            order,
        })
    }
    fn from_grid(&self, [a, b, c]: V) -> V {
        match self.order {
            0 => [a, b, c],
            1 => [b, a, c],
            _ => [c, b, a],
        }
    }
    pub fn point(&self, bytes: &[u8], i: usize) -> Option<V> {
        if i >= self.count {
            return None;
        }
        Some(self.from_grid(self.grid.get(bytes, i)?))
    }
    pub fn extent(&self) -> (V, V) {
        (
            self.from_grid(self.grid.low),
            self.from_grid(self.grid.high()),
        )
    }
    pub fn encoded(&self, p: V) -> Option<[u8; 8]> {
        self.grid.quantize(self.from_grid(p))
    }
    pub fn projected(&self, p: V) -> Option<V> {
        let word = u64::from_le_bytes(self.encoded(p)?);
        Some(self.from_grid(self.grid.point(codec::unpack(word))))
    }
    pub fn normal(&self, bytes: &[u8], i: usize) -> Option<V> {
        if i >= self.count {
            return None;
        }
        Some(codec::oct(num(bytes, self.plane + 4 * i)?))
    }
}
// Ranges of a cluster's triangles and entries in the reference list.
#[derive(Clone, Copy, Debug)]
pub struct Group {
    pub base: usize,
    pub end: usize,
    pub first: usize,
    pub last: usize,
}
pub struct Triangles {
    pub at: usize,
    pub faces: Vec<[usize; 3]>,
    pub groups: Vec<Group>,
    pub references: Vec<usize>,
}
impl Triangles {
    pub fn new(idx: &[u8], points: usize) -> Option<Self> {
        let groups = (num(idx, 0)? & 0x1ffff) as usize;
        let n = num(idx, 4)? as usize;
        let k = num(idx, 8)? as usize;
        if !(1..=2048).contains(&groups)
            || n < groups
            || n > groups * 128
            || k < points
            || k > groups * 128
            || points < 3
            || points > 65535
        {
            return None;
        }
        let at = 12 + groups * 16;
        let table = at + 4 * n;
        let end = table + 2 * k;
        let span = idx.get(table..end)?;
        let mut touched = vec![false; points];
        let references = span
            .chunks_exact(2)
            .map(|w| {
                let p = u16::from_le_bytes([w[0], w[1]]) as usize;
                *touched.get_mut(p)? = true;
                Some(p)
            })
            .collect::<Option<Vec<_>>>()?;
        if touched.contains(&false) {
            return None;
        }
        let mut records: Vec<Group> = Vec::with_capacity(groups);
        for packet in idx.get(12..at)?.chunks_exact(16) {
            let base = u16::from_le_bytes([packet[4], packet[5]]) as usize
                + if packet[1] & 64 != 0 { 65536 } else { 0 };
            if base >= k || (records.is_empty() && base != 0) {
                return None;
            }
            if let Some(prev) = records.last_mut() {
                if base <= prev.base || base - prev.base > 128 {
                    return None;
                }
                prev.end = base;
            }
            records.push(Group {
                base,
                end: k,
                first: n,
                last: 0,
            });
        }
        let mut faces = Vec::with_capacity(n);
        let mut previous = 0;
        for word in idx.get(at..table)?.chunks_exact(4) {
            let code = u32::from_le_bytes(word.try_into().ok()?) as usize;
            let gi = code >> 21;
            let gr = records.get_mut(gi)?;
            if gi < previous || gi > previous + 1 {
                return None;
            }
            previous = gi;
            gr.first = gr.first.min(faces.len());
            gr.last = faces.len() + 1;
            let refs = references.get(gr.base..gr.end)?;
            let mut tri = [0usize; 3];
            for (j, corner) in tri.iter_mut().enumerate() {
                *corner = *refs.get((code >> (j * 7)) & 127)?;
            }
            faces.push(tri);
        }
        if records
            .iter()
            .any(|g| g.first >= g.last || g.last - g.first > 128 || g.end - g.base > 128)
        {
            return None;
        }
        Some(Self {
            at,
            faces,
            groups: records,
            references,
        })
    }
}
pub fn audit(b: &[u8], idx: &[u8], name: &str) -> Option<()> {
    let layout = Layout::new(b)?;
    let m = Triangles::new(idx, layout.count)?;
    let xyz = (0..layout.count)
        .map(|i| layout.point(b, i))
        .collect::<Option<Vec<_>>>()?;
    let normals = (0..layout.count)
        .map(|i| layout.normal(b, i))
        .collect::<Option<Vec<_>>>()?;
    let mut signed = 0.;
    let mut abs = 0.;
    let mut used = 0;
    let mut hood = 0;
    let mut outside = 0;
    let mut groups = Vec::new();
    let mut good = 0;
    let mut reverse = 0;
    for (gi, g) in m.groups.iter().enumerate() {
        let mut inside = 0;
        let mut perim = 0;
        let mut upward = 0;
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for &[x, y, z] in &m.faces[g.first..g.last] {
            let Some(n) = codec::face(xyz[x], xyz[y], xyz[z]) else {
                continue;
            };
            let a = codec::dot(n, normals[x]);
            let d = codec::dot(n, normals[y]);
            let e = codec::dot(n, normals[z]);
            let w = (a + d + e) / 3.;
            signed += w;
            abs += w.abs();
            used += 1;
            good += usize::from(w > 0.75);
            reverse += usize::from(w < -0.75);
            let mut hits = 0;
            for j in [x, y, z] {
                let v = xyz[j];
                for i in 0..3 {
                    lo[i] = lo[i].min(v[i]);
                    hi[i] = hi[i].max(v[i]);
                }
                if v[0].abs() <= 0.79
                    && (0.68..=2.11).contains(&v[1])
                    && (0.42..=0.64).contains(&v[2])
                {
                    hits += 1;
                }
            }
            if hits == 3 {
                inside += 1;
                if normals[x][2] > 0.72 && normals[y][2] > 0.72 && normals[z][2] > 0.72 {
                    upward += 1;
                }
            } else if hits != 0 {
                perim += 1;
            }
        }
        hood += inside;
        outside += perim;
        if inside >= 3 {
            let range = |a: V| a.map(|x| (x * 100.).round() as i32);
            groups.push(format!(
                "{gi}:{inside}/{upward}/{perim}/{}/{}{:?}{:?}",
                g.last - g.first,
                g.end - g.base,
                range(lo),
                range(hi)
            ));
        }
    }
    if used == 0 {
        return None;
    }
    tracing::info!(name=%name,order=layout.order,n=layout.count,clusters=m.groups.len(),triangles=m.faces.len(),used,alignment=abs/used as f32,sign=signed/used as f32,good,reverse,hood,outside,"mesh audit");
    if !groups.is_empty() {
        tracing::info!(name=%name,groups=%groups.join(" "),"hood clusters");
    }
    Some(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn face_indices_are_local_to_each_group() {
        let mut t = vec![0u8; 80];
        for (i, n) in [2u32, 2, 6].into_iter().enumerate() {
            t[4 * i..4 * i + 4].copy_from_slice(&n.to_le_bytes());
        }
        t[32] = 3;
        t[44..48].copy_from_slice(&0x8080u32.to_le_bytes());
        t[48..52].copy_from_slice(&0x208080u32.to_le_bytes());
        t[52..64].copy_from_slice(&[3, 0, 1, 0, 2, 0, 0, 0, 3, 0, 1, 0]);
        let m = Triangles::new(&t, 4).unwrap();
        assert_eq!(m.faces, [[3, 1, 2], [0, 3, 1]]);
        for end in 0..64 {
            assert!(Triangles::new(&t[..end], 4).is_none());
        }
        t[48] = 4;
        assert!(Triangles::new(&t, 4).is_none());
    }
    #[test]
    fn all_axis_orders() {
        for order in 0..3u32 {
            let mut b = vec![0u8; 164];
            b[0..2].copy_from_slice(&[0x42, 0x40]);
            b[8..12].copy_from_slice(&((152u32 << 7) | 0x21).to_le_bytes());
            b[108..112].copy_from_slice(&order.to_le_bytes());
            for j in 0..3 {
                b[112 + j * 4..116 + j * 4].copy_from_slice(&0.25f32.to_le_bytes());
            }
            let desc = Layout::new(&b).unwrap();
            let p = [1., 2., 3.];
            let val = desc.encoded(p).unwrap();
            b[128..136].copy_from_slice(&val);
            assert_eq!(desc.point(&b, 0), Some(p));
            assert_eq!(desc.point(&b, 3), None);
            let known = [[12, 8, 4], [12, 4, 8], [4, 8, 12]];
            let unpack = super::codec::unpack(u64::from_le_bytes(val));
            assert_eq!(
                unpack,
                [
                    known[order as usize][2],
                    known[order as usize][1],
                    known[order as usize][0]
                ]
            );
        }
    }
}
