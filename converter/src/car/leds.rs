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
use crate::io::material::{get_slot, set_prop, set_slot};
use crate::io::pb::{Field, Msg, Val};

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
    /// in the texture's luminance, as a first-method LED)
    Lights(f32, bool),
}

#[derive(Default)]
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
    /// LED nodes (lower case) whose AC1 material takes no light (ksDiffuse
    /// and ksAmbient 0, ks_bmw_m235i_racing's rpm_lights): black while off,
    /// their texture only lit
    pub dark_off: HashSet<String>,
    pub notes: Vec<String>,
}

fn srgb_lin(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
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
        [0, 1, 2].map(|c| srgb_lin(img.px[o + c] as f32 / 255.0))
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
        let l = [0, 1, 2].map(|i| srgb_lin(p[i] as f32 / 255.0));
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
        let tex = k.materials.get(i.material).and_then(|m| m.texture("txDiffuse")).map(String::from);
        (i.node.to_lowercase(), (i.cockpit || crate::car::geometry::in_cockpit_box(i, cb) || crate::car::geometry::in_cockpit_box(i, bars), tex))
    }).collect();
    // (CSP telltales: under COCKPIT_HR only - aw_nissan_silvia_specr_sp_alt's
    // root-level gauge icons are alpha-cut quads an LED draws as black squares)
    let strict: HashSet<String> = insts.iter().filter(|i| i.cockpit).map(|i| i.node.to_lowercase()).collect();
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
        if singles + segs.len() > 26 && !segs.is_empty() {
            let per = segs.len().div_ceil(26usize.saturating_sub(singles).max(1));
            for (i, n) in segs.iter().enumerate() {
                leader.insert(n.clone(), segs[i - i % per].clone());
            }
            want.sort_by_key(|w| series.contains(&w.0));
            p.notes.push(format!("leds: {} rpm series segment(s) share {} LED(s), {per} each", segs.len(), segs.len().div_ceil(per)));
        }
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
        if index >= 26 {
            p.notes.push("leds: more than 26 LEDs - the rest left out".into());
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
    let mut shared: Vec<([u32; 5], usize)> = Vec::new();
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
        let top = col[0].max(col[1]).max(col[2]) * BACKLIGHT_LED;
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
        let v = top.clamp(0.02, 1.0);
        let key = [hue[0], hue[1], hue[2], v, hot as u8 as f32].map(|x| (x * 1000.0).round() as u32);
        let index = match shared.iter().find(|s| s.0 == key) {
            Some(s) => s.1,
            None => {
                let i = p.leds.iter().map(|l| l.index + 1).max().unwrap_or(0);
                if i >= 26 {
                    p.notes.push(format!("leds: no LED left for the backlight {node} - lit with the ignition"));
                    continue;
                }
                shared.push((key, i));
                i
            }
        };
        hints.leds.insert(node.clone());
        hints.groups.insert(node.clone(), format!("led{index}"));
        hints.backlights.remove(&node);
        if let Some(t) = &tex {
            p.tex_of.insert(node.clone(), t.clone());
        }
        if tex.as_deref().map_or(true, |t| t.is_empty() || t.eq_ignore_ascii_case("null.dds")) {
            if let Some(m) = insts.iter().find(|i| i.node.to_lowercase() == node).and_then(|i| k.materials.get(i.material)) {
                let pr = |n: &str| crate::car::materials::prop(m, n);
                p.plain.insert(node.clone(), crate::car::materials::cabin_tint(pr("ksAmbient").unwrap_or(0.3), pr("ksDiffuse").unwrap_or(0.4)));
            }
        }
        p.leds.push(Led { index, node, what: LedKind::Lights(v, hot), colour: hue, hidden: false, extra: Vec::new() });
        n_bl += 1;
    }
    if n_bl > 0 {
        p.notes.push(format!("leds: {n_bl} dash backlight(s) on {} LED(s), lit with the headlamps", shared.len()));
    }
    p.notes.push(format!("leds: {} LED(s) ({} shift light(s)), limiter {:.0} rpm", p.leds.len(),
        p.leds.iter().filter(|l| matches!(l.what, LedKind::Rpm(..))).count(), p.limiter));
    p
}

/// CarLedSystemData's main light stages (repeated: one per switch stage).
const LIGHT_STAGES: u32 = 19;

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
            LedKind::Lights(v, _) => {
                for st in [1, 2] {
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

/// Flag texture slot `name` of a child material as its own (f22 {f1 name,
/// f2 1}), not the parent's (f20). Stock children do the same for the slots
/// they change (common_assets EXT_WINDOWS children: Rain_RSMask).
fn own_slot(m: &mut Msg, name: &str) {
    let mut o = Msg::default();
    o.set_str(1, name);
    o.set_varint(2, 1);
    let at = m.fields.iter().position(|f| f.num == 22 && match &f.val {
        Val::Msg(x) => x.str(1).as_deref() == Some(name),
        Val::Bytes(b) => Msg::parse(b).ok().and_then(|x| x.str(1)).as_deref() == Some(name),
        _ => false,
    });
    match at {
        Some(i) => m.fields[i].val = Val::Msg(o),
        None => m.push(22, Val::Msg(o)),
    }
}

pub fn write(files: &mut Files, id: &str, plan: &Plan, insts: &[Inst], lp: &LedPlan, written: &[(String, Kind, usize, bool, String)]) -> Result<Vec<String>> {
    let base = format!("content\\cars\\{id}");
    let mut notes = Vec::new();
    let mut batches = Vec::new();
    for s in plan.sections.iter().filter(|s| s.kind == Kind::Led) {
        let Some(led) = s.parts.iter().find_map(|(ii, _)| lp.leds.iter().find(|l| l.node == insts[*ii].node.to_lowercase())) else { continue };
        if std::env::var_os("ACECONV_LED_LOG").is_some() {
            let nodes: Vec<String> = s.parts.iter().map(|(ii, _)| insts[*ii].node.clone()).collect();
            notes.push(format!("leds: section {} -> led {} ({}) parts {:?}", s.name, led.index, led.node, nodes));
        }
        let Some((_, _, _, _, mat)) = written.iter().find(|w| w.0 == s.name) else { continue };
        let generic = files.get(mat).and_then(|b| Msg::parse(b).ok()).unwrap_or_default();
        let Some(mut m) = lp.template.clone() else {
            notes.push("leds: the donor has no INT_LED material - LEDs left generic".into());
            break;
        };
        let tex = get_slot(&generic, "Base_BaseColorMap");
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
        let ac1_tex = s.parts.iter().find_map(|(ii, _)| lp.tex_of.get(&insts[*ii].node.to_lowercase()).cloned());
        // (a backlight glows in its colour map, not the LED luminance)
        let lum = ac1_tex.as_ref().filter(|_| !led.hidden && !matches!(led.what, LedKind::Lights(_, false)))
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
                if dark {
                    // unlit in AC1: its emission only
                    set_slot(&mut m, "Base_BaseColorMap", &black(files, &base));
                    set_prop(&mut m, "Base_HasBaseColorMap", &[0.0]);
                    set_prop(&mut m, "Base_Basecolor", &[0.0, 0.0, 0.0, 1.0]);
                }
                // the AC1 texture is a plain painted dome, not the stock
                // LED's metal reflector (template metalness 0.6)
                set_prop(&mut m, "Base_Metalness", &[0.0]);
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
                    set_slot(&mut m, "Base_BaseColorMap", &w);
                    set_prop(&mut m, "Base_HasBaseColorMap", &[1.0]);
                    set_prop(&mut m, "Base_Basecolor", &[c, c, c, 1.0]);
                    set_prop(&mut m, "Base_Metalness", &[0.0]);
                }
                set_slot(&mut m, "Base_EmissiveMap", &w);
                set_prop(&mut m, "Base_HasEmissiveMap", &[1.0]);
            }
        }
        // the template is a child of the common INT_LEDS_RACING_1: a slot
        // it does not flag as overridden (f22) is the parent's, so without
        // the flags every LED showed the parent's strip mask and textures
        for slot in ["Base_BaseColorMap", "Base_EmissiveMap", "LedMask", "Base_NormalMap", "RoughnessMap", "txRoughness"] {
            own_slot(&mut m, slot);
        }
        // an alpha-cut LED keeps the cut-out the material stage gave it
        // (bmw_m3_gt2's shift lights: a quad each over its LCD atlas's
        // round dots; without it every quad was a black square)
        if crate::io::material::get_prop(&generic, "Base_HasOpacityMap", 1).is_some_and(|v| v[0] > 0.5) {
            if let Some(op) = get_slot(&generic, "Base_OpacityMap").filter(|s| !s.is_empty()) {
                set_slot(&mut m, "Base_OpacityMap", &op);
                set_prop(&mut m, "Base_HasOpacityMap", &[1.0]);
                if let Some(b) = crate::io::material::get_prop(&generic, "blendMode", 1) {
                    set_prop(&mut m, "blendMode", &b);
                    // and the blend state that goes with it (stock VehicleLed
                    // cut-outs: f2 1 with blendMode 2)
                    crate::car::materials::sync_blend(&mut m);
                }
                own_slot(&mut m, "Base_OpacityMap");
            }
        }
        let v = mask_value(led.index);
        let mp = format!("{base}\\texture\\leds\\led_mask_{:02}.texture", led.index + 1);
        fx::uniform_texture(files, &mp, [v, v, v, 255], false);
        set_slot(&mut m, "LedMask", &mp);
        for k in 1..=26 {
            set_prop(&mut m, &format!("ColorLed{k:02}"), &[1.0, 1.0, 1.0, 0.0]);
        }
        files.put(mat, m.encode());
        batches.push(s.name.clone());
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
        lp.leds.iter().map(|l| match &l.what { LedKind::Rpm(_, Some(_)) | LedKind::Lights(..) => 2, LedKind::Groups(g) => g.len(), _ => 1 }).sum::<usize>(), lp.limiter));
    Ok(notes)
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
    fn own_slot_flags_the_override() {
        let mut m = Msg::default();
        let mut o = Msg::default();
        o.set_str(1, "LedMask");
        o.set_varint(2, 0);
        m.push(22, Val::Msg(o));
        own_slot(&mut m, "LedMask");
        own_slot(&mut m, "Base_EmissiveMap");
        let m = Msg::parse(&m.encode()).unwrap();
        let fl: Vec<(String, u64)> = m.subs(22).iter().map(|s| (s.str(1).unwrap(), s.varint(2).unwrap_or(0))).collect();
        assert_eq!(fl, [("LedMask".to_string(), 1), ("Base_EmissiveMap".to_string(), 1)]);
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
        let led = Led { index: 6, node: "gauges_numbers".into(), what: LedKind::Lights(0.375, false), colour: [0.0, 1.0, 0.0], hidden: false, extra: Vec::new() };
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
