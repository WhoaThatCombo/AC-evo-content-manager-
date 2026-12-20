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
//! stay as they are (at or over stock, or not colour detail). Normal maps
//! and masks keep their size: they are sampled on their own, and a
//! resampled normal map would add bytes, not detail.
//!
//! The upscaler is Real-ESRGAN (ncnn / Vulkan build,
//! `realesrgan-ncnn-vulkan.exe`; BSD-3-Clause, see CREDITS.md), run as a
//! child process: beside the converter in `realesrgan\`, or ACECONV_UPSCALER
//! (the exe or its folder). Flat graphics (liveries, decals, logos) and
//! photographic maps (AO-baked cabins, leather, rims, lamps) each have a
//! model (`MODELS`); RGB goes through the model, the alpha through Lanczos.
//! Normal maps and data masks never reach it: only the colour paths of
//! `Tex` (`albedo`, `get(Role::Color)`) read the result. The jobs are
//! batched per model and scale (one child process each, idle priority, one
//! at a time across converter processes) and cached by content (SHA-256 of
//! the pixels, model and scale) under ACECONV_TEXCACHE\upscale, else beside
//! the generated donor. No exe, no Vulkan GPU or ACECONV_UPSCALE=lanczos:
//! Lanczos plus a mild sharpen, with a note.

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::car::materials::{colour_var, kind_of, Hints, Kind, Tex};
use crate::det::{HashMap, HashSet};
use crate::io::texture::Image;

/// The env switch: unset / 0 / off = no upscale; `lanczos` = Lanczos and a
/// mild sharpen only; anything else = the AI model where it can run.
pub const ENV: &str = "ACECONV_UPSCALE";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    Ai,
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
        Some(_) => Mode::Ai,
    }
}

/// What a map shows: drawn graphics (hard edges, flat colour) or
/// photographic / baked shading.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Look {
    Graphic,
    Photo,
}

/// The model per look, best first (the first one installed is used).
/// realesr-animevideov3 (1.2 MB) holds hard edges without ringing and
/// cleans DXT blocks out of soft AO gradients (its x2 / x3 files are the
/// same network as the x4 with a resize after it, so the x4 alone does);
/// realesrgan-x4plus (32 MB, x4 only) draws crisper photographic detail
/// (rim spokes, grilles) and is used for those maps when it is installed.
pub const MODELS: [(Look, &[&str]); 2] = [
    (Look::Graphic, &["realesr-animevideov3"]),
    (Look::Photo, &["realesrgan-x4plus", "realesr-animevideov3"]),
];

/// The scales a model's files come in.
fn native_scales(model: &str) -> &'static [u32] {
    if model == "realesr-animevideov3" { &[2, 3, 4] } else { &[4] }
}

/// The model files for `model` at `scale` in `dir`.
fn model_files(dir: &Path, model: &str, scale: u32) -> [PathBuf; 2] {
    let stem = if native_scales(model).len() > 1 { format!("{model}-x{scale}") } else { model.to_string() };
    [dir.join(format!("{stem}.param")), dir.join(format!("{stem}.bin"))]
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
/// its file bytes, as `Tex::image` reports it).
#[derive(Default)]
pub struct Upscaled {
    by_src: HashMap<u64, PathBuf>,
}

impl Upscaled {
    /// The upscaled image of source `h`, if the pass made one.
    pub fn get(&self, h: u64) -> Option<Image> {
        let p = self.by_src.get(&h)?;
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
/// covers most of its surface.
pub fn uses(k: &crate::ac1::kn5::Kn5, insts: &[crate::car::geometry::Inst], plan: &crate::car::body::Plan, hints: &Hints) -> Vec<Use> {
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
    // per diffuse: (target, look, role) -> (area, uv)
    let mut acc: std::collections::BTreeMap<String, std::collections::BTreeMap<(u64, Look, &'static str), (f64, f64)>> = Default::default();
    let mut names: HashMap<String, String> = HashMap::default();
    for (i, kind, interior) in placed {
        let Some(inst) = insts.get(i) else { continue };
        let Some(m) = k.materials.get(inst.material) else { continue };
        let Some(t) = m.texture("txDiffuse").filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("null.dds")) else { continue };
        let Some((tg, look, role)) = target(kind, interior, &m.name, t) else { continue };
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
        let key = t.to_lowercase();
        names.entry(key.clone()).or_insert_with(|| t.to_string());
        let e = acc.entry(key).or_default().entry((tg.to_bits(), look, role)).or_default();
        e.0 += area;
        e.1 += uv;
    }
    let mut out = Vec::new();
    for (key, roles) in acc {
        let (area, uv): (f64, f64) = roles.values().fold((0.0, 0.0), |a, v| (a.0 + v.0, a.1 + v.1));
        // the role with the most surface decides the target and the look
        let Some(((tg, look, role), _)) = roles.iter().max_by(|a, b| a.1 .0.total_cmp(&b.1 .0)) else { continue };
        if area > 1e-6 && uv > 1e-9 {
            out.push(Use { tex: names[&key].clone(), target: f64::from_bits(*tg), look: *look, role, area, uv });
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
/// replacement) of each used diffuse, at the factor its density asks for,
/// most-needed first while the car stays under `BUDGET`.
pub fn plan(tex: &Tex, k: &crate::ac1::kn5::Kn5, uses: &[Use], skins: &[(String, PathBuf)]) -> (Vec<Job>, Vec<String>) {
    let mut notes = Vec::new();
    let mut seen: HashSet<u64> = HashSet::default();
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
            if !seen.insert(h) {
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
            let cap = if u.role == "livery" && default_variant { tex.max_color } else { tex.max_color.min(2048) };
            // the density as the converter would write the map
            let (cw, ch) = capped(w, hh, tex.max_color);
            let density = (u.uv * cw as f64 * ch as f64 / u.area).sqrt();
            let f = factor(density, u.target, cw.max(ch), cap);
            if f > 1 {
                cands.push(Job { h, name: u.tex.clone(), look: u.look, role: u.role, factor: f, w, hgt: hh, ratio: u.target / density });
            }
        }
    }
    cands.sort_by(|a, b| b.ratio.total_cmp(&a.ratio).then(a.name.cmp(&b.name)).then(a.h.cmp(&b.h)));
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

/// The upscaler exe: ACECONV_UPSCALER (the exe or its folder), else
/// `realesrgan\` beside this executable, else beside it directly.
pub fn find_exe() -> Option<PathBuf> {
    const EXE: &str = "realesrgan-ncnn-vulkan.exe";
    let mut c = Vec::new();
    if let Some(v) = std::env::var_os("ACECONV_UPSCALER").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(v);
        c.push(p.join(EXE));
        c.push(p);
    }
    if let Some(d) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        c.push(d.join("realesrgan").join(EXE));
        c.push(d.join(EXE));
    }
    c.into_iter().find(|p| p.is_file())
}

/// The cache folder: ACECONV_TEXCACHE\upscale, else beside the generated
/// donor (ACECONV_DONOR_DIR's parent, %LOCALAPPDATA%\aceconv).
pub fn cache_dir() -> Option<PathBuf> {
    match std::env::var("ACECONV_TEXCACHE") {
        Ok(v) if !v.is_empty() && v != "0" => return Some(PathBuf::from(v).join("upscale")),
        _ => {}
    }
    crate::donor::cache_dir().ok().and_then(|d| d.parent().map(|p| p.join("upscale")))
}

/// bump when the output for the same input changes
const CACHE_VERSION: u32 = 1;
const CACHE_CAP: u64 = 8 << 30;

fn cache_key(img: &Image, how: &str, factor: u32) -> String {
    use sha2::Digest;
    let mut s = sha2::Sha256::new();
    s.update(format!("v{CACHE_VERSION} {how} x{factor} {}x{}", img.w, img.h).as_bytes());
    s.update(&img.px);
    s.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect()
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

/// One upscaler run at a time on this PC: a lock file beside the cache
/// (taken over when older than an hour: a crashed run).
struct GpuLock(PathBuf);

impl GpuLock {
    fn take(dir: &Path) -> GpuLock {
        let p = dir.join("gpu.lock");
        let t0 = Instant::now();
        loop {
            if std::fs::OpenOptions::new().write(true).create_new(true).open(&p).is_ok() {
                return GpuLock(p);
            }
            let stale = std::fs::metadata(&p).and_then(|m| m.modified()).ok()
                .and_then(|m| m.elapsed().ok()).is_some_and(|e| e.as_secs() > 3600);
            if stale || t0.elapsed().as_secs() > 3600 {
                let _ = std::fs::remove_file(&p);
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
}

impl Drop for GpuLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Run the model over every PNG in `inp` into `out` (one child process,
/// idle priority, no window). Err: why it failed.
fn run_model(exe: &Path, model: &str, scale: u32, inp: &Path, out: &Path) -> Result<(), String> {
    let models = exe.parent().unwrap_or(Path::new(".")).join("models");
    let mut cmd = std::process::Command::new(exe);
    // a fixed tile size (auto picks one from the free video memory, and
    // the tile seams would then differ from run to run) and one thread per
    // stage: the PC stays usable
    cmd.arg("-i").arg(inp).arg("-o").arg(out).arg("-n").arg(model).arg("-s").arg(scale.to_string())
        .arg("-f").arg("png").arg("-t").arg("256").arg("-j").arg("1:1:1").arg("-m").arg(&models)
        .current_dir(exe.parent().unwrap_or(Path::new(".")))
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW | IDLE_PRIORITY_CLASS
        cmd.creation_flags(0x0800_0000 | 0x0000_0040);
    }
    let o = cmd.output().map_err(|e| format!("could not start {}: {e}", exe.display()))?;
    if !o.status.success() {
        let err = String::from_utf8_lossy(&o.stderr);
        let last = err.lines().map(str::trim).filter(|l| !l.is_empty() && !l.ends_with('%')).last().unwrap_or("no output").to_string();
        return Err(format!("{model} x{scale} exited with {}: {last}", o.status.code().unwrap_or(-1)));
    }
    Ok(())
}

/// The model for `look` and the scale to run it at for `factor` (the
/// smallest installed scale at or over it; the result is then brought to
/// the exact size with Lanczos).
fn pick(models_dir: &Path, look: Look, factor: u32) -> Option<(&'static str, u32)> {
    let list = MODELS.iter().find(|m| m.0 == look).map(|m| m.1).unwrap_or(&[]);
    list.iter().find_map(|m| {
        let s = native_scales(m).iter().filter(|s| **s >= factor).find(|s| model_files(models_dir, m, **s).iter().all(|p| p.is_file()))?;
        Some((*m, *s))
    })
}

/// Upscale the planned maps (cache first, then one model run per model and
/// scale), filling `tex.upscaled`. Returns the notes.
pub fn run(tex: &mut Tex, jobs: &[Job], skins: &[(String, PathBuf)], m: Mode) -> Vec<String> {
    let mut notes = Vec::new();
    if jobs.is_empty() {
        notes.push("upscale: no colour map below its role's target density".into());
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
    let exe = if m == Mode::Ai { find_exe() } else { None };
    let models_dir = exe.as_ref().and_then(|e| e.parent()).map(|d| d.join("models")).unwrap_or_default();
    if m == Mode::Ai && exe.is_none() {
        notes.push("upscale: Real-ESRGAN (realesrgan-ncnn-vulkan.exe) not found beside the converter or at ACECONV_UPSCALER - Lanczos and a mild sharpen instead".into());
    }
    // the sources: decoded once each (find a skin that resolves to it)
    let source = |j: &Job| -> Option<Image> {
        let mut dirs: Vec<Option<&Path>> = vec![None];
        dirs.extend(skins.iter().map(|s| Some(s.1.as_path())));
        dirs.into_iter().find_map(|d| tex.image(&j.name, d).filter(|x| x.2 == j.h).map(|x| x.0))
    };
    // (model, scale) -> [(job index, key)]
    let mut groups: std::collections::BTreeMap<(&'static str, u32), Vec<(usize, String)>> = Default::default();
    let mut lanczos_jobs: Vec<(usize, String)> = Vec::new();
    let (mut cached, mut flat) = (0, 0);
    let mut done: Vec<Option<PathBuf>> = vec![None; jobs.len()];
    let mut srcs: HashMap<usize, Image> = HashMap::default();
    for (i, j) in jobs.iter().enumerate() {
        let Some(img) = source(j) else { continue };
        if colour_var(&img) < 0.0002 {
            flat += 1;
            continue;
        }
        let model = exe.as_ref().and_then(|_| pick(&models_dir, j.look, j.factor));
        let how = model.map(|(m, s)| format!("{m}-x{s}")).unwrap_or_else(|| "lanczos".into());
        let key = cache_key(&img, &how, j.factor);
        let p = cache.join(format!("{key}.png"));
        if p.is_file() {
            // a hit is recent use: keep it past the next prune
            let _ = std::fs::File::options().write(true).open(&p).and_then(|f| f.set_modified(std::time::SystemTime::now()));
            done[i] = Some(p);
            cached += 1;
            continue;
        }
        match model {
            Some(ms) => groups.entry(ms).or_default().push((i, key)),
            None => lanczos_jobs.push((i, key)),
        }
        srcs.insert(i, img);
    }
    let mut failed: Vec<String> = Vec::new();
    let mut ran = 0;
    if !groups.is_empty() {
        let exe = exe.clone().unwrap();
        let work = cache.join(format!("run-{}", std::process::id()));
        let _lock = GpuLock::take(&cache);
        for ((model, scale), items) in &groups {
            let (inp, out) = (work.join(format!("{model}-x{scale}-in")), work.join(format!("{model}-x{scale}-out")));
            let _ = std::fs::remove_dir_all(&work);
            let _ = std::fs::create_dir_all(&inp);
            let _ = std::fs::create_dir_all(&out);
            for (i, key) in items {
                let s = &srcs[i];
                let rgb = image::RgbImage::from_raw(s.w, s.h, s.px.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect()).expect("rgb size");
                save_png(&inp.join(format!("{key}.png")), &image::DynamicImage::ImageRgb8(rgb));
            }
            let r = run_model(&exe, model, *scale, &inp, &out);
            if let Err(e) = &r {
                failed.push(e.clone());
            }
            let missing = items.iter().filter(|(_, key)| !out.join(format!("{key}.png")).is_file()).count();
            if r.is_ok() && missing > 0 {
                failed.push(format!("{model} x{scale} made no image for {missing} map(s)"));
            }
            use rayon::prelude::*;
            let made: Vec<(usize, Option<PathBuf>)> = items.par_iter().map(|(i, key)| {
                let j = &jobs[*i];
                let s = &srcs[i];
                let got = image::open(out.join(format!("{key}.png"))).ok().map(|o| o.to_rgb8());
                let p = cache.join(format!("{key}.png"));
                let ok = got.map(|rgb| {
                    let img = merge_alpha(&rgb, s, s.w * j.factor, s.h * j.factor);
                    save_png(&p, &image::DynamicImage::ImageRgba8(rgba(&img)))
                }).unwrap_or(false);
                (*i, ok.then_some(p))
            }).collect();
            for (i, p) in made {
                match p {
                    Some(p) => {
                        done[i] = Some(p);
                        ran += 1;
                    }
                    // the model did not run (no Vulkan GPU, out of memory):
                    // Lanczos for this one
                    None => {
                        let key = cache_key(&srcs[&i], "lanczos", jobs[i].factor);
                        lanczos_jobs.push((i, key));
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&work);
    }
    if !failed.is_empty() {
        notes.push(format!("upscale: Real-ESRGAN failed ({}) - Lanczos and a mild sharpen for those maps", failed.join("; ")));
    }
    {
        use rayon::prelude::*;
        let made: Vec<(usize, Option<PathBuf>)> = lanczos_jobs.par_iter().map(|(i, key)| {
            let p = cache.join(format!("{key}.png"));
            let ok = p.is_file() || save_png(&p, &image::DynamicImage::ImageRgba8(rgba(&lanczos(&srcs[i], jobs[*i].factor))));
            (*i, ok.then_some(p))
        }).collect();
        for (i, p) in made {
            done[i] = p;
        }
    }
    // dev: side-by-side crops of each map (ACECONV_UPSCALE_SAMPLES=<dir>)
    if let Some(d) = std::env::var_os("ACECONV_UPSCALE_SAMPLES").map(PathBuf::from) {
        let _ = std::fs::create_dir_all(&d);
        for (i, p) in done.iter().enumerate() {
            let (Some(p), Some(src)) = (p, srcs.get(&i).cloned().or_else(|| source(&jobs[i]))) else { continue };
            let Ok(up) = image::open(p) else { continue };
            let j = &jobs[i];
            let name = format!("{}_{}_x{}_{}_{:06x}.png", j.role, match j.look { Look::Graphic => "graphic", Look::Photo => "photo" }, j.factor, crate::car::materials::slug(&j.name), j.h & 0xff_ffff);
            save_png(&d.join(name), &image::DynamicImage::ImageRgb8(side_by_side(&src, &up.to_rgb8(), j.factor)));
        }
    }
    let mut by: std::collections::BTreeMap<String, usize> = Default::default();
    for (i, p) in done.iter().enumerate() {
        if let Some(p) = p {
            tex.upscaled.by_src.insert(jobs[i].h, p.clone());
            *by.entry(format!("x{} {}", jobs[i].factor, match jobs[i].look { Look::Graphic => "graphic", Look::Photo => "photo" })).or_default() += 1;
        }
    }
    let models: Vec<String> = groups.keys().map(|(m, s)| format!("{m} x{s}")).collect();
    let mut how = Vec::new();
    if cached > 0 {
        how.push(format!("{cached} from the cache"));
    }
    if ran > 0 {
        how.push(format!("{ran} by {}", models.join(", ")));
    }
    if !lanczos_jobs.is_empty() {
        how.push(format!("{} by Lanczos", lanczos_jobs.len()));
    }
    if flat > 0 {
        how.push(format!("{flat} flat map(s) left"));
    }
    notes.push(format!("upscale: {} colour map(s) ({}) in {:.1} s: {}", tex.upscaled.len(),
        by.iter().map(|(k, v)| format!("{v} {k}")).collect::<Vec<_>>().join(", "), t0.elapsed().as_secs_f64(), how.join(", ")));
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
    let u = uses(k, insts, body, hints);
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
        assert_eq!(parse_mode(Some("1")), Mode::Ai);
        assert_eq!(parse_mode(Some("on")), Mode::Ai);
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
    fn picks_an_installed_model() {
        let d = std::env::temp_dir().join(format!("aceconv_upscale_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(pick(&d, Look::Graphic, 2), None);
        // only the x4 files (as ACECM ships them): x2 runs at x4
        for p in model_files(&d, "realesr-animevideov3", 4) {
            std::fs::write(p, b"x").unwrap();
        }
        assert_eq!(pick(&d, Look::Graphic, 2), Some(("realesr-animevideov3", 4)));
        for p in model_files(&d, "realesr-animevideov3", 2) {
            std::fs::write(p, b"x").unwrap();
        }
        assert_eq!(pick(&d, Look::Graphic, 2), Some(("realesr-animevideov3", 2)));
        assert_eq!(pick(&d, Look::Graphic, 4), Some(("realesr-animevideov3", 4)));
        // the photo model is not installed: the small one stands in
        assert_eq!(pick(&d, Look::Photo, 2), Some(("realesr-animevideov3", 2)));
        for p in model_files(&d, "realesrgan-x4plus", 4) {
            std::fs::write(p, b"x").unwrap();
        }
        // x4-only model: x2 runs at x4 and comes down by Lanczos
        assert_eq!(pick(&d, Look::Photo, 2), Some(("realesrgan-x4plus", 4)));
        let _ = std::fs::remove_dir_all(&d);
    }
}
