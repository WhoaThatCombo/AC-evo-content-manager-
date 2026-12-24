//! What the builder adds by itself where the project says nothing: a pit
//! lane beside the start straight of a race track, with its wall, garages
//! and boards.

use super::curve;
use super::lines;
use super::starts::start_at;
use super::project::{Node, Object, Project, Road};
use super::roads::{self, Edge};
use super::v::{self, V3};

const PIT_WIDTH: f32 = 11.0;
/// Between the track's edge and the pit lane's: grass, the wall, grass.
const GAP: f32 = 5.0;

fn object(id: String, kind: &str, more: serde_json::Value) -> Object {
    let mut o = Object { id, kind: kind.into(), ..Default::default() };
    if let serde_json::Value::Object(m) = more {
        o.more = m;
    }
    o
}

/// Add a pit lane to a closed race track without any pit places. Returns
/// what was done.
pub fn pits(p: &mut Project) -> Option<String> {
    let has = |k: &str| p.of_kind(k).next().is_some();
    if has("pit_spot") || has("pit_zone") || p.roads.iter().any(|r| r.preset == "pit_lane") {
        return None;
    }
    let rs = roads::build(p);
    let path = lines::path(p, &rs)?;
    let race = path.over.iter().all(|o| rs.roads[o.0].race);
    if !path.closed || !race {
        return None;
    }
    let n = path.pos.len();
    let ds = path.length / n as f32;
    let (a, b) = path.straight(260.0);
    let start = start_at(p, &path) as f32 * ds;
    // the stretch round the start line that is straight enough
    let long = b - a;
    if long < 230.0 {
        return Some(format!("the longest straight is {long:.0} m: too short for a pit lane, cars start their practice on the grid"));
    }
    let len = long.min(620.0);
    let mid = {
        let s = if start < a { start + path.length } else { start };
        s.clamp(a + len / 2.0, b - len / 2.0)
    };
    let at = |s: f32| -> (V3, V3, f32, V3) {
        let i = ((s / ds).round() as i64).rem_euclid(n as i64) as usize;
        (path.pos[i], path.left[i], path.half[i], path.fwd(i))
    };
    // the side with room: no other road, and the flatter ground
    let ground = p.terrain.as_ref().and_then(|t| super::project::Ground::read(&p.dir, t).ok());
    let cost = |sg: f32| -> f32 {
        let mut c = 0.0;
        for k in 0..=12 {
            let (q, l, h, _) = at(mid - len / 2.0 + len * k as f32 / 12.0);
            for d in [12.0f32, 26.0, 40.0] {
                let x = v::mad(q, l, sg * (h + d));
                for r in rs.roads.iter() {
                    let (s, u) = r.nearest(x);
                    let st = r.at(s);
                    // (the straight itself is h + d away)
                    if u.abs() < st.half + 7.0 {
                        c += 100.0;
                    }
                }
                if let Some(g) = &ground {
                    c += (g.height(x[0], x[2]) - q[1]).abs() * 0.5;
                }
                for o in &p.objects {
                    if v::flat(o.pos, x) < 9.0 {
                        c += 5.0;
                    }
                }
            }
        }
        c + if sg > 0.0 { 0.5 } else { 0.0 }
    };
    let (cl, cr) = (cost(1.0), cost(-1.0));
    let (sg, c) = if cl < cr { (1.0f32, cl) } else { (-1.0, cr) };
    if c > 700.0 {
        return Some("no room for a pit lane beside the longest straight: cars start their practice on the grid".into());
    }
    let ramp = (len * 0.24).clamp(55.0, 110.0);
    let (s0, s1) = (mid - len / 2.0, mid + len / 2.0);
    let mut nodes: Vec<Node> = Vec::new();
    let steps = (len / 22.0).round() as usize;
    for k in 0..=steps {
        let s = s0 + len * k as f32 / steps as f32;
        let t = (v::smooth(0.0, ramp, s - s0) * v::smooth(0.0, ramp, s1 - s)).clamp(0.0, 1.0);
        let (q, l, h, _) = at(s);
        // it leaves from inside the track's own edge
        let wide = v::lerp(4.6, PIT_WIDTH, v::smooth(0.55, 1.0, t));
        let off = v::lerp(h - wide / 2.0, h + GAP + PIT_WIDTH / 2.0, t);
        let mut p = v::mad(q, l, sg * off);
        p[1] = q[1];
        nodes.push(Node { pos: p, width: wide, ..Default::default() });
    }
    let knots: Vec<curve::Knot> = nodes.iter().map(|n| curve::Knot { pos: n.pos, width: n.width, bank: 0.0, tight: false }).collect();
    let line = curve::stations(&knots, false);
    // ---- the wall, the garages
    let full: Vec<&curve::Station> = line.iter().filter(|s| s.half > PIT_WIDTH / 2.0 - 0.15).collect();
    if full.len() > 4 {
        // the wall: the track on the left of its row
        let mut w: Vec<V3> = full.iter().map(|s| v::mad(s.pos, s.left, -sg * (s.half + GAP * 0.5))).collect();
        if sg > 0.0 {
            // the lane lies left of the track, the track to its right
            w.reverse();
        }
        let pts: Vec<V3> = w.iter().step_by(4).copied().chain(w.last().copied()).collect();
        p.objects.push(object("auto_pit_wall".into(), "line_of_props", serde_json::json!({"asset": "pit_wall", "points": pts})));
        let (f0, f1) = (full[0].s, full[full.len() - 1].s);
        let blocks = ((f1 - f0 - 10.0) / 30.6).floor().max(0.0) as usize;
        let from = (f0 + f1) / 2.0 - blocks as f32 * 30.6 / 2.0;
        for k in 0..blocks {
            let s = from + 30.6 * (k as f32 + 0.5);
            let st = line.iter().min_by(|a, b| (a.s - s).abs().total_cmp(&(b.s - s).abs())).unwrap();
            let q = v::mad(st.pos, st.left, sg * (st.half + 1.2 + 4.5 + 0.9));
            let face = v::mul(st.left, -sg);
            let mut o = object(format!("auto_pit_building_{k}"), "prop", serde_json::json!({"asset": "pit_building"}));
            o.pos = q;
            o.yaw = v::yaw_of(face);
            p.objects.push(o);
        }
    }
    let edge = |away: bool| if away { "concrete" } else { "grass" };
    let _ = Edge::Concrete;
    let mut extra = serde_json::Map::new();
    extra.insert("edge_width".into(), serde_json::json!(8.0));
    p.roads.push(Road {
        id: "auto_pit_lane".into(), name: "Pit lane".into(), preset: "pit_lane".into(), nodes, surface: "asphalt".into(), markings: "edge_lines".into(),
        edge_left: edge(sg > 0.0).into(), edge_right: edge(sg < 0.0).into(), lanes: super::project::Lanes { forward: 1, back: 0, speed_kmh: 60.0, ..Default::default() }, traffic: false,
        shape_terrain: Some(14.0), extra, ..Default::default()
    });
    Some(format!("a pit lane of {len:.0} m is laid out {} the start straight", if sg > 0.0 { "left of" } else { "right of" }))
}
