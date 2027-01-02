//! The roads of a map: their curves cut at the junctions, what joins what,
//! and the questions other stages ask of them (how high is the road here,
//! how far from its edge is this point, where do the lanes run).
//!
//! # Junctions
//!
//! - A junction whose ends meet with no other road through it becomes a
//!   *patch*: each road is cut back until its corners clear the neighbours',
//!   and one paved area joins them with rounded corners.
//! - A road end on another road (named in a junction or simply lying there)
//!   makes a T: the other road runs on unbroken, the end opens onto its edge
//!   with rounded corners (a *mouth*).
//! - Two roads that cross at one height with no junction: the first one
//!   runs through, the other gets a mouth on each side. Where one passes
//!   more than 3 m over the other nothing is cut (a bridge).
//! - An end that runs almost along the other road (within about 35 degrees:
//!   a pit lane, a slip road) *merges*: it is drawn only where it is outside
//!   that road.
//!
//! # Lanes
//!
//! Lateral offsets are metres to the LEFT of the centre line (`Station.left`,
//! +x of a driver looking along +z). With traffic on the right the forward
//! lanes have negative offsets.

use rustc_hash::FxHashMap;

use super::curve::{self, Knot, Station};
use super::project::{Project, Road};
use super::v::{self, V3};

/// Two roads this much apart in height do not meet.
pub const OVER: f32 = 3.0;
/// Radius of the rounded corners at junctions.
pub const CORNER: f32 = 6.0;

/// What lies beside a road.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Grass,
    Gravel,
    Dirt,
    Sand,
    Concrete,
    /// paved run-off
    Asphalt,
    /// a kerb along the whole edge
    Kerb,
    /// a steel barrier
    Barrier,
    /// a concrete wall
    Wall,
    None,
}

impl Edge {
    pub fn of(s: &str) -> Option<Edge> {
        Some(match s.trim().to_lowercase().as_str() {
            "grass" | "" => Edge::Grass,
            "gravel" => Edge::Gravel,
            "dirt" => Edge::Dirt,
            "sand" => Edge::Sand,
            "concrete" | "pavement" | "sidewalk" => Edge::Concrete,
            "asphalt" | "runoff" | "run_off" => Edge::Asphalt,
            "kerb" | "curb" => Edge::Kerb,
            "barrier" | "armco" | "guard_rail" => Edge::Barrier,
            "wall" => Edge::Wall,
            "none" => Edge::None,
            _ => return None,
        })
    }
}

/// What the road is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Paving {
    Asphalt,
    OldAsphalt,
    Concrete,
    Gravel,
    Dirt,
    Sand,
    Cobbles,
}

impl Paving {
    pub fn of(s: &str) -> Paving {
        match s.trim().to_lowercase().as_str() {
            "old_asphalt" | "worn" | "asphalt_old" => Paving::OldAsphalt,
            "concrete" => Paving::Concrete,
            "gravel" => Paving::Gravel,
            "dirt" => Paving::Dirt,
            "sand" => Paving::Sand,
            "cobbles" | "cobblestone" => Paving::Cobbles,
            _ => Paving::Asphalt,
        }
    }
    pub fn loose(self) -> bool {
        matches!(self, Paving::Gravel | Paving::Dirt | Paving::Sand)
    }
}

/// How a piece of road ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// the piece is a loop
    Loop,
    Free,
    /// into the patch of joint i
    Patch(usize),
    /// onto the edge of the through road of joint i
    Mouth(usize),
    /// sliding into road i at a shallow angle (a slip road, a pit lane):
    /// the paved width starts where it leaves that road
    Merge(usize),
}

/// A stretch of road between two ends.
#[derive(Clone, Debug)]
pub struct Piece {
    pub st: Vec<Station>,
    pub start: End,
    pub end: End,
}

#[derive(Clone, Debug)]
pub struct BuiltRoad {
    /// index into `Project::roads`
    pub index: usize,
    pub id: String,
    pub def: Road,
    /// the whole curve, junctions included
    pub line: Vec<Station>,
    pub closed: bool,
    pub length: f32,
    pub pieces: Vec<Piece>,
    pub paving: Paving,
    /// a race track: solid edges, kerbs in the corners
    pub race: bool,
    pub pit: bool,
    /// stretches on bridges (from, to): between two points marked `bridge`
    pub bridges: Vec<(f32, f32)>,
    /// stretches in a tunnel: between two points marked `tunnel`
    pub tunnels: Vec<(f32, f32)>,
}

/// A road end at a joint.
#[derive(Clone, Copy, Debug)]
pub struct Arm {
    pub road: usize,
    /// distance along the road where its own surface stops
    pub s: f32,
    /// true: the road arrives here (its end), false: it leaves (its start)
    pub arrives: bool,
    /// where along the road the crossing itself lies
    pub at: f32,
}

#[derive(Clone, Debug)]
pub struct Joint {
    pub id: String,
    pub kind: String,
    pub pos: V3,
    pub arms: Vec<Arm>,
    /// the road that runs through, and where along it
    pub through: Option<(usize, f32)>,
    /// outline of the paved area (patch or mouths), counter-clockwise from
    /// above, with heights
    pub outlines: Vec<Vec<V3>>,
    /// the rounded corners: points along each, from the first arm's edge on,
    /// with the outward direction
    pub corners: Vec<Vec<(V3, V3)>>,
    /// where the through road's edge is open: (left side, from, to)
    pub open: Vec<(bool, f32, f32)>,
    /// the arms slide into the through road
    pub merges: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Roads {
    /// cars keep to the left
    pub left_hand: bool,
    pub roads: Vec<BuiltRoad>,
    pub joints: Vec<Joint>,
    pub notes: Vec<String>,
}

/// The road surface at `u` metres left of the centre: its height includes
/// the bank and a small fall to both edges that lets the rain off.
pub fn surface(st: &Station, u: f32, race: bool) -> V3 {
    let k = (u / st.half.max(0.1)).clamp(-1.6, 1.6);
    // the crown goes as the road leans
    let crown = if race { 0.007 } else { 0.014 } * st.half * (1.0 - (st.bank.abs() / 0.06).min(1.0));
    let (sb, cb) = st.bank.sin_cos();
    [st.pos[0] + st.left[0] * u * cb, st.pos[1] + u * sb - crown * k * k, st.pos[2] + st.left[2] * u * cb]
}

/// The station at distance `s` (wraps on a closed road).
pub fn at(line: &[Station], closed: bool, length: f32, s: f32) -> Station {
    let n = line.len();
    let s = if closed { s.rem_euclid(length) } else { s.clamp(0.0, length) };
    let i = line.partition_point(|x| x.s <= s).max(1) - 1;
    let j = if i + 1 < n { i + 1 } else if closed { 0 } else { i };
    let (a, b) = (&line[i], &line[j]);
    let sb = if j == 0 { length } else { b.s };
    let t = if sb - a.s > 1e-5 { ((s - a.s) / (sb - a.s)).clamp(0.0, 1.0) } else { 0.0 };
    let left = v::norm(v::lerp3(a.left, b.left, t));
    Station {
        pos: v::lerp3(a.pos, b.pos, t), s, fwd: v::norm(v::lerp3(a.fwd, b.fwd, t)), left,
        half: v::lerp(a.half, b.half, t), bank: v::lerp(a.bank, b.bank, t), curv: v::lerp(a.curv, b.curv, t), node: a.node,
    }
}

/// The stretches between points marked `what` ("bridge", "tunnel").
fn marked(r: &Road, what: &str, line: &[Station], length: f32) -> Vec<(f32, f32)> {
    let on = |i: usize| r.nodes.get(i % r.nodes.len().max(1)).map_or(false, |n| n.extra.get(what).and_then(|b| b.as_bool()) == Some(true));
    let mut out: Vec<(f32, f32)> = Vec::new();
    for (k, s) in line.iter().enumerate() {
        let i = s.node.floor().max(0.0) as usize;
        // (the last point of an open road starts nothing)
        if !on(i) || !on(i + 1) || (!r.closed && i + 1 >= r.nodes.len()) {
            continue;
        }
        let to = line.get(k + 1).map_or(length, |n| n.s);
        match out.last_mut() {
            Some(l) if (l.1 - s.s).abs() < 0.01 => l.1 = to,
            _ => out.push((s.s, to)),
        }
    }
    out
}

impl BuiltRoad {
    pub fn at(&self, s: f32) -> Station {
        at(&self.line, self.closed, self.length, s)
    }
    /// The road surface `u` metres left of the centre at `s`.
    pub fn point(&self, s: f32, u: f32) -> V3 {
        surface(&self.at(s), u, self.race)
    }
    /// The nearest place on the road: (distance along, metres left of the
    /// centre).
    pub fn nearest(&self, p: V3) -> (f32, f32) {
        let mut best = (f32::INFINITY, 0.0, 0.0);
        let n = self.line.len();
        for i in 0..if self.closed { n } else { n - 1 } {
            let (a, b) = (&self.line[i], &self.line[(i + 1) % n]);
            let (d, t, u) = seg(a, b, p[0], p[2]);
            if d < best.0 {
                let sb = if i + 1 == n { self.length } else { b.s };
                best = (d, a.s + (sb - a.s) * t, u);
            }
        }
        (best.1, best.2)
    }
    /// What lies beside the road at a station.
    pub fn edge(&self, st: &Station, left: bool) -> Edge {
        let i = (st.node.floor().max(0.0) as usize).min(self.def.nodes.len().saturating_sub(1));
        // (a node's word holds until another node changes it)
        let own = self.def.nodes[..=i].iter().rev().find_map(|n| if left { n.left.as_ref() } else { n.right.as_ref() }).and_then(|v| v.as_str());
        Edge::of(own.unwrap_or(if left { &self.def.edge_left } else { &self.def.edge_right })).unwrap_or(Edge::Grass)
    }
}

/// Nearest point on the segment a-b from above: (distance, share, metres
/// left of it).
fn seg(a: &Station, b: &Station, x: f32, z: f32) -> (f32, f32, f32) {
    let (dx, dz) = (b.pos[0] - a.pos[0], b.pos[2] - a.pos[2]);
    let l2 = (dx * dx + dz * dz).max(1e-9);
    let t = (((x - a.pos[0]) * dx + (z - a.pos[2]) * dz) / l2).clamp(0.0, 1.0);
    let (qx, qz) = (x - a.pos[0] - dx * t, z - a.pos[2] - dz * t);
    let d = (qx * qx + qz * qz).sqrt();
    // left = up x forward = (dz, -dx)
    let side = qx * dz - qz * dx;
    (d, t, if side >= 0.0 { d } else { -d })
}

fn cut(r: &BuiltRoad, from: f32, to: f32, start: End, end: End) -> Option<Piece> {
    if to - from < 0.5 {
        return None;
    }
    let mut st = vec![Station { s: from, ..r.at(from) }];
    let n = r.line.len();
    let laps = if r.closed { 2 } else { 1 };
    for lap in 0..laps {
        for i in 0..n {
            let s = r.line[i].s + lap as f32 * r.length;
            if s > from + 0.25 && s < to - 0.25 {
                st.push(Station { s, ..r.line[i] });
            }
        }
    }
    st.push(Station { s: to, ..r.at(to) });
    Some(Piece { st, start, end })
}

/// Where two roads cross from above: (s on a, s on b), with the height
/// difference small enough to meet.
fn crossings(a: &BuiltRoad, b: &BuiltRoad) -> Vec<(f32, f32)> {
    let mut grid: FxHashMap<(i32, i32), Vec<usize>> = FxHashMap::default();
    let c = |v: f32| (v / 16.0).floor() as i32;
    let segs = |r: &BuiltRoad| if r.closed { r.line.len() } else { r.line.len() - 1 };
    for i in 0..segs(b) {
        let (p, q) = (b.line[i].pos, b.line[(i + 1) % b.line.len()].pos);
        for x in c(p[0].min(q[0]))..=c(p[0].max(q[0])) {
            for z in c(p[2].min(q[2]))..=c(p[2].max(q[2])) {
                grid.entry((x, z)).or_default().push(i);
            }
        }
    }
    let mut out: Vec<(f32, f32)> = Vec::new();
    for i in 0..segs(a) {
        let (p, q) = (a.line[i].pos, a.line[(i + 1) % a.line.len()].pos);
        let mut near: Vec<usize> = Vec::new();
        for x in c(p[0].min(q[0]))..=c(p[0].max(q[0])) {
            for z in c(p[2].min(q[2]))..=c(p[2].max(q[2])) {
                near.extend(grid.get(&(x, z)).into_iter().flatten());
            }
        }
        near.sort();
        near.dedup();
        for j in near {
            let (r, t) = (b.line[j].pos, b.line[(j + 1) % b.line.len()].pos);
            let (d1, d2) = ([q[0] - p[0], q[2] - p[2]], [t[0] - r[0], t[2] - r[2]]);
            let den = d1[0] * d2[1] - d1[1] * d2[0];
            if den.abs() < 1e-9 {
                continue;
            }
            let w = [r[0] - p[0], r[2] - p[2]];
            let (u, k) = ((w[0] * d2[1] - w[1] * d2[0]) / den, (w[0] * d1[1] - w[1] * d1[0]) / den);
            // (a hair beyond the ends too: a crossing right at a station
            // must not fall between two pieces)
            let on = |t: f32| (-1e-3..=1.001).contains(&t);
            if !on(u) || !on(k) {
                continue;
            }
            if (v::lerp(p[1], q[1], u) - v::lerp(r[1], t[1], k)).abs() > OVER {
                continue;
            }
            let sa = a.line[i].s + u * v::dist(p, q);
            let sb = b.line[j].s + k * v::dist(r, t);
            if out.iter().all(|o| (o.0 - sa).abs() > 4.0) {
                out.push((sa, sb));
            }
        }
    }
    out
}

/// A rounded corner from `a` (leaving along `da`) to `b` (arriving from
/// `db`, the direction out of b): a quadratic arc with its outward side.
fn corner(a: V3, da: V3, b: V3, db: V3) -> Vec<(V3, V3)> {
    // the tangents' meeting point, or the middle when they hardly meet
    let den = da[0] * db[2] - da[2] * db[0];
    let w = v::sub(b, a);
    let mid = v::lerp3(a, b, 0.5);
    let c = if den.abs() > 0.05 {
        let t = (w[0] * db[2] - w[2] * db[0]) / den;
        let far = v::flat(a, b) * 2.0;
        if t > 0.0 && t < far { [a[0] + da[0] * t, mid[1], a[2] + da[2] * t] } else { mid }
    } else {
        mid
    };
    let n = ((v::flat(a, b) / 0.8).ceil() as usize).clamp(4, 24);
    let pts: Vec<V3> = (0..=n).map(|i| {
        let t = i as f32 / n as f32;
        let mut p = v::add(v::add(v::mul(a, (1.0 - t) * (1.0 - t)), v::mul(c, 2.0 * t * (1.0 - t))), v::mul(b, t * t));
        p[1] = v::lerp(a[1], b[1], v::smooth(0.0, 1.0, t));
        p
    }).collect();
    (0..=n).map(|i| {
        let d = v::norm(v::sub(pts[(i + 1).min(n)], pts[i.saturating_sub(1)]));
        // counter-clockwise from above: the outside is on the right
        (pts[i], v::mul(v::left_of(d), -1.0))
    }).collect()
}

/// The hardest bend up or down a road may have: at its speed limit a car gets
/// a quarter of its weight lighter or heavier there.
fn softest(r: &BuiltRoad) -> f32 {
    0.25 * 9.81 / (r.def.lanes.speed_kmh.clamp(40.0, 130.0) / 3.6).powi(2)
}

/// Takes the jolts out of a road: where it bends up or down harder than that
/// its height gives way, a little at a time. Its ends stay, and so do the
/// stations of `held` (they lie on another road) but for a few cm as long
/// as that can be. Returns by
/// how much each station went.
fn eased(r: &BuiltRoad, held: &[(usize, f32)]) -> Option<Vec<f32>> {
    const L: f32 = 4.0;
    if r.race || r.pit || r.length < 4.0 * L || r.def.shape_terrain == Some(0.0) {
        return None;
    }
    let most = softest(r) * L * L * 0.5;
    let n = r.line.len();
    // the stations `L` before and after each, with the share of the next one
    let find = |s: f32| -> (usize, usize, f32) {
        let s = if r.closed { s.rem_euclid(r.length) } else { s };
        let k = r.line.partition_point(|x| x.s <= s).clamp(1, n) - 1;
        let j = if k + 1 < n { k + 1 } else if r.closed { 0 } else { k };
        let to = if j > k { r.line[j].s } else { r.length };
        (k, j, if j == k { 0.0 } else { ((s - r.line[k].s) / (to - r.line[k].s).max(1e-3)).clamp(0.0, 1.0) })
    };
    let arms: Vec<Option<[(usize, usize, f32); 2]>> = r.line.iter().map(|x| (r.closed || (x.s > 0.05 && x.s < r.length - 0.05)).then(|| {
        let l = if r.closed { L } else { L.min(x.s).min(r.length - x.s) };
        // (next to an end over what is left)
        (l > 1.0).then(|| [find(x.s - l), find(x.s + l)])
    }).flatten()).collect();
    let was: Vec<f32> = r.line.iter().map(|x| x.pos[1]).collect();
    let mut room = vec![f32::INFINITY; n];
    held.iter().for_each(|h| room[h.0] = 0.12);
    let mut y = was.clone();
    let mut any = false;
    for turn in 0..900 {
        let mut worst = 0.0f32;
        let mut one = |k: usize, y: &mut Vec<f32>| {
            let Some([a, b]) = arms[k] else { return };
            let at = |q: (usize, usize, f32), y: &Vec<f32>| y[q.0] + (y[q.1] - y[q.0]) * q.2;
            let e = (at(a, y) + at(b, y)) * 0.5 - y[k];
            // (a real jump where the two cannot both be had: then the road
            // comes off the other one after all)
            let free = turn >= 250 && room[k] < 1e3;
            let over = e.abs() - if free { 1.7 * most } else { most };
            if free && over > 0.0 {
                room[k] += 0.02;
            }
            if over > 0.0 {
                worst = worst.max(over);
                y[k] = (y[k] + 0.7 * over * e.signum()).clamp(was[k] - room[k], was[k] + room[k]);
            }
        };
        if turn % 2 == 0 { (0..n).for_each(|k| one(k, &mut y)) } else { (0..n).rev().for_each(|k| one(k, &mut y)) }
        if worst < 0.25 * most {
            break;
        }
        any = true;
    }
    any.then(|| y.iter().zip(&was).map(|(a, b)| a - b).collect())
}

/// Everything about the roads of a project.
/// Roads that lie over each other's edge without being joined (a map's side
/// street beside a motorway) at two heights: a step of a metre in the
/// tarmac. The lesser road comes to the other's height there, and runs back
/// to its own over 20 m or more; roads joined to it go along.
fn level_beside(roads: &mut [BuiltRoad]) {
    let n = roads.len();
    let bx: Vec<[f32; 4]> = roads.iter().map(|r| r.line.iter().fold([f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY], |b, s| {
        let m = s.half + 14.0;
        [b[0].min(s.pos[0] - m), b[1].min(s.pos[2] - m), b[2].max(s.pos[0] + m), b[3].max(s.pos[2] + m)]
    })).collect();
    let near = |k: usize, p: V3| p[0] >= bx[k][0] && p[2] >= bx[k][1] && p[0] <= bx[k][2] && p[2] <= bx[k][3];
    // where an end of one road is on another at the same height: (road, its
    // end's station, the other, distance along it)
    let mut joined: Vec<(usize, usize, usize, f32)> = Vec::new();
    for a in (0..n).filter(|&a| !roads[a].closed && !roads[a].pit) {
        for i in [0, roads[a].line.len() - 1] {
            let p = roads[a].line[i].pos;
            for b in (0..n).filter(|&b| b != a && !roads[b].pit && near(b, p)) {
                let (s, u) = roads[b].nearest(p);
                let st = roads[b].at(s);
                if v::flat(st.pos, p) < st.half + 1.0 && (surface(&st, u.clamp(-st.half, st.half), roads[b].race)[1] - p[1]).abs() < 0.6 {
                    joined.push((a, i, b, s));
                }
            }
        }
    }
    // ... and where two run through each other: the lesser one comes along
    for a in 0..n {
        for b in a + 1..n {
            if roads[a].pit || roads[b].pit || bx[a][0] > bx[b][2] || bx[b][0] > bx[a][2] || bx[a][1] > bx[b][3] || bx[b][1] > bx[a][3] {
                continue;
            }
            for (sa, sb) in crossings(&roads[a], &roads[b]) {
                let less = (roads[a].race, roads[a].line[0].half) < (roads[b].race, roads[b].line[0].half);
                let (x, sx, y, sy) = if less { (a, sa, b, sb) } else { (b, sb, a, sa) };
                let k = roads[x].line.partition_point(|q| q.s < sx).min(roads[x].line.len() - 1);
                joined.push((x, k, y, sy));
            }
        }
    }
    let over: Vec<Vec<(f32, f32)>> = roads.iter().map(|r| r.bridges.clone()).collect();
    let bridged = |k: usize, s: f32| over[k].iter().any(|b| s > b.0 && s < b.1);
    // the bigger road stays
    let mut order: Vec<usize> = (0..n).filter(|&i| !roads[i].pit && roads[i].def.shape_terrain != Some(0.0)).collect();
    let size = |r: &BuiltRoad| (r.race, r.line[0].half);
    order.sort_by(|&a, &b| { let (x, y) = (size(&roads[a]), size(&roads[b])); y.0.cmp(&x.0).then(y.1.total_cmp(&x.1)).then(a.cmp(&b)) });
    let mut moved: Vec<Vec<f32>> = roads.iter().map(|r| vec![0.0; r.line.len()]).collect();
    // a change at some stations, run out along the road
    fn spread(r: &BuiltRoad, at: &[(usize, f32)], to: &mut [f32]) {
        for (k, m) in to.iter_mut().enumerate() {
            let (mut best, mut sum, mut tot) = (0.0f32, 0.0, 0.0);
            for &(i, dy) in at {
                let mut d = (r.line[i].s - r.line[k].s).abs();
                if r.closed {
                    d = d.min(r.length - d);
                }
                let w = 1.0 - v::smooth(1.0, (6.0 * dy.abs() / softest(r)).sqrt().max(dy.abs() * 16.0).clamp(20.0, 110.0), d);
                best = best.max(w);
                // (the nearest one counts most)
                let q = w / (0.04 + d * d);
                sum += q * dy;
                tot += q;
            }
            if tot > 0.0 {
                *m += best * sum / tot;
            }
        }
    }
    let mut any = false;
    for (k, &a) in order.iter().enumerate() {
        let mut at: Vec<(usize, f32)> = Vec::new();
        for &b in &order[..k] {
            if bx[a][0] > bx[b][2] || bx[b][0] > bx[a][2] || bx[a][1] > bx[b][3] || bx[b][1] > bx[a][3] {
                continue;
            }
            let met: Vec<V3> = joined.iter().filter(|j| (j.0, j.2) == (a, b) || (j.0, j.2) == (b, a)).map(|j| roads[j.0].line[j.1].pos).collect();
            // (two that part at a narrow angle, one up and one down: as long
            // as one lies on the other they are level)
            let mut fork: Vec<(usize, f32)> = Vec::new();
            for (i, st) in roads[a].line.iter().enumerate().filter(|(_, st)| near(b, st.pos)) {
                let (s, u) = roads[b].nearest(st.pos);
                let o = roads[b].at(s);
                let gap = v::flat(o.pos, st.pos) - o.half - st.half;
                if gap > 1.5 || bridged(a, st.s) || bridged(b, s) {
                    continue;
                }
                let dy = surface(&o, u.clamp(-o.half, o.half), roads[b].race)[1] - st.pos[1];
                if met.iter().any(|m| v::flat(*m, st.pos) < 30.0) {
                    // (not past the other one's end)
                    let past = !roads[b].closed && (s < 0.05 || s > roads[b].length - 0.05) && v::flat(o.pos, st.pos) > 0.5;
                    if gap < 0.3 && !past && dy.abs() < 2.0 * OVER && v::dot(o.fwd, st.fwd).abs() > 0.5 {
                        fork.push((i, dy));
                    }
                    continue;
                }
                if dy.abs() > 0.25 && dy.abs() < OVER {
                    at.push((i, dy));
                }
            }
            if fork.iter().any(|f| f.1.abs() > 0.15) {
                at.extend(fork);
            }
        }
        if !at.is_empty() {
            any = true;
            let mut m = vec![0.0; roads[a].line.len()];
            spread(&roads[a], &at, &mut m);
            // (the next roads look at the new heights)
            for (s, d) in roads[a].line.iter_mut().zip(&m) {
                s.pos[1] += d;
            }
            moved[a] = m;
        }
        // (before the lesser ones come to it)
        if let Some(e) = eased(&roads[a], &at) {
            any = true;
            for (k, d) in e.iter().enumerate() {
                roads[a].line[k].pos[1] += d;
                moved[a][k] += d;
            }
        }
    }
    if !any {
        return;
    }
    // the roads that were joined to those go along
    for _ in 0..3 {
        for &(a, i, b, s) in &joined {
            let r = &roads[b];
            let k = r.line.partition_point(|x| x.s < s).min(r.line.len() - 1);
            let dy = moved[b][k] - moved[a][i];
            if dy.abs() > 0.05 {
                let mut m = vec![0.0; roads[a].line.len()];
                spread(&roads[a], &[(i, dy)], &mut m);
                for (k, d) in m.iter().enumerate() {
                    roads[a].line[k].pos[1] += d;
                    moved[a][k] += d;
                }
            }
        }
    }
    // the slopes anew
    for (r, m) in roads.iter_mut().zip(&moved).filter(|x| x.1.iter().any(|d| *d != 0.0)) {
        let n = r.line.len();
        let y: Vec<(V3, f32)> = r.line.iter().map(|s| (s.pos, s.s)).collect();
        for k in 0..n {
            if m[k] == 0.0 {
                continue;
            }
            let (a, b) = if r.closed { ((k + n - 1) % n, (k + 1) % n) } else { (k.saturating_sub(1), (k + 1).min(n - 1)) };
            let run = v::flat(y[a].0, y[b].0).max(0.1);
            let f = r.line[k].fwd;
            let h = (f[0] * f[0] + f[2] * f[2]).sqrt().max(1e-6);
            r.line[k].fwd = v::norm([f[0] / h, (y[b].0[1] - y[a].0[1]) / run, f[2] / h]);
        }
    }
}

pub fn build(p: &Project) -> Roads {
    build_on(p, &|_, _, _| {})
}

/// `lay`: a road's line (which road, its stations, closed) brought to where
/// it is to lie, before anything is made of it.
pub fn build_on(p: &Project, lay: &dyn Fn(usize, &mut [Station], bool)) -> Roads {
    let mut out = Roads { left_hand: p.traffic.side == "left", ..Default::default() };
    for (index, r) in p.roads.iter().enumerate() {
        let knots: Vec<Knot> = r.nodes.iter().map(|n| Knot { pos: n.pos, width: if n.width > 0.5 { n.width } else { 7.0 }, bank: n.bank, tight: n.tight }).collect();
        let mut line = curve::stations(&knots, r.closed);
        lay(index, &mut line, r.closed && r.nodes.len() > 2);
        if line.len() < 2 {
            out.notes.push(format!("road {:?} has fewer than two nodes: left out", if r.name.is_empty() { &r.id } else { &r.name }));
            continue;
        }
        let closed = r.closed && r.nodes.len() > 2;
        let last = line[line.len() - 1];
        let length = last.s + if closed { v::dist(last.pos, line[0].pos) } else { 0.0 };
        let race = r.markings == "race" || r.preset.contains("race") || r.preset.contains("circuit");
        out.roads.push(BuiltRoad {
            bridges: marked(r, "bridge", &line, length), tunnels: marked(r, "tunnel", &line, length), index, id: r.id.clone(), def: r.clone(), line, closed, length, pieces: Vec::new(), paving: Paving::of(&r.surface), race, pit: r.preset == "pit_lane",
        });
    }
    level_beside(&mut out.roads);
    let find = |id: &str| out.roads.iter().position(|r| r.id == id);
    // ---- the joints: named, then found
    struct Raw {
        id: String,
        kind: String,
        pos: V3,
        /// (road, distance, arrives, half of a crossing)
        arms: Vec<(usize, f32, bool)>,
        through: Option<(usize, f32)>,
    }
    let mut raw: Vec<Raw> = Vec::new();
    let mut used: Vec<(usize, bool)> = Vec::new();
    // the road that runs past `pos` without ending there
    let runs = |roads: &[BuiltRoad], pos: V3, skip: &[usize]| -> Vec<(usize, f32)> {
        roads.iter().enumerate().filter(|(i, _)| !skip.contains(i)).filter_map(|(i, r)| {
            let (s, u) = r.nearest(pos);
            let st = r.at(s);
            (u.abs() < st.half + 1.0 && (st.pos[1] - pos[1]).abs() < OVER && (r.closed || (s > 4.0 && s < r.length - 4.0))).then_some((i, s))
        }).collect()
    };
    let mut both: Vec<(usize, usize)> = Vec::new();
    for j in &p.junctions {
        let mut arms = Vec::new();
        for (id, end) in &j.ends {
            let Some(i) = find(id) else { continue };
            let arrives = end == "end";
            if out.roads[i].closed || used.contains(&(i, arrives)) {
                continue;
            }
            used.push((i, arrives));
            arms.push((i, if arrives { out.roads[i].length } else { 0.0 }, arrives));
        }
        let pos = if let Some(a) = arms.first() { out.roads[a.0].at(a.1).pos } else { j.pos };
        let skip: Vec<usize> = arms.iter().map(|a| a.0).collect();
        let through = runs(&out.roads, pos, &skip);
        for t in through.iter().skip(1) {
            // a second road through the same place: it gives way
            arms.push((t.0, t.1, true));
            arms.push((t.0, t.1, false));
            both.push((through[0].0, t.0));
        }
        if arms.is_empty() {
            continue;
        }
        raw.push(Raw { id: j.id.clone(), kind: j.kind.clone(), pos, arms, through: through.first().copied() });
    }
    // ends that lie on another road, or on each other
    for i in 0..out.roads.len() {
        if out.roads[i].closed {
            continue;
        }
        for arrives in [false, true] {
            if used.contains(&(i, arrives)) {
                continue;
            }
            let s = if arrives { out.roads[i].length } else { 0.0 };
            let pos = out.roads[i].at(s).pos;
            if let Some(t) = runs(&out.roads, pos, &[i]).first() {
                used.push((i, arrives));
                raw.push(Raw { id: format!("t_{}_{}", out.roads[i].id, if arrives { "end" } else { "start" }), kind: "give_way".into(), pos, arms: vec![(i, s, arrives)], through: Some(*t) });
                continue;
            }
            let mut arms = vec![(i, s, arrives)];
            for k in i..out.roads.len() {
                for a2 in [false, true] {
                    if (k, a2) == (i, arrives) || out.roads[k].closed || used.contains(&(k, a2)) {
                        continue;
                    }
                    let s2 = if a2 { out.roads[k].length } else { 0.0 };
                    if v::dist(out.roads[k].at(s2).pos, pos) < 2.0 {
                        arms.push((k, s2, a2));
                    }
                }
            }
            if arms.len() > 1 {
                used.extend(arms.iter().map(|a| (a.0, a.2)));
                raw.push(Raw { id: format!("join_{}", out.roads[i].id), kind: "plain".into(), pos, arms, through: None });
            }
        }
    }
    // crossings nobody named
    for a in 0..out.roads.len() {
        for b in a + 1..out.roads.len() {
            for (sa, sb) in crossings(&out.roads[a], &out.roads[b]) {
                let pos = out.roads[a].at(sa).pos;
                if raw.iter().any(|r| v::flat(r.pos, pos) < 12.0) {
                    continue;
                }
                raw.push(Raw { id: format!("cross_{}_{}", out.roads[a].id, out.roads[b].id), kind: "give_way".into(), pos, arms: vec![(b, sb, true), (b, sb, false)], through: Some((a, sa)) });
            }
        }
    }
    // ---- cut back and round the corners
    let mut gaps: Vec<Vec<(f32, f32, usize, End)>> = vec![Vec::new(); out.roads.len()];
    for (ji, r) in raw.into_iter().enumerate() {
        let mut j = Joint { id: r.id, kind: r.kind, pos: r.pos, arms: Vec::new(), through: r.through, outlines: Vec::new(), corners: Vec::new(), open: Vec::new(), merges: false };
        match r.through {
            Some((t, _)) => mouths(&out.roads, &mut j, &r.arms, t),
            None => patch(&out.roads, &mut j, &r.arms),
        }
        for (a, orig) in j.arms.iter().zip(&r.arms) {
            // the piece of road that is not drawn: from the arm to the node
            let (lo, hi) = if a.arrives { (a.s, orig.1) } else { (orig.1, a.s) };
            let end = match j.through { Some((t, _)) if j.merges => End::Merge(t), Some(_) => End::Mouth(ji), None => End::Patch(ji) };
            gaps[a.road].push((lo, hi, ji, end));
        }
        out.joints.push(j);
    }
    // ---- the pieces between the gaps
    for (i, g) in gaps.iter_mut().enumerate() {
        let r = &out.roads[i];
        // gaps of one crossing touch: join them
        g.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut m: Vec<(f32, f32, usize, End)> = Vec::new();
        for x in g.iter() {
            match m.last_mut() {
                Some(l) if x.0 <= l.1 + 0.5 => {
                    l.1 = l.1.max(x.1);
                }
                _ => m.push(*x),
            }
        }
        let kind = |x: &(f32, f32, usize, End)| x.3;
        let mut pieces = Vec::new();
        if m.is_empty() {
            if r.closed {
                pieces.push(Piece { st: r.line.clone(), start: End::Loop, end: End::Loop });
            } else {
                pieces.extend(cut(r, 0.0, r.length, End::Free, End::Free));
            }
        } else if r.closed {
            for k in 0..m.len() {
                let (a, b) = (&m[k], &m[(k + 1) % m.len()]);
                let to = if k + 1 == m.len() { b.0 + r.length } else { b.0 };
                pieces.extend(cut(r, a.1, to, kind(a), kind(b)));
            }
        } else {
            let mut from = (0.0, End::Free);
            for x in &m {
                if x.0 > from.0 + 0.5 {
                    pieces.extend(cut(r, from.0, x.0, from.1, kind(x)));
                }
                from = (x.1, kind(x));
            }
            if from.0 < r.length - 0.5 {
                pieces.extend(cut(r, from.0, r.length, from.1, End::Free));
            }
        }
        out.roads[i].pieces = pieces;
    }
    out
}

/// Direction out of a joint along an arm's road.
fn outwards(r: &BuiltRoad, s: f32, arrives: bool) -> V3 {
    let f = r.at(s).fwd;
    let f = v::norm([f[0], 0.0, f[2]]);
    if arrives { v::mul(f, -1.0) } else { f }
}

/// The arm's edge points seen from the joint: (left, right) looking out.
fn edges(r: &BuiltRoad, s: f32, arrives: bool) -> (V3, V3) {
    let st = r.at(s);
    let (l, x) = (surface(&st, st.half, r.race), surface(&st, -st.half, r.race));
    if arrives { (x, l) } else { (l, x) }
}

/// Step back along a road from a joint.
fn back(r: &BuiltRoad, s: f32, arrives: bool, d: f32) -> f32 {
    let t = if arrives { s - d } else { s + d };
    if r.closed { t } else { t.clamp(0.0, r.length) }
}

/// Ends meeting each other: one paved area.
fn patch(roads: &[BuiltRoad], j: &mut Joint, arms: &[(usize, f32, bool)]) {
    // in order round the joint, counter-clockwise from above (left turns)
    let mut order: Vec<usize> = (0..arms.len()).collect();
    let dir: Vec<V3> = arms.iter().map(|a| outwards(&roads[a.0], back(&roads[a.0], a.1, a.2, 6.0), a.2)).collect();
    // heading grows to the left (towards +x from +z)
    order.sort_by(|&a, &b| v::yaw_of(dir[a]).total_cmp(&v::yaw_of(dir[b])));
    let n = order.len();
    let half = |k: usize| roads[arms[k].0].at(arms[k].1).half;
    // how far each road goes back: until its corners clear both neighbours
    let mut trim = vec![0f32; arms.len()];
    for k in 0..n {
        let (a, b) = (order[k], order[(k + 1) % n]);
        if a == b {
            continue;
        }
        let mut ang = (v::yaw_of(dir[b]) - v::yaw_of(dir[a])).rem_euclid(360.0).to_radians();
        if n == 2 && ang > std::f32::consts::PI {
            ang = std::f32::consts::TAU - ang;
        }
        let ang = ang.clamp(0.35, std::f32::consts::PI);
        // edges meet at (ha + hb cos) / sin of the angle, then the arc
        let meet = |ha: f32, hb: f32| if ang > 2.8 { 0.0 } else { ((hb + ha * ang.cos()) / ang.sin()).max(0.0) };
        let arc = if ang > 2.8 { 0.0 } else { CORNER / (ang / 2.0).tan() };
        trim[a] = trim[a].max(meet(half(a), half(b)) + arc);
        trim[b] = trim[b].max(meet(half(b), half(a)) + arc);
    }
    for (k, a) in arms.iter().enumerate() {
        let r = &roads[a.0];
        let t = trim[k].clamp(1.5, 30.0).min(r.length * 0.4);
        j.arms.push(Arm { road: a.0, s: back(r, a.1, a.2, t), arrives: a.2, at: a.1 });
    }
    // the outline: along each arm's end from right to left looking out, then
    // the corner to the next arm (round to the left)
    let mut outline: Vec<V3> = Vec::new();
    for k in 0..n {
        let (a, b) = (j.arms[order[k]], j.arms[order[(k + 1) % n]]);
        let (ra, rb) = (&roads[a.road], &roads[b.road]);
        let (la, xa) = edges(ra, a.s, a.arrives);
        let (_, xb) = edges(rb, b.s, b.arrives);
        let st = ra.at(a.s);
        for q in 0..=6 {
            let u = (q as f32 / 6.0 * 2.0 - 1.0) * st.half * if a.arrives { -1.0 } else { 1.0 };
            outline.push(surface(&st, u, ra.race));
        }
        let _ = xa;
        // from this arm's left edge inwards, round to the next one's right edge
        let c = corner(la, v::mul(outwards(ra, a.s, a.arrives), -1.0), xb, v::mul(outwards(rb, b.s, b.arrives), -1.0));
        outline.extend(c[1..c.len() - 1].iter().map(|x| x.0));
        j.corners.push(c);
    }
    j.outlines.push(outline);
}

/// How far a point lies outside a road's paved width.
pub fn beyond_edge(r: &BuiltRoad, p: V3) -> f32 {
    let (s, u) = r.nearest(p);
    u.abs() - r.at(s).half
}

/// Ends opening onto a road that runs through.
fn mouths(roads: &[BuiltRoad], j: &mut Joint, arms: &[(usize, f32, bool)], t: usize) {
    let through = &roads[t];
    for a in arms {
        let r = &roads[a.0];
        // where the road's centre leaves the through road's edge
        let mut d = 0.0;
        let beyond = |s: f32| -> (f32, f32) {
            let p = r.at(s).pos;
            let (ts, u) = through.nearest(p);
            (u.abs() - through.at(ts).half, u)
        };
        while d < 60.0 && beyond(back(r, a.1, a.2, d)).0 < 0.0 {
            d += 0.25;
        }
        let gate = back(r, a.1, a.2, d);
        let (_, side) = beyond(back(r, a.1, a.2, d + 1.0));
        let left = side > 0.0;
        let (ts, _) = through.nearest(r.at(gate).pos);
        let out_dir = outwards(r, gate, a.2);
        let along = v::norm([through.at(ts).fwd[0], 0.0, through.at(ts).fwd[2]]);
        // how square the road stands on the other one
        let cos = v::dot(out_dir, along).clamp(-0.94, 0.94);
        if cos.abs() > 0.82 {
            let outside = |d: f32| -> [f32; 2] {
                let q = back(r, a.1, a.2, d);
                let st = r.at(q);
                [st.half, -st.half].map(|u| beyond_edge(through, surface(&st, u, r.race)))
            };
            let far = r.length * if arms.len() > 1 { 0.5 } else { 0.45 };
            let first = |f: &dyn Fn([f32; 2]) -> bool| { let mut d = 0.0; while d < far && !f(outside(d)) { d += 0.5; } d };
            let d0 = first(&|o| o[0].max(o[1]) > 0.05);
            let d1 = first(&|o| o[0].min(o[1]) > 0.4);
            j.arms.push(Arm { road: a.0, s: back(r, a.1, a.2, (d0 - 0.5).max(0.0)), arrives: a.2, at: a.1 });
            j.merges = true;
            let on = |d: f32| through.nearest(r.at(back(r, a.1, a.2, d)).pos).0;
            let (x, y) = (on(d0), on(d1 + 1.0));
            j.open.push(if signed(y - x, through) >= 0.0 { (left, x, y) } else { (left, y, x) });
            continue;
        }
        let sin = (1.0 - cos * cos).sqrt();
        let h = r.at(gate).half;
        let reach = (h * cos.abs() / sin + CORNER).min(28.0).min((r.length * 0.4).max(2.0));
        let s = back(r, a.1, a.2, d + reach);
        j.arms.push(Arm { road: a.0, s, arrives: a.2, at: a.1 });
        // the open edge of the through road: the arm's edges run on to it,
        // then the arcs
        let foot = |p: V3| -> f32 {
            let (mut q, dd) = (p, v::mul(outwards(r, s, a.2), -1.0));
            for _ in 0..240 {
                let (ps, u) = through.nearest(q);
                if u.abs() <= through.at(ps).half {
                    return ps;
                }
                q = v::mad(q, dd, 0.25);
            }
            ts
        };
        let (el, er) = edges(r, s, a.2);
        let (fl, fr) = (foot(el), foot(er));
        let arc = |cosine: f32| CORNER * ((1.0 + cosine) / (1.0 - cosine).max(0.05)).sqrt().clamp(0.4, 2.2);
        // looking out of the joint with the through road's edge on the left
        // side: the arm's left edge lies on which side along the through road?
        let sign = if signed(fl - fr, through) >= 0.0 { 1.0 } else { -1.0 };
        let cl = v::dot(outwards(r, s, a.2), v::mul(along, sign));
        let (ol, or) = (fl + sign * arc(cl), fr - sign * arc(-cl));
        let half_at = |ps: f32| { let st = through.at(ps); if left { st.half } else { -st.half } };
        let edge = |ps: f32| through.point(ps, half_at(ps));
        let inward = v::mul(outwards(r, s, a.2), -1.0);
        // corners, counter-clockwise from above (the mouth lies to the left)
        let c1 = corner(el, inward, edge(ol), v::mul(along, -sign));
        let c2 = {
            let mut c = corner(er, inward, edge(or), v::mul(along, sign));
            c.reverse();
            c.iter().map(|x| (x.0, x.1)).collect::<Vec<_>>()
        };
        let st = r.at(s);
        let mut o: Vec<V3> = Vec::new();
        for q in 0..=6 {
            let u = (q as f32 / 6.0 * 2.0 - 1.0) * st.half * if a.2 { -1.0 } else { 1.0 };
            o.push(surface(&st, u, r.race));
        }
        o.extend(c1[1..].iter().map(|x| x.0));
        let m = ((signed(or - ol, through).abs() / 1.5).ceil() as usize).max(4);
        for q in 1..m {
            o.push(edge(ol + signed(or - ol, through) * q as f32 / m as f32));
        }
        o.extend(c2[..c2.len() - 1].iter().map(|x| x.0));
        j.outlines.push(o);
        let (lo, hi) = if signed(or - ol, through) >= 0.0 { (ol, or) } else { (or, ol) };
        j.open.push((left, lo, hi));
        // each corner looks away from the paved area
        for mut c in [c1, c2] {
            let (p, d) = c[c.len() / 2];
            if v::inside(j.outlines.last().unwrap(), p[0] + d[0] * 0.2, p[2] + d[2] * 0.2) {
                c.iter_mut().for_each(|x| x.1 = v::mul(x.1, -1.0));
            }
            j.corners.push(c);
        }
    }
}

/// A difference of distances along a road, the short way round a loop.
fn signed(d: f32, r: &BuiltRoad) -> f32 {
    signed_len(d, r.closed, r.length)
}

pub fn signed_len(d: f32, closed: bool, length: f32) -> f32 {
    if !closed {
        return d;
    }
    let d = d.rem_euclid(length);
    if d > length / 2.0 { d - length } else { d }
}

impl Roads {
    /// Is the through road's edge open (a mouth) at `s`?
    pub fn open(&self, road: usize, left: bool, s: f32) -> bool {
        self.joints.iter().filter(|j| j.through.map(|t| t.0) == Some(road)).any(|j| j.open.iter().any(|&(l, a, b)| {
            l == left && { let r = &self.roads[road]; let d = signed(s - a, r); d >= -0.01 && d <= signed(b - a, r) + 0.01 }
        }))
    }

    /// The way round from the racing line's road: its own loop, or the
    /// shortest way through the junctions back to its start (a layout that
    /// closes over several roads), or the open road alone.
    /// (road, runs with the road)
    pub fn route(&self, first: usize, closed: bool) -> Vec<(usize, bool)> {
        if self.roads[first].closed || !closed {
            return vec![(first, true)];
        }
        // from an end, which ends can one drive on from?
        let meets = |road: usize, arrives: bool| -> Vec<(usize, bool)> {
            self.joints.iter().filter(|j| j.arms.iter().any(|a| a.road == road && a.arrives == arrives)).flat_map(|j| {
                j.arms.iter().filter(move |a| !(a.road == road && a.arrives == arrives)).map(|a| (a.road, !a.arrives))
            }).collect()
        };
        // shortest way by length
        let mut best: FxHashMap<(usize, bool), f32> = FxHashMap::default();
        let mut open: Vec<(f32, Vec<(usize, bool)>)> = vec![(0.0, vec![(first, true)])];
        while let Some(k) = (0..open.len()).min_by(|&a, &b| open[a].0.total_cmp(&open[b].0)) {
            let (len, path) = open.swap_remove(k);
            let (road, with) = path[path.len() - 1];
            for next in meets(road, with) {
                if next == (first, true) && path.len() > 1 {
                    return path;
                }
                if path.iter().any(|p| p.0 == next.0) {
                    continue;
                }
                let l = len + self.roads[next.0].length;
                if best.get(&next).map_or(true, |b| l < *b) {
                    best.insert(next, l);
                    let mut p = path.clone();
                    p.push(next);
                    open.push((l, p));
                }
            }
        }
        vec![(first, true)]
    }
}

/// How the roads lie round a point.
#[derive(Clone, Copy, Debug)]
pub struct Near {
    /// index of the road, or None in a joint's paved area
    pub road: Option<usize>,
    /// metres outside the paved edge (negative = on it)
    pub out: f32,
    /// height of the road at its nearest edge (or of its surface inside)
    pub y: f32,
    /// distance along the road and metres left of its centre
    pub s: f32,
    pub u: f32,
}

struct Seg {
    road: usize,
    a: Station,
    b: Station,
    /// the piece ends here: beyond it is outside
    free: (bool, bool),
    /// that end is near: what lies beyond it is the last length's to tell
    /// (place, way out of the road)
    caps: [Option<(V3, V3)>; 2],
    /// its middle, height there, and how far the pavement reaches round it
    mid: V3,
    round: f32,
}

/// Finds the roads near a point quickly.
pub struct Index<'a> {
    pub roads: &'a Roads,
    segs: Vec<Seg>,
    /// of each: middle and how far it reaches round that
    mids: Vec<[f32; 4]>,
    runs: Vec<Run>,
    areas: Vec<Area>,
    grid: FxHashMap<(i32, i32), (Vec<u32>, Vec<u32>)>,
    pub reach: f32,
}

const CELL: f32 = 24.0;

/// The paved area of a joint.
struct Area {
    outline: Vec<V3>,
    /// the circle round it
    mid: [f32; 2],
    round: f32,
    /// its edges, four at a time: x and z of the first end, the way to the
    /// other, 1 / length squared, length, height of the first end, rise
    edges: Vec<[[f32; 4]; 8]>,
}

impl Area {
    fn new(outline: Vec<V3>) -> Area {
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for p in &outline {
            lo = [lo[0].min(p[0]), lo[1].min(p[2])];
            hi = [hi[0].max(p[0]), hi[1].max(p[2])];
        }
        let mid = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
        let round = outline.iter().map(|p| (p[0] - mid[0]).hypot(p[2] - mid[1])).fold(0.0, f32::max) + 0.01;
        let n = outline.len();
        let mut edges = vec![[[0.0f32; 4]; 8]; n.div_ceil(4)];
        // (the places left over lie far off and weigh nothing)
        edges.iter_mut().for_each(|e| (e[0], e[1]) = ([1e9; 4], [1e9; 4]));
        for i in 0..n {
            let (p, q) = (outline[i], outline[(i + 1) % n]);
            let (dx, dz) = (q[0] - p[0], q[2] - p[2]);
            let l = dx * dx + dz * dz;
            for (to, v) in edges[i / 4].iter_mut().zip([p[0], p[2], dx, dz, 1.0 / l.max(1e-9), l.sqrt(), p[1], q[1] - p[1]]) {
                to[i % 4] = v;
            }
        }
        Area { outline, mid, round, edges }
    }

    /// Metres to its edge (negative inside) and its height there; None when
    /// it is farther than `reach`.
    fn near(&self, x: f32, z: f32, reach: f32) -> Option<(f32, f32)> {
        let (mx, mz) = (x - self.mid[0], z - self.mid[1]);
        let away = mx * mx + mz * mz;
        if away > (reach + self.round).powi(2) {
            return None;
        }
        let (mut best, mut wy, mut ws) = ([f32::INFINITY; 4], [0.0f32; 4], [0.0f32; 4]);
        for [px, pz, dx, dz, inv, len, y, dy] in &self.edges {
            for k in 0..4 {
                let (ax, az) = (x - px[k], z - pz[k]);
                let t = (ax * dx[k] + az * dz[k]) * inv[k];
                let t = if t > 0.0 { t } else { 0.0 };
                let t = if t < 1.0 { t } else { 1.0 };
                let (ex, ez) = (ax - dx[k] * t, az - dz[k] * t);
                let d = ex * ex + ez * ez;
                best[k] = if d < best[k] { d } else { best[k] };
                let w = len[k] / (d + 0.05);
                wy[k] += w * (y[k] + dy[k] * t);
                ws[k] += w;
            }
        }
        let d = best.iter().fold(f32::INFINITY, |a, b| a.min(*b)).sqrt();
        let inside = away <= self.round * self.round && v::inside(&self.outline, x, z);
        if !inside && d > reach {
            return None;
        }
        Some((if inside { -d } else { d }, wy.iter().sum::<f32>() / ws.iter().sum::<f32>().max(1e-9)))
    }
}

/// Some pieces of one road behind each other. In a town hundreds of pieces
/// lie within reach of every place; most runs are ruled out as a whole.
struct Run {
    from: u32,
    to: u32,
    road: usize,
    /// the circle round all of them
    mid: [f32; 2],
    round: f32,
    /// the lowest and the highest middle
    y: [f32; 2],
}
const RUN: usize = 12;

impl<'a> Index<'a> {
    /// `reach`: how far from a road's edge it is still found.
    pub fn new(roads: &'a Roads, reach: f32) -> Index<'a> {
        Index::with(roads, reach, RUN)
    }

    fn with(roads: &'a Roads, reach: f32, run: usize) -> Index<'a> {
        let mut segs = Vec::new();
        for (ri, r) in roads.roads.iter().enumerate() {
            for p in &r.pieces {
                let n = p.st.len();
                let lp = p.start == End::Loop;
                for i in 0..if lp { n } else { n - 1 } {
                    let mut b = p.st[(i + 1) % n];
                    if i + 1 == n {
                        b.s = r.length;
                    }
                    let cap = |e: &Station, sg: f32, last: bool| (!lp && !last && v::flat(e.pos, b.pos).min(v::flat(e.pos, p.st[i].pos)) < e.half + 1.0).then(|| (e.pos, v::mul(v::norm([e.fwd[0], 0.0, e.fwd[2]]), sg)));
                    let caps = [cap(&p.st[0], -1.0, i == 0), cap(&p.st[n - 1], 1.0, i + 2 == n)];
                    segs.push(Seg { road: ri, a: p.st[i], b, free: (!lp && i == 0, !lp && i + 2 == n), caps, mid: v::lerp3(p.st[i].pos, b.pos, 0.5), round: 0.5 * v::flat(p.st[i].pos, b.pos) + p.st[i].half.max(b.half) });
                }
            }
        }
        let areas: Vec<Area> = roads.joints.iter().flat_map(|j| j.outlines.iter().cloned().map(Area::new)).collect();
        let mut grid: FxHashMap<(i32, i32), (Vec<u32>, Vec<u32>)> = FxHashMap::default();
        let c = |v: f32| (v / CELL).floor() as i32;
        let mids: Vec<[f32; 4]> = segs.iter().map(|s| [s.mid[0], s.mid[1], s.mid[2], s.round]).collect();
        let mut runs: Vec<Run> = Vec::new();
        let mut run_of: Vec<u32> = Vec::with_capacity(segs.len());
        let mut k = 0;
        while k < segs.len() {
            let n = segs[k..].iter().take(run).take_while(|s| s.road == segs[k].road).count();
            let m = &mids[k..k + n];
            let c = m[n / 2];
            runs.push(Run {
                from: k as u32, to: (k + n) as u32, road: segs[k].road, mid: [c[0], c[2]],
                round: m.iter().map(|q| (q[0] - c[0]).hypot(q[2] - c[2]) + q[3]).fold(0.0, f32::max) + 0.01,
                y: [m.iter().map(|q| q[1]).fold(f32::INFINITY, f32::min), m.iter().map(|q| q[1]).fold(f32::NEG_INFINITY, f32::max)],
            });
            run_of.extend((0..n).map(|_| runs.len() as u32 - 1));
            k += n;
        }
        for (k, s) in segs.iter().enumerate() {
            let k = run_of[k];
            let m = reach + s.a.half.max(s.b.half);
            for x in c(s.a.pos[0].min(s.b.pos[0]) - m)..=c(s.a.pos[0].max(s.b.pos[0]) + m) {
                for z in c(s.a.pos[2].min(s.b.pos[2]) - m)..=c(s.a.pos[2].max(s.b.pos[2]) + m) {
                    let l = &mut grid.entry((x, z)).or_default().0;
                    if l.last() != Some(&k) {
                        l.push(k);
                    }
                }
            }
        }
        for (k, a) in areas.iter().enumerate() {
            let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
            for p in &a.outline {
                lo = [lo[0].min(p[0]), lo[1].min(p[2])];
                hi = [hi[0].max(p[0]), hi[1].max(p[2])];
            }
            for x in c(lo[0] - reach)..=c(hi[0] + reach) {
                for z in c(lo[1] - reach)..=c(hi[1] + reach) {
                    grid.entry((x, z)).or_default().1.push(k as u32);
                }
            }
        }
        Index { roads, segs, mids, runs, areas, grid, reach }
    }

    /// Every road (nearest place of each) and paved area round (x, z).
    pub fn near(&self, x: f32, z: f32) -> Vec<Near> {
        let Some((ss, aa)) = self.grid.get(&((x / CELL).floor() as i32, (z / CELL).floor() as i32)) else { return Vec::new() };
        let mut out: Vec<Near> = Vec::new();
        // (a road's pieces follow each other: what is known of it lies at the
        // end of `out`)
        let (mut road, mut first) = (usize::MAX, 0);
        // is a circle round (dx, dz), `round` wide, no nearer than `than`?
        let beyond = |dx: f32, dz: f32, round: f32, than: f32| { let r = than + round; r < 0.0 || dx * dx + dz * dz > r * r };
        for &k in ss {
            let r = &self.runs[k as usize];
            if r.road != road {
                (road, first) = (r.road, out.len());
            }
            let (dx, dz) = (x - r.mid[0], z - r.mid[1]);
            if beyond(dx, dz, r.round, self.reach) || out[first..].iter().any(|o| beyond(dx, dz, r.round, o.out) && (o.y - r.y[0]).abs().max((o.y - r.y[1]).abs()) < OVER * 0.6) {
                continue;
            }
            for k in r.from as usize..r.to as usize {
                let m = &self.mids[k];
                let (dx, dz) = (x - m[0], z - m[2]);
                // no nearer than what is known of this road already
                if beyond(dx, dz, m[3], self.reach) || out[first..].iter().any(|o| beyond(dx, dz, m[3], o.out) && (o.y - m[1]).abs() < OVER * 0.6) {
                    continue;
                }
                let s = &self.segs[k];
                if s.caps.iter().flatten().any(|(e, f)| (x - e[0]) * f[0] + (z - e[2]) * f[2] > 0.0) {
                    continue;
                }
                let (d, t, u) = seg(&s.a, &s.b, x, z);
                let half = v::lerp(s.a.half, s.b.half, t);
                // before the first or past the last station of a piece the road
                // is over: distance to its end edge
                let past = (t <= 0.0 && s.free.0) || (t >= 1.0 && s.free.1);
                let (dist, uu) = if past {
                    let (e, f) = if t <= 0.0 { (&s.a, -1.0) } else { (&s.b, 1.0) };
                    let q = [x - e.pos[0], 0.0, z - e.pos[2]];
                    let lat = v::dot(q, e.left);
                    let lon = v::dot(q, v::norm([e.fwd[0], 0.0, e.fwd[2]])) * f;
                    let over = (lat.abs() - half).max(0.0);
                    ((over * over + lon.max(0.0).powi(2)).sqrt().max(0.0), lat)
                } else {
                    (d - half, u)
                };
                if dist > self.reach {
                    continue;
                }
                let st = Station { pos: v::lerp3(s.a.pos, s.b.pos, t), left: v::norm(v::lerp3(s.a.left, s.b.left, t)), half, bank: v::lerp(s.a.bank, s.b.bank, t), ..s.a };
                let y = surface(&st, uu.clamp(-half, half), self.roads.roads[s.road].race)[1];
                let at = s.a.s + (s.b.s - s.a.s) * t;
                let n = Near { road: Some(s.road), out: dist, y, s: at, u: uu };
                // one entry per road and height (a road over itself counts twice)
                match out[first..].iter_mut().find(|o| (o.y - n.y).abs() < OVER) {
                    Some(o) if n.out < o.out => *o = n,
                    Some(_) => {}
                    None => out.push(n),
                }
            }
        }
        for &k in aa {
            if let Some((out_, y)) = self.areas[k as usize].near(x, z, self.reach) {
                out.push(Near { road: None, out: out_, y, s: 0.0, u: 0.0 });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::project::{Junction, Node};

    /// The paved surface at (x, z), the one nearest to height `y`.
    fn paved(ix: &Index, x: f32, y: f32, z: f32) -> Option<Near> {
        ix.near(x, z).into_iter().filter(|n| n.out <= 0.0).min_by(|a, b| (a.y - y).abs().total_cmp(&(b.y - y).abs()))
    }

    fn road(id: &str, pts: &[[f32; 3]], width: f32) -> Road {
        Road { id: id.into(), nodes: pts.iter().map(|p| Node { pos: *p, width, ..Default::default() }).collect(), ..Default::default() }
    }

    /// A side street that ends over a motorway's edge, a metre higher, and
    /// the street that joins it there: both come down to it.
    #[test]
    fn roads_over_an_edge_meet_in_height() {
        let p = Project { roads: vec![
            road("side", &[[80.0, 1.0, 3.0], [30.0, 1.0, 1.0], [6.5, 1.0, 0.0]], 6.0),
            road("other", &[[6.5, 1.0, 0.0], [12.0, 1.0, 40.0], [14.0, 1.0, 120.0]], 6.0),
            road("main", &[[0.0, 0.0, -200.0], [0.0, 0.0, 0.0], [0.0, 0.0, 200.0]], 10.0),
            road("far", &[[60.0, 1.0, 40.0], [60.0, 1.0, 200.0]], 6.0),
        ], ..Default::default() };
        let r = build(&p);
        let y = |i: usize, s: f32| r.roads[i].at(s).pos[1];
        assert!(y(0, r.roads[0].length).abs() < 0.1 && y(1, 0.0).abs() < 0.1, "{} {}", y(0, r.roads[0].length), y(1, 0.0));
        assert!((y(0, 5.0) - 1.0).abs() < 0.02 && (y(1, r.roads[1].length) - 1.0).abs() < 0.02 && y(2, 200.0) == 0.0 && y(3, 10.0) == 1.0);
        // no kink steeper than one in ten
        for q in &r.roads {
            assert!(q.line.windows(2).all(|w| (w[1].pos[1] - w[0].pos[1]).abs() <= 0.11 * (w[1].s - w[0].s) + 1e-3), "{}", q.id);
        }
    }

    /// Two points of a road close together, one a metre higher: no jump at
    /// its speed, and the street that crosses it there stays level with it.
    #[test]
    fn a_road_has_no_jolt() {
        let mut p = Project { roads: vec![
            road("fast", &[[0.0, 0.0, -200.0], [0.0, 0.0, -6.0], [0.0, 1.2, 4.0], [0.0, 1.0, 60.0], [0.0, 0.0, 200.0]], 9.0),
            road("over", &[[-150.0, 1.0, 5.0], [0.0, 1.2, 4.0], [150.0, 1.0, 0.0]], 6.0),
        ], ..Default::default() };
        p.roads[0].lanes.speed_kmh = 90.0;
        p.roads[1].lanes.speed_kmh = 50.0;
        let r = build(&p);
        for q in &r.roads {
            let vv = (q.def.lanes.speed_kmh / 3.6).powi(2) / 9.81;
            for i in 3..(q.length as usize / 2 - 3) {
                let y = |d: f32| q.at(i as f32 * 2.0 + d).pos[1];
                let g = (y(-4.0) - 2.0 * y(0.0) + y(4.0)) / 16.0 * vv;
                assert!(g.abs() < 0.5, "{} at {}: {g:.2} g", q.id, i * 2);
            }
        }
        let c = crossings(&r.roads[0], &r.roads[1]);
        let (a, b) = (r.roads[0].at(c[0].0).pos[1], r.roads[1].at(c[0].1).pos[1]);
        assert!(c.len() == 1 && (a - b).abs() < 0.08, "{a} {b}");
        // (and its ends stay)
        assert!(r.roads[0].at(0.0).pos[1].abs() < 1e-3 && r.roads[0].at(400.0).pos[1].abs() < 0.02);
    }

    /// Two streets part at a narrow angle, one climbing and one falling: no
    /// step as long as one lies on the other.
    #[test]
    fn a_fork_has_no_step() {
        let at = |a: f32, d: f32, y: f32| [d * a.to_radians().sin(), y, d * a.to_radians().cos()];
        // (streets: at 80 km/h a fork like that would throw a car in the air)
        let mut p = Project { roads: vec![
            road("up", &[at(0.0, 0.0, 0.0), at(0.0, 40.0, 4.0), at(0.0, 120.0, 10.0)], 7.0),
            road("down", &[at(0.0, 0.0, 0.0), at(18.0, 40.0, -4.0), at(18.0, 120.0, -10.0)], 6.0),
            road("to", &[at(180.0, 100.0, 0.0), at(180.0, 50.0, 0.0), at(0.0, 0.0, 0.0)], 7.0),
        ], ..Default::default() };
        p.roads.iter_mut().for_each(|r| r.lanes.speed_kmh = 40.0);
        let r = build(&p);
        let (a, b) = (&r.roads[0], &r.roads[1]);
        let mut over = 0;
        for st in &b.line {
            let (s, u) = a.nearest(st.pos);
            let o = a.at(s);
            if v::flat(o.pos, st.pos) < o.half + st.half {
                let dy = surface(&o, u.clamp(-o.half, o.half), false)[1] - st.pos[1];
                assert!(dy.abs() < 0.2, "{dy} at {}", st.s);
                over += 1;
            }
        }
        assert!(over > 5, "{over}");
        // (the joint stays, the road goes back to its own height)
        assert!(b.at(0.0).pos[1].abs() < 0.05 && (b.at(b.length).pos[1] + 10.0).abs() < 0.05);
        let steep = b.line.windows(2).map(|w| ((w[1].pos[1] - w[0].pos[1]) / (w[1].s - w[0].s)).abs()).fold(0.0, f32::max);
        assert!(steep < 0.35, "{steep}");
    }

    /// Four edges at a time say what one after the other does.
    #[test]
    fn a_paved_area_from_all_sides() {
        let o: Vec<V3> = (0..23).map(|i| { let a = i as f32 * 0.2731; let r = 9.0 + 3.0 * (3.0 * a).sin(); [r * a.cos() + 40.0, 0.2 * a.sin(), r * a.sin() - 7.0] }).collect();
        let a = Area::new(o.clone());
        for k in 0..20_000u32 {
            let (x, z) = ((k % 200) as f32 - 60.0, (k / 200) as f32 * 1.9 - 95.0);
            let (mut bd, mut wy, mut ws) = (f32::INFINITY, 0.0, 0.0);
            for i in 0..o.len() {
                let (p, q) = (o[i], o[(i + 1) % o.len()]);
                let (dx, dz) = (q[0] - p[0], q[2] - p[2]);
                let t = (((x - p[0]) * dx + (z - p[2]) * dz) / (dx * dx + dz * dz).max(1e-9)).clamp(0.0, 1.0);
                let d = ((x - p[0] - dx * t).powi(2) + (z - p[2] - dz * t).powi(2)).sqrt();
                bd = bd.min(d);
                let w = (dx * dx + dz * dz).sqrt() / (d * d + 0.05);
                wy += w * v::lerp(p[1], q[1], t);
                ws += w;
            }
            let ins = v::inside(&o, x, z);
            match a.near(x, z, 75.0) {
                Some((d, y)) => assert!((d - if ins { -bd } else { bd }).abs() < 2e-3 && (y - wy / ws).abs() < 1e-4, "{x} {z}: {d} {bd} {y} {}", wy / ws),
                None => assert!(!ins && bd > 74.99, "{x} {z}: {bd}"),
            }
        }
    }

    /// Ruling out whole runs of pieces finds what asking each piece does.
    #[test]
    fn runs_find_what_single_pieces_do() {
        let mut l = Vec::new();
        for k in 0..14 {
            let (a, o) = (k as f32 * 0.9, k as f32 * 17.0 - 120.0);
            let pts: Vec<[f32; 3]> = (0..7).map(|i| { let t = i as f32 * 40.0 - 120.0; [t * a.cos() + o, 2.0 * (k % 5) as f32 + 0.03 * t, t * a.sin() + 12.0 * (t * 0.03 + a).sin()] }).collect();
            l.push(road(&format!("r{k}"), &pts, 5.0 + (k % 3) as f32));
        }
        // (a helix: one road over itself)
        l.push(road("up", &(0..24).map(|i| { let a = i as f32 * 0.55; [60.0 + 28.0 * a.cos(), i as f32 * 0.9, 28.0 * a.sin()] }).collect::<Vec<_>>(), 7.0));
        let r = build(&Project { roads: l, ..Default::default() });
        let (a, b) = (Index::with(&r, 75.0, 1), Index::new(&r, 75.0));
        let mut found = 0;
        for k in 0..30_000u32 {
            let (x, z) = ((k % 200) as f32 * 1.71 - 170.0, (k / 200) as f32 * 2.33 - 170.0);
            let (p, q) = (a.near(x, z), b.near(x, z));
            assert_eq!(format!("{p:?}"), format!("{q:?}"), "{x} {z}");
            found += p.len();
        }
        assert!(found > 100_000, "{found}");
    }

    /// Past a road's end its ground begins at once, all across.
    #[test]
    fn a_road_ends_where_it_ends() {
        let p = Project { roads: vec![road("a", &[[0.0, 0.0, -80.0], [10.0, 0.0, 0.0], [-20.0, 0.0, 90.0]], 7.0)], ..Default::default() };
        let r = build(&p);
        let ix = Index::new(&r, 30.0);
        let e = r.roads[0].at(r.roads[0].length);
        for u in [-3.0f32, -1.0, 0.0, 1.0, 3.0] {
            for w in [0.1f32, 0.5, 1.5, 3.0] {
                let q = v::mad(v::mad(e.pos, e.fwd, w), e.left, u);
                let n = ix.near(q[0], q[2]);
                assert!((n[0].out - w).abs() < 0.05, "{u} {w}: {}", n[0].out);
            }
        }
    }

    #[test]
    fn t_junction_opens_onto_the_through_road() {
        let p = Project {
            roads: vec![road("a", &[[0.0, 0.0, -100.0], [0.0, 0.0, 100.0]], 8.0), road("b", &[[80.0, 0.0, 0.0], [0.0, 0.0, 0.0]], 6.0)],
            junctions: vec![Junction { id: "j".into(), ends: vec![("b".into(), "end".into())], ..Default::default() }],
            ..Default::default()
        };
        let r = build(&p);
        assert_eq!(r.joints.len(), 1);
        let j = &r.joints[0];
        assert_eq!(j.through.unwrap().0, 0);
        // road a is whole, road b stops about a corner radius off its edge
        assert_eq!(r.roads[0].pieces.len(), 1);
        let e = r.roads[1].pieces[0].st.last().unwrap();
        assert!(e.pos[0] > 9.0 && e.pos[0] < 11.0, "{:?}", e.pos);
        assert_eq!(r.roads[1].pieces[0].end, End::Mouth(0));
        // the open edge: 6 m road + both corners, on the left (+x) side
        let (left, a, b) = j.open[0];
        assert!(left && (b - a) > 16.0 && (b - a) < 20.0, "{:?}", j.open);
        assert!(r.open(0, true, 100.0) && !r.open(0, false, 100.0) && !r.open(0, true, 50.0));
        // the mouth covers the ground between
        let ix = Index::new(&r, 20.0);
        assert!(paved(&ix, 7.0, 0.0, 0.0).is_some());
        assert!(paved(&ix, 7.0, 0.0, 12.0).is_none());
        // both corners look away from the mouth
        for c in &j.corners {
            assert!(c.iter().all(|(p, o)| ix.near(p[0] + o[0] * 0.5, p[2] + o[2] * 0.5).iter().all(|n| n.out > -0.05)), "{c:?}");
        }
    }

    #[test]
    fn a_slip_road_merges() {
        let mut p = Project {
            roads: vec![road("a", &[[0.0, 0.0, -200.0], [0.0, 0.0, 200.0]], 12.0), road("pit", &[[-3.0, 0.0, -150.0], [-5.0, 0.0, -110.0], [-15.0, 0.0, -50.0], [-15.0, 0.0, 50.0], [-5.0, 0.0, 110.0], [-3.0, 0.0, 150.0]], 5.0)],
            ..Default::default()
        };
        p.roads[1].preset = "pit_lane".into();
        let r = build(&p);
        assert_eq!(r.joints.len(), 2);
        assert!(r.joints.iter().all(|j| j.merges && j.outlines.is_empty()));
        let q = &r.roads[1].pieces;
        assert_eq!((q.len(), q[0].start, q[0].end), (1, End::Merge(0), End::Merge(0)));
        // it begins about where its outer edge leaves the track's (-6)
        let first = q[0].st[0].pos;
        assert!(first[2] > -135.0 && first[2] < -100.0, "{first:?}");
        assert!(r.open(0, false, 90.0) && !r.open(0, true, 90.0) && !r.open(0, false, 200.0));
    }

    #[test]
    fn four_ends_make_one_patch() {
        let p = Project {
            roads: vec![
                road("n", &[[0.0, 1.0, 100.0], [0.0, 1.0, 0.0]], 8.0), road("e", &[[100.0, 1.0, 0.0], [0.0, 1.0, 0.0]], 8.0),
                road("s", &[[0.0, 1.0, 0.0], [0.0, 1.0, -100.0]], 8.0), road("w", &[[0.0, 1.0, 0.0], [-100.0, 1.0, 0.0]], 8.0),
            ],
            junctions: vec![Junction { id: "j".into(), ends: vec![("n".into(), "end".into()), ("e".into(), "end".into()), ("s".into(), "start".into()), ("w".into(), "start".into())], ..Default::default() }],
            ..Default::default()
        };
        let r = build(&p);
        let j = &r.joints[0];
        assert!(j.through.is_none() && j.outlines.len() == 1 && j.corners.len() == 4);
        // cut back by half a road and the corner's radius
        for x in &r.roads {
            let near = x.pieces[0].st.iter().map(|s| (s.pos[0].powi(2) + s.pos[2].powi(2)).sqrt()).fold(f32::INFINITY, f32::min);
            assert!((near - 10.0).abs() < 0.8, "{near}");
        }
        let ix = Index::new(&r, 20.0);
        assert!((paved(&ix, 3.0, 1.0, 3.0).unwrap().y - 1.0).abs() < 0.15);
        assert!(paved(&ix, 9.0, 1.0, 9.0).is_none());
        // the outline runs counter-clockwise from above (area > 0 in x-z
        // with z up the page and x to the left: left turns)
        let o = &j.outlines[0];
        let area: f32 = (0..o.len()).map(|i| { let (a, b) = (o[i], o[(i + 1) % o.len()]); a[2] * b[0] - a[0] * b[2] }).sum();
        assert!(area > 0.0);
    }

    #[test]
    fn crossing_without_a_junction_and_a_bridge() {
        let mut p = Project { roads: vec![road("a", &[[0.0, 0.0, -100.0], [0.0, 0.0, 100.0]], 8.0), road("b", &[[80.0, 0.0, 0.0], [-80.0, 0.0, 0.0]], 6.0)], ..Default::default() };
        let r = build(&p);
        assert_eq!((r.joints.len(), r.roads[0].pieces.len(), r.roads[1].pieces.len()), (1, 1, 2));
        p.roads[1].nodes.iter_mut().for_each(|n| n.pos[1] = 6.0);
        let r = build(&p);
        assert_eq!((r.joints.len(), r.roads[1].pieces.len()), (0, 1));
    }

    #[test]
    fn a_place_beside_the_road_reads_back() {
        let p = Project { roads: vec![road("a", &[[0.0, 0.0, 0.0], [0.0, 0.0, 100.0]], 8.0)], ..Default::default() };
        let r = build(&p);
        let a = &r.roads[0];
        let q = a.point(50.0, 2.0);
        assert!((q[0] - 2.0).abs() < 1e-3 && (q[2] - 50.0).abs() < 1e-3);
        let (s, u) = a.nearest([-3.0, 0.0, 20.0]);
        assert!((s - 20.0).abs() < 0.01 && (u + 3.0).abs() < 0.01);
    }

    #[test]
    fn a_loop_over_several_roads() {
        let p = Project {
            roads: vec![road("a", &[[0.0, 0.0, 0.0], [0.0, 0.0, 200.0]], 8.0), road("b", &[[0.0, 0.0, 200.0], [100.0, 0.0, 100.0], [0.0, 0.0, 0.0]], 8.0)],
            junctions: vec![
                Junction { id: "1".into(), ends: vec![("a".into(), "end".into()), ("b".into(), "start".into())], ..Default::default() },
                Junction { id: "2".into(), ends: vec![("b".into(), "end".into()), ("a".into(), "start".into())], ..Default::default() },
            ],
            ..Default::default()
        };
        let r = build(&p);
        assert_eq!(r.route(0, true), vec![(0, true), (1, true)]);
        assert_eq!(r.route(0, false), vec![(0, true)]);
    }

    /// How the roads of a map drive at their own limits: ACECONV_RIDE_OF=<dir>.
    #[test]
    #[ignore]
    fn ride_of() {
        let p = Project::read(std::path::Path::new(&std::env::var("ACECONV_RIDE_OF").unwrap())).unwrap();
        let rs = build(&p);
        let mut up: Vec<(f32, String)> = Vec::new();
        let (mut side, mut kink, mut long) = (Vec::new(), Vec::new(), 0.0);
        for r in rs.roads.iter().filter(|r| !r.race && !r.pit && r.length > 30.0) {
            let vv = (r.def.lanes.speed_kmh.clamp(30.0, 130.0) / 3.6).powi(2) / 9.81;
            let n = ((r.length - 12.0) / 2.0) as usize;
            long += r.length;
            for i in 0..n {
                let s = 6.0 + i as f32 * 2.0;
                let (a, b, c) = (r.at(s - 4.0), r.at(s), r.at(s + 4.0));
                let g = (a.pos[1] - 2.0 * b.pos[1] + c.pos[1]) / 16.0 * vv;
                let say = || format!("{} {:?} s {s:.0} of {:.0} at {:.0},{:.0} {:.0} km/h", r.id, r.def.name, r.length, b.pos[0], b.pos[2], r.def.lanes.speed_kmh);
                up.push((g, say()));
                side.push((b.curv.abs() * vv, say()));
                // the curve tightens this fast (1/m over 4 m)
                kink.push(((r.at(s + 2.0).curv - r.at(s - 2.0).curv).abs(), say()));
            }
        }
        let n = up.len().max(1) as f32;
        let share = |l: &[(f32, String)], f: &dyn Fn(f32) -> bool| l.iter().filter(|x| f(x.0)).count() as f32 / n * 100.0;
        println!("  {:.1} km; light over 0.35 g {:.2} %, over 0.7 g {:.2} %; pressed over 0.5 g {:.2} %; side over 0.6 g {:.2} %, over 1 g {:.2} %; kinks over 0.03 {:.2} %", long / 1000.0,
            share(&up, &|g| g < -0.35), share(&up, &|g| g < -0.7), share(&up, &|g| g > 0.5), share(&side, &|g| g > 0.6), share(&side, &|g| g > 1.0), share(&kink, &|g| g > 0.03));
        up.sort_by(|a, b| a.0.total_cmp(&b.0));
        kink.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut seen = std::collections::BTreeSet::new();
        for (g, t) in up.iter().filter(|x| seen.insert(x.1.split(' ').next().unwrap().to_string())).take(8) { println!("  light {g:.2} g {t}"); }
        let mut seen = std::collections::BTreeSet::new();
        for (g, t) in kink.iter().filter(|x| seen.insert(x.1.split(' ').next().unwrap().to_string())).take(5) { println!("  kink {g:.3} {t}"); }
    }
}
