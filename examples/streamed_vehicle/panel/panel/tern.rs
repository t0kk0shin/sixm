//! Minimal reader for the original Tern car used in this private experiment.
//! Never accepts external references. It reads the verified client cache only.
use super::codec::num;
use std::{io::Read, path::Path};

pub(super) struct Surface {
    pub original: super::source::Originals,
    // Sample heights at a regular apron of lateral and longitudinal points.
    heights: [[f32; 17]; 17],
}
impl Surface {
    pub fn verified(root: &Path, sha: &str, key: &str) -> Option<Self> {
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let path = root.join("larp/mods-data/sixm/stream-cache").join(sha);
        let f = std::fs::File::open(path).ok()?;
        if !f.metadata().ok()?.is_file() {
            return None;
        }
        let mut b = Vec::new();
        f.take(1024 * 1024 + 1).read_to_end(&mut b).ok()?;
        if b.len() > 1024 * 1024
            || !b.starts_with(b"S6ZIP03\0")
            || blake3::hash(&b).to_hex().as_str() != key
        {
            return None;
        }
        let n = num(&b, 8)? as usize;
        if !(160..=3 * 1024 * 1024).contains(&n) {
            return None;
        }
        let mut data = vec![0u8; n + 1];
        let (bytes, status) =
            zlib_rs::decompress_slice(&mut data, b.get(16..)?, zlib_rs::InflateConfig::default());
        if status != zlib_rs::ReturnCode::Ok
            || bytes.len() != n
            || zlib_rs::crc32::crc32(0, bytes) != num(&b, 12)?
        {
            return None;
        }
        Self::sample(bytes)
    }
    fn sample(b: &[u8]) -> Option<Self> {
        if !b.starts_with(b"S6CAR03\0") {
            return None;
        }
        let n = num(b, 8)? as usize;
        let num_ix = num(b, 12)? as usize;
        let num_body = num(b, 16)? as usize;
        if !(3..=65536).contains(&n)
            || num_body > num_ix
            || num_ix > 300000
            || num_body % 3 != 0
            || num_body < 3
        {
            return None;
        }
        let attr = 64 + 12 * n;
        let ix = attr + 28 * n;
        if b.len() < ix + num_ix * 4 + 48 {
            return None;
        }
        let get = |j: usize| -> Option<([f32; 3], u32)> {
            let i = num(b, ix + 4 * j)? as usize;
            if i >= n {
                return None;
            }
            let a = 64 + 12 * i;
            let p = [
                f32::from_bits(num(b, a)?),
                f32::from_bits(num(b, a + 4)?),
                f32::from_bits(num(b, a + 8)?),
            ];
            if !p.iter().all(|x| x.is_finite() && x.abs() < 6.) {
                return None;
            }
            Some((p, num(b, attr + 28 * i + 12)?))
        };
        let mut h = [[-1.0f32; 17]; 17];
        let mut original = super::source::Originals::default();
        // Sample only the red outer skin, excluding the cab, trim, glass and wheels.
        for j in (0..num_body).step_by(3) {
            let (a, mat) = get(j)?;
            if matches!(mat, 0x002248fa | 0x011f1812) && a[1] >= 0.84 {
                let (b, m) = get(j + 1)?;
                let (c, n) = get(j + 2)?;
                if m == mat && n == mat {
                    original.add([a, b, c], mat)?
                }
            }
            if mat >> 24 != 0 || (mat & 255) < 220 || ((mat >> 8) & 255) > 150 || a[1] < 0.48 {
                continue;
            }
            let (b, _) = get(j + 1)?;
            let (c, _) = get(j + 2)?;
            if a[2].min(b[2]).min(c[2]) < 0.49 || a[2].max(b[2]).max(c[2]) > 0.88 {
                continue;
            }
            let (bx, by, cx, cy) = (b[0] - a[0], b[1] - a[1], c[0] - a[0], c[1] - a[1]);
            let det = bx * cy - cx * by;
            if det.abs() < 1e-8 {
                continue;
            }
            for (iy, row) in h.iter_mut().enumerate() {
                let v = 1.04 + iy as f32 * 0.0625 - a[1];
                for (ix, z) in row.iter_mut().enumerate() {
                    let u = (ix as f32 - 8.) * 0.1 - a[0];
                    let w = (u * cy - v * cx) / det;
                    let f = (v * bx - u * by) / det;
                    if w >= -1e-5 && f >= -1e-5 && w + f <= 1.00001 {
                        *z = z.max(a[2] + w * (b[2] - a[2]) + f * (c[2] - a[2]));
                    }
                }
            }
        }
        if h.iter().flatten().any(|z| !(0.5..0.86).contains(z)) {
            return None;
        }
        Some(Self {
            heights: h,
            original,
        })
    }
    pub fn height(&self, x: f32, y: f32) -> f32 {
        let u = (8. + 8. * x).clamp(0., 16.);
        let v = (16. * y).clamp(0., 16.);
        let i = (u as usize).min(15);
        let j = (v as usize).min(15);
        let row = |r: usize| {
            self.heights[r][i] + (u - i as f32) * (self.heights[r][i + 1] - self.heights[r][i])
        };
        row(j) + (v - j as f32) * (row(j + 1) - row(j))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn own_mesh() {
        let Ok(root) = std::env::var("TEST_ROOT") else {
            return;
        };
        let sha = std::env::var("TEST_SHA").unwrap();
        let key = std::env::var("TEST_KEY").unwrap();
        let mesh =
            Surface::verified(Path::new(&root), &sha, &key).expect("Tern car could not be sampled");
        let z = [
            mesh.height(0., 0.),
            mesh.height(0., 0.5),
            mesh.height(0., 1.),
            mesh.height(0.95, 0.52),
        ];
        eprintln!("Tern control heights {z:?}");
        let hood = mesh.original.place(0.055).unwrap();
        eprintln!(
            "Verified Tern hood: {} points {} source faces and {} vent faces",
            hood.points.len(),
            hood.faces.len(),
            mesh.original.slots.len()
        );
        assert!(hood.faces.len() > 300);
        assert_eq!(mesh.original.slots.len(), 100);
        assert!(hood.at([0.28, 1.4, 0.0]).is_some());
        assert!(z[0] > z[1] && z[1] > z[2] && (z[2] - 0.634).abs() < 0.003);
        assert!(Surface::verified(Path::new(&root), &sha, &"0".repeat(64)).is_none());
    }
}
