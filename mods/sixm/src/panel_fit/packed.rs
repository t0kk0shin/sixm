//! The packed hood layout. Positions, paint and normals have separate planes.
//! Each triangle addresses only the reference list of its own cluster.
use super::{Point, Triangle};

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

const MAX: [u32; 3] = [0xffffff, 0xffffff, 0xffff];

pub(super) struct Layout {
    low: Point,
    step: Point,
    normals: usize,
    paint: Vec<usize>,
    pub count: usize,
}

impl Layout {
    pub fn read(data: &[u8]) -> Option<Self> {
        if data.len() > 4 << 20 || !data.starts_with(&[0x42, 0x40]) || word(data, 0x6c)? != 2 {
            return None;
        }
        let field = word(data, 8)? as usize;
        let normals = field >> 7;
        let span = normals.checked_sub(128)?;
        let count = span / 8;
        if field & 127 != 0x21
            || span % 8 != 0
            || !(3..=65535).contains(&count)
            || normals + 4 * count > data.len()
        {
            return None;
        }
        let mut low = [0.; 3];
        let mut step = [0.; 3];
        for i in 0..3 {
            low[i] = f32::from_bits(word(data, 0x60 + 4 * i)?);
            step[i] = f32::from_bits(word(data, 0x70 + 4 * i)?);
            if !low[i].is_finite() || !(step[i] > 0. && step[i] < 1.) {
                return None;
            }
        }
        // Reject overlapping planes before reprojecting any paint coordinates.
        let mut planes = vec![];
        for i in (4..0x5c).step_by(4) {
            let code = word(data, i)? as usize;
            let at = code >> 7;
            if matches!(i, 12 | 16 | 56 | 60) && code != 0 && !(normals..data.len()).contains(&at) {
                return None;
            }
            if at > 128 && at < data.len() {
                planes.push((at, i, code & 127));
            }
        }
        planes.sort_unstable();
        let mut paint = vec![];
        for (j, &(at, field, kind)) in planes.iter().enumerate() {
            if !matches!(field, 8 | 12 | 16 | 56 | 60) {
                continue;
            }
            let end = planes.get(j + 1).map_or(data.len(), |p| p.0);
            if at + count * 4 > end || at < normals {
                return None;
            }
            if field != 8 {
                if kind != 0x28 {
                    return None;
                }
                paint.push(at);
            }
        }
        Some(Self {
            low,
            step,
            normals,
            paint,
            count,
        })
    }

    pub fn point(&self, bytes: [u8; 8]) -> Point {
        let [a, b, c, d, e, f, g, h] = bytes;
        let q = [[b, c, d, 0], [a, e, f, 0], [g, h, 0, 0]].map(u32::from_le_bytes);
        std::array::from_fn(|i| self.low[i] + (q[i] as f32) * self.step[i])
    }

    pub fn encode(&self, p: Point) -> Option<[u8; 8]> {
        let mut q = [0; 3];
        for i in 0..3 {
            let value = ((p[i] as f64 - self.low[i] as f64) / self.step[i] as f64).round();
            if !(0.0..=MAX[i] as f64).contains(&value) {
                return None;
            }
            q[i] = value as u32;
        }
        let [[b, c, d, _], [a, e, f, _], [g, h, _, _]] = q.map(u32::to_le_bytes);
        Some([a, b, c, d, e, f, g, h])
    }

    // Read only from the original donor. Two moves can use each other's slots.
    pub fn paint(
        &self,
        donor: &[u8],
        out: &mut [u8],
        to: usize,
        from: Triangle,
        weights: Point,
    ) -> Option<()> {
        for &base in &self.paint {
            for offset in [base, base + 2] {
                let read = |i: usize| {
                    let pos = offset + 4 * i;
                    u16::from_le_bytes([donor[pos], donor[pos + 1]])
                };
                let uv = from.map(read);
                if uv.iter().max()? - uv.iter().min()? > 32767 {
                    return None;
                }
                let value = uv
                    .into_iter()
                    .zip(weights)
                    .map(|(v, w)| v as f64 * w as f64)
                    .sum::<f64>();
                let at = offset + 4 * to;
                out[at..at + 2].copy_from_slice(&(value.round() as u16).to_le_bytes());
            }
        }
        Some(())
    }

    // The upper twelve bits belong to other attributes. Every accepted face points up.
    pub fn normal(&self, out: &mut [u8], i: usize, n: Point) -> Option<()> {
        let [x, y, z] = super::unit(n)?;
        let r = 1. / (x.abs() + y.abs() + z.abs());
        let oct = |s: f32| (s * r * 511. + 512.).round().clamp(1., 1023.) as u32;
        let at = self.normals + 4 * i;
        let packed = (word(out, at)? & 0xfff00000) | oct(x) | (oct(y) << 10);
        out[at..at + 4].copy_from_slice(&packed.to_le_bytes());
        Some(())
    }
}

pub(super) struct Cluster {
    pub faces: std::ops::Range<usize>,
    refs: std::ops::Range<usize>,
}

pub(super) struct Mesh {
    pub faces: Vec<Triangle>,
    pub clusters: Vec<Cluster>,
    refs: Vec<usize>,
    start: usize,
}

impl Mesh {
    pub fn read(data: &[u8], points: usize) -> Option<Self> {
        // Only the low 17 bits are used for the count. Preserve the upper flags.
        let groups = (word(data, 0)? & 0x1ffff) as usize;
        let n = word(data, 4)? as usize;
        let k = word(data, 8)? as usize;
        if data.len() > 1 << 20 || !(1..=1024).contains(&groups) {
            return None;
        }
        if !(groups..=groups * 128).contains(&n) || !(points..=groups * 128).contains(&k) {
            return None;
        }
        let start = 12 + 16 * groups;
        let table = start + 4 * n;
        let mut seen = vec![false; points];
        let mut refs = Vec::with_capacity(k);
        for pair in data.get(table..table + 2 * k)?.as_chunks::<2>().0 {
            let v = u16::from_le_bytes(*pair) as usize;
            *seen.get_mut(v)? = true;
            refs.push(v);
        }
        if seen.contains(&false) {
            return None;
        }
        let mut bases = vec![];
        for row in data[12..start].as_chunks::<16>().0 {
            let hi = usize::from(row[1] & 64 != 0);
            bases.push(u16::from_le_bytes([row[4], row[5]]) as usize + (hi << 16));
        }
        if bases[0] != 0 {
            return None;
        }
        bases.push(k);
        let mut faces = Vec::with_capacity(n);
        let mut clusters = Vec::with_capacity(groups);
        for (id, span) in bases.windows(2).enumerate() {
            let refs = refs.get(span[0]..span[1])?;
            if !(3..=128).contains(&refs.len()) {
                return None;
            }
            let first = faces.len();
            while faces.len() < n {
                let bits = word(data, start + 4 * faces.len())? as usize;
                if bits >> 21 != id {
                    break;
                }
                let vertex = |shift: usize| refs.get((bits >> shift) & 127).copied();
                faces.push([vertex(0)?, vertex(7)?, vertex(14)?]);
            }
            if !(1..=128).contains(&(faces.len() - first)) {
                return None;
            }
            clusters.push(Cluster {
                faces: first..faces.len(),
                refs: span[0]..span[1],
            });
        }
        (faces.len() == n).then_some(Self {
            faces,
            clusters,
            refs,
            start,
        })
    }

    pub fn write(&self, out: &mut [u8], group: usize, face: usize, tri: Triangle) -> Option<()> {
        let cluster = &self.clusters[group];
        if !cluster.faces.contains(&face) {
            return None;
        }
        let mut bits = (group as u32) << 21;
        for (j, v) in tri.into_iter().enumerate() {
            let slot = self.refs[cluster.refs.clone()]
                .iter()
                .position(|&x| x == v)?;
            bits |= (slot as u32) << (7 * j);
        }
        let at = self.start + 4 * face;
        out[at..at + 4].copy_from_slice(&bits.to_le_bytes());
        Some(())
    }
}
