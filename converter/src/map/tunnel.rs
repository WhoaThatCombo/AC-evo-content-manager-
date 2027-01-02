//! Tunnels: a road between points marked `tunnel` goes through the hill where
//! there is enough of it over the road (terrain.rs `bores`).
//!
//! The land is left as it is over the tunnel and cut to the road in front of
//! it, so at the mouth it jumps from one to the other: a wall 3 m thick
//! stands round the opening and hides that. Inside: a lining with a walk
//! beside the road, lit every 14 m. All of it stops cars.

use super::curve::Station;
use super::meshout::Buf;
use super::roads::{surface, BuiltRoad, Roads};
use super::terrain::{Land, ROOF};
use super::v::{self, V3};

/// The walk between the road and the wall.
pub const WALK: f32 = 0.9;
/// Before the mouth and into the hill: the wall round it.
const FRONT: f32 = 0.3;
const DEEP: f32 = 2.9;

/// The opening from the left foot over the top to the right one: (metres
/// left of the middle, height), at a road this wide.
fn arch(half: f32) -> Vec<[f32; 2]> {
    let w = half + WALK;
    let mut l = vec![[w, 0.13], [w, 3.4]];
    for k in 1..=7 {
        let a = std::f32::consts::FRAC_PI_2 * k as f32 / 8.0;
        l.push([w * a.cos().powf(0.7), 3.4 + (ROOF - 3.9) * a.sin().powf(0.9)]);
    }
    let mut out = l.clone();
    out.push([0.0, ROOF - 0.5]);
    out.extend(l.iter().rev().map(|p| [-p[0], p[1]]));
    out
}

/// A place beside or over the road at a station (level: a lining does not
/// lean with the road).
fn place(st: &Station, u: f32, y: f32) -> V3 {
    let p = v::mad(st.pos, st.left, u);
    [p[0], p[1] + y, p[2]]
}

pub struct Tunnel {
    pub name: String,
    pub lining: Buf,
    /// glowing strips under the roof
    pub glow: Buf,
    /// the walls round its two mouths
    pub walls: Buf,
    /// lamps: place
    pub lamps: Vec<V3>,
    /// for the sound of it: places every 20 m
    pub along: Vec<V3>,
}

pub fn build(roads: &Roads, land: &Land) -> Vec<Tunnel> {
    let mut out = Vec::new();
    for (ri, r) in roads.roads.iter().enumerate() {
        for (k, &(a, b)) in land.bores[ri].iter().enumerate() {
            out.push(one(r, a, b, land, format!("tunnel_{}_{k}", crate::track::materials::safe(&r.id))));
        }
    }
    out
}

fn one(r: &BuiltRoad, a: f32, b: f32, land: &Land, name: String) -> Tunnel {
    let mut t = Tunnel { name, lining: Buf::default(), glow: Buf::default(), walls: Buf::default(), lamps: Vec::new(), along: Vec::new() };
    let n = ((b - a + 2.0 * FRONT) / 2.5).ceil().max(2.0) as usize;
    let st: Vec<Station> = (0..=n).map(|i| r.at(a - FRONT + (b - a + 2.0 * FRONT) * i as f32 / n as f32)).collect();
    for w in st.windows(2) {
        let ring = |s: &Station| -> Vec<V3> {
            let e = |sg: f32| surface(s, sg * s.half, r.race);
            // the walk: its kerb, its top, then wall, roof, wall and back
            // (from under the road: their edges differ by millimetres in a bend)
            let under = |sg: f32| v::add(surface(s, sg * (s.half - 0.4), r.race), [0.0, -0.12, 0.0]);
            let mut l = vec![under(1.0), v::add(e(1.0), [0.0, -0.05, 0.0]), v::add(e(1.0), [0.0, 0.13, 0.0])];
            l.extend(arch(s.half).iter().map(|p| place(s, p[0], p[1])));
            l.extend([v::add(e(-1.0), [0.0, 0.13, 0.0]), v::add(e(-1.0), [0.0, -0.05, 0.0]), under(-1.0)]);
            l
        };
        let (p, q) = (ring(&w[0]), ring(&w[1]));
        for i in 0..p.len() - 1 {
            // seen from inside
            let f = [p[i], q[i], q[i + 1], p[i + 1]];
            let mid = v::mul(v::add(v::add(f[0], f[1]), v::add(f[2], f[3])), 0.25);
            let to = v::sub(place(&w[0], 0.0, 2.5), mid);
            let nn = v::cross(v::sub(f[1], f[0]), v::sub(f[3], f[0]));
            t.lining.face(&if v::dot(nn, to) >= 0.0 { f } else { [f[3], f[2], f[1], f[0]] }, 4.0);
        }
    }
    let mut s = a + 5.0;
    while s < b - 3.0 {
        let q = r.at(s);
        let y = ROOF - 0.58;
        let (f, l) = (v::mul([q.fwd[0], 0.0, q.fwd[2]], 0.9), v::mul(q.left, 0.14));
        let c = place(&q, 0.0, y);
        let g = [v::sub(v::sub(c, f), l), v::add(v::sub(c, f), l), v::add(v::add(c, f), l), v::sub(v::add(c, f), l)];
        let down = v::cross(v::sub(g[1], g[0]), v::sub(g[3], g[0]))[1] < 0.0;
        t.glow.face(&if down { g } else { [g[3], g[2], g[1], g[0]] }, 1.0);
        t.lamps.push(place(&q, 0.0, y - 0.15));
        s += 14.0;
    }
    let m = ((b - a) / 20.0).ceil().max(1.0) as usize;
    t.along = (0..m).map(|i| r.at(a + (b - a) * (i as f32 + 0.5) / m as f32).pos).collect();
    for (s, dir) in [(a, 1.0f32), (b, -1.0)] {
        mouth(&mut t.walls, r, s, dir, land);
    }
    t
}

/// The wall round a mouth. `dir`: which way along the road the hill lies.
fn mouth(b: &mut Buf, r: &BuiltRoad, s: f32, dir: f32, land: &Land) {
    let st = r.at(s);
    let roads = &land.roads.roads.roads;
    let own = roads.iter().position(|o| std::ptr::eq(o, r));
    let fwd = v::norm([st.fwd[0] * dir, 0.0, st.fwd[2] * dir]);
    let at = |u: f32, d: f32| v::mad(v::mad(st.pos, st.left, u), fwd, d);
    let hole = arch(st.half);
    let w = st.half + WALK;
    // how high the hill stands at `u`, and the land in front of the wall
    let hill = |u: f32| [0.4f32, 1.6, DEEP, DEEP + 0.8].iter().map(|d| { let q = at(u, *d); land.height(q[0], q[2]) }).fold(f32::NEG_INFINITY, f32::max);
    let low = |u: f32| [-FRONT - 0.2, 0.4].iter().map(|d| { let q = at(u, *d); land.height(q[0], q[2]) }).fold(f32::INFINITY, f32::min);
    // other roads on the line of the wall: how high it may be for the ones
    // that run over it, and is there one beside the tunnel it would block?
    let others = |u: f32| {
        let (mut cap, mut beside) = (f32::INFINITY, false);
        for d in [-FRONT, 0.8, 1.9, DEEP] {
            let q = at(u, d);
            for n in land.roads.near(q[0], q[2]) {
                let Some(i) = n.road else {
                    if n.out < 0.6 && n.y > st.pos[1] + ROOF - 0.5 { cap = cap.min(n.y - 0.12); }
                    continue;
                };
                if n.out > 0.9 || (Some(i) == own && (n.s - s).abs() < 40.0) || land.in_bore(i, n.s).is_some() {
                    continue;
                }
                if n.y < st.pos[1] + ROOF - 0.5 {
                    beside = true;
                } else {
                    cap = cap.min(n.y - if land.on_deck(i, n.s).is_some() { 1.5 } else { 0.12 });
                }
            }
        }
        (cap, beside)
    };
    let mut us: Vec<f32> = hole.iter().map(|p| p[0]).collect();
    for sg in [-1.0f32, 1.0] {
        let mut u = w + 1.0;
        while u < w + 45.0 {
            if u > w + 1.5 && others(sg * u).1 {
                break;
            }
            us.push(sg * u);
            // (where the cutting has run out the wall ends)
            if u > w + 2.0 && hill(sg * u) - low(sg * u) < 0.5 {
                break;
            }
            u += 1.5;
        }
    }
    us.sort_by(|a, b| b.total_cmp(a));
    us.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    let tops: Vec<f32> = us.iter().map(|u| hill(*u).max(if u.abs() < w + 1.2 { st.pos[1] + ROOF + 0.3 } else { f32::NEG_INFINITY }) + 0.45).collect();
    // no notches in its top
    let caps: Vec<f32> = us.iter().map(|u| others(*u).0).collect();
    let top = |i: usize| {
        let near = || i.saturating_sub(1)..=(i + 1).min(us.len() - 1);
        near().map(|k| tops[k]).fold(f32::NEG_INFINITY, f32::max).min(near().map(|k| caps[k]).fold(f32::INFINITY, f32::min))
    };
    let face = |b: &mut Buf, f: [V3; 4], out: V3| {
        let n = v::cross(v::sub(f[1], f[0]), v::sub(f[2], f[0]));
        let n = if v::len(n) > 1e-6 { n } else { v::cross(v::sub(f[2], f[0]), v::sub(f[3], f[0])) };
        if v::len(n) > 1e-6 {
            b.face(&if v::dot(n, out) >= 0.0 { f } else { [f[3], f[2], f[1], f[0]] }, 4.0);
        }
    };
    let back = v::mul(fwd, -1.0);
    let set = |mut p: V3, y: f32| { p[1] = y; p };
    for i in 0..us.len() - 1 {
        let (u0, u1) = (us[i], us[i + 1]);
        let foot = |u: f32| -> f32 {
            match hole.windows(2).find(|h| u.abs() < w - 1e-3 && u <= h[0][0] + 1e-4 && u >= h[1][0] - 1e-4) {
                Some(h) => { let k = if (h[0][0] - h[1][0]).abs() < 1e-5 { 0.0 } else { (h[0][0] - u) / (h[0][0] - h[1][0]) }; st.pos[1] + v::lerp(h[0][1], h[1][1], k) }
                None => low(u) - 1.0,
            }
        };
        let open = u0.abs().max(u1.abs()) < w + 1e-3;
        let (mut f0, mut f1) = (foot(u0), foot(u1));
        if open {
            // the arch's own foot points stand at the wall's height
            if u0.abs() > w - 1e-3 { f0 = st.pos[1] + 3.4; }
            if u1.abs() > w - 1e-3 { f1 = st.pos[1] + 3.4; }
        }
        let (t0, t1) = (top(i), top(i + 1));
        let (p0, p1) = (at(u0, -FRONT), at(u1, -FRONT));
        let (q0, q1) = (at(u0, DEEP), at(u1, DEEP));
        face(b, [set(p0, f0), set(p1, f1), set(p1, t1), set(p0, t0)], back);
        face(b, [set(p0, t0), set(p1, t1), set(q1, t1), set(q0, t0)], [0.0, 1.0, 0.0]);
        // its back shows where the hill falls away behind it
        face(b, [set(q0, t0 - 1.5), set(q1, t1 - 1.5), set(q1, t1), set(q0, t0)], fwd);
    }
    for (i, sg) in [(0usize, 1.0f32), (us.len() - 1, -1.0)] {
        let (u, t) = (us[i], top(i));
        let f = low(u) - 1.0;
        face(b, [set(at(u, -FRONT), f), set(at(u, DEEP), f), set(at(u, DEEP), t), set(at(u, -FRONT), t)], v::mul(st.left, sg));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::project::{Ground, Node, Project, Road};
    use crate::map::roads::{self, Index};

    /// A street on the hill, right over a tunnel's mouth: nothing of the wall
    /// stands on it.
    #[test]
    fn no_wall_across_the_street_above() {
        let mut g = Ground::flat(400.0, 2.0, 0.0);
        for k in 0..g.h.len() {
            let z = g.z0 + (k / g.nx) as f32 * g.cell;
            g.h[k] = ((z + 4.0) * 3.0).clamp(0.0, 14.0);
        }
        let line = |id: &str, a: V3, b: V3, tunnel: bool| {
            let mut r = Road { id: id.into(), nodes: [a, v::lerp3(a, b, 0.5), b].iter().map(|p| Node { pos: *p, width: 6.0, ..Default::default() }).collect(), ..Default::default() };
            if tunnel {
                r.nodes[1..].iter_mut().for_each(|n| { n.extra.insert("tunnel".into(), true.into()); });
            }
            r
        };
        for street in [-1.0f32, 1.0, 3.0] {
            let p = Project { roads: vec![line("t", [0.0, 0.0, -120.0], [0.0, 0.0, 120.0], true), line("over", [-120.0, 14.0, street], [120.0, 14.0, street], false)], ..Default::default() };
            let rs = roads::build(&p);
            let ix = Index::new(&rs, 75.0);
            let land = Land::new(g.clone(), &ix);
            let t = build(&rs, &land);
            assert!(t.len() == 1 && !t[0].walls.pos.is_empty(), "{street}: {} tunnels", t.len());
            for q in &t[0].walls.pos {
                for n in ix.near(q[0], q[2]).iter().filter(|n| n.road == Some(1) && n.out < 0.0) {
                    assert!(q[1] < n.y, "{q:?} stands {:.2} m out of the street", q[1] - n.y);
                }
            }
        }
    }
}
