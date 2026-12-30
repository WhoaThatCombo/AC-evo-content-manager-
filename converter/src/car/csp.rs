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
//! - `[Material_...]` sections: instances of the material templates of
//!   CSP's library (`[INCLUDE: common/materials_*.ini]`, read from the AC1
//!   install's `extension\config\cars\common`) or of the car's own
//!   `[TEMPLATE: ...]`s, expanded as inipp does (`EXTENDS`, `@MIXIN`,
//!   `@OUTPUT`, `[DEFAULTS]` and `[INCLUDE]` variables, `$Var` /
//!   `${Var:filter}` references and the `$" ... "` Lua expressions the
//!   library uses) into the SHADER_REPLACEMENT sections CSP applies; see
//!   `translate` for what of each family reaches the kn5. `$` values of
//!   plain sections are evaluated the same way.
//!
//! Left out: sections switched off (`ACTIVE = 0`) or limited to `SKINS`,
//! expressions the evaluator does not know (a car's own `[FUNCTION]`s, Lua
//! beyond the library's expressions), `{...}` filter queries, CSP library
//! textures (`common/carbon.png`: packed inside CSP, not loose files) and
//! `[MODEL_REPLACEMENT_...]` `HIDE` (it always comes with a replacement
//! model we do not load).

use std::path::Path;

use crate::ac1::kn5::{Kn5, Material, Mesh, Node, NodeKind, Prop, Texture};
use crate::car::fx::{self, CspSection};
use crate::car::materials::{self, Finish};
use crate::det::HashMap;

/// Apply the CSP config of the AC1 car folder `dir` (named `folder`) to
/// `k` (LOD0 or any LOD kn5 of that car), where AC1's shader takes a part's
/// opacity from (`materials::normal_alpha`, `scale_alpha`) and which glass is a lamp's
/// (`covers::mark`). Notes for the report.
/// `ACECONV_NO_CSP=1` skips it (before / after comparisons).
pub fn apply(dir: &Path, folder: &str, k: &mut Kn5) -> Vec<String> {
    let mut notes = apply_config(dir, folder, k);
    materials::normal_alpha(k);
    materials::scale_alpha(k);
    notes.extend(crate::car::covers::mark(k));
    notes
}

fn apply_config(dir: &Path, folder: &str, k: &mut Kn5) -> Vec<String> {
    if std::env::var_os("ACECONV_NO_CSP").is_some_and(|v| v == "1") {
        return Vec::new();
    }
    let Some((path, _)) = fx::csp_config_at(dir, folder) else { return Vec::new() };
    // <ac1>\content\cars\<folder> -> <ac1>\extension\config\cars
    let lib = dir.parent().and_then(|p| p.parent()).and_then(|p| p.parent()).map(|r| r.join("extension").join("config").join("cars"));
    let raw = load_config(&path, lib.as_deref());
    let (secs, mut notes) = expand(raw, path.parent());
    notes.splice(0..0, apply_sections(&secs, path.parent(), k));
    always_lit(&secs, k);
    if !path.starts_with(dir) {
        for m in k.materials.iter_mut().filter(|m| m.props.iter().any(|(n, _)| n.starts_with(materials::OWN_LIGHT))) {
            m.props.push((materials::SHARED_CONFIG.into(), Prop { value: 1.0, v2: [0.0; 2], v3: [0.0; 3], v4: [0.0; 4] }));
        }
    }
    notes
}

/// Mark the materials a config keeps lit whatever the switches (an
/// `[EMISSIVE_LIGHT_...]` whose OFF_COLOR is its COLOR, on `material:` or on
/// every mesh of it): AC1 adds the colour to the light on the texture. The
/// ambient light strips of 30 cars (nohesi_bmw_g87_adro's int_light_paint1:
/// ksAmbient and ksDiffuse 0.03, COLOR and OFF_COLOR 6) were black.
fn always_lit(secs: &[CspSection], k: &mut Kn5) {
    let mut meshes = Vec::new();
    collect(&mut k.root, &mut meshes);
    for s in secs.iter().filter(|s| s.name.starts_with("EMISSIVE_LIGHT") && active(s)) {
        let level = |key: &str| {
            let v = fx::nums(last(s, key).unwrap_or(""));
            v.iter().take(3).copied().fold(0.0, f32::max) * v.get(3).copied().unwrap_or(1.0)
        };
        if level("OFF_COLOR") < 1.0 || last(s, "OFF_COLOR").map(str::trim) != last(s, "COLOR").map(str::trim) {
            continue;
        }
        let names: Vec<&str> = last(s, "NAME").unwrap_or("").split(',').map(str::trim).filter(|n| !n.is_empty()).collect();
        for (i, m) in k.materials.iter_mut().enumerate() {
            let mut own = meshes.iter().filter(|r| r.mesh.material_id == i as i32).peekable();
            let whole = names.iter().any(|n| n.strip_prefix("material:").is_some_and(|n| glob(n, &m.name)))
                || own.peek().is_some() && own.all(|r| names.iter().any(|n| glob(n, r.name)));
            if whole && m.prop(materials::ALWAYS_LIT).is_none() {
                m.props.push((materials::ALWAYS_LIT.into(), Prop { value: 1.0, v2: [0.0; 2], v3: [0.0; 3], v4: [0.0; 4] }));
            }
        }
    }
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
            // the kn5's own light stays beside the config's (`materials::Tone::lamp`)
            if name == "ksAmbient" || name == "ksDiffuse" {
                let own = format!("{}{name}", materials::OWN_LIGHT);
                if let Some(p) = m.prop(name).filter(|_| m.prop(&own).is_none()).cloned() {
                    m.props.push((own, p));
                }
            }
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
    // only AC1's own shaders (ks*) and CSP's glass (smGlass*, which the
    // material rules take as glass by name): the rules know those; another
    // CSP shader (smDigitalScreen, smCarPaint, nePBR...) keeps the kn5 one
    // and still takes the section's props and textures
    let known = |v: &str| (v.len() > 2 && v.as_bytes()[..2].eq_ignore_ascii_case(b"ks")) || v.to_ascii_lowercase().starts_with("smglass");
    if let Some(v) = last(s, "SHADER").map(|v| v.trim().trim_matches('"')).filter(|v| known(v) && !v.contains('$')) {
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

// ------------------------------------------------- CSP material templates --

/// CSP config text with a `$" ... "` expression spread over several lines
/// joined into one line, and comments (`;`, `//` outside quotes) dropped.
fn join_lines(text: &str) -> String {
    let mut out = String::new();
    let (mut open, mut joined) = (false, 0);
    for raw in text.lines() {
        let b = raw.as_bytes();
        let (mut q, mut by_dollar, mut end) = (open, open, b.len());
        for i in 0..b.len() {
            if b[i] == b'"' {
                if !q {
                    by_dollar = i > 0 && b[i - 1] == b'$';
                }
                q = !q;
            } else if !q && (b[i] == b';' || (b[i] == b'/' && b.get(i + 1) == Some(&b'/'))) {
                end = i;
                break;
            }
        }
        out.push_str(if open { raw[..end].trim() } else { raw[..end].trim_end() });
        open = q && by_dollar && joined < 40;
        if open {
            out.push(' ');
            joined += 1;
        } else {
            out.push('\n');
            joined = 0;
        }
    }
    out
}

/// The car's CSP config with its includes inlined in place: files beside
/// the config (any, as `fx::csp_config_at` reads them) and CSP's material
/// library (`materials_*.ini` from `lib`, the install's
/// `extension\config\cars`, or beside the library file including it). An
/// `[INCLUDE]` section's own keys (the include's parameters, e.g.
/// `CarPaintMaterial`) become an `@VARS` section. Each file once.
fn load_config(path: &Path, lib: Option<&Path>) -> Vec<CspSection> {
    let mut out = Vec::new();
    let mut seen = vec![path.to_path_buf()];
    load_into(path, path.parent(), lib, &mut out, &mut seen, 0);
    out
}

fn load_into(file: &Path, home: Option<&Path>, lib: Option<&Path>, out: &mut Vec<CspSection>, seen: &mut Vec<std::path::PathBuf>, depth: usize) {
    let Ok(b) = std::fs::read(file) else { return };
    for s in fx::parse_csp(&join_lines(&String::from_utf8_lossy(&b))) {
        let files: Vec<String> = match s.name.strip_prefix("INCLUDE:") {
            Some(f) => vec![f.trim().to_string()],
            None if s.name == "INCLUDE" => s.keys.iter().filter(|(k, _)| k.eq_ignore_ascii_case("INCLUDE")).map(|(_, v)| v.trim().trim_matches('"').to_string()).collect(),
            None => {
                out.push(s);
                continue;
            }
        };
        let vars: Vec<(String, String)> = s.keys.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("INCLUDE")).cloned().collect();
        if !vars.is_empty() {
            out.push(CspSection { name: "@VARS".into(), keys: vars });
        }
        if depth >= 6 {
            continue;
        }
        for f in files {
            let f = f.replace('\\', "/");
            let local = home.map(|h| h.join(&f)).filter(|p| p.is_file());
            let library = || {
                let name = Path::new(&f).file_name()?.to_str()?.to_ascii_lowercase();
                if !name.starts_with("materials_") {
                    return None;
                }
                [file.parent(), lib].into_iter().flatten().map(|d| d.join(&f)).find(|p| p.is_file())
            };
            let Some(p) = local.or_else(library) else { continue };
            let id = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            load_into(&p, home, lib, out, seen, depth + 1);
        }
    }
}

/// An inipp value: one item of a comma list, a Lua value, or a list.
#[derive(Clone, Debug, PartialEq)]
enum Val {
    Nil,
    Bool(bool),
    Num(f64),
    Str(String),
    List(Vec<Val>),
}

/// Evaluation failed or `discard()`ed: the key falls back to an earlier
/// definition, or is left out.
type R<T> = Result<T, ()>;

const DEPTH: u32 = 32;

fn fmt_num(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 { format!("{}", x as i64) } else { format!("{x}") }
}

impl Val {
    fn truthy(&self) -> bool {
        !matches!(self, Val::Nil | Val::Bool(false))
    }

    /// inipp's `:bool`: 0 / false / off / no / empty are false
    fn flag(&self) -> bool {
        match self {
            Val::Nil => false,
            Val::Bool(b) => *b,
            Val::Num(x) => *x != 0.0,
            Val::Str(s) => flag(s) && !s.trim().is_empty(),
            Val::List(v) => !v.is_empty(),
        }
    }

    fn num(&self) -> Option<f64> {
        match self {
            Val::Num(x) => Some(*x),
            Val::Str(s) => s.trim().parse().ok().filter(|x: &f64| x.is_finite()),
            _ => None,
        }
    }

    fn text(&self) -> String {
        match self {
            Val::Nil => String::new(),
            Val::Bool(b) => if *b { "1" } else { "0" }.into(),
            Val::Num(x) => fmt_num(*x),
            Val::Str(s) => s.clone(),
            Val::List(v) => v.iter().map(Val::text).collect::<Vec<_>>().join(", "),
        }
    }

    fn items(self) -> Vec<Val> {
        match self {
            Val::Nil => Vec::new(),
            Val::List(v) => v,
            x => vec![x],
        }
    }

    fn of(mut v: Vec<Val>) -> Val {
        match v.len() {
            0 => Val::Nil,
            1 => v.pop().unwrap(),
            _ => Val::List(v),
        }
    }
}

/// The items of a plain value: comma separated, numbers parsed, quotes dropped.
fn items_of(text: &str) -> Vec<Val> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    text.split(',').map(|s| {
        let t = s.trim();
        let t = t.strip_prefix('"').and_then(|x| x.strip_suffix('"')).or_else(|| t.strip_prefix('\'').and_then(|x| x.strip_suffix('\''))).unwrap_or(t);
        match t.parse::<f64>() {
            Ok(x) if x.is_finite() => Val::Num(x),
            _ => Val::Str(t.to_string()),
        }
    }).collect()
}

/// Variables outside the section: an `[INCLUDE]`'s parameters over the
/// library's `[DEFAULTS]`.
#[derive(Default)]
struct Globals {
    defaults: Vec<(String, String)>,
    vars: Vec<(String, String)>,
}

/// One section's variables: its keys in definition order (template chain
/// base first, the instance last), then the globals. Names are case
/// sensitive, as in inipp (`Materials` is a variable, `MATERIALS` the key
/// CSP reads).
struct Scope<'a> {
    keys: &'a [(String, String)],
    g: &'a Globals,
    /// variable lookups so far: a bound on configs that reference in circles
    steps: std::cell::Cell<u32>,
}

impl<'a> Scope<'a> {
    fn new(keys: &'a [(String, String)], g: &'a Globals) -> Self {
        Scope { keys, g, steps: std::cell::Cell::new(0) }
    }
}

/// A Lua expression of the library (`$" ... "`).
enum Ex {
    Lit(Val),
    /// a string literal; `$` references inside are substituted as text
    Str(String),
    /// `$Name` / `${Name:filters}`
    Ref(String),
    Call(String, Vec<Ex>),
    Bin(&'static str, Box<Ex>, Box<Ex>),
    Un(&'static str, Box<Ex>),
    Table(Vec<Ex>),
}

enum Tok {
    Num(f64),
    Str(String),
    Ref(String),
    Name(String),
    Sym(&'static str),
}

fn lex(s: &str) -> R<Vec<Tok>> {
    const SYMS: [&str; 19] = ["..", "==", "~=", "<=", ">=", "(", ")", "{", "}", ",", "+", "-", "*", "/", "%", "^", "#", "<", ">"];
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let st = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.' && b.get(i + 1) != Some(&b'.') || ((b[i] == b'e' || b[i] == b'E') && i > st) || ((b[i] == b'+' || b[i] == b'-') && matches!(b[i - 1], b'e' | b'E'))) {
                i += 1;
            }
            out.push(Tok::Num(s[st..i].parse().map_err(|_| ())?));
        } else if c == b'\'' {
            let e = s[i + 1..].find('\'').ok_or(())?;
            out.push(Tok::Str(s[i + 1..i + 1 + e].to_string()));
            i += e + 2;
        } else if c == b'$' {
            let n = if b.get(i + 1) == Some(&b'{') {
                s[i..].find('}').ok_or(())? + 1
            } else {
                1 + b[i + 1..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').count()
            };
            if n < 2 {
                return Err(());
            }
            out.push(Tok::Ref(s[i..i + n].to_string()));
            i += n;
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let st = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') {
                i += 1;
            }
            out.push(Tok::Name(s[st..i].to_string()));
        } else {
            let sym = SYMS.iter().find(|x| s[i..].starts_with(**x)).ok_or(())?;
            out.push(Tok::Sym(sym));
            i += sym.len();
        }
    }
    Ok(out)
}

struct Parser {
    t: Vec<Tok>,
    i: usize,
}

impl Parser {
    fn sym(&self) -> Option<&'static str> {
        match self.t.get(self.i) {
            Some(Tok::Sym(s)) => Some(s),
            Some(Tok::Name(n)) if matches!(n.as_str(), "and" | "or" | "not") => Some(match n.as_str() { "and" => "and", "or" => "or", _ => "not" }),
            _ => None,
        }
    }

    fn eat(&mut self, s: &str) -> bool {
        let hit = self.sym() == Some(s);
        if hit {
            self.i += 1;
        }
        hit
    }

    /// binary operator levels, loosest first (`..` and `^` are right-associative in Lua; no expression here relies on it)
    fn bin(&mut self, lvl: usize) -> R<Ex> {
        const LV: [&[&str]; 6] = [&["or"], &["and"], &["<", ">", "<=", ">=", "~=", "=="], &[".."], &["+", "-"], &["*", "/", "%"]];
        if lvl == LV.len() {
            return self.unary();
        }
        let mut a = self.bin(lvl + 1)?;
        while let Some(op) = self.sym().filter(|s| LV[lvl].contains(s)) {
            self.i += 1;
            let b = self.bin(lvl + 1)?;
            a = Ex::Bin(op, Box::new(a), Box::new(b));
        }
        Ok(a)
    }

    fn unary(&mut self) -> R<Ex> {
        for op in ["not", "-", "#"] {
            if self.eat(op) {
                return Ok(Ex::Un(op, Box::new(self.unary()?)));
            }
        }
        let a = self.primary()?;
        if self.eat("^") {
            return Ok(Ex::Bin("^", Box::new(a), Box::new(self.unary()?)));
        }
        Ok(a)
    }

    fn list(&mut self, close: &str) -> R<Vec<Ex>> {
        let mut v = Vec::new();
        if self.eat(close) {
            return Ok(v);
        }
        loop {
            v.push(self.bin(0)?);
            if self.eat(close) {
                return Ok(v);
            }
            if !self.eat(",") {
                return Err(());
            }
        }
    }

    fn primary(&mut self) -> R<Ex> {
        let t = self.t.get(self.i).ok_or(())?;
        self.i += 1;
        Ok(match t {
            Tok::Num(x) => Ex::Lit(Val::Num(*x)),
            Tok::Str(s) => Ex::Str(s.clone()),
            Tok::Ref(r) => Ex::Ref(r.clone()),
            Tok::Sym("(") => {
                let e = self.bin(0)?;
                if !self.eat(")") {
                    return Err(());
                }
                e
            }
            Tok::Sym("{") => Ex::Table(self.list("}")?),
            Tok::Name(n) => match n.as_str() {
                "nil" => Ex::Lit(Val::Nil),
                "true" => Ex::Lit(Val::Bool(true)),
                "false" => Ex::Lit(Val::Bool(false)),
                _ => {
                    let n = n.clone();
                    if !self.eat("(") {
                        // a bare Lua global: nil here
                        return Ok(Ex::Lit(Val::Nil));
                    }
                    Ex::Call(n, self.list(")")?)
                }
            },
            _ => return Err(()),
        })
    }
}

impl Scope<'_> {
    /// The latest definition of variable `name` that evaluates (a later one
    /// that `discard()`s falls back to the earlier); None: undefined.
    fn var(&self, name: &str, d: u32) -> R<Option<Vec<Val>>> {
        self.steps.set(self.steps.get() + 1);
        if d > DEPTH || self.steps.get() > 50_000 {
            return Err(());
        }
        let all = self.keys.iter().rev().chain(self.g.vars.iter().rev()).chain(self.g.defaults.iter().rev());
        for (_, v) in all.filter(|(k, _)| k == name) {
            if let Ok(x) = self.value(v, d + 1) {
                return Ok(Some(x));
            }
        }
        Ok(None)
    }

    /// `${Name:f1:f2}` filters, applied in turn.
    fn filtered(&self, name: &str, filters: &[&str], d: u32) -> R<Option<Vec<Val>>> {
        let mut v = self.var(name, d)?;
        for f in filters {
            let f = f.trim();
            let present = v.as_ref().is_some_and(|x| !x.is_empty());
            let first = v.as_ref().and_then(|x| x.first().cloned()).unwrap_or(Val::Nil);
            let index = |i: i64, v: &Option<Vec<Val>>| -> Option<Vec<Val>> {
                let x = v.as_ref()?;
                let j = if i > 0 { i - 1 } else { x.len() as i64 + i };
                x.get(usize::try_from(j).ok()?).cloned().map(|y| vec![y])
            };
            let fl = f.to_ascii_lowercase();
            v = match fl.as_str() {
                "?" if present => v,
                "?" => return Err(()),
                "count" => Some(vec![Val::Num(v.as_ref().map_or(0, |x| x.len()) as f64)]),
                "bool" | "boolean" => Some(vec![Val::Bool(present && first.flag())]),
                "str" | "string" => Some(vec![Val::Str(v.clone().map(|x| Val::of(x).text()).unwrap_or_default())]),
                "exists" | "set" => Some(vec![Val::Bool(present)]),
                "x" | "y" | "z" | "w" => index("xyzw".find(fl.as_str()).map_or(0, |i| i as i64 + 1), &v),
                "vec2" | "vec3" | "vec4" => v.map(|mut x| {
                    let n = (f.as_bytes()[3] - b'0') as usize;
                    if x.len() == 1 {
                        x = vec![x[0].clone(); n];
                    }
                    x.resize(n, Val::Num(0.0));
                    x
                }),
                s if s.starts_with("or=") => if present { v } else { Some(items_of(&f[3..])) },
                s => index(s.parse::<i64>().map_err(|_| ())?, &v),
            };
        }
        Ok(v)
    }

    /// The reference starting `t` (`$" lua "`, `${Name:filters}` or
    /// `$Name`): its value (None: an undefined variable) and its length.
    fn reference_at(&self, t: &str, d: u32) -> R<(Option<Val>, usize)> {
        let b = t.as_bytes();
        match b.get(1) {
            Some(b'"') => {
                let e = t[2..].find('"').ok_or(())?;
                Ok((Some(self.lua(&t[2..2 + e], d)?), e + 3))
            }
            Some(b'{') => {
                let e = t.find('}').ok_or(())?;
                let mut parts = t[2..e].split(':');
                let name = parts.next().unwrap_or("").trim().to_string();
                let filters: Vec<&str> = parts.collect();
                Ok((self.filtered(&name, &filters, d)?.map(Val::of), e + 1))
            }
            _ => {
                let n = b[1..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').count();
                if n == 0 {
                    return Err(());
                }
                Ok((self.var(&t[1..1 + n], d)?.map(Val::of), n + 1))
            }
        }
    }

    /// `t` with every reference replaced by its text (an undefined one fails).
    fn render(&self, t: &str, d: u32) -> R<String> {
        let mut out = String::new();
        let mut i = 0;
        while let Some(j) = t[i..].find('$') {
            out.push_str(&t[i..i + j]);
            let (v, n) = self.reference_at(&t[i + j..], d)?;
            out.push_str(&v.ok_or(())?.text());
            i += j + n;
        }
        out.push_str(&t[i..]);
        Ok(out)
    }

    /// A plain value: its items, references evaluated.
    fn value(&self, text: &str, d: u32) -> R<Vec<Val>> {
        if d > DEPTH {
            return Err(());
        }
        let t = text.trim();
        if !t.contains('$') {
            return Ok(items_of(t));
        }
        // one reference: its value as it is (a list stays a list)
        if t.starts_with('$') {
            if let Ok((v, n)) = self.reference_at(t, d) {
                if n == t.len() {
                    return Ok(v.ok_or(())?.items());
                }
            }
        }
        Ok(items_of(&self.render(t, d)?))
    }

    fn lua(&self, src: &str, d: u32) -> R<Val> {
        let mut p = Parser { t: lex(src)?, i: 0 };
        let e = p.bin(0)?;
        if p.i != p.t.len() {
            return Err(());
        }
        self.eval(&e, d + 1)
    }

    fn eval(&self, e: &Ex, d: u32) -> R<Val> {
        let n = |v: R<Val>| v.and_then(|x| x.num().ok_or(()));
        Ok(match e {
            Ex::Lit(v) => v.clone(),
            Ex::Str(s) => Val::Str(if s.contains('$') { self.render(s, d)? } else { s.clone() }),
            Ex::Ref(r) => self.reference_at(r, d)?.0.unwrap_or(Val::Nil),
            Ex::Table(xs) => Val::List(xs.iter().map(|x| self.eval(x, d)).collect::<R<_>>()?),
            Ex::Un("not", x) => Val::Bool(!self.eval(x, d)?.truthy()),
            Ex::Un("-", x) => Val::Num(-n(self.eval(x, d))?),
            Ex::Un(_, x) => match self.eval(x, d)? {
                Val::Str(s) => Val::Num(s.len() as f64),
                Val::List(v) => Val::Num(v.len() as f64),
                _ => return Err(()),
            },
            Ex::Bin("and", a, b) => {
                let x = self.eval(a, d)?;
                if x.truthy() { self.eval(b, d)? } else { x }
            }
            Ex::Bin("or", a, b) => {
                let x = self.eval(a, d)?;
                if x.truthy() { x } else { self.eval(b, d)? }
            }
            Ex::Bin(op, a, b) => {
                let (x, y) = (self.eval(a, d)?, self.eval(b, d)?);
                let eq = || match (&x, &y) {
                    (Val::List(_), _) | (_, Val::List(_)) => false,
                    _ => x == y,
                };
                match *op {
                    "==" => Val::Bool(eq()),
                    "~=" => Val::Bool(!eq()),
                    "<" | ">" | "<=" | ">=" => {
                        let o = match (&x, &y) {
                            (Val::Num(p), Val::Num(q)) => p.partial_cmp(q).ok_or(())?,
                            (Val::Str(p), Val::Str(q)) => p.cmp(q),
                            _ => return Err(()),
                        };
                        Val::Bool(match *op {
                            "<" => o.is_lt(),
                            ">" => o.is_gt(),
                            "<=" => o.is_le(),
                            _ => o.is_ge(),
                        })
                    }
                    ".." => match (&x, &y) {
                        (Val::Str(_) | Val::Num(_), Val::Str(_) | Val::Num(_)) => Val::Str(x.text() + &y.text()),
                        _ => return Err(()),
                    },
                    _ => {
                        let (p, q) = (x.num().ok_or(())?, y.num().ok_or(())?);
                        Val::Num(match *op {
                            "+" => p + q,
                            "-" => p - q,
                            "*" => p * q,
                            "/" => p / q,
                            "%" => p - (p / q).floor() * q,
                            _ => p.powf(q),
                        })
                    }
                }
            }
            Ex::Call(f, args) => self.call(f, args, d)?,
        })
    }

    /// The functions the library's expressions call: inipp's built-ins and
    /// the library's own `[FUNCTION]`s (their Lua re-done here).
    fn call(&self, f: &str, args: &[Ex], d: u32) -> R<Val> {
        if f == "discard" {
            return Err(());
        }
        let a: Vec<Val> = args.iter().map(|x| self.eval(x, d)).collect::<R<_>>()?;
        let n = |i: usize| a.get(i).and_then(Val::num).ok_or(());
        let nil = |i: usize| a.get(i).map_or(true, |x| *x == Val::Nil);
        let fold = |init: f64, g: fn(f64, f64) -> f64| -> R<Val> { Ok(Val::Num(a.iter().map(|x| x.num().ok_or(())).try_fold(init, |m, x| x.map(|x| g(m, x)))?)) };
        let f0 = |ior: f64| ((ior - 1.0) / (ior + 1.0)).powi(2);
        Ok(match f {
            "def" => if nil(0) { a.get(1).cloned().unwrap_or(Val::Nil) } else { a[0].clone() },
            "def3" => if nil(0) { Val::List(vec![Val::Num(n(1)?), Val::Num(n(2)?), Val::Num(n(3)?)]) } else { a[0].clone() },
            "ParseColor" => {
                let c = colour(&a.first().filter(|x| **x != Val::Nil).ok_or(())?.text()).ok_or(())?;
                Val::List(c[..3].iter().map(|x| Val::Num(*x as f64)).collect())
            }
            "saturate" => Val::Num(n(0)?.clamp(0.0, 1.0)),
            "clamp" => Val::Num(n(0)?.max(n(1)?).min(n(2)?)),
            "max" | "math.max" => fold(f64::NEG_INFINITY, f64::max)?,
            "min" | "math.min" => fold(f64::INFINITY, f64::min)?,
            "pow" | "math.pow" => Val::Num(n(0)?.powf(n(1)?)),
            "sqrt" | "math.sqrt" => Val::Num(n(0)?.sqrt()),
            "abs" | "math.abs" => Val::Num(n(0)?.abs()),
            "math.floor" => Val::Num(n(0)?.floor()),
            "math.ceil" => Val::Num(n(0)?.ceil()),
            "tonumber" => a.first().and_then(Val::num).map_or(Val::Nil, Val::Num),
            // materials_glass.ini: Schlick's F0 of an IOR, and F90 from it
            "_PBR_EstimateF0" => Val::Num(f0(n(0)?)),
            "_PBR_EstimateF90" => Val::Num((50.0 * f0(n(0)?)).clamp(0.0, 1.0)),
            // materials_interior.ini: a (from, to) map range times a scalar
            "_InteriorPBR_MultiplyMap" => {
                let (p, q) = match a.first() {
                    Some(Val::List(v)) => (v.first().and_then(Val::num).ok_or(())?, v.get(1).and_then(Val::num).ok_or(())?),
                    Some(Val::Num(x)) => (*x, *x),
                    _ => (1.0, 1.0),
                };
                let m = a.get(1).and_then(|x| if let Val::Num(x) = x { Some(*x) } else { None }).unwrap_or(1.0);
                Val::List(vec![Val::Num(p * m), Val::Num(q * m)])
            }
            // a colour, a kn5 texture (`/name`) or a file (Lua's
            // `string.find(value, ".")` matches any character)
            "_InteriorPBR_GuessResourceType" => {
                let i = fmt_num(n(1)?);
                match a.first() {
                    Some(Val::List(_) | Val::Num(_)) => Val::Str(format!("RESOURCE_COLOR_{i}")),
                    Some(Val::Str(s)) if s.starts_with('/') => Val::Str(format!("RESOURCE_TEXTURE_{i}")),
                    Some(Val::Str(s)) if !s.is_empty() => Val::Str(format!("RESOURCE_FILE_{i}")),
                    Some(Val::Str(_)) => Val::Str(format!("RESOURCE_REF_{i}")),
                    _ => return Err(()),
                }
            }
            "_InteriorPBR_AlterResourceValue" => match a.first() {
                Some(Val::Str(s)) if s.starts_with('/') => Val::Str(s[1..].to_string()),
                Some(x) => x.clone(),
                None => Val::Nil,
            },
            // materials_pbr.ini: channel packing ("make-rgba::") is not done here
            "_Material_PBR_PackTexture" => match a.first() {
                Some(Val::List(_)) => return Err(()),
                Some(x) => x.clone(),
                None => Val::Nil,
            },
            _ => return Err(()),
        })
    }
}

/// A key CSP reads (upper case: `PROP_0_KSDIFFUSE`, `MATERIALS`), or one
/// whose name is an expression; template variables are mixed case.
fn output_key(k: &str) -> bool {
    k.starts_with('$')
        || (!k.starts_with(['_', '@']) && k.bytes().any(|c| c.is_ascii_uppercase()) && k.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_' || c == b'.'))
}

/// The keys of section `keys` evaluated in `scope`: a repeated key takes its
/// latest definition that evaluates; `..._...` keys (`PROP_...`) and keys
/// that are expressions each count once.
fn evaluate(keys: &[(String, String)], scope: &Scope) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut done: Vec<&str> = Vec::new();
    for (k, v) in keys {
        if !output_key(k) {
            continue;
        }
        if k.starts_with('$') {
            let name = scope.value(k, 0).ok().map(|x| Val::of(x).text());
            if let (Some(name), Ok(v)) = (name.filter(|n| !n.is_empty()), scope.value(v, 0)) {
                out.push((name, Val::of(v).text()));
            }
            continue;
        }
        if k.ends_with("...") {
            if let Ok(x) = scope.value(v, 0) {
                out.push((k.clone(), Val::of(x).text()));
            }
            continue;
        }
        if done.contains(&k.as_str()) {
            continue;
        }
        done.push(k);
        if let Some(x) = keys.iter().filter(|(a, _)| a == k).rev().find_map(|(_, v)| scope.value(v, 0).ok()) {
            out.push((k.clone(), Val::of(x).text()));
        }
    }
    out
}

struct Template {
    parents: Vec<String>,
    keys: Vec<(String, String)>,
}

fn chain(name: &str, tpls: &HashMap<String, Template>, depth: usize, out: &mut Vec<(String, String)>) {
    let Some(t) = tpls.get(name).filter(|_| depth < 16) else { return };
    for p in &t.parents {
        chain(p, tpls, depth + 1, out);
    }
    out.extend(t.keys.iter().cloned());
}

/// The key `expand` adds to a car-paint template section: the paint finish
/// it gives (`paint_finish`).
const PAINT_FINISH: &str = "@PAINT_FINISH";

/// The car-paint template of CSP's library (`Material_CarPaint*`) that
/// template `name` is or extends (a car's own `[TEMPLATE: X EXTENDS
/// Material_CarPaint_Metallic]` counts as that).
fn paint_family(name: &str, tpls: &HashMap<String, Template>, depth: usize) -> Option<String> {
    if name.to_ascii_lowercase().starts_with("material_carpaint") {
        return Some(name.to_string());
    }
    let t = tpls.get(name).filter(|_| depth < 16)?;
    t.parents.iter().find_map(|p| paint_family(p, tpls, depth + 1))
}

/// The surface class (`materials::Surface::of_csp_template`) of template
/// `name` or the nearest template it extends that has one (a car's own
/// `[TEMPLATE: X EXTENDS Material_Leather_v2]` is leather).
fn surface_family(name: &str, tpls: &HashMap<String, Template>, depth: usize) -> Option<materials::Surface> {
    if let Some(s) = materials::Surface::of_csp_template(name) {
        return Some(s);
    }
    let t = tpls.get(name).filter(|_| depth < 16)?;
    t.parents.iter().find_map(|p| surface_family(p, tpls, depth + 1))
}

/// The paint finish of an expanded car-paint section: from the library
/// template it instances (materials_carpaint.ini: `_Solid` / `_Old` solid,
/// `_Metallic` metallic, `_Pearl` and the colour-shift ones `_Chameleon` /
/// `_ChromaFlair` / `_Rainbow` pearl - EVO has no colour flip, a pearl is
/// the nearest stock finish -, `_Matte` matte, `_Chrome` / `_Metal` /
/// `_RainbowChrome` chrome); a sun highlight switched off (`SpecularSun =
/// 0, ...`, what `_Matte` sets) is matte whatever the template. The plain
/// `Material_CarPaint` by what its parameters turn on (pearl specular,
/// metallic reflections at a metal's fresnel, coloured specular); with none
/// of them it says nothing.
fn paint_finish(tpl: &str, keys: &[(String, String)]) -> Option<Finish> {
    let prop = |name: &str| -> Option<f32> {
        keys.iter().rev().find(|(k, v)| k.to_ascii_uppercase().starts_with("PROP_") && v.split(',').next().is_some_and(|n| n.trim() == name))
            .and_then(|(_, v)| fx::nums(v.split_once(',').map_or("", |x| x.1)).first().copied())
    };
    if prop("sunSpecular") == Some(0.0) {
        return Some(Finish::Matte);
    }
    let fam = tpl.to_ascii_lowercase();
    Some(match fam.strip_prefix("material_carpaint").unwrap_or("") {
        "_solid" | "_old" => Finish::Solid,
        "_metallic" => Finish::Metallic,
        "_pearl" | "_chameleon" | "_chromaflair" | "_rainbow" => Finish::Pearl,
        "_matte" => Finish::Matte,
        "_chrome" | "_metal" | "_rainbowchrome" => Finish::Chrome,
        _ => {
            if prop("extPearlSpecular").is_some_and(|v| v > 0.0) {
                Finish::Pearl
            } else if prop("extColoredReflections").is_some_and(|v| v > 0.0) && prop("fresnelC").is_some_and(|v| v >= 0.5) {
                Finish::Chrome
            } else if prop("extColoredSpecular").is_some_and(|v| v != 0.0) {
                Finish::Metallic
            } else {
                return None;
            }
        }
    })
}

/// A paint finish a CSP config gives: the materials (`MATERIALS`, names)
/// and meshes (`MESHES`, node names) it picks, the skins it is limited to
/// (`SKINS`; empty: every skin), the skin whose own
/// `skins\<skin>\ext_config.ini` it comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct PaintRule {
    pub materials: Vec<String>,
    pub meshes: Vec<String>,
    pub skins: Vec<String>,
    pub skin_file: Option<String>,
    pub finish: Finish,
}

impl PaintRule {
    /// Whether the rule paints material `material` (drawn by meshes
    /// `meshes`) in skin folder `skin`.
    pub fn applies(&self, skin: &str, material: &str, meshes: &[&str]) -> bool {
        self.skin_file.as_deref().map_or(true, |s| s.eq_ignore_ascii_case(skin))
            && (self.skins.is_empty() || self.skins.iter().any(|p| glob(p, skin)))
            && (self.materials.iter().any(|p| glob(p, material)) || self.meshes.iter().any(|p| meshes.iter().any(|m| glob(p, m))))
    }
}

fn rules_of(secs: &[CspSection], skin_file: Option<&str>) -> Vec<PaintRule> {
    secs.iter().filter(|s| active(s)).filter_map(|s| {
        let finish = Finish::parse(last(s, PAINT_FINISH)?)?;
        Some(PaintRule { materials: patterns(last(s, "MATERIALS")), meshes: patterns(last(s, "MESHES")), skins: patterns(last(s, "SKINS")), skin_file: skin_file.map(str::to_string), finish })
    }).collect()
}

/// The paint finishes the CSP configs of AC1 car folder `dir` (named
/// `folder`) give, in the order CSP applies them (a later rule wins): the
/// car's config, then each skin's own `skins\<skin>\ext_config.ini` (CSP
/// reads it after the car's, with the car's variables: `CarPaintMaterial`).
/// `ACECONV_NO_CSP=1`: none.
pub fn paint_rules(dir: &Path, folder: &str, skins: &[String]) -> Vec<PaintRule> {
    if std::env::var_os("ACECONV_NO_CSP").is_some_and(|v| v == "1") {
        return Vec::new();
    }
    let lib = dir.parent().and_then(|p| p.parent()).and_then(|p| p.parent()).map(|r| r.join("extension").join("config").join("cars"));
    let car_path = fx::csp_config_at(dir, folder).map(|x| x.0);
    let car_raw = || car_path.as_ref().map(|p| load_config(p, lib.as_deref())).unwrap_or_default();
    let car_out = expand(car_raw(), car_path.as_ref().and_then(|p| p.parent())).0;
    let mut rules = rules_of(&car_out, None);
    for skin in skins {
        let Some(p) = crate::ac1::car::find_ci(&dir.join("skins").join(skin), "ext_config.ini") else { continue };
        let mut raw = car_raw();
        raw.extend(load_config(&p, lib.as_deref()));
        let out = expand(raw, p.parent()).0;
        rules.extend(rules_of(out.get(car_out.len()..).unwrap_or(&[]), Some(skin)));
    }
    rules
}

/// The fresnelC that `materials::metalness` (smoothstep 0.15 .. 0.5 of the
/// capped fresnelC) reads back as metalness `m`; a dielectric's 0.04 at 0.
fn fresnel_for_metalness(m: f32) -> f32 {
    if m <= 0.0 {
        return 0.04;
    }
    let t = 0.5 - ((1.0 - 2.0 * m.min(1.0)).asin() / 3.0).sin();
    0.15 + 0.35 * t
}

/// The Blinn-Phong exponent that `materials::roughness` (specular >= 0.5)
/// reads back as perceptual roughness `r`: GGX alpha = r^2 = sqrt(2 / (n + 2)).
fn exponent_for_roughness(r: f32) -> f32 {
    let r = r.clamp(0.1, 1.0);
    (2.0 / r.powi(4) - 2.0).max(1.0)
}

/// What of an expanded template section reaches the kn5, by the CSP shader
/// it sets. The material rules read AC1's props; CSP's shaders keep some of
/// their meaning and change others:
/// - car paint (`smCarPaint*`, "compatible with
///   ksPerPixelMultiMap_damage_dirt"): ksDiffuse / ksAmbient
///   (BrightnessAdjustment) and the Fresnel terms mean what they mean in
///   AC1; ksSpecular / ksSpecularEXP (SpecularBase 0.5, 50) are only a broad
///   base layer under the shader's own clear-coat highlight (sunSpecular,
///   exponent 35000), with no AC1 counterpart: the kn5's stay (as the
///   template's they made calipers and cabin paint rougher than AC1's);
///   the shader stays (the rules find paint by the damage shader);
/// - glass (`smGlass*`): the shader (the rules take it as glass) and the
///   Fresnel F0 / F90 from the IOR; its ksDiffuse / ksAmbient are a
///   brightness and an extra-lights level, left out;
/// - digital screens: ksEmissive (the screen's brightness);
/// - interior PBR (`nePBR*`): metalness (`pbMetalness`) as the fresnelC /
///   fresnelMaxLevel the rules read back as that metalness; smoothness
///   (`pbSmoothness`) as the exponent they read back as 1 - smoothness,
///   unless the detail normal map carries the gloss (the `_v2` presets,
///   Smoothness 0 there); a clear coat (`UseClearCoat`: Material_Carbon's
///   0.9) is the visible top layer, its smoothness counts when higher; the detail / normal textures with their
///   detailUVMultiplier / detailNormalBlend when the texture is there;
///   useDetail; ksDiffuse (Brightness: a gain on the colour, not AC1's
///   sun term) and the reflectance of what is not metal beside them
///   (`materials::PBR_GAIN`, `PBR_REFLECTS`: the outside's rules);
/// - an AC1 shader (`ksWindscreen` banners, toon): shader and ks props;
/// - anything else (fur, licence plates): visibility only.
fn translate(s: CspSection, dir: Option<&Path>) -> (CspSection, &'static str) {
    const KEEP: [&str; 7] = ["ACTIVE", "MATERIALS", "MESHES", "SKINS", "IS_VISIBLE", "IS_RENDERABLE", "BLEND_MODE"];
    let shader = last(&s, "SHADER").unwrap_or("").trim().to_string();
    let sh = shader.to_ascii_lowercase();
    let mut keys: Vec<(String, String)> = s.keys.iter().filter(|(k, _)| KEEP.iter().any(|x| k.eq_ignore_ascii_case(x))).cloned().collect();
    let prop_name = |v: &str| v.split(',').next().unwrap_or("").trim().to_string();
    let props = |keys: &mut Vec<(String, String)>, keep: &dyn Fn(&str) -> bool| {
        for (k, v) in &s.keys {
            if k.to_ascii_uppercase().starts_with("PROP_") && keep(&prop_name(v)) {
                keys.push((k.clone(), v.clone()));
            }
        }
    };
    let vals = |name: &str| -> Option<Vec<f32>> {
        s.keys.iter().rev().find(|(k, v)| k.to_ascii_uppercase().starts_with("PROP_") && prop_name(v) == name).map(|(_, v)| fx::nums(v.split_once(',').map_or("", |x| x.1))).filter(|v| !v.is_empty())
    };
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let fam = if sh.starts_with("smcarpaint") {
        props(&mut keys, &|n| ["ksDiffuse", "ksAmbient", "fresnelC", "fresnelEXP", "fresnelMaxLevel"].contains(&n));
        "car paint"
    } else if sh.starts_with("smglass") {
        keys.push(("SHADER".into(), shader.clone()));
        props(&mut keys, &|n| n == "fresnelC" || n == "fresnelMaxLevel" || n == materials::NORMAL_USE);
        "glass"
    } else if sh.starts_with("smdigitalscreen") {
        props(&mut keys, &|n| n == "ksEmissive");
        "screen"
    } else if sh.starts_with("nepbr") {
        if let Some(m) = vals("pbMetalness") {
            keys.push(("PROP_CSP_METAL".into(), format!("{}, {}", materials::PBR_METAL, mean(&m).clamp(0.0, 1.0))));
            keys.push(("PROP_CSP_FRESNELMAXLEVEL".into(), "fresnelMaxLevel, 1".into()));
            // (a dielectric's reflection only at a grazing look; AC1's own
            // exponent belongs to the shader CSP replaces)
            keys.push(("PROP_CSP_FRESNELEXP".into(), "fresnelEXP, 5".into()));
            keys.push(("PROP_CSP_FRESNELC".into(), format!("fresnelC, {}", fresnel_for_metalness(mean(&m).clamp(0.0, 1.0)))));
        }
        if let Some(b) = vals("ksDiffuse") {
            keys.push(("PROP_CSP_GAIN".into(), format!("{}, {}", materials::PBR_GAIN, b[0].max(0.0))));
        }
        if let Some(r) = vals("pbReflectance") {
            keys.push(("PROP_CSP_REFLECTS".into(), format!("{}, {}", materials::PBR_REFLECTS, mean(&r).clamp(0.0, 1.0))));
        }
        // a detail normal map at scale 0 is one texel all over: what authors
        // colour a metal with (173 sections on 84 cars set this colour, 51 at
        // scale 0: EXT_METAL_RED 1, 0, 0; nohesi_zl1_1le's gold badge)
        if let Some(c) = vals("pbNormalDetailPBROccludedColor").filter(|c| c.len() > 3 && c[3] >= 0.5 && c[..3].iter().any(|&v| v > 0.05) && vals("detailUVMultiplier").is_some_and(|s| s[0] == 0.0)) {
            let c = c.iter().map(|v| v.clamp(0.0, 1.0)).collect::<Vec<_>>();
            keys.push(("PROP_CSP_COLOUR".into(), format!("{}, {}, {}, {}", materials::PBR_COLOUR, c[0], c[1], c[2])));
        }
        let base = vals("pbSmoothness").filter(|_| vals("pbNormalDetailInPBRFormat").map_or(true, |v| v[0] <= 0.5)).map(|v| mean(&v));
        let coat = vals("pbClearCoatSmoothness").filter(|_| vals("pbClearCoatIntensity").map_or(true, |v| v[0] > 0.5)).map(|v| v[0]);
        if let Some(sm) = base.into_iter().chain(coat).reduce(f32::max) {
            keys.push(("PROP_CSP_KSSPECULAREXP".into(), format!("ksSpecularEXP, {}", exponent_for_roughness(1.0 - sm.clamp(0.0, 1.0)))));
            keys.push(("PROP_CSP_KSSPECULAR".into(), "ksSpecular, 0.5".into()));
        }
        // the textures that load: a colour, a kn5 texture or a file beside the config
        let mut bound: Vec<String> = Vec::new();
        for (k, slot) in &s.keys {
            let Some(n) = k.strip_prefix("RESOURCE_").filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) else { continue };
            if !["txDetail", "txNormalDetail", "txNormal", "txDiffuse"].contains(&slot.trim()) {
                continue;
            }
            let src = s.keys.iter().find(|(k2, v)| {
                (k2 == &format!("RESOURCE_COLOR_{n}") || k2 == &format!("RESOURCE_TEXTURE_{n}"))
                    || (k2 == &format!("RESOURCE_FILE_{n}") && dir.is_some_and(|d| d.join(v.trim()).is_file()))
            });
            if let Some(src) = src {
                keys.push((k.clone(), slot.clone()));
                keys.push(src.clone());
                bound.push(slot.trim().to_string());
            }
        }
        let has = |t: &str| bound.iter().any(|b| b == t);
        let (detail, nm) = (has("txDetail"), has("txNormalDetail"));
        props(&mut keys, &|n| n == "useDetail" || (n == "detailUVMultiplier" && detail) || (n == "detailNormalBlend" && nm));
        "PBR"
    } else if sh.starts_with("ks") {
        keys.push(("SHADER".into(), shader.clone()));
        props(&mut keys, &|n| n.starts_with("ks") || n.starts_with("fresnel"));
        "AC1 shader"
    } else {
        "other"
    };
    (CspSection { name: s.name, keys }, fam)
}

/// The sections of a loaded config (`load_config`) with template instances
/// expanded into SHADER_REPLACEMENT sections (`translate`d) and `$` values
/// of the other sections evaluated (a value that does not evaluate is left
/// out); notes. `dir`: the config's folder.
fn expand(secs: Vec<CspSection>, dir: Option<&Path>) -> (Vec<CspSection>, Vec<String>) {
    let mut g = Globals::default();
    let mut tpls: HashMap<String, Template> = HashMap::default();
    let mut mixins: HashMap<String, Vec<(String, String)>> = HashMap::default();
    for s in &secs {
        if s.name == "DEFAULTS" {
            g.defaults.extend(s.keys.iter().cloned());
        } else if s.name == "@VARS" {
            g.vars.extend(s.keys.iter().cloned());
        } else if let Some(rest) = s.name.strip_prefix("TEMPLATE:") {
            let (name, parents) = match rest.split_once(" EXTENDS ") {
                Some((n, p)) => (n, p.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()),
                None => (rest, Vec::new()),
            };
            let t = tpls.entry(name.trim().to_string()).or_insert(Template { parents: Vec::new(), keys: Vec::new() });
            for p in parents {
                if !t.parents.contains(&p) {
                    t.parents.push(p);
                }
            }
            t.keys.extend(s.keys.iter().cloned());
        } else if let Some(n) = s.name.strip_prefix("MIXIN:") {
            mixins.entry(n.trim().to_string()).or_default().extend(s.keys.iter().cloned());
        }
    }
    let mut out = Vec::new();
    let mut fams: Vec<(&'static str, usize)> = Vec::new();
    for s in secs {
        if s.name == "DEFAULTS" || s.name == "@VARS" || ["TEMPLATE:", "MIXIN:", "FUNCTION:"].iter().any(|p| s.name.starts_with(p)) {
            continue;
        }
        let (named, tpl) = match s.name.split_once(':') {
            Some((a, b)) if tpls.contains_key(b.trim()) => (Some(a.trim().to_string()), b.trim().to_string()),
            _ if tpls.contains_key(&s.name) => (None, s.name.clone()),
            _ => {
                if s.keys.iter().any(|(k, v)| k.contains('$') || v.contains('$')) && (s.name.starts_with("SHADER_REPLACEMENT") || s.name.starts_with("MESH_ADJUSTMENT")) {
                    let scope = Scope::new(&s.keys, &g);
                    // plain keys stay as written; `$` ones evaluated
                    let keys = s.keys.iter().filter_map(|(k, v)| {
                        if !k.contains('$') && !v.contains('$') {
                            return Some((k.clone(), v.clone()));
                        }
                        let k = if k.starts_with('$') { Val::of(scope.value(k, 0).ok()?).text() } else { k.clone() };
                        Some((k, Val::of(scope.value(v, 0).ok()?).text()))
                    }).collect();
                    out.push(CspSection { name: s.name, keys });
                } else {
                    out.push(s);
                }
                continue;
            }
        };
        let mut keys = Vec::new();
        chain(&tpl, &tpls, 0, &mut keys);
        keys.extend(s.keys);
        // mixins whose @ACTIVE holds add their keys
        let mut extra = Vec::new();
        {
            let scope = Scope::new(&keys, &g);
            let mut used: Vec<String> = Vec::new();
            for (_, m) in keys.iter().filter(|(k, _)| k == "@MIXIN") {
                let m = m.trim().to_uppercase();
                if used.contains(&m) {
                    continue;
                }
                let Some(mk) = mixins.get(&m) else { continue };
                used.push(m);
                let on = mk.iter().rev().find(|(k, _)| k == "@ACTIVE").map_or(true, |(_, v)| scope.value(v, 0).is_ok_and(|x| x.first().is_some_and(Val::flag)));
                if on {
                    extra.extend(mk.iter().filter(|(k, _)| !k.starts_with('@')).cloned());
                }
            }
        }
        keys.extend(extra);
        let paint_tpl = paint_family(&tpl, &tpls, 0);
        let surf = surface_family(&tpl, &tpls, 0);
        let scope = Scope::new(&keys, &g);
        let name = keys.iter().rev().find(|(k, _)| k == "@OUTPUT").and_then(|(_, v)| scope.value(v, 0).ok()).map(|v| Val::of(v).text().trim().to_uppercase())
            .or(named).unwrap_or(tpl);
        let sec = CspSection { name, keys: evaluate(&keys, &scope) };
        // switched off, or picking nothing (`[X: _DeactivateDevMaterial]`
        // only switches off a section X of CSP's dev configs)
        if !active(&sec) || !sec.name.starts_with("SHADER_REPLACEMENT") || (last(&sec, "MATERIALS").is_none() && last(&sec, "MESHES").is_none()) {
            continue;
        }
        let finish = paint_tpl.as_deref().and_then(|t| paint_finish(t, &sec.keys));
        let (mut sec, fam) = translate(sec, dir);
        if let Some(f) = finish {
            sec.keys.push((PAINT_FINISH.into(), f.as_str().into()));
        }
        // the template's surface class for the stock finishing layers
        // (`materials::surface_of`); CSP's own detail normals
        // (common/pbr_*.dds) are packed inside CSP and never load
        if let Some(sf) = surf {
            sec.keys.push(("PROP_ACECONV_SURFACE".into(), format!("{}, {}", materials::SURFACE_PROP, sf.code())));
        }
        match fams.iter_mut().find(|(f, _)| *f == fam) {
            Some(x) => x.1 += 1,
            None => fams.push((fam, 1)),
        }
        out.push(sec);
    }
    let mut notes = Vec::new();
    if !fams.is_empty() {
        fams.sort();
        let n: usize = fams.iter().map(|x| x.1).sum();
        notes.push(format!("csp: {n} material-template sections expanded ({})", fams.iter().map(|(f, c)| format!("{f} {c}")).collect::<Vec<_>>().join(", ")));
    }
    (out, notes)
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
            kind: NodeKind::Mesh(Mesh { cast_shadows: true, visible: true, transparent: false, skin_bones: Vec::new(), vertex_count: 0, stride: 11, vertex_bytes: &[], index_bytes: (&[]).into(), material_id: mat, layer: 0, lod_in: 0.0, lod_out: 0.0, renderable: true }),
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

    /// The kn5's own light stays beside the one a config sets.
    #[test]
    fn own_light_is_kept() {
        use crate::car::materials::{prop, Tone};
        let one = |v: f32| Prop { value: v, v2: [v; 2], v3: [v; 3], v4: [v; 4] };
        let mut lens = Material { name: "Bumper_Trim".into(), shader: "ksPerPixelNM".into(), blend_mode: 1, alpha_tested: false, depth_mode: 1,
            props: vec![("ksAmbient".into(), one(0.3)), ("ksDiffuse".into(), one(0.2))], textures: Vec::new() };
        let own = Tone::lit(&lens, false);
        let edit = |a: f32, d: f32| MatEdit { props: vec![("ksAmbient".into(), vec![a]), ("ksDiffuse".into(), vec![d])], ..Default::default() };
        edit(0.1, 0.1).apply(&mut lens);
        edit(0.05, 0.05).apply(&mut lens);
        assert_eq!((prop(&lens, "ksAmbient"), prop(&lens, "@own_ksAmbient"), prop(&lens, "@own_ksDiffuse")), (Some(0.05), Some(0.3), Some(0.2)));
        // a lamp takes it, another part only from a config CSP ships
        // or of a lamp's name (nohesi_ford_mustang_gtd's EXT_Emissive_Rear)
        assert_eq!(Tone::lamp(&lens), own);
        assert_ne!(Tone::part(&lens), own);
        for (name, lamp) in [("EXT_Emissive_Rear", true), ("Headlight_Glass", true), ("EXT_TL_BRAKE", true), ("EXT_Details", false), ("black_lip", false)] {
            assert_eq!(Tone::part(&Material { name: name.into(), ..lens.clone() }) == own, lamp, "{name}");
        }
        lens.props.push((materials::SHARED_CONFIG.into(), one(1.0)));
        assert_eq!(Tone::part(&lens), own);
    }

    /// A part lit whatever the switches is marked, by its material's name or
    /// by its meshes when all of them are named; one with an off state not.
    #[test]
    fn parts_a_config_keeps_lit() {
        let sec = |name: &str, on: &str, off: &str| CspSection { name: "EMISSIVE_LIGHT_...".into(), keys: vec![("NAME".into(), name.into()), ("COLOR".into(), on.into()), ("OFF_COLOR".into(), off.into())] };
        let mut k = Kn5 { version: 6, textures: Vec::new(), materials: ["strip", "logo", "half", "tail", "faint"].map(mat).into(),
            root: Node { kind: NodeKind::Transform([0.0; 16]), name: "root".into(), active: true, children: vec![mesh_node("s", 0), mesh_node("l1", 1), mesh_node("l2", 1), mesh_node("h1", 2), mesh_node("h2", 2), mesh_node("t", 3), mesh_node("f", 4)] } };
        always_lit(&[sec("material:STRIP", "6", "6"), sec("l1, l2", "2,2,2", "2,2,2"), sec("h1", "5", "5"), sec("t", "200,0,0", "20,0,0"), sec("f", "3,3,3,0.1", "3,3,3,0.1")], &mut k);
        let lit: Vec<bool> = k.materials.iter().map(|m| m.prop(materials::ALWAYS_LIT).is_some()).collect();
        assert_eq!(lit, [true, true, false, false, false]);
    }

    // trimmed from CSP's extension\config\cars\common library
    const BASE: &str = "[MIXIN: _DisableDev]\n@ACTIVE = $DisableDev\nACTIVE = 0\n[TEMPLATE: _DeactivateDevMaterial]\n@MIXIN = _DisableDev\n\
        [MIXIN: _MeshesFilter]\n@ACTIVE = ${Meshes:count}\nMESHES = ${Meshes}\n[MIXIN: _MaterialsFilter]\n@ACTIVE = ${Materials:count}\nMATERIALS = ${Materials}\n\
        [TEMPLATE: _Base_Material_Custom]\nACTIVE = $\" ${Meshes:count} + ${Materials:count} \"\n@OUTPUT = SHADER_REPLACEMENT_0_...\n@MIXIN = _MeshesFilter\n@MIXIN = _MaterialsFilter\nFILL_MISSING_TEXTURES = 1\n";
    const CARPAINT: &str = "[DEFAULTS]\nCarPaintMaterial = Carpaint\nCarPaintVersionAware = 1\n\
        [TEMPLATE: Material_CarPaint_Solid EXTENDS Material_CarPaint]\nFresnelMax = 0.5\nFresnelC = 0.08\nAmbientSpecular = 0.3\nSpecularBase = 0.2, 100\n\
        [TEMPLATE: Material_CarPaint_Metallic EXTENDS Material_CarPaint]\nFresnelMax = 1\nFresnelC = 0.1\nBrightnessAdjustment = 0.9 ; compensates\nColoredSpecular = 0.9\n\
        [TEMPLATE: Material_CarPaint]\nFresnelMax = 0.8\nFresnelC = 0.16\nBrightnessAdjustment = 1.0\nSpecularMult = 1.0\nClearCoatSpecular = 0\nClearCoatSpecular = $\" $CarPaintVersionAware >= 2 and 1 or discard() \"\n\
        [INCLUDE: materials_base.ini]\n[SHADER_REPLACEMENT_0CARPAINT: _DeactivateDevMaterial]\n\
        [MIXIN: _Base_Material_CarPaint_Skins]\n@ACTIVE = ${Skins:count}\nSKINS = $Skins\n\
        [TEMPLATE: _Base_Material_CarPaint]\n@OUTPUT = SHADER_REPLACEMENT_0_CARPAINT_...\nMATERIALS = $\" def($Materials, $CarPaintMaterial) \"\n@MIXIN = _Base_Material_CarPaint_Skins\n\
        [TEMPLATE: Material_CarPaint EXTENDS _Base_Material_CarPaint]\nSHADER = smCarPaint\nFresnelMax = ${Reflectiveness:?}\nSpecularBase = 0.5, 50\nFresnelEXP = 5\n\
        PROP_0_KSDIFFUSE = ksDiffuse, $\" 0.5 * $BrightnessAdjustment \"\nPROP_0_KSAMBIENT = ksAmbient, $\" 0.45 * $BrightnessAdjustment \"\n\
        PROP_0_KSSPECULAR = ksSpecular, $\" ${SpecularBase:1} * $SpecularMult \"\nPROP_0_KSSPECULAREXP = ksSpecularEXP, ${SpecularBase:2}\n\
        PROP_0_FRESNELMAXLEVEL = fresnelMaxLevel, $FresnelMax\nPROP_0_FRESNELC = fresnelC, $FresnelC\nPROP_0_FRESNELEXP = fresnelEXP, $FresnelEXP\n\
        PROP_0_EXTCARPAINTFLAGS = extCarPaintFlags, $\" \n  (${ApplyTilingFix:bool} and 1 or 0)\n  + (${NormalsMode:str} == 'BASIC' and 4 or 0)\"\n\
        PROP_0_EXTFLAKESK = extFlakesK, $\" '${SpecularBase:1}' == '6.2' and 0.01 or 0.1 \"\n";
    const GLASS: &str = "[INCLUDE: materials_base.ini]\n[DEFAULTS]\nFilmIOR = $IOR\nExteriorGlassMaterials =\n\
        [TEMPLATE: Material_Glass EXTENDS _Base_Material_Custom]\nIOR = 1.5\nFilmIOR = $IOR\nExtraLightsAdjustment = 0.03\n\
        FresnelC = $\" _PBR_EstimateF0( $FilmIOR or $IOR ) \"\nFresnelMax = $\" _PBR_EstimateF90( $FilmIOR or $IOR ) \"\n\
        @OUTPUT = SHADER_REPLACEMENT_0_GLASS_...\nSHADER = smGlass\nPROP_0_EXTIOR = extIOR, $IOR\nPROP_0_FRESNELC = fresnelC, $FresnelC\n\
        PROP_0_FRESNELMAXLEVEL = fresnelMaxLevel, $FresnelMax\nPROP_0_KSDIFFUSE = ksDiffuse, ${BrightnessAdjustment:?}\nPROP_0_KSAMBIENT = ksAmbient, $ExtraLightsAdjustment\n\
        [Material_Glass]\nMaterials = ${ExteriorGlassMaterials}\n";
    const INTERIOR: &str = "[TEMPLATE: Material_Plastic_v2 EXTENDS Material_InteriorPBRDetail]\nReflectance = 0.04\nDetailNormalTexture = common/pbr_plastic.dds\n\
        [TEMPLATE: Material_Aluminium_v2 EXTENDS Material_InteriorPBRDetail]\nMetalness = 0.4\nDetailTexture = 1\nDetailNormalTexture = common/pbr_metal.dds\nDetailScale = 30\n\
        [TEMPLATE: Material_Metal_v2 EXTENDS Material_Aluminium_v2]\nMetalness = 0.8\n\
        [TEMPLATE: Material_Carbon EXTENDS Material_InteriorPBR]\nSmoothness = 0.5\nUseClearCoat = 1\nClearCoatSmoothness = 0.9\nDetailTexture = common/carbon.png\nDetailScale = 420\n\
        [TEMPLATE: Material_Plastic EXTENDS Material_InteriorPBR]\nSmoothness = 0.7\nReflectance = 0.04\n\
        [TEMPLATE: Material_InteriorPBR]\nHasDetailNormals = 1\nUseClearCoat = 0\nClearCoatIntensity = 1.0\nSmoothness = 0.9\nMetalness = 0\nSmoothnessMap = 1, 1\nMetalnessMap = 1, 1\nDetailNormalPBRFormat = 0\n\
        [TEMPLATE: Material_InteriorPBRDetail EXTENDS Material_InteriorPBR]\nSmoothness = 0\nDetailNormalPBRFormat = 1\n\
        [INCLUDE: materials_base.ini]\n\
        [MIXIN: _Material_InteriorPBR_ClearCoat]\n@ACTIVE = $UseClearCoat\nPROP_0_PBCLEARCOATSMOOTHNESS = pbClearCoatSmoothness, $ClearCoatSmoothness\nPROP_0_PBCLEARCOATINTENSITY = pbClearCoatIntensity, $ClearCoatIntensity\n\
        [TEMPLATE: Material_InteriorPBR EXTENDS _Base_Material_Custom]\n@OUTPUT = SHADER_REPLACEMENT_0_INTPBR_...\n@MIXIN = _Material_InteriorPBR_ClearCoat\n\
        SHADER = $\" ${UseClothShading:bool} and 'nePBR_MultiMap_Cloth' or ( ${HasDetailNormals:bool} \n  and 'nePBR_MultiMap_NMDetail' or 'nePBR_MultiMap' ) \"\n\
        PROP_0_KSDIFFUSE = ksDiffuse, $\" ${Brightness:exists} and ${Brightness} or (${BrightnessAdjustment:exists} and ${BrightnessAdjustment} * 2.5 or discard() ) \"\n\
        PROP_0_PBSMOOTHNESS = pbSmoothness, $\" _InteriorPBR_MultiplyMap( $SmoothnessMap, $Smoothness ) \"\n\
        PROP_0_PBMETALNESS = pbMetalness, $\" _InteriorPBR_MultiplyMap( $MetalnessMap, $Metalness ) \"\n\
        PROP_0_USEDETAIL = useDetail, $\" ${DetailNormalPBRFormat:bool} or ${HasDetailNormals:bool} or ${UseDetail:bool} and 1 or 0 \"\n\
        PROP_0_PBNORMALDETAILINPBRFORMAT = pbNormalDetailInPBRFormat, $DetailNormalPBRFormat\n\
        PROP_0_DETAILUVMULTIPLIER = detailUVMultiplier, ${DetailScale:?}\n\
        RESOURCE_0 = $\" ${DetailTexture:exists} and 'txDetail' or discard() \"\n\
        $\" _InteriorPBR_GuessResourceType($DetailTexture, 0) \" = $\" _InteriorPBR_AlterResourceValue(${DetailTexture:?})\"\n\
        RESOURCE_1 = $\" ${DetailNormalTexture:exists} and 'txNormalDetail' or discard() \"\n\
        $\" _InteriorPBR_GuessResourceType($DetailNormalTexture, 1) \" = $\" _InteriorPBR_AlterResourceValue(${DetailNormalTexture:?})\"\n";

    /// A library in a temp folder (`common\...`) and a car config using it.
    fn expanded(car: &str) -> (Vec<CspSection>, Vec<String>) {
        let d = std::env::temp_dir().join(format!("aceconv_csp_tpl_{}_{}", std::process::id(), car.len()));
        let lib = d.join("lib");
        std::fs::create_dir_all(lib.join("common")).unwrap();
        std::fs::create_dir_all(d.join("car")).unwrap();
        for (f, t) in [("materials_base.ini", BASE), ("materials_carpaint.ini", CARPAINT), ("materials_glass.ini", GLASS), ("materials_interior.ini", INTERIOR), ("navigators.ini", "[SHADER_REPLACEMENT_X]\nMATERIALS = ?\nSHADER = ksBroken\n")] {
            std::fs::write(lib.join("common").join(f), t).unwrap();
        }
        std::fs::write(d.join("car").join("ext_config.ini"), car).unwrap();
        let p = d.join("car").join("ext_config.ini");
        let r = expand(load_config(&p, Some(&lib)), p.parent());
        let _ = std::fs::remove_dir_all(&d);
        r
    }

    fn prop_of(s: &CspSection, name: &str) -> Option<f32> {
        s.keys.iter().rev().find(|(k, v)| k.starts_with("PROP_") && v.split(',').next().unwrap().trim() == name).map(|(_, v)| fx::nums(v.split_once(',').unwrap().1)[0])
    }

    #[test]
    fn inipp_expressions() {
        let g = Globals { defaults: vec![("V".into(), "1".into())], vars: Vec::new() };
        let keys: Vec<(String, String)> = [("A", "0.5, 50"), ("B", "$A"), ("C", "IPS"), ("D", "$\" $V >= 2 and 1 or discard() \""), ("D2", "7"), ("D2", "$\" discard() \"")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let s = Scope::new(&keys, &g);
        let v = |t: &str| s.value(t, 0).map(|x| Val::of(x).text());
        assert_eq!(v("${B:2}").unwrap(), "50");
        assert_eq!(v("${A:x}, ${A:y}").unwrap(), "0.5, 50");
        assert_eq!(v("$\" ${A:1} * 3 + 1 \"").unwrap(), "2.5");
        assert_eq!(v("$\" $C == 'IPS' and 1 or $C == 'VA' and 2 or 0 \"").unwrap(), "1");
        assert_eq!(v("$\" '${A:1}' .. 'x' \"").unwrap(), "0.5x");
        assert_eq!(v("${Missing:count}").unwrap(), "0");
        assert_eq!(v("$\" def($Missing, $A) \"").unwrap(), "0.5, 50");
        assert_eq!(v("$\" not ${Missing:bool} and math.pow(2, 3) \"").unwrap(), "8");
        assert_eq!(v("$\" ParseColor('#ff0000') \"").unwrap(), "1, 0, 0");
        assert_eq!(v("${Missing:or=0.25}").unwrap(), "0.25");
        // undefined in a plain value, `:?` and discard() fail; a discarded
        // later definition falls back to the earlier one
        assert!(v("$Missing").is_err() && v("${Missing:?}").is_err() && v("$D").is_err());
        assert_eq!(v("$D2").unwrap(), "7");
        assert_eq!(join_lines("A = $\" 1\n  + 2 \" ; c\nB = 3 // c\n"), "A = $\" 1 + 2 \"\nB = 3\n");
    }

    /// The finish each car-paint section gives (ks_audi_r8_plus's config
    /// from CSP's loaded\ folder and bdc_streetspec_350z_v4's, trimmed; the
    /// library's `_Matte` / `_Chameleon` / `_Chrome` templates, trimmed, in
    /// the car text).
    #[test]
    fn paint_finishes_from_templates() {
        let (secs, _) = expanded(
            "[INCLUDE: common/materials_carpaint.ini]\nCarPaintMaterial=EXT_Car_Paint\n\
             [TEMPLATE: Material_CarPaint_Matte EXTENDS Material_CarPaint]\nSpecularSun = 0, 1\nPROP_0_SUNSPECULAR = sunSpecular, ${SpecularSun:1}\n\
             [TEMPLATE: Material_CarPaint_Chameleon EXTENDS Material_CarPaint_Metallic]\nChameleonExponent = 1.2\n\
             [TEMPLATE: Material_CarPaint_Chrome EXTENDS Material_CarPaint]\nFresnelC = 0.4\n\
             [TEMPLATE: Wrap EXTENDS Material_CarPaint_Chrome]\n\
             [Material_CarPaint_Metallic]\n\
             [Material_CarPaint_Metallic]\nSkins=?metallic?,?Metallic?,?pearl?\nFlakesK=0.2\n\
             [Material_CarPaint_Matte]\nSkins=?matte?\n\
             [Material_CarPaint_Solid]\nSkins=00_brilliant_red_t,Brilliant_Red\n\
             [Material_CarPaint_Chameleon]\nSkins=10_sepang_blue_pearl\n\
             [Material_CarPaint]\nSkins = x\n\
             [Material_CarPaint]\nSkins = y\nPROP_1 = extPearlSpecular, 1\n\
             [Material_CarPaint_Metallic]\nSkins = z\nSpecularSun = 0, 1\nPROP_1 = sunSpecular, 0\n\
             [Wrap]\nMaterials = Roof\n\
             [Material_CarPaint_Mettalic]\nSkins = typo\n",
        );
        let rules = rules_of(&secs, None);
        let got: Vec<(&str, String)> = rules.iter().map(|r| (r.finish.as_str(), r.skins.join(" "))).collect();
        // the plain Material_CarPaint with nothing turned on says nothing;
        // the misspelt section is no template (CSP ignores it too)
        assert_eq!(got, [("metallic", "".into()), ("metallic", "?metallic? ?Metallic? ?pearl?".into()), ("matte", "?matte?".into()),
            ("solid", "00_brilliant_red_t Brilliant_Red".into()), ("pearl", "10_sepang_blue_pearl".into()), ("pearl", "y".into()),
            ("matte", "z".into()), ("chrome", "".into())]);
        let pick = |skin: &str, mat: &str| rules.iter().rev().find(|r| r.applies(skin, mat, &[])).map(|r| r.finish);
        assert_eq!(pick("01_sepang_blue_matte_t", "EXT_Car_Paint"), Some(Finish::Matte));
        assert_eq!(pick("Brilliant_Red", "ext_car_paint"), Some(Finish::Solid));
        assert_eq!(pick("10_sepang_blue_pearl", "EXT_Car_Paint"), Some(Finish::Pearl));
        assert_eq!(pick("03_daytona_gray_pearl", "EXT_Car_Paint"), Some(Finish::Metallic));
        assert_eq!(pick("04_estoril_blue_crystal", "EXT_Car_Paint"), Some(Finish::Metallic));
        assert_eq!(pick("any", "Roof"), Some(Finish::Chrome));
        assert_eq!(pick("any", "EXT_Glass"), None);
        // a skin's own config: only for that skin
        let own = PaintRule { materials: vec!["ext_carpaint".into()], meshes: vec![], skins: vec![], skin_file: Some("03_Sparkling".into()), finish: Finish::Pearl };
        assert!(own.applies("03_sparkling", "EXT_CARPAINT", &[]) && !own.applies("04_Super_Black", "ext_carpaint", &[]));
        // MESHES picks by node name
        let m = PaintRule { materials: vec![], meshes: vec!["BODY_?".into()], skins: vec![], skin_file: None, finish: Finish::Solid };
        assert!(m.applies("a", "x", &["body_main"]) && !m.applies("a", "x", &["hood"]));
    }

    #[test]
    fn material_templates_expand() {
        let (secs, notes) = expanded(
            "[INCLUDE: common/materials_carpaint.ini]\nCarPaintMaterial = EXT_Body, EXT_Roof\n[INCLUDE: common/navigators.ini]\n\
             [Material_CarPaint_Metallic]\nMaterials = Calipers\nBrightnessAdjustment = 0.8\nPROP_0 = extMetallicK, 0.4\n\
             [Material_CarPaint_Solid]\n\
             [Material_CarPaint]\nSKINS = red\nMaterials = X\n\
             [INCLUDE: common/materials_glass.ini]\n[Material_Glass]\nMaterials = red_taillight\nIOR = 2.3\n\
             [INCLUDE: common/materials_interior.ini]\n[Material_Metal_v2]\nMaterials = INT_Chrome\n[Material_Plastic]\nMaterials = INT_Dash\nBrightness = 0.2\n\
             [Material_Carbon]\nMaterials = INT_Carbon\n[Material_Plastic_v2]\nMaterials = \n\
             [SHADER_REPLACEMENT_9]\nMATERIALS = Lens\nPROP_0 = ksEmissive, $\" 2 * 3 \"\n",
        );
        let names: Vec<&str> = secs.iter().map(|s| s.name.as_str()).collect();
        // the library's own instances (no materials) and dev deactivations
        // are gone; navigators.ini (not a material library) is not read
        assert_eq!(names, ["SHADER_REPLACEMENT_0_CARPAINT_...", "SHADER_REPLACEMENT_0_CARPAINT_...", "SHADER_REPLACEMENT_0_CARPAINT_...", "SHADER_REPLACEMENT_0_GLASS_...", "SHADER_REPLACEMENT_0_INTPBR_...", "SHADER_REPLACEMENT_0_INTPBR_...", "SHADER_REPLACEMENT_0_INTPBR_...", "SHADER_REPLACEMENT_9"]);
        // metallic on the calipers: AC1 props only, the shader kept
        let c = &secs[0];
        assert_eq!(last(c, "MATERIALS"), Some("Calipers"));
        assert!(last(c, "SHADER").is_none() && prop_of(c, "extMetallicK").is_none());
        assert_eq!((prop_of(c, "ksDiffuse"), prop_of(c, "ksAmbient")), (Some(0.4), Some(0.36)));
        // SpecularBase is smCarPaint's base layer, not AC1's highlight: the kn5's stays
        assert_eq!((prop_of(c, "ksSpecular"), prop_of(c, "ksSpecularEXP")), (None, None));
        assert_eq!((prop_of(c, "fresnelC"), prop_of(c, "fresnelMaxLevel"), prop_of(c, "fresnelEXP")), (Some(0.1), Some(1.0), Some(5.0)));
        // solid on the include's CarPaintMaterial list; the per-skin one keeps SKINS
        assert_eq!(last(&secs[1], "MATERIALS"), Some("EXT_Body, EXT_Roof"));
        assert_eq!((prop_of(&secs[1], "fresnelC"), prop_of(&secs[1], "fresnelMaxLevel")), (Some(0.08), Some(0.5)));
        assert_eq!(last(&secs[2], "SKINS"), Some("red"));
        // `FresnelMax = ${Reflectiveness:?}` discarded: the earlier 0.8
        assert_eq!(prop_of(&secs[2], "fresnelMaxLevel"), Some(0.8));
        // glass: CSP's glass shader, F0 / F90 of IOR 2.3, no ksAmbient
        let gl = &secs[3];
        assert_eq!(last(gl, "SHADER"), Some("smGlass"));
        assert!((prop_of(gl, "fresnelC").unwrap() - (1.3f32 / 3.3).powi(2)).abs() < 1e-5);
        assert_eq!((prop_of(gl, "fresnelMaxLevel"), prop_of(gl, "ksAmbient")), (Some(1.0), None));
        // Metal_v2: metal 0.8 through fresnelC, a white detail colour; the gloss
        // is in its detail normals: no exponent
        let m = &secs[4];
        let mut chrome = Material { name: "INT_Trim".into(), shader: "ksPerPixelMultiMap".into(), blend_mode: 0, alpha_tested: false, depth_mode: 0, props: Vec::new(), textures: Vec::new() };
        MatEdit { props: m.keys.iter().filter(|(k, _)| k.starts_with("PROP_")).map(|(_, v)| (v.split(',').next().unwrap().trim().to_string(), fx::nums(v.split_once(',').unwrap().1))).collect(), ..Default::default() }.apply(&mut chrome);
        assert!((crate::car::materials::metalness(&chrome) - 0.8).abs() < 1e-3);
        // (outside the cabin as it is)
        assert_eq!(chrome.props.iter().find(|(n, _)| n == materials::PBR_METAL).map(|(_, v)| v.value), Some(0.8));
        assert!(prop_of(m, "ksSpecularEXP").is_none() && prop_of(m, "ksDiffuse").is_none());
        assert_eq!((last(m, "RESOURCE_0"), last(m, "RESOURCE_COLOR_0")), (Some("txDetail"), Some("1")));
        assert_eq!(prop_of(m, "detailUVMultiplier"), Some(30.0));
        // CSP's packed detail normals are not loose files: left out
        assert!(last(m, "RESOURCE_1").is_none());
        // Material_Plastic: smoothness 0.7 -> roughness 0.3 as the rules read it; a dielectric
        let p = &secs[5];
        let r = crate::car::materials::roughness(prop_of(p, "ksSpecularEXP").unwrap(), prop_of(p, "ksSpecular").unwrap());
        assert!((r - 0.3).abs() < 1e-3, "{r}");
        assert_eq!(prop_of(p, "fresnelC"), Some(0.04));
        // its Brightness; the metal has none here
        assert_eq!((prop_of(p, materials::PBR_GAIN), prop_of(m, materials::PBR_GAIN)), (Some(0.2), None));
        // carbon: its CSP texture is missing, so neither it nor its 420x
        // scale; the 0.9 clear coat over the 0.5 base is the gloss seen
        assert!(last(&secs[6], "RESOURCE_0").is_none() && prop_of(&secs[6], "detailUVMultiplier").is_none());
        let r = crate::car::materials::roughness(prop_of(&secs[6], "ksSpecularEXP").unwrap(), 0.5);
        assert!((r - 0.1).abs() < 1e-3, "{r}");
        // a plain section's expression evaluated
        assert_eq!(prop_of(&secs[7], "ksEmissive"), Some(6.0));
        assert_eq!(notes, ["csp: 7 material-template sections expanded (PBR 3, car paint 3, glass 1)"]);
        // and applied to a kn5
        let mut k = Kn5 { version: 6, textures: Vec::new(), materials: vec![mat("Calipers"), mat("INT_Chrome"), mat("red_taillight")], root: Node { kind: NodeKind::Transform([0.0; 16]), name: "root".into(), active: true, children: vec![mesh_node("cal", 0), mesh_node("chrome", 1), mesh_node("tl", 2)] } };
        k.materials[1].textures.push(("txDetail".into(), "a.dds".into()));
        apply_sections(&secs, None, &mut k);
        assert_eq!((k.materials[0].prop("fresnelMaxLevel").unwrap().value, k.materials[0].prop("ksDiffuse").unwrap().value), (1.0, 0.4));
        assert_eq!(k.materials[1].texture("txDetail"), Some("csp_color_ffffffff.dds"));
        assert_eq!(k.materials[2].shader, "smGlass");
    }
}
