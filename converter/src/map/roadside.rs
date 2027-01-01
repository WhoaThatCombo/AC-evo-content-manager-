//! What stands along a country road by itself: guard rails where the ground
//! falls away (along every road, behind a pavement a low wall), reflector posts, boards and warnings at tight bends,
//! kilometre posts; and the wires between power poles.
//!
//! Bushes stand in the meadows behind them (`thickets`), along every country
//! road.
//!
//! Roads with marked lanes for 55 km/h and more get it, unless their edge is
//! a pavement or the road says `"roadside": "none"`.

use super::meshout::Buf;
use super::project::Project;
use super::props::{self, Put, Shapes};
use super::matout::Store;
use super::roads::{surface, BuiltRoad, Edge, Roads};
use super::terrain::Land;
use super::v::{self, V3};
use crate::track::ground::Ground;

/// A fall of this much within 9 m of the edge wants a rail.
const FALL: f32 = 2.6;
/// Along a quiet road or a street it takes more.
const FALL_QUIET: f32 = 3.2;
/// What stands behind a pavement, and how far from the road.
const WALL: &str = "garden_wall";
const PAVEMENT: f32 = 1.9;

/// A road a car must not fall off (a race track has its own barriers).
fn guarded(r: &BuiltRoad) -> bool {
    !r.race && !r.pit && r.def.shape_terrain != Some(0.0) && r.def.extra.get("roadside").and_then(|x| x.as_str()) != Some("none")
}

fn wants(r: &BuiltRoad) -> bool {
    !r.race && !r.pit && !r.paving.loose() && r.def.shape_terrain != Some(0.0) && r.def.lanes.speed_kmh >= 55.0 && r.def.markings != "none"
        && r.def.extra.get("roadside").and_then(|x| x.as_str()) != Some("none")
}

/// Runs of `on` along a road: (from, to) in metres, short gaps closed and
/// short runs dropped.
fn runs(on: &[(f32, bool)], grow: f32, least: f32, long: f32) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    for &(s, x) in on {
        if x {
            let (a, b) = ((s - grow).max(0.0), (s + grow).min(long));
            match out.last_mut() {
                Some(l) if a <= l.1 + 6.0 => l.1 = b,
                _ => out.push((a, b)),
            }
        }
    }
    out.retain(|r| r.1 - r.0 >= least + 2.0 * grow);
    out
}

pub fn add(p: &Project, rs: &Roads, land: &Land, puts: &mut Vec<Put>, shapes: &mut Shapes, store: &mut Store, g: &Ground) -> usize {
    let first = puts.len();
    let _ = p;
    for (ri, r) in rs.roads.iter().enumerate() {
        if !guarded(r) {
            continue;
        }
        let country = wants(r);
        let st = |s: f32| r.at(s);
        // a place beside the road that nothing else needs
        let free_at = |s: f32, left: bool, d: f32, paved: bool, rail: bool| -> bool {
            let t = st(s);
            let e = r.edge(&t, left);
            if land.on_deck(ri, s).is_some() || land.in_bore(ri, s).is_some() {
                return false;
            }
            if matches!(e, Edge::Barrier | Edge::Wall) || (e == Edge::Concrete) != paved || rs.open(ri, left, s) {
                return false;
            }
            let q = beside(r, s, left, d);
            land.pads.out(q[0], q[2]) > 1.0 && land.roads.near(q[0], q[2]).iter().all(|n| (n.road == Some(ri) || (rail && n.out > 1.5)) && n.out > d - 0.4)
        };
        let free = |s: f32, left: bool, d: f32| free_at(s, left, d, false, false);
        // ---- rails
        let mut rail: [Vec<(f32, f32)>; 2] = [Vec::new(), Vec::new()];
        for (k, left) in [true, false].into_iter().enumerate() {
            let n = (r.length / 4.0) as usize;
            let on: Vec<(f32, bool)> = (0..=n).map(|i| {
                let s = i as f32 * 4.0;
                let y = beside(r, s, left, 0.0)[1];
                let fall = [6.0f32, 9.0].iter().map(|d| { let q = beside(r, s, left, *d); y - land.height(q[0], q[2]) }).fold(0.0, f32::max);
                // more so on the outside of a bend
                let c = st(s).curv * if left { -1.0 } else { 1.0 };
                let least = if country { FALL } else { FALL_QUIET };
                (s, fall > if c > 1.0 / 120.0 { least * 0.7 } else { least })
            }).collect();
            let (grow, least) = if country { (8.0, 14.0) } else { (4.0, 7.0) };
            for (a, b, paved) in runs(&on, grow, least, r.length).into_iter().flat_map(|(a, b)| [(a, b, false), (a, b, true)]) {
                let d = if paved { PAVEMENT } else { 1.1 };
                // only where the edge is free
                let (mut run, mut from): (Vec<V3>, f32) = (Vec::new(), a);
                let mut s = a;
                loop {
                    let ok = s <= b && free_at(s, left, d, paved, true);
                    if ok {
                        if run.is_empty() { from = s; }
                        run.push(beside(r, s, left, d));
                    }
                    if !ok || s >= b {
                        if s - from > least + 2.0 && run.len() > 2 {
                            let mut l = std::mem::take(&mut run);
                            for q in &mut l { q[1] = land.height(q[0], q[2]).max(q[1] - 0.3); }
                            if left { l.reverse(); }
                            props::row(puts, if paved && shapes.get(WALL, store).is_some() { WALL } else { "armco" }, &l, None, Some(true), shapes, store, g);
                            rail[k].push((from, s));
                        }
                        run.clear();
                        if s >= b { break; }
                    }
                    s = (s + 4.0).min(b.max(s + 0.01));
                }
            }
        }
        if !country {
            continue;
        }
        let railed = |s: f32, left: bool| rail[if left { 0 } else { 1 }].iter().any(|x| s > x.0 - 1.0 && s < x.1 + 1.0);
        let mut put = |id: &str, s: f32, left: bool, d: f32, yaw: f32| {
            if shapes.get(id, store).is_none() { return; }
            let q = beside(r, s, left, d);
            let q = props::settle(g, [q[0], land.height(q[0], q[2]), q[2]], 1.5);
            let mut t = Put::new(id, q, yaw);
            t.solid = false;
            puts.push(t);
        };
        // ---- reflector posts, closer together in bends
        for left in [true, false] {
            let mut s = 12.0;
            while s < r.length - 8.0 {
                let t = st(s);
                if !railed(s, left) && free(s, left, 0.9) {
                    put("reflector_post", s, left, 0.9, v::yaw_of(t.fwd) + if left { 0.0 } else { 180.0 });
                }
                s += if t.curv.abs() > 1.0 / 140.0 { 25.0 } else { 50.0 };
            }
        }
        // ---- tight bends: boards on the outside for both ways, a warning ahead
        let n = (r.length / 3.0) as usize;
        let tight: Vec<(f32, bool)> = (0..=n).map(|i| (i as f32 * 3.0, st(i as f32 * 3.0).curv.abs() > 1.0 / 48.0)).collect();
        for (a, b) in runs(&tight, 0.0, 9.0, r.length) {
            let mid = st((a + b) / 2.0);
            let turn_left = mid.curv > 0.0;
            let out = !turn_left;
            let k = (((b - a) / 11.0) as usize).clamp(2, 7);
            for i in 0..k {
                let s = a + (b - a) * (i as f32 + 0.5) / k as f32;
                if !free(s, out, 1.9) { continue; }
                let y = v::yaw_of(st(s).fwd);
                // the first ones for those going up, the last for those coming down
                if i * 2 < k + 1 { put(if turn_left { "chevron_left" } else { "chevron_right" }, s, out, 1.9, y + 180.0); }
                if i * 2 + 1 >= k { put(if turn_left { "chevron_right" } else { "chevron_left" }, s, out, 2.1, y); }
            }
            for (s, on) in [(a - 75.0, true), (b + 75.0, false)] {
                let left = rs.left_hand == on;
                if s < 20.0 || s > r.length - 20.0 || !free(s, left, 1.7) || tight.iter().any(|t| t.1 && (t.0 - s).abs() < 12.0) { continue; }
                let y = v::yaw_of(st(s).fwd);
                put(if turn_left == on { "sign_curve_left" } else { "sign_curve_right" }, s, left, 1.7, y + if on { 180.0 } else { 0.0 });
            }
        }
        // ---- kilometres
        let mut s = 500.0;
        while s < r.length - 30.0 {
            let left = rs.left_hand;
            if free(s, left, 1.3) {
                put("km_post", s, left, 1.3, v::yaw_of(st(s).fwd) + 180.0);
            }
            s += 500.0;
        }
    }
    puts.len() - first
}

/// Thickets in the meadows along country roads, long gaps between them.
/// None along race tracks, in fields, close to buildings, places and other
/// things; nobody bumps into them.
pub fn thickets(rs: &Roads, land: &Land, puts: &mut Vec<Put>, shapes: &mut Shapes, store: &mut Store, g: &Ground) -> usize {
    const MOST: usize = 2500;
    if ["bush", "bush_big", "tree_small"].iter().any(|k| shapes.get(k, store).is_none()) {
        return 0;
    }
    // what stands already, by squares of 16 m
    let sq = |x: f32| (x / 16.0).floor() as i32;
    let mut there: std::collections::BTreeMap<(i32, i32), Vec<[f32; 2]>> = Default::default();
    for p in puts.iter() {
        there.entry((sq(p.pos[0]), sq(p.pos[2]))).or_default().push([p.pos[0], p.pos[2]]);
    }
    let mut out: Vec<Put> = Vec::new();
    for (ri, r) in rs.roads.iter().enumerate() {
        if r.race || r.pit || r.def.shape_terrain == Some(0.0) || r.def.extra.get("roadside").and_then(|x| x.as_str()) == Some("none") {
            continue;
        }
        let mut rng = v::Rng::new(crate::ids::fnv1a64(&r.id) ^ 0xb5);
        for left in [true, false] {
            let mut s = 6.0;
            while s < r.length - 6.0 {
                let (d, roll, pick, yaw, size) = (6.0 + 34.0 * rng.f().powf(1.6), rng.f(), rng.f(), rng.range(0.0, 360.0), rng.range(0.7, 1.15));
                let at = s;
                s += 2.2;
                let q = beside(r, at, left, d);
                let thick = v::smooth(0.12, 0.45, v::noise(q[0] / 38.0, q[2] / 38.0, 651) + 0.35 * v::noise(q[0] / 9.0, q[2] / 9.0, 652));
                if roll > 0.8 * thick || !matches!(land.kind(q[0], q[2]), 0 | 1) || land.field_at(q[0], q[2]).is_some() || land.pads.out(q[0], q[2]) < 12.0 {
                    continue;
                }
                if land.on_deck(ri, at).is_some() || land.in_bore(ri, at).is_some() || land.roads.near(q[0], q[2]).iter().any(|n| n.out < 5.0) {
                    continue;
                }
                let near = (-1..=1).any(|i| (-1..=1).any(|j| there.get(&(sq(q[0]) + i, sq(q[2]) + j)).map_or(false, |l| l.iter().any(|p| (p[0] - q[0]).hypot(p[1] - q[2]) < 5.0))));
                let Some(h) = g.below(q[0], land.height(q[0], q[2]) + 1.5, q[2]).filter(|h| !h.drivable && h.normal[1] > 0.8) else { continue };
                if near {
                    continue;
                }
                let kind = if pick < 0.6 { "bush" } else if pick < 0.93 { "bush_big" } else { "tree_small" };
                let mut t = Put::new(kind, [q[0], h.y - 0.05, q[2]], yaw);
                t.scale = [size, size * 0.95, size];
                t.solid = false;
                out.push(t);
            }
        }
    }
    if out.len() > MOST {
        let step = out.len() as f32 / MOST as f32;
        out = (0..MOST).map(|k| out[(k as f32 * step) as usize].clone()).collect();
    }
    let n = out.len();
    puts.extend(out);
    n
}

/// `d` metres outside the edge at `s`.
fn beside(r: &BuiltRoad, s: f32, left: bool, d: f32) -> V3 {
    let t = r.at(s);
    let sg = if left { 1.0 } else { -1.0 };
    let e = surface(&t, sg * t.half, r.race);
    [e[0] + t.left[0] * sg * d, e[1], e[2] + t.left[2] * sg * d]
}

/// The wires between power poles that follow each other in a row.
pub fn wires(puts: &[Put]) -> Vec<Buf> {
    let mut out: Vec<Buf> = Vec::new();
    let mut last: Option<&Put> = None;
    let mut b = Buf::default();
    for p in puts.iter().filter(|p| p.asset == "power_pole") {
        if let Some(a) = last.filter(|a| v::flat(a.pos, p.pos) < 75.0) {
            for (y, z) in [(8.7f32, -1.0f32), (8.7, 1.0), (9.4, -1.0), (9.4, 1.0)] {
                // the same side of both poles
                let (q, w) = (a.at([0.0, y, z]), p.at([0.0, y, z]));
                let w2 = p.at([0.0, y, -z]);
                let along = v::sub(p.pos, a.pos);
                let side = |c: V3, o: V3| v::cross(along, v::sub(c, o))[1] > 0.0;
                let w = if side(q, a.pos) == side(w, p.pos) { w } else { w2 };
                let sag = 0.018 * v::dist(q, w);
                let l: Vec<(V3, f32)> = (0..=8).map(|k| { let t = k as f32 / 8.0; let mut c = v::lerp3(q, w, t); c[1] -= 4.0 * sag * t * (1.0 - t); (c, 0.016) }).collect();
                b.tube(&l, 3, 1.0, false);
            }
        } else if !b.is_empty() {
            out.push(std::mem::take(&mut b));
        }
        if b.tris() > 3000 {
            out.push(std::mem::take(&mut b));
        }
        last = Some(p);
    }
    if !b.is_empty() {
        out.push(b);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_close_gaps_and_drop_crumbs() {
        let on: Vec<(f32, bool)> = (0..100).map(|i| (i as f32 * 4.0, (10..20).contains(&i) || (22..30).contains(&i) || i == 60)).collect();
        let r = runs(&on, 8.0, 14.0, 400.0);
        assert_eq!(r.len(), 1);
        assert!(r[0].0 < 40.0 && r[0].1 > 116.0);
    }

    #[test]
    fn wires_hang_between_poles() {
        let p: Vec<Put> = (0..3).map(|k| Put::new("power_pole", [0.0, 0.0, 40.0 * k as f32], 90.0)).collect();
        let w = wires(&p);
        assert_eq!(w.len(), 1);
        let (lo, hi) = w[0].bounds();
        assert!(lo[1] > 7.0 && hi[1] < 9.6 && lo[2] < 0.1 && hi[2] > 79.9 && hi[0] > 0.9 && lo[0] < -0.9, "{lo:?} {hi:?}");
    }
}
