//! Optional upscale of low-resolution colour maps (ACECONV_UPSCALE), so a
//! converted AC1 car's surfaces come closer to the texel density of the
//! stock cars beside it. Off by default.
//!
//! What was measured (`texdensity`, texels of the colour map per metre of
//! surface, area weighted; 196 AC1 cars - every second one of a 399-car
//! library - as the converter sizes their maps, against the 77 stock cars;
//! medians, AC1 p25 in brackets):
//!
//! | role | AC1 | stock |
//! |---|---|---|
//! | livery / paint | 426 (333) | 359; race liveries with a 4096 colour map 536..639 |
//! | interior | 971 (620) | 681 |
//! | rims | 632 (449) | 687 |
//! | lights | 905 (524) | 1494 |
//! | decals / logos | 2059 (871) | 4287 |
//! | exterior other | 707 (359) | 315 |
//! | glass | 512 (158) | 653 |
//! | tyres | 1644 (1085) | 286 (the shared stock tyre meshes) |
//!
//! So the typical AC1 car is not short of texels; its low quarter is (512
//! cockpit atlases, 1024 liveries, 256 lamp maps), and decals and lamps
//! are short across the board. Each colour map is therefore judged on its
//! own density against its role's target (`target`): x2 from 1.5x below,
//! x4 from 3x below, never past the converter's caps (`Tex::cap`), never a
//! swatch (< 64 px) or a flat map, and the most-needed first while the car
//! stays under 480 MB of mips (`BUDGET`). Tyres, glass, discs and rim blur
//! stay as they are (at or over stock, or not colour detail). The normal
//! map (txNormal) and the multimap (txMaps, the roughness source: its R
//! specular and G gloss channels) of the same materials follow the same
//! rule on their own size (their texels sit on the same UVs; capped at the
//! 2048 of non-colour maps), after every colour map in the budget.
//!
//! The upscaler is the converter's own (`car::sr`): small networks trained
//! on AC1 car maps, one per kind - graphic (liveries, decals, logos),
//! photographic (AO-baked cabins, leather, rims, lamps), normal maps
//! (renormalised) and masks (each channel on its own) - run in-process in
//! integer arithmetic on the GPU or the CPU (ACECONV_SR_DEVICE), the same
//! bytes on either, on any machine and thread count. RGB
//! goes through the network, the alpha through Lanczos. The results are
//! cached by content (SHA-256 of the pixels, the network's weights, kind
//! and scale) under ACECONV_TEXCACHE\upscale, else beside the generated
//! donor. ACECONV_UPSCALE=lanczos: colour maps only, Lanczos plus a mild
//! sharpen.

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::car::materials::{colour_var, is_flat_normal, kind_of, Hints, Kind, Tex};
use crate::car::sr;
use crate::det::{HashMap, HashSet};
use crate::io::texture::Image;

/// The env switch: unset / 0 / off = no upscale; `lanczos` = Lanczos and a
/// mild sharpen (colour maps only); anything else = the upscaler (`car::sr`).
pub const ENV: &str = "ACECONV_UPSCALE";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    /// the converter's own upscaler (`car::sr`)
    Model,
    Lanczos,
}

pub fn mode() -> Mode {
    parse_mode(std::env::var(ENV).ok().as_deref())
}

fn parse_mode(v: Option<&str>) -> Mode {
    match v.map(|v| v.trim().to_ascii_lowercase()) {
        None => Mode::Off,
        Some(v) if v.is_empty() || ["0", "off", "no", "false"].contains(&v.as_str()) => Mode::Off,
        Some(v) if v == "lanczos" => Mode::Lanczos,
        Some(_) => Mode::Model,
    }
}

/// What a map shows: drawn graphics (hard edges, flat colour) or
/// photographic / baked shading.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Look {
    Graphic,
    Photo,
}

/// Which of a material's maps: the colour map, the normal map or the
/// multimap (a mask: specular / gloss / reflection channels).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Slot {
    Color,
    Normal,
    Mask,
}

/// The upscaler's network kind for a map.
pub fn sr_kind(slot: Slot, look: Look) -> sr::Kind {
    match (slot, look) {
        (Slot::Color, Look::Graphic) => sr::Kind::Graphic,
        (Slot::Color, Look::Photo) => sr::Kind::Photo,
        (Slot::Normal, _) => sr::Kind::Normal,
        (Slot::Mask, _) => sr::Kind::Mask,
    }
}

/// Texels per metre a role aims for (the stock medians above; liveries:
/// the stock race liveries that carry their own colour map), its look and
/// its name. None: the role is left as it is.
pub fn target(kind: Kind, interior: bool, mat: &str, tex: &str) -> Option<(f64, Look, &'static str)> {
    let n = format!("{} {}", mat.to_lowercase(), tex.to_lowercase());
    let decal = regex::Regex::new(r"(decal|logo|badge|number|sticker|sponsor|lettering|emblem|livery)").unwrap();
    match kind {
        Kind::Paint => Some((512.0, Look::Graphic, "livery")),
        Kind::Rim => Some((690.0, Look::Photo, "rims")),
        Kind::Lamp => Some((1500.0, Look::Photo, "lights")),
        Kind::Generic if decal.is_match(&n) => Some((4300.0, Look::Graphic, "decals")),
        Kind::Generic if interior => Some((680.0, Look::Photo, "interior")),
        Kind::Generic => Some((315.0, Look::Photo, "exterior")),
        _ => None,
    }
}

/// The scale (1, 2 or 4) for a map at `density` against `target`, and no
/// side past `cap`.
pub fn factor(density: f64, target: f64, side: u32, cap: u32) -> u32 {
    if !(density > 0.0) {
        return 1;
    }
    let want = target / density;
    let mut f = if want >= 3.0 { 4 } else if want >= 1.5 { 2 } else { 1 };
    while f > 1 && side * f > cap {
        f /= 2;
    }
    f
}

/// The upscaled maps of one car, by the source's hash (`materials::h64` of
/// its file bytes, as `Tex::image` reports it) and the slot it was made
/// for.
#[derive(Default)]
pub struct Upscaled {
    by_src: HashMap<(u64, Slot), PathBuf>,
}

impl Upscaled {
    /// The upscaled colour map of source `h`, if the pass made one.
    pub fn get(&self, h: u64) -> Option<Image> {
        self.get_as(h, Slot::Color)
    }

    /// The upscaled map of source `h` for `slot`, if the pass made one.
    pub fn get_as(&self, h: u64, slot: Slot) -> Option<Image> {
        let p = self.by_src.get(&(h, slot))?;
        let img = image::open(p).ok()?.to_rgba8();
        Some(Image { w: img.width(), h: img.height(), px: img.into_raw() })
    }

    pub fn len(&self) -> usize {
        self.by_src.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_src.is_empty()
    }
}

/// Where one colour map is drawn: its role and its surface.
#[derive(Clone, Debug)]
pub struct Use {
    pub tex: String,
    pub target: f64,
    pub look: Look,
    pub slot: Slot,
    /// the role's name (`target`); "livery" may reach the colour cap
    pub role: &'static str,
    /// world area (m2) and UV area (unit squares) of its triangles
    pub area: f64,
    pub uv: f64,
}

fn tri_areas(p: [[f64; 3]; 3], uv: [[f32; 2]; 3]) -> (f64, f64) {
    let (a, b) = ([p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]], [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]]);
    let c = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let wa = 0.5 * (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
    let ua = 0.5 * (((uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1]) - (uv[2][0] - uv[0][0]) * (uv[1][1] - uv[0][1])) as f64).abs();
    (wa, ua)
}

/// Every diffuse the car's sections and wheel parts draw, with the role that
/// covers most of its surface; `all`: also their normal maps and multimaps
/// (the ones the material stage reads: no damage shader's dent map, no
/// object-space normal map, no multimap on paint or matte parts).
pub fn uses(k: &crate::ac1::kn5::Kn5, insts: &[crate::car::geometry::Inst], plan: &crate::car::body::Plan, hints: &Hints, all: bool) -> Vec<Use> {
    let mut placed: Vec<(usize, Kind, bool)> = Vec::new();
    for s in &plan.sections {
        for (i, _) in &s.parts {
            placed.push((*i, s.kind, s.interior));
        }
    }
    for &i in &plan.wheel_parts {
        let Some(inst) = insts.get(i) else { continue };
        let Some(m) = k.materials.get(inst.material) else { continue };
        placed.push((i, kind_of(m, &inst.node, true, inst.blur, inst.cockpit, hints), false));
    }
    // per map and slot: (target, look, role) -> (area, uv)
    type Roles = std::collections::BTreeMap<(u64, Look, &'static str), (f64, f64)>;
    let mut acc: std::collections::BTreeMap<(Slot, String), Roles> = Default::default();
    let mut names: HashMap<String, String> = HashMap::default();
    let named = |t: &str| !t.is_empty() && !t.eq_ignore_ascii_case("null.dds");
    for (i, kind, interior) in placed {
        let Some(inst) = insts.get(i) else { continue };
        let Some(m) = k.materials.get(inst.material) else { continue };
        let Some(t) = m.texture("txDiffuse").filter(|t| named(t)) else { continue };
        let Some((tg, look, role)) = target(kind, interior, &m.name, t) else { continue };
        let mut maps: Vec<(Slot, &str)> = vec![(Slot::Color, t)];
        if all {
            let val = |n: &str| m.prop(n).map(|p| p.value);
            let damage = m.shader.to_lowercase().contains("damage");
            let object_space = val("nmObjectSpace").is_some_and(|v| v > 0.5);
            let matte = kind == Kind::Generic && val("ksSpecular").is_some_and(|v| v <= 0.0) && val("fresnelMaxLevel").map_or(true, |l| l <= 0.0);
            if let Some(n) = m.texture("txNormal").filter(|n| named(n) && !damage && !object_space) {
                maps.push((Slot::Normal, n));
            }
            if let Some(n) = m.texture("txMaps").filter(|n| named(n) && kind != Kind::Paint && !matte) {
                maps.push((Slot::Mask, n));
            }
        }
        let me = inst.mesh;
        let (mut area, mut uv) = (0f64, 0f64);
        for tr in 0..me.index_count() / 3 {
            let ix = [0, 1, 2].map(|j| me.index(tr * 3 + j) as usize);
            let p = ix.map(|v| {
                let q = me.position(v);
                crate::car::frame::xform(&inst.world, [q[0] as f64, q[1] as f64, q[2] as f64])
            });
            let (wa, ua) = tri_areas(p, ix.map(|v| me.uv(v)));
            if wa.is_finite() && ua.is_finite() {
                area += wa;
                uv += ua;
            }
        }
        for (slot, t) in maps {
            let key = t.to_lowercase();
            names.entry(key.clone()).or_insert_with(|| t.to_string());
            let e = acc.entry((slot, key)).or_default().entry((tg.to_bits(), look, role)).or_default();
            e.0 += area;
            e.1 += uv;
        }
    }
    let mut out = Vec::new();
    for ((slot, key), roles) in acc {
        let (area, uv): (f64, f64) = roles.values().fold((0.0, 0.0), |a, v| (a.0 + v.0, a.1 + v.1));
        // the role with the most surface decides the target and the look
        let Some(((tg, look, role), _)) = roles.iter().max_by(|a, b| a.1 .0.total_cmp(&b.1 .0)) else { continue };
        if area > 1e-6 && uv > 1e-9 {
            out.push(Use { tex: names[&key].clone(), target: f64::from_bits(*tg), look: *look, slot, role, area, uv });
        }
    }
    out
}

/// One map to upscale.
#[derive(Clone, Debug)]
pub struct Job {
    pub h: u64,
    pub name: String,
    pub look: Look,
    pub slot: Slot,
    pub role: &'static str,
    pub factor: u32,
    /// the source's size
    pub w: u32,
    pub hgt: u32,
    /// target / density: the shortfall (the budget goes to the largest)
    pub ratio: f64,
}

fn dds_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() > 20 && &b[..4] == b"DDS " {
        let u = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        return Some((u(16), u(12)));
    }
    let r = image::ImageReader::new(std::io::Cursor::new(b)).with_guessed_format().ok()?;
    r.into_dimensions().ok()
}

/// The mips budget (bytes) the upscaled maps may grow a car to: under
/// `Tex::cap`'s 560 MB step, so no later map is cut for them.
const BUDGET: f64 = 480.0 * 1048576.0;

/// The jobs for a car: each source variant (the kn5's map, each skin's
/// replacement) of each used map, at the factor its density asks for,
/// colour maps first, each slot most-needed first while the car stays under
/// `BUDGET`.
pub fn plan(tex: &Tex, k: &crate::ac1::kn5::Kn5, uses: &[Use], skins: &[(String, PathBuf)]) -> (Vec<Job>, Vec<String>) {
    let mut notes = Vec::new();
    let mut seen: HashSet<(u64, Slot)> = HashSet::default();
    let mut cands: Vec<Job> = Vec::new();
    // the car's mips before the pass, roughly: every map at its cap, a byte
    // per texel with its mips (BC7; BC1 maps take half)
    let capped = |w: u32, h: u32, cap: u32| {
        let s = (w.max(h) as f64 / cap as f64).max(1.0);
        ((w as f64 / s) as u32, (h as f64 / s) as u32)
    };
    let bytes = |(w, h): (u32, u32)| w as f64 * h as f64 * 4.0 / 3.0;
    let mut base = 0f64;
    let mut counted: HashSet<u64> = HashSet::default();
    for t in k.textures.iter().filter(|t| t.active) {
        if counted.insert(crate::car::materials::h64(&t.data)) {
            if let Some((w, h)) = dds_size(&t.data) {
                base += bytes(capped(w, h, tex.max_color));
            }
        }
    }
    let default = skins.first().map(|s| s.0.clone());
    let variants: Vec<Option<&(String, PathBuf)>> = if skins.is_empty() { vec![None] } else { skins.iter().map(Some).collect() };
    for u in uses {
        for sk in &variants {
            let Some((b, from_skin)) = tex.source(&u.tex, sk.map(|s| s.1.as_path())) else { continue };
            let h = crate::car::materials::h64(&b);
            if !seen.insert((h, u.slot)) {
                continue;
            }
            let Some((w, hh)) = dds_size(&b) else { continue };
            if from_skin && counted.insert(h) {
                base += bytes(capped(w, hh, 2048));
            }
            if w.max(hh) < 64 {
                continue;
            }
            // a livery on the default skin (or the kn5's own) may reach the
            // colour cap; skin variants and everything else stop at 2048
            let default_variant = !from_skin || sk.map(|s| Some(&s.0) == default.as_ref()).unwrap_or(true);
            let cap = match u.slot {
                Slot::Color if u.role == "livery" && default_variant => tex.max_color,
                Slot::Color => tex.max_color.min(2048),
                _ => tex.max_other,
            };
            // the density as the converter would write the map
            let (cw, ch) = capped(w, hh, if u.slot == Slot::Color { tex.max_color } else { tex.max_other });
            let density = (u.uv * cw as f64 * ch as f64 / u.area).sqrt();
            let f = factor(density, u.target, cw.max(ch), cap);
            if f > 1 {
                cands.push(Job { h, name: u.tex.clone(), look: u.look, slot: u.slot, role: u.role, factor: f, w, hgt: hh, ratio: u.target / density });
            }
        }
    }
    cands.sort_by(|a, b| a.slot.cmp(&b.slot).then(b.ratio.total_cmp(&a.ratio)).then(a.name.cmp(&b.name)).then(a.h.cmp(&b.h)));
    let mut jobs = Vec::new();
    let mut total = base;
    let mut over = 0;
    for j in cands {
        let extra = j.w as f64 * j.hgt as f64 * ((j.factor * j.factor) as f64 - 1.0) * 4.0 / 3.0;
        if total + extra > BUDGET {
            over += 1;
            continue;
        }
        total += extra;
        jobs.push(j);
    }
    if over > 0 {
        notes.push(format!("upscale: {over} map(s) left at their size (the car's texture budget, {:.0} MB)", BUDGET / 1048576.0));
    }
    (jobs, notes)
}

// ---------------------------------------------------------------- running --

/// The cache folder: ACECONV_TEXCACHE\upscale, else beside the generated
/// donor (ACECONV_DONOR_DIR's parent, %LOCALAPPDATA%\aceconv).
pub fn cache_dir() -> Option<PathBuf> {
    match std::env::var("ACECONV_TEXCACHE") {
        Ok(v) if !v.is_empty() && v != "0" => return Some(PathBuf::from(v).join("upscale")),
        _ => {}
    }
    crate::donor::cache_dir().ok().and_then(|d| d.parent().map(|p| p.join("upscale")))
}

/// bump when the output for the same input changes (the network's weights
/// are part of the key on their own)
const CACHE_VERSION: u32 = 1;
const CACHE_CAP: u64 = 8 << 30;

fn cache_key(img: &Image, how: &str, factor: u32) -> String {
    use sha2::Digest;
    let mut s = sha2::Sha256::new();
    s.update(format!("v{CACHE_VERSION} {how} x{factor} {}x{}", img.w, img.h).as_bytes());
    s.update(&img.px);
    s.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// What the cache key names for a job's engine: the network (kind and a
/// hash of the embedded weights) or Lanczos.
fn engine(kind: Option<sr::Kind>) -> String {
    match kind {
        Some(k) => format!("sr-{}-{:016x}", k.name(), sr::weights_hash()),
        None => "lanczos".into(),
    }
}

/// oldest first past CACHE_CAP
fn prune(d: &Path) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    let mut v: Vec<(std::time::SystemTime, u64, PathBuf)> = rd.flatten().filter_map(|e| {
        let m = e.metadata().ok()?;
        (m.is_file() && e.path().extension().is_some_and(|x| x == "png")).then_some(())?;
        Some((m.modified().ok()?, m.len(), e.path()))
    }).collect();
    let mut total: u64 = v.iter().map(|x| x.1).sum();
    if total <= CACHE_CAP {
        return;
    }
    v.sort();
    for (_, n, p) in v {
        if total <= CACHE_CAP * 3 / 4 {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total -= n;
        }
    }
}

fn rgba(img: &Image) -> image::RgbaImage {
    image::RgbaImage::from_raw(img.w, img.h, img.px.clone()).expect("image size")
}

fn opaque(img: &Image) -> bool {
    img.px.chunks_exact(4).all(|c| c[3] == 255)
}

/// RGB from `rgb` (any size, resized to w x h with Lanczos when it is not
/// that), alpha from `src` by Lanczos (255 when the source is opaque).
pub fn merge_alpha(rgb: &image::RgbImage, src: &Image, w: u32, h: u32) -> Image {
    use image::imageops::{resize, FilterType};
    let rgb = if rgb.dimensions() == (w, h) { rgb.clone() } else { resize(rgb, w, h, FilterType::Lanczos3) };
    let alpha = (!opaque(src)).then(|| {
        let a = image::GrayImage::from_raw(src.w, src.h, src.px.chunks_exact(4).map(|c| c[3]).collect()).expect("alpha size");
        resize(&a, w, h, FilterType::Lanczos3)
    });
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for (i, p) in rgb.pixels().enumerate() {
        px.extend_from_slice(&[p[0], p[1], p[2], alpha.as_ref().map_or(255, |a| a.as_raw()[i])]);
    }
    Image { w, h, px }
}

/// The fallback: Lanczos to `factor` x, then a mild unsharp mask (0.4 of
/// the detail under a blur of half the scale), alpha by Lanczos.
pub fn lanczos(src: &Image, factor: u32) -> Image {
    use image::imageops::{blur, resize, FilterType};
    let (w, h) = (src.w * factor, src.h * factor);
    let rgb = image::RgbImage::from_raw(src.w, src.h, src.px.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect()).expect("rgb size");
    let up = resize(&rgb, w, h, FilterType::Lanczos3);
    let soft = blur(&up, 0.5 * factor as f32);
    let mut sharp = up.clone();
    for (o, (a, b)) in sharp.iter_mut().zip(up.iter().zip(soft.iter())) {
        *o = (*a as f32 + 0.4 * (*a as f32 - *b as f32)).round().clamp(0.0, 255.0) as u8;
    }
    merge_alpha(&sharp, src, w, h)
}

fn save_png(p: &Path, img: &image::DynamicImage) -> bool {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    let ok = std::fs::File::create(&tmp).ok().and_then(|f| {
        let enc = PngEncoder::new_with_quality(std::io::BufWriter::new(f), CompressionType::Fast, FilterType::Adaptive);
        img.write_with_encoder(enc).ok()
    }).is_some();
    if ok && std::fs::rename(&tmp, p).is_ok() {
        return true;
    }
    let _ = std::fs::remove_file(&tmp);
    false
}

/// Upscale the planned maps (cache first), filling `tex.upscaled`. Returns
/// the notes.
pub fn run(tex: &mut Tex, jobs: &[Job], skins: &[(String, PathBuf)], m: Mode) -> Vec<String> {
    let mut notes = Vec::new();
    if jobs.is_empty() {
        notes.push("upscale: no map below its role's target density".into());
        return notes;
    }
    let t0 = Instant::now();
    let Some(cache) = cache_dir() else {
        notes.push("upscale: no cache folder (set ACECONV_TEXCACHE) - skipped".into());
        return notes;
    };
    if std::fs::create_dir_all(&cache).is_err() {
        notes.push(format!("upscale: cannot write {} - skipped", cache.display()));
        return notes;
    }
    prune(&cache);
    if m == Mode::Model {
        sr::warm_up();
    }
    // the sources: decoded once each (find a skin that resolves to it)
    let source = |j: &Job| -> Option<Image> {
        let mut dirs: Vec<Option<&Path>> = vec![None];
        dirs.extend(skins.iter().map(|s| Some(s.1.as_path())));
        dirs.into_iter().find_map(|d| tex.image(&j.name, d).filter(|x| x.2 == j.h).map(|x| x.0))
    };
    let (mut cached, mut by_net, mut by_lanczos, mut flat) = (0, 0, 0, 0);
    let mut done: Vec<Option<PathBuf>> = vec![None; jobs.len()];
    for (i, j) in jobs.iter().enumerate() {
        let Some(img) = source(j) else { continue };
        let is_flat = match j.slot {
            Slot::Normal => is_flat_normal(&img),
            _ => colour_var(&img) < 0.0002,
        };
        if is_flat {
            flat += 1;
            continue;
        }
        // the network for the map's kind and scale; Lanczos only for colour
        let kind = (m == Mode::Model).then(|| sr_kind(j.slot, j.look)).filter(|k| sr::net(*k, j.factor).is_some());
        if kind.is_none() && j.slot != Slot::Color {
            continue;
        }
        let key = cache_key(&img, &engine(kind), j.factor);
        let p = cache.join(format!("{key}.png"));
        if p.is_file() {
            // a hit is recent use: keep it past the next prune
            let _ = std::fs::File::options().write(true).open(&p).and_then(|f| f.set_modified(std::time::SystemTime::now()));
            done[i] = Some(p);
            cached += 1;
            continue;
        }
        // a multimap feeds only the roughness map (R specular, G gloss)
        let chans = if j.slot == Slot::Mask { [true, true, false] } else { [true; 3] };
        let out = match kind.and_then(|k| sr::upscale_channels(&img, k, j.factor, chans)) {
            Some(rgb) => {
                by_net += 1;
                merge_alpha(&rgb, &img, img.w * j.factor, img.h * j.factor)
            }
            None => {
                by_lanczos += 1;
                lanczos(&img, j.factor)
            }
        };
        if save_png(&p, &image::DynamicImage::ImageRgba8(rgba(&out))) {
            done[i] = Some(p);
        }
    }
    // dev: side-by-side crops of each map (ACECONV_UPSCALE_SAMPLES=<dir>)
    if let Some(d) = std::env::var_os("ACECONV_UPSCALE_SAMPLES").map(PathBuf::from) {
        let _ = std::fs::create_dir_all(&d);
        for (i, p) in done.iter().enumerate() {
            let (Some(p), Some(src)) = (p, source(&jobs[i])) else { continue };
            let Ok(up) = image::open(p) else { continue };
            let j = &jobs[i];
            let name = format!("{}_{}_x{}_{}_{:06x}.png", j.role, sr_kind(j.slot, j.look).name(), j.factor, crate::car::materials::slug(&j.name), j.h & 0xff_ffff);
            save_png(&d.join(name), &image::DynamicImage::ImageRgb8(side_by_side(&src, &up.to_rgb8(), j.factor)));
        }
    }
    let mut by: std::collections::BTreeMap<String, usize> = Default::default();
    for (i, p) in done.iter().enumerate() {
        if let Some(p) = p {
            tex.upscaled.by_src.insert((jobs[i].h, jobs[i].slot), p.clone());
            *by.entry(format!("x{} {}", jobs[i].factor, sr_kind(jobs[i].slot, jobs[i].look).name())).or_default() += 1;
        }
    }
    let mut how = Vec::new();
    if cached > 0 {
        how.push(format!("{cached} from the cache"));
    }
    if by_net > 0 {
        how.push(format!("{by_net} by the converter's upscaler"));
    }
    if by_lanczos > 0 {
        how.push(format!("{by_lanczos} by Lanczos"));
    }
    if flat > 0 {
        how.push(format!("{flat} flat map(s) left"));
    }
    notes.push(format!("upscale: {} map(s) ({}) in {:.1} s: {}", tex.upscaled.len(),
        by.iter().map(|(k, v)| format!("{v} {k}")).collect::<Vec<_>>().join(", "), t0.elapsed().as_secs_f64(), how.join(", ")));
    // which device ran the networks (ACECONV_SR_DEVICE; the GPU falls back
    // to the CPU when it cannot)
    notes.extend(sr::take_note());
    notes
}

/// A before / after crop: the busiest `CROP` square of the result beside
/// the source over the same texels brought to that size by Lanczos (what
/// the map shows without the pass), each doubled (nearest) for viewing.
fn side_by_side(src: &Image, up: &image::RgbImage, factor: u32) -> image::RgbImage {
    use image::imageops::{crop_imm, resize, FilterType};
    const CROP: u32 = 256;
    let c = CROP.min(up.width()).min(up.height());
    // the busiest cell: largest summed gradient on a coarse grid of the source
    let (sw, sh) = (src.w, src.h);
    let cs = (c / factor).max(1);
    let lum = |x: u32, y: u32| { let i = ((y * sw + x) * 4) as usize; src.px[i] as i32 + 2 * src.px[i + 1] as i32 + src.px[i + 2] as i32 };
    let mut best = (0i64, 0u32, 0u32);
    let step = (cs / 2).max(1);
    let mut y = 0;
    while y + cs <= sh {
        let mut x = 0;
        while x + cs <= sw {
            let mut g = 0i64;
            for yy in (y..y + cs - 1).step_by(2) {
                for xx in (x..x + cs - 1).step_by(2) {
                    g += ((lum(xx + 1, yy) - lum(xx, yy)).abs() + (lum(xx, yy + 1) - lum(xx, yy)).abs()) as i64;
                }
            }
            if g > best.0 {
                best = (g, x, y);
            }
            x += step;
        }
        y += step;
    }
    let (x0, y0) = (best.1, best.2);
    let rgb = image::RgbImage::from_raw(sw, sh, src.px.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect()).expect("rgb size");
    let before = resize(&crop_imm(&rgb, x0, y0, cs, cs).to_image(), c, c, FilterType::Lanczos3);
    let after = crop_imm(up, x0 * factor, y0 * factor, c, c).to_image();
    let mut out = image::RgbImage::from_pixel(4 * c + 8, 2 * c, image::Rgb([255, 255, 255]));
    image::imageops::overlay(&mut out, &resize(&before, 2 * c, 2 * c, FilterType::Nearest), 0, 0);
    image::imageops::overlay(&mut out, &resize(&after, 2 * c, 2 * c, FilterType::Nearest), (2 * c + 8) as i64, 0);
    out
}

/// The whole pass for one car (`car::convert`, before the body stage).
pub fn car(tex: &mut Tex, car: &crate::ac1::car::Car, k: &crate::ac1::kn5::Kn5, insts: &[crate::car::geometry::Inst], body: &crate::car::body::Plan, hints: &Hints) -> Vec<String> {
    let m = mode();
    if m == Mode::Off {
        return Vec::new();
    }
    let skins: Vec<(String, PathBuf)> = crate::car::skins::list(car).into_iter().map(|s| (s.folder, s.dir)).collect();
    // Lanczos: colour maps only (a sharpened normal map or mask is not
    // detail); the networks: every slot
    let u = uses(k, insts, body, hints, m == Mode::Model);
    let (jobs, mut notes) = plan(tex, k, &u, &skins);
    notes.extend(run(tex, &jobs, &skins, m));
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_switch() {
        assert_eq!(parse_mode(None), Mode::Off);
        for v in ["", "0", "off", "OFF", "no", "false"] {
            assert_eq!(parse_mode(Some(v)), Mode::Off, "{v:?}");
        }
        assert_eq!(parse_mode(Some("lanczos")), Mode::Lanczos);
        assert_eq!(parse_mode(Some("1")), Mode::Model);
        assert_eq!(parse_mode(Some("on")), Mode::Model);
    }

    #[test]
    fn factor_steps_and_caps() {
        // at or near the target: nothing
        assert_eq!(factor(680.0, 680.0, 1024, 2048), 1);
        assert_eq!(factor(500.0, 680.0, 1024, 2048), 1);
        // 1.5x short: x2; 3x short: x4
        assert_eq!(factor(400.0, 680.0, 512, 2048), 2);
        assert_eq!(factor(200.0, 680.0, 512, 2048), 4);
        // never past the cap: x4 of 1024 is 4096 > 2048 -> x2
        assert_eq!(factor(100.0, 680.0, 1024, 2048), 2);
        assert_eq!(factor(100.0, 680.0, 2048, 2048), 1);
        assert_eq!(factor(0.0, 680.0, 512, 2048), 1);
    }

    #[test]
    fn roles_and_looks() {
        assert_eq!(target(Kind::Paint, false, "EXT_body", "skin_00.dds"), Some((512.0, Look::Graphic, "livery")));
        assert_eq!(target(Kind::Generic, true, "INT_decals", "int_decals.dds").map(|t| t.1), Some(Look::Graphic));
        assert_eq!(target(Kind::Generic, true, "INT_leather", "cockpit_occ.dds"), Some((680.0, Look::Photo, "interior")));
        // the AI model never sees these roles
        for k in [Kind::Glass, Kind::Tyre, Kind::Disc, Kind::RimBlur, Kind::Mirror, Kind::LampGlass, Kind::GaugeGlass] {
            assert_eq!(target(k, false, "x", "x.dds"), None, "{k:?}");
        }
    }

    fn img(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Image {
        let mut px = Vec::new();
        for y in 0..h {
            for x in 0..w {
                px.extend_from_slice(&f(x, y));
            }
        }
        Image { w, h, px }
    }

    #[test]
    fn lanczos_fallback_size_alpha_and_determinism() {
        let src = img(32, 16, |x, y| [(x * 8) as u8, (y * 16) as u8, 128, if x < 16 { 255 } else { 0 }]);
        let a = lanczos(&src, 2);
        let b = lanczos(&src, 2);
        assert_eq!((a.w, a.h), (64, 32));
        assert_eq!(a.px, b.px, "same input, same output");
        // alpha by Lanczos: opaque left, clear right, a ramp only at the edge
        assert_eq!(a.px[(10 * 64 + 4) * 4 + 3], 255);
        assert_eq!(a.px[(10 * 64 + 60) * 4 + 3], 0);
        // an opaque source stays opaque
        let o = lanczos(&img(8, 8, |x, _| [x as u8 * 30, 0, 0, 255]), 4);
        assert!(o.px.chunks_exact(4).all(|c| c[3] == 255));
        assert_eq!((o.w, o.h), (32, 32));
    }

    #[test]
    fn merge_alpha_resizes_rgb_to_the_exact_size() {
        // a model output at x4 brought down to the x2 asked for
        let src = img(10, 6, |_, _| [0, 0, 0, 128]);
        let rgb = image::RgbImage::from_pixel(40, 24, image::Rgb([200, 100, 50]));
        let m = merge_alpha(&rgb, &src, 20, 12);
        assert_eq!((m.w, m.h), (20, 12));
        assert!(m.px.chunks_exact(4).all(|c| c[0] == 200 && c[1] == 100 && c[2] == 50 && c[3] == 128));
    }

    #[test]
    fn cache_key_tells_inputs_apart() {
        let a = img(4, 4, |x, _| [x as u8, 0, 0, 255]);
        let b = img(4, 4, |x, _| [x as u8, 1, 0, 255]);
        assert_eq!(cache_key(&a, "m-x2", 2), cache_key(&a, "m-x2", 2));
        assert_ne!(cache_key(&a, "m-x2", 2), cache_key(&b, "m-x2", 2));
        assert_ne!(cache_key(&a, "m-x2", 2), cache_key(&a, "m-x4", 2));
        assert_ne!(cache_key(&a, "m-x4", 2), cache_key(&a, "m-x4", 4));
        assert_ne!(cache_key(&a, "lanczos", 2), cache_key(&a, "m-x2", 2));
    }

    #[test]
    fn every_slot_has_a_network() {
        for (slot, look) in [(Slot::Color, Look::Graphic), (Slot::Color, Look::Photo), (Slot::Normal, Look::Photo), (Slot::Mask, Look::Photo)] {
            for f in [2, 4] {
                assert!(sr::net(sr_kind(slot, look), f).is_some(), "{slot:?} {look:?} x{f}");
            }
        }
        // the engine names the weights: new weights, new cache entries
        assert!(engine(Some(sr::Kind::Graphic)).starts_with("sr-graphic-"));
        assert_ne!(engine(Some(sr::Kind::Graphic)), engine(Some(sr::Kind::Photo)));
        assert_eq!(engine(None), "lanczos");
    }
}
