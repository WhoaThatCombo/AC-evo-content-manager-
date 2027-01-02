//! What the roads are made of: the paved surface, the strip of ground
//! beside it, kerbs, painted lines and the slabs and pillars of bridges.
//!
//! The strip (`terrain::APRON` metres wide) leaves the paved edge at its
//! height and follows `Land::height` out to where the ground mesh takes over;
//! both have the ground's own material, so nothing shows where they meet.
//! Its last row dips under the ground.

use std::collections::BTreeMap;

use super::meshout::Buf;
use super::roads::{self, surface, BuiltRoad, Edge, End, Joint, Paving, Piece, Roads};
use super::street;
use super::terrain::{self, Land, APRON};
use super::v::{self, smooth, V3};
use super::curve::Station;

/// Where a mesh goes: its material by kind.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Skin {
    Paved(Paving),
    /// a race track's tarmac, dark with rubber
    Raced,
    /// a paved area where roads meet (texture laid from above)
    Joint(Paving),
    Ground((i32, i32)),
    Kerb,
    Line(LineColour),
    Concrete,
    /// masonry (walls.rs)
    Stone,
    /// a pavement's slabs
    Slabs,
    /// grit, earth and stalks over a road's edge (a see-through picture):
    /// true = a race track's, which is swept
    Edge(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LineColour {
    White,
    Yellow,
    Red,
    Blue,
    /// tyre marks
    Rubber,
}

/// One mesh to write.
#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    pub skin: Skin,
    /// what cars feel; None = nothing (paint)
    pub surface: Option<&'static str>,
    pub buf: Buf,
    /// throws a shadow
    pub cast: bool,
}

/// Tarmac among the ground kinds (project.rs `PAINT`).
const PAVED: u8 = 6;
/// ... and a pavement.
const PAVEMENT: u8 = 7;

/// Length of one road mesh (m).
const LONG: f32 = 160.0;
/// Paint stands this far above the road.
const PAINT: f32 = 0.006;
/// Bends tighter than this get kerbs on a race track.
const KERB_R: f32 = 190.0;
pub const KERB_W: f32 = 0.95;

/// A kerb over a stretch of an edge.
#[derive(Clone, Copy, Debug)]
pub struct Kerb {
    pub left: bool,
    pub from: f32,
    pub to: f32,
}

pub fn surface_of(r: &BuiltRoad) -> &'static str {
    if r.pit {
        return "PIT";
    }
    match r.paving {
        Paving::Gravel | Paving::Dirt | Paving::Sand => "LOOSE",
        Paving::Concrete => "CONCRETE",
        Paving::Cobbles => "COBBLES",
        _ => "ROAD",
    }
}

/// Where a road has kerbs: along `kerb` edges, and on a race track inside
/// every bend and outside its exit.
pub fn kerbs(roads: &Roads, ri: usize) -> Vec<Kerb> {
    let r = &roads.roads[ri];
    let mut want: Vec<[bool; 2]> = r.line.iter().map(|s| [r.edge(s, true) == Edge::Kerb, r.edge(s, false) == Edge::Kerb]).collect();
    // (`kerbs` "own": only where a point says so)
    let own = r.def.extra.get("kerbs").and_then(|x| x.as_str()) == Some("own");
    if r.race && !r.pit && !own {
        let n = r.line.len();
        let mut i = 0;
        let bent = |s: &Station| s.curv.abs() > 1.0 / KERB_R;
        while i < n {
            if !bent(&r.line[i]) {
                i += 1;
                continue;
            }
            let left = r.line[i].curv > 0.0;
            let mut j = i;
            while j + 1 < n && bent(&r.line[j + 1]) && (r.line[j + 1].curv > 0.0) == left {
                j += 1;
            }
            let long = r.line[j].s - r.line[i].s;
            if long > 14.0 {
                // inside, round the middle of the bend
                let (a, b) = (r.line[i].s + long * 0.18, r.line[j].s - long * 0.12);
                for k in i..=j {
                    if r.line[k].s >= a && r.line[k].s <= b {
                        want[k][if left { 0 } else { 1 }] = true;
                    }
                }
                // outside where the cars are carried to
                let (a, b) = (r.line[j].s - long.min(60.0) * 0.12, r.line[j].s + (long * 0.5).clamp(14.0, 34.0));
                for k in 0..n {
                    let s = r.line[k].s;
                    if (s >= a && s <= b) || (r.closed && s + r.length >= a && s + r.length <= b) {
                        want[k][if left { 1 } else { 0 }] = true;
                    }
                }
            }
            i = j + 1;
        }
    }
    let mut out = Vec::new();
    for side in 0..2 {
        let left = side == 0;
        let mut from: Option<f32> = None;
        for (k, w) in want.iter().enumerate() {
            let s = r.line[k].s;
            let on = w[side] && !roads.open(ri, left, s);
            match (on, from) {
                (true, None) => from = Some(s),
                (false, Some(a)) => {
                    if s - a > 6.0 {
                        out.push(Kerb { left, from: a, to: r.line[k - 1].s });
                    }
                    from = None;
                }
                _ => {}
            }
        }
        if let Some(a) = from {
            let e = r.line[r.line.len() - 1].s;
            if e - a > 6.0 {
                out.push(Kerb { left, from: a, to: if r.closed && a <= 0.01 { r.length } else { e } });
            }
        }
    }
    out
}

struct Out {
    parts: BTreeMap<(String, Skin, Option<&'static str>, bool), Buf>,
}

impl Out {
    fn at(&mut self, name: String, skin: Skin, surface: Option<&'static str>, cast: bool) -> &mut Buf {
        self.parts.entry((name, skin, surface, cast)).or_default()
    }
}

/// The paved width between two rows of a piece: rows of points across.
fn sheet(b: &mut Buf, rows: &[Vec<(V3, V3, [f32; 2])>]) {
    let base = b.pos.len() as u32;
    let w = rows[0].len() as u32;
    for r in rows {
        for (p, n, t) in r {
            b.vert(*p, *n, *t);
        }
    }
    for j in 0..rows.len() as u32 - 1 {
        for i in 0..w - 1 {
            // rows run along the road, points from right to left
            let (a, c) = (base + j * w + i, base + (j + 1) * w + i);
            b.tri(a, c + 1, a + 1);
            b.tri(a, c, c + 1);
        }
    }
}

fn up_of(st: &Station) -> V3 {
    let l = [st.left[0] * st.bank.cos(), st.bank.sin(), st.left[2] * st.bank.cos()];
    v::norm(v::cross(st.fwd, l))
}

/// Points across a road from right to left: metres left of the middle.
fn across(half: f32) -> Vec<f32> {
    let n = ((half * 2.0 / 1.3).round() as usize).clamp(4, 14) / 2 * 2;
    (0..=n).map(|i| (i as f32 / n as f32 * 2.0 - 1.0) * half).collect()
}

fn row(r: &BuiltRoad, st: &Station, n: usize, wide: f32, into: &[&BuiltRoad]) -> Vec<(V3, V3, [f32; 2])> {
    let up = up_of(st);
    let crown = if r.race { 0.007 } else { 0.014 } * (1.0 - (st.bank.abs() / 0.06).min(1.0));
    // where the road slides out of another: only what is outside that one
    let (mut lo, mut hi, mut lift) = (-st.half, st.half, (0.0f32, 0.0f32));
    for t in into {
        let out = |u: f32| roads::beyond_edge(t, surface(st, u, r.race));
        let (a, b) = (out(-st.half), out(st.half));
        if (a > 0.0) == (b > 0.0) {
            continue;
        }
        let (mut x, mut y) = (-st.half, st.half);
        for _ in 0..14 {
            let m = (x + y) / 2.0;
            if (out(m) > 0.0) == (a > 0.0) { x = m } else { y = m }
        }
        let c = (x + y) / 2.0;
        let q = surface(st, c, r.race);
        let (s, u) = t.nearest(q);
        let e = t.at(s);
        let d = surface(&e, u.clamp(-e.half, e.half), t.race)[1] - q[1];
        if a > 0.0 { hi = c; lift.1 = d } else { lo = c; lift.0 = d }
    }
    (0..=n).map(|i| {
        let q = i as f32 / n as f32;
        let u = lo + (hi - lo) * q;
        let k = u / st.half;
        let nn = v::norm(v::mad(up, st.left, 2.0 * crown * k));
        let mut p = surface(st, u, r.race);
        p[1] += lift.0 * (1.0 - q) + lift.1 * q;
        (p, nn, [0.5 - k * 0.5, st.s / wide])
    }).collect()
}

/// The roads a piece slides into at its ends.
fn merges<'a>(roads: &'a Roads, p: &Piece) -> Vec<&'a BuiltRoad> {
    let mut v: Vec<usize> = [p.start, p.end].iter().filter_map(|e| if let End::Merge(t) = e { Some(*t) } else { None }).collect();
    v.dedup();
    v.into_iter().map(|t| &roads.roads[t]).collect()
}

/// Metres the picture of a frayed edge covers across and along, and how much
/// of it lies on the road.
pub const FRAY: [f32; 2] = [1.6, 12.0];
const FRAY_IN: f32 = 0.4;

/// No road ends in a ruled line: earth, grit and grass lie over its edge.
fn frayed(out: &mut Out, name: &str, land: &Land, edge: &[(V3, V3, f32)], left: bool, race: bool) {
    let on_road = if race { 0.10 } else { FRAY_IN };
    // (metres from the edge, height over what lies there)
    let prof: [(f32, f32); 5] = [(-on_road, 0.004), (0.0, 0.012), (0.35, 0.014), (0.8, 0.016), (FRAY[0] - FRAY_IN, 0.02)];
    let mut along = 0.0f32;
    for w in edge.windows(2) {
        let (a, c) = (&w[0], &w[1]);
        let l = v::flat(a.0, c.0);
        let (v0, v1) = (along / FRAY[1], (along + l) / FRAY[1]);
        along += l;
        // beside kerbs, pavements and other roads there is nothing to fray
        let soft = |e: &(V3, V3, f32)| e.2 < 0.01 && matches!(land.kind(e.0[0] + e.1[0] * 0.6, e.0[2] + e.1[2] * 0.6), 0 | 1 | 2 | 8);
        if l < 0.02 || !soft(a) || !soft(c) || land.roads.near(a.0[0] + a.1[0] * 0.5, a.0[2] + a.1[2] * 0.5).iter().any(|n| n.out < 0.3) {
            continue;
        }
        let pt = |e: &(V3, V3, f32), k: usize| -> V3 {
            let (d, lift) = prof[k];
            let (x, z) = (e.0[0] + e.1[0] * d, e.0[2] + e.1[2] * d);
            // (as `strip` lays the ground; the road goes on in its own slope)
            let y = if d <= 0.0 { e.0[1] + 0.02 * -d } else { v::lerp(e.0[1] - 0.02 * d, land.height(x, z), smooth(0.0, 1.2, d)) };
            [x, y + lift, z]
        };
        let m = v::mul(v::add(a.0, c.0), 0.5);
        let b = out.at(format!("fray_{name}_{}_{}", (m[0] / terrain::CHUNK).floor() as i32, (m[2] / terrain::CHUNK).floor() as i32), Skin::Edge(race), None, false);
        for k in 0..prof.len() - 1 {
            let u = |k: usize| (prof[k].0 + FRAY_IN) / FRAY[0];
            let q = [(pt(a, k), [u(k), v0]), (pt(a, k + 1), [u(k + 1), v0]), (pt(c, k + 1), [u(k + 1), v1]), (pt(c, k), [u(k), v1])];
            let i = q.map(|(p, t)| b.vert(p, land.normal(p[0], p[2], 0.5), t));
            let o = if left { [0, 3, 2, 1] } else { [0, 1, 2, 3] };
            let n = v::cross(v::sub(q[o[1]].0, q[o[0]].0), v::sub(q[o[2]].0, q[o[0]].0));
            let o = if n[1] >= 0.0 { o } else { [o[0], o[3], o[2], o[1]] };
            b.tri(i[o[0]], i[o[1]], i[o[2]]);
            b.tri(i[o[0]], i[o[2]], i[o[3]]);
        }
    }
}

/// The strip beside an edge: from points on the edge (with the way out) to
/// the ground, `drop` metres lower at the edge (behind a kerb).
fn strip(out: &mut Out, name: &str, land: &Land, edge: &[(V3, V3, f32)], left: bool, dirt: Option<bool>) {
    if let Some(race) = dirt {
        frayed(out, name, land, edge, left, race);
    }
    // out from the edge: metres, dip under the ground's height
    let prof: [(f32, f32); 7] = [(0.0, 0.0), (0.3, 0.0), (0.8, 0.0), (1.5, 0.0), (2.3, 0.0), (APRON, 0.0), (APRON + 0.7, 0.22)];
    // rows: (edge point, out way, metres the strip starts out)
    let pt = |e: &(V3, V3, f32), k: usize| -> V3 {
        let (d, dip) = prof[k];
        let d = d.max(e.2);
        let (x, z) = (e.0[0] + e.1[0] * d, e.0[2] + e.1[2] * d);
        let h = land.height(x, z) - dip;
        if land.given && land.kind(x, z) == PAVED && d > 0.02 {
            // (a lip down onto the tarmac)
            return [x, v::lerp(e.0[1], h, smooth(0.0, prof[1].0, d)), z];
        }
        let y = if d < 0.02 { e.0[1] } else { v::lerp(e.0[1] - 0.02 * d, h, smooth(0.0, 1.2, d)) };
        // behind a kerb the ground lies a little lower
        [x, if e.2 > 0.0 && k <= 2 { y - 0.03 } else { y }, z]
    };
    // an edge that lies on another road or its paved area has no strip
    // (nor does it stick out over a lower road like a shelf; over a tunnel the
    // land goes on)
    let covered = |p: V3| land.roads.near(p[0], p[2]).iter().any(|n| n.out < -0.06 && (-1.5..4.5).contains(&(p[1] - n.y)) && ((n.y - p[1]).abs() < 1.5 || n.road.is_none_or(|r| land.in_bore(r, n.s).is_none())));
    let mut along = 0.0;
    for w in edge.windows(2) {
        let (a, c) = (&w[0], &w[1]);
        let (from, to) = (along, along + v::flat(a.0, c.0));
        along = to % 400.0;
        for k in 0..prof.len() - 1 {
            let q = [pt(a, k), pt(a, k + 1), pt(c, k + 1), pt(c, k)];
            let mid = v::mul(v::add(v::add(q[0], q[1]), v::add(q[2], q[3])), 0.25);
            if v::flat(q[0], q[1]) < 0.01 && v::flat(q[2], q[3]) < 0.01 {
                continue;
            }
            if covered(mid) || (covered(q[0]) && covered(q[2])) {
                continue;
            }
            let t = terrain::tile_of(mid[0], mid[2]);
            let kind = land.kind(mid[0], mid[2]);
            if land.given && kind == PAVED && k > 0 {
                continue;
            }
            let (cx, cz) = ((mid[0] / terrain::CHUNK).floor() as i32, (mid[2] / terrain::CHUNK).floor() as i32);
            // (not where it lies closer to another road's edge: that one's
            // own slabs lie there)
            let own = 0.5 * (prof[k].0 + prof[k + 1].0);
            let slabs = kind == PAVEMENT && !land.given && k + 2 < prof.len() && land.roads.near(mid[0], mid[2]).iter().all(|n| n.out > own - 0.45);
            let b = out.at(format!("{name}_{cx}_{cz}"), if slabs { Skin::Slabs } else { Skin::Ground(t) }, Some(terrain::SURFACE[kind as usize]), false);
            let (d0, d1) = (prof[k].0.max(a.2) / 4.0, prof[k + 1].0.max(a.2) / 4.0);
            let uv = [[d0, from / 4.0], [d1, from / 4.0], [d1, to / 4.0], [d0, to / 4.0]];
            let mut j = 0;
            let i = q.map(|p| { j += 1; b.vert(p, land.normal(p[0], p[2], 0.5), if slabs { uv[j - 1] } else { terrain::uv_of(t, p[0], p[2]) }) });
            // seen from above: left edges run out to the left
            let o = if left { [0, 3, 2, 1] } else { [0, 1, 2, 3] };
            let n = v::cross(v::sub(q[o[1]], q[o[0]]), v::sub(q[o[2]], q[o[0]]));
            let o = if n[1] >= 0.0 { o } else { [o[0], o[3], o[2], o[1]] };
            b.tri(i[o[0]], i[o[1]], i[o[2]]);
            b.tri(i[o[0]], i[o[2]], i[o[3]]);
        }
    }
}

/// How far a kerb reaches at a distance along the road (0 none .. 1 full).
fn kerb_at(ks: &[Kerb], left: bool, s: f32, r: &BuiltRoad) -> f32 {
    ks.iter().filter(|k| k.left == left).map(|k| {
        if r.closed && k.to >= r.length - 0.01 && k.from <= 0.01 {
            return 1.0;
        }
        smooth(k.from - 0.01, k.from + 2.5, s) * smooth(k.to + 0.01, k.to - 2.5, s)
    }).fold(0.0, f32::max)
}

/// Every road part of a map.
pub fn build(roads: &Roads, land: &Land) -> Vec<Part> {
    use rayon::prelude::*;
    // (every road and joint has names of its own)
    let of_roads = roads.roads.par_iter().enumerate().map(|(ri, r)| {
        let mut out = Out { parts: BTreeMap::new() };
        let ks = kerbs(roads, ri);
        let safe = crate::track::materials::safe(&r.id);
        // one picture covers 8 m of road; wider roads stretch it evenly
        let mean_half = r.line.iter().map(|s| s.half).sum::<f32>() / r.line.len() as f32;
        let wide = 32.0 * (mean_half * 2.0 / 8.0).clamp(0.6, 2.2);
        for (pi, p) in r.pieces.iter().enumerate() {
            let n = across(mean_half).len() - 1;
            let lp = p.start == End::Loop;
            let into = merges(roads, p);
            // ---- the paved sheet, cut into lengths
            let mut st = p.st.clone();
            if lp {
                st.push(Station { s: r.length, ..p.st[0] });
            }
            let mut from = 0;
            let mut part = 0;
            while from + 1 < st.len() {
                let mut to = from + 1;
                while to + 1 < st.len() && st[to].s - st[from].s < LONG {
                    to += 1;
                }
                if st.len() - 1 - to < 6 {
                    to = st.len() - 1;
                }
                let rows: Vec<_> = st[from..=to].iter().map(|s| row(r, s, n, wide, &into)).collect();
                let b = out.at(format!("road_{safe}_{pi}_{part}"), if r.race && r.paving == Paving::Asphalt { Skin::Raced } else { Skin::Paved(r.paving) }, Some(surface_of(r)), false);
                sheet(b, &rows);
                from = to;
                part += 1;
            }
            // ---- the ground beside it
            let fray = (r.def.extra.get("roadside").and_then(|x| x.as_str()) != Some("none") && !r.paving.loose()).then_some(r.race || r.pit);
            let raised = |s: &Station| decked(land, ri, s.s) && land.height(s.pos[0], s.pos[2]) < s.pos[1] - deck_from(r);
            for left in [true, false] {
                let sg = if left { 1.0 } else { -1.0 };
                let mut run: Vec<(V3, V3, f32)> = Vec::new();
                let at = |s: &Station| (surface(s, sg * s.half, r.race), v::mul(s.left, sg), KERB_W * kerb_at(&ks, left, s.s, r));
                // (in a tunnel its walk lies there)
                let off = |s: f32| roads.open(ri, left, s) || land.in_bore(ri, s).map_or(false, |d| d > 0.5);
                // an opening ends between two stations: the strip has to
                // begin right there, where the corner of the crossing ends
                // (up to 2.5 m of sunk ground lay open)
                let rim = |shut: f32, open: f32| -> Station {
                    let (mut a, mut b) = (shut, open);
                    for _ in 0..12 {
                        let m = (a + b) * 0.5;
                        if off(m) { b = m } else { a = m }
                    }
                    Station { s: a, ..r.at(a) }
                };
                for (k, s) in st.iter().enumerate() {
                    let open = off(s.s);
                    if open || raised(s) {
                        if open && k > 0 && !run.is_empty() {
                            let q = rim(st[k - 1].s, s.s);
                            if (q.s - st[k - 1].s).abs() > 0.05 {
                                run.push(at(&q));
                            }
                        }
                        if run.len() > 1 {
                            strip(&mut out, &format!("side_{safe}"), land, &run, left, fray);
                        }
                        run.clear();
                        continue;
                    }
                    if run.is_empty() && k > 0 && off(st[k - 1].s) && !raised(&st[k - 1]) {
                        let q = rim(s.s, st[k - 1].s);
                        if (q.s - s.s).abs() > 0.05 {
                            run.push(at(&q));
                        }
                    }
                    run.push(at(s));
                }
                if run.len() > 1 {
                    strip(&mut out, &format!("side_{safe}"), land, &run, left, fray);
                }
            }
            // ---- free ends: the ground closes in
            for (e, s, sg) in [(p.start, &st[0], -1.0f32), (p.end, &st[st.len() - 1], 1.0)] {
                if e == End::Free && !raised(s) {
                    let f = v::mul(v::norm([s.fwd[0], 0.0, s.fwd[2]]), sg);
                    let row: Vec<(V3, V3, f32)> = across(s.half).iter().map(|u| (surface(s, *u, r.race), f, 0.0)).collect();
                    strip(&mut out, &format!("end_{safe}"), land, &row, sg < 0.0, None);
                }
            }
            deck(&mut out, ri, r, &safe, &st, land);
        }
        for (k, kb) in ks.iter().enumerate() {
            kerb(&mut out, r, &safe, k, kb, &ks);
        }
        paint(&mut out, roads, ri, &safe);
        out.parts
    });
    let of_joints = roads.joints.par_iter().enumerate().map(|(ji, j)| {
        let mut out = Out { parts: BTreeMap::new() };
        joint(&mut out, roads, ji, j, land);
        out.parts
    });
    let mut parts: BTreeMap<(String, Skin, Option<&'static str>, bool), Buf> = BTreeMap::new();
    for l in of_roads.chain(of_joints).collect::<Vec<_>>() {
        for (k, b) in l {
            match parts.entry(k) {
                std::collections::btree_map::Entry::Vacant(e) => { e.insert(b); }
                std::collections::btree_map::Entry::Occupied(mut e) => e.get_mut().add(&b, |p| p, |n| n),
            }
        }
    }
    parts.into_iter().filter(|(_, b)| !b.is_empty()).map(|((name, skin, surface, cast), buf)| Part { name, skin, surface, buf, cast }).collect()
}

/// Higher than this over the ground a road gets a slab, walls and pillars.
fn deck_from(r: &BuiltRoad) -> f32 {
    if shaped(r) { 0.28 } else { 0.45 }
}

/// May the road be off the ground here: a bridge, or a road that leaves the
/// ground as it is.
fn decked(land: &Land, ri: usize, s: f32) -> bool {
    !shaped(&land.roads.roads.roads[ri]) || land.on_deck(ri, s).is_some()
}

fn shaped(r: &BuiltRoad) -> bool {
    r.def.shape_terrain.map_or(true, |s| s > 0.0)
}

/// A kerb: 5 cm high, tapered at both ends.
fn kerb(out: &mut Out, r: &BuiltRoad, safe: &str, k: usize, kb: &Kerb, all: &[Kerb]) {
    let n = ((kb.to - kb.from) / 1.0).ceil().max(2.0) as usize;
    let sg = if kb.left { 1.0f32 } else { -1.0 };
    let prof: [(f32, f32); 6] = [(0.0, 0.002), (0.12, 0.012), (0.52, 0.045), (0.78, 0.05), (0.9, 0.035), (0.95, -0.12)];
    let loops = r.closed && kb.from <= 0.01 && kb.to >= r.length - 0.01;
    let rows: Vec<Vec<(V3, V3, [f32; 2])>> = (0..=n).map(|i| {
        let s = kb.from + (kb.to - kb.from) * i as f32 / n as f32;
        let st = r.at(s);
        let t = if loops { 1.0 } else { kerb_at(all, kb.left, s, r).max(0.02) };
        let up = up_of(&st);
        let mut row: Vec<(V3, V3, [f32; 2])> = prof.iter().enumerate().map(|(q, (d, h))| {
            let e = surface(&st, sg * st.half, r.race);
            // outwards, level with the road's lean
            let p = v::add(v::mad(e, st.left, sg * d * t), v::mul(up, if *h > 0.0 { h * t } else { *h }));
            let (a, b) = (prof[q.saturating_sub(1)], prof[(q + 1).min(4)]);
            let sl = if q == 5 { [1.0, 0.25] } else { [-(b.1 - a.1), b.0 - a.0] };
            let nn = v::norm(v::add(v::mul(st.left, sg * sl[0]), v::mul(up, sl[1])));
            (p, nn, [d / 0.95, s / 4.0])
        }).collect();
        if kb.left {
            row
        } else {
            row.reverse();
            row
        }
    }).collect();
    for (q, w) in rows.chunks(140).enumerate() {
        let from = q * 140;
        let to = (from + w.len()).min(rows.len() - 1);
        if to > from {
            sheet(out.at(format!("kerb_{safe}_{k}_{q}"), Skin::Kerb, Some("KERB"), false), &rows[from..=to]);
        }
    }
}

/// A painted line `u` metres left of the middle; `dash` = (on, off).
pub fn line(b: &mut Buf, r: &BuiltRoad, u: impl Fn(&Station) -> f32, wide: f32, from: f32, to: f32, dash: Option<(f32, f32)>) {
    let mut s = from;
    while s < to - 0.2 {
        let e = match dash { Some((on, _)) => (s + on).min(to), None => (s + 40.0).min(to) };
        let n = ((e - s) / 1.8).ceil().max(1.0) as usize;
        let rows: Vec<Vec<(V3, V3, [f32; 2])>> = (0..=n).map(|i| {
            let d = s + (e - s) * i as f32 / n as f32;
            let st = r.at(d);
            let (up, c) = (up_of(&st), u(&st));
            [-0.5f32, 0.5].iter().map(|k| (v::mad(surface(&st, c + k * wide, r.race), up, PAINT), up, [0.5 - k, d / 4.0])).collect()
        }).collect();
        sheet(b, &rows);
        s = e + dash.map_or(0.0, |d| d.1);
    }
}

/// A painted bar across the road.
pub fn bar(b: &mut Buf, r: &BuiltRoad, s: f32, from_u: f32, to_u: f32, deep: f32) {
    let n = ((to_u - from_u).abs() / 1.0).ceil().max(1.0) as usize;
    let rows: Vec<Vec<(V3, V3, [f32; 2])>> = [-0.5f32, 0.5].iter().map(|k| {
        let st = r.at(s + k * deep);
        let up = up_of(&st);
        (0..=n).map(|i| {
            let u = from_u.min(to_u) + (to_u - from_u).abs() * i as f32 / n as f32;
            (v::mad(surface(&st, u, r.race), up, PAINT), up, [0.5 - k, u / 4.0])
        }).collect()
    }).collect();
    sheet(b, &rows);
}

fn paint(out: &mut Out, roads: &Roads, ri: usize, safe: &str) {
    let r = &roads.roads[ri];
    let m = r.def.markings.to_lowercase();
    let m = if m.is_empty() { if r.race { "race" } else if r.paving.loose() || r.paving == Paving::Cobbles { "none" } else { "edge_lines" } } else { &m };
    if m == "none" {
        return;
    }
    let edge_w = if r.race { 0.15 } else { 0.12 };
    let name = format!("paint_{safe}");
    for p in &r.pieces {
        let (a, z) = (p.st[0].s, if p.start == End::Loop { r.length } else { p.st[p.st.len() - 1].s });
        let into = merges(roads, p);
        // on the road it slides into there is nothing of its own to paint
        let gone = |s: f32, left: bool| !into.is_empty() && { let st = r.at(s); let q = surface(&st, if left { st.half } else { -st.half }, r.race); into.iter().any(|t| roads::beyond_edge(t, q) < 0.35) };
        // edge lines, open where another road joins (broken there)
        for left in [true, false] {
            let sg = if left { 1.0 } else { -1.0 };
            let u = move |st: &Station| sg * (st.half - edge_w * 0.5 - if edge_w > 0.14 { 0.02 } else { 0.18 });
            let mut s = a;
            while s < z - 0.3 {
                let how = |q: f32| (roads.open(ri, left, q + 0.5), gone(q + 0.5, left));
                let (open, none) = how(s);
                let mut e = s;
                while e < z && how(e) == (open, none) {
                    e += 1.0;
                }
                let e = e.min(z);
                if none {
                    s = e.max(s + 0.5);
                    continue;
                }
                let b = out.at(name.clone(), Skin::Line(LineColour::White), None, false);
                line(b, r, u, edge_w, s, e, open.then_some((0.5, 0.5)));
                s = e.max(s + 0.5);
            }
        }
        // between the lanes
        let (f, k) = (r.def.lanes.forward.max(1), r.def.lanes.back);
        let lanes = f + k;
        if r.race || r.pit || lanes < 2 || m == "edge_lines" {
            continue;
        }
        for i in 1..lanes {
            // (counted from the right-hand edge)
            let mid = k > 0 && i == if roads.left_hand { k } else { f };
            let t = i as f32 / lanes as f32 * 2.0 - 1.0;
            let u = move |st: &Station| t * st.half;
            let b = out.at(name.clone(), Skin::Line(LineColour::White), None, false);
            if m == "two_lane_solid" && (mid || lanes == 2) {
                for o in [-0.1f32, 0.1] {
                    line(b, r, move |st: &Station| u(st) + o, 0.1, a, z, None);
                }
            } else if mid && lanes > 2 {
                for o in [-0.12f32, 0.12] {
                    line(b, r, move |st: &Station| u(st) + o, 0.12, a, z, None);
                }
            } else {
                // solid where one cannot see far enough
                let mut s = a;
                while s < z - 0.5 {
                    let blind = |s: f32| (0..4).any(|q| r.at(s + q as f32 * 8.0).curv.abs() > 1.0 / 90.0);
                    let b0 = blind(s);
                    let mut e = s;
                    while e < z && blind(e) == b0 && e - s < 90.0 {
                        e += 3.0;
                    }
                    let e = e.min(z);
                    line(b, r, u, 0.12, s, e, if b0 && lanes == 2 { None } else { Some((3.0, 6.0)) });
                    s = e;
                }
            }
        }
    }
}

/// The paved area of a joint, its corners' strips and the lines before it.
fn joint(out: &mut Out, roads: &Roads, ji: usize, j: &Joint, land: &Land) {
    let paving = j.through.map(|t| roads.roads[t.0].paving).or(j.arms.first().map(|a| roads.roads[a.road].paving)).unwrap_or(Paving::Asphalt);
    let surf = j.arms.first().map(|a| surface_of(&roads.roads[a.road])).unwrap_or("ROAD");
    for (oi, o) in j.outlines.iter().enumerate() {
        let n = o.len();
        if n < 3 {
            continue;
        }
        // rings from the outline to the middle
        let c = {
            let mut s = [0.0; 3];
            for p in o { s = v::add(s, *p); }
            v::mul(s, 1.0 / n as f32)
        };
        // the height inside blends the whole rim's
        let y = |x: f32, z: f32| -> f32 {
            let (mut a, mut w) = (0.0, 0.0);
            for i in 0..n {
                let (p, q) = (o[i], o[(i + 1) % n]);
                let l = v::flat(p, q).max(0.01);
                let m = v::lerp3(p, q, 0.5);
                let k = l / ((m[0] - x).powi(2) + (m[2] - z).powi(2) + 0.02).powf(1.5);
                a += k * m[1];
                w += k;
            }
            a / w
        };
        let b = out.at(format!("joint_{ji}_{oi}"), Skin::Joint(paving), Some(surf), false);
        let base = b.pos.len() as u32;
        const RINGS: [f32; 5] = [1.0, 0.86, 0.62, 0.36, 0.0];
        let h = |x: f32, z: f32| y(x, z);
        for (ri, k) in RINGS.iter().enumerate() {
            for p in o.iter().take(if ri + 1 == RINGS.len() { 1 } else { n }) {
                let q = [c[0] + (p[0] - c[0]) * k, 0.0, c[2] + (p[2] - c[2]) * k];
                let yy = if ri == 0 { p[1] } else { h(q[0], q[2]) };
                let d = 0.6;
                let nn = v::norm([h(q[0] - d, q[2]) - h(q[0] + d, q[2]), 2.0 * d, h(q[0], q[2] - d) - h(q[0], q[2] + d)]);
                b.vert([q[0], yy, q[2]], if ri == 0 { v::norm(v::lerp3(nn, [0.0, 1.0, 0.0], 0.5)) } else { nn }, [q[0] / 8.0, q[2] / 32.0]);
            }
        }
        let nn = n as u32;
        let last = RINGS.len() as u32 - 1;
        for r in 0..last {
            for i in 0..nn {
                let k = (i + 1) % nn;
                let (p, q) = (base + r * nn + i, base + r * nn + k);
                if r + 1 == last {
                    b.tri(p, q, base + last * nn);
                } else {
                    b.tri(p, q, base + (r + 1) * nn + k);
                    b.tri(p, base + (r + 1) * nn + k, base + (r + 1) * nn + i);
                }
            }
        }
        // (an outline may come out either way round)
        let up = |b: &Buf, t: &[u32]| v::cross(v::sub(b.pos[t[1] as usize], b.pos[t[0] as usize]), v::sub(b.pos[t[2] as usize], b.pos[t[0] as usize]))[1];
        let first = b.idx.len() - 3 * (nn as usize * (2 * (last as usize - 1) + 1)).min(b.idx.len() / 3);
        let t: Vec<u32> = b.idx[first..].to_vec();
        let flipped: Vec<u32> = t.chunks_exact(3).flat_map(|t| if up(b, t) < 0.0 { [t[0], t[2], t[1]] } else { [t[0], t[1], t[2]] }).collect();
        b.idx.truncate(first);
        b.idx.extend(flipped);
    }
    for c in &j.corners {
        let run: Vec<(V3, V3, f32)> = c.iter().map(|(p, o)| (*p, *o, 0.0)).collect();
        strip(out, &format!("corner_{ji}"), land, &run, true, Some(false));
    }
    // ---- where to give way
    if j.kind == "plain" || j.arms.iter().any(|a| { let r = &roads.roads[a.road]; r.pit || r.race || r.paving.loose() }) {
        return;
    }
    for a in &j.arms {
        // through roads and named lights: everyone else waits
        let r = &roads.roads[a.road];
        let right_hand = !roads.left_hand;
        // (behind the stripes people walk over)
        let z = street::zebra(roads, j, a);
        let (st, d) = (r.at(a.s), if a.arrives { -0.4 - z } else { 0.4 + z });
        // the half of the road that leads into the joint
        let side = if a.arrives == right_hand { -1.0f32 } else { 1.0 };
        let two = r.def.lanes.back > 0;
        let (lo, hi) = if two { (0.12, st.half - 0.3) } else { (-st.half + 0.3, st.half - 0.3) };
        let b = out.at(format!("stop_{ji}"), Skin::Line(LineColour::White), None, false);
        if z > 0.0 {
            street::stripes(b, r, a);
        }
        if j.kind == "stop" || j.kind == "lights" {
            bar(b, r, a.s + d, side * lo, side * hi, 0.4);
        } else {
            let mut u = lo;
            while u < hi - 0.2 {
                bar(b, r, a.s + d, side * u, side * (u + 0.5).min(hi), 0.3);
                u += 0.8;
            }
        }
    }
}

/// Where a road runs above the ground without shaping it: a slab under it,
/// walls at its sides and pillars.
fn deck(out: &mut Out, ri: usize, r: &BuiltRoad, safe: &str, st: &[Station], land: &Land) {
    let high = |s: &Station| if decked(land, ri, s.s) { s.pos[1] - land.height(s.pos[0], s.pos[2]) } else { 0.0 };
    let mut i = 0;
    let mut nr = 0;
    while i < st.len() {
        if high(&st[i]) < deck_from(r) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j + 1 < st.len() && high(&st[j + 1]) >= deck_from(r) {
            j += 1;
        }
        // (a length more at both ends, into the banks)
        let run = &st[i.saturating_sub(1)..=(j + 1).min(st.len() - 1)];
        i = j + 1;
        if run.len() < 2 {
            continue;
        }
        nr += 1;
        // across: the wall's outside, over its top, down inside; under the slab
        let over = 0.45f32;
        for (part, w) in run.windows(2).collect::<Vec<_>>().chunks(80).enumerate() {
            let b = out.at(format!("deck_{safe}_{nr}_{part}"), Skin::Concrete, Some("WALL"), true);
            let ring = |s: &Station| -> Vec<V3> {
                let up = up_of(s);
                let h = s.half;
                let p = |u: f32, y: f32| v::mad(surface(s, u.clamp(-h, h), r.race), up, y);
                let q = |u: f32, y: f32| { let e = p(u, y); v::mad(e, s.left, u - u.clamp(-h, h)) };
                vec![q(h, -0.02), q(h, 0.85), q(h + over, 0.85), q(h + over, -0.7), q(h * 0.7, -1.25), q(-h * 0.7, -1.25), q(-h - over, -0.7), q(-h - over, 0.85), q(-h, 0.85), q(-h, -0.02)]
            };
            for x in w {
                let (a, c) = (ring(&x[0]), ring(&x[1]));
                for k in 0..a.len() - 1 {
                    b.face(&[a[k], c[k], c[k + 1], a[k + 1]], 4.0);
                }
            }
        }
        // pillars where there is room under it
        let mut next = run[0].s + 11.0;
        for s in run {
            if s.s < next || high(s) < 3.2 {
                continue;
            }
            // not on a road below
            if land.roads.near(s.pos[0], s.pos[2]).iter().any(|n| n.y < s.pos[1] - 2.5 && n.out < 1.6) {
                next = s.s + 2.0;
                continue;
            }
            next = s.s + 22.0;
            let foot = land.height(s.pos[0], s.pos[2]) - 1.0;
            let b = out.at(format!("pillars_{safe}_{nr}"), Skin::Concrete, Some("WALL"), true);
            let mut pil = Buf::default();
            let w = (s.half * 0.55).max(0.9);
            pil.cuboid([-w, 0.0, -0.55], [w, s.pos[1] - 1.2 - foot, 0.55], 4.0, [true, true, false, false, true, true]);
            b.add_at(&pil, [s.pos[0], foot, s.pos[2]], v::yaw_of(s.fwd), 1.0);
        }
    }
}

/// Where rows of barriers go along the roads' `barrier` and `wall` edges:
/// (steel or concrete, points; the road lies on the row's left).
pub fn rails(roads: &Roads, land: &Land) -> Vec<(bool, Vec<V3>)> {
    let mut out = Vec::new();
    for (ri, r) in roads.roads.iter().enumerate() {
        for p in &r.pieces {
            for left in [true, false] {
                let sg = if left { 1.0 } else { -1.0 };
                let mut run: Vec<V3> = Vec::new();
                let mut kind = Edge::None;
                let mut end = |run: &mut Vec<V3>, kind: Edge| {
                    if run.len() > 2 {
                        let mut l = std::mem::take(run);
                        // the road on the left of the row
                        if left { l.reverse(); }
                        out.push((kind == Edge::Barrier, l));
                    }
                    run.clear();
                };
                for s in &p.st {
                    let e = r.edge(s, left);
                    let on = matches!(e, Edge::Barrier | Edge::Wall) && !roads.open(ri, left, s.s) && land.in_bore(ri, s.s).is_none();
                    if !on || e != kind {
                        end(&mut run, kind);
                    }
                    kind = e;
                    if on {
                        let d = s.half + if e == Edge::Wall { 0.7 } else { 1.1 };
                        let q = surface(s, sg * s.half, r.race);
                        let (x, z) = (s.pos[0] + s.left[0] * sg * d, s.pos[2] + s.left[2] * sg * d);
                        run.push([x, land.height(x, z).max(q[1] - 0.3), z]);
                    }
                }
                end(&mut run, kind);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::project::{Ground, Junction, Node, Project, Road};
    use crate::map::roads::Index;

    fn road(id: &str, pts: &[[f32; 3]], width: f32) -> Road {
        Road { id: id.into(), nodes: pts.iter().map(|p| Node { pos: *p, width, ..Default::default() }).collect(), ..Default::default() }
    }

    fn faces_up(p: &Part) -> bool {
        p.buf.idx.chunks_exact(3).all(|t| {
            let q = [0, 1, 2].map(|k| p.buf.pos[t[k] as usize]);
            v::cross(v::sub(q[1], q[0]), v::sub(q[2], q[0]))[1] > -1e-5
        })
    }

    #[test]
    fn everything_faces_up_and_meets() {
        let p = Project {
            roads: vec![road("a", &[[0.0, 0.5, -120.0], [6.0, 0.5, 0.0], [0.0, 1.5, 120.0]], 8.0), road("b", &[[90.0, 0.5, 5.0], [6.0, 0.5, 0.0]], 6.0)],
            junctions: vec![Junction { id: "j".into(), ends: vec![("b".into(), "end".into())], kind: "give_way".into(), ..Default::default() }],
            ..Default::default()
        };
        let r = roads::build(&p);
        let ix = Index::new(&r, 80.0);
        let land = Land::new(Ground::flat(320.0, 8.0, 0.0), &ix);
        let parts = build(&r, &land);
        for x in &parts {
            assert!(faces_up(x), "{}", x.name);
            assert!(x.buf.pos.iter().flatten().all(|v| v.is_finite()));
        }
        let has = |f: &dyn Fn(&Part) -> bool| parts.iter().any(|p| f(p));
        assert!(has(&|p| p.skin == Skin::Joint(Paving::Asphalt)) && has(&|p| matches!(p.skin, Skin::Ground(_))) && has(&|p| p.skin == Skin::Line(LineColour::White)));
        // drive across everything on a line: the surface never steps
        let tris: Vec<crate::track::ground::Tri> = parts.iter().filter(|p| p.surface.is_some()).flat_map(|p| p.buf.idx.chunks_exact(3).map(|t| crate::track::ground::Tri { v: [0, 1, 2].map(|k| p.buf.pos[t[k] as usize]), surface: 0 }).collect::<Vec<_>>())
            .chain(terrain::mesh(&land, &terrain::Strips::among(&parts)).iter().flat_map(|c| c.buf.idx.chunks_exact(3).map(|t| crate::track::ground::Tri { v: [0, 1, 2].map(|k| c.buf.pos[t[k] as usize]), surface: 0 }).collect::<Vec<_>>())).collect();
        let g = crate::track::Ground::from_triangles(tris, vec![true]);
        for x in [-20.0f32, 0.0, 3.0] {
            let mut last: Option<f32> = None;
            for i in 0..800 {
                let z = -100.0 + i as f32 * 0.25;
                let h = g.below(x, 50.0, z).unwrap_or_else(|| panic!("hole at {x} {z}")).y;
                if let Some(l) = last {
                    assert!((h - l).abs() < 0.13, "step at {x} {z}: {l} -> {h}");
                }
                last = Some(h);
            }
        }
        for i in 0..400 {
            let x = -40.0 + i as f32 * 0.25;
            assert!(g.below(x, 50.0, 3.0).is_some(), "hole at {x}");
        }
    }

    /// The frayed edge is a picture only: it lies just over the road and the
    /// ground, no car feels it, and a paved verge has none.
    #[test]
    fn edges_fray_where_the_ground_is_soft() {
        let make = |edge: &str, look: Option<&str>| {
            let mut a = road("a", &[[0.0, 0.5, -120.0], [6.0, 0.5, 0.0], [0.0, 1.5, 120.0]], 8.0);
            (a.edge_left, a.edge_right) = (edge.into(), edge.into());
            if let Some(l) = look { a.extra.insert("roadside".into(), l.into()); }
            Project { roads: vec![a], ..Default::default() }
        };
        for (edge, look, there) in [("grass", None, true), ("dirt", None, true), ("concrete", None, false), ("grass", Some("none"), false)] {
            let p = make(edge, look);
            let r = roads::build(&p);
            let ix = Index::new(&r, 80.0);
            let land = Land::new(Ground::flat(320.0, 8.0, 0.0), &ix);
            let parts = build(&r, &land);
            let fray: Vec<&Part> = parts.iter().filter(|p| matches!(p.skin, Skin::Edge(_))).collect();
            assert_eq!(!fray.is_empty(), there, "{edge} {look:?}");
            for x in fray {
                assert!(x.surface.is_none() && !x.cast && faces_up(x));
                for q in &x.buf.pos {
                    let n = &land.roads.near(q[0], q[2])[0];
                    let under = if n.out < 0.0 { let s = r.roads[0].at(n.s); surface(&s, n.u, false)[1] } else { land.height(q[0], q[2]) };
                    assert!((-0.02..0.09).contains(&(q[1] - under)), "{q:?} over {under}, {} m out", n.out);
                }
            }
        }
    }

    #[test]
    fn race_track_gets_kerbs() {
        let n = 24;
        let mut r = road("c", &(0..n).map(|i| { let a = i as f32 / n as f32 * std::f32::consts::TAU; [(150.0 + 60.0 * (2.0 * a).cos()) * a.sin(), 0.0, (150.0 + 60.0 * (2.0 * a).cos()) * a.cos()] }).collect::<Vec<_>>(), 12.0);
        r.closed = true;
        r.markings = "race".into();
        let p = Project { roads: vec![r], ..Default::default() };
        let r = roads::build(&p);
        let k = kerbs(&r, 0);
        assert!(k.len() >= 4, "{k:?}");
        assert!(k.iter().any(|k| k.left) && k.iter().all(|k| k.to > k.from));
    }
}
