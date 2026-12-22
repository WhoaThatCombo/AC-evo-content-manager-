//! AC1 skins -> EVO liveries, colours and localisation.
//!
//! Stock model (ks_porsche_935, a race car with painted liveries): a livery
//! is a `.design` whose customisable slot (the section name, e.g. EXT_SKIN)
//! replaces the section's material with a livery material under
//! `skins\<design>\`, a `.cardesign` naming the design and the compatible
//! rims, a `.visualcarpreset` (design + material states), and a
//! `.carfinalstate` for the mechanical preset + that visual preset; the
//! mechanical preset lists every visual preset.
//!
//! Here, in AC1 skin folder order (the default skin first):
//! - livery i: every section whose textures the skin resolves differently
//!   from the default skin gets its own material (the default skin's are the
//!   meshes' own materials); a slot per such section in design i;
//! - a representative colour per livery (ours): the DOMINANT colour of the
//!   main paint section (the paint section with the most surface) as AC1
//!   shows it (`dominant`: the paint albedo with its detail layer and paint
//!   tone, over the texels a mesh samples, the most common colour bin's
//!   mean), as an `.oemmultilayercolor` the visual preset shows. The mean
//!   it replaced blended a livery's base with its stripes, numbers and the
//!   black of unused atlas corners (ks_ferrari_488_gt3 "rosso scuderia" read
//!   a 38/255 grey, now #b71013; ks_ferrari_sf15t a brown, now #cc2411;
//!   the skins' own AC1 livery.png swatches: #d40000, #db0002); for a solid
//!   Kunos street paint the two agree;
//! - a paint finish per livery and paint material (`Finishes`: solid /
//!   metallic / pearl / matte / chrome): the CSP car-paint template that
//!   picks the material in that skin (the skin's own ext_config.ini, then
//!   the car's config; `csp::paint_rules`), else AC1's own paint values
//!   (matte only: `ac1_matte`), else the skin's names
//!   (`finish_from_name`), else solid; written as the stock values
//!   (`materials::finish_params`) on the livery material's Base layer and
//!   in the livery's `.oemmultilayercolor` (fields 4..8); a paint whose
//!   finish differs from the default livery's gets its own material;
//! - "Single Colour": the donor's layered paint material on the main paint
//!   section, its paint layer masked to where the AC1 diffuse alpha shows
//!   the detail colour, OEM colours = the liveries' colours (stock cars
//!   offer a single-colour variant);
//! - the donor's own OEM paints (the Abarth's) are removed, with every
//!   reference to them (caliper and rim colours too);
//! - en.cars.loc names every preset, design, colour and slot.
//!
//! Localisation keys (read off stock en.cars.loc against the stock files):
//! presets `<car id>_<slug of the preset description>`, design slots
//! `<car id>_<slot>`, designs and colours `<slug of the description>`.

use anyhow::{anyhow, Result};

use std::path::PathBuf;

use crate::ac1::car::Car;
use crate::ac1::kn5::Kn5;
use crate::car::identity::Identity;
use crate::car::materials::{self, Finish, Kind, MatIn, Templates, Tex};
use crate::files::Files;
use crate::io::pb::{Msg, Val};

/// A metallic finish, from the skin's name.
pub fn is_metallic(skin: &str) -> bool {
    let s = skin.to_lowercase();
    ["metal", "mica", "pearl", "_met", " met"].iter().any(|k| s.contains(k)) || s.ends_with("met")
}

/// A paint finish from a skin's names (the last resort, `Finishes`): matte
/// / matt (a word) / satin / frozen / opaco (metallic when the name also says so, or
/// frozen: BMW's frozen paints are matte metallics), chrome, pearl /
/// chameleon / iridescent, then `is_metallic`; None: the name says nothing.
pub fn finish_from_name(name: &str) -> Option<(Finish, bool)> {
    let s = name.to_lowercase();
    let has = |ws: &[&str]| ws.iter().any(|w| s.contains(w));
    // "matt" only as a word: drivers called Matt / Matthias are no finish
    let matt = regex::Regex::new(r"(^|[^a-z])matt([^a-z]|$)").unwrap().is_match(&s);
    if matt || has(&["matte", "satin", "frozen", "opaco", "opaque"]) {
        return Some((Finish::Matte, is_metallic(&s) || s.contains("frozen")));
    }
    if has(&["chrome", "cromo"]) {
        return Some((Finish::Chrome, true));
    }
    if has(&["pearl", "perla", "nacre", "chameleon", "iridescent"]) {
        return Some((Finish::Pearl, true));
    }
    is_metallic(&s).then_some((Finish::Metallic, true))
}

/// One livery's paint finish and where it came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decided {
    pub finish: Finish,
    /// a matte over a metallic paint (`materials::finish_params`)
    pub metallic: bool,
    /// "csp" (a car-paint template of the car's / the skin's CSP config),
    /// "ac1" (the AC1 paint's reflection), "name" (the skin's names) or
    /// "default" (solid)
    pub from: &'static str,
}

/// AC1's look of paint material `m` in a skin, from its own values: the
/// reflection AC1 caps it at (`fresnelMaxLevel`) and its highlight exponent
/// (`ksSpecularEXP`), each scaled by the mean `txMaps` B / G over the paint
/// (the multimap rule: B the reflection, G the gloss), the skin's own maps
/// when it ships them. Returns (reflection, exponent).
fn ac1_shine(tex: &Tex, m: &crate::ac1::kn5::Material, samples: &[([f32; 2], f32)], skin: Option<&std::path::Path>) -> (f32, f32) {
    let refl = materials::prop(m, "fresnelMaxLevel").unwrap_or(0.0);
    let exp = materials::prop(m, "ksSpecularEXP").unwrap_or(20.0);
    let maps = m.texture("txMaps").and_then(|n| tex.image(n, skin));
    let Some((img, _, _)) = maps.filter(|_| !samples.is_empty()) else { return (refl, exp) };
    let (w, h) = (img.w as usize, img.h as usize);
    let (mut g, mut b, mut n) = (0f64, 0f64, 0f64);
    for &(uv, wgt) in samples {
        let (x, y) = (((uv[0] - uv[0].floor()) * w as f32) as usize % w, ((uv[1] - uv[1].floor()) * h as f32) as usize % h);
        let i = (y * w + x) * 4;
        g += img.px[i + 1] as f64 / 255.0 * wgt as f64;
        b += img.px[i + 2] as f64 / 255.0 * wgt as f64;
        n += wgt as f64;
    }
    if n <= 0.0 {
        return (refl, exp);
    }
    (refl * (b / n) as f32, exp * (g / n) as f32)
}

/// AC1 draws a paint matte when it hardly reflects (`ac1_shine` reflection
/// under 0.15: a gloss paint is 0.3..1, the fleet's paints sit at a
/// fresnelMaxLevel of 0.5..0.6) and its highlight is broad (exponent under
/// 15: roughness 0.6 and up by `materials::roughness`). ks_audi_r8_plus's
/// Sepang Blue Matte skins ship their own maps for it.
pub fn ac1_matte(refl: f32, exp: f32) -> bool {
    refl < 0.15 && exp < 15.0
}

/// The paint finish of every livery and paint material: the CSP car-paint
/// templates that pick the material in that skin first (the skin's own
/// `ext_config.ini` over the car's config; within one, the later section),
/// then AC1's own paint values (`ac1_matte`: matte only - AC1 data does not
/// tell a metallic from a solid), then the skin's names
/// (`finish_from_name`), else solid.
pub struct Finishes {
    by: crate::det::HashMap<(String, usize), Decided>,
    pub notes: Vec<String>,
}

impl Finishes {
    pub fn decide(car: &Car, k: &Kn5, paint: &[usize], tex: &Tex) -> Finishes {
        let skins = list(car);
        let rules = crate::car::csp::paint_rules(&car.dir, &car.folder, &car.skins);
        // mesh names per material (CSP MESHES filters)
        let mut nodes = Vec::new();
        k.root.walk(crate::ac1::kn5::IDENTITY, &mut nodes);
        let mut by = crate::det::HashMap::default();
        let mut counts: Vec<(&'static str, Finish, usize)> = Vec::new();
        let mut each: Vec<String> = Vec::new();
        let mut mats: Vec<usize> = paint.to_vec();
        mats.sort_unstable();
        mats.dedup();
        // the main paint (`main_paint`) is the one the notes count
        let main = mats.iter().copied().max_by(|a, b| main_paint(k, *a).partial_cmp(&main_paint(k, *b)).unwrap_or(std::cmp::Ordering::Equal).then(b.cmp(a)));
        for &mi in &mats {
            let Some(m) = k.materials.get(mi) else { continue };
            let meshes: Vec<&str> = nodes.iter().filter_map(|(n, _)| match &n.kind {
                crate::ac1::kn5::NodeKind::Mesh(me) if me.material_id >= 0 && me.material_id as usize == mi => Some(n.name.as_str()),
                _ => None,
            }).collect();
            let samples = surface_samples(k, mi);
            let kn5_shine = ac1_shine(tex, m, &samples, None);
            for sk in &skins {
                let csp = rules.iter().rev().find(|r| r.applies(&sk.folder, &m.name, &meshes));
                let own_maps = m.texture("txMaps").is_some_and(|t| crate::ac1::car::find_ci(&sk.dir, t).is_some());
                let shine = if own_maps { ac1_shine(tex, m, &samples, Some(&sk.dir)) } else { kn5_shine };
                let named = finish_from_name(&sk.folder).or_else(|| finish_from_name(&sk.display));
                let metallic = named.is_some_and(|n| n.1);
                let d = if let Some(r) = csp {
                    Decided { finish: r.finish, metallic: metallic || matches!(r.finish, Finish::Metallic | Finish::Pearl | Finish::Chrome), from: "csp" }
                } else if ac1_matte(shine.0, shine.1) {
                    Decided { finish: Finish::Matte, metallic, from: "ac1" }
                } else if let Some((f, mt)) = named {
                    Decided { finish: f, metallic: mt, from: "name" }
                } else {
                    Decided { finish: Finish::Solid, metallic: false, from: "default" }
                };
                if Some(mi) == main {
                    match counts.iter_mut().find(|c| c.0 == d.from && c.1 == d.finish) {
                        Some(c) => c.2 += 1,
                        None => counts.push((d.from, d.finish, 1)),
                    }
                    each.push(format!("{} {}{}/{}", sk.folder, d.finish.as_str(), if d.metallic && d.finish == Finish::Matte { " metallic" } else { "" }, d.from));
                }
                by.insert((sk.folder.to_lowercase(), mi), d);
            }
        }
        let mut notes = Vec::new();
        if !counts.is_empty() {
            counts.sort();
            let mn = main.map_or("", |m| k.materials[m].name.as_str());
            notes.push(format!("skins: paint finish of {mn}: {} ({})", counts.iter().map(|(f, x, n)| format!("{} {} {n}", x.as_str(), f)).collect::<Vec<_>>().join(", "), each.join(", ")));
        }
        Finishes { by, notes }
    }

    /// The finish of paint material `mat` in skin folder `skin` (none
    /// decided: solid).
    pub fn of(&self, skin: Option<&str>, mat: usize) -> Decided {
        skin.and_then(|s| self.by.get(&(s.to_lowercase(), mat))).copied()
            .unwrap_or(Decided { finish: Finish::Solid, metallic: false, from: "default" })
    }
}

pub struct Skin {
    pub folder: String,
    pub dir: PathBuf,
    pub display: String,
}

pub fn list(car: &Car) -> Vec<Skin> {
    car.skins.iter().map(|f| {
        let dir = car.skin_dir(f);
        let display = crate::ac1::car::find_ci(&dir, "ui_skin.json").and_then(|p| std::fs::read(p).ok())
            .and_then(|b| crate::ac1::car::ui_field(&String::from_utf8_lossy(&b), "skinname"))
            .unwrap_or_else(|| pretty(f));
        Skin { folder: f.clone(), dir, display }
    }).collect()
}

fn pretty(f: &str) -> String {
    let s: String = f.trim_start_matches(|c: char| c.is_ascii_digit() || c == '_').replace('_', " ");
    let s = if s.trim().is_empty() { f.replace('_', " ") } else { s };
    s.split_whitespace().map(|w| {
        let mut c = w.chars();
        c.next().map(|x| x.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    }).collect::<Vec<_>>().join(" ")
}

/// Which texture sources a material resolves to under a skin.
/// The content of every texture a material resolves to under a skin (the
/// skin's file or the kn5's): many mods copy every texture into every skin,
/// so a skin's own file does not mean a different look.
fn signature(m: &crate::ac1::kn5::Material, skin: &Skin, tex: &Tex, cache: &mut crate::det::HashMap<String, u64>) -> Vec<u64> {
    m.textures.iter().map(|(_, t)| {
        let key = match crate::ac1::car::find_ci(&skin.dir, t) {
            Some(p) => p.to_string_lossy().to_lowercase(),
            None => format!("kn5:{}", t.to_lowercase()),
        };
        if let Some(h) = cache.get(&key) {
            return *h;
        }
        let h = tex.source(t, Some(&skin.dir)).map(|(b, _)| materials::h64(&b)).unwrap_or(0);
        cache.insert(key, h);
        h
    }).collect()
}

/// The kn5 nodes AC1 draws, with their world matrices: inactive subtrees
/// and hidden / non-renderable meshes left out (a mesh CSP's MESH_ADJUSTMENT
/// hides, an alternative body kit) - they must not pick the main paint or
/// its colour.
fn shown<'s, 'a>(k: &'s Kn5<'a>) -> Vec<(&'s crate::ac1::kn5::Node<'a>, [f32; 16])> {
    fn go<'s, 'a>(n: &'s crate::ac1::kn5::Node<'a>, parent: [f32; 16], out: &mut Vec<(&'s crate::ac1::kn5::Node<'a>, [f32; 16])>) {
        if !n.active {
            return;
        }
        let world = match &n.kind {
            crate::ac1::kn5::NodeKind::Transform(m) => crate::ac1::kn5::mul(m, &parent),
            _ => parent,
        };
        if let crate::ac1::kn5::NodeKind::Mesh(m) = &n.kind {
            if !(m.visible && m.renderable) {
                return;
            }
        }
        out.push((n, world));
        for c in &n.children {
            go(c, world, out);
        }
    }
    let mut out = Vec::new();
    go(&k.root, crate::ac1::kn5::IDENTITY, &mut out);
    out
}

/// A material's surface (mesh-local triangle area): picks the main paint
/// section.
fn surface(k: &Kn5, mat: usize) -> f64 {
    let nodes = shown(k);
    let mut a = 0f64;
    for (n, _) in nodes {
        let crate::ac1::kn5::NodeKind::Mesh(mesh) = &n.kind else { continue };
        if mesh.material_id < 0 || mesh.material_id as usize != mat {
            continue;
        }
        for t in 0..mesh.index_count() / 3 {
            let p = [0, 1, 2].map(|j| mesh.position(mesh.index(t * 3 + j) as usize));
            let (u, v) = ([p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]], [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]]);
            let c = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let x = ((c[0] * c[0] + c[1] * c[1] + c[2] * c[2]) as f64).sqrt() * 0.5;
            if x.is_finite() {
                a += x;
            }
        }
    }
    a
}

/// The rank of paint material `mat` as the car's main paint: a material
/// named as paint (paint / skin / body / chassis / livery / coach) before
/// the others, then the most surface. ks_audi_r8_plus's engine-bay
/// `EXT_Button_Engine` (a skin-replaced diffuse on the damage shader, three
/// times EXT_Car_Paint's surface) was the main paint: every livery's
/// swatch came out black and its finish matte.
fn main_paint(k: &Kn5, mat: usize) -> (bool, f64) {
    let named = regex::Regex::new(r"(paint|skin|body|chassis|livery|coach)").unwrap().is_match(&k.materials[mat].name.to_lowercase());
    (named, surface(k, mat))
}

/// Points on material `mat`'s surface, for what a viewer sees of it: UV
/// and weight (world area) of stratified samples on every triangle (about
/// 60000 in all), leaving out the faces turned to the ground (an F1 car's
/// black floor is a third of its paint surface).
fn surface_samples(k: &Kn5, mat: usize) -> Vec<([f32; 2], f32)> {
    let nodes = shown(k);
    let mut tris: Vec<([[f32; 2]; 3], f32)> = Vec::new();
    for (n, wm) in nodes {
        let crate::ac1::kn5::NodeKind::Mesh(mesh) = &n.kind else { continue };
        if mesh.material_id < 0 || mesh.material_id as usize != mat {
            continue;
        }
        for t in 0..mesh.index_count() / 3 {
            let ix = [0, 1, 2].map(|j| mesh.index(t * 3 + j) as usize);
            let p = ix.map(|i| crate::ac1::kn5::xform(&wm, mesh.position(i)));
            let (u, v) = ([p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]], [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]]);
            let c = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let len = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
            let uv = ix.map(|i| mesh.uv(i));
            if !(len > 0.0) || !len.is_finite() || c[1] / len < -0.5 || uv.iter().flatten().any(|x| !x.is_finite()) {
                continue;
            }
            tris.push((uv, len * 0.5));
        }
    }
    let total: f32 = tris.iter().map(|t| t.1).sum();
    let mut out = Vec::new();
    for (uv, a) in tris {
        let n = ((a / total * 60000.0).ceil() as usize).clamp(1, 4000);
        for s in 0..n {
            let (mut r1, mut r2) = ((((s as f32) + 0.5) * 0.618_034).fract(), (((s as f32) + 0.5) * 0.754_878).fract());
            if r1 + r2 > 1.0 {
                (r1, r2) = (1.0 - r1, 1.0 - r2);
            }
            let q = [0, 1].map(|j| uv[0][j] + r1 * (uv[1][j] - uv[0][j]) + r2 * (uv[2][j] - uv[0][j]));
            out.push((q, a / n as f32));
        }
    }
    out
}

/// The dominant colour (linear) of paint material `mat` as AC1 shows it:
/// at points over its surface (`surface_samples`), the albedo
/// `Tex::albedo` bakes (diffuse x the detail where the alpha lets it
/// through, paint tone; a tiled detail layer as its mean; a textured layer's
/// texels left out), binned at 16 levels per sRGB channel, weighted by
/// area; the mean of the fullest bin.
fn dominant(tex: &Tex, k: &Kn5, mat: usize, samples: &[([f32; 2], f32)], skin: Option<&std::path::Path>) -> Option<[f32; 3]> {
    let m = &k.materials[mat];
    let dname = m.texture("txDiffuse")?;
    let (img, _, _) = tex.image(dname, skin)?;
    let tiled = tex.tiled_detail(m, skin, true);
    // a textured layer (carbon weave) shows where the alpha is low: those
    // texels are the layer, not the paint (ks_ferrari_sf15t's Carpaint: red
    // at alpha 1, a black base under EXT_carbon_fiber at alpha 0 - the
    // whole floor and wings - read as a black car)
    let skip_layer = tiled.as_ref().is_some_and(|t| t.3);
    let layered = tiled.map(|(d, _, _, _)| {
        let mu = materials::mean(&d);
        [0, 1, 2].map(|c| materials::srgb_lin(mu[c]).powf(0.75))
    });
    let det = if layered.is_none() {
        m.texture("txDetail").filter(|_| materials::uses_detail(m)).and_then(|n| tex.image(n, skin)).map(|(d, _, _)| {
            let mu = materials::mean(&d);
            [0, 1, 2].map(|c| materials::srgb_lin(mu[c]))
        })
    } else {
        None
    };
    let (w, h) = (img.w as usize, img.h as usize);
    let texel = |uv: [f32; 2]| {
        let (x, y) = (((uv[0] - uv[0].floor()) * w as f32) as usize % w, ((uv[1] - uv[1].floor()) * h as f32) as usize % h);
        (y * w + x) * 4
    };
    let painted = skip_layer && samples.iter().any(|&(uv, _)| img.px[texel(uv) + 3] >= 128);
    let mut bins: crate::det::HashMap<u16, ([f64; 3], f64)> = crate::det::HashMap::default();
    for &(uv, wgt) in samples {
        let i = texel(uv);
        let c = &img.px[i..i + 4];
        if painted && c[3] < 128 {
            continue;
        }
        let a = c[3] as f32 / 255.0;
        let v: [f32; 3] = [0, 1, 2].map(|k| {
            let l = materials::srgb_lin(c[k] as f32 / 255.0);
            match (&layered, &det) {
                (Some(lm), _) => materials::paint_tone(l) * (a + lm[k] * (1.0 - a)),
                (None, Some(d)) => materials::paint_tone(l * (d[k] + (1.0 - d[k]) * a)),
                (None, None) => materials::paint_tone(l),
            }
        });
        let q = v.map(|l| ((materials::lin_srgb(l.clamp(0.0, 1.0)) * 15.0).round() as u16).min(15));
        let e = bins.entry(q[0] << 8 | q[1] << 4 | q[2]).or_insert(([0.0; 3], 0.0));
        for k in 0..3 {
            e.0[k] += (v[k] * wgt) as f64;
        }
        e.1 += wgt as f64;
    }
    // the fullest bin (ties: the lower key, for determinism)
    let (_, (s, n)) = bins.into_iter().max_by(|a, b| a.1 .1.total_cmp(&b.1 .1).then(b.0.cmp(&a.0)))?;
    Some([0, 1, 2].map(|k| (s[k] / n) as f32))
}

fn srgb_hex(c: [f32; 3]) -> String {
    let b = c.map(|l| (materials::lin_srgb(l.clamp(0.0, 1.0)) * 255.0).round() as u8);
    format!("#{:02x}{:02x}{:02x}", b[0], b[1], b[2])
}

/// `img` scaled to fit a `size` square, centred on transparent.
fn letterbox(img: &crate::io::texture::Image, size: u32) -> crate::io::texture::Image {
    let s = size as f32 / img.w.max(img.h) as f32;
    let (w, h) = (((img.w as f32 * s) as u32).clamp(1, size), ((img.h as f32 * s) as u32).clamp(1, size));
    let mut px = vec![0u8; (size * size * 4) as usize];
    let (ox, oy) = ((size - w) / 2, (size - h) / 2);
    for y in 0..h {
        for x in 0..w {
            let sx = ((x as f32 / s) as u32).min(img.w - 1);
            let sy = ((y as f32 / s) as u32).min(img.h - 1);
            let si = ((sy * img.w + sx) * 4) as usize;
            let di = (((y + oy) * size + x + ox) * 4) as usize;
            px[di..di + 4].copy_from_slice(&img.px[si..si + 4]);
        }
    }
    crate::io::texture::Image { w: size, h: size, px }
}

fn vec3(c: [f32; 3]) -> Msg {
    let mut m = Msg::default();
    for (i, x) in c.iter().enumerate() {
        if *x != 0.0 {
            m.set_f32(i as u32 + 1, *x);
        }
    }
    m
}

fn bytes(s: &str) -> Val {
    Val::Bytes(s.as_bytes().to_vec())
}

/// Slot description as stock writes it ("EXT_SKIN" -> "EXT SKIN").
fn slot_desc(s: &str) -> String {
    s.replace('_', " ")
}

fn read(files: &Files, p: &str) -> Result<Msg> {
    let k = files.find_ci(p).ok_or_else(|| anyhow!("the donor has no {p}"))?;
    Msg::parse(files.get(&k).unwrap())
}

/// A multilayer material state {material, primary {color, oem, emissive}, secondary, tertiary}.
fn ml_state(material: &str, oem: Option<&str>) -> Msg {
    let mut st = Msg::default();
    st.set_str(1, material);
    // channel state: f1 colour, f10 OEM colour, f20 emissive (stock order)
    let mut prim = Msg::default();
    prim.push(1, Val::Msg(Msg::default()));
    if let Some(o) = oem {
        prim.set_str(10, o);
    }
    prim.push(20, Val::Msg(Msg::default()));
    st.push(2, Val::Msg(prim));
    let mut sec = Msg::default();
    sec.push(1, Val::Msg(Msg::default()));
    sec.push(20, Val::Msg(Msg::default()));
    st.push(3, Val::Msg(sec.clone()));
    st.push(4, Val::Msg(sec));
    st
}

/// A design slot {slot, description, material, multilayer {primary {mode, pickers}, secondary, tertiary, oem paths}}.
fn design_slot(slot: &str, material: &str, pickers: bool, oems: &[String]) -> Msg {
    let mut s = Msg::default();
    s.set_str(1, slot);
    s.set_str(2, &slot_desc(slot));
    s.set_str(3, material);
    let mut ml = Msg::default();
    let mut prim = Msg::default();
    if pickers {
        // ChannelCustomization_OemAndPickers (2), with the stock picker set
        prim.set_varint(1, 2);
        for f in [11u32, 12, 13, 14, 15, 16] {
            prim.set_varint(f, 1);
        }
    } else {
        // ChannelCustomization_OemOnly (1)
        prim.set_varint(1, 1);
    }
    ml.push(1, Val::Msg(prim));
    ml.push(2, Val::Msg(Msg::default()));
    ml.push(3, Val::Msg(Msg::default()));
    for o in oems {
        ml.push(4, bytes(o));
    }
    s.push(6, Val::Msg(ml));
    s
}

/// The material of a livery whose default twin a later stage changed after
/// `materials::build` (lights::write's function masks and lamp colours,
/// leds::write's LEDs, the interior windscreen's own template): the finished
/// default `done` with only what differs between the two plain builds,
/// `plain` (default) and `skin`, carried over. Written from the plain build,
/// a skin that shipped any texture of a lamp's material switched the lamp
/// off (ks_mazda_miata: a per-skin metal_detail.dds, no headlamps on 19 of
/// its 20 liveries).
fn restyle(done: &Msg, plain: &Msg, skin: &Msg) -> Msg {
    use crate::io::material::{get_slot, set_slot};
    let mut out = done.clone();
    // another shader (a lens AC1 draws opaque in one skin only): the props
    // and slots do not match up
    if plain.str(1) != skin.str(1) {
        return out;
    }
    let entries = |m: &Msg, num: u32| -> Vec<(String, Msg)> {
        m.subs(num).into_iter().filter_map(|s| Some((s.str(1)?, s))).collect()
    };
    let find = |v: &[(String, Msg)], n: &str| v.iter().find(|x| x.0 == n).map(|x| x.1.encode());
    let (pp, dp) = (entries(plain, 4), entries(done, 4));
    for (n, s) in entries(skin, 4) {
        let was = find(&pp, &n);
        if was.as_deref() != Some(&s.encode()[..]) && was.is_some() && was == find(&dp, &n) {
            if let Some(i) = out.idx(4).into_iter().find(|&i| match &out.fields[i].val {
                Val::Bytes(b) => Msg::parse(b).ok().and_then(|x| x.str(1)).as_deref() == Some(n.as_str()),
                Val::Msg(x) => x.str(1).as_deref() == Some(n.as_str()),
                _ => false,
            }) {
                out.fields[i].val = Val::Msg(s);
            }
        }
    }
    let ds: Vec<String> = entries(done, 5).into_iter().map(|x| x.0).collect();
    for (n, _) in entries(skin, 5) {
        let (a, b) = (get_slot(plain, &n), get_slot(skin, &n));
        if a == b {
            continue;
        }
        let to = b.unwrap_or_default();
        for slot in &ds {
            // the same slot, or one the stage pointed at the same map (an
            // LED's emissive)
            let now = get_slot(done, slot);
            if now == a && (*slot == n || (a.is_some() && get_slot(plain, slot) != a)) {
                set_slot(&mut out, slot, &to);
            }
        }
    }
    materials::sync_blend(&mut out);
    out
}

/// Replace the paths `map` names (ignoring case) anywhere in `m`.
fn repath(m: &mut Msg, map: &[(String, String)]) {
    for f in m.fields.iter_mut() {
        match &mut f.val {
            Val::Msg(x) => repath(x, map),
            Val::Bytes(b) => {
                if let Some((_, to)) = map.iter().find(|(from, _)| b.eq_ignore_ascii_case(from.as_bytes())) {
                    *b = to.as_bytes().to_vec();
                } else if let Some(mut x) = Some(&*b).filter(|b| !b.is_empty() && !b.starts_with(b"content")).and_then(|b| Msg::parse(b).ok()) {
                    let before = x.encode();
                    repath(&mut x, map);
                    if x.encode() != before {
                        f.val = Val::Msg(x);
                    }
                }
            }
            _ => {}
        }
    }
}

pub struct Section<'a> {
    pub name: &'a str,
    pub kind: Kind,
    pub material: usize,
    pub interior: bool,
    pub path: &'a str,
}

pub struct Out {
    pub notes: Vec<String>,
    pub liveries: usize,
}

/// Write the liveries. `sections`: what the body stage wrote, `rims`
/// the rim design's materials (`Wheels::rim_mats`);
/// `paint_tmpl`: the donor's layered paint material (before the body stage
/// replaced it).
#[allow(clippy::too_many_arguments)]
pub fn write(files: &mut Files, ident: &Identity, car: &Car, k: &Kn5, sections: &[Section], rims: &[(String, usize, materials::RimSlot)], tex: &mut Tex, t: &Templates, paint_tmpl: Option<Msg>, fin: &Finishes) -> Result<Out> {
    let base = ident.base();
    let (id, stem) = (ident.id.as_str(), ident.stem.as_str());
    let mut notes = Vec::new();
    let skins = list(car);
    let mut loc: Vec<(String, String)> = Vec::new();
    // donor files (renamed)
    let design1 = format!("{base}\\skins\\design_{stem}_1.design");
    let cardesign1 = format!("{base}\\skins\\design_{stem}_1.cardesign");
    let visual1 = format!("{base}\\presets\\preset_{stem}_visual_1.visualcarpreset");
    let mech = format!("{base}\\presets\\{}.mechanicalcarpreset", ident.mech_preset());
    let fs1 = format!("{base}\\presets\\{id}_preset_{stem}_mech_1_preset_{stem}_visual_1.carfinalstate");
    let rimdesign = format!("{base}\\skins\\rimdesign_{stem}_1.design");
    let compat_rim = files.under(&format!("{base}\\skins")).into_iter().find(|p| p.to_lowercase().ends_with(".compatiblerim")).unwrap_or_default();
    let vis_tmpl = read(files, &visual1)?;
    let fs_tmpl = read(files, &fs1)?;
    let design_tmpl = read(files, &design1)?;
    let oem_dir = format!("{base}\\customization\\oem_mod");
    let oem_tmpl = files.under(&oem_dir).into_iter().find(|p| p.contains("_paint_")).and_then(|p| files.get(&p).and_then(|b| Msg::parse(b).ok())).unwrap_or_default();
    // the donor's own colours go
    for p in files.under(&oem_dir) {
        files.remove(&p);
    }
    let mut paint_secs: Vec<&Section> = sections.iter().filter(|s| s.kind == Kind::Paint).collect();
    // the main paint section first (`main_paint`)
    paint_secs.sort_by(|a, b| main_paint(k, b.material).partial_cmp(&main_paint(k, a.material)).unwrap_or(std::cmp::Ordering::Equal));
    let paint_samples = paint_secs.first().map(|ps| surface_samples(k, ps.material)).unwrap_or_default();
    let skinnable: Vec<&Section> = sections.iter().filter(|s| s.kind != Kind::Mirror && !s.path.contains("common_assets")).collect();
    let default = skins.first();
    // (livery index, default rim material -> the livery's own)
    let mut rim_liveries: Vec<(usize, Vec<(String, String)>)> = Vec::new();
    let mut visuals: Vec<String> = Vec::new();
    let mut colours: Vec<String> = Vec::new();
    let n_liv = skins.len().max(1);
    let mut sig_cache = crate::det::HashMap::default();
    for li in 0..n_liv {
        let i = li + 1;
        let skin = skins.get(li);
        let skin_name = skin.map(|s| s.display.clone()).unwrap_or_else(|| "Standard".into());
        // sections this livery changes
        // (slot, material, paint?)
        let mut slots: Vec<(String, String, bool)> = Vec::new();
        for s in &skinnable {
            let m = &k.materials[s.material];
            // a paint whose finish differs from the default livery's gets
            // its own material too (ks_audi_r8_plus: the matte skins)
            let differs = match (skin, default) {
                (Some(sk), Some(d)) if li > 0 => signature(m, sk, tex, &mut sig_cache) != signature(m, d, tex, &mut sig_cache)
                    || (s.kind == Kind::Paint && {
                        // the finish, not how it was decided
                        let (a, b) = (fin.of(Some(&sk.folder), s.material), fin.of(Some(&d.folder), s.material));
                        (a.finish, a.metallic) != (b.finish, b.metallic)
                    }),
                _ => false,
            };
            if li == 0 || !differs {
                if s.kind == Kind::Paint {
                    slots.push((s.name.to_string(), s.path.to_string(), true));
                }
                continue;
            }
            let sk = skin.unwrap();
            let d = fin.of(Some(&sk.folder), s.material);
            let inp = MatIn { kind: s.kind, m, interior: s.interior, skin: Some((sk.folder.as_str(), sk.dir.clone())), finish: d.finish, metallic: d.metallic };
            let mut mm = materials::build(files, tex, t, &inp);
            // what the later stages made of the default livery's material
            // (lamp masks and colours, LEDs, the windscreen) stays
            if let (Some(d), Some(done)) = (default, files.get(s.path).and_then(|b| Msg::parse(b).ok())) {
                let f = fin.of(Some(&d.folder), s.material);
                let inp = MatIn { kind: s.kind, m, interior: s.interior, skin: Some((d.folder.as_str(), d.dir.clone())), finish: f.finish, metallic: f.metallic };
                let plain = materials::build(files, tex, t, &inp);
                if plain.encode() != done.encode() {
                    mm = restyle(&done, &plain, &mm);
                }
            }
            let p = format!("{base}\\skins\\{}\\{}.material", materials::slug(&sk.folder), s.name);
            files.put(&p, mm.encode());
            slots.push((s.name.to_string(), p, s.kind == Kind::Paint));
        }
        // rims the livery paints its own way (77 of the 399 fleet cars:
        // ks_toyota_supra_mkiv_tuned's 10 of 13)
        if let (Some(sk), Some(d)) = (skin.filter(|_| li > 0), default) {
            let mut map = Vec::new();
            for (path, mi, slot) in rims {
                let m = &k.materials[*mi];
                if signature(m, sk, tex, &mut sig_cache) == signature(m, d, tex, &mut sig_cache) {
                    continue;
                }
                let mm = materials::build_rim(files, tex, t, m, Some((sk.folder.as_str(), sk.dir.clone())), *slot).encode();
                if files.get(path) == Some(&mm) {
                    continue;
                }
                let p = format!("{base}\\skins\\{}\\rims\\{}.material", materials::slug(&sk.folder), slot.batch());
                files.put(&p, mm);
                map.push((path.clone(), p));
            }
            if !map.is_empty() {
                rim_liveries.push((i, map));
            }
        }
        // paint first: the visual preset's first state carries the colour
        slots.sort_by_key(|x| !x.2);
        // the livery's colour
        let colour = paint_secs.first().and_then(|ps| {
            let m = &k.materials[ps.material];
            let sk = skin.map(|s| (s.folder.as_str(), s.dir.as_path()));
            let mean = tex.albedo(files, m, sk, true, 1.0).map(|(_, c)| c);
            let dom = dominant(tex, k, ps.material, &paint_samples, sk.map(|s| s.1));
            if li == 0 {
                if let (Some(d), Some(mu)) = (dom, mean) {
                    notes.push(format!("skins: {} colour {} (dominant; the mean is {}) from {}", skin_name, srgb_hex(d), srgb_hex(mu), ps.name));
                }
            }
            dom.or(mean)
        }).unwrap_or([0.3, 0.3, 0.3]);
        let oem_path = format!("{oem_dir}\\{stem}_paint_{i}.oemmultilayercolor");
        let mut oem = oem_tmpl.clone();
        oem.set_str(2, &format!("{stem} paint {i}"));
        oem.set(3, Val::Msg(vec3(colour)));
        // the livery's finish (`Finishes`) as the stock OEM paints carry it
        // (fields 4..8; a zero left out, as stock files do)
        let d = paint_secs.first().map(|ps| fin.of(skin.map(|s| s.folder.as_str()), ps.material)).unwrap_or(fin.of(None, 0));
        let fp = materials::finish_params(d.finish, d.metallic, colour, &format!("{} {}", skin.map_or("", |s| s.folder.as_str()), skin.map_or("", |s| s.display.as_str())));
        for (n, v) in [(4, fp.metal), (5, fp.rough), (6, fp.clear_coat), (7, fp.clear_coat_rough), (8, fp.flake)] {
            if v > 0.0 {
                oem.set_f32(n, v);
            } else {
                oem.remove(n);
            }
        }
        oem.fields.sort_by_key(|x| x.num);
        files.put(&oem_path, oem.encode());
        colours.push(oem_path.clone());
        loc.push((format!("{stem}_paint_{i}"), skin_name.clone()));
        // design / cardesign / visual / final state
        let design = format!("{base}\\skins\\design_{stem}_{i}.design");
        let cardesign = format!("{base}\\skins\\design_{stem}_{i}.cardesign");
        let visual = format!("{base}\\presets\\preset_{stem}_visual_{i}.visualcarpreset");
        let fs = format!("{base}\\presets\\{id}_preset_{stem}_mech_1_preset_{stem}_visual_{i}.carfinalstate");
        let mut d = design_tmpl.clone();
        d.set_str(2, &format!("{stem} design {i}"));
        d.remove(3);
        for (slot, mat, paint) in &slots {
            let oems = if *paint { std::slice::from_ref(&oem_path) } else { &[] };
            d.push(3, Val::Msg(design_slot(slot, mat, false, oems)));
        }
        files.put(&design, d.encode());
        let mut cd = Msg::default();
        cd.set_str(1, &design);
        if !compat_rim.is_empty() {
            cd.set_str(2, &compat_rim);
        }
        files.put(&cardesign, cd.encode());
        let mut v = vis_tmpl.clone();
        v.set_str(2, &format!("{stem} visual {i}"));
        v.set_str(3, &skin_name);
        v.set_str(5, &cardesign);
        v.remove(8);
        let mut states = Vec::new();
        for (_, mat, paint) in &slots {
            states.push(ml_state(mat, if *paint { Some(&oem_path) } else { None }));
        }
        for st in states {
            v.push(8, Val::Msg(st));
        }
        files.put(&visual, v.encode());
        let mut f = fs_tmpl.clone();
        {
            let body = f.msg_mut(10)?;
            body.set_str(2, &visual);
            body.remove(3);
            for (slot, mat, paint) in &slots {
                let mut e = Msg::default();
                e.set_str(1, &slot_desc(slot));
                e.push(2, Val::Msg(ml_state(mat, if *paint { Some(&oem_path) } else { None })));
                body.push(3, Val::Msg(e));
            }
            // keep field order: 1, 2, 3.., 100, 101
            body.fields.sort_by_key(|x| x.num);
        }
        files.put(&fs, f.encode());
        visuals.push(visual);
        loc.push((format!("{id}_{stem}_visual_{i}"), skin_name.clone()));
        loc.push((format!("{stem}_design_{i}"), skin_name.clone()));
    }
    // Single Colour
    if let (Some(ps), Some(mut pm)) = (paint_secs.first(), paint_tmpl) {
        let i = n_liv + 1;
        let m = &k.materials[ps.material];
        let dname = m.texture("txDiffuse").unwrap_or("").to_string();
        let sk = default.map(|s| (s.folder.as_str(), s.dir.as_path()));
        // base layer: the diffuse as AC1 shows it where alpha is 1; paint
        // layer (Red) where the alpha lets the detail colour through
        if let Some((img, _, _)) = tex.image(&dname, sk.map(|s| s.1)) {
            let img = crate::io::texture::resize_to(&img, 2048, true);
            let px: Vec<u8> = img.px.chunks_exact(4).flat_map(|c| [255 - c[3], 0, 0, 255]).collect();
            let mask = crate::io::texture::Image { w: img.w, h: img.h, px };
            let mp = format!("{base}\\texture\\{}_paintmask.texture", materials::slug(&dname));
            let e = crate::io::texture::encode(&mask, crate::io::texture::Fmt::Bc1D, true, "paintmask.png");
            files.put(&mp, e.header);
            files.put(&format!("{mp}mips"), e.mips);
            crate::io::material::set_slot(&mut pm, "SpatMap", &mp);
            if let Some(p) = tex.get(files, &dname, materials::Role::Color, sk) {
                crate::io::material::set_slot(&mut pm, "Base_BaseColorMap", &p);
                crate::io::material::set_prop(&mut pm, "Base_HasBaseColorMap", &[1.0]);
            }
        }
        for (n, v) in [("Splatmap_UseConstant", &[0.0][..]), ("Splatmap_Constant", &[0.0, 0.0, 0.0, 0.0]), ("Green_Enable", &[0.0]), ("Blue_Enable", &[0.0]),
            ("Base_HasAmbientOcclusionMap", &[0.0]), ("Base_Basecolor", &[1.0, 1.0, 1.0, 0.0])] {
            crate::io::material::set_prop(&mut pm, n, v);
        }
        crate::io::material::set_slot(&mut pm, "Base_AmbientOcclusionMap", "");
        let single_mat = format!("{base}\\materials\\{}_SINGLE.material", ps.name);
        files.put(&single_mat, pm.encode());
        let design = format!("{base}\\skins\\design_{stem}_{i}.design");
        let cardesign = format!("{base}\\skins\\design_{stem}_{i}.cardesign");
        let visual = format!("{base}\\presets\\preset_{stem}_visual_{i}.visualcarpreset");
        let fs = format!("{base}\\presets\\{id}_preset_{stem}_mech_1_preset_{stem}_visual_{i}.carfinalstate");
        let mut d = design_tmpl.clone();
        d.set_str(2, &format!("{stem} design {i}"));
        d.remove(3);
        d.push(3, Val::Msg(design_slot(ps.name, &single_mat, true, &colours)));
        files.put(&design, d.encode());
        let mut cd = Msg::default();
        cd.set_str(1, &design);
        if !compat_rim.is_empty() {
            cd.set_str(2, &compat_rim);
        }
        files.put(&cardesign, cd.encode());
        let mut v = vis_tmpl.clone();
        v.set_str(2, &format!("{stem} visual {i}"));
        v.set_str(3, "Single Colour");
        v.set_str(5, &cardesign);
        v.remove(8);
        v.push(8, Val::Msg(ml_state(&single_mat, colours.first().map(|s| s.as_str()))));
        files.put(&visual, v.encode());
        let mut f = fs_tmpl.clone();
        {
            let body = f.msg_mut(10)?;
            body.set_str(2, &visual);
            body.remove(3);
            let mut e = Msg::default();
            e.set_str(1, &slot_desc(ps.name));
            e.push(2, Val::Msg(ml_state(&single_mat, colours.first().map(|s| s.as_str()))));
            body.push(3, Val::Msg(e));
            body.fields.sort_by_key(|x| x.num);
        }
        files.put(&fs, f.encode());
        visuals.push(visual);
        loc.push((format!("{id}_{stem}_visual_{i}"), "Single Colour".into()));
        loc.push((format!("{stem}_design_{i}"), "Single Colour".into()));
    }
    let _ = cardesign1;
    // menu thumbnails: stock cars carry one per final state,
    // generated\thumbnails\<id>-<mech preset>-<visual preset>.texture,
    // 1024 x 1024 BC7; ours from the AC1 skin's preview.jpg, centred. A
    // skin without one (chevrolet_impala's "template" folder: two PSDs)
    // and the single colour take the default skin's, else any skin's: a
    // visual without a thumbnail shows an empty tile
    let preview = |s: &Skin| crate::ac1::car::find_ci(&s.dir, "preview.jpg").and_then(|p| std::fs::read(p).ok()).and_then(|b| crate::io::texture::decode_any(&b).ok()).filter(|i| i.w > 0 && i.h > 0);
    let tdir = format!("{base}\\generated\\thumbnails");
    for p in files.under(&tdir) {
        if !p.ends_with("\\.texture") && !p.ends_with("\\.texturemips") {
            files.remove(&p);
        }
    }
    for (vi, v) in visuals.iter().enumerate() {
        let Some(img) = skins.get(vi).and_then(preview).or_else(|| default.and_then(preview)).or_else(|| skins.iter().find_map(preview)) else {
            notes.push(format!("skins: no AC1 preview.jpg for {v} - no thumbnail"));
            continue;
        };
        let vstem = v.rsplit('\\').next().unwrap_or(v).trim_end_matches(".visualcarpreset");
        let tp = format!("{tdir}\\{id}-{}-{vstem}.texture", ident.mech_preset());
        let e = crate::io::texture::encode(&letterbox(&img, 1024), crate::io::texture::Fmt::Bc7, true, "thumbnail.png");
        files.put(&tp, e.header);
        files.put(&format!("{tp}mips"), e.mips);
    }
    // the mechanical preset lists every visual
    let mut mp = read(files, &mech)?;
    mp.remove(8);
    let rest: Vec<_> = mp.fields.drain(..).collect();
    let mut placed = false;
    for f in rest {
        if !placed && f.num > 8 {
            for v in &visuals {
                mp.push(8, bytes(v));
            }
            placed = true;
        }
        mp.fields.push(f);
    }
    if !placed {
        for v in &visuals {
            mp.push(8, bytes(v));
        }
    }
    files.put(&mech, mp.encode());
    // rim design / final states: no donor rim colour
    if let Some(key) = files.find_ci(&rimdesign) {
        let mut d = Msg::parse(files.get(&key).unwrap())?;
        for idx in d.idx(3) {
            let s = d.open(idx)?;
            let slot = s.str(1).unwrap_or_default();
            if let Some(mi) = s.idx(6).first().copied() {
                let ml = s.open(mi)?;
                ml.remove(4);
                // the converted rim wears the AC1 rim's own maps on its base
                // layer: no channel recolours it (mode 0, ChannelCustomization_None;
                // the donor's EXT_RIM offered OEM colours + pickers, mode 2).
                // The blur slots keep inheriting from EXT_RIM (mode 3).
                if slot == "EXT_RIM" || slot == "EXT_RIM_DECAL" {
                    for ch in [1u32, 2, 3] {
                        if let Some(ci) = ml.idx(ch).first().copied() {
                            ml.open(ci)?.remove(1);
                        }
                    }
                }
            }
        }
        files.put(&key, d.encode());
    }
    for p in files.under(&format!("{base}\\presets")) {
        if !p.to_lowercase().ends_with(".carfinalstate") {
            continue;
        }
        let mut f = Msg::parse(files.get(&p).unwrap())?;
        if let Some(ri) = f.idx(20).first().copied() {
            let rims = f.open(ri)?;
            for e in rims.idx(3) {
                let ent = rims.open(e)?;
                if let Some(vi) = ent.idx(2).first().copied() {
                    let st = ent.open(vi)?;
                    for ch in [2u32, 3, 4] {
                        for c in st.idx(ch) {
                            st.open(c)?.remove(10);
                        }
                    }
                }
            }
        }
        files.put(&p, f.encode());
    }
    // the liveries with rims of their own: a rim design each on the same
    // rim meshes, named by the livery's visual and final state. Stock does
    // the same (ks_mazda_mx5_na's rim_mx5na_1_6jx14.rimmesh lists two rim
    // designs, the black one on skins\\rim_14_alloy_fl_black materials)
    if let Some(d) = files.find_ci(&rimdesign).filter(|_| !rim_liveries.is_empty()).and_then(|p| files.get(&p)).and_then(|b| Msg::parse(b).ok()) {
        let mut designs = Vec::new();
        for (i, map) in &rim_liveries {
            let p = format!("{base}\\skins\\rimdesign_{stem}_{i}_livery.design");
            let mut map = map.clone();
            let mut d = d.clone();
            d.set_str(2, &format!("{stem} rim design {i}"));
            repath(&mut d, &map);
            files.put(&p, d.encode());
            let name = skins.get(i - 1).map_or("", |s| s.display.as_str());
            loc.push((format!("{stem}_rim_design_{i}"), name.to_string()));
            map.push((rimdesign.clone(), p.clone()));
            designs.push(p);
            for f in [format!("{base}\\presets\\preset_{stem}_visual_{i}.visualcarpreset"), format!("{base}\\presets\\{id}_preset_{stem}_mech_1_preset_{stem}_visual_{i}.carfinalstate")] {
                let mut m = read(files, &f)?;
                repath(&mut m, &map);
                files.put(&f, m.encode());
            }
        }
        for p in files.under(&format!("{base}\\skins")).into_iter().filter(|p| p.to_lowercase().ends_with(".rimmesh")) {
            let mut m = read(files, &p)?;
            let at = m.fields.iter().rposition(|f| f.num <= 10).map_or(0, |x| x + 1);
            for (j, d) in designs.iter().enumerate() {
                m.fields.insert(at + j, crate::io::pb::Field { num: 10, val: bytes(d) });
            }
            files.put(&p, m.encode());
        }
        notes.push(format!("skins: {} liveries with rims of their own", rim_liveries.len()));
    }
    // localisation
    let lp = format!("{base}\\uiresources\\localization\\en.cars.loc");
    if let Some(key) = files.find_ci(&lp) {
        let t = String::from_utf8_lossy(files.get(&key).unwrap()).into_owned();
        let mut rows: Vec<(String, String)> = t.lines().filter_map(|l| l.split_once('=')).map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
            .filter(|(k, _)| {
                let kl = k.to_lowercase();
                // donor colours, caliper and its stock-keyed rim go
                !(kl.starts_with(&format!("{stem}_paint_")) || kl.starts_with(&format!("{stem}_caliper")) || kl.starts_with(&format!("{stem}_rim_")) || kl.starts_with("ultraleggera") || kl == "design_1"
                    || kl.starts_with(&format!("{id}_{stem}_visual_")) || kl == format!("{id}_ext_caliper"))
            }).collect();
        for s in sections.iter().filter(|s| s.kind == Kind::Paint) {
            let n = s.name.strip_prefix("EXT_SKIN").map(|r| r.trim_start_matches('_').to_string()).unwrap_or_default();
            rows.push((format!("{id}_{}", s.name), if n.is_empty() { "Body Colour".into() } else { format!("Body Colour {n}") }));
        }
        rows.extend(loc);
        rows.push((crate::ids::slug(&format!("{} Wheel", ident.display)), format!("{} Wheel", ident.display)));
        rows.sort_by_key(|(k, _)| k.to_lowercase());
        rows.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
        files.put(&key, rows.iter().map(|(k, v)| format!("{k}={v}\r\n")).collect::<String>().into_bytes());
    }
    notes.push(format!("skins: {} liveries{}", n_liv, if paint_secs.is_empty() { " (no paint section: no single-colour variant)" } else { " + single colour" }));
    Ok(Out { notes, liveries: visuals.len() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fleet() -> Option<std::path::PathBuf> {
        Some(crate::io::gamedir::ac1_dir()?.join("content").join("cars")).filter(|p| p.is_dir())
    }

    /// The paint materials of an AC1 car as the converter finds them (the
    /// kinds of the exterior meshes), CSP applied.
    fn paint_of(car: &Car, k: &Kn5) -> Vec<usize> {
        let mut st = crate::det::HashSet::default();
        for s in &car.skins {
            for e in std::fs::read_dir(car.skin_dir(s)).into_iter().flatten().flatten() {
                st.insert(e.file_name().to_string_lossy().to_lowercase());
            }
        }
        let mut h = materials::Hints::from_data(car.ini("lights.ini"), car.ini("mirrors.ini"), st);
        h.paint = materials::paint_fallback(&k.materials, &h);
        h.damage_not_paint = materials::damage_not_paint(&k.materials, &h);
        let mut nodes = Vec::new();
        k.root.walk(crate::ac1::kn5::IDENTITY, &mut nodes);
        let mut out: Vec<usize> = nodes.iter().filter_map(|(n, _)| match &n.kind {
            crate::ac1::kn5::NodeKind::Mesh(me) if me.material_id >= 0 => {
                let mi = me.material_id as usize;
                (materials::kind_of(&k.materials[mi], &n.name, false, false, false, &h) == Kind::Paint).then_some(mi)
            }
            _ => None,
        }).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Each skin's finish of paint material `main` (None: `main_paint`).
    fn decide(folder: &str, main: Option<&str>) -> Option<(Vec<(String, Decided)>, Vec<String>)> {
        let car = Car::open(&fleet()?.join(folder)).ok()?;
        let mut k = car.kn5().ok()?;
        crate::car::csp::apply(&car.dir, &car.folder, &mut k);
        let paint = paint_of(&car, &k);
        let main = match main {
            Some(n) => k.materials.iter().position(|m| m.name.eq_ignore_ascii_case(n))?,
            None => *paint.iter().max_by(|a, b| main_paint(&k, **a).partial_cmp(&main_paint(&k, **b)).unwrap())?,
        };
        let tex = Tex::new(&k, "t");
        let f = Finishes::decide(&car, &k, &paint, &tex);
        if std::env::var("ACECONV_FINISH_SURVEY").is_ok_and(|v| v != "1") {
            let m = &k.materials[main];
            println!("{folder}: main {} shine {:?}", m.name, ac1_shine(&tex, m, &surface_samples(&k, main), None));
        }
        Some((car.skins.iter().map(|s| (s.clone(), f.of(Some(s), main))).collect(), f.notes))
    }

    #[test]
    fn repath_reaches_nested_paths() {
        let st = ml_state("content\\a\\EXT_RIM.material", None);
        let mut e = Msg::default();
        e.set_str(1, "RIM");
        e.push(2, Val::Bytes(st.encode()));
        let mut m = Msg::default();
        m.push(20, Val::Bytes(e.encode()));
        repath(&mut m, &[("content\\A\\EXT_RIM.material".into(), "content\\b.material".into())]);
        let m = Msg::parse(&m.encode()).unwrap();
        let e = m.sub(20).unwrap();
        assert_eq!(e.str(1).as_deref(), Some("RIM"));
        assert_eq!(e.sub(2).unwrap().str(1).as_deref(), Some("content\\b.material"));
    }

    /// A livery keeps what the lamp / LED stages did to the default material
    /// and takes only its own textures and values.
    #[test]
    fn restyle_keeps_the_stage_work() {
        use crate::io::material::{get_prop, get_slot, set_prop, set_slot};
        let mut plain = Msg::default();
        plain.set_str(1, "VehicleLight");
        set_slot(&mut plain, "Base_BaseColorMap", "a.texture");
        set_slot(&mut plain, "FunctionMask1", "");
        set_slot(&mut plain, "Base_EmissiveMap", "");
        set_prop(&mut plain, "LowBeamColor", &[1.0, 1.0, 1.0, 0.0]);
        set_prop(&mut plain, "Base_Roughness", &[0.5]);
        let mut done = plain.clone();
        set_slot(&mut done, "FunctionMask1", "mask.texture");
        set_slot(&mut done, "Base_EmissiveMap", "a.texture");
        set_prop(&mut done, "LowBeamColor", &[1.0, 0.7, 0.4, 0.0]);
        // only an unused texture differs: the plain builds are the same
        assert_eq!(restyle(&done, &plain, &plain).encode(), done.encode());
        let mut skin = plain.clone();
        set_slot(&mut skin, "Base_BaseColorMap", "b.texture");
        set_prop(&mut skin, "Base_Roughness", &[0.2]);
        set_prop(&mut skin, "LowBeamColor", &[0.5, 0.5, 0.5, 0.0]);
        let r = restyle(&done, &plain, &skin);
        assert_eq!(get_slot(&r, "Base_BaseColorMap").as_deref(), Some("b.texture"));
        assert_eq!(get_slot(&r, "Base_EmissiveMap").as_deref(), Some("b.texture"));
        assert_eq!(get_slot(&r, "FunctionMask1").as_deref(), Some("mask.texture"));
        assert_eq!(get_prop(&r, "Base_Roughness", 1).unwrap(), vec![0.2]);
        assert_eq!(get_prop(&r, "LowBeamColor", 4).unwrap()[1], 0.7);
    }

    #[test]
    fn finish_from_skin_names() {
        assert_eq!(finish_from_name("06_ice_silver_metallic"), Some((Finish::Metallic, true)));
        assert_eq!(finish_from_name("Sepang_Blue_Matte"), Some((Finish::Matte, false)));
        assert_eq!(finish_from_name("bmw_frozen_grey"), Some((Finish::Matte, true)));
        assert_eq!(finish_from_name("00_pearl_white_met"), Some((Finish::Pearl, true)));
        assert_eq!(finish_from_name("chrome_wrap"), Some((Finish::Chrome, true)));
        assert_eq!(finish_from_name("00_brilliant_red_t"), None);
        assert_eq!(finish_from_name("grigio adamas matt"), Some((Finish::Matte, false)));
        assert_eq!(finish_from_name("12_matthias_racing"), None);
    }

    /// ks_audi_r8_plus (CSP's shipped config): a metallic for every skin,
    /// then metallic for ?metallic? / ?pearl?, matte for ?matte?, solid for
    /// four named skins and a chameleon for 10_sepang_blue_pearl (the later
    /// section wins).
    #[test]
    fn csp_templates_per_skin_r8() {
        let Some((d, _)) = decide("ks_audi_r8_plus", Some("EXT_Car_Paint")) else {
            assert!(fleet().is_none());
            return;
        };
        let of = |s: &str| d.iter().find(|x| x.0 == s).map(|x| (x.1.finish, x.1.from)).unwrap();
        assert_eq!(of("00_brilliant_red_t"), (Finish::Solid, "csp"));
        assert_eq!(of("Ibis_White"), (Finish::Solid, "csp"));
        assert_eq!(of("01_sepang_blue_matte_t"), (Finish::Matte, "csp"));
        assert_eq!(of("Sepang_Blue_Matte"), (Finish::Matte, "csp"));
        assert_eq!(of("10_sepang_blue_pearl"), (Finish::Pearl, "csp"));
        assert_eq!(of("03_daytona_gray_pearl"), (Finish::Metallic, "csp"));
        assert_eq!(of("04_estoril_blue_crystal"), (Finish::Metallic, "csp"));
    }

    /// aw_nissan_silvia_specr_sp_alt: no car-level paint templates; each
    /// skin's own ext_config.ini picks ext_carpaint.
    #[test]
    fn csp_skin_configs_silvia() {
        let Some((d, _)) = decide("aw_nissan_silvia_specr_sp_alt", Some("ext_carpaint")) else {
            assert!(fleet().is_none());
            return;
        };
        for (s, x) in &d {
            let skin_cfg = fleet().unwrap().join("aw_nissan_silvia_specr_sp_alt").join("skins").join(s).join("ext_config.ini").is_file();
            assert_eq!(x.from == "csp", skin_cfg, "{s}: {x:?}");
        }
        let of = |s: &str| d.iter().find(|x| x.0 == s).map(|x| x.1.finish).unwrap();
        assert_eq!(of("03_Sparkling_Silver_Metallic"), Finish::Pearl);
    }

    /// Every fleet car: where each livery's finish comes from, and how it
    /// changes against the name-only rule (`ACECONV_FINISH_SURVEY=1`).
    #[test]
    fn fleet_survey() {
        if std::env::var_os("ACECONV_FINISH_SURVEY").is_none() {
            return;
        }
        let Some(dir) = fleet() else { return };
        let only = std::env::var("ACECONV_FINISH_SURVEY").unwrap_or_default();
        let mut cars: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|c| only == "1" || only.split(',').any(|o| o == c)).collect();
        cars.sort();
        let mut from: std::collections::BTreeMap<(&str, &str), usize> = Default::default();
        let mut changed: std::collections::BTreeMap<(&str, &str), usize> = Default::default();
        let mut cars_csp = 0;
        for c in &cars {
            let Some((d, _)) = decide(c, None) else { continue };
            if d.iter().any(|x| x.1.from == "csp") {
                cars_csp += 1;
            }
            for (s, x) in &d {
                *from.entry((x.from, x.finish.as_str())).or_default() += 1;
                let disp = list(&Car::open(&dir.join(c)).unwrap()).into_iter().find(|k| &k.folder == s).map(|k| k.display).unwrap_or_default();
                let old = if is_metallic(s) || is_metallic(&disp) { "metallic" } else { "solid" };
                if old != x.finish.as_str() {
                    *changed.entry((old, x.finish.as_str())).or_default() += 1;
                    if x.from == "ac1" || only != "1" {
                        println!("{} {c} {s} {old} -> {}", x.from, x.finish.as_str());
                    }
                }
            }
        }
        println!("cars with a csp finish: {cars_csp}");
        println!("from: {from:?}");
        println!("changed vs name-only: {changed:?}");
    }
}
