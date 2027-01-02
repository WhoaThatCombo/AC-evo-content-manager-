//! Writes the builder's pictures and materials into the track folder, each
//! once and only when something uses it.
//!
//! Materials are the game's own shaders filled in the way the converter
//! fills them (src/track/materials.rs: the same templates, every slot
//! cleared first):
//! - things: DefaultMaterial with colour, normal and roughness maps;
//! - ground and roads: DynamicTrackMultilayer. Its Base map holds the large
//!   picture (colour), its layers hold fine patterns laid from above in
//!   metres, normalised to a mean of LAYER_MEAN, and the Detail step
//!   multiplies the two. The unused Blue layer is dark: the shader shows it
//!   where the track is rubbered in.

use anyhow::Result;
use rayon::prelude::*;
use std::path::{Path, PathBuf};

use super::mats::{self, Look};
use super::paint::{self, Canvas, C3};
use super::shelf;
use crate::det::HashMap;
use crate::io::pb::Msg;
use crate::io::texture::{self, Fmt, Image};
use crate::track::bakes::MatInfo;
use crate::track::materials::{base_of, slot, var, Templates, LAYER_MEAN, RUBBER_TONE};

/// What a written picture is, for the materials using it.
#[derive(Clone, Debug, Default)]
pub struct Pic {
    pub albedo: String,
    pub normal: String,
    pub rough: String,
    pub mean: C3,
    pub mean_rough: f32,
    pub size: [f32; 2],
}

pub struct Store {
    pub id: String,
    pub out: PathBuf,
    tpl: Templates,
    pics: HashMap<String, Pic>,
    jobs: Vec<(String, Image, Fmt, bool)>,
    /// pictures of tex.rs that are not on the shelf yet: name, job stems
    fresh: Vec<(String, Pic, Vec<String>)>,
    /// pictures from the shelf, to be written
    kept: Vec<(String, Vec<u8>, Vec<u8>)>,
    mats: Vec<(String, Msg)>,
    have: HashMap<String, String>,
    /// material path (lower case) -> what the light bakes need of it
    pub info: HashMap<String, MatInfo>,
    pub textures: usize,
    pub bytes: usize,
    /// a build to try things with: smaller pictures, quicker formats
    pub quick: bool,
    /// a build to look at only: pictures every map has are left as they are
    /// when the folder has them from the last time
    pub look: bool,
}

/// Leaves the way the game's own trees are made: its shader and render state
/// (light through the leaves, both sides, the crown's normals kept, wind),
/// our picture. Each tree takes one of eight tints.
fn leaves(t: &Msg, pic: &Pic, tint: C3, rough: f32) -> Msg {
    let mut m = base_of(t);
    // the render state too: `base_of` keeps the names only. Without it
    // (blend mode 1 = cut out by alpha to coverage, both sides, the shadows'
    // own cut-offs, wind) the game draws every card solid
    m.fields.extend(t.fields.iter().filter(|f| !matches!(f.num, 1 | 4 | 5)).cloned());
    for s in ["txDiffuse", "SubsurfaceColorMap"] {
        slot(&mut m, s, &pic.albedo);
    }
    slot(&mut m, "NormalMap", &pic.normal);
    slot(&mut m, "RoughnessMap", "");
    var(&mut m, "Basecolor", &[tint[0], tint[1], tint[2], 0.0]);
    // light through a leaf is yellower and brighter than light off it
    var(&mut m, "Subsurface_Color", &[1.9, 1.75, 0.8, 0.0]);
    for (k, x) in [("HasBaseColorMap", 1.0), ("Modulation_BaseColor", 1.0), ("HasSubsurfaceColorMap", 1.0), ("HasNormalMap", !pic.normal.is_empty() as u8 as f32), ("PackedNormal", 0.0),
        ("HasRoughnessMap", 0.0), ("Modulation_Roughness", 0.0), ("Roughness", rough.max(0.05)), ("cullMode", 2.0), ("doNotInvertNormalOnBackside", 1.0), ("blendMode", 2.0),
        // the trunk stands still: the leaves only a little less so
        ("Wind_Intensity", 20.0), ("Pigment_Enable", 1.0)] {
        var(&mut m, k, &[x]);
    }
    const TINTS: [C3; 8] = [[1.0, 1.0, 1.0], [0.88, 0.96, 0.86], [1.08, 1.04, 0.90], [0.94, 0.92, 0.94], [1.14, 1.06, 0.86], [0.82, 0.90, 0.84], [1.02, 1.08, 0.94], [1.10, 0.98, 0.84]];
    for (k, c) in TINTS.iter().enumerate() {
        var(&mut m, &format!("Pigment_ColorVar{k}"), &[c[0], c[1], c[2], 0.0]);
    }
    m
}

/// One pattern layer of a ground material: picture and metres per repeat.
pub type Layer<'a> = Option<(&'a str, f32)>;

impl Store {
    pub fn new(id: &str, out: &Path, pkg: Option<&crate::io::kspkg::Pkg>) -> Store {
        Store {
            id: id.into(), out: out.into(), tpl: Templates::load(pkg), pics: HashMap::default(), jobs: Vec::new(), fresh: Vec::new(), kept: Vec::new(), mats: Vec::new(), have: HashMap::default(),
            info: HashMap::default(), textures: 0, bytes: 0, quick: false, look: false,
        }
    }

    pub fn missing_templates(&self) -> &[&'static str] {
        &self.tpl.builtin
    }

    fn tex_path(&self, stem: &str) -> String {
        format!("content\\tracks\\{}\\textures\\{stem}.texture", self.id)
    }

    /// Queue one image; returns its archive path.
    pub fn image(&mut self, stem: &str, img: Image, fmt: Fmt, srgb: bool) -> String {
        let p = self.tex_path(stem);
        self.jobs.push((stem.to_string(), img, fmt, srgb));
        // (a few hundred MB of pixels at most wait for the encoder)
        if self.jobs.iter().map(|j| j.1.px.len()).sum::<usize>() > 300_000_000 {
            let _ = self.flush();
        }
        p
    }

    /// Queue a picture with its normal and roughness maps. `layer`: a
    /// pattern of a ground material (colour in the smaller format).
    pub fn picture(&mut self, stem: &str, c: &Canvas, alpha: bool, layer: bool) -> Pic {
        let mut pic = Pic { mean: c.mean(), mean_rough: c.mean_rough(), size: c.size, ..Default::default() };
        pic.albedo = self.image(stem, c.albedo(alpha), if layer { Fmt::Bc1D } else { Fmt::Bc7 }, true);
        if c.hgt.iter().any(|h| *h != 0.0) {
            pic.normal = self.image(&format!("{stem}_nm"), c.normal(1.0), Fmt::Bc6h, false);
        }
        let (lo, hi) = c.rgh.iter().fold((9.0f32, 0.0f32), |a, r| (a.0.min(*r), a.1.max(*r)));
        if hi - lo > 0.03 {
            let r = texture::half(&c.rough(), false);
            pic.rough = self.image(&format!("{stem}_r"), r, Fmt::Bc4, false);
        }
        self.pics.insert(stem.to_string(), pic.clone());
        pic
    }

    /// A picture of tex.rs by name.
    pub fn own_picture(&mut self, name: &str) -> Pic {
        if let Some(p) = self.pics.get(name) {
            return p.clone();
        }
        // (paths on the shelf have no map's name in them)
        let there = |s: &str, id: &str| if s.is_empty() { String::new() } else { s.replace("\\*\\", &format!("\\{id}\\")) };
        if let Some(k) = shelf::picture(name) {
            let p = Pic { albedo: there(&k.pic.albedo, &self.id), normal: there(&k.pic.normal, &self.id), rough: there(&k.pic.rough, &self.id), ..k.pic };
            self.kept.extend(k.files);
            self.pics.insert(name.to_string(), p.clone());
            return p;
        }
        let Some(c) = super::tex::make(name) else { return Pic::default() };
        let alpha = c.alpha.iter().any(|a| *a < 0.99);
        let first = self.jobs.len();
        let p = self.picture(name, &c, alpha, name.starts_with("det_"));
        // (written out in between when many pixels wait: then not kept)
        if self.jobs.len() > first {
            let any = format!("\\{}\\", self.id);
            let bare = |s: &str| s.replace(&any, "\\*\\");
            self.fresh.push((name.to_string(), Pic { albedo: bare(&p.albedo), normal: bare(&p.normal), rough: bare(&p.rough), ..p.clone() }, self.jobs[first..].iter().map(|j| j.0.clone()).collect()));
        }
        p
    }

    fn put(&mut self, name: &str, mut m: Msg, info: MatInfo) -> String {
        let stem = crate::track::materials::safe(name);
        let path = format!("content\\tracks\\{}\\materials\\{stem}.material", self.id);
        m.fields.sort_by_key(|f| match f.num { 1 => 0, 2 => 1, 4 => 3, 5 => 4, _ => 2 });
        self.mats.push((stem, m));
        self.info.insert(path.to_lowercase(), info);
        self.have.insert(name.to_string(), path.clone());
        path
    }

    /// The material of a name in mats.rs.
    pub fn own(&mut self, name: &str) -> String {
        if let Some(p) = self.have.get(name) {
            return p.clone();
        }
        let d = *mats::get(name).unwrap_or(&mats::DEFS[0]);
        let pic = self.own_picture(d.1);
        self.thing(name, &pic, mats::tint(&d), d.3, d.4, d.5)
    }

    /// A DefaultMaterial. `rough` 0 = the picture's own.
    pub fn thing(&mut self, name: &str, pic: &Pic, tint: C3, rough: f32, metal: f32, look: Look) -> String {
        if let Some(p) = self.have.get(name) {
            return p.clone();
        }
        if look == Look::Leaves {
            if let Some(t) = &self.tpl.leaves {
                let m = leaves(t, pic, tint, rough);
                return self.put(name, m, MatInfo { albedo: [0, 1, 2].map(|k| pic.mean[k] * tint[k]), opaque: false, foliage: true, emissive: false, shader: "Subsurface" });
            }
        }
        let mut m = base_of(&self.tpl.default);
        let has = !pic.albedo.is_empty();
        slot(&mut m, "txDiffuse", &pic.albedo);
        var(&mut m, "HasBaseColorMap", &[has as u8 as f32]);
        var(&mut m, "Basecolor", &[tint[0], tint[1], tint[2], 1.0]);
        var(&mut m, "Modulation_BaseColor", &[(tint != [1.0; 3]) as u8 as f32]);
        slot(&mut m, "NormalMap", &pic.normal);
        var(&mut m, "HasNormalMap", &[!pic.normal.is_empty() as u8 as f32]);
        var(&mut m, "NormalScale", &[1.0]);
        let own = rough <= 0.0;
        let map = own && !pic.rough.is_empty();
        slot(&mut m, "RoughnessMap", if map { &pic.rough } else { "" });
        var(&mut m, "HasRoughnessMap", &[map as u8 as f32]);
        var(&mut m, "Modulation_Roughness", &[0.0]);
        var(&mut m, "Roughness", &[if own { pic.mean_rough.max(0.05) } else { rough }]);
        for (k, x) in [("Metalness", metal), ("HasMetalnessMap", 0.0), ("HasAmbientOcclusionMap", 0.0), ("AmbientOcclusion", 1.0), ("Reflectance", 0.5), ("HasHeightMap", 0.0),
            ("HasReflectanceMap", 0.0), ("HasAnisotropyMap", 0.0), ("HasGlossMap", 0.0), ("LightWrap", 0.0), ("HasEmissiveMap", 0.0), ("EmissiveIntensity", 0.0)] {
            var(&mut m, k, &[x]);
        }
        if let Look::Glow(i) = look {
            slot(&mut m, "EmissiveMap", &pic.albedo);
            var(&mut m, "HasEmissiveMap", &[1.0]);
            var(&mut m, "Modulation_Emissive", &[1.0]);
            var(&mut m, "EmissiveColor", &[tint[0], tint[1], tint[2], 1.0]);
            var(&mut m, "EmissiveIntensity", &[i]);
        }
        if let (Look::Lit(i), Some(of)) = (look, mats::get(name)) {
            let g = self.own_picture(&format!("{}_glow", of.1));
            slot(&mut m, "EmissiveMap", &g.albedo);
            var(&mut m, "HasEmissiveMap", &[1.0]);
            var(&mut m, "Modulation_Emissive", &[1.0]);
            var(&mut m, "EmissiveColor", &[1.0; 4]);
            var(&mut m, "EmissiveIntensity", &[i]);
        }
        let cut = matches!(look, Look::Cut | Look::Leaves);
        if cut {
            // alpha to coverage, both sides (materials.rs set_render_state)
            m.set_varint(2, 1);
            m.set_f32(9, 1.2);
            m.set_f32(10, 0.1);
            m.set_varint(6, 2);
            // 2, never 0: the shader drops the back of a one-sided surface
            // while the depth pass has drawn it, and it stays black
            var(&mut m, "cullMode", &[2.0]);
            // leaves keep the crown's own shading on both sides
            var(&mut m, "doNotInvertNormalOnBackside", &[(look == Look::Leaves) as u8 as f32]);
            var(&mut m, "blendMode", &[2.0]);
        } else {
            var(&mut m, "blendMode", &[0.0]);
        }
        let a = [0, 1, 2].map(|k| pic.mean[k] * tint[k]);
        self.put(name, m, MatInfo { albedo: a, opaque: !cut, foliage: cut, emissive: matches!(look, Look::Glow(_)), shader: "DefaultMaterial" })
    }

    /// Paint on a road: a see-through picture just above it.
    pub fn decal(&mut self, name: &str, pic: &Pic, tint: C3, rough: f32) -> String {
        if let Some(p) = self.have.get(name) {
            return p.clone();
        }
        self.thing(name, pic, tint, rough, 0.0, Look::Solid);
        let (_, m) = self.mats.last_mut().unwrap();
        m.set_varint(2, 2);
        m.set_varint(18, (-5i64) as u64);
        var(m, "blendMode", &[1.0]);
        m.fields.sort_by_key(|f| match f.num { 1 => 0, 2 => 1, 4 => 3, 5 => 4, _ => 2 });
        let p = self.have[name].clone();
        if let Some(i) = self.info.get_mut(&p.to_lowercase()) {
            i.opaque = false;
        }
        p
    }

    /// A ground or road material. `mean` is its colour, for the bakes;
    /// `splat` a picture with the layers' shares (none = only the first
    /// layer, everywhere).
    #[allow(clippy::too_many_arguments)]
    pub fn layered(&mut self, name: &str, base: &Pic, tint: C3, layers: [Layer; 3], splat: &str, rough: f32) -> String {
        if let Some(p) = self.have.get(name) {
            return p.clone();
        }
        let l: Vec<Option<(Pic, f32)>> = layers.iter().map(|x| x.map(|(n, t)| (self.own_picture(n), t))).collect();
        let mut m = base_of(&self.tpl.multi);
        for s in ["Base_BaseColorMap", "txDiffuse"] {
            slot(&mut m, s, &base.albedo);
        }
        slot(&mut m, "Base_NormalMap", &base.normal);
        slot(&mut m, "Base_RoughnessMap", &base.rough);
        let (bn, br) = (!base.normal.is_empty() as u8 as f32, 0.0);
        for (k, x) in [("Base_HasBaseColorMap", 1.0), ("HasBaseColorMap", 1.0), ("Modulation_BaseBaseColor", 1.0), ("Base_UVchannel", 0.0), ("Base_Triplanar", 0.0),
            ("Base_WorldAlign", 0.0), ("Base_RotateUV", 0.0), ("Base_UVcropU", 0.0), ("Base_UVcropV", 0.0), ("Base_HasRoughnessMap", br), ("Base_Roughness", rough),
            ("Base_HasAmbientOcclusionMap", 0.0), ("Base_AmbientOcclusion", 1.0), ("Base_HasMetalnessMap", 0.0), ("Base_Metalness", 0.0), ("Base_HasEmissiveMap", 0.0),
            ("Base_HasHeightMap", 0.0), ("Base_HasOpacityMap", 0.0), ("Base_HasMap", 0.0), ("Base_ModulateBaseColor", 0.0), ("Base_ModulateRoughness", 0.0),
            ("Base_Reflectance", 0.5), ("Base_NormalScale", 1.0), ("Base_HasNormalMap", bn), ("Base_CustomNormalUV", 0.0), ("Base_CustomPbrUV", 0.0),
            ("HasNormalMap", 0.0), ("HasRoughnessMap", 0.0), ("HasAmbientOcclusionMap", 0.0), ("HasMetalnessMap", 0.0), ("HasGlossMap", 0.0), ("HasHeightMap", 0.0),
            ("HasReflectanceMap", 0.0), ("HasEmissiveMap", 0.0), ("Roughness", rough)] {
            var(&mut m, k, &[x]);
        }
        var(&mut m, "Base_Basecolor", &[tint[0], tint[1], tint[2], 1.0]);
        var(&mut m, "Base_UVscale", &[1.0, 1.0]);
        var(&mut m, "Base_UVpan", &[0.0, 0.0]);
        for (i, n) in ["Red", "Green", "Blue"].iter().enumerate() {
            let on = l[i].is_some();
            let (pic, size) = l[i].clone().unwrap_or_default();
            let f = on as u8 as f32;
            slot(&mut m, &format!("{n}_BaseColorMap"), &pic.albedo);
            slot(&mut m, &format!("{n}_NormalMap"), &pic.normal);
            slot(&mut m, &format!("{n}_RoughnessMap"), &pic.rough);
            let (hn, hr) = (!pic.normal.is_empty() as u8 as f32, !pic.rough.is_empty() as u8 as f32);
            // (the shader adds 0.01 to the scale)
            let s = if on { (1.0 / size - 0.01).max(0.001) } else { 1.0 };
            var(&mut m, &format!("{n}_TriplanarScale"), &[s, s, s]);
            let lr = if on && pic.mean_rough > 0.0 { pic.mean_rough } else { rough };
            for (k, x) in [("Enable", f), ("HasBaseColorMap", f), ("Triplanar", f), ("WorldAlign", f), ("UVchannel", 0.0), ("RotateUV", 0.0), ("UVcropU", 0.0), ("UVcropV", 0.0),
                ("HasNormalMap", hn), ("HasRoughnessMap", hr), ("HasAmbientOcclusionMap", 0.0), ("HasMetalnessMap", 0.0), ("HasHeightMap", 0.0), ("HasOpacityMap", 0.0),
                ("HasDetailMaskMap", 0.0), ("HasEmissiveMap", 0.0), ("Roughness", lr), ("AmbientOcclusion", 1.0), ("Reflectance", 0.5), ("Metalness", 0.0),
                ("NormalScale", 1.0), ("BlendContrast", 0.0), ("HeightPow", 0.0)] {
                var(&mut m, &format!("{n}_{k}"), &[x]);
            }
            let c = if i == 2 && !on { RUBBER_TONE * LAYER_MEAN } else { 1.0 };
            var(&mut m, &format!("{n}_Basecolor"), &[c, c, c, 1.0]);
            var(&mut m, &format!("{n}_UVscale"), &[1.0, 1.0]);
            var(&mut m, &format!("Modulation_{n}BaseColor"), &[1.0]);
            var(&mut m, &format!("Modulation_{n}Roughness"), &[0.0]);
            for k in ["AmbientOcclusion", "BaseColor", "Height", "LightWrap", "Metalness", "MicroFiber", "MicroShadows", "Normal", "Reflectance", "Roughness"] {
                var(&mut m, &format!("{n}Ignore_{k}"), &[0.0]);
            }
        }
        slot(&mut m, "SpatMap", splat);
        let any = l.iter().any(|x| x.is_some()) as u8 as f32;
        for (k, x) in [("Splatmap_UseConstant", splat.is_empty() as u8 as f32), ("Splatmap_UseVertexInsteadOfTexture", 0.0), ("Splatmap_AddVertexColor", 0.0),
            ("Splatmap_MultiplyVertexColor", 0.0), ("Splatmap_UVchannel", 0.0), ("Splatmap_RotateUV", 0.0), ("Splatmap_UVcropU", 0.0), ("Splatmap_UVcropV", 0.0),
            ("Splatmap_MultiplyBaseColor", 0.0), ("Splatmap_MultiplyRoughness", 0.0), ("Splatmap_MultiplyAmbientOcclusion", 0.0), ("Splatmap_UseMultiply", 0.0),
            ("Splatmap_UseHeightBlend", 0.0), ("Splatmap_DisableRestrictBlendToTwoLayers", 1.0),
            ("Detail_Enable", any), ("Detail_BaseColor", any), ("Detail_BaseColorMultiplier", 1.0 / LAYER_MEAN), ("Detail_UseDetailMasks", 0.0),
            ("Detail_Normal", 0.0), ("Detail_AmbientOcclusion", 0.0), ("Detail_Roughness", 0.0), ("Detail_Metalness", 0.0), ("Detail_Emissive", 0.0), ("Detail_HasMap", 0.0),
            ("Detail_HasNormalMap", 0.0), ("Detail_ModulateBaseColor", 0.0), ("Detail_ModulateRoughness", 0.0), ("Detail_ModulateAmbientOcclusion", 0.0),
            ("Variation_Enable", 0.0), ("Imperfections_Enable", 0.0), ("InteriorMapping_Enable", 0.0),
            ("Vertex_UseVertexAmbientOcclusion", 1.0), ("Vertex_AmbientOcclusionChannel", 3.0), ("Vertex_AmbientOcclusionIntensity", 255.0),
            ("Vertex_AmbientOcclusionOffset", 0.0), ("Vertex_UseVertexVariation", 0.0), ("Vertex_UseVertexEmissiveMask", 0.0)] {
            var(&mut m, k, &[x]);
        }
        let c = if splat.is_empty() && l[0].is_some() { [1.0, 0.0, 0.0, 0.0] } else { [0.0; 4] };
        var(&mut m, "Splatmap_Constant", &c);
        var(&mut m, "Splatmap_UVscale", &[1.0, 1.0]);
        var(&mut m, "Splatmap_UVpan", &[0.0, 0.0]);
        var(&mut m, "Splatmap_VertexColorScale", &[0.0, 0.0, 0.0, 0.0]);
        let a = [0, 1, 2].map(|k| base.mean[k] * tint[k]);
        self.put(name, m, MatInfo { albedo: a, opaque: true, foliage: false, emissive: false, shader: "DynamicTrackMultilayer" })
    }

    /// Encode and write the queued pictures.
    pub fn flush(&mut self) -> Result<()> {
        let d = self.out.join("textures");
        std::fs::create_dir_all(&d)?;
        let jobs = std::mem::take(&mut self.jobs);
        let fresh = std::mem::take(&mut self.fresh);
        let mut keep: std::collections::BTreeMap<String, (Vec<u8>, Vec<u8>)> = Default::default();
        let wanted: std::collections::BTreeSet<&String> = fresh.iter().flat_map(|f| &f.2).collect();
        for (n, h, m) in std::mem::take(&mut self.kept) {
            self.bytes += m.len();
            self.textures += 1;
            let (hp, mp) = (d.join(format!("{n}.texture")), d.join(format!("{n}.texturemips")));
            // (the header last: a picture cut short has none)
            if self.look && std::fs::read(&hp).is_ok_and(|b| b == h) && std::fs::metadata(&mp).is_ok_and(|x| x.len() == m.len() as u64) {
                continue;
            }
            std::fs::write(mp, m)?;
            std::fs::write(hp, h)?;
        }
        for part in jobs.chunks(rayon::current_num_threads().clamp(1, 4)) {
            let enc: Vec<(&String, texture::Encoded)> = part.par_iter().map(|(n, img, f, s)| (n, texture::encode(img, *f, *s, &format!("texture/{n}.png")))).collect();
            for (n, e) in enc {
                self.bytes += e.mips.len();
                self.textures += 1;
                std::fs::write(d.join(format!("{n}.texture")), &e.header)?;
                std::fs::write(d.join(format!("{n}.texturemips")), &e.mips)?;
                if wanted.contains(n) {
                    keep.insert(n.clone(), (e.header, e.mips));
                }
            }
        }
        for (name, pic, stems) in fresh {
            let files: Option<Vec<_>> = stems.iter().map(|s| keep.remove(s).map(|(h, m)| (s.clone(), h, m))).collect();
            if let Some(files) = files {
                shelf::keep_picture(&name, &shelf::Kept { pic, files });
            }
        }
        Ok(())
    }

    pub fn finish(&mut self) -> Result<usize> {
        self.flush()?;
        let d = self.out.join("materials");
        std::fs::create_dir_all(&d)?;
        for (n, m) in &self.mats {
            std::fs::write(d.join(format!("{n}.material")), m.encode())?;
        }
        Ok(self.mats.len())
    }

    /// (a colour picture without relief, e.g. the ground's large one)
    pub fn plain(&mut self, stem: &str, img: Image, mean: C3, size: [f32; 2]) -> Pic {
        let albedo = self.image(stem, img, if self.quick { Fmt::Bc1D } else { Fmt::Bc7 }, true);
        let p = Pic { albedo, mean, size, mean_rough: 0.9, ..Default::default() };
        self.pics.insert(stem.into(), p.clone());
        p
    }
}

/// Mean linear colour of an sRGB image (for imported pictures).
pub fn mean_of(img: &Image) -> C3 {
    let mut s = [0f64; 3];
    let mut w = 0.0;
    for p in img.px.chunks_exact(4) {
        let a = p[3] as f64 / 255.0;
        for k in 0..3 {
            s[k] += crate::track::textures::lin(p[k]) as f64 * a;
        }
        w += a;
    }
    let _ = paint::luma;
    s.map(|x| (x / f64::max(w, 1e-9)) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cut-out picture needs the engine's own switch besides the shader's
    /// variable (validate::render_state_problems).
    #[test]
    fn cut_outs_are_cut_out() {
        let content = crate::io::gamedir::evo_content();
        let pkg = crate::io::kspkg::Pkg::open(&content).ok();
        let mut s = Store::new("t", Path::new("."), pkg.as_ref());
        let p = Pic { albedo: "a".into(), mean: [0.2; 3], ..Default::default() };
        for (n, l) in [("solid", Look::Solid), ("cut", Look::Cut), ("leaves", Look::Leaves)] {
            s.thing(n, &p, [1.0; 3], 0.8, 0.0, l);
        }
        for (n, m) in &s.mats {
            assert_eq!(crate::validate::render_state_problem(m), None, "{n}");
            assert_eq!((m.varint(2).unwrap_or(0), m.varint(6).unwrap_or(0)), if n == "solid" { (0, 0) } else { (1, 2) }, "{n}");
        }
        if pkg.is_some() {
            let m = &s.mats.last().unwrap().1;
            assert_eq!((m.str(1).as_deref(), m.varint(102), m.varint(14)), (Some("Subsurface"), Some(1), Some(1)));
        }
    }
}
