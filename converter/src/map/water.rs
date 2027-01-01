//! Lakes, rivers and streams: how the land is cut for them, and the sheets
//! of water in it. (The track editor shapes its ground by the same rules:
//! this file is the same in both programs and uses nothing else of the
//! crate.)
//!
//! - An *area* (a lake, a wide river) has an outline, with islands in it. Its
//!   level is read off its course: one point for a lake, a line of them that
//!   only goes down for a river. What is nearest on that line counts.
//! - A *stream* is its course and a width.
//! - Inside, the ground is the bed: a little under water at the edge, `deep`
//!   metres down a few metres on, three times that in the middle of a wide one. Outside, land that stands higher is
//!   cut back to a bank one can look at, and land that lies lower is raised
//!   to a small dyke, so no water stands over its banks.
//! - Roads and houses are laid over what comes out of this: they win.

// (not every program asks for everything)
#![allow(dead_code)]

pub type P2 = [f32; 2];
pub type P3 = [f32; 3];

/// This far from the water the land can be another one.
pub const REACH: f32 = 48.0;
/// The bed at the water's edge lies so far under its level, and the bank
/// beside it rises so far over it.
const EDGE: f32 = 0.12;
const FREE: f32 = 0.25;
/// Side of the squares waters are looked up in.
const CELL: f32 = 32.0;
/// The sheet goes on under the bank to here (from the middle of a square).
const OVER: f32 = 1.8;

pub struct Body {
    pub id: String,
    /// outline and islands, in any order; none: a stream
    rings: Vec<Vec<P2>>,
    /// places along it and the level there, from the higher end down
    course: Vec<P3>,
    /// half of a stream's width
    half: f32,
    pub deep: f32,
}

fn usable(p: &P3) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() < 1.0e5)
}

/// Read from the higher end, and never uphill.
fn falling(mut l: Vec<P3>) -> Vec<P3> {
    if l.len() > 1 && l[l.len() - 1][1] > l[0][1] {
        l.reverse();
    }
    for i in 1..l.len() {
        l[i][1] = l[i][1].min(l[i - 1][1]);
    }
    l
}

impl Body {
    /// `rings`: the outline, then the islands. Without a course it is level,
    /// as high as its lowest point.
    pub fn area(id: &str, rings: &[Vec<P3>], course: Vec<P3>, deep: f32) -> Option<Body> {
        let rings: Vec<&Vec<P3>> = rings.iter().filter(|r| r.len() > 2).collect();
        let first = rings.first()?;
        if rings.iter().any(|r| !r.iter().all(usable)) || !course.iter().all(usable) {
            return None;
        }
        let course = if course.is_empty() { vec![first.iter().copied().fold(first[0], |a, b| if b[1] < a[1] { b } else { a })] } else { falling(course) };
        Some(Body { id: id.into(), rings: rings.iter().map(|r| r.iter().map(|p| [p[0], p[2]]).collect()).collect(), course, half: 0.0, deep: deep.clamp(0.2, 20.0) })
    }

    pub fn stream(id: &str, course: Vec<P3>, width: f32, deep: f32) -> Option<Body> {
        if course.len() < 2 || !course.iter().all(usable) {
            return None;
        }
        Some(Body { id: id.into(), rings: Vec::new(), course: falling(course), half: width.clamp(0.5, 200.0) * 0.5, deep: deep.clamp(0.1, 20.0) })
    }

    pub fn is_stream(&self) -> bool {
        self.rings.is_empty()
    }

    /// Metres along its course.
    pub fn length(&self) -> f32 {
        self.course.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][2] - w[0][2])).sum()
    }

    /// The water's level at a place.
    pub fn level(&self, x: f32, z: f32) -> f32 {
        let mut best = (f32::INFINITY, self.course[0][1]);
        for w in self.course.windows(2) {
            let (t, d) = to_line([w[0][0], w[0][2]], [w[1][0], w[1][2]], x, z);
            if d < best.0 {
                best = (d, w[0][1] + (w[1][1] - w[0][1]) * t);
            }
        }
        best.1
    }

    /// How far under the water's level the bed lies, `d` metres from the edge.
    /// (Far out it goes on down: a bed close under the water shows through it
    /// from a hill kilometres away.)
    pub fn bed(&self, d: f32) -> f32 {
        EDGE + self.deep * if self.is_stream() { smooth(0.0, self.deep * 2.5, d) } else { smooth(0.0, self.deep * 4.0, d) + 2.0 * smooth(12.0, 48.0, d) }
    }

    fn bounds(&self) -> (P2, P2) {
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        let mut take = |p: P2, r: f32| for k in 0..2 {
            lo[k] = lo[k].min(p[k] - r);
            hi[k] = hi[k].max(p[k] + r);
        };
        self.rings.iter().flatten().for_each(|p| take(*p, 0.0));
        if self.is_stream() {
            self.course.iter().for_each(|p| take([p[0], p[2]], self.half));
        }
        (lo, hi)
    }

    /// Its edges: an area's outline, a stream's middle line.
    fn edges(&self) -> Vec<[P2; 2]> {
        if self.is_stream() {
            return self.course.windows(2).map(|w| [[w[0][0], w[0][2]], [w[1][0], w[1][2]]]).collect();
        }
        self.rings.iter().flat_map(|r| (0..r.len()).map(move |i| [r[i], r[(i + 1) % r.len()]])).collect()
    }
}

/// The nearest place on a -> b (0..1), and the squared way there.
fn to_line(a: P2, b: P2, x: f32, z: f32) -> (f32, f32) {
    let d = [b[0] - a[0], b[1] - a[1]];
    let t = (((x - a[0]) * d[0] + (z - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-9)).clamp(0.0, 1.0);
    let q = [x - a[0] - d[0] * t, z - a[1] - d[1] * t];
    (t, q[0] * q[0] + q[1] * q[1])
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One water in one square of the map.
struct Part {
    body: u32,
    /// edges wholly to the right that every line through the square meets: odd
    odd: bool,
    /// the other edges that a line to the right may meet
    side: Vec<[P2; 2]>,
    /// edges within `REACH`
    near: Vec<[P2; 2]>,
}

/// The ground's grid: a corner, the side of a square, points each way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub x0: f32,
    pub z0: f32,
    pub cell: f32,
    pub nx: usize,
    pub nz: usize,
}

/// A sheet of water: places and triangles, facing up.
#[derive(Clone, Default)]
pub struct Sheet {
    pub pos: Vec<P3>,
    pub idx: Vec<u32>,
}

/// All the water of a map.
pub struct Water {
    pub bodies: Vec<Body>,
    /// the height of the sea round the map, if there is one
    sea: Option<f32>,
    lo: P2,
    n: [usize; 2],
    cells: Vec<Vec<Part>>,
}

/// The water at a place.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    /// metres from the edge: inside more than 0, outside less
    pub depth: f32,
    pub level: f32,
    pub body: usize,
}

impl Water {
    /// None: there is no water.
    pub fn new(bodies: Vec<Body>, sea: Option<f32>) -> Option<Water> {
        if bodies.is_empty() {
            return None;
        }
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for b in &bodies {
            let q = b.bounds();
            for k in 0..2 {
                lo[k] = lo[k].min(q.0[k] - REACH);
                hi[k] = hi[k].max(q.1[k] + REACH);
            }
        }
        // (so far out nothing is ever asked)
        const MOST: f32 = 1200.0 * CELL;
        for k in 0..2 {
            lo[k] = lo[k].max(-MOST * 0.5);
            hi[k] = hi[k].min(MOST * 0.5).max(lo[k] + CELL);
        }
        let n = [0, 1].map(|k| ((hi[k] - lo[k]) / CELL).ceil() as usize + 1);
        let mut cells: Vec<Vec<Part>> = (0..n[0] * n[1]).map(|_| Vec::new()).collect();
        for (k, b) in bodies.iter().enumerate() {
            let (q, edges) = (b.bounds(), b.edges());
            let span = |a: f32, b: f32, k: usize| (((a - REACH - lo[k]) / CELL).floor().max(0.0) as usize, (((b + REACH - lo[k]) / CELL).floor().max(0.0) as usize).min(n[k] - 1));
            let ((i0, i1), (j0, j1)) = (span(q.0[0], q.1[0], 0), span(q.0[1], q.1[1], 1));
            for j in j0..=j1 {
                let (z0, z1) = (lo[1] + j as f32 * CELL - 0.02, lo[1] + (j + 1) as f32 * CELL + 0.02);
                // what a line through this row can meet
                let row: Vec<&[P2; 2]> = if b.is_stream() { Vec::new() } else { edges.iter().filter(|e| e[0][1].min(e[1][1]) <= z1 && e[0][1].max(e[1][1]) >= z0).collect() };
                let close: Vec<&[P2; 2]> = edges.iter().filter(|e| e[0][1].min(e[1][1]) <= z1 + REACH + b.half && e[0][1].max(e[1][1]) >= z0 - REACH - b.half).collect();
                for i in i0..=i1 {
                    let (x0, x1) = (lo[0] + i as f32 * CELL - 0.02, lo[0] + (i + 1) as f32 * CELL + 0.02);
                    let mut p = Part { body: k as u32, odd: false, side: Vec::new(), near: Vec::new() };
                    for e in &row {
                        let (za, zb) = (e[0][1].min(e[1][1]), e[0][1].max(e[1][1]));
                        if e[0][0].max(e[1][0]) < x0 {
                            continue;
                        }
                        if za < z0 && zb > z1 && e[0][0].min(e[1][0]) > x1 { p.odd = !p.odd } else { p.side.push(**e) }
                    }
                    let c = [(x0 + x1) * 0.5, (z0 + z1) * 0.5];
                    let r = REACH + b.half + CELL * 0.75;
                    p.near.extend(close.iter().filter(|e| to_line(e[0], e[1], c[0], c[1]).1 < r * r).map(|e| **e));
                    if p.odd || !p.near.is_empty() || (!p.side.is_empty() && !b.is_stream()) {
                        cells[j * n[0] + i].push(p);
                    }
                }
            }
        }
        Some(Water { bodies, sea, lo, n, cells })
    }

    fn cell(&self, x: f32, z: f32) -> &[Part] {
        let (i, j) = (((x - self.lo[0]) / CELL).floor(), ((z - self.lo[1]) / CELL).floor());
        if !(i >= 0.0 && j >= 0.0 && i < self.n[0] as f32 && j < self.n[1] as f32) {
            return &[];
        }
        &self.cells[j as usize * self.n[0] + i as usize]
    }

    /// Metres inside (less than 0: outside), no more than `REACH` either way.
    fn depth_in(&self, p: &Part, x: f32, z: f32) -> f32 {
        let d = p.near.iter().map(|e| to_line(e[0], e[1], x, z).1).fold(f32::INFINITY, f32::min).sqrt();
        let b = &self.bodies[p.body as usize];
        if b.is_stream() {
            return (b.half - d).max(-REACH);
        }
        let mut odd = p.odd;
        for [a, b] in &p.side {
            odd ^= (a[1] > z) != (b[1] > z) && x < (b[0] - a[0]) * (z - a[1]) / (b[1] - a[1]) + a[0];
        }
        if odd { d.min(REACH) } else { -d.min(REACH) }
    }

    /// The nearest water, or the one a place is the farthest in.
    pub fn at(&self, x: f32, z: f32) -> Option<Spot> {
        let (d, k) = self.cell(x, z).iter().map(|p| (self.depth_in(p, x, z), p.body as usize)).max_by(|a, b| a.0.total_cmp(&b.0)).filter(|q| q.0 > -REACH)?;
        Some(Spot { depth: d, level: self.bodies[k].level(x, z), body: k })
    }

    /// Metres from the edge alone: see `Spot`.
    pub fn depth(&self, x: f32, z: f32) -> f32 {
        self.cell(x, z).iter().map(|p| self.depth_in(p, x, z)).fold(-REACH, f32::max)
    }

    /// Every water near a place.
    pub fn near(&self, x: f32, z: f32) -> impl Iterator<Item = Spot> + '_ {
        self.cell(x, z).iter().filter_map(move |p| {
            let (d, k) = (self.depth_in(p, x, z), p.body as usize);
            (d > -REACH).then(|| Spot { depth: d, level: self.bodies[k].level(x, z), body: k })
        })
    }

    /// The highest level of a water within `near` metres, and how far its
    /// edge is.
    pub fn highest(&self, x: f32, z: f32, near: f32) -> Option<Spot> {
        self.near(x, z).filter(|q| q.depth > -near).max_by(|a, b| a.level.total_cmp(&b.level))
    }

    /// The land at a place where it would be `own` high without the water.
    pub fn shape(&self, x: f32, z: f32, own: f32) -> f32 {
        let parts = self.cell(x, z);
        if parts.is_empty() {
            return own;
        }
        let mut inn: Option<(f32, &Body)> = None;
        let (mut up, mut down) = (own, f32::INFINITY);
        for p in parts {
            let (d, b) = (self.depth_in(p, x, z), &self.bodies[p.body as usize]);
            if d >= 0.0 {
                if inn.map_or(true, |i| d > i.0) {
                    inn = Some((d, b));
                }
                continue;
            }
            let out = -d;
            if out >= REACH {
                continue;
            }
            let edge = b.level(x, z) - EDGE + (EDGE + FREE) * smooth(0.0, 1.6, out);
            // the bank: steeper the farther up
            down = down.min(edge + if b.is_stream() { out + out * out * 0.1 } else { 0.6 * out + out * out / 80.0 });
            // (where a river comes to the sea it stays open)
            if own < edge && !self.sea.is_some_and(|s| own < s) {
                let (top, least) = if b.is_stream() { (1.2, 2.0) } else { (3.4, 5.0) };
                let w = 1.0 - smooth(top, (top + (1.9 * (edge - own)).max(least)).min(REACH), out);
                up = up.max(own + (edge - own) * w);
            }
        }
        match inn {
            Some((d, b)) => b.level(x, z) - b.bed(d),
            None => up.min(down),
        }
    }

    /// The sheet of one water over the grid's ground. `skip`: where there is
    /// none (place, level, how far round the place is asked about).
    pub fn sheet(&self, body: usize, g: Grid, skip: &dyn Fn(f32, f32, f32, f32) -> bool) -> Sheet {
        if self.bodies[body].is_stream() { self.ribbon(body, g, skip) } else { self.cover(body, g, skip) }
    }

    /// A stream: a band along its course.
    fn ribbon(&self, body: usize, g: Grid, skip: &dyn Fn(f32, f32, f32, f32) -> bool) -> Sheet {
        let b = &self.bodies[body];
        let wide = b.half + 1.0;
        let mut s = Sheet::default();
        // the way it goes at each point
        let n = b.course.len();
        let way = |i: usize, j: usize| { let (p, q) = (b.course[i], b.course[j]); let d = [q[0] - p[0], q[2] - p[2]]; let l = d[0].hypot(d[1]).max(1e-6); [d[0] / l, d[1] / l] };
        let side: Vec<P2> = (0..n).map(|i| {
            let (a, c) = (way(i.saturating_sub(1).min(n - 2), i.max(1)), way(i.min(n - 2), (i + 1).min(n - 1)));
            let m = [a[0] + c[0], a[1] + c[1]];
            let l = m[0].hypot(m[1]).max(0.2);
            // (as wide in a bend as before it)
            let m = [m[0] / l, m[1] / l];
            let k = 1.0 / (m[0] * a[0] + m[1] * a[1]).max(0.6);
            [m[1] * k, -m[0] * k]
        }).collect();
        let hi = [g.x0 + (g.nx - 1) as f32 * g.cell, g.z0 + (g.nz - 1) as f32 * g.cell];
        for i in 0..n - 1 {
            let (p, q) = (b.course[i], b.course[i + 1]);
            let m = ((q[0] - p[0]).hypot(q[2] - p[2]) / 4.0).ceil().max(1.0) as usize;
            let at = |t: f32| -> (P3, P2) { ([0, 1, 2].map(|k| p[k] + (q[k] - p[k]) * t), [0, 1].map(|k| side[i][k] + (side[i + 1][k] - side[i][k]) * t)) };
            for k in 0..m {
                let (a, c) = (at(k as f32 / m as f32), at((k + 1) as f32 / m as f32));
                let mid = [0, 1, 2].map(|k| (a.0[k] + c.0[k]) * 0.5);
                if mid[0] < g.x0 + 1.0 || mid[2] < g.z0 + 1.0 || mid[0] > hi[0] - 1.0 || mid[2] > hi[1] - 1.0 || skip(mid[0], mid[2], mid[1], 2.0) {
                    continue;
                }
                let o = s.pos.len() as u32;
                for e in [a, c] {
                    for u in [1.0f32, -1.0] {
                        s.pos.push([(e.0[0] + e.1[0] * wide * u).clamp(g.x0, hi[0]), e.0[1], (e.0[2] + e.1[1] * wide * u).clamp(g.z0, hi[1])]);
                    }
                }
                s.idx.extend([o, o + 3, o + 2, o, o + 1, o + 3]);
            }
        }
        s
    }

    /// An area: large squares in its middle, small ones along its edge.
    fn cover(&self, body: usize, g: Grid, skip: &dyn Fn(f32, f32, f32, f32) -> bool) -> Sheet {
        let b = &self.bodies[body];
        let fine = (g.cell / 2.0).log2().ceil().max(0.0) as u32;
        let unit = g.cell / (1u32 << fine) as f32;
        let root = 1i64 << ((48.0 / unit).log2().floor().max(0.0) as u32);
        let (wx, wz) = ((g.nx as i64 - 1) << fine, (g.nz as i64 - 1) << fine);
        let q = b.bounds();
        let span = |a: f32, b: f32, o: f32, w: i64| ((((a - OVER - o) / unit / root as f32).floor() as i64).max(0), (((b + OVER - o) / unit / root as f32).floor() as i64).min((w - 1) / root));
        let ((i0, i1), (j0, j1)) = (span(q.0[0], q.1[0], g.x0, wx), span(q.0[1], q.1[1], g.z0, wz));
        let depth = |x: f32, z: f32| self.cell(x, z).iter().find(|p| p.body as usize == body).map_or(-REACH, |p| self.depth_in(p, x, z));
        let mut leaves: Vec<(i64, i64, i64)> = Vec::new();
        for j in j0..=j1 {
            for i in i0..=i1 {
                let mut todo = vec![(i * root, j * root, root)];
                while let Some((i, j, s)) = todo.pop() {
                    if i >= wx || j >= wz {
                        continue;
                    }
                    let half = s as f32 * unit * 0.5;
                    let (x, z) = (g.x0 + i as f32 * unit + half, g.z0 + j as f32 * unit + half);
                    let (d, r) = (depth(x, z), half * 1.415);
                    if d < -r - OVER {
                        continue;
                    }
                    let whole = i + s <= wx && j + s <= wz;
                    if s > 1 && (!whole || d < r || skip(x, z, b.level(x, z), r)) {
                        let k = s / 2;
                        todo.extend([(i, j, k), (i + k, j, k), (i, j + k, k), (i + k, j + k, k)]);
                    } else if whole && d > -OVER && !skip(x, z, b.level(x, z), r) {
                        leaves.push((i, j, s));
                    }
                }
            }
        }
        let mut s = Sheet::default();
        let mut have: std::collections::BTreeMap<(i64, i64), u32> = Default::default();
        for &(i, j, k) in &leaves {
            for c in [(i, j), (i + k, j), (i, j + k), (i + k, j + k)] {
                have.entry(c).or_insert_with(|| {
                    let (x, z) = (g.x0 + c.0 as f32 * unit, g.z0 + c.1 as f32 * unit);
                    s.pos.push([x, b.level(x, z), z]);
                    s.pos.len() as u32 - 1
                });
            }
        }
        for (i, j, k) in leaves {
            // with the corners of smaller neighbours on its sides
            let ring = [(i, j), (i, j + k), (i + k, j + k), (i + k, j)];
            let mut rim: Vec<u32> = Vec::with_capacity(8);
            for n in 0..4 {
                let (a, e) = (ring[n], ring[(n + 1) % 4]);
                let d = ((e.0 - a.0).signum(), (e.1 - a.1).signum());
                rim.extend((0..k).filter_map(|t| have.get(&(a.0 + d.0 * t, a.1 + d.1 * t))));
            }
            if rim.len() == 4 {
                s.idx.extend([rim[0], rim[1], rim[2], rim[0], rim[2], rim[3]]);
                continue;
            }
            let half = k as f32 * unit * 0.5;
            let (x, z) = (g.x0 + i as f32 * unit + half, g.z0 + j as f32 * unit + half);
            s.pos.push([x, b.level(x, z), z]);
            let c = s.pos.len() as u32 - 1;
            (0..rim.len()).for_each(|n| s.idx.extend([c, rim[n], rim[(n + 1) % rim.len()]]));
        }
        s
    }

    /// Is (x, z), a place on the rim of the map, in a lake or a wide river:
    /// its level there.
    pub fn open(&self, x: f32, z: f32) -> Option<f32> {
        self.cell(x, z).iter().filter(|p| !self.bodies[p.body as usize].is_stream()).map(|p| (self.depth_in(p, x, z), p.body)).filter(|q| q.0 > 0.0)
            .max_by(|a, b| a.0.total_cmp(&b.0)).map(|q| self.bodies[q.1 as usize].level(x, z))
    }

    /// The stretches of the map's rim that lie in open water: (side: 0 and 1
    /// at the low and high x, 2 and 3 at the low and high z; from, to along it).
    pub fn rim(&self, g: Grid) -> Vec<(usize, f32, f32)> {
        const STEP: f32 = 2.0;
        let hi = [g.x0 + (g.nx - 1) as f32 * g.cell, g.z0 + (g.nz - 1) as f32 * g.cell];
        let mut out = Vec::new();
        for side in 0..4 {
            let (a, b) = if side < 2 { (g.z0, hi[1]) } else { (g.x0, hi[0]) };
            let at = |t: f32| match side { 0 => self.open(g.x0, t), 1 => self.open(hi[0], t), 2 => self.open(t, g.z0), _ => self.open(t, hi[1]) };
            let n = ((b - a) / STEP).ceil() as usize;
            let mut from: Option<f32> = None;
            for k in 0..=n {
                let t = (a + k as f32 * STEP).min(b);
                let on = at(t).is_some();
                match (on, from) {
                    (true, None) => from = Some(t),
                    (false, Some(f)) => { out.push((side, f, t)); from = None; }
                    _ => {}
                }
            }
            if let Some(f) = from {
                out.push((side, f, b));
            }
        }
        out.retain(|r| r.2 - r.1 > 4.0);
        out
    }

    /// The water going on past the map's edge, as far as the land beyond it
    /// stays down.
    pub fn beyond(&self, g: Grid) -> Sheet {
        let hi = [g.x0 + (g.nx - 1) as f32 * g.cell, g.z0 + (g.nz - 1) as f32 * g.cell];
        let mut s = Sheet::default();
        for (side, from, to) in self.rim(g) {
            let on = |t: f32| match side { 0 => [g.x0, t], 1 => [hi[0], t], 2 => [t, g.z0], _ => [t, hi[1]] };
            let out = [[-1.0f32, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]][side];
            // (round a corner the land beyond is the corner's)
            let (a, b) = if side < 2 { (g.z0, hi[1]) } else { (g.x0, hi[0]) };
            let more = |t: f32, sg: f32, end: f32| if (t - end).abs() < 1.0 { t + sg * FAR } else { t + sg * 5.0 };
            let (lo2, hi2) = (more(from, -1.0, a), more(to, 1.0, b));
            let n = ((to - from) / 24.0).ceil().max(1.0) as usize;
            let mut ts = vec![lo2];
            ts.extend((0..=n).map(|k| from + (to - from) * k as f32 / n as f32));
            ts.push(hi2);
            let o = s.pos.len() as u32;
            for t in &ts {
                let p = on(*t);
                let c = on(t.clamp(from + 0.5, (to - 0.5).max(from + 0.5)));
                let y = self.open(c[0], c[1]).or_else(|| self.at(c[0], c[1]).map(|q| q.level)).unwrap_or(0.0);
                for d in [0.0, FAR * 0.25, FAR] {
                    s.pos.push([p[0] + out[0] * d, y, p[1] + out[1] * d]);
                }
            }
            for k in 0..ts.len() as u32 - 1 {
                for d in 0..2 {
                    let q = [o + k * 3 + d, o + k * 3 + d + 1, o + k * 3 + d + 4, o + k * 3 + d + 3];
                    // (facing up on every side)
                    let up = |a: u32, b: u32, c: u32| { let (a, b, c) = (s.pos[a as usize], s.pos[b as usize], s.pos[c as usize]); (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]) > 0.0 };
                    let t = if up(q[0], q[1], q[2]) { [q[0], q[1], q[2], q[0], q[2], q[3]] } else { [q[0], q[2], q[1], q[0], q[3], q[2]] };
                    s.idx.extend(t);
                }
            }
        }
        s
    }
}

/// So far beyond the map's edge its water goes on.
pub const FAR: f32 = 900.0;

/// How much of the land's own hills stand `d` metres beyond a rim that lies
/// in water: none at first, all of them where the water ends.
pub fn hills_beyond(d: f32) -> f32 {
    smooth(FAR * 0.3, FAR * 0.95, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lake(level: f32) -> Body {
        let ring = |r: f32| -> Vec<P3> { (0..40).map(|k| { let a = k as f32 / 40.0 * std::f32::consts::TAU; [r * a.cos(), level, r * a.sin()] }).collect() };
        Body::area("lake", &[ring(100.0), ring(20.0)], vec![[0.0, level, 0.0]], 1.8).unwrap()
    }
    const G: Grid = Grid { x0: -200.0, z0: -200.0, cell: 4.0, nx: 101, nz: 101 };

    #[test]
    fn a_lake_is_level_with_an_island_in_it() {
        let w = Water::new(vec![lake(5.0)], None).unwrap();
        let land = |x: f32, z: f32| 5.0 + 0.1 * x + 0.02 * z;
        assert!(w.depth(0.0, 0.0) < -19.0 && (w.depth(60.0, 0.0) - 40.0).abs() < 0.5 && w.depth(130.0, 0.0) < -29.0);
        // the bed, the island as it was, the bank on the higher and the lower side
        assert!((w.shape(60.0, 0.0, land(60.0, 0.0)) - (5.0 - w.bodies[0].bed(40.0))).abs() < 2e-2);
        assert!((w.bodies[0].bed(9.0) - 1.92).abs() < 1e-3 && w.bodies[0].bed(40.0) > 4.0);
        assert_eq!(w.shape(3.0, 0.0, 5.3), 5.3);
        assert!(w.shape(-101.5, 0.0, land(-101.5, 0.0)) > 5.15 && w.shape(103.0, 0.0, land(103.0, 0.0)) > 5.15);
        assert!((w.shape(-170.0, 0.0, -12.0) + 12.0).abs() < 1e-3);
        // no cliff anywhere
        for a in 0..24 {
            let a = a as f32 / 24.0 * std::f32::consts::TAU;
            let at = |r: f32| { let (x, z) = (r * a.cos(), r * a.sin()); w.shape(x, z, land(x, z)) };
            let mut last = at(0.0);
            for k in 1..900 {
                let y = at(k as f32 * 0.2);
                assert!((y - last).abs() < 0.3, "{a} at {}: {last} -> {y}", k as f32 * 0.2);
                last = y;
            }
        }
        // the sheet: level, all of the water, none of the island's middle, ends under the bank
        let s = w.sheet(0, G, &|_, _, _, _| false);
        assert!(s.pos.iter().all(|p| p[1] == 5.0));
        let area: f32 = s.idx.chunks_exact(3).map(|t| { let [a, b, c] = [0, 1, 2].map(|k| s.pos[t[k] as usize]); let up = ((b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2])) * 0.5; assert!(up > 0.0); up }).sum();
        let want = std::f32::consts::PI * (100.0f32.powi(2) - 20.0f32.powi(2));
        assert!(area > want && area < want * 1.06, "{area} {want}");
        for t in s.idx.chunks_exact(3) {
            for k in t {
                let p = s.pos[*k as usize];
                assert!(w.depth(p[0], p[2]) > 0.0 || w.shape(p[0], p[2], 2.0) > 5.0 || w.depth(p[0], p[2]) > -0.9, "{p:?}");
            }
        }
        assert!(s.idx.len() / 3 < 12_000, "{}", s.idx.len() / 3);
    }

    #[test]
    fn a_river_only_falls_and_stays_in_its_banks() {
        let out: Vec<P3> = vec![[-300.0, 0.0, -20.0], [300.0, 0.0, -20.0], [300.0, 0.0, 20.0], [-300.0, 0.0, 20.0]];
        // (drawn upstream, and with a bump in it)
        let b = Body::area("r", &[out], vec![[300.0, 1.0, 0.0], [100.0, 3.5, 0.0], [0.0, 3.0, 0.0], [-300.0, 6.0, 0.0]], 1.8).unwrap();
        let mut last = f32::INFINITY;
        for k in -30..=30 {
            let y = b.level(k as f32 * 10.0, 3.0);
            assert!(y <= last + 1e-5, "{k}");
            last = y;
        }
        assert!((b.level(-300.0, 0.0) - 6.0).abs() < 1e-4 && (b.level(300.0, 9.0) - 1.0).abs() < 1e-4);
        let w = Water::new(vec![b], None).unwrap();
        for k in -19..20 {
            let x = k as f32 * 10.0;
            for z in [-22.0f32, 22.5] {
                assert!(w.shape(x, z, -3.0) > w.bodies[0].level(x, z) + 0.1, "{x} {z}");
            }
        }
        // it leaves the map at both ends, and goes on there
        assert_eq!(w.rim(G).len(), 2);
        let s = w.beyond(G);
        assert!(s.pos.iter().any(|p| p[0] < -1000.0) && s.pos.iter().any(|p| p[0] > 1000.0) && !s.idx.is_empty());
    }

    #[test]
    fn a_stream_is_a_channel() {
        let b = Body::stream("s", vec![[-150.0, 8.0, 0.0], [0.0, 6.0, 10.0], [150.0, 5.0, 0.0]], 3.0, 0.5).unwrap();
        let w = Water::new(vec![b], Some(-4.0)).unwrap();
        assert!((w.depth(0.0, 10.0) - 1.5).abs() < 1e-4 && w.depth(0.0, 20.0) < -7.0);
        assert!((w.shape(0.0, 10.0, 6.5) - (6.0 - EDGE - 0.5)).abs() < 1e-3);
        assert_eq!(w.shape(0.0, 20.0, 6.5), 6.5);
        // open to the sea
        assert_eq!(w.shape(140.0, 3.5, -5.0), -5.0);
        let s = w.sheet(0, G, &|x, _, _, _| x.abs() < 10.0);
        assert!(s.idx.len() > 300 && s.pos.iter().all(|p| p[0].abs() > 5.0));
        for t in s.idx.chunks_exact(3) {
            let [a, b, c] = [0, 1, 2].map(|k| s.pos[t[k] as usize]);
            assert!((b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]) > 0.0);
        }
    }

    #[test]
    fn what_is_no_water_is_left_out() {
        assert!(Body::area("a", &[vec![[0.0; 3]; 2]], Vec::new(), 1.0).is_none());
        assert!(Body::area("a", &[vec![[0.0, 0.0, f32::NAN], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0]]], Vec::new(), 1.0).is_none());
        assert!(Body::stream("a", vec![[0.0; 3]], 1.0, 1.0).is_none());
        assert!(Water::new(Vec::new(), None).is_none());
        // far away: no end of memory
        let b = Body::area("a", &[vec![[9.0e4, 0.0, 9.0e4], [9.1e4, 0.0, 9.0e4], [9.1e4, 0.0, 9.1e4]]], Vec::new(), 1.0).unwrap();
        assert_eq!(Water::new(vec![b], None).unwrap().shape(0.0, 0.0, 1.0), 1.0);
    }
}
