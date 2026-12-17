//! A minimal TrueType writer: straight-edged outlines for printable ASCII.
//!
//! Used to turn AC1 bitmap fonts (`content\fonts\<name>.png` + `.txt`) into
//! fonts an EVO display page can use with plain CSS (`@font-face`), so the
//! converted dash shows the AC1 glyph shapes, widths and colours.
//!
//! Metrics: the em is the glyph cell (ascender = units per em, descender 0),
//! so `font-size` = the AC1 item SIZE and `line-height: 1` puts the cell's
//! bottom on the line box's bottom.
//!
//! Tables: head, hhea, maxp, OS/2, hmtx, cmap (format 4), loca (long), glyf
//! (simple glyphs, on-curve points only), name (Windows, UTF-16BE), post 3.0.

/// One glyph: closed contours of on-curve points in font units (y up;
/// outer contours clockwise, holes counter-clockwise) and its advance.
#[derive(Clone, Debug, Default)]
pub struct Glyph {
    pub contours: Vec<Vec<(i16, i16)>>,
    pub advance: u16,
}

/// Build the font. `glyphs[i]` is the glyph of ASCII `32 + i`.
pub fn build(family: &str, upm: u16, glyphs: &[Glyph]) -> Vec<u8> {
    // glyph 0 = .notdef (empty), then the ASCII run
    let mut all: Vec<Glyph> = vec![Glyph { contours: vec![], advance: upm / 2 }];
    all.extend(glyphs.iter().cloned());
    let n = all.len() as u16;
    let last_char = 31 + glyphs.len() as u16;

    // glyf + loca
    let mut glyf = Vec::new();
    let mut loca: Vec<u32> = Vec::new();
    let mut bbs = Vec::new();
    let (mut max_pts, mut max_cont) = (0u16, 0u16);
    for g in &all {
        loca.push(glyf.len() as u32);
        let pts: Vec<(i16, i16)> = g.contours.iter().flatten().copied().collect();
        if pts.is_empty() {
            bbs.push(None);
            continue;
        }
        let bb = (
            pts.iter().map(|p| p.0).min().unwrap(),
            pts.iter().map(|p| p.1).min().unwrap(),
            pts.iter().map(|p| p.0).max().unwrap(),
            pts.iter().map(|p| p.1).max().unwrap(),
        );
        bbs.push(Some(bb));
        max_pts = max_pts.max(pts.len() as u16);
        max_cont = max_cont.max(g.contours.len() as u16);
        be16(&mut glyf, g.contours.len() as u16);
        for v in [bb.0, bb.1, bb.2, bb.3] {
            be16(&mut glyf, v as u16);
        }
        let mut end = 0u16;
        for c in &g.contours {
            end += c.len() as u16;
            be16(&mut glyf, end - 1);
        }
        be16(&mut glyf, 0); // no instructions
        glyf.extend(std::iter::repeat(1u8).take(pts.len())); // on curve, i16 deltas
        let mut prev = 0i32;
        for p in &pts {
            be16(&mut glyf, (p.0 as i32 - prev) as i16 as u16);
            prev = p.0 as i32;
        }
        prev = 0;
        for p in &pts {
            be16(&mut glyf, (p.1 as i32 - prev) as i16 as u16);
            prev = p.1 as i32;
        }
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
    }
    loca.push(glyf.len() as u32);
    let mut loca_b = Vec::new();
    for o in &loca {
        be32(&mut loca_b, *o);
    }
    let fbb = bbs.iter().flatten().fold((i16::MAX, i16::MAX, i16::MIN, i16::MIN), |a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
    let fbb = if fbb.0 > fbb.2 { (0, 0, 0, 0) } else { fbb };
    let adv_max = all.iter().map(|g| g.advance).max().unwrap_or(0);
    let min_lsb = bbs.iter().flatten().map(|b| b.0).min().unwrap_or(0);
    let min_rsb = all.iter().zip(&bbs).filter_map(|(g, b)| b.map(|b| g.advance as i16 - b.2)).min().unwrap_or(0);
    let avg = {
        let v: Vec<u32> = all.iter().skip(1).map(|g| g.advance as u32).filter(|a| *a > 0).collect();
        if v.is_empty() { 0 } else { (v.iter().sum::<u32>() / v.len() as u32) as u16 }
    };

    // hmtx
    let mut hmtx = Vec::new();
    for (g, b) in all.iter().zip(&bbs) {
        be16(&mut hmtx, g.advance);
        be16(&mut hmtx, b.map(|b| b.0).unwrap_or(0) as u16);
    }

    // head
    let mut head = Vec::new();
    be32(&mut head, 0x0001_0000);
    be32(&mut head, 0x0001_0000);
    be32(&mut head, 0); // checkSumAdjustment, set at the end
    be32(&mut head, 0x5F0F_3CF5);
    be16(&mut head, 0x000B);
    be16(&mut head, upm);
    head.extend([0u8; 16]); // created, modified
    for v in [fbb.0, fbb.1, fbb.2, fbb.3] {
        be16(&mut head, v as u16);
    }
    be16(&mut head, 0); // macStyle
    be16(&mut head, 6); // lowestRecPPEM
    be16(&mut head, 2); // fontDirectionHint
    be16(&mut head, 1); // long loca
    be16(&mut head, 0);

    // hhea
    let mut hhea = Vec::new();
    be32(&mut hhea, 0x0001_0000);
    be16(&mut hhea, upm);
    be16(&mut hhea, 0);
    be16(&mut hhea, 0);
    be16(&mut hhea, adv_max);
    be16(&mut hhea, min_lsb as u16);
    be16(&mut hhea, min_rsb as u16);
    be16(&mut hhea, fbb.2 as u16);
    be16(&mut hhea, 1);
    be16(&mut hhea, 0);
    be16(&mut hhea, 0);
    hhea.extend([0u8; 8]);
    be16(&mut hhea, 0);
    be16(&mut hhea, n);

    // maxp 1.0
    let mut maxp = Vec::new();
    be32(&mut maxp, 0x0001_0000);
    be16(&mut maxp, n);
    be16(&mut maxp, max_pts);
    be16(&mut maxp, max_cont);
    be16(&mut maxp, 0);
    be16(&mut maxp, 0);
    be16(&mut maxp, 2);
    for _ in 0..8 {
        be16(&mut maxp, 0);
    }

    // OS/2 version 4
    let mut os2 = Vec::new();
    be16(&mut os2, 4);
    be16(&mut os2, avg);
    be16(&mut os2, 400);
    be16(&mut os2, 5);
    be16(&mut os2, 0); // fsType: installable
    let q = |f: f32| (upm as f32 * f) as i16 as u16;
    for v in [q(0.65), q(0.6), 0, q(0.075), q(0.65), q(0.6), 0, q(0.35), q(0.05), q(0.25), 0] {
        be16(&mut os2, v); // sub/superscript, strikeout, family class
    }
    os2.extend([0u8; 10]); // panose
    be32(&mut os2, 1); // Basic Latin
    be32(&mut os2, 0);
    be32(&mut os2, 0);
    be32(&mut os2, 0);
    os2.extend(b"ACCV");
    be16(&mut os2, 0x40 | 0x80); // REGULAR | USE_TYPO_METRICS
    be16(&mut os2, 32);
    be16(&mut os2, last_char);
    be16(&mut os2, upm); // typo ascender
    be16(&mut os2, 0);
    be16(&mut os2, 0);
    be16(&mut os2, upm); // win ascent
    be16(&mut os2, 0);
    be32(&mut os2, 1); // Latin 1 code page
    be32(&mut os2, 0);
    be16(&mut os2, q(0.5));
    be16(&mut os2, q(0.7));
    be16(&mut os2, 0);
    be16(&mut os2, 32);
    be16(&mut os2, 1);

    // cmap: one format 4 subtable, 32..last -> 1.., then the 0xFFFF end
    let mut sub = Vec::new();
    let segs = 2u16;
    be16(&mut sub, 4);
    be16(&mut sub, 16 + 8 * segs);
    be16(&mut sub, 0);
    be16(&mut sub, segs * 2);
    be16(&mut sub, 4); // searchRange = 2 * 2^floor(log2 2)
    be16(&mut sub, 1);
    be16(&mut sub, 0);
    be16(&mut sub, last_char);
    be16(&mut sub, 0xFFFF);
    be16(&mut sub, 0);
    be16(&mut sub, 32);
    be16(&mut sub, 0xFFFF);
    be16(&mut sub, (1i32 - 32) as i16 as u16);
    be16(&mut sub, 1);
    be16(&mut sub, 0);
    be16(&mut sub, 0);
    let mut cmap = Vec::new();
    be16(&mut cmap, 0);
    be16(&mut cmap, 1);
    be16(&mut cmap, 3);
    be16(&mut cmap, 1);
    be32(&mut cmap, 12);
    cmap.extend(sub);

    // name
    let ps: String = family.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    let names: [(u16, String); 5] = [(1, family.to_string()), (2, "Regular".into()), (3, format!("{ps}-Regular")), (4, family.to_string()), (6, ps)];
    let mut strings = Vec::new();
    let mut recs = Vec::new();
    for (id, s) in &names {
        let enc: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        for v in [3u16, 1, 0x409, *id, enc.len() as u16, strings.len() as u16] {
            be16(&mut recs, v);
        }
        strings.extend(enc);
    }
    let mut name = Vec::new();
    be16(&mut name, 0);
    be16(&mut name, names.len() as u16);
    be16(&mut name, 6 + recs.len() as u16);
    name.extend(recs);
    name.extend(strings);

    // post 3.0
    let mut post = Vec::new();
    be32(&mut post, 0x0003_0000);
    post.extend([0u8; 28]);

    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"OS/2", os2), (b"cmap", cmap), (b"glyf", glyf), (b"head", head), (b"hhea", hhea),
        (b"hmtx", hmtx), (b"loca", loca_b), (b"maxp", maxp), (b"name", name), (b"post", post),
    ];
    tables.sort_by(|a, b| a.0.cmp(b.0));
    let nt = tables.len() as u16;
    let mut out = Vec::new();
    be32(&mut out, 0x0001_0000);
    be16(&mut out, nt);
    let es = 15 - nt.leading_zeros() as u16; // floor(log2 nt)
    be16(&mut out, 16 << es);
    be16(&mut out, es);
    be16(&mut out, nt * 16 - (16 << es));
    let mut off = 12 + 16 * nt as u32;
    let mut head_at = 0;
    for (tag, t) in &tables {
        out.extend(*tag);
        be32(&mut out, checksum(t));
        be32(&mut out, off);
        be32(&mut out, t.len() as u32);
        if *tag == b"head" {
            head_at = off as usize;
        }
        off += (t.len() as u32 + 3) & !3;
    }
    for (_, t) in &tables {
        out.extend(t);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    let adj = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
    out[head_at + 8..head_at + 12].copy_from_slice(&adj.to_be_bytes());
    out
}

fn be16(v: &mut Vec<u8>, x: u16) {
    v.extend(x.to_be_bytes());
}

fn be32(v: &mut Vec<u8>, x: u32) {
    v.extend(x.to_be_bytes());
}

fn checksum(b: &[u8]) -> u32 {
    let mut s = 0u32;
    for c in b.chunks(4) {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        s = s.wrapping_add(u32::from_be_bytes(w));
    }
    s
}

// ---------------------------------------------------------- bitmap tracing --

/// Outline a coverage bitmap (`cov[y * w + x]`, 0..255, y down): the region
/// at or above half coverage, sampled `up` times finer (bilinear) so the
/// edges follow the anti-aliasing, traced along pixel edges, then
/// simplified to within `tol` fine pixels. Returns contours in fine-pixel
/// units, y down, the covered side on the left (clockwise once y is
/// flipped up).
pub fn trace(cov: &[u8], w: usize, h: usize, up: usize, tol: f32) -> Vec<Vec<(f32, f32)>> {
    let (fw, fh) = (w * up, h * up);
    let at = |x: f32, y: f32| -> f32 {
        // sample at fine pixel centres, source pixel centres at k + 0.5
        let sx = (x / up as f32 - 0.5).clamp(0.0, w as f32 - 1.0);
        let sy = (y / up as f32 - 0.5).clamp(0.0, h as f32 - 1.0);
        let (x0, y0) = (sx.floor() as usize, sy.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
        let c = |x: usize, y: usize| cov[y * w + x] as f32;
        (c(x0, y0) * (1.0 - fx) + c(x1, y0) * fx) * (1.0 - fy) + (c(x0, y1) * (1.0 - fx) + c(x1, y1) * fx) * fy
    };
    let mut fill = vec![false; fw * fh];
    for y in 0..fh {
        for x in 0..fw {
            fill[y * fw + x] = at(x as f32 + 0.5, y as f32 + 0.5) >= 127.5;
        }
    }
    let f = |x: i64, y: i64| x >= 0 && y >= 0 && (x as usize) < fw && (y as usize) < fh && fill[y as usize * fw + x as usize];
    // directed edges, covered side on the left (y down): left of (dx, dy) is (dy, -dx)
    let mut out_edges: std::collections::HashMap<(i64, i64), Vec<(i64, i64)>> = std::collections::HashMap::new();
    for y in 0..fh as i64 {
        for x in 0..fw as i64 {
            if !f(x, y) {
                continue;
            }
            if !f(x, y - 1) {
                out_edges.entry((x + 1, y)).or_default().push((x, y));
            }
            if !f(x, y + 1) {
                out_edges.entry((x, y + 1)).or_default().push((x + 1, y + 1));
            }
            if !f(x - 1, y) {
                out_edges.entry((x, y)).or_default().push((x, y + 1));
            }
            if !f(x + 1, y) {
                out_edges.entry((x + 1, y + 1)).or_default().push((x + 1, y));
            }
        }
    }
    let mut starts: Vec<(i64, i64)> = out_edges.keys().copied().collect();
    starts.sort();
    let mut loops = Vec::new();
    for s in starts {
        while let Some(first) = out_edges.get_mut(&s).and_then(|v| v.pop()) {
            let mut lp = vec![s];
            let mut prev = s;
            let mut cur = first;
            while cur != s {
                lp.push(cur);
                let d = (cur.0 - prev.0, cur.1 - prev.1);
                let Some(nexts) = out_edges.get_mut(&cur) else { break };
                if nexts.is_empty() {
                    break;
                }
                // at a pinch point (two diagonal pixels) take the turn that keeps
                // the covered pixels apart: the left turn (covered side left)
                let left = (d.1, -d.0);
                let k = nexts.iter().position(|n| (n.0 - cur.0, n.1 - cur.1) == left).unwrap_or(0);
                let n = nexts.swap_remove(k);
                prev = cur;
                cur = n;
            }
            if lp.len() >= 4 {
                loops.push(simplify(&lp.iter().map(|p| (p.0 as f32, p.1 as f32)).collect::<Vec<_>>(), tol));
            }
        }
    }
    loops.retain(|l| l.len() >= 3);
    loops
}

/// Douglas-Peucker on a closed loop.
fn simplify(p: &[(f32, f32)], tol: f32) -> Vec<(f32, f32)> {
    // drop collinear points first
    let n = p.len();
    let mut q: Vec<(f32, f32)> = (0..n).filter(|&i| {
        let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
        ((b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0)).abs() > 1e-6
    }).map(|i| p[i]).collect();
    if q.len() < 4 || tol <= 0.0 {
        return q;
    }
    // split at the point farthest from the first
    let far = (1..q.len()).max_by(|&a, &b| d2(q[0], q[a]).total_cmp(&d2(q[0], q[b]))).unwrap_or(q.len() / 2);
    q.push(q[0]);
    let mut keep = vec![false; q.len()];
    keep[0] = true;
    keep[far] = true;
    keep[q.len() - 1] = true;
    dp(&q, 0, far, tol, &mut keep);
    dp(&q, far, q.len() - 1, tol, &mut keep);
    q.pop();
    q.iter().enumerate().filter(|(i, _)| keep[*i]).map(|(_, v)| *v).collect()
}

fn d2(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)
}

fn dp(p: &[(f32, f32)], a: usize, b: usize, tol: f32, keep: &mut [bool]) {
    if b <= a + 1 {
        return;
    }
    let (pa, pb) = (p[a], p[b]);
    let (dx, dy) = (pb.0 - pa.0, pb.1 - pa.1);
    let l = (dx * dx + dy * dy).sqrt();
    let mut best = (0.0f32, a);
    for (i, q) in p.iter().enumerate().take(b).skip(a + 1) {
        let d = if l < 1e-6 { d2(pa, *q).sqrt() } else { ((q.0 - pa.0) * dy - (q.1 - pa.1) * dx).abs() / l };
        if d > best.0 {
            best = (d, i);
        }
    }
    if best.0 > tol {
        keep[best.1] = true;
        dp(p, a, best.1, tol, keep);
        dp(p, best.1, b, tol, keep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_with_hole() {
        // 6x6, a ring two pixels thick around a 2x2 hole
        let mut cov = vec![0u8; 36];
        for y in 0..6 {
            for x in 0..6 {
                let ring = (1..5).contains(&x) && (1..5).contains(&y) && !((2..4).contains(&x) && (2..4).contains(&y));
                cov[y * 6 + x] = if ring { 255 } else { 0 };
            }
        }
        let l = trace(&cov, 6, 6, 1, 0.0);
        assert_eq!(l.len(), 2);
        // signed areas (y down, covered side left): opposite signs
        let area = |p: &Vec<(f32, f32)>| (0..p.len()).map(|i| { let (a, b) = (p[i], p[(i + 1) % p.len()]); a.0 * b.1 - b.0 * a.1 }).sum::<f32>() / 2.0;
        let (a0, a1) = (area(&l[0]), area(&l[1]));
        assert!(a0 * a1 < 0.0);
        assert_eq!(a0.abs().max(a1.abs()), 16.0);
        let font = build("t", 1000, &[Glyph { contours: vec![], advance: 300 }, Glyph { contours: vec![vec![(0, 0), (0, 500), (500, 500), (500, 0)]], advance: 600 }]);
        assert_eq!(&font[0..4], &[0, 1, 0, 0]);
        assert_eq!(checksum(&font), 0xB1B0_AFBA);
    }
}
