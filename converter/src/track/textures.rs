//! Track textures: every image a converted material uses, encoded once in
//! the format stock tracks use for that slot.
//!
//! Formats (measured over the stock track materials of content.kspkg, the
//! `.texture` header of every filled slot; road_atlanta left out):
//!
//! | use | stock majority | here | cap (ours, stock sizes) |
//! |---|---|---|---|
//! | base colour (`txDiffuse`, `Base_BaseColorMap`) | BC7 sRGB (34) | BC7 sRGB | 4096 (stock: 2048 typical, 4096 on terrain / road bases) |
//! | layer colour (`Red_BaseColorMap`, ...) | BC1 sRGB (13) | BC1 sRGB | 2048 |
//! | normal (`NormalMap`, `Base_NormalMap`) | BC6H (26) | BC6H | 2048 (stock 1024 typical) |
//! | roughness (`RoughnessMap`) | BC4 (27) | BC4 | 1024 (stock 512 typical) |
//! | splat mask (`SpatMap`) | BC1 / BC7 linear (12 / 33) | BC7 linear | 2048 |
//! | flipbook (`txDiffuse` of Particle) | BC7 sRGB (34) | BC7 sRGB | 1024 |
//!
//! Sizes become powers of two (nearest per axis, then the cap). Alpha is
//! kept only where a transparent material uses the image. The brightness
//! gain (look.rs) is baked into base colour textures, in linear light, so
//! identical pixels at one gain are written once.

use anyhow::Result;
use rayon::prelude::*;
use crate::det::{HashMap, HashSet};
use std::path::Path;

use super::scan::Scan;
use crate::io::texture::{self, srgb_lut as lut, Fmt, Image};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Albedo { alpha: bool },
    Layer,
    Normal,
    Rough,
    Splat,
    Flipbook,
}

impl Kind {
    fn fmt(self) -> (Fmt, bool) {
        match self {
            Kind::Albedo { .. } | Kind::Flipbook => (Fmt::Bc7, true),
            Kind::Layer => (Fmt::Bc1D, true),
            Kind::Normal => (Fmt::Bc6h, false),
            Kind::Rough => (Fmt::Bc4, false),
            Kind::Splat => (Fmt::Bc7Linear, false),
        }
    }
    fn cap(self) -> u32 {
        match self {
            Kind::Rough | Kind::Flipbook => 1024,
            Kind::Albedo { .. } => 4096,
            _ => 2048,
        }
    }
    fn suffix(self) -> &'static str {
        match self {
            Kind::Albedo { .. } | Kind::Layer => "",
            Kind::Normal => "_nm",
            Kind::Rough => "_r",
            Kind::Splat => "_mask",
            Kind::Flipbook => "_flip",
        }
    }
}

/// Where a texture's pixels come from.
#[derive(Clone, Debug)]
pub enum Src {
    /// an AC1 texture as it is
    Ac1(usize),
    /// AC1 multilayer base: txDiffuse with the baked channels and the
    /// coverage compensation folded in (look.rs, materials.rs)
    Multi(Box<MultiBake>),
    /// roughness from an AC1 `txMaps` (R specular level, G glossiness)
    Rough { maps: usize, spec: f32, exp: f32 },
    /// the SpatMap: mask channels picked into R, G, B
    Splat { mask: usize, chans: Vec<usize> },
    /// a 2-frame flipbook: [lit | dark] side by side
    Flipbook { tex: usize },
    /// `color`'s RGB with `alpha`'s alpha (AC1 MultiMap alpha-test: the
    /// cutout is in txNormal, `look::cutout_slot`)
    AlphaOf { color: usize, alpha: usize },
    /// a lawn's texture without any colour, in grass green ([`GRASS_HUE`])
    GreyGrass(usize),
}

/// Grass green, linear, of luma 1: the hue of stock lawns (the tufts' and the
/// ground's own green, brands_hatch and spa: about (0.9, 1.1, 0.4)). For a
/// lawn that has none: New Jersey's `grassgreendetail1.dds` is grey (70, 70,
/// 70), which AC1 shows as dark grey and stock's brightness for grass made
/// snow of; the tufts take the ground's colour and were grey too.
pub const GRASS_HUE: [f32; 3] = [0.92, 1.08, 0.44];

/// No colour to speak of: the mean's channels (sRGB) within 6 of 255 of each
/// other, on a texture that is neither near black nor white (snow, and the
/// near white detail maps of 14 tracks, which others colour).
pub fn colourless(mean: [f32; 3]) -> bool {
    let s = mean.map(|c| srgb(c.clamp(0.0, 1.0)) as i32);
    let (lo, hi) = (s[0].min(s[1]).min(s[2]), s[0].max(s[1]).max(s[2]));
    (13..200).contains(&hi) && hi - lo <= 6
}

/// `c` (linear) of that hue at its own brightness; what colour it has stays.
pub fn as_grass(c: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|k| c[k] * GRASS_HUE[k])
}

#[derive(Clone, Debug)]
pub struct MultiBake {
    pub diffuse: Option<usize>,
    pub mask: Option<usize>,
    /// kept channels: (mask channel, mean linear colour of its detail, mean
    /// luma of the layer as written - normalised)
    pub kept: Vec<(usize, [f32; 3], f32)>,
    /// baked channels: (mask channel, linear colour it adds)
    pub baked: Vec<(usize, [f32; 3])>,
    pub magic: f32,
    /// the material's Detail_BaseColorMultiplier
    pub detail_mult: f32,
    /// the uncovered part shows the base (look::Multi::remainder)
    pub remainder: bool,
}

#[derive(Clone, Debug)]
pub struct Job {
    pub src: Src,
    pub kind: Kind,
    pub gain: f32,
    pub name: String,
}

#[derive(Default)]
pub struct Textures {
    jobs: Vec<Job>,
    paths: Vec<String>,
    index: HashMap<String, usize>,
    names: HashSet<String>,
    failed: HashSet<usize>,
    means: HashMap<(usize, bool), [f32; 3]>,
    pub count: usize,
    pub bytes: usize,
    pub notes: Vec<String>,
    /// archive path -> mean linear colour of what was written (colour
    /// kinds) or mean value (masks), for the look report
    pub written_mean: HashMap<String, [f32; 3]>,
}

pub use crate::io::texture::srgb_to_lin as lin;

/// linear -> sRGB byte.
pub fn srgb(v: f32) -> u8 {
    let c = v.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0 + 0.5) as u8
}

pub fn pot(v: u32, cap: u32) -> u32 {
    let mut p = 1u32;
    while p * 2 <= v.max(1) {
        p *= 2;
    }
    // nearest power of two
    if p * 2 <= cap * 2 && (v - p) as f32 > (p * 2 - v) as f32 {
        p *= 2;
    }
    p.clamp(1, cap)
}

/// Bilinear resample (2x box steps first for big reductions).
pub fn resample(img: &Image, w: u32, h: u32) -> Image {
    let mut cur = img.clone();
    while cur.w >= w * 2 && cur.h >= h * 2 {
        cur = texture::half(&cur, true);
    }
    if (cur.w, cur.h) == (w, h) {
        return cur;
    }
    let mut px = vec![0u8; (w * h * 4) as usize];
    let (sx, sy) = (cur.w as f32 / w as f32, cur.h as f32 / h as f32);
    for y in 0..h {
        let fy = ((y as f32 + 0.5) * sy - 0.5).max(0.0);
        let (y0, ty) = (fy as u32, fy.fract());
        let y1 = (y0 + 1).min(cur.h - 1);
        for x in 0..w {
            let fx = ((x as f32 + 0.5) * sx - 0.5).max(0.0);
            let (x0, tx) = (fx as u32, fx.fract());
            let x1 = (x0 + 1).min(cur.w - 1);
            let at = |xx: u32, yy: u32, c: usize| cur.px[((yy.min(cur.h - 1) * cur.w + xx.min(cur.w - 1)) * 4) as usize + c] as f32;
            for c in 0..4 {
                let v = at(x0, y0, c) * (1.0 - tx) * (1.0 - ty) + at(x1, y0, c) * tx * (1.0 - ty) + at(x0, y1, c) * (1.0 - tx) * ty + at(x1, y1, c) * tx * ty;
                px[((y * w + x) * 4) as usize + c] = (v + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
    }
    Image { w, h, px }
}

fn sized(img: Image, cap: u32) -> Image {
    let (w, h) = (pot(img.w, cap), pot(img.h, cap));
    if (w, h) != (img.w, img.h) { resample(&img, w, h) } else { img }
}

/// Rec. 709 luma of a linear colour.
fn lum3(c: &[f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Mean colour of an image (linear for sRGB images), alpha-weighted.
fn image_mean(img: &Image, srgb_: bool) -> [f32; 3] {
    let l = lut();
    let (mut acc, mut w) = ([0f64; 3], 0f64);
    for p in img.px.chunks_exact(4).step_by(7) {
        let a = p[3] as f64 / 255.0;
        for c in 0..3 {
            acc[c] += a * if srgb_ { l[p[c] as usize] as f64 } else { p[c] as f64 / 255.0 };
        }
        w += a;
    }
    acc.map(|x| (x / w.max(1e-6)) as f32)
}

/// A texture's mean as `aceconv albedo` reads it back (stats/albedo.rs
/// `texture_mean`: the largest mip of at most 64 texels, decoded): halved
/// down to that mip, encoded in its own format and decoded again.
fn mean_read_back(img: &Image, job: &Job) -> [f32; 4] {
    let (fmt, srgb_) = job.kind.fmt();
    let img = texture::fit(img, 64, srgb_);
    let enc = texture::encode(&img, fmt, srgb_, &job.name);
    let page = |k: usize| enc.mips.get(k * 65536..(k + 1) * 65536).map(|s| s.to_vec());
    crate::stats::albedo::texture_mean(&enc.header, &page).unwrap_or_else(|| {
        let m = image_mean(&img, srgb_);
        [m[0], m[1], m[2], 1.0]
    })
}

/// Every colour byte through `f` (linear in, linear out), once per value.
fn colour_curve(img: &mut Image, f: impl Fn(f32) -> f32) {
    let t: Vec<u8> = lut().iter().map(|&v| srgb(f(v))).collect();
    img.px.par_chunks_mut(1 << 16).for_each(|c| c.chunks_exact_mut(4).for_each(|p| p[..3].iter_mut().for_each(|v| *v = t[*v as usize])));
}

impl Textures {
    /// Ask for a texture; returns its archive path (the file is written by
    /// `write_all`, after which `ok(path)` says whether it made it).
    pub fn want(&mut self, scan: &Scan, id: &str, job: Job) -> String {
        let key = format!("{:?}|{:?}|{:.3}", job.src, job.kind, job.gain);
        if let Some(&i) = self.index.get(&key) {
            return self.paths[i].clone();
        }
        let _ = scan;
        let base = super::materials::safe(job.name.rsplit_once('.').map(|x| x.0).unwrap_or(&job.name));
        let mut stem = format!("{base}{}", job.kind.suffix());
        if (job.gain - 1.0).abs() > 0.004 {
            stem += &format!("_g{:03}", (job.gain * 100.0).round() as i32);
        }
        while !self.names.insert(stem.clone()) {
            stem.push('_');
        }
        let path = format!("content\\tracks\\{id}\\textures\\{stem}.texture");
        self.jobs.push(job);
        self.paths.push(path.clone());
        self.index.insert(key, self.jobs.len() - 1);
        path
    }

    /// Did the texture at `path` get written?
    pub fn ok(&self, path: &str) -> bool {
        self.paths.iter().position(|p| p == path).map(|i| !self.failed.contains(&i)).unwrap_or(false)
    }

    /// Mean linear colour of an AC1 texture (`texel0`: its first texel, what
    /// AC1 samples for a detail layer with mult 0).
    pub fn mean(&mut self, scan: &Scan, t: usize, texel0: bool) -> [f32; 3] {
        if let Some(m) = self.means.get(&(t, texel0)) {
            return *m;
        }
        let m = texture::decode_any(&scan.texture_bytes(t)).map(|img| {
            let l = lut();
            if texel0 {
                return [l[img.px[0] as usize], l[img.px[1] as usize], l[img.px[2] as usize]];
            }
            // a small copy is plenty for a mean
            let s = if img.w > 256 { texture::resize_to(&img, 256, true) } else { img };
            let mut acc = [0f64; 3];
            for p in s.px.chunks_exact(4) {
                for c in 0..3 {
                    acc[c] += l[p[c] as usize] as f64;
                }
            }
            let n = (s.px.len() / 4).max(1) as f64;
            [(acc[0] / n) as f32, (acc[1] / n) as f32, (acc[2] / n) as f32]
        }).unwrap_or([0.5; 3]);
        self.means.insert((t, texel0), m);
        m
    }

    /// Mean of each channel of a mask texture (raw 0..1, no colour space).
    pub fn mask_mean(&mut self, scan: &Scan, t: usize) -> [f32; 4] {
        texture::decode_any(&scan.texture_bytes(t)).map(|img| {
            let s = if img.w > 256 { texture::resize_to(&img, 256, false) } else { img };
            let mut acc = [0f64; 4];
            for p in s.px.chunks_exact(4) {
                for c in 0..4 {
                    acc[c] += p[c] as f64 / 255.0;
                }
            }
            let n = (s.px.len() / 4).max(1) as f64;
            acc.map(|a| (a / n) as f32)
        }).unwrap_or([1.0, 0.0, 0.0, 0.0])
    }

    /// Mean of every planned texture as `aceconv albedo` reads it back:
    /// each is rendered at its full size (the brightness gain clips bright
    /// texels there, before any mip); nothing is written. Archive path ->
    /// mean (linear for colour). `known`: what earlier rounds measured.
    pub fn probe_means(&self, scan: &Scan, known: &mut HashMap<String, Option<[f32; 4]>>) -> HashMap<String, [f32; 4]> {
        let keys: Vec<String> = self.jobs.iter().map(|j| format!("{:?}|{:?}|{:08x}", j.src, j.kind, j.gain.to_bits())).collect();
        let new: Vec<usize> = (0..keys.len()).filter(|&i| !known.contains_key(&keys[i])).collect();
        // (a few at a time: left alone, a worker that waits for the strips of
        // one picture starts on the next, and they pile up)
        for part in new.chunks(rayon::current_num_threads().clamp(1, 6)) {
            let got: Vec<Option<[f32; 4]>> = part.par_iter().map(|&i| self.render(scan, &self.jobs[i], None).ok().map(|img| mean_read_back(&img, &self.jobs[i]))).collect();
            known.extend(part.iter().map(|&i| keys[i].clone()).zip(got));
        }
        self.paths.iter().zip(&keys).filter_map(|(p, k)| Some((p.clone(), known[k]?))).collect()
    }

    fn render(&self, scan: &Scan, job: &Job, cap: Option<u32>) -> Result<Image> {
        let cap = cap.map(|c| c.min(job.kind.cap())).unwrap_or(job.kind.cap());
        let l = lut();
        let decode = |t: usize| texture::decode_any(&scan.texture_bytes(t));
        let mut img = match &job.src {
            Src::Ac1(t) => sized(decode(*t)?, cap),
            Src::GreyGrass(t) => {
                let mut img = sized(decode(*t)?, cap);
                img.px.par_chunks_exact_mut(4).for_each(|p| {
                    let c = as_grass([l[p[0] as usize], l[p[1] as usize], l[p[2] as usize]]);
                    for k in 0..3 {
                        p[k] = srgb(c[k].min(1.0));
                    }
                });
                img
            }
            Src::Rough { maps, spec, exp } => {
                let mut img = sized(decode(*maps)?, cap);
                img.px.par_chunks_exact_mut(4).for_each(|p| {
                    let s = *spec * (p[0] as f32 / 255.0);
                    let e = *exp * (p[1] as f32 / 255.0).max(0.05);
                    let r = super::look::roughness_of(s, e);
                    p[0] = (r * 255.0 + 0.5) as u8;
                    p[1] = p[0];
                    p[2] = p[0];
                    p[3] = 255;
                });
                img
            }
            Src::Splat { mask, chans } => {
                let mut img = sized(decode(*mask)?, cap);
                for p in img.px.chunks_exact_mut(4) {
                    // channel 4 = inverse alpha (the MultiMap detail weight)
                    let src = [p[0], p[1], p[2], p[3], 255 - p[3]];
                    for k in 0..3 {
                        p[k] = chans.get(k).map(|&c| src[c]).unwrap_or(0);
                    }
                    p[3] = 255;
                }
                img
            }
            Src::AlphaOf { color, alpha } => {
                let mut img = sized(decode(*color)?, cap);
                let a = resample(&decode(*alpha)?, img.w, img.h);
                for (p, q) in img.px.chunks_exact_mut(4).zip(a.px.chunks_exact(4)) {
                    p[3] = q[3];
                }
                img
            }
            Src::Flipbook { tex } => {
                let one = sized(decode(*tex)?, cap / 2);
                let (w, h) = (one.w, one.h);
                let mut px = vec![0u8; (w * 2 * h * 4) as usize];
                for y in 0..h {
                    for x in 0..w {
                        let s = ((y * w + x) * 4) as usize;
                        let lit = ((y * w * 2 + x) * 4) as usize;
                        let dark = ((y * w * 2 + w + x) * 4) as usize;
                        px[lit..lit + 4].copy_from_slice(&one.px[s..s + 4]);
                        // the dark frame: the lamp body at 8 % (ours)
                        for c in 0..3 {
                            px[dark + c] = srgb(l[one.px[s + c] as usize] * 0.08);
                        }
                        px[dark + 3] = one.px[s + 3];
                    }
                }
                Image { w: w * 2, h, px }
            }
            Src::Multi(b) => {
                let mut out = match b.diffuse {
                    Some(t) => sized(decode(t)?, cap),
                    None => Image { w: 4, h: 4, px: vec![255; 64] },
                };
                let mask = match b.mask {
                    Some(t) => Some(resample(&decode(t)?, out.w, out.h)),
                    None => None,
                };
                out.px.par_chunks_exact_mut(4).enumerate().for_each(|(i, px)| {
                    // AC1: D x magic x (sum_kept m L + sum_baked m col + R), R the
                    // uncovered remainder of a detail lerp; EVO sum mode: where
                    // the layers cover, (sum m/S L) x DetailMul x D'; uncovered, D'
                    let m: [f32; 5] = match &mask {
                        Some(mk) => {
                            let a = mk.px[i * 4 + 3] as f32 / 255.0;
                            [mk.px[i * 4] as f32 / 255.0, mk.px[i * 4 + 1] as f32 / 255.0, mk.px[i * 4 + 2] as f32 / 255.0, a, 1.0 - a]
                        }
                        None => [1.0, 0.0, 0.0, 0.0, 0.0],
                    };
                    let mk: f32 = b.kept.iter().map(|(c, _, _)| m[*c]).sum();
                    let all: f32 = mk + b.baked.iter().map(|(c, _)| m[*c]).sum::<f32>();
                    let rem = if b.remainder { (1.0 - all).max(0.0) } else { 0.0 };
                    let wb = (1.0 - mk).clamp(0.0, 1.0);
                    let s = mk.max(1.0);
                    for c in 0..3 {
                        // what EVO's covered region multiplies D' by, per
                        // channel: the written layers' mean colour (each
                        // layer keeps its own colour, scaled by its gain) x
                        // the Detail multiplier. Per channel, not by luma:
                        // the layer already carries the detail's colour, so
                        // a luma-only divisor put that colour into D' a
                        // second time (Brands Hatch grass, whose detail is
                        // green, came out lime; its sand detail, orange)
                        let evo: f32 = b.kept.iter().map(|(ch, mean, n)| m[*ch] / s * (mean[c] * n / lum3(mean).max(1e-3)).min(1.0)).sum::<f32>() * b.detail_mult;
                        let k: f32 = b.kept.iter().map(|(ch, mean, _)| m[*ch] * mean[c]).sum();
                        let bb: f32 = b.baked.iter().map(|(ch, col)| m[*ch] * col[c]).sum::<f32>() + rem;
                        let cover = if b.kept.is_empty() { 0.0 } else { b.magic * (k + bb) / evo.max(1e-3) };
                        let open = if b.baked.is_empty() && !b.remainder { 1.0 } else { b.magic * bb / wb.max(1e-3) };
                        let f = cover * (1.0 - wb) + open.min(8.0) * wb;
                        px[c] = srgb(l[px[c] as usize] * f.clamp(0.0, 8.0));
                    }
                });
                out
            }
        };
        if matches!(job.kind, Kind::Layer | Kind::Albedo { .. }) && (job.gain - 1.0).abs() > 0.004 {
            colour_curve(&mut img, |v| v * job.gain);
        }
        if !matches!(job.kind, Kind::Albedo { alpha: true } | Kind::Flipbook) {
            for p in img.px.chunks_exact_mut(4) {
                p[3] = 255;
            }
        }
        Ok(img)
    }

    /// Encode and write every wanted texture into `<out>\textures\`;
    /// returns their means as `probe_means` does.
    pub fn write_all(&mut self, scan: &Scan, out: &Path) -> Result<HashMap<String, [f32; 4]>> {
        let mut means = HashMap::default();
        std::fs::create_dir_all(out.join("textures"))?;
        let ids: Vec<usize> = (0..self.jobs.len()).collect();
        // one image per worker at a time (a 4096 base map with its mips and
        // a resampled mask is a few hundred MB)
        for chunk in ids.chunks(rayon::current_num_threads().clamp(1, 4)) {
            let done: Vec<(usize, Result<(std::io::Result<usize>, [f32; 3], [f32; 4])>)> = chunk.par_iter().map(|&i| {
                let job = &self.jobs[i];
                let r = self.render(scan, job, None).map(|img| {
                    let (fmt, srgb) = job.kind.fmt();
                    let (mean, read) = (image_mean(&img, srgb), mean_read_back(&img, job));
                    let e = texture::encode(&img, fmt, srgb, &job.name);
                    drop(img);
                    let to = out.join("textures").join(self.paths[i].rsplit('\\').next().unwrap());
                    let wrote = std::fs::write(&to, &e.header).and_then(|()| std::fs::write(to.with_extension("texturemips"), &e.mips));
                    (wrote.map(|()| e.mips.len() + e.header.len()), mean, read)
                });
                (i, r)
            }).collect();
            for (i, r) in done {
                match r {
                    Ok((bytes, mean, read)) => {
                        means.insert(self.paths[i].clone(), read);
                        self.written_mean.insert(self.paths[i].clone(), mean);
                        self.bytes += bytes?;
                        self.count += 1;
                    }
                    Err(e) => {
                        self.failed.insert(i);
                        self.notes.push(format!("texture {}: {e:#} (slot left empty)", self.jobs[i].name));
                    }
                }
            }
        }
        Ok(means)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grey_lawn_turns_green() {
        let lin = |c: [u8; 3]| c.map(|x| lut()[x as usize]);
        // New Jersey's grass; a green lawn, a dry one and black stay
        assert!(colourless(lin([70, 70, 70])));
        assert!(!colourless(lin([72, 80, 45])) && !colourless(lin([103, 92, 79])) && !colourless(lin([5, 5, 5])) && !colourless(lin([231, 229, 231])));
        let g = as_grass(lin([70, 70, 70]));
        let luma = 0.2126 * g[0] + 0.7152 * g[1] + 0.0722 * g[2];
        assert!((luma / lut()[70] - 1.0).abs() < 0.01 && g[1] > g[0] && g[0] > 1.8 * g[2], "{g:?}");
    }

    #[test]
    fn sizes_and_colour() {
        assert_eq!(pot(1000, 2048), 1024);
        assert_eq!(pot(700, 2048), 512);
        assert_eq!(pot(4096, 2048), 2048);
        for v in [0u8, 1, 50, 128, 200, 255] {
            assert_eq!(srgb(lin(v)), v);
        }
        let img = Image { w: 3, h: 5, px: vec![200; 60] };
        let r = resample(&img, 4, 4);
        assert!(r.px.iter().all(|&v| v == 200));
    }
}
