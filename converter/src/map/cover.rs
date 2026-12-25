//! The grass that stands on a new map's meadows. The tufts are the game's
//! own meshes, which the scene only names (as the converter's grass carpet,
//! src/track/grass.rs): they take the ground's colour from the map's pigment
//! picture and move in the wind.
//!
//! What stock does (measured on the stock containers and meshes):
//! - where tufts stand there are many: median per m² in 4 m squares 10.6 at
//!   Imola, 5.1 at Brands Hatch, 2.6 at the Nurburgring;
//! - every tuft mesh says which share of its places is drawn per level of
//!   detail. grass_2_b4 keeps 60 % past 5 m, 15 % past 20 m and 4 % past
//!   40 m: alone and thinly sown it is as good as gone from the driver's
//!   seat. grass_2_b3_lod0_ext, of the same material, keeps 80 / 40 / 30 %
//!   (8, 30, 60 m) and is drawn to 180 m;
//! - beside the mown strip stand taller grass and weeds. (Its tall meshes,
//!   wild_grass and thatching_grass, are tinted for other pigment maps: on
//!   ours they stood there as small dark firs.)
//!
//! Ours: dense along the roads and quickly thinner behind; mostly the mesh
//! that lasts; taller tufts of it in clumps where nobody mows (from 1.6 m beside a
//! country road, 9 m beside a race track); clover and dandelions at the edge.

use rayon::prelude::*;

use super::terrain::Land;
use super::v::{self, Rng, V3};
use crate::track::ground::Ground;
use crate::track::scene::{euler_of, SceneBuilder};
use crate::io::kspkg::Pkg;
use crate::io::pb::Msg;
use crate::track::vegcat::{self, Catalogue, Family, Species};
use crate::track::vegetation::{self, Inst};
use crate::track::grass;

/// Standing things: xz circles the grass keeps out of.
pub type Keep = Vec<([f32; 2], f32)>;

const LAST: &str = "low\\grass\\tracks_terrain_vegetation\\grass_2\\grass_2_b3_lod0_ext.mesh";
const WEEDS: [&str; 2] = ["low\\grass\\burr_clover\\var3\\export\\var3_lod0.mesh", "low\\grass\\leafy_dandelions\\var1\\export\\var1_lod0.mesh"];

/// Most tufts on a map (every one is 36 bytes of it).
const BUDGET: f64 = 900_000.0;

/// Tufts per m² at `d` metres from the road's edge.
pub fn density(d: f32) -> f32 {
    const P: [(f32, f32); 9] = [(0.0, 2.0), (0.7, 7.0), (4.0, 9.0), (8.0, 6.5), (15.0, 3.6), (25.0, 1.7), (40.0, 0.7), (60.0, 0.35), (75.0, 0.15)];
    if d <= 0.0 {
        return P[0].1;
    }
    P.windows(2).find(|w| d <= w[1].0).map_or(P[8].1, |w| v::lerp(w[0].1, w[1].1, (d - w[0].0) / (w[1].0 - w[0].0)))
}

/// A plant of the game by its path under the vegetation folder.
fn plant(pk: &Pkg, path: &str) -> Option<Species> {
    let e = pk.find(&format!("{}{path}", vegcat::ROOT))?;
    let m = Msg::parse(&pk.read(e).ok()?).ok()?;
    let c = |f: u32| m.sub(f).map(|q| [1, 2, 3].map(|k| q.f32(k).unwrap_or(0.0)));
    let (lo, hi) = (c(6)?, c(7)?);
    Some(Species {
        path: e.path.clone(), name: path.rsplit('\\').next()?.trim_end_matches(".mesh").into(), family: Family::Grass, height: hi[1], width: (hi[0] - lo[0]).max(hi[2] - lo[2]),
        lod_out: m.f32(4).unwrap_or(0.0), colour: [0.1; 3], conifer: false, palm: false, dead: false, hedge: false, climate: [1.0; 4],
    })
}

pub fn grow(land: &Land, cat: &Catalogue, pk: &Pkg, g: &Ground, keep: &Keep, share: f32, b: &mut SceneBuilder) -> usize {
    // grey tufts wear the ground's colour: those first
    let mut tufts: Vec<(usize, bool, f32)> = cat.of(Family::Grass).map(|(i, s)| {
        let c = s.colour;
        let m = (c[0] + c[1] + c[2]).max(1e-4) / 3.0;
        (i, c.iter().map(|x| (x / m - 1.0).abs()).sum::<f32>() < 0.1, s.lod_out)
    }).collect();
    tufts.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.total_cmp(&a.2)).then(a.0.cmp(&b.0)));
    let Some(a) = tufts.first().map(|t| t.0) else { return 0 };
    let mut all = vegcat::from_species(cat.species.clone());
    let mut named = |p: &str| plant(pk, p).map(|s| { all.species.push(s); all.species.len() - 1 });
    let last = named(LAST).unwrap_or(a);
    let weeds: Vec<usize> = WEEDS.iter().filter_map(|w| named(w)).collect();
    const CELL: f32 = 4.0;
    let mut cells: std::collections::BTreeSet<(i32, i32)> = Default::default();
    let c = |x: f32| (x / CELL).floor() as i32;
    let reach = land.roads.reach.min(75.0);
    for r in &land.roads.roads.roads {
        for s in &r.line {
            let m = s.half + reach;
            for i in c(s.pos[0] - m)..=c(s.pos[0] + m) {
                for j in c(s.pos[2] - m)..=c(s.pos[2] + m) {
                    cells.insert((i, j));
                }
            }
        }
    }
    let list: Vec<(i32, i32)> = cells.into_iter().collect();
    let factor = |x: f32, z: f32| if land.fields.iter().any(|f| f.depth(x, z) > 1.2) { 0.0 } else { match land.kind(x, z) { 0 => 1.0f32, 1 => 0.7, 8 => 0.5, _ => 0.0 } };
    // no grass over a pavement's edge
    let factor = |x: f32, z: f32| { let f = factor(x, z); if f > 0.0 && [[0.7f32, 0.0f32], [-0.7, 0.0], [0.0, 0.7], [0.0, -0.7]].iter().any(|d| matches!(land.kind(x + d[0], z + d[1]), 3 | 6 | 7)) { f * 0.12 } else { f } };
    // how much would grow, against what a map may carry: too much is taken
    // from the far meadows first
    const NEAR: f32 = 12.0;
    let wanted: Vec<(f64, f64)> = list.par_iter().map(|&(i, j)| {
        let (x, z) = ((i as f32 + 0.5) * CELL, (j as f32 + 0.5) * CELL);
        let s = land.spot(x, z);
        let n = if s.out < 0.0 { 0.0 } else { (density(s.out) * CELL * CELL * factor(x, z)) as f64 };
        if s.out < NEAR { (n, 0.0) } else { (0.0, n) }
    }).collect();
    // (one after the other: the last bits of a sum hang on its order)
    let (near, far) = wanted.iter().fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
    let (thin_near, thin_far) = shares(near, far);
    let density = |d: f32| density(d) * share * v::lerp(thin_near, thin_far, v::smooth(NEAR - 4.0, NEAR + 6.0, d));
    let mut held: rustc_hash::FxHashMap<(i32, i32), Vec<usize>> = Default::default();
    for (k, (p, r)) in keep.iter().enumerate() {
        for i in c(p[0] - r)..=c(p[0] + r) {
            for j in c(p[1] - r)..=c(p[1] + r) {
                held.entry((i, j)).or_default().push(k);
            }
        }
    }
    let top = g.bounds().1[1] + 2.0;
    let items: Vec<(usize, Inst)> = list.par_iter().flat_map_iter(|&(i, j)| {
        let mut r = Rng::new((i as u32 as u64) << 32 | j as u32 as u64);
        let mid = land.spot((i as f32 + 0.5) * CELL, (j as f32 + 0.5) * CELL);
        let mut v: Vec<(usize, Inst)> = Vec::new();
        if mid.out > reach + CELL {
            return v.into_iter();
        }
        let (d0, d1) = ((mid.out - CELL * 0.71).max(0.0), mid.out.max(0.0) + CELL * 0.71);
        let most = (0..=4).map(|k| density(v::lerp(d0, d1, k as f32 / 4.0))).fold(0.0, f32::max);
        // nobody mows far beside a country road
        let race = land.roads.near((i as f32 + 0.5) * CELL, (j as f32 + 0.5) * CELL).iter().any(|n| n.road.map_or(false, |r| land.roads.roads.roads[r].race));
        let mown = if race { 9.0 } else { 1.6 };
        let n = most * CELL * CELL;
        let n = n.floor() as usize + (r.f() < n.fract()) as usize;
        for _ in 0..n {
            let (x, z) = ((i as f32 + r.f()) * CELL, (j as f32 + r.f()) * CELL);
            let (roll, yaw, s, tall, kind) = (r.f(), r.range(0.0, 360.0), r.range(0.8, 1.6), r.range(0.6, 0.8), r.f());
            let sp = land.spot(x, z);
            // short at the very edge, and never on the road
            if sp.out < 0.22 {
                continue;
            }
            let f = factor(x, z) * density(sp.out) / most.max(1e-6);
            if roll > f || held.get(&(i, j)).map_or(false, |h| h.iter().any(|&k| (keep[k].0[0] - x).powi(2) + (keep[k].0[1] - z).powi(2) < keep[k].1.powi(2))) {
                continue;
            }
            let Some(h) = g.below(x, sp.y + 0.6, z).or_else(|| g.below(x, top, z)) else { continue };
            if h.normal[1] < 0.6 || h.drivable {
                continue;
            }
            let low = 0.55 + 0.45 * v::smooth(0.2, 1.4, sp.out);
            let fw = v::heading(yaw);
            let fw: V3 = v::sub(fw, v::mul(h.normal, v::dot(fw, h.normal)));
            // clumps of the taller kinds, thicker the farther from the mower
            let clump = v::noise(x / 3.7, z / 3.7, 641) + 0.6 * v::noise(x / 19.0, z / 19.0, 642);
            let wilds = v::smooth(mown, mown + 2.5, sp.out) * v::smooth(-0.35, 0.55, clump);
            let weed = v::noise(x / 2.3, z / 2.3, 643) > 0.35 && sp.out < 7.0;
            let (sp2, s, tall) = match kind {
                k if k < 0.6 * wilds => (last, s * 1.1, tall * 1.75),
                _ if weed && !weeds.is_empty() && kind > 0.88 => (weeds[(roll * 7919.0) as usize % weeds.len()], s * 0.9, 1.0),
                _ if kind > 0.55 && sp.out < 10.0 => (a, s, tall),
                _ => (last, s, tall),
            };
            v.push((sp2, vegetation::tuft([x, h.y - 0.02, z], euler_of(fw, h.normal), [s, s * tall * low, s])));
        }
        v.into_iter()
    }).collect();
    let n = items.len();
    let nodes = vegetation::nodes("grass", &all, &items, grass::TILE, grass::NODE_CAP);
    for (k, group) in grass::containers(nodes).into_iter().enumerate() {
        let stem = format!("{}_{}", grass::CONTAINER, k + 1);
        b.container(&stem, false);
        for e in group {
            b.add(Some(&stem), e);
        }
    }
    n
}

/// What share of the wanted tufts stands near the roads and farther out.
fn shares(near: f64, far: f64) -> (f32, f32) {
    let n = (0.75 * BUDGET / near.max(1.0)).min(1.0);
    (n as f32, ((BUDGET - near * n) / far.max(1.0)).min(1.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grass_is_thickest_beside_the_road() {
        assert!(density(4.0) > 8.0 && density(0.0) < 3.0 && density(30.0) < 3.0 && density(500.0) <= density(60.0));
        // a small map keeps all, a large one gives up its far meadows first
        assert_eq!(shares(2e5, 3e5), (1.0, 1.0));
        let (n, f) = shares(6e5, 2e6);
        assert!(n == 1.0 && f < 0.2);
        let (n, f) = shares(4e6, 4e6);
        assert!((4e6 * (n + f) as f64 - BUDGET).abs() < 1e3 && n > 2.0 * f);
    }
}
