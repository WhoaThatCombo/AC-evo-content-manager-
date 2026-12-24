//! The grass that stands on a new map's meadows. The tufts are the game's
//! own meshes, which the scene only names (as the converter's grass carpet,
//! src/track/grass.rs): they take the ground's colour from the map's pigment
//! picture and move in the wind.

use rayon::prelude::*;

use super::terrain::Land;
use super::v::{self, Rng, V3};
use crate::track::ground::Ground;
use crate::track::scene::{euler_of, SceneBuilder};
use crate::track::vegcat::{Catalogue, Family};
use crate::track::vegetation::{self, Inst};
use crate::track::grass;

/// Standing things: xz circles the grass keeps out of.
pub type Keep = Vec<([f32; 2], f32)>;

pub fn grow(land: &Land, cat: &Catalogue, g: &Ground, keep: &Keep, share: f32, b: &mut SceneBuilder) -> usize {
    // grey tufts wear the ground's colour: those first
    let mut tufts: Vec<(usize, bool, f32)> = cat.of(Family::Grass).map(|(i, s)| {
        let c = s.colour;
        let m = (c[0] + c[1] + c[2]).max(1e-4) / 3.0;
        (i, c.iter().map(|x| (x / m - 1.0).abs()).sum::<f32>() < 0.1, s.lod_out)
    }).collect();
    tufts.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.total_cmp(&a.2)).then(a.0.cmp(&b.0)));
    let Some(a) = tufts.first().map(|t| t.0) else { return 0 };
    let second = tufts.get(1).map(|t| t.0).unwrap_or(a);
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
    // how much would grow, against what a track may carry
    let want: f64 = list.par_iter().map(|&(i, j)| {
        let (x, z) = ((i as f32 + 0.5) * CELL, (j as f32 + 0.5) * CELL);
        let s = land.spot(x, z);
        if s.out < 0.0 { 0.0 } else { (grass::density(s.out) * CELL * CELL * factor(x, z)) as f64 }
    }).sum();
    let thin = (grass::BUDGET as f64 / want.max(1.0)).min(1.0) as f32 * share;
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
        let most = grass::density((mid.out - CELL * 0.7).max(0.0)) * thin;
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
            let f = factor(x, z) * grass::density(sp.out) * thin / most.max(1e-6);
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
            let sp2 = if kind < 0.33 && sp.out < 35.0 { second } else { a };
            v.push((sp2, Inst { pos: [x, h.y - 0.02, z], rot: euler_of(fw, h.normal), scale: [s, s * tall * low, s] }));
        }
        v.into_iter()
    }).collect();
    let n = items.len();
    let nodes = vegetation::nodes("grass", cat, &items, grass::TILE, grass::NODE_CAP);
    for (k, group) in grass::containers(nodes).into_iter().enumerate() {
        let stem = format!("{}_{}", grass::CONTAINER, k + 1);
        b.container(&stem, false);
        for e in group {
            b.add(Some(&stem), e);
        }
    }
    n
}
