//! dev: which way does a tangent-space normal map's green channel point?
//!
//! A tangent-space normal map is the gradient field of a height map, so it
//! is curl-free under the right green convention. With u to the right and
//! v down the image, x = R and y = G decoded to -1..1 and slopes gx = x/z,
//! gy = y/z: a = d(gy)/du, b = d(gx)/dv. Green pointing DOWN the image
//! (DirectX, Y-) makes (gx, gy) a gradient, a = b; green pointing UP
//! (OpenGL, Y+) makes (gx, -gy) one, a = -b. `ratio` = sum|a - b| /
//! sum|a + b|: below 1 = Y- (DirectX), above 1 = Y+ (OpenGL), assuming red
//! points right (X+). Curl only sees the product of the red and green
//! signs: X+Y- and X-Y+ both read below 1.
//!
//! Mesh modes check the tangent frame the maps ride on, per triangle (area
//! weighted): share with T along +dP/du, and with the bitangent
//! (cross(N, T), times w where the mesh has it) along +dP/dv (v down).
//!
//! cargo run --release --example dev -- nrmcurl kn5 <file.kn5>...       AC1 txNormal maps
//! cargo run --release --example dev -- nrmcurl evo <file.texture>...   EVO maps (BC6H/BC7/BC1)
//! cargo run --release --example dev -- nrmcurl kn5mesh <file.kn5>...
//! cargo run --release --example dev -- nrmcurl evomesh <file.mesh>...
//! cargo run --release --example dev -- nrmcurl kn5frame <file.kn5>...  map ratio vs its meshes' T
//! cargo run --release --example dev -- nrmcurl twin <kn5> <name.dds> <stock .texture>
//! cargo run --release --example dev -- nrmcurl tyre <stock tyre .mesh>...
//! cargo run --release --example dev -- nrmcurl lathe                   the converter's tyre
//!
//! RESULT (2026-12-19): the green convention is the SAME; maps are copied
//! channel for channel, correctly.
//!
//! - Shaders. AC1 ksPerPixelNM (DXBC disassembly): B = cross(T, N), n =
//!   x T + y B + z N. EVO uber shader (DXIL, evoview shader notes): B =
//!   cross(T, N) * w, same decode. One formula; EVO only adds w.
//! - Mesh frames. EVO stock (mx5 na, f2004, every common tyre and disc
//!   mesh): T along +dP/du 0.999, w cross(N,T) along +dP/dv 1.000, so EVO
//!   green tilts toward -v (image up). AC1 kn5 (miata, f2004, ...):
//!   cross(N,T) along +dP/dv 0.99-1.00, so AC1 green also tilts toward -v.
//!   The converter sets w so w cross(N,T) runs along +dP/dv (geometry.rs
//!   fix_handedness): w = +1 on AC1 data, the EVO bitangent equals AC1's.
//! - Maps. EVO stock: 119 of 125 maps Y+ (ratio > 1), pooled ratio 1.99.
//!   AC1 Kunos (115 cars, 1818 maps): 929 below 1, 889 above, no image-space
//!   convention, because AC1 kn5 tangents run along -dP/du on most surfaces
//!   (550 of 565 maps whose meshes agree run on T = -U).
//! - Twins. f2004 EXT_Wood_NM vs EVO ext_wood_nm: R +0.91, G +0.94 corr;
//!   EXT_Decal_NM vs ext_decals_nm: R +0.40, G +0.91. The game's own port
//!   kept the green channel as it was.
//!
//! Not green, found on the way: AC1's T = -U is carried over as is, so a
//! converted car shades red exactly as AC1 does, where stock EVO meshes use
//! T = +U (the game's f2004 wood ships the AC1 pixels on T = +U). And the
//! generated lathe tyre (wheels.rs, w = -1) has w cross(N,T) along -dP/dv
//! (lathe mode: 0.000 vs stock 1.000): its u runs the other way round from
//! the stock tyre's, so the stock tyre's w = -1 does not fit it.

use aceconv::ac1::kn5::{self, Node, NodeKind};
use aceconv::io::pb::{self, Msg};
use aceconv::io::texture::Image;

/// (sum|a-b|, sum|a+b|, pixels used)
fn curl(img: &Image) -> (f64, f64, usize) {
    // half resolution: averages out most of the block-compression noise
    let (w, h) = ((img.w / 2) as usize, (img.h / 2) as usize);
    if w < 8 || h < 8 {
        return (0.0, 0.0, 0);
    }
    let mut gx = vec![f64::NAN; w * h];
    let mut gy = vec![f64::NAN; w * h];
    for y in 0..h {
        for x in 0..w {
            let (mut r, mut g) = (0.0, 0.0);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let o = ((2 * y + dy) * img.w as usize + 2 * x + dx) * 4;
                r += img.px[o] as f64;
                g += img.px[o + 1] as f64;
            }
            let (nx, ny) = (r / 4.0 / 127.5 - 1.0, g / 4.0 / 127.5 - 1.0);
            let zz = 1.0 - nx * nx - ny * ny;
            if zz > 0.25 {
                let z = zz.sqrt();
                gx[y * w + x] = nx / z;
                gy[y * w + x] = ny / z;
            }
        }
    }
    let (mut sm, mut sp, mut n) = (0.0, 0.0, 0usize);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let a = (gy[y * w + x + 1] - gy[y * w + x - 1]) / 2.0;
            let b = (gx[(y + 1) * w + x] - gx[(y - 1) * w + x]) / 2.0;
            // NaN (steep / invalid texel) and island-border jumps drop out
            if !(a.abs() < 0.5 && b.abs() < 0.5) {
                continue;
            }
            if a.abs() + b.abs() < 0.004 {
                continue;
            }
            sm += (a - b).abs();
            sp += (a + b).abs();
            n += 1;
        }
    }
    (sm, sp, n)
}

fn report(name: &str, img: &Image, tot: &mut [f64; 4]) {
    let (sm, sp, n) = curl(img);
    if n < 500 || sp + sm == 0.0 {
        println!("{name}\t{}x{}\tflat / too few texels ({n})", img.w, img.h);
        return;
    }
    let r = sm / sp;
    let mean = |c: usize| img.px.chunks_exact(4).map(|p| p[c] as f64).sum::<f64>() / (img.w * img.h) as f64;
    println!("{name}\t{}x{}\tratio {r:.3}\t{}\tn {n}\tmean RGB {:.0} {:.0} {:.0}", img.w, img.h, if r < 1.0 { "Y- (DX)" } else { "Y+ (GL)" }, mean(0), mean(1), mean(2));
    tot[0] += sm;
    tot[1] += sp;
    tot[if r < 1.0 { 2 } else { 3 }] += 1.0;
}

/// EVO .texture header + .texturemips -> RGBA8 of the first mip at most
/// `maxdim`, de-tiled (one 64 KiB page per tile, tiles row-major, tile row
/// pitch inside a page), as evoview's `read_texture_lod`.
fn evo_texture(path: &str, maxdim: u32) -> anyhow::Result<Image> {
    let hdr = std::fs::read(path)?;
    let raw = std::fs::read(format!("{path}mips"))?;
    let m = Msg::parse(&hdr)?;
    let (w, h) = (m.varint(1).unwrap_or(0) as u32, m.varint(2).unwrap_or(0) as u32);
    let mips = m.varint(3).unwrap_or(1) as u32;
    let fmt = m.varint(4).unwrap_or(0);
    let (bb, tw, th) = match fmt {
        26 | 33 | 34 => (16usize, 256u32, 256u32),
        12 | 13 | 27 => (8, 512, 256),
        f => anyhow::bail!("format {f} not handled"),
    };
    const PAGE: usize = 65536;
    let rowb = |w: u32| (w.div_ceil(4).max(1) as usize) * bb;
    let mut off = 0usize;
    for l in 0..mips {
        let (mw, mh) = ((w >> l).max(1), (h >> l).max(1));
        let (cols, rows) = (mw.div_ceil(tw).max(1) as usize, mh.div_ceil(th).max(1) as usize);
        if mw.max(mh) > maxdim && l + 1 < mips {
            off += cols * rows * PAGE;
            continue;
        }
        let (rb, trb) = (rowb(mw), rowb(tw));
        let need = rb * mh.div_ceil(4) as usize;
        let mut lin = vec![0u8; need];
        for r in 0..rows {
            for c in 0..cols {
                let page = off + (r * cols + c) * PAGE;
                let keep_w = rowb(tw.min(mw - c as u32 * tw));
                let keep_h = th.min(mh - r as u32 * th).div_ceil(4) as usize;
                for y in 0..keep_h {
                    let (s, d) = (page + y * trb, (r * (th / 4) as usize + y) * rb + c * trb);
                    anyhow::ensure!(s + keep_w <= raw.len(), "texturemips truncated");
                    lin[d..d + keep_w].copy_from_slice(&raw[s..s + keep_w]);
                }
            }
        }
        let (pw, ph) = (mw.div_ceil(4) as usize * 4, mh.div_ceil(4) as usize * 4);
        let mut words = vec![0u32; pw * ph];
        let r = match fmt {
            26 => texture2ddecoder::decode_bc6(&lin, pw, ph, &mut words, false),
            33 | 34 => texture2ddecoder::decode_bc7(&lin, pw, ph, &mut words),
            27 => texture2ddecoder::decode_bc4(&lin, pw, ph, &mut words),
            _ => texture2ddecoder::decode_bc1(&lin, pw, ph, &mut words),
        };
        r.map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut px = Vec::with_capacity((mw * mh * 4) as usize);
        for y in 0..mh as usize {
            for x in 0..mw as usize {
                let v = words[y * pw + x];
                px.extend_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]);
            }
        }
        return Ok(Image { w: mw, h: mh, px });
    }
    anyhow::bail!("no mip")
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn d3(v: [f32; 3]) -> [f64; 3] { [v[0] as f64, v[1] as f64, v[2] as f64] }

/// One triangle into [area T.+dP/du, area total, area B.+dP/dv, area total].
/// `vert(i)` = (pos, nrm, uv, tangent xyz, w).
fn frame_tri(acc: &mut [f64; 4], v: [([f64; 3], [f64; 3], [f64; 2], [f64; 3], f64); 3]) {
    let (e1, e2) = (sub(v[1].0, v[0].0), sub(v[2].0, v[0].0));
    let (du1, dv1) = (v[1].2[0] - v[0].2[0], v[1].2[1] - v[0].2[1]);
    let (du2, dv2) = (v[2].2[0] - v[0].2[0], v[2].2[1] - v[0].2[1]);
    let r = du1 * dv2 - du2 * dv1;
    if r.abs() < 1e-12 {
        return;
    }
    let area = dot(cross(e1, e2), cross(e1, e2)).sqrt();
    let dpdu = [(e1[0] * dv2 - e2[0] * dv1) / r, (e1[1] * dv2 - e2[1] * dv1) / r, (e1[2] * dv2 - e2[2] * dv1) / r];
    let dpdv = [(e2[0] * du1 - e1[0] * du2) / r, (e2[1] * du1 - e1[1] * du2) / r, (e2[2] * du1 - e1[2] * du2) / r];
    for (p, n, _, t, w) in v {
        let _ = p;
        let b = cross(n, t);
        let b = [b[0] * w, b[1] * w, b[2] * w];
        acc[0] += if dot(t, dpdu) > 0.0 { area } else { 0.0 };
        acc[1] += area;
        acc[2] += if dot(b, dpdv) > 0.0 { area } else { 0.0 };
        acc[3] += area;
    }
}

fn kn5_frames(n: &Node, acc: &mut [f64; 4]) {
    kn5_frames_of(n, &mut |_, a, v| frame_tri(a, v), acc);
}

/// every kn5 triangle with its mesh's material id
fn kn5_frames_of(n: &Node, f: &mut dyn FnMut(i32, &mut [f64; 4], [([f64; 3], [f64; 3], [f64; 2], [f64; 3], f64); 3]), acc: &mut [f64; 4]) {
    if let NodeKind::Mesh(m) = &n.kind {
        let vert = |i: usize| (d3(m.position(i)), d3(m.normal(i)), { let u = m.uv(i); [u[0] as f64, u[1] as f64] }, d3(m.tangent(i)), 1.0);
        for t in (0..m.index_count() / 3 * 3).step_by(3) {
            let (a, b, c) = (m.index(t) as usize, m.index(t + 1) as usize, m.index(t + 2) as usize);
            if a.max(b).max(c) < m.vertex_count {
                f(m.material_id, acc, [vert(a), vert(b), vert(c)]);
            }
        }
    }
    for c in &n.children {
        kn5_frames_of(c, f, acc);
    }
}

fn f32v(b: Option<&[u8]>) -> Vec<f64> {
    b.map(|b| b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap()) as f64).collect()).unwrap_or_default()
}

pub fn main() -> anyhow::Result<()> {
    let args: Vec<String> = crate::args().skip(1).collect();
    if args[0] == "twin" {
        // twin <file.kn5> <texture name> <stock .texture>: the same map in both
        // games; per channel correlation of the AC1 texels (sampled at the
        // EVO texel's UV) with the EVO texels, as is and flipped vertically
        let b = std::fs::read(&args[1])?;
        let k = kn5::parse(&b)?;
        let t = k.textures.iter().find(|t| t.name.eq_ignore_ascii_case(&args[2])).ok_or_else(|| anyhow::anyhow!("no {}", args[2]))?;
        let a = aceconv::io::texture::decode_any(t.data)?;
        let e = evo_texture(&args[3], 1024)?;
        for vflip in [false, true] {
            let mut c = [[0f64; 5]; 3];
            for y in 0..e.h {
                for x in 0..e.w {
                    let ax = (x as u64 * a.w as u64 / e.w as u64) as usize;
                    let mut ay = (y as u64 * a.h as u64 / e.h as u64) as usize;
                    if vflip {
                        ay = a.h as usize - 1 - ay;
                    }
                    let (pa, pe) = ((ay * a.w as usize + ax) * 4, ((y * e.w + x) * 4) as usize);
                    for ch in 0..3 {
                        let (u, v) = (a.px[pa + ch] as f64, e.px[pe + ch] as f64);
                        let s = &mut c[ch];
                        s[0] += u; s[1] += v; s[2] += u * u; s[3] += v * v; s[4] += u * v;
                    }
                }
            }
            let n = (e.w * e.h) as f64;
            let corr = |s: [f64; 5]| { let cov = s[4] / n - s[0] * s[1] / n / n; cov / ((s[2] / n - (s[0] / n).powi(2)).sqrt() * (s[3] / n - (s[1] / n).powi(2)).sqrt()).max(1e-9) };
            println!("vflip {vflip}\tcorr R {:+.3}  G {:+.3}  B {:+.3}\t(AC1 {}x{}, EVO {}x{})", corr(c[0]), corr(c[1]), corr(c[2]), a.w, a.h, e.w, e.h);
        }
        return Ok(());
    }
    if args[0] == "lathe" {
        // the converter's generated tyre, through the same frame check
        let g = aceconv::car::wheels::lathe(&aceconv::car::wheels::profile(&[], 0.3, 0.2, 0.2), 80);
        let mut acc = [0f64; 4];
        for t in g.idx.chunks_exact(3) {
            let v = |i: u32| { let v = &g.verts[i as usize]; (d3(v.pos), d3(v.nrm), [v.uv[0] as f64, v.uv[1] as f64], [v.tan[0] as f64, v.tan[1] as f64, v.tan[2] as f64], v.tan[3] as f64) };
            frame_tri(&mut acc, [v(t[0]), v(t[1]), v(t[2])]);
        }
        println!("lathe tyre\tT.+dP/du {:.3}\tw*cross(N,T).+dP/dv {:.3}", acc[0] / acc[1], acc[2] / acc[3]);
        return Ok(());
    }
    let mut tot = [0f64; 4];
    let mut fr = [0f64; 4];
    for f in &args[1..] {
        match args[0].as_str() {
            "kn5" => {
                let b = std::fs::read(f)?;
                let Ok(k) = kn5::parse(&b) else {
                    println!("{f}\tparse failed");
                    continue;
                };
                let mut seen = std::collections::BTreeSet::new();
                for m in &k.materials {
                    for slot in ["txNormal", "txNormalDetail"] {
                        if let Some(name) = m.texture(slot) {
                            if !seen.insert(name.to_lowercase()) {
                                continue;
                            }
                            let Some(t) = k.textures.iter().find(|t| t.name.eq_ignore_ascii_case(name)) else { continue };
                            match aceconv::io::texture::decode_any(t.data) {
                                Ok(img) => report(&format!("{f}\t{slot}\t{name}"), &img, &mut tot),
                                Err(e) => println!("{f}\t{name}\t{e}"),
                            }
                        }
                    }
                }
            }
            // per txNormal map: its curl ratio and the area share of the
            // triangles using it whose tangent runs along +dP/du
            "kn5frame" => {
                let b = std::fs::read(f)?;
                let k = kn5::parse(&b)?;
                let mut per: std::collections::BTreeMap<String, [f64; 4]> = Default::default();
                let mut scratch = [0f64; 4];
                kn5_frames_of(&k.root, &mut |mid, _, v| {
                    if let Some(name) = k.materials.get(mid as usize).and_then(|m| m.texture("txNormal")) {
                        frame_tri(per.entry(name.to_lowercase()).or_default(), v);
                    }
                }, &mut scratch);
                for (name, a) in per {
                    let Some(t) = k.textures.iter().find(|t| t.name.eq_ignore_ascii_case(&name)) else { continue };
                    let Ok(img) = aceconv::io::texture::decode_any(t.data) else { continue };
                    let (sm, sp, n) = curl(&img);
                    if n < 500 || a[1] == 0.0 {
                        continue;
                    }
                    let (r, tu) = (sm / sp, a[0] / a[1]);
                    // AC1 frame is (T, cross(T,N)) = (T, -V): with T = +U a
                    // correct map is X+Y+ (ratio > 1), with T = -U X-Y+ (< 1)
                    let agree = (r > 1.0) == (tu > 0.5);
                    println!("{f}	{name}	ratio {r:.3}	T.+U {tu:.3}	B.+V {:.3}	{}", a[2] / a[3], if agree { "consistent" } else { "INCONSISTENT" });
                    let wgt = (r.ln()).abs().min(2.0) * (2.0 * tu - 1.0).abs();
                    tot[if agree { 0 } else { 1 }] += wgt;
                    tot[if agree { 2 } else { 3 }] += 1.0;
                }
            }
            "evo" => match evo_texture(f, 2048) {
                Ok(img) => report(f, &img, &mut tot),
                Err(e) => println!("{f}\t{e}"),
            },
            "kn5mesh" => {
                let b = std::fs::read(f)?;
                let k = kn5::parse(&b)?;
                let mut acc = [0f64; 4];
                kn5_frames(&k.root, &mut acc);
                println!("{f}\tT.+dP/du {:.3}\tcross(N,T).+dP/dv {:.3}", acc[0] / acc[1], acc[2] / acc[3]);
                for i in 0..4 {
                    fr[i] += acc[i];
                }
            }
            "evomesh" => {
                let b = std::fs::read(f)?;
                let top = Msg::parse(&b)?;
                let mut acc = [0f64; 4];
                for lod in top.subs(5).into_iter().take(1) {
                    let (pos, nrm, uv, tan) = (f32v(lod.bytes(5)), f32v(lod.bytes(6)), f32v(lod.bytes(7)), f32v(lod.bytes(8)));
                    let idx = lod.bytes(11).map(pb::varints).unwrap_or_default();
                    let nv = pos.len() / 3;
                    if nrm.len() < nv * 3 || uv.len() < nv * 2 || tan.len() < nv * 4 {
                        continue;
                    }
                    let vert = |i: usize| ([pos[i * 3], pos[i * 3 + 1], pos[i * 3 + 2]], [nrm[i * 3], nrm[i * 3 + 1], nrm[i * 3 + 2]], [uv[i * 2], uv[i * 2 + 1]], [tan[i * 4], tan[i * 4 + 1], tan[i * 4 + 2]], tan[i * 4 + 3]);
                    for t in idx.chunks_exact(3) {
                        let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
                        if a.max(b).max(c) < nv {
                            frame_tri(&mut acc, [vert(a), vert(b), vert(c)]);
                        }
                    }
                }
                if acc[1] > 0.0 {
                    println!("{f}\tT.+dP/du {:.3}\tw*cross(N,T).+dP/dv {:.3}", acc[0] / acc[1], acc[2] / acc[3]);
                    for i in 0..4 {
                        fr[i] += acc[i];
                    }
                }
            }
            // a tyre mesh about the x axis: share of w = -1, of T along the
            // lathe's direction (0, cos, -sin) at (x, r sin, r cos), and
            // the u / v ranges
            "tyre" => {
                let b = std::fs::read(f)?;
                let top = Msg::parse(&b)?;
                let lod = top.subs(5).into_iter().next().ok_or_else(|| anyhow::anyhow!("no lod"))?;
                let (pos, uv, tan) = (f32v(lod.bytes(5)), f32v(lod.bytes(7)), f32v(lod.bytes(8)));
                let nv = pos.len() / 3;
                let (mut wneg, mut along, mut n) = (0, 0, 0);
                let (mut ulo, mut uhi, mut vlo, mut vhi) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
                for i in 0..nv {
                    let (y, z) = (pos[i * 3 + 1], pos[i * 3 + 2]);
                    let r = (y * y + z * z).sqrt();
                    if r < 1e-6 {
                        continue;
                    }
                    let d = [0.0, z / r, -y / r];
                    n += 1;
                    if tan[i * 4 + 3] < 0.0 { wneg += 1; }
                    if dot(d, [tan[i * 4], tan[i * 4 + 1], tan[i * 4 + 2]]) > 0.0 { along += 1; }
                    ulo = ulo.min(uv[i * 2]); uhi = uhi.max(uv[i * 2]); vlo = vlo.min(uv[i * 2 + 1]); vhi = vhi.max(uv[i * 2 + 1]);
                }
                println!("{f}\tverts {n}\tw<0 {:.3}\tT along lathe dir {:.3}\tu {ulo:.2}..{uhi:.2} v {vlo:.2}..{vhi:.2}", wneg as f64 / n as f64, along as f64 / n as f64);
            }
            m => anyhow::bail!("unknown mode {m}"),
        }
    }
    if args[0] == "kn5frame" {
        println!("TOTAL consistent {} (weight {:.1})  inconsistent {} (weight {:.1})", tot[2], tot[0], tot[3], tot[1]);
    } else if args[0] == "twin" {
    } else if tot[1] > 0.0 {
        println!("TOTAL ratio {:.3}  maps Y- {}  Y+ {}", tot[0] / tot[1], tot[2], tot[3]);
    }
    if fr[1] > 0.0 {
        println!("TOTAL T.+dP/du {:.3}  B.+dP/dv {:.3}", fr[0] / fr[1], fr[2] / fr[3]);
    }
    Ok(())
}
