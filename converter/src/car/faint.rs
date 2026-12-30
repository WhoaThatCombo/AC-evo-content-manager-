//! Lit print in the cabin that AC1 hardly draws.
//!
//! AC1 blends a part's light by its alpha, as it does the picture: a sheet at
//! an alpha of 13 of 255 under a COLOR of 100 is a bright one
//! (nohesi_bmw_m3_f80's gauges, its console symbols; nohesi_bmw_e90's
//! buttons), and unlit it is as good as not there. The game's cabin has no
//! blended lights: it cuts out, coverage = saturate(2 (alpha - 0.2))
//! (`materials::sync_blend`), and the whole print was cut away. So the part is
//! cut where AC1 shows its light (colour x alpha over the brightest of its own
//! surface), glows in that picture at the light times that brightest, and its
//! own colour is what AC1 shows of it unlit, next to nothing. A soft glow
//! stays under the cut or fades with the picture, and black sheet round the
//! print is no part of it.
//!
//! And print so fine that the first mip levels wash its alpha out
//! (nohesi_bmw_g87_adro's starlight headliner: stars of two texels, a tenth of
//! a millimetre each): in AC1 its light, tens of times white, still shows.

use std::path::Path;
use std::sync::Arc;

use crate::ac1::kn5::Kn5;
use crate::car::body::Sec;
use crate::car::geometry::Inst;
use crate::car::materials::{self, Tex};
use crate::files::Files;
use crate::io::material::{get_prop, set_prop, set_slot};
use crate::io::pb::Msg;
use crate::io::texture::{encode_levels, half, resize_to, Fmt, Image};

/// The alpha at which the cut leaves half of a texel (f9 2.0, f10 0.2).
const HALF: f32 = 0.45;
/// The least AC1 light (COLOR x picture x alpha) worth drawing.
const LEAST: f32 = 0.05;
/// How much of a sheet fine print covers at most, and its light at least.
const FINE: (f64, f32) = (0.01, 4.0);
/// Print is what more than this share of the part shows.
const SHARE: f64 = 0.001;

/// How a lit cut-out part is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Print {
    /// the brightest AC1 draws of its picture (colour x alpha, 0..1)
    pub top: f32,
    /// its alpha is under the cut
    pub faint: bool,
}

/// The texels of `img` a set of meshes shows, with their area (cm2).
pub fn surface<'a, 'k: 'a>(parts: impl Iterator<Item = &'a Inst<'k>>, img: &Image) -> Vec<([u8; 4], f64)> {
    let mut out = Vec::new();
    let at = |t: f32, n: u32| ((t.rem_euclid(1.0) * n as f32) as u32).min(n - 1);
    for i in parts {
        for t in 0..i.mesh.index_count() / 3 {
            let ix = [0, 1, 2].map(|j| i.mesh.index(t * 3 + j) as usize);
            let p = ix.map(|v| { let q = i.mesh.position(v); crate::car::frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64]) });
            let (a, b) = ([0, 1, 2].map(|c| p[1][c] - p[0][c]), [0, 1, 2].map(|c| p[2][c] - p[0][c]));
            let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            let area = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() * 0.5e4;
            let uv = ix.map(|v| i.mesh.uv(v));
            if !area.is_finite() || uv.iter().flatten().any(|v| !v.is_finite()) {
                continue;
            }
            // (many are two triangles with a picture)
            let n = ((area * 20.0) as usize).clamp(4, 20000);
            for k in 0..n {
                let (mut r1, mut r2) = (((k as f32 + 0.5) * 0.618_034).fract(), ((k as f32 + 0.5) * 0.754_878).fract());
                if r1 + r2 > 1.0 {
                    (r1, r2) = (1.0 - r1, 1.0 - r2);
                }
                let q = [0, 1].map(|c| uv[0][c] + r1 * (uv[1][c] - uv[0][c]) + r2 * (uv[2][c] - uv[0][c]));
                let o = ((at(q[1], img.h) * img.w + at(q[0], img.w)) * 4) as usize;
                out.push(([img.px[o], img.px[o + 1], img.px[o + 2], img.px[o + 3]], area / n as f64));
            }
        }
    }
    out
}

/// What AC1 draws of a texel, 0..1: its colour times its alpha.
fn drawn(c: &[u8]) -> f32 {
    c[0].max(c[1]).max(c[2]) as f32 * c[3] as f32 / (255.0 * 255.0)
}

/// Whether a cut-out part of this surface under `light` (AC1's COLOR) is
/// print the cut would lose. None: it is drawn as it is.
pub fn judge(surface: &[([u8; 4], f64)], light: f32) -> Option<Print> {
    let all: f64 = surface.iter().map(|s| s.1).sum();
    if all <= 0.0 || light <= 0.0 {
        return None;
    }
    // what a thousandth of it is over
    let most = |f: &dyn Fn(&[u8; 4]) -> f32| {
        let mut of = vec![0f64; 1001];
        surface.iter().for_each(|(c, a)| of[(f(c) * 1000.0 + 0.5) as usize] += a);
        let mut u = 0.0;
        of.iter().rposition(|a| { u += a; u > SHARE * all }).unwrap_or(0) as f32 / 1000.0
    };
    let (alpha, top) = (most(&|c| c[3] as f32 / 255.0), most(&|c| drawn(c)));
    if top <= 0.0 || top * light < LEAST {
        return None;
    }
    let faint = alpha < HALF;
    let covered = surface.iter().filter(|s| drawn(&s.0) >= HALF * top).map(|s| s.1).sum::<f64>();
    (faint || covered < FINE.0 * all && top * light >= FINE.1).then_some(Print { top, faint })
}

/// The picture of a section's cut-out part and its print, if the cut would
/// lose that (`judge`); `made`: the section's material.
pub fn section(tex: &Tex, k: &Kn5, s: &Sec, insts: &[Inst], made: &Msg, skin: Option<&Path>, light: f32) -> Option<(Arc<Image>, Print)> {
    get_prop(made, "Base_HasOpacityMap", 1).filter(|v| v[0] > 0.5)?;
    let (img, _, _) = tex.image(k.materials.get(s.material)?.texture("txDiffuse")?, skin)?;
    let p = judge(&surface(s.parts.iter().map(|(i, _)| &insts[*i]), &img), light)?;
    Some((img, p))
}

/// The cabin's light on a section (`materials::cabin_tint`).
pub fn tint(k: &Kn5, s: &Sec) -> f32 {
    let p = |n: &str, d: f32| k.materials.get(s.material).and_then(|m| materials::prop(m, n)).unwrap_or(d);
    materials::cabin_tint(p("ksAmbient", 0.3), p("ksDiffuse", 0.4))
}

/// Point a material at them; `own`: it shows its own colour too.
pub fn apply(m: &mut Msg, maps: &Maps, own: bool) {
    if own {
        set_slot(m, "Base_BaseColorMap", &maps.base);
        set_prop(m, "Base_HasBaseColorMap", &[1.0]);
        set_prop(m, "Base_Basecolor", &[1.0; 4]);
    }
    set_slot(m, "Base_OpacityMap", &maps.opacity);
    set_slot(m, "Base_EmissiveMap", &maps.glow);
    set_prop(m, "Base_HasEmissiveMap", &[1.0]);
    set_prop(m, "Base_EmissiveIsBaseColorAndEmissiveMapMasks", &[0.0]);
}

/// The maps of such a part.
pub struct Maps {
    /// its own colour (sRGB), as AC1 shows it unlit
    pub base: String,
    pub opacity: String,
    /// its light, 1 = `Print::top` x the light
    pub glow: String,
}

/// The mip levels of the three: own colour, cut, glow. `tint`: the cabin's
/// light on the part (`materials::cabin_tint`); `grey`: the glow without its
/// colour (an LED brings it).
fn images(img: &Image, p: Print, light: f32, tint: f32, grey: bool, max: u32) -> [Vec<Image>; 3] {
    // (fine print: covered where its light is as bright as a white part)
    let gain = if p.faint { 1.0 } else { (HALF * p.top * light).clamp(1.0, 16.0) };
    let img = resize_to(img, max, true);
    let tone = materials::lin_srgb(tint);
    let map = |f: &dyn Fn(&[u8]) -> [f32; 3]| Image { w: img.w, h: img.h, px: img.px.chunks_exact(4).flat_map(|c| { let v = f(c).map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8); [v[0], v[1], v[2], 255] }).collect() };
    let of = |c: &[u8], k: f32| [0, 1, 2].map(|i| c[i] as f32 / 255.0 * c[3] as f32 / 255.0 * k);
    // (the light adds up in AC1's own numbers, the gain after each level)
    let levels = |img: Image, srgb: bool, gain: f32| {
        let mut l = vec![img];
        while l.last().is_some_and(|i| i.w > 1 || i.h > 1) {
            l.push(half(l.last().unwrap(), srgb));
        }
        if gain > 1.0 {
            l.iter_mut().flat_map(|i| i.px.chunks_exact_mut(4)).for_each(|c| c[..3].iter_mut().for_each(|v| *v = (*v as f32 * gain).min(255.0) as u8));
        }
        l
    };
    let own = map(&|c| of(c, tone));
    let cut = map(&|c| [drawn(c) / p.top; 3]);
    let glow = map(&|c| { let v = of(c, 1.0 / p.top); if grey { [v[0].max(v[1]).max(v[2]); 3] } else { v } });
    [levels(own, true, 1.0), levels(cut, false, gain), levels(glow, false, gain)]
}

/// Write them, `stem` the path without its ending.
#[allow(clippy::too_many_arguments)]
pub fn write(files: &mut Files, stem: &str, img: &Image, p: Print, light: f32, tint: f32, grey: bool, max: u32) -> Maps {
    let [own, cut, glow] = images(img, p, light, tint, grey, max);
    let mut put = |end: &str, l: &[Image], fmt: Fmt| {
        let path = format!("{stem}_{end}.texture");
        let e = encode_levels(l, fmt, path.rsplit('\\').next().unwrap_or(&path));
        files.put(&path, e.header);
        files.put(&format!("{path}mips"), e.mips);
        path
    };
    Maps { base: put("c", &own, Fmt::Bc7), opacity: put("at", &cut, Fmt::Bc4), glow: put("e", &glow, Fmt::Bc7) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` texels of colour `v` at alpha `a`.
    fn of(v: u8, a: u8, n: usize) -> Vec<([u8; 4], f64)> {
        vec![([v, v, v, a], 1.0); n]
    }

    #[test]
    fn a_faint_print_under_a_strong_light() {
        // nohesi_bmw_m3_f80's gauges: white at 13 of 255 under 75, 5 % of the sheet
        let gauges = [of(255, 13, 50), of(0, 0, 950)].concat();
        let p = judge(&gauges, 75.0).unwrap();
        assert!(p.faint && (p.top - 0.051).abs() < 0.001, "{p:?}");
        // no light on it, or none to speak of: a smudge stays a smudge
        assert_eq!(judge(&gauges, 0.0), None);
        assert_eq!(judge(&gauges, 0.5), None);
        // print the cut keeps
        assert_eq!(judge(&[of(255, 255, 50), of(0, 0, 950)].concat(), 75.0), None);
        // black sheet at the alpha of the print is no print
        assert_eq!(judge(&of(0, 13, 1000), 75.0), None);
        // nohesi_bmw_g87_adro's stars: solid, but 1 texel in 700
        let stars = [of(255, 255, 14), of(0, 0, 9986)].concat();
        assert_eq!(judge(&stars, 30.0), Some(Print { top: 1.0, faint: false }));
        assert_eq!(judge(&stars, 2.0), None);
    }

    #[test]
    fn it_is_cut_where_its_light_shows() {
        // print, its soft glow, black sheet round it, nothing
        let row = [[200u8, 100, 50, 26], [200, 100, 50, 8], [0, 0, 0, 26], [255, 255, 255, 0]];
        let img = Image { w: 4, h: 1, px: row.concat() };
        let p = judge(&row.map(|c| (c, 1.0)), 40.0).unwrap();
        let [own, cut, glow] = images(&img, p, 40.0, 0.5, false, 4096).map(|l| l[0].px.chunks_exact(4).map(|c| c[0]).collect::<Vec<u8>>());
        assert!(cut[0] > 250 && (70..90).contains(&cut[1]) && cut[2..] == [0, 0], "{cut:?}");
        assert_eq!(glow, cut);
        // unlit it is next to nothing
        assert!(own.iter().all(|v| *v < 24), "{own:?}");
    }

    #[test]
    fn stars_shine_through_the_mip_levels() {
        let mut img = Image { w: 64, h: 64, px: vec![0; 64 * 64 * 4] };
        img.px[4 * (64 * 20 + 20)..][..4].copy_from_slice(&[255; 4]);
        let most = |light: f32| images(&img, Print { top: 1.0, faint: false }, light, 1.0, true, 4096)[1].iter().map(|i| i.px.chunks_exact(4).map(|c| c[0]).max().unwrap()).collect::<Vec<u8>>();
        // 30 times white: seen at a quarter of the size, 1/16 of a texel, and
        // gone at 1/256
        let (strong, weak) = (most(30.0), most(1.0));
        assert!(strong[2] > 200 && strong[4] < 20, "{strong:?}");
        assert!(weak[0] == 255 && weak[2] < 20, "{weak:?}");
    }
}
