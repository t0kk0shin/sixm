//! Reproject paint coordinates on the original, unmodified sheet. Queue
//! every result before writing so a destination can never become a source.
use super::source::Tri;
#[derive(Clone, Copy)]
pub struct Sample {
    pub to: usize,
    pub from: Tri,
    pub weights: [f32; 3],
}

/// These four packed planes use pairs of linear 16-bit values. Interpolate
/// in stored units, without assuming a UV scale. Decline cross-wrap faces.
pub fn transfer(data: &mut [u8], n: usize, samples: &[Sample]) -> Option<usize> {
    let offsets = super::probe::offsets(data)?;
    let normals = offsets
        .iter()
        .find(|&&(_, field, k)| field == 8 && k == 0x21)?
        .0;
    let mut planes = Vec::new();
    for (i, &(at, field, kind)) in offsets.iter().enumerate() {
        if !matches!(field, 12 | 16 | 56 | 60) {
            continue;
        }
        let next = offsets.get(i + 1).map(|p| p.0).unwrap_or(data.len());
        if kind != 0x28 || at < normals + 4 * n || at + 4 * n > next {
            return None;
        }
        planes.push(at);
    }
    if planes.is_empty() {
        return Some(0);
    }
    let mut seen = vec![false; n];
    let mut writes = Vec::with_capacity(samples.len() * planes.len());
    for s in samples {
        if *seen.get(s.to)?
            || s.from.iter().any(|&i| i >= n)
            || !s
                .weights
                .iter()
                .all(|w| w.is_finite() && (-0.00003..=1.00006).contains(w))
            || (s.weights.iter().sum::<f32>() - 1.).abs() > 1e-5
        {
            return None;
        }
        seen[s.to] = true;
        for &base in &planes {
            let mut pair = [0u8; 4];
            for c in [0, 2] {
                let mut uv = [0; 3];
                for (value, src) in uv.iter_mut().zip(s.from) {
                    let k = base + 4 * src + c;
                    *value = u16::from_le_bytes(data.get(k..k + 2)?.try_into().ok()?) as i32;
                }
                if *uv.iter().max()? - *uv.iter().min()? > 32767 {
                    return None;
                }
                let p = uv
                    .into_iter()
                    .zip(s.weights)
                    .map(|(v, w)| v as f64 * w as f64)
                    .sum::<f64>();
                let p = p.round().clamp(0., 65535.) as u16;
                pair[c..c + 2].copy_from_slice(&p.to_le_bytes());
            }
            let dest = base + 4 * s.to;
            if data.get(dest..dest + 4)? != pair {
                writes.push((dest, pair));
            }
        }
    }
    for &(at, pair) in &writes {
        data.get_mut(at..at + 4)?.copy_from_slice(&pair);
    }
    Some(writes.len())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Vec<u8> {
        let mut data = vec![0; 208];
        for (id, base, ty) in [(8, 160u32, 0x21), (12, 176, 0x28), (56, 192, 0x28)] {
            data[id..id + 4].copy_from_slice(&((base << 7) | ty).to_le_bytes())
        }
        for base in [176, 192] {
            for (i, (x, y)) in [(1200u16, 200u16), (800, 600), (800, 200), (2000, 1220)]
                .into_iter()
                .enumerate()
            {
                let k = base + 4 * i;
                data[k..k + 2].copy_from_slice(&x.to_le_bytes());
                data[k + 2..k + 4].copy_from_slice(&y.to_le_bytes());
            }
        }
        data
    }
    #[test]
    fn independent_of_write_order_with_no_colour_bleed() {
        let mut data = fixture();
        let mut other = data.clone();
        let a = Sample {
            to: 0,
            from: [0, 1, 2],
            weights: [0.5, 0.25, 0.25],
        };
        let b = Sample {
            to: 1,
            from: [0, 1, 2],
            weights: [1., 0., 0.],
        };
        assert_eq!(transfer(&mut data, 4, &[a, b]), Some(4));
        assert_eq!(transfer(&mut other, 4, &[b, a]), Some(4));
        assert_eq!(data, other);
        assert_eq!(&data[..176], &fixture()[..176]);
        for base in [176, 192] {
            assert_eq!(&data[base..base + 8], &[232, 3, 44, 1, 176, 4, 200, 0]);
            assert_eq!(&data[base + 8..base + 16], &fixture()[base + 8..base + 16]);
        }
    }
    #[test]
    fn bad_projection_does_not_partially_repaint() {
        let a = Sample {
            to: 0,
            from: [0, 1, 2],
            weights: [0.5, 0.25, 0.25],
        };
        let mut data = fixture();
        for b in [
            a,
            Sample {
                to: 1,
                weights: [9., -8., 0.],
                ..a
            },
            Sample {
                to: 1,
                from: [2, 3, 4],
                ..a
            },
        ] {
            assert_eq!(transfer(&mut data, 4, &[a, b]), None);
            assert_eq!(data, fixture());
        }
        data[12..16].copy_from_slice(&((164u32 << 7) | 40).to_le_bytes());
        let old = data.clone();
        assert_eq!(transfer(&mut data, 4, &[a]), None);
        assert_eq!(data, old);
    }
}
