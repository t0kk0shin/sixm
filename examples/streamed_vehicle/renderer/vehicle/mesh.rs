//! Bounded reader for the lab's data-only S6CAR03 format. No file references or executable data.
use std::io::Read;
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;
pub struct Mesh {
    pub data: Vec<u8>, // [float3 pos, float3 normal, uint color/material, uint part] then u32 indices
    pub vertices: u32,
    pub indices: u32,
    pub parts: [u32; 5],
    pub stride: u32,
    pub textures: u32,
    pub pivots: [[f32; 3]; 4],
    pub extent: [f32; 3],
}
impl Mesh {
    pub fn read(path: &std::path::Path) -> Result<Self, &'static str> {
        let f = std::fs::File::open(path).map_err(|_| "open")?;
        if !f
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES)
        {
            return Err("size or type");
        }
        let mut b = Vec::new();
        f.take(MAX_BYTES + 1)
            .read_to_end(&mut b)
            .map_err(|_| "read")?;
        Self::decode(&b)
    }
    pub fn decode(b: &[u8]) -> Result<Self, &'static str> {
        if b.starts_with(b"S6ZIP03\0") && b.len() >= 16 && b.len() as u64 <= MAX_BYTES {
            let size = u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize;
            let crc = u32::from_le_bytes(b[12..16].try_into().unwrap());
            if !(160..=48 * 1024 * 1024).contains(&size) {
                return Err("inflated size");
            }
            let mut raw = vec![0u8; size + 1];
            let (bytes, rc) =
                zlib_rs::decompress_slice(&mut raw, &b[16..], zlib_rs::InflateConfig::default());
            if rc != zlib_rs::ReturnCode::Ok
                || bytes.len() != size
                || zlib_rs::crc32::crc32(0, bytes) != crc
            {
                return Err("compressed data");
            }
            return Self::float_model(bytes);
        }
        Err("unsupported vehicle file")
    }
}

// Layout in metres: 64-byte header, XYZ position stream, per-vertex
// attributes, indices, four XYZ axle pivots and bounded embedded RGB8 colour maps.
impl Mesh {
    fn float_model(b: &[u8]) -> Result<Self, &'static str> {
        if b.len() < 64 || &b[0..8] != b"S6CAR03\0" {
            return Err("v3 header");
        }
        let read = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let f = |i| f32::from_bits(read(i));
        let vertices = read(8);
        let indices = read(12);
        let parts: [u32; 5] = std::array::from_fn(|i| read(16 + 4 * i));
        let textures = read(36);
        if !(3..=400000).contains(&vertices)
            || !(3..=1500000).contains(&indices)
            || parts.iter().any(|&i| i > indices || i % 3 != 0)
            || parts.iter().sum::<u32>() != indices
            || parts[0] == 0
            || textures > 16
        {
            return Err("v3 counts");
        }
        let (nv, ni, nt) = (vertices as usize, indices as usize, textures as usize);
        let positions = 64;
        let attr = positions + 12 * nv;
        let start = attr + 28 * nv;
        let axles = start + 4 * ni;
        let mut at = axles + 48;
        if at > b.len() {
            return Err("v3 length");
        }
        let mut pivots = [[0.; 3]; 4];
        for (i, p) in pivots.iter_mut().enumerate() {
            for (k, z) in p.iter_mut().enumerate() {
                *z = f(axles + i * 12 + k * 4);
                if !z.is_finite() || z.abs() > [2.5, 5., 1.6][k] {
                    return Err("v3 pivot");
                }
            }
        }
        let mut map_sizes = Vec::new();
        let mut total = 0;
        for _ in 0..nt {
            if at + 8 > b.len() {
                return Err("v3 image header");
            }
            let (w, h) = (read(at) as usize, read(at + 4) as usize);
            if w == 0 || h == 0 || w > 4096 || h > 4096 {
                return Err("v3 image extent");
            }
            at += 8;
            total += w * h;
            if total > 10000000 || at + 3 * w * h > b.len() {
                return Err("v3 pixel count");
            }
            map_sizes.push((w, h, &b[at..at + 3 * w * h]));
            at += 3 * w * h;
        }
        if at != b.len() {
            return Err("trailing bytes");
        }
        let mut data = Vec::with_capacity(nv * 48 + ni * 4 + nt * 16 + total * 6);
        let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
        for i in 0..nv {
            let x = positions + i * 12;
            let a = attr + i * 28;
            let mut normal = 0.;
            for k in 0..3 {
                let v = f(x + k * 4);
                if !v.is_finite() || v.abs() > [2.5, 5., 3.][k] {
                    return Err("v3 position");
                }
                bounds[0][k] = bounds[0][k].min(v);
                bounds[1][k] = bounds[1][k].max(v);
                normal += f(a + 4 * k).powi(2);
            }
            if !(0.98..1.02).contains(&normal) {
                return Err("v3 normal");
            }
            if [f(a + 16), f(a + 20)]
                .iter()
                .any(|x| !x.is_finite() || x.abs() > 65536.)
            {
                return Err("v3 UV");
            }
            let style = read(a + 12);
            let part = style >> 29;
            if (style >> 24) & 31 > 6 || part > 4 || b[a + 27] as usize > nt {
                return Err("v3 material");
            }
            data.extend_from_slice(&b[x..x + 12]);
            data.extend_from_slice(&b[a..a + 12]);
            data.extend_from_slice(&(style & 0x1fff_ffff).to_le_bytes());
            data.extend_from_slice(&part.to_le_bytes());
            data.extend_from_slice(&b[a + 16..a + 28]);
            data.extend_from_slice(&[0; 4]);
        }
        if (0..3).any(|j| bounds[1][j] - bounds[0][j] < 0.02) {
            return Err("empty axis");
        }
        let mut pos = start;
        for (p, n) in parts.iter().enumerate() {
            for _ in 0..*n {
                let ix = read(pos) as usize;
                pos += 4;
                if ix >= nv || b[attr + ix * 28 + 15] >> 5 != p as u8 {
                    return Err("v3 index");
                }
            }
        }
        data.extend_from_slice(&b[start..axles]);
        let table = data.len();
        data.resize(table + nt * 16, 0);
        for (i, (w, h, rgb)) in map_sizes.into_iter().enumerate() {
            let at = table + i * 16;
            let first = data.len();
            let mut level = first;
            for color in rgb.chunks_exact(3) {
                data.extend_from_slice(&[color[0], color[1], color[2], 255]);
            }
            // Keep the source level intact. Store successively filtered levels
            // alongside it for trilinear minification in the vehicle material.
            let mut count = 1;
            let (mut sx, mut sy) = (w, h);
            while sx >= 2 && sy >= 2 && count < 13 {
                let out = data.len();
                for y in 0..sy / 2 {
                    for x in 0..sx / 2 {
                        let p = level + (y * 2 * sx + x * 2) * 4;
                        for j in 0..3 {
                            let k = p + j;
                            let sum = |i| u16::from(data[i]) + u16::from(data[i + 4]);
                            let value = ((sum(k) + sum(k + 4 * sx) + 2) >> 2) as u8;
                            data.push(value);
                        }
                        data.push(255);
                    }
                }
                level = out;
                sx /= 2;
                sy /= 2;
                count += 1;
            }
            for (k, v) in [first as u32, w as u32, h as u32, count]
                .into_iter()
                .enumerate()
            {
                data[at + 4 * k..at + 4 * k + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        Ok(Self {
            data,
            vertices,
            indices,
            parts,
            stride: 48,
            textures,
            pivots,
            extent: std::array::from_fn(|k| bounds[0][k].abs().max(bounds[1][k].abs())),
        })
    }
}

#[cfg(test)]
mod imports {
    use super::*;
    #[test]
    fn real_import_if_present() {
        let Some(dir) = std::env::var_os("SIXM_MESH_TEST_DIR") else {
            return;
        };
        let (name, triangles, textures) = ("tern", 30874, 0);
        {
            let p = std::path::PathBuf::from(&dir).join(format!("{name}.s6car"));
            let m = Mesh::read(&p).unwrap();
            assert_eq!(m.indices / 3, triangles);
            assert_eq!(m.textures, textures);
            assert!(m.parts.iter().all(|v| *v > 0));
            println!(
                "{name}: {} triangles, {} maps, {} bytes",
                m.indices / 3,
                m.textures,
                m.data.len()
            );
            let mut bad = std::fs::read(p).unwrap();
            {
                bad[12] ^= 2;
                assert!(Mesh::decode(&bad).is_err());
            }
        }
    }
}
