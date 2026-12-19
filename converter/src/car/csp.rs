//! The car's Custom Shaders Patch config applied to the kn5 before any
//! stage reads it, so every AC1 -> EVO rule (materials, paint, glass,
//! lamps, LODs) sees the car as CSP draws it.
//!
//! - `[SHADER_REPLACEMENT_...]`: the meshes picked by `MESHES` (node names)
//!   or `MATERIALS` (material names) - the union, `?` / `*` match any run of
//!   characters, case ignored - get `SHADER`, `PROP_n = name, v[, v ...]`
//!   (any `PROP_*` key: `PROP_...`, `PROP_0_KSDIFFUSE`), `RESOURCE_n = slot`
//!   with `RESOURCE_TEXTURE_n` (a kn5 texture), `RESOURCE_FILE_n` (a file
//!   beside the config) or `RESOURCE_COLOR_n` (a solid colour), `BLEND_MODE`
//!   (OPAQUE / ALPHA_BLEND / ALPHA_TEST = kn5 0 / 1 / 2), `IS_VISIBLE` and
//!   `IS_RENDERABLE`. A material shared with meshes the section does not
//!   pick is copied (same name) for the picked ones.
//! - `[MESH_ADJUSTMENT_...]`: `IS_RENDERABLE = 0` / `IS_ACTIVE = 0` leave the
//!   meshes out, as CSP does (`MOVE_TO` reparents for animation: ignored).
//!
//! Left out: sections switched off (`ACTIVE = 0`) or limited to `SKINS`,
//! values that are CSP expressions (`$...`), `{...}` filter queries, the
//! `MATERIAL_*` templates of CSP's own library (their values are inipp
//! expressions over CSP's PBR shaders) and `[MODEL_REPLACEMENT_...]`
//! `HIDE` (it always comes with a replacement model we do not load).

use std::path::Path;

use crate::ac1::kn5::{Kn5, Material, Mesh, Node, NodeKind, Prop, Texture};
use crate::car::fx::{self, CspSection};
use crate::det::HashMap;

/// Apply the CSP config of the AC1 car folder `dir` (named `folder`) to
/// `k` (LOD0 or any LOD kn5 of that car). Notes for the report.
/// `ACECONV_NO_CSP=1` skips it (before / after comparisons).
pub fn apply(dir: &Path, folder: &str, k: &mut Kn5) -> Vec<String> {
    if std::env::var_os("ACECONV_NO_CSP").is_some_and(|v| v == "1") {
        return Vec::new();
    }
    let Some((path, secs)) = fx::csp_config_at(dir, folder) else { return Vec::new() };
    apply_sections(&secs, path.parent(), k)
}

/// CSP's name filter: `?` and `*` stand for any run of characters
/// (`MATERIALS = ?` is every material, `?GLASS?` any name holding GLASS);
/// case ignored.
pub fn glob(pat: &str, name: &str) -> bool {
    fn m(p: &[u8], n: &[u8]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some(b'?') | Some(b'*') => m(&p[1..], n) || (!n.is_empty() && m(p, &n[1..])),
            Some(a) => n.first().is_some_and(|b| a.eq_ignore_ascii_case(b)) && m(&p[1..], &n[1..]),
        }
    }
    m(pat.as_bytes(), name.as_bytes())
}

/// The patterns of a `MESHES` / `MATERIALS` value: comma separated, quotes
/// dropped; filter queries (`{...}`), expressions and `x:y` references are
/// not names and stay out.
fn patterns(v: Option<&str>) -> Vec<String> {
    v.unwrap_or("").split(',').map(|s| s.trim().trim_matches('"').trim().to_string())
        .filter(|s| !s.is_empty() && !s.contains(['{', '}', '$', ':']))
        .collect()
}

/// The last value of key `k` (CSP: a later key overrides an earlier one).
fn last<'s>(s: &'s CspSection, k: &str) -> Option<&'s str> {
    s.keys.iter().rev().find(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str())
}

/// A CSP boolean: 0 / false / off / no are false; an expression counts as
/// true (they mostly test for a newer CSP).
fn flag(v: &str) -> bool {
    !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no")
}

fn active(s: &CspSection) -> bool {
    last(s, "ACTIVE").map_or(true, flag)
}

/// A CSP colour value: numbers (`1` = white, `1, 0, 0`, `r, g, b, a`) or
/// `#rrggbb`; RGBA in 0..1.
fn colour(v: &str) -> Option<[f32; 4]> {
    let v = v.trim();
    if let Some(h) = v.strip_prefix('#') {
        let h = h.split(|c: char| !c.is_ascii_hexdigit()).next().unwrap_or("");
        if h.len() < 6 {
            return None;
        }
        let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(|x| x as f32 / 255.0);
        return Some([c(0)?, c(2)?, c(4)?, if h.len() >= 8 { c(6)? } else { 1.0 }]);
    }
    let n = fx::nums(v);
    match n.len() {
        0 => None,
        1 | 2 => Some([n[0], n[0], n[0], 1.0]),
        3 => Some([n[0], n[1], n[2], 1.0]),
        _ => Some([n[0], n[1], n[2], n[3]]),
    }
}

/// A 4 x 4 uncompressed 32-bit DDS of one colour (what `RESOURCE_COLOR`
/// binds), readable by `texture::decode_dds`.
fn solid_dds(c: [f32; 4]) -> Vec<u8> {
    let px = c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8);
    let mut b = vec![0u8; 128];
    let put = |b: &mut Vec<u8>, o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
    b[0..4].copy_from_slice(b"DDS ");
    put(&mut b, 4, 124);
    put(&mut b, 8, 0x100f); // caps | height | width | pitch | pixel format
    put(&mut b, 12, 4);
    put(&mut b, 16, 4);
    put(&mut b, 20, 16);
    put(&mut b, 76, 32);
    put(&mut b, 80, 0x41); // RGB + alpha
    put(&mut b, 88, 32);
    put(&mut b, 92, 0x0000_00ff);
    put(&mut b, 96, 0x0000_ff00);
    put(&mut b, 100, 0x00ff_0000);
    put(&mut b, 104, 0xff00_0000);
    put(&mut b, 108, 0x1000);
    for _ in 0..16 {
        b.extend_from_slice(&px);
    }
    b
}

/// What one section does to the materials of its meshes.
#[derive(Default)]
struct MatEdit {
    shader: Option<String>,
    props: Vec<(String, Vec<f32>)>,
    /// (slot, kn5 texture name)
    textures: Vec<(String, String)>,
    blend: Option<u8>,
}

impl MatEdit {
    fn is_empty(&self) -> bool {
        self.shader.is_none() && self.props.is_empty() && self.textures.is_empty() && self.blend.is_none()
    }

    fn apply(&self, m: &mut Material) {
        if let Some(s) = &self.shader {
            m.shader = s.clone();
        }
        for (name, v) in &self.props {
            let i = match m.props.iter().position(|(n, _)| n == name) {
                Some(i) => i,
                None => {
                    m.props.push((name.clone(), Prop { value: 0.0, v2: [0.0; 2], v3: [0.0; 3], v4: [0.0; 4] }));
                    m.props.len() - 1
                }
            };
            // the shader reads the field of its variable's type: one number
            // fills them all (`ksEmissive, 2` is (2, 2, 2)), more fill the
            // vectors they reach
            let p = &mut m.props[i].1;
            let x = |j: usize| if v.len() == 1 { v[0] } else { v[j] };
            p.value = v[0];
            p.v2 = [x(0), x(1)];
            if v.len() == 1 || v.len() >= 3 {
                p.v3 = [x(0), x(1), x(2)];
            }
            if v.len() == 1 || v.len() >= 4 {
                p.v4 = [x(0), x(1), x(2), x(3)];
            }
        }
        for (slot, tex) in &self.textures {
            match m.textures.iter_mut().find(|(s, _)| s == slot) {
                Some(t) => t.1 = tex.clone(),
                None => m.textures.push((slot.clone(), tex.clone())),
            }
        }
        if let Some(b) = self.blend {
            m.blend_mode = b;
        }
    }
}

struct MeshRef<'b, 'a> {
    name: &'b str,
    active: &'b mut bool,
    mesh: &'b mut Mesh<'a>,
}

fn collect<'b, 'a>(n: &'b mut Node<'a>, out: &mut Vec<MeshRef<'b, 'a>>) {
    let Node { name, active, kind, children } = n;
    if let NodeKind::Mesh(m) = kind {
        out.push(MeshRef { name: name.as_str(), active, mesh: m });
    }
    for c in children.iter_mut() {
        collect(c, out);
    }
}

/// A texture for `RESOURCE_*_n`: an existing kn5 texture, else one added
/// to `textures` (a file beside the config, or a solid colour). Added
/// texture bytes are leaked to live as long as the kn5 map they join (a
/// few hundred bytes per colour; two fleet cars name a file).
fn resource(s: &CspSection, n: &str, dir: Option<&Path>, textures: &mut Vec<Texture<'_>>) -> Option<String> {
    let has = |t: &Vec<Texture<'_>>, name: &str| t.iter().any(|x| x.active && x.name.eq_ignore_ascii_case(name));
    if let Some(t) = last(s, &format!("RESOURCE_TEXTURE_{n}")).map(|v| v.trim().trim_matches('"')) {
        return (!t.contains('$') && has(textures, t)).then(|| t.to_string());
    }
    if let Some(f) = last(s, &format!("RESOURCE_FILE_{n}")).map(|v| v.trim().trim_matches('"')) {
        if f.is_empty() || f.contains('$') {
            return None;
        }
        let name = format!("csp_file_{}", f.replace(['/', '\\'], "_"));
        if !has(textures, &name) {
            let b = std::fs::read(dir?.join(f)).ok()?;
            crate::io::texture::decode_any(&b).ok()?;
            textures.push(Texture { active: true, name: name.clone(), data: Box::leak(b.into_boxed_slice()) });
        }
        return Some(name);
    }
    let c = last(s, &format!("RESOURCE_COLOR_{n}")).filter(|v| !v.contains('$')).and_then(colour)?;
    let q = c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8);
    let name = format!("csp_color_{:02x}{:02x}{:02x}{:02x}.dds", q[0], q[1], q[2], q[3]);
    if !has(textures, &name) {
        textures.push(Texture { active: true, name: name.clone(), data: Box::leak(solid_dds(c).into_boxed_slice()) });
    }
    Some(name)
}

fn mat_edit(s: &CspSection, dir: Option<&Path>, textures: &mut Vec<Texture<'_>>) -> MatEdit {
    let mut e = MatEdit::default();
    // only AC1's own shaders (ks*): the material rules know those; a CSP
    // shader (smDigitalScreen, smCarPaint, nePBR...) keeps the kn5 one and
    // still takes the section's props and textures
    if let Some(v) = last(s, "SHADER").map(|v| v.trim().trim_matches('"')).filter(|v| v.len() > 2 && v[..2].eq_ignore_ascii_case("ks") && !v.contains('$')) {
        e.shader = Some(v.to_string());
    }
    // a repeated key overrides the earlier one (nohesi_audi_rs3_saloon_vlct
    // EXT_TL_LIGHT: `PROP_5 = ksAmbient, 0.3` then `PROP_5 =
    // fresnelMaxLevel, 0.33`); `PROP_...` numbers itself, every one counts
    let keys = s.keys.iter().enumerate()
        .filter(|(i, (k, _))| k.ends_with("...") || !s.keys[i + 1..].iter().any(|(k2, _)| k2.eq_ignore_ascii_case(k)))
        .map(|(_, kv)| kv);
    for (k, v) in keys {
        let ku = k.to_ascii_uppercase();
        if ku.starts_with("PROP_") && !v.contains('$') {
            let (name, rest) = v.split_once(',').unwrap_or((v.as_str(), ""));
            let name = name.trim().trim_matches('"');
            let nums = fx::nums(rest);
            if !name.is_empty() && !nums.is_empty() && nums.iter().all(|x| x.is_finite()) {
                e.props.retain(|(n, _)| n != name);
                e.props.push((name.to_string(), nums));
            }
        }
        // RESOURCE_n = slot (not RESOURCE_FILE_n / _TEXTURE_n / _COLOR_n)
        if let Some(n) = ku.strip_prefix("RESOURCE_").filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            let slot = v.trim().trim_matches('"');
            if slot.is_empty() || slot.contains('$') {
                continue;
            }
            if let Some(t) = resource(s, n, dir, textures) {
                e.textures.retain(|(a, _)| a != slot);
                e.textures.push((slot.to_string(), t));
            }
        }
    }
    e.blend = match last(s, "BLEND_MODE").map(|v| v.trim().to_ascii_uppercase()).as_deref() {
        Some("OPAQUE") => Some(0),
        Some("ALPHA_BLEND") => Some(1),
        Some("ALPHA_TEST") => Some(2),
        _ => None,
    };
    e
}

/// `apply` over parsed sections; `dir`: the config's folder (for
/// `RESOURCE_FILE_n`).
pub fn apply_sections(secs: &[CspSection], dir: Option<&Path>, k: &mut Kn5) -> Vec<String> {
    let Kn5 { textures, materials, root, .. } = k;
    let mut meshes = Vec::new();
    collect(root, &mut meshes);
    let (mut n_sr, mut n_mats, mut n_copies, mut shown, mut hidden) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut skipped = 0usize;
    for s in secs {
        let replace = s.name.starts_with("SHADER_REPLACEMENT");
        let adjust = s.name.starts_with("MESH_ADJUSTMENT");
        if !replace && !adjust {
            continue;
        }
        if !active(s) || last(s, "SKINS").is_some() {
            skipped += 1;
            continue;
        }
        let mesh_pats = patterns(last(s, "MESHES"));
        let mat_pats = if replace { patterns(last(s, "MATERIALS")) } else { Vec::new() };
        let picked: Vec<usize> = (0..meshes.len()).filter(|&i| {
            let r = &meshes[i];
            mesh_pats.iter().any(|p| glob(p, r.name))
                || (!mat_pats.is_empty() && materials.get(r.mesh.material_id as usize).is_some_and(|m| mat_pats.iter().any(|p| glob(p, &m.name))))
        }).collect();
        if picked.is_empty() {
            continue;
        }
        let mut did = false;
        // visibility
        let vis = |k: &str| last(s, k).filter(|v| !v.contains('$')).map(flag);
        let (visible, renderable, on) = if replace { (vis("IS_VISIBLE"), vis("IS_RENDERABLE"), None) } else { (None, vis("IS_RENDERABLE"), vis("IS_ACTIVE")) };
        for &i in &picked {
            let r = &mut meshes[i];
            let was = *r.active && r.mesh.visible && r.mesh.renderable;
            if let Some(v) = visible {
                r.mesh.visible = v;
            }
            if let Some(v) = renderable {
                r.mesh.renderable = v;
            }
            if let Some(v) = on {
                *r.active = v;
            }
            let now = *r.active && r.mesh.visible && r.mesh.renderable;
            if was != now {
                did = true;
                if now { shown += 1 } else { hidden += 1 }
            }
        }
        if replace {
            let e = mat_edit(s, dir, textures);
            if !e.is_empty() {
                // material id -> (meshes using it, picked meshes using it)
                let mut users: HashMap<i32, (usize, Vec<usize>)> = HashMap::default();
                for (i, r) in meshes.iter().enumerate() {
                    users.entry(r.mesh.material_id).or_insert((0, Vec::new())).0 += 1;
                    if picked.binary_search(&i).is_ok() {
                        users.get_mut(&r.mesh.material_id).unwrap().1.push(i);
                    }
                }
                let mut ids: Vec<i32> = users.iter().filter(|(_, u)| !u.1.is_empty()).map(|(id, _)| *id).collect();
                ids.sort_unstable();
                for id in ids {
                    let Some(m) = materials.get(id as usize) else { continue };
                    let (all, mine) = &users[&id];
                    if mine.len() == *all {
                        e.apply(&mut materials[id as usize]);
                    } else {
                        let mut c = m.clone();
                        e.apply(&mut c);
                        materials.push(c);
                        let nid = (materials.len() - 1) as i32;
                        for &i in mine {
                            meshes[i].mesh.material_id = nid;
                        }
                        n_copies += 1;
                    }
                    n_mats += 1;
                }
                did = true;
            }
        }
        if did {
            n_sr += 1;
        }
    }
    let mut notes = Vec::new();
    if n_sr > 0 || skipped > 0 {
        notes.push(format!(
            "csp: {n_sr} shader-replacement / mesh-adjustment sections applied ({n_mats} material edits, {n_copies} split from shared materials, {hidden} meshes hidden, {shown} shown){}",
            if skipped > 0 { format!("; {skipped} switched off or per-skin, skipped") } else { String::new() }
        ));
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csp_globs() {
        assert!(glob("?", "EXT_Body"));
        assert!(glob("?GLASS?", "ext_glass_front"));
        assert!(glob("EXT_GLASS_?", "EXT_GLASS_3"));
        assert!(glob("g_WIPER?", "g_WIPER"));
        assert!(!glob("EXT_WINDOW", "EXT_WINDOWS"));
        assert_eq!(patterns(Some("a, \"b\", {lod:A}, DRIVER:x, $v")), vec!["a", "b"]);
    }

    #[test]
    fn colours() {
        assert_eq!(colour("1"), Some([1.0, 1.0, 1.0, 1.0]));
        assert_eq!(colour("0, .25, 1"), Some([0.0, 0.25, 1.0, 1.0]));
        assert_eq!(colour("#ff0000"), Some([1.0, 0.0, 0.0, 1.0]));
        let img = crate::io::texture::decode_dds(&solid_dds([1.0, 0.0, 0.5, 1.0])).unwrap();
        assert_eq!((img.w, img.h), (4, 4));
        assert_eq!(&img.px[0..4], &[255, 0, 128, 255]);
    }

    fn mat(name: &str) -> Material {
        let p = |v: f32| Prop { value: v, v2: [0.0; 2], v3: [0.0; 3], v4: [0.0; 4] };
        Material { name: name.into(), shader: "ksPerPixel".into(), blend_mode: 0, alpha_tested: false, depth_mode: 0, props: vec![("ksSpecular".into(), p(0.1)), ("ksAmbient".into(), p(0.3))], textures: vec![("txDiffuse".into(), "a.dds".into())] }
    }

    fn mesh_node(name: &str, mat: i32) -> Node<'static> {
        Node {
            kind: NodeKind::Mesh(Mesh { cast_shadows: true, visible: true, transparent: false, skin_bones: Vec::new(), vertex_count: 0, stride: 11, vertex_bytes: &[], index_bytes: &[], material_id: mat, layer: 0, lod_in: 0.0, lod_out: 0.0, renderable: true }),
            name: name.into(),
            active: true,
            children: Vec::new(),
        }
    }

    fn mesh_of<'n, 'a>(k: &'n Kn5<'a>, i: usize) -> &'n Mesh<'a> {
        match &k.root.children[i].kind {
            NodeKind::Mesh(m) => m,
            _ => unreachable!(),
        }
    }

    #[test]
    fn fleet_sections_apply() {
        let mut k = Kn5 {
            version: 6,
            textures: vec![Texture { active: true, name: "a.dds".into(), data: &[] }],
            materials: vec![mat("EXT_Carbon"), mat("EXT_REFLECTOR_REAR"), mat("INT_HEADSUP_DISPLAY"), mat("EXT_PLASTIC")],
            root: Node { kind: NodeKind::Transform([0.0; 16]), name: "root".into(), active: true, children: vec![mesh_node("body_carbon", 0), mesh_node("reflector", 1), mesh_node("hud", 2), mesh_node("EXT_WIPER_L_0", 3), mesh_node("trim", 3)] },
        };
        k.materials[2].blend_mode = 1;
        if let NodeKind::Mesh(m) = &mut k.root.children[2].kind {
            m.visible = false;
        }
        // ks_ford_gt40 / nohesi / bmw fleet configs, trimmed
        let secs = fx::parse_csp(
            "[SHADER_REPLACEMENT_0]\nMATERIALS = EXT_Carbon\nPROP_0 = ksSpecular, 0.25\nPROP_1 = ksSpecularEXP, 60\nPROP_... = fresnelMaxLevel, 0.3\nPROP_2 = ksAmbient, 0.9\nPROP_2 = fresnelC, 0.2\n\
             [SHADER_REPLACEMENT_...]\nMATERIALS =EXT_REFLECTOR_REAR\nPROP_... = extBounceBack, 1\nRESOURCE_0=txDiffuse\nRESOURCE_COLOR_0=1,0,0\nPROP_...=ksEmissive,2\n\
             [SHADER_REPLACEMENT_...]\nMATERIALS =INT_HEADSUP_DISPLAY\nIS_VISIBLE=1\nBLEND_MODE = ALPHA_TEST\nSHADER=smDigitalScreen\n\
             [SHADER_REPLACEMENT_...]\nACTIVE = 0\nMATERIALS = ?\nSHADER = ksBroken\n\
             [SHADER_REPLACEMENT_...]\nMESHES = trim\nSHADER = ksPerPixelNM\nPROP_0 = ksAmbient, $\" 0.5 * $X \"\n\
             [MESH_ADJUSTMENT_...]\nMESHES = EXT_WIPER_?\nMOVE_TO = modelRoot:y\n\
             [MESH_ADJUSTMENT_...]\nMESHES = reflector\nIS_RENDERABLE = 0\n",
        );
        let notes = apply_sections(&secs, None, &mut k);
        let c = &k.materials[0];
        assert_eq!((c.prop("ksSpecular").unwrap().value, c.prop("ksSpecularEXP").unwrap().value, c.prop("fresnelMaxLevel").unwrap().value), (0.25, 60.0, 0.3));
        // PROP_2 given twice: the later one wins, ksAmbient stays
        assert_eq!((c.prop("fresnelC").unwrap().value, c.prop("ksAmbient").unwrap().value), (0.2, 0.3));
        // a solid red texture bound to txDiffuse
        let t = k.materials[1].texture("txDiffuse").unwrap().to_string();
        assert_eq!(t, "csp_color_ff0000ff.dds");
        assert_eq!(k.materials[1].prop("ksEmissive").unwrap().v3, [2.0; 3]);
        let tx = k.textures.iter().find(|x| x.name == t).unwrap();
        assert_eq!(&crate::io::texture::decode_dds(tx.data).unwrap().px[0..4], &[255, 0, 0, 255]);
        // the HUD shown, cut out
        assert!(mesh_of(&k, 2).visible);
        assert_eq!(k.materials[2].blend_mode, 2);
        assert_eq!(k.materials[2].shader, "ksPerPixel");
        // the switched-off section changed nothing
        assert!(k.materials.iter().all(|m| m.shader != "ksBroken"));
        // `trim` shares EXT_PLASTIC with the wiper: a copy for trim only; the
        // expression prop is left alone
        assert_eq!(k.materials.len(), 5);
        assert_eq!(mesh_of(&k, 4).material_id, 4);
        assert_eq!(k.materials[4].shader, "ksPerPixelNM");
        assert_eq!(k.materials[4].prop("ksAmbient").unwrap().value, 0.3);
        assert_eq!(k.materials[3].shader, "ksPerPixel");
        // MOVE_TO alone hides nothing; IS_RENDERABLE = 0 does
        assert!(mesh_of(&k, 3).renderable);
        assert!(!mesh_of(&k, 1).renderable);
        assert!(notes[0].contains("1 meshes hidden, 1 shown); 1 switched off"), "{notes:?}");
    }
}
