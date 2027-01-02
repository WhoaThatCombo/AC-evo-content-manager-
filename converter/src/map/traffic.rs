//! Traffic for a map: roads and crossings -> the road actors, crossing
//! actors and `traffic.roadcache` the game's free roam traffic drives on.
//!
//! What the game needs (docs/FORMATS.md, "Free roam traffic"):
//! - every road is a Spline entity (f50.f108): Bezier nodes, a road marker
//!   with the lane widths of each side, f31 {f1 flow, f2 no_spawn}. Traffic
//!   keeps to the strips 1..5 (inner turn, lanes 1..3, outer turn) that are
//!   at least [`MIN_LANE`] wide. "Two way" always means: the right side
//!   drives start -> end, the left side end -> start;
//! - every crossing is an Intersection entity (f50.f136) whose
//!   `ai_connections` (f4) name each allowed movement, lane end to lane start;
//! - the server takes the lanes and the paths through the crossings only
//!   from `traffic.roadcache`: without it there is no traffic.
//!
//! Ours:
//! - left-hand traffic: the format has no switch for it, so a two-way road
//!   becomes two one-way roads on the same line, one per direction;
//! - one-way roads: the spline runs along the left edge of the lanes, so an odd
//!   number of lanes still sits in the middle of the road;
//! - one lane each way, the outer one, however many the road has. With
//!   several the game's drivers plan to change lanes before an exit, and its
//!   code for that (0.10.2) reads past the end of their path: an exception in
//!   the traffic's thread every minute or two, up to nine in one session in a
//!   city, each of which breaks off that step for every car;
//! - no dead ends: where a two-way road stops, a small loop turns the cars
//!   round. (Stock lets cars stop there with their hazard lights on until
//!   they are removed.) A loop, not a movement from a road onto itself:
//!   stock has none of those in its 2,000 crossings.
//! - the format has no give way, stop, traffic light or speed limit data
//!   (the game works out who goes first by itself), so a crossing's kind
//!   only matters for `roundabout`, which gets a ring of its own.

use crate::car::physics::align::{add, cross, dot, len, sub};
use crate::io::pb::{Msg, Val};
use crate::track::ids::Ids;
use crate::track::scene::{transform, v3, Entity};

type P = [f64; 3];

/// Narrower strips carry no traffic (server exe; every one of Eifel's 1,328
/// cached lanes follows from it).
pub const MIN_LANE: f64 = 2.5;
const MAX_LANE: f64 = 3.75;
/// kept free along the road's edges when there is room
const EDGE: f64 = 0.3;
/// a road both ways needs this much width per lane (cars are 1.8..2.1 m wide)
const TIGHT_LANE: f64 = 2.25;
/// lanes per side the format has without the turn lanes
const MAX_SIDE: u32 = 3;
/// point spacing, m (stock: lanes 0.5..1, crossing paths 0.05..0.1; the
/// crossing paths are ours: fewer points in the game's fixed pool)
const LANE_STEP: f64 = 0.7;
const PATH_STEP: f64 = 0.2;
/// longer roads are cut, so the game finds them by their box
const MAX_PIECE: f64 = 1500.0;
/// drive through, never appear
const NO_SPAWN: f64 = 40.0;
/// how far the road actor's curve may leave the road's centre
const FIT: f64 = 0.04;
pub const CACHE: &str = "traffic.roadcache";
/// Every road and crossing we write starts with this (so they can be taken
/// out again).
pub const PREFIX: &str = "traffic_";

/// One point of a road's centre line.
#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub pos: [f32; 3],
    /// half the road's width
    pub half: f32,
    /// radians, left edge up
    pub bank: f32,
}

#[derive(Clone, Debug)]
pub struct Road {
    pub id: String,
    /// the finished centre line, a point every few metres
    pub line: Vec<Point>,
    pub closed: bool,
    /// lanes start -> end and end -> start
    pub forward: u32,
    pub back: u32,
    /// kept for later: the game has one speed for one-lane roads and one for
    /// wider ones, and no field for a road's own
    pub speed_kmh: f32,
    /// false: on the map, but no traffic
    pub traffic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    Start,
    End,
    /// a crossing somewhere along the road (m from its start)
    Along(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Rule {
    #[default]
    Plain,
    GiveWay,
    Stop,
    Lights,
    Roundabout,
}

impl Rule {
    pub fn of(s: &str) -> Rule {
        match s {
            "give_way" => Rule::GiveWay,
            "stop" => Rule::Stop,
            "lights" => Rule::Lights,
            "roundabout" => Rule::Roundabout,
            _ => Rule::Plain,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Junction {
    pub id: String,
    pub pos: [f32; 3],
    pub ends: Vec<(String, At)>,
    pub rule: Rule,
    /// roundabouts: from the middle to the middle of the ring's lane
    pub radius: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Side {
    #[default]
    Right,
    Left,
}

#[derive(Clone, Debug, Default)]
pub struct Input {
    /// the track's folder name
    pub track: String,
    pub roads: Vec<Road>,
    pub junctions: Vec<Junction>,
    pub side: Side,
    /// 1 = as the game has it
    pub density: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub roads: usize,
    pub lanes: usize,
    pub lane_km: f64,
    pub crossings: usize,
    pub movements: usize,
    pub loops: usize,
    /// lanes that end with nowhere to go
    pub dead_ends: usize,
}

#[derive(Default)]
pub struct Output {
    /// for the MAIN scene. Not a container: there the game mixes the
    /// container's id into theirs, and the cache would name nobody
    pub entities: Vec<(u64, Entity)>,
    /// (path in the track folder, bytes); the server needs them as well
    pub files: Vec<(String, Vec<u8>)>,
    /// command line options of the dedicated server that give `density`
    pub server_flags: Vec<String>,
    pub stats: Stats,
    /// for the map maker
    pub notes: Vec<String>,
}

// ---------------------------------------------------------------- vectors

fn mul(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn unit(a: P) -> P {
    let l = len(a);
    if l > 1e-9 { mul(a, 1.0 / l) } else { [0.0, 0.0, 1.0] }
}
fn flat(a: P) -> P {
    unit([a[0], 0.0, a[2]])
}
fn mix(a: P, b: P, t: f64) -> P {
    add(a, mul(sub(b, a), t))
}
/// Right of travel, level (looking along +z, right is -x).
fn right_of(f: P) -> P {
    flat([-f[2], 0.0, f[0]])
}
fn f3(a: P) -> [f32; 3] {
    a.map(|x| x as f32)
}
fn dist_xz(a: P, b: P) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Direction at point `i` of a line, from points at least 0.8 m to either
/// side (two points next to each other say little).
fn direction(p: &[P], s: &[f64], i: usize) -> P {
    let mut a = i;
    while a > 0 && s[i] - s[a] < 0.8 {
        a -= 1;
    }
    let mut b = i;
    while b + 1 < p.len() && s[b] - s[i] < 0.8 {
        b += 1;
    }
    let (u, v) = (sub(p[i], p[a]), sub(p[b], p[i]));
    let (lu, lv) = (len(u), len(v));
    if lu < 1e-6 || lv < 1e-6 {
        // at an end: carry the bend of the first metres on to it
        let (near, dir) = if lu < 1e-6 { (b, 1.0) } else { (a, -1.0) };
        let mut c = near;
        while c > 0 && c + 1 < p.len() && (s[c] - s[near]).abs() < 0.8 {
            c = if dir > 0.0 { c + 1 } else { c - 1 };
        }
        let one = mul(sub(p[near], p[i]), dir);
        let two = mul(sub(p[c], p[near]), dir);
        if len(two) < 1e-6 {
            return unit(one);
        }
        let (l1, l2) = (len(one), len(two));
        let turn = sub(unit(two), unit(one));
        return unit(sub(unit(one), mul(turn, l1 / (l1 + l2))));
    }
    // the circle through the three points
    unit(add(mul(u, lv / lu), mul(v, lu / lv)))
}

// ------------------------------------------------------------ centre lines

#[derive(Clone, Copy, Debug)]
struct C {
    p: P,
    half: f64,
    bank: f64,
}

fn mix_c(a: &C, b: &C, t: f64) -> C {
    C { p: mix(a.p, b.p, t), half: a.half + (b.half - a.half) * t, bank: a.bank + (b.bank - a.bank) * t }
}

/// A piece of road with its running length.
#[derive(Clone, Debug, Default)]
struct Path {
    c: Vec<C>,
    s: Vec<f64>,
}

impl Path {
    fn new(c: Vec<C>) -> Path {
        let mut s = Vec::with_capacity(c.len());
        let mut acc = 0.0;
        for (i, x) in c.iter().enumerate() {
            if i > 0 {
                acc += len(sub(x.p, c[i - 1].p));
            }
            s.push(acc);
        }
        Path { c, s }
    }
    fn len(&self) -> f64 {
        self.s.last().copied().unwrap_or(0.0)
    }
    fn at(&self, d: f64) -> C {
        let n = self.c.len();
        let d = d.clamp(0.0, self.len());
        let i = self.s.partition_point(|x| *x <= d).clamp(1, n - 1) - 1;
        let l = self.s[i + 1] - self.s[i];
        mix_c(&self.c[i], &self.c[i + 1], if l > 1e-9 { (d - self.s[i]) / l } else { 0.0 })
    }
    fn slice(&self, a: f64, b: f64) -> Path {
        let mut c = vec![self.at(a)];
        // (a point right beside the cut would only make a kink)
        let gap = ((b - a) * 0.1).min(0.5);
        c.extend((0..self.c.len()).filter(|&i| self.s[i] > a + gap && self.s[i] < b - gap).map(|i| self.c[i]));
        c.push(self.at(b));
        Path::new(c)
    }
}

/// A part of a road between two crossings.
struct Piece {
    road: usize,
    name: String,
    path: Path,
    /// the crossing at its start and at its end
    node: [Option<usize>; 2],
}

struct Node {
    name: String,
    pos: P,
    /// (piece, at the piece's start)
    ends: Vec<(usize, bool)>,
    /// two halves of one road: straight on, nothing to cross
    link: bool,
}

// ------------------------------------------------------- roads -> actors

#[derive(Clone, Copy, Debug)]
struct Knot {
    p: P,
    prev: P,
    next: P,
    /// lane width
    w: f64,
    bank: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Flow {
    TwoWay = 0,
    Forward = 1,
    Backward = 2,
    Closed = 3,
}

struct Actor {
    id: u64,
    name: String,
    knots: Vec<Knot>,
    /// lanes on the right and on the left of the spline
    n: [u32; 2],
    flow: Flow,
    no_spawn: bool,
}

struct Lane {
    actor: usize,
    left: bool,
    /// 2, 3, 4 = lanes 1..3
    strip: u32,
    /// drives the way the spline runs
    along: bool,
    /// in spline order
    pts: Vec<P>,
    up: Vec<P>,
}

fn smooth(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

fn bezier(a: &Knot, b: &Knot, t: f64) -> (P, P) {
    let (p0, p1, p2, p3) = (a.p, add(a.p, a.next), add(b.p, b.prev), b.p);
    let u = 1.0 - t;
    let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    let p = [0, 1, 2].map(|i| k[0] * p0[i] + k[1] * p1[i] + k[2] * p2[i] + k[3] * p3[i]);
    let d = [0, 1, 2].map(|i| 3.0 * u * u * (p1[i] - p0[i]) + 6.0 * u * t * (p2[i] - p1[i]) + 3.0 * t * t * (p3[i] - p2[i]));
    (p, if len(d) > 1e-9 { unit(d) } else { unit(sub(p3, p0)) })
}

/// Bezier nodes through a dense line, as few as keep within [`FIT`].
fn fit(q: &[(P, f64, f64)]) -> Vec<Knot> {
    let n = q.len();
    let mut s = vec![0.0; n];
    for i in 1..n {
        s[i] = s[i - 1] + len(sub(q[i].0, q[i - 1].0));
    }
    let line: Vec<P> = q.iter().map(|x| x.0).collect();
    let tan: Vec<P> = (0..n).map(|i| direction(&line, &s, i)).collect();
    let tangent = |i: usize| tan[i];
    let pair = |i: usize, j: usize| {
        let h = (s[j] - s[i]) / 3.0;
        let (ti, tj) = (tangent(i), tangent(j));
        (Knot { p: q[i].0, prev: mul(ti, -h), next: mul(ti, h), w: q[i].1, bank: q[i].2 },
         Knot { p: q[j].0, prev: mul(tj, -h), next: mul(tj, h), w: q[j].1, bank: q[j].2 })
    };
    let good = |i: usize, j: usize| {
        if j - i < 2 {
            return true;
        }
        if s[j] - s[i] > 60.0 || dot(tangent(i), tangent(j)) < 0.9 {
            return false;
        }
        let (a, b) = pair(i, j);
        let samples: Vec<P> = (0..=24).map(|k| bezier(&a, &b, k as f64 / 24.0).0).collect();
        (i + 1..j).all(|k| {
            let t = (s[k] - s[i]) / (s[j] - s[i]);
            let e = smooth(t);
            // the widths and the bank follow the game's smooth steps
            (q[i].1 + (q[j].1 - q[i].1) * e - q[k].1).abs() < 0.05
                && (q[i].2 + (q[j].2 - q[i].2) * e - q[k].2).abs() < 0.012
                && samples.windows(2).any(|w| {
                    let d = sub(w[1], w[0]);
                    let u = (dot(sub(q[k].0, w[0]), d) / dot(d, d).max(1e-12)).clamp(0.0, 1.0);
                    len(sub(q[k].0, mix(w[0], w[1], u))) < FIT
                })
        })
    };
    let mut keep = vec![0];
    let mut todo = vec![(0, n - 1)];
    while let Some((i, j)) = todo.pop() {
        if good(i, j) {
            keep.push(j);
        } else {
            // halfway by length
            let m = s.partition_point(|x| *x < (s[i] + s[j]) * 0.5).clamp(i + 1, j - 1);
            todo.push((m, j));
            todo.push((i, m));
        }
    }
    let mut out: Vec<Knot> = Vec::new();
    for w in keep.windows(2) {
        let (a, b) = pair(w[0], w[1]);
        match out.last_mut() {
            Some(l) => l.next = a.next,
            None => out.push(a),
        }
        out.push(b);
    }
    out
}

/// The game's lane line: the Bezier, moved sideways to the middle of the
/// strip, with the bank (Eifel's cached lanes come out within 2 mm).
fn lane_points(a: &Actor, left: bool, strip: u32) -> (Vec<P>, Vec<P>) {
    let k = &a.knots;
    let side = if left { -1.0 } else { 1.0 };
    let (mut pts, mut up): (Vec<P>, Vec<P>) = (Vec::new(), Vec::new());
    for i in 0..k.len() - 1 {
        let steps = (len(sub(k[i + 1].p, k[i].p)) * 3.0).ceil().max(3.0) as usize;
        for j in usize::from(i > 0)..=steps {
            let t = j as f64 / steps as f64;
            let (p, d) = bezier(&k[i], &k[i + 1], t);
            let e = smooth(t);
            let w = k[i].w + (k[i + 1].w - k[i].w) * e;
            let tan = (k[i].bank + (k[i + 1].bank - k[i].bank) * e).tan();
            let off = side * w * (strip as f64 - 2.0 + 0.5);
            let r = right_of(d);
            pts.push([p[0] + r[0] * off, p[1] - off * tan, p[2] + r[2] * off]);
            up.push(unit(cross([r[0], -tan, r[2]], d)));
        }
    }
    (pts, up)
}

/// Even steps along a line; the last point stays.
fn resample(pts: &[P], up: &[P], step: f64) -> Vec<(f64, P, P)> {
    let mut s = vec![0.0; pts.len()];
    for i in 1..pts.len() {
        s[i] = s[i - 1] + len(sub(pts[i], pts[i - 1]));
    }
    let total = s[pts.len() - 1];
    let n = ((total / step).ceil() as usize).max(2);
    (0..=n).map(|k| {
        let d = total * k as f64 / n as f64;
        let i = s.partition_point(|x| *x <= d).clamp(1, pts.len() - 1) - 1;
        let l = s[i + 1] - s[i];
        let t = if l > 1e-12 { ((d - s[i]) / l).min(1.0) } else { 0.0 };
        (d, mix(pts[i], pts[i + 1], t), mix(up[i], up[i + 1], t))
    }).collect()
}

/// RoadChainData {f1 packed points: s, position, up, forward as f32}.
fn chain(pts: &[P], up: &[P], step: f64) -> Msg {
    let q = resample(pts, up, step);
    let mut b: Vec<u8> = Vec::with_capacity(q.len() * 40);
    for i in 0..q.len() {
        let f = unit(sub(q[(i + 1).min(q.len() - 1)].1, q[i.saturating_sub(1)].1));
        let u = unit(sub(q[i].2, mul(f, dot(q[i].2, f))));
        for x in std::iter::once(q[i].0).chain(q[i].1).chain(u).chain(f) {
            b.extend((x as f32).to_le_bytes());
        }
    }
    let mut m = Msg::default();
    m.push(1, Val::Bytes(b));
    m
}

// ------------------------------------------------------------- messages

fn widths(n: u32, w: f64) -> Msg {
    let mut m = Msg::default();
    for k in 0..n {
        m.set_f32(3 + k, w as f32);
    }
    m
}

fn road_entity(a: &Actor, lanes: &[&Lane]) -> Entity {
    let o = a.knots[0].p;
    let same = a.knots.iter().all(|k| (k.w - a.knots[0].w).abs() < 1e-6 && (k.bank - a.knots[0].bank).abs() < 1e-6);
    let mut data = Msg::default();
    for (i, k) in a.knots.iter().enumerate() {
        let mut n = Msg::default();
        n.push(1, Val::Msg(transform(f3(sub(k.p, o)), [0.0; 3], [1.0; 3])));
        // f4 = 1, "Constant", on every stock road
        n.set_varint(4, 1);
        n.push(10, Val::Msg(v3(f3(k.prev))));
        n.push(11, Val::Msg(v3(f3(k.next))));
        if !same || i == 0 || i + 1 == a.knots.len() {
            let mut w = Msg::default();
            w.push(1, Val::Msg(widths(a.n[0], k.w)));
            w.push(2, Val::Msg(widths(a.n[1], k.w)));
            let mut r = Msg::default();
            if k.bank.abs() > 1e-4 {
                r.set_f32(1, k.bank.to_degrees() as f32);
            }
            r.push(70, Val::Msg(w));
            // tarmac: a one-lane dirt road is closed to traffic whatever
            // the rest says
            r.set_varint(75, 2);
            let mut m = Msg::default();
            m.push(100, Val::Msg(r));
            n.push(12, Val::Msg(m));
        }
        data.push(3, Val::Msg(n));
    }
    let mut dbg = Msg::default();
    dbg.set_f32(1, 0.5);
    dbg.set_varint(2, 10);
    dbg.set_varint(3, 3);
    let mut s = Msg::default();
    s.push(1, Val::Msg(data));
    s.push(30, Val::Msg(dbg));
    let mut t = Msg::default();
    if a.flow != Flow::TwoWay {
        t.set_varint(1, a.flow as u64);
    }
    if a.no_spawn {
        t.set_varint(2, 1);
    }
    if !t.fields.is_empty() {
        s.push(31, Val::Msg(t));
    }
    let mut e = Entity::new(&a.name, "Spline", 108, s);
    e.position = f3(o);
    // the box is relative to the entity, like the nodes
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in a.knots.iter().map(|k| k.p).chain(lanes.iter().flat_map(|l| l.pts.iter().copied())) {
        for (k, i) in [(0, 0), (1, 2)] {
            lo[k] = lo[k].min(p[i] - o[i] - 2.0);
            hi[k] = hi[k].max(p[i] - o[i] + 2.0);
        }
    }
    e.bounds = Some((lo.map(|x| x as f32), hi.map(|x| x as f32)));
    e
}

fn crossing_entity(name: &str, pos: P, conns: &[(usize, bool, usize, bool)], lanes: &[Lane], actors: &[Actor]) -> Entity {
    let mut d = Msg::default();
    for &(a, a_start, b, b_start) in conns {
        let mut c = Msg::default();
        for (base, lane, start) in [(1, a, a_start), (5, b, b_start)] {
            let l = &lanes[lane];
            c.push(base, Val::F64(actors[l.actor].id.to_le_bytes()));
            if start {
                c.set_varint(base + 1, 1);
            }
            if l.left {
                c.set_varint(base + 2, 1);
            }
            c.set_varint(base + 3, l.strip as u64);
        }
        d.push(4, Val::Msg(c));
    }
    let mut e = Entity::new(name, "Intersection", 136, d);
    e.position = f3(pos);
    e
}

// -------------------------------------------------------------- the build

/// Which way a lane ends at a crossing.
#[derive(Clone, Copy)]
struct LaneEnd {
    lane: usize,
    start: bool,
}

impl LaneEnd {
    fn arrives(&self, l: &[Lane]) -> bool {
        l[self.lane].along != self.start
    }
    /// position, direction of travel, up
    fn pose(&self, l: &[Lane]) -> (P, P, P) {
        let q = &l[self.lane];
        let n = q.pts.len();
        let (p, d, u) = if self.start { (q.pts[0], sub(q.pts[1], q.pts[0]), q.up[0]) } else { (q.pts[n - 1], sub(q.pts[n - 1], q.pts[n - 2]), q.up[n - 1]) };
        (p, unit(if q.along { d } else { mul(d, -1.0) }), u)
    }
}

/// A path through a crossing. The handles make a quarter turn a circle.
fn turn_path(a: (P, P, P), b: (P, P, P)) -> (Vec<P>, Vec<P>) {
    let d = len(sub(b.0, a.0));
    let phi = dot(flat(a.1), flat(b.1)).clamp(-1.0, 1.0).acos().min(2.9);
    let h = if phi < 0.05 { d / 3.0 } else { d * (4.0 / 3.0 * (phi / 4.0).tan()) / (2.0 * (phi / 2.0).sin()) };
    let k = |p: P, f: P| Knot { p, prev: mul(f, -h), next: mul(f, h), w: 0.0, bank: 0.0 };
    let (ka, kb) = (k(a.0, a.1), k(b.0, b.1));
    let n = (d / 0.1).ceil().max(12.0) as usize;
    (0..=n).map(|i| {
        let t = i as f64 / n as f64;
        (bezier(&ka, &kb, t).0, mix(a.2, b.2, t))
    }).unzip()
}

/// Movements for one arriving road: its lanes from left to right, and for
/// every way out (from left to right) the angle, positive to the left, and
/// its lanes from left to right. A lone lane goes on in the outer lane.
fn movements(ins: &[usize], outs: &[(f64, Vec<usize>)], side: Side) -> Vec<(usize, usize)> {
    let (n, k) = (ins.len(), outs.len());
    let mut v: Vec<(usize, usize)> = Vec::new();
    if n == 0 || k == 0 {
        return v;
    }
    let straight = |a: f64| k == 1 || a.abs() < 0.6;
    let any_straight = outs.iter().any(|o| straight(o.0));
    for (e, (angle, o)) in outs.iter().enumerate() {
        let m = o.len();
        if straight(*angle) {
            for i in 0..n {
                // more lanes spread or merge
                let j = if n == 1 { if side == Side::Right { m - 1 } else { 0 } } else if m == 1 { 0 } else { (i * (m - 1) + (n - 1) / 2) / (n - 1) };
                v.push((ins[i], o[j]));
            }
        } else if *angle > 0.0 {
            // left turns from the left lanes into the left lane
            let last = if any_straight { 0 } else { ((e + 1) * n / k).max(1) - 1 };
            let first = if any_straight { 0 } else { (e * n / k).min(last) };
            for i in first..=last {
                v.push((ins[i], o[(i - first).min(m - 1)]));
            }
        } else {
            let first = if any_straight { n - 1 } else { (e * n / k).min(n - 1) };
            let last = if any_straight { n - 1 } else { (((e + 1) * n).div_ceil(k)).clamp(first + 1, n) - 1 };
            for i in first..=last {
                v.push((ins[i], o[m - 1 - (last - i).min(m - 1)]));
            }
        }
    }
    v
}

struct Work {
    ids: Ids,
    actors: Vec<Actor>,
    lanes: Vec<Lane>,
    side: Side,
}

impl Work {
    /// The road actors and lanes of a centre line. `inner`: the side the
    /// spline of a one-way road runs on (true = the left edge).
    #[allow(clippy::too_many_arguments)]
    fn road(&mut self, name: &str, path: &Path, fwd: u32, back: u32, closed: bool, no_spawn: bool, inner_left: bool) -> Vec<usize> {
        let n = (fwd + back).max(1);
        let wide = |c: &C| ((2.0 * c.half - 2.0 * EDGE) / n as f64).clamp(MIN_LANE, MAX_LANE);
        // (flow, lanes right, lanes left, where the spline runs in lane
        // widths right of the middle)
        let h = n as f64 / 2.0;
        let kinds: Vec<(Flow, u32, u32, f64)> = if closed {
            vec![(Flow::Closed, fwd.max(1), back, (back as f64 - fwd.max(1) as f64) / 2.0)]
        } else if n > 1 && (fwd, back) != (1, 1) {
            // one lane each way carries traffic, the outer one (the top of
            // this file says why)
            let (left, right) = (|f| (f, 0, 1, 1.0 - h), |f| (f, 1, 0, h - 1.0));
            if fwd > 0 && back > 0 {
                match self.side {
                    Side::Right => vec![right(Flow::Forward), left(Flow::Backward)],
                    Side::Left => vec![left(Flow::Forward), right(Flow::Backward)],
                }
            } else {
                let f = if fwd > 0 { Flow::Forward } else { Flow::Backward };
                vec![if (self.side == Side::Right) == (fwd > 0) { right(f) } else { left(f) }]
            }
        } else if fwd > 0 && back > 0 {
            match self.side {
                Side::Right => vec![(Flow::TwoWay, fwd, back, back as f64 - h)],
                Side::Left => vec![(Flow::Forward, 0, fwd, fwd as f64 - h), (Flow::Backward, back, 0, fwd as f64 - h)],
            }
        } else {
            let f = if fwd > 0 { Flow::Forward } else { Flow::Backward };
            vec![if inner_left { (f, n, 0, -h) } else { (f, 0, n, h) }]
        };
        let mut made = Vec::new();
        let several = kinds.len() > 1;
        let line: Vec<P> = path.c.iter().map(|c| c.p).collect();
        for (flow, r, l, x) in kinds {
            let q: Vec<(P, f64, f64)> = (0..path.c.len()).map(|i| {
                let c = &path.c[i];
                let w = wide(c);
                let rt = right_of(direction(&line, &path.s, i));
                let off = x * w;
                ([c.p[0] + rt[0] * off, c.p[1] - off * c.bank.tan(), c.p[2] + rt[2] * off], w, c.bank)
            }).collect();
            let nm = format!("{PREFIX}road_{name}{}", if !several { "" } else if flow == Flow::Forward { "_out" } else { "_back" });
            let a = Actor { id: self.ids.unique("Spline", &nm), name: nm, knots: fit(&q), n: [r, l], flow, no_spawn };
            let ai = self.actors.len();
            if flow != Flow::Closed {
                for (left, count) in [(false, r), (true, l)] {
                    for strip in 2..2 + count {
                        let (pts, up) = lane_points(&a, left, strip);
                        let along = match flow { Flow::Forward => true, Flow::Backward => false, _ => !left };
                        made.push(self.lanes.len());
                        self.lanes.push(Lane { actor: ai, left, strip, along, pts, up });
                    }
                }
            }
            self.actors.push(a);
        }
        made
    }

    /// The lanes of a road that arrive at (or leave from) one of its ends,
    /// from left to right for the driver.
    fn at_end(&self, lanes: &[usize], start: bool, arrive: bool) -> Vec<usize> {
        let mut v: Vec<(f64, usize)> = lanes.iter().copied().filter(|&l| LaneEnd { lane: l, start }.arrives(&self.lanes) == arrive).map(|l| {
            let q = &self.lanes[l];
            let k = q.strip as f64 * if q.left { -1.0 } else { 1.0 };
            (if q.along { k } else { -k }, l)
        }).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.into_iter().map(|x| x.1).collect()
    }
}

/// From the end of the road to the loop: more lanes need room to come together.
fn before_loop(lanes: usize) -> f64 {
    1.0 + 8.0 * lanes.saturating_sub(1) as f64
}

/// Where a loop turns round: how far ahead of the road's end it reaches
/// and its radius. `c`: half the distance between the two lanes.
fn loop_size(half: f64, c: f64) -> (f64, f64) {
    let r = (half * 0.95).clamp(c, 6.0);
    let alpha = ((c + r) / (2.0 * r)).clamp(-1.0, 1.0).acos();
    (2.0 * r * alpha.sin() + r, r)
}

/// A drop-shaped line from `a` (heading `f`) back to the lane beside it,
/// `2 c` to the driver's left (`left`) or right.
fn loop_line(a: P, f: P, c: f64, r: f64, left: bool, slope: f64) -> Vec<P> {
    let f = flat(f);
    let to = if left { mul(right_of(f), -1.0) } else { right_of(f) };
    let alpha = ((c + r) / (2.0 * r)).clamp(-1.0, 1.0).acos();
    let reach = 2.0 * r * alpha.sin();
    let mut out = Vec::new();
    // (across towards the other lane, ahead)
    let mut put = |x: f64, y: f64| out.push([a[0] + to[0] * x + f[0] * y, a[1] + slope * y, a[2] + to[2] * x + f[2] * y]);
    let steps = |ang: f64| ((ang * r / 0.35).ceil() as usize).max(2);
    if alpha > 0.02 {
        // swing out, away from the other lane: circle centre at -r
        let n = steps(alpha);
        for i in 0..n {
            let t = alpha * i as f64 / n as f64;
            put(-r + r * t.cos(), r * t.sin());
        }
    }
    let (from, to_a) = (std::f64::consts::PI + alpha, -alpha);
    let n = steps(from - to_a);
    for i in 0..=n {
        let t = from + (to_a - from) * i as f64 / n as f64;
        put(c + r * t.cos(), reach + r * t.sin());
    }
    if alpha > 0.02 {
        let n = steps(alpha);
        for i in 1..=n {
            let t = alpha * (1.0 - i as f64 / n as f64);
            put(2.0 * c + r - r * t.cos(), r * t.sin());
        }
    }
    out
}

/// Turn roundabouts into a one-way ring and a plain crossing per arm.
fn rings(inp: &mut Input, notes: &mut Vec<String>) {
    let js = std::mem::take(&mut inp.junctions);
    for j in js {
        let arms: Vec<(usize, At)> = j.ends.iter().filter_map(|(id, at)| inp.roads.iter().position(|r| r.id == *id).map(|i| (i, *at))).filter(|(i, at)| matches!(at, At::Start | At::End) && inp.roads[*i].line.len() > 1).collect();
        if j.rule != Rule::Roundabout || arms.len() < 2 || arms.len() < j.ends.len() {
            inp.junctions.push(j);
            continue;
        }
        let widest = arms.iter().map(|(i, at)| { let l = &inp.roads[*i].line; l[if *at == At::Start { 0 } else { l.len() - 1 }].half }).fold(0.0f32, f32::max);
        let r = j.radius.unwrap_or(widest * 2.0 + 5.0).clamp(8.0, 60.0);
        let ring = format!("{}_ring", j.id);
        let mut stops: Vec<(f32, f32, String, At)> = Vec::new();
        for (i, at) in arms {
            let road = &mut inp.roads[i];
            let out = |p: &Point| ((p.pos[0] - j.pos[0]).powi(2) + (p.pos[2] - j.pos[2]).powi(2)).sqrt() >= r;
            if at == At::Start {
                let k = road.line.iter().position(out).unwrap_or(0).min(road.line.len() - 2);
                road.line.drain(..k);
            } else {
                let k = road.line.iter().rposition(out).unwrap_or(road.line.len() - 1).max(1);
                road.line.truncate(k + 1);
            }
            let p = road.line[if at == At::Start { 0 } else { road.line.len() - 1 }].pos;
            let a = (p[0] - j.pos[0]).atan2(p[2] - j.pos[2]).rem_euclid(std::f32::consts::TAU);
            stops.push((a, p[1], road.id.clone(), at));
        }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        // the angle grows with the middle on the left: how right-hand traffic goes round
        let sign = if inp.side == Side::Right { 1.0 } else { -1.0 };
        let n = ((r * std::f32::consts::TAU / 1.0) as usize).max(48);
        let tau = std::f32::consts::TAU;
        let height = |a: f32| {
            let a = a.rem_euclid(tau);
            let k = stops.iter().position(|s| s.0 > a).unwrap_or(0);
            let (hi, lo) = (&stops[k], &stops[(k + stops.len() - 1) % stops.len()]);
            let gap = (hi.0 - lo.0).rem_euclid(tau).max(1e-3);
            lo.1 + (hi.1 - lo.1) * ((a - lo.0).rem_euclid(tau) / gap).clamp(0.0, 1.0)
        };
        let line = (0..n).map(|i| {
            let a = sign * i as f32 / n as f32 * tau;
            Point { pos: [j.pos[0] + r * a.sin(), height(a), j.pos[2] + r * a.cos()], half: 2.2, bank: 0.0 }
        }).collect();
        for (k, w) in stops.iter().enumerate() {
            if (stops[(k + 1) % stops.len()].0 - w.0).rem_euclid(tau) * r < 9.0 {
                notes.push(format!("Roundabout {}: the roads {} and {} are very close together; make it bigger.", j.id, w.2, stops[(k + 1) % stops.len()].2));
            }
        }
        for (a, y, id, at) in &stops {
            let along = if sign > 0.0 { *a } else { (tau - a).rem_euclid(tau) } * r;
            inp.junctions.push(Junction { id: format!("{}_{id}", j.id), pos: [j.pos[0] + r * a.sin(), *y, j.pos[2] + r * a.cos()],
                                          ends: vec![(id.clone(), *at), (ring.clone(), At::Along(along))], rule: Rule::Plain, radius: None });
        }
        inp.roads.push(Road { id: ring, line, closed: true, forward: 1, back: 0, speed_kmh: 30.0, traffic: true });
    }
}

/// What a road's width allows of the lanes it asks for.
fn lanes_that_fit(r: &Road, notes: &mut Vec<String>) -> Option<(u32, u32)> {
    let mut h: Vec<f64> = r.line.iter().map(|p| 2.0 * p.half as f64).collect();
    h.sort_by(|a, b| a.total_cmp(b));
    // (one tight spot does not close a road)
    let (least, wide) = (h[0], h[h.len() / 20]);
    let (mut f, mut b) = (r.forward.min(MAX_SIDE), r.back.min(MAX_SIDE));
    if f + b == 0 {
        return None;
    }
    let fits = |n: u32| if n == 1 { wide >= MIN_LANE } else { wide / n as f64 >= TIGHT_LANE };
    while !fits(f + b) {
        if f + b == 1 || (f == 1 && b == 1) {
            notes.push(format!("{}: {:.1} m is too narrow for traffic{}.", r.id, wide, if f + b > 1 { " both ways (4.5 m is enough), or make it one way" } else { " (2.5 m is enough)" }));
            return None;
        }
        if f >= b { f -= 1 } else { b -= 1 }
    }
    if (f, b) != (r.forward, r.back) {
        notes.push(format!("{}: traffic uses {f} + {b} lanes ({} + {} asked for, {:.1} m wide).", r.id, r.forward, r.back, wide));
    } else if least / ((f + b) as f64) < TIGHT_LANE * 0.95 && least < wide {
        notes.push(format!("{}: only {least:.1} m wide at one place; cars will touch the edges there.", r.id));
    }
    Some((f, b))
}

pub fn build(input: &Input) -> Output {
    let mut inp = input.clone();
    let mut out = Output::default();
    // ---- clean lines; two roads need two names
    for r in &mut inp.roads {
        r.line.retain(|p| p.pos.iter().chain([&p.half, &p.bank]).all(|x| x.is_finite()));
        r.line.dedup_by(|b, a| len(sub(b.pos.map(f64::from), a.pos.map(f64::from))) < 0.02);
        if r.closed && r.line.len() > 2 && len(sub(r.line[0].pos.map(f64::from), r.line[r.line.len() - 1].pos.map(f64::from))) < 0.02 {
            r.line.pop();
        }
    }
    inp.roads.retain(|r| r.line.len() > 1);
    rings(&mut inp, &mut out.notes);

    // ---- cut the roads at the crossings
    let mut pieces: Vec<Piece> = Vec::new();
    let mut nodes: Vec<Node> = inp.junctions.iter().map(|j| Node { name: format!("{PREFIX}crossing_{}", j.id), pos: j.pos.map(f64::from), ends: vec![], link: false }).collect();
    let mut fits: Vec<Option<(u32, u32)>> = Vec::new();
    for (ri, r) in inp.roads.iter().enumerate() {
        fits.push(if r.traffic { lanes_that_fit(r, &mut out.notes) } else { None });
        let mut c: Vec<C> = r.line.iter().map(|p| C { p: p.pos.map(f64::from), half: p.half as f64, bank: p.bank as f64 }).collect();
        if r.closed {
            c.push(c[0]);
        }
        let path = Path::new(c);
        let total = path.len();
        // (where, crossing)
        let mut cuts: Vec<(f64, Option<usize>)> = Vec::new();
        for (ji, j) in inp.junctions.iter().enumerate() {
            for (id, at) in &j.ends {
                if *id == r.id {
                    cuts.push((match at { At::Start => 0.0, At::End => total, At::Along(d) => (*d as f64).clamp(0.0, total) }, Some(ji)));
                }
            }
        }
        if r.closed {
            for c in &mut cuts {
                c.0 = c.0.rem_euclid(total);
            }
        } else {
            for (x, at) in [(0.0, At::Start), (total, At::End)] {
                // a crossing on the very end IS the end
                match cuts.iter_mut().find(|c| (c.0 - x).abs() < 1.0) {
                    Some(c) => c.0 = x,
                    None => { let _ = at; cuts.push((x, None)) }
                }
            }
        }
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        // (two crossings on one spot: the first wins)
        cuts.dedup_by(|b, a| (b.0 - a.0).abs() < 1.0);
        if r.closed {
            if cuts.is_empty() {
                cuts.push((0.0, None));
            }
            let first = cuts[0];
            cuts.push((first.0 + total, first.1));
        }
        // ---- long stretches in parts (a ring always in two or more)
        let mut stops: Vec<(f64, Option<usize>, bool)> = vec![(cuts[0].0, cuts[0].1, true)];
        for w in cuts.windows(2) {
            let l = w[1].0 - w[0].0;
            let parts = ((l / MAX_PIECE).ceil() as usize).max(if r.closed && cuts.len() == 2 { 2 } else { 1 });
            for k in 1..parts {
                stops.push((w[0].0 + l * k as f64 / parts as f64, None, false));
            }
            stops.push((w[1].0, w[1].1, true));
        }
        let around = |a: f64, b: f64| -> Path {
            if !r.closed || b <= total {
                path.slice(a, b)
            } else if a >= total {
                path.slice(a - total, b - total)
            } else {
                let mut c = path.slice(a, total).c;
                c.extend(path.slice(0.0, b - total).c.into_iter().skip(1));
                Path::new(c)
            }
        };
        let first_piece = pieces.len();
        let count = stops.len() - 1;
        for (k, w) in stops.windows(2).enumerate() {
            let name = if count == 1 { r.id.clone() } else { format!("{}_{}", r.id, k + 1) };
            pieces.push(Piece { road: ri, name, path: around(w[0].0, w[1].0), node: [w[0].1, w[1].1] });
        }
        for k in 0..count {
            let here = first_piece + k;
            let next = if k + 1 < count { Some(here + 1) } else if r.closed { Some(first_piece) } else { None };
            if let (None, Some(n)) = (stops[k + 1].1, next) {
                let id = nodes.len();
                nodes.push(Node { name: format!("{PREFIX}link_{}_{}", r.id, k + 1), pos: pieces[here].path.at(f64::MAX).p, ends: vec![], link: true });
                pieces[here].node[1] = Some(id);
                pieces[n].node[0] = Some(id);
            }
        }
    }
    let open = |p: &Piece| fits[p.road].is_some();
    for (i, p) in pieces.iter().enumerate() {
        for (k, n) in p.node.iter().enumerate() {
            if let (Some(n), true) = (n, open(p)) {
                nodes[*n].ends.push((i, k == 0));
            }
        }
    }

    // ---- can a car that arrives here go on?
    let goes = |p: usize, start: bool, arrive: bool| {
        let (f, b) = fits[pieces[p].road].unwrap_or((0, 0));
        (if start == arrive { b } else { f }) > 0
    };
    let mut turn: Vec<[bool; 2]> = vec![[false; 2]; pieces.len()];
    for (i, p) in pieces.iter().enumerate() {
        if !open(p) {
            continue;
        }
        for (k, start) in [(0, true), (1, false)] {
            let onward = p.node[k].map_or(false, |n| nodes[n].ends.iter().any(|&(q, s)| (q, s) != (i, start) && goes(q, s, false)));
            if goes(i, start, true) && !onward {
                if goes(i, start, false) {
                    turn[i][k] = true;
                } else {
                    out.stats.dead_ends += 1;
                    out.notes.push(format!("{}: cars that reach its {} have nowhere to go; they stop there and vanish.", inp.roads[p.road].id, if start { "start" } else { "end" }));
                }
            }
        }
    }

    // ---- keep the roads clear of the crossings
    let half_lane = |p: &Piece, c: &C| {
        let (f, b) = fits[p.road].unwrap_or((1, 0));
        ((2.0 * c.half - 2.0 * EDGE) / (f + b) as f64).clamp(MIN_LANE, MAX_LANE) * 0.5
    };
    let mut trims = vec![[0.0f64; 2]; pieces.len()];
    for n in &nodes {
        let dirs: Vec<(P, f64)> = n.ends.iter().map(|&(p, start)| {
            let q = &pieces[p].path;
            let d = q.len().min(20.0) * 0.5;
            let c = q.at(if start { d } else { q.len() - d });
            (flat(sub(c.p, q.at(if start { 0.0 } else { f64::MAX }).p)), q.at(if start { 0.0 } else { f64::MAX }).half)
        }).collect();
        for (i, &(p, start)) in n.ends.iter().enumerate() {
            let mut need: f64 = 0.0;
            for (j, o) in dirs.iter().enumerate() {
                if i != j {
                    let (cos, sin) = (dot(dirs[i].0, o.0), cross(dirs[i].0, o.0)[1].abs());
                    let k = if sin < 0.26 { if cos < 0.0 { 0.0 } else { 4.0 * o.1 } } else { (o.1 + dirs[i].1 * cos) / sin };
                    need = need.max(k.min(30.0));
                }
            }
            // room to steer; two halves of one road just meet
            // (or grow into each other)
            let shape = |q: usize| (fits[pieces[q].road], (dirs[n.ends.iter().position(|e| e.0 == q).unwrap()].1 * 4.0).round());
            need = if n.link { 1.0 } else if need < 0.5 { if n.ends.iter().all(|e| shape(e.0) == shape(p)) { 1.0 } else { 6.0 } } else { need + 2.0 };
            let q = &pieces[p].path;
            let l = q.len();
            let mut d = 0.0;
            while d < l * 0.42 && dist_xz(q.at(if start { d } else { l - d }).p, n.pos) < need {
                d += 0.25;
            }
            trims[p][usize::from(!start)] = d.min(l * 0.42);
        }
    }
    for (i, p) in pieces.iter().enumerate() {
        for k in 0..2 {
            if turn[i][k] {
                let c = p.path.at(if k == 0 { 0.0 } else { f64::MAX });
                let (reach, _) = loop_size(c.half, half_lane(p, &c));
                // the loop stays on the road (or before the crossing)
                let (f, b) = fits[p.road].unwrap_or((1, 1));
                trims[i][k] = (trims[i][k] + reach + before_loop(if k == 0 { b } else { f } as usize)).min(p.path.len() * 0.42);
            }
        }
    }

    // ---- lanes
    let mut w = Work { ids: Ids::new(&inp.track), actors: vec![], lanes: vec![], side: inp.side };
    let mut lanes_of: Vec<Vec<usize>> = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        let l = p.path.len();
        let path = p.path.slice(trims[i][0], l - trims[i][1]);
        let r = &inp.roads[p.road];
        let (f, b) = fits[p.road].unwrap_or((r.forward.min(MAX_SIDE), r.back.min(MAX_SIDE)));
        let v = w.road(&p.name, &path, f, b, !open(p), l < NO_SPAWN || r.id.ends_with("_ring"), true);
        lanes_of.push(v);
    }

    // ---- crossings
    let mut cache: Vec<(u64, usize, Vec<P>, Vec<P>)> = Vec::new();
    let mut crossings: Vec<Entity> = Vec::new();
    let mut crossing_ids: Vec<u64> = Vec::new();
    let mut close = |w: &mut Work, name: &str, pos: P, conns: Vec<(usize, bool, usize, bool)>, out: &mut Output| {
        if conns.is_empty() {
            return;
        }
        let id = w.ids.unique("Intersection", name);
        for (k, &(a, sa, b, sb)) in conns.iter().enumerate() {
            let (pts, up) = turn_path(LaneEnd { lane: a, start: sa }.pose(&w.lanes), LaneEnd { lane: b, start: sb }.pose(&w.lanes));
            cache.push((id, k, pts, up));
        }
        out.stats.movements += conns.len();
        crossings.push(crossing_entity(name, pos, &conns, &w.lanes, &w.actors));
        crossing_ids.push(id);
    };
    for n in &nodes {
        let mut conns = Vec::new();
        for &(p, start) in &n.ends {
            let ins = w.at_end(&lanes_of[p], start, true);
            let Some(&first) = ins.first() else { continue };
            let head = flat(LaneEnd { lane: first, start }.pose(&w.lanes).1);
            let mut ways: Vec<(f64, bool, Vec<usize>)> = Vec::new();
            for &(q, s) in &n.ends {
                if (q, s) == (p, start) {
                    continue;
                }
                let o = w.at_end(&lanes_of[q], s, false);
                if let Some(&l) = o.first() {
                    let d = flat(LaneEnd { lane: l, start: s }.pose(&w.lanes).1);
                    let to_left = mul(right_of(head), -1.0);
                    ways.push((dot(d, to_left).atan2(dot(d, head)), s, o));
                }
            }
            ways.sort_by(|a, b| b.0.total_cmp(&a.0));
            let plain: Vec<(f64, Vec<usize>)> = ways.iter().map(|x| (x.0, x.2.clone())).collect();
            for (a, b) in movements(&ins, &plain, inp.side) {
                let s = ways.iter().find(|x| x.2.contains(&b)).map_or(false, |x| x.1);
                conns.push((a, start, b, s));
            }
        }
        close(&mut w, &n.name, n.pos, conns, &mut out);
    }
    // ---- turning loops
    for (i, p) in pieces.iter().enumerate() {
        for (k, start) in [(0, true), (1, false)] {
            if !turn[i][k] {
                continue;
            }
            let (ins, outs) = (w.at_end(&lanes_of[i], start, true), w.at_end(&lanes_of[i], start, false));
            // the two lanes beside the middle of the road
            let left = inp.side == Side::Right;
            let (Some(&a), Some(&b)) = (if left { ins.first() } else { ins.last() }, if left { outs.first() } else { outs.last() }) else { continue };
            let (pa, da, _) = LaneEnd { lane: a, start }.pose(&w.lanes);
            let (pb, _, _) = LaneEnd { lane: b, start }.pose(&w.lanes);
            let c = dist_xz(pa, pb) * 0.5;
            let half = p.path.at(if start { trims[i][0] } else { p.path.len() - trims[i][1] }).half;
            let (_, r) = loop_size(half, c);
            let slope = da[1] / (da[0] * da[0] + da[2] * da[2]).sqrt().max(0.1);
            let mut line = loop_line(add(pa, mul(da, before_loop(ins.len()))), da, c, r, left, slope);
            // a banked road: end at the other lane's height
            let (n, dy) = (line.len() as f64 - 1.0, pb[1] - pa[1]);
            for (j, q) in line.iter_mut().enumerate() {
                q[1] += dy * j as f64 / n;
            }
            let path = Path::new(line.into_iter().map(|p| C { p, half: (MIN_LANE + 2.0 * EDGE) * 0.5, bank: 0.0 }).collect());
            let name = format!("{}_turn{}", p.name, k + 1);
            let l = w.road(&name, &path, 1, 0, false, true, left)[0];
            let mut conns: Vec<(usize, bool, usize, bool)> = ins.iter().map(|&x| (x, start, l, true)).collect();
            conns.push((l, false, b, start));
            let at = path.at(0.0).p;
            close(&mut w, &format!("{PREFIX}crossing_{name}"), at, conns, &mut out);
            out.stats.loops += 1;
        }
    }

    // ---- write
    let mut file = Msg::default();
    let mut order: Vec<usize> = (0..w.lanes.len()).collect();
    order.sort_by_key(|&i| (w.lanes[i].actor, w.lanes[i].left, w.lanes[i].strip));
    for i in order {
        let l = &w.lanes[i];
        out.stats.lane_km += l.pts.windows(2).map(|q| len(sub(q[1], q[0]))).sum::<f64>() / 1000.0;
        let mut key = Msg::default();
        key.set_varint(1, w.actors[l.actor].id);
        key.set_varint(2, l.strip as u64);
        if l.left {
            key.set_varint(3, 1);
        }
        let mut m = Msg::default();
        m.push(1, Val::Msg(key));
        m.push(2, Val::Msg(chain(&l.pts, &l.up, LANE_STEP)));
        file.push(1, Val::Msg(m));
    }
    for (id, k, pts, up) in &cache {
        let mut key = Msg::default();
        key.set_varint(1, *id);
        if *k > 0 {
            key.set_varint(2, *k as u64);
        }
        let mut m = Msg::default();
        m.push(1, Val::Msg(key));
        m.push(2, Val::Msg(chain(pts, up, PATH_STEP)));
        file.push(2, Val::Msg(m));
    }
    out.stats.roads = w.actors.iter().filter(|a| a.flow != Flow::Closed).count();
    out.stats.lanes = w.lanes.len();
    out.stats.crossings = crossings.len();
    for (i, a) in w.actors.iter().enumerate() {
        let l: Vec<&Lane> = w.lanes.iter().filter(|l| l.actor == i).collect();
        out.entities.push((a.id, road_entity(a, &l)));
    }
    out.entities.extend(crossing_ids.into_iter().zip(crossings));
    if out.stats.lanes > 0 {
        out.files.push((CACHE.into(), file.encode()));
        let cars = (out.stats.lane_km * 1000.0 / 50.0) as u32;
        if cars < 10 {
            out.notes.push(format!("Only {:.1} km of lanes: at most {} cars at a time.", out.stats.lane_km, cars.max(1)));
        }
    }
    let d = if inp.density > 0.0 { inp.density.clamp(0.1, 5.0) } else { 1.0 };
    if (d - 1.0).abs() > 0.01 {
        out.server_flags.push(format!("-traffic_meters_per_car={:.0}", 50.0 / d));
        if d > 1.0 {
            out.server_flags.push(format!("-traffic_max_total_cars={:.0}", (80.0 * d).min(120.0)));
        }
    }
    out
}

// ------------------------------------------- a track without road data

/// A road along an AI line (`.ideal_line.aisplinedata`): the middle of the
/// tarmac, as wide as the line's own left and right distances say. A circuit
/// gets one-way traffic; a road from A to B, or a long narrow lap (public
/// roads), both ways, unless `both_ways` says otherwise.
pub fn road_of_ai_line(b: &[u8], both_ways: Option<bool>) -> anyhow::Result<Road> {
    let mut p = crate::track::ai::parse(b)?;
    let n = p.points.len();
    // (some lines from A to B are marked as laps)
    let gap = len(sub(p.points[0].map(f64::from), p.points[n - 1].map(f64::from)));
    p.closed &= gap < 5.0 * p.length / n as f64 + 20.0;
    if p.closed {
        // a recorded lap can run past its own first point
        let v = |i: usize| p.points[i].map(f64::from);
        let ahead = unit(sub(v(3.min(n - 1)), v(0)));
        while p.points.len() > n - n / 50 && dot(sub(p.points[0].map(f64::from), p.points[p.points.len() - 1].map(f64::from)), ahead) < 1.0 {
            p.points.pop();
        }
    }
    // Some lines from A to B come back to their start straight across the
    // land: a sharp turn on the spot, and no road beside the points. Keep
    // the longest stretch that is a road.
    let n = p.points.len();
    let v = |i: usize| p.points[i % n].map(f64::from);
    let bare = |i: usize| p.sides[i][0] + p.sides[i][1] < 2.0;
    let mut off = vec![false; n];
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j < n && bare(j) {
            j += 1;
        }
        if j - i >= 30 {
            off[i..j].fill(true);
        }
        i = j.max(i + 1);
    }
    // cut[i]: the road does not go on from point i to the next
    let cut: Vec<bool> = (0..n).map(|i| {
        let sharp = (i > 0 || p.closed) && (i + 1 < n || p.closed)
            && dot(flat(sub(v(i), v(i + n - 1))), flat(sub(v(i + 1), v(i)))) < 0.5;
        sharp || off[i] || off[(i + 1) % n]
    }).collect();
    if let Some(first) = cut.iter().position(|c| *c) {
        let (mut best, mut from) = ((0, 0), first + 1);
        let last = if p.closed { first + n } else { n - 1 };
        if !p.closed {
            best = (0, first + 1);
        }
        for i in first + 1..=last {
            if cut[i % n] || i == last {
                if i + 1 - from > best.1 {
                    best = (from, i + 1 - from);
                }
                from = i + 1;
            }
        }
        let keep: Vec<usize> = (best.0..best.0 + best.1).map(|i| i % n).collect();
        if keep.len() < 10 {
            anyhow::bail!("no road along the line");
        }
        p.points = keep.iter().map(|&i| p.points[i]).collect();
        p.sides = keep.iter().map(|&i| p.sides[i]).collect();
        p.length *= keep.len() as f64 / n as f64;
        p.closed = false;
    }
    let n = p.points.len();
    let at = |i: i64| if p.closed { i.rem_euclid(n as i64) as usize } else { i.clamp(0, n as i64 - 1) as usize };
    let pos: Vec<P> = p.points.iter().map(|q| q.map(f64::from)).collect();
    let dir = |i: usize| unit(sub(pos[at(i as i64 + 1)], pos[at(i as i64 - 1)]));
    // the sides jump at kerbs and pit entries: take the middle value over
    // about 40 m, then even it out
    let step = (p.length / n as f64).max(0.3);
    let r = ((20.0 / step) as i64).clamp(2, 40);
    let calm = |f: &dyn Fn(usize) -> f64| -> Vec<f64> {
        let v: Vec<f64> = (0..n).map(f).collect();
        let m: Vec<f64> = (0..n as i64).map(|i| {
            let mut w: Vec<f64> = (-r..=r).map(|k| v[at(i + k)]).collect();
            w.sort_by(|a, b| a.total_cmp(b));
            w[w.len() / 2]
        }).collect();
        (0..n as i64).map(|i| (-r..=r).map(|k| m[at(i + k)]).sum::<f64>() / (2 * r + 1) as f64).collect()
    };
    // where the line saw no road beside it (0, or a sliver) the points before
    // and after say where the road is
    let mut sides: Vec<[f64; 2]> = p.sides[..n].iter().map(|s| s.map(|x| (x as f64).clamp(0.0, 12.0))).collect();
    let mut sums: Vec<f64> = sides.iter().map(|s| s[0] + s[1]).collect();
    sums.sort_by(|a, b| a.total_cmp(b));
    let usual = sums[n / 2];
    let good: Vec<usize> = (0..n).filter(|&i| sides[i][0] + sides[i][1] >= 0.7 * usual && sides[i][0].min(sides[i][1]) > 0.3).collect();
    if let (Some(&first), Some(&last)) = (good.first(), good.last()) {
        for w in good.windows(2) {
            for i in w[0] + 1..w[1] {
                let t = (i - w[0]) as f64 / (w[1] - w[0]) as f64;
                sides[i] = [0, 1].map(|k| sides[w[0]][k] + (sides[w[1]][k] - sides[w[0]][k]) * t);
            }
        }
        let (a, b) = (sides[first], sides[last]);
        sides[..first].fill(a);
        sides[last + 1..].fill(b);
    }
    let left = calm(&|i| sides[i][0].max(1.0));
    let right = calm(&|i| sides[i][1].max(1.0));
    let line: Vec<Point> = (0..n).map(|i| {
        let rt = right_of(dir(i));
        let off = (right[i] - left[i]) * 0.5;
        let q = add(pos[i], mul(rt, off));
        Point { pos: f3(q), half: ((left[i] + right[i]) * 0.5) as f32, bank: 0.0 }
    }).collect();
    let mut line = line;
    let mut hs: Vec<f32> = line.iter().map(|q| q.half).collect();
    hs.sort_by(|a, b| a.total_cmp(b));
    let wide = 2.0 * hs[n / 10];
    // (the line's distances are guesses where a kerb or a wall is near)
    let least = hs[n / 2] * 0.75;
    line.iter_mut().for_each(|q| q.half = q.half.max(least));
    let both = both_ways.unwrap_or(!p.closed || (wide < 8.5 && p.length > 6000.0));
    // (a lane each way on roads, two on a wide circuit)
    let k = if both { ((wide / 2.0 - 0.6) / 3.2).floor().clamp(1.0, 2.0) } else { ((wide - 2.0) / 4.0).floor().clamp(1.0, 2.0) } as u32;
    Ok(Road { id: "ai_line".into(), line, closed: p.closed, forward: k, back: if both { k } else { 0 }, speed_kmh: 80.0, traffic: true })
}

/// Put `entities` into a scene in place of the ones an earlier run wrote
/// (`ours` tells them by name). Everything else keeps its bytes.
pub fn put_in_scene(scene: &[u8], entities: &[(u64, Entity)], ours: &dyn Fn(&str) -> bool) -> anyhow::Result<Vec<u8>> {
    let mut m = Msg::parse(scene)?;
    m.fields.retain(|f| match (&f.num, &f.val) {
        (2, Val::Bytes(b)) => !Msg::parse(b).ok().and_then(|e| e.str(1)).map_or(false, |n| ours(&n)),
        _ => true,
    });
    let mut have: Vec<String> = m.all(1).filter_map(|v| match v { Val::Bytes(b) => String::from_utf8(b.clone()).ok(), _ => None }).collect();
    let extra = crate::track::scene::Scene { entities: entities.to_vec(), graphics: None };
    let add = Msg::parse(&extra.encode())?;
    for f in add.fields {
        if f.num == 1 {
            let t = match &f.val { Val::Bytes(b) => String::from_utf8_lossy(b).into_owned(), _ => continue };
            if !have.contains(&t) {
                let i = m.fields.iter().rposition(|x| x.num == 1).map_or(0, |i| i + 1);
                m.fields.insert(i, f);
                have.push(t);
            }
        } else {
            let i = m.fields.iter().rposition(|x| x.num == 2).map_or(m.fields.len(), |i| i + 1);
            m.fields.insert(i, f);
        }
    }
    Ok(m.encode())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::roadcheck;

    fn road(id: &str, pts: &[[f32; 3]], width: f32, forward: u32, back: u32) -> Road {
        // a point every 2 m
        let mut line = Vec::new();
        for w in pts.windows(2) {
            let l = ((w[1][0] - w[0][0]).powi(2) + (w[1][2] - w[0][2]).powi(2)).sqrt();
            let n = (l / 2.0).ceil() as usize;
            for i in 0..n {
                let t = i as f32 / n as f32;
                line.push(Point { pos: [0, 1, 2].map(|k| w[0][k] + (w[1][k] - w[0][k]) * t), half: width / 2.0, bank: 0.0 });
            }
        }
        line.push(Point { pos: pts[pts.len() - 1], half: width / 2.0, bank: 0.0 });
        Road { id: id.into(), line, closed: false, forward, back, speed_kmh: 80.0, traffic: true }
    }

    fn circle(id: &str, r: f32, width: f32, forward: u32, back: u32) -> Road {
        let line = (0..400).map(|i| {
            let a = i as f32 / 400.0 * std::f32::consts::TAU;
            Point { pos: [r * a.sin(), 3.0 + a.sin(), r * a.cos()], half: width / 2.0, bank: 0.05 }
        }).collect();
        Road { id: id.into(), line, closed: true, forward, back, speed_kmh: 80.0, traffic: true }
    }

    fn cross_roads(side: Side, lanes: u32) -> Input {
        let w = 7.0 * lanes as f32;
        let arm = |id: &str, x: f32, z: f32| road(id, &[[0.0, 0.0, 0.0], [x, 2.0, z]], w, lanes, lanes);
        Input { track: "t".into(), side, density: 1.0,
                roads: vec![arm("n", 0.0, 300.0), arm("e", 300.0, 0.0), arm("s", 0.0, -300.0), arm("w", -300.0, 0.0)],
                junctions: vec![Junction { id: "x".into(), pos: [0.0; 3], ends: ["n", "e", "s", "w"].iter().map(|r| (r.to_string(), At::Start)).collect(), rule: Rule::GiveWay, radius: None }] }
    }

    /// The scene and the cache agree, by the reader that also reads stock.
    fn checked(o: &Output) -> roadcheck::Report {
        let scene = put_in_scene(&[], &o.entities, &|_| false).unwrap();
        let r = roadcheck::check(&scene, &o.files[0].1).unwrap();
        assert!(r.clean(), "{r:#?}");
        assert_eq!((r.lanes, r.paths), (o.stats.lanes, o.stats.movements));
        // nothing a car could not follow
        let (a, b) = roadcheck::read_cache(&o.files[0].1).unwrap();
        for (k, p) in a.iter().chain(&b) {
            for w in p.windows(2) {
                let c = (w[0][7] * w[1][7] + w[0][8] * w[1][8] + w[0][9] * w[1][9]).clamp(-1.0, 1.0);
                let r = (w[1][0] - w[0][0]) / c.acos().max(1e-6);
                assert!(r > 1.2 || c > 0.9995, "{k:?} radius {r} at {:?}", w[0]);
            }
        }
        r
    }

    /// Lanes of the cache as (points, driving direction).
    fn lanes(o: &Output) -> Vec<(String, Vec<[f32; 10]>)> {
        let scene = put_in_scene(&[], &o.entities, &|_| false).unwrap();
        let (roads, _) = roadcheck::read_scene(&scene).unwrap();
        roadcheck::read_cache(&o.files[0].1).unwrap().0.into_iter().map(|(k, mut p)| {
            let a = roads.iter().find(|r| r.id == k.0).unwrap();
            if !a.along(k.2) {
                p.reverse();
                p.iter_mut().for_each(|q| (7..10).for_each(|i| q[i] = -q[i]));
            }
            (a.name.clone(), p)
        }).collect()
    }

    #[test]
    fn four_arms_both_sides_of_the_road() {
        for side in [Side::Right, Side::Left] {
            let o = build(&cross_roads(side, 1));
            assert!(o.notes.is_empty(), "{:?}", o.notes);
            checked(&o);
            // 4 x 3 movements at the crossing, 4 loops with 2 each
            assert_eq!((o.stats.movements, o.stats.loops, o.stats.dead_ends), (20, 4, 0));
            for (name, p) in lanes(&o) {
                if name.contains("turn") {
                    continue;
                }
                // the middle of the road is on the driver's left with
                // right-hand traffic
                let q = p[p.len() / 2];
                let left = [q[9], -q[7]];
                let d = -(q[1] * left[0] + q[3] * left[1]);
                assert!(if side == Side::Right { d > 1.0 } else { d < -1.0 }, "{side:?} {name} {d}");
                assert!((d.abs() - 1.6).abs() < 0.3, "{d}");
            }
        }
    }

    #[test]
    fn wide_roads_sort_their_lanes() {
        for side in [Side::Right, Side::Left] {
            let o = build(&cross_roads(side, 2));
            checked(&o);
            // one lane each way: per arm left, straight and right; a loop
            // takes one in and one out
            assert_eq!(o.stats.movements, 4 * 3 + 4 * 2);
            // ... and it is the outer one
            for (n, p) in lanes(&o).into_iter().filter(|l| !l.0.contains("turn")) {
                let q = p[p.len() / 2];
                assert!(q[1].abs().min(q[3].abs()) > 3.0, "{n} {q:?}");
            }
        }
        // a one-way street of two lanes: the cars keep to the side they drive on
        for (side, want) in [(Side::Right, 1.0f32), (Side::Left, -1.0)] {
            for (f, b) in [(2, 0), (0, 2)] {
                let o = build(&Input { track: "t".into(), density: 1.0, side, roads: vec![road("one", &[[0.0, 0.0, 0.0], [0.0, 0.0, 300.0]], 8.0, f, b)], ..Default::default() });
                let (_, p) = lanes(&o).into_iter().find(|l| !l.0.contains("turn")).unwrap();
                let (a, c) = (p[p.len() / 2], p[p.len() / 2 + 3]);
                // (right of the way it is driven)
                let way = (c[3] - a[3]).signum();
                let right = -a[1] * way;
                assert!(right * want > 1.0, "{side:?} {f} {b}: {right}");
            }
        }
        // three lanes into one way out of two: everybody gets somewhere
        assert_eq!(movements(&[1, 2, 3], &[(0.0, vec![7, 8])], Side::Right), [(1, 7), (2, 8), (3, 8)]);
        assert_eq!(movements(&[1, 2], &[(1.5, vec![5]), (-1.5, vec![6])], Side::Right), [(1, 5), (2, 6)]);
        assert_eq!(movements(&[1], &[(1.5, vec![5, 9]), (0.0, vec![6, 8]), (-1.5, vec![7, 4])], Side::Right), [(1, 5), (1, 8), (1, 4)]);
        assert_eq!(movements(&[1], &[(0.0, vec![6, 8])], Side::Left), [(1, 6)]);
    }

    #[test]
    fn laps_have_no_end_and_banked_lanes_follow_the_road() {
        for (f, b) in [(1, 0), (1, 1), (2, 0), (0, 1)] {
            let o = build(&Input { track: "t".into(), roads: vec![circle("lap", 200.0, 9.0, f, b)], density: 1.0, ..Default::default() });
            checked(&o);
            assert_eq!((o.stats.dead_ends, o.stats.loops), (0, 0));
            for (_, p) in lanes(&o) {
                for q in &p {
                    let r = q[1].hypot(q[3]);
                    let a = q[1].atan2(q[3]).rem_euclid(std::f32::consts::TAU);
                    // on the road, on its (banked) surface: the middle is left
                    // of a car going round this way, and that edge is higher
                    let y = 3.0 + a.sin() + (200.0 - r) * 0.05f32.tan();
                    assert!((r - 200.0).abs() < 4.0 && (q[2] - y).abs() < 0.03, "{q:?} {y}");
                    assert!(q[5] > 0.99 && (q[4] * q[7] + q[5] * q[8] + q[6] * q[9]).abs() < 1e-5);
                }
            }
        }
    }

    #[test]
    fn a_side_road_meets_a_through_road_in_the_middle() {
        let o = build(&Input { track: "t".into(), density: 1.0, side: Side::Right,
            roads: vec![road("main", &[[-400.0, 0.0, 0.0], [400.0, 0.0, 0.0]], 7.0, 1, 1), road("side", &[[0.0, 0.0, 0.0], [0.0, 0.0, 200.0]], 6.0, 1, 1)],
            junctions: vec![Junction { id: "t".into(), pos: [0.0; 3], ends: vec![("main".into(), At::Along(400.0)), ("side".into(), At::Start)], rule: Rule::Stop, radius: None }] });
        checked(&o);
        assert_eq!((o.stats.movements, o.stats.loops), (6 + 6, 3));
        // the lanes stop clear of the crossing
        for (n, p) in lanes(&o) {
            if !n.contains("turn") {
                assert!(p.iter().all(|q| q[1].hypot(q[3]) > 4.0), "{n}");
            }
        }
    }

    #[test]
    fn roundabout_goes_round_the_right_way() {
        for side in [Side::Right, Side::Left] {
            let mut i = cross_roads(side, 1);
            i.junctions[0].rule = Rule::Roundabout;
            i.junctions[0].radius = Some(18.0);
            let o = build(&i);
            assert!(o.notes.is_empty(), "{:?}", o.notes);
            checked(&o);
            // each arm: in, out, past
            assert_eq!(o.stats.movements, 4 * 3 + 4 * 2);
            for (n, p) in lanes(&o).iter().filter(|x| x.0.contains("ring")) {
                let q = p[p.len() / 2];
                let left = [q[9], -q[7]];
                let d = -(q[1] * left[0] + q[3] * left[1]);
                assert!((d - if side == Side::Right { 18.0 } else { -18.0 }).abs() < 1.0, "{n} {d}");
            }
        }
    }

    #[test]
    fn narrow_and_closed_roads_and_one_way_traps() {
        let mut i = cross_roads(Side::Right, 1);
        // too narrow both ways; closed; one way in only; one way out only
        i.roads[0].line.iter_mut().for_each(|p| p.half = 1.8);
        i.roads[1].traffic = false;
        let o = build(&i);
        assert_eq!(o.notes.len(), 1, "{:?}", o.notes);
        assert!(o.notes[0].contains("too narrow"));
        checked(&o);
        assert_eq!(o.stats.movements, 2 + 2 * 2);
        let mut i = cross_roads(Side::Right, 1);
        i.roads.iter_mut().for_each(|r| r.forward = 0);
        let o = build(&i);
        assert_eq!((o.stats.movements, o.stats.dead_ends, o.notes.len()), (0, 4, 4));
        // where every other road only comes in, a car turns round (and
        // again at its road's far end)
        let mut i = cross_roads(Side::Right, 1);
        i.roads[1..].iter_mut().for_each(|r| r.forward = 0);
        let o = build(&i);
        assert_eq!((o.stats.dead_ends, o.stats.loops), (0, 2));
        checked(&o);
    }

    #[test]
    fn the_curve_stays_on_the_road() {
        // a hairpin of 8 m radius between two straights, 12 m of climb
        let mut line = Vec::new();
        for i in 0..100 {
            line.push([0.0, i as f32 * 0.06, i as f32]);
        }
        for i in 0..=40 {
            let a = i as f32 / 40.0 * std::f32::consts::PI;
            line.push([8.0 - 8.0 * a.cos(), 6.0 + i as f32 * 0.05, 100.0 + 8.0 * a.sin()]);
        }
        for i in 1..100 {
            line.push([16.0, 8.0 + i as f32 * 0.04, 100.0 - i as f32]);
        }
        let r = Road { id: "h".into(), line: line.iter().map(|p| Point { pos: *p, half: 3.5, bank: 0.0 }).collect(), closed: false, forward: 1, back: 1, speed_kmh: 60.0, traffic: true };
        let o = build(&Input { track: "t".into(), roads: vec![r], density: 1.0, ..Default::default() });
        checked(&o);
        for (n, p) in lanes(&o) {
            for q in &p {
                if n.contains("turn") {
                    continue;
                }
                let d = line.windows(2).map(|w| {
                    let v = [w[1][0] - w[0][0], w[1][2] - w[0][2]];
                    let t = (((q[1] - w[0][0]) * v[0] + (q[3] - w[0][2]) * v[1]) / (v[0] * v[0] + v[1] * v[1])).clamp(0.0, 1.0);
                    ((q[1] - w[0][0] - v[0] * t).hypot(q[3] - w[0][2] - v[1] * t), (q[2] - w[0][1] - (w[1][1] - w[0][1]) * t).abs())
                }).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
                assert!((d.0 - 1.6).abs() < 0.12 && d.1 < 0.1, "{n} {q:?} {d:?}");
            }
        }
        // the loops stay between the road's ends and near its width
        for (_, p) in lanes(&o).iter().filter(|x| x.0.contains("turn")) {
            assert!(p.iter().all(|q| q[3] > -0.1 && q[1] > -3.7 && q[1] < 19.7));
        }
    }

    /// An AI line file with these points and sides.
    fn ai_file(pts: &[([f32; 3], [f32; 2])], closed: bool) -> Vec<u8> {
        let mut sp = Msg::default();
        let mut m = Msg::default();
        let mut l = 0.0;
        for (i, (p, _)) in pts.iter().enumerate() {
            if i > 0 {
                l += len(sub(p.map(f64::from), pts[i - 1].0.map(f64::from)));
            }
            let mut q = Msg::default();
            q.push(1, Val::Msg(v3(*p)));
            q.set_f32(2, l as f32);
            q.set_varint(3, i as u64);
            sp.push(1, Val::Msg(q));
        }
        sp.push(2, Val::F64(l.to_le_bytes()));
        sp.set_varint(3, closed as u64);
        m.push(1, Val::Msg(sp));
        for (_, s) in pts {
            let mut q = Msg::default();
            q.set_f32(3, s[0]);
            q.set_f32(4, s[1]);
            m.push(2, Val::Msg(q));
        }
        m.encode()
    }

    #[test]
    fn a_road_along_an_ai_line() {
        // 2 km along +z, the line 1 m left of the middle of a 7 m road, then
        // straight back to the start with no road beside it
        let mut v: Vec<([f32; 3], [f32; 2])> = (0..1000).map(|i| ([1.0, 0.0, i as f32 * 2.0], [2.5, 4.5])).collect();
        v[500].1 = [0.0, 0.0];
        v.extend((1..1000).map(|i| ([1.0 + 0.001 * i as f32, 0.0, 1998.0 - i as f32 * 2.0], [0.0, 0.0])));
        let r = road_of_ai_line(&ai_file(&v, true), None).unwrap();
        assert!(!r.closed && (r.forward, r.back) == (1, 1));
        assert!(r.line.len() > 990 && r.line.len() <= 1000);
        assert!(r.line.iter().all(|p| p.pos[0].abs() < 0.01 && (p.half - 3.5).abs() < 0.01), "{:?}", r.line[500]);
        let o = build(&Input { track: "t".into(), roads: vec![r], density: 1.0, ..Default::default() });
        checked(&o);
        assert_eq!((o.stats.loops, o.stats.dead_ends), (2, 0));
        // a circuit: one way, side by side
        let c: Vec<([f32; 3], [f32; 2])> = (0..1000).map(|i| { let a = i as f32 / 1000.0 * std::f32::consts::TAU; ([400.0 * a.sin(), 0.0, 400.0 * a.cos()], [6.0, 6.0]) }).collect();
        let r = road_of_ai_line(&ai_file(&c, true), None).unwrap();
        assert!(r.closed && (r.forward, r.back) == (2, 0));
    }

    #[test]
    fn a_scene_keeps_everything_else() {
        let o = build(&cross_roads(Side::Right, 1));
        let mut m = Msg::default();
        m.set_str(1, "SMesh");
        let mut e = Msg::default();
        e.set_str(1, "house");
        e.set_varint(77, 5);
        m.push(2, Val::Msg(e));
        let mut g = Msg::default();
        g.set_f32(1, 3.0);
        m.push(3, Val::Msg(g));
        let b = m.encode();
        let one = put_in_scene(&b, &o.entities, &|n| n.starts_with(PREFIX)).unwrap();
        let two = put_in_scene(&one, &o.entities, &|n| n.starts_with(PREFIX)).unwrap();
        assert_eq!(one, two);
        let p = Msg::parse(&one).unwrap();
        assert_eq!(p.subs(2).len(), o.entities.len() + 1);
        assert_eq!(p.all(1).count(), 3);
        assert_eq!(put_in_scene(&one, &[], &|n| n.starts_with(PREFIX)).map(|x| Msg::parse(&x).unwrap().subs(2).len()).unwrap(), 1);
    }
}
