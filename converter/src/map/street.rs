//! What makes a road a street: kerbstones along its pavements, parking bays,
//! crossings for people, traffic lights; and lines drawn by the map maker.
//!
//! - A road whose edge is `concrete` has a pavement and gets kerbstones. With
//!   `"parking": true` there are 2.4 m of tarmac to park on between the two,
//!   marked in bays.
//! - At crossings of kind `stop` and `lights` the streets with pavements get
//!   stripes to walk over, at `lights` traffic lights too.
//! - `marking` objects: `points` with a line of `width` m, `color` (white,
//!   yellow, red, blue, rubber = tyre marks), `dash` [on, off] m.

use super::meshout::Buf;
use super::project::Project;
use super::props::Put;
use super::roadmesh::LineColour;
use super::curve::Station;
use super::roads::{surface, BuiltRoad, Edge, Joint, Roads};
use super::terrain::Land;
use super::v::{self, V3};
use crate::track::ground::Ground;

/// Width of the lane to park in.
pub const PARK: f32 = 2.4;
/// Length of a bay.
const BAY: f32 = 6.2;

pub fn parking(r: &BuiltRoad) -> bool {
    !r.race && !r.pit && r.def.extra.get("parking").and_then(|x| x.as_bool()) == Some(true)
}

/// Has the road a pavement on this side?
fn paved(r: &BuiltRoad, st: &Station, left: bool) -> bool {
    !r.race && !r.pit && r.edge(st, left) == Edge::Concrete
}

/// Does a drive, a yard or a crossing road need the kerb lowered here?
fn crossed(land: &Land, x: f32, z: f32) -> bool {
    matches!(land.pads.kind(x, z, 0.0), Some(3 | 6))
}

fn beside(st: &Station, r: &BuiltRoad, left: bool, d: f32) -> V3 {
    let sg = if left { 1.0 } else { -1.0 };
    v::mad(surface(st, sg * st.half, r.race), st.left, sg * d)
}

/// Kerbstones and the bays' lines: (kerbs, lines).
pub fn furnish(roads: &Roads, land: &Land) -> (Buf, Buf) {
    let (mut kerb, mut line) = (Buf::default(), Buf::default());
    for (ri, r) in roads.roads.iter().enumerate() {
        let park = parking(r);
        for p in &r.pieces {
            for left in [true, false] {
                let sg = if left { 1.0f32 } else { -1.0 };
                let d0 = if park { PARK } else { 0.03 };
                // the kerb, broken where something crosses it
                let at = |st: &Station| -> Option<[V3; 4]> {
                    let o = beside(st, r, left, d0 + 0.5);
                    if !paved(r, st, left) || roads.open(ri, left, st.s) || land.on_deck(ri, st.s).is_some() || land.in_bore(ri, st.s).is_some() || crossed(land, o[0], o[2]) || land.roads.near(o[0], o[2]).iter().any(|n| n.road != Some(ri) && n.out < 0.25 && (n.y - o[1]).abs() < 1.0) {
                        return None;
                    }
                    Some([(0.0f32, -0.05f32), (0.015, 0.075), (0.13, 0.085), (0.16, -0.05)].map(|(d, h)| { let q = beside(st, r, left, d0 + d); let y = if d0 < 0.5 { q[1] } else { land.height(q[0], q[2]) }; [q[0], y + h, q[2]] }))
                };
                let n = p.st.len();
                for k in 0..n.saturating_sub(1) {
                    let (Some(a), Some(b)) = (at(&p.st[k]), at(&p.st[k + 1])) else { continue };
                    for i in 0..3 {
                        let f = [a[i], b[i], b[i + 1], a[i + 1]];
                        let f = if left { [f[0], f[3], f[2], f[1]] } else { f };
                        // (seen from above and from the road)
                        let up = v::cross(v::sub(f[1], f[0]), v::sub(f[2], f[0]));
                        let want = if i == 0 { v::mul(p.st[k].left, -sg) } else if i == 1 { [0.0, 1.0, 0.0] } else { v::mul(p.st[k].left, sg) };
                        kerb.face(&if v::dot(up, want) >= 0.0 { f } else { [f[3], f[2], f[1], f[0]] }, 4.0);
                    }
                }
                if !park {
                    continue;
                }
                // a line between the bays and the lane, and one between two bays
                let (from, to) = (p.st[0].s, p.st[n - 1].s);
                let free = |s: f32| { let st = r.at(s); let q = beside(&st, r, left, 1.2); s > from + 9.0 && s < to - 9.0 && paved(r, &st, left) && !roads.open(ri, left, s) && !crossed(land, q[0], q[2]) };
                let mut s = from + 9.5;
                while s + BAY < to - 9.0 {
                    if free(s) && free(s + BAY * 0.5) && free(s + BAY) {
                        for e in [s, s + BAY] {
                            let st = r.at(e);
                            bar(&mut line, land, beside(&st, r, left, 0.05), beside(&st, r, left, PARK - 0.1), 0.1);
                        }
                    }
                    s += BAY;
                }
            }
        }
    }
    (kerb, line)
}

/// The middles of a parking lane's bays that are free of drives: (place,
/// yaw along the road). For who puts cars there.
pub fn bays(r: &BuiltRoad, left: bool) -> Vec<(V3, f32)> {
    let mut out = Vec::new();
    for p in &r.pieces {
        let (from, to) = (p.st[0].s, p.st[p.st.len() - 1].s);
        let mut s = from + 9.5;
        while s + BAY < to - 9.0 {
            let st = r.at(s + BAY * 0.5);
            out.push((beside(&st, r, left, PARK * 0.5), v::yaw_of(st.fwd)));
            s += BAY;
        }
    }
    out
}

/// A painted bar on the ground from a to b.
fn bar(b: &mut Buf, land: &Land, a: V3, c: V3, wide: f32) {
    let d = v::norm([c[0] - a[0], 0.0, c[2] - a[2]]);
    let x = v::mul(v::left_of(d), wide * 0.5);
    let y = |p: V3| [p[0], land.height(p[0], p[2]) + 0.012, p[2]];
    let l = v::flat(a, c);
    let q = [v::sub(a, x), v::add(a, x), v::add(c, x), v::sub(c, x)].map(y);
    let i = [[0.0, 0.0], [0.24, 0.0], [0.24, l / 4.0], [0.0, l / 4.0]];
    let k: Vec<u32> = q.iter().zip(i).map(|(p, t)| b.vert(*p, [0.0, 1.0, 0.0], t)).collect();
    let up = v::cross(v::sub(q[1], q[0]), v::sub(q[2], q[0]))[1] > 0.0;
    for t in [[0, 1, 2], [0, 2, 3]] {
        if up { b.tri(k[t[0]], k[t[1]], k[t[2]]) } else { b.tri(k[t[0]], k[t[2]], k[t[1]]) }
    }
}

/// Do people walk over this arm of a crossing, and how much room does that
/// take before the stop line (m)?
pub fn zebra(roads: &Roads, j: &Joint, a: &super::roads::Arm) -> f32 {
    let r = &roads.roads[a.road];
    let far = r.at(if a.arrives { a.s - 5.0 } else { a.s + 5.0 });
    if matches!(j.kind.as_str(), "stop" | "lights") && !r.paving.loose() && r.length > 40.0 && (paved(r, &far, true) || paved(r, &far, false)) { 4.6 } else { 0.0 }
}

/// The stripes of one arm, 3 m long, from edge to edge.
pub fn stripes(b: &mut Buf, r: &BuiltRoad, a: &super::roads::Arm) {
    let sg = if a.arrives { -1.0 } else { 1.0 };
    let st = r.at(a.s + sg * 2.4);
    let n = ((2.0 * st.half - 0.5) / 1.0).floor() as i32;
    for k in 0..n {
        let u = -(n - 1) as f32 * 0.5 + k as f32;
        super::roadmesh::line(b, r, move |_| u, 0.5, (a.s + sg * 2.4) - 1.5, (a.s + sg * 2.4) + 1.5, None);
    }
}

/// Traffic lights where the lights are: at every arm, on the side cars come
/// from, looking at them.
pub fn lights(roads: &Roads, land: &Land, puts: &mut Vec<Put>) {
    for j in roads.joints.iter().filter(|j| j.kind == "lights") {
        for a in &j.arms {
            let r = &roads.roads[a.road];
            let back = zebra(roads, j, a) + 0.4;
            let st = r.at(if a.arrives { a.s - back } else { a.s + back });
            // arriving cars keep to their own side
            let left = roads.left_hand == a.arrives;
            let park = if parking(r) { PARK } else { 0.0 };
            let q = beside(&st, r, left, park + 0.6);
            let mut p = Put::new("traffic_light", [q[0], land.height(q[0], q[2]), q[2]], v::yaw_of(st.fwd) + if a.arrives { 180.0 } else { 0.0 });
            p.solid = true;
            puts.push(p);
        }
    }
}

pub fn colour(s: &str) -> LineColour {
    match s {
        "yellow" => LineColour::Yellow,
        "red" => LineColour::Red,
        "blue" => LineColour::Blue,
        "rubber" => LineColour::Rubber,
        _ => LineColour::White,
    }
}

/// The map maker's own lines, by colour, laid on the ground or the road.
pub fn markings(p: &Project, g: &Ground) -> Vec<(LineColour, Buf)> {
    let mut out: std::collections::BTreeMap<LineColour, Buf> = Default::default();
    for o in p.of_kind("marking") {
        let pts = o.points("points");
        if pts.len() < 2 {
            continue;
        }
        let c = colour(o.s("color").unwrap_or("white"));
        let wide = o.f("width").unwrap_or(0.12).clamp(0.02, 5.0);
        let dash = o.more.get("dash").and_then(|d| d.as_array()).and_then(|d| Some((d.first()?.as_f64()? as f32, d.get(1)?.as_f64()? as f32))).filter(|d| d.0 > 0.05 && d.1 > 0.05);
        // points every metre at most, so that it follows the ground
        let mut l: Vec<(V3, f32)> = Vec::new();
        let mut s = 0.0;
        for w in pts.windows(2) {
            let d = v::flat(w[0], w[1]);
            let n = (d / 1.0).ceil().max(1.0) as usize;
            for k in 0..n {
                l.push((v::lerp3(w[0], w[1], k as f32 / n as f32), s + d * k as f32 / n as f32));
            }
            s += d;
        }
        l.push((pts[pts.len() - 1], s));
        let b = out.entry(c).or_default();
        let lift = if c == LineColour::Rubber { 0.007 } else { 0.012 };
        let m = l.len();
        let mut last: Option<[u32; 2]> = None;
        for i in 0..m {
            let (q, s) = l[i];
            let d = v::sub(l[(i + 1).min(m - 1)].0, l[i.saturating_sub(1)].0);
            let x = v::mul(v::left_of(d), wide * 0.5);
            let on = dash.map_or(true, |d| s.rem_euclid(d.0 + d.1) < d.0);
            let mut put = |p: V3, u: f32| -> Option<u32> {
                let h = g.hits(p[0], p[2]).into_iter().filter(|h| (h.y - q[1]).abs() < 1.6).min_by(|a, b| (a.y - q[1]).abs().total_cmp(&(b.y - q[1]).abs()))?;
                Some(b.vert([p[0], h.y + lift, p[2]], h.normal, [u, s / 4.0]))
            };
            let now = match (put(v::add(q, x), 0.0), put(v::sub(q, x), 1.0)) { (Some(a), Some(c)) => Some([a, c]), _ => None };
            if let (Some(a), Some(c), true) = (last, now, on) {
                b.tri(a[0], c[1], c[0]);
                b.tri(a[0], a[1], c[1]);
            }
            last = now;
        }
    }
    out.into_iter().filter(|x| !x.1.is_empty()).collect()
}
