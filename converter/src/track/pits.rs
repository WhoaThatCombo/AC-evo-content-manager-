//! Pit lane: the AC1 pit lane trimmed to where it leaves / rejoins the
//! ideal line, and `containers\pitlane_zones_<L>.scene`.
//!
//! # Format (stock, the 22 pitlane_zones containers of 17 tracks)
//!
//! Zone entities (f50.f112 ZoneActorData {f30 debug {f1 0.05, f3 3},
//! f1000 ZoneData {f1 one ZoneGeometricData {f1 corner transforms, f21
//! colour (empty), f22 render height 0.8}, f2 instances}}), four per
//! layout:
//! - `pitlane_entry`: instance f101 Pitlane {} (type Entry = 0);
//! - `pitlane_main`: f101 {f1 3} (Main) and f111 SpeedLimit {f1 command
//!   "pitlane"} - the limiter;
//! - `pitlane_exit`: f101 {f1 1} (Exit);
//! - `safety_car_line_2`: f114 SafetyCarLine {f1 2}, a 4-corner quad.
//! Polygons have 4..31 corners. The Container entity declares `Zone`,
//! `pitlane`, `safety_car_line`, `speed_limit`; the rows list the
//! container with the layout in Race, Time Attack and Hotstint. No stock
//! track uses Pitbox zones: pit stops use the Start Pos slots (type 4 in
//! the lane, type 5 boxes; stock monza: slots 8 m off the pit spline).
//! Stock pit splines start and end within 0..6 m of the ideal line, with
//! 0..290 m running along it.
//!
//! # Ours
//!
//! - Trim: the AC1 pit lane is cut 30 m before it first leaves the ideal
//!   line (more than 2.5 m away) and 30 m after it last rejoins it; a lap
//!   recorded behind or before that goes ([`stretch`]).
//! - Main zone: the pit-lane points on AC1 IS_PITLANE surfaces (first to
//!   last); without such surfaces, from 20 m after the lane is 6 m off the
//!   ideal line to 20 m before it comes back. Entry = spline start to the
//!   main zone, exit = main zone to the spline end.
//! - Width: each side reaches to the wall the pit spline measured, 0.2 m
//!   short, clamped to 2.5..7 m; on the side of the track no farther than
//!   the track's edge.
//! - **No zone may touch the racing line.** On brands_hatch, laguna_seca,
//!   imola, monza and spa not one point of the ideal line lies in an entry,
//!   main or exit zone (the nearest passes 0.9 to 14.8 m beside it), though
//!   the pit spline itself starts on the line: the entry zone begins where
//!   the lane is 3 to 11 m away from it. Ours began with the spline and lay
//!   over the line for 50 to 240 m: the game then takes every car that goes
//!   by for one entering the pits, and its AI drives in and stays there
//!   (seen in a race: seven of seven cars after one lap).
//! - Nor may a place of the starting grid lie in one.
//! - Polygons: both edges sampled every 5 m, Douglas-Peucker at 0.5 m, more
//!   where that leaves over 24 corners.
//! - Safety-car line 2: across the ideal line where the pit lane rejoins
//!   it, the ideal line's kerb width + 2 m each side, 1 m deep.

use super::ai::{self, Line};
use super::classes::Kind;
use super::scene::{transform, Entity, SceneBuilder};
use crate::io::pb::{Msg, Val};

/// Heights this far apart are two roads, one over the other.
const OVER: f32 = 3.0;
const LEAVE: f32 = 2.5;
const KEEP: f32 = 30.0;
const MAX_CORNERS: usize = 24;

/// Where a lane that follows the racing line for this long has left the pits
/// for good.
const APART: f32 = 200.0;

/// The points of a pit lane to keep: its part off the racing line + 30 m each
/// end. `d` = metres off the line, `cum` = metres along the lane. None = it
/// never leaves the line. A recording may go on round the track, up to the
/// pit exit a second time (Zolder: 5,186 m) or begin with a wide line before
/// the pits (mugello): split where it runs on the line for [`APART`], the
/// stretch with the most room between counts. Of 63 AC1 layouts those two
/// have more than one.
pub fn stretch(d: &[f32], cum: &[f32]) -> Option<(usize, usize)> {
    let mut l: Vec<(usize, usize, f32)> = Vec::new();
    for i in (0..d.len()).filter(|&i| d[i] > LEAVE) {
        let room = d[i] * (cum[(i + 1).min(d.len() - 1)] - cum[i]);
        match l.last_mut() {
            Some(g) if cum[i] - cum[g.1] < APART => *g = (g.0, i, g.2 + room),
            _ => l.push((i, i, room)),
        }
    }
    let &(first, last, _) = l.iter().max_by(|a, b| a.2.total_cmp(&b.2))?;
    let s = (0..=first).rev().find(|&i| cum[first] - cum[i] >= KEEP).unwrap_or(0);
    let e = (last..d.len()).find(|&i| cum[i] - cum[last] >= KEEP).unwrap_or(d.len() - 1);
    Some((s, e))
}

/// Cut the AC1 pit lane to its part off the ideal line (+ 30 m each end).
pub fn trim(pit: &[[f32; 3]], ideal: &Line) -> Vec<[f32; 3]> {
    if pit.len() < 4 || ideal.samples.is_empty() {
        return pit.to_vec();
    }
    let d: Vec<f32> = pit.iter().map(|p| ideal.nearest(*p).1).collect();
    let mut cum = vec![0.0f32; pit.len()];
    for i in 1..pit.len() {
        cum[i] = cum[i - 1] + ai::dist3(pit[i - 1], pit[i]);
    }
    match stretch(&d, &cum) {
        Some((s, e)) => pit[s..=e].to_vec(),
        None => pit.to_vec(),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Zones {
    /// pit sample index ranges (inclusive)
    pub entry: (usize, usize),
    pub main: (usize, usize),
    pub exit: (usize, usize),
    pub polygons: Vec<(String, Vec<[f32; 3]>)>,
    pub sc_line: Option<Vec<[f32; 3]>>,
    pub main_from_surfaces: bool,
    pub main_length: f32,
}

/// Which of `pts` lie in a zone's outline, on its level.
pub fn inside(poly: &[[f32; 3]], pts: &[[f32; 3]]) -> Vec<usize> {
    if poly.len() < 3 {
        return Vec::new();
    }
    let (lo, hi) = poly.iter().fold(([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]), |a, p| ([0, 1, 2].map(|k| a.0[k].min(p[k])), [0, 1, 2].map(|k| a.1[k].max(p[k]))));
    pts.iter().enumerate().filter(|(_, q)| {
        if q[0] < lo[0] || q[0] > hi[0] || q[2] < lo[2] || q[2] > hi[2] || q[1] < lo[1] - OVER || q[1] > hi[1] + OVER {
            return false;
        }
        let mut c = false;
        let mut j = poly.len() - 1;
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[j]);
            if (a[2] > q[2]) != (b[2] > q[2]) && q[0] < (b[0] - a[0]) * (q[2] - a[2]) / (b[2] - a[2]) + a[0] {
                c = !c;
            }
            j = i;
        }
        c
    }).map(|x| x.0).collect()
}

fn dp(pts: &[[f32; 3]], tol: f32) -> Vec<[f32; 3]> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;
    let mut stack = vec![(0usize, pts.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let (pa, pb) = (pts[a], pts[b]);
        let (dx, dz) = (pb[0] - pa[0], pb[2] - pa[2]);
        let l = (dx * dx + dz * dz).sqrt().max(1e-6);
        let mut best = (0usize, 0.0f32);
        for i in a + 1..b {
            let d = ((pts[i][0] - pa[0]) * dz - (pts[i][2] - pa[2]) * dx).abs() / l;
            if d > best.1 {
                best = (i, d);
            }
        }
        if best.1 > tol {
            keep[best.0] = true;
            stack.push((a, best.0));
            stack.push((best.0, b));
        }
    }
    pts.iter().zip(&keep).filter(|(_, k)| **k).map(|(p, _)| *p).collect()
}

/// At most `n` points of a line, those that matter most for its shape
/// (every k-th one cut a corner of black_cat's main zone to 0.4 m beside
/// the racing line).
fn thin(v: &[[f32; 3]], n: usize) -> Vec<[f32; 3]> {
    let mut tol = 0.5;
    loop {
        let l = dp(v, tol);
        if l.len() <= n.max(2) {
            return l;
        }
        tol *= 1.2;
    }
}

/// How near points come to an outline (m), 0 = one is inside; points on
/// another level do not count.
pub fn nearest_to(poly: &[[f32; 3]], pts: &[[f32; 3]]) -> f32 {
    if !inside(poly, pts).is_empty() {
        return 0.0;
    }
    let n = poly.len();
    let mut best = f32::INFINITY;
    for q in pts {
        for i in 0..n {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
            let l = (dx * dx + dz * dz).max(1e-9);
            let t = (((q[0] - a[0]) * dx + (q[2] - a[2]) * dz) / l).clamp(0.0, 1.0);
            if (a[1] + t * (b[1] - a[1]) - q[1]).abs() < OVER {
                best = best.min((q[0] - a[0] - t * dx).hypot(q[2] - a[2] - t * dz));
            }
        }
    }
    best
}

/// A strip polygon over samples a..=b of `line` (left edge forward, right
/// edge back).
pub fn strip(line: &Line, a: usize, b: usize, width: &dyn Fn(&ai::Sample) -> [f32; 2], every: f32) -> Vec<[f32; 3]> {
    let (mut l, mut r) = (Vec::new(), Vec::new());
    let mut last = f32::NEG_INFINITY;
    for i in a..=b {
        let s = &line.samples[i];
        if s.dist - last < every && i != b {
            continue;
        }
        last = s.dist;
        let x = ai::left_of(s.fwd);
        let w = width(s);
        l.push([s.pos[0] + x[0] * w[0], s.pos[1], s.pos[2] + x[2] * w[0]]);
        r.push([s.pos[0] - x[0] * w[1], s.pos[1], s.pos[2] - x[2] * w[1]]);
    }
    let half = MAX_CORNERS / 2;
    let mut out = thin(&l, half);
    let mut r = thin(&r, half);
    r.reverse();
    out.extend(r);
    out
}

/// The outlines of the entry, main and exit zones round the lane, clear of
/// the racing line and of the places on the `grid`. `main` = the lane's
/// samples under the limiter.
pub fn outlines(pit: &Line, ideal: &Line, main: (usize, usize), grid: &[[f32; 3]]) -> Vec<(String, Vec<[f32; 3]>)> {
    outlines_beside(pit, ideal, main, grid, None)
}

/// How far a place lies outside the edge of the track (m), where that is known.
pub type Beside<'a> = &'a dyn Fn([f32; 3]) -> f32;

fn outlines_beside(pit: &Line, ideal: &Line, main: (usize, usize), grid: &[[f32; 3]], track: Option<Beside>) -> Vec<(String, Vec<[f32; 3]>)> {
    let n = pit.samples.len();
    let mut best: (f32, Vec<(String, Vec<[f32; 3]>)>) = (-1.0, Vec::new());
    for clear in [2.6f32, 3.6, 5.0] {
        // how far a zone may reach to each side of a sample: None = the lane
        // is still too near to the racing line to have one
        let reach = |s: &ai::Sample| -> Option<[f32; 2]> {
            let mut w = [(s.walls[0] - 0.2).clamp(2.5, 7.0), (s.walls[1] - 0.2).clamp(2.5, 7.0)];
            let x = ai::left_of(s.fwd);
            // cars that stand between the lane and the line (black_cat long)
            for q in grid.iter().filter(|q| (q[1] - s.pos[1]).abs() < OVER) {
                let to = [q[0] - s.pos[0], q[2] - s.pos[2]];
                let across = x[0] * to[0] + x[2] * to[1];
                if (to[0].hypot(to[1]).powi(2) - across * across).max(0.0).sqrt() < 6.0 {
                    let side = if across > 0.0 { 0 } else { 1 };
                    w[side] = w[side].min(across.abs() - (clear - 1.4));
                }
            }
            let (k, d) = ideal.nearest(s.pos);
            let q = &ideal.samples[k];
            if (q.pos[1] - s.pos[1]).abs() > OVER {
                return (w[0].min(w[1]) >= 0.8).then_some(w);
            }
            let to = [q.pos[0] - s.pos[0], 0.0, q.pos[2] - s.pos[2]];
            let side = if x[0] * to[0] + x[2] * to[2] > 0.0 { 0 } else { 1 };
            // the track's edge towards the pits, where there is one between
            let y = ai::left_of(q.fwd);
            let edge = q.sides[if y[0] * to[0] + y[2] * to[2] < 0.0 { 0 } else { 1 }];
            let gap = d - edge;
            w[side] = w[side].min(if gap >= 1.2 { gap.min(d - clear) } else { d - clear });
            if let Some(t) = track {
                w[side] = w[side].min(t(s.pos) - 0.3);
            }
            (w[0].min(w[1]) >= 0.8).then_some(w)
        };
        let ok: Vec<bool> = pit.samples.iter().map(|s| reach(s).is_some()).collect();
        // the entry from the last sample too near on, the exit up to the
        // first one
        let first = (0..main.0).rev().find(|&i| !ok[i]).map_or(0, |i| i + 1).min(main.0 - 1);
        let last = (main.1..n).find(|&i| !ok[i]).map_or(n - 1, |i| i - 1).max(main.1 + 1);
        let width = |s: &ai::Sample| reach(s).unwrap_or([0.6, 0.6]);
        let polygons: Vec<(String, Vec<[f32; 3]>)> = [("pitlane_entry", (first, main.0)), ("pitlane_main", main), ("pitlane_exit", (main.1, last))].into_iter().map(|(name, (a, b))| (name.to_string(), strip(pit, a, b, &width, 5.0))).collect();
        let line: Vec<[f32; 3]> = ideal.samples.iter().map(|s| s.pos).collect();
        // cars do not keep to the line exactly: 1.5 m beside it (stock comes
        // as near as 0.9 m)
        let free = polygons.iter().map(|(_, p)| if inside(p, grid).is_empty() { nearest_to(p, &line) } else { 0.0 }).fold(f32::INFINITY, f32::min);
        if free > best.0 {
            best = (free, polygons);
        }
        if free >= 1.5 {
            break;
        }
    }
    best.1
}

/// Flag the lane's samples under the limiter, and only those. On every stock
/// pit lane that has a main zone over it and flags at all (29 of them) they
/// are the points in the zone and the one after it; ours were all flagged,
/// from the racing line on ("pit-limit zone points 0..294" in the game's
/// log, of 318).
pub fn limit(pit: &mut Line, main: (usize, usize)) {
    for (i, s) in pit.samples.iter_mut().enumerate() {
        s.pit = i >= main.0 && i <= main.1;
    }
}

/// The lane's samples under a main zone. Those [`zones`] laid begin and end
/// with a line across the lane right at a sample; for others it is the
/// samples inside and the one after them.
pub fn under(pit: &Line, main: &[[f32; 3]]) -> Option<(usize, usize)> {
    let on = |a: [f32; 3], b: [f32; 3]| -> Option<usize> {
        let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
        let l = dx * dx + dz * dz;
        pit.samples.iter().position(|s| {
            let (x, z) = (s.pos[0] - a[0], s.pos[2] - a[2]);
            let t = if l > 0.0 { ((x * dx + z * dz) / l).clamp(0.0, 1.0) } else { 0.0 };
            (x - t * dx).hypot(z - t * dz) < 0.02 && (s.pos[1] - a[1]).abs() < OVER
        })
    };
    let n = main.len();
    if n < 4 {
        return None;
    }
    if let Some(a) = on(main[n - 1], main[0]) {
        if let Some(b) = (0..n - 1).filter_map(|i| on(main[i], main[i + 1])).filter(|b| *b > a).max() {
            return Some((a, b));
        }
    }
    let l = inside(main, &pit.samples.iter().map(|s| s.pos).collect::<Vec<_>>());
    Some((*l.first()?, (l.last()? + 1).min(pit.samples.len() - 1)))
}

/// Mark the pit samples of the main zone and lay out the polygons.
pub fn zones(pit: &mut Line, ideal: &Line, kinds: &[Kind], grid: &[[f32; 3]]) -> Zones {
    zones_beside(pit, ideal, kinds, grid, None)
}

/// ... with the track's edge known. Where a lane leaves the track both are
/// tarmac and the ground does not tell where the one ends: the main zone
/// began on the track, and who drove past there at speed was punished for
/// speeding in the pits.
pub fn zones_beside(pit: &mut Line, ideal: &Line, kinds: &[Kind], grid: &[[f32; 3]], track: Option<Beside>) -> Zones {
    let n = pit.samples.len();
    let mut z = Zones::default();
    if n < 4 {
        return z;
    }
    let on_pit: Vec<bool> = pit.samples.iter().map(|s| s.surface.map(|k| kinds.get(k) == Some(&Kind::Pit)).unwrap_or(false)).collect();
    let pits = on_pit.iter().filter(|x| **x).count();
    let (ms, me) = if pits >= 5 {
        z.main_from_surfaces = true;
        (on_pit.iter().position(|x| *x).unwrap(), on_pit.iter().rposition(|x| *x).unwrap())
    } else {
        let off: Vec<bool> = pit.samples.iter().map(|s| ideal.nearest(s.pos).1 > 6.0).collect();
        match (off.iter().position(|x| *x), off.iter().rposition(|x| *x)) {
            (Some(a), Some(b)) => {
                let da = pit.samples[a].dist + 20.0;
                let db = pit.samples[b].dist - 20.0;
                let s = pit.samples.iter().position(|x| x.dist >= da).unwrap_or(a);
                let e = pit.samples.iter().rposition(|x| x.dist <= db).unwrap_or(b);
                if s < e { (s, e) } else { (a, b.max(a + 1).min(n - 1)) }
            }
            _ => (n / 4, 3 * n / 4),
        }
    };
    let (ms, me) = match track {
        // the lane's middle is well off the track there
        Some(t) => {
            let off = |i: &usize| t(pit.samples[*i].pos) >= 1.5;
            match ((ms..=me).find(off), (ms..=me).rev().find(off)) { (Some(a), Some(b)) if a < b => (a, b), _ => (ms, me) }
        }
        None => (ms, me),
    };
    let ms = ms.clamp(1, n - 3);
    let me = me.clamp(ms + 1, n - 2);
    z.entry = (0, ms);
    z.main = (ms, me);
    z.exit = (me, n - 1);
    z.main_length = pit.samples[me].dist - pit.samples[ms].dist;
    limit(pit, z.main);
    z.polygons = outlines_beside(pit, ideal, z.main, grid, track);
    // safety-car line 2 where the pit lane rejoins the ideal line
    let (k, _) = ideal.nearest(pit.samples[n - 1].pos);
    let s = &ideal.samples[k];
    let x = ai::left_of(s.fwd);
    let f = [s.fwd[0], 0.0, s.fwd[2]];
    let fl = (f[0] * f[0] + f[2] * f[2]).sqrt().max(1e-6);
    let f = [f[0] / fl, 0.0, f[2] / fl];
    let (wl, wr) = (s.curbs[0] + 2.0, s.curbs[1] + 2.0);
    let c = |w: f32, d: f32| [s.pos[0] + x[0] * w + f[0] * d, s.pos[1], s.pos[2] + x[2] * w + f[2] * d];
    z.sc_line = Some(vec![c(wl, -0.5), c(wl, 0.5), c(-wr, 0.5), c(-wr, -0.5)]);
    z
}

/// ZoneActorData with one polygon and the given instances.
pub fn zone_entity(name: &str, polys: &[Vec<[f32; 3]>], instances: Vec<Msg>) -> Entity {
    let mut zd = Msg::default();
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for poly in polys {
        let mut geo = Msg::default();
        for p in poly {
            geo.push(1, Val::Msg(transform(*p, [0.0; 3], [1.0; 3])));
            lo = [lo[0].min(p[0]), lo[1].min(p[2])];
            hi = [hi[0].max(p[0]), hi[1].max(p[2])];
        }
        geo.push(21, Val::Msg(Msg::default()));
        geo.set_f32(22, 0.8);
        zd.push(1, Val::Msg(geo));
    }
    for i in instances {
        zd.push(2, Val::Msg(i));
    }
    let mut za = Msg::default();
    let mut dbg = Msg::default();
    dbg.set_f32(1, 0.05);
    dbg.set_varint(3, 3);
    za.push(30, Val::Msg(dbg));
    za.push(1000, Val::Msg(zd));
    let mut e = Entity::new(name, "Zone", 112, za);
    if lo[0].is_finite() {
        e.bounds = Some((lo, hi));
    }
    e
}

fn instance(field: u32, body: Msg) -> Msg {
    let mut m = Msg::default();
    m.push(field, Val::Msg(body));
    m
}

/// The pit lane zones (entry, main, exit: instance f101) of a container's
/// scene: name and outline in the world.
pub fn read(scene: &[u8]) -> Vec<(String, Vec<[f32; 3]>)> {
    let v = |m: &Msg| [m.f32(1).unwrap_or(0.0), m.f32(2).unwrap_or(0.0), m.f32(3).unwrap_or(0.0)];
    let Ok(s) = Msg::parse(scene) else { return Vec::new() };
    let mut out = Vec::new();
    for e in s.subs(2) {
        let Some(zd) = e.sub(50).and_then(|a| a.sub(112)).and_then(|z| z.sub(1000)) else { continue };
        if !zd.subs(2).iter().any(|i| i.get(101).is_some()) {
            continue;
        }
        // corners stand in the entity's own axes (stock turns some)
        let t = e.sub(4).unwrap_or_default();
        let (p, r) = (t.sub(1).map(|m| v(&m)).unwrap_or_default(), t.sub(2).map(|m| v(&m)).unwrap_or_default());
        let k = t.sub(3).map(|m| v(&m)).unwrap_or([1.0; 3]);
        let [(sx, cx), (sy, cy), (sz, cz)] = r.map(|a| a.to_radians().sin_cos());
        for g in zd.subs(1) {
            let poly = g.subs(1).iter().map(|c| {
                let c = c.sub(1).map(|m| v(&m)).unwrap_or_default();
                let q = [c[0] * k[0], c[1] * k[1], c[2] * k[2]];
                let q = [q[0], q[1] * cx - q[2] * sx, q[1] * sx + q[2] * cx];
                let q = [q[0] * cy + q[2] * sy, q[1], q[2] * cy - q[0] * sy];
                [q[0] * cz - q[1] * sz + p[0], q[0] * sz + q[1] * cz + p[1], q[2] + p[2]]
            }).collect();
            out.push((e.str(1).unwrap_or_default(), poly));
        }
    }
    out
}

/// Write `pitlane_zones_<stem>`; returns the container stem.
pub fn write(b: &mut SceneBuilder, stem: &str, z: &Zones) -> Option<String> {
    if z.polygons.is_empty() {
        return None;
    }
    let c = format!("pitlane_zones_{stem}");
    for (name, poly) in &z.polygons {
        let mut pl = Msg::default();
        let inst = match name.as_str() {
            "pitlane_main" => {
                pl.set_varint(1, 3);
                let mut sl = Msg::default();
                sl.set_str(1, "pitlane");
                vec![instance(101, pl), instance(111, sl)]
            }
            "pitlane_exit" => {
                pl.set_varint(1, 1);
                vec![instance(101, pl)]
            }
            _ => vec![instance(101, pl)],
        };
        b.add(Some(&c), zone_entity(name, std::slice::from_ref(poly), inst));
    }
    if let Some(sc) = &z.sc_line {
        let mut l = Msg::default();
        l.set_varint(1, 2);
        b.add(Some(&c), zone_entity("safety_car_line_2", std::slice::from_ref(sc), vec![instance(114, l)]));
    }
    for t in ["pitlane", "safety_car_line", "speed_limit"] {
        b.declare(&c, t);
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplify_and_cap() {
        let pts: Vec<[f32; 3]> = (0..100).map(|i| [i as f32, 0.0, 0.0]).collect();
        assert_eq!(dp(&pts, 0.5).len(), 2);
        let wig: Vec<[f32; 3]> = (0..100).map(|i| [i as f32, 0.0, if i % 2 == 0 { 0.0 } else { 3.0 }]).collect();
        assert!((2..=12).contains(&thin(&wig, 12).len()));
        // the one corner stays
        let bend: Vec<[f32; 3]> = (0..100).map(|i| [i as f32, 0.0, (i as f32 - 61.0).max(0.0)]).collect();
        assert_eq!(thin(&bend, 3)[1], [61.0, 0.0, 0.0]);
    }

    #[test]
    fn trims_to_the_lane() {
        // ideal line along x at z = 0; pit lane on the line, then 12 m off, then back
        let ideal_pts: Vec<[f32; 3]> = (0..400).map(|i| [i as f32 * 2.0, 0.0, 0.0]).collect();
        let g = crate::track::ground::Ground::from_triangles(vec![
            crate::track::ground::Tri { v: [[-10.0, 0.0, -50.0], [900.0, 0.0, -50.0], [900.0, 0.0, 50.0]], surface: 0 },
            crate::track::ground::Tri { v: [[-10.0, 0.0, -50.0], [900.0, 0.0, 50.0], [-10.0, 0.0, 50.0]], surface: 0 },
        ], vec![true]);
        let ideal = ai::build(&ideal_pts, false, 2.0, &g, &[Kind::Road], false, None);
        let pit: Vec<[f32; 3]> = (0..400).map(|i| {
            let x = i as f32 * 2.0;
            let z = if (200.0..600.0).contains(&x) { 12.0 } else { 0.0 };
            [x, 0.0, z]
        }).collect();
        let t = trim(&pit, &ideal);
        // the same lane, recorded on: back on the line, and off it once more
        let mut on = pit.clone();
        on.extend((0..400).map(|i| [i as f32 * 2.0, 0.0, if (200..230).contains(&i) { 4.0 } else { 0.0 }]));
        assert_eq!(trim(&on, &ideal), t);
        assert!((160.0..200.0).contains(&t[0][0]) && (600.0..640.0).contains(&t[t.len() - 1][0]), "{:?} {:?}", t[0], t[t.len() - 1]);
        let mut pl = ai::build(&t, false, ai::PIT_STEP, &g, &[Kind::Road], true, None);
        // (one place beside the lane, where the zone would be)
        let grid = [[300.0, 0.0, 8.0], [320.0, 0.0, 4.0]];
        let z = zones(&mut pl, &ideal, &[Kind::Road], &grid);
        assert!(z.polygons.iter().all(|(_, p)| inside(p, &grid).is_empty()));
        assert_eq!(z.polygons.len(), 3);
        assert!(z.polygons.iter().all(|(_, p)| p.len() >= 4 && p.len() <= MAX_CORNERS));
        // no car on the racing line is in the pits
        let line: Vec<[f32; 3]> = ideal.samples.iter().map(|s| s.pos).collect();
        assert!(z.polygons.iter().all(|(_, p)| inside(p, &line).is_empty()));
        assert_eq!(inside(&[[0.0; 3], [4.0, 0.0, 0.0], [4.0, 0.0, 4.0], [0.0, 0.0, 4.0]], &[[1.0, 0.5, 1.0], [5.0, 0.0, 1.0], [1.0, 9.0, 1.0]]), vec![0]);
        // the limiter: the main zone's stretch, no more, and found again
        assert!(z.main.1 - z.main.0 > 50 && z.main.0 > 10 && z.main.1 < pl.samples.len() - 10);
        assert!(pl.samples.iter().enumerate().all(|(i, s)| s.pit == (z.main.0..=z.main.1).contains(&i)));
        assert_eq!(under(&pl, &z.polygons[1].1), Some(z.main));
        let mut b = SceneBuilder::new("t");
        assert_eq!(write(&mut b, "x", &z).as_deref(), Some("pitlane_zones_x"));
        assert_eq!(b.containers["pitlane_zones_x"].scene.entities.len(), 4);
        // (three with a pit lane, one safety car line)
        let back = read(&b.containers["pitlane_zones_x"].scene.encode());
        assert_eq!(back.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["pitlane_entry", "pitlane_main", "pitlane_exit"]);
        assert_eq!(back[1].1, z.polygons[1].1);
    }
}
