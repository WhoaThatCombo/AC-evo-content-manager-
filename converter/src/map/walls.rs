//! Retaining walls: where the land stands high right beside a street, the
//! street is cut into it. A bank of earth blended over some metres looked
//! like melted rock there, and the houses above slid down with it; in towns
//! a wall holds the land back.
//!
//! - `find` looks along every street for stretches whose land is at least
//!   0.85 m higher a few metres beside it, out of the way of crossings, houses
//!   and other roads.
//! - `Land::spot` keeps the ground at the street's height up to the wall and
//!   lets it climb right behind it, where the wall's back hides that.
//! - `build` makes the wall: stone, a coping, and the earth filled in behind.
//!
//! A road with `"walls": false` has none.

use super::meshout::Buf;
use super::roadmesh::{Part, Skin};
use super::roads::{surface, BuiltRoad, Edge};
use super::terrain::{self, Land};
use super::v::{self, V3};

/// The wall's face, metres from the road's edge: behind the strip.
pub const FACE: f32 = 3.35;
/// The ground begins to climb here (a square of the ground mesh behind the
/// face, or its slope would stick out of it) ...
pub const RISE: f32 = 4.5;
/// ... and has the land's own height here.
pub const BACK: f32 = 5.9;
/// The highest wall; above it the land goes on as a slope (unless a road
/// runs up there).
pub const MOST: f32 = 6.5;
/// A street's land is held back from this height on.
const LEAST: f32 = 0.85;
/// The coping's width.
const CAP: f32 = 0.42;
/// A wall's ground is let go of over this much past its end.
pub const LET_GO: f32 = 3.0;

/// Stretches with a wall, per road and side (left first).
pub type Walls = Vec<[Vec<(f32, f32)>; 2]>;

/// May this road have walls, and how high must the land stand for one?
pub fn may(r: &BuiltRoad) -> bool {
    !r.race && !r.pit && !r.paving.loose() && r.def.shape_terrain != Some(0.0) && r.def.extra.get("walls").and_then(|x| x.as_bool()) != Some(false)
}

/// `d` metres outside the edge at `s`, at the edge's height.
fn beside(r: &BuiltRoad, s: f32, left: bool, d: f32) -> V3 {
    let t = r.at(s);
    let sg = if left { 1.0 } else { -1.0 };
    let e = surface(&t, sg * t.half, r.race);
    [e[0] + t.left[0] * sg * d, e[1], e[2] + t.left[2] * sg * d]
}

pub fn find(land: &Land) -> Walls {
    use rayon::prelude::*;
    const STEP: f32 = 2.0;
    land.roads.roads.roads.par_iter().enumerate().map(|(ri, r)| {
        let side = |left: bool| -> Vec<(f32, f32)> {
            if !may(r) || r.length < 14.0 {
                return Vec::new();
            }
            let n = (r.length / STEP) as usize;
            // how far the land stands over the road; None: no room for a wall
            let rise: Vec<Option<f32>> = (0..=n).map(|i| {
                let s = i as f32 * STEP;
                if !r.closed && (s < 3.0 || s > r.length - 3.0) || land.roads.roads.open(ri, left, s) || land.on_deck(ri, s).is_some() || land.in_bore(ri, s).is_some() {
                    return None;
                }
                let paved = match r.edge(&r.at(s), left) { Edge::Concrete => true, Edge::Barrier | Edge::Wall => return None, _ => false };
                let (f, b) = (beside(r, s, left, FACE), beside(r, s, left, BACK + 0.3));
                // (houses stand at the street, not behind a wall)
                if land.pads.out(f[0], f[2]) < 0.6 || (!paved && land.pads.out(f[0], f[2]) > 45.0) {
                    return None;
                }
                // (another road beside this one, or this one's next hairpin)
                for (q, room) in [(f, 3.6), (beside(r, s, left, 0.5 * (FACE + BACK)), 3.2), (b, 3.0), (beside(r, s, left, BACK + 1.5), 1.5)] {
                    let far = |o: f32| { let d = (o - s).abs(); d.min(if r.closed { r.length - d } else { d }) > 9.0 };
                    // (one that runs higher is what the wall holds up: it only
                    // must not reach under its tarmac)
                    let room = |o: &super::roads::Near| if o.y > f[1] + 1.3 { f32::min(room, 0.7) } else { room };
                    if land.roads.near(q[0], q[2]).iter().any(|o| o.out < room(o) && (o.road != Some(ri) || far(o.s))) {
                        return None;
                    }
                }
                let h = land.held(b[0], b[2]) - b[1];
                Some(if paved { h } else { h - 1.2 })
            }).collect();
            // from where it is a wall on to where there is nothing to hold
            let mut out: Vec<(f32, f32)> = Vec::new();
            let mut i = 0;
            while i <= n {
                if !rise[i].is_some_and(|h| h > LEAST) {
                    i += 1;
                    continue;
                }
                let (mut a, mut b) = (i, i);
                while a > 0 && rise[a - 1].is_some_and(|h| h > 0.35) { a -= 1; }
                while b < n && rise[b + 1].is_some_and(|h| h > 0.35) { b += 1; }
                let (from, to) = (a as f32 * STEP, b as f32 * STEP);
                match out.last_mut() {
                    Some(l) if from <= l.1 + 0.1 => l.1 = l.1.max(to),
                    _ => out.push((from, to)),
                }
                i = b + 1;
            }
            out.retain(|w| w.1 - w.0 >= 7.9);
            out
        };
        [side(true), side(false)]
    }).collect()
}

/// The walls of all roads, in meshes as large as the ground's.
pub fn build(land: &Land) -> Vec<Part> {
    let mut stone: std::collections::BTreeMap<(i32, i32), Buf> = Default::default();
    let mut cope: std::collections::BTreeMap<(i32, i32), Buf> = Default::default();
    let mut earth: std::collections::BTreeMap<((i32, i32), (i32, i32), &'static str), Buf> = Default::default();
    for (ri, sides) in land.walls.iter().enumerate() {
        let r = &land.roads.roads.roads[ri];
        for (k, runs) in sides.iter().enumerate() {
            let left = k == 0;
            for &(a, b) in runs {
                let n = ((b - a) / 2.0).ceil().max(2.0) as usize;
                let at = |i: usize, d: f32| beside(r, a + (b - a) * i as f32 / n as f32, left, d);
                let high = |i: usize| -> f32 {
                    [BACK + 0.1, BACK + 0.7].iter().map(|d| { let q = at(i, *d); land.height(q[0], q[2]) }).fold(f32::NEG_INFINITY, f32::max)
                };
                let raw: Vec<f32> = (0..=n).map(high).collect();
                // an even top: no notch where the land has one
                let top: Vec<f32> = (0..=n).map(|i| {
                    let near = i.saturating_sub(1)..=(i + 1).min(n);
                    let m = near.clone().map(|j| raw[j]).fold(f32::NEG_INFINITY, f32::max);
                    let mean = near.clone().map(|j| raw[j]).sum::<f32>() / near.count() as f32;
                    0.5 * (m + mean).max(2.0 * raw[i]) + 0.35
                }).collect();
                let foot: Vec<f32> = (0..=n).map(|i| { let q = at(i, FACE); land.height(q[0], q[2]).min(q[1]) - 0.5 }).collect();
                let set = |p: V3, y: f32| [p[0], y, p[2]];
                let to_road = |i: usize| { let (p, q) = (at(i, 0.0), at(i, 1.0)); v::norm([p[0] - q[0], 0.0, p[2] - q[2]]) };
                let put = |b: &mut Buf, f: [V3; 4], out: V3, tile: f32| {
                    let c = v::cross(v::sub(f[1], f[0]), v::sub(f[2], f[0]));
                    let c = if v::len(c) > 1e-6 { c } else { v::cross(v::sub(f[2], f[0]), v::sub(f[3], f[0])) };
                    if v::len(c) > 1e-6 {
                        b.face(&if v::dot(c, out) >= 0.0 { f } else { [f[3], f[2], f[1], f[0]] }, tile);
                    }
                };
                for i in 0..n {
                    let (p, q) = (at(i, FACE), at(i + 1, FACE));
                    let cell = ((p[0] / terrain::CHUNK).floor() as i32, (p[2] / terrain::CHUNK).floor() as i32);
                    let (t0, t1) = (top[i].max(foot[i] + 0.7), top[i + 1].max(foot[i + 1] + 0.7));
                    let o = to_road(i);
                    let w = stone.entry(cell).or_default();
                    put(w, [set(p, foot[i]), set(q, foot[i + 1]), set(q, t1 - 0.12), set(p, t0 - 0.12)], o, 3.0);
                    // the coping stands out a little on both sides
                    let c = cope.entry(cell).or_default();
                    let (p0, q0, p1, q1) = (at(i, FACE - 0.06), at(i + 1, FACE - 0.06), at(i, FACE + CAP), at(i + 1, FACE + CAP));
                    put(c, [set(p0, t0 - 0.14), set(q0, t1 - 0.14), set(q0, t1), set(p0, t0)], o, 3.0);
                    put(c, [set(p0, t0), set(q0, t1), set(q1, t1), set(p1, t0)], [0.0, 1.0, 0.0], 3.0);
                    put(c, [set(p1, t0 - 0.9), set(q1, t1 - 0.9), set(q1, t1), set(p1, t0)], v::mul(o, -1.0), 3.0);
                    put(c, [set(p0, t0 - 0.14), set(q0, t1 - 0.14), set(q, t1 - 0.14), set(p, t0 - 0.14)], [0.0, -1.0, 0.0], 3.0);
                    // the earth behind it, under the land's own edge at last
                    let (e0, e1) = (at(i, BACK + 0.5), at(i + 1, BACK + 0.5));
                    let row = |i: usize, e: V3| [set(at(i, FACE + CAP - 0.05), raw[i] - 0.02), set(at(i, BACK - 0.6), raw[i] + 0.02), set(e, land.height(e[0], e[2]) - 0.06)];
                    let (x, y) = (row(i, e0), row(i + 1, e1));
                    for j in 0..2 {
                        let f = [x[j], y[j], y[j + 1], x[j + 1]];
                        let m = v::mul(v::add(v::add(f[0], f[1]), v::add(f[2], f[3])), 0.25);
                        let tile = terrain::tile_of(m[0], m[2]);
                        let b = earth.entry((cell, tile, terrain::SURFACE[land.kind(m[0], m[2]) as usize])).or_default();
                        let g = f.map(|p| b.vert(p, land.normal(e0[0], e0[2], 0.5), terrain::uv_of(tile, p[0], p[2])));
                        let up = v::cross(v::sub(f[1], f[0]), v::sub(f[2], f[0]))[1] >= 0.0;
                        let g = if up { g } else { [g[3], g[2], g[1], g[0]] };
                        b.tri(g[0], g[1], g[2]);
                        b.tri(g[0], g[2], g[3]);
                    }
                }
                // its two ends go back into the land
                for (i, j) in [(0, 1), (n, n - 1)] {
                    let (p, q) = (at(i, FACE), at(i, BACK + 0.3));
                    let out = v::norm(v::sub(at(i, FACE), at(j, FACE)));
                    let t = top[i].max(foot[i] + 0.7);
                    let cell = ((p[0] / terrain::CHUNK).floor() as i32, (p[2] / terrain::CHUNK).floor() as i32);
                    put(stone.entry(cell).or_default(), [set(p, foot[i]), set(q, foot[i]), set(q, raw[i]), set(p, t - 0.02)], out, 3.0);
                }
            }
        }
    }
    let mut out: Vec<Part> = Vec::new();
    for ((x, z), buf) in stone {
        out.push(Part { name: format!("wall_stone_{x}_{z}"), skin: Skin::Stone, surface: Some("WALL"), buf, cast: true });
    }
    for ((x, z), buf) in cope {
        out.push(Part { name: format!("wall_coping_{x}_{z}"), skin: Skin::Concrete, surface: Some("WALL"), buf, cast: true });
    }
    for (((x, z), t, s), buf) in earth {
        out.push(Part { name: format!("wall_earth_{x}_{z}"), skin: Skin::Ground(t), surface: Some(s), buf, cast: false });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::project::{Ground, Node, Project, Road};
    use crate::map::roads::{self, Index};

    /// A street along a hillside that climbs to one side.
    fn hillside(edge: &str) -> Project {
        let node = |z: f32| Node { pos: [0.0, 0.0, z], width: 7.0, ..Default::default() };
        Project { roads: vec![Road { id: "r".into(), edge_left: edge.into(), edge_right: edge.into(), markings: "two_lane".into(), shape_terrain: Some(8.0), nodes: vec![node(-80.0), node(0.0), node(80.0)], ..Default::default() }], ..Default::default() }
    }
    fn ground(by: f32) -> Ground {
        let n = 65;
        let h = (0..n * n).map(|k| ((k % n) as f32 * 4.0 - 128.0) * by).collect();
        Ground { x0: -128.0, z0: -128.0, cell: 4.0, nx: n, nz: n, h, paint: vec![0; n * n], water: None }
    }

    #[test]
    fn a_hillside_gets_a_wall_on_its_high_side() {
        let rs = roads::build(&hillside("concrete"));
        let ix = Index::new(&rs, 75.0);
        let mut land = Land::new(ground(0.5), &ix);
        let soft = land.height(3.5 + RISE, 0.0);
        land.walls = find(&land);
        let high = land.roads.roads.roads[0].at(80.0).left[0] < 0.0;
        assert!(land.walls[0][high as usize].len() == 1 && land.walls[0][!high as usize].is_empty(), "{:?}", land.walls);
        // the pavement is level up to the wall, the hill stands right behind it
        let edge = land.height(3.6, 0.0);
        for d in [1.0, 2.5, FACE, RISE - 0.05] {
            assert!((land.height(3.5 + d, 0.0) - edge).abs() < 0.12, "{d}: {} {edge}", land.height(3.5 + d, 0.0));
        }
        assert!(soft > edge + 0.05 && land.height(3.5 + BACK, 0.0) > edge + 3.0);
        // nothing of the ground stands out of the wall's face, and its top is
        // above the land
        let parts = build(&land);
        let top = parts.iter().filter(|p| p.name.starts_with("wall_coping")).map(|p| p.buf.bounds().1[1]).fold(f32::NEG_INFINITY, f32::max);
        assert!(top > land.height(3.5 + BACK, 0.0) + 0.2);
        for c in terrain::mesh(&land, &terrain::Strips::among(&crate::map::roadmesh::build(&rs, &land))) {
            for t in c.buf.idx.chunks_exact(3) {
                let m = [0, 1, 2].map(|i| t.iter().map(|k| c.buf.pos[*k as usize][i]).sum::<f32>() / 3.0);
                if m[2].abs() < 60.0 && m[0] > 3.5 && m[0] < 3.5 + FACE { assert!(m[1] < edge + 0.3, "{m:?}"); }
            }
        }
        // a flat place has none, nor a road that wants none
        let mut flat = Land::new(ground(0.02), &ix);
        flat.walls = find(&flat);
        assert!(flat.walls.iter().flatten().all(|w| w.is_empty()) && build(&flat).is_empty());
        let mut p = hillside("concrete");
        p.roads[0].extra.insert("walls".into(), false.into());
        let rs = roads::build(&p);
        let ix = Index::new(&rs, 75.0);
        assert!(find(&Land::new(ground(0.5), &ix)).iter().flatten().all(|w| w.is_empty()));
    }
}
