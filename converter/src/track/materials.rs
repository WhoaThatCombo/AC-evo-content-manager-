//! Track materials: every AC1 material a drawn mesh uses becomes a copy of
//! a stock template of the right shader, patched in place (look.rs decides
//! which; textures.rs makes the images).
//!
//! Templates (read from the game's content.kspkg; a built-in copy of the
//! fields we set when it cannot be read):
//!
//! | look | shader | template |
//! |---|---|---|
//! | opaque, alpha-tested, blended, decal, emissive | DefaultMaterial | `common_assets\meshes\props\road_signs\common\materials\276.material` (Basecolor + Modulation_BaseColor, Emissive*, cullMode) |
//! | AC1 multilayer | DynamicTrackMultilayer | `brands_hatch\materials\curb-grass.material` (Base / Red / Green / Blue, Splatmap_*, Detail_*) |
//! | tarmac (road, pit) | DynamicTrackMultilayer | the same template: the AC1 road texture on Base, an unused Blue layer dark (the shader adds rubber to Blue); not DynamicTrack, which reads no albedo map of a material (see build_all) |
//! | flashing CSP lamp | Particle | `common_assets\meshes\props\airplanes\small_plane\navigation_lights.material` (Flipbook_*) |
//! | AC1 semaphore lamp | Semaphore | `common_assets\materials\starting_lights.material` |
//!
//! Rules (requirement track-textures-materials):
//! - only variables the template already has are set; every slot is
//!   cleared first, then ours are filled, so nothing points at another
//!   track's files;
//! - the template's parent / override bookkeeping (f20..f22) and render
//!   state are dropped; ours is set from the AC1 material: MaterialData
//!   f2 blendMode (1 alpha to coverage for AC1 alpha-tested, as stock
//!   `brands_hatch\grass-brd` / `treeline`; 2 alpha blend), f6 cullMode
//!   (2 = none, with the `cullMode` variable the shader flips back-face
//!   normals by, both as stock two-sided materials carry them), f9 / f10
//!   alpha-to-coverage scale / cutoff (1.2 / 0.1, the most common stock
//!   pair), f18 renderOrder -5 for decals (stock decals -2..-20);
//! - two-sided clones (`<name>_2s`) for merged back-to-back sheets and for
//!   alpha-tested cards; variants `<name>_v<n>` for CSP emissive / blink and
//!   start lights.

use anyhow::Result;
use crate::det::{HashMap, HashSet};
use std::path::Path;

use super::look::{Looks, Shade, Variant};
use super::scan::Scan;
use super::textures::{Job, Kind, MultiBake, Src, Textures};
use crate::io::material::{get_prop, set_prop, set_slot};
use crate::io::pb::{Msg, Val};

pub const T_DEFAULT: &str = "content\\tracks\\common_assets\\meshes\\props\\road_signs\\common\\materials\\276.material";
pub const T_MULTI: &str = "content\\tracks\\brands_hatch\\materials\\curb-grass.material";
pub const T_PARTICLE: &str = "content\\tracks\\common_assets\\meshes\\props\\airplanes\\small_plane\\navigation_lights.material";
pub const T_SEMAPHORE: &str = "content\\tracks\\common_assets\\materials\\starting_lights.material";

const T_LEAVES: &str = "content\\tracks\\common_assets\\meshes\\vegetation\\big\\trees\\beech_8\\d\\beech8d_mat.material";

pub struct Templates {
    pub default: Msg,
    pub multi: Msg,
    pub particle: Msg,
    pub semaphore: Msg,
    /// a stock tree's leaves (shader Subsurface); none without the archive
    pub leaves: Option<Msg>,
    /// templates that came from the built-in fallback
    pub builtin: Vec<&'static str>,
}

fn builtin(shader: &str, vars: &[&str]) -> Msg {
    let mut m = Msg::default();
    m.set_str(1, shader);
    for v in vars {
        set_prop(&mut m, v, &[0.0]);
    }
    m
}

const LAYER_VARS: [&str; 14] = ["Enable", "HasBaseColorMap", "Basecolor", "Triplanar", "WorldAlign", "TriplanarScale", "UVscale", "HasNormalMap", "HasRoughnessMap",
    "HasAmbientOcclusionMap", "Roughness", "AmbientOcclusion", "Reflectance", "Metalness"];

fn builtin_layered(shader: &str) -> Msg {
    let mut vars: Vec<String> = ["Base_HasBaseColorMap", "Base_Basecolor", "Modulation_BaseBaseColor", "Base_UVscale", "Base_Roughness", "Base_HasNormalMap",
        "Splatmap_UseConstant", "Splatmap_Constant", "Splatmap_MultiplyBaseColor", "Splatmap_DisableRestrictBlendToTwoLayers", "Detail_Enable", "Detail_BaseColor",
        "Detail_BaseColorMultiplier", "Vertex_UseVertexAmbientOcclusion", "HasBaseColorMap"].iter().map(|s| s.to_string()).collect();
    for l in ["Red", "Green", "Blue"] {
        for v in LAYER_VARS {
            vars.push(format!("{l}_{v}"));
        }
        vars.push(format!("Modulation_{l}BaseColor"));
    }
    let mut m = builtin(shader, &vars.iter().map(|s| s.as_str()).collect::<Vec<_>>());
    for s in ["txDiffuse", "Base_BaseColorMap", "Base_NormalMap", "SpatMap", "Red_BaseColorMap", "Green_BaseColorMap", "Blue_BaseColorMap"] {
        set_slot(&mut m, s, "");
    }
    m
}

impl Templates {
    pub fn load(pkg: Option<&crate::io::kspkg::Pkg>) -> Templates {
        let mut builtin_used = Vec::new();
        let mut read = |path: &'static str, shader: &str| -> Option<Msg> {
            let m = pkg.and_then(|p| p.find(path).and_then(|e| p.read(e).ok())).and_then(|b| Msg::parse(&b).ok()).filter(|m| m.str(1).as_deref() == Some(shader));
            if m.is_none() {
                builtin_used.push(path);
            }
            m
        };
        let default = read(T_DEFAULT, "DefaultMaterial").unwrap_or_else(|| {
            let mut m = builtin("DefaultMaterial", &["HasBaseColorMap", "Basecolor", "Modulation_BaseColor", "HasNormalMap", "NormalScale", "HasRoughnessMap", "Roughness",
                "Modulation_Roughness", "Metalness", "HasMetalnessMap", "Reflectance", "AmbientOcclusion", "HasAmbientOcclusionMap", "HasEmissiveMap", "EmissiveColor",
                "EmissiveIntensity", "Modulation_Emissive", "cullMode", "UVscale"]);
            for s in ["txDiffuse", "NormalMap", "RoughnessMap", "MetalnessMap", "AmbientOcclusionMap", "EmissiveMap"] {
                set_slot(&mut m, s, "");
            }
            m
        });
        let multi = read(T_MULTI, "DynamicTrackMultilayer").unwrap_or_else(|| builtin_layered("DynamicTrackMultilayer"));
        let particle = read(T_PARTICLE, "Particle").unwrap_or_else(|| {
            let mut m = builtin("Particle", &["HasBaseColorMap", "Flipbook_Enable", "Flipbook_Columns", "Flipbook_Rows", "Flipbook_Duration", "Emissive_Intensity", "Emissive_UseBaseColorAsEmissive"]);
            set_slot(&mut m, "txDiffuse", "");
            m
        });
        let semaphore = read(T_SEMAPHORE, "Semaphore").unwrap_or_else(|| {
            let mut m = builtin("Semaphore", &["HasBaseColorMap", "HasEmissiveMap"]);
            for s in ["txDiffuse", "EmissiveMap", "Base_EmissiveMap", "Base_BaseColorMap"] {
                set_slot(&mut m, s, "");
            }
            m.set_varint(2, 2);
            m
        });
        // (not in the list: only the map builder uses it, and does without)
        let leaves = pkg.and_then(|p| p.find(T_LEAVES).and_then(|e| p.read(e).ok())).and_then(|b| Msg::parse(&b).ok()).filter(|m| m.str(1).as_deref() == Some("Subsurface"));
        Templates { default, multi, particle, semaphore, leaves, builtin: builtin_used }
    }
}

/// A file-system-safe, lower-case name.
pub fn safe(s: &str) -> String {
    let mut o: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c.to_ascii_lowercase() } else { '_' }).collect();
    o.truncate(80);
    if o.is_empty() { "x".into() } else { o }
}

/// Is the AC1 material drawn with transparency (alpha test or blend)?
pub fn transparent(scan: &Scan, g: usize) -> bool {
    let m = scan.material(g);
    m.alpha_tested || m.blend_mode != 0
}

/// One material written.
#[derive(Clone, Debug)]
pub struct Written {
    /// archive path of the .material
    pub path: String,
    pub two_sided: bool,
    pub shader: String,
}

pub struct Materials {
    /// (global AC1 material, two-sided, variant) -> written material
    pub by_key: HashMap<(usize, bool, u16), Written>,
    pub textures: usize,
    pub texture_mb: f64,
    pub notes: Vec<String>,
    /// materials per EVO shader
    pub shaders: HashMap<String, usize>,
    /// (material stem, shader, class, estimated mean linear albedo)
    pub albedo: Vec<(String, String, &'static str, [f32; 3])>,
}

pub(crate) fn has(m: &Msg, name: &str) -> bool {
    get_prop(m, name, 1).is_some()
}

/// Set a variable only if the template has it.
pub(crate) fn var(m: &mut Msg, name: &str, v: &[f32]) {
    if has(m, name) {
        set_prop(m, name, v);
    }
}

/// Every texture slot name of a material.
fn slots(m: &Msg) -> Vec<String> {
    m.fields.iter().filter(|f| f.num == 5).filter_map(|f| match &f.val {
        Val::Bytes(b) => Msg::parse(b).ok().and_then(|s| s.str(1)),
        Val::Msg(s) => s.str(1),
        _ => None,
    }).collect()
}

pub(crate) fn slot(m: &mut Msg, name: &str, path: &str) {
    if slots(m).iter().any(|s| s == name) {
        set_slot(m, name, path);
    }
}

/// The template with every slot cleared and its parent / render state dropped.
pub(crate) fn base_of(tpl: &Msg) -> Msg {
    let mut m = Msg::default();
    for f in &tpl.fields {
        if matches!(f.num, 1 | 4 | 5) {
            m.fields.push(f.clone());
        }
    }
    for s in slots(&m) {
        set_slot(&mut m, &s, "");
    }
    m
}

/// Planned slot textures of one material (paths; filled after encoding).
#[derive(Default, Clone)]
struct Planned {
    albedo: Option<String>,
    normal: Option<String>,
    rough: Option<String>,
    emissive: Option<String>,
    splat: Option<String>,
    layers: Vec<(usize, String, f32)>,
    detail_mult: f32,
    /// mask channel means of the layers (for the albedo estimate)
    layer_weight: Vec<f32>,
    /// layers mapped by uv0 x mult instead of world xz
    uv_layers: bool,
}

fn layer_name(i: usize) -> &'static str {
    ["Red", "Green", "Blue"][i]
}

/// AC1 normal map of a material, when its shader reads one.
fn normal_tex(scan: &Scan, g: usize) -> Option<usize> {
    let sh = scan.material(g).shader.to_ascii_lowercase();
    (sh.contains("nm") || sh.contains("multimap")).then(|| scan.material_texture(g, "txNormal")).flatten()
}

/// A lawn, by the ground it is and by its name: grey gravel on a GRASS surface
/// is none. One that is only drawn, over a hidden collision mesh (New Jersey),
/// has no ground kind: its name tells.
fn lawn(c: &super::classes::MatClass, material: &str, texture: &str) -> bool {
    let n = format!("{material} {texture}").to_uppercase();
    (c.kind == Some(super::classes::Kind::Grass) || c.kind.is_none() && c.grassy) && ["GRAS", "ERBA", "LAWN", "MEADOW"].iter().any(|w| n.contains(w)) && !["SAND", "GRAVEL", "GRVL", "DIRT", "SNOW", "STONE", "ROCK"].iter().any(|w| n.contains(w))
}

/// Plan the textures of one material.
fn plan_textures(scan: &Scan, id: &str, looks: &Looks, tx: &mut Textures, g: usize, v: &Variant, lift: f32) -> Planned {
    let mat = scan.material(g);
    let gain = looks.gain[g] * lift;
    let alpha = super::materials::transparent(scan, g);
    let mut p = Planned { detail_mult: 1.0, ..Default::default() };
    let diffuse = scan.material_texture(g, "txDiffuse");
    let name = |t: usize| scan.textures[t].name.clone();
    if v.blink.is_some() {
        if let Some(t) = diffuse {
            p.albedo = Some(tx.want(scan, id, Job { src: Src::Flipbook { tex: t }, kind: Kind::Flipbook, gain: 1.0, name: name(t) }));
        }
        return p;
    }
    let shade = if v.emissive.is_some() || v.start_light.is_some() { &Shade::Plain } else { &looks.shade[g] };
    let layered = matches!(shade, Shade::Layered(_) | Shade::Road(Some(_)));
    let multi = match shade {
        Shade::Layered(m) | Shade::Road(Some(m)) | Shade::Baked(m) => Some(m),
        _ => None,
    };
    match multi {
        Some(ml) => {
            // the detail means: kept layers' averages, baked channels' colour
            // (a detail with mult 0 samples its first texel in AC1). Every
            // layer is written normalised to a mean of LAYER_MEAN (stock
            // layer maps are made to be multiplied: Detail_BaseColorMultiplier
            // 2.5 / 3 on most stock DynamicTrack materials), the Detail
            // multiplier is 1 / LAYER_MEAN, and the brightness - txDiffuse x
            // magicMult x the layers' level - goes into the Base map
            let mults = ["multR", "multG", "multB", "multA"].map(|k| mat.prop(k).map(|p| if p.value != 0.0 { p.value } else { p.v2[0] }).unwrap_or(0.0));
            let lum = |c: &[f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            let kept: Vec<(usize, [f32; 3], f32, f32)> = ml.layers.iter().map(|&(c, t, _)| {
                let m = tx.mean(scan, t, false);
                let k = (LAYER_MEAN / lum(&m).max(1e-3)).min(LAYER_GAIN_MAX);
                (c, m, (lum(&m) * k).min(1.0), k)
            }).collect();
            let baked: Vec<(usize, [f32; 3])> = ml.baked.iter().map(|&(c, t)| (c, t.map(|t| tx.mean(scan, t, mults.get(c).copied().unwrap_or(1.0) == 0.0)).unwrap_or([0.0; 3]))).collect();
            let mm = ml.mask.map(|t| tx.mask_mean(scan, t)).unwrap_or([1.0, 0.0, 0.0, 0.0]);
            let bake = MultiBake { diffuse: ml.diffuse, mask: ml.mask, kept: kept.iter().map(|x| (x.0, x.1, x.2)).collect(), baked, magic: ml.magic,
                detail_mult: 1.0 / LAYER_MEAN, remainder: ml.remainder };
            let nm = ml.diffuse.map(name).unwrap_or_else(|| format!("{}_base", scan.materials[g].name));
            p.albedo = Some(tx.want(scan, id, Job { src: Src::Multi(Box::new(bake)), kind: Kind::Albedo { alpha: false }, gain, name: format!("{nm}_ml") }));
            if !ml.layers.is_empty() {
                if let Some(mask) = ml.mask {
                    let chans: Vec<usize> = ml.layers.iter().map(|x| x.0).collect();
                    p.splat = Some(tx.want(scan, id, Job { src: Src::Splat { mask, chans }, kind: Kind::Splat, gain: 1.0, name: name(mask) }));
                }
                for (i, (&(c, t, mult), kx)) in ml.layers.iter().zip(&kept).enumerate() {
                    p.layers.push((i, tx.want(scan, id, Job { src: Src::Ac1(t), kind: Kind::Layer, gain: kx.3, name: name(t) }), mult));
                    p.layer_weight.push(if c == 4 { 1.0 - mm[3] } else { mm[c] });
                }
                p.uv_layers = ml.uv;
                p.detail_mult = 1.0 / LAYER_MEAN;
            }
        }
        None => {
            if let Some(t) = diffuse {
                let cut = scan.material_texture(g, super::look::cutout_slot(&scan.material(g).shader));
                let src = match cut {
                    Some(c) if alpha && c != t => Src::AlphaOf { color: t, alpha: c },
                    _ if !alpha && lawn(&looks.class[g], &mat.name, &scan.textures[t].name) && super::textures::colourless(tx.mean(scan, t, false)) => Src::GreyGrass(t),
                    _ => Src::Ac1(t),
                };
                p.albedo = Some(tx.want(scan, id, Job { src, kind: Kind::Albedo { alpha }, gain, name: name(t) }));
            }
        }
    }
    if let Some(t) = normal_tex(scan, g).filter(|_| !layered) {
        p.normal = Some(tx.want(scan, id, Job { src: Src::Ac1(t), kind: Kind::Normal, gain: 1.0, name: name(t) }));
    }
    if !layered && mat.shader.to_ascii_lowercase().contains("multimap") {
        if let Some(t) = scan.material_texture(g, "txMaps") {
            let spec = mat.prop("ksSpecular").map(|p| p.value).unwrap_or(0.1);
            let exp = mat.prop("ksSpecularEXP").map(|p| p.value).unwrap_or(10.0);
            p.rough = Some(tx.want(scan, id, Job { src: Src::Rough { maps: t, spec, exp }, kind: Kind::Rough, gain: 1.0, name: name(t) }));
        }
    }
    if v.emissive.is_some() {
        // an AC1 emissive map when the shader has one, else the base colour
        p.emissive = match scan.material_texture(g, "txEmissive") {
            Some(t) => Some(tx.want(scan, id, Job { src: Src::Ac1(t), kind: Kind::Albedo { alpha: false }, gain: 1.0, name: name(t) })),
            None => p.albedo.clone(),
        };
    }
    p
}

fn set_render_state(m: &mut Msg, shade: &Shade, two: bool) {
    let two = two || matches!(shade, Shade::AlphaTest);
    match shade {
        Shade::AlphaTest => {
            m.set_varint(2, 1);
            m.set_f32(9, 1.2);
            m.set_f32(10, 0.1);
        }
        Shade::Blend => m.set_varint(2, 2),
        Shade::Decal => {
            m.set_varint(2, 2);
            m.set_varint(18, (-5i64) as u64);
        }
        _ => {}
    }
    if two {
        m.set_varint(6, 2);
        var(m, "cullMode", &[2.0]);
    }
    // the shader variable numbers the modes the other way round from the
    // MaterialData field: stock alpha-blended materials (f2 2: glass,
    // decals, manholes, fences) carry blendMode 1 and alpha-to-coverage
    // ones (f2 1: foliage, Subsurface trees) blendMode 2 (over the 5677
    // stock track materials: f2 2 with blendMode 1 457 times, with 2 only 8;
    // f2 1 with blendMode 2 353 times, with 1 twice; evoview reads the
    // variable so too). Copying f2 made every
    // AC1 blended decal a cutout (the Brands Hatch rubber groove drew as an
    // opaque black band) and every alpha-tested card a blend
    let v = match m.varint(2).unwrap_or(0) {
        1 => 2.0,
        2 => 1.0,
        x => x as f32,
    };
    var(m, "blendMode", &[v]);
}

fn ok(tx: &Textures, p: &Option<String>) -> Option<String> {
    p.as_ref().filter(|p| tx.ok(p)).cloned()
}

fn default_material(tpl: &Msg, tx: &Textures, p: &Planned, rough: f32, v: &Variant) -> Msg {
    let mut m = base_of(tpl);
    let albedo = ok(tx, &p.albedo);
    match &albedo {
        Some(a) => {
            slot(&mut m, "txDiffuse", a);
            var(&mut m, "HasBaseColorMap", &[1.0]);
            var(&mut m, "Basecolor", &[1.0, 1.0, 1.0, 1.0]);
            var(&mut m, "Modulation_BaseColor", &[0.0]);
        }
        None => {
            var(&mut m, "HasBaseColorMap", &[0.0]);
            var(&mut m, "Basecolor", &[0.5, 0.5, 0.5, 1.0]);
        }
    }
    let normal = ok(tx, &p.normal);
    if let Some(n) = &normal {
        slot(&mut m, "NormalMap", n);
    }
    var(&mut m, "HasNormalMap", &[normal.is_some() as u8 as f32]);
    var(&mut m, "NormalScale", &[1.0]);
    let rmap = ok(tx, &p.rough);
    if let Some(r) = &rmap {
        slot(&mut m, "RoughnessMap", r);
        var(&mut m, "Modulation_Roughness", &[0.0]);
    }
    var(&mut m, "HasRoughnessMap", &[rmap.is_some() as u8 as f32]);
    var(&mut m, "Roughness", &[rough]);
    for (k, x) in [("Metalness", 0.0), ("HasMetalnessMap", 0.0), ("HasAmbientOcclusionMap", 0.0), ("AmbientOcclusion", 1.0), ("Reflectance", 0.5),
        ("HasHeightMap", 0.0), ("HasReflectanceMap", 0.0), ("HasAnisotropyMap", 0.0), ("HasGlossMap", 0.0), ("LightWrap", 0.0)] {
        var(&mut m, k, &[x]);
    }
    let emis = ok(tx, &p.emissive);
    match (v.emissive, &emis) {
        (Some((col, int)), Some(e)) => {
            slot(&mut m, "EmissiveMap", e);
            var(&mut m, "HasEmissiveMap", &[1.0]);
            var(&mut m, "Modulation_Emissive", &[1.0]);
            var(&mut m, "EmissiveColor", &[col[0], col[1], col[2], 1.0]);
            var(&mut m, "EmissiveIntensity", &[int]);
        }
        _ => {
            var(&mut m, "HasEmissiveMap", &[0.0]);
            var(&mut m, "EmissiveIntensity", &[0.0]);
        }
    }
    m
}

fn layered_material(tpl: &Msg, tx: &Textures, p: &Planned, rough: f32) -> Msg {
    let mut m = base_of(tpl);
    let albedo = ok(tx, &p.albedo);
    if let Some(a) = &albedo {
        slot(&mut m, "Base_BaseColorMap", a);
        slot(&mut m, "txDiffuse", a);
    }
    let on = albedo.is_some() as u8 as f32;
    for (k, x) in [("Base_HasBaseColorMap", on), ("HasBaseColorMap", on), ("Modulation_BaseBaseColor", 1.0), ("Base_UVchannel", 0.0), ("Base_Triplanar", 0.0),
        ("Base_WorldAlign", 0.0), ("Base_RotateUV", 0.0), ("Base_UVcropU", 0.0), ("Base_UVcropV", 0.0), ("Base_HasRoughnessMap", 0.0), ("Base_Roughness", rough),
        ("Base_HasAmbientOcclusionMap", 0.0), ("Base_AmbientOcclusion", 1.0), ("Base_HasMetalnessMap", 0.0), ("Base_Metalness", 0.0), ("Base_HasEmissiveMap", 0.0),
        ("Base_HasHeightMap", 0.0), ("Base_HasOpacityMap", 0.0), ("Base_HasMap", 0.0), ("Base_ModulateBaseColor", 0.0), ("Base_ModulateRoughness", 0.0),
        ("Base_Reflectance", 0.5), ("Base_NormalScale", 1.0), ("Base_HasNormalMap", 0.0), ("Base_CustomNormalUV", 0.0), ("Base_CustomPbrUV", 0.0),
        ("HasNormalMap", 0.0), ("HasRoughnessMap", 0.0), ("HasAmbientOcclusionMap", 0.0), ("HasMetalnessMap", 0.0), ("HasGlossMap", 0.0), ("HasHeightMap", 0.0),
        ("HasReflectanceMap", 0.0), ("HasEmissiveMap", 0.0), ("Roughness", rough)] {
        var(&mut m, k, &[x]);
    }
    var(&mut m, "Base_Basecolor", &[1.0, 1.0, 1.0, 1.0]);
    var(&mut m, "Base_UVscale", &[1.0, 1.0]);
    var(&mut m, "Base_UVpan", &[0.0, 0.0]);
    // layers
    let splat = ok(tx, &p.splat);
    let mut any = false;
    for i in 0..3 {
        let l = layer_name(i);
        let layer = p.layers.iter().find(|x| x.0 == i).and_then(|x| tx.ok(&x.1).then(|| (x.1.clone(), x.2)));
        let on = layer.is_some() && splat.is_some();
        any |= on;
        if let (true, Some((path, mult))) = (on, &layer) {
            slot(&mut m, &format!("{l}_BaseColorMap"), path);
            if p.uv_layers {
                var(&mut m, &format!("{l}_UVscale"), &[*mult, *mult]);
            } else {
                let s = (mult - 0.01).max(0.001);
                var(&mut m, &format!("{l}_TriplanarScale"), &[s, s, s]);
            }
        }
        let f = on as u8 as f32;
        let planar = if p.uv_layers { 0.0 } else { f };
        for (k, x) in [("Enable", f), ("HasBaseColorMap", f), ("Triplanar", planar), ("WorldAlign", planar), ("UVchannel", 0.0), ("RotateUV", 0.0), ("UVcropU", 0.0), ("UVcropV", 0.0),
            ("HasNormalMap", 0.0), ("HasRoughnessMap", 0.0), ("HasAmbientOcclusionMap", 0.0), ("HasMetalnessMap", 0.0), ("HasHeightMap", 0.0), ("HasOpacityMap", 0.0),
            ("HasDetailMaskMap", 0.0), ("HasEmissiveMap", 0.0), ("Roughness", rough), ("AmbientOcclusion", 1.0), ("Reflectance", 0.5), ("Metalness", 0.0),
            ("NormalScale", 1.0), ("BlendContrast", 0.0), ("HeightPow", 0.0)] {
            var(&mut m, &format!("{l}_{k}"), &[x]);
        }
        // the DynamicTrackMultilayer shader adds the dynamic track's rubber
        // to the Blue weight (splat.z + rubber, pixel shader 036d7ad0): an unused
        // Blue layer is what rubbered tarmac shows, so it must not be white
        // (the default 1 made every rubbered road - a "FAST" track, the
        // whole pit lane - near-white in game). Every multilayer we write
        // gets it: kerbs and AC1 multilayer roads (Barber `roadtr`) are
        // rubbered too, and an unused Blue only ever shows through rubber
        let bc = if i == 2 && !on { RUBBER_TONE * LAYER_MEAN } else { 1.0 };
        var(&mut m, &format!("{l}_Basecolor"), &[bc, bc, bc, 1.0]);
        if !(on && p.uv_layers) {
            var(&mut m, &format!("{l}_UVscale"), &[1.0, 1.0]);
        }
        var(&mut m, &format!("Modulation_{l}BaseColor"), &[1.0]);
        for k in ["AmbientOcclusion", "BaseColor", "Height", "LightWrap", "Metalness", "MicroFiber", "MicroShadows", "Normal", "Reflectance", "Roughness"] {
            var(&mut m, &format!("{l}Ignore_{k}"), &[0.0]);
        }
    }
    if let (true, Some(s)) = (any, &splat) {
        slot(&mut m, "SpatMap", s);
    }
    let constant = !any;
    for (k, x) in [("Splatmap_UseConstant", constant as u8 as f32), ("Splatmap_UseVertexInsteadOfTexture", 0.0), ("Splatmap_AddVertexColor", 0.0),
        ("Splatmap_MultiplyVertexColor", 0.0), ("Splatmap_UVchannel", 0.0), ("Splatmap_RotateUV", 0.0), ("Splatmap_UVcropU", 0.0), ("Splatmap_UVcropV", 0.0),
        ("Splatmap_MultiplyBaseColor", 0.0), ("Splatmap_MultiplyRoughness", 0.0), ("Splatmap_MultiplyAmbientOcclusion", 0.0), ("Splatmap_UseMultiply", 0.0),
        ("Splatmap_UseHeightBlend", 0.0), ("Splatmap_DisableRestrictBlendToTwoLayers", 1.0)] {
        var(&mut m, k, &[x]);
    }
    var(&mut m, "Splatmap_Constant", &[0.0, 0.0, 0.0, 0.0]);
    var(&mut m, "Splatmap_UVscale", &[1.0, 1.0]);
    var(&mut m, "Splatmap_UVpan", &[0.0, 0.0]);
    var(&mut m, "Splatmap_VertexColorScale", &[0.0, 0.0, 0.0, 0.0]);
    // the Detail step multiplies the layers by Base x magicMult (look.rs)
    for (k, x) in [("Detail_Enable", any as u8 as f32), ("Detail_BaseColor", any as u8 as f32), ("Detail_BaseColorMultiplier", p.detail_mult), ("Detail_UseDetailMasks", 0.0),
        ("Detail_Normal", 0.0), ("Detail_AmbientOcclusion", 0.0), ("Detail_Roughness", 0.0), ("Detail_Metalness", 0.0), ("Detail_Emissive", 0.0), ("Detail_HasMap", 0.0),
        ("Detail_HasNormalMap", 0.0), ("Detail_ModulateBaseColor", 0.0), ("Detail_ModulateRoughness", 0.0), ("Detail_ModulateAmbientOcclusion", 0.0),
        ("Variation_Enable", 0.0), ("Imperfections_Enable", 0.0), ("InteriorMapping_Enable", 0.0),
        // vertex AO from the colour stream's fourth component (ao / 255,
        // track::ao; neutral 1/255 when not baked): saturate(255 x c.w).
        // The road / kerb templates have no Vertex_UseVertexVariation.
        ("Vertex_UseVertexAmbientOcclusion", 1.0), ("Vertex_AmbientOcclusionChannel", 3.0), ("Vertex_AmbientOcclusionIntensity", 255.0),
        ("Vertex_AmbientOcclusionOffset", 0.0), ("Vertex_UseVertexVariation", 0.0), ("Vertex_UseVertexEmissiveMask", 0.0)] {
        var(&mut m, k, &[x]);
    }
    m
}

fn particle_material(tpl: &Msg, tx: &Textures, p: &Planned, v: &Variant) -> Msg {
    let mut m = base_of(tpl);
    let (hz, _) = v.blink.unwrap_or((1.0, [1.0; 3]));
    if let Some(a) = ok(tx, &p.albedo) {
        slot(&mut m, "txDiffuse", &a);
        var(&mut m, "HasBaseColorMap", &[1.0]);
    }
    var(&mut m, "Flipbook_Enable", &[1.0]);
    var(&mut m, "Flipbook_Columns", &[2.0]);
    var(&mut m, "Flipbook_Rows", &[1.0]);
    var(&mut m, "Flipbook_FrameBlending", &[0.0]);
    var(&mut m, "Flipbook_Duration", &[(1.0 / hz.max(0.05)).clamp(0.1, 20.0)]);
    var(&mut m, "Emissive_UseBaseColorAsEmissive", &[1.0]);
    var(&mut m, "Emissive_Intensity", &[v.emissive.map(|e| e.1).unwrap_or(1.0)]);
    m
}

fn semaphore_material(tpl: &Msg, tx: &Textures, p: &Planned) -> Msg {
    // the stock lamp keeps its render state (blend, order) and LED colours
    let mut m = tpl.clone();
    m.fields.retain(|f| !matches!(f.num, 20 | 21 | 22));
    for s in slots(&m) {
        set_slot(&mut m, &s, "");
    }
    if let Some(a) = ok(tx, &p.albedo) {
        for s in ["txDiffuse", "Base_BaseColorMap", "EmissiveMap", "Base_EmissiveMap"] {
            slot(&mut m, s, &a);
        }
    }
    m
}

/// A material's class for the brightness report: road, grass, kerb, tree,
/// building / wall, other (ours: physics surface first, then names).
pub fn class_of(scan: &Scan, looks: &Looks, g: usize) -> &'static str {
    let c = &looks.class[g];
    if c.tarmac {
        return "road";
    }
    if c.grassy {
        return "grass";
    }
    if matches!(c.kind, Some(super::classes::Kind::Kerb | super::classes::Kind::FlatKerb)) {
        return "kerb";
    }
    let mut text = scan.materials[g].name.to_ascii_lowercase();
    for (_, t) in &scan.material(g).textures {
        text.push(' ');
        text += &t.to_ascii_lowercase();
    }
    let any = |w: &[&str]| w.iter().any(|x| text.contains(x));
    if any(&["tree", "leaf", "leaves", "bush", "branch", "pine", "foliage", "forest"]) {
        "tree"
    } else if any(&["grass", "erba", "lawn", "field", "terrain", "ground"]) {
        "grass"
    } else if any(&["build", "wall", "house", "stand", "pit", "concrete", "brick", "roof", "tower", "garage", "box"]) {
        "building"
    } else {
        "other"
    }
}

fn shade_used(looks: &Looks, g: usize, v: &Variant) -> Shade {
    if v.emissive.is_some() || v.start_light.is_some() || v.blink.is_some() { Shade::Plain } else { looks.shade[g].clone() }
}

/// Mean linear albedo the material shows (ours, from the written textures
/// and the layered shader's maths in look.rs; 0.5 grey without a map).
fn estimate(tx: &Textures, p: &Planned, shade: &Shade) -> [f32; 3] {
    let base = p.albedo.as_ref().and_then(|a| tx.written_mean.get(a)).copied().unwrap_or([0.5; 3]);
    match shade {
        Shade::Layered(_) | Shade::Road(Some(_)) if !p.layers.is_empty() => {
            let w: f32 = p.layer_weight.iter().sum();
            let mut lay = [0f32; 3];
            for ((_, path, _), wt) in p.layers.iter().zip(&p.layer_weight) {
                let m = tx.written_mean.get(path).copied().unwrap_or([0.5; 3]);
                for c in 0..3 {
                    lay[c] += m[c] * wt / w.max(1.0);
                }
            }
            let open = (1.0 - w).max(0.0);
            [0, 1, 2].map(|c| base[c] * (lay[c] * p.detail_mult * (1.0 - open) + open))
        }
        _ => base,
    }
}

/// Mean linear luma every layer map is normalised to (ours; its inverse,
/// 2.5, is the Detail multiplier stock DynamicTrack materials use most).
pub const LAYER_MEAN: f32 = 0.4;
/// Brightness of fully rubbered tarmac relative to clean (ours): stock
/// DynamicTrack materials blend Rubbering_Basecolor (~0.015) in at
/// Rubbering_BaseColorStrength 0.2..0.4; at full rubber that keeps about
/// 70 % of the clean albedo, which with the rubber weighted against a
/// full Red layer, (1 + k) / 2 = 0.7, gives k = 0.4 for our Blue layer.
pub const RUBBER_TONE: f32 = 0.4;
/// A dark layer is brightened at most this much (the rest stays in the base).
pub const LAYER_GAIN_MAX: f32 = 8.0;

/// Stock per-class albedo, `aceconv albedo <content.kspkg>` over the 17
/// stock circuits (road_atlanta left out; stockstats/measure_albedo.txt):
/// (class, p25, p75 of the tracks' class medians, p05, p95 of all the
/// class's stock materials pooled). The track's class median is scaled into
/// p25..p75 (not for tree: its stock p25..p75 is a single value, from 1..4
/// materials on 8 tracks, so trees keep RENDER_TO_ALBEDO); a single
/// material never leaves p05..p95. Measured with the shader-true
/// DynamicTrack colour (stats/albedo.rs dynamic_track_albedo; stock road
/// medians were 0.114..0.183 when the measurement read the Base_BaseColorMap
/// that shader never samples) and parent materials resolved by their
/// override flags (f21 / f22 entry f2). Grass and sand: measured again
/// over the 18 circuits once sand / gravel / dirt became a class of its own
/// (stock traps 0.227..0.288, grass without them 0.106..0.197; as one
/// class, 0.169..0.223, the fit lifted Brands Hatch's grass x1.52 and its
/// trap with it, to 2.6 x the stock twin's). Sand is not scaled into its
/// p25..p75 (see `fit` and SAND_TWIN_K), only held to p05..p95.
pub const STOCK_CLASS: [(&str, f32, f32, f32, f32); 7] = [
    ("road", 0.052, 0.099, 0.019, 0.454),
    ("grass", 0.106, 0.197, 0.073, 0.334),
    ("sand", 0.227, 0.288, 0.118, 0.298),
    ("kerb", 0.213, 0.347, 0.079, 0.419),
    ("building", 0.254, 0.283, 0.097, 0.624),
    ("tree", 0.216, 0.216, 0.034, 0.321),
    ("other", 0.216, 0.237, 0.052, 0.568),
];
/// Sand / gravel: converted level -> stock level (ours). The AC1 reference
/// light maps traps brighter than their stock twins show them: stock trap
/// median over the converted one before the fit, Brands Hatch 0.118 / 0.200,
/// Imola 0.172 / 0.294, Red Bull Ring 0.223 / 0.287, Laguna Seca 0.255 /
/// 0.235; this is their geometric mean. Traps keep their AC1 differences
/// (no fit into the stock p25..p75), held to the stock p05..p95.
pub const SAND_TWIN_K: f32 = 0.74;
/// Lowest roughness a road (tarmac) material gets (stock: all 80 stock
/// DynamicTrack / DynamicTrackMultilayer road materials carry Roughness
/// 0.8, their Red layers 0.82 at the median). AC1 roads with a strong,
/// tight Blinn-Phong highlight (Black Cat County: ksSpecular 1.5, exponent
/// 20) came out at 0.55, and EVO's image-based reflection laid the clouds
/// over the road as large light and dark patches.
pub const ROAD_ROUGHNESS_MIN: f32 = 0.8;
/// AC1 rendered linear value -> EVO albedo, before the class fit (ours,
/// calibrated on the calibration pair ks_brands_hatch -> brands_hatch: the
/// geometric mean, over the classes both have (building, grass, kerb,
/// other, road), of the stock class median over the converted rendered
/// median; tools/brightness_k.py, stockstats/measure_brightness_k.txt).
/// Tracks keep their AC1 differences inside the stock interquartile range.
pub const RENDER_TO_ALBEDO: f32 = 1.079;

/// Build every material message from planned textures: (message, render
/// shade, file stem), in `keys` order.
fn build_all(scan: &Scan, looks: &Looks, tpl: &Templates, tx: &Textures, keys: &[(usize, bool, u16)], planned: &[Planned]) -> Vec<(Msg, Shade, String)> {
    let mut names: HashSet<String> = HashSet::default();
    let mut out = Vec::with_capacity(keys.len());
    for (&(g, two, vi), p) in keys.iter().zip(planned) {
        let v = &looks.variants[vi as usize];
        let rough = looks.roughness[g];
        let (mut m, shade) = if v.blink.is_some() && ok(tx, &p.albedo).is_some() {
            (particle_material(&tpl.particle, tx, p, v), Shade::Plain)
        } else if v.start_light.is_some() {
            (semaphore_material(&tpl.semaphore, tx, p), Shade::Plain)
        } else if v.emissive.is_some() {
            let sh = match &looks.shade[g] {
                Shade::Layered(_) | Shade::Road(_) | Shade::Baked(_) => Shade::Plain,
                s => s.clone(),
            };
            (default_material(&tpl.default, tx, p, rough, v), sh)
        } else {
            match &looks.shade[g] {
                Shade::Layered(_) => (layered_material(&tpl.multi, tx, p, rough), looks.shade[g].clone()),
                // tarmac on DynamicTrackMultilayer, not DynamicTrack: the
                // game's DynamicTrack pixel shaders (036c4720 and its 4
                // variants) read no albedo map of a material - no
                // Base_BaseColorMap, txDiffuse, layers or SpatMap - only
                // Base_Basecolor x the stock procedural Base_BaseMap.a x
                // Detail_Map.r (stats/albedo.rs dynamic_track_albedo). The
                // AC1 road texture, and every line / patch painted into it,
                // would be lost there: with Base_HasMap off the road was a
                // flat Base_Basecolor 1 (white in game). The multilayer
                // shader samples Base_BaseColorMap and still takes the
                // dynamic track's rubber (on Blue) and wetness.
                // never glossier than stock tarmac (see ROAD_ROUGHNESS_MIN)
                Shade::Road(_) => (layered_material(&tpl.multi, tx, p, rough.max(ROAD_ROUGHNESS_MIN)), looks.shade[g].clone()),
                s => (default_material(&tpl.default, tx, p, rough, v), s.clone()),
            }
        };
        if v.start_light.is_none() {
            set_render_state(&mut m, &shade, two);
        } else if two {
            m.set_varint(6, 2);
            var(&mut m, "cullMode", &[2.0]);
        }
        let mut stem = safe(&scan.materials[g].name);
        if two {
            stem += "_2s";
        }
        if vi != 0 {
            stem += &format!("_v{vi}");
        }
        while !names.insert(stem.clone()) {
            stem.push('_');
        }
        // keep the stock field order: f1 shader, f2 blend, then the rest
        m.fields.sort_by_key(|f| match f.num { 1 => 0, 2 => 1, 4 => 3, 5 => 4, _ => 2 });
        out.push((m, shade, stem));
    }
    out
}

/// What `aceconv albedo` would measure for one written material: (class,
/// luma), with its own rule and maths (stats/albedo.rs), from the probe
/// means of the planned textures (Textures::probe_means); None for what it
/// leaves out.
fn measured(m: &Msg, stem: &str, means: &HashMap<String, [f32; 4]>) -> Option<(&'static str, f32)> {
    use crate::stats::albedo;
    let shader = m.str(1).unwrap_or_default();
    if albedo::skipped(stem, &shader, m) {
        return None;
    }
    let tex = |p: &str| means.get(p).copied();
    albedo::material_albedo(m, &tex).map(|a| (albedo::class_of(stem, &shader), albedo::luma(a)))
}

/// One step of the brightness fit (look.rs head, requirement
/// track-textures-materials). `seen` = each material's albedo as `aceconv
/// albedo` measures it with the textures planned so far. Per class, one
/// factor moves the median into the middle half of the stock p25..p75
/// (ours: the half keeps the measurement's rounding inside); then each
/// material stays inside the class's stock p05..p95. Returns the factor of
/// every key and, per class, (median, class factor). `first`: the first
/// round (sand takes SAND_TWIN_K there only).
fn fit(seen: &[Option<(&'static str, f32)>], area: &[f32], first: bool) -> (Vec<f32>, Vec<(&'static str, f32, f32)>) {
    let mut by: HashMap<&'static str, Vec<f32>> = HashMap::default();
    let mut road: Vec<(f32, f32)> = Vec::new();
    for (i, f) in seen.iter().enumerate() {
        let Some((c, e)) = f else { continue };
        if *e > 0.0 {
            by.entry(c).or_default().push(*e);
            if *c == "road" {
                road.push((*e, area.get(i).copied().unwrap_or(0.0)));
            }
        }
    }
    let mut scale: HashMap<&'static str, f32> = HashMap::default();
    let mut rep = Vec::new();
    for (class, lo, hi, _, _) in STOCK_CLASS {
        let Some(v) = by.get_mut(class) else { continue };
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        // road: the median by drawn area (the main surface, not a count
        // of patches and pit-lane variants)
        let med = if class == "road" { area_median(&mut road).unwrap_or(v[v.len() / 2]) } else { v[v.len() / 2] };
        // a zero-width stock p25..p75 (tree) is not a range to fit into;
        // sand follows the source (SAND_TWIN_K, then only the per-material
        // p05..p95 below): stock traps are mostly pale (Imola, Watkins Glen
        // 0.30), and fitting into them made Brands Hatch's brown trap beige
        // (once: the rounds multiply their factors)
        let s = if class == "sand" {
            if first { SAND_TWIN_K } else { 1.0 }
        } else if hi - lo > 1e-3 {
            let q = (hi - lo) / 4.0;
            med.clamp(lo + q, hi - q) / med
        } else {
            1.0
        };
        scale.insert(class, s);
        rep.push((class, med, s));
    }
    let factors = seen.iter().map(|f| {
        let Some((c, e)) = f else { return 1.0 };
        let s = scale.get(c).copied().unwrap_or(1.0);
        let Some(&(_, _, _, lo, hi)) = STOCK_CLASS.iter().find(|x| x.0 == *c) else { return s };
        if *e <= 0.0 {
            return s;
        }
        (e * s).clamp(lo, hi) / e
    }).collect();
    (factors, rep)
}

/// Median of (value, weight) pairs by weight; None when no weight.
fn area_median(v: &mut [(f32, f32)]) -> Option<f32> {
    let total: f32 = v.iter().map(|x| x.1).sum();
    if total <= 0.0 {
        return None;
    }
    v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let mut acc = 0.0;
    for &(e, w) in v.iter() {
        acc += w;
        if acc >= total * 0.5 {
            return Some(e);
        }
    }
    v.last().map(|x| x.0)
}

/// Drawn area (m², LOD0) of each tarmac material.
fn road_area(scan: &Scan, looks: &Looks) -> HashMap<usize, f32> {
    use rayon::prelude::*;
    use super::scan::Role;
    let parts: Vec<(usize, f32)> = scan.meshes.par_iter().filter(|m| {
        looks.class[m.material].tarmac && matches!(m.role, Role::Visual | Role::Physics { drawn: true, .. }) && scan.mesh(m).lod_in <= 0.0
    }).map(|m| {
        let p = scan.positions(m);
        let a: f32 = scan.triangles(m).iter().map(|t| {
            let (a, b, c) = (p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]);
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let w = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let x = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
            0.5 * (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt()
        }).sum();
        (m.material, a)
    }).collect();
    let mut out = HashMap::default();
    for (g, a) in parts {
        *out.entry(g).or_insert(0.0) += a;
    }
    out
}

/// Scale a written material's base colour (Basecolor with
/// Modulation_BaseColor, or Base_Basecolor on the layered shaders) by `f`,
/// never above 1. False when the template has no such variable.
fn tint(m: &mut Msg, f: f32) -> bool {
    let (name, modul) = if has(m, "Base_HasBaseColorMap") { ("Base_Basecolor", "Modulation_BaseBaseColor") } else { ("Basecolor", "Modulation_BaseColor") };
    let Some(c) = get_prop(m, name, 4) else { return false };
    if !has(m, modul) {
        return false;
    }
    set_prop(m, modul, &[1.0]);
    let k = |x: f32| (x * f).clamp(0.0, 1.0);
    set_prop(m, name, &[k(c[0]), k(c[1]), k(c[2]), if c[3] == 0.0 { 1.0 } else { c[3] }]);
    true
}

/// Hold one written material inside its class's stock p05..p95 (as `aceconv
/// albedo` measures it) through its base colour: the class fit moves the
/// textures, but a texture shared by materials of different lifts, or one
/// clipped by its gain, can leave a single material outside (Brands Hatch
/// `numbers`, `bx_details` above the "other" p95). Returns a report entry
/// when it changed something.
fn clamp_material(m: &mut Msg, stem: &str, means: &HashMap<String, [f32; 4]>) -> Option<String> {
    let (class, before) = measured(m, stem, means)?;
    let &(_, _, _, lo, hi) = STOCK_CLASS.iter().find(|x| x.0 == class)?;
    if before <= 0.0 || (lo..=hi).contains(&before) {
        return None;
    }
    let mut y = before;
    for _ in 0..4 {
        let target = y.clamp(lo, hi);
        if (target - y).abs() < 0.002 || !tint(m, target / y) {
            break;
        }
        y = measured(m, stem, means)?.1;
    }
    (y != before).then(|| format!("{stem} ({class}) {before:.3} -> {y:.3}"))
}

/// Probe rounds of the brightness fit at most (the gain clips bright
/// texels, so a scale does not move the measured albedo exactly in
/// proportion: the fit is repeated on the re-planned textures until every
/// class factor is within 1 %).
const FIT_ROUNDS: usize = 4;

/// Write the textures and materials the drawn meshes need into `out` (the
/// track folder). `used` = (global material, two-sided, variant).
pub fn write(scan: &Scan, id: &str, out: &Path, used: &HashSet<(usize, bool, u16)>, tpl: &Templates, looks: &Looks) -> Result<Materials> {
    std::fs::create_dir_all(out.join("materials"))?;
    let mut keys: Vec<(usize, bool, u16)> = used.iter().copied().collect();
    keys.sort();
    // ---- brightness: probe at the reference light, fit, re-plan, repeat
    let mut lifts = vec![RENDER_TO_ALBEDO; keys.len()];
    let areas = road_area(scan, looks);
    let area: Vec<f32> = keys.iter().map(|(g, _, _)| areas.get(g).copied().unwrap_or(0.0)).collect();
    let mut first_report: Option<String> = None;
    let mut rounds = 0;
    let mut last = String::new();
    let mut known = HashMap::default();
    for _ in 0..FIT_ROUNDS {
        rounds += 1;
        let mut probe = Textures::default();
        let planned: Vec<Planned> = keys.iter().zip(&lifts).map(|(&(g, _, v), &lift)| plan_textures(scan, id, looks, &mut probe, g, &looks.variants[v as usize], lift)).collect();
        let means = probe.probe_means(scan, &mut known);
        let seen: Vec<Option<(&'static str, f32)>> = build_all(scan, looks, tpl, &probe, &keys, &planned).iter().map(|(m, _, stem)| measured(m, stem, &means)).collect();
        let (factors, rep) = fit(&seen, &area, rounds == 1);
        first_report.get_or_insert_with(|| rep.iter().map(|(c, med, s)| format!("{c} rendered median {:.3} x{s:.2}", med / RENDER_TO_ALBEDO)).collect::<Vec<_>>().join(", "));
        // done when every class median sits in its range (a material held
        // at its p05 / p95 bound may keep a small residue from clipping)
        let done = rep.iter().all(|(_, _, s)| (s - 1.0).abs() < 0.01);
        last = rep.iter().map(|(c, med, _)| format!("{c} {med:.3}")).collect::<Vec<_>>().join(", ");
        for (l, f) in lifts.iter_mut().zip(&factors) {
            *l *= f;
        }
        if done {
            break;
        }
    }
    let mut tx = Textures::default();
    let planned: Vec<Planned> = keys.iter().zip(&lifts).map(|(&(g, _, v), &lift)| plan_textures(scan, id, looks, &mut tx, g, &looks.variants[v as usize], lift)).collect();
    let fit_report = format!("{}; {rounds} probe round(s), last measured medians {last}", first_report.unwrap_or_default());
    let final_means = tx.write_all(scan, out)?;
    let mut by_key = HashMap::default();
    let mut shaders: HashMap<String, usize> = HashMap::default();
    let mut albedo = Vec::new();
    let mut clamped: Vec<String> = Vec::new();
    for ((&(g, two, vi), p), (mut m, shade, stem)) in keys.iter().zip(&planned).zip(build_all(scan, looks, tpl, &tx, &keys, &planned)) {
        let v = &looks.variants[vi as usize];
        if let Some(n) = clamp_material(&mut m, &stem, &final_means) {
            clamped.push(n);
        }
        std::fs::write(out.join("materials").join(format!("{stem}.material")), m.encode())?;
        let shader = m.str(1).unwrap_or_default();
        *shaders.entry(shader.clone()).or_default() += 1;
        let _ = shade;
        albedo.push((stem.clone(), shader.clone(), class_of(scan, looks, g), estimate(&tx, p, &shade_used(looks, g, v))));
        by_key.insert((g, two, vi), Written { path: format!("content\\tracks\\{id}\\materials\\{stem}.material"), two_sided: two, shader });
    }
    let mut notes = tx.notes.clone();
    notes.push(format!("brightness: AC1 reference light, class fit to stock p25..p75: {fit_report}"));
    if !clamped.is_empty() {
        notes.push(format!("brightness: {} material(s) held to their class's stock p05..p95 by their base colour: {}", clamped.len(), clamped.join(", ")));
    }
    if !tpl.builtin.is_empty() {
        notes.push(format!("templates not found in content.kspkg (built-in stand-ins used): {}", tpl.builtin.join(", ")));
    }
    Ok(Materials { by_key, textures: tx.count, texture_mb: tx.bytes as f64 / 1048576.0, notes, shaders, albedo })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_a_lawn() {
        use super::super::classes::{Kind as K, MatClass};
        let c = |kind, grassy| MatClass { drivable: false, tarmac: false, grassy, kind };
        // New Jersey: drawn only, by its name; on GRASS; gravel there is none
        assert!(lawn(&c(None, true), "GRASS_LAND1", "grassgreendetail1.dds") && lawn(&c(Some(K::Grass), true), "verge", "erba.dds"));
        assert!(!lawn(&c(Some(K::Grass), true), "GRVL_LAND1", "gravel_grass.dds") && !lawn(&c(None, false), "GRASS_SIGN", "x.dds") && !lawn(&c(Some(K::Road), false), "grass", "grass.dds"));
    }

    #[test]
    fn fit_moves_grass_not_sand() {
        // grass below the stock p25 is lifted; sand takes the twin factor
        // unless that leaves p05..p95
        let seen = [Some(("grass", 0.09)), Some(("sand", 0.2)), Some(("sand", 0.05))];
        let (f, _) = fit(&seen, &[], true);
        assert!(f[0] > 1.2);
        assert_eq!(f[1], SAND_TWIN_K);
        assert_eq!(fit(&seen, &[], false).0[1], 1.0);
        // road: the median by area: one big dark surface and three small
        // bright patches stays as it is, by count it would be darkened
        let roads = [Some(("road", 0.07)), Some(("road", 0.2)), Some(("road", 0.2)), Some(("road", 0.2))];
        assert_eq!(fit(&roads, &[1000.0, 10.0, 10.0, 10.0], true).0[0], 1.0);
        assert!(fit(&roads, &[], true).0[0] < 0.6);
        assert!((0.05 * f[2] - 0.118).abs() < 1e-4);
    }

    #[test]
    fn templates_and_state() {
        let t = Templates::load(None);
        assert_eq!(t.default.str(1).as_deref(), Some("DefaultMaterial"));
        let mut m = base_of(&t.default);
        set_render_state(&mut m, &Shade::AlphaTest, false);
        assert_eq!(m.varint(2), Some(1));
        assert_eq!(m.varint(6), Some(2));
        assert_eq!(get_prop(&m, "cullMode", 1), Some(vec![2.0]));
        // never invent a variable the template lacks
        var(&mut m, "NotAVariable", &[1.0]);
        assert!(!has(&m, "NotAVariable"));
        let mut d = base_of(&t.default);
        set_render_state(&mut d, &Shade::Decal, false);
        assert_eq!(d.varint(18), Some((-5i64) as u64));
        // the shader variable is numbered the other way round from f2
        let mut b = builtin("DefaultMaterial", &["blendMode", "cullMode"]);
        set_render_state(&mut b, &Shade::Decal, false);
        assert_eq!((b.varint(2), get_prop(&b, "blendMode", 1)), (Some(2), Some(vec![1.0])));
        let mut a = builtin("DefaultMaterial", &["blendMode", "cullMode"]);
        set_render_state(&mut a, &Shade::AlphaTest, false);
        assert_eq!((a.varint(2), get_prop(&a, "blendMode", 1)), (Some(1), Some(vec![2.0])));
    }

    #[test]
    fn road_rubber_layer_is_dark() {
        // the multilayer shader adds rubber to the Blue weight: an unused
        // Blue layer must not be white, on roads and on every other multilayer
        let t = Templates::load(None);
        let p = Planned { detail_mult: 1.0, ..Default::default() };
        let tx = Textures::default();
        let road = layered_material(&t.multi, &tx, &p, 0.8);
        assert_eq!(road.str(1).as_deref(), Some("DynamicTrackMultilayer"));
        let b = get_prop(&road, "Blue_Basecolor", 4).unwrap();
        assert!((b[0] - RUBBER_TONE * LAYER_MEAN).abs() < 1e-6 && b[3] == 1.0, "{b:?}");
        assert_eq!(get_prop(&road, "Red_Basecolor", 4).unwrap()[0], 1.0);
    }
}
