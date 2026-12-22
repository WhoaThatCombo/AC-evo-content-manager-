//! AC1 wheels -> EVO rims, rim blur and tyre meshes.
//!
//! Stock layout (the donor and ks_mazda_mx5_na): one rim mesh per corner side
//! (`rim_lf` / `rim_rf`, and `_lr` / `_rr` on staggered cars) and its blur
//! twin, centred on the wheel (no bones: the actor attaches them at
//! WHEEL_xx); a `.rimmesh` per axle naming its left / right meshes, blur
//! meshes and compatible `.tyremesh`es; a `.compatiblerim` naming the front
//! and rear rimmesh and tyremesh; one symmetric tyre mesh per size, attached
//! at TYRE_xx.
//!
//! Rims are written in the wheel frame (`Frame::to_wheel`: relative to the
//! wheel centre, car axes, small WHEEL node camber / toe removed). An axle
//! whose AC1 geometry has no blur gets its static rim in the blur slot.
//!
//! Tyres are generated: a surface of revolution (80 segments, like the stock
//! tyre) whose profile is the outer envelope of the AC1 tyre measured in the
//! wheel frame, at the AC1 model's width (the one it fits its rim at;
//! tyres.ini WIDTH is only the tread) and the tyres.ini RADIUS, reached by
//! stretching the sidewall so the bead stays on the rim. UVs follow the stock
//! convention, measured on the stock 215/35 R18 tyre: u = angle / 360 deg
//! around the axle, v = arc length along the profile normalised to 0..1 from
//! the +x bead to the -x bead (tread centre at 0.5).

use anyhow::Result;
use std::collections::BTreeMap;

use crate::ac1::kn5::Kn5;
use crate::car::frame::{self, Frame, CORNERS};
use crate::car::geometry::{self, Built, Geo, Inst, Section, Vert};
use crate::car::materials::{self, Kind, RimSlot, Templates, Tex};
use crate::files::Files;
use crate::io::pb::Msg;

pub struct Wheels {
    pub notes: Vec<String>,
    /// measured AC1 tyre radius per corner (wheel frame), for the report
    pub measured_radius: BTreeMap<String, f64>,
    /// written tyre radius per axle (front, rear)
    pub tyre_radius: [f64; 2],
    /// the materials the rim design's slots name (<BATCH>.material): path,
    /// kn5 material, slot - what a livery may repaint
    pub rim_mats: Vec<(String, usize, RimSlot)>,
}

/// One corner's rim or blur geometry in the wheel frame, by kn5 material.
fn corner_geo(insts: &[Inst], parts: &[usize], f: &Frame, c: &str, kind: Kind, k: &Kn5, h: &materials::Hints) -> BTreeMap<usize, Geo> {
    let mut by: BTreeMap<usize, Geo> = BTreeMap::new();
    let unrot = f.wheel_unrotate(c);
    let centre = f.wheel_centres.get(c).copied().unwrap_or([0.0; 3]);
    for &ii in parts {
        let i = &insts[ii];
        if i.corner != Some(c) {
            continue;
        }
        let Some(m) = k.materials.get(i.material) else { continue };
        if materials::kind_of(m, &i.node, true, i.blur, false, h) != kind {
            continue;
        }
        // AC1 world -> EVO -> wheel frame
        let to_evo = f.evo_m(&i.world);
        let to_wheel = frame::mul(&frame::mul(&to_evo, &frame::translation([-centre[0], -centre[1], -centre[2]])), &unrot);
        geometry::append(by.entry(i.material).or_default(), i.mesh, &to_wheel, 0);
    }
    for g in by.values_mut() {
        geometry::compact(g);
    }
    by
}

/// (axial x, radius) of every vertex of a corner's tyre, in the wheel frame,
/// centred on the tyre's own mid-plane; and that mid-plane's axial offset
/// from the WHEEL node (the ks AMG GT3 tyre sits 39 mm inboard of it).
fn tyre_points(insts: &[Inst], parts: &[usize], f: &Frame, c: &str, k: &Kn5, h: &materials::Hints) -> (Vec<(f64, f64)>, f64) {
    let geos = corner_geo(insts, parts, f, c, Kind::Tyre, k, h);
    let mut pts = Vec::new();
    for g in geos.values() {
        for v in &g.verts {
            let (x, y, z) = (v.pos[0] as f64, v.pos[1] as f64, v.pos[2] as f64);
            pts.push((x, (y * y + z * z).sqrt()));
        }
    }
    let lo = pts.iter().map(|p| p.0).fold(f64::MAX, f64::min);
    let hi = pts.iter().map(|p| p.0).fold(f64::MIN, f64::max);
    let mid = if pts.is_empty() { 0.0 } else { (lo + hi) / 2.0 };
    for p in &mut pts {
        p.0 -= mid;
    }
    (pts, mid)
}

/// The AC1 rim's outer radius at a corner (99th percentile: a valve stem
/// stands out), in the wheel frame.
fn rim_radius_of(insts: &[Inst], parts: &[usize], f: &Frame, c: &str, k: &Kn5, h: &materials::Hints) -> Option<f64> {
    let mut r: Vec<f64> = corner_geo(insts, parts, f, c, Kind::Rim, k, h).values()
        .flat_map(|g| g.verts.iter().map(|v| ((v.pos[1] * v.pos[1] + v.pos[2] * v.pos[2]) as f64).sqrt())).collect();
    if r.len() < 50 {
        return None;
    }
    r.sort_by(|a, b| a.total_cmp(b));
    Some(r[r.len() * 99 / 100])
}

/// Per corner, how far the AC1 tyre's mid-plane sits off the WHEEL node
/// along the axle (car x), where it is measurably off (> 2 mm): the WHEEL /
/// TYRE bones go there and the rims are written relative to it. A corner
/// without a tyre of its own mirrors the other side's.
pub fn tyre_offsets(insts: &[Inst], parts: &[usize], f: &Frame, k: &Kn5, h: &materials::Hints) -> BTreeMap<String, f64> {
    let mut own = BTreeMap::new();
    for c in CORNERS {
        let (pts, mid) = tyre_points(insts, parts, f, c, k, h);
        if pts.len() >= 50 {
            own.insert(c.to_string(), mid);
        }
    }
    let mut out = BTreeMap::new();
    for c in CORNERS {
        let other = match c { "LF" => "RF", "RF" => "LF", "LR" => "RR", _ => "LR" };
        let m = own.get(c).copied().or_else(|| own.get(other).map(|m| -m)).unwrap_or(0.0);
        if m.abs() > 0.002 {
            out.insert(c.to_string(), m);
        }
    }
    out
}

/// The outer profile of a tyre: (axial offset, radius) from the +x bead over
/// the tread to the -x bead, symmetric. `pts` = (axial, radius) samples.
/// Falls back to the stock 215/35 R18 profile shape.
pub fn profile(pts: &[(f64, f64)], radius: f64, width: f64, rim_radius: f64) -> Vec<(f64, f64)> {
    // stock profile (half, from the bead up to the tread centre), normalised:
    // x / half width, (r - bead r) / (R - bead r)
    const STOCK: [(f64, f64); 10] = [(0.877, 0.0), (0.98, 0.15), (1.0, 0.186), (0.997, 0.22), (0.975, 0.67), (0.929, 0.78), (0.866, 0.87), (0.772, 0.92), (0.673, 0.96), (0.0, 1.0)];
    let half = width / 2.0;
    let bead = rim_radius.min(radius - 0.02);
    let fallback = || -> Vec<(f64, f64)> { STOCK.iter().map(|(x, r)| (x * half, bead + r * (radius - bead))).collect() };
    if pts.len() < 50 {
        return mirror(&fallback());
    }
    let rmax = pts.iter().map(|p| p.1).fold(0.0, f64::max);
    let amax = pts.iter().map(|p| p.0.abs()).fold(0.0, f64::max);
    if rmax < 0.1 || amax < 0.02 {
        return mirror(&fallback());
    }
    // envelope around a centre on the profile's mid radius
    let rc = (bead.max(rmax * 0.6) + rmax) / 2.0;
    const N: usize = 48;
    let mut best = vec![None::<(f64, f64, f64)>; N + 1];
    for &(a, r) in pts {
        let (a, r) = (a.abs(), r);
        if r < bead * 0.98 {
            continue;
        }
        let (dx, dy) = (a, r - rc);
        let phi = dy.atan2(dx); // -pi/2 (down) .. pi/2 (up, tread centre)
        let t = ((phi + std::f64::consts::FRAC_PI_2) / std::f64::consts::PI * N as f64).round();
        if !(0.0..=N as f64).contains(&t) {
            continue;
        }
        // below the centre only the sidewall counts (not the inner liner)
        if phi < 0.0 && a < amax * 0.6 {
            continue;
        }
        let d = (dx * dx + dy * dy).sqrt();
        let slot = &mut best[t as usize];
        if slot.map(|s| d > s.0).unwrap_or(true) {
            *slot = Some((d, a, r));
        }
    }
    let mut ordered: Vec<(f64, f64)> = best.iter().flatten().map(|&(_, a, r)| (a, r)).collect();
    if ordered.len() < 6 {
        return mirror(&fallback());
    }
    // the tread centre point at a = 0
    let top = ordered.last().copied().unwrap_or((0.0, rmax));
    if top.0 > 1e-4 {
        ordered.push((0.0, top.1.max(rmax)));
    }
    // scale to the asked size: the width across, the radius along the
    // sidewall only - the bead stays where the AC1 model put it, on its rim
    let amax2 = ordered.iter().map(|p| p.0).fold(0.0, f64::max).max(1e-6);
    let rmax2 = ordered.iter().map(|p| p.1).fold(0.0, f64::max).max(1e-6);
    let rmin2 = ordered.iter().map(|p| p.1).fold(f64::MAX, f64::min);
    let radial = |r: f64| if rmax2 - rmin2 > 0.01 && radius - rmin2 > 0.01 { rmin2 + (r - rmin2) * (radius - rmin2) / (rmax2 - rmin2) } else { r * radius / rmax2 };
    let scaled: Vec<(f64, f64)> = ordered.iter().map(|&(a, r)| (a * half / amax2, radial(r))).collect();
    // thin to 10 points (the stock tyre has 19 for both halves), keeping
    // the ones farthest off the line so far: the shoulder corner stays
    // (every n-th point cut it and ballooned square tyres)
    mirror(&thin(&scaled, 10))
}

/// The `n` points of a polyline that keep its shape best: the ends, then
/// greedily the point farthest from the current simplified line.
fn thin(pts: &[(f64, f64)], n: usize) -> Vec<(f64, f64)> {
    if pts.len() <= n {
        return pts.to_vec();
    }
    let mut keep = vec![0, pts.len() - 1];
    while keep.len() < n {
        let mut best = (0.0, 0usize, 0usize);
        for (w, pair) in keep.windows(2).enumerate() {
            let (a, b) = (pts[pair[0]], pts[pair[1]]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l = (dx * dx + dy * dy).sqrt().max(1e-12);
            for i in pair[0] + 1..pair[1] {
                let d = ((pts[i].0 - a.0) * dy - (pts[i].1 - a.1) * dx).abs() / l;
                if d > best.0 {
                    best = (d, i, w + 1);
                }
            }
        }
        if best.1 == 0 {
            // the rest is straight: split the longest run (the ring count
            // stays, for the shading)
            let Some((w, pair)) = keep.windows(2).enumerate().max_by_key(|(_, p)| p[1] - p[0]) else { break };
            if pair[1] - pair[0] < 2 {
                break;
            }
            best = (0.0, (pair[0] + pair[1]) / 2, w + 1);
        }
        keep.insert(best.2, best.1);
    }
    keep.iter().map(|&i| pts[i]).collect()
}

/// The AC1 tyre's colour map re-laid onto the lathe tyre's UVs (u around
/// the wheel, v along the profile from the +x bead): every AC1 triangle is
/// drawn at its (angle, nearest profile point) with its own texture, the
/// one nearest the profile surface winning (the inner liner never covers
/// the sidewall). `sa`, `sr` scale the AC1 mesh to the fitted tyre. Without
/// this the sidewall lettering (Pirelli, Michelin, Goodyear...) was lost to
/// the stock blank tyre. None when the model covers too little of it.
fn bake_tyre(geos: &BTreeMap<usize, Geo>, k: &Kn5, tex: &Tex, skin: Option<&std::path::Path>, prof: &[(f64, f64)], mid: f64, sa: f64, sr: f64) -> Option<crate::io::texture::Image> {
    const W: usize = 2048;
    const H: usize = 512;
    let mut arc = vec![0f64];
    for w in prof.windows(2) {
        arc.push(arc.last().unwrap() + ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt());
    }
    let total = arc.last().copied().unwrap_or(0.0);
    if total <= 0.0 {
        return None;
    }
    // (profile fraction, distance to the profile)
    let project = |a: f64, r: f64| -> (f64, f64) {
        let mut best = (0.0, f64::MAX);
        for (i, w) in prof.windows(2).enumerate() {
            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            let l2 = (dx * dx + dy * dy).max(1e-12);
            let t = (((a - w[0].0) * dx + (r - w[0].1) * dy) / l2).clamp(0.0, 1.0);
            let (px, py) = (w[0].0 + t * dx, w[0].1 + t * dy);
            let d = ((a - px).powi(2) + (r - py).powi(2)).sqrt();
            if d < best.1 {
                best = ((arc[i] + t * l2.sqrt()) / total, d);
            }
        }
        best
    };
    let mut col = vec![[0u8; 3]; W * H];
    let mut depth = vec![f32::MAX; W * H];
    for (mi, g) in geos {
        let Some(m) = k.materials.get(*mi) else { continue };
        let Some(name) = m.texture("txDiffuse") else { continue };
        let Some((img, _, _)) = tex.image(name, skin) else { continue };
        let (iw, ih) = (img.w as usize, img.h as usize);
        let sample = |uv: [f32; 2]| -> [u8; 3] {
            let x = ((uv[0].rem_euclid(1.0) * iw as f32) as usize).min(iw - 1);
            let y = ((uv[1].rem_euclid(1.0) * ih as f32) as usize).min(ih - 1);
            let i = (y * iw + x) * 4;
            [img.px[i], img.px[i + 1], img.px[i + 2]]
        };
        // per vertex: target pixel (x, y), distance to the profile
        let tv: Vec<(f64, f64, f64)> = g.verts.iter().map(|v| {
            let (a, y, z) = (v.pos[0] as f64, v.pos[1] as f64, v.pos[2] as f64);
            let th = y.atan2(z);
            let (sv, d) = project((a - mid) * sa, (y * y + z * z).sqrt() * sr);
            ((th + std::f64::consts::PI) / std::f64::consts::TAU * W as f64, sv * H as f64, d)
        }).collect();
        for t in g.idx.chunks_exact(3) {
            let mut p = [tv[t[0] as usize], tv[t[1] as usize], tv[t[2] as usize]];
            if p.iter().all(|q| q.2 > 0.02) {
                continue;
            }
            let uv = [g.verts[t[0] as usize].uv, g.verts[t[1] as usize].uv, g.verts[t[2] as usize].uv];
            // across the seam: unwrap, then draw at both ends
            let lo = p.iter().map(|q| q.0).fold(f64::MAX, f64::min);
            for q in p.iter_mut() {
                if q.0 - lo > W as f64 / 2.0 {
                    q.0 -= W as f64;
                }
            }
            let den = (p[1].1 - p[2].1) * (p[0].0 - p[2].0) + (p[2].0 - p[1].0) * (p[0].1 - p[2].1);
            if den.abs() < 1e-9 {
                continue;
            }
            let (x0, x1) = (p.iter().map(|q| q.0).fold(f64::MAX, f64::min).floor() as i64, p.iter().map(|q| q.0).fold(f64::MIN, f64::max).ceil() as i64);
            let (y0, y1) = (p.iter().map(|q| q.1).fold(f64::MAX, f64::min).floor().max(0.0) as i64, p.iter().map(|q| q.1).fold(f64::MIN, f64::max).ceil().min(H as f64 - 1.0) as i64);
            if x1 - x0 > W as i64 / 4 {
                continue;
            }
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
                    let b0 = ((p[1].1 - p[2].1) * (fx - p[2].0) + (p[2].0 - p[1].0) * (fy - p[2].1)) / den;
                    let b1 = ((p[2].1 - p[0].1) * (fx - p[2].0) + (p[0].0 - p[2].0) * (fy - p[2].1)) / den;
                    let b2 = 1.0 - b0 - b1;
                    if b0 < -1e-6 || b1 < -1e-6 || b2 < -1e-6 {
                        continue;
                    }
                    let d = (b0 * p[0].2 + b1 * p[1].2 + b2 * p[2].2) as f32;
                    let i = y as usize * W + x.rem_euclid(W as i64) as usize;
                    if d < depth[i] {
                        let (b0, b1, b2) = (b0 as f32, b1 as f32, b2 as f32);
                        depth[i] = d;
                        col[i] = sample([uv[0][0] * b0 + uv[1][0] * b1 + uv[2][0] * b2, uv[0][1] * b0 + uv[1][1] * b1 + uv[2][1] * b2]);
                    }
                }
            }
        }
    }
    let filled = depth.iter().filter(|d| **d < f32::MAX).count();
    if filled < W * H / 2 {
        return None;
    }
    // holes: the nearest texel of the row, then the nearest filled row
    let mut row_ok = vec![false; H];
    for y in 0..H {
        let Some(first) = (0..W).find(|&x| depth[y * W + x] < f32::MAX) else { continue };
        row_ok[y] = true;
        // carried round the wheel from the last filled texel
        let mut last = col[y * W + first];
        for i in 0..W {
            let x = (first + i) % W;
            if depth[y * W + x] < f32::MAX {
                last = col[y * W + x];
            } else {
                col[y * W + x] = last;
            }
        }
    }
    for y in 0..H {
        if !row_ok[y] {
            if let Some(n) = (0..H).filter(|&r| row_ok[r]).min_by_key(|&r| (r as i64 - y as i64).abs()) {
                for x in 0..W {
                    col[y * W + x] = col[n * W + x];
                }
            }
        }
    }
    let px = col.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect();
    Some(crate::io::texture::Image { w: W as u32, h: H as u32, px })
}

/// The motion-blurred tyre: every row averaged around the wheel.
fn blur_tyre(img: &crate::io::texture::Image) -> crate::io::texture::Image {
    let (w, h) = (img.w as usize, img.h as usize);
    let mut px = Vec::with_capacity(64 * h * 4);
    for y in 0..h {
        let mut s = [0u64; 3];
        for x in 0..w {
            for c in 0..3 {
                s[c] += img.px[(y * w + x) * 4 + c] as u64;
            }
        }
        let m = [(s[0] / w as u64) as u8, (s[1] / w as u64) as u8, (s[2] / w as u64) as u8, 255];
        for _ in 0..64 {
            px.extend_from_slice(&m);
        }
    }
    crate::io::texture::Image { w: 64, h: h as u32, px }
}

/// Half profile (bead -> centre, +x side) -> full (+x bead .. -x bead).
fn mirror(h: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = h.to_vec();
    for p in h.iter().rev().skip(1) {
        out.push((-p.0, p.1));
    }
    out
}

/// A tyre mesh section from a profile (axial, radius), `seg` segments.
pub fn lathe(prof: &[(f64, f64)], seg: usize) -> Geo {
    let mut arc = vec![0f64];
    for w in prof.windows(2) {
        let d = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
        arc.push(arc.last().unwrap() + d);
    }
    let total = arc.last().copied().unwrap_or(1.0).max(1e-9);
    let np = prof.len();
    let mut g = Geo::default();
    for s in 0..=seg {
        let th = s as f64 / seg as f64 * std::f64::consts::TAU - std::f64::consts::PI;
        let (sn, cs) = th.sin_cos();
        for (j, &(a, r)) in prof.iter().enumerate() {
            // profile normal: perpendicular to the profile tangent, outward
            let (da, dr) = if j + 1 < np { (prof[j + 1].0 - a, prof[j + 1].1 - r) } else { (a - prof[j - 1].0, r - prof[j - 1].1) };
            let (na, nr) = { let l = (da * da + dr * dr).sqrt().max(1e-12); (dr / l, -da / l) };
            // going from +x to -x over the top, (dr, -da) points outward
            let pos = [a as f32, (r * sn) as f32, (r * cs) as f32];
            let nrm = [na as f32, (nr * sn) as f32, (nr * cs) as f32];
            // along u (the circumference); the sign (w) is set below
            let tan = [0.0, cs as f32, -sn as f32, 1.0];
            g.verts.push(Vert { pos, nrm, uv: [s as f32 / seg as f32, (arc[j] / total) as f32], uv1: [0.0; 2], tan, bone: 0, pad: 0 });
        }
    }
    for s in 0..seg {
        for j in 0..np - 1 {
            let a = (s * np + j) as u32;
            let b = ((s + 1) * np + j) as u32;
            // front faces: cross(b - a, c - a) along the normal, as on every
            // stock mesh (checked by the test below)
            g.idx.extend_from_slice(&[a, b, a + 1, b, b + 1, a + 1]);
        }
    }
    // w so that w x cross(N, T) runs along +dP/dv, as on every stock mesh
    // (tyres and discs measured: 1.000) and our body meshes; a fixed -1
    // (copied from the stock tyre, whose u runs the other way round) put
    // the bitangent along -dP/dv and flipped the green of the tyre
    // material's detail / scuff / damage normal layers
    crate::car::geometry::fix_handedness(&mut g, 0);
    g
}

/// Body vertices (not wheel / suspension / cockpit parts) inside the rubber
/// of a tyre of `radius` and half width `hw` at a corner, at rest: between
/// the rim radius and the tread (the validator's measure, src/validate/rigcheck.rs).
fn intrusion(insts: &[Inst], f: &Frame, c: &str, radius: f64, hw: f64) -> usize {
    let rim = f.tyre(c).rim_radius.min(radius - 0.03);
    let mut n = 0;
    for i in insts.iter().filter(|i| i.under == geometry::Under::Body && !i.cockpit) {
        let m = f.evo_m(&i.world);
        for v in 0..i.mesh.vertex_count {
            let p = i.mesh.position(v);
            let q = f.to_wheel(c, frame::xform(&m, [p[0] as f64, p[1] as f64, p[2] as f64]));
            let r = (q[1] * q[1] + q[2] * q[2]).sqrt();
            if q[0].abs() <= hw - 0.004 && r > rim + 0.015 && r < radius - 0.006 {
                n += 1;
            }
        }
    }
    n
}

fn nominal(rim_radius: f64) -> f64 {
    // AC1 RIM_RADIUS is "1 inch more than nominal" (tyres.ini comment)
    ((2.0 * rim_radius / 0.0254) - 1.0).round().clamp(10.0, 24.0)
}

fn round_to(v: f64, s: f64) -> f64 {
    (v / s).round() * s
}

/// Split a corner's geometry groups (kn5 material -> geometry) into the
/// stock batch slots, largest group first: on a rim the main opaque group
/// is EXT_RIM and everything else EXT_RIM_DECAL; on a blur mesh the main
/// see-through group (texture alpha, or AC1 blend / alpha test) is
/// EXT_RIM_BLUR, the main opaque one EXT_RIM_BLUR_STATIC and the next one
/// EXT_RIM_DECAL_BLUR. Further groups merge into the slot of their kind
/// (their geometry keeps its UVs; the slot wears its main group's material).
fn assign(groups: &BTreeMap<usize, Geo>, k: &Kn5, tex: &Tex, skin: Option<&(&str, std::path::PathBuf)>, blur: bool, merged: &mut usize) -> Vec<(RimSlot, usize, Geo)> {
    let mut order: Vec<(&usize, &Geo)> = groups.iter().collect();
    order.sort_by_key(|(mi, g)| (std::cmp::Reverse(g.tris()), **mi));
    let see_through = |mi: usize| -> bool {
        let m = &k.materials[mi];
        // a multimap's diffuse alpha is its detail mask, not coverage
        // (ks_lamborghini_huracan_gt3 EXT_Rim: the spokes lost EXT_RIM to
        // an 80-triangle hub part and showed its texture)
        let a = m.texture("txDiffuse").filter(|_| !(m.texture("txDetail").is_some() && materials::uses_detail(m)))
            .and_then(|d| tex.image(d, skin.map(|s| s.1.as_path()))).map(|(img, _, _)| materials::mean(&img)[3]).unwrap_or(1.0);
        m.blend_mode == 1 || m.alpha_tested || a < 0.9
    };
    let mut out: Vec<(RimSlot, usize, Geo)> = Vec::new();
    let mut put = |slot: RimSlot, mi: usize, g: &Geo, out: &mut Vec<(RimSlot, usize, Geo)>| {
        match out.iter_mut().find(|x| x.0 == slot) {
            Some(x) => {
                geometry::merge(&mut x.2, g);
                *merged += 1;
            }
            None => out.push((slot, mi, g.clone())),
        }
    };
    if !blur {
        // the main rim: the largest group that is not a see-through decal
        let main = order.iter().find(|(mi, _)| !see_through(**mi)).or(order.first()).map(|(mi, _)| **mi);
        for (mi, g) in &order {
            let slot = if Some(**mi) == main { RimSlot::Rim } else { RimSlot::Decal };
            put(slot, **mi, g, &mut out);
        }
    } else {
        for (mi, g) in &order {
            let slot = if see_through(**mi) {
                if out.iter().any(|x| x.0 == RimSlot::Blur) && !out.iter().any(|x| x.0 == RimSlot::DecalBlur) { RimSlot::DecalBlur } else { RimSlot::Blur }
            } else if !out.iter().any(|x| x.0 == RimSlot::BlurStatic) {
                RimSlot::BlurStatic
            } else {
                RimSlot::DecalBlur
            };
            put(slot, **mi, g, &mut out);
        }
    }
    out
}

/// Write rims, blur, tyres and their customisation files; point the actor at them.
#[allow(clippy::too_many_arguments)]
pub fn write(files: &mut Files, id: &str, stem: &str, k: &Kn5, insts: &[Inst], parts: &[usize], f: &Frame, h: &materials::Hints, tex: &mut Tex, t: &Templates, default_skin: Option<(&str, std::path::PathBuf)>, game: Option<&crate::validate::Game>) -> Result<Wheels> {
    let base = format!("content\\cars\\{id}");
    let mut notes = Vec::new();
    // (kn5 material, slot) -> material path; the first material of a slot is
    // <BATCH>.material (the rim design's slots name those), later ones
    // <BATCH>_<n>.material - the batch name itself is always exact
    let mut mats: BTreeMap<(usize, RimSlot), String> = BTreeMap::new();
    let mut used_names: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut rim_mats = Vec::new();
    let mut rim_paths: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut merged = 0usize;
    // the WHEEL bone sits on the tyre's mid-plane (body::plan): rims relative to it
    let offs = tyre_offsets(insts, parts, f, k, h);
    if !offs.is_empty() {
        notes.push(format!("wheels: AC1 tyres off the wheel node by {} - wheel bones moved there, rims kept in place",
            offs.iter().map(|(c, o)| format!("{c} {:+.0} mm", o * 1000.0)).collect::<Vec<_>>().join(", ")));
    }
    for c in CORNERS {
        let lc = c.to_lowercase();
        let mut rims = corner_geo(insts, parts, f, c, Kind::Rim, k, h);
        if rims.is_empty() {
            continue;
        }
        let mut blurs = corner_geo(insts, parts, f, c, Kind::RimBlur, k, h);
        if let Some(&o) = offs.get(c) {
            for g in rims.values_mut().chain(blurs.values_mut()) {
                for v in &mut g.verts {
                    v.pos[0] -= o as f32;
                }
            }
        }
        // rim mesh: the largest opaque material is EXT_RIM, the rest one
        // EXT_RIM_DECAL (stock rims carry exactly these two)
        let rim_slots = assign(&rims, k, tex, default_skin.as_ref(), false, &mut merged);
        // blur mesh: the see-through disc EXT_RIM_BLUR, the opaque rest
        // EXT_RIM_BLUR_STATIC (+ one EXT_RIM_DECAL_BLUR); without AC1 blur
        // the static rim is the whole rim (AC1 then shows the rim at every
        // speed) and the disc an empty batch
        let blur_slots = if blurs.is_empty() {
            rim_slots.iter().map(|(s, mi, g)| (if *s == RimSlot::Rim { RimSlot::BlurStatic } else { RimSlot::DecalBlur }, *mi, g.clone())).collect()
        } else {
            assign(&blurs, k, tex, default_skin.as_ref(), true, &mut merged)
        };
        let main_mi = rim_slots.first().map(|x| x.1).unwrap_or(0);
        for (file, slots, need) in [(format!("{stem}_rim_{lc}"), rim_slots, &[RimSlot::Rim][..]), (format!("{stem}_rim_blur_{lc}"), blur_slots, &[RimSlot::Blur, RimSlot::BlurStatic][..])] {
            let mut slots = slots;
            for n in need {
                if !slots.iter().any(|x| x.0 == *n) {
                    let ph = geometry::placeholder("", "");
                    slots.push((*n, main_mi, ph.geo));
                }
            }
            slots.sort_by_key(|x| x.0);
            let mut secs = Vec::new();
            for (slot, mi, g) in slots {
                let key = (mi, slot);
                if !mats.contains_key(&key) {
                    let batch = slot.batch();
                    let n = used_names.entry(batch).or_insert(0);
                    *n += 1;
                    let name = if *n == 1 { batch.to_string() } else { format!("{batch}_{n}") };
                    let mm = materials::build_rim(files, tex, t, &k.materials[mi], default_skin.clone(), slot);
                    let path = format!("{base}\\materials\\{name}.material");
                    files.put(&path, mm.encode());
                    if *n == 1 {
                        rim_mats.push((path.clone(), mi, slot));
                    }
                    mats.insert(key, path);
                }
                secs.push(Section { name: slot.batch().to_string(), material: mats[&key].clone(), geo: g });
            }
            let mut b = Built { bones: vec![], lods: vec![secs], lod_in: vec![0.0], skinned: false };
            geometry::make_lods(&mut b, &geometry::WHEEL_LODS);
            // every LOD keeps every batch (the renderer looks them up by name)
            for lod in b.lods.iter_mut() {
                for s in lod.iter_mut().filter(|s| s.geo.tris() == 0) {
                    s.geo = geometry::placeholder("", "").geo;
                }
            }
            let mp = format!("{base}\\meshes\\{file}.mesh");
            let tmpl = files.get(&format!("{base}\\meshes\\{stem}_rim_lf.mesh")).cloned();
            files.put(&mp, b.encode(tmpl.as_deref()));
            let e = rim_paths.entry(c.to_string()).or_default();
            if file.contains("_rim_blur_") { e.1 = mp } else { e.0 = mp }
        }
    }
    if merged > 0 {
        notes.push(format!("wheels: {merged} extra rim material group(s) merged into a stock batch (stock rims carry one material per batch)"));
    }
    // a corner without its own rim borrows the other side / the other axle's
    let fallback = |c: &str, rp: &BTreeMap<String, (String, String)>| -> (String, String) {
        let order: &[&str] = match c { "LF" => &["LF", "RF", "LR", "RR"], "RF" => &["RF", "LF", "RR", "LR"], "LR" => &["LR", "RR", "LF", "RF"], _ => &["RR", "LR", "RF", "LF"] };
        let rim = order.iter().filter_map(|o| rp.get(*o)).map(|x| x.0.clone()).find(|p| !p.is_empty()).unwrap_or_default();
        let blur = order.iter().filter_map(|o| rp.get(*o)).map(|x| x.1.clone()).find(|p| !p.is_empty()).unwrap_or_default();
        (rim, blur)
    };
    let mut paths: BTreeMap<&str, (String, String)> = CORNERS.iter().map(|c| (*c, fallback(c, &rim_paths))).collect();
    if paths.values().all(|p| p.0.is_empty()) {
        // no rim in the model (ma_t180_typef: tyres on bare hubs): empty rims
        // on the donor's rim materials, and the tyres still made from the
        // model's own. Before, the whole stage stopped here and the car kept
        // the donor's rims AND tyres (an Abarth's, 9 cm short of the ground).
        let donor = files.get(&format!("{base}\\meshes\\{stem}_rim_lf.mesh")).cloned();
        let mats: BTreeMap<String, String> = donor.as_deref().and_then(|b| Msg::parse(b).ok())
            .and_then(|m| m.subs(5).into_iter().next())
            .map(|lod| lod.subs(4).into_iter().filter_map(|s| Some((s.str(1)?, s.str(4)?))).collect())
            .unwrap_or_default();
        let mat = |slot: RimSlot| mats.get(slot.batch()).cloned().or_else(|| mats.values().next().cloned()).unwrap_or_default();
        for c in CORNERS {
            let lc = c.to_lowercase();
            for (file, slots) in [(format!("{stem}_rim_{lc}"), vec![RimSlot::Rim]), (format!("{stem}_rim_blur_{lc}"), vec![RimSlot::Blur, RimSlot::BlurStatic])] {
                let secs: Vec<Section> = slots.iter().map(|s| geometry::placeholder(&mat(*s), s.batch())).collect();
                let b = Built { bones: vec![], lods: vec![secs], lod_in: vec![0.0], skinned: false };
                let mp = format!("{base}\\meshes\\{file}.mesh");
                files.put(&mp, b.encode(donor.as_deref()));
                let e = paths.get_mut(c).unwrap();
                if file.contains("_rim_blur_") { e.1 = mp } else { e.0 = mp }
            }
        }
        notes.push("wheels: no rim geometry under WHEEL_xx - empty rims, the model's tyres".into());
    }
    // tyres
    let mut measured = BTreeMap::new();
    let mut tyre_meshes: [String; 2] = Default::default();
    let tyre_mat = "content\\cars\\common_assets\\parts\\tyres\\materials\\EXT_TYRE.material".to_string();
    let tyre_mat = if game.map(|g| g.has(&tyre_mat)).unwrap_or(true) { tyre_mat } else { format!("{base}\\materials\\EXT_TYRE.material") };
    let mut sizes = [(0.0, 0.0, 0.0); 2];
    let mut baked: [Option<crate::io::texture::Image>; 2] = [None, None];
    for (ax, (c1, c2)) in [("LF", "RF"), ("LR", "RR")].iter().enumerate() {
        let ty = f.tyres[ax];
        let (mut pts, mut mid) = tyre_points(insts, parts, f, c1, k, h);
        let mut from = *c1;
        if pts.len() < 50 {
            (pts, mid) = tyre_points(insts, parts, f, c2, k, h);
            from = *c2;
        }
        if !pts.is_empty() {
            let r = pts.iter().map(|p| p.1).fold(0.0, f64::max);
            measured.insert(c1.to_string(), r);
            if (r - ty.radius).abs() / ty.radius > 0.03 {
                notes.push(format!("wheels: the AC1 {c1} tyre is {r:.3} m in radius, tyres.ini says {:.3} m (tyres.ini wins)", ty.radius));
            }
        } else {
            notes.push(format!("wheels: no tyre mesh under WHEEL_{c1} - stock profile"));
        }
        // the drawn tyre: the AC1 model's own width, the one it was modelled
        // to fit its rim at (tyres.ini WIDTH is the tread: Kunos draws the
        // sidewalls 10-25 % wider, and a tyre squeezed to it left the rim
        // flange standing proud of the sidewall); tyres.ini radius, the
        // ground contact. The size label stays the tyres.ini one.
        let mut draw_w = ty.width;
        if pts.len() >= 50 {
            let kw = pts.iter().map(|p| p.0.abs()).fold(0.0, f64::max);
            // a model tyre far off the tread width was measured wrong (stray
            // parts in the tyre material): the tread width then
            if (0.7..=1.6).contains(&(kw * 2.0 / ty.width)) {
                draw_w = kw * 2.0;
            } else {
                notes.push(format!("wheels: the AC1 {} tyre measures {:.3} m wide against a {:.3} m tread - drawn at the tread width",
                    if ax == 0 { "front" } else { "rear" }, kw * 2.0, ty.width));
            }
            if (draw_w - ty.width).abs() / ty.width > 0.05 {
                notes.push(format!("wheels: {} tyre drawn {:.3} m wide as the AC1 model (tyres.ini WIDTH {:.3} m is the tread)",
                    if ax == 0 { "front" } else { "rear" }, draw_w, ty.width));
            }
            let ours = intrusion(insts, f, c1, ty.radius, draw_w / 2.0) + intrusion(insts, f, c2, ty.radius, draw_w / 2.0);
            if ours >= 25 {
                notes.push(format!("wheels: {} tyres put {ours} body vertices inside the tyre at rest", if ax == 0 { "front" } else { "rear" }));
            }
        }
        // the bead: the rim tyres.ini names, unless the model's rim is smaller
        // (bdc_streetspec_s14_v4: RIM_RADIUS 0.275 on a 0.236 m rim - the
        // tyre's lower sidewall was cut and a 23 mm ring showed above the rim)
        let model_rim = rim_radius_of(insts, parts, f, c1, k, h).or_else(|| rim_radius_of(insts, parts, f, c2, k, h));
        let bead_r = model_rim.map(|m| m.min(ty.rim_radius)).unwrap_or(ty.rim_radius);
        if bead_r < ty.rim_radius - 0.01 {
            notes.push(format!("wheels: {} rim is {:.3} m in the model, tyres.ini RIM_RADIUS {:.3} m - the tyre reaches down to the model's rim",
                if ax == 0 { "front" } else { "rear" }, bead_r, ty.rim_radius));
        }
        let prof = profile(&pts, ty.radius, draw_w, bead_r);
        if pts.len() >= 50 {
            let amax = pts.iter().map(|p| p.0.abs()).fold(0.0, f64::max).max(1e-3);
            let rmax = pts.iter().map(|p| p.1).fold(0.0, f64::max).max(1e-3);
            let geos = corner_geo(insts, parts, f, from, Kind::Tyre, k, h);
            baked[ax] = bake_tyre(&geos, k, tex, default_skin.as_ref().map(|s| s.1.as_path()), &prof, mid, draw_w / 2.0 / amax, ty.radius / rmax);
        }
        let g = lathe(&prof, 80);
        let rim_in = nominal(ty.rim_radius);
        let w_mm = (ty.width * 1000.0).round();
        let ratio = round_to(((ty.radius - rim_in * 0.0254 / 2.0) / ty.width * 100.0).clamp(20.0, 90.0), 5.0);
        sizes[ax] = (w_mm, ratio, rim_in);
        let tag = format!("{}_{}_{}", w_mm as u32, ratio as u32, rim_in as u32);
        let dir = format!("{base}\\parts\\tyres\\meshes\\{tag}");
        let mp = format!("{dir}\\tyre_{tag}{}.mesh", if ax == 1 { "_r" } else { "" });
        let mut b = Built { bones: vec![], lods: vec![vec![Section { name: "EXT_TYRE".into(), material: tyre_mat.clone(), geo: g }]], lod_in: vec![0.0], skinned: false };
        geometry::make_lods(&mut b, &geometry::WHEEL_LODS);
        files.put(&mp, b.encode(None));
        tyre_meshes[ax] = mp;
    }
    // the AC1 tyre's look in the car's own tyre textures (both axles share
    // one texture set: the front's, else the rear's)
    if let Some(img) = baked[0].as_ref().or(baked[1].as_ref()) {
        let lists: Vec<String> = files.under(&base).into_iter().filter(|p| p.to_lowercase().ends_with(".tyretextures")).collect();
        let mut n = 0;
        for tt in lists {
            let Some(m) = files.get(&tt).and_then(|b| Msg::parse(b).ok()) else { continue };
            // f5 the colour map, f9 its motion-blurred twin; only the car's own
            for (field, blur) in [(5, false), (9, true)] {
                if let Some(c) = m.str(field).filter(|c| c.to_lowercase().starts_with(&base.to_lowercase())) {
                    let im = if blur { blur_tyre(img) } else { img.clone() };
                    tex.put_colour(files, &c, &im, "AC1 tyre (baked onto the lathe tyre)");
                    n += 1;
                }
            }
            // the normal maps (f6, f8, blurred f10, f12) flat: the stock road
            // set's sidewall ribs and tread blocks are not the AC1 tyre's
            // (an F1 slick wore a ribbed road sidewall)
            for field in [6, 8, 10, 12] {
                if let Some(c) = m.str(field).filter(|c| c.to_lowercase().starts_with(&base.to_lowercase())) {
                    tex.put_flat_normal(files, &c, "flat tyre normal");
                }
            }
        }
        if n > 0 {
            notes.push("wheels: the AC1 tyre's colour map baked onto the tyre (sidewall lettering kept)".into());
        }
    }
    // the donor's tyremesh as the template (textures list, shadow texture)
    let donor_tm = files.under(&base).into_iter().find(|p| p.to_lowercase().ends_with(".tyremesh"));
    let tm_tmpl = donor_tm.as_ref().and_then(|p| files.get(p)).and_then(|b| Msg::parse(b).ok()).unwrap_or_default();
    let mut tyremesh = [String::new(), String::new()];
    for ax in 0..2 {
        let ty = f.tyres[ax];
        let (w, r, d) = sizes[ax];
        let mut m = tm_tmpl.clone();
        m.set_f32(2, w as f32);
        m.set_f32(3, r as f32);
        m.set_f32(4, d as f32);
        m.set_f32(5, (ty.width * 1.3) as f32);
        m.set_f32(10, (ty.radius * 2.0) as f32);
        m.set_f32(6, -(ty.radius as f32));
        m.set_str(7, &tyre_meshes[ax]);
        let p = tyre_meshes[ax].replace(".mesh", ".tyremesh");
        files.put(&p, m.encode());
        tyremesh[ax] = p;
    }
    if let Some(d) = donor_tm {
        if !tyremesh.iter().any(|p| p.eq_ignore_ascii_case(&d)) {
            files.remove(&d);
        }
    }
    // rimmesh per axle
    let donor_rm = files.under(&format!("{base}\\skins")).into_iter().find(|p| p.to_lowercase().ends_with(".rimmesh"));
    let rm_tmpl = donor_rm.as_ref().and_then(|p| files.get(p)).and_then(|b| Msg::parse(b).ok()).unwrap_or_default();
    let mut rimmesh = [String::new(), String::new()];
    for (ax, (l, r)) in [("LF", "RF"), ("LR", "RR")].iter().enumerate() {
        let (w, _, d) = sizes[ax];
        let rim_w = round_to(w / 25.4 * 0.85, 0.5);
        let mut m = rm_tmpl.clone();
        m.set_f32(2, d as f32);
        m.set_f32(3, rim_w as f32);
        m.set_str(5, &paths[l].0);
        m.set_str(6, &paths[r].0);
        m.set_str(7, &paths[l].1);
        m.set_str(8, &paths[r].1);
        m.remove(9);
        m.push(9, crate::io::pb::Val::Bytes(tyremesh[ax].as_bytes().to_vec()));
        let p = format!("{base}\\skins\\rim_{stem}_{}{}jx{}.rimmesh", if ax == 0 { "f_" } else { "r_" }, rim_w, d as u32);
        files.put(&p, m.encode());
        rimmesh[ax] = p;
    }
    if let Some(d) = donor_rm {
        files.remove(&d);
    }
    // compatible rim
    if let Some(cr) = files.under(&format!("{base}\\skins")).into_iter().find(|p| p.to_lowercase().ends_with(".compatiblerim")) {
        let mut m = Msg::parse(files.get(&cr).unwrap())?;
        m.set_str(1, &rimmesh[0]);
        m.remove(3);
        m.set_str(4, &rimmesh[1]);
        m.remove(6);
        // keep field order: 1, 3, 4, 6, 7, 10
        let rest: Vec<_> = m.fields.drain(..).collect();
        for fl in rest {
            let n = fl.num;
            m.fields.push(fl);
            if n == 1 {
                m.push(3, crate::io::pb::Val::Bytes(tyremesh[0].as_bytes().to_vec()));
            }
            if n == 4 {
                m.push(6, crate::io::pb::Val::Bytes(tyremesh[1].as_bytes().to_vec()));
            }
        }
        files.put(&cr, m.encode());
    }
    // the actor's base meshes
    let ap = format!("{base}\\{id}.actor");
    if let Some(ab) = files.get(&ap).cloned() {
        let mut a = Msg::parse(&ab)?;
        let car = a.msg_mut(103)?;
        let bm = car.msg_mut(12)?;
        let set = |bm: &mut Msg, field: u32, mesh: &str| -> Result<()> {
            let s = bm.msg_mut(field)?;
            s.set_str(1, mesh);
            Ok(())
        };
        // tyres f2..f5, rims f6..f9, blur f18..f21 (LF, RF, LR, RR)
        for (i, c) in CORNERS.iter().enumerate() {
            set(bm, 2 + i as u32, &tyre_meshes[if c.ends_with('F') { 0 } else { 1 }])?;
            set(bm, 6 + i as u32, &paths[c].0)?;
            set(bm, 18 + i as u32, &paths[c].1)?;
        }
        files.put(&ap, a.encode());
    }
    notes.push(format!("wheels: tyres {}/{}R{} front, {}/{}R{} rear; rims {} meshes", sizes[0].0, sizes[0].1, sizes[0].2, sizes[1].0, sizes[1].1, sizes[1].2,
        rim_paths.values().map(|p| (!p.0.is_empty()) as usize + (!p.1.is_empty()) as usize).sum::<usize>()));
    Ok(Wheels { notes, measured_radius: measured, tyre_radius: [f.tyres[0].radius, f.tyres[1].radius], rim_mats })
}

/// The radius of a written tyre mesh (LOD0, wheel frame): max over vertices.
pub fn mesh_radius(mesh: &[u8]) -> Option<f64> {
    let top = Msg::parse(mesh).ok()?;
    let lod = top.subs(5).into_iter().next()?;
    let p = lod.bytes(5)?;
    let v: Vec<f32> = p.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    Some(v.chunks_exact(3).map(|c| ((c[1] * c[1] + c[2] * c[2]) as f64).sqrt()).fold(0.0, f64::max))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tyre_is_sized_and_outward() {
        let prof = profile(&[], 0.3, 0.2, 0.2);
        let g = lathe(&prof, 80);
        let r = g.verts.iter().map(|v| ((v.pos[1] * v.pos[1] + v.pos[2] * v.pos[2]) as f64).sqrt()).fold(0.0, f64::max);
        assert!((r - 0.3).abs() < 1e-4, "{r}");
        let w = g.verts.iter().map(|v| v.pos[0].abs()).fold(0.0, f32::max);
        assert!((w - 0.1).abs() < 1e-4, "{w}");
        // a tread triangle faces away from the axle
        let t = &g.idx[..3];
        let p = |i: u32| g.verts[i as usize].pos;
        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let v = g.verts[t[0] as usize].nrm;
        assert!(n[0] * v[0] + n[1] * v[1] + n[2] * v[2] > 0.0);
        // uv law
        assert!(g.verts.iter().all(|v| (0.0..=1.0).contains(&v.uv[1])));        // the bitangent w x cross(N, T) runs along +dP/dv (stock: 1.000)
        let (i0, i1) = (g.idx[0] as usize, g.idx[2] as usize);
        let (v0, v1) = (g.verts[i0], g.verts[i1]);
        let dp = [v1.pos[0] - v0.pos[0], v1.pos[1] - v0.pos[1], v1.pos[2] - v0.pos[2]];
        let dv = v1.uv[1] - v0.uv[1];
        let (nn, tt) = (v0.nrm, v0.tan);
        let bt = [nn[1] * tt[2] - nn[2] * tt[1], nn[2] * tt[0] - nn[0] * tt[2], nn[0] * tt[1] - nn[1] * tt[0]];
        let s = tt[3] * (bt[0] * dp[0] + bt[1] * dp[1] + bt[2] * dp[2]) * dv.signum();
        assert!(dv != 0.0 && s > 0.0, "{s}");
    }

    #[test]
    fn measured_tyre_keeps_its_bead_on_the_rim() {
        // a 0.30 m model tyre asked for at 0.33 m: the sidewall stretches,
        // the bead stays where the model has it
        let mut pts = Vec::new();
        for i in 0..=40 {
            let t = i as f64 / 40.0 * std::f64::consts::PI;
            pts.push((0.1 * t.sin(), 0.25 - 0.05 * t.cos()));
            pts.push((-0.1 * t.sin(), 0.25 - 0.05 * t.cos()));
        }
        let lo = |p: &[(f64, f64)]| p.iter().map(|p| p.1).fold(f64::MAX, f64::min);
        let as_modelled = profile(&pts, 0.30, 0.2, 0.19);
        let prof = profile(&pts, 0.33, 0.2, 0.19);
        let rmax = prof.iter().map(|p| p.1).fold(0.0, f64::max);
        assert!((lo(&prof) - lo(&as_modelled)).abs() < 1e-9, "bead moved: {} vs {}", lo(&prof), lo(&as_modelled));
        assert!((rmax - 0.33).abs() < 1e-6, "radius {rmax}");
    }

    #[test]
    fn thinning_keeps_the_shoulder() {
        // a square tyre half: sidewall straight up, then a flat tread
        let mut pts: Vec<(f64, f64)> = (0..30).map(|i| (0.1, 0.2 + i as f64 * 0.1 / 29.0)).collect();
        pts.extend((1..30).map(|i| (0.1 - i as f64 * 0.1 / 29.0, 0.3)));
        let t = thin(&pts, 10);
        assert_eq!(t.len(), 10);
        assert!(t.contains(&pts[29]), "{t:?}");
        assert_eq!(t[0], pts[0]);
        assert_eq!(*t.last().unwrap(), *pts.last().unwrap());
    }
}
