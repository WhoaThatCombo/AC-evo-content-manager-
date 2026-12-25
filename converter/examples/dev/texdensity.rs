//! dev: colour-map texel density (texels per metre of surface) per role, of
//! AC1 cars as the converter sizes their maps and of stock EVO cars, the
//! measurement behind the upscale step (`car::upscale`).
//!
//! texdensity ac1 <ac1 car dir>...      (one TSV row per car and role)
//! texdensity evo <stock car dir>...    (an unpacked stock car: materials, meshes, textures)
//!
//! Density = sqrt(sum(UV area x W x H) / sum(world area)) over the
//! triangles of a role (area weighted: big surfaces decide), the map's size
//! after the converter's caps (4096 colour; `materials::Tex::cap`).
use aceconv::car::materials::{kind_of, Hints, Kind};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
struct Acc {
    texels: f64,
    area: f64,
    maps: std::collections::BTreeSet<(String, u32, u32)>,
}

fn tri_areas(p: [[f64; 3]; 3], uv: [[f32; 2]; 3]) -> (f64, f64) {
    let (a, b) = ([p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]], [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]]);
    let c = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let wa = 0.5 * (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
    let ua = 0.5 * (((uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1]) - (uv[2][0] - uv[0][0]) * (uv[1][1] - uv[0][1])) as f64).abs();
    (wa, ua)
}

fn dds_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() > 20 && &b[..4] == b"DDS " {
        let u = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        return Some((u(16), u(12)));
    }
    aceconv::io::texture::decode_any(b).ok().map(|i| (i.w, i.h))
}

fn role_ac1(k: Kind, cockpit: bool, mat: &str, tex: &str) -> &'static str {
    let n = format!("{} {}", mat.to_lowercase(), tex.to_lowercase());
    let decal = regex::Regex::new(r"(decal|logo|badge|number|sticker|livery|sponsor|lettering|emblem)").unwrap();
    match k {
        Kind::Paint => "livery/paint",
        Kind::Rim | Kind::RimBlur => "rims",
        Kind::Tyre => "tyres",
        Kind::Glass | Kind::GaugeGlass | Kind::LampGlass | Kind::Mirror => "glass",
        Kind::Lamp => "lights",
        Kind::Emissive | Kind::Led => "displays",
        Kind::Disc => "discs",
        _ if decal.is_match(&n) => "decals",
        _ if cockpit => "interior",
        _ if regex::Regex::new(r"(light|lamp|lght|head|tail)").unwrap().is_match(&n) => "lights",
        _ => "exterior other",
    }
}

fn ac1(dir: &Path, out: &mut BTreeMap<&'static str, Acc>) -> anyhow::Result<()> {
    let car = aceconv::ac1::car::Car::open(dir)?;
    let mut k = car.kn5()?;
    aceconv::car::csp::apply(&car.dir, &car.folder, &mut k);
    let mut notes = Vec::new();
    let insts = aceconv::car::geometry::flatten(&k, &mut notes);
    let mut st = aceconv::det::HashSet::default();
    for s in &car.skins {
        for e in std::fs::read_dir(car.skin_dir(s)).into_iter().flatten().flatten() {
            st.insert(e.file_name().to_string_lossy().to_lowercase());
        }
    }
    let mut hints = Hints::from_data(car.ini("lights.ini"), car.ini("mirrors.ini"), st);
    hints.paint = aceconv::car::materials::paint_fallback(&k.materials, &hints);
    hints.damage_not_paint = aceconv::car::materials::damage_not_paint(&k.materials, &hints);
    let skin = car.skins.first().map(|s| car.skin_dir(s));
    let mut sizes: BTreeMap<String, Option<(u32, u32)>> = BTreeMap::new();
    for i in &insts {
        let Some(m) = k.materials.get(i.material) else { continue };
        let Some(t) = m.texture("txDiffuse") else { continue };
        let size = *sizes.entry(t.to_lowercase()).or_insert_with(|| {
            let b = skin.as_ref().and_then(|d| aceconv::ac1::car::find_ci(d, t)).and_then(|p| std::fs::read(p).ok())
                .or_else(|| k.textures.iter().find(|x| x.name.eq_ignore_ascii_case(t)).map(|x| x.data.to_vec()))?;
            let (w, h) = dds_size(&b)?;
            // the converter's colour cap
            let s = (w.max(h) as f64 / 4096.0).max(1.0);
            Some(((w as f64 / s) as u32, (h as f64 / s) as u32))
        });
        let Some((w, h)) = size else { continue };
        let wheel = matches!(i.under, aceconv::car::geometry::Under::Wheel | aceconv::car::geometry::Under::Susp);
        let kind = kind_of(m, &i.node, wheel, i.blur, i.cockpit, &hints);
        let role = role_ac1(kind, i.cockpit, &m.name, t);
        let a = out.entry(role).or_default();
        a.maps.insert((t.to_lowercase(), w, h));
        let me = i.mesh;
        for tr in 0..me.index_count() / 3 {
            let ix = [0, 1, 2].map(|j| me.index(tr * 3 + j) as usize);
            let p = ix.map(|v| {
                let q = me.position(v);
                aceconv::car::frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64])
            });
            let (wa, ua) = tri_areas(p, ix.map(|v| me.uv(v)));
            if wa.is_finite() && ua.is_finite() {
                a.area += wa;
                a.texels += ua * w as f64 * h as f64;
            }
        }
    }
    Ok(())
}

fn role_evo(mat: &str) -> &'static str {
    let n = mat.to_lowercase();
    let n = n.rsplit('\\').next().unwrap_or(&n);
    let has = |p: &str| regex::Regex::new(p).unwrap().is_match(n);
    if has(r"(tyre|tire)") {
        "tyres"
    } else if has(r"^ext_rim") {
        "rims"
    } else if has(r"(window|glass|windshield)") {
        "glass"
    } else if has(r"(decal|logo|badge|number|sticker)") {
        "decals"
    } else if has(r"(display|lcd|screen)") {
        "displays"
    } else if has(r"^ext_skin") {
        "livery/paint"
    } else if has(r"(light|lamp)") {
        "lights"
    } else if has(r"disc") {
        "discs"
    } else if n.starts_with("int_") {
        "interior"
    } else {
        "exterior other"
    }
}

fn varints(b: &[u8]) -> Vec<u64> {
    let mut o = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match aceconv::io::pb::read_varint(b, &mut i) {
            Ok(v) => o.push(v),
            Err(_) => break,
        }
    }
    o
}

fn evo(dir: &Path, root: &Path, out: &mut BTreeMap<&'static str, Acc>) -> anyhow::Result<()> {
    use aceconv::io::pb::Msg;
    let mut sizes: BTreeMap<String, Option<(String, u32, u32)>> = BTreeMap::new();
    let mut colour_of = |mat: &str| -> Option<(String, u32, u32)> {
        sizes.entry(mat.to_lowercase()).or_insert_with(|| {
            let mb = std::fs::read(root.join(mat.replace('\\', "/"))).ok()?;
            let m = Msg::parse(&mb).ok()?;
            // the car's own (unique-UV) colour map, else its baked occlusion
            // map: the editor placeholders and the shared tiled details
            // (common_assets\textures) are not what a surface's own
            // resolution is
            ["Base_BaseColorMap", "BaseColorMap", "Base_AmbientOcclusionMap", "AmbientOcclusionMap", "Red_BaseColorMap"].iter().find_map(|s| {
                let slot = aceconv::io::material::get_slot(&m, s)?;
                let l = slot.to_lowercase();
                if l.starts_with("editor") || l.contains("common_assets\\textures") {
                    return None;
                }
                let tb = std::fs::read(root.join(slot.replace('\\', "/"))).ok()?;
                let t = Msg::parse(&tb).ok()?;
                Some((slot, t.varint(1)? as u32, t.varint(2)? as u32))
            })
        }).clone()
    };
    let mut meshes = Vec::new();
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            let n = p.file_name().unwrap().to_string_lossy().to_lowercase();
            if p.is_dir() {
                walk(&p, out);
            } else if (n.ends_with(".mesh") || n.ends_with(".tyremesh")) && !n.contains("belt") && !n.contains("blur") {
                out.push(p);
            }
        }
    }
    walk(&dir.join("meshes"), &mut meshes);
    for p in meshes {
        let b = std::fs::read(&p)?;
        let top = Msg::parse(&b)?;
        let Some(body) = top.subs(5).into_iter().next() else { continue };
        let f = |n: u32| -> Vec<f32> { body.bytes(n).map(|b| b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()).unwrap_or_default() };
        let (pos, uv) = (f(5), f(7));
        let idx = body.bytes(11).map(varints).unwrap_or_default();
        for s in body.subs(4) {
            let mat = s.str(4).unwrap_or_default();
            let Some((tex, w, h)) = colour_of(&mat) else { continue };
            let role = role_evo(&mat);
            let a = out.entry(role).or_default();
            a.maps.insert((tex.rsplit('\\').next().unwrap_or("").to_lowercase(), w, h));
            let (st, n) = (s.varint(2).unwrap_or(0) as usize, s.varint(3).unwrap_or(0) as usize);
            let Some(tris) = idx.get(st..st + n) else { continue };
            for t in tris.chunks_exact(3) {
                let v = |i: u64| i as usize;
                if t.iter().any(|&i| v(i) * 3 + 2 >= pos.len() || v(i) * 2 + 1 >= uv.len()) {
                    continue;
                }
                let pp = [0, 1, 2].map(|j| { let i = v(t[j]) * 3; [pos[i] as f64, pos[i + 1] as f64, pos[i + 2] as f64] });
                let uu = [0, 1, 2].map(|j| { let i = v(t[j]) * 2; [uv[i], uv[i + 1]] });
                let (wa, ua) = tri_areas(pp, uu);
                if wa.is_finite() && ua.is_finite() {
                    a.area += wa;
                    a.texels += ua * w as f64 * h as f64;
                }
            }
        }
    }
    Ok(())
}

pub fn main() -> anyhow::Result<()> {
    let a: Vec<String> = crate::args().collect();
    let mode = a.get(1).cloned().unwrap_or_default();
    println!("car\trole\ttexels_per_m\tarea_m2\tmaps");
    for d in &a[2..] {
        let dir = PathBuf::from(d);
        let mut out = BTreeMap::new();
        let r = match mode.as_str() {
            "ac1" => ac1(&dir, &mut out),
            "evo" => {
                // <root>\content\cars\<id>
                let root = dir.ancestors().find(|a| a.join("content").is_dir()).unwrap_or(&dir).to_path_buf();
                evo(&dir, &root, &mut out)
            }
            _ => anyhow::bail!("texdensity ac1|evo <dir>..."),
        };
        if let Err(e) = r {
            eprintln!("{d}: {e:#}");
            continue;
        }
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        for (role, acc) in out {
            if acc.area < 1e-4 {
                continue;
            }
            let maps: Vec<String> = acc.maps.iter().take(4).map(|(n, w, h)| format!("{n} {w}x{h}")).collect();
            println!("{name}\t{role}\t{:.0}\t{:.2}\t{}", (acc.texels / acc.area).sqrt(), acc.area, maps.join(", "));
        }
    }
    Ok(())
}
