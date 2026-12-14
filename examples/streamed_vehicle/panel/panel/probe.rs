//! Private statistics. Discards the pair after use; never exports positions or indices.
use super::codec::{self, Grid, V, num};
use std::cell::RefCell;

pub(super) fn process(b: &[u8], label: &str) {
    thread_local! {static LAST:RefCell<Option<(String,Vec<u8>)>>=const{RefCell::new(None)};}
    if let Some(name) = label.strip_prefix("p") {
        if b.len() < 4 * 1024 * 1024 {
            LAST.with_borrow_mut(|s| *s = Some((name.to_owned(), b.to_vec())));
        }
    } else if let Some(name) = label.strip_prefix("t") {
        if let Some((s, p)) = LAST.with_borrow_mut(|z| z.take())
            && s == name
        {
            let _ = study(&p, b, name);
            let _ = super::triangles::audit(&p, b, name);
        }
    }
}
pub fn offsets(b: &[u8]) -> Option<Vec<(usize, usize, usize)>> {
    let mut items = Vec::new();
    for i in (4..0x5c).step_by(4) {
        let word = num(b, i)? as usize;
        let at = word >> 7;
        if at > 128 && at < b.len() {
            items.push((at, i, word & 127));
        }
    }
    items.sort_unstable();
    Some(items)
}
pub fn count(b: &[u8]) -> Option<usize> {
    let first = offsets(b)?.first()?.0;
    let n = first.checked_sub(128)?;
    if n % 8 != 0 || n < 24 {
        return None;
    }
    Some(n / 8)
}
fn study(b: &[u8], t: &[u8], name: &str) -> Option<()> {
    let grid = Grid::new(b)?;
    let n = count(b)?;
    if n > 65535 || n < 3 {
        return None;
    }
    let cluster = (num(t, 0)? & 0xffff) as usize;
    let faces = num(t, 4)? as usize;
    let references = num(t, 8)? as usize;
    if !(1..=2048).contains(&cluster)
        || !(1..=200000).contains(&faces)
        || !(1..=200000).contains(&references)
    {
        return None;
    }
    let residual = t.len() as i64 - 4 * faces as i64 - 2 * references as i64 - 18 * cluster as i64;
    let o = offsets(b)?;
    let mut attrs = Vec::new();
    for (i, (at, slot, kind)) in o.iter().copied().enumerate() {
        let sz = o.get(i + 1).map_or(b.len(), |q| q.0) - at;
        attrs.push(format!("{slot:x}:{kind:x}/{}", sz / n));
    }
    let xyz = (0..n).map(|i| grid.get(b, i)).collect::<Option<Vec<_>>>()?;
    let mut normal_plane = Vec::new();
    for (k, slot, _) in &o {
        if k + 4 * n > b.len() {
            continue;
        }
        let mut votes = [0f32; 6];
        let mut used = 0;
        let step = (n / 2000).max(1);
        for j in (1..n - 1).step_by(step) {
            let p = xyz[j];
            let delta = |q: V| (0..3).map(|i| (p[i] - q[i]).powi(2)).sum::<f32>();
            if delta(xyz[j - 1]) > 0.20 || delta(xyz[j + 1]) > 0.20 {
                continue;
            }
            let Some(f) = codec::face(xyz[j - 1], p, xyz[j + 1]) else {
                continue;
            };
            let a = codec::oct(num(b, k + 4 * j)?);
            for (idx, [i, l, m]) in [
                [0, 1, 2],
                [2, 1, 0],
                [1, 0, 2],
                [2, 0, 1],
                [1, 2, 0],
                [0, 2, 1],
            ]
            .into_iter()
            .enumerate()
            {
                votes[idx] += codec::dot(f, [a[i], a[l], a[m]]).abs();
            }
            used += 1;
        }
        if used > 0 {
            let score = votes.map(|x| (x * 100. / used as f32).round() as usize);
            normal_plane.push(format!(
                "{slot:x}:{}@{}",
                score.iter().max()?,
                score.iter().position(|s| Some(s) == score.iter().max())?
            ));
        }
    }
    tracing::info!(name,n,cluster,faces,references,residual,planes=%attrs.join(","),scores=%normal_plane.join(","),"panel counts");
    if !matches!(
        name,
        "8221"
            | "8223"
            | "8225"
            | "8230"
            | "8234"
            | "8236"
            | "8219"
            | "8009"
            | "8058"
            | "8197"
            | "8203"
            | "8213"
            | "8232"
    ) {
        return Some(());
    }
    let mut report = String::new();
    for j in 0..11 {
        let start = -2.75 + j as f32 * 0.5;
        let mut h = Vec::new();
        let mut mid = Vec::new();
        let mut l = Vec::new();
        for &[v, y, x] in &xyz {
            if y >= start && y < start + 0.5 {
                h.push(v);
                l.push(x);
                if x.abs() < 0.67 {
                    mid.push(v);
                }
            }
        }
        let span = |h: &mut Vec<f32>| {
            h.sort_unstable_by(f32::total_cmp);
            if h.is_empty() {
                return "-".to_owned();
            }
            let v = [h[0], h[h.len() / 2], h[h.len() * 95 / 100], h[h.len() - 1]]
                .map(|u| (u * 100.).round() as i32);
            format!("{}:{}/{}/{}/{}", h.len(), v[0], v[1], v[2], v[3])
        };
        report.push_str(&format!(
            " {j}={};{};{}",
            span(&mut h),
            span(&mut mid),
            span(&mut l)
        ));
    }
    tracing::info!(name,bins=%report,"panel sections");
    let refs = scan_references(t, n, references);
    let mut metrics = String::new();
    for offset in [
        12,
        16,
        12 + cluster * 16,
        16 + cluster * 16,
        12 + cluster * 18,
        16 + cluster * 18,
        12 + cluster * 2,
        16 + cluster * 2,
    ] {
        let mut fractions = [0; 4];
        let mut top = [0; 4];
        let mut zeros = [0; 4];
        let Some(list) = t.get(offset..offset + 4 * faces) else {
            continue;
        };
        for tri in list.chunks_exact(4) {
            for i in 0..4 {
                fractions[i] += usize::from(tri[i] < 128);
                zeros[i] += usize::from(tri[i] == 0);
                top[i] = top[i].max(tri[i]);
            }
        }
        metrics.push_str(&format!(
            " {offset}={:?}/{:?}/{top:?}",
            fractions.map(|x| x * 100 / faces),
            zeros.map(|x| x * 100 / faces)
        ));
    }
    tracing::info!(name,refs=?refs,hist=%metrics,"panel index distribution");
    Some(())
}
fn scan_references(t: &[u8], n: usize, r: usize) -> (usize, usize, usize, usize) {
    if n > 65535 || r > t.len() / 2 || n > r || n == 0 {
        return (0, 0, 0, 0);
    }
    let mut count = vec![0usize; n];
    let mut unique = 0;
    let mut best = 0;
    let mut first = 0;
    let mut end = 0;
    let mut outside = 0;
    let val = |j: usize| u16::from_le_bytes([t[j * 2], t[j * 2 + 1]]) as usize;
    for j in 0..t.len() / 2 {
        if j >= r {
            let gone = val(j - r);
            if gone < n {
                count[gone] -= 1;
                unique -= usize::from(count[gone] == 0);
            } else {
                outside -= 1;
            }
        }
        let x = val(j);
        if x < n {
            unique += usize::from(count[x] == 0);
            count[x] += 1;
        } else {
            outside += 1;
        }
        if j + 1 < r {
            continue;
        }
        let good = unique.saturating_sub(outside);
        if good > best {
            best = good;
            first = (j + 1 - r) * 2;
        }
        if good == best {
            end = (j + 1 - r) * 2;
        }
    }
    (first, end, best, n - best)
}
