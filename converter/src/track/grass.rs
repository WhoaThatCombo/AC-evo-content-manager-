//! The grass carpet (requirement track-grass-carpet): the game's 3D grass
//! tufts on the AC1 grass ground near the track.
//!
//! Game facts (stock containers `ground_grass*.scene`, `ground_vegetation*.
//! scene`, loaded with the scene and listed in no row; measured with the
//! clean P9 density tool against the stock ideal lines and their side
//! widths): the carpet is ISMesh nodes of `low\grass\tracks_terrain_
//! vegetation` tufts (grass_2_b4 cull 150 m, grass_2_b3 cull 120 m), yaw
//! plus a tilt to the ground, scales xz 0.5..1.8 with y 0.55..0.75 of it.
//! Instances per m² of covered grass ground (4 m cells holding a tuft)
//! against the distance to the road edge, brands_hatch / imola / spa /
//! monza: 0..2 m 5.6 / 10.3 / 9.0 / 1.4, 5..10 m 4.3 / 6.9 / 7.2 / 1.1,
//! 10..20 m 3.5 / 6.0 / 5.8 / 0.9, 20..35 m 1.8 / 2.1 / 3.3 / 0.6, 35..50 m
//! 1.3 / 1.1 / 2.6 / 0.4, 50..75 m 0.8 / 0.55 / 1.6 / 0.24, 75..100 m 0.47 /
//! 0.24 / 0.75 / 0.29, 100..150 m 0.4 / 0.19 / 0.38 / 0.23, none beyond
//! 150..200 m; totals 0.84M / 1.2M / 1.33M / 0.26M.
//!
//! Ours:
//! - a 2 m raster over the drivable area + [`REACH`]: each cell is road
//!   (a drivable physics surface: road, kerb, pit, verge), grass (the grass
//!   kind, `classes::surface_kind`) or other, from the top-most physics
//!   surface; where no physics mesh lies, drawn grass (an opaque material
//!   on grass physics elsewhere, or named grass / lawn / terrain, not sand
//!   or gravel) counts as grass; distance to the road by a two-pass chamfer
//!   transform;
//! - cells within [`CORRIDOR`] of an AI line get none;
//! - density [`density`] (per m² of grass, the brands_hatch profile: the
//!   calibration twin); over twice [`BUDGET`] the reach shrinks (x0.7 steps,
//!   down to 40 m), then the rest is thinned evenly to the budget;
//! - per cell, the count is drawn (fraction by hash) and placed on jittered
//!   strata of the cell (sqrt(k) x sqrt(k), a hash-shuffled subset), so no
//!   rows show; every tuft is checked on the ground index: grass under it,
//!   slope under 57 degrees, no drivable ground within 0.45 m (cells near
//!   the road), and no drawn opaque geometry 0.3..30 m above it (barriers,
//!   buildings, stands), and the drawn ground at the tuft (the top-most
//!   drawn opaque surface within 0.5 m of it) must not show bare ground:
//!   no material of a road / kerb / sand / concrete / pit class, and where
//!   it is an AC1 multilayer, not a spot whose mask gives over half its
//!   weight to bare layers ([`bare_channels`]: paths, dirt and gravel are
//!   often painted inside the grass material, Imola's service road);
//! - tufts: the two catalogue grass meshes closest in colour to the AC1
//!   grass (the one with the longer cull first); the second takes a third
//!   of the tufts within 35 m; yaw from the hash, tilted to the ground
//!   normal; scale xz 0.8..1.6, y 0.6..0.8 of it; 2 cm sunk;
//! - nodes per mesh and [`TILE`] m tile, at most [`NODE_CAP`] each, in the
//!   containers `decor_grass_<n>` of at most [`CONTAINER_CAP`] tufts
//!   (loaded with the scene, as stock);
//! - seeds: SplitMix64 of FNV-1a of (track id, cell); deterministic.

use rayon::prelude::*;
use std::collections::HashSet;

use super::classes::Kind;
use super::csptrees::{fnv, splitmix, uniform};
use super::ground::{Ground, Tri};
use super::scan::{Role, Scan};
use super::scene::Entity;
use super::vegcat::{Catalogue, Family};
use super::vegetation::{nodes, Inst};

pub const CELL: f32 = 2.0;
/// Grass reaches this far from the road (ours; stock none past 150..200 m).
pub const REACH: f32 = 150.0;
/// No tufts this close to an AI line (ours).
pub const CORRIDOR: f32 = 3.5;
/// Most tufts per track (ours: the stock spa / imola totals).
pub const BUDGET: usize = 1_300_000;
/// Node tile edge and cap (ours; the largest stock node holds 1.13M).
pub const TILE: f32 = 512.0;
pub const NODE_CAP: usize = 250_000;
pub const CONTAINER: &str = "decor_grass";
/// Most tufts per container (ours: about 11 MB of scene each).
pub const CONTAINER_CAP: usize = 300_000;

/// Split the nodes into containers of at most CONTAINER_CAP tufts (whole
/// nodes, in order).
pub fn containers(nodes: Vec<Entity>) -> Vec<Vec<Entity>> {
    let mut out: Vec<Vec<Entity>> = Vec::new();
    let mut n = 0usize;
    for e in nodes {
        let k = e.actor.1.sub(7).and_then(|t| t.bytes(2).map(|b| b.len() / 12)).unwrap_or(0);
        if out.is_empty() || n + k > CONTAINER_CAP {
            out.push(Vec::new());
            n = 0;
        }
        n += k;
        out.last_mut().unwrap().push(e);
    }
    out
}

/// Tufts per m² of grass at `d` metres from the road edge (ours, the
/// brands_hatch profile).
pub fn density(d: f32) -> f32 {
    const P: [(f32, f32); 10] = [(0.0, 5.5), (2.0, 5.0), (5.0, 4.5), (10.0, 3.8), (20.0, 2.6), (35.0, 1.6), (50.0, 1.1), (75.0, 0.6), (100.0, 0.4), (150.0, 0.0)];
    if d <= 0.0 {
        return P[0].1;
    }
    for w in P.windows(2) {
        if d <= w[1].0 {
            let t = (d - w[0].0) / (w[1].0 - w[0].0);
            return w[0].1 + (w[1].1 - w[0].1) * t;
        }
    }
    0.0
}

pub struct Inputs<'a> {
    pub scan: &'a Scan<'a>,
    pub cat: &'a Catalogue,
    pub ground: &'a Ground,
    pub kinds: &'a [Kind],
    /// AI line points (every layout)
    pub lines: &'a [Vec<[f32; 3]>],
    pub track_id: &'a str,
    /// scan meshes not drawn (replaced cards): not cover
    pub dropped: &'a [bool],
}

#[derive(Default)]
pub struct Carpet {
    pub entities: Vec<Entity>,
    pub report: Vec<String>,
    pub notes: Vec<String>,
    pub instances: usize,
}

const ROAD: u8 = 1;
const GRASS: u8 = 2;
const OTHER: u8 = 3;
/// grass drawn where no physics mesh lies (AC1 terrain outside the physics)
const VGRASS: u8 = 4;

fn is_grass(c: u8) -> bool {
    c == GRASS || c == VGRASS
}

/// A drawn AC1 material that shows grass (not sand / gravel / dirt).
fn grass_material(scan: &Scan, g: usize, cls: &super::classes::MatClass) -> bool {
    if super::materials::transparent(scan, g) || super::vegetation::card_class(scan, g).is_some() {
        return false;
    }
    match cls.kind {
        Some(k) => k == Kind::Grass,
        None => {
            let m = scan.material(g);
            let t = format!("{} {}", m.name, m.texture("txDiffuse").unwrap_or("")).to_uppercase();
            ["GRASS", "ERBA", "LAWN", "TERRAIN", "MEADOW", "FIELD"].iter().any(|w| t.contains(w))
                && !["SAND", "GRAVEL", "GHIAIA", "SABBIA", "DIRT", "MUD", "ASPH", "ROAD"].iter().any(|w| t.contains(w))
        }
    }
}

/// Where an AC1 multilayer ground paints a bare layer (a path, dirt,
/// gravel, tarmac) through its mask: per mask texel, the bare channels'
/// share of the mask weight, 0..255.
pub struct BareMask {
    w: usize,
    h: usize,
    bare: Vec<u8>,
}

impl BareMask {
    /// Bare share (0..1) at uv0 (wrapped, nearest texel).
    pub fn at(&self, uv: [f32; 2]) -> f32 {
        let u = uv[0] - uv[0].floor();
        let v = uv[1] - uv[1].floor();
        let x = ((u * self.w as f32) as usize).min(self.w - 1);
        let y = ((v * self.h as f32) as usize).min(self.h - 1);
        self.bare[y * self.w + x] as f32 / 255.0
    }
}

/// Detail texture names that say grass: such a layer is never bare. Names
/// never make a layer bare: Kunos grains grass with tarmac / soil details
/// (Brands Hatch's verges: txDetailR tarmac-detail6 over a grass txDiffuse).
const GRASS_WORDS: [&str; 7] = ["GRASS", "ERBA", "LAWN", "MEADOW", "TURF", "PRATO", "HAY"];

/// How green a linear colour is: (G - max(R, B)) / (R + G + B).
pub fn greenness(c: [f32; 3]) -> f32 {
    (c[1] - c[0].max(c[2])) / (c[0] + c[1] + c[2]).max(1e-4)
}

/// Which of a multilayer's four mask channels are bare ground (ours), from
/// each channel's colour as the AC1 shader builds it (txDiffuse where the
/// channel weighs x the mean of its detail, see look.rs): with a clearly
/// green channel (greenness over 0.04) in the material, a channel is bare
/// when its greenness is under a quarter of the greenest one's, unless its
/// detail is named grass. A material without a green channel (a desert's
/// soil, a grass painted entirely by its txDiffuse) is not filtered.
/// Channels covering under 1 % of the mask or without a detail texture
/// are left as grass. `colours` and `cover` per channel; `names` the
/// detail texture names.
pub fn bare_channels(colours: [Option<[f32; 3]>; 4], cover: [f32; 4], names: [&str; 4]) -> [bool; 4] {
    let live = |c: usize| colours[c].is_some() && cover[c] >= 0.01;
    let best = (0..4).filter(|&c| live(c)).map(|c| greenness(colours[c].unwrap())).fold(f32::NEG_INFINITY, f32::max);
    let mut out = [false; 4];
    for c in 0..4 {
        if !live(c) {
            continue;
        }
        let n = names[c].to_uppercase();
        out[c] = !GRASS_WORDS.iter().any(|w| n.contains(w)) && best > 0.04 && greenness(colours[c].unwrap()) < 0.25 * best;
    }
    // nothing left to grow on: no filter
    if (0..4).all(|c| !live(c) || out[c]) {
        return [false; 4];
    }
    out
}

/// The bare-ground mask of an AC1 multilayer material (None when it is no
/// multilayer or paints no bare channel), with a report line.
fn bare_mask(scan: &Scan, g: usize) -> Option<(BareMask, String)> {
    let m = scan.material(g);
    if !m.shader.to_ascii_lowercase().starts_with("ksmultilayer") {
        return None;
    }
    let dec = |slot: &str| scan.material_texture(g, slot).and_then(|t| crate::io::texture::decode_any(&scan.texture_bytes(t)).ok());
    let mask = dec("txMask")?;
    let diffuse = dec("txDiffuse");
    let (mw, mh) = (mask.w as usize, mask.h as usize);
    if mw == 0 || mh == 0 || mask.px.len() < mw * mh * 4 {
        return None;
    }
    const SLOTS: [&str; 4] = ["txDetailR", "txDetailG", "txDetailB", "txDetailA"];
    let names: Vec<String> = SLOTS.iter().map(|s| m.texture(s).unwrap_or("").to_string()).collect();
    let details: Vec<Option<[f32; 3]>> = SLOTS.iter().map(|s| dec(s).and_then(|i| super::pigment::mean_linear(&i))).collect();
    // per channel: mask weight, and the diffuse under it weighted by it
    let mut wsum = [0f64; 4];
    let mut dsum = [[0f64; 3]; 4];
    for y in 0..mh {
        for x in 0..mw {
            let o = (y * mw + x) * 4;
            let d = diffuse.as_ref().filter(|d| d.w > 0 && d.h > 0 && d.px.len() >= (d.w * d.h * 4) as usize).map(|d| {
                let (dx, dy) = (x * d.w as usize / mw, y * d.h as usize / mh);
                let p = (dy * d.w as usize + dx) * 4;
                [0, 1, 2].map(|c| crate::io::texture::srgb_to_lin(d.px[p + c]))
            }).unwrap_or([1.0; 3]);
            for c in 0..4 {
                let wgt = mask.px[o + c] as f64 / 255.0;
                wsum[c] += wgt;
                for k in 0..3 {
                    dsum[c][k] += wgt * d[k] as f64;
                }
            }
        }
    }
    let total: f64 = wsum.iter().sum::<f64>().max(1e-9);
    let cover = wsum.map(|w| (w / total) as f32);
    let colours: [Option<[f32; 3]>; 4] = std::array::from_fn(|c| {
        let det = details[c]?;
        (wsum[c] > 0.0).then(|| [0, 1, 2].map(|k| (dsum[c][k] / wsum[c]) as f32 * det[k]))
    });
    let bare = bare_channels(colours, cover, [&names[0], &names[1], &names[2], &names[3]]);
    if !bare.iter().any(|b| *b) {
        return None;
    }
    // per texel bare share, box-reduced to at most 1024 a side
    let f = mw.max(mh).div_ceil(1024).max(1);
    let (w, h) = (mw.div_ceil(f), mh.div_ceil(f));
    let mut acc = vec![[0f32; 2]; w * h];
    for y in 0..mh {
        for x in 0..mw {
            let o = (y * mw + x) * 4;
            let all: f32 = (0..4).map(|c| mask.px[o + c] as f32).sum();
            let b: f32 = (0..4).filter(|&c| bare[c]).map(|c| mask.px[o + c] as f32).sum();
            let a = &mut acc[(y / f) * w + x / f];
            a[0] += if all > 0.0 { b / all } else { 0.0 };
            a[1] += 1.0;
        }
    }
    let mask_px: Vec<u8> = acc.iter().map(|a| (a[0] / a[1].max(1.0) * 255.0).round() as u8).collect();
    let share = mask_px.iter().map(|&v| v as f64).sum::<f64>() / (mask_px.len() as f64 * 255.0);
    let chans: Vec<String> = (0..4).filter(|&c| colours[c].is_some()).map(|c| format!("{}{} {} {:.0} % g {:.2}", ["R", "G", "B", "A"][c], if bare[c] { " BARE" } else { "" }, names[c], cover[c] * 100.0, greenness(colours[c].unwrap()))).collect();
    let line = format!("  grass: {} keeps tufts off its bare layers ({:.0} % of the mask): {}", m.name, share * 100.0, chans.join(", "));
    Some((BareMask { w, h, bare: mask_px }, line))
}

/// uv0 at (x, z) on a triangle (barycentric in xz).
fn bary_uv(t: &Tri, uv: [[f32; 2]; 3], x: f32, z: f32) -> [f32; 2] {
    let [a, b, c] = t.v;
    let d = (b[2] - c[2]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[2] - c[2]);
    if d.abs() < 1e-12 {
        return uv[0];
    }
    let l1 = ((b[2] - c[2]) * (x - c[0]) + (c[0] - b[0]) * (z - c[2])) / d;
    let l2 = ((c[2] - a[2]) * (x - c[0]) + (a[0] - c[0]) * (z - c[2])) / d;
    let l3 = 1.0 - l1 - l2;
    [l1 * uv[0][0] + l2 * uv[1][0] + l3 * uv[2][0], l1 * uv[0][1] + l2 * uv[1][1] + l3 * uv[2][1]]
}

/// Ground kinds a drawn surface shows that grow no tufts.
fn bare_kind(k: Option<Kind>) -> bool {
    matches!(k, Some(Kind::Road | Kind::Kerb | Kind::FlatKerb | Kind::Sand | Kind::Concrete | Kind::Pit))
}

fn mean_colour(scan: &Scan, mats: &[usize]) -> Option<[f32; 3]> {
    let v: Vec<[f32; 3]> = mats.par_iter().filter_map(|&g| {
        let t = scan.material_texture(g, "txDiffuse")?;
        let img = crate::io::texture::decode_any(&scan.texture_bytes(t)).ok()?;
        let s = if img.w > 64 { crate::io::texture::resize_to(&img, 64, true) } else { img };
        let px: Vec<[u8; 4]> = s.px.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
        super::vegcat::opaque_mean(&px, true)
    }).collect();
    (!v.is_empty()).then(|| {
        let n = v.len() as f32;
        [0, 1, 2].map(|k| v.iter().map(|c| c[k]).sum::<f32>() / n)
    })
}

/// Seed the carpet.
pub fn build(inp: &Inputs) -> Carpet {
    let t0 = std::time::Instant::now();
    let mut out = Carpet::default();
    let g = inp.ground;
    let kinds = inp.kinds;
    // ---- tuft meshes
    let ac1_grass: Vec<usize> = {
        let mut v: Vec<usize> = inp.scan.meshes.iter().filter_map(|m| match m.role {
            Role::Physics { surface, drawn: true } if kinds.get(surface) == Some(&Kind::Grass) => Some(m.material),
            _ => None,
        }).collect();
        v.sort();
        v.dedup();
        v
    };
    // grey tufts take their colour from the pigment map (Pigment_Enable):
    // those first, the longer cull first; else the closest in colour
    let want = mean_colour(inp.scan, &ac1_grass).unwrap_or([0.08, 0.12, 0.05]);
    let chroma = |c: [f32; 3]| -> [f32; 3] { let s = (c[0] + c[1] + c[2]).max(1e-4); [c[0] / s, c[1] / s, c[2] / s] };
    let grey = |c: [f32; 3]| { let k = chroma(c); (k[0] - 1.0 / 3.0).abs() + (k[1] - 1.0 / 3.0).abs() + (k[2] - 1.0 / 3.0).abs() < 0.03 };
    let cdist = |c: [f32; 3]| -> f32 { let (a, b) = (chroma(want), chroma(c)); (0..3).map(|k| (a[k] - b[k]).abs()).sum::<f32>() };
    let mut tufts: Vec<(usize, i32, f32)> = inp.cat.of(Family::Grass).map(|(i, s)| (i, if grey(s.colour) { 0 } else { 1 }, if grey(s.colour) { -s.lod_out } else { cdist(s.colour) })).collect();
    tufts.sort_by(|a, b| a.1.cmp(&b.1).then(a.2.partial_cmp(&b.2).unwrap()).then(a.0.cmp(&b.0)));
    let Some(&(a, _, _)) = tufts.first() else {
        out.notes.push("grass carpet: no grass tufts in the catalogue".into());
        return out;
    };
    let b = tufts.get(1).map(|t| t.0);
    // ---- raster
    if g.is_empty() {
        return out;
    }
    let (dlo, dhi) = g.drivable_bounds();
    let (glo, ghi) = g.bounds();
    if !(dlo[0].is_finite() && dhi[0] > dlo[0]) {
        return out;
    }
    let lo = [(dlo[0] - REACH).max(glo[0]), (dlo[1] - REACH).max(glo[2])];
    let hi = [(dhi[0] + REACH).min(ghi[0]), (dhi[1] + REACH).min(ghi[2])];
    let mut cell = CELL;
    while ((hi[0] - lo[0]) / cell) as f64 * ((hi[1] - lo[1]) / cell) as f64 > 30.0e6 {
        cell *= 1.25;
    }
    let nx = ((hi[0] - lo[0]) / cell).ceil().max(1.0) as usize;
    let nz = ((hi[1] - lo[1]) / cell).ceil().max(1.0) as usize;
    let ytop = ghi[1] + 10.0;
    // drawn grass outside the physics meshes
    let scan = inp.scan;
    let classes = super::classes::material_classes(scan);
    let vg_tris: Vec<Tri> = scan.meshes.par_iter().enumerate().filter(|(i, m)| {
        matches!(m.role, Role::Visual) && !inp.dropped.get(*i).copied().unwrap_or(false) && scan.mesh(m).lod_in <= 0.0 && grass_material(scan, m.material, &classes[m.material])
    }).flat_map_iter(|(_, m)| {
        let p = scan.positions(m);
        scan.triangles(m).into_iter().filter_map(move |t| {
            let v = [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]];
            let cx = (v[0][0] + v[1][0] + v[2][0]) / 3.0;
            let cz = (v[0][2] + v[1][2] + v[2][2]) / 3.0;
            (cx >= lo[0] && cx <= hi[0] && cz >= lo[1] && cz <= hi[1]).then_some(Tri { v, surface: 0 })
        }).collect::<Vec<_>>()
    }).collect();
    let vg = Ground::from_triangles(vg_tris, vec![false]);
    let vgr = &vg;
    let ytop = ytop.max(vg.bounds().1[1] + 10.0);
    let cells: Vec<(u8, f32)> = (0..nz).into_par_iter().flat_map_iter(|j| {
        (0..nx).map(move |i| {
            let (x, z) = (lo[0] + (i as f32 + 0.5) * cell, lo[1] + (j as f32 + 0.5) * cell);
            match g.below(x, ytop, z) {
                None => match vgr.below(x, ytop, z) {
                    Some(h) if h.normal[1] >= 0.55 => (VGRASS, h.y),
                    _ => (0, 0.0),
                },
                Some(h) if h.drivable => (ROAD, h.y),
                Some(h) if kinds.get(h.surface) == Some(&Kind::Grass) => (GRASS, h.y),
                Some(h) => (OTHER, h.y),
            }
        }).collect::<Vec<_>>()
    }).collect();
    // ---- distance to the road (chamfer 1 / sqrt 2)
    let mut d = vec![f32::INFINITY; nx * nz];
    for (k, c) in cells.iter().enumerate() {
        if c.0 == ROAD {
            d[k] = 0.0;
        }
    }
    let (s1, s2) = (cell, cell * std::f32::consts::SQRT_2);
    for j in 0..nz {
        for i in 0..nx {
            let k = j * nx + i;
            let mut v = d[k];
            if i > 0 { v = v.min(d[k - 1] + s1); }
            if j > 0 {
                v = v.min(d[k - nx] + s1);
                if i > 0 { v = v.min(d[k - nx - 1] + s2); }
                if i + 1 < nx { v = v.min(d[k - nx + 1] + s2); }
            }
            d[k] = v;
        }
    }
    for j in (0..nz).rev() {
        for i in (0..nx).rev() {
            let k = j * nx + i;
            let mut v = d[k];
            if i + 1 < nx { v = v.min(d[k + 1] + s1); }
            if j + 1 < nz {
                v = v.min(d[k + nx] + s1);
                if i + 1 < nx { v = v.min(d[k + nx + 1] + s2); }
                if i > 0 { v = v.min(d[k + nx - 1] + s2); }
            }
            d[k] = v;
        }
    }
    // the cell centre lies half a cell from the edge it is measured to
    // ---- AI-line corridor
    let mut corridor = vec![false; nx * nz];
    let r = (CORRIDOR / cell).ceil() as i64;
    for l in inp.lines {
        for p in l {
            let (ci, cj) = (((p[0] - lo[0]) / cell).floor() as i64, ((p[2] - lo[1]) / cell).floor() as i64);
            for dj in -r..=r {
                for di in -r..=r {
                    let (i, j) = (ci + di, cj + dj);
                    if i < 0 || j < 0 || i >= nx as i64 || j >= nz as i64 {
                        continue;
                    }
                    let (x, z) = (lo[0] + (i as f32 + 0.5) * cell, lo[1] + (j as f32 + 0.5) * cell);
                    if (x - p[0]).powi(2) + (z - p[2]).powi(2) <= CORRIDOR * CORRIDOR {
                        corridor[j as usize * nx + i as usize] = true;
                    }
                }
            }
        }
    }
    // ---- expected count and thinning
    let area = cell * cell;
    let mut band_area = [0f64; 9];
    const BANDS: [f32; 10] = [0.0, 2.0, 5.0, 10.0, 20.0, 35.0, 50.0, 75.0, 100.0, 150.0];
    let band = |dd: f32| BANDS.windows(2).position(|w| dd >= w[0] && dd < w[1]);
    // over the budget, the reach shrinks first (the verge matters most),
    // then the rest is thinned evenly
    let expected_to = |reach: f32| -> f64 {
        (0..nx * nz).filter(|&k| is_grass(cells[k].0) && !corridor[k] && d[k] < reach).map(|k| (density((d[k] - cell * 0.5).max(0.0)) * area) as f64).sum()
    };
    let mut reach = REACH;
    let mut expected = expected_to(reach);
    while expected > 2.0 * BUDGET as f64 && reach > 40.0 {
        reach = (reach * 0.7).max(40.0);
        expected = expected_to(reach);
    }
    for k in 0..nx * nz {
        if is_grass(cells[k].0) && !corridor[k] && d[k] < reach {
            if let Some(bi) = band((d[k] - cell * 0.5).max(0.0)) {
                band_area[bi] += area as f64;
            }
        }
    }
    let thin = if expected > BUDGET as f64 { (BUDGET as f64 / expected) as f32 } else { 1.0 };
    // ---- cover: drawn opaque geometry over the grass band (16 m cells)
    let occ: HashSet<(i32, i32)> = (0..nx * nz).filter(|&k| is_grass(cells[k].0) && d[k] < reach).map(|k| {
        let (i, j) = (k % nx, k / nx);
        (((lo[0] + i as f32 * cell) / 16.0).floor() as i32, ((lo[1] + j as f32 * cell) / 16.0).floor() as i32)
    }).collect();
    // every drawn opaque triangle there, visual or drawn physics, with its
    // material and uv0: what shows at ground level under a tuft; the
    // visual ones are also the cover
    let drawn_tris: Vec<(Tri, bool, u32, [[f32; 2]; 3])> = scan.meshes.par_iter().enumerate().filter(|(i, m)| {
        matches!(m.role, Role::Visual | Role::Physics { drawn: true, .. }) && !inp.dropped.get(*i).copied().unwrap_or(false) && !super::materials::transparent(scan, m.material) && scan.mesh(m).lod_in <= 0.0
    }).flat_map_iter(|(_, m)| {
        let p = scan.positions(m);
        let mesh = scan.mesh(m);
        let occ = &occ;
        let (mat, visual) = (m.material as u32, matches!(m.role, Role::Visual));
        scan.triangles(m).into_iter().filter_map(move |t| {
            let v = [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]];
            if !v.iter().all(|q| q.iter().all(|c| c.is_finite())) {
                return None;
            }
            let cx = (v[0][0] + v[1][0] + v[2][0]) / 3.0;
            let cz = (v[0][2] + v[1][2] + v[2][2]) / 3.0;
            occ.contains(&((cx / 16.0).floor() as i32, (cz / 16.0).floor() as i32))
                .then(|| (Tri { v, surface: 0 }, visual, mat, [mesh.uv(t[0] as usize), mesh.uv(t[1] as usize), mesh.uv(t[2] as usize)]))
        }).collect::<Vec<_>>()
    }).collect();
    let cover = Ground::from_triangles(drawn_tris.iter().filter(|t| t.1).map(|t| t.0).collect(), vec![false]);
    let (shown_tris, shown_info): (Vec<Tri>, Vec<(u32, [[f32; 2]; 3])>) = drawn_tris.into_iter().map(|(t, _, m, uv)| (t, (m, uv))).unzip();
    let shown = Ground::from_triangles(shown_tris, vec![false]);
    // the multilayer grounds' bare layers (paths, dirt painted in the grass)
    let mut used: Vec<u32> = shown_info.iter().map(|c| c.0).collect();
    used.sort();
    used.dedup();
    let masks: std::collections::HashMap<u32, BareMask> = used.par_iter().filter_map(|&g| bare_mask(scan, g as usize).map(|(m, l)| (g, m, l))).collect::<Vec<_>>()
        .into_iter().map(|(g, m, l)| { out.report.push(l); (g, m) }).collect();
    let bare_mat: Vec<bool> = (0..scan.materials.len()).map(|g| bare_kind(classes[g].kind)).collect();
    let skipped = std::sync::atomic::AtomicUsize::new(0);
    // per material: tufts kept off (bare class, bare mask layer)
    let skip_by: std::sync::Mutex<std::collections::HashMap<u32, [usize; 2]>> = Default::default();
    // ---- seed
    let seed0 = fnv(inp.track_id);
    let rows: Vec<Vec<(usize, Inst, f32)>> = (0..nz).into_par_iter().map(|j| {
        let mut v = Vec::new();
        for i in 0..nx {
            let k = j * nx + i;
            if !is_grass(cells[k].0) || corridor[k] || d[k] >= reach {
                continue;
            }
            let dd = (d[k] - cell * 0.5).max(0.0);
            let n = density(dd) * area * thin;
            let mut st = seed0 ^ (k as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            splitmix(&mut st);
            let mut cnt = n.floor() as usize;
            if uniform(&mut st) < n - n.floor() {
                cnt += 1;
            }
            if cnt == 0 {
                continue;
            }
            let m = (cnt as f32).sqrt().ceil() as usize;
            let mut strata: Vec<usize> = (0..m * m).collect();
            for s in 0..cnt.min(strata.len()) {
                let r = s + (splitmix(&mut st) % (strata.len() - s) as u64) as usize;
                strata.swap(s, r);
            }
            let (x0, z0) = (lo[0] + i as f32 * cell, lo[1] + j as f32 * cell);
            for &sidx in strata.iter().take(cnt) {
                let (sx, sz) = (sidx % m, sidx / m);
                let x = x0 + (sx as f32 + uniform(&mut st)) / m as f32 * cell;
                let z = z0 + (sz as f32 + uniform(&mut st)) / m as f32 * cell;
                let yaw = uniform(&mut st) * std::f32::consts::TAU;
                let s = 0.8 + 0.8 * uniform(&mut st);
                let sy = s * (0.6 + 0.2 * uniform(&mut st));
                let pick_b = uniform(&mut st) < 0.33 && dd < 35.0;
                let h = if cells[k].0 == VGRASS {
                    if g.below(x, cells[k].1 + 2.0, z).is_some() {
                        continue;
                    }
                    let Some(h) = vg.below(x, cells[k].1 + 2.0, z) else { continue };
                    h
                } else {
                    let Some(h) = g.below(x, cells[k].1 + 2.0, z) else { continue };
                    if h.drivable || kinds.get(h.surface) != Some(&Kind::Grass) {
                        continue;
                    }
                    h
                };
                if h.normal[1] < 0.55 {
                    continue;
                }
                if dd < 3.0 * cell && (0..4).any(|q| {
                    let a = q as f32 * std::f32::consts::FRAC_PI_2;
                    g.below(x + 0.45 * a.cos(), h.y + 1.0, z + 0.45 * a.sin()).map(|n| n.drivable).unwrap_or(false)
                }) {
                    continue;
                }
                if let Some(c) = cover.below(x, h.y + 30.0, z) {
                    if c.y > h.y + 0.3 {
                        continue;
                    }
                }
                // the drawn ground at the tuft: a bare-ground material, or
                // a multilayer whose mask paints a bare layer here
                if let Some((ti, c)) = shown.below_tri(x, h.y + 0.3, z) {
                    if c.y > h.y - 0.5 {
                        let (mat, uv) = shown_info[ti];
                        let by_class = bare_mat[mat as usize];
                        if by_class || masks.get(&mat).is_some_and(|bm| bm.at(bary_uv(shown.tri(ti), uv, x, z)) > 0.5) {
                            skipped.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            skip_by.lock().unwrap().entry(mat).or_default()[if by_class { 0 } else { 1 }] += 1;
                            continue;
                        }
                    }
                }
                let n = h.normal;
                let f = [yaw.sin(), 0.0, yaw.cos()];
                let dot = f[0] * n[0] + f[1] * n[1] + f[2] * n[2];
                let fp = [f[0] - dot * n[0], f[1] - dot * n[1], f[2] - dot * n[2]];
                let rot = super::scene::euler_of(fp, n);
                let sp = if pick_b { b.unwrap_or(a) } else { a };
                v.push((sp, Inst { pos: [x, h.y - 0.02, z], rot, scale: [s, sy, s] }, dd));
            }
        }
        v
    }).collect();
    let mut items: Vec<(usize, Inst)> = Vec::new();
    let mut per_band = [0usize; 9];
    for row in rows {
        for (sp, i, dd) in row {
            if let Some(bi) = band(dd) {
                per_band[bi] += 1;
            }
            items.push((sp, i));
        }
    }
    out.instances = items.len();
    // coarse rasters (huge maps) take bigger tiles: about as many nodes
    out.entities = nodes("grass", inp.cat, &items, TILE * (cell / CELL), NODE_CAP);
    let road_cells = cells.iter().filter(|c| c.0 == ROAD).count();
    let grass_cells = cells.iter().filter(|c| c.0 == GRASS).count();
    let vgrass_cells = cells.iter().filter(|c| c.0 == VGRASS).count();
    out.report.push(format!("  grass: {} tufts in {} nodes ({} / {}), raster {}x{} of {:.1} m, {} road + {} grass + {} drawn-grass cells, reach {:.0} m, thinned x{:.2}, {} kept off bare drawn ground; {:.1} s",
        out.instances, out.entities.len(), inp.cat.species[a].name, b.map(|i| inp.cat.species[i].name.as_str()).unwrap_or("-"), nx, nz, cell, road_cells, grass_cells, vgrass_cells, reach, thin,
        skipped.load(std::sync::atomic::Ordering::Relaxed), t0.elapsed().as_secs_f64()));
    let mut by: Vec<(u32, [usize; 2])> = skip_by.into_inner().unwrap().into_iter().collect();
    by.sort_by_key(|(m, n)| (std::cmp::Reverse(n[0] + n[1]), *m));
    if !by.is_empty() {
        out.report.push(format!("  grass: kept off bare ground by material: {}", by.iter().take(8).map(|(m, n)| format!("{} {}", scan.material(*m as usize).name, if n[0] > 0 { format!("{} (class)", n[0]) } else { format!("{} (mask)", n[1]) })).collect::<Vec<_>>().join(", ")));
    }
    let prof: Vec<String> = (0..9).filter(|&i| band_area[i] > 0.0).map(|i| format!("{}-{} m {:.2}", BANDS[i], BANDS[i + 1], per_band[i] as f64 / band_area[i])).collect();
    out.report.push(format!("  grass: tufts per m2 of grass by distance to the road: {}", prof.join(", ")));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_layers_by_colour() {
        let (green, grey, brown) = (Some([0.20, 0.35, 0.15]), Some([0.30, 0.30, 0.30]), Some([0.40, 0.30, 0.20]));
        let cover = [0.25; 4];
        // Imola's Grass: grass, grass, dirt, tarmac strip
        assert_eq!(bare_channels([green, green, brown, grey], cover, ["grass9", "grass-detail18", "sbancamento_C", "tarmac-detail6"]), [false, false, true, true]);
        // no green layer (Brands' verges, a desert): no filter, names or not
        assert_eq!(bare_channels([grey, grey, brown, None], cover, ["tarmac-detail6", "soil_mid", "soil-stones", ""]), [false; 4]);
        // a grass-named layer stays grass whatever its colour
        assert_eq!(bare_channels([green, grey, None, None], cover, ["grass13C", "grass_worn", "", ""]), [false; 4]);
    }

    #[test]
    fn density_falls_off() {
        assert!(density(0.0) > density(10.0) && density(10.0) > density(60.0) && density(60.0) > density(120.0));
        assert_eq!(density(150.0), 0.0);
        assert_eq!(density(400.0), 0.0);
        assert!((density(1.0) - 5.25).abs() < 1e-4);
    }
}
