//! A map maker's own shapes: `.glb` / `.gltf` and `.obj` files in the
//! project's `assets\` folder. Metres, y up, front +z.
//!
//! The files may come from anybody: every length and index is checked, and
//! nothing outside `assets\` is read.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};

use super::matout::{mean_of, Pic, Store};
use super::mats::Look;
use super::meshout::{Buf, Level};
use super::props::Shape;
use super::v::{self, V3};
use crate::io::texture::{self, Fmt, Image};
use crate::track::textures::pot;

const MAX_TRIS: usize = 400_000;
const MAX_FILE: u64 = 512 << 20;

/// A material as the file gives it.
#[derive(Clone, Debug, Default)]
struct Mat {
    name: String,
    colour: [f32; 4],
    picture: Option<Vec<u8>>,
    normal: Option<Vec<u8>>,
    rough: f32,
    metal: f32,
    cut: bool,
    glow: bool,
}

type Model = Vec<(Mat, Buf)>;

/// The file of an asset id: its name, with or without `assets/` and ending.
pub fn find(project: &Path, id: &str) -> Option<PathBuf> {
    let rel = id.replace('/', "\\");
    let rel = rel.strip_prefix("assets\\").unwrap_or(&rel);
    if rel.is_empty() || !crate::slim::safe_rel(rel) {
        return None;
    }
    let base = project.join("assets").join(rel.replace('\\', "/"));
    let low = rel.to_lowercase();
    if [".glb", ".gltf", ".obj"].iter().any(|e| low.ends_with(e)) {
        return base.is_file().then_some(base);
    }
    ["glb", "gltf", "obj"].iter().map(|e| { let mut b = base.clone().into_os_string(); b.push("."); b.push(e); PathBuf::from(b) }).find(|p| p.is_file())
}

fn read(p: &Path) -> Result<Vec<u8>> {
    let n = std::fs::metadata(p).with_context(|| format!("no file {}", p.display()))?.len();
    if n > MAX_FILE {
        bail!("{} is larger than {} MB", p.display(), MAX_FILE >> 20);
    }
    std::fs::read(p).with_context(|| format!("read {}", p.display()))
}

/// A file named inside a model, beside it.
fn beside(model: &Path, name: &str) -> Option<Vec<u8>> {
    let rel = name.replace('/', "\\");
    if !crate::slim::safe_rel(&rel) {
        return None;
    }
    read(&model.parent()?.join(rel.replace('\\', "/"))).ok()
}

/// Read a model and write its materials.
pub fn load(project: &Path, id: &str, store: &mut Store) -> Result<Shape> {
    let Some(file) = find(project, id) else { bail!("no such thing in the library or the map's assets folder") };
    let low = file.to_string_lossy().to_lowercase();
    let model = if low.ends_with(".obj") { obj(&file)? } else { gltf(&file)? };
    let tris: usize = model.iter().map(|m| m.1.tris()).sum();
    if tris == 0 {
        bail!("the file has no triangles");
    }
    if tris > MAX_TRIS {
        bail!("{tris} triangles are too many (at most {MAX_TRIS})");
    }
    let stem = format!("own_{}", crate::track::materials::safe(id.rsplit(['/', '\\']).next().unwrap_or(id)));
    let mut parts: Vec<(String, Buf)> = Vec::new();
    let mut all = Buf::default();
    for (i, (m, b)) in model.into_iter().enumerate() {
        if b.is_empty() {
            continue;
        }
        let name = format!("{stem}_{i}_{}", crate::track::materials::safe(&m.name));
        let mut pic = match m.picture.as_deref().map(texture::decode_any) {
            Some(Ok(img)) => {
                let img = fit(&img);
                let mean = mean_of(&img);
                store.plain(&name, img, mean, [1.0; 2])
            }
            Some(Err(e)) => bail!("a picture of material {:?} cannot be read: {e}", m.name),
            None => Pic { mean: [1.0; 3], ..Default::default() },
        };
        if let Some(Ok(img)) = m.normal.as_deref().map(texture::decode_any) {
            pic.normal = store.image(&format!("{name}_nm"), fit(&img), Fmt::Bc6h, false);
        }
        pic.mean_rough = m.rough;
        let look = if m.glow { Look::Glow(1.5) } else if m.cut { Look::Cut } else { Look::Solid };
        // nothing brighter than white paint is in the open
        let bright = super::paint::luma([0, 1, 2].map(|k| pic.mean[k] * m.colour[k]));
        let dim = if m.glow { 1.0 } else { (0.6 / bright.max(1e-4)).min(1.0) };
        let path = store.thing(&name, &pic, [m.colour[0] * dim, m.colour[1] * dim, m.colour[2] * dim], m.rough.clamp(0.04, 1.0), m.metal.clamp(0.0, 1.0), look);
        all.add(&b, |p| p, |n| n);
        parts.push((path, b));
    }
    let (lo, hi) = all.bounds();
    let mut levels = vec![Level { from: 0.0, parts: parts.clone() }];
    let mut last = tris;
    for (from, ratio, error) in [(60.0f32, 0.35f32, 0.02f32), (180.0, 0.10, 0.06)] {
        if last < 600 {
            break;
        }
        let l: Vec<(String, Buf)> = parts.iter().map(|(m, b)| (m.clone(), b.simplify(ratio, error))).filter(|p| !p.1.is_empty()).collect();
        let n: usize = l.iter().map(|p| p.1.tris()).sum();
        if (n as f32) < 0.75 * last as f32 && n > 0 {
            levels.push(Level { from, parts: l });
            last = n;
        }
    }
    // what cars hit: its own form, lightened
    let solid = if all.tris() > 1500 { all.simplify(1200.0 / all.tris() as f32, 0.05) } else { all };
    let size = v::len(v::sub(hi, lo));
    Ok(Shape {
        levels, solid: Vec::new(), solid_mesh: Some(solid), until: if size > 12.0 { 0.0 } else { (size * 130.0).clamp(150.0, 1500.0) }, step: 0.0, chain: false, hits: true, lamps: Vec::new(), upright: true, plant: false, lo, hi, stock: None,
    })
}

/// Sides as powers of two, at most 2048.
fn fit(img: &Image) -> Image {
    let (w, h) = (pot(img.w, 2048), pot(img.h, 2048));
    if (w, h) == (img.w, img.h) { img.clone() } else { crate::track::textures::resample(img, w, h) }
}

// ------------------------------------------------------------------ obj ---

fn obj(file: &Path) -> Result<Model> {
    let text = String::from_utf8_lossy(&read(file)?).into_owned();
    let (mut p, mut t, mut n): (Vec<V3>, Vec<[f32; 2]>, Vec<V3>) = Default::default();
    let mut mats: Vec<Mat> = vec![Mat { name: "plain".into(), colour: [0.6, 0.6, 0.6, 1.0], rough: 0.7, ..Default::default() }];
    let mut out: Vec<(usize, Buf, bool)> = vec![(0, Buf::default(), true)];
    let mut cur = 0;
    let f3 = |w: &[&str]| -> Option<V3> { Some([w.first()?.parse().ok()?, w.get(1)?.parse().ok()?, w.get(2)?.parse().ok()?]).filter(|v: &V3| v.iter().all(|x| x.is_finite())) };
    for line in text.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.first().copied() {
            Some("v") => p.push(f3(&w[1..]).ok_or_else(|| anyhow!("bad line {line:?}"))?),
            Some("vn") => n.push(f3(&w[1..]).unwrap_or([0.0, 1.0, 0.0])),
            Some("vt") => {
                let g = |i: usize| w.get(i).and_then(|x| x.parse::<f32>().ok()).filter(|x| x.is_finite()).unwrap_or(0.0);
                t.push([g(1), 1.0 - g(2)]);
            }
            Some("mtllib") => {
                let name = line.trim().trim_start_matches("mtllib").trim();
                if let Some(b) = beside(file, name) {
                    mtl(&String::from_utf8_lossy(&b), file, &mut mats);
                }
            }
            Some("usemtl") => {
                let name = line.trim().trim_start_matches("usemtl").trim();
                let m = mats.iter().position(|m| m.name == name).unwrap_or(0);
                cur = match out.iter().position(|o| o.0 == m) {
                    Some(i) => i,
                    None => {
                        out.push((m, Buf::default(), true));
                        out.len() - 1
                    }
                };
            }
            Some("f") => {
                let pick = |s: &str, len: usize| -> Option<usize> {
                    let i: i64 = s.parse().ok()?;
                    let k = if i < 0 { len as i64 + i } else { i - 1 };
                    (k >= 0 && (k as usize) < len).then_some(k as usize)
                };
                let mut c: Vec<(V3, [f32; 2], Option<V3>)> = Vec::new();
                for x in &w[1..] {
                    let q: Vec<&str> = x.split('/').collect();
                    let Some(a) = pick(q[0], p.len()) else { bail!("a face names a point that is not there") };
                    let uv = q.get(1).filter(|s| !s.is_empty()).and_then(|s| pick(s, t.len())).map(|i| t[i]).unwrap_or([0.0; 2]);
                    c.push((p[a], uv, q.get(2).and_then(|s| pick(s, n.len())).map(|i| n[i])));
                }
                if c.len() < 3 {
                    continue;
                }
                let o = &mut out[cur];
                let base = o.1.pos.len() as u32;
                let face = v::norm(v::cross(v::sub(c[1].0, c[0].0), v::sub(c[2].0, c[0].0)));
                o.2 &= c.iter().all(|x| x.2.is_some());
                for x in &c {
                    o.1.vert(x.0, x.2.unwrap_or(face), x.1);
                }
                for i in 1..c.len() as u32 - 1 {
                    o.1.tri(base, base + i, base + i + 1);
                }
                if o.1.tris() > MAX_TRIS {
                    bail!("more than {MAX_TRIS} triangles");
                }
            }
            _ => {}
        }
    }
    Ok(out.into_iter().map(|(m, mut b, own)| {
        if !own {
            b.smooth(40.0);
        }
        (mats[m].clone(), b)
    }).collect())
}

fn mtl(text: &str, model: &Path, out: &mut Vec<Mat>) {
    for line in text.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        let g = |i: usize| w.get(i).and_then(|x| x.parse::<f32>().ok()).filter(|x| x.is_finite());
        if w.first() == Some(&"newmtl") {
            out.push(Mat { name: line.trim()[6..].trim().to_string(), colour: [1.0; 4], rough: 0.7, ..Default::default() });
            continue;
        }
        if out.len() < 2 {
            continue;
        }
        let m = out.last_mut().unwrap();
        match w.first().copied() {
            Some("Kd") => {
                if let (Some(a), Some(b), Some(c)) = (g(1), g(2), g(3)) {
                    m.colour = [a.clamp(0.0, 1.0), b.clamp(0.0, 1.0), c.clamp(0.0, 1.0), 1.0];
                }
            }
            Some("Ns") => m.rough = (2.0 / (g(1).unwrap_or(10.0).max(0.0) + 2.0)).sqrt().clamp(0.05, 1.0),
            Some("map_Kd") => {
                let name = line.trim()[6..].trim();
                m.picture = beside(model, name).or_else(|| beside(model, w.last().unwrap_or(&"")));
                if m.colour[..3].iter().all(|c| *c < 0.02) {
                    m.colour = [1.0; 4];
                }
            }
            Some("map_d") => m.cut = true,
            Some("map_Bump" | "norm") => m.normal = beside(model, w.last().unwrap_or(&"")),
            _ => {}
        }
    }
}

// ----------------------------------------------------------------- gltf ---

struct Gltf {
    j: Value,
    bufs: Vec<Vec<u8>>,
    file: PathBuf,
}

fn u32le(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
}

fn data_uri(s: &str) -> Option<Vec<u8>> {
    let b = s.split_once(";base64,")?.1;
    let mut out = Vec::with_capacity(b.len() * 3 / 4);
    let (mut acc, mut n) = (0u32, 0);
    for c in b.bytes() {
        let x = match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' => 62, b'/' => 63, b'=' => break, _ => continue };
        acc = acc << 6 | x as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
        }
    }
    Some(out)
}

impl Gltf {
    fn list(&self, k: &str) -> &[Value] {
        self.j[k].as_array().map(|v| v.as_slice()).unwrap_or(&[])
    }

    fn view(&self, i: usize) -> Option<(&[u8], usize)> {
        let v = self.list("bufferViews").get(i)?;
        let b = self.bufs.get(v["buffer"].as_u64()? as usize)?;
        let o = v["byteOffset"].as_u64().unwrap_or(0) as usize;
        let l = v["byteLength"].as_u64()? as usize;
        Some((b.get(o..o.checked_add(l)?)?, v["byteStride"].as_u64().unwrap_or(0) as usize))
    }

    /// An accessor as rows of numbers.
    fn rows(&self, i: usize) -> Result<(Vec<f32>, usize)> {
        let a = self.list("accessors").get(i).ok_or_else(|| anyhow!("missing accessor {i}"))?;
        let n = a["count"].as_u64().unwrap_or(0) as usize;
        let w = match a["type"].as_str() { Some("SCALAR") => 1, Some("VEC2") => 2, Some("VEC3") => 3, Some("VEC4") => 4, _ => bail!("accessor {i} of a kind not used here") };
        let ct = a["componentType"].as_u64().unwrap_or(0);
        let cs = match ct { 5120 | 5121 => 1, 5122 | 5123 => 2, 5125 | 5126 => 4, _ => bail!("accessor {i}: unknown numbers") };
        let norm = a["normalized"].as_bool().unwrap_or(false);
        if n > 6_000_000 {
            bail!("accessor {i} is too long");
        }
        let Some(vi) = a["bufferView"].as_u64() else { return Ok((vec![0.0; n * w], w)) };
        let (d, stride) = self.view(vi as usize).ok_or_else(|| anyhow!("accessor {i} points outside the file"))?;
        let o = a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let stride = if stride == 0 { w * cs } else { stride };
        let mut out = Vec::with_capacity(n * w);
        for r in 0..n {
            for c in 0..w {
                let at = r.checked_mul(stride).and_then(|x| x.checked_add(o + c * cs)).ok_or_else(|| anyhow!("accessor {i} overflows"))?;
                let b = d.get(at..at + cs).ok_or_else(|| anyhow!("accessor {i} points outside the file"))?;
                out.push(match ct {
                    5120 => { let x = b[0] as i8 as f32; if norm { (x / 127.0).max(-1.0) } else { x } }
                    5121 => { let x = b[0] as f32; if norm { x / 255.0 } else { x } }
                    5122 => { let x = i16::from_le_bytes([b[0], b[1]]) as f32; if norm { (x / 32767.0).max(-1.0) } else { x } }
                    5123 => { let x = u16::from_le_bytes([b[0], b[1]]) as f32; if norm { x / 65535.0 } else { x } }
                    5125 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
                    _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                });
            }
        }
        Ok((out, w))
    }

    fn indices(&self, i: usize) -> Result<Vec<u32>> {
        // (kept apart from `rows`: large indices do not fit a float)
        let a = self.list("accessors").get(i).ok_or_else(|| anyhow!("missing accessor {i}"))?;
        let n = a["count"].as_u64().unwrap_or(0) as usize;
        let (d, stride) = a["bufferView"].as_u64().and_then(|v| self.view(v as usize)).ok_or_else(|| anyhow!("indices point outside the file"))?;
        let o = a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let cs = match a["componentType"].as_u64() { Some(5121) => 1usize, Some(5123) => 2, Some(5125) => 4, _ => bail!("indices of an unknown kind") };
        let stride = if stride == 0 { cs } else { stride };
        if n > 6_000_000 {
            bail!("too many indices");
        }
        (0..n).map(|r| {
            let at = o + r * stride;
            let b = d.get(at..at + cs).ok_or_else(|| anyhow!("indices point outside the file"))?;
            Ok(match cs { 1 => b[0] as u32, 2 => u16::from_le_bytes([b[0], b[1]]) as u32, _ => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) })
        }).collect()
    }

    fn picture(&self, tex: &Value) -> Option<Vec<u8>> {
        let t = self.list("textures").get(tex["index"].as_u64()? as usize)?;
        let im = self.list("images").get(t["source"].as_u64()? as usize)?;
        if let Some(v) = im["bufferView"].as_u64() {
            return self.view(v as usize).map(|x| x.0.to_vec());
        }
        let u = im["uri"].as_str()?;
        if u.starts_with("data:") { data_uri(u) } else { beside(&self.file, u) }
    }

    fn material(&self, i: Option<usize>) -> Mat {
        let Some(m) = i.and_then(|i| self.list("materials").get(i)) else { return Mat { name: "plain".into(), colour: [0.7, 0.7, 0.7, 1.0], rough: 0.7, ..Default::default() } };
        let p = &m["pbrMetallicRoughness"];
        let c = p["baseColorFactor"].as_array().map(|a| std::array::from_fn(|k| a.get(k).and_then(|x| x.as_f64()).unwrap_or(1.0).clamp(0.0, 1.0) as f32)).unwrap_or([1.0; 4]);
        let glow = m["emissiveFactor"].as_array().map_or(false, |a| a.iter().any(|x| x.as_f64().unwrap_or(0.0) > 0.5));
        Mat {
            name: m["name"].as_str().unwrap_or("material").to_string(), colour: c, picture: self.picture(&p["baseColorTexture"]), normal: self.picture(&m["normalTexture"]),
            rough: p["roughnessFactor"].as_f64().unwrap_or(if p["metallicRoughnessTexture"].is_object() { 0.7 } else { 1.0 }) as f32,
            metal: p["metallicFactor"].as_f64().unwrap_or(0.0) as f32 * if p["metallicRoughnessTexture"].is_object() { 0.0 } else { 1.0 },
            cut: m["alphaMode"].as_str().map_or(false, |a| a != "OPAQUE") || m["doubleSided"].as_bool() == Some(true), glow,
        }
    }
}

type M = [[f32; 4]; 4];

fn mm(a: &M, b: &M) -> M {
    let mut o = [[0.0; 4]; 4];
    for (i, r) in o.iter_mut().enumerate() {
        for (j, x) in r.iter_mut().enumerate() {
            *x = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

fn gltf(file: &Path) -> Result<Model> {
    let b = read(file)?;
    let (json, bin) = if b.starts_with(b"glTF") {
        let (mut at, mut json, mut bin) = (12usize, None, None);
        while let (Some(l), Some(k)) = (u32le(&b, at), u32le(&b, at + 4)) {
            let d = b.get(at + 8..(at + 8).saturating_add(l as usize)).ok_or_else(|| anyhow!("the file is cut short"))?;
            match k { 0x4E4F534A => json = Some(d), 0x004E4942 if bin.is_none() => bin = Some(d.to_vec()), _ => {} }
            at += 8 + l as usize;
        }
        (json.ok_or_else(|| anyhow!("no scene in the file"))?.to_vec(), bin)
    } else {
        (b, None)
    };
    let j: Value = serde_json::from_slice(&json).context("the scene in the file cannot be read")?;
    if let Some(r) = j["extensionsRequired"].as_array().filter(|a| !a.is_empty()) {
        let bad: Vec<&str> = r.iter().filter_map(|x| x.as_str()).filter(|x| !["KHR_materials_unlit", "KHR_texture_transform", "KHR_mesh_quantization"].contains(x)).collect();
        if !bad.is_empty() {
            bail!("the file needs {} - save it without compression", bad.join(", "));
        }
    }
    let mut bufs = Vec::new();
    for (i, x) in j["buffers"].as_array().into_iter().flatten().enumerate() {
        bufs.push(match x["uri"].as_str() {
            Some(u) if u.starts_with("data:") => data_uri(u).ok_or_else(|| anyhow!("buffer {i} cannot be read"))?,
            Some(u) => beside(file, u).ok_or_else(|| anyhow!("no file {u} beside the model"))?,
            None => bin.clone().ok_or_else(|| anyhow!("buffer {i} is missing"))?,
        });
    }
    let g = Gltf { j, bufs, file: file.to_path_buf() };
    let mut out: Vec<(Option<usize>, Buf)> = Vec::new();
    let scene = g.j["scene"].as_u64().unwrap_or(0) as usize;
    let roots: Vec<usize> = match g.list("scenes").get(scene).and_then(|s| s["nodes"].as_array()) {
        Some(n) => n.iter().filter_map(|x| x.as_u64()).map(|x| x as usize).collect(),
        None => (0..g.list("nodes").len()).collect(),
    };
    const ID: M = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let mut todo: Vec<(usize, M, u32)> = roots.into_iter().map(|r| (r, ID, 0)).collect();
    let mut seen = 0;
    while let Some((i, parent, depth)) = todo.pop() {
        seen += 1;
        if depth > 64 || seen > 100_000 {
            bail!("the file's parts are nested in a circle");
        }
        let Some(n) = g.list("nodes").get(i) else { continue };
        let f = |k: &str, l: usize| -> Option<Vec<f32>> { n[k].as_array().map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect::<Vec<f32>>()).filter(|a| a.len() == l && a.iter().all(|x| x.is_finite())) };
        let own = if let Some(m) = f("matrix", 16) {
            std::array::from_fn(|r| std::array::from_fn(|c| m[c * 4 + r]))
        } else {
            let (t, q, s) = (f("translation", 3).unwrap_or(vec![0.0; 3]), f("rotation", 4).unwrap_or(vec![0.0, 0.0, 0.0, 1.0]), f("scale", 3).unwrap_or(vec![1.0; 3]));
            let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
            let r = [[1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)], [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)], [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)]];
            let mut m = ID;
            for a in 0..3 {
                for b in 0..3 {
                    m[a][b] = r[a][b] * s[b];
                }
                m[a][3] = t[a];
            }
            m
        };
        let m = mm(&parent, &own);
        for c in n["children"].as_array().into_iter().flatten().filter_map(|x| x.as_u64()) {
            todo.push((c as usize, m, depth + 1));
        }
        let Some(mesh) = n["mesh"].as_u64().and_then(|k| g.list("meshes").get(k as usize)) else { continue };
        let point = |p: &[f32]| -> V3 { std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3]) };
        let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
        // normals: the cofactor matrix
        let co: [[f32; 3]; 3] = std::array::from_fn(|r| std::array::from_fn(|c| {
            let (r1, r2, c1, c2) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
            m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
        }));
        let sg = if det < 0.0 { -1.0 } else { 1.0 };
        for p in mesh["primitives"].as_array().into_iter().flatten() {
            if p["mode"].as_u64().unwrap_or(4) != 4 {
                continue;
            }
            let at = &p["attributes"];
            let Some(pi) = at["POSITION"].as_u64() else { continue };
            let (pos, w) = g.rows(pi as usize)?;
            if w != 3 {
                bail!("positions of a wrong kind");
            }
            let count = pos.len() / 3;
            let nrm = at["NORMAL"].as_u64().map(|i| g.rows(i as usize)).transpose()?.filter(|n| n.1 == 3 && n.0.len() == count * 3);
            let uv = at["TEXCOORD_0"].as_u64().map(|i| g.rows(i as usize)).transpose()?.filter(|n| n.1 == 2 && n.0.len() == count * 2);
            let idx = match p["indices"].as_u64() { Some(i) => g.indices(i as usize)?, None => (0..count as u32).collect() };
            if idx.iter().any(|i| *i as usize >= count) {
                bail!("a triangle names a point that is not there");
            }
            let mi = p["material"].as_u64().map(|x| x as usize);
            let k = match out.iter().position(|o| o.0 == mi) { Some(k) => k, None => { out.push((mi, Buf::default())); out.len() - 1 } };
            let mut b = Buf::default();
            for i in 0..count {
                let nn = nrm.as_ref().map(|n| { let q = &n.0[i * 3..i * 3 + 3]; v::norm(std::array::from_fn(|r| (co[r][0] * q[0] + co[r][1] * q[1] + co[r][2] * q[2]) * sg)) }).unwrap_or([0.0, 1.0, 0.0]);
                let q = point(&pos[i * 3..i * 3 + 3]);
                if !q.iter().all(|x| x.is_finite() && x.abs() < 1e5) {
                    bail!("a point lies nowhere");
                }
                b.vert(q, nn, uv.as_ref().map(|u| [u.0[i * 2], u.0[i * 2 + 1]]).unwrap_or([0.0; 2]));
            }
            for t in idx.chunks_exact(3) {
                if det < 0.0 { b.tri(t[0], t[2], t[1]) } else { b.tri(t[0], t[1], t[2]) }
            }
            if nrm.is_none() {
                b.smooth(40.0);
            }
            out[k].1.add(&b, |p| p, |n| n);
            if out[k].1.tris() > MAX_TRIS {
                bail!("more than {MAX_TRIS} triangles");
            }
        }
    }
    Ok(out.into_iter().map(|(m, b)| (g.material(m), b)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aceconv_map_import_{name}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("assets")).unwrap();
        d
    }

    #[test]
    fn reads_an_obj_with_its_material() {
        let d = dir("obj");
        std::fs::write(d.join("assets/box.obj"), "mtllib box.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nusemtl red\nf 1/1 2/2 3/3 4/4\n").unwrap();
        std::fs::write(d.join("assets/box.mtl"), "newmtl red\nKd 0.8 0.1 0.1\nNs 100\n").unwrap();
        let mut st = Store::new("t", &d, None);
        let s = load(&d, "box", &mut st).unwrap();
        assert_eq!(s.levels[0].parts[0].1.tris(), 2);
        assert_eq!(s.levels[0].parts[0].1.nrm[0], [0.0, 0.0, 1.0]);
        assert_eq!(s.hi, [1.0, 1.0, 0.0]);
        // nothing outside the folder
        assert!(find(&d, "..\\map").is_none() && find(&d, "C:\\x.obj").is_none());
        std::fs::write(d.join("assets/bad.obj"), "v 0 0 0\nf 1 2 3\n").unwrap();
        assert!(load(&d, "bad.obj", &mut st).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn reads_a_glb_with_a_turned_part() {
        let d = dir("glb");
        let mut bin: Vec<u8> = Vec::new();
        for f in [0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] { bin.extend(f.to_le_bytes()); }
        for i in [0u16, 1, 2, 0] { bin.extend(i.to_le_bytes()); }
        let j = serde_json::json!({
            "asset": {"version": "2.0"}, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0, "translation": [5.0, 0.0, 0.0], "rotation": [0.0, 0.70710678, 0.0, 0.70710678]}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1, "material": 0}]}], "materials": [{"name": "m", "pbrMetallicRoughness": {"baseColorFactor": [0.2, 0.4, 0.6, 1.0]}}],
            "buffers": [{"byteLength": bin.len()}], "bufferViews": [{"buffer": 0, "byteLength": 36}, {"buffer": 0, "byteOffset": 36, "byteLength": 6}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}, {"bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR"}],
        }).to_string();
        let mut js = j.into_bytes();
        while js.len() % 4 != 0 { js.push(b' '); }
        let mut f = b"glTF".to_vec();
        f.extend(2u32.to_le_bytes());
        f.extend(((12 + 8 + js.len() + 8 + bin.len()) as u32).to_le_bytes());
        f.extend((js.len() as u32).to_le_bytes());
        f.extend(0x4E4F534Au32.to_le_bytes());
        f.extend(&js);
        f.extend((bin.len() as u32).to_le_bytes());
        f.extend(0x004E4942u32.to_le_bytes());
        f.extend(&bin);
        std::fs::write(d.join("assets/t.glb"), &f).unwrap();
        let mut st = Store::new("t", &d, None);
        let s = load(&d, "assets/t.glb", &mut st).unwrap();
        let b = &s.levels[0].parts[0].1;
        // a quarter turn about y takes +x to -z
        assert!(v::dist(b.pos[1], [5.0, 0.0, -1.0]) < 1e-4, "{:?}", b.pos);
        assert!(v::dot(b.nrm[0], [1.0, 0.0, 0.0]) > 0.99, "{:?}", b.nrm[0]);
        // cut short: an error, no crash
        std::fs::write(d.join("assets/c.glb"), &f[..f.len() - 20]).unwrap();
        assert!(load(&d, "c", &mut st).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
