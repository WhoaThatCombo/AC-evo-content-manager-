//! The exterior's cut-outs (decals, race numbers, grilles: material blend
//! state 1, alpha to coverage) as the game can draw them.
//!
//! The game cuts them by their opacity map at any UV, but reads their
//! COLOUR map clamped to 0..1, where an ordinary body part's wraps. kn5
//! UVs run v 0..-1, so every converted decal showed one row of its atlas:
//! ks_porsche_919_hybrid_2016's number 2, HY, P1 and WEC badges came out
//! plain red or white (the texels straight above them at v 0), its bolts
//! red, ks_corvette_c7r's windscreen banner black. Photos of both in the
//! game; the stock cars agree: of 98 stock exterior cut-outs with a colour
//! map 93 keep inside 0..1, and the grilles that tile (38 of them over 30
//! repeats) carry no colour map but one colour. (The cabin's wrap: 59 of
//! 163 stock ones tile their colour map, stitches mostly.)
//!
//! So: whole tiles off every piece's UVs, and a cut-out that still tiles
//! gets its map's mean colour instead of the map.

use anyhow::Result;

use crate::car::fx;
use crate::car::materials::Tex;
use crate::det::{HashMap, HashSet};
use crate::files::Files;
use crate::io::material::{get_prop, get_slot, set_prop, set_slot};
use crate::io::pb::{self, Msg};

/// How far past the tile's edge a piece may poke (one stretched texel row,
/// not a repeat).
const EDGE: f32 = 0.06;
/// The share of a cut-out's area that may stay outside before its colour
/// map goes.
const OUT: f64 = 0.1;

/// Whether the game cuts this material and clamps its colour map.
fn cut(m: &Msg) -> bool {
    let sh = m.str(1).unwrap_or_default();
    m.varint(2) == Some(1) && !sh.contains("Interior") && sh != "VehicleLed"
}

/// Moves every connected piece of the triangles `tris` by whole tiles so
/// its middle lies in 0..1. Returns the share of the area that still
/// leaves the tile.
fn into_tile(pos: &[f32], uv: &mut [f32], tris: &[u32]) -> f64 {
    let mut of: HashMap<u32, u32> = HashMap::default();
    for &v in tris {
        of.entry(v).or_insert(v);
    }
    fn root(of: &mut HashMap<u32, u32>, mut v: u32) -> u32 {
        while of[&v] != v {
            let up = of[&of[&v]];
            of.insert(v, up);
            v = up;
        }
        v
    }
    for t in tris.chunks_exact(3) {
        let r = [root(&mut of, t[0]), root(&mut of, t[1]), root(&mut of, t[2])];
        let lo = r[0].min(r[1]).min(r[2]);
        for x in r {
            of.insert(x, lo);
        }
    }
    let mut verts: Vec<u32> = tris.to_vec();
    verts.sort_unstable();
    verts.dedup();
    let mut span: HashMap<u32, [f32; 4]> = HashMap::default();
    for &v in &verts {
        let (r, i) = (root(&mut of, v), v as usize * 2);
        let s = span.entry(r).or_insert([f32::MAX, f32::MAX, f32::MIN, f32::MIN]);
        for k in 0..2 {
            s[k] = s[k].min(uv[i + k]);
            s[k + 2] = s[k + 2].max(uv[i + k]);
        }
    }
    for &v in &verts {
        let r = root(&mut of, v);
        let s = span[&r];
        for k in 0..2 {
            let d = ((s[k] + s[k + 2]) / 2.0).floor();
            if d.is_finite() {
                uv[v as usize * 2 + k] -= d;
            }
        }
    }
    let (mut all, mut out) = (0f64, 0f64);
    for t in tris.chunks_exact(3) {
        let p = [0, 1, 2].map(|j| [0, 1, 2].map(|k| pos[t[j] as usize * 3 + k] as f64));
        let (a, b) = ([0, 1, 2].map(|k| p[1][k] - p[0][k]), [0, 1, 2].map(|k| p[2][k] - p[0][k]));
        let c = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let area = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
        all += area;
        if t.iter().any(|&v| (0..2).any(|k| !(-EDGE..=1.0 + EDGE).contains(&uv[v as usize * 2 + k]))) {
            out += area;
        }
    }
    if all > 0.0 { out / all } else { 0.0 }
}

/// Every cut-out of the car's meshes, once all its materials are written.
pub fn write(files: &mut Files, id: &str, tex: &Tex) -> Result<Vec<String>> {
    let base = format!("content\\cars\\{id}\\");
    let name = |p: &str| p.rsplit('\\').next().unwrap_or(p).to_lowercase();
    // a section's material and the liveries' versions of it share a file name
    let mut cuts: HashMap<String, Vec<String>> = HashMap::default();
    for p in files.under(base.trim_end_matches('\\')) {
        if p.to_lowercase().ends_with(".material") && files.get(&p).and_then(|b| Msg::parse(b).ok()).is_some_and(|m| cut(&m)) {
            cuts.entry(name(&p)).or_default().push(p);
        }
    }
    let mut tiled: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::default();
    for path in files.under(&format!("{base}meshes")) {
        let l = path.to_lowercase();
        if !l.ends_with(".mesh") || l.ends_with("_interior.mesh") {
            continue;
        }
        let Some(mut top) = files.get(&path).and_then(|b| Msg::parse(b).ok()) else { continue };
        let mut changed = false;
        for (li, i) in top.idx(5).into_iter().enumerate() {
            let lod = top.open(i)?;
            let parts: Vec<(String, usize, usize)> = lod.subs(4).iter().filter_map(|s| {
                let n = name(&s.str(4)?);
                cuts.contains_key(&n).then(|| (n, s.varint(2).unwrap_or(0) as usize, s.varint(3).unwrap_or(0) as usize))
            }).collect();
            if parts.is_empty() {
                continue;
            }
            let idx: Vec<u32> = lod.bytes(11).map(|b| pb::varints(b).into_iter().map(|x| x as u32).collect()).unwrap_or_default();
            let pos = fx::stream(lod, 5);
            let mut uv = fx::stream(lod, 7);
            for (n, a, c) in parts {
                let Some(tris) = idx.get(a..a + c) else { continue };
                if tris.iter().any(|&v| v as usize * 3 + 2 >= pos.len() || v as usize * 2 + 1 >= uv.len()) {
                    continue;
                }
                let out = into_tile(&pos, &mut uv, tris);
                seen.insert(n.clone());
                if li == 0 && out > OUT && !tiled.contains(&n) {
                    tiled.push(n);
                }
            }
            fx::set_stream(lod, 7, &uv);
            changed = true;
        }
        if changed {
            files.put(&path, top.encode());
        }
    }
    let mut plain = 0;
    for p in tiled.iter().flat_map(|n| cuts[n].clone()) {
        let Some(mut m) = files.get(&p).and_then(|b| Msg::parse(b).ok()) else { continue };
        if get_prop(&m, "Base_HasBaseColorMap", 1).map_or(true, |v| v[0] < 0.5) {
            continue;
        }
        let Some(c) = get_slot(&m, "Base_BaseColorMap").and_then(|t| tex.cut_colour(&t)) else { continue };
        set_slot(&mut m, "Base_BaseColorMap", "");
        set_prop(&mut m, "Base_HasBaseColorMap", &[0.0]);
        // (its metalness map goes with it; the scalar is the map's mean)
        if get_slot(&m, "Base_MetalnessMap").is_some_and(|t| !t.is_empty()) {
            set_slot(&mut m, "Base_MetalnessMap", "");
            set_prop(&mut m, "Base_HasMetalnessMap", &[0.0]);
        }
        set_prop(&mut m, "Base_Basecolor", &[c[0], c[1], c[2], 1.0]);
        files.put(&p, m.encode());
        plain += 1;
    }
    if seen.is_empty() {
        return Ok(vec![]);
    }
    Ok(vec![format!("cut-outs: {} section(s) on the exterior in one tile, {} that tile in one colour ({plain} material(s))", seen.len() - tiled.len(), tiled.len())])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two quads: a kn5 decal at v -1..0, and a grille of 6 tiles.
    #[test]
    fn pieces_go_to_the_first_tile() {
        let pos: Vec<f32> = (0..8).flat_map(|i| [(i % 2) as f32 + (i / 4) as f32 * 5.0, ((i / 2) % 2) as f32, 0.0]).collect();
        let quad = |b: u32| [b, b + 1, b + 2, b + 1, b + 3, b + 2];
        let mut uv: Vec<f32> = vec![0.2, -0.9, 0.6, -0.9, 0.2, -0.4, 0.6, -0.4, -3.0, 2.0, 3.0, 2.0, -3.0, 8.0, 3.0, 8.0];
        assert_eq!(into_tile(&pos, &mut uv, &quad(0)), 0.0);
        for (a, b) in uv[..4].iter().zip([0.2, 0.1, 0.6, 0.1]) {
            assert!((a - b).abs() < 1e-6, "{uv:?}");
        }
        // the other piece is not touched by the first
        assert_eq!(uv[8], -3.0);
        assert_eq!(into_tile(&pos, &mut uv, &quad(4)), 1.0);
        // both at once: half of the area tiles
        assert!((into_tile(&pos, &mut uv, &[quad(0), quad(4)].concat()) - 0.5).abs() < 1e-9);
    }
}
