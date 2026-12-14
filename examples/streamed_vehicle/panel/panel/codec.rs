//! Pure, bounded geometry math. Never reads outside the supplied slice.
#![allow(dead_code)]
pub type V = [f32; 3];
const CAP: [u32; 3] = [0xffff, 0xffffff, 0xffffff];

#[inline]
pub fn unpack(word: u64) -> [u32; 3] {
    [
        (word >> 48) as u32,
        (((word >> 32) as u32 & 0xffff) << 8) | word as u8 as u32,
        ((word >> 8) as u32) & 0xffffff,
    ]
}
#[inline]
pub fn pack([x, y, z]: [u32; 3]) -> Option<u64> {
    if x > CAP[0] || y > CAP[1] || z > CAP[2] {
        return None;
    }
    Some(
        (u64::from(x) << 48) | (u64::from(y >> 8) << 32) | (u64::from(z) << 8) | u64::from(y & 255),
    )
}
pub fn num(b: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
    ))
}
pub fn triple(b: &[u8], offset: usize) -> Option<V> {
    let b = b.get(offset..offset.checked_add(12)?)?;
    let v = [
        f32::from_bits(num(b, 8)?),
        f32::from_bits(num(b, 4)?),
        f32::from_bits(num(b, 0)?),
    ];
    v.iter().all(|n| n.is_finite()).then_some(v)
}
#[derive(Copy, Clone, Debug)]
pub struct Grid {
    pub low: V,
    pub step: V,
}
impl Grid {
    pub fn new(block: &[u8]) -> Option<Self> {
        if !block.starts_with(&[0x42, 0x40]) || block.len() < 0x88 {
            return None;
        }
        let low = triple(block, 0x60)?;
        let step = triple(block, 0x70)?;
        if !step.iter().all(|x| (0.0..1.0).contains(x)) || step == [0.; 3] {
            return None;
        }
        Some(Self { low, step })
    }
    pub fn high(&self) -> V {
        self.point(CAP)
    }
    pub fn point(&self, q: [u32; 3]) -> V {
        std::array::from_fn(|j| self.low[j] + (q[j] as f32) * self.step[j])
    }
    pub fn get(&self, block: &[u8], i: usize) -> Option<V> {
        let offset = 0x80usize.checked_add(i.checked_mul(8)?)?;
        let w = u64::from_le_bytes(block.get(offset..offset.checked_add(8)?)?.try_into().ok()?);
        Some(self.point(unpack(w)))
    }
    pub fn quantize(&self, p: V) -> Option<[u8; 8]> {
        let mut q = [0; 3];
        for j in 0..3 {
            if !p[j].is_finite() {
                return None;
            }
            if self.step[j] == 0.0 {
                if p[j] != self.low[j] {
                    return None;
                }
                continue;
            }
            let k = ((p[j] as f64 - self.low[j] as f64) / self.step[j] as f64).round();
            if k < 0. || k > CAP[j] as f64 {
                return None;
            }
            q[j] = k as u32;
        }
        Some(pack(q)?.to_le_bytes())
    }
}
pub fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn normal(v: V) -> Option<V> {
    let l = dot(v, v).sqrt();
    (l.is_finite() && l > 1e-12).then(|| v.map(|x| x / l))
}
pub fn face(a: V, b: V, c: V) -> Option<V> {
    let [x, y, z] = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let [u, v, w] = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    normal([y * w - z * v, z * u - x * w, x * v - y * u])
}
pub fn oct(bits: u32) -> V {
    let d = |n: u32| ((n & 1023) as f32 - 512.) / 511.;
    let (x, y) = (d(bits).clamp(-1., 1.), d(bits >> 10).clamp(-1., 1.));
    let z = 1. - x.abs() - y.abs();
    let t = (-z).max(0.);
    normal([x - t.copysign(x), y - t.copysign(y), z]).unwrap_or([0., 0., 1.])
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_octets() {
        let example = [0x71, 0x0a, 0x1b, 0x2c, 0x82, 0x93, 0xd4, 0xe5];
        assert_eq!(
            unpack(u64::from_le_bytes(example)),
            [0xe5d4, 0x938271, 0x2c1b0a]
        );
        assert_eq!(
            pack([0xe5d4, 0x938271, 0x2c1b0a]).unwrap().to_le_bytes(),
            example
        );
        assert_eq!(unpack(u64::MAX), CAP);
        for i in 0..3 {
            let mut p = [0; 3];
            p[i] = CAP[i] + 1;
            assert!(pack(p).is_none());
        }
    }
    #[test]
    fn triangle_independent_of_encoder() {
        // Inputs are literal measured-axis fixtures, never created by pack().
        let mut b = vec![0u8; 0x80];
        b[0..2].copy_from_slice(&[0x42, 0x40]);
        for (i, n) in [4.0f32, 5., 7., 0., 1.0 / 4096., 1.0 / 4096., 1.0 / 8192.]
            .into_iter()
            .enumerate()
        {
            b[0x60 + i * 4..0x64 + i * 4].copy_from_slice(&n.to_le_bytes());
        }
        b.extend([
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10, 0, 0, 0, 0, 0x20, 0, 0, 0, 0, 0x10, 0, 0, 0,
        ]);
        let grid = Grid::new(&b).unwrap();
        let a = grid.get(&b, 0).unwrap();
        let q = grid.get(&b, 1).unwrap();
        let r = grid.get(&b, 2).unwrap();
        assert_eq!([a, q, r], [[7., 5., 4.], [8., 5., 5.], [7., 6., 4.]]);
        // The unit face normal is (-1,0,1)/sqrt(2). Its octahedral projection is (-.5,0).
        assert!(dot(face(a, q, r).unwrap(), oct((512 << 10) | 256)) > 0.9999);
        assert_eq!(grid.get(&b, 3), None);
        assert_eq!(grid.get(&b, usize::MAX), None);
    }
    #[test]
    fn malformed_and_nonfinite() {
        assert!(Grid::new(&[]).is_none());
        let grid = Grid {
            low: [0., 1., 2.],
            step: [1e-4, 0., 1e-5],
        };
        for p in [
            [1., 1., f32::NAN],
            [1., 2., 2.],
            [-1., 1., 2.],
            [77., 1., 2.],
        ] {
            assert!(grid.quantize(p).is_none());
        }
        assert_eq!(grid.quantize([0., 1., 2.]), Some([0; 8]));
        assert!(face([1.; 3], [0.; 3], [0.; 3]).is_none());
    }
}
