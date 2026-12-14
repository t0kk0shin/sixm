//! Rigid 3x4 model-space poses for independently pivoted wheel instances.
//! Spin is positive when travelling forwards along Y. A point at the
//! bottom of a tyre therefore moves back relative to the car.
pub fn transform(pivot: [f32; 3], spin: f32, steer: f32) -> [f32; 12] {
    let (sx, cx) = (-spin).sin_cos();
    let (sz, cz) = steer.sin_cos();
    let mut matrix = [
        cz,
        -sz * cx,
        sz * sx,
        0.,
        sz,
        cz * cx,
        -cz * sx,
        0.,
        0.,
        sx,
        cx,
        0.,
    ];
    for (i, row) in matrix.chunks_exact_mut(4).enumerate() {
        row[3] = pivot[i] - row[0] * pivot[0] - row[1] * pivot[1] - row[2] * pivot[2];
    }
    matrix
}

/// Construct a DXR instance descriptor without relying on C bitfield layout.
/// The low 24 bits of InstanceID are an offset into the global triangle table.
pub fn instance(address: u64, base: u32, matrix: [f32; 12]) -> [u8; 64] {
    debug_assert!(base < (1 << 24));
    let mut out = [0u8; 64];
    for (word, v) in out.chunks_exact_mut(4).zip(matrix) {
        word.copy_from_slice(&v.to_le_bytes());
    }
    out[48..52].copy_from_slice(&(base | 0xff00_0000).to_le_bytes());
    out[56..64].copy_from_slice(&address.to_le_bytes());
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    fn apply(m: [f32; 12], p: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| {
            m[i * 4] * p[0] + m[i * 4 + 1] * p[1] + m[i * 4 + 2] * p[2] + m[i * 4 + 3]
        })
    }
    #[test]
    fn pivot_stays_fixed() {
        let p = [-0.817, 1.30, 0.355];
        for i in -180..=180 {
            let m = transform(p, (i as f32).to_radians(), 0.43);
            for j in 0..3 {
                assert!((p[j] - apply(m, p)[j]).abs() < 1e-6)
            }
        }
    }
    #[test]
    fn contact_patch_rolls_backward() {
        let m = transform([0., 0., 1.], std::f32::consts::FRAC_PI_2, 0.);
        assert!((apply(m, [0.; 3])[1] + 1.).abs() < 1e-6);
    }
    #[test]
    fn byte_layout() {
        let inst = instance(0x1122334455667788, 0x123456, transform([0.; 3], 0., 0.));
        assert_eq!(&inst[48..56], &[0x56, 0x34, 0x12, 0xff, 0, 0, 0, 0]);
        assert_eq!(&inst[56..64], &0x1122334455667788u64.to_le_bytes());
    }
}
