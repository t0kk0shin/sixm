use super::*;

// Two independent 7x11 grids with a shared centre line, one cluster per half.
// An affine paint channel makes incorrect slot-to-source interpolation visible.
const SIDE: usize = 77;
const N: usize = SIDE * 2;
const F: usize = 240;
const NORMALS: usize = 128 + 8 * N;
const PAINT: usize = NORMALS + 4 * N;

fn word(dst: &mut [u8], at: usize, bits: u32) {
    dst[at..at + 4].copy_from_slice(&bits.to_le_bytes());
}
fn fixture() -> (Fitter, Vec<u8>, Vec<u8>) {
    let mut v = vec![0; PAINT + 4 * N];
    let mut t = vec![0; 44 + 4 * F + 2 * N];
    v[..2].copy_from_slice(&[0x42, 0x40]);
    word(&mut v, 8, (NORMALS as u32) << 7 | 0x21);
    word(&mut v, 12, (PAINT as u32) << 7 | 0x28);
    word(&mut v, 0x60, (-1f32).to_bits());
    word(&mut v, 0x6c, 2);
    for (i, x) in [2f32 / 16777215., 3. / 16777215., 1. / 65535.]
        .into_iter()
        .enumerate()
    {
        word(&mut v, 0x70 + i * 4, x.to_bits());
    }
    let grid = Layout::read(&v).unwrap();
    word(&mut t, 0, 0xa5000002);
    word(&mut t, 4, F as u32);
    word(&mut t, 8, N as u32);
    word(&mut t, 32, SIDE as u32);
    let mut face = 44;
    let mut source = vec![];
    let mut faces = vec![];
    for g in 0..2 {
        let left = (g as f32 - 1.) * 0.70;
        for i in 0..SIDE {
            let k = g * SIDE + i;
            let (x, y) = (i % 7, i / 7);
            let p = [left + x as f32 * 0.70 / 6., 0.71 + y as f32 * 0.151, 0.52];
            v[128 + 8 * k..136 + 8 * k].copy_from_slice(&grid.encode(p).unwrap());
            word(&mut v, NORMALS + 4 * k, 0xbba80200);
            word(
                &mut v,
                PAINT + 4 * k,
                (x as u32 * 1000) | ((y as u32 * 1000) << 16),
            );
            let j = 44 + 4 * F + 2 * k;
            t[j..j + 2].copy_from_slice(&(k as u16).to_le_bytes());
            if x < 6 && y < 10 {
                for [a, b, c] in [[i, i + 1, i + 7], [i + 1, i + 8, i + 7]] {
                    word(&mut t, face, ((g << 21) | (c << 14) | (b << 7) | a) as u32);
                    face += 4;
                }
            }
        }
        for i in 0..35 {
            let (x, y) = (i % 5, i / 5);
            let n = source.len();
            source.push([
                left + 0.048 + x as f32 * 0.151,
                0.836 + y as f32 * 0.205,
                0.56 + x.min(4 - x) as f32 * 0.024,
            ]);
            if x < 4 && y < 6 {
                faces.extend([[n, n + 1, n + 6], [n, n + 6, n + 5]]);
            }
        }
    }
    (Fitter::new(&source, &faces).unwrap(), v, t)
}

#[test]
fn preserves_slots_and_embeds_authored_triangles() {
    let (f, v, t) = fixture();
    let out = f.fit(&v, &t).unwrap();
    assert_eq!(f.fit(&v, &t).unwrap(), out);
    assert_eq!((out.points.len(), out.triangles.len()), (v.len(), t.len()));
    assert_eq!(out.points[..128], v[..128]);
    assert_eq!(out.triangles[..44], t[..44]);
    assert_eq!(out.triangles[44 + 4 * F..], t[44 + 4 * F..]);
    assert_ne!(out.triangles, t);
    let grid = Layout::read(&v).unwrap();
    let read = |i: usize| -> [u8; 8] { out.points[128 + 8 * i..136 + 8 * i].try_into().unwrap() };
    let faces = Mesh::read(&out.triangles, N).unwrap().faces;
    let mut verified = BTreeSet::new();
    for face in faces {
        let [a, b, c] = face.map(|i| grid.point(read(i)));
        assert!(area(a, b, c) > 0.);
        let mut tri = face.map(read);
        tri.sort_unstable();
        verified.insert(tri);
    }
    for face in f.faces {
        let mut tri = face.map(|p| grid.encode(p).unwrap());
        tri.sort_unstable();
        assert!(verified.contains(&tri));
    }
    for i in 0..N {
        let j = i % SIDE;
        let edge = if i < SIDE { 0 } else { 6 };
        if j / 7 == 0 || j / 7 == 10 || j % 7 == edge {
            assert_eq!(read(i), v[128 + 8 * i..136 + 8 * i]);
        }
        assert_eq!(out.points[NORMALS + 4 * i + 3], 0xbb);
        let [x, y, _] = grid.point(read(i));
        let left = ((i / SIDE) as f32 - 1.) * 0.70;
        for (axis, expected) in [
            (0, (x - left) * 6000. / 0.70),
            (2, (y - 0.71) * 1000. / 0.151),
        ] {
            let at = PAINT + 4 * i + axis;
            let uv = u16::from_le_bytes(out.points[at..at + 2].try_into().unwrap());
            assert!((uv as f32 - expected).abs() < 0.51);
        }
    }
}

#[test]
fn declines_invalid_inputs_without_partial_output() {
    let (f, v, t) = fixture();
    assert!(Fitter::new(&[[0.; 3]; 3], &[[0, 1, 3]]).is_none());
    assert!(Fitter::new(&[[f32::NAN; 3]; 3], &[[0, 1, 2]]).is_none());
    // An advertised plane starting exactly at EOF is truncated, not optional.
    assert!(f.fit(&v[..PAINT], &t).is_none());
    assert!(f.fit(&v[..v.len() - 1], &t).is_none());
    assert!(f.fit(&v, &t[..t.len() - 1]).is_none());
    for (at, value) in [
        (0, 0),
        (8, 0),
        (12, (NORMALS as u32) << 7 | 0x28),
        (0x6c, 1),
        (0x70, 0),
    ] {
        let mut bad = v.clone();
        word(&mut bad, at, value);
        assert!(f.fit(&bad, &t).is_none());
    }
    for (at, value) in [
        (0, 0),
        (4, u32::MAX),
        (8, 0),
        (32, 0),
        (44, 127),
        (44 + 4 * F, u32::MAX),
    ] {
        let mut bad = t.clone();
        word(&mut bad, at, value);
        assert!(f.fit(&v, &bad).is_none());
    }
}

#[test]
fn source_must_fit_as_complete_triangles() {
    let (_, v, t) = fixture();
    let outside = [[2., 2., 0.5], [3., 2., 0.5], [2., 3., 0.5]];
    assert!(Fitter::new(&outside, &[[0, 2, 1]]).is_none());
    assert!(Fitter::new(&outside, &[[0, 1, 1]]).is_none());
    let other = Fitter::new(&outside, &[[0, 1, 2]]).unwrap();
    assert!(other.fit(&v, &t).is_none());
}

#[test]
fn seam_and_normals_survive_a_second_source() {
    let (a, v, t) = fixture();
    let mut b = Fitter {
        faces: a.faces.clone(),
    };
    for p in b.faces.iter_mut().flatten() {
        p[2] += 0.025;
    }
    let first = a.fit(&v, &t).unwrap();
    let second = b.fit(&v, &t).unwrap();
    assert_ne!(first.points, second.points);
    assert_eq!(first.triangles, second.triangles);
    for out in [first, second] {
        for row in 0..11 {
            let left = 128 + 8 * (row * 7 + 6);
            let right = 128 + 8 * (SIDE + row * 7);
            assert_eq!(out.points[left..left + 8], out.points[right..right + 8]);
        }
        assert_ne!(out.points[NORMALS..PAINT], v[NORMALS..PAINT]);
        for at in (NORMALS..PAINT).step_by(4) {
            assert_eq!(out.points[at + 2] & 0xf0, v[at + 2] & 0xf0);
        }
    }
}
