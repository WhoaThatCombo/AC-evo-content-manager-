//! AC1 kn5 materials -> EVO `.material` files and textures.
//!
//! # Kinds (which section family a part goes to; ours)
//!
//! From AC1 shader semantics and names: car paint (`ksPerPixelMultiMap_damage_dirt`,
//! or a material whose diffuse an AC1 skin replaces and whose name says
//! paint / skin / body), glass (alpha-blended reflective / `ksWindscreen`
//! glass), lamps (meshes `lights.ini` names with a real colour, outside the
//! cockpit and not a needle / gauge part), mirrors (`mirrors.ini`), brake
//! discs (`ksBrakeDisc`), tyres / rims / rim blur (the wheel stage), emissive
//! cockpit parts (`ksEmissive` set) and everything else ("generic").
//!
//! # PBR values (ours, literature-based)
//!
//! - roughness from the Blinn-Phong exponent n: GGX alpha = sqrt(2 / (n + 2))
//!   (the usual Blinn-Phong <-> Beckmann / GGX correspondence, Walter et al.
//!   2007), perceptual roughness = sqrt(alpha); a weak `ksSpecular` (under
//!   0.5) moves it up to half way towards 1; `txMaps` (multimap) G scales the
//!   exponent and R the specular per texel, baked into a roughness map
//!   (stock: a roughness map replaces the scalar);
//! - outside the cabin, colour and metalness are what AC1 shows: its light
//!   and its reflection (`Tone`, `Shine`, `reflection`; lamps, rims, body
//!   parts); the rest of this list is the cabin's rule;
//! - metalness from the Fresnel F0 AC1 calls `fresnelC`, capped at the
//!   material's `fresnelMaxLevel` (AC1 never reflects more than that: the
//!   Impala's leather has fresnelC 0.8 under a 0.085 cap and is matte in
//!   AC1): dielectrics are about 0.04, metals 0.5 and up; smoothstep
//!   0.15..0.5, raised for names that say chrome / metal; no reflection in
//!   AC1 (no or a zero fresnelMaxLevel) is never metal;
//! - base colour: the diffuse map; (ksDiffuse + ksAmbient) under 0.6 darkens
//!   it proportionally (AC1's way of making a part darker); a near-black
//!   map gives the stock black level (0.05) on a non-metal and its AC1
//!   reflection level on a metal (black-diffuse chrome), a missing one a
//!   neutral 0.18 grey;
//! - alpha-tested / alpha-blended non-glass parts: blendMode 2 with the
//!   diffuse alpha as opacity map, as stock decals do, and the matching
//!   MaterialData blend state (root f2 1, alpha to coverage: `sync_blend`;
//!   without it the cut-out drew as a solid square). No renderOrder: stock
//!   car decals carry none and sit 0.3..4 mm over the body (median 2 mm
//!   over 26 stock cars), the AC1 decal meshes we keep 1.4 mm;
//! - the AC1 damage shader's dust, scratch, zone and dent maps go to the
//!   stock body shader's damage / dirt slots (`damage_dirt`), as every
//!   stock EXT_SKIN carries its own; AO stays in the base map, where AC1
//!   bakes it (no AC1 shader has an AO slot; Kunos INT_OCC_* cabins);
//! - coloured AC1 glass keeps its colour map on VehicleGlass
//!   (`glass_colour`), a lens its picture (`picture_lens`);
//! - the stock finishing layers (`finish_layers`): stock car materials get
//!   much of their finish from shared fine detail under
//!   `content\cars\common_assets\textures` (leather grain, cloth weave,
//!   carbon twill, flakes noise on plastics and metals, orange peel in the
//!   paint's clear coat; the Scuff_* roughness-variation layer). Per
//!   surface class (`surface_of`: paint / rim by kind, else the CSP library
//!   template, the material name, its texture names) the class's most
//!   common stock layer, at the stock median UV scale and strengths
//!   (`recipe`), goes on the Green layer - only where AC1 has no detail map
//!   of its own, which stays on Blue (`apply_detail`) - and the class's
//!   scuff layer on Scuff_*. The textures are referenced by their game path,
//!   never copied;
//! - everything is clamped into the range stock car materials of the same
//!   shader use (measured over the extracted stock cars: UberVehicleMaterial
//!   Base_Roughness p10..p90 0.15..0.65, Base_Reflectance 0.5, VehicleGlass
//!   Basecolor alpha 0.24..0.72).

use anyhow::{anyhow, Result};
use crate::det::{HashMap, HashSet};
use rayon::prelude::*;
use std::borrow::Cow;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::ac1::kn5::{Kn5, Material};
use crate::files::Files;
use crate::io::material::{set_prop, set_slot};
use crate::io::pb::Msg;
use crate::io::texture::{self, Fmt, Image};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Paint,
    Glass,
    Lamp,
    Mirror,
    Emissive,
    Disc,
    Tyre,
    RimBlur,
    Rim,
    Generic,
    /// a shift light / dash LED (car functions stage: VehicleLed + LedMask)
    Led,
    /// a clear lamp lens (glass over a lamp that lights.ini does not name):
    /// stock EXT_LIGHTS_GLASS*, VehicleGlass with the lamp-lens parameters
    LampGlass,
    /// gauge / instrument glass inside the cockpit: stock INT_GLASS
    GaugeGlass,
}

/// The stock batch slots of a rim / rim-blur mesh. The game's car renderer
/// looks these up by exact batch name (EXT_RIM, EXT_RIM_BLUR,
/// EXT_RIM_BLUR_STATIC are dereferenced without a null check; the decals
/// are optional). Every stock rim / blur batch uses VehicleRim: the rim
/// with InverseVelocity (shown at rest, fading out with wheel speed), the
/// blur set with Velocity (hidden at rest, fading in), EXT_RIM_BLUR alpha
/// blended (UseBlend 1, blendMode 1), EXT_RIM_BLUR_STATIC opaque.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RimSlot {
    Rim,
    Decal,
    Blur,
    BlurStatic,
    DecalBlur,
}

impl RimSlot {
    pub fn batch(self) -> &'static str {
        match self {
            RimSlot::Rim => "EXT_RIM",
            RimSlot::Decal => "EXT_RIM_DECAL",
            RimSlot::Blur => "EXT_RIM_BLUR",
            RimSlot::BlurStatic => "EXT_RIM_BLUR_STATIC",
            RimSlot::DecalBlur => "EXT_RIM_DECAL_BLUR",
        }
    }
}

/// Name lists from the AC1 data that decide kinds.
#[derive(Default, Clone)]
pub struct Hints {
    /// lower-case mesh names of lights.ini lamps with a real colour
    pub lamps: HashSet<String>,
    /// lower-case mesh names of mirrors.ini
    pub mirrors: HashSet<String>,
    /// lower-case texture names some skin replaces
    pub skin_textures: HashSet<String>,
    /// car functions (lights / LEDs): lower-case node -> section tag, so
    /// parts with different functions get sections of their own
    pub groups: HashMap<String, String>,
    /// lower-case cockpit node names that are LEDs
    pub leds: HashSet<String>,
    /// lower-case cockpit node names lit as dash backlights -> their AC1
    /// lights.ini COLOR (the LED stage takes them as headlamp LEDs)
    pub backlights: HashMap<String, [f32; 3]>,
    /// backlights that glow by themselves: they stay interior backlights
    /// (lit with the ignition), never LEDs
    pub glowing_backlights: HashSet<String>,
    /// lower-case names of the cabin's parts that do not hang under
    /// COCKPIT_HR (`lights::cabin_parts`): no lamps, no lamp lenses
    pub cabin: HashSet<String>,
    /// those of them that are panes over lit instruments: glass without a
    /// picture of its own (`lights::pane`)
    pub panes: HashSet<String>,
    /// lower-case names of the screens a CSP script draws that have no
    /// picture of their own: not lit
    pub dark_screens: HashSet<String>,
    /// lower-case names of the parts whose config lights the red, green and blue of
    /// their lit picture apart (`lights::csp_channels`)
    pub channels: HashSet<String>,
    /// lower-case node names left out of the car (AC1-only effects such as
    /// fake light cones)
    pub drop: HashSet<String>,
    /// lower-case material names taken as the paint when no material is
    /// car paint by the usual rule (see paint_fallback)
    pub paint: HashSet<String>,
    /// lower-case names of the damage-shader materials that are NOT paint
    /// (see `damage_not_paint`)
    pub damage_not_paint: HashSet<String>,
    /// lower-case names of the red and amber materials (`lens_colour`):
    /// glass of one is a lamp's, not a window's
    pub lenses: HashSet<String>,
    /// lower-case rpm-series segments the display page draws (not LEDs)
    pub page_series: HashSet<String>,
}

fn re(p: &str) -> regex::Regex {
    regex::Regex::new(p).unwrap()
}

impl Hints {
    pub fn from_data(lights: &crate::ac1::ini::Ini, mirrors: &crate::ac1::ini::Ini, skin_textures: HashSet<String>) -> Hints {
        let dash = re(r"(?i)(needle|arrow|gauge|dash|cockpit|display|digit|led|rpm|speedo|lcd|interior|int_)");
        let mut lamps = HashSet::default();
        for (sec, kv) in lights.sections.iter() {
            if !(sec.starts_with("LIGHT_") || sec.starts_with("BRAKE_")) {
                continue;
            }
            let Some(name) = kv.get("NAME") else { continue };
            let col = kv.get("COLOR").map(|c| crate::ac1::ini::nums_of(c)).unwrap_or_default();
            let lit = col.iter().any(|v| *v > 0.05);
            if lit && !dash.is_match(name) {
                lamps.insert(name.to_lowercase());
            }
        }
        let mirrors = mirrors.sections.iter().filter(|(s, _)| s.starts_with("MIRROR")).filter_map(|(_, kv)| kv.get("NAME")).map(|n| n.to_lowercase()).collect();
        Hints { lamps, mirrors, skin_textures, ..Default::default() }
    }
}

/// The paint of a car with no car-paint material by the usual rule (a
/// damage_dirt shader, or a skin-replaced texture with a body-like name):
/// mods that bake one livery into the body texture and use a plain shader,
/// e.g. `redbull_paint` on ksPerPixelMultiMap. Without a paint section EVO
/// has nothing to put paint and liveries on and the car fails the check.
/// Takes opaque exterior materials whose NAME says paint / livery / body.
pub fn paint_fallback(mats: &[Material], h: &Hints) -> HashSet<String> {
    let body = re(r"(paint|skin|body|chassis|livery|carpaint|coach)");
    let usual = mats.iter().any(|m| {
        let tex = m.texture("txDiffuse").map(|t| t.to_lowercase()).unwrap_or_default();
        m.shader.to_lowercase().contains("damage_dirt") || (h.skin_textures.contains(&tex) && body.is_match(&m.name.to_lowercase()))
    });
    if usual {
        return HashSet::default();
    }
    let not_body = re(r"(int_|interior|cockpit|glass|window|tyre|tire|rim|wheel|disc|light|lamp|driver|helmet|suit|glove|decal|number|logo)");
    let named = re(r"(paint|livery|carpaint|bodywork|body|coach)");
    let plain = |m: &&Material| {
        let sh = m.shader.to_lowercase();
        m.blend_mode == 0 && !m.alpha_tested && !(sh.contains("tyre") || sh.contains("glass") || sh.contains("windscreen"))
    };
    let by_name: HashSet<String> = mats.iter().filter(plain).map(|m| m.name.to_lowercase()).filter(|n| named.is_match(n) && !not_body.is_match(n)).collect();
    if !by_name.is_empty() {
        return by_name;
    }
    // no telling name: the material whose detail texture the skins replace.
    // The paint colour of AC1's multimap shader is that texture (the
    // nohesi_traffic_* cars: `08 - Default`, `TE`, `CAMRY` on metal_detail.dds)
    mats.iter().filter(plain).filter(|m| m.texture("txDetail").is_some_and(|t| h.skin_textures.contains(&t.to_lowercase())))
        .map(|m| m.name.to_lowercase()).filter(|n| !not_body.is_match(n)).collect()
}

/// The damage-shader (`ksPerPixelMultiMap_damage_dirt`) materials that are
/// not the paint: Kunos put carbon, bare plastic, metal and bumpers on the
/// damage shader too (the dent and dirt maps), e.g. ks_toyota_gt86
/// `Dark_Plastic` (mat_BASE.dds under a carbon detail), ks_nissan_370z
/// `EXT_bumpers`, ks_ferrari_sf70h's seven carbon / metal materials. As
/// paint they took the paint finish (clear coat 0.55, roughness 0.3) and
/// lost their detail layer (the GT86's black fog-lamp surround came out
/// white). Paint = a damage material whose diffuse some skin replaces or
/// whose name says paint / body (the usual names); the others are not -
/// unless none qualifies, when every damage material stays paint as before.
/// AC1 library (243 unprotected cars with a damage material): 50 of 322
/// such materials on 30 cars are not paint by this rule; 2 cars have no
/// qualifying one (bmw_1m `LIVREA`, bmw_z4 `CAR_CHAS_ext`) and keep theirs.
pub fn damage_not_paint(mats: &[Material], h: &Hints) -> HashSet<String> {
    let body = re(r"(paint|skin|body|chassis|livery|carpaint|coach)");
    let dd: Vec<&Material> = mats.iter().filter(|m| m.shader.to_lowercase().contains("damage_dirt")).collect();
    let paint = |m: &Material| {
        let tex = m.texture("txDiffuse").map(|t| t.to_lowercase()).unwrap_or_default();
        h.skin_textures.contains(&tex) || body.is_match(&m.name.to_lowercase())
    };
    if !dd.iter().any(|m| paint(m)) {
        return HashSet::default();
    }
    dd.into_iter().filter(|m| !paint(m)).map(|m| m.name.to_lowercase()).collect()
}

/// A brake disc by name: disc / disk / rotor in the material or node name,
/// or brake (freno, bremse, frein) in the material name. The node name alone
/// does not count for "brake": AC1 wheels name whole rim nodes RIM_xx_brake.
pub fn disc_like(m: &Material, node: &str) -> bool {
    let name = m.name.to_lowercase();
    let both = format!("{name} {}", node.to_lowercase());
    re(r"(disc|disk|rotor)").is_match(&both) || re(r"(brake|freno|bremse|frein)").is_match(&name)
}

/// The mark `covers::mark` puts on the materials of glass over a lamp.
pub const LENS_PROP: &str = "@lens";

/// Whether a material or mesh name says lamp.
pub fn lamp_name(s: &str) -> bool {
    re(r"(light|lght|lamp|lens|emissi|indicator|blinker|reflector|fanal|faro|luce|clign|(^|[^a-z])(tail|tl|hl|drl)([^a-z]|$))").is_match(&s.to_lowercase())
}

/// The kind of one placed mesh (`inst` facts: node name, wheel / cockpit position).
pub fn kind_of(m: &Material, node: &str, under_wheel: bool, blur: bool, cockpit: bool, h: &Hints) -> Kind {
    let name = m.name.to_lowercase();
    let node_l = node.to_lowercase();
    let sh = m.shader.to_lowercase();
    let both = format!("{name} {node_l}");
    if h.mirrors.contains(&node_l) {
        return Kind::Mirror;
    }
    if under_wheel {
        // a "_SUBn" mesh is one material of a split multi-material object:
        // its node name names the whole wheel, not this part (mg_mga1965
        // gb_65_wheel_wheel_tire_rr_SUB8 is the rim)
        let by_name = if re(r"_sub\d+$").is_match(&node_l) { name.clone() } else { both.clone() };
        if sh.contains("tyre") || sh.contains("tire") || re(r"(tyre|tire)").is_match(&by_name) && !blur {
            return Kind::Tyre;
        }
        if sh.contains("brakedisc") || disc_like(m, node) {
            return Kind::Disc;
        }
        if blur || both.contains("blur") {
            return Kind::RimBlur;
        }
        return Kind::Rim;
    }
    if sh.contains("brakedisc") {
        return Kind::Disc;
    }
    if !cockpit && h.lamps.contains(&node_l) {
        return Kind::Lamp;
    }
    if cockpit && h.leds.contains(&node_l) {
        return Kind::Led;
    }
    if cockpit && h.panes.contains(&node_l) {
        return Kind::GaugeGlass;
    }
    if !cockpit && crate::car::covers::marked(m) {
        return Kind::LampGlass;
    }
    // "vetri" (Italian plural) only on the reflective glass shader: bmw_1m's
    // windows are VETRI_Texture (ksPerPixelReflection, blend 1) and came out
    // an opaque cut-out of their texture - no glass, the rear defroster
    // lines as orange dots; ks_nissan_skyline_r34's INT_Sbrinavetri
    // (defroster decal, ksPerPixel) is not glass
    // ksCarPaintSimple too: 21 AC1 windows and lenses are that shader at
    // blend mode 1 (ks_ford_escort_mk1 EXT_glass_windows, ks_porsche_panamera
    // EXT_glass, ks_maserati_250f EXT_Window, ks_porsche_917_k EXT_glass,
    // ks_maserati_levante's red lens) and stayed alpha-blended body parts;
    // its rim blur and the 917's cockpit decals on glass are not glass
    let blend = blended(m);
    let simple_glass = blend && sh.contains("carpaintsimple") && !re(r"(blur|decal)").is_match(&both);
    let glassy = sh.contains("windscreen") || sh.contains("glass")
        || (blend && (sh.contains("reflection") || sh.contains("perpixel") || simple_glass) && re(r"(glass|window|windscreen|windshield|vetro|cristal|screen)").is_match(&both))
        || (blend && sh.contains("reflection") && re(r"(^|[^a-z])vetri").is_match(&both));
    // a lamp's cover AC1 blends without calling it glass
    // (ks_lamborghini_miura_sv's front indicators and tail lamps, EXT_Lights
    // on ksPerPixelNM_UVMult: a dithered cut-out of their picture); light
    // cones, glows and print are not covers
    let cover = !cockpit && blend && sh.contains("perpixel") && !sh.contains("alpha")
        && re(r"(light|lght|lamp|lens|indicator|blinker|fanal|faro|luce|clign)").is_match(&name)
        && !re(r"(beam|grad|flare|glow|halo|cone|decal|logo|sticker|fake|shad|blur|text|grid|grille|carbon|plate|rim|wheel|rpm|gauge|dash|(^|[^a-z])led)").is_match(&both);
    if cover && !glassy {
        return Kind::LampGlass;
    }
    // print on the glass (ks_porsche_919_hybrid_2016's INT_Glass_Sponsor,
    // ks_toyota_ae86_drift's EXT_WINDSHIELD_BANNER) is a decal, not glass
    let label = re(r"(sponsor|logo|sticker|banner|decal|adesiv)");
    let print = sh.contains("perpixel") && (label.is_match(&name) || !sh.contains("reflection") && label.is_match(&both));
    if glassy && !print && !sh.contains("broken") {
        let gauge = re(r"(dash|gauge|instrument|cluster|speedo|tacho|clock|meter|dial)").is_match(&both);
        let window = !gauge && (re(r"(window|windshield|windscreen|screen|vetro|cristal|scheibe|vitre|finestr)").is_match(&both) || sh.contains("windscreen"));
        // cockpit glass that is not a window: the instrument glass (stock INT_GLASS)
        if cockpit && !window {
            return Kind::GaugeGlass;
        }
        // a clear lens over a lamp (stock EXT_LIGHTS_GLASS*), not a window;
        // when the mesh's own name says glass and nothing lamp-like, the
        // mesh decides: ks_porsche_991_turbo_s shares EXT_Glass_light_EXT
        // between its bumper lamp lenses and GEO_Rear_Glass, the rear window
        let lampy = re(r"(light|lamp|lght|indicator|blinker|brake|head|tail|fog|reverse|lens|signal|turn|beam|fanal|faro|luce|feu|clign|bulb|reflector)");
        let node_window = re(r"(glass|vetro|cristal)").is_match(&node_l) && !lampy.is_match(&node_l) && re(r"(rear|back|side|front_glass|^geo_glass|quarter)").is_match(&node_l);
        // red or amber glass covers a lamp, whatever its name: the car has one
        // EXT_WINDOWS and it was drawn there as clear glass
        // (nohesi_mercedes_e63_w213's EXT_GLASS_RED: tail lamps without
        // red; about 90 of 391 cars have such a material)
        if !cockpit && !window && (!node_window && lampy.is_match(&both) || h.lenses.contains(&name)) {
            return Kind::LampGlass;
        }
        return Kind::Glass;
    }
    let tex = m.texture("txDiffuse").map(|t| t.to_lowercase()).unwrap_or_default();
    if !cockpit && ((sh.contains("damage_dirt") && !h.damage_not_paint.contains(&name)) || h.paint.contains(&name)
        || (h.skin_textures.contains(&tex) && re(r"(paint|skin|body|chassis|livery|carpaint|coach)").is_match(&both))) {
        return Kind::Paint;
    }
    let em = m.prop("ksEmissive").map(|p| p.v3[0].max(p.v3[1]).max(p.v3[2])).unwrap_or(0.0);
    if cockpit && em > 0.05 && !h.dark_screens.contains(&node_l) {
        return Kind::Emissive;
    }
    Kind::Generic
}

// ----------------------------------------------------------- PBR values --

pub fn prop(m: &Material, n: &str) -> Option<f32> {
    m.prop(n).map(|p| p.value)
}

/// Perceptual roughness from a Blinn-Phong exponent and specular strength.
pub fn roughness(exp: f32, spec: f32) -> f32 {
    let n = exp.max(1.0);
    let alpha = (2.0 / (n + 2.0)).sqrt();
    let r = alpha.sqrt();
    let weak = (1.0 - (spec / 0.5).clamp(0.0, 1.0)) * 0.5;
    r + (1.0 - r) * weak
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn metalness(m: &Material) -> f32 {
    // a material AC1 draws without reflection (no fresnelMaxLevel: the
    // ksPerPixel / _UVMult shaders, or 0) is not metal whatever its name or
    // fresnelC: avrp_falcon_xa_72's floor pan and cage ("steel", "metal",
    // "ID06_painted_metal_rgh", "metal black.dds") are matte dark in AC1
    // and came out light grey mirrors at metalness 0.6
    let Some(cap) = prop(m, "fresnelMaxLevel").filter(|l| *l > 0.0) else { return 0.0 };
    // AC1 clamps the reflection at fresnelMaxLevel: 454 of 23782 fleet
    // materials have a fresnelC far over their cap (an intercooler pipe at
    // 50 under 0.02, wishbones at 1.0 under 0.1) and are not mirrors in AC1
    let f0 = prop(m, "fresnelC").unwrap_or(0.04).min(cap);
    let mut v = smooth(0.15, 0.5, f0);
    let both = m.name.to_lowercase();
    if re(r"(chrome|cromo|polish|mirror)").is_match(&both) {
        v = v.max(0.95);
    } else if re(r"(metal|alu|steel|iron|exhaust|titan)").is_match(&both) {
        v = v.max(0.6);
    }
    v
}

/// cos of the usual angle a car's part is looked at (41 degrees).
const VIEW: f32 = 0.75;
/// The clear coat's reflectance in the game's shader (0.16 x 0.85^2).
const COAT_F0: f32 = 0.1156;

/// The share of the surroundings AC1 puts on a part seen at `VIEW`: its
/// shaders' own min((1 - N.V)^fresnelEXP + fresnelC, fresnelMaxLevel), an
/// exponent under 1 counting as 1 on the multimaps unless `isAdditive` is
/// set (ksPerPixelMultiMap_ps.fxo, ksPerPixelReflection_ps.fxo). fresnelC alone, which `metalness` goes by,
/// is what is left head on: ks_nissan_gtr's lamp reflectors have 0.3 there
/// and 0.55 here.
pub fn reflection(m: &Material) -> f32 {
    let Some(cap) = prop(m, "fresnelMaxLevel").filter(|l| *l > 0.0) else { return 0.0 };
    let e = prop(m, "fresnelEXP").unwrap_or(1.0);
    let e = if prop(m, "isAdditive").unwrap_or(0.0) == 0.0 && m.shader.to_lowercase().contains("multimap") { e.max(1.0) } else { e };
    ((1.0 - VIEW).powf(e.max(0.0)) + prop(m, "fresnelC").unwrap_or(0.0)).clamp(0.0, cap)
}

/// The EVO reflectance that shows as much of the surroundings as AC1 with
/// `reflection` r. AC1 adds it in gamma space from a bright cube, so a small
/// share looks like much. Two fixed points: Kunos' paint (0.058 in AC1; the
/// stock clear coat 0.6 x 0.116) and their chrome (0.2 + 0.2 in AC1; stock
/// chrome's median 0.72).
pub fn reflectance(r: f32) -> f32 {
    (2.16 * r.max(0.0).powf(1.2)).min(0.9)
}

/// `reflectance` on a part AC1's screen shows at `own` (0..1, its brightest
/// channel). A share of the surroundings added in gamma space is little
/// light on a dark part: Kunos' gloss black (0.11 there) got a clear coat of
/// 0.6 and black trims were grey in the sun (ks_nissan_gtr's pillars 0.17 of
/// the light, 0.07 before; stock black plastic: coat 0.2). From about 0.23
/// up AC1 means a mirror (of 60 dark parts of the library at 0.22..0.36
/// nearly all are chrome, exhausts and lamp reflectors) unless its name says
/// black or plastic (lotus_elise_sc's CAR_glass_black).
fn reflectance_on(r: f32, own: f32, over: bool, mirror: bool) -> f32 {
    let r = r.max(0.0);
    let k = if over { (1.0 - r).max(0.0) * own } else { own };
    let added = (srgb_lin(k + r * SURROUNDINGS) - srgb_lin(k)) / srgb_lin(SURROUNDINGS);
    let (full, w) = (reflectance(r), if mirror { smooth(0.18, 0.26, r) } else { 0.0 });
    added.min(full) * (1.0 - w) + full * w
}

/// How blurred AC1 draws that reflection, as an EVO roughness: its cube
/// level 6 (1 - glossiness x ksSpecularEXP / 255) (`isAdditive` 2: / 8),
/// against the game's 6 r (2 - r).
pub fn reflection_blur(m: &Material, gloss: f32) -> f32 {
    let step = if prop(m, "isAdditive").unwrap_or(0.0) == 2.0 { 1.0 / 8.0 } else { 1.0 / 255.0 };
    let lod = 1.0 - (gloss * prop(m, "ksSpecularEXP").unwrap_or(20.0) * step).clamp(0.0, 1.0);
    1.0 - (1.0 - lod).sqrt()
}

/// AC1's reflection of a part, for the colour and metalness maps: AC1 lays
/// the surroundings over the texture in their own colour, whatever the
/// texture's; EVO's metals tint them. A reflector drawn dark in the texture
/// (every AC1 lamp housing) came out a black mirror.
#[derive(Clone)]
pub struct Shine {
    /// `reflection`
    pub level: f32,
    /// it covers the texture (`isAdditive` 0 and 2), not only adds to it
    pub over: bool,
    /// txMaps, whose blue scales it (the multimap shaders), and its hash
    pub mask: Option<(Arc<Image>, u64)>,
    /// the clear coat that carries part of it
    pub coat: f32,
    /// how far CSP colours it with the texture (`extColoredReflection`)
    pub tinted: f32,
    /// a strong one is a mirror (`reflectance_on`)
    pub mirror: bool,
    /// the most a grey texel reflects past the coat, a coloured one more
    /// (`LENS_MOST`)
    pub most: f32,
    /// a metal of CSP's PBR shader its config darkens (`Dimmed`)
    pub dimmed: Option<Dimmed>,
}

/// A CSP PBR metal under a Brightness below 1 (`PBR_GAIN`): the gain is on
/// its colour, which its reflection has too, and what the shader reflects
/// beside that (Reflectance x (1 - Metalness)) stays.
/// nohesi_nissan_gtr_r35_vlct's EXT_CHROME_BLACK (0.89, Brightness 0) was
/// silver, its EXT_RIM_CHROME (0.4, Brightness 0.2, Reflectance 0.5) white
/// paint for a dark polished lip.
#[derive(Clone, Copy)]
pub struct Dimmed {
    pub metal: f32,
    /// the gain, on linear colour: in the previews of j8_subaru_typer_ver6_99
    /// its gold rims (0.5) show 0.64..0.8 of their texels where the paint
    /// beside them shows 0.4..0.47 of its own: twice the light, and three
    /// times if the gain were in gamma space
    pub gain: f32,
    /// what it reflects in no colour of its own, past a dielectric's 0.04
    pub plain: f32,
    /// the colour its detail map gives it (linear, `PBR_COLOUR`): the map's
    /// own is only its shade then
    pub colour: Option<[f32; 3]>,
}

impl Dimmed {
    fn new(metal: f32, gain: f32, reflects: f32, colour: Option<[f32; 3]>) -> Dimmed {
        Dimmed { colour: colour.map(|c| c.map(srgb_lin)), metal, gain: gain.clamp(0.0, 1.0), plain: (reflectance((1.0 - metal) * reflects) - 0.04).max(0.0) }
    }

    /// Base colour and metalness of a texel whose map colour (linear) is `d`:
    /// no brighter than that, no darker than the stock blacks.
    fn over(&self, d: [f32; 3]) -> ([f32; 3], f32) {
        if let Some(c) = self.colour {
            let shade = (d[0].max(d[1]).max(d[2]) * 2.0).min(1.0);
            return (c.map(|v| (v * shade).max(BLACK)), self.metal);
        }
        let full = d[0].max(d[1]).max(d[2]);
        let hi = full * self.gain;
        let f = self.plain.min((full - hi).max(0.0));
        let grey = f.max(BLACK - hi);
        (d.map(|v| v * self.gain + grey), (hi * self.metal + f) / (hi + grey).max(1e-6))
    }
}

/// How bright AC1's reflection of the surroundings is on the screen.
const SURROUNDINGS: f32 = 0.45;
/// How bright AC1's screen shows a lamp behind its lens.
const BEHIND: f32 = 0.25;

impl Shine {
    fn mask_at(&self, u: f32, v: f32) -> f32 {
        self.mask.as_ref().map_or(1.0, |(d, _)| {
            let (x, y) = (((u * d.w as f32) as u32).min(d.w - 1), ((v * d.h as f32) as u32).min(d.h - 1));
            d.px[((y * d.w + x) * 4 + 2) as usize] as f32 / 255.0
        })
    }

    /// Base colour and metalness of a part whose own colour is `d`, where
    /// the mask is `b`: as bright as what AC1 leaves of the texture (colour x
    /// (1 - metalness)) and what it reflects past the clear coat (colour x
    /// metalness), in the colour the two have together on AC1's screen (a
    /// metal has one for both): a dark housing is a grey mirror, a red lens
    /// a red one.
    pub fn over(&self, d: [f32; 3], b: f32) -> ([f32; 3], f32) {
        if let Some(p) = &self.dimmed {
            return p.over(d);
        }
        self.blended(d, b, 1.0, 1.0)
    }

    /// `over` for a part AC1 blends: it shows `seen` (0..1) of the part, its
    /// reflection with it (the shaders' alpha counts for both), and what is
    /// behind, a lamp at about `BEHIND`, for the rest; the game shows
    /// `drawn` of it. ks_toyota_supra_mkiv's lens reflects 0.27 at an alpha
    /// of 0.06: 0.08 of the surroundings on the screen, not 0.27.
    fn blended(&self, d: [f32; 3], b: f32, seen: f32, drawn: f32) -> ([f32; 3], f32) {
        let full = d[0].max(d[1]).max(d[2]).max(1e-6);
        let own = seen * lin_srgb(full) + (1.0 - seen) * BEHIND;
        let f = (reflectance_on(self.level * b * seen, own, self.over, self.mirror) - COAT_F0 * self.coat).max(0.0) / drawn.max(0.05);
        let f = f.min(self.most + (1.0 - self.most) * (1.0 - d[0].min(d[1]).min(d[2]) / full));
        let d = if self.over { d.map(|v| v * (1.0 - self.level).powf(2.2)) } else { d };
        let hi = d[0].max(d[1]).max(d[2]);
        if f <= 0.0 {
            return (d, 0.0);
        }
        let env = self.level * b * SURROUNDINGS;
        let k = if self.over { 1.0 - self.level } else { 1.0 };
        let c = d.map(|v| {
            let own = if hi > 0.0 { lin_srgb(v / hi) } else { 1.0 };
            srgb_lin(k * lin_srgb(full) * own + env * (1.0 - self.tinted * (1.0 - own)))
        });
        let top = c[0].max(c[1]).max(c[2]).max(1e-6);
        (c.map(|v| v / top * (hi + f)), f / (hi + f))
    }
}

/// AC1's stand-in for a map a material does not use.
pub const NO_PICTURE: &str = "null.dds";

/// Between a colour map's name and that of the map its alpha comes from
/// (`normal_alpha`) or, after a `*`, what its own is multiplied with
/// (`scale_alpha`). No file name has it.
const ALPHA_OF: char = '|';

/// The picture of a texture name, without the map its alpha comes from.
pub fn picture_name(name: &str) -> &str {
    name.split(ALPHA_OF).next().unwrap_or(name)
}

/// AC1's ksPerPixelNM takes a part's opacity from the normal map's alpha, not
/// the diffuse's (ksPerPixelNM_ps.fxo: o0.w is txNormal's w): Kunos' badges,
/// grilles and lamp glass on it are DXT1 pictures. ks_toyota_supra_mkiv's
/// headlamp glass (0.06 there, solid in the diffuse) came out a sheet of
/// metal. The blended ones get a joined name (`Tex::image`). A normal map
/// without holes says nothing: the diffuse's alpha stays. CSP's glass shader
/// does it where the config says so (`NORMAL_USE` 2: ks_ford_mustang_2015's
/// clear headlamp glass, 0.30 there and solid in the picture, was smoked).
pub fn normal_alpha(k: &mut Kn5) {
    let holes = |t: &str| k.textures.iter().find(|x| x.active && x.name.eq_ignore_ascii_case(t)).and_then(|x| texture::decode_any(x.data).ok())
        .is_some_and(|d| d.px.chunks_exact(4).any(|c| c[3] < 250));
    let from_normal = |m: &Material| m.shader.eq_ignore_ascii_case("ksPerPixelNM") || m.shader.to_lowercase().starts_with("smglass") && prop(m, NORMAL_USE).is_some_and(|v| v > 1.5);
    for m in k.materials.iter_mut().filter(|m| from_normal(m) && (m.blend_mode != 0 || m.alpha_tested)) {
        let Some(n) = m.texture("txNormal").filter(|t| holes(t)).map(String::from) else { continue };
        if let Some((_, d)) = m.textures.iter_mut().find(|(s, d)| s == "txDiffuse" && !d.is_empty() && !d.eq_ignore_ascii_case("null.dds") && !d.contains(ALPHA_OF)) {
            *d = format!("{d}{ALPHA_OF}{n}");
        }
    }
}

/// What AC1 multiplies a part's opacity with: ksPerPixelAlpha has a property
/// for it (ksPerPixelAlpha_ps.fxo ends with o0.w = txDiffuse.w x alpha), the
/// other shaders none.
pub fn own_alpha(m: &Material) -> f32 {
    if m.shader.eq_ignore_ascii_case("ksPerPixelAlpha") { prop(m, "alpha").unwrap_or(1.0).max(0.0) } else { 1.0 }
}

/// `own_alpha` in the picture's name, so every rule sees what is drawn (as
/// `normal_alpha`): halos of lamps and shades that AC1 shows a twentieth of
/// (nohesi_mercedes_c63_amg_w204_blackseries' EXT_HL_GLASS_BAKE lay on its
/// headlamps as a dark plate) or not at all, 46 materials on 31 cars.
pub fn scale_alpha(k: &mut Kn5) {
    for m in k.materials.iter_mut().filter(|m| m.blend_mode != 0 || m.alpha_tested) {
        let a = own_alpha(m);
        if a == 1.0 {
            continue;
        }
        if let Some((_, d)) = m.textures.iter_mut().find(|(s, d)| s == "txDiffuse" && !d.is_empty() && !d.contains(ALPHA_OF)) {
            *d = format!("{d}{ALPHA_OF}*{a}");
        }
    }
}

/// A colour map's name without `scale_alpha`'s factor.
pub fn unscaled(name: &str) -> &str {
    name.split_once("|*").map_or(name, |x| x.0)
}

/// `d` with the alpha of `a` (at the finer of the two sizes, bilinear).
fn with_alpha(d: &Image, a: &Image) -> Image {
    let (w, h) = (d.w.max(a.w), d.h.max(a.h));
    let mut px = vec![0u8; (w * h * 4) as usize];
    let at = |i: &Image, x: u32, y: u32, c: usize| {
        let axis = |v: u32, n: u32, m: u32| {
            let f = ((v as f32 + 0.5) * m as f32 / n as f32 - 0.5).clamp(0.0, (m - 1) as f32);
            (f as u32, (f as u32 + 1).min(m - 1), f.fract())
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (axis(x, w, i.w), axis(y, h, i.h));
        let p = |x: u32, y: u32| i.px[((y * i.w + x) * 4) as usize + c] as f32;
        ((p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx) * (1.0 - fy) + (p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx) * fy + 0.5) as u8
    };
    px.par_chunks_mut((w * 4) as usize).enumerate().for_each(|(y, row)| {
        for (x, o) in row.chunks_exact_mut(4).enumerate() {
            let (x, y) = (x as u32, y as u32);
            for c in 0..3 {
                o[c] = at(d, x, y, c);
            }
            o[3] = at(a, x, y, 3);
        }
    });
    Image { w, h, px }
}

/// Whether AC1 blends the part over what is behind it. Its multimap shaders
/// write alpha 1 (ksPerPixelMultiMap_ps.fxo and the _NMDetail / _damage ones;
/// the _AT ones the diffuse's): with blend mode 1 they still draw solid
/// (ddm_toyota_mrs_haru's chrome, a Grey.dds of alpha 0, was cut away whole:
/// lamps without reflectors; 14 materials on 12 cars).
pub fn blended(m: &Material) -> bool {
    m.blend_mode == 1 && !solid_shader(m)
}

fn solid_shader(m: &Material) -> bool {
    let sh = m.shader.to_lowercase();
    sh.contains("multimap") && !sh.contains("_at")
}

/// Whether AC1 cuts the part by its diffuse alpha (mean alpha `a`): a
/// non-multimap material with the alpha-test flag, an alpha-test shader
/// (ksPerPixelAT*), alpha blending or alpha to coverage. A multimap's
/// diffuse alpha is its detail mask, even on the _AT variants:
/// ks_lamborghini_countach_s1's carpet and seat skin
/// (ksPerPixelMultiMap_AT_NMDetail) have a diffuse alpha of 0 everywhere
/// and are solid in AC1.
pub fn cuts_out(m: &Material, a: f32) -> bool {
    if a >= 0.98 {
        return false;
    }
    let sh = m.shader.to_lowercase();
    let multimap = m.texture("txDetail").is_some() && uses_detail(m);
    // kn5 blend modes: 0 opaque, 1 alpha blend, 2 alpha to coverage
    !multimap && !solid_shader(m) && (m.alpha_tested || m.blend_mode == 1 || m.blend_mode == 2 || sh.starts_with("ksperpixelat"))
}

/// Whether AC1 lays the detail map under the diffuse: the multimap /
/// damage shaders do, unless the material switches it off (`useDetail` 0:
/// ks_toyota_ae86's rims carry a dark rim_detailmap.dds they never show).
pub fn uses_detail(m: &Material) -> bool {
    let sh = m.shader.to_lowercase();
    (sh.contains("multimap") || sh.contains("damage")) && prop(m, "useDetail").map(|v| v > 0.5).unwrap_or(true)
}

pub struct Pbr {
    pub rough: f32,
    pub metal: f32,
    pub tint: f32,
}

pub fn pbr(m: &Material, kind: Kind) -> Pbr {
    let exp = prop(m, "ksSpecularEXP").unwrap_or(20.0);
    let spec = prop(m, "ksSpecular").unwrap_or(0.3);
    let (dif, amb) = (prop(m, "ksDiffuse").unwrap_or(0.4), prop(m, "ksAmbient").unwrap_or(0.3));
    let metal = metalness(m);
    let tint = ((amb + dif) / 0.6).clamp(0.15, 1.0);
    let (lo, hi) = match kind {
        Kind::Paint => (0.2, 0.55),
        Kind::Disc => (0.3, 0.7),
        _ => (0.15, 0.85),
    };
    Pbr { rough: roughness(exp, spec).clamp(lo, hi), metal, tint }
}

/// The base-colour factor of a cabin part from AC1's ksAmbient /
/// ksDiffuse. AC1 shades in gamma space: the shown colour is tex x E x
/// exposure, E = ksAmbient x ambient + ksDiffuse x sun x N.L, so in linear
/// light a part is lin(tex) x (E x exposure)^2.2 - the track stage's
/// reference light (`track::look::rendered_light`, from the install's
/// colorCurves.ini / ppfilters), capped at 1 (a texture is not brightened
/// past itself). Kunos colour cabins this way: one light-grey occlusion
/// texture under the whole cabin, black plastic at ksAmbient 0.1 /
/// ksDiffuse 0.075 (ks_mazda_mx5_nd INT_OCC_Plastic_GREY): 0.057 here. The
/// linear rule (`pbr`: (ksAmbient + ksDiffuse) / 0.6, at least 0.15) gave
/// 0.29 and turned black cabins mid grey. Exterior parts keep the linear
/// rule: there Kunos pair a low diffuse with a strong additive reflection
/// (ks_lamborghini_huracan_gt3 EXT_Rim 0.1 / 0.1, isAdditive 1) that EVO's
/// dielectric does not reproduce, so the darker factor turned them black.
pub fn cabin_tint(ks_ambient: f32, ks_diffuse: f32) -> f32 {
    crate::track::look::rendered_light(ks_ambient.max(0.0), ks_diffuse.max(0.0)).clamp(0.02, 1.0)
}

// ------------------------------------------------------------ textures --

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Role {
    Color,
    Normal,
    /// roughness baked from a multimap: exponent and specular x 1000
    Rough(u32, u32),
    Alpha,
    /// a grey mask: the brightest channel, scaled so the mask peaks at 1
    /// (AC1's coloured brake-glow map -> the stock white glow mask)
    Mask,
    /// an AC1 tiled detail map as a layer colour map, with its share of the
    /// base's tone
    Detail(Tone),
    /// a lamp lens AC1 blends over the lamp: colour as AC1 shows it, its own
    /// alpha, at least what it reflects (`Shine`, of 64; laid over the
    /// picture and its alpha, or only added) and at most LENS_ALPHA (solid:
    /// AC1 blends nothing)
    Lens { tone: Tone, solid: bool, level: u8, over: bool, tinted: u8 },
    /// the detail layer's splat weight from the diffuse alpha (1 - a)
    Splat,
    /// one of the AC1 damage shader's maps repacked for the stock body
    /// shader's damage / dirt slots (see `damage_dirt`)
    Wear(Wear),
}

/// The stock damage / dirt maps (UberVehicleMaterial, sampled on UV0 as
/// every stock EXT_SKIN sets it): Dirt_Map rgb = dust, grime, rubber
/// amounts; Damage_Map rgb = cracks, edges, scratches; Damage_AreaMap rgb =
/// the left, rear, right zones and Damage_AreaFrontMap r the front zone
/// (the game's shader; stock formats BC1, BC1, BC1, BC4).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Wear {
    /// AC1 txDust alpha (how much dust; its colour is the game's) -> dust
    Dirt,
    /// AC1 txDamage alpha (where the scratches show) -> scratches
    Damage,
    /// AC1 txDamageMask r, g, b (left, rear, right: measured against the
    /// mesh, see `damage_dirt`) -> the same channels
    Areas,
    /// AC1 txDamageMask a (front) -> r
    Front,
}

/// One texel of a repacked wear map from an AC1 texel.
pub fn wear_px(w: Wear, c: [u8; 4]) -> [u8; 4] {
    match w {
        Wear::Dirt => [c[3], 0, 0, 255],
        Wear::Damage => [0, 0, c[3], 255],
        Wear::Areas => [c[0], c[1], c[2], 255],
        Wear::Front => [c[3], c[3], c[3], 255],
    }
}

/// An AC1 tiled detail map laid as the EVO Blue layer (ours; see
/// `Tex::detail_layer`).
pub struct DetailLayer {
    /// the detail as a colour map (textured details) ...
    pub map: Option<String>,
    /// ... else its flat colour (linear); [1; 3] with a map
    pub colour: [f32; 3],
    /// detail normal map and its strength (AC1 detailNormalBlend)
    pub normal: Option<(String, f32)>,
    /// the AC1 detailUVMultiplier: the layer's UV scale
    pub mult: f32,
    /// splat map (B = 1 - diffuse alpha); None: the whole surface (constant)
    pub splat: Option<String>,
}

/// The variance of an image's colour (sRGB 0..1), sampled.
pub fn colour_var(d: &Image) -> f32 {
    let mu = mean(d);
    let n = ((d.w * d.h) as usize / 4096).max(1);
    let mut s = 0f32;
    let mut c = 0f32;
    for p in d.px.chunks_exact(4).step_by(n) {
        s += (0..3).map(|k| (p[k] as f32 / 255.0 - mu[k]).powi(2)).sum::<f32>();
        c += 1.0;
    }
    s / c.max(1.0)
}

/// kn5 / skin texture -> encoded EVO texture, once per source and role.
pub struct Tex<'a> {
    k: &'a Kn5<'a>,
    by_name: HashMap<String, usize>,
    /// content\cars\<id>
    pub base: String,
    done: HashMap<(u64, Role), Option<String>>,
    used_names: HashSet<String>,
    /// mean linear colour of baked albedo textures, by path
    means: HashMap<String, [f32; 3]>,
    /// the same over (1 - diffuse alpha): the share a detail layer scales
    means_under: HashMap<String, [f32; 3]>,
    /// the same over the diffuse alpha: the colour of what a cut-out leaves
    means_cut: HashMap<String, [f32; 3]>,
    /// metalness maps (and their means) of the colour maps that hold AC1's
    /// reflection (`Shine`)
    metals: HashMap<String, (Option<String>, f32)>,
    /// where the meshes sample each diffuse (lower-cased name -> COVER x
    /// COVER cells; None: no mesh uses it)
    cover: HashMap<String, Option<Vec<bool>>>,
    /// longest side for colour maps / everything else (ours: stock cars top
    /// out at 4096; ACECONV_TEXMAX lowers both)
    pub max_color: u32,
    pub max_other: u32,
    /// the default skin's folder (its textures are the car's own; other
    /// skins' variants are capped at 2048)
    pub default_skin: Option<String>,
    pub count: usize,
    pub bytes: usize,
    pub notes: Vec<String>,
    /// maps the optional upscale pass made, by source hash and slot
    /// (`car::upscale`; empty unless ACECONV_UPSCALE is on)
    pub upscaled: crate::car::upscale::Upscaled,
    /// UV units per metre of each kn5 material's surface (`uv_density`)
    density: Vec<f32>,
    seen: RefCell<Seen>,
}

/// What `Tex::image` read last: every livery asks for the same few pictures
/// again and again, and reading and decoding them was half of a conversion.
#[derive(Default)]
struct Seen {
    /// a skin folder's file names, lower case
    dirs: HashMap<PathBuf, HashSet<String>>,
    /// content hash (`h64`) by where the bytes are
    hash: HashMap<Place, u64>,
    /// decoded pictures by content hash, the latest last
    images: Vec<(u64, Arc<Image>)>,
}

/// Where a texture's bytes are: a skin's own file, or the kn5's n-th.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Place {
    File(PathBuf),
    Kn5(usize),
}

/// Bytes of decoded pictures `Seen` keeps.
const SEEN_BYTES: usize = 160 << 20;

/// `f` on every texel.
fn map_px(img: &Image, f: impl Fn([u8; 4]) -> [u8; 4] + Sync) -> Image {
    let mut px = vec![0u8; img.px.len()];
    px.par_chunks_mut(1 << 16).zip(img.px.par_chunks(1 << 16)).for_each(|(o, s)| {
        for (o, s) in o.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
            o.copy_from_slice(&f([s[0], s[1], s[2], s[3]]));
        }
    });
    Image { w: img.w, h: img.h, px }
}

/// UV units per metre each kn5 material is mapped at (the root of its
/// meshes' UV area over their world area; 0: nothing to measure).
pub fn uv_density(k: &Kn5) -> Vec<f32> {
    let mut sum = vec![(0f64, 0f64); k.materials.len()];
    let mut nodes = Vec::new();
    k.root.walk(crate::ac1::kn5::IDENTITY, &mut nodes);
    for (n, w) in nodes {
        let crate::ac1::kn5::NodeKind::Mesh(mesh) = &n.kind else { continue };
        let Some(e) = usize::try_from(mesh.material_id).ok().and_then(|i| sum.get_mut(i)) else { continue };
        if !(mesh.visible && mesh.renderable) {
            continue;
        }
        for t in 0..mesh.index_count() / 3 {
            let ix = [0, 1, 2].map(|j| mesh.index(t * 3 + j) as usize);
            let p = ix.map(|i| crate::ac1::kn5::xform(&w, mesh.position(i)).map(|x| x as f64));
            let uv = ix.map(|i| mesh.uv(i).map(|x| x as f64));
            let (a, b) = ([0, 1, 2].map(|c| p[1][c] - p[0][c]), [0, 1, 2].map(|c| p[2][c] - p[0][c]));
            let c = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            let area = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
            let ua = ((uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1]) - (uv[2][0] - uv[0][0]) * (uv[1][1] - uv[0][1])).abs();
            if area.is_finite() && ua.is_finite() {
                e.0 += area;
                e.1 += ua;
            }
        }
    }
    sum.into_iter().map(|(a, u)| if a > 0.0 { (u / a).sqrt() as f32 } else { 0.0 }).collect()
}

/// A content hash of every byte: two textures with the same hash share one
/// converted texture. (Sampled every n-th byte above 1 MB before, which on
/// an uncompressed DDS is one colour channel only: bdc_streetspec_ae86_v4's
/// 64 MB black and red paint maps hashed alike and both liveries wore the
/// first; 8 cars of the 399 ship such pairs.)
pub fn h64(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut mix = |x: u64| h = (h ^ x).wrapping_mul(0x9e3779b97f4a7c15).rotate_left(29);
    let mut w = b.chunks_exact(8);
    for c in &mut w {
        mix(u64::from_le_bytes(c.try_into().unwrap()));
    }
    let mut last = [0u8; 8];
    last[..w.remainder().len()].copy_from_slice(w.remainder());
    mix(u64::from_le_bytes(last));
    mix(b.len() as u64);
    h ^ (h >> 32)
}

pub fn slug(s: &str) -> String {
    let s = picture_name(s);
    let stem = s.rsplit_once('.').map(|(a, _)| a).unwrap_or(s);
    let mut o = String::new();
    for c in stem.chars() {
        if c.is_ascii_alphanumeric() {
            o.push(c.to_ascii_lowercase());
        } else if !o.ends_with('_') {
            o.push('_');
        }
    }
    let o = o.trim_matches('_').to_string();
    if o.is_empty() { "tex".into() } else { o.chars().take(48).collect() }
}

/// The mean of an image (linear 0..1 per channel, alpha last).
pub fn mean(img: &Image) -> [f32; 4] {
    let mut s = [0f64; 4];
    let n = (img.w * img.h).max(1) as f64;
    let step = ((img.w * img.h) as usize / 65536).max(1);
    let mut cnt = 0f64;
    for p in img.px.chunks_exact(4).step_by(step) {
        for k in 0..4 {
            s[k] += p[k] as f64 / 255.0;
        }
        cnt += 1.0;
    }
    let _ = n;
    [(s[0] / cnt) as f32, (s[1] / cnt) as f32, (s[2] / cnt) as f32, (s[3] / cnt) as f32]
}

/// Colour maps as stock cars store them: BC1 sRGB (`_d` maps) when the
/// image is opaque, BC7 sRGB when it has alpha or is a paint livery
/// (measured: stock cars hold 2..35 BC1 sRGB and 10..48 BC7 sRGB textures).
pub fn colour_format(img: &Image, paint: bool) -> Fmt {
    let opaque = img.px.chunks_exact(4).step_by(7).all(|c| c[3] == 255);
    if opaque && !paint { Fmt::Bc1D } else { Fmt::Bc7 }
}

/// Side of the UV coverage grid (`Tex::coverage`).
const COVER: usize = 128;

/// OURS: ksEmissive to Base_EmissiveIntensity. AC1 adds txDiffuse x
/// ksEmissive over a cockpit its sun lights to ~1; at 1:1 the converted
/// screens came out 2.4-2.5x brighter (linear) than the AC1 source beside
/// them (ks_lamborghini_aventador_sv's amber LCD read yellow, the 488 GT3's
/// white cells glowed). evoview draws an AC1 emissive at 0.25 and an EVO
/// interior emissive at 0.6: 0.25 / 0.6.
pub const EMISSIVE_SCALE: f32 = 0.42;

/// The most a part of the cabin glows: the stock ones have 0.1 (6 materials)
/// or 1.0 (5). At 4 nohesi_bmw_m3_f80's dials were white glare in the game at
/// night, where the exposure is some hundred times the day's.
const MOST_LIT: f32 = 1.0;

/// How strongly a part of the cabin glows that AC1 lights by `light`.
pub fn cabin_glow(light: f32) -> f32 {
    (light * EMISSIVE_SCALE).clamp(0.1, MOST_LIT)
}

/// Mark the cells of one UV triangle (shifted into the unit tile by its
/// first corner; cells wrap), its corners always.
fn raster_uv(g: &mut [bool], uv: [[f32; 2]; 3]) {
    let off = [uv[0][0].floor(), uv[0][1].floor()];
    let p = uv.map(|q| [(q[0] - off[0]) * COVER as f32, (q[1] - off[1]) * COVER as f32]);
    let cell = |x: f32, y: f32| (y.floor() as i64).rem_euclid(COVER as i64) as usize * COVER + (x.floor() as i64).rem_euclid(COVER as i64) as usize;
    for q in &p {
        g[cell(q[0], q[1])] = true;
    }
    let (x0, x1) = (p.iter().map(|q| q[0]).fold(f32::MAX, f32::min), p.iter().map(|q| q[0]).fold(f32::MIN, f32::max));
    let (y0, y1) = (p.iter().map(|q| q[1]).fold(f32::MAX, f32::min), p.iter().map(|q| q[1]).fold(f32::MIN, f32::max));
    // a triangle spanning many tiles (a tiled UV) covers everything
    if x1 - x0 > 4.0 * COVER as f32 || y1 - y0 > 4.0 * COVER as f32 {
        g.iter_mut().for_each(|c| *c = true);
        return;
    }
    let e = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let area = e(p[0], p[1], p[2]);
    if area.abs() < 1e-9 {
        return;
    }
    for y in y0.floor() as i64..=y1.ceil() as i64 {
        for x in x0.floor() as i64..=x1.ceil() as i64 {
            let c = [x as f32 + 0.5, y as f32 + 0.5];
            let (a, b, d) = (e(p[1], p[2], c) / area, e(p[2], p[0], c) / area, e(p[0], p[1], c) / area);
            if a >= 0.0 && b >= 0.0 && d >= 0.0 {
                g[cell(c[0], c[1])] = true;
            }
        }
    }
}

pub fn srgb_lin(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub fn lin_srgb(l: f32) -> f32 {
    let l = l.max(0.0);
    if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
}

/// A light level snapped to quarter stops (2^(-k/4)); 1 at 0.97 and up.
pub fn snap_gain(g: f32) -> f32 {
    if !(g < 0.97) {
        return 1.0;
    }
    2f32.powf(-(-g.max(1e-3).log2() * 4.0).round() / 4.0)
}

/// `snap_gain` for `Tone::raised`.
pub fn snap_raised(g: f32) -> f32 {
    if g < 1.19 { snap_gain(g) } else { 2f32.powf((g.log2() * 4.0).round() / 4.0) }
}

/// The metalness of most metallic paints (`paint_metal`).
const METALLIC: f32 = 0.85;
/// The same of the white ones.
const WHITE_METAL: f32 = 0.3;

/// Metalness of a metallic / pearl paint: the stock metallic paints
/// (.oemmultilayercolor field 4, 183 named met / pearl / mica) sit at a
/// median 0.85..0.9 - silvers included - except the whites: 13 white
/// metallics / pearls at 0.2..0.7 (Audi Glacier, BMW Brilliant 0.5, Hyundai
/// Serenity 0.3, Porsche and Audi race white 0.2) and the yellows (10 between orange and lime at
/// 0.2..0.9; Chevrolet Competition / Accelerate Yellow and BMW Sao Paulo
/// 0.4) and light oranges (0.2..0.8; Lotus 0.3 and 0.4, Caterham Saffron,
/// Burnt Orange 0.5): 0.85 turned ks_nissan_370z's pearl white silver-grey
/// (and at 0.5 the asphalt still made ks_nissan_gtr's doors cream),
/// bati_fd3s_rx7's competition yellow orange gold and ks_mclaren_p1's
/// orange copper. A white is one named so
/// (the AC1 skin) or a pale one at 0.78 and up (linear, `metallic_albedo`).
pub fn paint_metal(c: [f32; 3], name: &str) -> f32 {
    const COLOURED: f32 = 0.4;
    let n = name.to_lowercase();
    let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let white = ["white", "bianco", "blanc", "weiss", "snow", "ivory"].iter().any(|w| n.contains(w));
    if white || (hi >= 0.78 && lo >= 0.6 * hi) {
        WHITE_METAL
    } else if c[0].min(c[1]) >= 0.12 * hi && c[2] < 0.25 * hi && hi >= 0.4 {
        COLOURED
    } else {
        METALLIC
    }
}

/// The metalness of a colour printed on a dark metallic: a light grey or white there is print, which as a metal shows the asphalt
/// (matt_field_c6_vette's lettering went dark grey): the white metallics'
/// (`paint_metal`).
fn print_metal(c: [f32; 3]) -> f32 {
    let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let light = ((hi - 0.3) / 0.15).clamp(0.0, 1.0) * ((lo - 0.7 * hi) / (0.15 * hi.max(1e-6))).clamp(0.0, 1.0);
    (METALLIC - light * (METALLIC - WHITE_METAL)).min(paint_metal(c, ""))
}

/// The brightest channel a metallic paint has to stay under for
/// `print_metal`: on a silver, light grey is the paint.
const DARK_METALLIC: f32 = 0.25;

/// A car paint finish (ours: the families of the stock paints and of CSP's
/// car-paint templates).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Finish {
    Solid,
    Metallic,
    Pearl,
    Matte,
    /// chrome / liquid-metal wraps (CSP `Material_CarPaint_Chrome` / `_Metal`)
    Chrome,
}

impl Finish {
    pub fn as_str(self) -> &'static str {
        match self {
            Finish::Solid => "solid",
            Finish::Metallic => "metallic",
            Finish::Pearl => "pearl",
            Finish::Matte => "matte",
            Finish::Chrome => "chrome",
        }
    }

    pub fn parse(s: &str) -> Option<Finish> {
        [Finish::Solid, Finish::Metallic, Finish::Pearl, Finish::Matte, Finish::Chrome].into_iter().find(|f| f.as_str() == s)
    }
}

/// The stock parameters of a paint finish: the `.oemmultilayercolor`
/// fields (Customization.proto: 4 metallic, 5 roughness, 6 clear coat, 7
/// clear-coat roughness, 8 normal intensity = the paint layer's flakes_NM
/// strength, the metal flake) and the same values on a livery material's
/// Base layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FinishParams {
    pub metal: f32,
    pub rough: f32,
    pub clear_coat: f32,
    pub clear_coat_rough: f32,
    pub flake: f32,
}

/// The stock values of `f` (medians over the 763 stock car paints, by
/// name): solid (225 with no metallic field: Mazda Classic Red, Abarth Gara
/// White) metalness 0, roughness 0.3, clear coat 0.6, clear-coat roughness
/// 0, no flake; metallic / mica (190) 0.85 (`paint_metal`: whites 0.5),
/// 0.45, 0.7, 0, flake 0.4; pearl (30) 0.6 (the light ones as metallics), 0.4, 0.7, 0, 0.3; matte / satin /
/// frozen (39): the clear coat rough (0.3) and thinner - a solid matte
/// (BMW Cup Black Matte, Lotus Matte Black) 0.2, 0.4, 0.4, 0.3, 0.1, a
/// metallic one (`metallic`: BMW Frozen, Abarth Grigio Opaco) 0.85, 0.5,
/// 0.5, 0.3, 0.2; chrome (the stock polished / chrome-plated trims, 9)
/// 0.98, 0.15, 0.8, 0.1, 0.05. `c`: the colour (linear), `name`: the skin's
/// names (`paint_metal`).
pub fn finish_params(f: Finish, metallic: bool, c: [f32; 3], name: &str) -> FinishParams {
    let p = |metal, rough, clear_coat, clear_coat_rough, flake| FinishParams { metal, rough, clear_coat, clear_coat_rough, flake };
    match f {
        Finish::Solid => p(0.0, 0.3, 0.6, 0.0, 0.0),
        Finish::Metallic => p(paint_metal(c, name), 0.45, 0.7, 0.0, 0.4),
        Finish::Pearl => p(paint_metal(c, name).min(0.6), 0.4, 0.7, 0.0, 0.3),
        Finish::Matte if metallic => p(paint_metal(c, name), 0.5, 0.5, 0.3, 0.2),
        Finish::Matte => p(0.2, 0.4, 0.4, 0.3, 0.1),
        Finish::Chrome => p(0.98, 0.15, 0.8, 0.1, 0.05),
    }
}

/// The prefix of the kn5's own ksAmbient / ksDiffuse, kept by the CSP stage
/// (`csp::apply`) beside the values a config sets. CSP draws a headlamp
/// with a shader of its own ([REFRACTING_HEADLIGHT_0]) and darkens the AC1
/// lens before it (bmw_m3_e30: 0.3 / 0.2 to 0.1 / 0.1): without that shader
/// AC1's light is the right one.
pub const OWN_LIGHT: &str = "@own_";
/// Marks the materials a config of CSP's library (not of the car's folder)
/// changed.
pub const SHARED_CONFIG: &str = "@shared";
/// The metalness a CSP PBR shader (`nePBR*`) gives a part: that shader takes
/// its colour map as the metal's own reflectance, no ks light and no
/// txMaps mask as AC1's shaders do.
pub const PBR_METAL: &str = "@pbr_metal";
/// What such a shader multiplies the colour map with (`Brightness` of CSP's
/// templates, its ksDiffuse).
pub const PBR_GAIN: &str = "@pbr_gain";
/// What it reflects where it is no metal (`Reflectance`, 0.04 for plastic).
pub const PBR_REFLECTS: &str = "@pbr_reflects";
/// The colour such a shader's detail map gives the whole part, over its own
/// (`DetailNormalPBRSecondaryColor` at `DetailScale` 0).
pub const PBR_COLOUR: &str = "@pbr_colour";
/// What CSP's glass shader takes from txNormal: nothing (0), the normal (1),
/// the opacity too (2; `UseNormalMapWithAlpha` of its material templates).
pub const NORMAL_USE: &str = "extUseNormalMap";
/// Marks a material a config keeps lit by day and night (`csp::always_lit`).
pub const ALWAYS_LIT: &str = "@always_lit";

/// How a map's texels become an EVO base colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tone {
    /// the texel times a level (f32 bits)
    Plain(u32),
    /// what AC1 shows of it in the sun (`shown`): steps of the light
    /// (`light_step`), whether the paint is a metallic one
    Lit(i32, bool),
    /// a brake disc's: AC1's light on it (`light_step`) and its highlight (of
    /// 255) as a bare metal (`steel`)
    Steel(i32, u8),
}

impl Tone {
    /// A plain level, snapped to quarter stops.
    pub fn plain(gain: f32) -> Tone {
        Tone::Plain(snap_gain(gain).to_bits())
    }

    /// A plain level that may be over the picture's own, snapped to quarter stops.
    pub fn raised(gain: f32) -> Tone {
        Tone::Plain(snap_raised(gain).to_bits())
    }

    /// The sunlit look of an exterior material.
    pub fn lit(m: &Material, metallic: bool) -> Tone {
        let s = light_step(prop(m, "ksAmbient").unwrap_or(0.3), prop(m, "ksDiffuse").unwrap_or(0.4));
        // (one that glows by itself shows its picture)
        Tone::Lit(if prop(m, ALWAYS_LIT).is_some() { s.max(light_step(0.4, 0.45)) } else { s }, metallic)
    }

    /// The light of a part CSP's PBR shader draws, `gain` its Brightness
    /// (`PBR_GAIN`), no more than the kn5's: 1 is ksAmbient = ksDiffuse = 0.4
    /// (the library writes a Brightness on AC1's own shaders as 0.4 x it,
    /// Material_WindscreenBanner), the gain on linear light (`Dimmed`).
    fn dimmed(self, gain: f32) -> Tone {
        let gain = gain.max(0.0).powf(1.0 / 2.2);
        match self {
            Tone::Lit(s, metallic) => Tone::Lit(s.min(light_step(0.4 * gain, 0.4 * gain)), metallic),
            t => t,
        }
    }

    /// `lit` of a part that is not paint: AC1's own light where one of the
    /// configs CSP ships lowers it (`SHARED_CONFIG`; they are made for CSP's
    /// lights: bmw_m3_e30's red bumper line at ksDiffuse 0.6 -> 0.1) and on
    /// a lamp's part (nohesi_ford_mustang_gtd's tail lamp panes, no lamp
    /// mesh of its configs: ksDiffuse 0 under a red picture); else a config
    /// in the car's own folder as its author made it.
    pub fn part(m: &Material) -> Tone {
        if lamp_name(&m.name) || prop(m, SHARED_CONFIG).is_some() { Tone::lamp(m) } else { Tone::lit(m, false).street() }
    }

    /// `lit` of a lamp part: AC1's own light where any CSP config lowers it
    /// (`OWN_LIGHT`).
    pub fn lamp(m: &Material) -> Tone {
        let own = |n: &str, d: f32| prop(m, n).unwrap_or(d).max(prop(m, &format!("{OWN_LIGHT}{n}")).unwrap_or(0.0));
        Tone::Lit(light_step(own("ksAmbient", 0.3), own("ksDiffuse", 0.4)), false).street()
    }

    /// A brake disc's metal. AC1 lights its dark picture and lays a highlight in
    /// streaks over it (its shader's: ksSpecular by the picture's alpha), a
    /// quarter of it on the whole disc.
    fn disc(m: &Material, alpha: f32) -> Tone {
        let v = |n: &str, d: f32| prop(m, n).unwrap_or(d).max(0.0);
        Tone::Steel(light_step(v("ksAmbient", 0.3), v("ksDiffuse", 0.4)), (v("ksSpecular", 0.2).min(1.0) * alpha.clamp(0.0, 1.0) * 0.25 * 255.0).round() as u8)
    }

    /// No more light than a Kunos street paint has: the levels
    /// (`solid_albedo`) are measured there, and the parts AC1 lights harder
    /// (to 0.9 / 0.9) lost their colours to white (honda_s2000_a_spec's
    /// number plate: dark green digits came out mint).
    fn street(self) -> Tone {
        match self {
            Tone::Lit(s, metallic) => Tone::Lit(s.min(light_step(0.4, 0.45)), metallic),
            t => t,
        }
    }

    /// What AC1's screen shows of a texel (sRGB in and out; `shown`).
    fn screen(self, v: f32) -> f32 {
        match self {
            Tone::Plain(g) => lin_srgb(srgb_lin(v) * f32::from_bits(g)),
            Tone::Lit(s, _) | Tone::Steel(s, _) => shown(v * 2f32.powf(s as f32 / 8.0)),
        }
    }

    /// The base colour (linear) of a map colour (linear).
    pub fn rgb(self, c: [f32; 3]) -> [f32; 3] {
        self.level(c.map(|v| self.light(v)))
    }

    /// `rgb`, the part each channel goes through by itself.
    fn light(self, v: f32) -> f32 {
        match self {
            Tone::Plain(g) => v * f32::from_bits(g),
            Tone::Lit(..) | Tone::Steel(..) => srgb_lin(self.screen(lin_srgb(v))),
        }
    }

    /// `rgb`, the part that keeps the hue.
    fn level(self, d: [f32; 3]) -> [f32; 3] {
        match self {
            Tone::Plain(_) => d,
            Tone::Steel(_, spec) => {
                let y = d[0].max(d[1]).max(d[2]);
                // (what is drawn black, its holes, stays)
                let own = lin_srgb(y);
                let white = spec as f32 / 255.0 * (own / 0.1).min(1.0);
                let b = steel(srgb_lin(own + white));
                let w = white / (own + white).max(1e-6);
                d.map(|v| b * (w + (1.0 - w) * v / y.max(1e-6)))
            }
            Tone::Lit(_, metallic) => {
                let y = d[0].max(d[1]).max(d[2]);
                let c = if metallic { metallic_albedo(y) } else { solid_albedo(y) };
                let y = y.max(1e-6);
                let lo = d[0].min(d[1]).min(d[2]);
                // (a pale metallic's sunlit panels are at 0.6 of its colour)
                let (seen, sky) = if metallic { (SEEN_METALLIC - 0.4 * smooth(0.5, 0.8, lo / y), 0.0) } else { (SEEN, SKY) };
                let top = game_tone(c * seen + sky);
                // no channel gets darker than what the sky puts on it; the
                // others go up with the darkest, the hue stays AC1's
                let floor = lin_srgb(game_tone(sky));
                let (dark, bright) = (lin_srgb(lo / y * top), lin_srgb(top));
                let lift = if dark < floor && floor < bright { (bright - floor) / (bright - dark) } else { 1.0 };
                // (what is under the stock blacks is lifted to them in grey)
                let grey = (BLACK - c).max(0.0);
                d.map(|v| (untone(srgb_lin(bright - lift * (bright - lin_srgb(v / y * top)))) - sky).max(0.0) / seen + grey)
            }
        }
    }

    /// What a tiled detail multiplies the base with where the texel is `d`:
    /// tone(b d) / tone(b) on a light base.
    pub fn share(self, d: [f32; 3]) -> [f32; 3] {
        match self {
            Tone::Plain(_) | Tone::Steel(..) => d,
            Tone::Lit(..) => {
                let b = 0.5;
                let one = self.rgb([b; 3])[0].max(1e-6);
                self.rgb(d.map(|v| v * b)).map(|v| (v / one).min(1.0))
            }
        }
    }
}

/// AC1's light on a sunlit exterior part, before the tone curve: its
/// shaders' ksAmbient x ambient + ksDiffuse x sun x N.L times the exposure
/// (`track::look::rendered_light`'s sum, a gamma-space factor): 1.41 for a
/// Kunos street paint (0.4 / 0.45), in steps of an eighth of a stop.
pub fn light_step(ks_ambient: f32, ks_diffuse: f32) -> i32 {
    use crate::track::look::{AMBIENT_LUMA, EXPOSURE, SUN_ELEVATION_DEG, SUN_LUMA};
    let e = (ks_ambient.max(0.0) * AMBIENT_LUMA + ks_diffuse.max(0.0) * SUN_LUMA * SUN_ELEVATION_DEG.to_radians().sin()) * EXPOSURE;
    (e.max(1e-3).log2() * 8.0).round() as i32
}

/// What AC1 puts on the screen (0..1) for a texel under that light: the
/// channels run into white one by one, so a light orange turns yellow and
/// an off-white white. Measured on the AC1 skin previews against the skins'
/// own colours (1054 liveries of the library): the raw colour is 9..12
/// degrees of hue off between orange and yellow, this curve 0.6. Through
/// `Tone` and the game's tone curve in the sun: `SEEN`.
pub fn shown(x: f32) -> f32 {
    let x = 1.1 * x.max(0.0);
    x / (1.0 + x.powi(4)).powf(0.25)
}

/// What a solid paint's panels send into the game's tone curve, over the
/// base colour: 0.4..1.4 on the doors, 1.8..2.0 on the bonnets of the game's
/// photos (ks_lamborghini_miura_sv, ks_corvette_c7r, the white cars), and
/// what the sky's reflection in the clear coat adds: it lifts the darkest
/// channel most and turned every orange red (Miura: hue 8 for AC1's 17).
/// Fitted to the hues of seven paints there against AC1's previews: 4.9
/// degrees off at 2.0 without the sky, 2.4 at these.
const SEEN: f32 = 1.4;
const SKY: f32 = 0.03;
/// The same for a metallic paint: 0.3..1.1 on bati_fd3s_rx7 at metalness
/// 0.85, about 1.4 at the yellows' 0.4 (a metal has no colour of its own in
/// the sun).
const SEEN_METALLIC: f32 = 1.0;

/// The game's tone curve on one channel (Uchimura's, of the tracks' most
/// common preset: linear from 0.4, shoulder from 0.46, toe power 1.2; the
/// game's shader).
fn game_tone(x: f32) -> f32 {
    const M: f32 = 0.4;
    let s0 = M + (1.0 - M) * 0.1;
    let shoulder = 1.0 - (1.0 - s0) * (-(x - s0) / (1.0 - s0)).exp();
    let toe = M * (x.max(0.0) / M).powf(1.2);
    let w0 = 1.0 - smooth(0.0, M, x);
    let w2 = (x >= s0) as u8 as f32;
    toe * w0 + x * (1.0 - w0 - w2) + shoulder * w2
}

/// Its inverse: the darker channels of a colour are lifted by what the toe
/// takes from them, or every blue and orange came out purer than AC1 shows.
fn untone(p: f32) -> f32 {
    const N: usize = 4096;
    static T: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| (0..=N).map(|i| {
        let p = (i as f32 / N as f32).powi(2) * 0.95;
        let (mut lo, mut hi) = (0.0f32, 4.0f32);
        for _ in 0..40 {
            let mid = (lo + hi) / 2.0;
            if game_tone(mid) < p { lo = mid } else { hi = mid }
        }
        lo
    }).collect());
    let x = (p.clamp(0.0, 0.95) / 0.95).sqrt() * N as f32;
    let i = (x as usize).min(N - 1);
    t[i] + (t[i + 1] - t[i]) * (x - i as f32)
}

/// The least base colour of a lit part: the stock blacks.
const BLACK: f32 = 0.01;

/// The EVO albedo (linear, the strongest channel) for AC1's screen colour
/// `y` (linear) on a solid paint. Fitted to the paints both games have by
/// the same name (47 solid ones over the AC1 library, medians of EVO / AC1:
/// 1.1 under 0.1, 0.89 at 0.4, 0.74 at 0.6, 0.66 at 0.85: Kunos' whites are
/// 0.58..0.64).
pub fn solid_albedo(y: f32) -> f32 {
    y * (1.0 - 0.4 * y.clamp(0.0, 1.0))
}

/// A brake disc's: what its metal is in the game for AC1's screen colour `y`
/// (linear). Kunos' own swept rings are 0.45..0.56 (33 stock ones, the ceramic
/// ones 0.30..0.33, metalness 0.8) where the usual AC1 disc shows 0.084 (the
/// middle one of 334: 0.27 of the screen and its highlight); a dark one stays
/// darker (nohesi_bmw_m3_f80's, 0.12 of the screen). At AC1's own picture,
/// 0.01..0.05, all of them were black in the game.
fn steel(y: f32) -> f32 {
    (0.42 * (y.max(0.0) / 0.084).sqrt()).min(0.6)
}

/// The same for a metallic paint (41 pairs; 2.0 at 0.06, 1.6 at 0.17, 1.1 at
/// 0.4 and 0.6): a metal shows its surroundings, not the sun, and Kunos
/// paint it lighter - blacks aside (Diamond Black 0.008 / 0.013; the bare
/// power turned bmw_m3_e30's jet black charcoal).
pub fn metallic_albedo(y: f32) -> f32 {
    let y = y.max(0.0);
    (0.9 * y.powf(0.7)).min(2.0 * y)
}

pub fn is_flat_normal(img: &Image) -> bool {
    let step = ((img.w * img.h) as usize / 65536).max(1);
    let mut dev = 0f64;
    let mut n = 0f64;
    for p in img.px.chunks_exact(4).step_by(step) {
        dev += ((p[0] as f64 - 128.0).abs() + (p[1] as f64 - 128.0).abs()) / 255.0;
        n += 1.0;
    }
    dev / n.max(1.0) < 0.01
}

impl<'a> Tex<'a> {
    pub fn new(k: &'a Kn5<'a>, id: &str) -> Tex<'a> {
        let by_name = k.textures.iter().enumerate().filter(|(_, t)| t.active).map(|(i, t)| (t.name.to_lowercase(), i)).collect();
        let lim = std::env::var("ACECONV_TEXMAX").ok().and_then(|v| v.parse().ok()).unwrap_or(4096u32);
        Tex {
            k, by_name, base: format!("content\\cars\\{id}"), done: HashMap::default(), used_names: HashSet::default(), means: HashMap::default(), means_under: HashMap::default(), means_cut: HashMap::default(), metals: HashMap::default(), cover: HashMap::default(),
            max_color: lim.min(4096), max_other: lim.min(2048), default_skin: None, count: 0, bytes: 0, notes: Vec::new(),
            upscaled: Default::default(), density: uv_density(k), seen: Default::default(),
        }
    }

    /// `uv_density` of material `m` (0: unknown).
    fn density_of(&self, m: &Material) -> f32 {
        self.k.materials.iter().position(|x| std::ptr::eq(x, m)).and_then(|i| self.density.get(i)).copied().unwrap_or(0.0)
    }

    /// The UV cells of diffuse `name` that some mesh samples (its
    /// materials' triangles rasterised in UV space, wrapped into one tile).
    /// AC1 atlases leave a lot unused and black (ks_nissan_370z's body.dds:
    /// 41 % at 0, the painted texels 0.84): a mean over the whole image read
    /// a pearl white as 0.31 grey.
    fn coverage(&mut self, name: &str) -> Option<&Vec<bool>> {
        let key = name.to_lowercase();
        if !self.cover.contains_key(&key) {
            let mats: HashSet<usize> = self.k.materials.iter().enumerate()
                .filter(|(_, m)| m.texture("txDiffuse").map_or(false, |t| t.eq_ignore_ascii_case(name))).map(|(i, _)| i).collect();
            let mut nodes = Vec::new();
            self.k.root.walk(crate::ac1::kn5::IDENTITY, &mut nodes);
            let mut g = vec![false; COVER * COVER];
            let mut any = false;
            for (n, _) in nodes {
                let crate::ac1::kn5::NodeKind::Mesh(mesh) = &n.kind else { continue };
                if mesh.material_id < 0 || !mats.contains(&(mesh.material_id as usize)) {
                    continue;
                }
                for t in 0..mesh.index_count() / 3 {
                    let uv = [0, 1, 2].map(|j| mesh.uv(mesh.index(t * 3 + j) as usize));
                    if uv.iter().flatten().any(|v| !v.is_finite()) {
                        continue;
                    }
                    raster_uv(&mut g, uv);
                    any = true;
                }
            }
            let any = any && g.iter().any(|&c| c);
            self.cover.insert(key.clone(), any.then_some(g));
        }
        self.cover.get(&key).and_then(|c| c.as_ref())
    }

    /// The longest side of a colour map.
    pub fn most_colour(&self) -> u32 {
        self.max_color
    }

    /// The blended materials that are red or amber (`lens_colour`) on most
    /// of their own surface (`Hints::lenses`): ks_mazda_mx5_nd's windows
    /// share a picture with its tail lamps.
    pub fn lenses(&self) -> HashSet<String> {
        let red = |i: usize, m: &Material| {
            let (img, _, _) = self.image(m.texture("txDiffuse")?, None)?;
            let (mut all, mut red) = (0f32, 0f32);
            for ([u, v], a) in crate::car::skins::surface_samples(self.k, i) {
                let at = |t: f32, n: u32| ((t.rem_euclid(1.0) * n as f32) as u32).min(n - 1);
                let p = ((at(v, img.h) * img.w + at(u, img.w)) * 4) as usize;
                all += a;
                red += if lens_colour([0, 1, 2, 3].map(|c| img.px[p + c] as f32 / 255.0)) { a } else { 0.0 };
            }
            Some(red > 0.7 * all)
        };
        self.k.materials.iter().enumerate().filter(|(i, m)| blended(m) && red(*i, m).unwrap_or(false))
            .map(|(_, m)| m.name.to_lowercase()).collect()
    }

    /// The mean (sRGB 0..1, alpha last) of texture `name` over the texels a
    /// mesh samples (`coverage`; the whole image when no mesh uses it).
    pub fn covered_mean(&mut self, name: &str, skin: Option<&Path>) -> Option<[f32; 4]> {
        let (img, _, _) = self.image(name, skin)?;
        let Some(g) = self.coverage(name).cloned() else { return Some(mean(&img)) };
        let (w, h) = (img.w as usize, img.h as usize);
        let step = ((w * h) / 65536).max(1);
        let (mut s, mut n) = ([0f64; 4], 0f64);
        for (i, p) in img.px.chunks_exact(4).enumerate().step_by(step) {
            let (x, y) = (i % w, i / w);
            if g[(y * COVER / h) * COVER + x * COVER / w] {
                for k in 0..4 {
                    s[k] += p[k] as f64 / 255.0;
                }
                n += 1.0;
            }
        }
        if n < 1.0 {
            return Some(mean(&img));
        }
        Some([(s[0] / n) as f32, (s[1] / n) as f32, (s[2] / n) as f32, (s[3] / n) as f32])
    }

    /// The mean of `m`'s picture (sRGB 0..1, alpha last) over its own
    /// surface: many cars have the glass of windows and lamps in one picture,
    /// and `covered_mean` takes all of it (ks_porsche_919_hybrid_2016's lamp
    /// covers were as dark as the edge of its windscreen). And the share of
    /// it that lays more than 0.15 over what is behind (`picture`).
    fn surface_mean(&mut self, m: &Material, skin: Option<&Path>) -> Option<([f32; 4], f32)> {
        let name = m.texture("txDiffuse")?;
        let (img, _, _) = self.image(name, skin)?;
        let (mut s, mut n, mut drawn) = ([0f64; 4], 0f64, 0f64);
        self.on_surface(m, &img, |p, a| {
            for (k, s) in s.iter_mut().enumerate() {
                *s += p[k] as f64 / 255.0 * a;
            }
            n += a;
            let hi = p[0].max(p[1]).max(p[2]) as f32 * p[3] as f32 / (255.0 * 255.0);
            drawn += if hi > 0.15 { a } else { 0.0 };
        });
        if n > 0.0 { Some((s.map(|v| (v / n) as f32), (drawn / n) as f32)) } else { self.covered_mean(name, skin).map(|mu| (mu, 0.0)) }
    }

    /// The mean of a pane's picture (`surface_mean`) and the alpha half of its
    /// surface is under: a dark border or a strip does not count for the glass.
    pub fn pane(&mut self, m: &Material, skin: Option<&Path>) -> Option<([f32; 4], f32)> {
        let (mu, _) = self.surface_mean(m, skin)?;
        let (img, _, _) = self.image(m.texture("txDiffuse")?, skin)?;
        let (mut of, mut n) = ([0f64; 256], 0f64);
        self.on_surface(m, &img, |p, a| {
            of[p[3] as usize] += a;
            n += a;
        });
        let mut under = 0f64;
        let half = of.iter().position(|a| { under += a; under >= 0.5 * n }).filter(|_| n > 0.0);
        Some((mu, half.map_or(mu[3], |v| v as f32 / 255.0)))
    }

    /// What a multimap's `maps` does to the gloss and the reflection of `m`
    /// on its own surface (one atlas often has chrome, plastic and paint:
    /// ks_mercedes_amg_gt3's grille bars): the mean gloss, the mean of the
    /// reflection and what a fiftieth of it is over (1 without one;
    /// ks_maserati_levante's badge and vents on the black of its grille).
    fn masks(&mut self, m: &Material, maps: Option<&Arc<Image>>) -> (f32, f32, f32) {
        let Some(d) = maps else { return (1.0, 1.0, 1.0) };
        let (mut gloss, mut n, mut of) = (0f64, 0f64, [0f64; 256]);
        let mut add = |p: &[u8], a: f64| {
            gloss += p[1] as f64 * a;
            of[p[2] as usize] += a;
            n += a;
        };
        if !self.on_surface(m, d, &mut add) {
            // (no mesh shows it: the whole map)
            d.px.chunks_exact(4).step_by(((d.w * d.h) as usize / 65536).max(1)).for_each(|p| add(p, 1.0));
        }
        let mean = of.iter().enumerate().map(|(v, c)| v as f64 * c).sum::<f64>();
        let (mut over, mut most) = (0f64, 255);
        while most > 0 && (over + of[most]) * 50.0 < n {
            over += of[most];
            most -= 1;
        }
        let part = |s: f64| (s / n / 255.0) as f32;
        (part(gloss), part(mean), most as f32 / 255.0)
    }

    /// The texels of `img` the meshes of material `m` show, with their area;
    /// whether there are any.
    fn on_surface(&self, m: &Material, img: &Image, mut f: impl FnMut(&[u8], f64)) -> bool {
        let Some(i) = self.k.materials.iter().position(|x| std::ptr::eq(x, m)) else { return false };
        let samples = crate::car::skins::surface_samples(self.k, i);
        for &([u, v], a) in &samples {
            let at = |t: f32, n: u32| ((t.rem_euclid(1.0) * n as f32) as u32).min(n - 1);
            let p = ((at(v, img.h) * img.w + at(u, img.w)) * 4) as usize;
            f(&img.px[p..p + 4], a as f64);
        }
        !samples.is_empty()
    }

    /// `find_ci` in a skin folder, which is listed once.
    fn skin_file(&self, dir: &Path, name: &str) -> Option<PathBuf> {
        // (a name the listing cannot answer for: a path, or one Windows
        // compares by more than ASCII)
        if !name.is_ascii() || name.contains(['/', '\\', ':', '~']) || name.ends_with(['.', ' ']) {
            return crate::ac1::car::find_ci(dir, name);
        }
        let mut seen = self.seen.borrow_mut();
        if !seen.dirs.contains_key(dir) {
            let l = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_ascii_lowercase()).collect();
            seen.dirs.insert(dir.to_path_buf(), l);
        }
        seen.dirs[dir].contains(&name.to_ascii_lowercase()).then(|| dir.join(name))
    }

    /// The source bytes of a texture: the skin's own file when the skin
    /// replaces it, else the kn5's embedded one.
    fn read(&self, name: &str, skin: Option<&Path>) -> Option<(Cow<'a, [u8]>, Place)> {
        if let Some(p) = skin.and_then(|d| self.skin_file(d, name)) {
            if let Ok(b) = std::fs::read(&p) {
                return Some((b.into(), Place::File(p)));
            }
        }
        let i = *self.by_name.get(&name.to_lowercase())?;
        Some((self.k.textures[i].data.into(), Place::Kn5(i)))
    }

    /// The bytes and whether they are the skin's own. (A NULL.dds the kn5
    /// holds is a picture as any, mostly white: 149 cars show parts that are
    /// only it in AC1's light, black where that is 0 - they were a grey for
    /// want of one: nohesi_ford_mustang_gtd's dash panel.)
    pub fn source(&self, name: &str, skin: Option<&Path>) -> Option<(Cow<'a, [u8]>, bool)> {
        if name.is_empty() {
            return None;
        }
        self.read(name, skin).map(|(b, p)| (b, matches!(p, Place::File(_))))
    }

    /// The content hash of a texture, whether it is the skin's own, and its
    /// bytes when they had to be read for it.
    pub fn hash(&self, name: &str, skin: Option<&Path>) -> Option<(u64, bool, Option<Cow<'a, [u8]>>)> {
        if let Some((d, a)) = name.split_once(ALPHA_OF) {
            if a.starts_with('*') {
                let d = self.hash(d, skin)?;
                return Some((d.0 ^ h64(a.as_bytes()), d.1, None));
            }
            let (d, a) = (self.hash(d, skin)?, self.hash(a, skin)?);
            return Some((d.0 ^ a.0.rotate_left(23), d.1 || a.1, None));
        }
        if name.is_empty() {
            return None;
        }
        let p = match skin.and_then(|d| self.skin_file(d, name)) {
            Some(p) => Place::File(p),
            None => Place::Kn5(*self.by_name.get(&name.to_lowercase())?),
        };
        if let Some(h) = self.seen.borrow().hash.get(&p) {
            return Some((*h, matches!(p, Place::File(_)), None));
        }
        let (b, p) = self.read(name, skin)?;
        let h = h64(&b);
        let own = matches!(p, Place::File(_));
        self.seen.borrow_mut().hash.insert(p, h);
        Some((h, own, Some(b)))
    }

    /// Let the pictures read go: the last texture is written.
    pub fn forget(&mut self) {
        self.seen = Default::default();
    }

    pub fn image(&self, name: &str, skin: Option<&Path>) -> Option<(Arc<Image>, bool, u64)> {
        let (h, from_skin, bytes) = self.hash(name, skin)?;
        {
            let mut seen = self.seen.borrow_mut();
            if let Some(i) = seen.images.iter().position(|x| x.0 == h) {
                let x = seen.images.remove(i);
                let img = x.1.clone();
                seen.images.push(x);
                return Some((img, from_skin, h));
            }
        }
        let img = if let Some((d, a)) = name.split_once(ALPHA_OF) {
            let d = self.image(d, skin)?.0;
            match a.strip_prefix('*').and_then(|a| a.parse::<f32>().ok()) {
                Some(s) => Arc::new(map_px(&d, |c| [c[0], c[1], c[2], (c[3] as f32 * s + 0.5).min(255.0) as u8])),
                None => Arc::new(with_alpha(&d, &self.image(a, skin)?.0)),
            }
        } else {
            let b = match bytes {
                Some(b) => b,
                None => self.source(name, skin)?.0,
            };
            Arc::new(texture::decode_any(&b).ok().filter(|i| i.w > 0 && i.h > 0)?)
        };
        let mut seen = self.seen.borrow_mut();
        seen.images.push((h, img.clone()));
        let mut n: usize = seen.images.iter().map(|x| x.1.px.len()).sum();
        while n > SEEN_BYTES {
            n -= seen.images.remove(0).1.px.len();
        }
        Some((img, from_skin, h))
    }

    /// The longest side for a new texture (ours): the caps above; a
    /// non-default skin's variant at most 2048; past 560 MB of mips at most
    /// 1024, past 700 MB at most 512 (stock cars carry 132..553 MB, p90 369:
    /// the budget only stops a car from going past the largest stock one;
    /// at 200 / 320 MB it cut the Pagani's 2048 skins to 1024 / 512 in
    /// conversion order, below both AC1 and stock).
    fn cap(&self, colour: bool, skin: Option<&str>) -> u32 {
        let mut c = if colour { self.max_color } else { self.max_other };
        if let (Some(s), Some(d)) = (skin, &self.default_skin) {
            if !s.eq_ignore_ascii_case(d) {
                c = c.min(2048);
            }
        }
        if self.bytes > 700 << 20 {
            c = c.min(512);
        } else if self.bytes > 560 << 20 {
            c = c.min(1024);
        }
        c
    }

    /// A texture path free of both our own earlier picks and any file already
    /// in the package (the donor template's), ignoring case: the game finds
    /// files by the hash of the lower-cased path, so `EXT_Rim_AO.texture` and
    /// `ext_rim_ao.texture` would be one file.
    pub(crate) fn unique_path(&mut self, files: &Files, dir: &str, stem: &str) -> String {
        // (a name ending in null, AC1's black_null.dds, reads as the editor's
        // empty stand-in, Null.texture)
        let stem = &if stem.ends_with("null") { format!("{stem}_c") } else { stem.to_string() };
        let mut p = format!("{dir}\\{stem}.texture");
        let mut n = 2;
        let taken = |p: &str| {
            let mips = format!("{p}mips");
            files.map.keys().any(|k| k.eq_ignore_ascii_case(p) || k.eq_ignore_ascii_case(&mips))
        };
        while self.used_names.contains(&p.to_lowercase()) || taken(&p) {
            p = format!("{dir}\\{stem}_{n}.texture");
            n += 1;
        }
        self.used_names.insert(p.to_lowercase());
        p
    }

    /// `src`: the AC1 texture's relative name (the header's source path).
    /// A colour map we made (sRGB, stock format), written at `path`.
    pub fn put_colour(&mut self, files: &mut Files, path: &str, img: &Image, src: &str) {
        let fmt = colour_format(img, false);
        self.put(files, path, img, fmt, true, src);
    }

    /// A flat tangent-space normal map at `path` (stock normal-map format).
    pub fn put_flat_normal(&mut self, files: &mut Files, path: &str, src: &str) {
        let img = Image { w: 8, h: 8, px: [128u8, 128, 255, 255].repeat(64) };
        self.put(files, path, &img, Fmt::Bc6h, false, src);
    }

    fn put(&mut self, files: &mut Files, path: &str, img: &Image, fmt: Fmt, srgb: bool, src: &str) {
        let e = texture::encode(img, fmt, srgb, src);
        self.count += 1;
        self.bytes += e.mips.len();
        files.put(path, e.header);
        files.put(&format!("{path}mips"), e.mips);
    }

    /// The material's AC1 detail map when it goes to a layer
    /// (`detail_layer`) instead of the base map: a multimap detail with
    /// detailUVMultiplier >= 1. Baked, a tiled detail's texels are averaged
    /// away (multipliers of 50..400 put hundreds of tiles across one base
    /// texel: carbon weave, leather grain, alcantara turn flat), and every
    /// detail variant of one diffuse duplicates the whole base map (the
    /// Pagani: six 2048 copies of EXT_Skin per skin, which then hit the
    /// texture budget and came out at 1024 / 512). A multiplier under 1
    /// (0 = one constant texel) stays baked, and so does a flat detail on
    /// paint. Returns (image, hash, multiplier, textured: colour variance >
    /// 0.0002; else a flat colour).
    pub fn tiled_detail(&self, m: &Material, skin: Option<&Path>, bake_flat: bool) -> Option<(Arc<Image>, u64, f32, bool)> {
        let name = m.texture("txDetail").filter(|_| uses_detail(m))?;
        let mult = prop(m, "detailUVMultiplier").unwrap_or(1.0).abs();
        if mult < 1.0 {
            return None;
        }
        let (d, _, h) = self.image(name, skin)?;
        let textured = colour_var(&d) > 0.0002;
        // a flat detail on paint is the livery colour (Kunos street cars):
        // it stays in the base map, where no paint channel can touch it
        // (elsewhere outside, so AC1's light falls on the two together)
        if bake_flat && !textured {
            return None;
        }
        Some((d, h, mult, textured))
    }

    /// The base colour of a material as AC1 shows it: the diffuse map times
    /// the detail map where the diffuse alpha is 0 (AC1 multimap rule:
    /// colour = diffuse x lerp(detail, 1, diffuse alpha); Kunos street cars
    /// keep their paint colour in the detail map: ks_mazda_miata's Skin_00 is
    /// a light grey with alpha 0 and each skin's metal_detail.dds is the
    /// colour). A detail that goes to a layer (`tiled_detail`) is left out
    /// of the map. Returns (path, mean linear colour as shown, layer
    /// included).
    /// `tone`: the material's light (AC1 ksAmbient / ksDiffuse), baked into
    /// the map - a bound colour map wins over Base_Basecolor, so a tint
    /// there never reached the screen (black AC1 cabin plastic drawn in its
    /// atlas grey). In steps: one atlas shared by many materials gets a few
    /// variants, not one per material.
    /// `shine`: AC1's reflection, put into the colour and a metalness map
    /// beside it (`metal_of`).
    pub fn albedo(&mut self, files: &mut Files, m: &Material, skin: Option<(&str, &Path)>, tone: Tone, shine: Option<&Shine>) -> Option<(String, [f32; 3])> {
        let paint = matches!(tone, Tone::Lit(..));
        let dname = m.texture("txDiffuse").unwrap_or("").to_string();
        let (h, from_skin, _) = self.hash(&dname, skin.map(|s| s.1))?;
        let detail_name = m.texture("txDetail").filter(|_| uses_detail(m)).unwrap_or("").to_string();
        let layered = self.tiled_detail(m, skin.map(|s| s.1), paint);
        let det = self.image(&detail_name, skin.map(|s| s.1));
        let mult = prop(m, "detailUVMultiplier").unwrap_or(1.0).abs().max(0.01);
        let dh = det.as_ref().map(|d| d.2).unwrap_or(0);
        // a layered detail is not in the base map: one base per diffuse
        let look = {
            use std::hash::{Hash, Hasher};
            let mut s = std::hash::DefaultHasher::new();
            (tone, shine.map(|x| (x.level.to_bits(), x.dimmed.map(|p| (p.colour.map(|c| c.map(f32::to_bits)), [p.metal, p.gain, p.plain].map(f32::to_bits))), x.over, x.tinted.to_bits(), x.mask.as_ref().map(|m| m.1)))).hash(&mut s);
            s.finish()
        };
        let key = if layered.is_some() {
            (h ^ 0x5eed_1a7e ^ look, Role::Color)
        } else {
            (h ^ dh.rotate_left(17) ^ (mult.to_bits() as u64) << 7 ^ look, Role::Color)
        };
        let lut: Vec<f32> = (0..256).map(|i| srgb_lin(i as f32 / 255.0)).collect();
        // the layer's mean (linear, toned for paint): only for the mean colour
        let layer_mean = layered.as_ref().map(|(d, _, _, _)| {
            let mu = mean(d);
            tone.share([srgb_lin(mu[0]), srgb_lin(mu[1]), srgb_lin(mu[2])])
        });
        // shown mean = mean(v a) + layer mean x mean(v (1 - a))
        let shown = |s: &Self, p: &str| -> [f32; 3] {
            let all = s.means.get(p).copied().unwrap_or([0.5; 3]);
            match (&layer_mean, s.means_under.get(p)) {
                (Some(lm), Some(u)) => [all[0] - u[0] + lm[0] * u[0], all[1] - u[1] + lm[1] * u[1], all[2] - u[2] + lm[2] * u[2]],
                _ => all,
            }
        };
        if let Some(Some(p)) = self.done.get(&key) {
            let p = p.clone();
            let c = shown(self, &p);
            return Some((p, c));
        }
        let (img, _, _) = self.image(&dname, skin.map(|s| s.1))?;
        let img = self.upscaled.get(h).map(Arc::new).unwrap_or(img);
        let img = texture::fit(&img, self.cap(true, skin.map(|s| s.0)), true);
        let det_img = if layered.is_some() { None } else { det.map(|d| d.0) };
        let (dmean, tiled) = match &det_img {
            Some(d) => {
                let mu = mean(d);
                ([srgb_lin(mu[0]), srgb_lin(mu[1]), srgb_lin(mu[2])], colour_var(d) > 0.002 && mult <= 16.0)
            }
            None => ([1.0; 3], false),
        };
        let has_detail = det_img.is_some() || layered.is_some();
        let dmean = if layered.is_some() { [1.0; 3] } else { dmean };
        let (w, hh) = (img.w, img.h);
        let mut px = vec![0u8; (w * hh * 4) as usize];
        // a metallic livery's whites and yellows are less metal than its base
        // (`paint_metal`), or matt_field_c6_vette's white lettering is grey
        let print = matches!(tone, Tone::Lit(_, true)) && shine.is_none();
        let mut metal = vec![0u8; if shine.is_some() || print { (w * hh) as usize } else { 0 }];
        let mut sum = [0f64; 3];
        let mut under = [0f64; 3];
        let (mut left, mut nl) = ([0f64; 3], 0f64);
        let (mut msum, mut mlo, mut mhi) = (0f64, 255u8, 0u8);
        // the means count only the texels a mesh shows
        let cover = self.coverage(&dname).cloned();
        let mut n = 0f64;
        // one channel of a texel under AC1's light (`Tone::light`), for every
        // value under every alpha when the detail is one colour
        let shade = |c: u8, d: f32, a: f32| tone.light(lut[c as usize] * (d + (1.0 - d) * a));
        let bytes: Vec<u8> = (0..=65535).map(|i| (lin_srgb(i as f32 / 65535.0) * 255.0 + 0.5) as u8).collect();
        let byte = |v: f32| bytes[(v.clamp(0.0, 1.0) * 65535.0 + 0.5) as usize];
        let alpha = |a: u8| if has_detail { a as f32 / 255.0 } else { 1.0 };
        let table: Vec<[Vec<f32>; 3]> = if tiled || img.px.len() < 1 << 20 { Vec::new() } else {
            let mut used = [false; 256];
            img.px.chunks_exact(4).for_each(|c| used[if has_detail { c[3] } else { 0 } as usize] = true);
            (0..256).into_par_iter().map(|a| [0, 1, 2].map(|k| if used[a] { (0..=255).map(|c| shade(c, dmean[k], alpha(a as u8))).collect() } else { Vec::new() })).collect()
        };
        // rows in parallel; the sums one texel after the other, their last bits
        // depend on the order
        const BAND: usize = 64;
        let (wu, hu) = (w as usize, hh as usize);
        let mut lit = vec![[0f32; 3]; wu * BAND.min(hu)];
        for y0 in (0..hu).step_by(BAND) {
            let rows = BAND.min(hu - y0);
            let at = y0 * wu * 4..(y0 + rows) * wu * 4;
            px[at.clone()].par_chunks_mut(wu * 4).zip(lit.par_chunks_mut(wu)).zip(img.px[at.clone()].par_chunks(wu * 4)).enumerate().for_each(|(r, ((out, lit), row))| {
                let y = (y0 + r) as u32;
                for (x, ((o, l), c)) in out.chunks_exact_mut(4).zip(lit).zip(row.chunks_exact(4)).enumerate() {
                    let d = if tiled {
                        let dd = det_img.as_ref().unwrap();
                        let dx = ((x as f32 / w as f32 * mult * dd.w as f32) as u32) % dd.w;
                        let dy = ((y as f32 / hh as f32 * mult * dd.h as f32) as u32) % dd.h;
                        let j = ((dy * dd.w + dx) * 4) as usize;
                        [lut[dd.px[j] as usize], lut[dd.px[j + 1] as usize], lut[dd.px[j + 2] as usize]]
                    } else {
                        dmean
                    };
                    let t = table.get(if has_detail { c[3] } else { 0 } as usize);
                    let v = tone.level([0, 1, 2].map(|k| t.map_or_else(|| shade(c[k], d[k], alpha(c[3])), |t| t[k][c[k] as usize])));
                    let (v, met) = shine.map_or_else(|| (v, if print { print_metal(v) } else { 0.0 }), |s| s.over(v, s.mask_at(x as f32 / w as f32, y as f32 / hh as f32)));
                    *l = v;
                    for k in 0..3 {
                        o[k] = byte(v[k]);
                    }
                    // (the metalness waits in the alpha, `metal` takes it below)
                    o[3] = if shine.is_some() || print { (met * 255.0 + 0.5) as u8 } else if has_detail { 255 } else { c[3] };
                }
            });
            if shine.is_some() || print {
                let row = &mut px[y0 * wu * 4..(y0 + rows) * wu * 4];
                for (i, (o, c)) in row.chunks_exact_mut(4).zip(img.px[at.clone()].chunks_exact(4)).enumerate() {
                    metal[y0 * wu + i] = o[3];
                    o[3] = if has_detail { 255 } else { c[3] };
                }
            }
            for (i, (l, c)) in lit.iter().zip(img.px[at].chunks_exact(4)).enumerate() {
                let (x, y) = (i % wu, y0 + i / wu);
                let wgt = cover.as_ref().map_or(1.0, |g| if g[y * COVER / hu * COVER + x * COVER / wu] { 1.0f32 } else { 0.0 });
                n += wgt as f64;
                let a = alpha(c[3]);
                let cut = c[3] as f32 / 255.0 * wgt;
                nl += cut as f64;
                for k in 0..3 {
                    sum[k] += (l[k] * wgt) as f64;
                    under[k] += (l[k] * (1.0 - a) * wgt) as f64;
                    left[k] += (l[k] * cut) as f64;
                }
                if let Some(&v) = metal.get(y0 * wu + i).filter(|_| wgt > 0.0) {
                    msum += v as f64 / 255.0;
                    (mlo, mhi) = (mlo.min(v), mhi.max(v));
                }
            }
        }
        let n = n.max(1.0);
        let mean_lin = [(sum[0] / n) as f32, (sum[1] / n) as f32, (sum[2] / n) as f32];
        let out = Image { w, h: hh, px };
        let dir = match (from_skin, skin) {
            (true, Some((sname, _))) => format!("{}\\skins\\{}", self.base, slug(sname)),
            _ => match skin {
                // a detail map from the skin also makes this skin-specific
                Some((sname, sp)) if layered.is_none() && crate::ac1::car::find_ci(sp, &detail_name).is_some() => format!("{}\\skins\\{}", self.base, slug(sname)),
                _ => format!("{}\\texture", self.base),
            },
        };
        let stem = match tone {
            Tone::Plain(g) if f32::from_bits(g) < 1.0 => format!("{}_l{}", slug(&dname), (-f32::from_bits(g).log2() * 4.0).round() as i32),
            Tone::Plain(g) if f32::from_bits(g) > 1.0 => format!("{}_h{}", slug(&dname), (f32::from_bits(g).log2() * 4.0).round() as i32),
            _ => slug(&dname),
        };
        let p = self.unique_path(files, &dir, &stem);
        let fmt = colour_format(&out, paint);
        let src = ac1_name(&dname, from_skin, skin.map(|s| s.0));
        self.put(files, &p, &out, fmt, true, &src);
        self.done.insert(key, Some(p.clone()));
        self.means.insert(p.clone(), mean_lin);
        self.means_under.insert(p.clone(), [(under[0] / n) as f32, (under[1] / n) as f32, (under[2] / n) as f32]);
        if nl > 0.0 {
            self.means_cut.insert(p.clone(), left.map(|v| (v / nl) as f32));
        }
        if shine.is_some() || print {
            // a map only where the metalness varies
            let map = (mhi.saturating_sub(mlo) > 25).then(|| {
                let img = Image { w, h: hh, px: metal.iter().flat_map(|&v| [v, v, v, 255]).collect() };
                let img = texture::fit(&img, self.cap(false, skin.map(|s| s.0)), false);
                let mp = self.unique_path(files, &dir, &format!("{stem}_m"));
                self.put(files, &mp, &img, Fmt::Bc4, false, &src);
                mp
            });
            self.metals.insert(p.clone(), (map, (msum / n) as f32));
        }
        let c = shown(self, &p);
        Some((p, c))
    }

    /// The metalness map of a colour map made with a `Shine` (None: the same
    /// all over) and its mean.
    pub fn metal_of(&self, colour: &str) -> Option<(Option<String>, f32)> {
        self.metals.get(colour).cloned()
    }

    /// The mean colour (linear) of what the alpha of colour map `p` leaves.
    pub fn cut_colour(&self, p: &str) -> Option<[f32; 3]> {
        self.means_cut.get(p).copied()
    }

    /// The EVO path of texture `name` in `role` (None: missing, flat or black
    /// where that means "no map"). `skin`: the skin folder that may replace it.
    pub fn get(&mut self, files: &mut Files, name: &str, role: Role, skin: Option<(&str, &Path)>) -> Option<String> {
        // (white is no normal map, and says nothing as a gloss)
        if name.eq_ignore_ascii_case(NO_PICTURE) && matches!(role, Role::Normal | Role::Rough(..)) {
            return None;
        }
        let (h, from_skin, _) = self.hash(name, skin.map(|s| s.1))?;
        let key = (h, role);
        if let Some(p) = self.done.get(&key) {
            return p.clone();
        }
        let (img, _, _) = self.image(name, skin.map(|s| s.1))?;
        let dir = match (from_skin, skin) {
            (true, Some((sname, _))) => format!("{}\\skins\\{}", self.base, slug(sname)),
            _ => format!("{}\\texture", self.base),
        };
        let stem = slug(name);
        let src = ac1_name(name, from_skin, skin.map(|s| s.0));
        let out = match role {
            Role::Color => {
                let img = self.upscaled.get(h).map(Arc::new).unwrap_or(img);
                let img = texture::fit(&img, self.cap(true, skin.map(|s| s.0)), true);
                let p = self.unique_path(files, &dir, &stem);
                let fmt = colour_format(&img, false);
                self.put(files, &p, &img, fmt, true, &src);
                Some(p)
            }
            Role::Normal => {
                if is_flat_normal(&img) {
                    None
                } else {
                    let img = self.upscaled.get_as(h, crate::car::upscale::Slot::Normal).map(Arc::new).unwrap_or(img);
                    let img = texture::fit(&img, self.cap(false, skin.map(|s| s.0)), false);
                    let p = self.unique_path(files, &dir, &format!("{stem}_nm"));
                    self.put(files, &p, &img, Fmt::Bc6h, false, &src);
                    Some(p)
                }
            }
            Role::Alpha => {
                let img = texture::fit(&img, self.cap(false, skin.map(|s| s.0)), false);
                let a = map_px(&img, |c| [c[3], c[3], c[3], 255]);
                let p = self.unique_path(files, &dir, &format!("{stem}_at"));
                self.put(files, &p, &a, Fmt::Bc4, false, &src);
                Some(p)
            }
            Role::Mask => {
                let img = texture::fit(&img, self.cap(false, skin.map(|s| s.0)), false);
                let peak = img.px.chunks_exact(4).map(|c| c[0].max(c[1]).max(c[2])).max().unwrap_or(0).max(1) as f32;
                let a = map_px(&img, |c| {
                    let v = (c[0].max(c[1]).max(c[2]) as f32 * 255.0 / peak).round().min(255.0) as u8;
                    [v, v, v, 255]
                });
                let p = self.unique_path(files, &dir, &format!("{stem}_mask"));
                self.put(files, &p, &a, Fmt::Bc4, false, &src);
                Some(p)
            }
            Role::Lens { tone, solid, level, over, tinted } => {
                let shine = lens_shine(level, over, tinted);
                let img = self.upscaled.get(h).map(Arc::new).unwrap_or(img);
                let img = texture::fit(&img, self.cap(true, skin.map(|s| s.0)), true);
                let img = map_px(&img, |c| {
                    let (v, _, drawn) = lens_px(&shine, tone, c, solid);
                    let v = v.map(|v| (lin_srgb(v) * 255.0 + 0.5).clamp(0.0, 255.0) as u8);
                    [v[0], v[1], v[2], (drawn * 255.0 + 0.5) as u8]
                });
                let p = self.unique_path(files, &dir, &format!("{stem}_lens"));
                self.put(files, &p, &img, Fmt::Bc7, true, &src);
                Some(p)
            }
            Role::Detail(tone) => {
                // the AC1 detail colours as they multiply the base (linear),
                // with their share of the base's tone, the three channels
                // together: one by one the hue stayed out (bmw_1m's orange
                // is such a map: red, hue 3 for AC1's 11)
                let img = texture::fit(&img, self.cap(true, skin.map(|s| s.0)), true);
                let img = map_px(&img, |c| {
                    let v = tone.share([0, 1, 2].map(|k| srgb_lin(c[k] as f32 / 255.0))).map(|v| (lin_srgb(v) * 255.0 + 0.5).clamp(0.0, 255.0) as u8);
                    [v[0], v[1], v[2], 255]
                });
                let p = self.unique_path(files, &dir, &format!("{stem}_detail"));
                self.put(files, &p, &img, Fmt::Bc1D, true, &src);
                Some(p)
            }
            Role::Splat => {
                // where the detail shows (1 - diffuse alpha), linear, in every
                // channel: the detail layer reads its own, the template's
                // other layers are off
                let img = texture::fit(&img, self.cap(false, skin.map(|s| s.0)), false);
                let a = map_px(&img, |c| [255 - c[3], 255 - c[3], 255 - c[3], 255]);
                let p = self.unique_path(files, &dir, &format!("{stem}_splat"));
                self.put(files, &p, &a, Fmt::Bc1, false, &src);
                Some(p)
            }
            Role::Wear(w) => {
                let img = texture::fit(&img, self.cap(false, skin.map(|s| s.0)), false);
                let a = map_px(&img, |c| wear_px(w, c));
                let (suffix, fmt) = match w {
                    Wear::Dirt => ("dirt", Fmt::Bc1),
                    Wear::Damage => ("damage", Fmt::Bc1),
                    Wear::Areas => ("areas", Fmt::Bc1),
                    Wear::Front => ("areas_front", Fmt::Bc4),
                };
                let p = self.unique_path(files, &dir, &format!("{stem}_{suffix}"));
                self.put(files, &p, &a, fmt, false, &src);
                Some(p)
            }
            Role::Rough(e, s) => {
                let (exp, spec) = (e as f32 / 1000.0, s as f32 / 1000.0);
                let img = self.upscaled.get_as(h, crate::car::upscale::Slot::Mask).map(Arc::new).unwrap_or(img);
                let img = texture::fit(&img, self.cap(false, skin.map(|s| s.0)), false);
                // R = specular mask, G = glossiness (exponent multiplier)
                let rimg = map_px(&img, |c| {
                    let r = roughness((exp * (c[1] as f32 / 255.0)).max(1.0), spec * (c[0] as f32 / 255.0));
                    let v = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
                    [v, v, v, 255]
                });
                let p = self.unique_path(files, &dir, &format!("{stem}_r"));
                self.put(files, &p, &rimg, Fmt::Bc4, false, &src);
                Some(p)
            }
        };
        self.done.insert(key, out.clone());
        out
    }
}

impl<'a> Tex<'a> {
    /// The tiled-detail layer of a multimap material (`tiled_detail`):
    /// AC1 shows `diffuse x lerp(detail(uv x detailUVMultiplier), 1, diffuse
    /// alpha)`; EVO's layer blend `lerp(base, layer x base, w)` with the
    /// layer's colour map at UV scale = the multiplier, multiply mode and
    /// w = 1 - diffuse alpha gives exactly that over the un-detailed base
    /// map (`albedo` leaves the detail out when this applies). The detail
    /// normal map (txNormalDetail, strength detailNormalBlend) rides on the
    /// same layer. None when the detail is baked instead, or the diffuse
    /// alpha hides it everywhere.
    pub fn detail_layer(&mut self, files: &mut Files, m: &Material, skin: Option<(&str, &Path)>, tone: Tone) -> Option<DetailLayer> {
        let (dimg, _, mult, textured) = self.tiled_detail(m, skin.map(|s| s.1), matches!(tone, Tone::Lit(..)))?;
        let dname = m.texture("txDiffuse")?.to_string();
        let (img, _, _) = self.image(&dname, skin.map(|s| s.1))?;
        let (mut lo, mut hi) = (255u8, 0u8);
        for c in img.px.chunks_exact(4).step_by(3) {
            lo = lo.min(c[3]);
            hi = hi.max(c[3]);
        }
        if lo > 247 {
            return None;
        }
        // textured: the detail as the layer's colour map; flat: its colour
        // as the layer's constant (linear, see Role::Detail)
        let (map, colour) = if textured {
            (Some(self.get(files, m.texture("txDetail")?, Role::Detail(tone), skin)?), [1.0; 3])
        } else {
            let mu = mean(&dimg);
            (None, tone.share([srgb_lin(mu[0]), srgb_lin(mu[1]), srgb_lin(mu[2])]))
        };
        let splat = if hi < 8 { None } else { Some(self.get(files, &dname, Role::Splat, skin)?) };
        let normal = m.texture("txNormalDetail").and_then(|n| self.get(files, n, Role::Normal, skin))
            .map(|p| (p, prop(m, "detailNormalBlend").unwrap_or(1.0).clamp(0.0, 1.0)));
        Some(DetailLayer { map, colour, normal, mult, splat })
    }
}

/// Lay `d` as the material's Blue layer: every attribute multiplies (the
/// layer's own value 1 leaves it as the base has it) except the colour,
/// which takes the detail map; normals combine. Blue: the layer no paint
/// channel drives (the converter's designs customise the primary channel
/// only, which recolours Red); Green carries the stock micro detail
/// (`finish_layers`).
pub fn apply_detail(s: &mut Msg, d: &DetailLayer) {
    let k = |n: &str| format!("Blue{n}");
    setp(s, &k("_Enable"), &[1.0]);
    // colour multiplies; every other attribute has neither flag, which
    // leaves it as the base has it (stock liveries rely on that: a layer
    // with neither flag does not touch the attribute)
    const ATTRS: [&str; 13] = ["BaseColor", "Roughness", "Metalness", "Reflectance", "AmbientOcclusion", "ClearCoat", "ClearCoatRoughness", "MicroShadows", "LightWrap", "Anisotropy", "MicroFiber", "Height", "Emissive"];
    for a in ATTRS {
        setp(s, &k(&format!("OverrideReplace_{a}")), &[0.0]);
        setp(s, &k(&format!("OverrideMultiply_{a}")), &[(a == "BaseColor") as u8 as f32]);
    }
    for a in ["Roughness", "Metalness", "Reflectance", "AmbientOcclusion", "ClearCoat", "ClearCoatRoughness", "MicroShadows", "LightWrap"] {
        setp(s, &k(&format!("_{a}")), &[1.0]);
    }
    setp(s, &k("_Basecolor"), &[d.colour[0], d.colour[1], d.colour[2], 1.0]);
    for f in ["Metalness", "Roughness", "AmbientOcclusion", "Opacity", "ClearCoat", "ClearCoatNormal", "ClearCoatRoughness", "Anisotropy", "Emissive", "DetailMask"] {
        setp(s, &k(&format!("_Has{f}Map")), &[0.0]);
    }
    setp(s, &k("_HasBaseColorMap"), &[d.map.is_some() as u8 as f32]);
    set_slot(s, &k("_BaseColorMap"), d.map.as_deref().unwrap_or(""));
    for uv in ["_UVscale", "_UVscaleNormal", "_UVscalePbr"] {
        setp(s, &k(uv), &[d.mult, d.mult]);
    }
    setp(s, &k("OverrideCombine_Normal"), &[1.0]);
    setp(s, &k("OverrideCombine_ClearCoatNormal"), &[0.0]);
    match &d.normal {
        Some((p, n)) => {
            set_slot(s, &k("_NormalMap"), p);
            setp(s, &k("_HasNormalMap"), &[1.0]);
            setp(s, &k("_NormalScale"), &[*n]);
        }
        None => setp(s, &k("_HasNormalMap"), &[0.0]),
    }
    match &d.splat {
        None => {
            setp(s, "Splatmap_UseConstant", &[1.0]);
            setp(s, "Splatmap_Constant", &[0.0, 0.0, 1.0, 0.0]);
        }
        Some(p) => {
            set_slot(s, "SpatMap", p);
            setp(s, "Splatmap_UseConstant", &[0.0]);
            setp(s, "Splatmap_UVscale", &[1.0, 1.0]);
            setp(s, "Splatmap_Tighten", &[0.0]);
            setp(s, "Splatmap_UseVertexInsteadOfTexture", &[0.0]);
            setp(s, "Splatmap_AddVertexColor", &[0.0]);
        }
    }
}

// ------------------------------------------------------ finishing layers --

/// What a part is made of, for the stock finishing layers (`finish_layers`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    Paint,
    /// the rim's paint (VehicleRim EXT_RIM)
    Rim,
    Leather,
    /// alcantara, suede, velvet
    Alcantara,
    /// seat cloth, headliner
    Fabric,
    Carpet,
    Carbon,
    Rubber,
    Plastic,
    /// painted / bare metal and chrome (stock chrome carries the same layer)
    Metal,
    Brushed,
}

/// The kn5 material property the CSP stage sets on the materials a CSP
/// library template picks (`csp::apply`): the template's surface class
/// (`Surface::code`), the most reliable class there is. Not an AC1 shader
/// variable; nothing but `surface_of` reads it.
pub const SURFACE_PROP: &str = "@surface";

impl Surface {
    const ALL: [Surface; 11] = [Surface::Paint, Surface::Rim, Surface::Leather, Surface::Alcantara, Surface::Fabric, Surface::Carpet, Surface::Carbon, Surface::Rubber, Surface::Plastic, Surface::Metal, Surface::Brushed];

    pub fn code(self) -> u32 {
        Surface::ALL.iter().position(|s| *s == self).unwrap_or(0) as u32 + 1
    }

    pub fn from_code(c: f32) -> Option<Surface> {
        let i = c.round() as i64 - 1;
        (0..Surface::ALL.len() as i64).contains(&i).then(|| Surface::ALL[i as usize])
    }

    /// The class of a CSP library material template (materials_interior.ini:
    /// `Material_Leather_v2`, `Material_Carbon`, ...); None for the generic
    /// ones (`Material_InteriorPBR*`), whose parents do not say either.
    pub fn of_csp_template(name: &str) -> Option<Surface> {
        let n = name.trim().to_ascii_lowercase();
        let n = n.strip_prefix("material_")?;
        const BY: [(&str, Surface); 10] = [
            ("leather", Surface::Leather), ("dashboardleather", Surface::Leather), ("velvet", Surface::Alcantara),
            ("fabric", Surface::Fabric), ("carpet", Surface::Carpet), ("carbon", Surface::Carbon),
            ("plastic", Surface::Plastic), ("aluminium", Surface::Metal), ("metal", Surface::Metal), ("chrome", Surface::Metal),
        ];
        BY.iter().find(|(p, _)| n.starts_with(p)).map(|x| x.1)
    }

    /// The class a material name (or texture name) says, first match in
    /// this order (a "carbon_leather" wheel is carbon, a "leather_dash"
    /// leather).
    pub fn of_name(s: &str) -> Option<Surface> {
        let s = s.to_ascii_lowercase();
        let rules: [(&str, Surface); 9] = [
            (r"carbon|kevlar|(^|[^a-z])cf([^a-z]|$)", Surface::Carbon),
            (r"alcantara|suede|velvet|velour|microfib", Surface::Alcantara),
            (r"leather|pelle|leder|cuir|nappa", Surface::Leather),
            (r"carpet|floor_?mat|moquette|tappet", Surface::Carpet),
            (r"fabric|cloth|textil|upholst|headliner|tessuto|stoff|tissu", Surface::Fabric),
            (r"rubber|gomma|gummi|gasket|weatherstrip|(^|[^a-z])seals?([^a-z]|$)", Surface::Rubber),
            (r"brushed|spazzolat", Surface::Brushed),
            (r"chrome|cromat|chrom|alumin|allumin|(^|[^a-z])alu([^a-z]|$)|steel|acciaio|titan|exhaust|scarico|(^|[^a-z])metal([^a-z]|$)|metallo", Surface::Metal),
            (r"plastic|plastica|kunststoff|plastique", Surface::Plastic),
        ];
        rules.iter().find(|(p, _)| re(p).is_match(&s)).map(|x| x.1)
    }
}

/// The surface class of one section's material: paint and the rim by kind;
/// a generic part by the CSP template that picked it (`SURFACE_PROP`), else
/// its material name, else its diffuse / detail texture names. None: no
/// stock finishing layer (glass, lamps, mirrors, discs, rim blur, and
/// parts nothing names).
pub fn surface_of(m: &Material, kind: Kind, rim: Option<RimSlot>) -> Option<Surface> {
    match kind {
        Kind::Paint => Some(Surface::Paint),
        Kind::Rim if rim == Some(RimSlot::Rim) => Some(Surface::Rim),
        Kind::Generic if rim.is_none() => prop(m, SURFACE_PROP).and_then(Surface::from_code)
            // the body colour carried into the cabin or the engine bay
            .or_else(|| re(r"car_?paint").is_match(&m.name.to_lowercase()).then_some(Surface::Paint))
            .or_else(|| Surface::of_name(&m.name))
            .or_else(|| m.texture("txDiffuse").and_then(Surface::of_name))
            // metal_detail.dds is AC1's stock paint sparkle, on painted
            // shells, cabin paint, seats and belts alike: it names nothing
            // (1024 fleet materials were classed metal by it alone)
            .or_else(|| m.texture("txDetail").filter(|t| uses_detail(m) && !t.to_lowercase().replace('_', "").starts_with("metaldetail")).and_then(Surface::of_name)),
        _ => None,
    }
}

/// One stock micro-detail layer: the shared textures and the values the
/// stock materials of that class give them (medians over the extracted
/// stock cars; see docs/FIDELITY_CHECKS.md row 84). "" = no such map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Micro {
    pub uv: f32,
    /// tangent-space normal combined into the base's (`*OverrideCombine_Normal`)
    pub normal: (&'static str, f32),
    /// AO multiplied in (`*OverrideMultiply_AmbientOcclusion`), strength
    pub ao: (&'static str, f32),
    /// roughness added (`*OverrideCombine_AdditiveRoughness`), amount
    pub rough: (&'static str, f32),
    /// clear-coat normal combined, strength and its own UV scale (0: the layer's)
    pub coat: (&'static str, f32, f32),
    /// anisotropy direction map replacing the base's, strength and UV rotation
    pub aniso: (&'static str, f32, f32),
}

/// The stock scuff layer (`Scuff_*`, independent of the splat layers):
/// a shared roughness-variation map at a UV scale, how much it moves the
/// roughness, reflectance and clear-coat roughness.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scuff {
    pub map: &'static str,
    pub uv: f32,
    pub rough: f32,
    pub refl: f32,
    pub coat_rough: f32,
}

const NONE: (&str, f32) = ("", 0.0);

/// The stock finishing layers of a surface class. Measured over the 5406
/// extracted stock car materials (by material name class: the most common
/// layer signature, its median UV scale and strengths; the scuff map the
/// class's scuffed materials use most):
/// - paint: orange_peel_NM as clear-coat normal (470 of the EXT_SKIN*
///   layers, scale 0.02, own UV 30); scuff off (267 of 331 paints);
/// - rim: orange_peel_NM clear-coat normal (327 of 378 rim layers, 0.1, own
///   UV 10); scuff off (367 of 496);
/// - leather: Detail_Leather_Fine NM / AO / R (88 layers; UV 35, normal 0.2,
///   AO 0.2, roughness +0.2, clear-coat normal 0.12); scuff detail_noise_R
///   UV 1 (294 of 319);
/// - alcantara: T_Alcantara_Cloth_N + T_Alcantara_AO (52 of 58; UV 10,
///   0.2, AO 0.4); fabric the same layer (177 of 314; AO 0.2); carpet
///   T_Fabric_ArchLiner N / AO / R (58 of 71 carpets; UV 60, normal 3, AO
///   0.6, roughness +0.4); all three scuff detail_noise_R UV 1;
/// - carbon: T_CarbonFiber_Twill N + AN (118; UV 800, 0.25, anisotropy 0.4
///   rotated 90); scuff T_Scuffed_R UV 15;
/// - rubber: detail_rubber NM + AO (UV 150, 1.0, AO 0.4); T_Scuffed_R UV 20;
/// - plastic: flakes_NM (420 of 653; UV 80, 0.4); T_Scuffed_R UV 18;
/// - metal / chrome: flakes_NM (670 of 890; UV 100, 0.2); T_Scuffed_R UV 20;
///   brushed: Brushed_mask_NM (UV 100, 0.25).
pub fn recipe(s: Surface) -> (Option<Micro>, Option<Scuff>) {
    let micro = |uv: f32| Micro { uv, normal: NONE, ao: NONE, rough: NONE, coat: ("", 0.0, 0.0), aniso: ("", 0.0, 0.0) };
    let noise = |rough: f32, refl: f32, coat_rough: f32| Some(Scuff { map: "content\\cars\\common_assets\\textures\\noise\\detail_noise_R.texture", uv: 1.0, rough, refl, coat_rough });
    let scuffed = |uv: f32, rough: f32, refl: f32, coat_rough: f32| Some(Scuff { map: "content\\cars\\common_assets\\textures\\scuff\\T_Scuffed_R.texture", uv, rough, refl, coat_rough });
    const PEEL: &str = "content\\cars\\common_assets\\textures\\carpaint\\orange_peel_NM.texture";
    const FLAKES: &str = "content\\cars\\common_assets\\textures\\carpaint\\flakes_NM.texture";
    const CLOTH_N: &str = "content\\cars\\common_assets\\textures\\alcantara\\T_Alcantara_Cloth_N.texture";
    const CLOTH_AO: &str = "content\\cars\\common_assets\\textures\\alcantara\\T_Alcantara_AO.texture";
    match s {
        Surface::Paint => (Some(Micro { coat: (PEEL, 0.02, 30.0), ..micro(50.0) }), None),
        Surface::Rim => (Some(Micro { coat: (PEEL, 0.1, 10.0), ..micro(20.0) }), None),
        Surface::Leather => (Some(Micro {
            normal: ("content\\cars\\common_assets\\textures\\leather\\Detail_Leather_Fine_NM.texture", 0.2),
            ao: ("content\\cars\\common_assets\\textures\\leather\\Detail_Leather_Fine_AO.texture", 0.2),
            rough: ("content\\cars\\common_assets\\textures\\leather\\Detail_Leather_Fine_R.texture", 0.2),
            coat: ("content\\cars\\common_assets\\textures\\leather\\Detail_Leather_Fine_NM.texture", 0.12, 0.0),
            ..micro(35.0)
        }), noise(0.1, 0.1, 0.2)),
        Surface::Alcantara => (Some(Micro { normal: (CLOTH_N, 0.2), ao: (CLOTH_AO, 0.4), ..micro(10.0) }), noise(0.0, 0.1, 0.0)),
        Surface::Fabric => (Some(Micro { normal: (CLOTH_N, 0.2), ao: (CLOTH_AO, 0.2), ..micro(10.0) }), noise(0.0, 0.1, 0.0)),
        Surface::Carpet => (Some(Micro {
            normal: ("content\\cars\\common_assets\\textures\\cloth\\T_Fabric_ArchLiner_N.texture", 3.0),
            ao: ("content\\cars\\common_assets\\textures\\cloth\\T_Fabric_ArchLiner_AO.texture", 0.6),
            rough: ("content\\cars\\common_assets\\textures\\cloth\\T_Fabric_ArchLiner_R.texture", 0.4),
            ..micro(60.0)
        }), noise(0.0, 0.1, 0.0)),
        Surface::Carbon => (Some(Micro {
            normal: ("content\\cars\\common_assets\\textures\\carbon\\T_CarbonFiber_Twill_N.texture", 0.25),
            aniso: ("content\\cars\\common_assets\\textures\\carbon\\T_CarbonFiber_Twill_AN.texture", 0.4, 90.0),
            ..micro(800.0)
        }), scuffed(15.0, 0.15, 0.15, 0.35)),
        Surface::Rubber => (Some(Micro {
            normal: ("content\\cars\\common_assets\\textures\\plastic\\detail_rubber_NM.texture", 1.0),
            ao: ("content\\cars\\common_assets\\textures\\plastic\\detail_rubber_AO.texture", 0.4),
            ..micro(150.0)
        }), scuffed(20.0, 0.1, 0.1, 0.15)),
        Surface::Plastic => (Some(Micro { normal: (FLAKES, 0.4), ..micro(80.0) }), scuffed(18.0, 0.15, 0.07, 0.2)),
        Surface::Metal => (Some(Micro { normal: (FLAKES, 0.2), ..micro(100.0) }), scuffed(20.0, 0.15, 0.12, 0.25)),
        Surface::Brushed => (Some(Micro { normal: ("content\\cars\\common_assets\\textures\\metal\\Brushed_mask_NM.texture", 0.25), ..micro(100.0) }), scuffed(20.0, 0.15, 0.12, 0.25)),
    }
}

/// What the recipe's UV scales of class `s` are multiplied by on a part
/// mapped at `density` UV units per metre. The stock scales belong to stock
/// UVs, one unwrapped atlas at a fraction of a unit per metre (the medians
/// below: 19 stock cars, 450 sections): leather's 35 repeats its grain 6
/// times a metre there. An AC1 part without a detail map tiles its colour
/// map instead (fleet median 8.6 units per metre on leather, 3..10 on the
/// others): the same 35 is 300 repeats a metre, a grain below a millimetre
/// that is only noise. Such a part keeps the stock repeats per metre.
pub fn uv_fit(s: Surface, density: f32) -> f32 {
    let stock = match s {
        Surface::Rim => 0.83,
        Surface::Plastic => 0.30,
        Surface::Metal => 0.27,
        Surface::Rubber | Surface::Alcantara => 0.18,
        Surface::Leather | Surface::Fabric | Surface::Carbon => 0.17,
        Surface::Paint | Surface::Carpet | Surface::Brushed => 0.16,
    };
    if density > stock { stock / density } else { 1.0 }
}

/// Every game texture `recipe` references (for tests and the docs).
#[cfg(test)]
pub fn recipe_textures() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = Vec::new();
    for s in Surface::ALL {
        let (m, sc) = recipe(s);
        if let Some(m) = m {
            v.extend([m.normal.0, m.ao.0, m.rough.0, m.coat.0, m.aniso.0]);
        }
        if let Some(sc) = sc {
            v.push(sc.map);
        }
    }
    v.retain(|p| !p.is_empty());
    v.sort_unstable();
    v.dedup();
    v
}

/// The ripple of the clear coat (stock: orange peel, 0.02 on every paint) on the
/// Base layer, for a part whose layers are taken: AC1's flake map is on Blue
/// (every Kunos car's paint) and `finish_layers` leaves such a part alone.
/// A small effect in the game: it breaks up a mirror's edges a little (bmw_1m).
fn coat_ripple(s: &mut Msg, surf: Surface, density: f32) {
    let Some(mi) = recipe(surf).0.filter(|m| !m.coat.0.is_empty() && m.coat.2 > 0.0) else { return };
    if !has_slot(s, "Base_ClearCoatNormalMap") || crate::io::material::get_slot(s, "Base_ClearCoatNormalMap").is_some_and(|p| !p.is_empty()) {
        return;
    }
    let uv = mi.coat.2 * uv_fit(surf, density);
    set_slot(s, "Base_ClearCoatNormalMap", mi.coat.0);
    setp(s, "Base_HasClearCoatNormalMap", &[1.0]);
    setp(s, "Base_ClearCoatNormalScale", &[mi.coat.1]);
    setp(s, "Base_CustomClearCoatNormalUV", &[1.0]);
    setp(s, "Base_UVscaleClearCoatNormal", &[uv, uv]);
}

/// The layer the stock micro detail goes on: Green. Red is the paint
/// channel (the designs' OEM colour lands there) and Blue carries the AC1
/// detail map (`apply_detail`); Green is driven by no design (their
/// secondary / tertiary channels are left empty) and stock uses it for the
/// same purpose (T_Alcantara_Cloth_N on 482 materials, orange peel on 339
/// EXT_SKIN* layers).
const MICRO_LAYER: &str = "Green";

/// Lay the stock finishing layers of `surf` on `s`, the way stock materials
/// of that class carry them: the micro-detail layer (`Micro`) on Green
/// when `layer_free` (no AC1 detail map / detail normal / splat map: those
/// stay as AC1 has them), the scuff layer (`Scuff`) always. Only the
/// parameters and slots the template's shader lists are set (`setp`).
/// `density`: the part's UV units per metre (`uv_fit`).
pub fn finish_layers(s: &mut Msg, surf: Surface, layer_free: bool, density: f32) {
    let (micro, scuff) = recipe(surf);
    let fit = uv_fit(surf, density);
    if let (Some(mi), true) = (micro, layer_free && has(s, &format!("{MICRO_LAYER}_Enable"))) {
        let l = MICRO_LAYER;
        let k = |n: &str| format!("{l}{n}");
        setp(s, &k("_Enable"), &[1.0]);
        // nothing replaced or multiplied but what the recipe names: the
        // base's colour, roughness, metalness ... stay
        const ATTRS: [&str; 13] = ["BaseColor", "Roughness", "Metalness", "Reflectance", "AmbientOcclusion", "ClearCoat", "ClearCoatRoughness", "MicroShadows", "LightWrap", "Anisotropy", "MicroFiber", "Height", "Emissive"];
        for a in ATTRS {
            setp(s, &k(&format!("OverrideReplace_{a}")), &[0.0]);
            setp(s, &k(&format!("OverrideMultiply_{a}")), &[0.0]);
        }
        let on = |p: &str| !p.is_empty() as u8 as f32;
        setp(s, &k("OverrideCombine_Normal"), &[on(mi.normal.0)]);
        setp(s, &k("OverrideCombine_ClearCoatNormal"), &[on(mi.coat.0)]);
        setp(s, &k("OverrideCombine_AdditiveRoughness"), &[on(mi.rough.0)]);
        setp(s, &k("OverrideMultiply_AmbientOcclusion"), &[on(mi.ao.0)]);
        setp(s, &k("OverrideReplace_Anisotropy"), &[on(mi.aniso.0)]);
        for f in ["BaseColor", "Metalness", "Opacity", "ClearCoat", "ClearCoatRoughness", "Emissive", "DetailMask", "Height"] {
            setp(s, &k(&format!("_Has{f}Map")), &[0.0]);
        }
        for (slot, flag, path) in [("_NormalMap", "_HasNormalMap", mi.normal.0), ("_AmbientOcclusionMap", "_HasAmbientOcclusionMap", mi.ao.0),
            ("_RoughnessMap", "_HasRoughnessMap", mi.rough.0), ("_ClearCoatNormalMap", "_HasClearCoatNormalMap", mi.coat.0), ("_AnisotropyMap", "_HasAnisotropyMap", mi.aniso.0)] {
            if has_slot(s, &k(slot)) {
                set_slot(s, &k(slot), path);
                setp(s, &k(flag), &[on(path)]);
            } else {
                setp(s, &k(flag), &[0.0]);
            }
        }
        setp(s, &k("_NormalScale"), &[mi.normal.1]);
        setp(s, &k("_AmbientOcclusion"), &[mi.ao.1]);
        setp(s, &k("_Roughness"), &[mi.rough.1]);
        setp(s, &k("_ClearCoatNormalScale"), &[mi.coat.1]);
        setp(s, &k("_Anisotropy"), &[mi.aniso.1]);
        setp(s, &k("_RotateUV"), &[(mi.aniso.2 != 0.0) as u8 as f32]);
        setp(s, &k("_UVRotationAngle"), &[mi.aniso.2]);
        setp(s, &k("_UVscale"), &[mi.uv * fit, mi.uv * fit]);
        setp(s, &k("_UVoffset"), &[0.0, 0.0]);
        setp(s, &k("_UVchannel"), &[0.0]);
        for c in ["Normal", "Pbr", "Anisotropy", "ClearCoatRoughness", "ClearCoat", "Opacity"] {
            setp(s, &k(&format!("_Custom{c}UV")), &[0.0]);
        }
        setp(s, &k("_CustomClearCoatNormalUV"), &[(mi.coat.2 > 0.0) as u8 as f32]);
        setp(s, &k("_UVscaleClearCoatNormal"), &[mi.coat.2 * fit, mi.coat.2 * fit]);
        // its weight: the constant splat's green (the layer is unseen
        // without it; Red / Blue keep theirs)
        let mut w = if crate::io::material::get_prop(s, "Splatmap_UseConstant", 1).is_some_and(|v| v[0] > 0.5) {
            crate::io::material::get_prop(s, "Splatmap_Constant", 4).unwrap_or_else(|| vec![0.0; 4])
        } else {
            vec![0.0; 4]
        };
        w.resize(4, 0.0);
        w[1] = 1.0;
        setp(s, "Splatmap_UseConstant", &[1.0]);
        setp(s, "Splatmap_Constant", &w);
    }
    if let (Some(sc), true) = (scuff, has(s, "Scuff_Enable") && has_slot(s, "Scuff_Map")) {
        setp(s, "Scuff_Enable", &[1.0]);
        set_slot(s, "Scuff_Map", sc.map);
        setp(s, "Scuff_UVscale", &[sc.uv * fit, sc.uv * fit]);
        setp(s, "Scuff_UVchannel", &[0.0]);
        setp(s, "Scuff_RotateUV", &[0.0]);
        setp(s, "Scuff_UseIntensityMap", &[0.0]);
        setp(s, "Scuff_GlobalIntensity", &[1.0]);
        setp(s, "Scuff_GlobalRoughnessIntensity", &[sc.rough]);
        setp(s, "Scuff_GlobalReflectanceIntensity", &[sc.refl]);
        setp(s, "Scuff_GlobalClearCoatRoughnessIntensity", &[sc.coat_rough]);
        for l in ["Red", "Green", "Blue"] {
            setp(s, &format!("Scuff_{l}RoughnessIntensity"), &[1.0]);
            setp(s, &format!("Scuff_{l}ClearCoatRoughnessIntensity"), &[1.0]);
        }
    }
}

// ------------------------------------------------------------ templates --

/// Where the templates come from: the generated `refmats` folder and the
/// cloned donor (already renamed to the mod id).
pub struct Templates {
    pub simple: Msg,
    /// `simple` on UberVehicleInteriorMaterial: every stock interior batch
    /// that is not glass / LED / mirror uses that shader, and the game
    /// throws "Interiors are missing car renderer cache" without it
    pub simple_int: Msg,
    pub emissive: Msg,
    pub glass_ext: Msg,
    pub glass_int: Msg,
    /// interior windscreen (VehicleGlassInterior, IsWindshield 1)
    pub windshield_int: Msg,
    /// the pane over the instruments (stock INT_GLASS)
    pub glass_gauge: Msg,
    pub lamp_glass: Msg,
    pub lamp: Msg,
    /// VehicleDisc (brake glow)
    pub disc: Msg,
    /// VehicleRim per slot, bared to one plain base layer
    pub rim: HashMap<RimSlot, Msg>,
}

fn load(p: &Path) -> Result<Msg> {
    let b = std::fs::read(p).map_err(|e| anyhow!("{}: {e}", p.display()))?;
    Msg::parse(&b)
}

fn donor_mat(files: &Files, id: &str, name: &str) -> Result<Msg> {
    let p = format!("content\\cars\\{id}\\materials\\{name}");
    let b = files.get(&p).ok_or_else(|| anyhow!("donor has no {p}"))?;
    Msg::parse(b)
}

impl Templates {
    pub fn load(refmats: &Path, files: &Files, id: &str) -> Result<Templates> {
        let mut lamp_glass = donor_mat(files, id, "EXT_LIGHTS_GLASS.material")?;
        let mut lamp = donor_mat(files, id, "EXT_LIGHTS_CHROME.material")?;
        // the donor's function masks / maps belong to the Abarth's lamps
        for m in [&mut lamp_glass, &mut lamp] {
            let names: Vec<String> = m.subs(5).iter().filter_map(|s| s.str(1)).collect();
            for n in names {
                if n.starts_with("Rain_") {
                    continue;
                }
                set_slot(m, &n, "");
            }
        }
        let plain = |name: &str| -> Result<Msg> {
            let p = format!("content\\cars\\{id}\\materials\\{name}");
            crate::donor::plain(files.get(&p).ok_or_else(|| anyhow!("donor has no {p}"))?)
        };
        let mut rim = HashMap::default();
        for (slot, f) in [(RimSlot::Rim, "EXT_RIM"), (RimSlot::Decal, "EXT_RIM_DECAL"), (RimSlot::Blur, "EXT_RIM_BLUR"), (RimSlot::BlurStatic, "EXT_RIM_BLUR_STATIC"), (RimSlot::DecalBlur, "EXT_RIM_DECAL_BLUR")] {
            rim.insert(slot, plain(&format!("{f}.material"))?);
        }
        // the Abarth's own windscreen dirt / refraction masks follow its UVs
        let mut windshield_int = donor_mat(files, id, "INT_WINDSHIELD.material")?;
        for n in ["DRS_CustomizedMap", "Rain_RefractionMask"] {
            set_slot(&mut windshield_int, n, "");
        }
        // the simple template is a bared ext_mech_blanking, which lists no
        // Blue / Green layer override switches: `setp` (template = whitelist)
        // then dropped BlueOverrideMultiply_BaseColor and an exterior tiled
        // detail (carbon, leather, alu) never tinted the base. The donor's
        // paint (same shader) lists them all.
        let mut simple = load(&refmats.join("simple_refmat.material"))?;
        if let Ok(paint) = donor_mat(files, id, "EXT_SKIN.material") {
            widen(&mut simple, &paint, "Override");
        }
        Ok(Templates {
            simple,
            simple_int: plain("INT_ELEC_BLANKING.material")?,
            emissive: load(&refmats.join("emi_refmat.material"))?,
            glass_ext: donor_mat(files, id, "EXT_WINDOWS.material")?,
            glass_int: donor_mat(files, id, "INT_WINDOWS.material")?,
            windshield_int,
            glass_gauge: donor_mat(files, id, "INT_GLASS.material")?,
            lamp_glass,
            lamp,
            disc: donor_mat(files, id, "EXT_DISC.material")?,
            rim,
        })
    }
}

/// What one section's material is made from.
pub struct MatIn<'m> {
    pub kind: Kind,
    pub m: &'m Material,
    pub interior: bool,
    /// the skin (name, folder) whose textures replace the kn5's
    pub skin: Option<(&'m str, PathBuf)>,
    /// paint: the livery's finish (`car::skins::Finishes`)
    pub finish: Finish,
    /// paint: a matte finish over a metallic paint (frozen / satin metallic)
    pub metallic: bool,
}

/// Add to `m` (zero-valued) every property of `other` whose name contains
/// `pat` and that `m` lacks, when both are the same shader.
fn widen(m: &mut Msg, other: &Msg, pat: &str) {
    if m.str(1) != other.str(1) {
        return;
    }
    let names: Vec<String> = other.subs(4).iter().filter_map(|p| p.str(1)).filter(|n| n.contains(pat)).collect();
    for n in names {
        if !has(m, &n) {
            set_prop(m, &n, &[0.0]);
        }
    }
}

/// Whether the template lists texture slot `name`.
fn has_slot(m: &Msg, name: &str) -> bool {
    m.subs(5).iter().any(|s| s.str(1).as_deref() == Some(name))
}

fn has(m: &Msg, name: &str) -> bool {
    crate::io::material::get_prop(m, name, 1).is_some()
}

fn setp(m: &mut Msg, name: &str, v: &[f32]) {
    // only parameters the template's shader has (stock materials of the
    // same shader are the whitelist)
    if has(m, name) {
        set_prop(m, name, v);
    }
}

/// The `.material` of one section (its blend state synced to its
/// `blendMode` variable, `sync_blend`).
pub fn build(files: &mut Files, tex: &mut Tex, t: &Templates, inp: &MatIn) -> Msg {
    let mut m = build_kind(files, tex, t, inp);
    sync_blend(&mut m);
    own(t, &mut m);
    m
}

/// The stock windows and brake disc are children of a common material: what
/// was changed is flagged as this car's own, or the game shows the parent's
/// (its drilled disc on every AC1 one, its window tint on a blackened pane).
fn own(t: &Templates, m: &mut Msg) {
    let of = m.str(20);
    let from = [&t.disc, &t.glass_ext, &t.glass_int, &t.windshield_int].into_iter().find(|f| of.is_some() && f.str(20) == of);
    if let Some(from) = from {
        crate::io::material::own_changes(m, from);
    }
}

/// Whether an AC1 lens' mean is a picture, not plain glass (black.dds, the
/// greenish tint of ks_toyota_gt86's at alpha 0.2, honda_s2000_a_spec's grey
/// at 0.12: the clear lens): what it lays over the lamp, colour x alpha, on
/// the whole or on a twentieth of it (`drawn`: ks_toyota_supra_mkiv's one
/// lens is clear but for its red and amber rear lamps).
fn picture(mu: [f32; 4], drawn: f32) -> bool {
    mu[0].max(mu[1]).max(mu[2]) * mu[3] > 0.1 || drawn > 0.05
}

fn tinted(m: &Material) -> f32 {
    prop(m, "extColoredReflection").unwrap_or(0.0).clamp(0.0, 1.0)
}

/// Whether a material of this name (lower case) is a mirror when AC1
/// reflects much on it (`reflectance_on`).
fn may_mirror(name: &str) -> bool {
    !re(r"(black|nero|plastic|rubber|gomma|carbon|trim)").is_match(name) || re(r"(chrom|crom|light|lamp|refl)").is_match(name)
}

/// AC1's reflection of `m` over a clear coat of `coat` (`Shine`).
fn shine_of(tex: &Tex, m: &Material, skin: Option<(&str, &Path)>, coat: f32) -> Shine {
    let multimap = { let s = m.shader.to_lowercase(); s.contains("multimap") || s.contains("damage") };
    let mask = m.texture("txMaps").filter(|_| multimap).and_then(|t| tex.image(t, skin.map(|s| s.1))).map(|(d, _, h)| (d, h));
    Shine { level: reflection(m), over: prop(m, "isAdditive").unwrap_or(0.0) != 1.0, mask, coat, tinted: tinted(m), mirror: may_mirror(&m.name.to_lowercase()), most: 1.0, dimmed: None }
}

/// How bright AC1's screen shows a part's own colour map (0..1, half of its
/// surface is darker; a detail map with it). Not the mean: one coat lies on
/// the whole part, and it is the dark ones it veils
/// (ks_toyota_supra_mkiv's rear lamps are four lights in a black panel).
/// `darkest`: of the channels too: AC1's reflection is little light on the
/// green and blue of a red lens, a white coat turned bati_fd3s_rx7's red
/// side markers pink.
fn own_level(tex: &mut Tex, m: &Material, skin: Option<(&str, &Path)>, tone: Tone, darkest: bool) -> f32 {
    let dir = skin.map(|s| s.1);
    let one = |a: f32, b: f32, c: f32| if darkest { a.min(b).min(c) } else { a.max(b).max(c) };
    let hi = |c: [f32; 4]| one(c[0], c[1], c[2]);
    let detail = m.texture("txDetail").filter(|_| uses_detail(m)).and_then(|t| tex.image(t, dir)).map(|t| hi(mean(&t.0)));
    let level = |rgb: f32, a: f32| rgb * detail.map_or(1.0, |d| a + (1.0 - a) * d);
    let Some(img) = m.texture("txDiffuse").and_then(|t| tex.image(t, dir)).map(|i| i.0) else { return 0.5 };
    let (mut of, mut n) = ([0f64; 256], 0f64);
    tex.on_surface(m, &img, |p, a| {
        let v = level(one(p[0] as f32, p[1] as f32, p[2] as f32) / 255.0, p[3] as f32 / 255.0);
        of[(v * 255.0 + 0.5) as usize] += a;
        n += a;
    });
    if n <= 0.0 {
        let c = mean(&img);
        return tone.screen(level(hi(c), c[3]));
    }
    let mut under = 0f64;
    let half = of.iter().position(|a| { under += a; under >= 0.5 * n }).unwrap_or(255);
    tone.screen(half as f32 / 255.0)
}

/// The metalness of a part whose colour map `colour` was made with a
/// `Shine`: its map, else its mean, at least `least`.
fn set_metal(tex: &Tex, s: &mut Msg, colour: &str, least: f32) -> f32 {
    let (map, mean) = tex.metal_of(colour).unwrap_or((None, 0.0));
    let map = map.filter(|_| has_slot(s, "Base_MetalnessMap") && has(s, "Base_HasMetalnessMap"));
    set_slot_if(s, "Base_MetalnessMap", map.as_deref().unwrap_or(""));
    setp(s, "Base_HasMetalnessMap", &[map.is_some() as u8 as f32]);
    // (a map replaces the scalar)
    let v = mean.max(least);
    setp(s, "Base_Metalness", &[v]);
    v
}

fn set_slot_if(s: &mut Msg, name: &str, p: &str) {
    if has_slot(s, name) {
        set_slot(s, name, p);
    }
}

/// How a config of CSP's PBR shader changes a metal's colour, if it does
/// (`Dimmed`).
fn dimmed(m: &Material) -> Option<Dimmed> {
    let metal = prop(m, PBR_METAL).filter(|&v| v > 0.0)?;
    let colour = m.prop(PBR_COLOUR).map(|p| p.v3);
    let gain = prop(m, PBR_GAIN).filter(|&g| g < 0.99).or(colour.map(|_| 1.0))?;
    Some(Dimmed::new(metal, gain, prop(m, PBR_REFLECTS).unwrap_or(0.04), colour))
}

/// The light and the reflection of a lamp's solid part: a housing or a
/// reflector that a config darkens is as dark by day as the same material
/// beside the lamp (nohesi_c63_23's ChromeNohesi, Brightness 0.025, was a
/// mirror, nohesi_bmw_x5m_f95's red zad_fonari white chrome). Its
/// light when lit goes by the masks and AC1's own picture (`lights::write`),
/// not by this one.
fn lamp_look(m: &Material, shine: Shine) -> (Tone, Shine) {
    if let Some(d) = dimmed(m) {
        return (Tone::plain(1.0), Shine { level: 0.0, mask: None, dimmed: Some(d), ..shine });
    }
    let gain = prop(m, PBR_GAIN).filter(|&g| g < 0.99 && prop(m, PBR_METAL).is_some_and(|v| v <= 0.0));
    (gain.map_or(Tone::lamp(m), |g| Tone::lamp(m).dimmed(g)), shine)
}

fn build_kind(files: &mut Files, tex: &mut Tex, t: &Templates, inp: &MatIn) -> Msg {
    let m = inp.m;
    let skin = inp.skin.as_ref().map(|(n, p)| (*n, p.as_path()));
    let diffuse = m.texture("txDiffuse").unwrap_or("").to_string();
    match inp.kind {
        Kind::Glass => {
            let mut g = glass(tex, if inp.interior { &t.glass_int } else { &t.glass_ext }, m, skin);
            glass_colour(files, tex, &mut g, m, &diffuse, skin);
            g
        }
        Kind::LampGlass => {
            // the stock lens (clear, refractive); the AC1 lens texture only
            // where it carries colour (black.dds lenses are reflection only)
            // VehicleGlass reads its colour from txDiffuse (HasBaseColorMap);
            // its Base_* slots hold the editor defaults on every stock lens
            let mut l = t.lamp_glass.clone();
            setp(&mut l, "HasBaseColorMap", &[0.0]);
            let mu = tex.surface_mean(m, skin.map(|s| s.1));
            if !mu.is_some_and(|(mu, drawn)| picture(mu, drawn)) || !picture_lens(files, tex, &mut l, m, &diffuse, skin) {
                clear_lens(&mut l, m, mu.map(|m| m.0), false);
            }
            for n in ["Base_HasBaseColorMap", "Base_HasNormalMap", "HasNormalMap", "HasAmbientOcclusionMap", "Base_HasAmbientOcclusionMap", "Base_HasRoughnessMap", "HasOpacityMap", "ksHasNormalMap", "ksHasRoughnessMap"] {
                setp(&mut l, n, &[0.0]);
            }
            lens_normal(files, tex, &mut l, m, skin);
            l
        }
        Kind::Lamp => {
            // a coloured, nearly opaque AC1 lens (simt_nissan_skyline_gtr_32's
            // amber front indicator lenses, h_turnlights4 (1, 0.18, 0) at
            // alpha 0.9) is the lamp itself: the opaque VehicleLight, its
            // texture as the base colour
            let opaque_colour = tex.covered_mean(&diffuse, skin.map(|s| s.1)).is_some_and(|mu| {
                let (hi, lo) = (mu[0].max(mu[1]).max(mu[2]), mu[0].min(mu[1]).min(mu[2]));
                mu[3] >= 0.85 && hi >= 0.5 && hi - lo >= 0.4
            });
            let glass = blended(m) && !opaque_colour;
            let mut l = if glass { t.lamp_glass.clone() } else { t.lamp.clone() };
            if glass {
                // VehicleGlass: txDiffuse + HasBaseColorMap (see LampGlass)
                let mu = tex.surface_mean(m, skin.map(|s| s.1));
                if !mu.is_some_and(|(mu, drawn)| picture(mu, drawn)) || !picture_lens(files, tex, &mut l, m, &diffuse, skin) {
                    setp(&mut l, "HasBaseColorMap", &[0.0]);
                    clear_lens(&mut l, m, mu.map(|m| m.0), true);
                }
            } else {
                // the template is a bare chrome reflector (metalness 0.98):
                // AC1's housings are pictures with a reflection on top
                let (tone, mut shine) = lamp_look(m, shine_of(tex, m, skin, 1.0));
                let own = own_level(tex, m, skin, tone, true);
                let (_, mask, _) = tex.masks(m, shine.mask.as_ref().map(|d| &d.0));
                shine.coat = (reflectance_on(shine.level * mask, own, shine.over, false) / COAT_F0).clamp(0.35, 1.0);
                if let Some((p, _)) = tex.albedo(files, m, skin, tone, Some(&shine)) {
                    set_slot(&mut l, "Base_BaseColorMap", &p);
                    setp(&mut l, "Base_HasBaseColorMap", &[1.0]);
                    set_metal(tex, &mut l, &p, 0.0);
                    setp(&mut l, "Base_Roughness", &[0.2]);
                    setp(&mut l, "Base_ClearCoat", &[shine.coat]);
                }
            }
            setp(&mut l, "Base_HasNormalMap", &[0.0]);
            setp(&mut l, "HasAmbientOcclusionMap", &[0.0]);
            setp(&mut l, "Base_HasAmbientOcclusionMap", &[0.0]);
            setp(&mut l, "Base_HasRoughnessMap", &[0.0]);
            setp(&mut l, "ksHasNormalMap", &[0.0]);
            setp(&mut l, "ksHasRoughnessMap", &[0.0]);
            if !glass {
                lamp_normal(files, tex, &mut l, m, skin);
            }
            if glass {
                // the template's slots are cleared: no flag may point at one
                for n in ["HasNormalMap", "HasOpacityMap", "HasRoughnessMap"] {
                    setp(&mut l, n, &[0.0]);
                }
                lens_normal(files, tex, &mut l, m, skin);
            }
            l
        }
        Kind::GaugeGlass => {
            let (mu, a) = tex.pane(m, skin.map(|s| s.1)).unwrap_or(([0.0, 0.0, 0.0, 0.05], 0.05));
            gauge_glass(&t.glass_gauge, m, mu, a)
        }
        Kind::Emissive => {
            // emi_refmat: int_elec_blanking, already UberVehicleInteriorMaterial
            let mut e = t.emissive.clone();
            if let Some(p) = tex.get(files, &diffuse, Role::Color, skin) {
                set_slot(&mut e, "Base_BaseColorMap", &p);
            }
            let em = m.prop("ksEmissive").map(|p| p.v3[0].max(p.v3[1]).max(p.v3[2])).unwrap_or(1.0);
            setp(&mut e, "Base_EmissiveIntensity", &[cabin_glow(em)]);
            // a lit layer blended or cut over a dial keeps its alpha: the
            // ks_ferrari_488_gtb / ks_ferrari_812_superfast tach graphics
            // (display.dds, blend mode 1, alpha 0.49) and their backlight
            // glow layer drew as one opaque disc over the face
            let cut = tex.image(&diffuse, skin.map(|x| x.1)).is_some_and(|(img, _, _)| cuts_out(m, mean(&img)[3]));
            if cut {
                if let Some(ap) = tex.get(files, &diffuse, Role::Alpha, skin) {
                    set_slot(&mut e, "Base_OpacityMap", &ap);
                    setp(&mut e, "Base_HasOpacityMap", &[1.0]);
                    setp(&mut e, "blendMode", &[2.0]);
                }
            }
            e
        }
        Kind::Disc => {
            // the stock disc shader (brake glow through its emissive map);
            // the donor's disc-specific maps are dropped for the AC1 ones
            let mut d = t.disc.clone();
            let tone = Tone::disc(m, tex.pane(m, skin.map(|s| s.1)).map_or(1.0, |p| p.1));
            if let Some((p, _)) = tex.albedo(files, m, skin, tone, None) {
                set_slot(&mut d, "Base_BaseColorMap", &p);
                setp(&mut d, "Base_HasBaseColorMap", &[1.0]);
            }
            for n in ["Base_HasMetalnessMap", "Base_HasRoughnessMap", "Base_HasAmbientOcclusionMap", "Base_HasNormalMap", "Base_HasClearCoatNormalMap", "Base_HasAnisotropyMap", "Red_Enable", "Scuff_Enable"] {
                setp(&mut d, n, &[0.0]);
            }
            for n in ["SpatMap", "Base_MetalnessMap", "Base_RoughnessMap", "Base_AmbientOcclusionMap", "Base_NormalMap", "Base_ClearCoatNormalMap", "Base_AnisotropyMap", "Scuff_IntensityMap"] {
                set_slot(&mut d, n, "");
            }
            // the stock glow map is a white mask (the shader tints it with the
            // brake temperature colour); AC1's txGlow is the coloured glow
            if let Some(g) = m.texture("txGlow") {
                if let Some(gp) = tex.get(files, g, Role::Mask, skin) {
                    set_slot(&mut d, "Base_EmissiveMap", &gp);
                }
            }
            // the blur set: VehicleDisc blends each map to its *Blur twin by
            // saturate(Velocity * BlurBias) where Base_Has*Blur is set (the
            // stock shader; 48 of 71 stock discs, the MX-5 NA among them, set
            // the colour one). AC1's txBlur is that map; the other blur maps
            // stay off, as the static maps they would pair with are.
            let blur = m.texture("txBlur").map(str::to_string).and_then(|b| {
                let mut spun = m.clone();
                spun.textures.iter_mut().filter(|t| t.0 == "txDiffuse").for_each(|t| t.1 = b.clone());
                tex.albedo(files, &spun, skin, tone, None)
            }).map(|p| p.0);
            let blur = blur.or_else(|| crate::io::material::get_slot(&d, "Base_BaseColorMap").filter(|p| !p.is_empty()));
            if let Some(bp) = blur {
                set_slot(&mut d, "Base_BaseColorMapBlur", &bp);
                setp(&mut d, "Base_HasBaseColorMapBlur", &[1.0]);
            }
            for n in ["Base_HasNormalMapBlur", "Base_HasRoughnessMapBlur", "Base_HasMetalnessMapBlur", "Base_HasAmbientOcclusionMapBlur", "Base_HasClearCoatNormalMapBlur"] {
                setp(&mut d, n, &[0.0]);
            }
            for n in ["Base_NormalMapBlur", "Base_RoughnessMapBlur", "Base_MetalnessMapBlur", "Base_AmbientOcclusionMapBlur", "Base_ClearCoatNormalMapBlur", "SplatMapBlur"] {
                set_slot(&mut d, n, "");
            }
            let p = pbr(m, Kind::Disc);
            // (stock: 0.8, and 0.2 on the ring, 0.4 on the hat)
            setp(&mut d, "Base_Metalness", &[0.8]);
            setp(&mut d, "Base_Roughness", &[p.rough.clamp(0.25, 0.4)]);
            d
        }
        _ => generic(files, tex, if inp.interior { &t.simple_int } else { &t.simple }, inp, &diffuse, skin, None),
    }
}

/// `glass` for the cabin's sheet in front of the driver, on its template: no
/// darker than a tinted one, whatever print or band is on AC1's
/// (mercedes_sls_gt3's wears its lettering).
pub fn windscreen_in(tex: &mut Tex, tmpl: &Msg, m: &Material, skin: Option<(&str, &Path)>) -> Msg {
    let a = tex.pane(m, skin.map(|s| s.1)).map_or(0.24, |p| p.1);
    sheet_in(tmpl, a.min(0.6))
}

/// The stock sheet of the cabin side as it is, for a window AC1 shows from outside
/// only.
pub fn clear_sheet(tmpl: &Msg) -> Msg {
    sheet_in(tmpl, 0.24)
}

fn sheet_in(tmpl: &Msg, a: f32) -> Msg {
    let mut g = tinted_glass(tmpl, a);
    crate::io::material::own_changes(&mut g, tmpl);
    g
}

/// The most a converted lens covers. It stays glass even when AC1 draws it
/// solid: EVO glass passes the glow of the lamp behind it, where an opaque
/// lens hid w_datsun_240z's and bdc_streetspec_ae86_v4's indicator bulbs and
/// a 1.0 lens shelby_cobra_427sc's headlamps.
const LENS_ALPHA: u8 = 230;

/// How much a lens texel hides (0..255): AC1's alpha, which its reflection
/// `r` takes towards 1. AC1's lamps are at most as bright as the screen, the
/// game's chrome behind a lens reflects the whole sky and AC1's half clear
/// red glass was pale pink on it (bati_fd3s_rx7's tail lamps): a red or
/// amber one hides 0.75, as the stock lenses with a colour (0.7..0.85),
/// unless AC1 hardly shows it.
fn lens_alpha(c: [u8; 4], r: f32) -> u8 {
    let a = c[3] as f32 / 255.0;
    let a = a + (1.0 - a) * r;
    let [red, green, blue] = [0, 1, 2].map(|k| c[k] as f32 / 255.0);
    let colour = (1.0 - green.min(blue) / red.max(1e-6)).max(0.0) * (1.0 - smooth(0.65, 0.85, green / red.max(1e-6)))
        * smooth(0.1, 0.3, red) * smooth(0.15, 0.35, c[3] as f32 / 255.0);
    let a = a + colour * (0.75 - a).max(0.0);
    ((a * 255.0).round() as u8).min(LENS_ALPHA)
}

/// An AC1 lens with a picture of its own (ribs, bulbs, a colour) on the
/// stock VehicleGlass lens. AC1 lights the picture and blends it over the
/// lamp by its alpha, texel for texel (bmw_m3_e30's whole headlamp is a
/// photo on its lens at alpha 0.99; ks_lamborghini_miura_sv's rim at 1, its
/// middle at 0.1), and VehicleGlass does the same with txDiffuse's rgba -
/// but only for what is not metal: colour x (1 - Metalness) is what the
/// light falls on. The template is the clear lens (metalness 1: 145 of 286
/// stock lenses, only reflection): the picture became a mirror tinted by
/// it, a dark hole in daylight. Stock lenses that show a colour are
/// 0.3..0.4 (ks_porsche_964_turbo_3_6's amber), with roughness 0.3 under a
/// smooth second lobe; AC1's own reflection is the second lobe here. The
/// template's EdgeThickness 1.2 closes the lens seen from the side: half of
/// it, AC1 has none. What AC1 reflects past the second lobe is the lens' own
/// metalness (`Shine`): ks_mercedes_190_evo2's headlamps are a dark grey
/// under half a mirror.
fn picture_lens(files: &mut Files, tex: &mut Tex, l: &mut Msg, m: &Material, diffuse: &str, skin: Option<(&str, &Path)>) -> bool {
    // CSP's smGlass is a filter over the lit lamp behind it, not a lit
    // surface (ours: its ksAmbient / ksDiffuse of 0.1 left red glass black):
    // the light of a street paint
    let tone = match Tone::lamp(m) {
        Tone::Lit(s, met) if m.shader.to_lowercase().contains("smglass") => Tone::Lit(s.max(light_step(0.4, 0.45)), met),
        t => t,
    };
    let over = prop(m, "isAdditive").unwrap_or(0.0) != 1.0;
    let [level, tinted] = [reflection(m).min(1.0), tinted(m)].map(|v| (v * 64.0).round() as u8);
    let Some(p) = tex.get(files, diffuse, Role::Lens { tone, solid: !blended(m), level, over, tinted }, skin) else { return false };
    // one metalness for the whole lens: the share of what its surface
    // reflects in all it sends back, each texel by how much of it is drawn
    // (ks_toyota_supra_mkiv's is clear between its rear lamps)
    let shine = lens_shine(level, over, tinted);
    let (mut shines, mut all) = (0f64, 0f64);
    if let Some((img, _, _)) = tex.image(diffuse, skin.map(|s| s.1)) {
        tex.on_surface(m, &img, |p, a| {
            let c = [p[0], p[1], p[2], p[3]];
            let (rgb, met, drawn) = lens_px(&shine, tone, c, !blended(m));
            let lit = (rgb[0].max(rgb[1]).max(rgb[2]) * drawn) as f64 * a;
            shines += lit * met as f64;
            all += lit;
        });
    }
    let metal = if all > 0.0 { (shines / all) as f32 } else { 0.0 };
    set_slot(l, "txDiffuse", &p);
    for (n, v) in [("HasBaseColorMap", 1.0), ("Modulation_BaseColor", 0.0), ("UseOpacityOverride", 0.0), ("Metalness", metal), ("Roughness", reflection_blur(m, 1.0).clamp(0.1, 0.3)),
        ("SecondSpecularLobe_Intensity", 1.0), ("SecondSpecularLobe_Reflectance", 0.5), ("SecondSpecularLobe_Roughness", 0.05), ("EdgeThickness", 0.6), ("Iridescence_Mask", 0.0)] {
        set_prop(l, n, &[v]);
    }
    setp(l, "Basecolor", &[0.8, 0.8, 0.8, 0.5]);
    true
}

/// A texel of an AC1 lens picture (sRGB, alpha last) on the game's lens: its
/// colour (linear), the metalness it asks for and how much of it is drawn
/// (0..1).
fn lens_px(shine: &Shine, tone: Tone, c: [u8; 4], solid: bool) -> ([f32; 3], f32, f32) {
    let a = c[3] as f32 / 255.0;
    // AC1's alpha, which the reflection it lays over takes towards 1
    let seen = if solid { 1.0 } else if shine.over { a + (1.0 - a) * shine.level } else { a };
    let drawn = if solid { LENS_ALPHA } else { lens_alpha(c, if shine.over { shine.level } else { 0.0 }) } as f32 / 255.0;
    let (rgb, metal) = shine.blended(tone.rgb([0, 1, 2].map(|k| srgb_lin(c[k] as f32 / 255.0))), 1.0, seen, drawn);
    (rgb, metal, drawn)
}

/// The most a colourless lens reflects, whatever AC1's share is (stock clear
/// ones 0.12): past it a lens is a sheet of metal
/// in the game's sun. In a coloured one the reflection is the lamp's own
/// colour and stays.
const LENS_MOST: f32 = 0.3;

/// The stock clear lens (89 of 94: it hides 0.35 of the lamp, reflects 0.35
/// of that, and closes seen from the side) as clear as AC1's, whose alpha
/// (mostly 0.1..0.2) is all it hides: seen from the side the stock one hid
/// more than half of a lamp that is a dark picture already. A dark one
/// stays smoked. It reflects what AC1's does by its alpha (`Shine::blended`),
/// half of the stock one at least and as much at most; one with ribs (a
/// normal map) more where AC1's is half a mirror, to 0.2: they scatter it,
/// j8_honda_nsx_tuned's headlamps are white with it, and at 0.3
/// j8_subaru_typer_ver6_99's orange indicators were too. The
/// smooth glass of a lamp itself (`inner`) lies behind another lens and
/// reflects as bare glass does: at the stock level the three of
/// ddm_toyota_mrs_haru's headlamps, one behind the other, were a mirror.
fn clear_lens(l: &mut Msg, m: &Material, mu: Option<[f32; 4]>, inner: bool) {
    let get = |l: &Msg, n: &str, k: usize| crate::io::material::get_prop(l, n, k);
    let (Some(o), Some(c)) = (get(l, "OpacityOverride", 1), get(l, "Basecolor", 4)) else { return };
    if !get(l, "UseOpacityOverride", 1).is_some_and(|v| v[0] > 0.5) {
        return;
    }
    let stock = o[0] * c[0].max(c[1]).max(c[2]);
    let ribs = m.texture("txNormal").is_some_and(|t| !t.eq_ignore_ascii_case(NO_PICTURE) && !t.to_lowercase().contains("flat"));
    let (r, over) = (reflection(m), prop(m, "isAdditive").unwrap_or(0.0) != 1.0);
    let a = mu.map_or(o[0], |mu| mu[3]);
    let seen = if over { a + (1.0 - a) * r } else { a };
    let ac1 = reflectance_on(r * seen, (1.0 - seen) * BEHIND, over, true).max(0.5 * stock);
    let shows = match (ribs, inner) {
        (true, _) => ac1.min(0.2),
        (false, true) => 0.04f32.min(stock),
        (false, false) => ac1.min(stock),
    };
    let hides = mu.map_or(o[0], |mu| mu[3]).clamp(0.12, 0.7).max(shows);
    // as seen at `VIEW`: the edge closes with the glass' own colour, a base
    // of 1 made the side of every lens a mirror (ddm_toyota_mrs_haru)
    let seen = |hides: f32, edge: f32| hides + (1.0 - hides) * (0.99 - VIEW) * edge;
    let k = shows / stock.max(1e-6) * seen(o[0], get(l, "EdgeThickness", 1).map_or(1.2, |v| v[0])) / seen(hides, 0.6);
    set_prop(l, "OpacityOverride", &[hides]);
    set_prop(l, "Basecolor", &[(c[0] * k).min(1.0), (c[1] * k).min(1.0), (c[2] * k).min(1.0), c[3]]);
    set_prop(l, "EdgeThickness", &[0.6]);
}

/// AC1's reflection on a lens, past the second lobe's F0 of 0.04.
/// (`level` and `tinted` of 64)
fn lens_shine(level: u8, over: bool, tinted: u8) -> Shine {
    let level = level as f32 / 64.0;
    // (AC1's own half mirrors stay some: ks_mercedes_190_evo2's headlamps)
    let most = LENS_MOST + 0.3 * smooth(0.33, 0.5, level);
    Shine { level, over, mask: None, coat: 0.04 / COAT_F0, tinted: tinted as f32 / 64.0, mirror: true, most, dimmed: None }
}

/// The ribs of an AC1 lens (its normal map) on VehicleGlass, as 178 of 286
/// stock lenses carry theirs.
fn lens_normal(files: &mut Files, tex: &mut Tex, l: &mut Msg, m: &Material, skin: Option<(&str, &Path)>) {
    let plain = prop(m, "nmObjectSpace").map_or(true, |v| v <= 0.5) && prop(m, "normalMult").map_or(true, |v| v.abs() < 0.01);
    let n = m.texture("txNormal").filter(|_| plain && has_slot(l, "NormalMap")).and_then(|n| tex.get(files, n, Role::Normal, skin));
    if let Some(n) = n {
        set_slot(l, "NormalMap", &n);
        setp(l, "HasNormalMap", &[1.0]);
        setp(l, "NormalScale", &[1.0]);
    }
}

/// A housing's own normal map, as 139 of 149 stock lamps carry one: without
/// it lotus_exige_240's oval lamps and round fog lamps, a ribbed lens and a
/// dish drawn on flat discs, were plain grey metal.
fn lamp_normal(files: &mut Files, tex: &mut Tex, l: &mut Msg, m: &Material, skin: Option<(&str, &Path)>) {
    let plain = prop(m, "nmObjectSpace").map_or(true, |v| v <= 0.5) && !m.shader.to_lowercase().contains("damage");
    let n = m.texture("txNormal").filter(|_| plain && has_slot(l, "Base_NormalMap")).and_then(|n| tex.get(files, n, Role::Normal, skin));
    if let Some(n) = n {
        set_slot(l, "Base_NormalMap", &n);
        setp(l, "Base_HasNormalMap", &[1.0]);
        setp(l, "Base_NormalScale", &[1.0]);
    }
}

/// Window glass: the stock glass of that role as it is (69 of the 91 stock
/// EXT_WINDOWS hide 0.3 or 0.4 in a tint of 0.24, 0.29, 0.30, the cabin's
/// sheets 0.2 in one of 0.12, 0.21, 0.22; the copies in most of these files
/// are stale, `material::take_parents`). Stock glass is a metal
/// (Metalness 1): its Basecolor is only the tint of what it reflects, how
/// much it hides is OpacityOverride. AC1's window is a near black reflector
/// whose alpha (over its own surface: bmw_m3_e30's atlas is at 1 around
/// windows of 0.3, ks_ford_mustang_2015's has the red tail lamps too) is how much it hides: a dark one (over 0.5) goes
/// towards the stock privacy glass (0.127 at 0.85: 11 of 91), the others are
/// the stock glass as it is. (The tint used to go down with the alpha: the
/// glass let as much through and reflected a brown third of the sky,
/// ks_nissan_gtr's and ks_mazda_787b's windscreens from the roof camera.)
fn glass(tex: &mut Tex, tmpl: &Msg, m: &Material, skin: Option<(&str, &Path)>) -> Msg {
    let a = tex.pane(m, skin.map(|s| s.1)).map_or(0.24, |p| p.1);
    tinted_glass(tmpl, a)
}

/// The stock window `tmpl` for AC1's at an alpha of `a` (`glass`).
fn tinted_glass(tmpl: &Msg, a: f32) -> Msg {
    let mut g = tmpl.clone();
    let k = ((a - 0.5) / 0.4).clamp(0.0, 1.0);
    let over = crate::io::material::get_prop(&g, "UseOpacityOverride", 1).is_some_and(|v| v[0] > 0.5);
    if let (true, true, Some(b)) = (k > 0.0, over, crate::io::material::get_prop(&g, "Basecolor", 4)) {
        let o = crate::io::material::get_prop(&g, "OpacityOverride", 1).map_or(0.25, |v| v[0]);
        setp(&mut g, "OpacityOverride", &[o + k * (0.85 - o).max(0.0)]);
        setp(&mut g, "Basecolor", &[b[0] + k * (0.127 - b[0]), b[1] + k * (0.127 - b[1]), b[2] + k * (0.127 - b[2]), b[3]]);
    }
    g
}

/// What the stock pane over the instruments reflects: its base colour of 0.045
/// at an opacity of 0.05 (INT_GLASS; 0.1 on ks_alfa_romeo_giulia_gtam's), for an
/// AC1 reflection of 0.1.
const PANE_SHOWS: f32 = 0.0023;

/// The pane over the instruments as AC1 draws it: `mu` its picture's mean, `a`
/// its alpha. It hides as much, in its own colour under the cabin's light, and
/// reflects by its fresnel: the stock one is a slightly rough metal, a grey sheet
/// where the sun stands in it, and nohesi_lexus_lc500's reflects nothing at all.
fn gauge_glass(tmpl: &Msg, m: &Material, mu: [f32; 4], a: f32) -> Msg {
    let mut g = tmpl.clone();
    let hides = a.clamp(0.02, 0.9);
    let light = cabin_tint(prop(m, "ksAmbient").unwrap_or(0.3), prop(m, "ksDiffuse").unwrap_or(0.4));
    let shows = PANE_SHOWS * (reflection(m) / 0.1).min(4.0);
    let c = [0, 1, 2].map(|i| srgb_lin(mu[i]) * light);
    set_prop(&mut g, "UseOpacityOverride", &[1.0]);
    set_prop(&mut g, "OpacityOverride", &[hides]);
    set_prop(&mut g, "Basecolor", &[c[0], c[1], c[2], hides]);
    set_prop(&mut g, "Metalness", &[0.0]);
    // (F0 is 0.16 x its square)
    set_prop(&mut g, "Reflectance", &[(shows / hides / 0.16).sqrt().min(1.0)]);
    g
}

/// Whether an AC1 glass map's (covered) mean is a colour the glass shows:
/// clearly coloured (max - min channel at least 0.15) and drawn at alpha
/// 0.3 or more (fainter, AC1 hardly shows the hue).
pub fn coloured_glass(mu: [f32; 4]) -> bool {
    let (hi, lo) = (mu[0].max(mu[1]).max(mu[2]), mu[0].min(mu[1]).min(mu[2]));
    hi - lo >= 0.15 && mu[3] >= 0.3
}

/// Whether a glass colour (sRGB, alpha last) is the red or amber of a lamp's lens.
fn lens_colour(mu: [f32; 4]) -> bool {
    coloured_glass(mu) && mu[2] < 0.2 * mu[0] && mu[1] < 0.7 * mu[0]
}

/// A coloured AC1 window (ks_lotus_72d's yellow screen (0.51, 0.47, 0.10)
/// at alpha 0.43) keeps its colour: `glass` alone keeps only how dark it
/// is. VehicleGlass(Interior) with HasBaseColorMap takes txDiffuse's rgba
/// as colour and opacity (Modulation_BaseColor 0: the map replaces
/// Basecolor) unless UseOpacityOverride replaces the opacity, so the AC1
/// map is drawn as AC1 blends it, texel for texel (ks_porsche_917_k: side
/// windows at 0.1, the screen at 0.34, from one atlas). By its own surface:
/// ks_mazda_mx5_nd's clear windows are in one picture with its red lamps, and
/// drawn from it they had lost the sky's reflection.
fn glass_colour(files: &mut Files, tex: &mut Tex, g: &mut Msg, m: &Material, diffuse: &str, skin: Option<(&str, &Path)>) {
    if tex.surface_mean(m, skin.map(|s| s.1)).filter(|s| coloured_glass(s.0)).is_none() {
        return;
    }
    if !has_slot(g, "txDiffuse") || !has(g, "HasBaseColorMap") {
        return;
    }
    if let Some(p) = tex.get(files, diffuse, Role::Color, skin) {
        set_slot(g, "txDiffuse", &p);
        setp(g, "HasBaseColorMap", &[1.0]);
        setp(g, "Modulation_BaseColor", &[0.0]);
        setp(g, "UseOpacityOverride", &[0.0]);
        // (a metal would only tint its reflection with it: `picture_lens`; the
        // second lobe reflects half of what a stock window does, F0 0.16)
        setp(g, "Metalness", &[0.0]);
        setp(g, "SecondSpecularLobe_Intensity", &[1.0]);
        setp(g, "SecondSpecularLobe_Reflectance", &[1.0]);
    }
}

/// One rim / rim-blur batch's material: the stock VehicleRim of that slot
/// (its Velocity / InverseVelocity / blend switches as stock), one plain
/// base layer carrying the AC1 rim's colour, normal and roughness maps.
pub fn build_rim(files: &mut Files, tex: &mut Tex, t: &Templates, m: &Material, skin: Option<(&str, PathBuf)>, slot: RimSlot) -> Msg {
    let kind = if matches!(slot, RimSlot::Rim | RimSlot::Decal) { Kind::Rim } else { Kind::RimBlur };
    let inp = MatIn { kind, m, interior: false, skin, finish: Finish::Solid, metallic: false };
    let sk = inp.skin.as_ref().map(|(n, p)| (*n, p.as_path()));
    let diffuse = m.texture("txDiffuse").unwrap_or("").to_string();
    let mut s = generic(files, tex, &t.rim[&slot], &inp, &diffuse, sk, Some(slot));
    if slot == RimSlot::Blur {
        // the blur disc is see-through where the AC1 texture's alpha says
        // so, whatever AC1's blend flag (stock: Red/Green/Blue_OpacityMap,
        // here the base layer's)
        if let Some((img, _, _)) = tex.image(&diffuse, sk.map(|x| x.1)) {
            if mean(&img)[3] < 0.98 {
                if let Some(ap) = tex.get(files, &diffuse, Role::Alpha, sk) {
                    set_slot(&mut s, "Base_OpacityMap", &ap);
                    setp(&mut s, "Base_HasOpacityMap", &[1.0]);
                }
            }
        }
        setp(&mut s, "blendMode", &[1.0]);
        setp(&mut s, "UseBlend", &[1.0]);
    }
    sync_blend(&mut s);
    s
}

/// The stock body shader's damage / dirt slots (`Wear`); every stock
/// EXT_SKIN* fills all five with the car's own maps (163 materials over 78
/// stock cars).
pub const WEAR_SLOTS: [&str; 5] = ["Dirt_Map", "Damage_Map", "Damage_AreaMap", "Damage_AreaFrontMap", "Damage_NormalMap"];

/// The AC1 damage shader's own wear maps on the stock body shader's damage /
/// dirt slots. AC1's ksPerPixelMultiMap_damage_dirt lays txDust (colour,
/// alpha = amount) and txDamage (scratches, alpha = where) over the paint
/// by txDamageMask's zones, and bends txNormal (the dent map) with damage,
/// all on UV0. Its zones, measured against the mesh (ks_mazda_miata,
/// ks_porsche_911_r, ks_ford_gt40: each channel's texels over the paint's
/// vertices): r left, g rear, b right, a front - the game's Damage_AreaMap
/// rgb (left, rear, right) and Damage_AreaFrontMap r. The paint had none of
/// the slots (the bare template's are empty): the car never got dirty or
/// scratched. The amounts and colours are the game's (Code_* at run time).
fn damage_dirt(files: &mut Files, tex: &mut Tex, s: &mut Msg, m: &Material, skin: Option<(&str, &Path)>) {
    let object_space = prop(m, "nmObjectSpace").map_or(false, |v| v > 0.5);
    if !m.shader.to_lowercase().contains("damage") || !has_slot(s, "Dirt_Map") {
        return;
    }
    let mut put = |slot: &str, ac1: &str, role: Role| {
        if let Some(p) = m.texture(ac1).and_then(|t| tex.get(files, t, role, skin)) {
            set_slot(s, slot, &p);
        }
    };
    put("Dirt_Map", "txDust", Role::Wear(Wear::Dirt));
    // the damage needs all three (the shader skips it without any)
    if m.texture("txDamage").is_some() && m.texture("txDamageMask").is_some() {
        put("Damage_Map", "txDamage", Role::Wear(Wear::Damage));
        put("Damage_AreaMap", "txDamageMask", Role::Wear(Wear::Areas));
        put("Damage_AreaFrontMap", "txDamageMask", Role::Wear(Wear::Front));
        if !object_space {
            put("Damage_NormalMap", "txNormal", Role::Normal);
        }
    }
}

/// Point `m`'s damage / dirt slots where `from`'s point (cleared without
/// `from` or where it has none).
pub fn copy_wear(m: &mut Msg, from: Option<&Msg>) {
    for n in WEAR_SLOTS {
        if has_slot(m, n) {
            let p = from.and_then(|f| crate::io::material::get_slot(f, n)).unwrap_or_default();
            set_slot(m, n, &p);
        }
    }
}

/// The MaterialData blend state (root f2) for the shader's `blendMode`
/// variable. The two number the modes the other way round: over the 5212
/// stock car materials every variable 2 (decals, grids, stitching: 180
/// UberVehicleMaterial, 148 interior, 80 VehicleLed) and 4 carries f2 1
/// (alpha to coverage), every variable 1 (glass, rim blur) f2 2 (alpha
/// blend). Ours set only the variable on cut-outs (449 materials over 54
/// converted cars) and left f2 at 0: an opaque pipeline state, the cut-out
/// drawn as a solid square. Variable 0 leaves the template's state alone.
pub fn blend_state(v: f32) -> Option<u64> {
    match v.round() as i32 {
        1 => Some(2),
        2 | 4 => Some(1),
        _ => None,
    }
}

/// Set root f2 from the `blendMode` variable (`blend_state`). Alpha to
/// coverage takes the stock opacity scale / cutoff (f9 2.0, f10 0.2: 89 of
/// the 179 stock UberVehicleMaterial cut-outs, 73 VehicleLed, 50 rim decals;
/// coverage = saturate(f9 x (alpha - f10))) where the template has none.
pub fn sync_blend(m: &mut Msg) {
    if let Some(f2) = crate::io::material::get_prop(m, "blendMode", 1).and_then(|v| blend_state(v[0])) {
        m.set_varint(2, f2);
        if f2 == 1 {
            if m.f32(9).is_none() {
                m.set_f32(9, 2.0);
            }
            if m.f32(10).is_none() {
                m.set_f32(10, 0.2);
            }
        }
    }
}

/// The base colour of a part whose AC1 map is near black (stock black trim).
const DARK: f32 = 0.05;
/// The same outside, in the sun: AC1's black is black (bmw_m3_e30's rubber
/// and pillars were grey at 0.05).
const BLACK_TRIM: f32 = 0.02;
/// The least metalness of a rim (stock 0.9; AC1's mostly are painted
/// pictures: 0.6 left ks_lamborghini_miura_sv's gold ones black).
const RIM_METAL: f32 = 0.25;

/// Bright print on a dark picture: at least 2 texels in 1000.
fn has_print(img: &Image) -> bool {
    let n = img.px.chunks_exact(4).filter(|p| p[0].max(p[1]).max(p[2]) > 80).count();
    n > 0 && n * 500 >= img.px.len() / 4
}

fn generic(files: &mut Files, tex: &mut Tex, tmpl: &Msg, inp: &MatIn, diffuse: &str, skin: Option<(&str, &Path)>, rim: Option<RimSlot>) -> Msg {
    let m = inp.m;
    let mut s = tmpl.clone();
    let mut p = pbr(m, inp.kind);
    let tint = if inp.interior && inp.kind == Kind::Generic && p.metal < 0.5 {
        cabin_tint(prop(m, "ksAmbient").unwrap_or(0.3), prop(m, "ksDiffuse").unwrap_or(0.4))
    } else {
        p.tint
    };
    let mut base = [tint, tint, tint, 1.0];
    let paint = inp.kind == Kind::Paint;
    // outside, AC1's sunlight and its reflection (`Tone::lit`, `Shine`);
    // the cabin has its own rule (`cabin_tint`)
    let outside = !inp.interior && matches!(inp.kind, Kind::Generic | Kind::Rim | Kind::RimBlur);
    let pbr_metal = prop(m, PBR_METAL).filter(|&v| outside && v > 0.0);
    // (its config's Brightness, where that darkens it)
    let gain = prop(m, PBR_GAIN).filter(|&g| outside && prop(m, PBR_METAL).is_some() && g < 0.99);
    let tone = if paint {
        Tone::lit(m, matches!(inp.finish, Finish::Metallic | Finish::Pearl | Finish::Chrome) || inp.metallic)
    } else if pbr_metal.is_some() {
        Tone::plain(1.0)
    } else if outside {
        gain.map_or(Tone::part(m), |g| Tone::part(m).dimmed(g))
    } else {
        Tone::plain(tint)
    };
    let mut shine = shine_of(tex, m, skin, 1.0);
    if pbr_metal.is_some() {
        shine = Shine { level: 0.0, mask: None, dimmed: dimmed(m), ..shine };
    }
    let (gloss, mask, most) = tex.masks(m, shine.mask.as_ref().map(|d| &d.0));
    // how much of the surroundings it shows in all, and the coat's part
    // (black is `BLACK_TRIM` here, not nothing)
    let own = if outside { own_level(tex, m, skin, tone, false).max(lin_srgb(BLACK_TRIM)) } else { 0.5 };
    let level = |b: f32, own: f32, as_mirror: bool| reflectance_on(shine.level * b, own, shine.over, as_mirror && shine.mirror);
    // (a part of it is enough: the lamps on lotus_exige_240's black housings;
    // a carbon weave's colour is the layer's)
    let mirror = outside && level(most, own, true) > COAT_F0 * 1.2 && !tex.tiled_detail(m, skin.map(|x| x.1), true).is_some_and(|t| t.3);
    let mirror = mirror || shine.dimmed.is_some();
    // what the coat leaves goes into the colour map, in the part's colour
    let own = if mirror { own_level(tex, m, skin, tone, true).max(lin_srgb(BLACK_TRIM)) } else { own };
    let coat = (level(mask, own, !mirror) / COAT_F0).clamp(0.0, 1.0);
    shine.coat = coat;
    let mut shiny = None;
    let mut printed = None;
    let multimap = m.texture("txDetail").is_some() && uses_detail(m);
    let mut shown = None;
    // an AC1 detail map / detail normal / splat on this material (it keeps
    // its own micro detail: `finish_layers`)
    let mut ac1_detail = false;
    match tex.image(diffuse, skin.map(|x| x.1)) {
        // a dark map that cuts out (ks_corvette_c7r's black window net,
        // ferrari_f40_todd's shadow gradient) keeps its own colour and its
        // cut: the grey stand-in is for a dark map drawn whole (both were
        // solid grey panels), and so does a dial of the cabin: a few white
        // numerals on black (nohesituned_dodge_viper's dials.dds was a plain
        // grey face, and its light made all of it white)
        Some((img, _, _)) if { let mu = mean(&img); mu[0].max(mu[1]).max(mu[2]) > 0.02 || multimap || cuts_out(m, mu[3]) || inp.interior && has_print(&img) } => {
            // (badges, bolts and logos that cut out shine too:
            // ks_ferrari_250_gto's horse)
            if let Some((path, c)) = tex.albedo(files, m, skin, tone, mirror.then_some(&shine)) {
                shown = Some(c);
                shiny = mirror.then(|| path.clone());
                printed = tex.metal_of(&path).and_then(|m| m.0).filter(|_| paint);
                set_slot(&mut s, "Base_BaseColorMap", &path);
                setp(&mut s, "Base_HasBaseColorMap", &[1.0]);
                // the level is in the map now
                base = [1.0, 1.0, 1.0, 1.0];
            }
            if let Some(d) = tex.detail_layer(files, m, skin, tone) {
                ac1_detail |= d.map.is_some() || d.normal.is_some() || d.splat.is_some();
                apply_detail(&mut s, &d);
            }
            if inp.kind == Kind::Paint {
                base = [1.0, 1.0, 1.0, 1.0];
            }
            // alpha cut-outs (decals, grilles, stitching)
            if cuts_out(m, mean(&img)[3]) {
                if let Some(ap) = tex.get(files, diffuse, Role::Alpha, skin) {
                    set_slot(&mut s, "Base_OpacityMap", &ap);
                    setp(&mut s, "Base_HasOpacityMap", &[1.0]);
                    // stock decals: blendMode 2; the blur disc keeps its slot's 1
                    if rim != Some(RimSlot::Blur) {
                        setp(&mut s, "blendMode", &[2.0]);
                    }
                }
            }
        }
        // a near-black map on a non-metal (black.dds, rgba000000ff.dds,
        // rubber, trim) is black in AC1: the stock black plastics and
        // rubbers sit at 0.03 .. 0.10 (rubber 0.045, black median 0.08 over
        // 420 stock materials); the neutral grey stays for a missing map
        // (metals: below)
        // outside, with what it reflects
        Some(_) if outside => {
            setp(&mut s, "Base_HasBaseColorMap", &[0.0]);
            shine.mask = None;
            shine.level *= mask;
            let (c, v) = shine.over([BLACK_TRIM; 3], 1.0);
            base = [c[0], c[1], c[2], 1.0];
            p.metal = v;
        }
        Some(_) if p.metal < 0.5 => {
            setp(&mut s, "Base_HasBaseColorMap", &[0.0]);
            base = [DARK, DARK, DARK, 1.0];
        }
        // a near-black metal is AC1's black-diffuse chrome: all its look is
        // the reflection, min(fresnelC, fresnelMaxLevel) strong - a metal's
        // base colour is its reflectance (stock chrome 0.58 .. 1, median 0.72)
        Some(_) => {
            setp(&mut s, "Base_HasBaseColorMap", &[0.0]);
            let cap = prop(m, "fresnelMaxLevel").unwrap_or(0.0);
            let level = prop(m, "fresnelC").unwrap_or(0.0).min(cap).clamp(0.18, 0.9);
            base = [level, level, level, 1.0];
        }
        _ => {
            setp(&mut s, "Base_HasBaseColorMap", &[0.0]);
            base = [0.18, 0.18, 0.18, 1.0];
        }
    }
    setp(&mut s, "Base_Basecolor", &base);
    // the damage shaders' txNormal is the dent map shown with damage; an
    // object-space normal map (nmObjectSpace 1: bmw_1m and tatuusfa1 rims,
    // bmw_1m lamps) read as tangent space tilts every normal (blue-white
    // rims): dropped, the mesh normals are right
    let damage = m.shader.to_lowercase().contains("damage");
    let object_space = prop(m, "nmObjectSpace").map_or(false, |v| v > 0.5);
    if let Some(n) = m.texture("txNormal").filter(|_| !damage && !object_space) {
        if let Some(np) = tex.get(files, n, Role::Normal, skin) {
            set_slot(&mut s, "Base_NormalMap", &np);
            setp(&mut s, "Base_HasNormalMap", &[1.0]);
            setp(&mut s, "Base_NormalScale", &[1.0]);
        }
    }
    if !inp.interior && rim.is_none() && matches!(inp.kind, Kind::Paint | Kind::Generic) {
        damage_dirt(files, tex, &mut s, m, skin);
    }
    let mut rough = p.rough;
    let mut metal = p.metal;
    if outside {
        metal = match (&shiny, shown) {
            (Some(path), _) => set_metal(tex, &mut s, path, if rim.is_some() { RIM_METAL } else { 0.0 }),
            (None, Some(_)) => if rim.is_some() { RIM_METAL } else { 0.0 },
            _ => metal,
        };
        if rim.is_none() && coat > 0.05 {
            setp(&mut s, "Base_ClearCoat", &[coat]);
            setp(&mut s, "Base_ClearCoatRoughness", &[reflection_blur(m, gloss).min(0.6)]);
        }
        if let (Some(v), None) = (pbr_metal, &shine.dimmed) {
            metal = v;
        }
    }
    match inp.kind {
        Kind::Paint => {
            // the stock paint finish (`finish_params`: medians of the stock
            // .oemmultilayercolor paints, e.g. the Mazda set: solid
            // metalness 0, roughness 0.3, clear coat 0.5..0.6, clear-coat
            // roughness 0; metallic / mica 0.85..0.9, 0.45, 0.7, 0) on the
            // Base layer, where stock printed liveries carry it (ks_porsche_935
            // designs: 0, 0.3, 0.6, 0); the AC1 maps' roughness is dropped
            // on paint (stock paint carries none). The flake (stock: the
            // paint layer's flakes_NM) stays with the OEM colour: no stock
            // livery puts it on the Base layer
            let fp = finish_params(inp.finish, inp.metallic, shown.unwrap_or([0.3; 3]), inp.skin.as_ref().map_or("", |x| x.0));
            metal = fp.metal;
            rough = fp.rough;
            // a light print on a dark metallic. The map replaces the scalar;
            // with Modulation_BaseMetalness the game takes 1 + (map - 1) x
            // scalar, never less metal than the paint
            let dark = shown.is_some_and(|c| c.iter().all(|&v| v < DARK_METALLIC));
            if let Some(map) = printed.filter(|_| dark && metal >= METALLIC && has(&s, "Modulation_BaseMetalness")) {
                set_slot_if(&mut s, "Base_MetalnessMap", &map);
                setp(&mut s, "Base_HasMetalnessMap", &[1.0]);
                setp(&mut s, "Modulation_BaseMetalness", &[0.0]);
            }
            setp(&mut s, "Base_ClearCoat", &[fp.clear_coat]);
            setp(&mut s, "Base_ClearCoatRoughness", &[fp.clear_coat_rough]);
            // the livery is printed in the base map, colour and all. The
            // visual preset's OEM colour (the menu swatch) lands on the
            // first channel: with no splat that is the Base layer, whose
            // Base_Basecolor multiplies the map - the colour twice (a 0.31
            // "pearl white" turned the 370z silver-grey). Stock printed
            // liveries (ks_bmw_m4_gt3 design 1) route it to the Red layer
            // instead; here a constant zero splat keeps that layer unseen.
            // A paint that already has a splat (the AC1 maps' detail layers)
            // routes the swatch to Red as it is, and an enabled Red layer
            // would draw it wherever that splat's red is set (lotus_98t's
            // livery turned flat brown).
            // Only Red's weight goes to zero: a constant-splat AC1 detail
            // (Blue, `apply_detail`) keeps its own.
            if crate::io::material::get_slot(&s, "SpatMap").map_or(true, |p| p.is_empty()) {
                let blue = crate::io::material::get_prop(&s, "Splatmap_UseConstant", 1).is_some_and(|v| v[0] > 0.5)
                    && crate::io::material::get_prop(&s, "Splatmap_Constant", 4).is_some_and(|v| v.get(2).is_some_and(|b| *b > 0.5));
                setp(&mut s, "Red_Enable", &[1.0]);
                setp(&mut s, "Splatmap_UseConstant", &[1.0]);
                setp(&mut s, "Splatmap_Constant", &[0.0, 0.0, if blue { 1.0 } else { 0.0 }, 0.0]);
            }
        }
        Kind::Disc => {
            metal = 0.9;
            rough = rough.max(0.45);
        }
        Kind::Rim | Kind::RimBlur => {
            // stock rim layers: clear coat 0.6..1, clear-coat roughness
            // 0.25..0.27
            setp(&mut s, "Base_ClearCoat", &[coat.max(0.6)]);
            setp(&mut s, "Base_ClearCoatRoughness", &[0.27]);
        }
        _ => {}
    }
    // AC1 draws a material with ksSpecular 0 and no reflection
    // (fresnelMaxLevel 0) fully matte: no highlight, no environment. The
    // exponent rule (`roughness`) still made it 0.69 rough with a 0.69
    // roughness map, a dielectric that reflects the sky at grazing angles
    // (avrp_falcon_xa_72's carpet_main, ksSpecular 0 / fresnelMaxLevel 0, a
    // light blue-grey cabin floor over AC1's near-black one): fully rough
    // here, no map.
    let matte = matches!(inp.kind, Kind::Generic) && prop(m, "ksSpecular").is_some_and(|v| v <= 0.0)
        && prop(m, "fresnelMaxLevel").map_or(true, |l| l <= 0.0);
    if matte {
        rough = 1.0;
    }
    // multimap: a baked roughness map (it replaces the scalar)
    if let Some(maps) = m.texture("txMaps").filter(|_| !matte) {
        let exp = prop(m, "ksSpecularEXP").unwrap_or(20.0);
        let spec = prop(m, "ksSpecular").unwrap_or(0.3);
        // quantised (exponent in 25 % steps, specular in 0.05 steps) so
        // materials sharing a maps texture share the roughness map
        let qe = 1.25f32.powf((exp.max(1.0).ln() / 1.25f32.ln()).round());
        let qs = (spec / 0.05).round() * 0.05;
        let role = Role::Rough((qe * 1000.0) as u32, (qs * 1000.0) as u32);
        if inp.kind != Kind::RimBlur && inp.kind != Kind::Paint {
            if let Some(rp) = tex.get(files, maps, role, skin) {
                set_slot(&mut s, "Base_RoughnessMap", &rp);
                setp(&mut s, "Base_HasRoughnessMap", &[1.0]);
            }
        }
    }
    setp(&mut s, "Base_Roughness", &[rough]);
    setp(&mut s, "Base_Metalness", &[metal.clamp(0.0, 1.0)]);
    setp(&mut s, "Base_Reflectance", &[0.5]);
    // the stock finishing layers of its class (micro normal, scuff)
    if let Some(surf) = surface_of(m, inp.kind, rim) {
        // a glossy carbon is a rough weave under a smooth lacquer (stock:
        // 0.45, weave normals at 0.3, clear coat 0.8 at 0.12); CSP's carbon
        // template has one smoothness for the two: a mirror bent by every
        // thread, a bright moire on nohesi_bmw_e90's roof. AC1's own carbon
        // keeps its reflection (honda_s2000_a_spec's lip is nearly matt)
        // and the cabin's its look
        if surf == Surface::Carbon && ac1_detail && outside && prop(m, PBR_METAL).is_some() && rough < 0.4 && metal < 0.5 {
            setp(&mut s, "Base_ClearCoat", &[0.8]);
            setp(&mut s, "Base_ClearCoatRoughness", &[rough.min(0.15)]);
            setp(&mut s, "Base_Roughness", &[0.45]);
            setp(&mut s, "Base_HasRoughnessMap", &[0.0]);
            set_slot_if(&mut s, "Base_RoughnessMap", "");
            if let Some(v) = crate::io::material::get_prop(&s, "Blue_NormalScale", 1) {
                setp(&mut s, "Blue_NormalScale", &[v[0].min(0.3)]);
            }
        }
        let splat = crate::io::material::get_slot(&s, "SpatMap").is_some_and(|p| !p.is_empty());
        let density = tex.density_of(m);
        finish_layers(&mut s, surf, !ac1_detail && !splat, density);
        if ac1_detail || splat {
            coat_ripple(&mut s, surf, density);
        }
    }
    s
}

/// An AC1 texture's name relative to the car folder, for the `.texture`
/// header's source path: `skins/<skin>/<name>` when the skin folder supplies
/// it, else `texture/<name>` (embedded in the kn5).
fn ac1_name(name: &str, from_skin: bool, skin: Option<&str>) -> String {
    let name = picture_name(name);
    match (from_skin, skin) {
        (true, Some(s)) => format!("skins/{s}/{name}"),
        _ => format!("texture/{name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two uncompressed images that differ in one channel only.
    #[test]
    fn hash_sees_every_channel() {
        let a: Vec<u8> = [10u8, 20, 30, 255].repeat(1 << 20);
        let mut b = a.clone();
        b.iter_mut().skip(1).step_by(4).for_each(|g| *g = 90);
        assert_ne!(h64(&a), h64(&b));
        assert_ne!(h64(b"abc"), h64(b"abc\0"));
    }

    #[test]
    fn uv_coverage_marks_the_triangle_only() {
        let mut g = vec![false; COVER * COVER];
        // the lower-left half of the left half of the tile, shifted one tile over
        raster_uv(&mut g, [[1.0, 0.0], [1.5, 0.0], [1.0, 1.0]]);
        let n = g.iter().filter(|&&c| c).count() as f32 / (COVER * COVER) as f32;
        assert!((n - 0.25).abs() < 0.03, "{n}");
        assert!(g[10 * COVER + 5] && !g[10 * COVER + 100]);
    }

    #[test]
    fn white_metallics_are_less_metal() {
        assert_eq!(paint_metal([0.5, 0.49, 0.47], "00_pearl_white_met"), WHITE_METAL);
        assert_eq!(paint_metal([0.8, 0.8, 0.8], "silver"), WHITE_METAL);
        assert_eq!(paint_metal([0.5, 0.5, 0.5], "03_brillant_silver_met"), 0.85);
        // yellows too, reds and blues not
        assert_eq!(paint_metal([0.89, 0.5, 0.0], "competition yellow"), 0.4);
        assert_eq!(paint_metal([0.8, 0.05, 0.02], "red mica"), 0.85);
        // print on a dark metallic: light greys the same, the paint and reds its own
        assert!((print_metal([0.58; 3]) - WHITE_METAL).abs() < 1e-4);
        assert_eq!(print_metal([0.02; 3]), 0.85);
        assert_eq!(print_metal([0.6, 0.03, 0.03]), 0.85);
        assert_eq!(paint_metal([0.05, 0.2, 0.8], "blue_met"), 0.85);
    }

    /// AC1's sunlight takes a light orange to yellow and an off-white to
    /// white (its previews do), and leaves dark and pure colours alone.
    #[test]
    fn ac1_light_shifts_the_hue_of_light_colours() {
        let mut paint = mat("Carpaint", "ksPerPixelMultiMap_damage_dirt");
        paint.props = with("", &[("ksAmbient", 0.4), ("ksDiffuse", 0.45)]).props;
        let (solid, met) = (Tone::lit(&paint, false), Tone::lit(&paint, true));
        let s = |c: [f32; 3]| c.map(srgb_lin);
        // srgb hue where r > g > b
        let hue = |c: [f32; 3]| { let c = c.map(lin_srgb); 60.0 * (c[1] - c[2]) / (c[0] - c[2]) };
        let yellow = s([1.0, 0.667, 0.0]);
        assert!((hue(yellow) - 40.0).abs() < 0.1);
        // (the game's own curve does the rest in the sun: 40 to 50)
        // (and the sky's reflection takes some yellow from a solid one)
        for (t, range) in [(solid, 46.0..54.0), (met, 45.0..52.0)] {
            let c = t.rgb(yellow);
            assert!(range.contains(&hue(c)), "{c:?}");
            assert!(c.iter().all(|v| (0.0..=0.9).contains(v)), "{c:?}");
        }
        let white = solid.rgb(s([0.816, 0.808, 0.749]));
        assert!(white[2] > 0.85 * white[0] && (0.5..0.65).contains(&white[0]), "{white:?}");
        // on the game's screen in the sun: a light orange (ks_mclaren_570s,
        // srgb hue 24, AC1's preview 34) stays an orange, 40 becomes AC1's 53
        let screen = |c: [f32; 3]| hue(solid.rgb(c).map(|v| game_tone(v * SEEN + SKY)));
        assert!((screen([0.89, 0.15, 0.01]) - 35.0).abs() < 3.5, "{}", screen([0.89, 0.15, 0.01]));
        // the sky's reflection takes nothing from an orange: AC1's screen
        // shows ks_lamborghini_miura_sv's at 18.7
        let miura = screen(s([0.871, 0.224, 0.051]));
        assert!((miura - 18.7).abs() < 1.5, "{miura}");
        // the same as a tiled detail over a light base (`Role::Detail`)
        let bmw = solid.share(s([0.829, 0.147, 0.031]));
        let base = solid.rgb([0.5; 3]);
        let on_screen = hue([0, 1, 2].map(|k| game_tone(base[k] * bmw[k] * SEEN + SKY)));
        assert!((on_screen - 11.0).abs() < 2.0, "{on_screen} {bmw:?}");
        // greys stay grey
        let g = solid.rgb([0.2; 3]);
        assert!(g[0] == g[1] && g[1] == g[2]);
        assert!((screen(yellow) - 53.4).abs() < 1.0, "{}", screen(yellow));
        // pairs of `solid_albedo` / `metallic_albedo` (AC1 colour, EVO's own):
        // Rosso Corsa, Bianco Avus, Rosso Mugello, Rosso Dino; Titano,
        // Silverstone, Alloy, Sparkling Silver
        for (t, ac1, evo) in [(solid, 0.253, 0.429), (solid, 0.616, 0.633), (solid, 0.044, 0.102), (solid, 0.411, 0.515), (met, 0.23, 0.716), (met, 0.081, 0.283), (met, 0.33, 0.791), (met, 0.177, 0.448)] {
            let c = t.rgb([ac1; 3])[0];
            assert!((c / evo - 1.0).abs() < 0.35, "{ac1} -> {c}, the game {evo}");
        }
        assert!(metallic_albedo(0.008) < 0.02);
        // the tone curve and back
        for x in [0.003f32, 0.03, 0.2, 0.41, 0.55, 0.8] {
            assert!((untone(game_tone(x)) - x).abs() < 2e-3, "{x} {}", untone(game_tone(x)));
        }
        // black stays black
        assert!(solid.rgb([0.003; 3])[0] < 0.012 && (solid.rgb([0.0; 3])[2] - BLACK).abs() < 1e-5);
        let c = solid.rgb([2e-5, 0.0, 0.0]);
        assert!(c[0] < 1.2 * c[1], "a black with a red cast stays black: {c:?}");
        // a dim part (ks_* 0.01: bati_fd3s_rx7's lip) is black, whatever its map
        paint.props = with("", &[("ksAmbient", 0.01), ("ksDiffuse", 0.01)]).props;
        assert!(Tone::lit(&paint, false).rgb([0.6; 3])[0] < 0.02);
    }

    #[test]
    fn reflection_is_shared_between_colour_metal_and_coat() {
        // ks_nissan_gtr's lamp reflectors: 0.3 head on, 0.55 at the usual angle
        let multimap = |mut m: Material| { m.shader = "ksPerPixelMultiMap".into(); m };
        let gtr = with("EXT_Lights", &[("fresnelC", 0.3), ("fresnelEXP", 1.0), ("fresnelMaxLevel", 0.7), ("isAdditive", 1.0)]);
        assert!((reflection(&gtr) - 0.55).abs() < 1e-5);
        assert_eq!(reflection(&with("x", &[("fresnelC", 0.8), ("fresnelMaxLevel", 0.05)])), 0.05);
        assert_eq!(reflection(&with("x", &[("fresnelC", 0.8)])), 0.0);
        // an exponent under 1 counts as 1 on a multimap unless additive
        assert_eq!(reflection(&multimap(with("x", &[("fresnelEXP", 0.5), ("fresnelMaxLevel", 1.0)]))), 0.25);
        assert_eq!(reflection(&with("x", &[("fresnelEXP", 0.5), ("fresnelMaxLevel", 1.0)])), 0.5);
        assert_eq!(reflection(&multimap(with("x", &[("fresnelEXP", 0.5), ("fresnelMaxLevel", 1.0), ("isAdditive", 1.0)]))), 0.5);
        // chrome and paint, the two fixed points
        assert!((reflectance(0.4) - 0.72).abs() < 0.03 && (reflectance(0.058) - 0.07).abs() < 0.01);
        // on a black part a weak one is hardly seen, on a light one it is,
        // and a strong one is a mirror unless the part is called black
        let (dark, light) = (reflectance_on(0.11, 0.2, false, true), reflectance_on(0.058, 0.85, false, true));
        assert!(dark < 0.7 * reflectance(0.11) && light == reflectance(0.058), "{dark} {light}");
        assert_eq!(reflectance_on(0.4, 0.1, true, true), reflectance(0.4));
        assert!(reflectance_on(0.3, 0.05, true, false) < 0.13);
        assert!(!may_mirror("car_glass_black") && may_mirror("ext_lights_black") && may_mirror("ext_details"));
        let s = Shine { level: 0.55, over: false, mask: None, coat: 1.0, tinted: 0.0, mirror: true, most: 1.0, dimmed: None };
        // a dark housing becomes a bright mirror, not a black one
        let (c, m) = s.over([0.02; 3], 1.0);
        assert!(c[0] > 0.6 && m > 0.9, "{c:?} {m}");
        // what is not metal is as bright as the part's own colour, a bit
        // greyer with the reflection
        let d = [0.5, 0.1, 0.05];
        let (c, m) = s.over(d, 1.0);
        assert!((c[0] * (1.0 - m) - d[0]).abs() < 1e-5);
        assert!(c[1] / c[0] > 0.2 && c[1] < 0.5 * c[0] && c[2] < c[1], "{c:?}");
        // a red glass and an orange bulb under a strong reflection keep
        // their colour (nohesi_ford_mustang_gtd, a Chaser's indicators)
        let strong = Shine { level: 0.7, over: true, ..s.clone() };
        let (red, orange) = (strong.over([0.2, 0.01, 0.01], 1.0).0, strong.over([0.6, 0.13, 0.0], 1.0).0);
        assert!(red[0] > 1.6 * red[1] && orange[0] > 1.6 * orange[1] && orange[1] > 1.5 * orange[2], "{red:?} {orange:?}");
        // CSP's coloured reflection: the texture's own hue
        let c = Shine { tinted: 1.0, ..strong }.over([0.2, 0.01, 0.01], 1.0).0;
        assert!(c[0] > 5.0 * c[1], "{c:?}");
        // no more than the coat shows: untouched
        assert_eq!(Shine { level: 0.05, ..s.clone() }.over(d, 1.0), (d, 0.0));
        assert_eq!(s.over(d, 0.0), (d, 0.0));
    }

    /// The Brightness of a CSP PBR part (nohesi_nissan_gtr_r35_vlct).
    #[test]
    fn a_brightness_darkens_a_pbr_part() {
        let grey = [srgb_lin(195.0 / 255.0); 3];
        // EXT_CHROME_BLACK: black, no metal left to show the sky
        let (c, m) = Dimmed::new(0.89, 0.0, 0.1, None).over(grey);
        assert!((c[0] - BLACK).abs() < 1e-6 && m < 0.01, "{c:?} {m}");
        // EXT_RIM_CHROME: a mirror of its Reflectance, not white paint
        let (c, m) = Dimmed::new(0.4, 0.2, 0.5, None).over(grey);
        assert!((0.4..0.6).contains(&c[0]) && m > 0.85, "{c:?} {m}");
        // half as bright, in its own hue, still a metal
        let (c, m) = Dimmed::new(0.9, 0.5, 0.0, None).over([0.5, 0.25, 0.0]);
        assert!((c[0] - 0.25).abs() < 1e-6 && (c[1] / c[0] - 0.5).abs() < 1e-3 && (m - 0.9).abs() < 1e-3, "{c:?} {m}");
        // never brighter than its map
        assert!(Dimmed::new(0.4, 0.9, 1.0, None).over([0.2; 3]).0[0] < 0.2001);
        // nohesi_zl1_1le's badge: Brightness 0 under a gold detail colour
        let (c, m) = Dimmed::new(0.8, 0.0, 0.0, Some([1.0, 0.7, 0.2])).over([1.0; 3]);
        assert!(c[0] > 0.99 && (0.4..0.5).contains(&c[1]) && c[2] < 0.05 && m == 0.8, "{c:?} {m}");
        // a plastic: less light than the kn5's, never more
        let kn5 = Tone::Lit(light_step(0.3, 0.3), false);
        assert_eq!(kn5.dimmed(1.0), kn5);
        assert!(kn5.dimmed(0.2).rgb(grey)[0] < 0.7 * kn5.rgb(grey)[0] && kn5.dimmed(0.0).rgb(grey)[0] < 0.02);
    }

    #[test]
    fn a_screen_only_a_script_draws_is_dark() {
        let mut m = with("INT_CLUSTER_LUA", &[]);
        m.shader = "ksPerPixelReflection".into();
        m.props.push(("ksEmissive".into(), crate::ac1::kn5::Prop { value: 3.0, v2: [0.0; 2], v3: [3.0; 3], v4: [0.0; 4] }));
        let mut h = Hints::default();
        assert_eq!(kind_of(&m, "INT_CLUSTER_LUA", false, false, true, &h), Kind::Emissive);
        h.dark_screens.insert("int_cluster_lua".into());
        assert_eq!(kind_of(&m, "INT_CLUSTER_LUA", false, false, true, &h), Kind::Generic);
    }

    #[test]
    fn a_dark_dial_keeps_its_numerals() {
        let dial = |lit: usize| Image { w: 100, h: 100, px: (0..10_000).flat_map(|i| if i < lit { [230u8, 230, 230, 255] } else { [2, 2, 2, 0] }).collect() };
        assert!(has_print(&dial(100)));
        assert!(!has_print(&dial(5)) && !has_print(&dial(0)));
    }

    #[test]
    fn the_cabin_glows_as_the_stock_ones_do() {
        assert_eq!((cabin_glow(0.01), cabin_glow(1.0), cabin_glow(75.0)), (0.1, EMISSIVE_SCALE, 1.0));
    }

    #[test]
    fn a_dark_lamp_housing_is_dark() {
        let shine = || Shine { level: 0.4, over: true, mask: None, coat: 0.5, tinted: 0.0, mirror: true, most: 1.0, dimmed: None };
        let look = |metal: f32, gain: f32, reflects: f32| {
            let m = with("housing", &[("ksAmbient", 0.3), ("ksDiffuse", 0.3), (PBR_METAL, metal), (PBR_GAIN, gain), (PBR_REFLECTS, reflects)]);
            let (tone, s) = lamp_look(&m, shine());
            s.over(tone.rgb([0.8; 3]), 1.0).0[0]
        };
        // fd_s149_odi_bakchis_2025's Taillight_Housing, nohesi_bmw_x5m_f95's
        // zad_fonari, a plastic
        assert!(look(0.4, 0.025, 0.2) < 0.2 && look(0.92, 0.1, 1.0) < 0.2, "{} {}", look(0.4, 0.025, 0.2), look(0.92, 0.1, 1.0));
        let m = with("housing", &[(PBR_METAL, 0.0), (PBR_GAIN, 0.1)]);
        assert!(lamp_look(&m, shine()).0.rgb([0.8; 3])[0] < 0.6 * Tone::lamp(&m).rgb([0.8; 3])[0]);
        // a lamp without a config, or at full Brightness, is as it was
        let m = with("lamp", &[("ksAmbient", 0.3), ("ksDiffuse", 0.3)]);
        assert!(lamp_look(&m, shine()).0 == Tone::lamp(&m) && lamp_look(&m, shine()).1.level == 0.4);
        let m = with("lamp", &[(PBR_METAL, 0.9), (PBR_GAIN, 1.0)]);
        assert!(lamp_look(&m, shine()).1.dimmed.is_none());
    }

    #[test]
    fn gain_snaps_to_quarter_stops() {
        assert_eq!(snap_gain(1.0), 1.0);
        assert_eq!(snap_gain(0.98), 1.0);
        assert!((snap_gain(0.5) - 0.5).abs() < 1e-6);
        assert!((snap_gain(0.057) - 2f32.powf(-16.5 / 4.0)).abs() < 0.01, "{}", snap_gain(0.057));
        assert!(snap_gain(0.0) > 0.0);
    }

    #[test]
    fn tint_follows_ac1_gamma_light() {
        // Kunos street paint level and brighter: full albedo
        assert_eq!(cabin_tint(0.45, 0.5), 1.0);
        assert_eq!(cabin_tint(0.6, 0.7), 1.0);
        // ks_mazda_mx5_nd cabin: black plastic, grey leather
        let black = cabin_tint(0.1, 0.075);
        assert!(black > 0.04 && black < 0.08, "{black}");
        let leather = cabin_tint(0.3, 0.25);
        assert!(leather > 0.6 && leather < 0.85, "{leather}");
    }

    #[test]
    fn roughness_law() {
        // sharp highlights are smooth, broad ones rough
        assert!(roughness(500.0, 1.0) < 0.3);
        assert!(roughness(10.0, 1.0) > 0.6);
        assert!(roughness(50.0, 0.05) > roughness(50.0, 1.0));
        assert_eq!(slug("rim blur_D.dds"), "rim_blur_d");
    }

    fn mat(name: &str, shader: &str) -> Material {
        Material { name: name.into(), shader: shader.into(), blend_mode: 0, alpha_tested: false, depth_mode: 0, props: vec![], textures: vec![] }
    }

    fn with(name: &str, props: &[(&str, f32)]) -> Material {
        let mut m = mat(name, "ksPerPixelReflection");
        m.props = props.iter().map(|(n, v)| (n.to_string(), crate::ac1::kn5::Prop { value: *v, v2: [0.0; 2], v3: [0.0; 3], v4: [0.0; 4] })).collect();
        m
    }

    /// ksPerPixelNM: the opacity is the normal map's alpha (ks_toyota_supra_mkiv's
    /// headlamp glass: 0.06 there, solid in its picture).
    #[test]
    fn nm_shader_takes_its_alpha_from_the_normal_map() {
        use crate::ac1::kn5::{Node, NodeKind, Texture};
        // an uncompressed 32-bit DDS of one colour (b, g, r, a)
        let dds = |n: u32, c: [u8; 4]| {
            let mut b = vec![0u8; 128];
            b[..4].copy_from_slice(b"DDS ");
            for (at, v) in [(4, 124u32), (8, 0x1007), (12, n), (16, n), (28, 1), (76, 32), (80, 0x41), (88, 32), (92, 0xff0000), (96, 0xff00), (100, 0xff), (104, 0xff000000), (108, 0x1000)] {
                b[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
            b.extend(c.repeat((n * n) as usize));
            b
        };
        let (pic, holes, solid) = (dds(4, [10, 20, 200, 255]), dds(8, [255, 128, 128, 15]), dds(8, [255, 128, 128, 255]));
        let tex = |name: &str, data| Texture { name: name.into(), active: true, data };
        let glass = |shader: &str, nm: &str, blend: u8| Material { blend_mode: blend, textures: vec![("txDiffuse".into(), "pic.dds".into()), ("txNormal".into(), nm.into())], ..mat("glass", shader) };
        // CSP's glass: only where the config says the normal map has it
        let csp = |v: f32| Material { props: with("", &[(NORMAL_USE, v)]).props, ..glass("smGlass_phel", "holes.dds", 1) };
        let mut k = Kn5 { version: 6, textures: vec![tex("pic.dds", &pic), tex("holes.dds", &holes), tex("solid.dds", &solid)],
            materials: vec![glass("ksPerPixelNM", "holes.dds", 1), glass("ksPerPixelNM", "solid.dds", 1), glass("ksPerPixelNM", "holes.dds", 0), glass("ksPerPixelNM_UVMult", "holes.dds", 1), csp(2.0), csp(1.0)],
            root: Node { kind: NodeKind::Transform([0.0; 16]), name: "root".into(), active: true, children: vec![] } };
        normal_alpha(&mut k);
        normal_alpha(&mut k);
        let names: Vec<&str> = k.materials.iter().map(|m| m.texture("txDiffuse").unwrap()).collect();
        assert_eq!(names, ["pic.dds|holes.dds", "pic.dds", "pic.dds", "pic.dds", "pic.dds|holes.dds", "pic.dds"]);
        let t = Tex::new(&k, "x");
        let (img, own, h) = t.image(names[0], None).unwrap();
        assert_eq!((img.w, img.h, &img.px[..4], own), (8, 8, &[200u8, 20, 10, 15][..], false));
        assert_ne!(h, t.image("pic.dds", None).unwrap().2);
        // ksPerPixelAlpha multiplies its picture's by the property
        let part = |shader: &str, alpha: f32, blend: u8| Material { blend_mode: blend, textures: vec![("txDiffuse".into(), "pic.dds".into())], props: with("", &[("alpha", alpha)]).props, ..mat("halo", shader) };
        let mut k = Kn5 { version: 6, textures: vec![tex("pic.dds", &pic)], materials: vec![part("ksPerPixelAlpha", 0.05, 1), part("ksPerPixelAlpha", 1.0, 1), part("ksPerPixelAlpha", 0.05, 0), part("ksPerPixel", 0.05, 1)],
            root: Node { kind: NodeKind::Transform([0.0; 16]), name: "root".into(), active: true, children: vec![] } };
        scale_alpha(&mut k);
        scale_alpha(&mut k);
        let halo: Vec<&str> = k.materials.iter().map(|m| m.texture("txDiffuse").unwrap()).collect();
        assert_eq!(halo, ["pic.dds|*0.05", "pic.dds", "pic.dds", "pic.dds"]);
        let t2 = Tex::new(&k, "x");
        let (img, _, h2) = t2.image(halo[0], None).unwrap();
        assert_eq!((&img.px[..4], unscaled(halo[0]), picture_name(halo[0])), (&[200u8, 20, 10, 13][..], "pic.dds", "pic.dds"));
        assert_ne!(h2, t2.image("pic.dds", None).unwrap().2);
        // (so it is plain glass, no picture)
        assert!(!picture([0.1, 0.1, 0.1, 0.05], 0.0));
        assert_eq!((slug(names[0]), picture_name(names[0]), ac1_name(names[0], false, None).as_str()), ("pic".to_string(), "pic.dds", "texture/pic.dds"));
    }

    /// The clear lens hides and reflects what AC1's does: half as much as
    /// the stock one at least, a half mirror as much, with ribs a little more.
    #[test]
    fn a_clear_lens_is_as_clear_as_ac1s() {
        let lens_of = |c: f32, e: f32, mu: Option<[f32; 4]>, ribs: bool, inner: bool| {
            let mut l = Msg::default();
            for (n, v) in [("UseOpacityOverride", vec![1.0]), ("OpacityOverride", vec![0.35]), ("Basecolor", vec![0.35, 0.35, 0.35, 0.47]), ("EdgeThickness", vec![1.2])] {
                set_prop(&mut l, n, &v);
            }
            let mut m = with("glass", &[("fresnelC", c), ("fresnelEXP", e), ("fresnelMaxLevel", 0.8)]);
            if ribs {
                m.textures.push(("txNormal".into(), "ribs.dds".into()));
            }
            clear_lens(&mut l, &m, mu, inner);
            let g = |n: &str, k: usize| crate::io::material::get_prop(&l, n, k).unwrap();
            let (o, e) = (g("OpacityOverride", 1)[0], g("EdgeThickness", 1)[0]);
            (o, (o + (1.0 - o) * (0.99 - VIEW) * e) * g("Basecolor", 4)[0])
        };
        let near = |a: (f32, f32), b: (f32, f32)| assert!((a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3, "{a:?} {b:?}");
        let lens = |c: f32, e: f32, mu: Option<[f32; 4]>, ribs: bool| lens_of(c, e, mu, ribs, false);
        assert!(lens_of(0.5, 1.0, None, false, true).1 < 0.07 && lens_of(0.5, 1.0, None, true, true).1 > 0.25);
        // (what the stock one reflects at `VIEW`)
        let stock = (0.35 + 0.65 * 0.24 * 1.2) * 0.35;
        near(lens(0.05, 3.0, Some([0.0, 0.0, 0.0, 0.15]), true), (0.15, stock / 2.0));
        near(lens(0.05, 3.0, Some([0.0, 0.0, 0.0, 0.6]), false), (0.6, stock / 2.0));
        near(lens(0.05, 3.0, Some([0.0, 0.0, 0.0, 0.0]), false), (0.12, stock / 2.0));
        near(lens(0.05, 3.0, None, true), (0.35, stock / 2.0));
        near(lens(0.5, 1.0, Some([0.0, 0.0, 0.0, 0.2]), false), (0.2, stock));
        let half = lens(0.5, 1.0, Some([0.0, 0.0, 0.0, 0.1]), true);
        assert!(half.0 == 0.2 && half.1 > 1.5 * stock && half.1 < 0.35, "{half:?}");
        // a grey one hides what AC1's does, a red one more, a faint tint not
        assert_eq!((lens_alpha([128, 128, 128, 51], 0.0), lens_alpha([128, 128, 128, 0], 0.5), lens_alpha([0, 0, 0, 255], 0.0)), (51, 128, LENS_ALPHA));
        assert_eq!((lens_alpha([222, 0, 0, 115], 0.0), lens_alpha([222, 0, 0, 20], 0.0)), (191, 20));
        assert_eq!((lens_alpha([12, 60, 40, 90], 0.0), lens_alpha([220, 200, 40, 128], 0.0)), (90, 128));
        assert!(picture([0.56, 0.57, 0.59, 0.73], 0.0) && picture([0.29, 0.25, 0.21, 0.44], 0.0) && picture([0.3, 0.2, 0.2, 0.2], 0.1));
        assert!(!picture([0.05, 0.1, 0.08, 0.2], 0.0) && !picture([0.0, 0.0, 0.0, 1.0], 0.0));
        // a grey picture lens is no sheet of metal, a red one glows
        let s = lens_shine(21, true, 0);
        let bright = |c: [f32; 3]| { let (c, m) = s.over(c, 1.0); c[0].max(c[1]).max(c[2]) * m };
        assert!(bright([0.3; 3]) <= LENS_MOST + 1e-4 && bright([0.3, 0.0, 0.0]) > 0.45);
    }

    /// The white coat of a red lens goes by its green and blue, the rest of
    /// AC1's reflection by its red.
    #[test]
    fn a_red_lens_has_little_white_coat() {
        use crate::ac1::kn5::{Node, NodeKind, Texture};
        let mut red = vec![0u8; 128];
        red[..4].copy_from_slice(b"DDS ");
        for (at, v) in [(4, 124u32), (8, 0x1007), (12, 4), (16, 4), (28, 1), (76, 32), (80, 0x41), (88, 32), (92, 0xff0000), (96, 0xff00), (100, 0xff), (104, 0xff000000), (108, 0x1000)] {
            red[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        red.extend([0u8, 0, 222, 255].repeat(16));
        let k = Kn5 { version: 6, textures: vec![Texture { name: "red.dds".into(), active: true, data: &red }],
            materials: vec![Material { textures: vec![("txDiffuse".into(), "red.dds".into())], ..with("EXT_RED_GLASS", &[("fresnelC", 0.2), ("fresnelMaxLevel", 0.2)]) }],
            root: Node { kind: NodeKind::Transform([0.0; 16]), name: "root".into(), active: true, children: vec![] } };
        let mut t = Tex::new(&k, "x");
        let m = &k.materials[0];
        let (dark, light) = (own_level(&mut t, m, None, Tone::lamp(m), true), own_level(&mut t, m, None, Tone::lamp(m), false));
        assert!(dark < 0.01 && light > 0.4, "{dark} {light}");
        assert!(reflectance_on(0.2, dark, true, false) < 0.5 * COAT_F0 && reflectance_on(0.2, light, true, false) > 2.0 * COAT_F0);
        // chrome on a black picture keeps its coat
        assert!(reflectance_on(0.5, 0.0, true, false) > COAT_F0);
    }

    /// AC1's alpha counts for a lens' reflection too: a nearly clear texel
    /// (ks_toyota_supra_mkiv: 0.06, reflection 0.27) lays little of the
    /// surroundings over the lamp, a solid one all of it.
    #[test]
    fn a_clear_texel_reflects_little() {
        let s = lens_shine(17, true, 0);
        let tone = Tone::plain(1.0);
        let sent = |c: [u8; 4], solid: bool| { let (rgb, m, drawn) = lens_px(&s, tone, c, solid); rgb[0] * m * drawn };
        let (clear, half, full) = (sent([0, 0, 0, 15], false), sent([0, 0, 0, 128], false), sent([0, 0, 0, 255], true));
        assert!(clear < 0.05 && clear < half && half < full && full > 0.2, "{clear} {half} {full}");
        // it hides what it did
        assert!((lens_px(&s, tone, [0, 0, 0, 15], false).2 - 0.31).abs() < 0.01);
        // a coloured one stays its colour
        let (rgb, m, _) = lens_px(&s, tone, [200, 10, 10, 140], false);
        assert!(rgb[0] > 5.0 * rgb[1] && m < 0.55, "{rgb:?} {m}");
        // over a solid part nothing changed
        assert_eq!(s.over([0.3, 0.1, 0.1], 0.5), s.blended([0.3, 0.1, 0.1], 0.5, 1.0, 1.0));
    }

    /// A part a config keeps lit shows its picture, whatever its ks light.
    #[test]
    fn an_always_lit_part_shows_its_picture() {
        let dim = [("ksAmbient", 0.03), ("ksDiffuse", 0.03)];
        let purple = [0.18, 0.0, 0.68];
        let c = |m: &Material| Tone::lit(m, false).rgb(purple)[2];
        let lit = with("int_light_paint1", &[dim[0], dim[1], (ALWAYS_LIT, 1.0)]);
        assert!(c(&with("int_light_paint1", &dim)) < 0.02 && c(&lit) > 0.3);
    }

    /// Two parts on one atlas: each reflects as its own piece of the map says
    /// (ks_mercedes_amg_gt3's grille bars beside its plastic).
    #[test]
    fn a_part_is_judged_by_its_own_surface() {
        use crate::ac1::kn5::{Mesh, Node, NodeKind, Texture};
        // the left half of the maps reflects, the right does not
        let mut maps = vec![0u8; 128];
        maps[..4].copy_from_slice(b"DDS ");
        for (at, v) in [(4, 124u32), (8, 0x1007), (12, 4), (16, 4), (28, 1), (76, 32), (80, 0x41), (88, 32), (92, 0xff0000), (96, 0xff00), (100, 0xff), (104, 0xff000000), (108, 0x1000)] {
            maps[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        maps.extend((0..16).flat_map(|i| [if i % 4 < 2 { 255u8 } else { 0 }, 128, 0, 255]));
        // position, normal, uv, tangent
        let quad = |u: f32| -> Vec<u8> { [[0.0, 0.0], [0.4, 0.0], [0.0, 1.0]].iter().flat_map(|p: &[f32; 2]| [p[0], p[1], 0.0, 0.0, 0.0, 1.0, u + p[0], p[1], 1.0, 0.0, 0.0]).flat_map(f32::to_le_bytes).collect() };
        let (left, right) = (quad(0.05), quad(0.55));
        let ix: Vec<u8> = [0u16, 1, 2].iter().flat_map(|v| v.to_le_bytes()).collect();
        let node = |v: &'static [u8], mat: i32| Node { name: "m".into(), active: true, children: vec![], kind: NodeKind::Mesh(Mesh { cast_shadows: true, visible: true, transparent: false, renderable: true, skin_bones: Vec::new(), vertex_count: 3, stride: 11, vertex_bytes: v, index_bytes: ix.clone().into(), material_id: mat, layer: 0, lod_in: 0.0, lod_out: 0.0 }) };
        let k = Kn5 { version: 6, textures: vec![Texture { name: "maps.dds".into(), active: true, data: &maps }],
            materials: vec![with("chrome", &[("fresnelMaxLevel", 0.7)]), with("plastic", &[("fresnelMaxLevel", 0.7)])],
            root: Node { kind: NodeKind::Transform(crate::ac1::kn5::IDENTITY), name: "root".into(), active: true, children: vec![node(Box::leak(left.into_boxed_slice()), 0), node(Box::leak(right.into_boxed_slice()), 1)] } };
        let mut t = Tex::new(&k, "x");
        let d = t.image("maps.dds", None).unwrap().0;
        assert_eq!((t.masks(&k.materials[0], Some(&d)).1, t.masks(&k.materials[1], Some(&d)).1), (1.0, 0.0));
    }

    /// A multimap reflects where its map says so and its meshes show it; a
    /// NULL.dds the model holds is a picture.
    #[test]
    fn masks_and_null_pictures() {
        use crate::ac1::kn5::{Node, NodeKind, Texture};
        let dds = |n: u32, px: Vec<u8>| {
            let mut b = vec![0u8; 128];
            b[..4].copy_from_slice(b"DDS ");
            for (at, v) in [(4, 124u32), (8, 0x1007), (12, n), (16, n), (28, 1), (76, 32), (80, 0x41), (88, 32), (92, 0xff0000), (96, 0xff00), (100, 0xff), (104, 0xff000000), (108, 0x1000)] {
                b[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
            b.extend(px);
            b
        };
        let white = dds(4, [255u8; 4].repeat(16));
        // (blue green red alpha: a quarter of it reflects)
        let maps = dds(4, (0..16).flat_map(|i| [if i < 4 { 255u8 } else { 0 }, 128, 0, 255]).collect());
        let k = Kn5 { version: 6, textures: vec![Texture { name: "NULL.dds".into(), active: true, data: &white }, Texture { name: "maps.dds".into(), active: true, data: &maps }],
            materials: vec![], root: Node { kind: NodeKind::Transform([0.0; 16]), name: "root".into(), active: true, children: vec![] } };
        let mut t = Tex::new(&k, "x");
        let m = mat("EXT_Black", "ksPerPixelMultiMap");
        let d = t.image("maps.dds", None).unwrap().0;
        let (gloss, mean, most) = t.masks(&m, Some(&d));
        assert!((gloss - 0.502).abs() < 0.01 && (mean - 0.25).abs() < 0.01 && most == 1.0);
        assert_eq!(t.masks(&m, None), (1.0, 1.0, 1.0));
        assert_eq!(&t.image("null.dds", None).unwrap().0.px[..4], [255; 4]);
        assert!(t.image("other.dds", None).is_none());
        let mut files = Files::default();
        assert!(t.get(&mut files, "NULL.dds", Role::Normal, None).is_none() && t.get(&mut files, "NULL.dds", Role::Color, None).is_some());
    }

    /// AC1's hardest lights are no more than a street paint's on a part.
    #[test]
    fn parts_get_a_street_paints_light() {
        let lit = |a: f32, d: f32| Tone::part(&with("EXT_Plate", &[("ksAmbient", a), ("ksDiffuse", d)]));
        assert_eq!(lit(0.9, 0.9), lit(0.4, 0.45));
        assert!(lit(0.2, 0.2) != lit(0.4, 0.45));
        // honda_s2000_a_spec's plate: the digits' green stays a dark one
        let c = lit(0.9, 0.9).rgb([49.0, 80.0, 60.0].map(|v| srgb_lin(v / 255.0)));
        let white = lit(0.9, 0.9).rgb([srgb_lin(209.0 / 255.0); 3])[0];
        assert!(c[1] < 0.4 * white && c[0] < 0.5 * c[1], "{c:?} {white}");
    }

    #[test]
    fn alpha_test_shaders_cut_out() {
        // a multimap's alpha is its detail mask, AT variant or not
        let mut carpet = mat("INT_Carpet_Base", "ksPerPixelMultiMap_AT_NMDetail");
        carpet.textures = vec![("txDiffuse".into(), "s.dds".into()), ("txDetail".into(), "d.dds".into())];
        carpet.alpha_tested = true;
        assert!(!cuts_out(&carpet, 0.0));
        let mut net = mat("INT_Side_NET", "ksPerPixelAT");
        net.alpha_tested = true;
        assert!(cuts_out(&net, 0.46));
        assert!(!cuts_out(&net, 0.99));
        let mut grad = mat("INT_GRADIENT", "ksPerPixel");
        grad.blend_mode = 1;
        assert!(cuts_out(&grad, 0.6));
        assert!(!cuts_out(&mat("EXT_Body", "ksPerPixel"), 0.5));
        let mut a2c = mat("EXT_Grille", "ksPerPixel");
        a2c.blend_mode = 2;
        assert!(cuts_out(&a2c, 0.5));
    }

    /// A lamp's blended cover is a lens, print on a window is not glass.
    #[test]
    fn covers_and_print() {
        let h = Hints::default();
        let blend = |name: &str, shader: &str| Material { blend_mode: 1, ..mat(name, shader) };
        let kind = |m: &Material, node: &str| kind_of(m, node, false, false, false, &h);
        // ks_lamborghini_miura_sv, ks_porsche_919_hybrid_2016
        assert_eq!(kind(&blend("EXT_Lights", "ksPerPixelNM_UVMult"), "REARLIGHT_0"), Kind::LampGlass);
        assert_eq!(kind(&blend("INT_Glass_Sponsor", "ksPerPixel"), "GEO_int_GLASS_SUB2"), Kind::Generic);
        assert_eq!(kind(&blend("EXT_WINDSHIELD_BANNER", "ksPerPixelReflection"), "GEO_windshield_banner"), Kind::Generic);
        assert_eq!(kind(&blend("ext_glass", "ksPerPixelReflection"), "int_logo2_SUB1"), Kind::Glass);
        assert_eq!(kind(&blend("EXT_Window_Alpha", "ksPerPixelReflection"), "GEO_FrontGlass_SUB1"), Kind::Glass);
        // light cones, glows, print and opaque housings are no covers
        assert_eq!(kind(&blend("EXT_LIGHT_GRADIENT", "ksPerPixelAlpha"), "LIGHT_BEAM_2"), Kind::Generic);
        assert_eq!(kind(&blend("EXT_Light_Beam", "ksPerPixel"), "FrontLight_4"), Kind::Generic);
        assert_eq!(kind(&blend("holley_rpm_lights", "ksPerPixel"), "LED_1"), Kind::Generic);
        assert_eq!(kind(&mat("EXT_Lights", "ksPerPixelMultiMap"), "x"), Kind::Generic);
        // AC1's multimaps write alpha 1: solid at any blend mode
        let chrome = blend("light_glass_CHROME", "ksPerPixelMultiMap");
        assert!(!blended(&chrome) && !cuts_out(&chrome, 0.0) && kind(&chrome, "taillight") == Kind::Generic);
        assert!(cuts_out(&blend("x", "ksPerPixelMultiMap_AT"), 0.3) && cuts_out(&blend("x", "ksPerPixelReflection"), 0.3));
    }

    #[test]
    fn metal_only_where_ac1_reflects() {
        // chevrolet_impala bump_leather: fresnelC 0.8 under a 0.085 cap = matte
        assert_eq!(metalness(&with("bump_leather", &[("fresnelC", 0.8), ("fresnelMaxLevel", 0.085)])), 0.0);
        // no reflection at all (cap 0 / no cap): never metal, whatever the name
        assert_eq!(metalness(&with("metal", &[("fresnelC", 0.4), ("fresnelMaxLevel", 0.0)])), 0.0);
        assert_eq!(metalness(&with("chrome", &[("fresnelC", 1.0)])), 0.0);
        // a real mirror finish stays metal
        assert!(metalness(&with("int_chrome", &[("fresnelC", 1.0), ("fresnelMaxLevel", 0.5)])) > 0.9);
        assert!(metalness(&with("alu", &[("fresnelC", 0.6), ("fresnelMaxLevel", 1.0)])) > 0.9);
    }

    #[test]
    fn a_disc_is_steel_not_its_dark_picture() {
        let disc = |amb: f32, dif: f32, spec: f32| Tone::disc(&with("EXT_disc", &[("ksAmbient", amb), ("ksDiffuse", dif), ("ksSpecular", spec)]), 1.0);
        let of = |t: Tone, v: u8| t.rgb([srgb_lin(v as f32 / 255.0); 3])[0];
        // nohesi_nissan_gtr_r35_vlct's: ring, hat, holes
        let gtr = disc(0.3, 0.3, 0.2);
        let (ring, hat, hole) = (of(gtr, 63), of(gtr, 23), of(gtr, 0));
        assert!((0.35..0.5).contains(&ring) && hat < 0.65 * ring && hole < 0.01, "{ring} {hat} {hole}");
        // nohesi_bmw_m3_f80's is a dark one, bmw_1m's as light as stock ones get
        let (f80, bmw) = (of(disc(0.3, 0.2, 0.1), 30), of(disc(0.2, 0.3, 0.5), 145));
        assert!((0.12..0.25).contains(&f80) && (0.5..=0.6).contains(&bmw), "{f80} {bmw}");
    }

    #[test]
    fn disc_names() {
        let h = Hints::default();
        // library cases: ks_ford_mustang_2015 (DISC_xx/geo_disc_LF), ks_audi_r18 (WHEEL_LF/ar18_inner_lf on "Brakes"),
        // ks_maserati_250f (drum on EXT_Brake under WHEEL_xx, its rim node RIM_LF_brake on EXT_Rim)
        assert!(disc_like(&mat("EXT_Disc", "ksPerPixelNM"), "geo_disc_LF"));
        assert_eq!(kind_of(&mat("Brakes", "ksPerPixelMultiMap"), "ar18_inner_lf", true, false, false, &h), Kind::Disc);
        assert_eq!(kind_of(&mat("EXT_Brake__brake_D", "ksPerPixelNM_UVMult"), "RIM_LF_brake_SUB0", true, false, false, &h), Kind::Disc);
        assert_eq!(kind_of(&mat("EXT_Rim__Rim_D_png", "ksPerPixelNM_UVMult"), "RIM_LF_brake_SUB1", true, false, false, &h), Kind::Rim);
        // a tyre stays a tyre; a body-level brake-named part is not a disc by itself
        assert_eq!(kind_of(&mat("tyre_brake", "ksTyres"), "TYRE_LF", true, false, false, &h), Kind::Tyre);
        assert_eq!(kind_of(&mat("rim", "ksPerPixelMultiMap"), "gb_65_wheel_wheel_tire_rr_SUB8", true, false, false, &h), Kind::Rim);
        assert_eq!(kind_of(&mat("TIRE", "ksPerPixelNM"), "gb_65_wheel_wheel_tire_rr_SUB0", true, false, false, &h), Kind::Tyre);
        assert_eq!(kind_of(&mat("EXT_Wheel", "ksPerPixel"), "GEO_Tire_FL", true, false, false, &h), Kind::Tyre);
        assert_eq!(kind_of(&mat("quattro_brakes", "ksCarPaintSimple"), "CALIPER_LF_MESH", false, false, false, &h), Kind::Generic);
        // a baked-livery body on a plain shader: only when nothing is car paint
        let mats = vec![mat("redbull_paint", "ksPerPixelMultiMap"), mat("redbull_carbon1", "ksPerPixelMultiMap"),
                        mat("redbull_decals", "ksPerPixelMultiMap"), mat("interior_body", "ksPerPixelMultiMap")];
        let mut h2 = Hints::default();
        h2.paint = paint_fallback(&mats, &h2);
        assert_eq!(h2.paint.iter().cloned().collect::<Vec<_>>(), vec!["redbull_paint".to_string()]);
        assert_eq!(kind_of(&mats[0], "body_sub0", false, false, false, &h2), Kind::Paint);
        assert_eq!(kind_of(&mats[0], "body_sub0", false, false, true, &h2), Kind::Generic);
        // no name says it: the material on the detail texture the skins replace
        let on = |n: &str, d: &str| Material { textures: vec![("txDetail".into(), d.into())], ..mat(n, "ksPerPixelMultiMap") };
        let traffic = vec![on("Black", "NULL.dds"), on("08 - Default", "Metal_Detail.dds")];
        let ht = Hints { skin_textures: ["metal_detail.dds".to_string()].into_iter().collect(), ..Default::default() };
        assert_eq!(paint_fallback(&traffic, &ht).into_iter().collect::<Vec<_>>(), ["08 - default"]);
        let with_paint = vec![mat("redbull_paint", "ksPerPixelMultiMap"), mat("body", "ksPerPixelMultiMap_damage_dirt")];
        assert!(paint_fallback(&with_paint, &h).is_empty());
        // damage-shader carbon / plastic beside the real paint is not paint;
        // a car whose only damage material has no paint-like name keeps it
        let gt86 = vec![mat("Body", "ksPerPixelMultiMap_damage_dirt"), mat("Dark_Plastic", "ksPerPixelMultiMap_damage_dirt")];
        let mut h3 = Hints::default();
        h3.damage_not_paint = damage_not_paint(&gt86, &h3);
        assert_eq!(kind_of(&gt86[0], "body", false, false, false, &h3), Kind::Paint);
        assert_eq!(kind_of(&gt86[1], "bumper", false, false, false, &h3), Kind::Generic);
        let only = vec![mat("LIVREA", "ksPerPixelMultiMap_damage_dirt")];
        assert!(damage_not_paint(&only, &h3).is_empty());
    }

    #[test]
    fn blend_variable_sets_the_pipeline_state() {
        // stock: variable 2 / 4 <-> f2 1 (alpha to coverage), 1 <-> f2 2
        assert_eq!((blend_state(2.0), blend_state(4.0), blend_state(1.0), blend_state(0.0)), (Some(1), Some(1), Some(2), None));
        let mut m = Msg::default();
        set_prop(&mut m, "blendMode", &[2.0]);
        sync_blend(&mut m);
        assert_eq!((m.varint(2), m.f32(9), m.f32(10)), (Some(1), Some(2.0), Some(0.2)));
        set_prop(&mut m, "blendMode", &[1.0]);
        sync_blend(&mut m);
        assert_eq!(m.varint(2), Some(2));
        let mut opaque = Msg::default();
        set_prop(&mut opaque, "blendMode", &[0.0]);
        sync_blend(&mut opaque);
        assert_eq!(opaque.varint(2), None);
    }

    #[test]
    fn wear_maps_repack_the_ac1_channels() {
        // AC1 damage mask r left, g rear, b right, a front
        let c = [10, 20, 30, 40];
        assert_eq!(wear_px(Wear::Areas, c), [10, 20, 30, 255]);
        assert_eq!(wear_px(Wear::Front, c), [40, 40, 40, 255]);
        // dust amount -> dust (r), scratches -> scratches (b)
        assert_eq!(wear_px(Wear::Dirt, c), [40, 0, 0, 255]);
        assert_eq!(wear_px(Wear::Damage, c), [0, 0, 40, 255]);
        let mut paint = Msg::default();
        for n in WEAR_SLOTS {
            set_slot(&mut paint, n, &format!("x\\{n}.texture"));
        }
        let mut donor = Msg::default();
        for n in WEAR_SLOTS {
            set_slot(&mut donor, n, "abarth.texture");
        }
        copy_wear(&mut donor, Some(&paint));
        assert_eq!(crate::io::material::get_slot(&donor, "Dirt_Map").as_deref(), Some("x\\Dirt_Map.texture"));
        copy_wear(&mut donor, None);
        assert_eq!(crate::io::material::get_slot(&donor, "Damage_AreaMap"), None);
    }

    #[test]
    fn simple_paint_shader_windows_are_glass() {
        let h = Hints::default();
        let mut w = mat("EXT_glass_windows", "ksCarPaintSimple");
        w.blend_mode = 1;
        assert_eq!(kind_of(&w, "windows", false, false, false, &h), Kind::Glass);
        let mut lens = mat("EXT_headlight_glass", "ksCarPaintSimple");
        lens.blend_mode = 1;
        assert_eq!(kind_of(&lens, "lights", false, false, false, &h), Kind::LampGlass);
        // a window sharing a lamp-lens material keeps being a window
        let mut shared = mat("EXT_Glass_light_EXT", "ksPerPixelNM");
        shared.blend_mode = 1;
        assert_eq!(kind_of(&shared, "GEO_Rear_Glass", false, false, false, &h), Kind::Glass);
        assert_eq!(kind_of(&shared, "GEO_Front_Bumper_Glass", false, false, false, &h), Kind::LampGlass);
        // not the rim blur on that shader, nor decals printed on glass
        let mut blur = mat("EXT_Rim_blur__rim_blur_D", "ksCarPaintSimple");
        blur.blend_mode = 1;
        assert_eq!(kind_of(&blur, "rim_blur_glass", false, false, false, &h), Kind::Generic);
        let mut dec = mat("INT_decals_glass", "ksCarPaintSimple");
        dec.blend_mode = 1;
        assert_eq!(kind_of(&dec, "decals", false, false, true, &h), Kind::Generic);
        // opaque: not glass
        assert_eq!(kind_of(&mat("EXT_glass", "ksCarPaintSimple"), "x", false, false, false, &h), Kind::Generic);
        // colour kept where AC1 shows one
        assert!(coloured_glass([0.51, 0.47, 0.10, 0.43]));
        assert!(coloured_glass([0.43, 0.01, 0.0, 0.84]));
        assert!(!coloured_glass([0.76, 0.69, 0.65, 0.21]));
        assert!(!coloured_glass([0.0, 0.21, 0.09, 0.14]));
        // a lamp's: red and amber, not ks_lotus_72d's yellow screen or an
        // atlas with a red corner (ks_bmw_m4)
        assert!(lens_colour([0.44, 0.0, 0.0, 0.73]) && lens_colour([1.0, 0.565, 0.0, 1.0]));
        assert!(!lens_colour([0.51, 0.47, 0.10, 0.43]) && !lens_colour([0.37, 0.12, 0.14, 0.51]) && !lens_colour([0.7, 0.7, 0.7, 0.5]));
        let red = Material { blend_mode: 1, ..mat("EXT_GLASS_RED", "smGlass") };
        let lenses = Hints { lenses: ["ext_glass_red".to_string()].into_iter().collect(), ..Default::default() };
        assert_eq!(kind_of(&red, "Plane.057", false, false, false, &h), Kind::Glass);
        assert_eq!(kind_of(&red, "Plane.057", false, false, false, &lenses), Kind::LampGlass);
        assert_eq!(kind_of(&red, "rear_window", false, false, false, &lenses), Kind::Glass);
    }

    #[test]
    fn surface_classes() {
        let m = |n: &str| mat(n, "ksPerPixel");
        let gen = |x: &Material| surface_of(x, Kind::Generic, None);
        assert_eq!(gen(&m("INT_Leather_Seats")), Some(Surface::Leather));
        assert_eq!(gen(&m("steering_alcantara")), Some(Surface::Alcantara));
        assert_eq!(gen(&m("EXT_Carbon_leather")), Some(Surface::Carbon));
        assert_eq!(gen(&m("INT_carpet")), Some(Surface::Carpet));
        assert_eq!(gen(&m("seat_fabric")), Some(Surface::Fabric));
        assert_eq!(gen(&m("door_rubber")), Some(Surface::Rubber));
        assert_eq!(gen(&m("INT_ALU_brushed")), Some(Surface::Brushed));
        assert_eq!(gen(&m("EXT_chrome")), Some(Surface::Metal));
        assert_eq!(gen(&m("exhaust_tip")), Some(Surface::Metal));
        assert_eq!(gen(&m("INT_plastic_black")), Some(Surface::Plastic));
        // "metallic", "value", "cfg" are no class
        assert_eq!(gen(&m("EXT_metallic_paint_trim")), None);
        assert_eq!(gen(&m("INT_value_cfg")), None);
        // the texture names when the name says nothing
        let mut t = m("Material_12");
        t.textures = vec![("txDiffuse".into(), "int_leather_d.dds".into())];
        assert_eq!(gen(&t), Some(Surface::Leather));
        // AC1's metal_detail.dds names nothing, cabin paint is paint, and
        // a detail map that is switched off does not count
        let multi = |n: &str, d: &str, on: f32| {
            let mut t = mat(n, "ksPerPixelMultiMap");
            t.textures = vec![("txDetail".into(), d.into())];
            t.props.push(("useDetail".into(), crate::ac1::kn5::Prop { value: on, v2: [0.0; 2], v3: [0.0; 3], v4: [0.0; 4] }));
            t
        };
        assert_eq!(gen(&multi("Material #3474", "Metal_Detail.dds", 1.0)), None);
        assert_eq!(gen(&multi("INT_METAL_Carpaint", "metal_detail.dds", 1.0)), Some(Surface::Paint));
        assert_eq!(gen(&multi("Material_7", "fabric_detail.dds", 1.0)), Some(Surface::Fabric));
        assert_eq!(gen(&multi("Material_7", "fabric_detail.dds", 0.0)), None);
        // a CSP template's class wins over the name
        let mut c = m("INT_leather_dash");
        c.props.push((SURFACE_PROP.into(), crate::ac1::kn5::Prop { value: Surface::Carbon.code() as f32, v2: [0.0; 2], v3: [0.0; 3], v4: [0.0; 4] }));
        assert_eq!(gen(&c), Some(Surface::Carbon));
        assert_eq!(Surface::of_csp_template("Material_LeatherPoked_v2"), Some(Surface::Leather));
        assert_eq!(Surface::of_csp_template("Material_Aluminium_v2"), Some(Surface::Metal));
        assert_eq!(Surface::of_csp_template("Material_InteriorPBRDetail"), None);
        for s in Surface::ALL {
            assert_eq!(Surface::from_code(s.code() as f32), Some(s));
        }
        assert_eq!(Surface::from_code(0.0), None);
        // by kind: paint, the rim (not its blur), never glass / mirrors
        assert_eq!(surface_of(&m("x"), Kind::Paint, None), Some(Surface::Paint));
        assert_eq!(surface_of(&m("x"), Kind::Rim, Some(RimSlot::Rim)), Some(Surface::Rim));
        assert_eq!(surface_of(&m("x"), Kind::RimBlur, Some(RimSlot::BlurStatic)), None);
        assert_eq!(surface_of(&m("leather"), Kind::Mirror, None), None);
        assert_eq!(surface_of(&m("carbon"), Kind::Glass, None), None);
    }

    #[test]
    fn recipes_reference_shared_game_textures_only() {
        let all = recipe_textures();
        assert!(all.len() >= 14);
        for p in all {
            assert!(p.starts_with("content\\cars\\common_assets\\textures\\") && p.ends_with(".texture"), "{p}");
        }
        // stock: no orange peel on the base normal, no scuff on paint
        let (pm, ps) = recipe(Surface::Paint);
        assert!(pm.is_some_and(|m| m.normal.0.is_empty() && m.coat.0.contains("orange_peel")) && ps.is_none());
    }

    /// A tiled part keeps the stock repeats per metre, an atlas the stock scale.
    #[test]
    fn micro_scale_follows_the_uvs() {
        use crate::io::material::get_prop;
        let mut s = layered();
        finish_layers(&mut s, Surface::Leather, true, 8.57);
        let uv = get_prop(&s, "Green_UVscale", 2).unwrap()[0];
        assert!((uv * 8.57 - 35.0 * 0.17).abs() < 1e-3, "{uv}");
        assert!((get_prop(&s, "Scuff_UVscale", 2).unwrap()[0] - 0.17 / 8.57).abs() < 1e-5);
        assert_eq!(uv_fit(Surface::Leather, 0.12), 1.0);
        assert_eq!(uv_fit(Surface::Metal, 0.0), 1.0);
    }

    /// A template listing the Green / Scuff / splat variables and slots.
    fn layered() -> Msg {
        let mut s = Msg::default();
        for n in ["Green_Enable", "GreenOverrideCombine_Normal", "GreenOverrideCombine_ClearCoatNormal", "GreenOverrideCombine_AdditiveRoughness",
            "GreenOverrideMultiply_AmbientOcclusion", "GreenOverrideReplace_BaseColor", "GreenOverrideReplace_Anisotropy", "Green_HasNormalMap",
            "Green_HasAmbientOcclusionMap", "Green_HasRoughnessMap", "Green_HasClearCoatNormalMap", "Green_HasAnisotropyMap", "Green_NormalScale",
            "Green_AmbientOcclusion", "Green_Roughness", "Green_ClearCoatNormalScale", "Green_CustomClearCoatNormalUV", "Green_UVscale",
            "Green_UVscaleClearCoatNormal", "Splatmap_UseConstant", "Splatmap_Constant", "Scuff_Enable", "Scuff_UVscale",
            "Scuff_GlobalRoughnessIntensity", "Scuff_GlobalIntensity"] {
            set_prop(&mut s, n, &[0.0]);
        }
        for n in ["Green_NormalMap", "Green_AmbientOcclusionMap", "Green_RoughnessMap", "Green_ClearCoatNormalMap", "Green_AnisotropyMap", "Scuff_Map", "SpatMap"] {
            set_slot(&mut s, n, "");
        }
        s
    }

    #[test]
    fn finish_layers_as_stock() {
        use crate::io::material::{get_prop, get_slot};
        let g = |s: &Msg, n: &str| get_prop(s, n, 1).unwrap()[0];
        // leather: the grain on Green (normal, AO, roughness, coat normal), the noise scuff
        let mut s = layered();
        set_prop(&mut s, "Splatmap_UseConstant", &[1.0]);
        set_prop(&mut s, "Splatmap_Constant", &[0.0, 0.0, 1.0, 0.0]);
        finish_layers(&mut s, Surface::Leather, true, 0.0);
        assert_eq!(g(&s, "Green_Enable"), 1.0);
        assert!(get_slot(&s, "Green_NormalMap").unwrap().ends_with("Detail_Leather_Fine_NM.texture"));
        assert!(get_slot(&s, "Green_RoughnessMap").unwrap().ends_with("Detail_Leather_Fine_R.texture"));
        assert_eq!((g(&s, "GreenOverrideCombine_Normal"), g(&s, "GreenOverrideMultiply_AmbientOcclusion"), g(&s, "GreenOverrideCombine_AdditiveRoughness")), (1.0, 1.0, 1.0));
        assert_eq!((g(&s, "GreenOverrideReplace_BaseColor"), g(&s, "GreenOverrideReplace_Anisotropy")), (0.0, 0.0));
        assert_eq!(get_prop(&s, "Green_UVscale", 2).unwrap(), vec![35.0, 35.0]);
        // the AC1 detail's Blue weight stays
        assert_eq!(get_prop(&s, "Splatmap_Constant", 4).unwrap(), vec![0.0, 1.0, 1.0, 0.0]);
        assert_eq!(g(&s, "Scuff_Enable"), 1.0);
        assert!(get_slot(&s, "Scuff_Map").unwrap().ends_with("detail_noise_R.texture"));
        // paint: orange peel only, as clear-coat normal on its own UV; no scuff
        let mut p = layered();
        finish_layers(&mut p, Surface::Paint, true, 0.0);
        assert_eq!((g(&p, "Green_HasNormalMap"), g(&p, "Green_HasClearCoatNormalMap"), g(&p, "GreenOverrideCombine_Normal")), (0.0, 1.0, 0.0));
        assert_eq!((g(&p, "Green_CustomClearCoatNormalUV"), g(&p, "Green_ClearCoatNormalScale")), (1.0, 0.02));
        assert_eq!(get_prop(&p, "Splatmap_Constant", 4).unwrap(), vec![0.0, 1.0, 0.0, 0.0]);
        assert_eq!(g(&p, "Splatmap_UseConstant"), 1.0);
        assert_eq!(g(&p, "Scuff_Enable"), 0.0);
        // paint with an AC1 detail: the same peel on Base; a coat normal of its
        // own stays, and leather's grain is no ripple
        let mut q = layered();
        for n in ["Base_HasClearCoatNormalMap", "Base_ClearCoatNormalScale", "Base_CustomClearCoatNormalUV", "Base_UVscaleClearCoatNormal"] {
            set_prop(&mut q, n, &[0.0]);
        }
        set_slot(&mut q, "Base_ClearCoatNormalMap", "");
        coat_ripple(&mut q, Surface::Paint, 0.0);
        assert!(get_slot(&q, "Base_ClearCoatNormalMap").unwrap().ends_with("orange_peel_NM.texture"));
        assert_eq!((g(&q, "Base_HasClearCoatNormalMap"), g(&q, "Base_ClearCoatNormalScale"), g(&q, "Base_CustomClearCoatNormalUV")), (1.0, 0.02, 1.0));
        assert_eq!(get_prop(&q, "Base_UVscaleClearCoatNormal", 2).unwrap(), vec![30.0, 30.0]);
        let mut own = layered();
        set_slot(&mut own, "Base_ClearCoatNormalMap", "own_NM.texture");
        coat_ripple(&mut own, Surface::Paint, 0.0);
        assert_eq!(get_slot(&own, "Base_ClearCoatNormalMap").unwrap(), "own_NM.texture");
        let mut le = layered();
        set_slot(&mut le, "Base_ClearCoatNormalMap", "");
        coat_ripple(&mut le, Surface::Leather, 0.0);
        assert_eq!(get_slot(&le, "Base_ClearCoatNormalMap").unwrap_or_default(), "");
        // an AC1 detail present: no micro layer, the scuff still
        let mut d = layered();
        finish_layers(&mut d, Surface::Carbon, false, 0.0);
        assert_eq!(g(&d, "Green_Enable"), 0.0);
        assert!(get_slot(&d, "Green_NormalMap").is_none());
        assert!(get_slot(&d, "Scuff_Map").unwrap().ends_with("T_Scuffed_R.texture"));
        // a template without the layers is left alone
        let mut bare = Msg::default();
        set_prop(&mut bare, "Base_Roughness", &[0.4]);
        finish_layers(&mut bare, Surface::Leather, true, 0.0);
        assert!(get_prop(&bare, "Green_Enable", 1).is_none() && get_slot(&bare, "Scuff_Map").is_none());
    }
}
