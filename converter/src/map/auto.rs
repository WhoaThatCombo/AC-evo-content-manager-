//! What the builder adds by itself where the project says nothing: a pit
//! lane beside the start straight of a race track, with its wall, garages
//! and boards.

use super::curve;
use super::lines;
use super::starts::start_at;
use super::project::{Junction, Lanes, Node, Object, Project, Road};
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
    let (a0, b0) = path.straight(260.0);
    let start = start_at(p, &path) as f32 * ds;
    // not beside a tunnel (the lane would cut the hill away along the tube,
    // down to nothing at its mouth) or a bridge
    let (a, b) = {
        let special = |i: usize| rs.roads.iter().any(|r| (!r.tunnels.is_empty() || !r.bridges.is_empty()) && {
            let (s, u) = r.nearest(path.pos[i]);
            u.abs() < r.at(s).half && r.tunnels.iter().chain(&r.bridges).any(|t| s > t.0 - 20.0 && s < t.1 + 20.0)
        });
        let k = ((b0 - a0) / ds).floor().max(1.0) as usize;
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for j in (0..=k).filter(|j| !special((((a0 / ds).round() as i64 + *j as i64).rem_euclid(n as i64)) as usize)) {
            match runs.last_mut() {
                Some(r) if r.1 + 1 == j => r.1 = j,
                _ => runs.push((j, j)),
            }
        }
        match runs.iter().max_by_key(|r| (r.1 - r.0, std::cmp::Reverse(r.0))) {
            Some(r) if *r == (0, k) => (a0, b0),
            Some(r) => (a0 + r.0 as f32 * ds, a0 + r.1 as f32 * ds),
            None => (a0, a0),
        }
    };
    // the stretch round the start line that is straight enough
    let long = b - a;
    if long < 230.0 && b0 - a0 >= 230.0 {
        return Some(format!("the start straight runs through a tunnel or over a bridge and leaves {long:.0} m beside them: too short for a pit lane, cars start their practice on the grid"));
    }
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

/// Radius of a roundabout's lane when the project does not say (m).
const RING: f32 = 15.0;

/// Every `roundabout` junction becomes a one-way ring its roads end at. Its
/// `radius` is the middle of the lane, `island`: `none` leaves the middle
/// bare. Returns what could not be done.
pub fn roundabouts(p: &mut Project) -> Vec<String> {
    let mut notes = Vec::new();
    let list: Vec<Junction> = p.junctions.iter().filter(|j| j.kind == "roundabout").cloned().collect();
    for j in list {
        let ends: Vec<(usize, bool)> = j.ends.iter().filter_map(|(id, e)| Some((p.roads.iter().position(|r| r.id == *id && !r.closed && r.nodes.len() > 1)?, e == "end"))).collect();
        if ends.len() < 2 {
            notes.push(format!("roundabout {}: it needs two or more road ends", j.id));
            continue;
        }
        let c = {
            let mut s = [0.0; 3];
            for &(r, e) in &ends {
                let n = &p.roads[r].nodes;
                s = v::add(s, if e { n[n.len() - 1].pos } else { n[0].pos });
            }
            v::mul(s, 1.0 / ends.len() as f32)
        };
        let radius = j.extra.get("radius").and_then(|x| x.as_f64()).map(|x| x as f32).filter(|r| (9.0..80.0).contains(r)).unwrap_or(RING);
        let wide = ends.iter().map(|&(r, _)| p.roads[r].nodes[0].width).fold(0.0, f32::max).clamp(6.0, 9.0);
        let at = |a: f32| -> V3 { [c[0] + radius * a.sin(), c[1], c[2] + radius * a.cos()] };
        // round the middle on its right (left-hand traffic) or its left
        let way = if p.traffic.side == "left" { -1.0f32 } else { 1.0 };
        let id = format!("{}_ring", j.id);
        let first = &p.roads[ends[0].0];
        let mut ring = Road { id: id.clone(), name: "Roundabout".into(), closed: true, surface: first.surface.clone(), markings: "edge_lines".into(), edge_left: first.edge_left.clone(), edge_right: first.edge_right.clone(),
            lanes: Lanes { forward: 1, back: 0, speed_kmh: 30.0, ..Default::default() }, traffic: ends.iter().any(|&(r, _)| p.roads[r].traffic), shape_terrain: Some(10.0), extra: first.extra.clone(), ..Default::default() };
        ring.extra.remove("parking");
        ring.nodes = (0..12).map(|k| Node { pos: at(way * k as f32 / 12.0 * std::f32::consts::TAU), width: wide, ..Default::default() }).collect();
        // the roads stop at the ring, looking at its middle
        for (k, &(r, e)) in ends.iter().enumerate() {
            let road = &mut p.roads[r];
            if e { road.nodes.reverse(); }
            while road.nodes.len() > 2 && v::flat(road.nodes[1].pos, c) < radius + 6.0 {
                road.nodes.remove(1);
            }
            let d = v::sub(road.nodes[1].pos, c);
            let a = d[0].atan2(d[2]);
            let q = at(a);
            road.nodes[0].pos = q;
            // straight in for the last metres
            let far = v::flat(road.nodes[1].pos, c);
            if far > radius + 34.0 {
                let u = v::norm([d[0], 0.0, d[2]]);
                let t = 16.0 / (far - radius);
                let mut n = road.nodes[0].clone();
                n.pos = v::mad(q, u, 16.0);
                n.pos[1] = v::lerp(q[1], road.nodes[1].pos[1], t);
                road.nodes.insert(1, n);
            }
            if e { road.nodes.reverse(); }
            let rid = road.id.clone();
            p.junctions.push(Junction { id: format!("{}_{k}", j.id), pos: q, ends: vec![(rid, if e { "end".into() } else { "start".into() })], kind: "give_way".into(), ..Default::default() });
        }
        p.junctions.retain(|x| x.id != j.id);
        let room = radius - wide / 2.0 - 1.0;
        if j.extra.get("island").and_then(|x| x.as_str()) != Some("none") && room > 4.0 {
            let mut put = |k: usize, a: &str, pos: V3, yaw: f32| {
                let mut o = Object { id: format!("{}_i{k}", j.id), kind: "prop".into(), pos, yaw, ..Default::default() };
                o.more.insert("asset".into(), serde_json::json!(a));
                p.objects.push(o);
            };
            put(0, "tree_beech", c, 40.0);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                put(k + 1, if k % 2 == 0 { "garden_bed" } else { "bush" }, [c[0] + room * 0.62 * a.sin(), c[1], c[2] + room * 0.62 * a.cos()], a.to_degrees());
            }
        }
        p.roads.push(ring);
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_roundabout_is_a_ring_with_its_roads_at_it() {
        let road = |id: &str, a: V3, b: V3| Road { id: id.into(), markings: "two_lane".into(), nodes: [a, v::lerp3(a, b, 0.5), b].iter().map(|q| Node { pos: *q, width: 7.0, ..Default::default() }).collect(), ..Default::default() };
        let mut p = Project { roads: vec![road("a", [0.0, 1.0, 120.0], [0.0, 1.0, 0.0]), road("b", [0.0, 1.0, 0.0], [120.0, 1.0, 0.0]), road("c", [-90.0, 1.0, -90.0], [0.0, 1.0, 0.0])], ..Default::default() };
        p.junctions.push(Junction { id: "j".into(), ends: vec![("a".into(), "end".into()), ("b".into(), "start".into()), ("c".into(), "end".into())], kind: "roundabout".into(), ..Default::default() });
        assert!(roundabouts(&mut p).is_empty());
        assert_eq!((p.roads.len(), p.junctions.len()), (4, 3));
        let rs = roads::build(&p);
        assert_eq!(rs.joints.len(), 3, "{:?}", rs.notes);
        assert!(rs.joints.iter().all(|j| j.through.map(|t| rs.roads[t.0].id.as_str()) == Some("j_ring")));
        // the middle is on the left where one drives on the right
        let r = &rs.roads[3];
        let st = r.at(5.0);
        assert!(v::dot(v::sub([0.0, 1.0, 0.0], st.pos), st.left) > 10.0);
    }
}
