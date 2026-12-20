//! The converter's own texture upscaler: small convolutional networks
//! trained on AC1 car maps (high-resolution Kunos maps brought down x2 / x4
//! and block-compressed the way a low-resolution source is), one per map
//! kind and scale, run here in integer arithmetic on the CPU or on the GPU
//! (`sr_gpu`), with the same bytes out of either.
//!
//! Each network works at the source size: a 3x3 convolution to F channels,
//! PReLU, N more (3x3 F -> F, PReLU), a 3x3 convolution to C x s x s
//! channels, pixel shuffle to the target size, plus the bilinear (half
//! pixel) upscale of the source. Edges clamp (replicate padding). F = 56,
//! N = 4: 116k..139k parameters a network, 8 networks (graphic, photo,
//! normal, mask; x2 and x4), 1.0 MB embedded (`sr_weights.bin`, written by
//! `tools/sr_train.py` after quantisation-aware fine-tuning, with the
//! reference outputs `sr_ref.bin` the tests check to the byte).
//!
//! Integer inference (the training script emulates it exactly):
//! - input: the u8 texels (a step of 1/255);
//! - conv: int8 weights per output channel (the input's per-channel
//!   activation steps folded in), i32 bias, i32 accumulator; the weight file
//!   is checked on load so that |bias| + sum |w| x max |input| < 2^31: no
//!   summation order can overflow, so every order gives the same sum;
//! - hidden: PReLU and requantisation in one: y = (acc x M + 2^(sh-1)) >>
//!   sh with M = Mp for acc >= 0, else Mn (Mp x the slope), |M| <= 2^14,
//!   16 <= sh <= 30, then clamped to +-Q (127: int8 activations; 32767:
//!   int16) - held as i16;
//! - last conv: the residual, (acc x Mo + 2^(sh-1)) >> sh, in 1/2^F of a u8
//!   step, pixel-shuffled;
//! - skip: the bilinear upscale in integers (its weights are multiples of
//!   1/(2s), so it is exact in 1/(4s^2) of a u8 step);
//! - out: (skip + residual, rounded half up) >> G, clamped to 0..255.
//!
//! The requantisation is computed as (hi x M + ((lo x M + 2^(sh-1)) >>
//! 16)) >> (sh - 16) with acc = hi x 2^16 + lo, which is the same value
//! with every intermediate inside i32 (what the GPU shader can do).
//!
//! On 12 held-out cars' maps (box downscale + BC1, as a real low-resolution
//! source; mean over 30..62 windows of 384 px), PSNR in dB, normal maps as
//! the mean angle error (in brackets: the f32 networks these were
//! fine-tuned from):
//!
//! | kind | x2 Lanczos | x2 ours | x4 Lanczos | x4 ours |
//! |---|---|---|---|---|
//! | graphic | 29.51 | 32.44 (32.45) | 24.62 | 27.05 (27.06) |
//! | photo | 32.13 | 33.89 (33.90) | 27.77 | 29.16 (29.15) |
//! | normal | 3.85 deg | 3.24 deg (3.27) | 5.18 deg | 4.55 deg (4.55) |
//! | mask | 27.73 | 31.06 (31.02) | 22.50 | 25.46 (25.47) |
//!
//! A 1024 px map x2: 1.7 s on 2 CPU threads (AVX2; the f32 networks took
//! 4.6 s), 0.12 s on an RTX 4070 (plus about 0.7 s once to start the GPU).
//!
//! Where it runs: ACECONV_SR_DEVICE=auto (default: the GPU when one works,
//! else the CPU), cpu, or gpu (as auto, and says so when it cannot). A GPU
//! that is missing, fails to start, compile or dispatch, or does not give
//! the CPU's bytes on a small self-test, leaves the work to the CPU (a note
//! in the conversion log says which ran).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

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

/// The largest requantisation multiplier (in magnitude).
pub const MMAX: i32 = 1 << 14;

/// One integer convolution.
pub struct Layer {
    pub cin: usize,
    pub cout: usize,
    /// the output clamp (+-q) after the PReLU; 0 on the last layer
    pub q: i32,
    /// [ky][kx][cin][cout]
    pub w: Vec<i8>,
    pub b: Vec<i32>,
    pub mp: Vec<i32>,
    pub mn: Vec<i32>,
    pub sh: Vec<u32>,
    /// the CPU layout: [tap][cin pair][cout padded to 8][2], an odd cin
    /// padded with a zero channel
    wcpu: Vec<i16>,
    /// bias, Mp, Mn, 2^(sh-1), sh - 16, padded to `co8`
    pb: Vec<i32>,
    pmp: Vec<i32>,
    pmn: Vec<i32>,
    prnd: Vec<i32>,
    pshr: Vec<i32>,
}

impl Layer {
    /// input channels as held (even)
    pub fn cin_p(&self) -> usize {
        self.cin + (self.cin & 1)
    }
    /// output channels padded to 8
    pub fn co8(&self) -> usize {
        self.cout.div_ceil(8) * 8
    }
}

pub struct Net {
    kind: u8,
    pub scale: u32,
    /// image channels in / out
    pub c: usize,
    /// the residual's fraction bits (it counts 1/2^F of a u8 step)
    pub fbits: u32,
    pub layers: Vec<Layer>,
}

impl Net {
    /// the bilinear skip's fraction bits: log2(4 s^2)
    fn ebits(&self) -> u32 {
        2 * (2 * self.scale).trailing_zeros()
    }
    /// the combined value's fraction bits
    pub fn gbits(&self) -> u32 {
        self.ebits().max(self.fbits)
    }
    /// this network's index in the embedded set
    pub fn index(&self) -> usize {
        nets().iter().position(|n| std::ptr::eq(n, self)).expect("an embedded network")
    }
}

const WEIGHTS: &[u8] = include_bytes!("sr_weights.bin");

fn parse(b: &[u8]) -> Result<Vec<Net>, String> {
    if b.len() < 12 || &b[..4] != b"ACSR" {
        return Err("not an ACSR weight file".into());
    }
    let u32le = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    if u32le(4) != 2 {
        return Err(format!("weight file version {}", u32le(4)));
    }
    let count = u32le(8) as usize;
    let mut o = 12;
    let take = |n: usize, o: &mut usize| -> Result<&[u8], String> {
        let e = *o + n;
        if e > b.len() {
            return Err("weight file cut short".into());
        }
        let s = &b[*o..e];
        *o = e;
        Ok(s)
    };
    let mut nets = Vec::new();
    for _ in 0..count {
        let h = take(8, &mut o)?;
        let (kind, scale, c, feat, convs, fbits) = (h[0], h[1] as u32, h[2] as usize, h[3] as usize, h[4] as usize, h[5] as u32);
        if !matches!(scale, 2 | 4) || !matches!(c, 1 | 3) || fbits > 8 {
            return Err(format!("network {kind} x{scale}: bad header"));
        }
        let dims: Vec<(usize, usize)> = std::iter::once((c, feat)).chain((0..convs).map(|_| (feat, feat))).chain(std::iter::once((feat, c * (scale * scale) as usize))).collect();
        let last = dims.len() - 1;
        let mut layers: Vec<Layer> = Vec::new();
        for (i, (cin, cout)) in dims.into_iter().enumerate() {
            let q = u16::from_le_bytes(take(4, &mut o)?[..2].try_into().unwrap()) as i32;
            let w: Vec<i8> = take(9 * cin * cout, &mut o)?.iter().map(|&v| v as i8).collect();
            let i32s = |s: &[u8]| -> Vec<i32> { s.chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect() };
            let i16s = |s: &[u8]| -> Vec<i32> { s.chunks_exact(2).map(|c| i16::from_le_bytes(c.try_into().unwrap()) as i32).collect() };
            let bias = i32s(take(4 * cout, &mut o)?);
            let mp = i16s(take(2 * cout, &mut o)?);
            let mn = i16s(take(2 * cout, &mut o)?);
            let sh: Vec<u32> = take(cout, &mut o)?.iter().map(|&v| v as u32).collect();
            // what makes every engine exact: the multipliers and shifts the
            // split requantisation needs, the clamps an i16 holds, and an
            // accumulator no order can overflow
            if (i == last) != (q == 0) || q > 32767 || w.iter().any(|&v| v == -128) {
                return Err(format!("network {kind} x{scale} layer {i}: bad clamp or weight"));
            }
            if mp.iter().chain(&mn).any(|m| m.abs() > MMAX) || sh.iter().any(|s| !(16..=30).contains(s)) || (i == last && mp != mn) {
                return Err(format!("network {kind} x{scale} layer {i}: requantisation out of range"));
            }
            let qin: i64 = if i == 0 { 255 } else { layers[i - 1].q as i64 };
            for co in 0..cout {
                let sum: i64 = (0..9 * cin).map(|k| (w[k * cout + co] as i64).abs()).sum::<i64>() * qin + (bias[co] as i64).abs();
                if sum >= i32::MAX as i64 {
                    return Err(format!("network {kind} x{scale} layer {i}: accumulator bound"));
                }
            }
            let mut l = Layer { cin, cout, q, w, b: bias, mp, mn, sh, wcpu: Vec::new(), pb: Vec::new(), pmp: Vec::new(), pmn: Vec::new(), prnd: Vec::new(), pshr: Vec::new() };
            let (cp, co8) = (l.cin_p(), l.co8());
            l.wcpu = vec![0i16; 9 * cp * co8];
            for t in 0..9 {
                for ci in 0..cin {
                    for co in 0..cout {
                        l.wcpu[((t * (cp / 2) + ci / 2) * co8 + co) * 2 + (ci & 1)] = l.w[(t * cin + ci) * cout + co] as i16;
                    }
                }
            }
            let pad = |v: &[i32], fill: i32| -> Vec<i32> { (0..co8).map(|k| v.get(k).copied().unwrap_or(fill)).collect() };
            l.pb = pad(&l.b, 0);
            l.pmp = pad(&l.mp, 0);
            l.pmn = pad(&l.mn, 0);
            l.prnd = pad(&l.sh.iter().map(|s| 1i32 << (s - 1)).collect::<Vec<_>>(), 1 << 15);
            l.pshr = pad(&l.sh.iter().map(|s| *s as i32 - 16).collect::<Vec<_>>(), 0);
            layers.push(l);
        }
        nets.push(Net { kind, scale, c, fbits, layers });
    }
    if o != b.len() {
        return Err("weight file has trailing bytes".into());
    }
    Ok(nets)
}

pub(crate) fn nets() -> &'static [Net] {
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
    (WEIGHTS.len(), nets().iter().flat_map(|n| &n.layers).map(|l| l.w.len() + l.b.len() + 2 * l.mp.len()).sum())
}

/// The requantisation: (acc x M + 2^(sh-1)) >> sh, M by the sign of acc.
#[inline(always)]
pub fn requant(acc: i32, mp: i32, mn: i32, sh: u32) -> i32 {
    let m = if acc >= 0 { mp } else { mn };
    ((acc as i64 * m as i64 + (1i64 << (sh - 1))) >> sh) as i32
}

/// The same value in 32-bit pieces, as the GPU shader and the AVX2 path
/// compute it (|M| <= 2^14, 16 <= sh <= 30).
#[inline(always)]
pub fn requant_split(acc: i32, mp: i32, mn: i32, sh: u32) -> i32 {
    let m = if acc >= 0 { mp } else { mn };
    let (hi, lo) = (acc >> 16, acc & 0xffff);
    let q = lo.wrapping_mul(m).wrapping_add(1 << (sh - 1));
    (hi.wrapping_mul(m).wrapping_add(q >> 16)) >> (sh - 16)
}

// ------------------------------------------------------------------ conv --

/// One conv layer over an output region. `inp`: the input region (`iw`
/// wide, the layer's `cin_p` channels interleaved, i16); `rows[k]` /
/// `cols[k]`: per output row / column, the input row / column
/// (region-relative) of kernel tap k. Hidden layers write `out16` (`cout`
/// interleaved, requantised and clamped), the last one `out32` (the
/// residual).
pub(crate) struct Job<'a> {
    pub inp: &'a [i16],
    pub iw: usize,
    pub rows: &'a [[usize; 3]],
    pub cols: &'a [[usize; 3]],
    pub layer: &'a Layer,
}

#[inline(always)]
fn store(l: &Layer, o: usize, co: usize, acc: i32, out16: &mut [i16], out32: &mut [i32]) {
    let v = acc + l.b[co];
    if l.q == 0 {
        out32[o * l.cout + co] = requant(v, l.mp[co], l.mp[co], l.sh[co]);
    } else {
        out16[o * l.cout + co] = requant(v, l.mp[co], l.mn[co], l.sh[co]).clamp(-l.q, l.q) as i16;
    }
}

fn conv_portable(j: &Job, out16: &mut [i16], out32: &mut [i32]) {
    let l = j.layer;
    let (cp, co8) = (l.cin_p(), l.co8());
    let ow = j.cols.len();
    let mut acc = vec![0i32; co8];
    for (oy, ry) in j.rows.iter().enumerate() {
        for (ox, cx) in j.cols.iter().enumerate() {
            acc.fill(0);
            for ky in 0..3 {
                for kx in 0..3 {
                    let p = (ry[ky] * j.iw + cx[kx]) * cp;
                    let t = ky * 3 + kx;
                    for pr in 0..cp / 2 {
                        let (a0, a1) = (j.inp[p + 2 * pr] as i32, j.inp[p + 2 * pr + 1] as i32);
                        let wr = &l.wcpu[(t * (cp / 2) + pr) * co8 * 2..][..co8 * 2];
                        for co in 0..co8 {
                            acc[co] += a0 * wr[2 * co] as i32 + a1 * wr[2 * co + 1] as i32;
                        }
                    }
                }
            }
            for co in 0..l.cout {
                store(l, oy * ow + ox, co, acc[co], out16, out32);
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod avx2 {
    use super::{Job, Layer};
    use std::arch::x86_64::*;

    /// `PX` neighbouring output pixels x `NB` vectors of 8 output channels
    /// (from vector `vb`): the accumulators, then requantised and stored.
    #[inline(always)]
    unsafe fn block<const PX: usize, const NB: usize>(j: &Job, oy: usize, ox: usize, vb: usize, out16: &mut [i16], out32: &mut [i32]) {
        let l: &Layer = j.layer;
        let (cp, co8) = (l.cin_p(), l.co8());
        let pairs = cp / 2;
        let ow = j.cols.len();
        let mut acc = [[_mm256_setzero_si256(); NB]; PX];
        let ry = &j.rows[oy];
        let inp = j.inp.as_ptr();
        for ky in 0..3 {
            for kx in 0..3 {
                let t = ky * 3 + kx;
                let mut pp = [0usize; PX];
                for p in 0..PX {
                    pp[p] = (ry[ky] * j.iw + j.cols[ox + p][kx]) * cp;
                }
                let wt = l.wcpu.as_ptr().add(t * pairs * co8 * 2 + vb * 16);
                for pr in 0..pairs {
                    let wp = wt.add(pr * co8 * 2);
                    let mut a = [_mm256_setzero_si256(); PX];
                    for p in 0..PX {
                        a[p] = _mm256_set1_epi32((inp.add(pp[p] + 2 * pr) as *const i32).read_unaligned());
                    }
                    for v in 0..NB {
                        let wv = _mm256_loadu_si256(wp.add(v * 16) as *const __m256i);
                        for p in 0..PX {
                            acc[p][v] = _mm256_add_epi32(acc[p][v], _mm256_madd_epi16(a[p], wv));
                        }
                    }
                }
            }
        }
        let zero = _mm256_setzero_si256();
        let low = _mm256_set1_epi32(0xffff);
        let (qhi, qlo) = (_mm256_set1_epi32(l.q), _mm256_set1_epi32(-l.q));
        for v in 0..NB {
            let co0 = (vb + v) * 8;
            let ld = |s: &[i32]| _mm256_loadu_si256(s.as_ptr().add(co0) as *const __m256i);
            let (b, mp, mn, rnd, shr) = (ld(&l.pb), ld(&l.pmp), ld(&l.pmn), ld(&l.prnd), ld(&l.pshr));
            for p in 0..PX {
                let x = _mm256_add_epi32(acc[p][v], b);
                let m = _mm256_blendv_epi8(mp, mn, _mm256_cmpgt_epi32(zero, x));
                let hi = _mm256_mullo_epi32(_mm256_srai_epi32(x, 16), m);
                let q = _mm256_add_epi32(_mm256_mullo_epi32(_mm256_and_si256(x, low), m), rnd);
                let mut y = _mm256_srav_epi32(_mm256_add_epi32(hi, _mm256_srai_epi32(q, 16)), shr);
                let o = ((oy * ow + ox + p) * l.cout) + co0;
                let n = (l.cout - co0).min(8);
                if l.q == 0 {
                    if n == 8 {
                        _mm256_storeu_si256(out32.as_mut_ptr().add(o) as *mut __m256i, y);
                    } else {
                        let mut t = [0i32; 8];
                        _mm256_storeu_si256(t.as_mut_ptr() as *mut __m256i, y);
                        out32[o..o + n].copy_from_slice(&t[..n]);
                    }
                } else {
                    y = _mm256_min_epi32(_mm256_max_epi32(y, qlo), qhi);
                    let s = _mm256_permute4x64_epi64(_mm256_packs_epi32(y, y), 0b1000);
                    if n == 8 {
                        _mm_storeu_si128(out16.as_mut_ptr().add(o) as *mut __m128i, _mm256_castsi256_si128(s));
                    } else {
                        let mut t = [0i16; 8];
                        _mm_storeu_si128(t.as_mut_ptr() as *mut __m128i, _mm256_castsi256_si128(s));
                        out16[o..o + n].copy_from_slice(&t[..n]);
                    }
                }
            }
        }
    }

    /// SAFETY: the CPU has AVX2; the job's buffers are sized for it
    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn conv(j: &Job, out16: &mut [i16], out32: &mut [i32]) {
        let nv = j.layer.co8() / 8;
        let ow = j.cols.len();
        for oy in 0..j.rows.len() {
            let mut ox = 0;
            while ox < ow {
                let px = (ow - ox).min(3);
                let mut vb = 0;
                while vb < nv {
                    let nb = (nv - vb).min(4);
                    match (px, nb) {
                        (3, 4) => block::<3, 4>(j, oy, ox, vb, out16, out32),
                        (3, 3) => block::<3, 3>(j, oy, ox, vb, out16, out32),
                        (3, 2) => block::<3, 2>(j, oy, ox, vb, out16, out32),
                        (3, _) => block::<3, 1>(j, oy, ox, vb, out16, out32),
                        (2, 4) => block::<2, 4>(j, oy, ox, vb, out16, out32),
                        (2, 3) => block::<2, 3>(j, oy, ox, vb, out16, out32),
                        (2, 2) => block::<2, 2>(j, oy, ox, vb, out16, out32),
                        (2, _) => block::<2, 1>(j, oy, ox, vb, out16, out32),
                        (_, 4) => block::<1, 4>(j, oy, ox, vb, out16, out32),
                        (_, 3) => block::<1, 3>(j, oy, ox, vb, out16, out32),
                        (_, 2) => block::<1, 2>(j, oy, ox, vb, out16, out32),
                        _ => block::<1, 1>(j, oy, ox, vb, out16, out32),
                    }
                    vb += nb;
                }
                ox += px;
            }
        }
    }
}

fn conv(j: &Job, out16: &mut [i16], out32: &mut [i32]) {
    #[cfg(target_arch = "x86_64")]
    {
        static AVX2: OnceLock<bool> = OnceLock::new();
        if *AVX2.get_or_init(|| std::is_x86_feature_detected!("avx2") && std::env::var_os("ACECONV_SR_NOAVX").is_none()) {
            // SAFETY: AVX2 is present
            return unsafe { avx2::conv(j, out16, out32) };
        }
    }
    conv_portable(j, out16, out32)
}

/// The region each layer reads for an output tile: per layer, its input
/// region (x0, x1, y0, y1) and its output region; a layer's output loses a
/// pixel on every side that is not an image edge.
pub(crate) fn regions(depth: usize, w: usize, h: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> Vec<([usize; 4], [usize; 4])> {
    let (mut xa, mut xb) = (x0.saturating_sub(depth), (x1 + depth).min(w));
    let (mut ya, mut yb) = (y0.saturating_sub(depth), (y1 + depth).min(h));
    let mut out = Vec::new();
    for _ in 0..depth {
        let (nxa, nxb) = (if xa == 0 { 0 } else { xa + 1 }, if xb == w { w } else { xb - 1 });
        let (nya, nyb) = (if ya == 0 { 0 } else { ya + 1 }, if yb == h { h } else { yb - 1 });
        out.push(([xa, xb, ya, yb], [nxa, nxb, nya, nyb]));
        (xa, xb, ya, yb) = (nxa, nxb, nya, nyb);
    }
    debug_assert_eq!((xa, xb, ya, yb), (x0, x1, y0, y1));
    out
}

/// The CPU tile edge (source pixels). Any tiling gives the same values:
/// each tile is computed with a halo as deep as the network, in exact
/// integers.
const TILE: usize = 64;

/// The residual of `net` over one tile (`x0..x1`, `y0..y1`) of `src` (u8,
/// `w` x `h` x `net.c` interleaved), on the CPU: (y1-y0) x (x1-x0) x cout.
pub(crate) fn residual_cpu(net: &Net, src: &[u8], w: usize, h: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> Vec<i32> {
    let c = net.c;
    let cp = c + (c & 1);
    let regs = regions(net.layers.len(), w, h, x0, y0, x1, y1);
    let [xa, xb, ya, yb] = regs[0].0;
    let mut buf: Vec<i16> = Vec::with_capacity((xb - xa) * (yb - ya) * cp);
    for y in ya..yb {
        for p in src[(y * w + xa) * c..(y * w + xb) * c].chunks_exact(c) {
            buf.extend(p.iter().map(|&v| v as i16));
            if c != cp {
                buf.push(0);
            }
        }
    }
    let mut out16 = Vec::new();
    let mut out32 = Vec::new();
    for (l, ([xa, xb, ya, _], [nxa, nxb, nya, nyb])) in net.layers.iter().zip(regs) {
        let tap = |v: usize, k: usize, lo: usize, n: usize| (v + k).saturating_sub(1).min(n - 1) - lo;
        let rows: Vec<[usize; 3]> = (nya..nyb).map(|y| [0, 1, 2].map(|k| tap(y, k, ya, h))).collect();
        let cols: Vec<[usize; 3]> = (nxa..nxb).map(|x| [0, 1, 2].map(|k| tap(x, k, xa, w))).collect();
        let n = rows.len() * cols.len() * l.cout;
        out16.clear();
        out32.clear();
        if l.q == 0 {
            out32.resize(n, 0);
        } else {
            out16.resize(n, 0);
        }
        conv(&Job { inp: &buf, iw: xb - xa, rows: &rows, cols: &cols, layer: l }, &mut out16, &mut out32);
        std::mem::swap(&mut buf, &mut out16);
    }
    out32
}

/// Bilinear taps for output `o` of `n` source texels at scale `s`: the two
/// source indices and the second one's weight in 1/(2s).
fn taps(o: usize, n: usize, s: usize) -> (usize, usize, i32) {
    let num = (2 * o + 1).saturating_sub(s);
    let i0 = (num / (2 * s)).min(n - 1);
    (i0, (i0 + 1).min(n - 1), (num % (2 * s)) as i32)
}

fn q8(v: f32) -> u8 {
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}

/// The output of one tile: bilinear skip + the pixel-shuffled residual
/// `res` (from `residual_cpu` or the GPU), rounded to u8: the tile's block
/// of the upscaled image ((x1-x0)*s x (y1-y0)*s x `net.c`). `renorm`: unit
/// normals, renormalised.
pub(crate) fn finish_tile(net: &Net, src: &[u8], w: usize, h: usize, (x0, y0, x1, y1): (usize, usize, usize, usize), res: &[i32], renorm: bool) -> Vec<u8> {
    let (c, s) = (net.c, net.scale as usize);
    let (e, f, g) = (net.ebits(), net.fbits, net.gbits());
    let tw = x1 - x0;
    let bw = tw * s;
    let mut out = vec![0u8; bw * (y1 - y0) * s * c];
    let cout = c * s * s;
    let two_s = 2 * s as i32;
    let half = 1i32 << (g - 1);
    let unit = 255.0 * (1u32 << g) as f32;
    let xt: Vec<(usize, usize, i32)> = (x0 * s..x1 * s).map(|x| taps(x, w, s)).collect();
    let mut tot = [0i32; 3];
    for oy in y0 * s..y1 * s {
        let (ay, by, fy) = taps(oy, h, s);
        let (ly, dy) = (oy / s - y0, oy % s);
        for (i, &(ax, bx, fx)) in xt.iter().enumerate() {
            let ox = x0 * s + i;
            let (lx, dx) = (ox / s - x0, ox % s);
            let rp = &res[(ly * tw + lx) * cout..][..cout];
            for k in 0..c {
                let px = |x: usize, y: usize| src[(y * w + x) * c + k] as i32;
                let top = (two_s - fx) * px(ax, ay) + fx * px(bx, ay);
                let bot = (two_s - fx) * px(ax, by) + fx * px(bx, by);
                let skip = (two_s - fy) * top + fy * bot;
                tot[k] = (skip << (g - e)) + (rp[k * s * s + dy * s + dx] << (g - f));
            }
            let o = &mut out[((oy - y0 * s) * bw + i) * c..][..c];
            if renorm {
                let n = [0, 1, 2].map(|k| (tot[k] as f32 / unit).clamp(0.0, 1.0) * 2.0 - 1.0);
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                if l > 1e-4 {
                    for k in 0..3 {
                        o[k] = q8((n[k] / l + 1.0) * 0.5);
                    }
                    continue;
                }
            }
            for k in 0..c {
                o[k] = ((tot[k] + half) >> g).clamp(0, 255) as u8;
            }
        }
    }
    out
}

/// Copy a tile's block (`finish_tile`) into the whole upscaled image.
pub(crate) fn place(net: &Net, w: usize, (x0, y0, x1, _): (usize, usize, usize, usize), block: &[u8], out: &mut [u8]) {
    let (c, s) = (net.c, net.scale as usize);
    let row = (x1 - x0) * s * c;
    for (r, b) in block.chunks_exact(row).enumerate() {
        let o = ((y0 * s + r) * w * s + x0 * s) * c;
        out[o..o + row].copy_from_slice(b);
    }
}

/// The bilinear upscale alone, rounded (a mask channel nothing reads).
fn bilinear_u8(src: &[u8], w: usize, h: usize, s: usize) -> Vec<u8> {
    let e = 2 * (2 * s as u32).trailing_zeros();
    let two_s = 2 * s as i32;
    let (ow, oh) = (w * s, h * s);
    let xt: Vec<(usize, usize, i32)> = (0..ow).map(|x| taps(x, w, s)).collect();
    let mut out = vec![0u8; ow * oh];
    for oy in 0..oh {
        let (ay, by, fy) = taps(oy, h, s);
        for (ox, &(ax, bx, fx)) in xt.iter().enumerate() {
            let px = |x: usize, y: usize| src[y * w + x] as i32;
            let top = (two_s - fx) * px(ax, ay) + fx * px(bx, ay);
            let bot = (two_s - fx) * px(ax, by) + fx * px(bx, by);
            out[oy * ow + ox] = ((((two_s - fy) * top + fy * bot) + (1 << (e - 1))) >> e).clamp(0, 255) as u8;
        }
    }
    out
}

// ---------------------------------------------------------------- devices --

/// Where the networks run (ACECONV_SR_DEVICE).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    /// the GPU when one works, else the CPU
    Auto,
    Cpu,
    /// as Auto, and a note when the GPU cannot be used
    Gpu,
}

pub const DEVICE_ENV: &str = "ACECONV_SR_DEVICE";

pub fn device() -> Device {
    parse_device(std::env::var(DEVICE_ENV).ok().as_deref())
}

fn parse_device(v: Option<&str>) -> Device {
    match v.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("cpu") => Device::Cpu,
        Some("gpu") => Device::Gpu,
        _ => Device::Auto,
    }
}

/// Maps run on each device since the last `take_note`, and why the GPU was
/// not used.
static ON_GPU: AtomicUsize = AtomicUsize::new(0);
static ON_CPU: AtomicUsize = AtomicUsize::new(0);
static GPU_WHY: Mutex<Option<String>> = Mutex::new(None);

/// What ran the maps since the last call (for the conversion log).
pub fn take_note() -> Option<String> {
    let (g, c) = (ON_GPU.swap(0, Ordering::Relaxed), ON_CPU.swap(0, Ordering::Relaxed));
    if g + c == 0 {
        return None;
    }
    let why = GPU_WHY.lock().unwrap().clone();
    #[cfg(feature = "gpu")]
    let name = crate::car::sr_gpu::name();
    #[cfg(not(feature = "gpu"))]
    let name: Option<String> = None;
    Some(match (g, c, why) {
        (g, 0, _) => format!("upscale: {g} map(s) on the GPU ({})", name.unwrap_or_default()),
        (0, c, Some(w)) => format!("upscale: {c} map(s) on the CPU ({w})"),
        (0, c, None) => format!("upscale: {c} map(s) on the CPU"),
        (g, c, w) => format!("upscale: {g} map(s) on the GPU ({}), {c} on the CPU{}", name.unwrap_or_default(), w.map(|w| format!(" ({w})")).unwrap_or_default()),
    })
}

/// Start the GPU (adapter, device, shader) in the background, so it is
/// ready by the first map (no-op on the CPU setting).
pub fn warm_up() {
    #[cfg(feature = "gpu")]
    if device() != Device::Cpu {
        std::thread::spawn(|| {
            let _ = crate::car::sr_gpu::available();
        });
    }
}

/// Record why the GPU is not used (first reason wins).
pub(crate) fn gpu_off(why: String) {
    let mut g = GPU_WHY.lock().unwrap();
    if g.is_none() {
        if device() == Device::Gpu {
            eprintln!("warning: ACECONV_SR_DEVICE=gpu, but {why}: the upscaler runs on the CPU");
        }
        *g = Some(why);
    }
}

/// Run `net` over `src` (u8, `w` x `h` x `net.c` interleaved): the upscaled
/// u8 image (`w*s` x `h*s` x `c`). Normal maps of unit vectors (`renorm`)
/// come out renormalised. The same bytes on any device.
pub fn run(net: &Net, src: &[u8], w: usize, h: usize, renorm: bool) -> Vec<u8> {
    run_on(net, src, w, h, renorm, device())
}

pub fn run_on(net: &Net, src: &[u8], w: usize, h: usize, renorm: bool, dev: Device) -> Vec<u8> {
    assert_eq!(src.len(), w * h * net.c, "image size");
    let s = net.scale as usize;
    let mut out = vec![0u8; w * s * h * s * net.c];
    // after one failure the GPU is not tried again
    #[cfg(feature = "gpu")]
    if dev != Device::Cpu && GPU_WHY.lock().unwrap().is_none() {
        let done = crate::car::sr_gpu::run(net, src, w, h, &mut |t, res| place(net, w, t, &finish_tile(net, src, w, h, t, res, renorm), &mut out));
        match done {
            Ok(()) => {
                ON_GPU.fetch_add(1, Ordering::Relaxed);
                return out;
            }
            Err(e) => gpu_off(e),
        }
    }
    #[cfg(not(feature = "gpu"))]
    if dev != Device::Cpu {
        gpu_off("built without the GPU path".into());
    }
    ON_CPU.fetch_add(1, Ordering::Relaxed);
    run_cpu(net, src, w, h, renorm, &mut out);
    out
}

fn run_cpu(net: &Net, src: &[u8], w: usize, h: usize, renorm: bool, out: &mut [u8]) {
    use rayon::prelude::*;
    let tiles: Vec<(usize, usize, usize, usize)> = (0..h.div_ceil(TILE)).flat_map(|ty| (0..w.div_ceil(TILE)).map(move |tx| (tx * TILE, ty * TILE, (tx * TILE + TILE).min(w), (ty * TILE + TILE).min(h)))).collect();
    // a band of tiles at a time
    let band = w.div_ceil(TILE) * rayon::current_num_threads().max(1);
    for chunk in tiles.chunks(band) {
        let blocks: Vec<Vec<u8>> = chunk.par_iter().map(|&t| finish_tile(net, src, w, h, t, &residual_cpu(net, src, w, h, t.0, t.1, t.2, t.3), renorm)).collect();
        for (t, b) in chunk.iter().zip(&blocks) {
            place(net, w, *t, b, out);
        }
    }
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
    let out = if net.c == 1 {
        let mut out = vec![0u8; ow * oh * 3];
        for k in 0..3 {
            let plane: Vec<u8> = img.px.chunks_exact(4).map(|p| p[k]).collect();
            let first = plane.first().copied().unwrap_or(0);
            let r = if plane.iter().all(|&v| v == first) {
                vec![first; ow * oh]
            } else if use_[k] {
                run(net, &plane, w, h, false)
            } else {
                bilinear_u8(&plane, w, h, s)
            };
            for (o, v) in out.chunks_exact_mut(3).zip(r) {
                o[k] = v;
            }
        }
        out
    } else {
        let src: Vec<u8> = img.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        run(net, &src, w, h, kind == Kind::Normal && unit_normals(img))
    };
    Some(image::RgbImage::from_raw(ow as u32, oh as u32, out).expect("rgb size"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The training script's `ref_input`: a fixed 37 x 29 image.
    fn ref_input(c: usize) -> (Vec<u8>, usize, usize) {
        let (w, h) = (37usize, 29usize);
        let mut out = vec![0u8; w * h * c];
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
                    out[(y * w + x) * c + k] = v.clamp(0.0, 255.0) as u8;
                }
            }
        }
        (out, w, h)
    }

    #[test]
    fn weights_parse_and_cover_every_kind() {
        for k in [Kind::Graphic, Kind::Photo, Kind::Normal, Kind::Mask] {
            for s in [2, 4] {
                assert!(net(k, s).is_some(), "{k:?} x{s}");
            }
        }
        let (bytes, params) = size();
        assert!(bytes < 3 << 19, "{bytes} bytes");
        assert!(params > 0);
    }

    /// The split requantisation (GPU / AVX2) is the i64 one, at the edges
    /// of its ranges and on a spread of values.
    #[test]
    fn split_requantisation_is_exact() {
        let mut x = 0x2545f4914f6cdd1du64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let accs = [0, 1, -1, 65535, 65536, -65536, -65537, i32::MAX, i32::MIN + 1, i32::MIN, 1 << 30, -(1 << 30)];
        let ms = [0, 1, -1, MMAX, -MMAX, MMAX - 1, 12345, -9876];
        for sh in 16..=30u32 {
            for &a in &accs {
                for &m in &ms {
                    assert_eq!(requant_split(a, m, -m, sh), requant(a, m, -m, sh), "{a} {m} {sh}");
                }
            }
            for _ in 0..20000 {
                let a = next() as i32;
                let m = (next() % (2 * MMAX as u64 + 1)) as i32 - MMAX;
                let n = (next() % (2 * MMAX as u64 + 1)) as i32 - MMAX;
                assert_eq!(requant_split(a, m, n, sh), requant(a, m, n, sh), "{a} {m} {n} {sh}");
            }
        }
    }

    /// Against the training script's exact integer emulation, to the byte.
    #[test]
    fn matches_the_training_reference() {
        let b: &[u8] = include_bytes!("sr_ref.bin");
        assert_eq!(&b[..8], b"ACSRREF2");
        let n = u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize;
        let mut o = 12;
        let mut checked = 0;
        for _ in 0..n {
            let (kind, s) = (b[o], b[o + 1] as usize);
            o += 4;
            let net = nets().iter().find(|x| x.kind == kind && x.scale as usize == s).expect("net for ref");
            let (inp, w, h) = ref_input(net.c);
            let len = w * s * h * s * net.c;
            let want = &b[o..o + len];
            o += len;
            let got = run_on(net, &inp, w, h, false, Device::Cpu);
            let diff = got.iter().zip(want).filter(|(a, b)| a != b).count();
            assert_eq!(diff, 0, "kind {kind} x{s}: {diff} bytes differ");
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

    fn rgb(img: &Image) -> Vec<u8> {
        img.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect()
    }

    /// Tiling and threads do not change a byte: the same image on 1 and 5
    /// threads, and a crop against the whole image away from its cut edges.
    #[test]
    fn deterministic_across_tiles_and_threads() {
        let img = pattern(150, 77);
        let src = rgb(&img);
        let pool = |n| rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap();
        for net in nets() {
            let src: Vec<u8> = if net.c == 1 { img.px.chunks_exact(4).map(|p| p[1]).collect() } else { src.clone() };
            let a = run_on(net, &src, 150, 77, false, Device::Cpu);
            let b = pool(1).install(|| run_on(net, &src, 150, 77, false, Device::Cpu));
            let c = pool(5).install(|| run_on(net, &src, 150, 77, false, Device::Cpu));
            assert!(a == b && a == c, "net {} x{}", net.kind, net.scale);
        }
        // a 60 px crop: inside it (away from its cut edges by the network
        // depth plus the skip's tap) the bytes are the whole image's
        let net = net(Kind::Photo, 4).unwrap();
        let whole = run_on(net, &src, 150, 77, false, Device::Cpu);
        let crop: Vec<u8> = (0..60).flat_map(|y| src[y * 150 * 3..(y * 150 + 60) * 3].to_vec()).collect();
        let small = run_on(net, &crop, 60, 60, false, Device::Cpu);
        let d = net.layers.len() + 1;
        for y in 0..(60 - d) * 4 {
            for x in 0..(60 - d) * 4 {
                for k in 0..3 {
                    assert_eq!(small[(y * 240 + x) * 3 + k], whole[(y * 600 + x) * 3 + k], "{x},{y}");
                }
            }
        }
    }

    /// The AVX2 kernel against the portable one, on every layer shape.
    #[test]
    fn portable_and_avx2_agree() {
        let (w, h) = (23usize, 9usize);
        for net in nets() {
            for l in &net.layers {
                let cp = l.cin_p();
                let lim = if std::ptr::eq(l, &net.layers[0]) { 255 } else { net.layers[0].q };
                let inp: Vec<i16> = (0..w * h * cp).map(|i| {
                    let v = ((i * 2654435761usize) >> 7) as i64 % (2 * lim as i64 + 1) - lim as i64;
                    if i % cp >= l.cin { 0 } else if std::ptr::eq(l, &net.layers[0]) { v.abs() as i16 } else { v as i16 }
                }).collect();
                let rows: Vec<[usize; 3]> = (1..h - 1).map(|y| [y - 1, y, y + 1]).collect();
                let cols: Vec<[usize; 3]> = (1..w - 1).map(|x| [x - 1, x, x + 1]).collect();
                let j = Job { inp: &inp, iw: w, rows: &rows, cols: &cols, layer: l };
                let n = rows.len() * cols.len() * l.cout;
                let (mut a16, mut a32, mut b16, mut b32) = (vec![0i16; n], vec![0i32; n], vec![0i16; n], vec![0i32; n]);
                conv(&j, &mut a16, &mut a32);
                conv_portable(&j, &mut b16, &mut b32);
                assert!(a16 == b16 && a32 == b32, "net {} x{} layer {}x{}", net.kind, net.scale, l.cin, l.cout);
            }
        }
    }

    /// The GPU against the CPU, every network, to the byte (an image wider
    /// than a GPU tile, so tiles meet). Skipped without a GPU.
    #[cfg(feature = "gpu")]
    #[test]
    fn gpu_matches_cpu_on_every_net() {
        if let Err(e) = crate::car::sr_gpu::available() {
            eprintln!("gpu_matches_cpu_on_every_net: skipped ({e})");
            return;
        }
        let img = pattern(301, 157);
        for net in nets() {
            let src: Vec<u8> = if net.c == 1 { img.px.chunks_exact(4).map(|p| p[0]).collect() } else { rgb(&img) };
            let cpu = run_on(net, &src, 301, 157, false, Device::Cpu);
            let mut gpu = vec![0u8; cpu.len()];
            crate::car::sr_gpu::run(net, &src, 301, 157, &mut |t, res| place(net, 301, t, &finish_tile(net, &src, 301, 157, t, res, false), &mut gpu)).expect("gpu run");
            let diff = cpu.iter().zip(&gpu).filter(|(a, b)| a != b).count();
            assert_eq!(diff, 0, "net {} x{}: {diff} bytes differ", net.kind, net.scale);
        }
    }

    #[test]
    fn device_switch() {
        assert_eq!(parse_device(None), Device::Auto);
        assert_eq!(parse_device(Some("auto")), Device::Auto);
        assert_eq!(parse_device(Some(" CPU ")), Device::Cpu);
        assert_eq!(parse_device(Some("gpu")), Device::Gpu);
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
        let plane: Vec<u8> = img.px.chunks_exact(4).map(|p| p[1]).collect();
        let bl = bilinear_u8(&plane, 40, 30, 2);
        assert!(g.pixels().zip(&bl).all(|(p, v)| p[1] == *v));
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

    #[test]
    fn bilinear_skip_matches_the_float_one() {
        // the integer taps are the half-pixel bilinear weights exactly
        for s in [2usize, 4] {
            for n in [1usize, 2, 5] {
                for o in 0..n * s {
                    let f = ((o as f64 + 0.5) / s as f64 - 0.5).max(0.0);
                    let i0 = (f as usize).min(n - 1);
                    let (a, b, fr) = taps(o, n, s);
                    assert_eq!((a, b), (i0, (i0 + 1).min(n - 1)));
                    if b != a {
                        assert_eq!(fr as f64 / (2 * s) as f64, f - i0 as f64);
                    }
                }
            }
        }
    }
}
