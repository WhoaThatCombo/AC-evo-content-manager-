//! Reads road actors, crossings and a `traffic.roadcache` back and checks
//! that they belong together the way the game wants them: used on what we
//! write, and on Eifel to prove the rules (`aceconv traffic-check`).

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Context, Result};

use crate::io::pb::{Msg, Val};

type P = [f64; 3];

/// One marker: where it is (node + share of the way), strips 0..=5 of the
/// right and the left side, which of them are emergency lanes, camber.
#[derive(Clone, Debug)]
struct Marker {
    u: f64,
    w: [[f64; 6]; 2],
    emergency: [[bool; 6]; 2],
    camber: f64,
    /// MarkerInterpolation: 0 smooth, 1 linear, 2 none
    how: u64,
    dirt: bool,
}

#[derive(Clone, Debug)]
pub struct RoadActor {
    pub name: String,
    pub id: u64,
    /// node, handle back, handle on
    nodes: Vec<[P; 3]>,
    markers: Vec<Marker>,
    /// 0 two way, 1 forward, 2 backward, 3 closed
    pub flow: u64,
}

/// {road, at its beginning, left, strip} twice
pub type Conn = [(u64, bool, bool, u64); 2];

#[derive(Clone, Debug)]
pub struct Crossing {
    pub name: String,
    pub id: u64,
    pub pos: P,
    /// what traffic drives: the ai_connections, or without any the render ones
    pub conns: Vec<Conn>,
}

fn fixed(m: &Msg, f: u32) -> u64 {
    match m.get(f) {
        Some(Val::F64(b)) => u64::from_le_bytes(*b),
        _ => 0,
    }
}

fn vec(m: &Msg) -> P {
    [1, 2, 3].map(|i| m.f32(i).unwrap_or(0.0) as f64)
}

/// Every road and crossing of a scene.
pub fn read_scene(b: &[u8]) -> Result<(Vec<RoadActor>, Vec<Crossing>)> {
    let (mut roads, mut xs) = (Vec::new(), Vec::new());
    for v in Msg::parse(b)?.all(2) {
        let Val::Bytes(b) = v else { continue };
        let e = Msg::parse(b)?;
        let Some(a) = e.sub(50) else { continue };
        let pos = e.sub(4).and_then(|t| t.sub(1)).map(|p| vec(&p)).unwrap_or_default();
        let name = e.str(1).unwrap_or_default();
        if let Some(s) = a.sub(108) {
            let mut r = RoadActor { name, id: fixed(&e, 12), nodes: vec![], markers: vec![], flow: s.sub(31).and_then(|t| t.varint(1)).unwrap_or(0) };
            for (i, n) in s.sub(1).unwrap_or_default().subs(3).iter().enumerate() {
                let p = n.sub(1).and_then(|t| t.sub(1)).map(|p| vec(&p)).unwrap_or_default();
                let h = |f: u32| n.sub(f).map(|p| vec(&p)).unwrap_or_default();
                r.nodes.push([[p[0] + pos[0], p[1] + pos[1], p[2] + pos[2]], h(10), h(11)]);
                for m in n.subs(12) {
                    let Some(road) = m.sub(100) else { continue };
                    let mut k = Marker { u: i as f64 + m.f32(1).unwrap_or(0.0) as f64, w: [[0.0; 6]; 2], emergency: [[false; 6]; 2],
                                         camber: road.f32(1).unwrap_or(0.0) as f64, how: road.varint(73).unwrap_or(0),
                                         // (by surface or by the first lane's material)
                                         dirt: road.varint(75) == Some(3) || road.sub(72).and_then(|m| m.sub(1)).and_then(|m| m.str(3)).map_or(false, |m| m.to_lowercase().contains("dirt")) };
                    let (ws, ts) = (road.sub(70).unwrap_or_default(), road.sub(76).unwrap_or_default());
                    for side in 0..2 {
                        let w = ws.sub(side as u32 + 1).unwrap_or_default();
                        let t = ts.sub(side as u32 + 1).unwrap_or_default();
                        for strip in 0..6 {
                            k.w[side][strip] = w.f32(strip as u32 + 1).unwrap_or(0.0) as f64;
                        }
                        // LaneTypes: f1..3 lanes 1..3, f4 inner turn, f5 outer turn
                        for (f, strip) in [(1, 2), (2, 3), (3, 4), (4, 1), (5, 5)] {
                            k.emergency[side][strip] = t.varint(f) == Some(1);
                        }
                    }
                    r.markers.push(k);
                }
            }
            r.markers.sort_by(|a, b| a.u.total_cmp(&b.u));
            if r.nodes.len() > 1 && !r.markers.is_empty() {
                roads.push(r);
            }
        } else if let Some(x) = a.sub(136) {
            let read = |f: u32| -> Vec<Conn> {
                x.subs(f).iter().map(|c| [0, 4].map(|k| (fixed(c, k + 1), c.varint(k + 2) == Some(1), c.varint(k + 3) == Some(1), c.varint(k + 4).unwrap_or(0)))).collect()
            };
            let ai = read(4);
            xs.push(Crossing { name, id: fixed(&e, 12), pos, conns: if ai.is_empty() { read(2) } else { ai } });
        }
    }
    Ok((roads, xs))
}

impl RoadActor {
    /// Does this lane drive from the start to the end?
    pub fn along(&self, left: bool) -> bool {
        match self.flow {
            1 => true,
            2 => false,
            _ => !left,
        }
    }

    /// The part of the road (node + share) a strip is a lane on, by the
    /// server's rule: at least 2.5 m wide at the end cars arrive at, back to
    /// the first narrower marker; emergency lanes never.
    fn span(&self, left: bool, strip: usize) -> Option<(f64, f64)> {
        let s = left as usize;
        if self.flow == 3 || self.markers.iter().any(|m| m.emergency[s][strip]) {
            return None;
        }
        // a dirt road (by its first marker) with one lane each way is
        // closed to traffic
        let count = |s: usize| (1..6).filter(|&k| self.markers.iter().any(|m| m.w[s][k] > 0.0)).count();
        if self.markers[0].dirt && count(0).max(count(1)) < 2 {
            return None;
        }
        // the first and the last marker also stand at the road's ends
        let mut m: Vec<(f64, bool)> = self.markers.iter().map(|m| (m.u, m.w[s][strip] >= super::traffic::MIN_LANE - 1e-4)).collect();
        m.insert(0, (0.0, m[0].1));
        m.push(((self.nodes.len() - 1) as f64, m[m.len() - 1].1));
        if self.along(left) {
            let k = m.iter().rposition(|x| !x.1).map_or(0, |i| i + 1);
            (m.len() - k >= 2).then(|| (m[k].0, m[m.len() - 1].0))
        } else {
            let k = m.iter().position(|x| !x.1).unwrap_or(m.len());
            (k >= 2).then(|| (0.0, m[k - 1].0))
        }
    }

    /// The lane's line: (position, up).
    pub fn lane(&self, left: bool, strip: usize) -> Option<Vec<(P, P)>> {
        let (lo, hi) = self.span(left, strip)?;
        let (s, side) = (left as usize, if left { -1.0 } else { 1.0 });
        let mut out = Vec::new();
        for i in 0..self.nodes.len() - 1 {
            let (a, b) = (&self.nodes[i], &self.nodes[i + 1]);
            let add = |a: P, b: P| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
            let (p0, p1, p2, p3) = (a[0], add(a[0], a[2]), add(b[0], b[1]), b[0]);
            let l = (0..3).map(|k| (p3[k] - p0[k]).powi(2)).sum::<f64>().sqrt();
            let n = (l * 3.0).ceil().max(3.0) as usize;
            for j in usize::from(i > 0)..=n {
                let t = j as f64 / n as f64;
                let u = i as f64 + t;
                if u < lo - 1e-9 || u > hi + 1e-9 {
                    continue;
                }
                let q = 1.0 - t;
                let p = [0, 1, 2].map(|k| q * q * q * p0[k] + 3.0 * q * q * t * p1[k] + 3.0 * q * t * t * p2[k] + t * t * t * p3[k]);
                let d = [0, 1, 2].map(|k| q * q * (p1[k] - p0[k]) + 2.0 * q * t * (p2[k] - p1[k]) + t * t * (p3[k] - p2[k]));
                let k = self.markers.partition_point(|m| m.u <= u).max(1) - 1;
                let (a, b) = (&self.markers[k], &self.markers[(k + 1).min(self.markers.len() - 1)]);
                let mut e = if b.u > a.u { ((u - a.u) / (b.u - a.u)).clamp(0.0, 1.0) } else { 0.0 };
                e = match a.how { 0 => e * e * (3.0 - 2.0 * e), 1 => e, _ => 0.0 };
                let off = |m: &Marker| m.w[s][..strip].iter().sum::<f64>() + m.w[s][strip] * 0.5;
                let o = side * (off(a) + (off(b) - off(a)) * e);
                let tan = (a.camber + (b.camber - a.camber) * e).to_radians().tan();
                let h = d[0].hypot(d[2]).max(1e-9);
                let r = [-d[2] / h, d[0] / h];
                out.push(([p[0] + r[0] * o, p[1] - o * tan, p[2] + r[1] * o], [r[0], -tan, r[1]]));
            }
        }
        (out.len() > 1).then_some(out)
    }
}

/// A line of the cache: (id, strip or movement, left), points of 10 numbers.
pub type Chain = ((u64, u64, bool), Vec<[f32; 10]>);

/// (lanes, paths through crossings), in file order.
pub fn read_cache(b: &[u8]) -> Result<(Vec<Chain>, Vec<Chain>)> {
    let m = Msg::parse(b)?;
    let (mut lanes, mut paths) = (Vec::new(), Vec::new());
    for f in &m.fields {
        let Val::Bytes(b) = &f.val else { bail!("field {} is not a message", f.num) };
        let x = Msg::parse(b)?;
        let k = x.sub(1).context("an entry without a key")?;
        let q = x.sub(2).context("an entry without points")?;
        let raw = q.bytes(1).unwrap_or(&[]);
        if raw.len() % 40 != 0 {
            bail!("{} bytes of points", raw.len());
        }
        let pts = raw.chunks_exact(40).map(|c| { let mut p = [0f32; 10]; for (i, v) in c.chunks_exact(4).enumerate() { p[i] = f32::from_le_bytes([v[0], v[1], v[2], v[3]]); } p }).collect();
        let key = (k.varint(1).unwrap_or(0), k.varint(2).unwrap_or(0), k.varint(3) == Some(1));
        match f.num {
            1 => lanes.push((key, pts)),
            2 => paths.push((key, pts)),
            n => bail!("unknown field {n}"),
        }
    }
    Ok((lanes, paths))
}

fn point(p: &[f32; 10]) -> P {
    [p[1] as f64, p[2] as f64, p[3] as f64]
}

fn far(a: P, b: P) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

/// How far the points of a cached line are from a lane: (across, up), the worst.
fn apart(pts: &[[f32; 10]], lane: &[(P, P)]) -> (f64, f64) {
    let (mut across, mut up) = (0.0f64, 0.0f64);
    let mut at = 0usize;
    for q in pts {
        let q = point(q);
        let d = |i: usize| (lane[i].0[0] - q[0]).powi(2) + (lane[i].0[2] - q[2]).powi(2);
        let near = (at.saturating_sub(5)..(at + 60).min(lane.len())).min_by(|&a, &b| d(a).total_cmp(&d(b))).unwrap_or(0);
        at = near;
        let (a, b) = (lane[near.saturating_sub(1)].0, lane[(near + 1).min(lane.len() - 1)].0);
        let t = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let h = t[0].hypot(t[2]).max(1e-9);
        let v = [q[0] - lane[near].0[0], q[1] - lane[near].0[1], q[2] - lane[near].0[2]];
        across = across.max(((v[0] * -t[2] + v[2] * t[0]) / h).abs());
        up = up.max((v[1] - t[1] / h * ((v[0] * t[0] + v[2] * t[2]) / h)).abs());
    }
    (across, up)
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub lanes: usize,
    pub paths: usize,
    /// lanes the rules give but the cache has not, and the other way round
    pub missing: Vec<String>,
    pub extra: Vec<String>,
    /// worst distance between a cached lane and the road actor's (m): across, up
    pub across: f64,
    pub up: f64,
    /// movements without a path, against the traffic, or whose path does not
    /// start and end at its lanes
    pub bad_movements: Vec<String>,
    /// arriving lanes without a way on
    pub dead_ends: Vec<String>,
}

impl Report {
    pub fn clean(&self) -> bool {
        self.missing.is_empty() && self.extra.is_empty() && self.bad_movements.is_empty() && self.dead_ends.is_empty() && self.across < 0.1 && self.up < 0.1
    }
}

/// Check a scene and its cache against each other. The ids must be equal
/// (true for actors in the main scene).
pub fn check(scene: &[u8], cache: &[u8]) -> Result<Report> {
    let (roads, xs) = read_scene(scene)?;
    let (lanes, paths) = read_cache(cache)?;
    let mut r = Report { lanes: lanes.len(), paths: paths.len(), ..Default::default() };
    let by_id: BTreeMap<u64, &RoadActor> = roads.iter().map(|x| (x.id, x)).collect();
    if by_id.len() != roads.len() {
        bail!("two roads share an id");
    }
    let mut want: BTreeSet<(u64, u64, bool)> = BTreeSet::new();
    for a in &roads {
        for left in [false, true] {
            want.extend((1..6).filter(|&s| a.span(left, s).is_some()).map(|s| (a.id, s as u64, left)));
        }
    }
    let mut have: BTreeMap<(u64, u64, bool), &Vec<[f32; 10]>> = BTreeMap::new();
    for (k, pts) in &lanes {
        let name = by_id.get(&k.0).map_or("?", |a| &a.name);
        if pts.len() < 4 || pts.windows(2).any(|w| !(w[1][0] > w[0][0])) || pts.iter().flatten().any(|x| !x.is_finite()) {
            bail!("{name} strip {}: bad points", k.1);
        }
        match by_id.get(&k.0).and_then(|a| a.lane(k.2, k.1 as usize)) {
            Some(l) => {
                let (a, u) = apart(pts, &l);
                r.across = r.across.max(a);
                r.up = r.up.max(u);
            }
            None => r.extra.push(format!("{name} strip {} {}", k.1, if k.2 { "left" } else { "right" })),
        }
        if have.insert(*k, pts).is_some() {
            bail!("{name} strip {} twice", k.1);
        }
    }
    for k in want.iter().filter(|k| !have.contains_key(k)) {
        r.missing.push(format!("{} strip {} {}", by_id[&k.0].name, k.1, if k.2 { "left" } else { "right" }));
    }
    let path: BTreeMap<(u64, u64), &Vec<[f32; 10]>> = paths.iter().map(|(k, p)| ((k.0, k.1), p)).collect();
    // (lane, at the road's start) with a way on
    let mut goes: BTreeSet<((u64, u64, bool), bool)> = BTreeSet::new();
    for x in &xs {
        for (i, c) in x.conns.iter().enumerate() {
            let lane = |e: &(u64, bool, bool, u64)| have.get(&(e.0, e.3, e.2)).map(|p| (by_id[&e.0].along(e.2) != e.1, point(&p[if e.1 { 0 } else { p.len() - 1 }])));
            let what = || format!("{} movement {i}", x.name);
            let (Some(a), Some(b)) = (lane(&c[0]), lane(&c[1])) else { r.bad_movements.push(format!("{}: no such lane", what())); continue };
            if !a.0 || b.0 {
                r.bad_movements.push(format!("{}: against the traffic", what()));
                continue;
            }
            match path.get(&(x.id, i as u64)) {
                None => r.bad_movements.push(format!("{}: no path in the cache", what())),
                Some(p) if p.len() < 2 || far(point(&p[0]), a.1) > 0.1 || far(point(&p[p.len() - 1]), b.1) > 0.1 => r.bad_movements.push(format!("{}: its path is not where the lanes are", what())),
                _ => {}
            }
            goes.insert(((c[0].0, c[0].3, c[0].2), c[0].1));
        }
    }
    for k in have.keys() {
        let Some(a) = by_id.get(&k.0) else { continue };
        let start = !a.along(k.2);
        if !goes.contains(&(*k, start)) {
            r.dead_ends.push(format!("{} strip {} {}", a.name, k.1, if k.2 { "left" } else { "right" }));
        }
    }
    Ok(r)
}

/// The stock map: rebuild every lane of `roads.scene` with our rules and
/// compare it with the game's own cache. Its roads live in a container, so
/// the ids differ; lanes are matched by where they start and end.
pub fn against_stock(scene: &[u8], cache: &[u8]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let again = Msg::parse(cache)?;
    let mut same = again.encode() == cache;
    for f in again.fields.iter().take(400) {
        if let Val::Bytes(b) = &f.val {
            same &= Msg::parse(b)?.encode() == *b;
        }
    }
    out.push(format!("read and written again: {}", if same { "the same bytes" } else { "DIFFERENT" }));
    let (roads, xs) = read_scene(scene)?;
    let (lanes, paths) = read_cache(cache)?;
    let mut mine: Vec<(usize, bool, usize, Vec<(P, P)>)> = Vec::new();
    for (i, a) in roads.iter().enumerate() {
        for left in [false, true] {
            for s in 1..6 {
                if let Some(l) = a.lane(left, s) {
                    mine.push((i, left, s, l));
                }
            }
        }
    }
    let mut used = vec![false; mine.len()];
    let (mut across, mut up): (Vec<f64>, Vec<f64>) = (vec![], vec![]);
    let mut ids: BTreeMap<u64, usize> = BTreeMap::new();
    let mut lone = Vec::new();
    for (k, pts) in &lanes {
        let (a, b) = (point(&pts[0]), point(&pts[pts.len() - 1]));
        let hit = (0..mine.len()).filter(|&i| !used[i] && mine[i].1 == k.2 && mine[i].2 as u64 == k.1).map(|i| (far(mine[i].3[0].0, a) + far(mine[i].3[mine[i].3.len() - 1].0, b), i)).min_by(|x, y| x.0.total_cmp(&y.0));
        match hit {
            Some((d, i)) if d < 2.5 => {
                used[i] = true;
                let e = apart(pts, &mine[i].3);
                across.push(e.0);
                up.push(e.1);
                ids.insert(k.0, mine[i].0);
            }
            _ => lone.push(format!("strip {} {} at {:.0?}", k.1, if k.2 { "left" } else { "right" }, a)),
        }
    }
    let pct = |v: &mut Vec<f64>, q: f64| { v.sort_by(|a, b| a.total_cmp(b)); v.get(((v.len().max(1) - 1) as f64 * q) as usize).copied().unwrap_or(0.0) };
    out.push(format!("lanes: {} in the cache, {} by our rules, {} the same", lanes.len(), mine.len(), across.len()));
    out.push(format!("worst distance per lane: across {:.3} m (half of them), {:.3} m (9 of 10); up {:.3} m, {:.3} m", pct(&mut across, 0.5), pct(&mut across, 0.9), pct(&mut up, 0.5), pct(&mut up, 0.9)));
    out.push(format!("only in the cache: {lone:?}"));
    out.push(format!("only by our rules: {:?}", mine.iter().zip(&used).filter(|x| !x.1).map(|((i, l, s, p), _)| format!("{} strip {s} {} ({:.0} m)", roads[*i].name, if *l { "left" } else { "right" }, far(p[0].0, p[p.len() - 1].0))).collect::<Vec<_>>()));
    // paths: one per movement, numbered as they stand in the crossing
    let mut per: BTreeMap<u64, Vec<(u64, P)>> = BTreeMap::new();
    for (k, p) in &paths {
        let (a, b) = (point(&p[0]), point(&p[p.len() - 1]));
        per.entry(k.0).or_default().push((k.1, [0, 1, 2].map(|i| (a[i] + b[i]) * 0.5)));
    }
    let (mut whole, mut other) = (0, 0);
    for v in per.values() {
        let c = [0, 1, 2].map(|i| v.iter().map(|x| x.1[i]).sum::<f64>() / v.len() as f64);
        let x = xs.iter().min_by(|a, b| far(a.pos, c).total_cmp(&far(b.pos, c)));
        let numbers: BTreeSet<u64> = v.iter().map(|x| x.0).collect();
        if x.map_or(false, |x| numbers.len() == x.conns.len() && *numbers.last().unwrap() as usize == x.conns.len() - 1) { whole += 1 } else { other += 1 }
    }
    out.push(format!("crossings with paths: {}; {whole} have one path per movement of the crossing nearest to them, {other} do not", per.len()));
    Ok(out)
}
