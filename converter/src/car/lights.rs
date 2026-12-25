//! Car lamps (requirements car-lights-leds-display.md): which AC1 meshes are
//! which lamp, their EVO lamp materials, the lighting system and the actor's
//! physical lights.
//!
//! # What the game wants (read off stock cars)
//!
//! - A lamp material (VehicleLight for reflectors / housings, VehicleGlass
//!   for lenses) carries two RGBA8 function masks. `FunctionMask1`: at the
//!   front R high beam, G low beam, B daylight; at the rear R rain-fog, G
//!   brake, B tail. `FunctionMask2`: B indicator, G reverse, R special
//!   (measured on ks_mazda_mx5_na: its F_1 R channel is lit only on the
//!   right rear lamp, where its only rain-fog lamp is; F_2 G only on the left
//!   rear, its reverse lamp; F_2 B on all four indicators).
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
//!   that glow and is no backlight.
//!
//! # Ours
//!
//! - Each mesh's function set gets a section (and material) of its own, so
//!   one uniform mask per material paints exactly AC1's per-mesh functions
//!   over the lamp's UV area (mask painting resolution: one 128 x 128 page).
//!   A CSP indicator on a mesh that is also another lamp (CSP lights a UV
//!   part of it) is dropped: the whole lamp would blink.
//! - Intensities and colours: the stock ks_mazda_mx5_na values (the stock
//!   twin of the AC1 Miata) per function; the AC1 colour only says whether a
//!   lamp is lit at all.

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

/// Every lamp a CSP config declares: (mesh names, kind) per `[EMISSIVE_*]`
/// section and per `@` line of the other sections (`[CustomEmissive]`,
/// with the section's or the line's own `Meshes`).
pub fn csp_lamps(secs: &[fx::CspSection]) -> Vec<(Vec<String>, Option<Func>)> {
    let mut hits = Vec::new();
    for s in secs {
        if let Some(t) = s.name.strip_prefix("EMISSIVE_") {
            if let Some(k) = csp_kind(t) {
                let names = s.get("NAME").or(s.get("MESHES")).map(fx::name_list).unwrap_or_default();
                hits.push((names, k));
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
                hits.push((if inline.is_empty() { own.clone() } else { inline }, kk));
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
    let li = car.ini("lights.ini");
    let mut declared_high = false;
    let mut raw_levels: BTreeMap<String, (f32, f32)> = BTreeMap::new();
    let mut raw_colour: BTreeMap<String, [f32; 3]> = BTreeMap::new();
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
            if cockpit(&n) || (!brake && dashy(&n) && !exterior_lamp_part(&n)) {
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
    // CSP config: indicators and the functions vanilla AC1 lacks
    if let Some((path, secs)) = fx::csp_config(car) {
        let before = p.funcs.len();
        for (names, k) in csp_lamps(&secs) {
            for n in names {
                if !cen.contains_key(&n) || cockpit(&n) || dashy(&n) {
                    continue;
                }
                let fr = front(&n);
                let fun = k.map(|x| vec![x]).unwrap_or_else(|| by_pos(&n));
                if fun.contains(&Func::High) && fr {
                    declared_high = true;
                }
                add(&mut p, &n, &fun, "csp");
            }
        }
        p.notes.push(format!("lights: CSP config {} ({} lamp mesh(es) more)", path.display(), p.funcs.len().saturating_sub(before)));
    }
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
    for s in p.funcs.values_mut() {
        let main = [Func::Low, Func::High, Func::Tail, Func::Brake, Func::Drl].iter().any(|f| s.contains(f));
        if s.contains(&Func::Indicator) && main {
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
    let (mut a, mut b) = ([0u8, 0, 0, 255], [0u8, 0, 0, 255]);
    for f in s {
        match f {
            Func::High | Func::Fog => a[0] = 255,
            Func::Low | Func::Brake => a[1] = 255,
            Func::Drl | Func::Tail => a[2] = 255,
            Func::Reverse => b[1] = 255,
            Func::Indicator => b[2] = 255,
        }
    }
    (a, b)
}

/// Where an AC1 lamp texture glows, 0..1 per texel (grey image, at most
/// 512 px): its brightest channel (sRGB) over the 95th percentile of the
/// texels that are not black, capped at 1. None when the texture is flat
/// (a uniform mask says the same) or black.
pub fn glow_map(img: &Image) -> Option<Image> {
    let img = crate::io::texture::resize_to(img, 512, true);
    let v: Vec<u8> = img.px.chunks_exact(4).map(|c| c[0].max(c[1]).max(c[2])).collect();
    let mut lit: Vec<u8> = v.iter().copied().filter(|&x| x > 5).collect();
    if lit.len() < 16 {
        return None;
    }
    lit.sort_unstable();
    let top = lit[lit.len() * 95 / 100].max(1) as f32;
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
pub fn write(files: &mut Files, id: &str, stem: &str, plan: &Plan, insts: &[Inst], lp: &LampPlan,
             written: &[(String, Kind, usize, bool, String)], popups: bool, k: &Kn5, skin: Option<&Path>) -> Result<Vec<String>> {
    let base = format!("content\\cars\\{id}");
    let mut notes = Vec::new();
    // section name -> its function set (from any of its parts' nodes)
    let mut sec_funcs: BTreeMap<String, BTreeSet<Func>> = BTreeMap::new();
    let mut sec_level: BTreeMap<String, (u8, u8)> = BTreeMap::new();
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
        }
        sec_funcs.insert(s.name.clone(), set);
    }
    // the AC1 diffuse a lamp section shows (one texture over all its parts)
    let sec_diffuse: HashMap<String, String> = plan.sections.iter().filter(|s| s.kind == Kind::Lamp).filter_map(|s| {
        let names: BTreeSet<String> = s.parts.iter().filter_map(|(ii, _)| k.materials.get(insts[*ii].material)?.texture("txDiffuse").map(|t| t.to_lowercase())).collect();
        (names.len() == 1).then(|| (s.name.clone(), names.into_iter().next().unwrap()))
    }).collect();
    let tex = crate::car::materials::Tex::new(k, id);
    let mut glow_done: HashMap<String, Option<Image>> = HashMap::default();
    // ---- materials: masks + colours
    let mut tex_done: HashMap<([u8; 4], String), String> = HashMap::default();
    let mut tex_for = |files: &mut Files, rgba: [u8; 4], srgb: bool, glow: Option<(&str, &Image)>| -> String {
        let key = (rgba, glow.map(|g| g.0.to_string()).unwrap_or_default());
        if let Some(p) = tex_done.get(&key) {
            return p.clone();
        }
        let p = match glow {
            Some((n, g)) => {
                let p = format!("{base}\\texture\\lights\\ext_lights_f_{:02x}{:02x}{:02x}_{}.texture", rgba[0], rgba[1], rgba[2], crate::car::materials::slug(n));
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
    for (name, kind, _, _, mat) in written {
        if *kind != Kind::Lamp {
            continue;
        }
        let Some(fs) = sec_funcs.get(name) else { continue };
        let Some(mut m) = files.get(mat).and_then(|b| Msg::parse(b).ok()) else { continue };
        let (mut a, b) = masks(fs);
        if let Some(&(lb, lt)) = sec_level.get(name) {
            if a[1] == 255 {
                a[1] = mask_level(lb);
            }
            if a[2] == 255 {
                a[2] = mask_level(lt);
            }
        }
        // the lens pattern: AC1 lights a lamp as its emissive times its
        // diffuse, so the diffuse's brightness says where the lamp glows
        // (ks_mazda_mx5_nd's tail discs and rings)
        let glow = sec_diffuse.get(name).and_then(|d| {
            glow_done.entry(d.clone()).or_insert_with(|| tex.image(d, skin).and_then(|(img, _, _)| glow_map(&img))).as_ref().map(|g| (d.as_str(), g))
        });
        patterned += glow.is_some() as usize;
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
    let mut back = 0;
    for s in plan.sections.iter().filter(|s| s.interior && s.kind != Kind::Led) {
        let col = s.parts.iter().find_map(|(ii, _)| lp.backlights.get(&insts[*ii].node.to_lowercase()).copied());
        let Some(col) = col else { continue };
        let Some((_, _, _, _, mat)) = written.iter().find(|w| w.0 == s.name) else { continue };
        let Some(mut m) = files.get(mat).and_then(|b| Msg::parse(b).ok()) else { continue };
        let h = fx::hue(col);
        // AC1 draws txDiffuse x COLOR: the scale of every converted
        // ksEmissive (materials::EMISSIVE_SCALE)
        let k = (col[0].max(col[1]).max(col[2]) * crate::car::materials::EMISSIVE_SCALE).clamp(0.1, 4.0);
        set_prop(&mut m, "Base_EmissiveColor", &[h[0], h[1], h[2], 0.0]);
        set_prop(&mut m, "Base_EmissiveIntensity", &[k]);
        if let Some(t) = get_slot(&m, "Base_BaseColorMap") {
            set_slot(&mut m, "Base_EmissiveMap", &t);
            set_prop(&mut m, "Base_HasEmissiveMap", &[1.0]);
        }
        files.put(mat, m.encode());
        back += 1;
    }
    // ---- vertex colours of the lamp sections, every LOD
    let ep = format!("{base}\\meshes\\{stem}_exterior.mesh");
    let lamp_names: HashSet<&str> = sec_funcs.keys().map(|s| s.as_str()).collect();
    let mut lamp_pts: Vec<([f32; 3], BTreeSet<Func>)> = Vec::new();
    if let Some(mut top) = files.get(&ep).and_then(|b| Msg::parse(b).ok()) {
        for (li, i) in top.idx(5).into_iter().enumerate() {
            let lod = top.open(i)?;
            let pos = fx::stream(lod, 5);
            let nv = pos.len() / 3;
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
    files.put(&ls_path, lighting_system(&tmpl, lp, popups).encode());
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
/// rain sets) with only the functions this car has lamps for. Unknown
/// fields of the template (the donor's) are kept.
fn lighting_system(tmpl: &Msg, lp: &LampPlan, popups: bool) -> Msg {
    let entry = |f: u64, on: f32, glass: f32, emitter: f32, blinker: Option<(&str, f32)>, popup: bool| -> Msg {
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
        e.set_f32(20, glass);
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
    let flash = |on: bool| set(6, if high { vec![entry(2, 20.0, 0.6, 1.0, Some((if on { "ON_200ms_200ms" } else { "OFF_200ms_200ms" }, 0.2)), pop)] } else { vec![] }, 1.0);
    let mut stages = Vec::new();
    for st in 1..=3 {
        let mut e = Vec::new();
        if drl {
            e.push(entry(0, 1.0, 0.05, 0.1, None, false));
        }
        if st >= 2 && low {
            e.push(entry(1, 2.0, 0.1, 0.3, None, pop));
        }
        if st == 3 && high {
            e.push(entry(2, 20.0, 0.6, 1.0, None, pop));
        }
        if tail {
            e.push(entry(3, 3.0, 0.1, 0.1, None, false));
        }
        stages.push(stage(vec![set(2, e, 0.0), flash(st < 3)]));
    }
    let blink = Some(("ON_500ms_500ms", 0.5));
    let mut shared = Vec::new();
    if lp.has(Func::Brake) {
        shared.push(set(4, vec![entry(4, 20.0, 0.6, 1.0, None, false)], 0.0));
    }
    if lp.has(Func::Reverse) {
        shared.push(set(9, vec![entry(6, 6.0, 0.6, 0.0, None, false)], 0.0));
    }
    if lp.has(Func::Indicator) {
        // only the ends that have indicator lamps
        let (f, r) = (lp.ind_front || !lp.ind_rear, lp.ind_rear || !lp.ind_front);
        let side = |fr: u64, rr: u64| -> Vec<Msg> {
            let mut v = Vec::new();
            if f { v.push(entry(fr, 3.0, 0.3, 0.0, blink, false)); }
            if r { v.push(entry(rr, 20.0, 1.0, 0.0, blink, false)); }
            v
        };
        shared.push(set(7, side(7, 9), 0.0));
        shared.push(set(8, side(8, 10), 0.0));
        let mut all = side(7, 9);
        all.extend(side(8, 10));
        shared.push(set(10, all, 0.0));
    }
    if lp.has(Func::Fog) {
        shared.push(set(5, vec![entry(5, 20.0, 0.6, 1.0, None, false)], 0.0));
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
        let g = glow_map(&Image { w, h, px }).expect("patterned");
        assert_eq!(g.px[0], 255);
        assert!(g.px[(8 * w * 4) as usize] < 80);
        // a flat texture gives no pattern
        assert!(glow_map(&Image { w, h, px: vec![200; (w * h * 4) as usize] }).is_none());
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
        assert_eq!(masks(&s), ([255, 255, 0, 255], [0, 0, 0, 255]));
        let s: BTreeSet<Func> = [Func::Tail, Func::Brake].into_iter().collect();
        assert_eq!(masks(&s).0, [0, 255, 255, 255]);
        let s: BTreeSet<Func> = [Func::Indicator].into_iter().collect();
        assert_eq!(masks(&s).1, [0, 0, 255, 255]);
    }

    #[test]
    fn system_only_has_functions_with_lamps() {
        let mut lp = LampPlan::default();
        lp.funcs.insert("head".into(), [Func::Low, Func::High].into_iter().collect());
        let m = lighting_system(&Msg::default(), &lp, false);
        assert_eq!(m.subs(1).len(), 3);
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
}
