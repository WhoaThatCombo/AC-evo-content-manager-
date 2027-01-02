//! Level ground for what needs it: under buildings, and for places where
//! cars stand. A pad is a rectangle the ground is brought to, blended into
//! the slope round it; roads keep their own ground (`terrain::Land` lets a
//! pad begin where a road's strip ends).
//!
//!   `"drive"`: `gravel` or `asphalt` lays a way from it to the road,
//!   `"drive_at"` metres to its left.
//! - A building gets the mean height under it, kept near the height of the
//!   road it stands at. A prop with `"level": false` gets none.
//! - A free roam place away from the roads gets a yard: level, paved, with a
//!   drive to the nearest road. `"ground"`: `asphalt` (the default),
//!   `gravel`, or `none` for the ground as it is.

use super::library;
use super::meshout::Buf;
use super::project::Project;
use super::terrain::{Land, APRON};
use super::v::{self, smooth, V3};
use crate::det::HashMap;

/// A rectangle of made ground. Its height may run evenly from `y` at its
/// middle by `rise` per metre along `fwd`.
#[derive(Clone, Copy, Debug)]
pub struct Pad {
    pub c: [f32; 2],
    pub fwd: [f32; 2],
    /// half width across and half length along `fwd`
    pub half: [f32; 2],
    pub y: f32,
    pub rise: f32,
    /// the rise begins this far along (before it: level)
    pub start: f32,
    /// ground kind laid on it (terrain.rs), None = what is there
    pub kind: Option<u8>,
}

/// The ground runs back to its own height over at least this far.
const BLEND: f32 = 5.0;
/// ... and at most this far.
const FAR: f32 = 45.0;
/// Room left round a building.
const ROOM: f32 = 1.3;
/// Drives are made up to this long.
const DRIVE: f32 = 45.0;
const CELL: f32 = 32.0;
/// Directions round a pad in which the way to a road is known.
const ROUND: usize = 24;

impl Pad {
    /// (across, along) of a point.
    pub fn local(&self, x: f32, z: f32) -> [f32; 2] {
        let d = [x - self.c[0], z - self.c[1]];
        [d[0] * self.fwd[1] - d[1] * self.fwd[0], d[0] * self.fwd[0] + d[1] * self.fwd[1]]
    }
    /// Metres outside the edge (negative inside).
    pub fn out(&self, x: f32, z: f32) -> f32 {
        let l = self.local(x, z);
        let q = [l[0].abs() - self.half[0], l[1].abs() - self.half[1]];
        if q[0] > 0.0 && q[1] > 0.0 { q[0].hypot(q[1]) } else { q[0].max(q[1]) }
    }
    pub fn at(&self, x: f32, z: f32) -> f32 {
        self.y + self.rise * self.local(x, z)[1].clamp(self.start.max(-self.half[1]).min(self.half[1]), self.half[1])
    }
    pub fn point(&self, u: f32, w: f32) -> [f32; 2] {
        [self.c[0] + self.fwd[1] * u + self.fwd[0] * w, self.c[1] - self.fwd[0] * u + self.fwd[1] * w]
    }
}

/// The pads of a map, found by place.
#[derive(Default)]
pub struct Pads {
    pub list: Vec<Pad>,
    /// per pad, all round: how far out from its edge the next road lies
    free: Vec<[f32; ROUND]>,
    at: HashMap<(i32, i32), Vec<u32>>,
    /// per pad: its middle and the square of how far it can reach
    round: Vec<[f32; 3]>,
    /// is there a pad that rises?
    drives: bool,
}

impl Pads {
    pub fn new(list: Vec<Pad>) -> Pads {
        let mut at: HashMap<(i32, i32), Vec<u32>> = HashMap::default();
        for (k, p) in list.iter().enumerate() {
            let r = p.half[0].hypot(p.half[1]) + FAR;
            let c = |v: f32| (v / CELL).floor() as i32;
            for j in c(p.c[1] - r)..=c(p.c[1] + r) {
                for i in c(p.c[0] - r)..=c(p.c[0] + r) {
                    at.entry((i, j)).or_default().push(k as u32);
                }
            }
        }
        let round = list.iter().map(|p| [p.c[0], p.c[1], (p.half[0].hypot(p.half[1]) + FAR + 1.0).powi(2)]).collect();
        Pads { free: vec![[FAR; ROUND]; list.len()], round, drives: list.iter().any(|p| p.rise != 0.0), list, at }
    }
    /// A pad's slope ends at the first road it comes to. (Houses on a terrace
    /// over a street used to lift the ground on the street's other side.)
    pub fn ending(mut self, land: &Land) -> Pads {
        for (p, l) in self.list.iter().zip(&mut self.free) {
            // (no road near: nothing to ask for)
            if p.rise != 0.0 || edge(land, p.c[0], p.c[1]).is_none_or(|e| e.0 > FAR + p.half[0].hypot(p.half[1])) {
                continue;
            }
            for (k, l) in l.iter_mut().enumerate() {
                let (s, c) = (k as f32 * std::f32::consts::TAU / ROUND as f32).sin_cos();
                let mut d = p.half[0].min(p.half[1]);
                loop {
                    let (x, z) = (p.c[0] + c * d, p.c[1] + s * d);
                    let out = p.out(x, z);
                    if out > FAR {
                        break;
                    }
                    let e = edge(land, x, z).map_or(f32::INFINITY, |e| e.0);
                    if e < 0.5 {
                        *l = out.max(0.0);
                        break;
                    }
                    d += e.clamp(0.5, 12.0);
                }
            }
        }
        self
    }
    /// How far the slope of a pad may run towards a point.
    fn free(&self, k: usize, x: f32, z: f32) -> f32 {
        let (p, l) = (&self.list[k], &self.free[k]);
        let a = (z - p.c[1]).atan2(x - p.c[0]).rem_euclid(std::f32::consts::TAU) * ROUND as f32 / std::f32::consts::TAU;
        let (i, f) = (a as usize % ROUND, a.fract());
        l[i] + (l[(i + 1) % ROUND] - l[i]) * f
    }
    fn nearby(&self, x: f32, z: f32) -> impl Iterator<Item = usize> + '_ {
        self.at.get(&((x / CELL).floor() as i32, (z / CELL).floor() as i32)).into_iter().flatten().map(|k| *k as usize)
    }
    pub fn near(&self, x: f32, z: f32) -> impl Iterator<Item = &Pad> {
        self.at.get(&((x / CELL).floor() as i32, (z / CELL).floor() as i32)).into_iter().flatten().map(|k| &self.list[*k as usize])
    }
    /// The ground bent to the pads: `y` is what it would be, `out` the
    /// distance to the nearest road's edge.
    pub fn height(&self, x: f32, z: f32, y: f32, out: f32) -> f32 {
        if self.list.is_empty() {
            return y;
        }
        let road = smooth(APRON - 0.2, APRON + 2.4, out);
        if road <= 0.0 {
            return y;
        }
        // (the strongest pull counts: those of several houses on one terrace
        // do not add up; a drive goes on from its house)
        let (mut pull, mut keep, mut sum, mut tot) = (0.0f32, 1.0f32, 0.0f32, 0.0f32);
        // a drive begins where the level ground ends
        let flat = if !self.drives { 1.0 } else { smooth(0.0, 1.0, self.near(x, z).filter(|p| p.rise == 0.0).map(|p| p.out(x, z)).fold(1e6, f32::min)) };
        for i in self.nearby(x, z) {
            let c = &self.round[i];
            if (x - c[0]).powi(2) + (z - c[1]).powi(2) > c[2] {
                continue;
            }
            let p = &self.list[i];
            let (own, away) = (p.at(x, z), p.out(x, z));
            let mut wide = (2.1 * (own - y).abs()).clamp(BLEND, FAR);
            if away > 0.4 {
                wide = wide.min(self.free(i, x, z).max(1.0));
            }
            let w = (1.0 - smooth(0.4, 0.4 + wide, away)) * if p.rise != 0.0 { flat } else { 1.0 };
            if w <= 0.0 {
                continue;
            }
            if p.rise != 0.0 { keep *= 1.0 - w } else { pull = pull.max(w) }
            let k = w * w / (1.0001 - w) + 1e-4;
            sum += k * own;
            tot += k;
        }
        if tot > 0.0 { y + (sum / tot - y) * (1.0 - keep * (1.0 - pull)) * road } else { y }
    }
    /// Metres outside the nearest pad.
    pub fn out(&self, x: f32, z: f32) -> f32 {
        self.near(x, z).map(|p| p.out(x, z)).fold(1e6, f32::min)
    }
    /// The kind laid at a point. `ragged`: how uneven its edge is there.
    pub fn kind(&self, x: f32, z: f32, ragged: f32) -> Option<u8> {
        self.near(x, z).filter_map(|p| p.kind.map(|k| (p.out(x, z) + ragged * if k == 6 || k == 7 { 0.3 } else { 1.0 }, k))).filter(|q| q.0 < 0.0).min_by(|a, b| a.0.total_cmp(&b.0)).map(|q| q.1)
    }
}

/// The road edge nearest to a point: (metres to it, where).
fn edge(land: &Land, x: f32, z: f32) -> Option<(f32, V3)> {
    // (a bridge overhead is no neighbour)
    let ix = land.roads;
    let n = ix.near(x, z).into_iter().filter(|n| n.road.map_or(false, |r| land.on_deck(r, n.s).is_none() && land.in_bore(r, n.s).is_none() && ix.roads.roads[r].def.shape_terrain != Some(0.0))).min_by(|a, b| a.out.total_cmp(&b.out))?;
    let r = &ix.roads.roads[n.road?];
    let st = r.at(n.s);
    let e = r.point(n.s, n.u.clamp(-st.half, st.half));
    Some((v::flat(e, [x, 0.0, z]), e))
}

fn mean(land: &Land, p: &Pad) -> f32 {
    let t = [-1.0f32, -0.5, 0.0, 0.5, 1.0];
    t.iter().flat_map(|a| t.iter().map(move |b| (a, b))).map(|(a, b)| { let q = p.point(a * p.half[0], b * p.half[1]); land.height(q[0], q[1]) }).sum::<f32>() / 25.0
}

/// Which of the library's things want level ground: (low, high) of the shape.
pub fn wants(id: &str) -> Option<(V3, V3)> {
    let wide = |lo: V3, hi: V3| (hi[0] - lo[0]).max(hi[2] - lo[2]) >= 3.5;
    if let Some(t) = super::gamethings::of(id) {
        return if matches!(t.group, "Buildings" | "Tents") { super::gamethings::bounds(t).filter(|b| wide(b.0, b.1)) } else { None };
    }
    let a = library::make(id)?;
    if !matches!(a.group, "Buildings" | "Pits") || a.chain || !a.upright {
        return None;
    }
    let (lo, hi) = library::bounds(&a);
    wide(lo, hi).then_some((lo, hi))
}

/// The pads of a project's things. `land` has none yet.
pub fn find(p: &Project, land: &Land) -> Vec<Pad> {
    let mut out = Vec::new();
    let mut paved: Vec<usize> = Vec::new();
    let mut drives: Vec<(usize, f32, u8)> = Vec::new();
    let mut known: std::collections::BTreeMap<String, Option<(V3, V3)>> = Default::default();
    for o in p.of_kind("prop") {
        let Some(id) = o.s("asset") else { continue };
        if o.b("level") == Some(false) || o.b("float") == Some(true) || o.f("pitch").unwrap_or(0.0) != 0.0 || o.f("roll").unwrap_or(0.0) != 0.0 {
            continue;
        }
        let Some((lo, hi)) = *known.entry(id.to_string()).or_insert_with(|| wants(id)) else { continue };
        if (o.pos[1] - land.height(o.pos[0], o.pos[2])).abs() > 3.0 {
            continue;
        }
        let k = o.f("scale").filter(|k| *k > 0.01 && *k < 100.0).unwrap_or(1.0);
        let w = o.v3("stretch").filter(|w| w.iter().all(|x| *x > 0.05 && *x < 20.0)).unwrap_or([1.0; 3]);
        let s = o.v3("scale").unwrap_or([k; 3]);
        let s = [0, 1, 2].map(|i| s[i] * w[i]);
        let f = v::heading(o.yaw);
        let mut pad = Pad { c: [o.pos[0], o.pos[2]], fwd: [f[0], f[2]], half: [(hi[0] - lo[0]) * 0.5 * s[0] + ROOM, (hi[2] - lo[2]) * 0.5 * s[2] + ROOM], y: 0.0, rise: 0.0, start: -1e6, kind: None };
        pad.c = pad.point((hi[0] + lo[0]) * 0.5 * s[0], (hi[2] + lo[2]) * 0.5 * s[2]);
        pad.y = mean(land, &pad);
        if let Some((_, e)) = edge(land, pad.c[0], pad.c[1]) {
            // a short way up or down from the road
            let d = pad.out(e[0], e[2]).max(0.0);
            if d < 60.0 {
                pad.y = pad.y.clamp(e[1] - 0.15 - 0.16 * d, e[1] + 0.05 + 0.16 * d);
            }
        }
        // (no cellar full of water)
        if let Some(w) = land.ground.water.as_ref().and_then(|w| w.highest(pad.c[0], pad.c[1], pad.half[0].hypot(pad.half[1]) + 2.0)) {
            pad.y = pad.y.max(w.level + 0.4);
        }
        if let Some(k) = match o.s("drive") { Some("gravel") => Some(3u8), Some("asphalt") => Some(6), Some("concrete") => Some(7), _ => None } {
            drives.push((out.len(), o.f("drive_at").unwrap_or(0.0), k));
        }
        // paving round it (`ground`), and a town house's to the pavement
        if o.s("ground").is_some() {
            paved.push(out.len());
        }
        pad.kind = match o.s("ground") { Some("asphalt") => Some(6), Some("concrete") => Some(7), Some("gravel") => Some(3), _ => None };
        if pad.kind.is_some() {
            let more = o.f("apron").unwrap_or(0.0).clamp(0.0, 20.0) * 0.5;
            pad.c = pad.point(0.0, more);
            pad.half[1] += more;
        }
        if id == "petrol_station" {
            pad.kind = Some(6);
        }
        out.push(pad);
    }
    for o in p.of_kind("freeroam_place") {
        yard(o, land, &mut out);
    }
    // each stays within reach of its road
    let reach: Vec<(f32, f32)> = out.iter().map(|p| match edge(land, p.c[0], p.c[1]) {
        Some((_, e)) => { let d = p.out(e[0], e[2]).max(0.0); if d < 60.0 { (e[1] - 0.15 - 0.17 * d, e[1] + 0.05 + 0.17 * d) } else { (-1e6, 1e6) } }
        None => (-1e6, 1e6),
    }).collect();
    settle(&mut out, &reach);
    // (paving round a building needs no way to the road)
    let ways: Vec<Pad> = out.iter().enumerate().filter(|(i, _)| !paved.contains(i)).filter_map(|(_, p)| drive(p, land, if p.half[0] > 9.0 { 4.0 } else { 2.6 })).collect();
    let mut more: Vec<Pad> = Vec::new();
    for &(i, u, k) in &drives {
        let Some(d) = straight(&out[i], land, u, k) else { continue };
        // side by side at two heights there would be a wall between them
        let clash = more.iter().any(|m| (0..=8).any(|t| { let q = d.point(0.0, d.half[1] * (t as f32 / 4.0 - 1.0)); m.out(q[0], q[1]) < 5.0 && (m.at(q[0], q[1]) - d.at(q[0], q[1])).abs() > 0.2 }));
        if !clash {
            more.push(d);
        }
    }
    out.extend(ways);
    out.extend(more);
    out
}

/// Neighbours' heights brought together until the slope between them is one
/// that can be driven.
fn settle(l: &mut [Pad], reach: &[(f32, f32)]) {
    let mut near: Vec<(usize, usize, f32)> = Vec::new();
    // (a town has a thousand: only those in cells beside each other)
    const C: f32 = 96.0;
    let cell = |p: &Pad| ((p.c[0] / C).floor() as i32, (p.c[1] / C).floor() as i32);
    let mut grid: std::collections::BTreeMap<(i32, i32), Vec<usize>> = Default::default();
    for i in 0..l.len() {
        let (cx, cz) = cell(&l[i]);
        let before: Vec<usize> = (-1..=1).flat_map(|a| (-1..=1).map(move |b| (cx + a, cz + b))).filter_map(|k| grid.get(&k)).flatten().copied().collect();
        grid.entry((cx, cz)).or_default().push(i);
        for j in before {
            let (a, b) = (l[i], l[j]);
            if (a.c[0] - b.c[0]).hypot(a.c[1] - b.c[1]) > a.half[0].hypot(a.half[1]) + b.half[0].hypot(b.half[1]) + 30.0 {
                continue;
            }
            // the gap between them: from the edge of one to the other
            let gap = |a: &Pad, b: &Pad| (0..40).map(|k| { let t = k as f32 / 10.0; let (s, f) = (t.floor() as i32, t.fract() * 2.0 - 1.0); let (u, w) = match s { 0 => (f, 1.0), 1 => (1.0, f), 2 => (f, -1.0), _ => (-1.0, f) }; let q = a.point(u * a.half[0], w * a.half[1]); b.out(q[0], q[1]) }).fold(f32::INFINITY, f32::min);
            near.push((i, j, gap(&a, &b).min(gap(&b, &a))));
        }
    }
    for _ in 0..60 {
        for &(i, j, g) in &near {
            let (d, may) = (l[i].y - l[j].y, 0.35 * (g - 0.8).max(0.0));
            let over = (d.abs() - may).max(0.0) * 0.5 * d.signum();
            l[i].y -= over;
            l[j].y += over;
        }
        for (p, r) in l.iter_mut().zip(reach) {
            p.y = p.y.clamp(r.0, r.1);
        }
    }
}

/// Outline of the spots that lie off the roads, over a frame turned as the
/// first one is.
fn yard(o: &super::project::Object, land: &Land, out: &mut Vec<Pad>) {
    let off: Vec<(V3, f32)> = o.spots().into_iter().filter(|(q, _)| land.spot(q[0], q[2]).out > 0.5 && (land.height(q[0], q[2]) - q[1]).abs() < 4.0).collect();
    let Some(first) = off.first() else { return };
    let ground = o.s("ground").unwrap_or("asphalt");
    let there = land.ground.kind(first.0[0], first.0[2]);
    let kind = match ground { "none" => None, "gravel" => Some(3), "concrete" => Some(7), _ => Some(6) }.map(|k| if matches!(there, 3 | 6 | 7) { there } else { k });
    let f = v::heading(first.1);
    let mut pad = Pad { c: [first.0[0], first.0[2]], fwd: [f[0], f[2]], half: [0.0; 2], y: 0.0, rise: 0.0, start: -1e6, kind };
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for (q, _) in &off {
        let l = pad.local(q[0], q[2]);
        for k in 0..2 {
            lo[k] = lo[k].min(l[k]);
            hi[k] = hi[k].max(l[k]);
        }
    }
    // a lane in front of the cars to turn out into
    pad.c = pad.point((lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5 + 1.8);
    pad.half = [(hi[0] - lo[0]) * 0.5 + 2.4, (hi[1] - lo[1]) * 0.5 + 5.0];
    pad.y = mean(land, &pad);
    // at a petrol station or a garage: level with it
    let at = out.iter().filter(|q| q.rise == 0.0 && off.iter().any(|(s, _)| q.out(s[0], s[2]) < 3.0)).map(|q| q.y).next();
    pad.y = at.unwrap_or(pad.y);
    if let Some((_, e)) = edge(land, pad.c[0], pad.c[1]) {
        let d = pad.out(e[0], e[2]).max(0.0);
        if d < DRIVE && at.is_none() {
            pad.y = pad.y.clamp(e[1] - 0.1 - 0.07 * d, e[1] + 0.02 + 0.07 * d);
        }
    }
    out.push(pad);
}

/// The way from a paved yard to the nearest road, `half` its half width.
fn drive(pad: &Pad, land: &Land, half: f32) -> Option<Pad> {
    let kind = pad.kind?;
    let (_, e) = edge(land, pad.c[0], pad.c[1])?;
    // (not onto a race track)
    if land.roads.near(e[0], e[2]).iter().any(|n| n.out < 0.5 && n.road.map_or(false, |r| land.roads.roads.roads[r].race || land.roads.roads.roads[r].pit)) {
        return None;
    }
    let d = pad.out(e[0], e[2]).max(0.0);
    if !(0.3..DRIVE).contains(&d) {
        return None;
    }
    // where it leaves the yard
    let l = pad.local(e[0], e[2]);
    let (a, b) = if l[0].abs() - pad.half[0] > l[1].abs() - pad.half[1] { (pad.half[0], (pad.half[1] - half).max(0.0)) } else { ((pad.half[0] - half).max(0.0), pad.half[1]) };
    let from = pad.point(l[0].clamp(-a, a), l[1].clamp(-b, b));
    let way = [e[0] - from[0], e[2] - from[1]];
    let long = way[0].hypot(way[1]);
    let f = [way[0] / long, way[1] / long];
    // from a little inside the yard to under the road's edge
    let hl = (0.6 + long + 0.4) * 0.5;
    let (m, rise) = (hl - 0.6, (e[1] - pad.y) / long);
    Some(Pad { c: [from[0] + f[0] * m, from[1] + f[1] * m], fwd: f, half: [half, hl], y: pad.y + rise * m, rise, start: -m, kind: Some(kind) })
}

/// A house's drive: straight ahead from its front, `u` metres to the left of
/// its middle, to the road.
fn straight(pad: &Pad, land: &Land, u: f32, kind: u8) -> Option<Pad> {
    let from = pad.point(u, pad.half[1]);
    let f = pad.fwd;
    let mut long = 0.0;
    let e = loop {
        let q = [from[0] + f[0] * long, from[1] + f[1] * long];
        if let Some(n) = land.roads.near(q[0], q[1]).into_iter().find(|n| n.out < 0.1 && n.road.map_or(true, |r| land.on_deck(r, n.s).is_none() && land.in_bore(r, n.s).is_none())) {
            break n.y;
        }
        long += 0.5;
        if long > 30.0 {
            return None;
        }
    };
    if long < 1.0 {
        return None;
    }
    // back beside the house too: room for a car
    let back = (2.0 * pad.half[1]).min(6.0);
    let hl = (back + long + 0.3) * 0.5;
    let (m, rise) = (hl - back, (e - pad.y) / long);
    Some(Pad { c: [from[0] + f[0] * m, from[1] + f[1] * m], fwd: f, half: [1.45, hl], y: pad.y + rise * m, rise, start: -m, kind: Some(kind) })
}

/// White lines between the cars of the parking places on paved yards.
/// `h` = the ground's height at a point.
pub fn bays(p: &Project, land: &Land, h: &dyn Fn(f32, f32) -> Option<f32>) -> Buf {
    let mut b = Buf::default();
    // (the cars of a car park stand in bays too: those with `"bay": true`)
    let full: Vec<(V3, f32)> = p.of_kind("parked_car").filter(|o| o.b("bay") == Some(true)).map(|o| (o.pos, o.yaw)).collect();
    for l in p.of_kind("freeroam_place").filter(|o| matches!(o.s("type").unwrap_or("parking"), "parking" | "")).map(|o| o.spots()).chain([full]) {
        let spots: Vec<(V3, f32)> = l.into_iter().filter(|(q, _)| land.spot(q[0], q[2]).out > 0.5 && matches!(land.kind(q[0], q[2]), 6 | 7)).collect();
        let mut done: Vec<[f32; 2]> = Vec::new();
        for (k, (q, yaw)) in spots.iter().enumerate() {
            let f = v::heading(*yaw);
            let x = v::left_of(f);
            // half way to the neighbour, else 1.35 m from the car's middle
            let gap = spots.iter().enumerate().filter(|(j, s)| *j != k && (s.1 - yaw).abs() < 1.0).map(|(_, s)| { let d = v::sub(s.0, *q); (v::dot(d, x), v::dot(d, f)) }).filter(|d| d.1.abs() < 1.5 && d.0.abs() < 3.6 && d.0.abs() > 2.0);
            let (mut l, mut r) = (1.35f32, -1.35f32);
            for (u, _) in gap {
                if u > 0.0 { l = u * 0.5 } else { r = u * 0.5 }
            }
            for u in [l, r] {
                let c = [q[0] + x[0] * u, q[2] + x[2] * u];
                if done.iter().any(|d| (d[0] - c[0]).hypot(d[1] - c[1]) < 0.4) {
                    continue;
                }
                done.push(c);
                let at = |a: f32, w: f32| -> Option<V3> { let p = [c[0] + x[0] * a + f[0] * w, c[1] + x[2] * a + f[2] * w]; Some([p[0], h(p[0], p[1])? + 0.012, p[1]]) };
                for s in 0..5 {
                    let (w0, w1) = (-2.6 + s as f32, -1.6 + s as f32);
                    if let (Some(a), Some(b0), Some(c0), Some(d)) = (at(0.05, w0), at(0.05, w1), at(-0.05, w1), at(-0.05, w0)) {
                        // (whichever way round faces up)
                        let up = v::cross(v::sub(b0, a), v::sub(d, a))[1] > 0.0;
                        b.face(&if up { [a, b0, c0, d] } else { [d, c0, b0, a] }, 1.0);
                    }
                }
            }
        }
    }
    b
}

/// Move the things of a project with the ground under them.
pub fn shift(p: &mut Project, before: &dyn Fn(f32, f32) -> f32, after: &dyn Fn(f32, f32) -> f32) {
    let d = |x: f32, z: f32| after(x, z) - before(x, z);
    for o in &mut p.objects {
        if matches!(o.kind.as_str(), "tv_camera" | "flyover_camera" | "light" | "sound") || o.b("float") == Some(true) {
            continue;
        }
        o.pos[1] += d(o.pos[0], o.pos[2]);
        for key in ["points", "spots"] {
            let Some(serde_json::Value::Array(a)) = o.more.get_mut(key) else { continue };
            for q in a {
                let Some(q) = q.as_array_mut().filter(|q| q.len() >= 3) else { continue };
                if let (Some(x), Some(y), Some(z)) = (q[0].as_f64(), q[1].as_f64(), q[2].as_f64()) {
                    q[1] = serde_json::json!(y as f32 + d(x as f32, z as f32));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::project::{Ground, Node, Road};
    use crate::map::roads::{self, Index};

    #[test]
    fn a_house_and_a_car_park_on_a_slope_stand_level() {
        // a hill rising 25 % to +x, a road along z at x = 0
        let mut g = Ground::flat(400.0, 4.0, 0.0);
        for j in 0..g.nz {
            for i in 0..g.nx {
                g.h[j * g.nx + i] = 0.25 * (g.x0 + i as f32 * g.cell);
            }
        }
        let mut p = Project { roads: vec![Road { id: "r".into(), nodes: [-150.0f32, 0.0, 150.0].iter().map(|z| Node { pos: [0.0, 0.0, *z], width: 7.0, ..Default::default() }).collect(), ..Default::default() }], ..Default::default() };
        p.objects.push(serde_json::from_str(r#"{"id":"h","kind":"prop","pos":[30,7.5,0],"yaw":-90,"asset":"house_a"}"#).unwrap());
        p.objects.push(serde_json::from_str(r#"{"id":"f","kind":"prop","pos":[42,10.5,3],"yaw":0,"asset":"bench"}"#).unwrap());
        p.objects.push(serde_json::from_str(r#"{"id":"c","kind":"freeroam_place","pos":[24,6,80],"yaw":0,"name":"P","type":"parking","spots":[[22,5.5,80,0],[25,6.25,80,0],[28,7,80,0]]}"#).unwrap());
        let rs = roads::build(&p);
        let ix = Index::new(&rs, 75.0);
        let mut land = Land::new(g, &ix);
        let pads = find(&p, &land);
        assert_eq!(pads.len(), 3, "house, drive, yard: {pads:?}");
        let old = Land::new(land.ground.clone(), &ix);
        land.pads = Pads::new(pads);
        shift(&mut p, &|x, z| old.height(x, z), &|x, z| land.height(x, z));
        let (lo, hi) = wants("house_a").unwrap();
        let y = p.objects[0].pos[1];
        for x in [lo[0], hi[0]] {
            for z in [lo[2], hi[2]] {
                let q = v::place([x, 0.0, z], p.objects[0].pos, -90.0, 1.0);
                assert!((land.height(q[0], q[2]) - y).abs() < 0.02);
            }
        }
        // the bench went along with its ground
        let b = p.objects[1].pos;
        assert!((b[1] - land.height(b[0], b[2])).abs() < 0.02);
        for (q, _) in p.objects[2].spots() {
            assert!((q[1] - land.height(q[0], q[2])).abs() < 0.02 && land.kind(q[0], q[2]) == 6);
            assert!((land.height(q[0] + 1.0, q[2] - 2.4) - q[1]).abs() < 0.02);
        }
        // one can drive there: no step between the road and the yard
        let mut last = land.height(4.0, 80.0);
        for k in 0..70 {
            let y = land.height(4.0 + k as f32 * 0.25, 80.0);
            assert!((y - last).abs() < 0.08, "step at {k}");
            last = y;
        }
        assert!(bays(&p, &land, &|x, z| Some(land.height(x, z))).tris() >= 40);
        // far away nothing changed
        assert_eq!(land.height(150.0, -150.0), old.height(150.0, -150.0));
    }

    /// Houses 20 m up a slope over a street: on the street's other side the
    /// land stays what it was.
    #[test]
    fn a_terrace_ends_at_the_street_under_it() {
        let mut g = Ground::flat(400.0, 4.0, 0.0);
        for k in 0..g.h.len() {
            let x = g.x0 + (k % g.nx) as f32 * g.cell;
            g.h[k] = ((x - 8.0) * 1.2).clamp(0.0, 20.0);
        }
        let mut p = Project { roads: vec![Road { id: "r".into(), nodes: [-150.0f32, 0.0, 150.0].iter().map(|z| Node { pos: [0.0, 0.0, *z], width: 6.0, ..Default::default() }).collect(), ..Default::default() }], ..Default::default() };
        for z in [-40, -20, 0, 20, 40] {
            p.objects.push(serde_json::from_str(&format!(r#"{{"id":"h{z}","kind":"prop","pos":[36,20,{z}],"yaw":-90,"asset":"house_a","stretch":[1,1,1]}}"#)).unwrap());
        }
        let rs = roads::build(&p);
        let ix = Index::new(&rs, 75.0);
        let was = Land::new(g.clone(), &ix);
        let pads: Vec<Pad> = find(&p, &was).into_iter().map(|mut q| { q.y = 20.0; q }).collect();
        let (mut old, mut land) = (Land::new(g.clone(), &ix), Land::new(g, &ix));
        old.pads = Pads::new(pads.clone());
        land.pads = Pads::new(pads).ending(&was);
        let most = |l: &Land| (-30..=30).flat_map(|z| (-20..=-6).map(move |x| (x as f32, z as f32))).map(|(x, z)| l.height(x, z)).fold(0.0f32, f32::max);
        assert!(most(&old) > 0.5, "{}", most(&old));
        assert!(most(&land) < 0.05, "{}", most(&land));
        // (and the houses still stand level)
        assert!((land.height(36.0, 0.0) - 20.0).abs() < 0.05);
    }

    /// What makes the ground at a place of a map: its own height, with the
    /// roads, with the pads.
    #[test]
    #[ignore = "the ground round ACECONV_AT=x,z in ACECONV_GAPS_OF=<project folder>"]
    fn ground_at() {
        let p = Project::read(std::path::Path::new(&std::env::var("ACECONV_GAPS_OF").unwrap())).unwrap();
        let (x, z) = std::env::var("ACECONV_AT").ok().and_then(|v| v.split_once(',').map(|(a, b)| (a.parse::<f32>().unwrap(), b.parse::<f32>().unwrap()))).unwrap();
        let rs = super::super::roads::build(&p);
        let ix = super::super::roads::Index::new(&rs, 75.0);
        let of = || Land::new(super::super::project::Ground::read(&p.dir, p.terrain.as_ref().unwrap()).unwrap(), &ix);
        let (was, mut land) = (of(), of());
        land.pads = Pads::new(find(&p, &was)).ending(&was);
        for (name, f) in [("own", &(|x, z| was.ground.height(x, z)) as &dyn Fn(f32, f32) -> f32), ("with roads", &|x, z| was.height(x, z)), ("with pads", &|x, z| land.height(x, z))] {
            println!("{name}");
            for j in -6..=6 {
                println!("  z {:5.0}: {}", z + j as f32 * 4.0, (-8..=8).map(|i| format!("{:6.1}", f(x + i as f32 * 4.0, z + j as f32 * 4.0))).collect::<String>());
            }
        }
        let s = was.spot(x, z);
        for q in land.pads.near(x, z) {
            let w = (2.1 * (q.at(x, z) - s.y).abs()).clamp(BLEND, FAR);
            if q.out(x, z) < w {
                println!("pad y {:.1} rise {:.2} half {:?} at {:?} out {:.1} wide {:.1}", q.y, q.rise, q.half, q.c, q.out(x, z), w);
            }
        }
    }

    /// How long asking for the ground takes.
    #[test]
    #[ignore = "times the ground of ACECONV_GAPS_OF=<project folder>"]
    fn ground_speed() {
        let p = Project::read(std::path::Path::new(&std::env::var("ACECONV_GAPS_OF").unwrap())).unwrap();
        let rs = super::super::roads::build(&p);
        let ix = super::super::roads::Index::new(&rs, 75.0);
        let of = || Land::new(super::super::project::Ground::read(&p.dir, p.terrain.as_ref().unwrap()).unwrap(), &ix);
        let (was, mut land) = (of(), of());
        let t = std::time::Instant::now();
        let l = find(&p, &was);
        println!("find {:.2} s, {} pads", t.elapsed().as_secs_f32(), l.len());
        let t = std::time::Instant::now();
        land.pads = Pads::new(l).ending(&was);
        println!("ending {:.2} s", t.elapsed().as_secs_f32());
        println!("pads a cell: mean {:.0}, most {}", land.pads.at.values().map(|v| v.len()).sum::<usize>() as f32 / land.pads.at.len() as f32, land.pads.at.values().map(|v| v.len()).max().unwrap());
        // (one thread, over the town's middle)
        for (name, f) in [("own", &(|x, z| was.ground.height(x, z)) as &dyn Fn(f32, f32) -> f32), ("near roads", &|x, z| ix.near(x, z).len() as f32), ("with roads", &|x, z| was.height(x, z)), ("with pads", &|x, z| land.height(x, z)), ("kind", &|x, z| land.kind(x, z) as f32)] {
            let t = std::time::Instant::now();
            let mut sum = 0.0f64;
            for k in 0..400_000u32 {
                sum += f((k % 800) as f32 * 1.3 - 520.0, (k / 800) as f32 * 2.1 - 520.0) as f64;
            }
            println!("{name}: {:.2} us ({sum:.3})", t.elapsed().as_secs_f64() * 1e6 / 400_000.0);
        }
    }
}
