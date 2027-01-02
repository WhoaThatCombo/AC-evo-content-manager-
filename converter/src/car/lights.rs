//! Car lamps (requirements car-lights-leds-display.md): which AC1 meshes are
//! which lamp, their EVO lamp materials, the lighting system and the actor's
//! physical lights.
//!
//! # What the game wants (read off stock cars)
//!
//! - A lamp material (VehicleLight for reflectors / housings, VehicleGlass
//!   for lenses) carries two RGBA8 function masks. `FunctionMask1`: at the
//!   front R daylight, G low beam, B high beam; at the rear R tail, G brake,
//!   B rain-fog. `FunctionMask2`: R indicator, G reverse, B special (the
//!   game's lamp shader: mask 1's red times RearLightIntensity; measured on
//!   ks_mazda_mx5_na: its F_1 B is lit at the rear only on the right, where
//!   its only rain-fog lamp is, F_2 G only on the left rear, its reverse
//!   lamp, F_2 R on all four indicators; ks_bmw_m4_csl has them uncompressed
//!   as ours are). With R and B the other way round the tail lamps and the
//!   indicators of every converted car stayed dark.
//! - Front / rear and left / right come from the lamp vertices' colour
//!   stream (mesh f13) in 1/255 steps: R left, G right, B rear, A 1.
//!   Measured on mx5_na, ae86_sprinter_trueno and 992_gt3_rs: front-left
//!   lamp vertices (1, 0, 0, 1), front-right (0, 1, 0, 1), rear-left
//!   (1, 0, 1, 1), rear-right (0, 1, 1, 1), centre rear (1, 1, 1, 1).
//! - `.carlightingsystem` (CarLightingSystemData): one stage per switch
//!   position (stock: 3), each a list of sets {category, entries {function,
//!   reflector / glass / emitter intensity, blinker}}, plus a shared stage
//!   (brake, reverse, indicators, hazards, rain light) and named blinkers.
//! - The actor's physical lights (CarActorData.lights): lamps that throw
//!   light, at their position with the functions they project.
//!
//! # From AC1
//!
//! - `lights.ini` `[LIGHT_n]` (lit with the headlights) and `[BRAKE_n]`
//!   (lit when braking; an `OFF_COLOR` means it is also a tail lamp). A
//!   LIGHT mesh at the front is a low beam, at the rear a tail lamp, unless
//!   its name says indicator / reverse / fog / high beam: whole-word
//!   keywords measured on the AC1 install's lamp names (`name_func`,
//!   data/lamp_tokens.tsv by examples/dev/lampcorpus.rs). The corpus declares
//!   no daylight lamps (CSP has no such kind) and almost no fog lamps, so
//!   no name makes a DRL and none a fog lamp today.
//! - Vanilla AC1 has one headlight state: when no lamp is declared high
//!   beam, the low beams carry high beam too (game evidence); when only
//!   high beams are named, they carry low beam too.
//! - Fake light cones (FRONT_LIGHT_BEAM and the like) are AC1 effects and
//!   are left out of the car.
//! - Indicators, hazards, high beam, reverse and extra brake lamps from the
//!   car's Custom Shaders Patch config: `[EMISSIVE_<TYPE>_n]` (NAME / MESHES)
//!   and `[CustomEmissive]` sections whose `@` lines name TurningLights /
//!   ReverseLights / BrakeLights / ... (every repeated section counts).
//! - Dashboard backlights (cockpit meshes, gauge / needle / display names)
//!   are not lamps: they stay in the cockpit, never on the exterior lamp
//!   glass (game evidence). AC1 lights them with the headlamps, as stock
//!   ks_mazda_mx5_na's dial and telltale LEDs are lit in its light stages 2
//!   and 3 only: the LED stage (`leds.rs`) takes them as headlamp LEDs, one
//!   per colour; past the 26 LEDs they keep an emissive interior material
//!   of their own per colour (lit with the ignition). A backlit part whose
//!   material glows by itself (ksEmissive >= 1/4 of the LIGHT COLOR) keeps
//!   that glow and is no backlight. Dials, screens and tell-tales beside
//!   COCKPIT_HR, at the kn5's root, are the cockpit's too (`cabin_parts`).
//!
//! # Ours
//!
//! - Each mesh's function set gets a section (and material) of its own, so
//!   one uniform mask per material paints exactly AC1's per-mesh functions
//!   over the lamp's UV area (mask painting resolution: one 128 x 128 page).
//!   A CSP indicator on a mesh that is also another lamp (CSP lights a UV
//!   part of it) is dropped: the whole lamp would blink.
//! - Colours: the stock ks_mazda_mx5_na values (the stock twin of the AC1
//!   Miata). Intensities: AC1's lamps are lit through their pictures, dark
//!   or light, small or a whole pane, on a reflector or on the glass, so
//!   each function gets the intensity that makes it as bright as stock ones
//!   (`strength`).

use std::collections::{BTreeMap, BTreeSet};
use crate::det::{HashMap, HashSet};

use anyhow::Result;

use std::path::Path;

use crate::ac1::car::Car;
use crate::ac1::kn5::Kn5;
use crate::io::texture::Image;
use crate::car::body::Plan;
use crate::car::frame::{self, Frame};
use crate::car::fx;
use crate::car::geometry::Inst;
use crate::car::materials::{Hints, Kind};
use crate::files::Files;
use crate::io::material::{get_slot, set_prop, set_slot};
use crate::io::pb::{Msg, Val};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Func {
    Drl,
    Low,
    High,
    Tail,
    Brake,
    Fog,
    Reverse,
    Indicator,
}

impl Func {
    fn tag(self) -> &'static str {
        match self {
            Func::Drl => "drl", Func::Low => "low", Func::High => "high", Func::Tail => "tail",
            Func::Brake => "brake", Func::Fog => "fog", Func::Reverse => "rev", Func::Indicator => "ind",
        }
    }
}

/// What the lamp stage found in the AC1 data.
#[derive(Default)]
pub struct LampPlan {
    /// lower-case exterior node -> functions
    pub funcs: BTreeMap<String, BTreeSet<Func>>,
    /// indicator lamps at the front / at the rear
    pub ind_front: bool,
    pub ind_rear: bool,
    /// lower-case cockpit node -> backlight colour (AC1 COLOR)
    pub backlights: BTreeMap<String, [f32; 3]>,
    /// backlights that glow by themselves (ksEmissive): lit with the
    /// ignition, never LEDs of the light stages
    pub glowing: BTreeSet<String>,
    /// lower-case BRAKE_n node -> its (brake, tail) level steps: each a
    /// halving of AC1's COLOR / OFF_COLOR from the car's brightest brake /
    /// tail lamp (see `levels`)
    pub levels: BTreeMap<String, (u8, u8)>,
    /// lower-case lamp node -> level steps of a sheet AC1 hardly draws, whose
    /// light it draws as faintly (`sheet_levels`)
    pub sheets: BTreeMap<String, u8>,
    /// lower-case front lamp node (low / high / DRL only) -> the hue of a
    /// clearly coloured AC1 COLOR (see `tint_of`)
    pub tints: BTreeMap<String, [f32; 3]>,
    pub notes: Vec<String>,
}

impl LampPlan {
    pub fn has(&self, f: Func) -> bool {
        self.funcs.values().any(|s| s.contains(&f))
    }
}

fn group_tag(s: &BTreeSet<Func>) -> String {
    s.iter().map(|f| f.tag()).collect::<Vec<_>>().join("_")
}

/// A backlight whose own ksEmissive is at least this share of its LIGHT
/// colour glows by itself (ours: 488 GEO_DISPLAY_FRONT 2.1 / 3 is one,
/// GEO_DISPLAY_LIGHT 2.1 / 50 is not).
const OWN_GLOW_SHARE: f32 = 0.25;

/// The deepest level step: 2^-5, 3 % of the brightest lamp.
const LEVEL_STEPS: u8 = 5;

/// AC1 lights each BRAKE_n mesh at its own strength (COLOR when braking,
/// OFF_COLOR as a tail lamp): ks_toyota_gt86 RearLight_0 400 / 12 and
/// RearLight_1 15 / 6, ks_mazda_mx5_nd REARLIGHT_1 150 / 10 beside
/// REARLIGHT_0 250 / 120. EVO has one brake and one tail intensity per car,
/// so every lamp glowed alike (the dim lens of a ring lamp came out a flat
/// disc). Per mesh: the halvings (0..LEVEL_STEPS) from the brightest brake /
/// tail entry, carried by the function mask (`mask_level`).
fn levels(raw: &BTreeMap<String, (f32, f32)>) -> BTreeMap<String, (u8, u8)> {
    let bmax = raw.values().map(|v| v.0).fold(0.0, f32::max);
    let tmax = raw.values().map(|v| v.1).fold(0.0, f32::max);
    let step = |v: f32, max: f32| -> u8 {
        if max <= 0.0 || v <= 0.0 {
            return 0;
        }
        (-(v / max).log2()).round().clamp(0.0, LEVEL_STEPS as f32) as u8
    };
    raw.iter().map(|(n, &(b, t))| (n.clone(), (step(b, bmax), step(t, tmax)))).filter(|(_, l)| *l != (0, 0)).collect()
}

/// AC1 blends a lamp's light by its alpha as it does the picture. The halos
/// on ksPerPixelAlpha, which show a fiftieth to a tenth of themselves, are
/// lit in proportion (COLOR 255 at 0.02 on
/// nohesi_mercedes_c63_amg_w204_blackseries' EXT_HL_GLASS_BAKE, 0.05 of that
/// drawn, over a low beam of hundreds): `light` is each lamp's colour,
/// `alpha` those sheets'. Steps as in `levels`, from the brightest lamp that
/// has a function with it.
fn sheet_levels(light: &BTreeMap<String, f32>, alpha: &BTreeMap<String, f32>, funcs: &BTreeMap<String, BTreeSet<Func>>) -> BTreeMap<String, u8> {
    let shown = |n: &str| light.get(n).map(|l| l * alpha.get(n).copied().unwrap_or(1.0).min(1.0));
    alpha.keys().filter_map(|n| {
        let fs = funcs.get(n)?;
        let top = funcs.iter().filter(|(_, s)| !s.is_disjoint(fs)).filter_map(|(o, _)| shown(o)).fold(0.0, f32::max);
        let own = shown(n)?;
        let step = if top > 0.0 { (-(own / top).max(1e-6).log2()).round().clamp(0.0, SHEET_STEPS as f32) as u8 } else { 0 };
        (step > 0).then(|| (n.clone(), step))
    }).collect()
}

/// The deepest step of a sheet: 2^-8, not seen.
const SHEET_STEPS: u8 = 8;

/// A mask channel (sRGB-encoded, so the shader reads it linear) for a
/// level step: 2^-step of full.
fn mask_level(step: u8) -> u8 {
    (255.0 * 0.5f32.powi(step as i32).powf(1.0 / 2.2)).round() as u8
}

/// Dashboard / instrument names (lights.ini lists their backlights).
pub fn dashy(n: &str) -> bool {
    let l = n.to_lowercase();
    ["needle", "arrow", "gauge", "dash", "cockpit", "display", "digit", "led", "rpm", "speedo", "lcd", "interior", "int_", "number", "instrument", "clock", "button", "screen"]
        .iter().any(|k| l.contains(k))
}

/// An exterior lamp mesh whose name only reads as a dash part by the word
/// "interior": the inside of the lamp (ks_ford_escort_mk1
/// GEO_light_interior, its headlamp reflectors, LIGHT_2 outside the cockpit;
/// as a "backlight" it was never lit). Called for meshes outside the cockpit.
fn exterior_lamp_part(n: &str) -> bool {
    let l = n.to_lowercase();
    let lampy = by_name(&l, &["light", "lamp", "luce", "fanal", "faro"]);
    let other = ["needle", "arrow", "gauge", "dash", "cockpit", "display", "digit", "led", "rpm", "speedo", "lcd", "int_", "number", "instrument", "clock", "button", "screen"]
        .iter().any(|k| l.contains(k));
    lampy && l.contains("interior") && !other
}

fn by_name(l: &str, keys: &[&str]) -> bool {
    keys.iter().any(|k| l.contains(k))
}

/// A mesh name's word tokens: split on every non-letter / non-digit, on
/// lower-to-upper case changes (camel case) and between letters and digits;
/// lower case; digits-only and one-letter tokens dropped
/// (`FrontLight_L01` -> front, light).
pub fn tokens(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev: Option<char> = None;
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        if cur.chars().count() > 1 && !cur.chars().all(|c| c.is_ascii_digit()) {
            out.push(cur.to_lowercase());
        }
        cur.clear();
    };
    for c in name.chars() {
        if !c.is_alphanumeric() {
            flush(&mut cur, &mut out);
            prev = None;
            continue;
        }
        if let Some(p) = prev {
            let split = (p.is_lowercase() && c.is_uppercase()) || (p.is_alphabetic() != c.is_alphabetic());
            if split {
                flush(&mut cur, &mut out);
            }
        }
        cur.push(c);
        prev = Some(c);
    }
    flush(&mut cur, &mut out);
    out
}

/// The lamp-name keywords: tokens that name one function on at least 90 %
/// of the lamps of the AC1 corpus that carry them (data/lamp_tokens.tsv,
/// written by examples/dev/lampcorpus.rs from every lights.ini / CSP config of
/// the AC1 install; its header states the rule): token -> (function,
/// precision).
fn keywords() -> &'static HashMap<String, (Func, f64)> {
    static K: std::sync::OnceLock<HashMap<String, (Func, f64)>> = std::sync::OnceLock::new();
    K.get_or_init(|| {
        let mut k = HashMap::default();
        for l in include_str!("../../data/lamp_tokens.tsv").lines().map(|l| l.trim_end_matches('\r')).filter(|l| !l.starts_with('#')).skip(1) {
            let c: Vec<&str> = l.split('\t').collect();
            let (Some(kw), Some(prec)) = (c.last(), c.len().checked_sub(2).and_then(|i| c[i].parse::<f64>().ok())) else { continue };
            let f = match *kw {
                "indicator" => Func::Indicator,
                "reverse" => Func::Reverse,
                "fog" => Func::Fog,
                "high" => Func::High,
                "low" => Func::Low,
                _ => continue,
            };
            k.insert(c[0].to_string(), (f, prec));
        }
        k
    })
}

/// The function a lamp's name says (whole tokens, `tokens`): the keyword of
/// the highest corpus precision, except that a low-beam word beats a
/// high-beam word (a low beam named after both, `anabbaglianti` holding
/// `abbaglianti`, is a low beam). None: the name says nothing.
pub fn name_func(name: &str) -> Option<Func> {
    let k = keywords();
    let hits: Vec<(Func, f64)> = tokens(name).iter().filter_map(|t| k.get(t).copied()).collect();
    if hits.iter().any(|h| h.0 == Func::Low) && hits.iter().any(|h| h.0 == Func::High) {
        return Some(Func::Low);
    }
    hits.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|h| h.0)
}

/// A CSP lamp kind (an `[EMISSIVE_<TYPE>_n]` type or a `[CustomEmissive]`
/// `@` kind): Some(Some(f)) a declared function, Some(None) a headlight /
/// rear light (low beam or tail by position), None not a lamp (dashboard
/// lights and the like).
pub fn csp_kind(t: &str) -> Option<Option<Func>> {
    let t = t.to_uppercase();
    if t.starts_with("DASH") {
        return None; // dashboard telltales (DashIndicator, DashTurningLights, ...)
    }
    Some(Some(if t.starts_with("TURNSIGNAL") || t.starts_with("HAZARD") || t.contains("TURNINGLIGHT") || t.contains("INDICATOR") {
        Func::Indicator
    } else if t.starts_with("HIGHBEAM") || t.contains("HIGHBEAM") {
        Func::High
    } else if t.starts_with("REVERSE") || t.contains("REVERSELIGHT") {
        Func::Reverse
    } else if t.starts_with("BRAKE") || t.contains("BRAKELIGHT") || t.contains("BRAKINGLIGHT") {
        Func::Brake
    } else if t.starts_with("FOG") || t.starts_with("RAIN") {
        Func::Fog
    } else if t.starts_with("LIGHT") || t.contains("HEADLIGHT") || t.contains("LOWBEAM") || t.contains("REARLIGHT") || t.contains("TAILLIGHT") {
        return Some(None);
    } else {
        return None;
    }))
}

/// The meshes of an `[EMISSIVE_*]` section: NAME / MESHES (`?` stands for
/// any run of characters), and the row a running light counts through
/// (RANGE_PREFIX with RANGE_START_INDEX .. RANGE_END_INDEX).
fn emissive_names(s: &fx::CspSection) -> Vec<String> {
    let mut names = s.get("NAME").or(s.get("MESHES")).map(fx::name_list).unwrap_or_default();
    if let Some(p) = s.get("RANGE_PREFIX") {
        let at = |k: &str| s.get(k).and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(0);
        let (a, b) = (at("RANGE_START_INDEX"), at("RANGE_END_INDEX"));
        names.extend((a..=b.min(a + 63)).map(|i| format!("{}{i}", p.trim().to_lowercase())));
    }
    names
}

/// Every lamp a CSP config declares: (mesh names, kind) per `[EMISSIVE_*]`
/// section and per `@` line of the other sections (`[CustomEmissive]`,
/// with the section's or the line's own `Meshes`). A section's
/// FALLBACK_HEADLIGHTS_COLOR / FALLBACK_BRAKES_COLOR is what it shows with
/// the lamps on / while braking: nohesi_ford_mustang_gtd's running
/// indicators are its tail and brake lamps (the last: such a section).
pub fn csp_lamps(secs: &[fx::CspSection]) -> Vec<(Vec<String>, Option<Func>, bool)> {
    let mut hits = Vec::new();
    for s in secs {
        if s.get("ACTIVE").is_some_and(|v| v.trim().starts_with('0')) {
            continue;
        }
        if let Some(t) = s.name.strip_prefix("EMISSIVE_") {
            let names = emissive_names(s);
            if let Some(k) = csp_kind(t) {
                hits.push((names.clone(), k, false));
            }
            // (at the front a running lamp, at the rear a tail lamp)
            for (key, f) in [("FALLBACK_HEADLIGHTS_COLOR", Func::Drl), ("FALLBACK_BRAKES_COLOR", Func::Brake)] {
                if fx::rgb(s.get(key).map(String::from).as_ref()).iter().any(|v| *v > 0.05) {
                    hits.push((names.clone(), Some(f), true));
                }
            }
        } else {
            let own = s.get("MESHES").or(s.get("NAME")).map(fx::name_list).unwrap_or_default();
            for (k, v) in &s.keys {
                if k != "@" {
                    continue;
                }
                let first = v.split(',').next().unwrap_or("").trim();
                let Some(kk) = csp_kind(first) else { continue };
                let inline = v.split(',').filter_map(|x| x.split_once('=')).find(|(a, _)| a.trim().eq_ignore_ascii_case("meshes")).map(|(_, b)| fx::name_list(b)).unwrap_or_default();
                hits.push((if inline.is_empty() { own.clone() } else { inline }, kk, false));
            }
        }
    }
    hits
}

/// EVO-space centroid of every instance of a node name (lower case).
fn centroids(insts: &[Inst], f: &Frame) -> HashMap<String, ([f64; 3], bool)> {
    let mut acc: HashMap<String, ([f64; 3], f64, bool)> = HashMap::default();
    for i in insts {
        let m = i.mesh;
        let n = m.vertex_count.max(1);
        let mut s = [0f64; 3];
        for v in 0..m.vertex_count {
            let p = m.position(v);
            let q = frame::xform(&i.world, [p[0] as f64, p[1] as f64, p[2] as f64]);
            for k in 0..3 {
                s[k] += q[k];
            }
        }
        let c = f.evo([s[0] / n as f64, s[1] / n as f64, s[2] / n as f64]);
        let e = acc.entry(i.node.to_lowercase()).or_insert(([0.0; 3], 0.0, false));
        for k in 0..3 {
            e.0[k] += c[k];
        }
        e.1 += 1.0;
        e.2 |= i.cockpit;
    }
    acc.into_iter().map(|(k, (s, n, c))| (k, ([s[0] / n, s[1] / n, s[2] / n], c))).collect()
}

/// Lamp nodes that reach both ends of the car: over a tenth of their
/// vertices 0.3 m in front of the axle midpoint and over a tenth 0.3 m
/// behind it. ks_alfa_romeo_gta's `front_lights_glass` (LIGHT_1) holds the
/// rear lamp lenses too, and AC1 lights all of it with the headlamps; by its
/// centroid it was a low beam, so its rear lenses (the rear reads the low
/// beam channel as brake) lit only when braking. Such a lamp is a low beam
/// and a tail lamp: each vertex reads the channel of its own end. 6 lamp
/// meshes of the 384 installed cars with lamps (traffic_isuzu_npr's side
/// markers, trr_gte_porsche_911_rsr's lit door numbers, ...).
fn both_ends(insts: &[Inst], f: &Frame) -> HashSet<String> {
    let mut acc: HashMap<String, Vec<f64>> = HashMap::default();
    for i in insts {
        let e = acc.entry(i.node.to_lowercase()).or_default();
        for v in 0..i.mesh.vertex_count {
            let p = i.mesh.position(v);
            e.push(f.evo(frame::xform(&i.world, [p[0] as f64, p[1] as f64, p[2] as f64]))[2]);
        }
    }
    acc.into_iter().filter(|(_, zs)| reaches_both(zs)).map(|x| x.0).collect()
}

/// Over a tenth of the z values 0.3 m in front of 0 and over a tenth 0.3 m
/// behind it (`both_ends`).
fn reaches_both(zs: &[f64]) -> bool {
    let (a, b) = (zs.iter().filter(|z| **z > 0.3).count(), zs.iter().filter(|z| **z < -0.3).count());
    a * 10 > zs.len() && b * 10 > zs.len()
}

/// The parts of the cabin that do not hang under COCKPIT_HR, lower case (a
/// third of the library's cars keep dials, screens and tell-tales at the
/// root: 780 of their meshes on 89 cars were lamps of the body, tell-tales
/// blinked as its indicators and nohesi_c63_23's screens, 0.15 m2, took the
/// light of its headlamps). Round the dash, by the steering wheel (STEER_HR):
/// wholly within 0.72 m of the car's middle, 0.45 m below to 0.3 m above and
/// 0.6 m behind to 0.6 m ahead of it; or where a CSP config says
/// LOCATION = INTERIOR and the part is not at one of the car's ends (some
/// say it of headlamps): lit headliners, door cards.
fn cabin_parts(insts: &[Inst], f: &Frame, secs: &[fx::CspSection]) -> BTreeMap<String, ([f64; 3], [f64; 3])> {
    let Some(wheel) = f.node_world.iter().find(|(n, _)| n.eq_ignore_ascii_case("STEER_HR")).map(|(_, m)| f.evo([m[12], m[13], m[14]])) else { return BTreeMap::new() };
    let inside: HashSet<String> = secs.iter().filter(|s| s.name.starts_with("EMISSIVE_") && s.get("LOCATION").is_some_and(|v| v.trim().eq_ignore_ascii_case("INTERIOR"))).flat_map(emissive_names).collect();
    let mut b: BTreeMap<String, ([f64; 3], [f64; 3])> = BTreeMap::new();
    for i in insts {
        let e = b.entry(i.node.to_lowercase()).or_insert(([f64::MAX; 3], [f64::MIN; 3]));
        if i.cockpit || i.under != crate::car::geometry::Under::Body {
            // (one of that name is not a loose part)
            e.1 = [f64::INFINITY; 3];
            continue;
        }
        for v in 0..i.mesh.vertex_count {
            let p = i.mesh.position(v);
            let q = f.evo(frame::xform(&i.world, [p[0] as f64, p[1] as f64, p[2] as f64]));
            e.0 = [0, 1, 2].map(|c| e.0[c].min(q[c]));
            e.1 = [0, 1, 2].map(|c| e.1[c].max(q[c]));
        }
    }
    b.retain(|n, b| in_cabin(*b, wheel, inside.contains(n)));
    b
}

/// `cabin_parts` for one part's bounds; `said`: the config says so.
fn in_cabin((lo, hi): ([f64; 3], [f64; 3]), wheel: [f64; 3], said: bool) -> bool {
    if hi.iter().any(|v| !v.is_finite()) {
        return false;
    }
    let (dy, dz) = ([lo[1] - wheel[1], hi[1] - wheel[1]], [lo[2] - wheel[2], hi[2] - wheel[2]]);
    lo[0].abs().max(hi[0].abs()) < 0.72 && dy[0] > -0.45 && dy[1] < 0.3 && dz[0] > -0.6 && dz[1] < 0.6
        || said && dz[0] > -1.8 && dz[1] < 0.8
}

/// Whether a blended part has no picture: one colour at one alpha, or
/// nothing to see at all. In the cabin that is a pane over the instruments
/// when the car's data lights it (nohesi_volkswagen_golf_r_mk8's cluster) or
/// something in it (`over`; nohesi_mitsubishi_evo8's dials, in the car's
/// window glass); lotus_98t's windscreen is glass as near to the wheel.
fn pane(k: &Kn5, tex: &crate::car::materials::Tex, material: usize) -> bool {
    k.materials.get(material).is_some_and(crate::car::materials::blended) && blank(k, tex, material)
}

/// Whether a material's picture is one colour at one alpha, or nothing to
/// see at all, on all of its surface.
fn blank(k: &Kn5, tex: &crate::car::materials::Tex, material: usize) -> bool {
    let Some(m) = k.materials.get(material) else { return false };
    let Some((img, _, _)) = m.texture("txDiffuse").and_then(|t| tex.image(t, None)) else { return false };
    let (mut lo, mut hi) = ([255u8; 4], [0u8; 4]);
    let samples = crate::car::skins::surface_samples(k, material);
    if samples.is_empty() {
        return false;
    }
    for ([u, v], _) in samples {
        let at = |t: f32, n: u32| ((t.rem_euclid(1.0) * n as f32) as u32).min(n - 1);
        let p = ((at(v, img.h) * img.w + at(u, img.w)) * 4) as usize;
        for c in 0..4 {
            lo[c] = lo[c].min(img.px[p + c]);
            hi[c] = hi[c].max(img.px[p + c]);
        }
    }
    hi[3] < 13 || (0..4).all(|c| hi[c].saturating_sub(lo[c]) < 13)
}

/// A CSP colour of a section: one number is a grey, the fourth multiplies.
fn csp_colour(s: &fx::CspSection, key: &str) -> [f32; 3] {
    let v = fx::nums(s.get(key).unwrap_or(""));
    let a = v.get(3).copied().unwrap_or(1.0);
    [0, 1, 2].map(|c| if v.len() < 3 { v.first() } else { v.get(c) }.copied().unwrap_or(0.0).max(0.0) * a)
}

/// Whether the pane `a` has the middle of `b` in its bounds (3 cm slack).
fn over(a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3])) -> bool {
    (0..3).all(|c| { let m = (b.0[c] + b.1[c]) / 2.0; m > a.0[c] - 0.03 && m < a.1[c] + 0.03 })
}

/// The meshes a script of a CSP config draws on (its `SCRIPTABLE_DISPLAY`s).
fn scripted(secs: &[fx::CspSection]) -> Vec<String> {
    secs.iter().filter(|s| s.name.starts_with("SCRIPTABLE_DISPLAY") && !s.get("ACTIVE").is_some_and(|v| v.trim().starts_with('0')))
        .flat_map(|s| s.get("MESHES").or(s.get("NAME")).map(fx::name_list).unwrap_or_default()).collect()
}

/// The cabin's parts a CSP config lights with the lamps: (names, colour with
/// them on, whether it is lit without them too). `INPUT = HEADLIGHTS` says it
/// of a section without a kind (nohesi_nissan_gtr_r35_vlct's rev counter).
fn csp_backlights(secs: &[fx::CspSection]) -> Vec<(Vec<String>, [f32; 3], bool)> {
    let top = |c: [f32; 3]| c[0].max(c[1]).max(c[2]);
    secs.iter().filter(|s| s.name.strip_prefix("EMISSIVE_").is_some_and(|t| csp_kind(t) == Some(None) || s.get("INPUT").is_some_and(|v| v.trim().eq_ignore_ascii_case("HEADLIGHTS"))) && !s.get("ACTIVE").is_some_and(|v| v.trim().starts_with('0')))
        .filter_map(|s| {
            let (on, off) = (csp_colour(s, "COLOR"), csp_colour(s, "OFF_COLOR"));
            let always = top(off) > 0.05 && top(off) >= OWN_GLOW_SHARE * top(on);
            (top(on).max(top(off)) > 0.05).then(|| (emissive_names(s), if always { off } else { on }, always))
        }).collect()
}

/// The parts whose lit picture (`leds::LIT_PICTURE`) is a mask per channel, each
/// with a light of its own: sections with a CHANNEL.
fn csp_channels(secs: &[fx::CspSection]) -> HashSet<String> {
    secs.iter().filter(|s| s.name.starts_with("EMISSIVE_") && s.get("CHANNEL").is_some() && !s.get("ACTIVE").is_some_and(|v| v.trim().starts_with('0')))
        .flat_map(emissive_names).collect()
}

/// Read lights.ini + the CSP config; fill `hints` (lamp meshes, one section
/// tag per function set, cockpit backlights).
pub fn prepare(car: &Car, k: &Kn5, insts: &[Inst], f: &Frame, hints: &mut Hints) -> LampPlan {
    let mut p = LampPlan::default();
    let cen = centroids(insts, f);
    let both = both_ends(insts, f);
    let front = |n: &str| cen.get(n).map(|c| c.0[2] > 0.0).unwrap_or(true);
    // a plain head / rear lamp by position (`both_ends`: both)
    let by_pos = |n: &str| -> Vec<Func> {
        if both.contains(n) { vec![Func::Low, Func::Tail] } else if front(n) { vec![Func::Low] } else { vec![Func::Tail] }
    };
    let cockpit = |n: &str| cen.get(n).map(|c| c.1).unwrap_or(false);
    // node -> its material's ksEmissive
    let mut own_glow: HashMap<String, [f32; 3]> = HashMap::default();
    for i in insts {
        let e = k.materials.get(i.material).and_then(|m| m.prop("ksEmissive")).map(|p| p.v3).unwrap_or([0.0; 3]);
        let g = own_glow.entry(i.node.to_lowercase()).or_insert([0.0; 3]);
        *g = [0, 1, 2].map(|c| g[c].max(e[c]));
    }
    let add = |p: &mut LampPlan, n: &str, fs: &[Func], src: &str| {
        if !cen.contains_key(n) {
            p.notes.push(format!("lights: {src} names {n}, not a mesh of the kn5"));
            return;
        }
        p.funcs.entry(n.to_string()).or_default().extend(fs.iter().copied());
    };
    let csp = fx::csp_config(car);
    let cabin = cabin_parts(insts, f, csp.as_ref().map_or(&[], |c| &c.1));
    let tex = crate::car::materials::Tex::new(k, "");
    let mut plain: HashMap<usize, bool> = HashMap::default();
    let panes: HashSet<String> = insts.iter().map(|i| (i.node.to_lowercase(), i.material))
        .filter(|(n, m)| cabin.contains_key(n) && *plain.entry(*m).or_insert_with(|| pane(k, &tex, *m))).map(|x| x.0).collect();
    let mut dash: BTreeSet<String> = BTreeSet::new();
    let li = car.ini("lights.ini");
    let mut declared_high = false;
    let mut raw_levels: BTreeMap<String, (f32, f32)> = BTreeMap::new();
    let mut raw_colour: BTreeMap<String, [f32; 3]> = BTreeMap::new();
    let mut light: BTreeMap<String, f32> = BTreeMap::new();
    for (sec, kv) in li.sections.iter() {
        let brake = sec.starts_with("BRAKE_");
        if !(brake || sec.starts_with("LIGHT_")) {
            continue;
        }
        let Some(names) = kv.get("NAME") else { continue };
        let col = fx::rgb(kv.get("COLOR"));
        let off = fx::rgb(kv.get("OFF_COLOR"));
        let lit = col.iter().any(|v| *v > 0.05);
        if !lit && !off.iter().any(|v| *v > 0.05) {
            continue;
        }
        for n in fx::name_list(names) {
            // a BRAKE entry outside the cockpit is a brake / tail lamp
            // whatever its name (ks_nissan_370z BRAKE_LEDS, its third brake
            // light GEO_midlight_int_SUB0/1, BRAKE_INT_2 read as dash parts
            // and stayed dark)
            if cabin.contains_key(&n) {
                dash.insert(n.clone());
                if brake || panes.contains(&n) {
                    continue;
                }
            }
            if cockpit(&n) || cabin.contains_key(&n) || (!brake && dashy(&n) && !exterior_lamp_part(&n)) {
                if !cen.contains_key(&n) {
                    continue;
                }
                // a part that glows by itself (its material's ksEmissive)
                // shows that glow whatever the switch, the LIGHT colour
                // added with the lamps on. ks_ferrari_488_gtb's dial
                // GEO_DISPLAY_FRONT (INT_DISPLAY, ksEmissive 2.1) under a
                // LIGHT of 3,3,3 is such a part: a backlight lit with the
                // ignition at both (AC1 with the lamps on); the headlamp
                // telltale on the same material, GEO_DISPLAY_LIGHT at
                // 0,50,0, is the LIGHT's alone (an LED of the light stages)
                let own = own_glow.get(&n).copied().unwrap_or([0.0; 3]);
                let own_max = own[0].max(own[1]).max(own[2]);
                if own_max > 0.0 && own_max >= OWN_GLOW_SHARE * col[0].max(col[1]).max(col[2]) {
                    let both = [0, 1, 2].map(|c| own[c] + col[c]);
                    p.notes.push(format!("lights: {n} glows by itself (ksEmissive {own_max:.2}) - a backlight lit with the ignition"));
                    p.glowing.insert(n.clone());
                    p.backlights.insert(n, both);
                    continue;
                }
                p.backlights.insert(n, col);
                continue;
            }
            // fake light cones (FRONT_LIGHT_BEAM on Kunos cars) are AC1
            // effects, not lamps: the game throws real light. The rear
            // ones are BRAKE entries (REARLIGHT_Beam on ks_mazda_mx5_nd /
            // _cup, REAR_LIGHT_BEAM + BEAM_ALPHA_REAR on ks_ferrari_250_gto,
            // REAR_BEAM_ALPHA on ks_toyota_celica_st185: the 4 Kunos cars
            // with one): as lamps they lit a flat disc over the tail lamp
            if by_name(&n, &["beam", "cone", "flare"]) && !by_name(&n, &["high", "low"]) {
                p.notes.push(format!("lights: {n} is a light cone, not a lamp - left out of the car"));
                hints.drop.insert(n);
                continue;
            }
            let l = light.entry(n.clone()).or_default();
            *l = l.max(col[0].max(col[1]).max(col[2]));
            let fr = front(&n);
            let mut fs = Vec::new();
            if brake {
                if !fr && cen.contains_key(&n) {
                    let e = raw_levels.entry(n.clone()).or_default();
                    e.0 = e.0.max(col[0].max(col[1]).max(col[2]));
                    e.1 = e.1.max(off[0].max(off[1]).max(off[2]));
                }
                fs.push(Func::Brake);
                if off.iter().any(|v| *v > 0.05) {
                    fs.push(Func::Tail);
                }
            } else {
                raw_colour.insert(n.clone(), col);
                match name_func(&n) {
                    Some(Func::Indicator) => fs.push(Func::Indicator),
                    Some(Func::Reverse) => fs.push(Func::Reverse),
                    Some(Func::Fog) => fs.push(if fr { Func::Drl } else { Func::Fog }),
                    Some(Func::High) if fr => {
                        fs.push(Func::High);
                        declared_high = true;
                    }
                    _ => fs.extend(by_pos(&n)),
                }
            }
            add(&mut p, &n, &fs, sec);
        }
    }
    // CSP config: indicators and the functions vanilla AC1 lacks; the
    // meshes one section lights as an indicator and as another lamp
    let mut whole: HashSet<String> = HashSet::default();
    if let Some((path, secs)) = csp {
        let before = p.funcs.len();
        for s in secs.iter().filter(|s| s.name.starts_with("EMISSIVE_")) {
            let c = csp_colour(s, "COLOR");
            for n in emissive_names(s) {
                let l = light.entry(n).or_default();
                *l = l.max(c[0].max(c[1]).max(c[2]));
            }
        }
        // a screen a script draws, no picture of its own: dark here, where
        // no script runs (nohesi_ford_mustang_gtd's cluster, lit at all
        // times on a white stand-in, was two glaring panels at night)
        let drawn: HashSet<String> = scripted(&secs).into_iter().collect();
        hints.dark_screens = insts.iter().filter(|i| drawn.contains(&i.node.to_lowercase()) && blank(k, &tex, i.material)).map(|i| i.node.to_lowercase()).collect();
        if !hints.dark_screens.is_empty() {
            let mut v: Vec<&str> = hints.dark_screens.iter().map(|s| s.as_str()).collect();
            v.sort();
            p.notes.push(format!("lights: screens only a script draws stay dark: {}", v.join(", ")));
        }
        hints.channels = csp_channels(&secs);
        for (names, colour, always) in csp_backlights(&secs) {
            // (`material:` names a material)
            let nodes = names.into_iter().flat_map(|n| match n.strip_prefix("material:") {
                Some(m) => {
                    let mut v: Vec<String> = insts.iter().filter(|i| k.materials.get(i.material).is_some_and(|x| x.name.eq_ignore_ascii_case(m.trim()))).map(|i| i.node.to_lowercase()).collect();
                    v.sort();
                    v.dedup();
                    v
                }
                None => vec![n],
            });
            for n in nodes.filter(|n| !hints.dark_screens.contains(n)) {
                // (under COCKPIT_HR what goes with the lamps: lights.ini has
                // its say there, and a part lit at all times is a screen)
                if cockpit(&n) {
                    let glass = || insts.iter().any(|i| i.node.eq_ignore_ascii_case(&n) && pane(k, &tex, i.material));
                    if !always && !p.backlights.contains_key(&n) && !glass() {
                        p.backlights.insert(n, colour);
                    }
                    continue;
                }
                if !cabin.contains_key(&n) || panes.contains(&n) {
                    continue;
                }
                if always {
                    p.glowing.insert(n.clone());
                }
                p.backlights.insert(n, colour);
            }
        }
        for (names, k, fallback) in csp_lamps(&secs) {
            let names = names.into_iter().flat_map(|n| if n.contains('?') {
                let mut v: Vec<String> = cen.keys().filter(|c| crate::car::csp::glob(&n, c)).cloned().collect();
                v.sort();
                v
            } else { vec![n] });
            for n in names {
                if cabin.contains_key(&n) {
                    dash.insert(n);
                    continue;
                }
                if !cen.contains_key(&n) || cockpit(&n) || dashy(&n) {
                    continue;
                }
                let fr = front(&n);
                let fun = k.map(|x| vec![x]).unwrap_or_else(|| by_pos(&n));
                if fun.contains(&Func::High) && fr {
                    declared_high = true;
                }
                add(&mut p, &n, &fun, "csp");
                if fallback {
                    whole.insert(n);
                }
            }
        }
        p.notes.push(format!("lights: CSP config {} ({} lamp mesh(es) more)", path.display(), p.funcs.len().saturating_sub(before)));
    }
    hints.panes = panes.into_iter().filter(|n| dash.contains(n) || dash.iter().any(|d| over(cabin[n], cabin[d]))).collect();
    if !dash.is_empty() {
        p.notes.push(format!("lights: {} light(s) on the dash beside COCKPIT_HR are no lamps of the body ({} pane(s) over the instruments)", dash.len(), hints.panes.len()));
    }
    hints.cabin = cabin.into_keys().collect();
    // a front Fog / Tail / Reverse has no channel at the front: drop it
    // (a lamp reaching both ends keeps its low beam and tail lamp)
    let mut spanning = 0;
    for (n, s) in p.funcs.iter_mut() {
        if both.contains(n) {
            spanning += 1;
            continue;
        }
        if front(n) {
            for x in [Func::Fog, Func::Tail, Func::Reverse, Func::Brake] {
                if s.remove(&x) {
                    if x == Func::Tail || x == Func::Brake {
                        s.insert(Func::Drl);
                    }
                }
            }
        } else {
            for x in [Func::Low, Func::High, Func::Drl] {
                if s.remove(&x) {
                    s.insert(Func::Tail);
                }
            }
        }
    }
    if spanning > 0 {
        p.notes.push(format!("lights: {spanning} lamp mesh(es) reach both ends of the car - a low beam at the front, a tail lamp at the rear"));
    }
    // A CSP indicator on a mesh that is also another lamp lights only part
    // of that mesh in CSP (UV channels); a whole-mesh mask would blink the
    // whole lamp amber: such meshes keep their other functions only (ours).
    let mut shared = 0;
    for (n, s) in p.funcs.iter_mut() {
        let main = [Func::Low, Func::High, Func::Tail, Func::Brake, Func::Drl].iter().any(|f| s.contains(f));
        if s.contains(&Func::Indicator) && main && !whole.contains(n) {
            s.remove(&Func::Indicator);
            shared += 1;
        }
    }
    if shared > 0 {
        p.notes.push(format!("lights: {shared} mesh(es) shared by an indicator and another lamp keep the other lamp only"));
    }
    p.funcs.retain(|_, s| !s.is_empty());
    let lenses = indicator_lenses(k, insts, f, &cen, &p.funcs);
    if !lenses.is_empty() {
        p.notes.push(format!("lights: {} indicator lens(es) over their bulbs blink with them: {}", lenses.len(), lenses.join(", ")));
    }
    for n in lenses {
        p.funcs.entry(n).or_default().insert(Func::Indicator);
    }
    for (n, s) in &p.funcs {
        if s.contains(&Func::Indicator) {
            if front(n) { p.ind_front = true } else { p.ind_rear = true }
        }
    }
    // the other way round too: a car whose only headlamps are named high
    // beams (lotus_exige_v6_cup) lights them as low beams as well
    if !p.funcs.values().any(|s| s.contains(&Func::Low)) {
        for s in p.funcs.values_mut() {
            if s.contains(&Func::High) {
                s.insert(Func::Low);
            }
        }
    }
    if !declared_high {
        let mut n = 0;
        for s in p.funcs.values_mut() {
            if s.contains(&Func::Low) {
                s.insert(Func::High);
                n += 1;
            }
        }
        if n > 0 {
            p.notes.push(format!("lights: no high beam declared - {n} low-beam mesh(es) carry it too"));
        }
    }
    hints.lamps = p.funcs.keys().cloned().collect();
    p.levels = levels(&raw_levels);
    let alpha: BTreeMap<String, f32> = insts.iter().filter_map(|i| {
        let m = k.materials.get(i.material).filter(|m| crate::car::materials::blended(m))?;
        let a = crate::car::materials::own_alpha(m);
        (a < 1.0).then(|| (i.node.to_lowercase(), a))
    }).collect();
    p.sheets = sheet_levels(&light, &alpha, &p.funcs);
    if !p.sheets.is_empty() {
        p.notes.push(format!("lights: faint sheets lit as faintly: {}", p.sheets.iter().map(|(n, s)| format!("{n} (1/{})", 1u32 << s)).collect::<Vec<_>>().join(", ")));
    }
    for (n, s) in &p.funcs {
        let white = s.iter().all(|f| matches!(f, Func::Low | Func::High | Func::Drl));
        if let Some(t) = raw_colour.get(n).and_then(|c| tint_of(*c)).filter(|_| white && front(n)) {
            p.tints.insert(n.clone(), t);
        }
    }
    if !p.tints.is_empty() {
        p.notes.push(format!("lights: {} front lamp mesh(es) keep their AC1 colour: {}", p.tints.len(),
            p.tints.iter().map(|(n, t)| format!("{n} ({:.2}, {:.2}, {:.2})", t[0], t[1], t[2])).collect::<Vec<_>>().join(", ")));
    }
    for (n, s) in &p.funcs {
        let mut tag = match p.levels.get(n) {
            Some((b, t)) => format!("{}_l{b}{t}", group_tag(s)),
            None => group_tag(s),
        };
        if let Some(s) = p.sheets.get(n) {
            tag.push_str(&format!("_s{s}"));
        }
        // a coloured lamp is a section (material) of its own
        if let Some(t) = p.tints.get(n) {
            tag.push_str(&format!("_c{:02x}{:02x}{:02x}", (t[0] * 255.0) as u8, (t[1] * 255.0) as u8, (t[2] * 255.0) as u8));
        }
        hints.groups.insert(n.clone(), tag);
    }
    // one section per backlight colour: a section has one emissive colour
    // (ks_ferrari_488_gtb's green telltale and white dial shared one, the
    // dial numerals went mint; ks_ford_mustang_2015's cyan dial took its
    // needles' red)
    for (n, c) in &p.backlights {
        hints.groups.insert(n.clone(), format!("backlight_{:.3}_{:.3}_{:.3}", c[0], c[1], c[2]));
    }
    hints.backlights = p.backlights.iter().map(|(n, c)| (n.clone(), *c)).collect();
    hints.glowing_backlights = p.glowing.iter().cloned().collect();
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for s in p.funcs.values() {
        *count.entry(group_tag(s)).or_default() += 1;
    }
    p.notes.push(format!("lights: {} lamp mesh(es) [{}], {} dash backlight(s)", p.funcs.len(),
        count.iter().map(|(k, v)| format!("{k} x{v}")).collect::<Vec<_>>().join(", "), p.backlights.len()));
    p
}

/// The transparent lenses over indicator bulbs. CSP lights a bulb mesh
/// (simt_nissan_skyline_gtr_32: `[EMISSIVE_TURNSIGNAL_LEFT_0] NAME=8`, an
/// 8 x 6 cm bulb at 40x its colour) and AC1 shows it through the lens in
/// front of it (GEO_glass_turnsignals_front, 90 % opaque amber): the whole
/// lens reads as lit. In EVO the bulb behind a lens shows a few pixels at
/// most (the indicator lit 2..4 px of the car), so the lens carries the
/// indicator function too, as the lens glass of stock lamps carries their
/// function masks. A lens: an exterior mesh outside the lamp list, of an
/// alpha-blended material, at most 0.6 m across, whose box holds the bulb's
/// centre (2 cm slack); the smallest such mesh per bulb. Only bulbs that are
/// indicators alone: a lens over a head / tail lamp would light the other
/// lamp's part of the lens too.
fn indicator_lenses(k: &Kn5, insts: &[Inst], f: &Frame, cen: &HashMap<String, ([f64; 3], bool)>,
                    funcs: &BTreeMap<String, BTreeSet<Func>>) -> Vec<String> {
    let bulbs: Vec<[f64; 3]> = funcs.iter().filter(|(_, s)| s.len() == 1 && s.contains(&Func::Indicator))
        .filter_map(|(n, _)| cen.get(n).map(|c| c.0)).collect();
    if bulbs.is_empty() {
        return Vec::new();
    }
    // EVO-space box of every candidate lens node
    let mut boxes: BTreeMap<String, ([f64; 3], [f64; 3])> = BTreeMap::new();
    for i in insts {
        let n = i.node.to_lowercase();
        if i.cockpit || funcs.contains_key(&n) || k.materials.get(i.material).map_or(true, |m| m.blend_mode != 1) {
            continue;
        }
        let e = boxes.entry(n).or_insert(([f64::MAX; 3], [f64::MIN; 3]));
        for v in 0..i.mesh.vertex_count {
            let p = i.mesh.position(v);
            let q = f.evo(frame::xform(&i.world, [p[0] as f64, p[1] as f64, p[2] as f64]));
            for c in 0..3 {
                e.0[c] = e.0[c].min(q[c]);
                e.1[c] = e.1[c].max(q[c]);
            }
        }
    }
    let diag = |b: &([f64; 3], [f64; 3])| ((0..3).map(|c| (b.1[c] - b.0[c]).powi(2)).sum::<f64>()).sqrt();
    let mut out: BTreeSet<String> = BTreeSet::new();
    for c in bulbs {
        let best = boxes.iter().filter(|(_, b)| diag(b) <= 0.6 && (0..3).all(|j| c[j] >= b.0[j] - 0.02 && c[j] <= b.1[j] + 0.02))
            .min_by(|a, b| diag(a.1).total_cmp(&diag(b.1)));
        if let Some((n, _)) = best {
            out.insert(n.clone());
        }
    }
    out.into_iter().collect()
}

/// (FunctionMask1, FunctionMask2) of a function set (see the module header).
fn masks(s: &BTreeSet<Func>) -> ([u8; 4], [u8; 4]) {
    let mut m = [[0u8, 0, 0, 255]; 2];
    for f in s {
        let (i, c) = channel(*f);
        m[i][c] = 255;
    }
    (m[0], m[1])
}

/// The mask (0, 1) and its channel (r, g, b) a function has.
fn channel(f: Func) -> (usize, usize) {
    match f {
        Func::Drl | Func::Tail => (0, 0),
        Func::Low | Func::Brake => (0, 1),
        Func::High | Func::Fog => (0, 2),
        Func::Indicator => (1, 0),
        Func::Reverse => (1, 1),
    }
}

/// How much of a function's lamps the masks light.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Lit {
    /// its brightest lamp (the mask, linear: what a tenth of its lit part is over)
    peak: f32,
    /// all of them: area times mask (cm2)
    area: f32,
}

/// The intensity of a function, reflectors and glass alike (AC1 lights both
/// the same): its brightest lamp as bright as on stock cars, but no more
/// light in all than theirs (medians of 21 stock cars: intensity x mask of
/// the main lamps, and that times their area). At the values of
/// ks_mazda_mx5_na (tail 3, on glass 0.1) ks_corvette_c7_stingray's tail
/// lamps, a dark picture on glass, were at 0.02 and
/// nohesi_ford_mustang_gtd's brake lamps, six full panes, at three times the
/// light of the brightest stock ones.
fn strength(f: Func, lit: Lit) -> f32 {
    // (and the most any of the 73 stock cars has)
    let (peak, area, most) = match f {
        Func::Drl => (1.0, 200.0, 10.0),
        Func::Low => (2.2, 450.0, 10.0),
        Func::High => (6.7, 2200.0, 30.0),
        Func::Tail => (0.8, 250.0, 20.0),
        Func::Brake => (10.0, 1800.0, 60.0),
        Func::Fog => (5.0, 230.0, 60.0),
        Func::Reverse => (3.7, 150.0, 10.0),
        Func::Indicator => (3.2, 550.0, 20.0),
    };
    if lit.area <= 0.0 {
        return peak;
    }
    let v = (peak / lit.peak.max(0.1)).min(area / lit.area).clamp(0.1 * peak, most);
    // (two digits: the light does not hang on the last bits of an area)
    (v * 100.0).round() / 100.0
}

/// What the lamp sections light of each function: `mask` per section, the
/// two masks and the glow map they are times of.
fn lit_area(plan: &Plan, insts: &[Inst], f: &Frame, mask: &BTreeMap<String, ([[u8; 4]; 2], Option<Image>)>, sec_funcs: &BTreeMap<String, BTreeSet<Func>>) -> BTreeMap<Func, Lit> {
    let mut out: BTreeMap<Func, Lit> = BTreeMap::new();
    for s in plan.sections.iter() {
        let (Some((m, glow)), Some(fs)) = (mask.get(&s.name), sec_funcs.get(&s.name)) else { continue };
        // (glow, area, at the front) of its surface
        let tris: Vec<(f32, f32, bool)> = lamp_surface(s, insts, f).into_iter().map(|(uv, a, front)| (glow.as_ref().map_or(1.0, |g| g.px[texel(g, uv)] as f32 / 255.0), a, front)).collect();
        for &fun in fs {
            let (k, c) = channel(fun);
            let level = m[k][c] as f32 / 255.0;
            let front = |at: bool| match fun {
                Func::Drl | Func::Low | Func::High => at,
                Func::Indicator => true,
                _ => !at,
            };
            // (the masks are sRGB)
            let mut lit: Vec<(f32, f32)> = tris.iter().filter(|t| front(t.2)).map(|t| (crate::car::materials::srgb_lin(level * t.0), t.1)).filter(|t| t.0 > 0.01).collect();
            lit.sort_by(|a, b| b.0.total_cmp(&a.0));
            let all: f32 = lit.iter().map(|t| t.1).sum();
            let mut over = 0.0;
            let peak = lit.iter().find(|t| { over += t.1; over >= 0.1 * all }).map_or(0.0, |t| t.0);
            let e = out.entry(fun).or_default();
            e.peak = e.peak.max(peak);
            e.area += lit.iter().map(|t| t.0 * t.1).sum::<f32>();
        }
    }
    out
}

/// Points all over a lamp section: UV, the area each stands for (cm2) and
/// whether it is at the front.
fn lamp_surface(s: &crate::car::body::Sec, insts: &[Inst], f: &Frame) -> Vec<([f32; 2], f32, bool)> {
    let mut out = Vec::new();
    for (ii, _) in &s.parts {
        let i = &insts[*ii];
        for t in 0..i.mesh.index_count() / 3 {
            let ix = [0, 1, 2].map(|j| i.mesh.index(t * 3 + j) as usize);
            let p = ix.map(|v| { let q = i.mesh.position(v); f.evo(frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64])) });
            let (a, b) = ([0, 1, 2].map(|c| p[1][c] - p[0][c]), [0, 1, 2].map(|c| p[2][c] - p[0][c]));
            let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            let area = ((n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() * 0.5e4) as f32;
            let uv = ix.map(|v| i.mesh.uv(v));
            if !area.is_finite() || uv.iter().flatten().any(|v| !v.is_finite()) {
                continue;
            }
            let front = p.iter().map(|q| q[2]).sum::<f64>() > 0.0;
            // (four a cm2: many lamps are two triangles with a picture)
            let n = ((area * 4.0) as usize).clamp(1, 1000);
            for k in 0..n {
                let (mut r1, mut r2) = (((k as f32 + 0.5) * 0.618_034).fract(), ((k as f32 + 0.5) * 0.754_878).fract());
                if n == 1 {
                    (r1, r2) = (1.0 / 3.0, 1.0 / 3.0);
                } else if r1 + r2 > 1.0 {
                    (r1, r2) = (1.0 - r1, 1.0 - r2);
                }
                out.push(([0, 1].map(|c| uv[0][c] + r1 * (uv[1][c] - uv[0][c]) + r2 * (uv[2][c] - uv[0][c])), area / n as f32, front));
            }
        }
    }
    out
}

/// Where a UV is in a picture's bytes.
fn texel(g: &Image, uv: [f32; 2]) -> usize {
    let at = |t: f32, n: u32| ((t.rem_euclid(1.0) * n as f32) as u32).min(n - 1);
    ((at(uv[1], g.h) * g.w + at(uv[0], g.w)) * 4) as usize
}

/// How bright AC1 lights each texel of a lamp's picture (grey, at most 512
/// px, of the brightest): its emission is the picture's colour, with the
/// picture's alpha where AC1 blends the part.
fn lit_texels(img: &Image, blended: bool) -> Image {
    let mut img = crate::io::texture::resize_to(img, 512, true);
    let of = |c: &[u8]| c[0].max(c[1]).max(c[2]) as f32 * if blended { c[3] as f32 / 255.0 } else { 1.0 };
    let most = img.px.chunks_exact(4).map(of).fold(0.0, f32::max);
    // (under one of 255 it is black)
    let k = if most < 1.0 { 0.0 } else { 255.0 / most };
    for c in img.px.chunks_exact_mut(4) {
        let v = (of(c) * k + 0.5) as u8;
        c.copy_from_slice(&[v, v, v, 255]);
    }
    img
}

/// The brightest a lamp's own surface is in its picture (`lit_texels`; what
/// a two-hundredth of it is over), in half stops: many lamps are a dark patch
/// of an atlas (nohesi_mitsubishi_evo8's tail and brake lamps at 22 of 255),
/// and AC1's lamp colours, tens to thousands, light those as white as any.
fn own_top(lit: &Image, surface: &[([f32; 2], f32, bool)]) -> u8 {
    let mut of = [0f64; 256];
    for (uv, a, _) in surface {
        of[lit.px[texel(lit, *uv)] as usize] += *a as f64;
    }
    let all: f64 = of.iter().sum();
    let (mut over, mut top) = (0.0, 255usize);
    while top > 0 && (over + of[top]) * 200.0 < all {
        over += of[top];
        top -= 1;
    }
    let half_stops = (-(top.max(1) as f32 / 255.0).log2() * 2.0).round();
    if top == 0 { 0 } else { (255.0 * 2f32.powf(-half_stops / 2.0)).round().max(1.0) as u8 }
}

/// Where a lamp glows, 0..1 per texel (grey): `lit_texels` over its own
/// brightest (`own_top`), capped at 1. None when that is the same all over
/// (a uniform mask says the same) or black.
pub fn glow_map(img: &Image, top: u8) -> Option<Image> {
    let v: Vec<u8> = img.px.chunks_exact(4).map(|c| c[0]).collect();
    if top == 0 {
        return None;
    }
    let top = top as f32;
    let px: Vec<u8> = v.iter().flat_map(|&x| {
        let w = ((x as f32 / top).min(1.0) * 255.0 + 0.5) as u8;
        [w, w, w, 255]
    }).collect();
    let spread = px.chunks_exact(4).filter(|c| c[0] < 200).count() as f32 / v.len() as f32;
    (spread > 0.02).then_some(Image { w: img.w, h: img.h, px })
}

/// A lamp mask: the function levels `rgba` times the glow map per texel
/// (alpha kept), stored like the uniform masks (RGBA8, sRGB).
fn patterned_texture(files: &mut Files, path: &str, rgba: [u8; 4], glow: &Image) {
    let px: Vec<u8> = glow.px.chunks_exact(4).flat_map(|c| {
        let w = c[0] as u32;
        [(rgba[0] as u32 * w / 255) as u8, (rgba[1] as u32 * w / 255) as u8, (rgba[2] as u32 * w / 255) as u8, rgba[3]]
    }).collect();
    let img = Image { w: glow.w, h: glow.h, px };
    let e = crate::io::texture::encode(&img, crate::io::texture::Fmt::Rgba8, true, path.rsplit('\\').next().unwrap_or(path));
    files.put(path, e.header);
    files.put(&format!("{path}mips"), e.mips);
}

/// Stock ks_mazda_mx5_na colours per lamp function (linear RGB).
const WARM: [f32; 3] = [0.888, 0.707, 0.434];
const RED: [f32; 3] = [1.0, 0.0, 0.0];
const AMBER: [f32; 3] = [1.0, 0.246, 0.0];

/// The colour a front lamp keeps from AC1: its COLOR's hue when that is
/// clearly coloured, saturation (1 - min / max) at least 0.6. The stock
/// headlamp WARM is 0.51, and AC1 white / warm headlamps sit at 0 .. 0.4
/// (ks_ferrari_250_gto 5, 4, 3; bmw_m3_e30 3, 2.3, 1.8). Selective-yellow
/// spot lamps are past it: avrp_falcon_xa_72's 300, 350, 0 drew white.
fn tint_of(c: [f32; 3]) -> Option<[f32; 3]> {
    let h = fx::hue(c);
    let hi = h[0].max(h[1]).max(h[2]);
    (hi > 0.0 && 1.0 - h[0].min(h[1]).min(h[2]) >= 0.6).then_some(h)
}

fn colour_props(m: &mut Msg, tint: Option<[f32; 3]>) {
    let w = tint.unwrap_or(WARM);
    for (n, c) in [("DaylightColor", w), ("LowBeamColor", w), ("HighBeamColor", w), ("ReverseLightColor", WARM),
                   ("RearLightColor", RED), ("BrakeLightColor", RED), ("RainFogLightColor", RED),
                   ("FrontIndicatorColor", AMBER), ("RearIndicatorColor", AMBER)] {
        set_prop(m, n, &[c[0], c[1], c[2], 0.0]);
    }
}

/// After the body is written: lamp masks and colours, lamp vertex colours,
/// backlight materials, the lighting system and the physical lights.
#[allow(clippy::too_many_arguments)]
pub fn write(files: &mut Files, id: &str, stem: &str, plan: &Plan, insts: &[Inst], f: &Frame, lp: &LampPlan,
             written: &[(String, Kind, usize, bool, String)], popups: bool, k: &Kn5, skin: Option<&Path>) -> Result<Vec<String>> {
    let base = format!("content\\cars\\{id}");
    let mut notes = Vec::new();
    // section name -> its function set (from any of its parts' nodes)
    let mut sec_funcs: BTreeMap<String, BTreeSet<Func>> = BTreeMap::new();
    let mut sec_level: BTreeMap<String, (u8, u8)> = BTreeMap::new();
    let mut sec_sheet: BTreeMap<String, u8> = BTreeMap::new();
    let mut sec_tint: BTreeMap<String, [f32; 3]> = BTreeMap::new();
    for s in plan.sections.iter().filter(|s| s.kind == Kind::Lamp) {
        let mut set = BTreeSet::new();
        for (ii, _) in &s.parts {
            let n = insts[*ii].node.to_lowercase();
            // a section holds one colour (its group tag carries it)
            if let Some(t) = lp.tints.get(&n) {
                sec_tint.insert(s.name.clone(), *t);
            }
            if let Some(fs) = lp.funcs.get(&n) {
                set.extend(fs.iter().copied());
            }
            // a section holds one level (its group tag carries it)
            if let Some(l) = lp.levels.get(&n) {
                sec_level.insert(s.name.clone(), *l);
            }
            if let Some(l) = lp.sheets.get(&n) {
                sec_sheet.insert(s.name.clone(), *l);
            }
        }
        sec_funcs.insert(s.name.clone(), set);
    }
    // the AC1 diffuse a lamp section shows (one texture over all its parts)
    let sec_diffuse: HashMap<String, String> = plan.sections.iter().filter(|s| s.kind == Kind::Lamp).filter_map(|s| {
        let names: BTreeSet<String> = s.parts.iter().filter_map(|(ii, _)| k.materials.get(insts[*ii].material)?.texture("txDiffuse").map(|t| crate::car::materials::unscaled(t).to_lowercase())).collect();
        (names.len() == 1).then(|| (s.name.clone(), names.into_iter().next().unwrap()))
    }).collect();
    let tex = crate::car::materials::Tex::new(k, id);
    let mut lit_done: HashMap<(String, bool), Option<Image>> = HashMap::default();
    let mut glow_done: HashMap<(String, bool, u8), Option<Image>> = HashMap::default();
    // ---- materials: masks + colours
    let mut tex_done: HashMap<([u8; 4], String), String> = HashMap::default();
    let mut tex_for = |files: &mut Files, rgba: [u8; 4], srgb: bool, glow: Option<(&str, &Image)>| -> String {
        let key = (rgba, glow.map(|g| g.0.to_string()).unwrap_or_default());
        if let Some(p) = tex_done.get(&key) {
            return p.clone();
        }
        let p = match glow {
            Some((n, g)) => {
                let p = format!("{base}\\texture\\lights\\ext_lights_f_{:02x}{:02x}{:02x}_{}.texture", rgba[0], rgba[1], rgba[2], n);
                patterned_texture(files, &p, rgba, g);
                p
            }
            None => {
                let p = format!("{base}\\texture\\lights\\ext_lights_f_{:02x}{:02x}{:02x}.texture", rgba[0], rgba[1], rgba[2]);
                fx::uniform_texture(files, &p, rgba, srgb);
                p
            }
        };
        tex_done.insert(key, p.clone());
        p
    };
    let mut patterned = 0;
    let mut lamp_secs = 0;
    let mut sec_mask: BTreeMap<String, ([[u8; 4]; 2], Option<Image>)> = BTreeMap::new();
    for (name, kind, _, _, mat) in written {
        if *kind != Kind::Lamp {
            continue;
        }
        let Some(fs) = sec_funcs.get(name) else { continue };
        let Some(mut m) = files.get(mat).and_then(|b| Msg::parse(b).ok()) else { continue };
        let (mut a, mut b) = masks(fs);
        if let Some(&(lb, lt)) = sec_level.get(name) {
            if a[1] == 255 {
                a[1] = mask_level(lb);
            }
            if a[0] == 255 {
                a[0] = mask_level(lt);
            }
        }
        if let Some(&s) = sec_sheet.get(name) {
            for c in a[..3].iter_mut().chain(b[..3].iter_mut()).filter(|c| **c > 0) {
                *c = (*c as u32 * mask_level(s) as u32 / 255) as u8;
            }
        }
        // the lens pattern: AC1 lights a lamp as its emissive times its
        // diffuse, so the diffuse's brightness says where the lamp glows
        // (ks_mazda_mx5_nd's tail discs and rings)
        let sec = plan.sections.iter().find(|s| s.name == *name);
        let glow = sec.zip(sec_diffuse.get(name)).and_then(|(s, d)| {
            let blended = s.parts.iter().all(|(ii, _)| k.materials.get(insts[*ii].material).is_some_and(crate::car::materials::blended));
            let lit = lit_done.entry((d.clone(), blended)).or_insert_with(|| tex.image(d, skin).map(|(img, _, _)| lit_texels(&img, blended))).as_ref()?;
            let top = own_top(lit, &lamp_surface(s, insts, f));
            // (AC1 draws nothing of it, lit or not)
            if top == 0 && blended {
                (a, b) = ([0, 0, 0, 255], [0, 0, 0, 255]);
            }
            let key = (d.clone(), blended, top);
            let n = format!("{}_{top}{}", crate::car::materials::slug(d), if blended { format!("a{:04x}", crate::car::materials::h64(d.as_bytes()) as u16) } else { String::new() });
            glow_done.entry(key).or_insert_with(|| glow_map(lit, top)).as_ref().map(|g| (n, g))
        });
        let glow = glow.as_ref().map(|(n, g)| (n.as_str(), *g));
        patterned += glow.is_some() as usize;
        sec_mask.insert(name.clone(), ([a, b], glow.map(|g| Image { w: g.1.w, h: g.1.h, px: g.1.px.clone() })));
        let pa = tex_for(files, a, true, glow);
        let pb = tex_for(files, b, true, glow);
        set_slot(&mut m, "FunctionMask1", &pa);
        set_slot(&mut m, "FunctionMask2", &pb);
        colour_props(&mut m, sec_tint.get(name).copied());
        files.put(mat, m.encode());
        lamp_secs += 1;
    }
    // ---- backlights: their own interior sections (alpha cut-outs kept),
    // lit through an emissive map = their colour map
    let (mut back, mut faint) = (0, 0);
    for s in plan.sections.iter().filter(|s| s.interior && s.kind != Kind::Led) {
        let col = s.parts.iter().find_map(|(ii, _)| lp.backlights.get(&insts[*ii].node.to_lowercase()).copied());
        // (or one that glows by itself)
        let own = k.materials.get(s.material).and_then(|m| m.prop("ksEmissive")).map(|p| p.v3).filter(|_| s.kind == Kind::Emissive);
        let Some(light) = col.or(own) else { continue };
        let Some((_, _, _, _, mat)) = written.iter().find(|w| w.0 == s.name) else { continue };
        let Some(mut m) = files.get(mat).and_then(|b| Msg::parse(b).ok()) else { continue };
        let light_max = light[0].max(light[1]).max(light[2]);
        // (AC1 lights what the picture shows: a dark one that the material
        // does without must not make the whole face glow)
        let pictured = k.materials.get(s.material).is_some_and(|m| m.texture("txDiffuse").is_some_and(|t| !t.is_empty()));
        if pictured && get_slot(&m, "Base_BaseColorMap").is_none_or(|p| p.is_empty()) {
            continue;
        }
        let print = crate::car::faint::section(&tex, k, s, insts, &m, skin, light_max);
        if print.is_none() && col.is_none() {
            continue;
        }
        let h = fx::hue(light);
        // AC1 draws txDiffuse x COLOR: the scale of every converted
        // ksEmissive (materials::EMISSIVE_SCALE), of a faint part as much of
        // it as its alpha lets through
        let top = print.as_ref().filter(|p| p.1.faint).map_or(1.0, |p| p.1.top);
        let level = crate::car::materials::cabin_glow(light_max * top);
        set_prop(&mut m, "Base_EmissiveColor", &[h[0], h[1], h[2], 0.0]);
        // (without it the map replaces the colour: a red light on white print
        // was white)
        set_prop(&mut m, "Modulation_BaseEmissive", &[1.0]);
        set_prop(&mut m, "Base_EmissiveIntensity", &[level]);
        if let Some((img, p)) = print {
            let maps = crate::car::faint::write(files, &format!("{base}\\texture\\lights\\{}_print", s.name.to_lowercase()), &img, p, light_max, crate::car::faint::tint(k, s), false, tex.most_colour());
            crate::car::faint::apply(&mut m, &maps, true);
            faint += 1;
        } else if let Some(t) = get_slot(&m, "Base_BaseColorMap") {
            set_slot(&mut m, "Base_EmissiveMap", &t);
            set_prop(&mut m, "Base_HasEmissiveMap", &[1.0]);
        }
        files.put(mat, m.encode());
        back += col.is_some() as usize;
    }
    if faint > 0 {
        notes.push(format!("lights: {faint} lit part(s) of the cabin that AC1 hardly draws or whose print is fine, cut by their light"));
    }
    // ---- vertex colours of the lamp sections, every LOD
    let ep = format!("{base}\\meshes\\{stem}_exterior.mesh");
    let lamp_names: HashSet<&str> = sec_funcs.keys().map(|s| s.as_str()).collect();
    let mut lamp_pts: Vec<([f32; 3], BTreeSet<Func>)> = Vec::new();
    let mut body: Vec<[[f32; 3]; 3]> = Vec::new();
    if let Some(mut top) = files.get(&ep).and_then(|b| Msg::parse(b).ok()) {
        for (li, i) in top.idx(5).into_iter().enumerate() {
            let lod = top.open(i)?;
            let pos = fx::stream(lod, 5);
            let nv = pos.len() / 3;
            if li == 0 {
                let ix = lod.bytes(11).map(crate::io::pb::varints).unwrap_or_default();
                body = ix.chunks_exact(3).filter(|t| t.iter().all(|v| (*v as usize) < nv)).map(|t| [0, 1, 2].map(|i| { let v = t[i] as usize; [pos[v * 3], pos[v * 3 + 1], pos[v * 3 + 2]] })).collect();
            }
            let mut col = fx::stream(lod, 13);
            col.resize(nv * 4, 0.0);
            for (name, vs) in fx::section_vertices(lod) {
                if !lamp_names.contains(name.as_str()) {
                    continue;
                }
                for v in vs {
                    let v = v as usize;
                    if v >= nv {
                        continue;
                    }
                    let (x, z) = (pos[v * 3], pos[v * 3 + 2]);
                    let (l, r) = if x.abs() < 0.02 { (1.0, 1.0) } else if x > 0.0 { (1.0, 0.0) } else { (0.0, 1.0) };
                    let rear = if z < 0.0 { 1.0 } else { 0.0 };
                    col[v * 4..v * 4 + 4].copy_from_slice(&[l / 255.0, r / 255.0, rear / 255.0, 1.0 / 255.0]);
                    if li == 0 {
                        lamp_pts.push(([pos[v * 3], pos[v * 3 + 1], pos[v * 3 + 2]], sec_funcs[&name].clone()));
                    }
                }
            }
            fx::set_stream(lod, 13, &col);
        }
        files.put(&ep, top.encode());
    }
    // ---- lighting system + physical lights
    let ap = format!("{base}\\{id}.actor");
    let Some(mut actor) = files.get(&ap).and_then(|b| Msg::parse(b).ok()) else { return Ok(notes) };
    let car = actor.msg_mut(103)?;
    let ls_path = car.str(101).unwrap_or_else(|| format!("{base}\\instruments\\{id}.carlightingsystem"));
    let tmpl = files.get(&ls_path).and_then(|b| Msg::parse(b).ok()).unwrap_or_default();
    let lit = lit_area(plan, insts, f, &sec_mask, &sec_funcs);
    let strong: BTreeMap<Func, f32> = lit.iter().map(|(f, l)| (*f, strength(*f, *l))).collect();
    if !strong.is_empty() {
        notes.push(format!("lights: intensities {}", strong.iter().map(|(f, v)| format!("{} {v}", f.tag())).collect::<Vec<_>>().join(", ")));
    }
    files.put(&ls_path, lighting_system(&tmpl, lp, popups, &strong).encode());
    car.set_str(101, &ls_path);
    // physical lights: front pair (low / high), rear pair (tail / brake), rain
    let mean = |pred: &dyn Fn(&[f32; 3], &BTreeSet<Func>) -> bool| -> Option<[f32; 3]> {
        let mut s = [0f64; 3];
        let mut n = 0.0;
        for (p, fs) in &lamp_pts {
            if pred(p, fs) {
                for k in 0..3 {
                    s[k] += p[k] as f64;
                }
                n += 1.0;
            }
        }
        (n > 0.0).then(|| [(s[0] / n) as f32, (s[1] / n) as f32, (s[2] / n) as f32])
    };
    let old: Vec<Msg> = car.subs(2);
    let rot_front = old.iter().find(|l| l.varint(6).unwrap_or(0) <= 1).and_then(|l| l.sub(3)).map(|t| fx::transform_of(&t).1).unwrap_or([-80.35, 0.0, 0.0]);
    let rot_rear = old.iter().find(|l| matches!(l.varint(6), Some(2) | Some(3))).and_then(|l| l.sub(3)).map(|t| fx::transform_of(&t).1).unwrap_or([116.5, 0.0, -180.0]);
    car.remove(2);
    let mut lights: Vec<Msg> = Vec::new();
    let mk = |name: &str, loc: u64, pos: [f32; 3], rot: [f32; 3], funcs: &[u64], colour: Option<[f32; 3]>| -> Msg {
        let mut l = Msg::default();
        l.set_str(1, name);
        for f in funcs {
            l.push(2, Val::Varint(*f));
        }
        l.push(3, Val::Msg(fx::transform(pos, rot)));
        if loc != 0 {
            l.set_varint(6, loc);
        }
        match colour {
            Some(c) => {
                l.push(7, Val::Msg(fx::vec_msg(&c)));
                l.set_varint(8, 1);
            }
            None => l.push(7, Val::Msg(Msg::default())),
        }
        l
    };
    let head = |p: &[f32; 3], fs: &BTreeSet<Func>| fs.contains(&Func::Low) && p[2] > 0.0;
    // the beam takes the headlamps' AC1 colour only when every low-beam
    // mesh has the same one
    let low: Vec<&String> = lp.funcs.iter().filter(|(_, s)| s.contains(&Func::Low)).map(|x| x.0).collect();
    let front_tint = low.first().and_then(|n| lp.tints.get(*n)).copied()
        .filter(|t| low.iter().all(|n| lp.tints.get(*n) == Some(t)));
    let tail = |p: &[f32; 3], fs: &BTreeSet<Func>| (fs.contains(&Func::Tail) || fs.contains(&Func::Brake)) && p[2] < 0.0;
    for (name, loc, left) in [("front left", 0u64, true), ("front right", 1, false)] {
        if let Some(c) = mean(&|p, fs| head(p, fs) && (p[0] > 0.0) == left) {
            let front = reach(lamp_pts.iter().filter(|(p, fs)| head(p, fs) && (p[0] > 0.0) == left).map(|(p, _)| p[2]).collect());
            let (c, moved) = beam_from(c, front, popups, &body);
            if moved > 0.0 && left {
                notes.push(format!("lights: the bodywork stood {:.0} cm before the headlamps' glass, the beams start before it", moved * 100.0));
            }
            let fun: Vec<u64> = [(Func::Low, 1u64), (Func::High, 2), (Func::Drl, 0)].iter().filter(|(f, _)| lp.has(*f)).map(|x| x.1).collect();
            lights.push(mk(name, loc, c, rot_front, &fun, Some(front_tint.unwrap_or(WARM))));
        }
    }
    for (name, loc, left) in [("rear left", 2u64, true), ("rear right", 3, false)] {
        if let Some(c) = mean(&|p, fs| tail(p, fs) && (p[0] > 0.0) == left) {
            let fun: Vec<u64> = [(Func::Tail, 3u64), (Func::Brake, 4)].iter().filter(|(f, _)| lp.has(*f)).map(|x| x.1).collect();
            lights.push(mk(name, loc, c, rot_rear, &fun, None));
        }
    }
    if let Some(c) = mean(&|p, fs| fs.contains(&Func::Fog) && p[2] < 0.0) {
        lights.push(mk("rear fog", 4, c, rot_rear, &[5], None));
    }
    let n_phys = lights.len();
    // stock field order: f2 lights after f1 cameras
    let at = car.fields.iter().position(|x| x.num > 2).unwrap_or(car.fields.len());
    for (k, l) in lights.into_iter().enumerate() {
        car.fields.insert(at + k, crate::io::pb::Field { num: 2, val: Val::Msg(l) });
    }
    files.put(&ap, actor.encode());
    notes.push(format!("lights: {lamp_secs} lamp section(s) with function masks ({patterned} patterned by their AC1 diffuse), {back} backlight material(s), {n_phys} physical light(s), lighting system {}",
        ls_path.rsplit('\\').next().unwrap_or("")));
    Ok(notes)
}

/// The `.carlightingsystem`: the stock ks_mazda_mx5_na layout (3 switch
/// stages, flashing high beam, shared brake / reverse / indicator / hazard /
/// rain sets) with only the functions this car has lamps for, at the
/// intensities `strong` (`strength`). The first stage is the switch's off
/// position: no tail lamps there (0 of 73 stock cars; daylight lamps on 36).
/// Unknown fields of the template (the donor's) are kept.
/// The front of a lamp: its foremost points but for the odd one.
fn reach(mut z: Vec<f32>) -> f32 {
    z.sort_by(f32::total_cmp);
    z.get(((z.len() as f32 * 0.98) as usize).min(z.len().saturating_sub(1))).copied().unwrap_or(0.0)
}

/// Where a headlamp's beam starts. The car's own body throws its shadow: a
/// beam that started in the middle of the lamp's mesh, 15 to 35 cm behind the
/// glass, had a wedge cut out of it on an Aventador. The game's 79
/// cars have it 2 cm behind the foremost glass (-7 to 19), and with pop-up
/// lamps 13 cm over and 8 cm behind where the lamp lies when shut (mx5_na,
/// countach). Ours starts at the glass, or before whatever of the body still
/// stands in its way. (the place, how far it had to go)
fn beam_from(mean: [f32; 3], front: f32, popups: bool, body: &[[[f32; 3]; 3]]) -> ([f32; 3], f32) {
    let c = if popups { [mean[0], mean[1] + 0.13, front - 0.08] } else { [mean[0], mean[1], front + 0.02] };
    let near: Vec<&[[f32; 3]; 3]> = body.iter().filter(|t| t.iter().any(|p| p[2] > c[2] - 0.05 && (p[0] - c[0]).abs() < 0.9 && (p[1] - c[1]).abs() < 0.7)).collect();
    // (ahead, to both sides, and to the road)
    let way = [(0.0f32, -0.05f32), (0.25, -0.05), (-0.25, -0.05), (0.0, -0.17), (0.0, 0.02)];
    let shut = |z: f32| way.iter().filter(|(x, y)| near.iter().any(|t| hits([c[0], c[1], z], [*x, *y, 1.0], t))).count();
    let mut go = 0.0;
    while go < 0.6 && shut(c[2] + go) > 1 {
        go += 0.03;
    }
    if go >= 0.6 { (c, 0.0) } else { ([c[0], c[1], c[2] + go], go) }
}

/// Does a ray meet a triangle ahead of it?
fn hits(o: [f32; 3], d: [f32; 3], t: &[[f32; 3]; 3]) -> bool {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (e, f) = (sub(t[1], t[0]), sub(t[2], t[0]));
    let p = cross(d, f);
    let det = dot(e, p);
    if det.abs() < 1e-12 {
        return false;
    }
    let s = sub(o, t[0]);
    let u = dot(s, p) / det;
    let q = cross(s, e);
    let v = dot(d, q) / det;
    (0.0..=1.0).contains(&u) && v >= 0.0 && u + v <= 1.0 && dot(f, q) / det > 1e-3
}

fn lighting_system(tmpl: &Msg, lp: &LampPlan, popups: bool, strong: &BTreeMap<Func, f32>) -> Msg {
    let at = |f: Func| strong.get(&f).copied().unwrap_or_else(|| strength(f, Lit::default()));
    let entry = |f: u64, on: f32, emitter: f32, blinker: Option<(&str, f32)>, popup: bool| -> Msg {
        let mut e = Msg::default();
        if f != 0 {
            e.set_varint(1, f);
        }
        e.set_f32(3, on);
        if let Some((_, t)) = blinker {
            e.set_varint(4, 1);
            e.set_f32(7, t);
            e.set_f32(9, t);
        }
        if emitter > 0.0 {
            e.set_f32(14, emitter);
        }
        e.set_f32(20, on);
        if let Some((name, _)) = blinker {
            e.set_str(27, name);
        }
        if popup {
            e.set_varint(28, 1);
        }
        e
    };
    let set = |cat: u64, entries: Vec<Msg>, auto_stop: f32| -> Msg {
        let mut s = Msg::default();
        if cat != 0 {
            s.set_varint(1, cat);
        }
        for e in entries {
            s.push(3, Val::Msg(e));
        }
        if auto_stop > 0.0 {
            s.set_f32(4, auto_stop);
        }
        s
    };
    let stage = |sets: Vec<Msg>| -> Msg {
        let mut s = Msg::default();
        for x in sets {
            s.push(1, Val::Msg(x));
        }
        s
    };
    let pop = popups;
    let (low, high, tail, drl) = (lp.has(Func::Low), lp.has(Func::High), lp.has(Func::Tail), lp.has(Func::Drl));
    let flash = |on: bool| set(6, if high { vec![entry(2, at(Func::High), 1.0, Some((if on { "ON_200ms_200ms" } else { "OFF_200ms_200ms" }, 0.2)), pop)] } else { vec![] }, 1.0);
    let mut stages = Vec::new();
    for st in 1..=3 {
        let mut e = Vec::new();
        if drl {
            e.push(entry(0, at(Func::Drl), 0.1, None, false));
        }
        if st >= 2 && low {
            e.push(entry(1, at(Func::Low), 0.3, None, pop));
        }
        if st == 3 && high {
            e.push(entry(2, at(Func::High), 1.0, None, pop));
        }
        if st >= 2 && tail {
            e.push(entry(3, at(Func::Tail), 0.1, None, false));
        }
        stages.push(stage(vec![set(2, e, 0.0), flash(st < 3)]));
    }
    let blink = Some(("ON_500ms_500ms", 0.5));
    let mut shared = Vec::new();
    if lp.has(Func::Brake) {
        shared.push(set(4, vec![entry(4, at(Func::Brake), 1.0, None, false)], 0.0));
    }
    if lp.has(Func::Reverse) {
        shared.push(set(9, vec![entry(6, at(Func::Reverse), 0.0, None, false)], 0.0));
    }
    if lp.has(Func::Indicator) {
        // only the ends that have indicator lamps
        let (f, r) = (lp.ind_front || !lp.ind_rear, lp.ind_rear || !lp.ind_front);
        let side = |fr: u64, rr: u64| -> Vec<Msg> {
            let mut v = Vec::new();
            if f { v.push(entry(fr, at(Func::Indicator), 0.0, blink, false)); }
            if r { v.push(entry(rr, at(Func::Indicator), 0.0, blink, false)); }
            v
        };
        shared.push(set(7, side(7, 9), 0.0));
        shared.push(set(8, side(8, 10), 0.0));
        let mut all = side(7, 9);
        all.extend(side(8, 10));
        shared.push(set(10, all, 0.0));
    }
    if lp.has(Func::Fog) {
        shared.push(set(5, vec![entry(5, at(Func::Fog), 1.0, None, false)], 0.0));
    }
    let mut out = Msg::default();
    for s in stages {
        out.push(1, Val::Msg(s));
    }
    out.push(2, Val::Msg(Msg::default()));
    // intensity filters: the template's, else the stock values
    match tmpl.get(7) {
        Some(v) => out.push(7, v.clone()),
        None => {
            let f: Vec<f32> = [30.0, 30.0, 30.0, 30.0, 50.0, 30.0, 30.0, 40.0, 40.0, 40.0, 40.0].iter().copied().chain(std::iter::repeat(0.0).take(8)).collect();
            out.push(7, Val::Bytes(crate::io::pb::f32_bytes(&f)));
        }
    }
    out.push(20, Val::Msg(stage(shared)));
    out.push(21, Val::Msg(Msg::default()));
    out.push(22, Val::Msg(Msg::default()));
    for (name, off, t) in [("ON_500ms_500ms", false, 0.5f32), ("ON_200ms_200ms", false, 0.2), ("OFF_200ms_200ms", true, 0.2)] {
        let mut b = Msg::default();
        b.set_str(1, name);
        if off {
            b.set_varint(2, 1);
        }
        b.set_f32(3, t);
        b.set_f32(4, t);
        out.push(23, Val::Msg(b));
    }
    for f in tmpl.fields.iter().filter(|f| ![1, 2, 5, 6, 7, 20, 21, 22, 23].contains(&f.num)) {
        out.fields.push(f.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glow_follows_the_lens_texture() {
        // a dark lens with one bright ring: the ring glows, the rest less
        let (w, h) = (64u32, 64u32);
        let px: Vec<u8> = (0..w * h).flat_map(|i| if (i / w) % 16 < 4 { [250u8, 20, 20, 255] } else { [60, 5, 5, 255] }).collect();
        let lit = lit_texels(&Image { w, h, px }, false);
        let at = |v: f32| ([0.1f32, v], 1.0f32, true);
        assert_eq!(own_top(&lit, &[at(0.01), at(0.15)]), 255);
        let g = glow_map(&lit, 255).expect("patterned");
        assert_eq!(g.px[0], 255);
        assert!(g.px[(8 * w * 4) as usize] < 80);
        // a lamp on the dark part alone is as bright as any
        let dark = own_top(&lit, &[at(0.15), at(0.16)]);
        assert!((58..68).contains(&dark), "{dark}");
        assert!(glow_map(&lit, dark).is_none(), "all of it at full");
        // a flat texture gives no pattern
        assert!(glow_map(&lit_texels(&Image { w, h, px: vec![200; (w * h * 4) as usize] }, false), 255).is_none());
        // AC1 lights no more of a blended one than it draws
        let half = Image { w: 2, h: 1, px: vec![200, 200, 200, 255, 200, 200, 200, 51] };
        assert_eq!((lit_texels(&half, false).px[4], lit_texels(&half, true).px[4]), (255, 51));
        let clear = lit_texels(&Image { w: 1, h: 1, px: vec![255, 255, 255, 0] }, true);
        assert_eq!(own_top(&clear, &[at(0.5)]), 0);
    }

    #[test]
    fn dash_parts_beside_the_cockpit_are_no_lamps() {
        // by nohesi_volkswagen_golf_r_mk8's steering wheel: its cluster, a
        // mirror's repeater, the third brake lamp, a headlamp
        let w = [0.35, 0.82, 0.46];
        assert!(in_cabin(([0.23, 0.86, 0.61], [0.47, 0.95, 0.62]), w, false));
        assert!(!in_cabin(([0.91, 0.94, 0.52], [1.04, 0.97, 0.70]), w, false));
        assert!(!in_cabin(([-0.22, 1.25, -1.76], [0.22, 1.26, -1.74]), w, false));
        // (a pair in one mesh is as wide as the car)
        assert!(!in_cabin(([-0.80, 0.80, 0.52], [0.80, 0.85, 0.70]), w, false));
        // a pane over a tell-tale, not over a lamp of the body
        let pane = ([0.23, 0.78, 0.65], [0.51, 0.88, 0.70]);
        assert!(over(pane, ([0.40, 0.86, 0.70], [0.41, 0.87, 0.70])) && !over(pane, ([0.79, 0.61, 0.87], [0.82, 0.65, 0.95])));
        // a lit headliner by the config's word, not a headlamp by the same
        assert!(in_cabin(([-0.6, 1.2, -1.3], [0.6, 1.4, 0.1]), w, true));
        assert!(!in_cabin(([-0.81, 0.58, 1.68], [0.81, 0.69, 1.93]), w, true));
        // what a config lights there
        let sec = |name: &str, k: &[(&str, &str)]| fx::CspSection { name: name.into(), keys: k.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() };
        let got = csp_backlights(&[sec("EMISSIVE_LIGHT_0", &[("NAME", "Dial"), ("COLOR", "2,2,1,.5")]), sec("EMISSIVE_LIGHT_1", &[("NAME", "Screen"), ("COLOR", "1"), ("OFF_COLOR", "2")]),
            sec("EMISSIVE_TURNSIGNAL_LEFT_0", &[("NAME", "leftturnint"), ("COLOR", "9,3,0")]),
            sec("EMISSIVE_1", &[("INPUT", "HEADLIGHTS"), ("NAME", "INT_CLUSTER"), ("COLOR", "3")]), sec("EMISSIVE_2", &[("INPUT", "GEAR_N"), ("NAME", "N"), ("COLOR", "3")])]);
        assert_eq!(got, [(vec!["dial".to_string()], [1.0, 1.0, 0.5], false), (vec!["screen".to_string()], [2.0; 3], true), (vec!["int_cluster".to_string()], [3.0; 3], false)]);
        assert_eq!(scripted(&[sec("SCRIPTABLE_DISPLAY_0", &[("MESHES", "INT_Cluster"), ("SCRIPT", "CLUSTER.lua")]), sec("SCRIPTABLE_DISPLAY_1", &[("ACTIVE", "0"), ("MESHES", "B")])]), ["int_cluster"]);
    }

    #[test]
    fn faint_sheets_are_lit_faintly() {
        // nohesi_mercedes_c63_amg_w204_blackseries: 255 x 0.02 at alpha 0.05
        // before a low beam of 100; one alone is as bright as any
        let set = |f: Func| [f].into_iter().collect::<BTreeSet<Func>>();
        let funcs: BTreeMap<String, BTreeSet<Func>> = [("sheet", Func::Low), ("bulb", Func::Low), ("alone", Func::Reverse)].map(|(n, f)| (n.to_string(), set(f))).into();
        let light: BTreeMap<String, f32> = [("sheet", 5.1), ("bulb", 100.0), ("alone", 3.0)].map(|(n, l)| (n.to_string(), l)).into();
        let alpha: BTreeMap<String, f32> = [("sheet", 0.05), ("alone", 0.1)].map(|(n, l)| (n.to_string(), l)).into();
        assert_eq!(sheet_levels(&light, &alpha, &funcs), [("sheet".to_string(), 8u8)].into());
    }

    #[test]
    fn lamp_reaching_both_ends() {
        // ks_alfa_romeo_gta front_lights_glass: 82 % at the front, 18 % at the rear
        let mut zs = vec![1.7; 82];
        zs.extend(vec![-2.0; 18]);
        assert!(reaches_both(&zs));
        // a headlamp with a few vertices at the axle line is not
        let mut zs = vec![1.7; 95];
        zs.extend(vec![0.0; 5]);
        assert!(!reaches_both(&zs));
        // a rear lamp with a 5 % sliver reaching forward is not
        let mut zs = vec![-1.9; 95];
        zs.extend(vec![0.5; 5]);
        assert!(!reaches_both(&zs));
    }

    #[test]
    fn csp_lamps_by_range_and_fallback() {
        // nohesi_ford_mustang_gtd's config
        let sec = |name: &str, k: &[(&str, &str)]| fx::CspSection { name: name.into(), keys: k.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() };
        let run = sec("EMISSIVE_TURNSIGNAL_LEFT_0", &[("RANGE_PREFIX", "EXT_TL_L_"), ("RANGE_START_INDEX", "0"), ("RANGE_END_INDEX", "2"),
            ("COLOR", "50,4,0,1"), ("FALLBACK_HEADLIGHTS_COLOR", "50,4,0,0.25"), ("FALLBACK_BRAKES_COLOR", "50,4,0,.7")]);
        let row: Vec<String> = (0..3).map(|i| format!("ext_tl_l_{i}")).collect();
        assert_eq!(csp_lamps(&[run]), [(row.clone(), Some(Func::Indicator), false), (row.clone(), Some(Func::Drl), true), (row, Some(Func::Brake), true)]);
        // a section without a type is what its fallback says, one switched off nothing
        let stop = |on: &str| sec("EMISSIVE_1", &[("ACTIVE", on), ("NAME", "EXT_TL_CHMSL"), ("FALLBACK_BRAKES_COLOR", "50,5,0,3")]);
        assert_eq!(csp_lamps(&[stop("1"), stop("0")]), [(vec!["ext_tl_chmsl".to_string()], Some(Func::Brake), true)]);
        assert_eq!(csp_lamps(&[sec("EMISSIVE_LIGHT_0", &[("NAME", "A"), ("FALLBACK_BRAKES_COLOR", "0")])]), [(vec!["a".to_string()], None, false)]);
    }

    #[test]
    fn interior_of_a_lamp_is_a_lamp() {
        assert!(exterior_lamp_part("GEO_light_interior"));
        assert!(!exterior_lamp_part("INT_light_dash"));
        assert!(!exterior_lamp_part("interior_display"));
        assert!(!exterior_lamp_part("GEO_interior"));
    }

    #[test]
    fn brake_tail_levels() {
        // ks_toyota_gt86: RearLight_0 400 / 12, CENTRAL_light 300 / 0, RearLight_1 15 / 6
        let raw: BTreeMap<String, (f32, f32)> = [("rearlight_0", (400.0, 12.0)), ("central_light", (300.0, 0.0)), ("rearlight_1", (15.0, 6.0))]
            .into_iter().map(|(n, v)| (n.to_string(), v)).collect();
        let l = levels(&raw);
        assert_eq!(l.get("rearlight_0"), None); // the brightest of both: full
        assert_eq!(l.get("central_light"), None); // 300 / 400 rounds to 0 steps
        assert_eq!(l.get("rearlight_1"), Some(&(5, 1)));
        assert_eq!(mask_level(0), 255);
        assert!(mask_level(1) > 180 && mask_level(1) < 195, "{}", mask_level(1));
    }

    #[test]
    fn mask_channels() {
        let s: BTreeSet<Func> = [Func::Low, Func::High].into_iter().collect();
        assert_eq!(masks(&s), ([0, 255, 255, 255], [0, 0, 0, 255]));
        let s: BTreeSet<Func> = [Func::Tail, Func::Brake].into_iter().collect();
        assert_eq!(masks(&s).0, [255, 255, 0, 255]);
        let s: BTreeSet<Func> = [Func::Indicator, Func::Fog].into_iter().collect();
        assert_eq!(masks(&s), ([0, 0, 255, 255], [255, 0, 0, 255]));
    }

    #[test]
    fn lamps_as_bright_as_stock_ones() {
        // a dark picture on glass (ks_corvette_c7_stingray), a bright small
        // lamp, six full panes (nohesi_ford_mustang_gtd), none
        let e = |f: Func, peak: f32, area: f32| strength(f, Lit { peak, area }) * peak;
        assert!(e(Func::Tail, 0.23, 90.0) > 0.5 && (e(Func::Tail, 0.76, 60.0) - 0.8).abs() < 0.02);
        assert!(e(Func::Brake, 1.0, 830.0) < 3.0 && e(Func::Brake, 0.45, 60.0) > 9.0);
        // a brake lamp stays well over the tail lamp of the same pane
        assert!(strength(Func::Brake, Lit { peak: 1.0, area: 800.0 }) > 5.0 * strength(Func::Tail, Lit { peak: 1.0, area: 800.0 }));
        assert_eq!(strength(Func::Tail, Lit::default()), 0.8);
        assert!(strength(Func::Tail, Lit { peak: 0.001, area: 1.0 }) <= 8.0 && strength(Func::High, Lit { peak: 0.1, area: 1.0 }) == 30.0 && strength(Func::Brake, Lit { peak: 1.0, area: 1e6 }) >= 1.0);
    }

    #[test]
    fn system_only_has_functions_with_lamps() {
        let mut lp = LampPlan::default();
        lp.funcs.insert("head".into(), [Func::Low, Func::High].into_iter().collect());
        lp.funcs.insert("back".into(), [Func::Tail].into_iter().collect());
        let m = lighting_system(&Msg::default(), &lp, false, &[(Func::Low, 1.5)].into_iter().collect());
        assert_eq!(m.subs(1).len(), 3);
        // the switch's off position lights nothing, the next low beam and tail
        let main = |i: usize| -> Vec<(u64, f32, f32)> { m.subs(1)[i].subs(1)[0].subs(3).iter().map(|e| (e.varint(1).unwrap_or(0), e.f32(3).unwrap(), e.f32(20).unwrap())).collect() };
        assert_eq!((main(0), main(1)), (vec![], vec![(1, 1.5, 1.5), (3, 0.8, 0.8)]));
        // no brake / indicator lamps: an empty shared stage
        assert!(m.sub(20).unwrap().subs(1).is_empty());
        assert_eq!(m.subs(23).len(), 3);
    }

    #[test]
    fn tokens_split_words() {
        assert_eq!(tokens("FrontLight_L01"), vec!["front", "light"]);
        assert_eq!(tokens("TURN_signal-RR2"), vec!["turn", "signal", "rr"]);
    }

    #[test]
    fn name_keywords_from_the_corpus() {
        assert_eq!(name_func("TURN_LF"), Some(Func::Indicator));
        assert_eq!(name_func("Reverse_L"), Some(Func::Reverse));
        assert_eq!(name_func("highbeam_R"), Some(Func::High));
        assert_eq!(name_func("lowbeam_R"), Some(Func::Low));
        assert_eq!(name_func("body_shell"), None);
    }

    #[test]
    fn low_beam_word_holding_a_high_beam_word_is_low() {
        // Italian: anabbaglianti = low beams, abbaglianti = high beams
        assert_ne!(name_func("FARI_ANABBAGLIANTI_L"), Some(Func::High));
        assert_ne!(name_func("anabbaglianti"), Some(Func::High));
        // both words, or a low-beam and a high-beam keyword: low
        assert_eq!(name_func("lowbeam_highbeam"), Some(Func::Low));
        assert_eq!(name_func("hb_lowbeam_L"), Some(Func::Low));
    }

    #[test]
    fn a_beam_starts_before_the_glass_and_the_body() {
        // a wall of bodywork from x 0.2 to 1, up to a height, 20 cm before the lamp
        let wall = |top: f32, z: f32| vec![[[0.2, 0.0, z], [1.0, 0.0, z], [0.2, top, z]], [[1.0, 0.0, z], [1.0, top, z], [0.2, top, z]]];
        let mean = [0.64, 0.5, 1.96];
        // nothing in the way: at the glass
        let at = |c: [f32; 3], z: f32| (c[2] - z).abs() < 1e-3 && c[..2] == mean[..2];
        let (c, go) = beam_from(mean, 2.11, false, &wall(0.3, 2.3));
        assert!(at(c, 2.13) && go == 0.0);
        // a bumper as high as the lamp: before it
        let (c, go) = beam_from(mean, 2.11, false, &wall(0.9, 2.3));
        assert!(c[2] > 2.3 && c[2] < 2.36 && go > 0.1, "{c:?} {go}");
        // a wall without end: back to the glass rather than far off
        let many: Vec<_> = (0..30).flat_map(|k| wall(0.9, 2.2 + k as f32 * 0.03)).collect();
        assert!(at(beam_from(mean, 2.11, false, &many).0, 2.13));
        // a pop-up lamp is higher when it is open
        let c = beam_from([0.52, 0.57, 1.68], 1.89, true, &[]).0;
        assert!((c[1] - 0.70).abs() < 0.01 && (c[2] - 1.81).abs() < 0.01);
        assert!((reach((0..100).map(|k| k as f32 * 0.01).chain([9.0]).collect()) - 0.99).abs() < 0.03);
    }

    /// Where the lights of cars stand against their lamps: ACECONV_LAMPS =
    /// a package, ACECONV_CARS = ids (the game's own all without it).
    #[test]
    #[ignore]
    fn lights_against_lamps_of() {
        let pkg = crate::io::kspkg::Pkg::open(std::path::Path::new(&std::env::var("ACECONV_LAMPS").unwrap())).unwrap();
        let want = std::env::var("ACECONV_CARS").unwrap_or_default();
        let list: Vec<String> = pkg.entries.iter().map(|e| e.path.replace('/', "\\")).filter(|p| p.starts_with("content\\cars\\") && p.ends_with(".actor") && p.matches('\\').count() == 3).collect();
        for p in list.iter().filter(|p| want.is_empty() || want.split(',').any(|w| p.contains(w))) {
            let Some(a) = pkg.find(p).and_then(|e| pkg.read(e).ok()).and_then(|b| Msg::parse(&b).ok()) else { continue };
            let Some(car) = a.sub(103) else { continue };
            let id = p.split('\\').nth(2).unwrap();
            let Some(mp) = list_mesh(&pkg, id) else { println!("{id}: no mesh"); continue };
            let Some(top) = pkg.find(&mp).and_then(|e| pkg.read(e).ok()).and_then(|b| Msg::parse(&b).ok()) else { continue };
            let Some(lod) = top.subs(5).into_iter().next() else { continue };
            let (pos, col) = (fx::stream(&lod, 5), fx::stream(&lod, 13));
            let nose = pos.chunks_exact(3).map(|q| q[2]).fold(f32::MIN, f32::max);
            for l in car.subs(2) {
                if l.varint(6).unwrap_or(0) > 1 { continue; }
                let Some(t) = l.sub(3) else { continue };
                let (c, r) = fx::transform_of(&t);
                // (the front lamp vertices of that side)
                let z: Vec<f32> = pos.chunks_exact(3).zip(col.chunks_exact(4)).filter(|(q, k)| k[3] > 0.003 && k[3] < 0.005 && k[2] < 0.002 && q[0] * c[0] > 0.0).map(|(q, _)| q[2]).collect();
                let (lo, hi, mean) = (z.iter().copied().fold(f32::MAX, f32::min), z.iter().copied().fold(f32::MIN, f32::max), z.iter().sum::<f32>() / z.len().max(1) as f32);
                // (of 25 ways ahead and a little down, how many its own body shuts,
                // from the light and from the middle of the lamp)
                let ix = lod.bytes(11).map(crate::io::pb::varints).unwrap_or_default();
                let body: Vec<[[f32; 3]; 3]> = ix.chunks_exact(3).map(|t| [0, 1, 2].map(|i| { let v = t[i] as usize; [pos[v * 3], pos[v * 3 + 1], pos[v * 3 + 2]] })).filter(|t| t.iter().any(|q| q[2] > 1.0)).collect();
                let shut = |o: [f32; 3]| (0..25).filter(|k| { let d = [(k % 5) as f32 * 0.2 - 0.4, 0.02 - (k / 5) as f32 * 0.06, 1.0]; body.iter().any(|t| hits(o, d, t)) }).count();
                let m = |k: usize| pos.chunks_exact(3).zip(col.chunks_exact(4)).filter(|(q, c4)| c4[3] > 0.003 && c4[3] < 0.005 && c4[2] < 0.002 && q[0] * c[0] > 0.0 && q[2] > 0.0).map(|(q, _)| q[k]).sum::<f32>() / z.iter().filter(|z| **z > 0.0).count().max(1) as f32;
                print!("shut {}/25 (from the lamp's middle {}/25) ", shut([c[0], c[1], c[2]]), shut([m(0), m(1), m(2)]));
                println!("{id}: light {:.2} {:.2} {:.2} turned {:.0} | lamp z {lo:.2}..{hi:.2} mean {mean:.2} ({}) | nose {nose:.2} | light behind lamp's front {:.2}, behind nose {:.2}", c[0], c[1], c[2], r[0], z.len(), hi - c[2], nose - c[2]);
            }
        }
    }
    fn list_mesh(pkg: &crate::io::kspkg::Pkg, id: &str) -> Option<String> {
        pkg.entries.iter().map(|e| e.path.replace('/', "\\")).find(|p| p.starts_with(&format!("content\\cars\\{id}\\")) && p.ends_with("_exterior.mesh"))
    }
}
