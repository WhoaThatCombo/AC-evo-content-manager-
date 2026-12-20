//! The converter's own texture upscaler: small convolutional networks
//! trained on AC1 car maps (high-resolution Kunos maps brought down x2 / x4
//! and block-compressed the way a low-resolution source is), one per map
//! kind and scale, run here on the CPU.
//!
//! Each network works at the source size: a 3x3 convolution to F channels,
//! PReLU, N more (3x3 F -> F, PReLU), a 3x3 convolution to C x s x s
//! channels, pixel shuffle to the target size, plus the bilinear (half
//! pixel) upscale of the source. Edges clamp (replicate padding). The
//! weights are f16, embedded (`sr_weights.bin`, written by the training
//! script with the reference outputs `sr_ref.bin` the tests check).
//!
//! F = 56, N = 4: 116k..139k parameters a network, 8 networks (graphic,
//! photo, normal, mask; x2 and x4), 2.0 MB. A 1024 px map x2 takes about
//! 4.8 s on 2 threads, 0.8 s on 16. On 12 held-out cars' maps (box
//! downscale + BC1, as a real low-resolution source; mean over 30..62
//! windows of 384 px), PSNR in dB, normal maps as the mean angle error:
//!
//! | kind | x2 Lanczos | x2 ours | x4 Lanczos | x4 ours |
//! |---|---|---|---|---|
//! | graphic | 29.51 | 32.45 | 24.62 | 27.06 |
//! | photo | 32.13 | 33.90 | 27.77 | 29.15 |
//! | normal | 3.85 deg | 3.27 deg | 5.18 deg | 4.55 deg |
//! | mask | 27.73 | 31.02 | 22.50 | 25.47 |
//!
//! Deterministic: the image is cut into fixed tiles (each computed with a
//! halo as deep as the network, so the result is the same as the whole
//! image at once), each output value is summed in one fixed order
//! (kernel row, kernel column, input channel) with separate multiplies and
//! adds (no fused multiply-add), so the bytes do not depend on the thread
//! count or the machine. The AVX2 path differs only in vector width.

use std::sync::OnceLock;

use crate::io::texture::Image;

/// What a map holds; each has its own networks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// drawn graphics: liveries, decals, logos, lettering
    Graphic,
    /// photographic / baked: cabins, rims, lamps, AO-baked parts
    Photo,
    /// tangent-space normal maps (renormalised after)
    Normal,
    /// data masks (AC1 txMaps / glow): each channel on its own
    Mask,
}

impl Kind {
    fn id(self) -> u8 {
        match self { Kind::Graphic => 0, Kind::Photo => 1, Kind::Normal => 2, Kind::Mask => 3 }
    }
    pub fn name(self) -> &'static str {
        match self { Kind::Graphic => "graphic", Kind::Photo => "photo", Kind::Normal => "normal", Kind::Mask => "mask" }
    }
}

struct Layer {
    cin: usize,
    cout: usize,
    /// [ky][kx][cin][cout]
    w: Vec<f32>,
    b: Vec<f32>,
    /// PReLU slopes (hidden layers)
    slope: Option<Vec<f32>>,
}

pub struct Net {
    kind: u8,
    pub scale: u32,
    /// image channels in / out
    pub c: usize,
    layers: Vec<Layer>,
}

const WEIGHTS: &[u8] = include_bytes!("sr_weights.bin");

/// f16 bits -> f32 (exact).
fn f16(h: u16) -> f32 {
    let s = ((h >> 15) as u32) << 31;
    let e = ((h >> 10) & 0x1f) as u32;
    let m = (h & 0x3ff) as u32;
    let bits = match (e, m) {
        (0, 0) => s,
        (0, _) => {
            // subnormal: m x 2^-24
            let v = m as f32 * (1.0 / 16777216.0);
            return if s != 0 { -v } else { v };
        }
        (31, _) => s | 0x7f80_0000 | (m << 13),
        _ => s | ((e + 112) << 23) | (m << 13),
    };
    f32::from_bits(bits)
}

fn parse(b: &[u8]) -> Result<Vec<Net>, String> {
    if b.len() < 12 || &b[..4] != b"ACSR" {
        return Err("not an ACSR weight file".into());
    }
    let u32le = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    if u32le(4) != 1 {
        return Err(format!("weight file version {}", u32le(4)));
    }
    let count = u32le(8) as usize;
    let mut o = 12;
    let take = |n: usize, o: &mut usize| -> Result<Vec<f32>, String> {
        let e = *o + n * 2;
        if e > b.len() {
            return Err("weight file cut short".into());
        }
        let v = b[*o..e].chunks_exact(2).map(|c| f16(u16::from_le_bytes([c[0], c[1]]))).collect();
        *o = e;
        Ok(v)
    };
    let mut nets = Vec::new();
    for _ in 0..count {
        if o + 8 > b.len() {
            return Err("weight file cut short".into());
        }
        let (kind, scale, c, feat, convs) = (b[o], b[o + 1] as u32, b[o + 2] as usize, b[o + 3] as usize, b[o + 4] as usize);
        o += 8;
        let mut layers = Vec::new();
        let dims: Vec<(usize, usize)> = std::iter::once((c, feat)).chain((0..convs).map(|_| (feat, feat))).chain(std::iter::once((feat, c * (scale * scale) as usize))).collect();
        let last = dims.len() - 1;
        for (i, (cin, cout)) in dims.into_iter().enumerate() {
            let w = take(9 * cin * cout, &mut o)?;
            let bias = take(cout, &mut o)?;
            let slope = if i < last { Some(take(cout, &mut o)?) } else { None };
            layers.push(Layer { cin, cout, w, b: bias, slope });
        }
        nets.push(Net { kind, scale, c, layers });
    }
    if o != b.len() {
        return Err("weight file has trailing bytes".into());
    }
    Ok(nets)
}

fn nets() -> &'static [Net] {
    static N: OnceLock<Vec<Net>> = OnceLock::new();
    N.get_or_init(|| parse(WEIGHTS).expect("embedded upscaler weights"))
}

/// The network for `kind` at `scale` (2 or 4), if there is one.
pub fn net(kind: Kind, scale: u32) -> Option<&'static Net> {
    nets().iter().find(|n| n.kind == kind.id() && n.scale == scale)
}

/// The scales there are networks for.
pub fn scales(kind: Kind) -> Vec<u32> {
    nets().iter().filter(|n| n.kind == kind.id()).map(|n| n.scale).collect()
}

/// FNV-1a of the embedded weights (part of the upscale cache key).
pub fn weights_hash() -> u64 {
    WEIGHTS.iter().fold(0xcbf29ce484222325u64, |h, &c| (h ^ c as u64).wrapping_mul(0x100000001b3))
}

/// Weight bytes and parameter count (for notes / docs).
pub fn size() -> (usize, usize) {
    (WEIGHTS.len(), nets().iter().flat_map(|n| &n.layers).map(|l| l.w.len() + l.b.len() + l.slope.as_ref().map_or(0, |s| s.len())).sum())
}

// ------------------------------------------------------------------ conv --

/// One conv layer over an output region. `inp`: the input region (rows
/// `iy0..`, columns `ix0..`, `iw` wide, `cin` channels interleaved);
/// `rows[k]` / `cols[k]`: per output row / column, the input row / column
/// (region-relative) of kernel tap k; writes `out` (`cout` interleaved).
struct Job<'a> {
    inp: &'a [f32],
    iw: usize,
    rows: &'a [[usize; 3]],
    cols: &'a [[usize; 3]],
    layer: &'a Layer,
}

#[inline(always)]
fn conv_body<const CO: usize>(j: &Job, out: &mut [f32]) {
    let l = j.layer;
    let cin = l.cin;
    let ow = j.cols.len();
    let bias: [f32; CO] = l.b[..CO].try_into().unwrap();
    let slope: Option<[f32; CO]> = l.slope.as_ref().map(|s| s[..CO].try_into().unwrap());
    for (oy, ry) in j.rows.iter().enumerate() {
        for (ox, cx) in j.cols.iter().enumerate() {
            let mut acc = bias;
            for ky in 0..3 {
                let rbase = ry[ky] * j.iw;
                for kx in 0..3 {
                    let p = (rbase + cx[kx]) * cin;
                    let ip = &j.inp[p..p + cin];
                    let wk = &l.w[(ky * 3 + kx) * cin * CO..(ky * 3 + kx + 1) * cin * CO];
                    for (ci, &v) in ip.iter().enumerate() {
                        let wr: &[f32; CO] = wk[ci * CO..ci * CO + CO].try_into().unwrap();
                        for co in 0..CO {
                            acc[co] += v * wr[co];
                        }
                    }
                }
            }
            if let Some(s) = &slope {
                for co in 0..CO {
                    if acc[co] < 0.0 {
                        acc[co] *= s[co];
                    }
                }
            }
            let o = (oy * ow + ox) * CO;
            out[o..o + CO].copy_from_slice(&acc);
        }
    }
}

fn conv_dyn(j: &Job, out: &mut [f32]) {
    let l = j.layer;
    let (cin, co_n) = (l.cin, l.cout);
    let ow = j.cols.len();
    let mut acc = vec![0f32; co_n];
    for (oy, ry) in j.rows.iter().enumerate() {
        for (ox, cx) in j.cols.iter().enumerate() {
            acc.copy_from_slice(&l.b);
            for ky in 0..3 {
                for kx in 0..3 {
                    let p = (ry[ky] * j.iw + cx[kx]) * cin;
                    for ci in 0..cin {
                        let v = j.inp[p + ci];
                        let wr = &l.w[((ky * 3 + kx) * cin + ci) * co_n..][..co_n];
                        for co in 0..co_n {
                            acc[co] += v * wr[co];
                        }
                    }
                }
            }
            if let Some(s) = &l.slope {
                for co in 0..co_n {
                    if acc[co] < 0.0 {
                        acc[co] *= s[co];
                    }
                }
            }
            let o = (oy * ow + ox) * co_n;
            out[o..o + co_n].copy_from_slice(&acc);
        }
    }
}

macro_rules! dispatch {
    ($j:expr, $out:expr, $f:ident, $($n:literal),*) => {
        match $j.layer.cout {
            $($n => $f::<$n>($j, $out),)*
            _ => conv_dyn($j, $out),
        }
    };
}

fn conv_portable<const CO: usize>(j: &Job, out: &mut [f32]) {
    conv_body::<CO>(j, out)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn conv_avx2_inner<const CO: usize>(j: &Job, out: &mut [f32]) {
    conv_body::<CO>(j, out)
}

#[cfg(target_arch = "x86_64")]
fn conv_avx2<const CO: usize>(j: &Job, out: &mut [f32]) {
    // SAFETY: only called after the CPU reported AVX2
    unsafe { conv_avx2_inner::<CO>(j, out) }
}

fn conv(j: &Job, out: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    {
        static AVX2: OnceLock<bool> = OnceLock::new();
        if *AVX2.get_or_init(|| std::is_x86_feature_detected!("avx2") && std::env::var_os("ACECONV_SR_NOAVX").is_none()) {
            return dispatch!(j, out, conv_avx2, 4, 8, 12, 16, 24, 32, 40, 48, 56, 64);
        }
    }
    dispatch!(j, out, conv_portable, 4, 8, 12, 16, 24, 32, 40, 48, 56, 64)
}

/// The tile edge (source pixels). Fixed: part of the output's definition
/// only through the halo, which makes every tiling give the same bytes.
const TILE: usize = 64;

/// Run `net` over planar-interleaved f32 (`h` x `w` x `net.c`, 0..1) and
/// return the upscaled values (`h*s` x `w*s` x `c`), before clamping.
pub fn run(net: &Net, src: &[f32], w: usize, h: usize) -> Vec<f32> {
    use rayon::prelude::*;
    let c = net.c;
    let s = net.scale as usize;
    assert_eq!(src.len(), w * h * c, "image size");
    let depth = net.layers.len();
    let ow = w * s;
    let tiles: Vec<(usize, usize)> = (0..h.div_ceil(TILE)).flat_map(|ty| (0..w.div_ceil(TILE)).map(move |tx| (tx * TILE, ty * TILE))).collect();
    let parts: Vec<Vec<f32>> = tiles.par_iter().map(|&(x0, y0)| {
        let (x1, y1) = ((x0 + TILE).min(w), (y0 + TILE).min(h));
        // the region each layer reads: the tile and `depth` more each way,
        // inside the image; a layer's output loses a pixel on every side that
        // is not an image edge
        let (mut xa, mut xb) = (x0.saturating_sub(depth), (x1 + depth).min(w));
        let (mut ya, mut yb) = (y0.saturating_sub(depth), (y1 + depth).min(h));
        let mut buf: Vec<f32> = Vec::with_capacity((xb - xa) * (yb - ya) * c);
        for y in ya..yb {
            buf.extend_from_slice(&src[(y * w + xa) * c..(y * w + xb) * c]);
        }
        let mut out = Vec::new();
        for l in &net.layers {
            let (nxa, nxb) = (if xa == 0 { 0 } else { xa + 1 }, if xb == w { w } else { xb - 1 });
            let (nya, nyb) = (if ya == 0 { 0 } else { ya + 1 }, if yb == h { h } else { yb - 1 });
            let tap = |v: usize, k: usize, lo: usize, n: usize| (v + k).saturating_sub(1).min(n - 1) - lo;
            let rows: Vec<[usize; 3]> = (nya..nyb).map(|y| [0, 1, 2].map(|k| tap(y, k, ya, h))).collect();
            let cols: Vec<[usize; 3]> = (nxa..nxb).map(|x| [0, 1, 2].map(|k| tap(x, k, xa, w))).collect();
            out.clear();
            out.resize(rows.len() * cols.len() * l.cout, 0.0);
            conv(&Job { inp: &buf, iw: xb - xa, rows: &rows, cols: &cols, layer: l }, &mut out);
            std::mem::swap(&mut buf, &mut out);
            (xa, xb, ya, yb) = (nxa, nxb, nya, nyb);
        }
        debug_assert_eq!((xa, xb, ya, yb), (x0, x1, y0, y1));
        buf
    }).collect();
    // the bilinear upscale of the source plus the pixel-shuffled network
    let mut dst = bilinear(src, w, h, c, s);
    for (&(x0, y0), part) in tiles.iter().zip(&parts) {
        let tw = (x0 + TILE).min(w) - x0;
        for (i, px) in part.chunks_exact(c * s * s).enumerate() {
            let (lx, ly) = (x0 + i % tw, y0 + i / tw);
            for k in 0..c {
                for dy in 0..s {
                    for dx in 0..s {
                        let (ox, oy) = (lx * s + dx, ly * s + dy);
                        dst[(oy * ow + ox) * c + k] += px[k * s * s + dy * s + dx];
                    }
                }
            }
        }
    }
    dst
}

/// Bilinear upscale by `s` with half-pixel centres and clamped edges
/// (PyTorch's `interpolate(mode="bilinear", align_corners=False)`).
fn bilinear(src: &[f32], w: usize, h: usize, c: usize, s: usize) -> Vec<f32> {
    let (ow, oh) = (w * s, h * s);
    let inv = 1.0 / s as f32;
    let taps = |o: usize, n: usize| -> (usize, usize, f32) {
        let f = ((o as f32 + 0.5) * inv - 0.5).max(0.0);
        let i0 = (f as usize).min(n - 1);
        let i1 = (i0 + 1).min(n - 1);
        (i0, i1, f - i0 as f32)
    };
    let xt: Vec<(usize, usize, f32)> = (0..ow).map(|x| taps(x, w)).collect();
    let src_at = |x: usize, y: usize, k: usize| src[(y * w + x) * c + k];
    let mut dst = vec![0f32; ow * oh * c];
    for oy in 0..oh {
        let (ay, by, fy) = taps(oy, h);
        for (ox, &(ax, bx, fx)) in xt.iter().enumerate() {
            for k in 0..c {
                let top = (1.0 - fx) * src_at(ax, ay, k) + fx * src_at(bx, ay, k);
                let bot = (1.0 - fx) * src_at(ax, by, k) + fx * src_at(bx, by, k);
                dst[(oy * ow + ox) * c + k] = (1.0 - fy) * top + fy * bot;
            }
        }
    }
    dst
}

fn q8(v: f32) -> u8 {
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Whether a normal map holds unit vectors (most texels within 10 % of
/// length 1): only then is the result renormalised.
fn unit_normals(img: &Image) -> bool {
    let step = ((img.w * img.h) as usize / 16384).max(1);
    let (mut ok, mut n) = (0usize, 0usize);
    for p in img.px.chunks_exact(4).step_by(step) {
        let v = [0, 1, 2].map(|k| p[k] as f32 / 127.5 - 1.0);
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        ok += ((l - 1.0).abs() < 0.1) as usize;
        n += 1;
    }
    ok * 10 >= n * 9
}

/// Upscale the colour channels of `img` by `scale` with the `kind`
/// network (None: no network for that kind and scale). The alpha is left at
/// 255: callers bring the source alpha over (`upscale::merge_alpha`).
/// Normal maps of unit vectors come out renormalised; masks run each
/// channel on its own (a constant channel stays constant).
pub fn upscale(img: &Image, kind: Kind, scale: u32) -> Option<image::RgbImage> {
    upscale_channels(img, kind, scale, [true; 3])
}

/// `upscale`, where a mask's channels not in `use_` (nothing reads them)
/// are only brought up bilinearly: a mask network runs once per channel.
pub fn upscale_channels(img: &Image, kind: Kind, scale: u32, use_: [bool; 3]) -> Option<image::RgbImage> {
    let net = net(kind, scale)?;
    let (w, h) = (img.w as usize, img.h as usize);
    let s = scale as usize;
    let (ow, oh) = (w * s, h * s);
    let mut out = vec![0u8; ow * oh * 3];
    if net.c == 1 {
        for k in 0..3 {
            let plane: Vec<f32> = img.px.chunks_exact(4).map(|p| p[k] as f32 / 255.0).collect();
            let first = img.px.get(k).copied().unwrap_or(0);
            if img.px.chunks_exact(4).all(|p| p[k] == first) {
                for o in out.chunks_exact_mut(3) {
                    o[k] = first;
                }
                continue;
            }
            let r = if use_[k] { run(net, &plane, w, h) } else { bilinear(&plane, w, h, 1, s) };
            for (o, v) in out.chunks_exact_mut(3).zip(r) {
                o[k] = q8(v);
            }
        }
    } else {
        let src: Vec<f32> = img.px.chunks_exact(4).flat_map(|p| [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]).collect();
        let r = run(net, &src, w, h);
        let renorm = kind == Kind::Normal && unit_normals(img);
        for (o, v) in out.chunks_exact_mut(3).zip(r.chunks_exact(3)) {
            if renorm {
                let n = [0, 1, 2].map(|k| v[k].clamp(0.0, 1.0) * 2.0 - 1.0);
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                if l > 1e-4 {
                    for k in 0..3 {
                        o[k] = q8((n[k] / l + 1.0) * 0.5);
                    }
                    continue;
                }
            }
            for k in 0..3 {
                o[k] = q8(v[k]);
            }
        }
    }
    Some(image::RgbImage::from_raw(ow as u32, oh as u32, out).expect("rgb size"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The training script's `ref_input`: a fixed 13 x 11 image.
    fn ref_input(c: usize) -> (Vec<f32>, usize, usize) {
        let (w, h) = (13usize, 11usize);
        let mut out = vec![0f32; w * h * c];
        for k in 0..c {
            for y in 0..h {
                for x in 0..w {
                    let mut v = ((x * (37 + 11 * k) + y * (91 - 7 * k) + 53 * k) % 256) as f64;
                    if (x + y + k) % 5 < 2 {
                        v = 255.0 - v;
                    }
                    if x > w / 2 {
                        v = v * 0.3 + 120.0;
                    }
                    let u = v.clamp(0.0, 255.0) as u8;
                    out[(y * w + x) * c + k] = u as f32 / 255.0;
                }
            }
        }
        (out, w, h)
    }

    #[test]
    fn f16_decode() {
        assert_eq!(f16(0x3c00), 1.0);
        assert_eq!(f16(0xc000), -2.0);
        assert_eq!(f16(0x3555), 0.333251953125);
        assert_eq!(f16(0x0001), 5.960464477539063e-8);
        assert_eq!(f16(0x7bff), 65504.0);
        assert_eq!(f16(0x0000), 0.0);
    }

    #[test]
    fn weights_parse_and_cover_every_kind() {
        for k in [Kind::Graphic, Kind::Photo, Kind::Normal, Kind::Mask] {
            for s in [2, 4] {
                assert!(net(k, s).is_some(), "{k:?} x{s}");
            }
        }
        let (bytes, params) = size();
        assert!(bytes < 2 << 20, "{bytes} bytes");
        assert!(params > 0);
    }

    /// Against the training script's own outputs (PyTorch, f16-rounded
    /// weights): the same network, summed in another order.
    #[test]
    fn matches_the_training_reference() {
        let b: &[u8] = include_bytes!("sr_ref.bin");
        assert_eq!(&b[..8], b"ACSRREF1");
        let n = u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize;
        let mut o = 12;
        let mut checked = 0;
        for _ in 0..n {
            let (kind, s) = (b[o], b[o + 1] as usize);
            o += 4;
            let net = nets().iter().find(|x| x.kind == kind && x.scale as usize == s).expect("net for ref");
            let (inp, w, h) = ref_input(net.c);
            let got = run(net, &inp, w, h);
            let len = w * s * h * s * net.c;
            // the reference is C x H x W
            let want: Vec<f32> = b[o..o + len * 4].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
            o += len * 4;
            let (ow, oh) = (w * s, h * s);
            let mut worst = 0f32;
            for k in 0..net.c {
                for y in 0..oh {
                    for x in 0..ow {
                        let d = (got[(y * ow + x) * net.c + k] - want[(k * oh + y) * ow + x]).abs();
                        worst = worst.max(d);
                    }
                }
            }
            assert!(worst < 2e-4, "kind {kind} x{s}: max diff {worst}");
            checked += 1;
        }
        assert_eq!(o, b.len());
        assert_eq!(checked, nets().len());
    }

    fn pattern(w: u32, h: u32) -> Image {
        let mut px = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let v = ((x * 7 + y * 13) % 97) as u8;
                px.extend_from_slice(&[v.wrapping_mul(3), if (x / 9 + y / 5) % 2 == 0 { 230 } else { 20 }, (x * 255 / w) as u8, 255]);
            }
        }
        Image { w, h, px }
    }

    /// Tiling and threads do not change a byte: the tiled run against one
    /// big tile, and the same image on 1 and 5 threads.
    #[test]
    fn deterministic_across_tiles_and_threads() {
        let img = pattern(150, 77);
        let a = upscale(&img, Kind::Graphic, 2).unwrap();
        let pool = |n| rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap();
        let b = pool(1).install(|| upscale(&img, Kind::Graphic, 2).unwrap());
        let c = pool(5).install(|| upscale(&img, Kind::Graphic, 2).unwrap());
        assert_eq!(a.as_raw(), b.as_raw());
        assert_eq!(a.as_raw(), c.as_raw());
        // a tile per image: the same values as the 64 px tiles
        let net = net(Kind::Photo, 4).unwrap();
        let src: Vec<f32> = img.px.chunks_exact(4).flat_map(|p| [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]).collect();
        let tiled = run(net, &src, 150, 77);
        let crop: Vec<f32> = (0..60).flat_map(|y| src[y * 150 * 3..(y * 150 + 60) * 3].to_vec()).collect();
        let small = run(net, &crop, 60, 60);
        // inside the crop (away from its cut edges by the network depth) the
        // values agree exactly with the whole-image run
        let d = net.layers.len();
        for y in 0..(60 - d) * 4 {
            for x in 0..(60 - d) * 4 {
                for k in 0..3 {
                    assert_eq!(small[(y * 240 + x) * 3 + k].to_bits(), tiled[(y * 600 + x) * 3 + k].to_bits(), "{x},{y}");
                }
            }
        }
    }

    #[test]
    fn portable_and_avx2_agree() {
        // the scalar / SSE path against the default (AVX2 where present)
        let img = pattern(70, 40);
        let net = net(Kind::Photo, 2).unwrap();
        let src: Vec<f32> = img.px.chunks_exact(4).flat_map(|p| [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]).collect();
        let l = &net.layers[1];
        let (w, h) = (70usize, 40usize);
        let hidden: Vec<f32> = (0..w * h * l.cin).map(|i| ((i * 2654435761usize) % 1000) as f32 / 1000.0 - 0.3).collect();
        let rows: Vec<[usize; 3]> = (1..h - 1).map(|y| [y - 1, y, y + 1]).collect();
        let cols: Vec<[usize; 3]> = (1..w - 1).map(|x| [x - 1, x, x + 1]).collect();
        let j = Job { inp: &hidden, iw: w, rows: &rows, cols: &cols, layer: l };
        let mut a = vec![0f32; rows.len() * cols.len() * l.cout];
        let mut b = a.clone();
        let mut c = a.clone();
        conv(&j, &mut a);
        dispatch!(&j, &mut b, conv_portable, 4, 8, 12, 16, 24, 32, 40, 48, 56, 64);
        conv_dyn(&j, &mut c);
        assert!(a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits()));
        assert!(a.iter().zip(&c).all(|(x, y)| x.to_bits() == y.to_bits()));
        let _ = src;
    }

    #[test]
    fn masks_keep_constant_channels_and_normals_stay_unit() {
        let mut img = pattern(40, 30);
        for p in img.px.chunks_exact_mut(4) {
            p[2] = 77;
        }
        let m = upscale(&img, Kind::Mask, 2).unwrap();
        assert_eq!((m.width(), m.height()), (80, 60));
        assert!(m.pixels().all(|p| p[2] == 77));
        // a channel nothing reads: bilinear only; the others as before
        let g = upscale_channels(&img, Kind::Mask, 2, [true, false, true]).unwrap();
        let plane: Vec<f32> = img.px.chunks_exact(4).map(|p| p[1] as f32 / 255.0).collect();
        let bl = bilinear(&plane, 40, 30, 1, 2);
        assert!(g.pixels().zip(&bl).all(|(p, v)| p[1] == q8(*v)));
        assert!(g.pixels().zip(m.pixels()).all(|(a, b)| a[0] == b[0] && a[2] == b[2]));
        // a bumpy unit normal map
        let mut px = Vec::new();
        for y in 0..32u32 {
            for x in 0..32u32 {
                let (nx, ny) = (((x as f32) * 0.7).sin() * 0.4, ((y as f32) * 0.5).cos() * 0.3);
                let nz = (1.0 - nx * nx - ny * ny).sqrt();
                px.extend_from_slice(&[((nx + 1.0) * 127.5) as u8, ((ny + 1.0) * 127.5) as u8, ((nz + 1.0) * 127.5) as u8, 255]);
            }
        }
        let n = upscale(&Image { w: 32, h: 32, px }, Kind::Normal, 4).unwrap();
        for p in n.pixels() {
            let v = [0, 1, 2].map(|k| p[k] as f32 / 127.5 - 1.0);
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            assert!((l - 1.0).abs() < 0.02, "{l}");
        }
    }
}
