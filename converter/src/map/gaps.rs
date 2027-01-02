//! No holes to fall into: the game stops with an error when a wheel's middle
//! has nothing under it (within about a metre of the hub) while its edge
//! still touches something.
//!
//! - [`under`] lays a second, hidden ground a little below every road, so
//!   the hairline between two road meshes never opens onto nothing. (Beside
//!   the roads the ground mesh does that: it runs on under them.)
//! - [`find`] looks for what is left: it drops a fine raster of points on
//!   the roads, the ground beside them and the places cars start from.

use rayon::prelude::*;

use super::build::surface_index;
use super::meshout::Buf;
use super::project::Project;
use super::roadmesh::surface_of;
use super::roads::{self, Index};
use super::terrain::Land;
use super::v::{self, V3};
use crate::track::ground::Ground;

/// The hidden ground lies this far under the road.
const BELOW: f32 = 0.3;
/// A wheel's radius, half its width, and how deep under its hub it may find
/// the ground (the game looks 0.96 m down).
const RADIUS: f32 = 0.35;
const HALF: f32 = 0.12;
const DEEP: f32 = 0.9;

/// How high the hub is over a place the wheel stands on, so far to the side.
/// (A bank as steep as 60 degrees has ground enough under a wheel that rolls
/// down it; a ledge of half a metre has not.)
fn hub(d: f32) -> f32 {
    let d = (d - HALF).max(0.0);
    (RADIUS * RADIUS - d * d).max(0.0).sqrt()
}
/// Raster and the reach of a wheel's edge (m).
const STEP: f32 = 0.21;
const WHEEL: usize = 2;
/// So many are listed (a few thousand would all be the same few roads).
const MOST: usize = 200;
/// This far beside the roads is looked at.
const BESIDE: f32 = 7.0;

/// The hidden ground: one sheet per road.
pub fn under(ix: &Index) -> Vec<(String, &'static str, Buf)> {
    let mut out = Vec::new();
    for r in &ix.roads.roads {
        let mut st = r.line.clone();
        if r.closed {
            st.push(roads::at(&r.line, false, r.length, 0.0));
        }
        for (part, w) in (0..st.len().saturating_sub(1)).collect::<Vec<_>>().chunks(1200).enumerate() {
            let mut b = Buf::default();
            for s in &st[w[0]..=w[w.len() - 1] + 1] {
                let h = (s.half - 0.35).max(0.4);
                for u in [h, 0.0, -h] {
                    let mut p = roads::surface(s, u, r.race);
                    p[1] = ix.near(p[0], p[2]).iter().filter(|n| n.out < 0.0 && (n.y - p[1]).abs() < 1.5).map(|n| n.y).fold(p[1], f32::min) - BELOW;
                    b.vert(p, [0.0, 1.0, 0.0], [0.0, 0.0]);
                }
            }
            for j in 0..w.len() as u32 {
                for i in 0..2u32 {
                    let (a, c) = (j * 3 + i, (j + 1) * 3 + i);
                    b.tri(a, c, c + 1);
                    b.tri(a, c + 1, a + 1);
                }
            }
            out.push((format!("under_{}_{part}", crate::track::materials::safe(&r.id)), surface_of(r), b));
        }
    }
    out
}

/// A bank that goes up so much within three points is like a wall: nobody
/// drives up there.
const CLIMB: f32 = 0.9;

/// A ledge no higher than this gets steps at its foot. ⚠ Not a higher one over
/// another road: at the edge of a bridge the steps would stand in its way.
const LOW: f32 = 1.6;
const HIGH: f32 = 3.2;
/// So far under the ledge lies its step, and the next one under that.
const FOOT: f32 = 0.42;

/// What makes ledges harmless, none of it drawn.
#[derive(Default)]
pub struct Mend {
    /// points that want a step
    steps: Vec<V3>,
    /// points just beyond an edge nobody may get over, at the edge's height
    edges: Vec<V3>,
}

impl Mend {
    pub fn count(&self) -> (usize, usize) {
        (self.steps.len(), self.edges.len())
    }
    pub fn meshes(&self) -> Vec<(String, &'static str, Buf)> {
        let mut all = steps(&self.steps);
        all.extend(edges(&self.edges));
        all
    }
}

/// A barrier at each point: from the edge up, nothing under it, where
/// another road may lie.
fn edges(at: &[V3]) -> Vec<(String, &'static str, Buf)> {
    let mut tiles: std::collections::BTreeMap<(i32, i32), Buf> = Default::default();
    let mut been: rustc_hash::FxHashSet<(i32, i32, i32)> = Default::default();
    for p in at {
        if !been.insert(((p[0] / 0.16).floor() as i32, (p[1] / 0.5).floor() as i32, (p[2] / 0.16).floor() as i32)) {
            continue;
        }
        let b = tiles.entry(((p[0] / 256.0).floor() as i32, (p[2] / 256.0).floor() as i32)).or_default();
        let h = STEP * 0.62;
        let c = [[-h, -h], [-h, h], [h, h], [h, -h]];
        for k in 0..4 {
            let (q, r) = (c[k], c[(k + 1) % 4]);
            let out = v::norm([q[0] + r[0], 0.0, q[1] + r[1]]);
            let n = b.pos.len() as u32;
            for (x, y) in [(q, 0.0), (r, 0.0), (r, 0.9), (q, 0.9)] {
                b.vert([p[0] + x[0], p[1] + y, p[2] + x[1]], out, [0.0, 0.0]);
            }
            b.tri(n, n + 1, n + 2);
            b.tri(n, n + 2, n + 3);
        }
    }
    tiles.into_iter().map(|((x, z), b)| (format!("edges_{x}_{z}"), super::props::WALL, b)).collect()
}

/// The steps themselves: a square for each point, one per place.
fn steps(at: &[V3]) -> Vec<(String, &'static str, Buf)> {
    let mut tiles: std::collections::BTreeMap<(i32, i32), Buf> = Default::default();
    let mut been: rustc_hash::FxHashSet<(i32, i32, i32)> = Default::default();
    for p in at {
        if !been.insert(((p[0] / 0.14).floor() as i32, (p[1] / 0.2).floor() as i32, (p[2] / 0.14).floor() as i32)) {
            continue;
        }
        let b = tiles.entry(((p[0] / 256.0).floor() as i32, (p[2] / 256.0).floor() as i32)).or_default();
        let n = b.pos.len() as u32;
        let h = STEP * 0.78;
        for (x, z) in [(-h, -h), (-h, h), (h, h), (h, -h)] {
            b.vert([p[0] + x, p[1], p[2] + z], [0.0, 1.0, 0.0], [0.0, 0.0]);
        }
        b.tri(n, n + 1, n + 2);
        b.tri(n, n + 2, n + 3);
    }
    tiles.into_iter().map(|((x, z), b)| (format!("steps_{x}_{z}"), "ROAD", b)).collect()
}

/// Rows of `w` points: what lies under each. With `mend` the low ledges get
/// steps, which are put there, and only what is left is a hole. With `fences` a row lies across
/// a road, and only what a car can get to from its middle is looked at.
fn holes(g: &Ground, wall: usize, w: usize, pts: &[(V3, f32)], fences: Option<&Fences>, mend: Option<(&mut Mend, &dyn Fn(V3) -> bool)>) -> Vec<(V3, Option<f32>)> {
    // (height, stands on something cars cannot reach) (NaN: not to be looked at)
    let mut y: Vec<Option<(f32, bool)>> = pts.iter().map(|(p, from)| if p[0].is_nan() { None } else { g.below(p[0], *from, p[2]).map(|h| (h.y, h.surface == wall)) }).collect();
    let mut off: Vec<bool> = pts.iter().map(|p| p.0[0].is_nan()).collect();
    if let Some(f) = fences {
        for row in (0..pts.len()).step_by(w) {
            for out in [(0..w / 2).rev().collect::<Vec<_>>(), (w / 2..w).collect()] {
                let at = |n: usize| row + out[n];
                let stop = (0..out.len()).find_map(|n| {
                    let q = pts[at(n)].0;
                    if f.at(q[0], q[2]) {
                        return Some(n);
                    }
                    // (the foot of the bank is still the road's)
                    let back = n.checked_sub(3)?;
                    match (y[at(back)], y[at(n)]) {
                        (Some(a), Some(b)) if b.0 - a.0 > CLIMB => Some(back + 1),
                        _ => None,
                    }
                });
                for n in stop.unwrap_or(out.len())..out.len() {
                    off[at(n)] = true;
                    y[at(n)] = None;
                }
            }
        }
    }
    let look = |y: &[Option<(f32, bool)>], off: &[bool]| {
        let mut bad = Vec::new();
        for (k, (p, _)) in pts.iter().enumerate() {
            if off[k] {
                continue;
            }
            let (i, j) = (k % w, k / w);
            // (the hub over what the wheel touches, and that place's height)
            let (mut top, mut on, mut of) = (f32::NEG_INFINITY, 0.0, k);
            for b in j.saturating_sub(WHEEL)..=(j + WHEEL).min(pts.len() / w - 1) {
                for a in i.saturating_sub(WHEEL)..=(i + WHEEL).min(w - 1) {
                    // (a wheel is round)
                    let d = a.abs_diff(i).pow(2) + b.abs_diff(j).pow(2);
                    if d > WHEEL * WHEEL {
                        continue;
                    }
                    if let Some((h, false)) = y[b * w + a] {
                        let up = h + hub((d as f32).sqrt() * STEP);
                        if up > top {
                            (top, on, of) = (up, h, b * w + a);
                        }
                    }
                }
            }
            // (nothing near: outside the map)
            if top.is_finite() && y[k].map_or(true, |h| h.0 < top - DEEP) {
                bad.push((k, of, [p[0], on, p[2]], y[k].map(|h| on - h.0)));
            }
        }
        bad
    };
    let mut bad: Vec<(usize, usize, V3, Option<f32>)> = look(&y, &off);
    if let Some((out, road_under)) = mend {
        let most = |q: V3| if road_under(q) { LOW } else { HIGH };
        // nobody gets over a high one
        for b in bad.iter().filter(|b| b.3.is_some_and(|d| d > most(b.2))) {
            out.edges.push(b.2);
            off[b.0] = true;
        }
        // (the height the ledge began at, for what hangs on its steps)
        let mut from: Vec<f32> = y.iter().map(|h| h.map_or(0.0, |h| h.0)).collect();
        for round in 0..8 {
            bad.retain(|b| !off[b.0]);
            let low: Vec<(usize, usize, V3)> = bad.iter().filter(|b| y[b.0].map_or(round < 2, |h| from[b.1] - h.0 <= most(b.2))).map(|b| (b.0, b.1, b.2)).collect();
            if low.is_empty() {
                break;
            }
            for (k, of, q) in low {
                y[k] = Some((q[1] - FOOT, false));
                from[k] = from[of];
                out.steps.push([q[0], q[1] - FOOT, q[2]]);
            }
            bad = look(&y, &off);
        }
        bad.retain(|b| !off[b.0]);
    }
    bad.into_iter().map(|b| (b.2, b.3)).collect()
}

/// Where a rail, a wall or a fence keeps cars from going on, in squares.
#[derive(Default)]
pub struct Fences(rustc_hash::FxHashSet<(i32, i32)>);

impl Fences {
    const CELL: f32 = 0.5;
    fn cell(x: f32, z: f32) -> (i32, i32) {
        ((x / Self::CELL).floor() as i32, (z / Self::CELL).floor() as i32)
    }
    /// The places themselves, every half a metre.
    pub fn places(puts: &[super::props::Put], shapes: &mut super::props::Shapes, store: &mut super::matout::Store) -> Vec<V3> {
        let mut l = Vec::new();
        for q in puts.iter().filter(|q| q.solid) {
            let Some((lo, hi)) = shapes.get(&q.asset, store).filter(|s| s.chain && s.hi[1] > 0.5).map(|s| (s.lo, s.hi)) else { continue };
            let n = ((hi[2] - lo[2]) * q.scale[2] / 0.5).ceil().clamp(1.0, 200.0) as usize;
            l.extend((0..=n).map(|k| q.at([0.5 * (lo[0] + hi[0]), 0.0, v::lerp(lo[2], hi[2], k as f32 / n as f32)])));
        }
        l
    }
    /// Of all things put down: the solid rows, half a metre high and more.
    pub fn of(puts: &[super::props::Put], shapes: &mut super::props::Shapes, store: &mut super::matout::Store) -> Fences {
        let mut f = Fences::default();
        for q in puts.iter().filter(|q| q.solid) {
            let Some((lo, hi)) = shapes.get(&q.asset, store).filter(|s| s.chain && s.hi[1] > 0.5).map(|s| (s.lo, s.hi)) else { continue };
            let n = ((hi[2] - lo[2]) * q.scale[2] / 0.25).ceil().clamp(1.0, 400.0) as usize;
            for k in 0..=n {
                let w = q.at([0.5 * (lo[0] + hi[0]), 0.0, v::lerp(lo[2], hi[2], k as f32 / n as f32)]);
                // (a slanting row leaves no square out that a look past it could go through)
                for (dx, dz) in [(0.0, 0.0), (0.24, 0.24), (0.24, -0.24), (-0.24, 0.24), (-0.24, -0.24)] {
                    f.0.insert(Self::cell(w[0] + dx, w[2] + dz));
                }
            }
        }
        f
    }
    fn at(&self, x: f32, z: f32) -> bool {
        !self.0.is_empty() && self.0.contains(&Self::cell(x, z))
    }
}

/// A thing's foot at `q` would stand on a road.
pub fn on_a_road(ix: &Index, q: V3) -> bool {
    ix.near(q[0], q[2]).iter().any(|n| n.out < -0.45 && (-0.5..2.2).contains(&(q[1] - n.y)))
}

/// What stands on a road or hangs over it lower than a car needs: (road,
/// place, how high over the road, what), once every 20 m. `rows`: places of the
/// rails, walls and fences that were put down.
pub fn blocked(ix: &Index, g: &Ground, rows: &[V3]) -> Vec<(String, V3, f32, &'static str)> {
    const STEP_UP: f32 = 0.3;
    const CAR: f32 = 2.2;
    const AT: f32 = 0.5;
    let roads = &ix.roads.roads;
    let wall = surface_index(super::props::WALL) as usize;
    let mut out: Vec<(usize, f32, V3, f32, &'static str)> = roads.par_iter().enumerate().flat_map_iter(|(ri, r)| {
        let mut l: Vec<(usize, f32, V3, f32, &'static str)> = Vec::new();
        // (five wheel tracks side by side: an edge across one of them counts,
        // a crossing that lies a little higher does not)
        let mut was = [None::<(f32, bool)>; 5];
        for k in 0..(r.length.max(0.0) / AT) as usize {
            let s = (k as f32 + 0.5) * AT;
            let half = (r.at(s).half - 0.6).max(0.0);
            for (i, was) in was.iter_mut().enumerate() {
                let q = r.point(s, half * (i as f32 * 0.5 - 1.0));
                let now = g.below(q[0], q[1] + CAR, q[2]).map(|h| (h.y, h.surface as usize == wall));
                if let (Some(a), Some(b)) = (*was, now) {
                    let (top, by) = if a.0 > b.0 { a } else { b };
                    if (b.0 - a.0).abs() > STEP_UP && top > q[1] + STEP_UP * 0.5 && l.last().is_none_or(|o| s - o.1 > 20.0) {
                        l.push((ri, s, q, top - q[1], if by { "a wall" } else { "ground or road" }));
                    }
                }
                *was = now;
            }
        }
        l
    }).collect();
    for q in rows {
        for n in ix.near(q[0], q[2]).iter().filter(|n| n.out < -0.5 && (-0.3..CAR).contains(&(q[1] - n.y))) {
            if let Some(r) = n.road.filter(|r| !out.iter().any(|o| o.0 == *r && (o.1 - n.s).abs() < 20.0)) {
                out.push((r, n.s, *q, q[1] - n.y, "a rail or fence"));
            }
        }
    }
    out.into_iter().map(|q| (roads[q.0].id.clone(), q.2, q.3, q.4)).collect()
}

/// Holes and ledges in the ground cars drive on: where, one per spot, and
/// how far down it goes (None = no ground at all).
/// `g` holds all collision, the hidden ground included. What lies behind a
/// fence, seen from the road, is not looked at.
/// With `mend` what it takes to make them harmless; the rest is told.
pub fn find(p: &Project, land: &Land, g: &Ground, fences: &Fences, mend: bool) -> (Vec<(V3, Option<f32>)>, Mend) {
    let ix = land.roads;
    let wall = surface_index(super::props::WALL) as usize;
    let mut jobs: Vec<(usize, f32, f32)> = Vec::new();
    for (ri, r) in ix.roads.roads.iter().enumerate() {
        let mut s = 0.0;
        while s < r.length {
            jobs.push((ri, s, (s + 20.0).min(r.length)));
            s += 20.0;
        }
    }
    let feet: std::sync::Mutex<std::collections::BTreeMap<usize, Mend>> = Default::default();
    // (a road that much lower, there or close by)
    let road_under = |q: V3| ix.near(q[0], q[2]).iter().any(|n| n.road.is_some() && n.out < 1.5 && n.y < q[1] - 0.8);
    let holes_of = |job: usize, w: usize, pts: &[(V3, f32)], f: Option<&Fences>| {
        let mut up = Mend::default();
        let bad = holes(g, wall, w, pts, f, mend.then_some((&mut up, &road_under as &dyn Fn(V3) -> bool)));
        if up.count() != (0, 0) {
            feet.lock().unwrap().insert(job, up);
        }
        bad
    };
    let mut bad: Vec<(V3, Option<f32>)> = jobs.par_iter().enumerate().flat_map_iter(|(job, &(ri, a, e))| {
        let r = &ix.roads.roads[ri];
        let wide = r.at(a).half.max(r.at(e).half) + BESIDE;
        let w = (2.0 * wide / STEP) as usize + 1;
        let n = ((e - a) / STEP) as usize + 2;
        let mut pts = Vec::with_capacity(w * n);
        for j in 0..n {
            let st = r.at(a + j as f32 * STEP);
            // (the ground's height, of which only the start of the drop
            // depends, every fifth point)
            let mut far = [0.0f32; 2];
            for i in 0..w {
                // (off the lines the meshes are built on)
                let u = -wide + i as f32 * STEP + 0.0137 * (j % 7) as f32;
                let q = roads::surface(&st, u.clamp(-st.half, st.half), r.race);
                let q = v::mad(q, st.left, u - u.clamp(-st.half, st.half));
                if i % 5 == 0 {
                    let at = |i: usize| { let u = -wide + i as f32 * STEP; let q = v::mad(roads::surface(&st, u.clamp(-st.half, st.half), r.race), st.left, u - u.clamp(-st.half, st.half)); land.height(q[0], q[2]) };
                    far = [if i == 0 { at(0) } else { far[1] }, at(i + 5)];
                }
                // under a hill there is nothing beside the walls, and nobody
                // drives on top of them
                if u.abs() > st.half + super::tunnel::WALK - 0.1 && land.in_bore(ri, (a + j as f32 * STEP + 0.8).min(r.length)).or(land.in_bore(ri, a + j as f32 * STEP - 0.8)).is_some() {
                    pts.push(([f32::NAN; 3], 0.0));
                    continue;
                }
                let up = if u.abs() <= st.half + super::tunnel::WALK && land.in_bore(ri, st.s).is_some() || u.abs() <= st.half { q[1] } else { q[1].max((v::lerp(far[0], far[1], (i % 5) as f32 / 5.0) + 0.3).min(q[1] + 30.0)) };
                pts.push((q, up + 0.9));
            }
        }
        holes_of(job, w, &pts, Some(fences))
    }).collect();
    let spots: Vec<V3> = p.objects.iter().filter(|o| matches!(o.kind.as_str(), "freeroam_place" | "pit_spot" | "grid_spot" | "hotlap_start")).flat_map(|o| o.spots()).map(|s| s.0).collect();
    bad.par_extend(spots.par_iter().enumerate().flat_map_iter(|(job, c)| {
        let w = (18.0 / STEP) as usize;
        let pts: Vec<(V3, f32)> = (0..w * w).map(|k| {
            let (x, z) = (c[0] - 9.0 + (k % w) as f32 * STEP, c[2] - 9.0 + (k / w) as f32 * STEP + 0.0137 * (k % 7) as f32);
            let y = land.height(x, z);
            ([x, y, z], y.max(if (y - c[1]).abs() < 3.0 { c[1] } else { y }) + 0.9)
        }).collect();
        holes_of(jobs.len() + job, w, &pts, None)
    }));
    let mut one: Vec<(V3, Option<f32>)> = Vec::new();
    let most = if std::env::var_os("ACECONV_TIMES").is_some() { 5000 } else { MOST };
    for q in bad {
        if one.len() < most && one.iter().all(|o| v::flat(o.0, q.0) > 3.0) {
            one.push(q);
        }
    }
    let mut all = Mend::default();
    for m in feet.into_inner().unwrap().into_values() {
        all.steps.extend(m.steps);
        all.edges.extend(m.edges);
    }
    (one, all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::build;
    use crate::map::templates;

    /// Every template: no hole beside, under or between its roads.
    #[test]
    fn no_template_has_a_hole() {
        for (t, name, _) in templates::LIST {
            let d = std::env::temp_dir().join(format!("aceconv_map_gaps_{t}"));
            let _ = std::fs::remove_dir_all(&d);
            templates::new(&d, name, t, None).unwrap();
            let p = Project::read(&d).unwrap();
            let h = build::holes_of(p).unwrap();
            let _ = std::fs::remove_dir_all(&d);
            assert!(h.is_empty(), "{t}: {} holes, first at {:?}", h.len(), &h[..h.len().min(5)]);
        }
    }

    /// Along a bank a car can go down there is ground under every hub; over a
    /// ledge, or a bank like a wall, there is not.
    #[test]
    fn a_steep_bank_is_no_ledge() {
        let look = |f: &dyn Fn(f32) -> f32| {
            let w = 40;
            let pts: Vec<(V3, f32)> = (0..w * 12).map(|k| ([(k % w) as f32 * STEP, 0.0, (k / w) as f32 * STEP], 50.0)).collect();
            let mut t = Vec::new();
            for i in 0..900 {
                let (a, c) = (i as f32 * 0.01 - 0.2, i as f32 * 0.01 - 0.19);
                for v in [[[a, f(a), -2.0], [a, f(a), 6.0], [c, f(c), 6.0]], [[a, f(a), -2.0], [c, f(c), 6.0], [c, f(c), -2.0]]] {
                    t.push(crate::track::ground::Tri { v, surface: 0 });
                }
            }
            holes(&Ground::from_triangles(t, vec![true]), 99, w, &pts, None, None).len()
        };
        assert_eq!(look(&|x| -1.5 * (x - 3.0).clamp(0.0, 3.0)), 0, "a bank of 56 degrees");
        assert!(look(&|x| -2.6 * (x - 3.0).clamp(0.0, 3.0)) > 0, "69 degrees");
        assert!(look(&|x| if x > 4.0 { -0.65 } else { 0.0 }) > 0, "a ledge");
        assert_eq!(look(&|x| if x > 4.0 { -0.4 } else { 0.0 }), 0, "a kerb");
    }

    #[test]
    #[ignore = "what lies round the steps of ACECONV_GAPS_OF=<project folder>"]
    fn steps_of() {
        let d = std::path::PathBuf::from(std::env::var("ACECONV_GAPS_OF").unwrap());
        let mut p = Project::read(&d).unwrap();
        let bad = build::holes_of(p.clone()).unwrap();
        crate::map::auto::pits(&mut p);
        crate::map::auto::roundabouts(&mut p);
        let rs = roads::build(&p);
        let ix = Index::new(&rs, 75.0);
        let land = Land::new(crate::map::project::Ground::read(&p.dir, p.terrain.as_ref().unwrap()).unwrap(), &ix);
        println!("{} steps", bad.len());
        // ACECONV_AT=x,z: the ground across the nearest road there
        let (x, z) = std::env::var("ACECONV_AT").ok().and_then(|v| v.split_once(',').map(|(a, b)| (a.parse::<f32>().unwrap(), b.parse::<f32>().unwrap()))).unwrap_or((bad[0].0[0], bad[0].0[2]));
        let mut n = ix.near(x, z);
        n.sort_by(|a, b| a.out.total_cmp(&b.out));
        for a in n.iter().take(5) {
            println!("{:?} out {:.1} y {:.1} s {:.0} deck {:?}", a.road.map(|r| &rs.roads[r].id), a.out, a.y, a.s, land.deck(a).is_some());
        }
        let Some(a) = n.iter().find(|a| a.road.is_some()) else { return };
        let r = &rs.roads[a.road.unwrap()];
        for ds in [-6.0f32, -3.0, 0.0, 3.0, 6.0] {
            let st = r.at(a.s + ds);
            println!("s {:+.0} road {:.1}: {}", ds, st.pos[1], (-14..=14).map(|i| { let c = v::mad(st.pos, st.left, i as f32); format!("{i}:{:.1}", land.height(c[0], c[2]) - st.pos[1]) }).collect::<Vec<_>>().join(" "));
        }
    }

    #[test]
    #[ignore = "the roads round each of ACECONV_AT=x,z;x,z in ACECONV_GAPS_OF=<project folder>"]
    fn roads_at() {
        let p = Project::read(std::path::Path::new(&std::env::var("ACECONV_GAPS_OF").unwrap())).unwrap();
        let rs = roads::build(&p);
        let ix = Index::new(&rs, 75.0);
        for at in std::env::var("ACECONV_AT").unwrap().split(';') {
            let (x, z) = at.split_once(',').map(|(a, b)| (a.parse::<f32>().unwrap(), b.parse::<f32>().unwrap())).unwrap();
            println!("== {x} {z}");
            let mut n = ix.near(x, z);
            n.sort_by(|a, b| a.out.total_cmp(&b.out));
            for a in n.iter().filter(|a| a.out < 2.5) {
                match a.road {
                    Some(i) => { let (r, st) = (&rs.roads[i], rs.roads[i].at(a.s)); println!("  {} {:?} out {:.1} y {:.2} s {:.0} of {:.0} u {:.1} half {:.1} slope {:.0} % heading {:.0} bridge {} tunnel {}", r.id, r.def.name, a.out, a.y, a.s, r.length, a.u, st.half, st.fwd[1] * 100.0, st.fwd[0].atan2(st.fwd[2]).to_degrees(), r.bridges.iter().any(|b| a.s > b.0 && a.s < b.1), r.tunnels.iter().any(|b| a.s > b.0 && a.s < b.1)) }
                    None => println!("  a crossing's area: out {:.1} y {:.2}", a.out, a.y),
                }
            }
        }
    }

    /// A low ledge has a step at its foot, which is ground enough. At a high
    /// one there is a barrier on top, and nothing in the road under it.
    #[test]
    fn ledges_are_made_harmless() {
        let w = 40;
        let pts: Vec<(V3, f32)> = (0..w * 12).map(|k| ([(k % w) as f32 * STEP, 0.0, (k / w) as f32 * STEP], 50.0)).collect();
        let tri = |p: [V3; 4]| [[p[0], p[1], p[2]], [p[0], p[2], p[3]]].map(|v| crate::track::ground::Tri { v, surface: 0 });
        for (drop, road, low) in [(0.7f32, true, true), (1.5, true, true), (2.5, true, false), (6.0, true, false), (1.5, false, true), (3.0, false, true), (4.0, false, false)] {
            let mut t: Vec<_> = tri([[-2.0, 0.0, -2.0], [-2.0, 0.0, 6.0], [4.0, 0.0, 6.0], [4.0, 0.0, -2.0]]).into();
            t.extend(tri([[4.0, -drop, -2.0], [4.0, -drop, 6.0], [12.0, -drop, 6.0], [12.0, -drop, -2.0]]));
            let g = Ground::from_triangles(t.clone(), vec![true]);
            let mut up = Mend::default();
            assert!(!holes(&g, 99, w, &pts, None, None).is_empty());
            assert!(holes(&g, 99, w, &pts, None, Some((&mut up, &|_| road))).is_empty(), "{drop} m");
            assert_eq!((up.steps.is_empty(), up.edges.is_empty()), (!low, low), "{drop} m");
            for (_, surface, b) in up.meshes() {
                if low {
                    // as the game finds it: the steps laid as meshes, looked at anew
                    t.extend(b.idx.chunks_exact(3).map(|i| crate::track::ground::Tri { v: [0, 1, 2].map(|k| b.pos[i[k] as usize]), surface: 0 }));
                } else {
                    // beyond the edge, all along it, from its height up
                    assert_eq!(surface, "WALL");
                    assert!(b.pos.iter().all(|p| p[0] > 3.8 && p[0] < 4.7 && (0.0..=0.9).contains(&p[1])));
                    assert!((0..10).all(|k| b.pos.iter().any(|p| (p[2] - k as f32 * 0.2).abs() < 0.15)));
                }
            }
            if low {
                assert!(holes(&Ground::from_triangles(t, vec![true]), 99, w, &pts, None, None).is_empty(), "{drop} m, laid");
                assert!(up.steps.iter().all(|p| p[0] < 4.0 + (drop / FOOT).floor() * 2.0 * STEP + STEP && p[1] > -drop));
            }
        }
    }

    #[test]
    fn a_missing_piece_is_found() {
        use crate::map::project::{Ground as Painted, Node, Road};
        use crate::track::ground::Tri;
        let p = Project { roads: vec![Road { id: "r".into(), nodes: [-60.0f32, 60.0].iter().map(|z| Node { pos: [0.0, 0.5, *z], width: 7.0, ..Default::default() }).collect(), ..Default::default() }], ..Default::default() };
        let rs = roads::build(&p);
        let ix = Index::new(&rs, 75.0);
        let land = Land::new(Painted::flat(300.0, 8.0, 0.0), &ix);
        let quad = |x0: f32, z0: f32, x1: f32, z1: f32| [Tri { v: [[x0, 0.5, z0], [x0, 0.5, z1], [x1, 0.5, z1]], surface: 0 }, Tri { v: [[x0, 0.5, z0], [x1, 0.5, z1], [x1, 0.5, z0]], surface: 0 }];
        let mut t: Vec<Tri> = quad(-40.0, -90.0, 40.0, 10.0).into();
        t.extend(quad(-40.0, 10.5, 40.0, 90.0));
        let g = Ground::from_triangles(t.clone(), vec![true]);
        assert!(!find(&p, &land, &g, &Fences::default(), false).0.is_empty());
        t.extend(quad(-40.0, 9.0, 40.0, 11.0));
        assert!(find(&p, &land, &Ground::from_triangles(t, vec![true]), &Fences::default(), false).0.is_empty());
    }

    /// A road on a bridge over another one in a cutting-free plain: the lower
    /// road and the ground beside it stay as they are, and nothing opens.
    #[test]
    fn a_bridge_leaves_the_road_below_alone() {
        use crate::map::project::{Ground as Painted, Node, Road};
        let road = |id: &str, l: &[(V3, bool)]| {
            let nodes = l.iter().map(|(q, b)| { let mut n = Node { pos: *q, width: 7.0, ..Default::default() }; if *b { n.extra.insert("bridge".into(), true.into()); } n }).collect();
            Road { id: id.into(), nodes, markings: "two_lane".into(), ..Default::default() }
        };
        for skew in [0.0f32, 25.0] {
            let low = road("low", &[([-150.0, 0.1, -skew], false), ([0.0, 0.1, 0.0], false), ([150.0, 0.1, skew], false)]);
            let high = road("high", &[([0.0, 0.1, -160.0], false), ([0.0, 6.2, -34.0], true), ([0.0, 6.6, 0.0], true), ([0.0, 6.2, 34.0], true), ([0.0, 0.1, 160.0], false)]);
            let alone = Project { roads: vec![low.clone()], ..Default::default() };
            let p = Project { roads: vec![low, high], ..Default::default() };
            let (ra, rb) = (roads::build(&alone), roads::build(&p));
            assert_eq!(rb.roads[1].bridges.len(), 1);
            assert!(rb.joints.is_empty());
            let (ia, ib) = (Index::new(&ra, 75.0), Index::new(&rb, 75.0));
            let (la, lb) = (Land::new(Painted::flat(400.0, 4.0, 0.0), &ia), Land::new(Painted::flat(400.0, 4.0, 0.0), &ib));
            // on the lower road and three metres beside it nothing has moved
            for k in 0..60 {
                let st = rb.roads[0].at(110.0 + k as f32 * 1.5);
                for u in [-6.5f32, -4.0, 0.0, 4.0, 6.5] {
                    let q = v::mad(st.pos, st.left, u);
                    let d = lb.height(q[0], q[2]) - la.height(q[0], q[2]);
                    assert!(d.abs() < 0.06, "skew {skew}, {q:?}: {d}");
                }
            }
            let h = build::holes_in(&p, &lb, &ib);
            assert!(h.is_empty(), "skew {skew}: {:?}", &h[..h.len().min(5)]);
            // a slab with an underside, walls and pillars
            let parts = crate::map::roadmesh::build(&rb, &lb);
            let deck = parts.iter().filter(|p| p.name.starts_with("deck_high")).flat_map(|p| p.buf.idx.chunks_exact(3).map(|t| t.iter().map(|i| p.buf.pos[*i as usize]).collect::<Vec<_>>())).collect::<Vec<_>>();
            assert!(deck.iter().any(|t| v::cross(v::sub(t[1], t[0]), v::sub(t[2], t[0]))[1] < -0.1) && parts.iter().any(|p| p.name.starts_with("pillars_high")));
        }
    }

    /// A road through a hill: the hill stays, the tunnel is open all along,
    /// and nothing under or beside the road is missing.
    #[test]
    fn a_tunnel_goes_through_the_hill() {
        use crate::map::project::{Ground as Painted, Node, Road};
        use crate::map::{roadmesh, terrain, tunnel};
        for skew in [0.0f32, 60.0] {
            let nodes = [(-260.0f32, false), (-120.0, true), (0.0, true), (120.0, true), (260.0, false)].iter().map(|(z, t)| { let mut n = Node { pos: [skew * z / 120.0 + skew * 0.4 * (z / 90.0).cos(), 0.4, *z], width: 8.0, ..Default::default() }; if *t { n.extra.insert("tunnel".into(), true.into()); } n }).collect();
            let p = Project { roads: vec![Road { id: "r".into(), nodes, markings: "two_lane".into(), ..Default::default() }], ..Default::default() };
            let rs = roads::build(&p);
            let ix = Index::new(&rs, 75.0);
            let mut painted = Painted::flat(640.0, 8.0, 0.0);
            for j in 0..painted.nz {
                for i in 0..painted.nx {
                    let z = painted.z0 + j as f32 * painted.cell;
                    painted.h[j * painted.nx + i] = 30.0 * (1.0 - v::smooth(20.0, 115.0, z.abs()));
                }
            }
            let land = Land::new(painted, &ix);
            assert_eq!(land.bores[0].len(), 1, "{:?}", land.bores);
            let (a, b) = land.bores[0][0];
            assert!(b - a > 90.0 && b - a < 230.0, "{a} {b}");
            assert!((land.height(0.0, 0.0) - 30.0).abs() < 0.2);
            let (parts, t) = (roadmesh::build(&rs, &land), tunnel::build(&rs, &land));
            let ground = terrain::mesh(&land, &terrain::Strips::among(&parts));
            let mut tris = build::drive_on(ground.iter().map(|c| (&c.buf, c.surface)).chain(parts.iter().filter_map(|c| c.surface.map(|s| (&c.buf, s)))));
            let hill = Ground::from_triangles(tris.clone(), vec![true; 32]);
            tris.extend(build::drive_on(t.iter().flat_map(|t| [(&t.lining, "WALL"), (&t.walls, "WALL")])));
            let all = Ground::from_triangles(tris.clone(), vec![true; 32]);
            let r = &rs.roads[0];
            // free to the roof, and a roof over it: no ground hangs in it
            let mut s = a - 12.0;
            while s < b + 12.0 {
                let st = r.at(s);
                for u in [-3.8f32, -2.0, 0.0, 2.0, 3.8] {
                    let q = v::mad(st.pos, st.left, u);
                    let l: Vec<f32> = hill.hits(q[0], q[2]).iter().map(|h| h.y - q[1]).collect();
                    assert!(l.iter().all(|y| *y < 0.3 || *y > 6.0), "skew {skew} at {s} {u}: ground at {l:?}");
                    let l: Vec<f32> = all.hits(q[0], q[2]).iter().map(|h| h.y - q[1]).collect();
                    assert!(l.iter().any(|y| y.abs() < 0.1), "{s} {u}: no road");
                    assert!(l.iter().all(|y| *y < 0.3 || *y > 3.9), "skew {skew} at {s} {u}: {l:?}");
                    if s > a + 0.5 && s < b - 0.5 {
                        assert!(l.iter().any(|y| *y > 3.9 && *y < 6.6), "skew {skew} at {s} {u}: no roof, {l:?}");
                    }
                }
                s += 0.7;
            }
            // over the mouths one stands on something
            for (_, s, dir, _) in &land.mouths {
                for d in 0..30 {
                    let st = r.at(s + dir * d as f32 * 0.3);
                    for u in [-6.0f32, -3.0, 0.0, 3.0, 6.0] {
                        let q = v::mad(st.pos, st.left, u);
                        assert!(all.hits(q[0], q[2]).iter().any(|h| h.y > q[1] + 6.2), "skew {skew}, mouth at {s}, {d} {u}: open from above");
                    }
                }
            }
            tris.extend(build::drive_on(under(&ix).iter().map(|u| (&u.2, u.1))));
            let h = find(&p, &land, &Ground::from_triangles(tris, vec![true; 32]), &Fences::default(), false).0;
            assert!(h.is_empty(), "skew {skew}: {:?}", &h[..h.len().min(6)]);
        }
    }

    /// A race track whose start straight goes through a steep hill: the pit
    /// lane the builder lays by itself keeps away from the tunnel. (It cut
    /// the hill away beside the tube: 25 cliffs, and no ground at all in one
    /// place at the mouth.)
    #[test]
    fn no_pit_lane_is_laid_beside_a_tunnel() {
        use crate::map::project::{Ground as Painted, Node, Road};
        let d = std::env::temp_dir().join("aceconv_map_gaps_pits");
        // (the second one goes on straight for 600 m behind the hill)
        let short: &[(f32, f32)] = &[(-300.0, -120.0), (-90.0, 0.0), (90.0, 10.0), (300.0, -60.0), (320.0, -220.0), (0.0, -300.0), (-280.0, -240.0)];
        let long: &[(f32, f32)] = &[(-300.0, -120.0), (-90.0, 5.0), (90.0, 10.0), (390.0, 12.0), (700.0, 12.0), (770.0, -160.0), (520.0, -330.0), (260.0, -190.0), (0.0, -330.0), (-280.0, -260.0)];
        for (track, lane) in [(short, false), (long, true)] {
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let mut g = Painted::flat(1800.0, 8.0, 0.0);
            for j in 0..g.nz {
                for i in 0..g.nx {
                    let (x, z) = (g.x0 + i as f32 * g.cell, g.z0 + j as f32 * g.cell);
                    g.h[j * g.nx + i] = [0.0f32, 50.0].iter().map(|c| 20.0 * v::smooth(60.0, 0.0, x.hypot(z - c))).sum();
                }
            }
            std::fs::write(d.join("terrain.f32"), g.h.iter().flat_map(|h| h.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
            std::fs::write(d.join("terrain.u8"), vec![0u8; g.nx * g.nz]).unwrap();
            let nodes = track.iter().enumerate().map(|(i, (x, z))| {
                let mut n = Node { pos: [*x, 0.1, *z], width: 12.0, ..Default::default() };
                if i == 1 || i == 2 { n.extra.insert("tunnel".into(), true.into()); }
                n
            }).collect();
            let mut p = Project { roads: vec![Road { id: "r1".into(), preset: "race".into(), markings: "race".into(), closed: true, nodes, ..Default::default() }], dir: d.clone(), ..Default::default() };
            p.layout.racing_line = Some("r1".into());
            p.layout.closed = true;
            p.terrain = Some(crate::map::project::TerrainDef { nx: g.nx, nz: g.nz, cell: g.cell, x0: g.x0, z0: g.z0, ..Default::default() });
            let mut q = p.clone();
            let said = crate::map::auto::pits(&mut q).unwrap();
            let r = q.roads.iter().find(|r| r.preset == "pit_lane");
            assert_eq!(r.is_some(), lane, "{said}");
            assert!(r.map_or(true, |r| r.nodes.iter().all(|n| n.pos[0] > 105.0)), "{said}");
            let h = build::holes_of(p).unwrap();
            assert!(h.is_empty(), "{} holes, first at {:?}", h.len(), &h[..h.len().min(5)]);
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
