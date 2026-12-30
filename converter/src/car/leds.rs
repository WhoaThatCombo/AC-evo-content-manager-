//! Shift lights and dash LEDs (requirements car-lights-leds-display.md).
//!
//! # What the game wants (stock cars)
//!
//! - An LED is a VehicleLed material whose `LedMask` red channel picks the
//!   LED: stock masks hold 0, 10, 20, ... (of 255) for Led_01, Led_02, ...
//!   and 255 for "no LED" (common_assets led_1 `int_leds_f`, mx5_na
//!   `int_decals_f`); the LED emits its emissive map times the LED's value
//!   and colour from the `.carledsystem`.
//! - `.carledsystem` (CarLedSystemData): rule groups (rpm f1, engine limiter
//!   f3, fuel f4, light stages f19, ...) of instances {led, physics value,
//!   on / off time, colour, value}; `engine_limiter_rpm` f33; every one of
//!   the 69 stock files ends with `intensity_filters` f35 and a fixed32 f33
//!   (a constant 2.0), kept as they are.
//!
//! # From AC1 (`digital_instruments.ini`)
//!
//! - `[LED_n]` OBJECT_NAME / RPM_SWITCH / EMISSIVE / BLINK_SWITCH / BLINK_HZ;
//! - `[RPM_SERIE_n]` PREFIX + START_INDEX..END_INDEX meshes spread over
//!   RPM_START..RPM_END;
//! - `[FUEL_WARNING_n]` OBJECT_NAME / FUEL_SWITCH (litres; on below it);
//! - `[TYRE_LOCK_SLIP_n]` TYRE_INDEX / SLIP_SWITCH / EMISSIVE (+ SHOW_LOCK,
//!   WHEEL_SPEED_MULT, EMISSIVE_LOCK) -> slip_xx f5..8 / lock_xx f11..14
//!   (stock: physics value 0.98 slip, 0.73 lock - the same scale);
//! - `[DRS_AVAILABLE_n]` / `[DRS_ENABLED_n]` -> drs_available f52 / drs_open f53.
//!
//! AC1 lights an LED two ways. "First method" (`LED_n`, warnings): the mesh
//! is always drawn and takes EMISSIVE when on - the look is the texture
//! times that (HDR) colour, so a red EMISSIVE on a blue LED texture shows
//! yellow-orange once it saturates. Ours: the base keeps the texture (the
//! off look), the emissive map is the texture's luminance and the LED
//! colour is the saturated hue of texture x EMISSIVE. "Second method"
//! (`RPM_SERIE_n`): the mesh is hidden until on and then shows its own
//! texture. Ours: a black base, the texture as the emissive map, white.
//!
//! Series with no EVO group (SPEED / TURBO_BOOST / KERS series, WATER_TEMP_n,
//! FUEL_n bars, TURBO_BOOST_LED) are left as plain meshes, with a note.
//!
//! The limiter field is the car's own (engine.ini LIMITER), no shift light
//! is set past it, and a car without AC1 LEDs keeps none of the donor's
//! rules (every group emptied).

use std::collections::BTreeMap;
use crate::det::{HashMap, HashSet};

use anyhow::Result;

use crate::ac1::car::Car;
use crate::car::body::Plan;
use crate::car::fx;
use crate::car::geometry::Inst;
use crate::car::materials::{Hints, Kind};
use crate::ac1::kn5::Kn5;
use crate::files::Files;
use crate::io::material::{get_prop, get_slot, set_prop, set_slot};
use crate::io::pb::{Field, Msg, Val};
use crate::io::texture::srgb_to_lin;

#[derive(Clone, Debug)]
pub struct Led {
    /// 0-based LedLight index
    pub index: usize,
    pub node: String,
    pub what: LedKind,
    pub colour: [f32; 3],
    /// second method: dark until on, then its own texture
    pub hidden: bool,
    /// later rpm rules (rpm, colour): a left-out overlay's, see prepare
    pub extra: Vec<(f32, [f32; 3])>,
}

#[derive(Clone, Debug)]
pub enum LedKind {
    /// on above rpm; Some(hz) = blinks at the limiter
    Rpm(f32, Option<f32>),
    /// on below litres
    Fuel(f32),
    /// fires with an EVO group: (group field, physics value, colour) rules
    Groups(Vec<(u32, f32, [f32; 3])>),
    /// an AC1 dash backlight: on with the headlamps (the low / high beam
    /// light stages) at this LED value; true: lit past its texture (glows
    /// in the texture's luminance, as a first-method LED); and its value with
    /// the lamps off (`by_day`)
    Lights(f32, bool, f32),
    /// the parts of the cabin that glow at all times (`screen`)
    Screen,
}

/// The picture of what glows on a part, on AC1's shaders that have one
/// (`ksPerPixelMultiMap_NMDetail_emissive`): the rest of it does not
/// (nohesi_bmw_x5m_f95's radar detector on the windscreen, all of it a lamp).
pub const LIT_PICTURE: &str = "txEmissive";

/// `LIT_PICTURE` of `m` as an emissive map of the car's. None: AC1's shader has
/// none, the part glows in its colour map; "": it has one that is black or cannot
/// be read, and nothing of the part glows.
pub fn lit_picture(files: &mut Files, tex: &crate::car::materials::Tex, m: &crate::ac1::kn5::Material, skin: Option<&std::path::Path>, base: &str) -> Option<String> {
    let name = m.texture(LIT_PICTURE).filter(|_| m.shader.to_lowercase().contains("emissive"))?;
    let Some((img, _, _)) = tex.image(name, skin).filter(|i| i.0.px.chunks_exact(4).any(|c| c[..3].iter().any(|v| *v > 12))) else { return Some(String::new()) };
    let path = format!("{base}\\texture\\lights\\{}_{:04x}_lit.texture", crate::car::materials::slug(name), crate::car::materials::h64(name.as_bytes()) as u16);
    if files.get(&path).is_none() {
        let e = crate::io::texture::encode(&crate::io::texture::resize_to(&img, tex.most_colour(), true), crate::io::texture::Fmt::Bc7, true, path.rsplit('\\').next().unwrap_or(&path));
        files.put(&path, e.header);
        files.put(&format!("{path}mips"), e.mips);
    }
    Some(path)
}

#[derive(Default, Clone)]
pub struct LedPlan {
    pub leds: Vec<Led>,
    pub limiter: f32,
    /// the donor's VehicleLed material, read before the body overwrites it
    pub template: Option<Msg>,
    /// the rpm the limiter rule (blinking) starts at: the lowest AC1
    /// BLINK_SWITCH at or below the limiter, else the limiter
    pub blink_rpm: Option<f32>,
    /// AC1 texture name -> its luminance (first-method emissive maps)
    pub lum: Vec<(String, crate::io::texture::Image)>,
    /// LED node (lower case) -> its AC1 txDiffuse
    pub tex_of: HashMap<String, String>,
    /// a backlight without a texture of its own (none or AC1's NULL.dds):
    /// node -> its off look, a plain white x the cabin tint of its
    /// ksAmbient / ksDiffuse (ks_mazda_miata_ecu_pro's white needles)
    pub plain: HashMap<String, f32>,
    /// LED node (lower case) -> how bright AC1 lights it (its colour's
    /// strongest channel)
    pub light: HashMap<String, f32>,
    /// LED nodes (lower case) whose AC1 material takes no light (ksDiffuse
    /// and ksAmbient 0, ks_bmw_m235i_racing's rpm_lights): black while off,
    /// their texture only lit
    pub dark_off: HashSet<String>,
    /// dials (nodes, lower case) and how much of their picture's own brightness
    /// their colour map has (`dial_gain`); whether they glow in that map too
    pub dials: HashMap<String, (f32, bool)>,
    /// dials (nodes, lower case) drawn without their cut-out (`whole_face`)
    pub whole: HashSet<String>,
    /// `Hints::channels`
    pub channels: HashSet<String>,
    pub notes: Vec<String>,
}

/// The colour a first-method AC1 LED shows: texture (linear mean) times its
/// EMISSIVE, as a hue (brightest channel 1). The product's own ratios: the
/// lit LED is bright enough that the render's tonemap shoulder lifts the
/// weaker channels in EVO as it does in AC1 (ks_audi_r8_lms's 150,20,0 on a
/// blue texture still reads yellow). Rolled off here as well, they were
/// lifted twice: ks_ferrari_sf70h's 8,13,90 blue came out lavender.
pub fn lit_hue(tex_mean: [f32; 3], emissive: [f32; 3]) -> [f32; 3] {
    let c = [0, 1, 2].map(|i| (tex_mean[i] * emissive[i]).max(0.0));
    let h = fx::hue(c);
    if h == [0.0; 3] { fx::hue(emissive) } else { h }
}

/// Linear mean colour of the texels a node's triangles cover (by UV area):
/// an LED cut from a shared dial texture takes its own patch's colour, not
/// the sheet's (ks_bmw_m4's orange / red RPM_LED_ segments on a grey dial
/// sheet were lit white). None when the node has no UV area.
fn covered_mean(k: &Kn5, name: &str, insts: &[Inst], node: &str, raw: &mut HashMap<String, Option<crate::io::texture::Image>>) -> Option<[f32; 3]> {
    let img = raw.entry(name.to_lowercase()).or_insert_with(|| {
        let t = k.textures.iter().find(|t| t.name.eq_ignore_ascii_case(name))?;
        crate::io::texture::decode_any(t.data).ok()
    }).as_ref()?;
    if img.w == 0 || img.h == 0 {
        return None;
    }
    let at = |uv: [f32; 2]| {
        let x = ((uv[0] - uv[0].floor()) * img.w as f32) as usize % img.w as usize;
        let y = ((uv[1] - uv[1].floor()) * img.h as f32) as usize % img.h as usize;
        let o = (y * img.w as usize + x) * 4;
        [0, 1, 2].map(|c| srgb_to_lin(img.px[o + c]))
    };
    let (mut sum, mut wsum) = ([0f64; 3], 0f64);
    for i in insts.iter().filter(|i| i.path.split('/').any(|c| c.eq_ignore_ascii_case(node))) {
        for t in 0..i.mesh.index_count() / 3 {
            let uv = [0, 1, 2].map(|j| i.mesh.uv(i.mesh.index(t * 3 + j) as usize));
            let area = (((uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1]) - (uv[2][0] - uv[0][0]) * (uv[1][1] - uv[0][1])) * 0.5).abs() as f64;
            if area <= 0.0 {
                continue;
            }
            let c = [(uv[0][0] + uv[1][0] + uv[2][0]) / 3.0, (uv[0][1] + uv[1][1] + uv[2][1]) / 3.0];
            // the centroid and halfway to each corner
            let pts = [c, [(c[0] + uv[0][0]) / 2.0, (c[1] + uv[0][1]) / 2.0], [(c[0] + uv[1][0]) / 2.0, (c[1] + uv[1][1]) / 2.0], [(c[0] + uv[2][0]) / 2.0, (c[1] + uv[2][1]) / 2.0]];
            for q in pts {
                let v = at(q);
                for ch in 0..3 {
                    sum[ch] += v[ch] as f64 * area;
                }
                wsum += area;
            }
        }
    }
    (wsum > 0.0).then(|| sum.map(|s| (s / wsum) as f32))
}

/// Linear mean colour and luminance image of an AC1 texture.
fn tex_info(k: &Kn5, name: &str) -> Option<([f32; 3], crate::io::texture::Image)> {
    let t = k.textures.iter().find(|t| t.name.eq_ignore_ascii_case(name))?;
    let img = crate::io::texture::decode_any(t.data).ok()?;
    let n = (img.w * img.h) as usize;
    if n == 0 {
        return None;
    }
    let mut sum = [0f64; 3];
    let mut lum = Vec::with_capacity(n);
    for p in img.px.chunks_exact(4) {
        let l = [0, 1, 2].map(|i| srgb_to_lin(p[i]));
        for i in 0..3 {
            sum[i] += l[i] as f64;
        }
        lum.push(0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]);
    }
    // the luminance as AC1's EMISSIVE (tens) lights it: texels above 1/8
    // linear (or the brightest, when darker) saturate; ks_ferrari_sf70h's
    // grey LED glass came out a dull red scaled to its brightest texel.
    // Stored as sRGB grey.
    let top = lum.iter().cloned().fold(1e-4f32, f32::max).min(0.125);
    let px: Vec<u8> = lum.iter().flat_map(|l| {
        let v = (l / top).clamp(0.0, 1.0);
        let s = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        let g = (s * 255.0).round() as u8;
        [g, g, g, 255]
    }).collect();
    Some((sum.map(|s| (s / n as f64) as f32), crate::io::texture::Image { w: img.w, h: img.h, px }))
}

/// RPM_SERIE segments and FUEL_n bars: parts AC1 shows from their value
/// up (lower-case node -> (page binding, value)). The display page draws
/// the ones on a screen: an LCD bar's segments are dark (bmw_m3_gt2) or the
/// screen's own glow (ks_mercedes_amg_gt3), and an EVO LED only adds
/// light, black while off.
pub fn screen_series(car: &Car, insts: &[Inst]) -> HashMap<String, (&'static str, f32)> {
    let all: HashSet<String> = insts.iter().map(|i| i.node.to_lowercase()).collect();
    let mut out = HashMap::default();
    for (n, rpm) in series_segments(car) {
        if all.contains(&n) {
            out.entry(n).or_insert(("rpm", rpm));
        }
    }
    // ks_mercedes_amg_gt3's LCD_FUEL_1..12: shown from FUEL_SWITCH litres up
    for (sec, kv) in car.ini("digital_instruments.ini").sections.iter() {
        if sec.starts_with("FUEL_") && !sec.starts_with("FUEL_WARNING") {
            let (Some(n), Some(v)) = (kv.get("OBJECT_NAME"), kv.get("FUEL_SWITCH").and_then(|v| crate::ac1::ini::num_of(v))) else { continue };
            let n = n.trim().to_lowercase();
            if all.contains(&n) {
                out.entry(n).or_insert(("fuel_liter_current_quantity", v as f32));
            }
        }
    }
    // ks_maserati_levante's TAG_WATER_0..7: PREFIX + LED_COUNT segments
    // over START_TEMP..END_TEMP, each shown from its share up
    for (n, v) in water_segments(car) {
        if all.contains(&n) {
            out.entry(n).or_insert(("water_temperature_c", v));
        }
    }
    out
}

/// Every WATER_TEMP_n segment: (lower-case node, degrees it lights at).
fn water_segments(car: &Car) -> Vec<(String, f32)> {
    let mut out = Vec::new();
    for (sec, kv) in car.ini("digital_instruments.ini").sections.iter() {
        if !sec.starts_with("WATER_TEMP_") {
            continue;
        }
        let Some(prefix) = kv.get("PREFIX").map(|p| p.trim().to_string()) else { continue };
        let a = kv.get("START_INDEX").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0);
        let n = kv.get("LED_COUNT").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0).clamp(0, 200);
        let t0 = kv.get("START_TEMP").and_then(|v| crate::ac1::ini::num_of(v)).unwrap_or(40.0) as f32;
        let t1 = kv.get("END_TEMP").and_then(|v| crate::ac1::ini::num_of(v)).unwrap_or(120.0) as f32;
        for k in 0..n {
            out.push((format!("{prefix}{}", a + k).to_lowercase(), t0 + (t1 - t0) * k as f32 / n.max(1) as f32));
        }
    }
    out
}

/// Every RPM_SERIE segment: (lower-case node, rpm it lights at).
fn series_segments(car: &Car) -> Vec<(String, f32)> {
    let mut out = Vec::new();
    for (sec, kv) in car.ini("digital_instruments.ini").sections.iter() {
        if !sec.starts_with("RPM_SERIE_") {
            continue;
        }
        let prefix = kv.get("PREFIX").cloned().unwrap_or_default();
        let a = kv.get("START_INDEX").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0);
        let b = kv.get("END_INDEX").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(-1);
        let r0 = kv.get("RPM_START").and_then(|v| crate::ac1::ini::num_of(v)).unwrap_or(0.0) as f32;
        let r1 = kv.get("RPM_END").and_then(|v| crate::ac1::ini::num_of(v)).unwrap_or(r0 as f64) as f32;
        let n = (b - a + 1).clamp(0, 500) as usize;
        for k in 0..n {
            let rpm = if n > 1 { r0 + (r1 - r0) * k as f32 / (n - 1) as f32 } else { r0 };
            out.push((format!("{}{}", prefix, a + k as i64).to_lowercase(), rpm));
        }
    }
    out
}

pub fn prepare(car: &Car, k: &Kn5, insts: &[Inst], files: &Files, id: &str, hints: &mut Hints) -> LedPlan {
    let mut p = LedPlan::default();
    // (one is the screens', if the cabin has any)
    let glows = |i: &&Inst| (i.cockpit || hints.cabin.contains(&i.node.to_lowercase())) && k.materials.get(i.material).and_then(|m| m.prop("ksEmissive")).is_some_and(|e| e.v3.iter().any(|v| *v > 0.05));
    let most = if hints.backlights.is_empty() && !insts.iter().any(|i| glows(&i)) { MOST } else { MOST - 1 };
    p.limiter = car.ini("engine.ini").num("ENGINE_DATA", "LIMITER").unwrap_or(7000.0) as f32;
    p.template = files.get(&format!("content\\cars\\{id}\\materials\\INT_LED.material")).and_then(|b| Msg::parse(b).ok());
    // node -> (cockpit, AC1 txDiffuse); a part at the kn5 root inside the
    // cockpit's bounds counts (bmw_m4_gt3's TAG_0..9 shift lights sit
    // beside COCKPIT_HR, on the dash)
    let cb = crate::car::geometry::cockpit_box(insts);
    // the bar segments the display page draws are on the dash whatever the
    // hierarchy: an LED among them counts as the cockpit's too
    // (honda_s2000_a_spec's cluster sits 13 cm ahead of everything under
    // COCKPIT_HR; its shift segments RPM_79..88 continue the paged arc)
    let bars = insts.iter().filter(|i| hints.page_series.contains(&i.node.to_lowercase()))
        .map(crate::car::geometry::world_box)
        .reduce(|a, b| ([0, 1, 2].map(|c| a.0[c].min(b.0[c])), [0, 1, 2].map(|c| a.1[c].max(b.1[c]))))
        .map(|(a, b)| (a.map(|v| v - 0.03), b.map(|v| v + 0.03)));
    let nodes: HashMap<String, (bool, Option<String>)> = insts.iter().map(|i| {
        let tex = k.materials.get(i.material).and_then(|m| m.texture("txDiffuse")).map(|t| crate::car::materials::picture_name(t).to_string());
        (i.node.to_lowercase(), (i.cockpit || hints.cabin.contains(&i.node.to_lowercase()) || crate::car::geometry::in_cockpit_box(i, cb) || crate::car::geometry::in_cockpit_box(i, bars), tex))
    }).collect();
    // (CSP telltales: under COCKPIT_HR, or an icon on the dash beside it)
    let strict: HashSet<String> = insts.iter().filter(|i| i.cockpit || {
        let n = i.node.to_lowercase();
        hints.cabin.contains(&n) && !hints.panes.contains(&n) && {
            let (a, b) = crate::car::geometry::world_box(i);
            (0..3).map(|c| (b[c] - a[c]).powi(2)).sum::<f64>().sqrt() < ICON
        }
    }).map(|i| i.node.to_lowercase()).collect();
    // a second-method LED's own glow (its material's ksEmissive)
    let own_emissive: HashMap<String, [f32; 3]> = insts.iter().filter_map(|i| {
        let e = k.materials.get(i.material)?.prop("ksEmissive")?.v3;
        (e.iter().any(|x| *x > 0.0)).then(|| (i.node.to_lowercase(), e))
    }).collect();
    p.dark_off = insts.iter().filter(|i| k.materials.get(i.material).is_some_and(|m| {
        let v = |n: &str| m.prop(n).map_or(1.0, |p| p.value);
        v("ksDiffuse") < 0.02 && v("ksAmbient") < 0.02
    })).map(|i| i.node.to_lowercase()).collect();
    let mut tex_cache: HashMap<String, Option<([f32; 3], crate::io::texture::Image)>> = HashMap::default();
    let mut tex_raw: HashMap<String, Option<crate::io::texture::Image>> = HashMap::default();
    let di = car.ini("digital_instruments.ini");
    let num = |kv: &indexmap::IndexMap<String, String>, k: &str| kv.get(k).and_then(|v| crate::ac1::ini::num_of(v)).map(|v| v as f32);
    // (node, what, AC1 EMISSIVE (None: second method))
    let mut want: Vec<(String, LedKind, Option<[f32; 3]>)> = Vec::new();
    // RPM_SERIE segments (they may share an index, see below)
    let mut series: HashSet<String> = HashSet::default();
    let mut unmapped: BTreeMap<String, usize> = BTreeMap::new();
    let water_paged = water_segments(car);
    let mut n_drop = 0;
    for (sec, kv) in di.sections.iter() {
        if sec.starts_with("LED_") {
            let Some(n) = kv.get("OBJECT_NAME") else { continue };
            let rpm = num(kv, "RPM_SWITCH").unwrap_or(0.0);
            if rpm <= 0.0 {
                continue;
            }
            // AC1 blinks above BLINK_SWITCH; one at or past the limiter
            // never fires (ks_audi_r8_lms: 18800 on an 8000 rpm engine)
            let blink = num(kv, "BLINK_SWITCH").filter(|b| *b > 0.0 && *b <= p.limiter);
            let hz = num(kv, "BLINK_HZ").unwrap_or(8.0);
            if let Some(b) = blink {
                p.blink_rpm = Some(p.blink_rpm.map_or(b, |x: f32| x.min(b)));
            }
            let e = fx::rgb(kv.get("EMISSIVE"));
            // an EMISSIVE given as black is kept black (left plain below)
            let e = if kv.get("EMISSIVE").is_none() { [1.0, 0.0, 0.0] } else { e };
            want.push((n.to_lowercase(), LedKind::Rpm(rpm, blink.map(|_| hz)), Some(e)));
        } else if sec.starts_with("TYRE_LOCK_SLIP_") {
            let Some(n) = kv.get("OBJECT_NAME") else { continue };
            let t = num(kv, "TYRE_INDEX").unwrap_or(0.0).clamp(0.0, 3.0) as u32;
            let e = fx::rgb(kv.get("EMISSIVE"));
            let mut g = vec![(5 + t, num(kv, "SLIP_SWITCH").unwrap_or(0.98), e)];
            let lock = kv.get("SHOW_LOCK").map(|v| v.trim() != "0").unwrap_or(true);
            if lock && kv.contains_key("EMISSIVE_LOCK") {
                g.push((11 + t, num(kv, "WHEEL_SPEED_MULT").unwrap_or(0.73), fx::rgb(kv.get("EMISSIVE_LOCK"))));
            }
            want.push((n.to_lowercase(), LedKind::Groups(g), Some(e)));
        } else if sec.starts_with("DRS_AVAILABLE_") || sec.starts_with("DRS_ENABLED_") {
            let Some(n) = kv.get("OBJECT_NAME") else { continue };
            let e = fx::rgb(kv.get("EMISSIVE"));
            let f = if sec.starts_with("DRS_AVAILABLE_") { 52 } else { 53 };
            want.push((n.to_lowercase(), LedKind::Groups(vec![(f, 0.0, e)]), Some(e)));
        } else if sec.starts_with("RPM_SERIE_") {
            if series.is_empty() {
                for (n, rpm) in series_segments(car) {
                    // drawn by the display page instead
                    if hints.page_series.contains(&n) {
                        hints.drop.insert(n);
                        continue;
                    }
                    series.insert(n.clone());
                    want.push((n, LedKind::Rpm(rpm, None), None));
                }
                // (every section at once: the rest are skipped)
                series.insert(String::new());
            }
        } else if sec.starts_with("FUEL_WARNING_") {
            let Some(n) = kv.get("OBJECT_NAME") else { continue };
            let l = num(kv, "FUEL_SWITCH").unwrap_or(5.0);
            let e = fx::rgb(kv.get("EMISSIVE"));
            want.push((n.to_lowercase(), LedKind::Fuel(l), Some(if e == [0.0; 3] { [1.0, 0.6, 0.0] } else { e })));
        } else {
            let kind = sec.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches('_');
            if ["SPEED_SERIE", "TURBO_BOOST_SERIE", "TURBO_BOOST_LED", "WATER_TEMP", "FUEL", "KERS_CHARGE_SERIE", "KERS_INPUT_SERIE",
                "KERS_RECHARGE_SERIE", "KERS_LOAD_SERIE", "GFORCE_SERIE", "PM_SERIE", "DRS_SERIE", "PERF_LED", "KERS_ENABLED"].contains(&kind) {
                if kv.get("OBJECT_NAME").is_some_and(|n| hints.page_series.contains(&n.trim().to_lowercase())) {
                    // drawn by the display page
                    hints.drop.insert(kv["OBJECT_NAME"].trim().to_lowercase());
                    continue;
                }
                let pre = kv.get("PREFIX").map(|p| p.trim().to_lowercase()).unwrap_or_default();
                let paged: Vec<&String> = water_paged.iter().map(|(n, _)| n)
                    .filter(|n| kind == "WATER_TEMP" && !pre.is_empty() && n.starts_with(&pre) && hints.page_series.contains(*n)).collect();
                if !paged.is_empty() {
                    // its segments are drawn by the display page
                    for n in paged {
                        hints.drop.insert(n.clone());
                    }
                    continue;
                }
                *unmapped.entry(kind.to_string()).or_default() += 1;
                // series AC1 shows only while their value is up (KERS, DRS,
                // g-force, boost - zero at rest): left out, not always lit
                if ["KERS_CHARGE_SERIE", "KERS_INPUT_SERIE", "KERS_RECHARGE_SERIE", "DRS_SERIE", "GFORCE_SERIE", "TURBO_BOOST_SERIE"].contains(&kind) {
                    if let Some(prefix) = kv.get("PREFIX") {
                        let a = kv.get("START_INDEX").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0);
                        let b = kv.get("END_INDEX").and_then(|v| v.trim().parse::<i64>().ok())
                            .or_else(|| kv.get("LED_COUNT").and_then(|v| v.trim().parse::<i64>().ok()).map(|n| a + n - 1))
                            .unwrap_or(a - 1);
                        for i in a..=b.min(a + 200) {
                            let n = format!("{prefix}{i}").to_lowercase();
                            if nodes.contains_key(&n) && hints.drop.insert(n) {
                                n_drop += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    if !unmapped.is_empty() {
        p.notes.push(format!("leds: no EVO LED group for {} - left as plain meshes ({n_drop} zero-at-rest series mesh(es) left out)",
            unmapped.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(", ")));
    }
    // CSP dash telltales ([EMISSIVE_*] on cockpit meshes): the ones with an
    // EVO group. Keys: field, or field + 1000 x stage for the repeated
    // light-stage groups (high beam = main light stage 3).
    if let Some((_, secs)) = fx::csp_config(car) {
        let mut n_tell = 0;
        for s in &secs {
            let Some(t) = s.name.strip_prefix("EMISSIVE_") else { continue };
            let t = t.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches('_');
            let key = match t {
                "TURNSIGNAL_LEFT" => 24,
                "TURNSIGNAL_RIGHT" => 25,
                "HAZARD" => 26,
                "HIGHBEAM" => 19 + 2000,
                "ABS_INACTION" => 17,
                "TRACTIONCONTROL_INACTION" => 18,
                "HANDBRAKE" => 41,
                "BATTERY" => 36,
                "FUEL" => 4,
                _ => continue,
            };
            let c = fx::nums(s.get("COLOR").unwrap_or("1,1,1"));
            let i = c.get(3).copied().unwrap_or(1.0);
            let e = [0, 1, 2].map(|k| c.get(k).copied().unwrap_or(0.0).max(0.0) * i);
            let v = if key == 4 { s.get("INPUT_THRESHOLD").and_then(|x| crate::ac1::ini::num_of(x)).unwrap_or(5.0) as f32 } else { 0.0 };
            for n in s.get("NAME").or(s.get("MESHES")).map(fx::name_list).unwrap_or_default() {
                // dash lamps only: the body's own lamps are the lights stage's
                if strict.contains(&n) && !want.iter().any(|w| w.0 == n) {
                    want.push((n, LedKind::Groups(vec![(key, v, e)]), Some(if e == [0.0; 3] { [1.0; 3] } else { e })));
                    n_tell += 1;
                }
            }
        }
        if n_tell > 0 {
            p.notes.push(format!("leds: {n_tell} CSP dash telltale(s) (turn signals, high beam, ABS / TC, handbrake, battery, fuel)"));
        }
    }
    // a second-method rpm LED drawn over first-method ones
    // (ks_ferrari_488_gt3's limiter strip RPM_LED_LIMITER_1 over RPM_LED_2..7):
    // AC1 hides it until it fires, EVO would draw it black over them. It is
    // left out and its rule joins each LED it covers, after their own (a
    // later rule that holds wins: stock ks_mazda_mx5_nd_cup steps one fuel
    // LED through three colours with three rules).
    let bbox = |n: &str| -> Option<([f64; 3], [f64; 3])> {
        let mut b: Option<([f64; 3], [f64; 3])> = None;
        for i in insts.iter().filter(|i| i.node.eq_ignore_ascii_case(n)) {
            for v in 0..i.mesh.vertex_count {
                let q = i.mesh.position(v);
                let w = crate::car::frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64]);
                let (lo, hi) = b.get_or_insert((w, w));
                for c in 0..3 {
                    lo[c] = lo[c].min(w[c]);
                    hi[c] = hi[c].max(w[c]);
                }
            }
        }
        b
    };
    let mut extra: HashMap<String, Vec<(f32, [f32; 3])>> = HashMap::default();
    let overlays: Vec<(String, f32)> = want.iter().filter_map(|(n, w, e)| match (w, e) {
        (LedKind::Rpm(r, _), None) => Some((n.clone(), *r)),
        _ => None,
    }).collect();
    for (n, r) in overlays {
        let Some((lo, hi)) = bbox(&n) else { continue };
        let covered: Vec<String> = want.iter().filter(|(m, w, e)| e.is_some() && matches!(w, LedKind::Rpm(..)) && *m != n)
            .filter(|(m, _, _)| bbox(m).is_some_and(|(a, b)| (0..3).all(|c| {
                let mid = (a[c] + b[c]) / 2.0;
                mid > lo[c] - 0.001 && mid < hi[c] + 0.001
            })))
            .map(|w| w.0.clone()).collect();
        if covered.is_empty() {
            continue;
        }
        let mean = nodes.get(&n).and_then(|x| x.1.clone())
            .and_then(|t| tex_cache.entry(t.to_lowercase()).or_insert_with(|| tex_info(k, &t)).as_ref().map(|i| i.0))
            .unwrap_or([1.0; 3]);
        let col = lit_hue(mean, own_emissive.get(&n).copied().unwrap_or([1.0; 3]));
        for c in &covered {
            extra.entry(c.clone()).or_default().push((r, col));
        }
        p.notes.push(format!("leds: {n} lies over {} - left out, its {r:.0} rpm rule added to them", covered.join(" ")));
        hints.drop.insert(n.clone());
        want.retain(|w| w.0 != n);
    }
    // more than the system's 26 LEDs: AC1's own shift lights (LED_n) keep
    // theirs, an rpm series shares the rest - consecutive segments light
    // together (ks_lamborghini_sesto_elemento: 55 bar segments listed
    // before its 8 LED_n took every index, the shift lights were left out)
    let mut leader: HashMap<String, String> = HashMap::default();
    {
        let usable = |n: &str| nodes.get(n).is_some_and(|x| x.0);
        let singles = want.iter().filter(|w| !series.contains(&w.0) && usable(&w.0)).count();
        let segs: Vec<String> = want.iter().filter(|w| series.contains(&w.0) && usable(&w.0)).map(|w| w.0.clone()).collect();
        if singles + segs.len() > most && !segs.is_empty() {
            let per = segs.len().div_ceil(most.saturating_sub(singles).max(1));
            for (i, n) in segs.iter().enumerate() {
                leader.insert(n.clone(), segs[i - i % per].clone());
            }
            want.sort_by_key(|w| series.contains(&w.0));
            p.notes.push(format!("leds: {} rpm series segment(s) share {} LED(s), {per} each", segs.len(), segs.len().div_ceil(per)));
        }
    }
    for (node, _, e) in &want {
        let e = e.or(own_emissive.get(node).copied()).unwrap_or([1.0; 3]);
        p.light.insert(node.clone(), e[0].max(e[1]).max(e[2]));
    }
    for (node, what, emissive) in want {
        let tex = match nodes.get(&node) {
            Some((true, tex)) => tex.clone(),
            Some((false, _)) => {
                // how far outside the cockpit's bounds (m, per axis)
                let out = insts.iter().find(|i| i.node.eq_ignore_ascii_case(&node)).zip(cb).map(|(i, (lo, hi))| {
                    let (a, b) = crate::car::geometry::world_box(i);
                    [0, 1, 2].map(|c| (lo[c] - a[c]).max(b[c] - hi[c]).max(0.0))
                });
                let out = out.map_or(String::new(), |o| format!(" ({:.2} {:.2} {:.2} m outside its bounds)", o[0], o[1], o[2]));
                p.notes.push(format!("leds: {node} is not in the cockpit{out} - left as it is"));
                continue;
            }
            None => {
                p.notes.push(format!("leds: {node} is not a mesh of the kn5"));
                continue;
            }
        };
        if p.leds.iter().any(|l| l.node == node) {
            continue;
        }
        // a series segment after the first of its share: its leader's LED
        if let Some(l) = leader.get(&node).filter(|l| **l != node).and_then(|l| p.leds.iter().find(|x| x.node == *l)).cloned() {
            hints.leds.insert(node.clone());
            hints.groups.insert(node.clone(), format!("led{}", l.index));
            if let Some(t) = &tex {
                p.tex_of.insert(node.clone(), t.clone());
            }
            p.leds.push(Led { node, ..l });
            continue;
        }
        let index = p.leds.iter().map(|l| l.index + 1).max().unwrap_or(0);
        if index >= most {
            p.notes.push(format!("leds: more than {most} LEDs - the rest left out"));
            break;
        }
        hints.leds.insert(node.clone());
        hints.groups.insert(node.clone(), format!("led{index}"));
        if let Some(t) = &tex {
            p.tex_of.insert(node.clone(), t.clone());
        }
        let info = tex.as_ref().and_then(|t| tex_cache.entry(t.to_lowercase()).or_insert_with(|| tex_info(k, t)).as_ref());
        let own_mean = tex.as_ref().and_then(|t| covered_mean(k, t, insts, &node, &mut tex_raw));
        let tex_mean = own_mean.or(info.map(|i| i.0)).unwrap_or([1.0; 3]);
        let (colour, hidden) = match emissive {
            // lit black in AC1 (ks_ferrari_sf70h LED_RPM_3): never brighter
            Some(e) if e == [0.0; 3] => {
                p.notes.push(format!("leds: {node} has a black EMISSIVE - left as a plain mesh"));
                hints.leds.remove(&node);
                hints.groups.remove(&node);
                continue;
            }
            Some(e) => {
                let mean = tex_mean;
                if let (Some(t), Some(i)) = (&tex, info) {
                    if !p.lum.iter().any(|(n, _)| n.eq_ignore_ascii_case(t)) {
                        p.lum.push((t.clone(), i.1.clone()));
                    }
                }
                (lit_hue(mean, e), false)
            }
            // shown only while on, in its texture times its own ksEmissive
            // (ks_ferrari_488_gt3's limiter strip: 60,0,0 - red, not white)
            None => match own_emissive.get(&node) {
                Some(e) => (lit_hue(tex_mean, *e), true),
                None => ([1.0; 3], true),
            },
        };
        // group rules carry their own colours: the same saturation
        let what = match what {
            LedKind::Groups(g) => LedKind::Groups(g.into_iter().map(|(f, v, e)| {
                (f, v, lit_hue(tex_mean, if e == [0.0; 3] { [1.0; 3] } else { e }))
            }).collect()),
            w => w,
        };
        let extra = extra.remove(&node).unwrap_or_default();
        p.leds.push(Led { index, node, what, colour, hidden, extra });
    }
    // AC1 dash backlights (lights.ini LIGHT_n on cockpit parts) are lit
    // with the headlamps only: LEDs of the low / high beam light stages,
    // the base the part's own texture, the glow its colour map x the
    // COLOR's hue (as AC1's txDiffuse x COLOR); one LED per colour. Without
    // a free LED a backlight stays the lamp stage's (lit with the ignition).
    let mut bl: Vec<(String, [f32; 3])> = hints.backlights.iter().map(|(n, c)| (n.clone(), *c)).collect();
    bl.sort_by(|a, b| a.0.cmp(&b.0));
    p.channels = hints.channels.clone();
    let pictures = crate::car::materials::Tex::new(k, "");
    // (where the car's needles are)
    let needles: Vec<_> = {
        let objects: HashSet<String> = crate::car::needles::car_specs(&car.dir, &car.data, &mut Vec::new()).iter().map(|s| s.object.to_lowercase()).collect();
        insts.iter().filter(|i| objects.contains(&i.node.to_lowercase()) || i.path.split('/').any(|p| objects.contains(&p.to_lowercase()))).map(crate::car::geometry::world_box).collect()
    };
    let mut shared: Vec<([u32; 6], usize)> = Vec::new();
    let mut n_bl = 0;
    for (node, col) in bl {
        let Some((true, tex)) = nodes.get(&node).cloned() else { continue };
        if hints.glowing_backlights.contains(&node) {
            continue;
        }
        if p.leds.iter().any(|l| l.node == node) {
            continue;
        }
        // a COLOR past what one LED value carries (a telltale at 0,50,0)
        // saturates its texture in AC1: the hue of the lit texels and the
        // texture's luminance, as a first-method LED; a dim one (a dial at
        // 0,3,0) is its colour map x the COLOR's hue at a lower value
        // (of a sheet AC1 hardly draws, as much as its alpha lets through)
        let light = col[0].max(col[1]).max(col[2]);
        let drawn = insts.iter().find(|i| i.node.to_lowercase() == node).and_then(|i| {
            let m = k.materials.get(i.material).filter(|m| crate::car::materials::cuts_out(m, 0.0))?;
            let (img, _, _) = pictures.image(m.texture("txDiffuse")?, None)?;
            crate::car::faint::judge(&crate::car::faint::surface(insts.iter().filter(|i| i.node.to_lowercase() == node), &img), light).filter(|p| p.faint)
        }).map_or(1.0, |p| p.top);
        p.light.insert(node.clone(), light);
        let top = light * drawn * BACKLIGHT_LED;
        let hot = top > 1.0;
        let info = tex.as_ref().and_then(|t| tex_cache.entry(t.to_lowercase()).or_insert_with(|| tex_info(k, t)).as_ref());
        let hue = if hot {
            let mean = tex.as_ref().and_then(|t| covered_mean(k, t, insts, &node, &mut tex_raw)).or(info.map(|i| i.0)).unwrap_or([1.0; 3]);
            lit_hue(mean, col)
        } else {
            fx::hue(col)
        };
        if hot {
            if let (Some(t), Some(i)) = (&tex, info) {
                if !p.lum.iter().any(|(n, _)| n.eq_ignore_ascii_case(t)) {
                    p.lum.push((t.clone(), i.1.clone()));
                }
            }
        }
        let mut v = top.clamp(0.02, 1.0);
        let part = insts.iter().find(|i| i.node.to_lowercase() == node).and_then(|i| Some((k.materials.get(i.material)?, i)));
        let (mut gain, mut whole) = (None, false);
        if let Some((m, i)) = part {
            let (lo, hi) = crate::car::geometry::world_box(i);
            let under = needles.iter().any(|(a, b)| (0..3).all(|c| b[c] > lo[c] - 0.02 && a[c] < hi[c] + 0.02));
            if let Some((img, _, _)) = m.texture("txDiffuse").filter(|_| under).and_then(|t| pictures.image(t, None)) {
                let s = crate::car::faint::surface(insts.iter().filter(|i| i.node.to_lowercase() == node), &img);
                let pr = |n: &str, d: f32| crate::car::materials::prop(m, n).unwrap_or(d);
                let cut = crate::car::materials::cuts_out(m, 0.0);
                whole = cut && whole_face(&s);
                gain = dial_gain(&s, cut, crate::car::materials::cabin_tint(pr("ksAmbient", 0.3), pr("ksDiffuse", 0.4)), crate::car::materials::pbr(m, Kind::Led).tint).filter(|_| !whole);
            }
        }
        let face = insts.iter().find(|i| i.node.to_lowercase() == node).and_then(|i| k.materials.get(i.material))
            .filter(|m| !hot && !crate::car::materials::cuts_out(m, 0.0));
        let mut day = face.map_or(0.0, |m| by_day(v, hue, crate::car::materials::prop(m, "ksAmbient").unwrap_or(0.3), crate::car::materials::prop(m, "ksDiffuse").unwrap_or(0.4)));
        // (a dial that glows by day does so in its lifted map: as white as a stock
        // one; with the lamps on it is as bright as its picture under AC1's light)
        let was = v;
        let mut lit = false;
        if let Some((g, (m, _))) = gain.zip(part).filter(|(_, (m, _))| day > 0.0 && m.texture(LIT_PICTURE).is_none()) {
            v *= crate::car::materials::snap_gain(crate::car::materials::pbr(m, Kind::Led).tint) / crate::car::materials::snap_raised(g);
            lit = true;
        }
        let key = |day: f32, v: f32| [hue[0], hue[1], hue[2], v, hot as u8 as f32, day].map(|x| (x * 1000.0).round() as u32);
        let next = p.leds.iter().map(|l| l.index + 1).max().unwrap_or(0);
        // (with none left, the one that is dark by day)
        if next >= most && !shared.iter().any(|s| s.0 == key(day, v)) {
            (day, v, lit) = (0.0, was, false);
        }
        let key = key(day, v);
        let index = match shared.iter().find(|s| s.0 == key) {
            Some(s) => s.1,
            None => {
                let i = next;
                if i >= most {
                    p.notes.push(format!("leds: no LED left for the backlight {node} - lit with the ignition"));
                    continue;
                }
                shared.push((key, i));
                i
            }
        };
        hints.leds.insert(node.clone());
        // (a dial is a section of its own)
        hints.groups.insert(node.clone(), format!("led{index}{}", if gain.is_some() || whole { "_dial" } else { "" }));
        hints.backlights.remove(&node);
        p.dials.extend(gain.map(|g| (node.clone(), (g, lit))));
        if whole {
            p.whole.insert(node.clone());
        }
        if let Some(t) = &tex {
            p.tex_of.insert(node.clone(), t.clone());
        }
        if tex.as_deref().map_or(true, |t| t.is_empty() || t.eq_ignore_ascii_case("null.dds")) {
            if let Some(m) = insts.iter().find(|i| i.node.to_lowercase() == node).and_then(|i| k.materials.get(i.material)) {
                let pr = |n: &str| crate::car::materials::prop(m, n);
                p.plain.insert(node.clone(), crate::car::materials::cabin_tint(pr("ksAmbient").unwrap_or(0.3), pr("ksDiffuse").unwrap_or(0.4)));
            }
        }
        p.leds.push(Led { index, node, what: LedKind::Lights(v, hot, day), colour: hue, hidden: false, extra: Vec::new() });
        n_bl += 1;
    }
    if n_bl > 0 {
        p.notes.push(format!("leds: {n_bl} dash backlight(s) on {} LED(s), lit with the headlamps", shared.len()));
    }
    p.notes.push(format!("leds: {} LED(s) ({} shift light(s)), limiter {:.0} rpm", p.leds.len(),
        p.leds.iter().filter(|l| matches!(l.what, LedKind::Rpm(..))).count(), p.limiter));
    p
}

/// The most a dash icon measures (m, its bounds' diagonal).
const ICON: f64 = 0.06;

/// CarLedSystemData's main light stages (repeated: one per switch stage).
const LIGHT_STAGES: u32 = 19;

/// The LEDs the game's system has.
const MOST: usize = 26;

/// How much brighter than AC1's a dial's colour map is made: AC1 has the sun's
/// full light in the cabin, the game's shows white print at 0.17 of it (its photos
/// at 13:00), in the shade of a hood at less.
const CABIN_LACKS: f32 = 10.0;

/// How much of its picture's own brightness a dial's colour map gets, where that
/// is more than its material's `tint`: AC1's `light` on it made up for
/// (`CABIN_LACKS`), its print white at most. A dial is print on a dark face (or on
/// none, `cut`): a lit strip across the dash and a button's light are dark by day in
/// AC1 and stay so (nohesi_bmw_x5m_f95's shone red).
fn dial_gain(surface: &[([u8; 4], f64)], cut: bool, light: f32, tint: f32) -> Option<f32> {
    let mut lum: Vec<(f32, f64)> = surface.iter().map(|(c, a)| (srgb_to_lin(c[0].max(c[1]).max(c[2])) * if cut { c[3] as f32 / 255.0 } else { 1.0 }, *a)).collect();
    lum.sort_by(|a, b| a.0.total_cmp(&b.0));
    let all: f64 = lum.iter().map(|x| x.1).sum();
    let mut under = 0.0;
    let top = lum.iter().find(|x| { under += x.1; under >= 0.99 * all })?.0;
    let dark = lum.iter().filter(|x| x.0 < 0.1 * top).map(|x| x.1).sum::<f64>();
    if tint >= 0.97 || top <= 0.0 || dark < 0.4 * all {
        return None;
    }
    let g = (CABIN_LACKS * light).min((1.0 / top).max(1.0));
    (g > tint).then_some(g)
}

/// OURS, not AC1's look: a cut-out dial is drawn whole where the picture under its
/// clear part is a face in a dark colour. nohesi_nissan_gtr_r35_vlct's is blue; the
/// game's photos with it (its cut-out was lost) are the look that was chosen, AC1
/// shows the bare numerals on black. Of 1,356 lit parts of 276 cars only that dial
/// (on two cars) has one: the others hide white, black or their print's own colour.
fn whole_face(surface: &[([u8; 4], f64)]) -> bool {
    let mean = |of: &dyn Fn(u8) -> bool| {
        let (mut sum, mut n) = ([0f64; 3], 0f64);
        for (c, a) in surface.iter().filter(|s| of(s.0[3])) {
            (0..3).for_each(|i| sum[i] += srgb_to_lin(c[i]) as f64 * a);
            n += a;
        }
        (sum.map(|v| v / n.max(1e-9)), n)
    };
    let top = |c: [f64; 3]| c[0].max(c[1]).max(c[2]);
    let ((face, clear), (print, _)) = (mean(&|a| a < 26), mean(&|a| a > 128));
    clear > 0.5 * surface.iter().map(|s| s.1).sum::<f64>() && top(face) >= 0.1 && face[0].min(face[1]).min(face[2]) <= 0.3 * top(face) && top(face) <= 0.4 * top(print)
}

/// The value of a dial's LED with the lamps off, for the light the game's cabin
/// lacks (`CABIN_LACKS`): a face that glows in its own picture, in white light, makes
/// up for some of it (nohesi_mitsubishi_evo8's dark red numerals were black). No
/// brighter than the stock ones' usual 0.1 in that stage (152 rules of 69 cars),
/// and than with the lamps on. Print of another colour, and cut-out print on a
/// lighter face, would lose its contrast to it.
fn by_day(v: f32, hue: [f32; 3], ks_ambient: f32, ks_diffuse: f32) -> f32 {
    let white = hue[0].min(hue[1]).min(hue[2]) > 0.6;
    let lacks = crate::track::look::rendered_light(ks_ambient.max(0.0), ks_diffuse.max(0.0)) > 0.2;
    if white && lacks { v.min(0.1) } else { 0.0 }
}

/// How bright a part of the cabin that glows at all times is as an LED, of what
/// `materials::cabin_glow` makes of its light. Measured in the game's photos on
/// pictures of known colour: white on a stock display page is 0.52 by day and
/// 0.15 by night (0.3 of it, the LED shader's own
/// `vehicleLedEmissiveMultiplier`), a cabin material at 0.84 is 0.84 at both,
/// under an exposure a hundred times the day's: nohesi_bmw_m3_f80's phone, black
/// but for its icons, was a white lamp at night.
const SCREEN: f32 = 0.6;
/// With the headlamps on its light goes down, as a car's own dash does: white at
/// 0.15, as a lit dial's print (the stock dial LEDs run at 0.05 to 0.3, and ours at
/// 0.13 to 0.19 are clear and without glare in the game's photos).
const SCREEN_DIMMED: f32 = 0.25;
/// The mean light (linear) over a stock screen that is lit all over
/// (ks_ferrari_f40_lm's LCD, 128, 130, 54): a brighter picture
/// (nohesi_volkswagen_golf_r_mk8's centre screen) glows less, half at most.
const SCREEN_MEAN: f32 = 0.22;

/// OURS: an AC1 backlight COLOR to an LED value, by eye against AC1 at
/// night: 0.25 / 2.0 (evoview's AC1 emissive gain over its LED gain) drew
/// ks_ford_mustang_2015's dials and ks_mazda_miata_ecu_pro's numerals
/// 1.5..2x AC1's brightness; half that matches (0,3,0 -> 0.19; stock
/// ks_mazda_mx5_na's dial LEDs run at 0.05, its telltale at 0.3).
const BACKLIGHT_LED: f32 = 0.0625;

fn instance(led: usize, value: f32, colour: [f32; 3], blink: Option<f32>, intensity: f32) -> Msg {
    let mut m = Msg::default();
    if led != 0 {
        m.set_varint(1, led as u64);
    }
    if value != 0.0 {
        m.set_f32(2, value);
    }
    match blink {
        Some(t) => {
            m.set_f32(6, t);
            m.set_f32(7, intensity);
            m.set_f32(8, t);
        }
        None => {
            m.set_f32(6, 1.0);
            m.set_f32(7, intensity);
        }
    }
    m.push(20, Val::Msg(fx::vec_msg(&colour)));
    m.push(21, Val::Msg(Msg::default()));
    m
}

/// The `.carledsystem` from the donor's: every group emptied, ours filled.
pub fn led_system(tmpl: &Msg, p: &LedPlan) -> Msg {
    let lim = p.limiter.max(1000.0);
    let mut groups: BTreeMap<u32, Vec<Msg>> = BTreeMap::new();
    let mut done: HashSet<usize> = HashSet::default();
    // (segments sharing an index: one set of rules)
    for l in p.leds.iter().filter(|l| done.insert(l.index)) {
        match l.what {
            LedKind::Rpm(r, blink) => {
                // never past the limiter
                groups.entry(1).or_default().push(instance(l.index, r.min(lim * 0.995), l.colour, None, 1.0));
                for &(x, c) in &l.extra {
                    groups.entry(1).or_default().push(instance(l.index, x.min(lim * 0.995), c, None, 1.0));
                }
                if let Some(hz) = blink {
                    // in the colour of the last rule on by then
                    let at = p.blink_rpm.unwrap_or(lim);
                    let c = l.extra.iter().filter(|e| e.0 <= at).last().map_or(l.colour, |e| e.1);
                    groups.entry(3).or_default().push(instance(l.index, 0.0, c, Some(0.5 / hz.max(1.0)), 1.0));
                }
            }
            LedKind::Fuel(lt) => groups.entry(4).or_default().push(instance(l.index, lt, l.colour, None, 1.0)),
            // the main light stages 2 and 3 (low / high beam; stage 1 is
            // the switch's off position: stock ks_mazda_mx5_na lights its
            // dial and headlamp telltale LEDs in stages 2 and 3 only)
            LedKind::Lights(v, _, day) => {
                if day > 0.0 {
                    groups.entry(LIGHT_STAGES).or_default().push(instance(l.index, 0.0, l.colour, None, day));
                }
                for st in [1, 2] {
                    groups.entry(LIGHT_STAGES + 1000 * st).or_default().push(instance(l.index, 0.0, l.colour, None, v));
                }
            }
            LedKind::Screen => {
                for (st, v) in [(0, 1.0), (1, SCREEN_DIMMED), (2, SCREEN_DIMMED)] {
                    groups.entry(LIGHT_STAGES + 1000 * st).or_default().push(instance(l.index, 0.0, l.colour, None, v));
                }
            }
            LedKind::Groups(ref g) => {
                for &(f, v, c) in g {
                    groups.entry(f).or_default().push(instance(l.index, v, c, None, 1.0));
                }
            }
        }
    }
    let lim = p.blink_rpm.map_or(lim, |b| b.min(lim));
    let mut out = Msg::default();
    let mut limiter_done = false;
    let mut seen: BTreeMap<u32, u32> = BTreeMap::new();
    for f in &tmpl.fields {
        match (&f.val, f.num) {
            // the limiter (varint); the trailing fixed32 f33 is kept below
            (Val::Varint(_), 33) => {
                out.set_varint(33, lim.round() as u64);
                limiter_done = true;
            }
            (Val::F32(_), 33) | (_, 35) => out.fields.push(f.clone()),
            (Val::Bytes(_), n) | (Val::Msg(_), n) => {
                let mut g = Msg::default();
                // repeated groups (light stages, gearbox, performances) keep
                // their count; ours go to their stage
                let occ = seen.entry(n).or_insert(0);
                let key = n + 1000 * *occ;
                *occ += 1;
                if let Some(v) = groups.remove(&key) {
                    for i in v {
                        g.push(1, Val::Msg(i));
                    }
                }
                out.fields.push(Field { num: n, val: Val::Msg(g) });
            }
            _ => out.fields.push(f.clone()),
        }
    }
    for (key, v) in groups {
        let n = key % 1000;
        // a stage the template lacks: empty stages before it
        for _ in seen.get(&n).copied().unwrap_or(0)..key / 1000 {
            let at = out.fields.iter().position(|x| x.num == 35).unwrap_or(out.fields.len());
            out.fields.insert(at, Field { num: n, val: Val::Msg(Msg::default()) });
            *seen.entry(n).or_insert(0) += 1;
        }
        *seen.entry(n).or_insert(0) += 1;
        let mut g = Msg::default();
        for i in v {
            g.push(1, Val::Msg(i));
        }
        let at = out.fields.iter().position(|x| x.num == 35).unwrap_or(out.fields.len());
        out.fields.insert(at, Field { num: n, val: Val::Msg(g) });
    }
    if !limiter_done {
        let at = out.fields.iter().position(|x| x.num == 35).unwrap_or(out.fields.len());
        out.fields.insert(at, Field { num: 33, val: Val::Varint(lim.round() as u64) });
    }
    out
}

/// After the body: LED materials (VehicleLed, one uniform LedMask each),
/// the LED system, the actor's LED batches.
/// The car's black LED base map (written once).
fn black(files: &mut Files, base: &str) -> String {
    let w = format!("{base}\\texture\\leds\\led_black.texture");
    if files.get(&w).is_none() {
        fx::uniform_texture(files, &w, [0, 0, 0, 255], true);
    }
    w
}

/// The car's flat LED normal map (written once).
fn flat_normal(files: &mut Files, base: &str) -> String {
    let w = format!("{base}\\texture\\leds\\led_flat_nm.texture");
    if files.get(&w).is_none() {
        let img = crate::io::texture::Image { w: 8, h: 8, px: [128u8, 128, 255, 255].repeat(64) };
        let e = crate::io::texture::encode(&img, crate::io::texture::Fmt::Bc6h, false, "led_flat_nm");
        files.put(&w, e.header);
        files.put(&format!("{w}mips"), e.mips);
    }
    w
}

/// An LED that shows its AC1 picture while off (a dial, a painted dome): the
/// picture has the part's light in it (`materials::pbr`'s tint), and the
/// stock strip's metal reflector (metalness 0.6), its occlusion and its grey
/// base colour would darken it once more. The stock gauges on this shader:
/// metalness 0, occlusion 0.9 to 1.
fn painted(m: &mut Msg) {
    set_prop(m, "Base_Metalness", &[0.0]);
    set_prop(m, "Base_AmbientOcclusion", &[1.0]);
    set_prop(m, "Base_Basecolor", &[1.0; 4]);
}

/// The template `t` is a child of the common INT_LEDS_RACING_1: what an LED
/// does not flag as its own is the parent's (without the flags every LED showed
/// the parent's strip mask and textures, and a dial was metal). The render state
/// is the parent's in any case, and that strip is opaque: a cut-out LED has no
/// parent, as 82 of the 105 stock ones (nohesi_bmw_e90's dials were solid discs,
/// bati_fd3s_rx7's a black sheet over its white ones).
fn settle(m: &mut Msg, t: &Msg) {
    if m.varint(2).unwrap_or(0) != t.varint(2).unwrap_or(0) {
        crate::io::material::orphan(m);
    } else {
        crate::io::material::own_changes(m, t);
    }
}

/// A cabin material that glows (`lit`, UberVehicleInteriorMaterial) on the LED
/// shader, the template `t`: that shader's light goes down with the sun, as the
/// display pages' does, the cabin's stays. Both are the same stack of layers.
/// `mean`: the light of its picture over its own surface. None: it does not glow.
fn screen(lit: &Msg, t: &Msg, mean: f32) -> Option<Msg> {
    let on = |n: &str| get_prop(lit, n, 1).is_some_and(|v| v[0] > 0.5);
    let glow = get_prop(lit, "Base_EmissiveIntensity", 1).map_or(0.0, |v| v[0]);
    let masks = on("Base_EmissiveIsBaseColorAndEmissiveMapMasks");
    if lit.str(1).as_deref() != Some("UberVehicleInteriorMaterial") || glow <= 0.0 || !(masks || on("Base_HasEmissiveMap")) {
        return None;
    }
    let mut m = t.clone();
    for (field, own) in [(4, lit.subs(4)), (5, lit.subs(5))] {
        let has: HashSet<String> = m.subs(field).iter().filter_map(|s| s.str(1)).collect();
        let own: HashMap<String, Msg> = own.into_iter().filter_map(|s| Some((s.str(1)?, s))).filter(|(n, _)| has.contains(n)).collect();
        for i in m.idx(field) {
            let name = match &m.fields[i].val {
                Val::Bytes(b) => Msg::parse(b).ok().and_then(|s| s.str(1)),
                Val::Msg(s) => s.str(1),
                _ => None,
            };
            if let Some(s) = name.and_then(|n| own.get(&n)) {
                m.fields[i].val = Val::Msg(s.clone());
            }
        }
    }
    if masks {
        let map = get_slot(lit, "Base_BaseColorMap").unwrap_or_default();
        set_slot(&mut m, "Base_EmissiveMap", &map);
        set_prop(&mut m, "Base_HasEmissiveMap", &[1.0]);
        set_prop(&mut m, "Base_EmissiveIsBaseColorAndEmissiveMapMasks", &[0.0]);
        // (its light's colour counts with a map and the Modulation flag, or not at all)
        if !(on("Base_HasEmissiveMap") && on("Modulation_BaseEmissive")) {
            set_prop(&mut m, "Base_EmissiveColor", &[1.0, 1.0, 1.0, 0.0]);
        }
    }
    set_prop(&mut m, "Base_EmissiveIntensity", &[glow * SCREEN * (SCREEN_MEAN / mean.max(1e-3)).clamp(0.5, 1.0)]);
    for n in [2, 9, 10] {
        m.remove(n);
    }
    crate::car::materials::sync_blend(&mut m);
    Some(m)
}

/// The mean light (linear, brightest channel, times its alpha where it cuts out)
/// of the picture AC1 lights, over the meshes of a section.
fn picture_light(tex: &crate::car::materials::Tex, k: &Kn5, s: &crate::car::body::Sec, insts: &[Inst], skin: Option<&std::path::Path>) -> f32 {
    let Some(m) = k.materials.get(s.material) else { return 0.0 };
    let Some((img, _, _)) = m.texture(LIT_PICTURE).or(m.texture("txDiffuse")).and_then(|t| tex.image(t, skin)) else { return 0.0 };
    let cut = crate::car::materials::cuts_out(m, 0.0);
    let (mut sum, mut all) = (0f64, 0f64);
    for (c, a) in crate::car::faint::surface(s.parts.iter().map(|(i, _)| &insts[*i]), &img) {
        sum += srgb_to_lin(c[0].max(c[1]).max(c[2])) as f64 * if cut { c[3] as f64 / 255.0 } else { 1.0 } * a;
        all += a;
    }
    if all > 0.0 { (sum / all) as f32 } else { 0.0 }
}

/// Whether a dash backlight names a picture that is missing or that cannot be
/// read: lit without it, a dial is a glowing disc (mby_mercedes_190e_evolution_ii
/// at night, its dials a .bmp that was not read then).
fn lost_picture(what: &LedKind, named: Option<&str>, read: bool) -> bool {
    matches!(what, LedKind::Lights(..)) && !read && named.is_some_and(|t| !t.is_empty() && !t.eq_ignore_ascii_case(crate::car::materials::NO_PICTURE))
}

pub fn write(files: &mut Files, id: &str, plan: &Plan, insts: &[Inst], lp: &LedPlan, written: &[(String, Kind, usize, bool, String)], k: &Kn5, skin: Option<&std::path::Path>) -> Result<Vec<String>> {
    let base = format!("content\\cars\\{id}");
    let mut notes = Vec::new();
    let mut batches = Vec::new();
    let mut tex_of = crate::car::materials::Tex::new(k, id);
    let mut faint = 0;
    for s in plan.sections.iter().filter(|s| s.kind == Kind::Led) {
        let Some(led) = s.parts.iter().find_map(|(ii, _)| lp.leds.iter().find(|l| l.node == insts[*ii].node.to_lowercase())) else { continue };
        let Some((_, _, _, _, mat)) = written.iter().find(|w| w.0 == s.name) else { continue };
        let generic = files.get(mat).and_then(|b| Msg::parse(b).ok()).unwrap_or_default();
        let Some(mut m) = lp.template.clone() else {
            notes.push("leds: the donor has no INT_LED material - LEDs left generic".into());
            break;
        };
        let ac1_tex = s.parts.iter().find_map(|(ii, _)| lp.tex_of.get(&insts[*ii].node.to_lowercase()).cloned());
        // (AC1's stand-in picture is no texture: AC1 lights such parts with
        // 0.04..0.06, black until on, and the material stage's least cabin
        // light made the G87's shift lights rows of grey dots)
        let tex = get_slot(&generic, "Base_BaseColorMap").filter(|_| !ac1_tex.as_ref().is_some_and(|t| t.eq_ignore_ascii_case(crate::car::materials::NO_PICTURE)));
        let lost = lost_picture(&led.what, ac1_tex.as_deref(), tex.is_some());
        if lost {
            notes.push(format!("leds: {} stays dark, its picture {} cannot be read", led.node, ac1_tex.as_deref().unwrap_or("")));
        }
        for slot in ["RoughnessMap", "txRoughness"] {
            set_slot(&mut m, slot, "");
        }
        // a flat normal map of our own: an empty slot falls back to the
        // parent's INT_LEDS_NM (a bump per strip LED), which shaded
        // ks_ferrari_sf70h's domes dark but for a crescent
        set_slot(&mut m, "Base_NormalMap", &flat_normal(files, &base));
        set_prop(&mut m, "Base_HasNormalMap", &[0.0]);
        // first method: the texture is the off look, its luminance the
        // emission (the LED colour tints it); second method: dark until on,
        // then the texture itself
        // (a backlight glows in its colour map, not the LED luminance)
        let lum = ac1_tex.as_ref().filter(|_| !led.hidden && !matches!(led.what, LedKind::Lights(_, false, _)))
            .and_then(|t| lp.lum.iter().position(|(n, _)| n.eq_ignore_ascii_case(t)));
        let dark = s.parts.iter().all(|(ii, _)| lp.dark_off.contains(&insts[*ii].node.to_lowercase()));
        match &tex {
            Some(t) if led.hidden => {
                // black, not empty: an empty slot falls back to the parent's
                // LED texture
                set_slot(&mut m, "Base_BaseColorMap", &black(files, &base));
                set_prop(&mut m, "Base_HasBaseColorMap", &[0.0]);
                set_prop(&mut m, "Base_Basecolor", &[0.0, 0.0, 0.0, 1.0]);
                set_slot(&mut m, "Base_EmissiveMap", t);
                set_prop(&mut m, "Base_HasEmissiveMap", &[1.0]);
            }
            Some(t) => {
                set_slot(&mut m, "Base_BaseColorMap", t);
                let e = match lum {
                    Some(li) => {
                        let w = format!("{base}\\texture\\leds\\lum_{li:02}.texture");
                        if files.get(&w).is_none() {
                            let enc = crate::io::texture::encode(&lp.lum[li].1, crate::io::texture::Fmt::Bc7, true, w.rsplit('\\').next().unwrap_or(&w));
                            files.put(&w, enc.header);
                            files.put(&format!("{w}mips"), enc.mips);
                        }
                        w
                    }
                    None => t.clone(),
                };
                set_slot(&mut m, "Base_EmissiveMap", &e);
                set_prop(&mut m, "Base_HasBaseColorMap", &[1.0]);
                set_prop(&mut m, "Base_HasEmissiveMap", &[1.0]);
                // the AC1 texture is a plain painted dome, not the stock
                // LED's metal reflector
                painted(&mut m);
                // a dial is read by day too (`dial_gain`)
                if let Some((m0, (g, lit))) = k.materials.get(s.material).zip(s.parts.iter().find_map(|(ii, _)| lp.dials.get(&insts[*ii].node.to_lowercase()))) {
                    let from = skin.and_then(|p| Some((p.file_name()?.to_str()?, p)));
                    if let Some((p, _)) = tex_of.albedo(files, m0, from, crate::car::materials::Tone::raised(*g), None) {
                        set_slot(&mut m, "Base_BaseColorMap", &p);
                        if *lit {
                            set_slot(&mut m, "Base_EmissiveMap", &p);
                        }
                    }
                }
                if dark {
                    // unlit in AC1: its emission only
                    set_slot(&mut m, "Base_BaseColorMap", &black(files, &base));
                    set_prop(&mut m, "Base_HasBaseColorMap", &[0.0]);
                    set_prop(&mut m, "Base_Basecolor", &[0.0, 0.0, 0.0, 1.0]);
                }
            }
            None => {
                set_slot(&mut m, "Base_BaseColorMap", &black(files, &base));
                set_prop(&mut m, "Base_HasBaseColorMap", &[0.0]);
                set_prop(&mut m, "Base_Basecolor", &[0.0, 0.0, 0.0, 1.0]);
                let w = format!("{base}\\texture\\leds\\led_white.texture");
                if files.get(&w).is_none() {
                    fx::uniform_texture(files, &w, [255, 255, 255, 255], false);
                }
                // a backlit part without a texture keeps its plain look
                // while off: white x its cabin tint (ks_mazda_miata_ecu_pro's
                // white needles, on int_white / NULL.dds, went black by day)
                if let Some(&c) = lp.plain.get(&led.node) {
                    // (no map: the game would take it for the colour)
                    painted(&mut m);
                    set_prop(&mut m, "Base_Basecolor", &[c, c, c, 1.0]);
                }
                let w = if lost { black(files, &base) } else { w };
                set_slot(&mut m, "Base_EmissiveMap", &w);
                set_prop(&mut m, "Base_HasEmissiveMap", &[1.0]);
            }
        }
        // (only what its own lit picture shows; one that is a mask per channel is
        // left out: mby_mercedes_190e_evolution_ii's dials glow whole in red, as
        // in the game's photos that were chosen. AC1 lights red marks, yellow
        // numerals and a blue sign, fdd88b3)
        let masks = s.parts.iter().any(|(ii, _)| lp.channels.contains(&insts[*ii].node.to_lowercase()));
        if let Some(lit) = k.materials.get(s.material).filter(|_| !masks).and_then(|m| lit_picture(files, &tex_of, m, skin, &base)) {
            let lit = if lit.is_empty() { black(files, &base) } else { lit };
            set_slot(&mut m, "Base_EmissiveMap", &lit);
        }
        // an alpha-cut LED keeps the cut-out the material stage gave it
        // (bmw_m3_gt2's shift lights: a quad each over its LCD atlas's
        // round dots; without it every quad was a black square)
        let whole = s.parts.iter().any(|(ii, _)| lp.whole.contains(&insts[*ii].node.to_lowercase()));
        if !whole && get_prop(&generic, "Base_HasOpacityMap", 1).is_some_and(|v| v[0] > 0.5) {
            if let Some(op) = get_slot(&generic, "Base_OpacityMap").filter(|s| !s.is_empty()) {
                set_slot(&mut m, "Base_OpacityMap", &op);
                set_prop(&mut m, "Base_HasOpacityMap", &[1.0]);
                if let Some(b) = get_prop(&generic, "blendMode", 1) {
                    set_prop(&mut m, "blendMode", &b);
                    // and the blend state that goes with it (stock VehicleLed
                    // cut-outs: f2 1 with blendMode 2)
                    crate::car::materials::sync_blend(&mut m);
                }
            }
        }
        // print AC1 hardly draws, or too fine for the mip levels
        let light = s.parts.iter().filter_map(|(ii, _)| lp.light.get(&insts[*ii].node.to_lowercase())).copied().fold(0.0, f32::max);
        if let Some((img, p)) = tex.as_ref().filter(|_| !whole).and_then(|_| crate::car::faint::section(&tex_of, k, s, insts, &m, skin, light)) {
            let maps = crate::car::faint::write(files, &format!("{base}\\texture\\leds\\{}_print", s.name.to_lowercase()), &img, p, light, crate::car::faint::tint(k, s), lum.is_some(), tex_of.most_colour());
            crate::car::faint::apply(&mut m, &maps, !led.hidden && !dark);
            faint += 1;
        }
        set_slot(&mut m, "LedMask", &led_mask(files, &base, led.index));
        for k in 1..=MOST {
            set_prop(&mut m, &format!("ColorLed{k:02}"), &[1.0, 1.0, 1.0, 0.0]);
        }
        if let Some(t) = &lp.template {
            settle(&mut m, t);
        }
        files.put(mat, m.encode());
        batches.push(s.name.clone());
    }
    // the parts that glow at all times
    let mut lp = lp.clone();
    let index = lp.leds.iter().map(|l| l.index + 1).max().unwrap_or(0);
    let mut screens = 0;
    for s in plan.sections.iter().filter(|s| s.interior && s.kind != Kind::Led && index < MOST) {
        let Some((_, _, _, _, mat)) = written.iter().find(|w| w.0 == s.name) else { continue };
        let (Some(t), Some(lit)) = (&lp.template, files.get(mat).and_then(|b| Msg::parse(b).ok())) else { continue };
        let Some(mut m) = screen(&lit, t, picture_light(&tex_of, k, s, insts, skin)) else { continue };
        match k.materials.get(s.material).and_then(|m| lit_picture(files, &tex_of, m, skin, &base)) {
            Some(p) if p.is_empty() => {
                let mut lit = lit;
                set_prop(&mut lit, "Base_EmissiveIntensity", &[0.0]);
                files.put(mat, lit.encode());
                continue;
            }
            Some(p) => set_slot(&mut m, "Base_EmissiveMap", &p),
            None => {}
        }
        if get_prop(&m, "Base_HasNormalMap", 1).is_some_and(|v| v[0] < 0.5) {
            set_slot(&mut m, "Base_NormalMap", &flat_normal(files, &base));
        }
        set_slot(&mut m, "LedMask", &led_mask(files, &base, index));
        for k in 1..=MOST {
            set_prop(&mut m, &format!("ColorLed{k:02}"), &[1.0, 1.0, 1.0, 0.0]);
        }
        settle(&mut m, t);
        files.put(mat, m.encode());
        batches.push(s.name.clone());
        screens += 1;
    }
    if screens > 0 {
        lp.leds.push(Led { index, node: String::new(), what: LedKind::Screen, colour: [1.0; 3], hidden: false, extra: Vec::new() });
        notes.push(format!("leds: {screens} part(s) of the cabin that glow at all times on LED {}", index + 1));
    }
    let lp = &lp;
    if faint > 0 {
        notes.push(format!("leds: {faint} LED(s) that AC1 hardly draws or whose print is fine, cut by their light"));
    }
    let ap = format!("{base}\\{id}.actor");
    let Some(mut actor) = files.get(&ap).and_then(|b| Msg::parse(b).ok()) else { return Ok(notes) };
    let car = actor.msg_mut(103)?;
    let path = car.str(102).unwrap_or_else(|| format!("{base}\\instruments\\{id}.carledsystem"));
    let tmpl = files.get(&path).and_then(|b| Msg::parse(b).ok()).unwrap_or_default();
    files.put(&path, led_system(&tmpl, lp).encode());
    car.set_str(102, &path);
    // LED batches: our LED sections (the clean-up emptied the donor's)
    {
        let lb = car.msg_mut(26)?;
        lb.remove(1);
        let rest: Vec<Field> = lb.fields.drain(..).collect();
        for b in &batches {
            lb.push(1, Val::Bytes(b.as_bytes().to_vec()));
        }
        lb.fields.extend(rest);
    }
    files.put(&ap, actor.encode());
    notes.push(format!("leds: {} LED material(s), LED system with {} rule(s), limiter {:.0}", batches.len(),
        lp.leds.iter().map(|l| match &l.what { LedKind::Rpm(_, Some(_)) | LedKind::Lights(..) => 2, LedKind::Screen => 3, LedKind::Groups(g) => g.len(), _ => 1 }).sum::<usize>(), lp.limiter));
    Ok(notes)
}

/// The car's LedMask of LED `index`, one value all over.
fn led_mask(files: &mut Files, base: &str, index: usize) -> String {
    let v = mask_value(index);
    let p = format!("{base}\\texture\\leds\\led_mask_{:02}.texture", index + 1);
    fx::uniform_texture(files, &p, [v, v, v, 255], false);
    p
}

/// The LedMask red (of 255) that picks LED `index` (0-based). VehicleLed
/// takes the first k (1-based) whose band top 0.03 + 0.04 (k - 1) the red
/// is below; the stock 10 x (k - 1) drifts below its band from k = 14
/// (130 / 255 = 0.5098 < 0.51 read as LED 13: ks_glickenhaus_scg003's
/// STEER_LED_0, LED 14, lit with LED 13's green), so the middle of the
/// band instead, 0.01 + 0.04 x index (LED 26's band runs past 1.0: 253).
fn mask_value(index: usize) -> u8 {
    if index == 0 {
        return 0;
    }
    (255.0 * (0.01 + 0.04 * index as f64)).round().min(253.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mask_value_reads_back_as_its_led() {
        for i in 0..26 {
            let m = mask_value(i) as f64 / 255.0;
            let k = (1..=26).find(|k| m < 0.03 + 0.04 * (*k as f64 - 1.0)).unwrap();
            assert_eq!(k - 1, i, "index {i} mask {}", mask_value(i));
        }
    }

    #[test]
    fn no_leds_empties_every_group() {
        let mut t = Msg::default();
        let mut g = Msg::default();
        g.push(1, Val::Msg(instance(3, 4200.0, [0.0, 1.0, 0.0], None, 1.0)));
        t.push(1, Val::Msg(g));
        t.push(19, Val::Msg(Msg::default()));
        t.push(19, Val::Msg(Msg::default()));
        t.set_varint(33, 6000);
        t.push(35, Val::Bytes(vec![0, 0, 0x48, 0x42]));
        t.push(33, Val::F32(2.0f32.to_le_bytes()));
        let p = LedPlan { limiter: 7200.0, ..Default::default() };
        let m = led_system(&t, &p);
        assert!(m.sub(1).unwrap().subs(1).is_empty());
        assert_eq!(m.subs(19).len(), 2);
        assert_eq!(m.varint(33), Some(7200));
        assert!(matches!(m.fields.last().unwrap().val, Val::F32(_)));
    }

    #[test]
    fn shift_lights_stay_below_the_limiter() {
        let p = LedPlan { limiter: 7000.0, leds: vec![Led { index: 0, node: "a".into(), what: LedKind::Rpm(7500.0, Some(8.0)), colour: [1.0, 0.0, 0.0], hidden: false, extra: Vec::new() }], ..Default::default() };
        let m = led_system(&Msg::default(), &p);
        let r = m.sub(1).unwrap().subs(1)[0].f32(2).unwrap();
        assert!(r < 7000.0);
        assert_eq!(m.sub(3).unwrap().subs(1).len(), 1);
    }

    #[test]
    fn segments_sharing_a_light_give_one_rule() {
        let seg = |i: usize, n: &str, r: f32| Led { index: i, node: n.into(), what: LedKind::Rpm(r, None), colour: [1.0; 3], hidden: true, extra: Vec::new() };
        let p = LedPlan { limiter: 9000.0, leds: vec![seg(0, "rpm_0", 1500.0), seg(0, "rpm_1", 1700.0), seg(1, "rpm_2", 1900.0)], ..Default::default() };
        let m = led_system(&Msg::default(), &p);
        assert_eq!(m.sub(1).unwrap().subs(1).len(), 2);
    }

    #[test]
    fn an_overlay_rule_follows_the_led_own() {
        let led = Led { index: 2, node: "rpm_led_2".into(), what: LedKind::Rpm(5250.0, Some(5.0)), colour: [0.0, 1.0, 0.0], hidden: false,
            extra: vec![(6750.0, [1.0, 0.0, 0.0])] };
        let p = LedPlan { limiter: 8000.0, blink_rpm: Some(6900.0), leds: vec![led], ..Default::default() };
        let m = led_system(&Msg::default(), &p);
        let g1 = m.sub(1).unwrap().subs(1);
        assert_eq!(g1.len(), 2);
        assert_eq!((g1[0].f32(2), g1[1].f32(2)), (Some(5250.0), Some(6750.0)));
        // the blink past 6900 rpm shows the overlay's red, not the LED's green
        let b = m.sub(3).unwrap().subs(1)[0].sub(20).unwrap();
        assert_eq!((b.f32(1), b.f32(2)), (Some(1.0), None));
    }

    #[test]
    fn a_dial_without_its_picture_stays_dark() {
        let dial = LedKind::Lights(1.0, false, 0.0);
        assert!(lost_picture(&dial, Some("dials.bmp"), false));
        assert!(!lost_picture(&dial, Some("dials.bmp"), true));
        // (a plain white part, and a shift light, light up without one)
        assert!(!lost_picture(&dial, Some("NULL.dds"), false) && !lost_picture(&dial, None, false));
        assert!(!lost_picture(&LedKind::Rpm(7000.0, None), Some("led.bmp"), false));
    }

    #[test]
    fn a_dial_is_as_bright_as_its_picture() {
        // a backlit dial on ks_mazda_mx5_nd_cup's INT_LED, a child of the
        // common LED strip: metal 0.6, ambient occlusion 0.6, a base colour
        // of 0.58
        let mut t = Msg::default();
        set_prop(&mut t, "Base_Metalness", &[0.6]);
        set_prop(&mut t, "Base_AmbientOcclusion", &[0.6]);
        set_prop(&mut t, "Base_Basecolor", &[0.5767, 0.5767, 0.5767, 0.0]);
        let mut m = t.clone();
        painted(&mut m);
        crate::io::material::own_changes(&mut m, &t);
        let own: Vec<String> = m.subs(21).iter().map(|s| s.str(1).unwrap()).collect();
        for (n, k, v) in [("Base_Metalness", 1, 0.0), ("Base_AmbientOcclusion", 1, 1.0), ("Base_Basecolor", 4, 1.0)] {
            assert!(own.iter().any(|o| o == n) && get_prop(&m, n, k).unwrap()[0] == v, "{n}");
        }
    }

    #[test]
    fn a_dial_is_lifted_a_lit_strip_is_not() {
        let face = |print: [u8; 4], dark: [u8; 4], share: f64| vec![(print, share), (dark, 1.0 - share)];
        // nohesi_mitsubishi_evo8's cluster: red numerals (0.51) at half AC1's light
        let g = dial_gain(&face([188, 13, 13, 0], [4, 4, 4, 0], 0.08), false, 0.207, 0.5).unwrap();
        assert!((1.9..2.0).contains(&g), "{g}");
        // white print goes no further; a dial AC1 leaves dark a little; one it lights fully as it is
        assert_eq!(dial_gain(&face([255; 4], [0; 4], 0.1), true, 0.389, 0.67), Some(1.0));
        assert_eq!(dial_gain(&face([255; 4], [0; 4], 0.1), true, 0.02, 0.15).map(|g| (g * 100.0).round()), Some(20.0));
        assert_eq!(dial_gain(&face([255; 4], [0; 4], 0.1), true, 1.0, 1.0), None);
        // nohesi_bmw_x5m_f95's strip across the dash is lit all over
        assert_eq!(dial_gain(&face([255; 4], [250; 4], 0.5), false, 0.02, 0.15), None);
    }

    #[test]
    fn a_coloured_face_under_the_cut_is_drawn() {
        let dial = |print: [u8; 4], clear: [u8; 4]| whole_face(&[(print, 0.1), (clear, 0.9)]);
        // nohesi_nissan_gtr_r35_vlct's blue; nohesi_bmw_e90's white, a black one,
        // ks_nissan_370z's in the print's own colour, nohesi_kimera_evo37_kz's reddish grey
        assert!(dial([242, 225, 225, 255], [0, 59, 113, 0]));
        for (p, c) in [([246, 245, 245, 255], [201, 200, 199, 0]), ([255; 4], [0; 4]), ([245, 193, 193, 255], [249, 219, 218, 0]), ([227, 89, 60, 255], [154, 107, 101, 0])] {
            assert!(!dial(p, c), "{p:?} {c:?}");
        }
    }

    #[test]
    fn a_white_lit_dial_is_read_by_day() {
        // nohesi_mitsubishi_evo8's cluster; a red light, a dial AC1 hardly lights
        assert_eq!(by_day(0.125, [1.0; 3], 0.15, 0.15), 0.1);
        assert_eq!(by_day(0.05, [1.0; 3], 0.15, 0.15), 0.05);
        assert_eq!(by_day(1.0, [1.0, 0.9, 0.7], 0.4, 0.35), 0.1);
        assert_eq!(by_day(0.5, [1.0, 0.1, 0.0], 0.4, 0.35), 0.0);
        assert_eq!(by_day(0.5, [1.0; 3], 0.1, 0.05), 0.0);
        let led = |day| Led { index: 1, node: "dial".into(), what: LedKind::Lights(0.2, false, day), colour: [1.0; 3], hidden: false, extra: Vec::new() };
        let rules = |day| led_system(&Msg::default(), &LedPlan { limiter: 7000.0, leds: vec![led(day)], ..Default::default() }).subs(19).iter().map(|g| g.subs(1).first().and_then(|i| i.f32(7))).collect::<Vec<_>>();
        assert_eq!(rules(0.1), [Some(0.1), Some(0.2), Some(0.2)]);
        assert_eq!(rules(0.0), [None, Some(0.2), Some(0.2)]);
    }

    #[test]
    fn a_screen_glows_as_the_display_pages_do() {
        let mut t = Msg::default();
        t.set_str(1, "VehicleLed");
        t.set_str(20, "INT_LEDS_RACING_1.material");
        for n in ["blendMode", "Base_HasEmissiveMap", "Base_EmissiveIntensity", "Base_Roughness", "Base_Metalness"] {
            set_prop(&mut t, n, &[0.0]);
        }
        set_slot(&mut t, "Base_BaseColorMap", "");
        set_slot(&mut t, "Base_EmissiveMap", "");
        let mut lit = Msg::default();
        lit.set_str(1, "UberVehicleInteriorMaterial");
        set_prop(&mut lit, "Base_EmissiveIsBaseColorAndEmissiveMapMasks", &[1.0]);
        set_prop(&mut lit, "Base_EmissiveIntensity", &[0.84]);
        set_prop(&mut lit, "Base_Roughness", &[0.3]);
        set_prop(&mut lit, "OnlyInTheCabin", &[1.0]);
        set_slot(&mut lit, "Base_BaseColorMap", "phone");
        let get = |m: &Msg, n: &str| get_prop(m, n, 1).map(|v| v[0]);
        let m = screen(&lit, &t, 0.05).unwrap();
        assert_eq!((m.str(1).as_deref(), get_slot(&m, "Base_EmissiveMap").as_deref()), (Some("VehicleLed"), Some("phone")));
        // as white on a stock page
        assert!((get(&m, "Base_EmissiveIntensity").unwrap() - 0.504).abs() < 1e-3);
        assert_eq!((get(&m, "Base_Roughness"), get(&m, "OnlyInTheCabin")), (Some(0.3), None));
        // a bright one less, half at most; one that does not glow stays as it is
        assert!((get(&screen(&lit, &t, 0.4).unwrap(), "Base_EmissiveIntensity").unwrap() - 0.277).abs() < 1e-3);
        assert!((get(&screen(&lit, &t, 1.0).unwrap(), "Base_EmissiveIntensity").unwrap() - 0.252).abs() < 1e-3);
        set_prop(&mut lit, "Base_EmissiveIntensity", &[0.0]);
        assert!(screen(&lit, &t, 0.05).is_none());
        // it is lit with the lamps off too, less with them on
        let led = Led { index: 0, node: String::new(), what: LedKind::Screen, colour: [1.0; 3], hidden: false, extra: Vec::new() };
        let s = led_system(&Msg::default(), &LedPlan { limiter: 7000.0, leds: vec![led], ..Default::default() });
        assert_eq!(s.subs(19).iter().map(|g| g.subs(1)[0].f32(7).unwrap()).collect::<Vec<_>>(), [1.0, SCREEN_DIMMED, SCREEN_DIMMED]);
    }

    #[test]
    fn a_cut_out_led_has_no_opaque_parent() {
        let mut t = Msg::default();
        t.set_str(20, "INT_LEDS_RACING_1.material");
        set_prop(&mut t, "blendMode", &[0.0]);
        let (mut solid, mut cut) = (t.clone(), t.clone());
        set_prop(&mut cut, "blendMode", &[2.0]);
        crate::car::materials::sync_blend(&mut cut);
        for m in [&mut solid, &mut cut] {
            set_prop(m, "Base_Metalness", &[1.0]);
            settle(m, &t);
        }
        assert!(solid.str(20).is_some() && solid.subs(21).len() == 1);
        assert!(cut.str(20).is_none() && cut.subs(21).is_empty() && cut.varint(2) == Some(1));
    }

    #[test]
    fn high_beam_goes_to_the_third_light_stage() {
        let mut t = Msg::default();
        for _ in 0..4 {
            t.push(19, Val::Msg(Msg::default()));
        }
        t.push(35, Val::Bytes(vec![0, 0, 0x48, 0x42]));
        let led = Led { index: 4, node: "hb".into(), what: LedKind::Groups(vec![(2019, 0.0, [0.0, 0.3, 1.0])]), colour: [0.0, 0.3, 1.0], hidden: false, extra: Vec::new() };
        let p = LedPlan { limiter: 7000.0, leds: vec![led], ..Default::default() };
        let m = led_system(&t, &p);
        let st = m.subs(19);
        assert_eq!(st.len(), 4);
        assert_eq!(st.iter().map(|s| s.subs(1).len()).collect::<Vec<_>>(), [0, 0, 1, 0]);
    }

    #[test]
    fn a_backlight_is_lit_in_the_low_and_high_beam_stages() {
        // stock ks_mazda_mx5_na: its dial LEDs are off in stage 1 (the
        // switch's off position), on in stages 2 and 3
        let mut t = Msg::default();
        for _ in 0..3 {
            t.push(19, Val::Msg(Msg::default()));
        }
        let led = Led { index: 6, node: "gauges_numbers".into(), what: LedKind::Lights(0.375, false, 0.0), colour: [0.0, 1.0, 0.0], hidden: false, extra: Vec::new() };
        let p = LedPlan { limiter: 7000.0, leds: vec![led], ..Default::default() };
        let m = led_system(&t, &p);
        let st = m.subs(19);
        assert_eq!(st.iter().map(|s| s.subs(1).len()).collect::<Vec<_>>(), [0, 1, 1]);
        let i = &st[1].subs(1)[0];
        assert_eq!(i.varint(1), Some(6));
    }

    #[test]
    fn lit_hue_is_the_products_ratio() {
        // ks_audi_r8_lms: EMISSIVE 150,20,0 on a blue INT_Leds texture
        // (the render's shoulder takes it on to AC1's yellow)
        let h = lit_hue([0.07, 0.27, 0.56], [150.0, 20.0, 0.0]);
        assert!(h[0] > 0.99 && (0.45..0.6).contains(&h[1]) && h[2] < 0.01, "{h:?}");
        // ks_ferrari_sf70h: 8,13,90 stays a saturated blue, dark or grey LED
        for m in [0.05, 0.25] {
            let b = lit_hue([m; 3], [8.0, 13.0, 90.0]);
            assert!(b[2] > 0.99 && b[0] < 0.1 && b[1] < 0.16, "{b:?}");
        }
        let g = lit_hue([0.07, 0.27, 0.56], [0.0, 66.0, 0.0]);
        assert_eq!(g, [0.0, 1.0, 0.0]);
    }
}
