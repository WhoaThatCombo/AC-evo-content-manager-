//! Where cars start and what is timed: grid, pits and hotlap start, the
//! start / finish and sector lines, pit-lane and DRS zones.
//!
//! What the project does not say is laid out here: a grid behind the start
//! line, pit places along the pit lane, a hotlap start before the line.

use super::lines::Path;
use super::project::{Object, Project};
use super::props::settle;
use super::roads::Roads;
use super::v::{self, V3};
use crate::io::pb::{Msg, Val};
use crate::track::ai::{self, Line};
use crate::track::ground::Ground;
use crate::track::pits;
use crate::track::scene::SceneBuilder;
use crate::track::spawns::{self, Gate, Spawns, Spot, CLEARANCE};

/// A car's place on the ground.
pub fn spot(g: &Ground, p: V3, yaw: f32) -> Spot {
    let f = v::heading(yaw);
    // the surface nearest to where it was put (under a bridge, on a deck)
    let mut q = settle(g, p, 2.0);
    let hits = g.hits(p[0], p[2]);
    if !hits.iter().any(|h| (h.y - p[1]).abs() <= 2.0) {
        // put there before a road raised or cut the ground: a car under the
        // ground never gets out of the loading screen
        let near = |l: &mut dyn Iterator<Item = f32>| l.min_by(|a, b| (a - p[1]).abs().total_cmp(&(b - p[1]).abs()));
        if let Some(y) = near(&mut hits.iter().filter(|h| h.drivable).map(|h| h.y)).or_else(|| near(&mut hits.iter().map(|h| h.y))) {
            q[1] = y;
        }
    }
    let mut s = spawns::snap(g, [q[0], q[1] - 2.9, q[2]], f);
    if (s.pos[1] - q[1]).abs() > 1.0 {
        s = Spot { pos: [q[0], q[1] + CLEARANCE, q[2]], fwd: f, up: [0.0, 1.0, 0.0], snapped: false };
    }
    s
}

fn spots(p: &Project, kind: &str, g: &Ground) -> Vec<Spot> {
    p.ordered(kind).iter().map(|o| spot(g, o.pos, o.yaw)).collect()
}

/// The two ends of a line object; one without ends lies across the road at
/// its place.
pub fn ends(o: &Object, path: Option<&Path>) -> Option<[V3; 2]> {
    if let (Some(l), Some(r)) = (o.v3("left"), o.v3("right")) {
        return Some([l, r]);
    }
    if let Some(l) = o.line("points") {
        return Some(l);
    }
    let p = path?;
    let (i, _) = p.nearest(o.pos);
    Some([v::mad(p.pos[i], p.left[i], p.half[i]), v::mad(p.pos[i], p.left[i], -p.half[i])])
}

/// The start line's point on the path (index): the project's, else on the
/// longest straight with room behind it.
pub fn start_at(p: &Project, path: &Path) -> usize {
    let n = path.pos.len();
    let ds = path.length / n.max(1) as f32;
    if let Some([a, b]) = p.of_kind("start_line").next().and_then(|o| ends(o, Some(path))) {
        return path.nearest(v::lerp3(a, b, 0.5)).0;
    }
    if !path.closed {
        // room for a grid behind it
        return ((70.0f32.min(path.length * 0.2)) / ds) as usize % n;
    }
    let (a, b) = path.straight(350.0);
    let s = a + ((b - a) * 0.62).max((b - a - 150.0).min(b - a));
    ((s / ds) as usize) % n
}

/// Grid, pits, hotlap start and timing lines of a new map. `path` starts at
/// the start line; `ideal` is the racing line on it.
pub fn make(p: &Project, path: Option<&Path>, roads: &Roads, g: &Ground) -> Spawns {
    let mut s = Spawns { grid: spots(p, "grid_spot", g), pits: spots(p, "pit_spot", g), hotlap: spots(p, "hotlap_start", g), ..Default::default() };
    let free: Vec<Spot> = p.of_kind("freeroam_place").flat_map(|o| o.spots()).map(|(q, yaw)| spot(g, q, yaw)).collect();
    if let Some(path) = path {
        // (streets to roam and no road named to race on: the longest of them
        // may run through a tunnel, and a grid behind its end lie anywhere)
        if s.grid.is_empty() && p.layout.racing_line.is_none() && !path.closed {
            // (not one that looks back along that road: to the game its car
            // starts the wrong way round)
            s.grid = free.iter().filter(|q| {
                let i = path.nearest(q.pos).0;
                v::flat(path.pos[i], q.pos) > 60.0 || v::dot(path.fwd(i), q.fwd) > 0.8
            }).copied().collect();
        }
        if s.grid.is_empty() {
            let n = if path.closed { 24 } else { 12 };
            s.grid = grid(path, n, g, if path.closed { 0 } else { start_at(p, path) });
            // (a car that starts on a slope across falls over)
            s.grid.retain(|q| q.up[1] > 0.92);
            s.notes.push(format!("{} grid places laid out behind the start line", s.grid.len()));
        }
        if s.pits.is_empty() {
            s.pits = pit_places(roads, g);
            if !s.pits.is_empty() {
                s.notes.push(format!("{} pit places laid out along the pit lane", s.pits.len()));
            }
        }
        if s.hotlap.is_empty() && path.closed {
            // a flying start: before the last bend's exit, on the way to
            // the line
            let back = 260.0f32.min(path.length * 0.25);
            let i = ((path.length - back) / path.length * path.pos.len() as f32) as usize % path.pos.len();
            s.hotlap.push(spot(g, path.pos[i], v::yaw_of(path.fwd(i))));
        }
        s.gates = gates(p, path, g);
    }
    if s.pits.is_empty() {
        s.pits = if free.is_empty() { s.grid.clone() } else { free.clone() };
    }
    if s.pits.is_empty() {
        // a map with nothing on it yet: somewhere on a road, or its middle
        let (q, yaw) = roads.roads.first().map(|r| { let st = r.at(r.length * 0.5); (st.pos, v::yaw_of(st.fwd)) }).unwrap_or(([0.0; 3], 0.0));
        let y = g.below(q[0], g.bounds().1[1] + 1.0, q[2]).map(|h| h.y).unwrap_or(q[1]);
        s.pits.push(spot(g, [q[0], y, q[2]], yaw));
        s.notes.push("no place to start from on the map: one is laid on the first road".into());
    }
    if s.grid.is_empty() {
        s.grid = s.pits.clone();
    }
    if s.hotlap.is_empty() {
        s.hotlap = s.grid.first().copied().into_iter().collect();
    }
    if s.gates.is_empty() {
        // every mode wants a line to start its clock at
        let q = s.grid[0];
        let x = v::left_of(q.fwd);
        let c = v::mad(q.pos, q.fwd, 10.0);
        s.gates.push(spawns::gate(0, v::mad(c, x, 9.0), v::mad(c, x, -9.0), Some(q.fwd), g));
        s.notes.push("no racing line: a start line lies 10 m ahead of the first grid place".into());
    }
    s
}

/// Two staggered columns behind the start line.
fn grid(path: &Path, n: usize, g: &Ground, first: usize) -> Vec<Spot> {
    let ds = path.length / path.pos.len() as f32;
    let count = path.pos.len() as i64;
    let mut out = Vec::new();
    for k in 0..n {
        let back = 8.0 + 8.0 * k as f32;
        if back + 6.0 > if path.closed { path.length * 0.5 } else { first as f32 * ds } {
            break;
        }
        let i = (first as i64 - (back / ds).round() as i64).rem_euclid(count) as usize;
        let side = (path.half[i] * 0.45).min(2.9);
        let u = if path.half[i] < 2.9 { 0.0 } else if k % 2 == 0 { side } else { -side };
        out.push(spot(g, v::mad(path.pos[i], path.left[i], u), v::yaw_of(path.fwd(i))));
    }
    out
}

/// Places along the pit lane's far side, where it is wide enough.
pub fn pit_places(roads: &Roads, g: &Ground) -> Vec<Spot> {
    let Some(r) = roads.roads.iter().find(|r| r.pit) else { return Vec::new() };
    let wide = r.line.iter().map(|s| s.half).fold(0.0, f32::max);
    // the side away from the track
    let away = {
        let m = r.at(r.length * 0.5);
        let d = |sg: f32| {
            let q = v::mad(m.pos, m.left, sg * 30.0);
            roads.roads.iter().filter(|o| !o.pit).map(|o| v::flat(o.at(o.nearest(q).0).pos, q)).fold(f32::INFINITY, f32::min)
        };
        if d(1.0) >= d(-1.0) { 1.0 } else { -1.0 }
    };
    let mut out = Vec::new();
    let mut s = 0.0;
    while s < r.length && out.len() < 36 {
        let st = r.at(s);
        if st.half > wide - 0.4 && s > 20.0 && s < r.length - 20.0 {
            let u = away * (st.half - 1.9).max(0.0);
            out.push(spot(g, r.point(s, u), v::yaw_of(st.fwd)));
            s += 7.0;
        } else {
            s += 1.0;
        }
    }
    // the first box is the one nearest the exit, as the game's tracks have
    out.reverse();
    out
}

/// The point within `reach` of `k` where the track bends the least (the
/// nearest of those alike).
fn calm(path: &Path, k: usize, reach: usize) -> usize {
    let n = path.pos.len();
    let ds = path.length / n as f32;
    let a = ((20.0 / ds) as usize).max(1);
    let bend = |i: usize| {
        let (f, h) = (path.fwd((i + n - a) % n), path.fwd((i + a) % n));
        (v::dot(f, h).clamp(-1.0, 1.0)).acos()
    };
    // (from the wanted point outwards: 2 degrees less are worth going there)
    (1..=2 * reach).map(|d| if d % 2 == 0 { (k + d / 2) % n } else { (k + n - d.div_ceil(2)) % n }).fold(k, |b, i| if bend(i) < bend(b) - 0.035 { i } else { b })
}

/// Across the track and the run-off beside it: whoever misses a sector's gate
/// loses the whole lap (the game's own are 26 to 110 m wide). Not where
/// another part of the track lies beside it.
fn wide(path: &Path, k: usize) -> [V3; 2] {
    const MORE: f32 = 7.0;
    let n = path.pos.len();
    let ds = path.length / n as f32;
    let side = |u: f32| {
        let e = v::mad(path.pos[k], path.left[k], u * (path.half[k] + MORE + 3.0));
        let other = (0..n).any(|i| {
            let d = i.abs_diff(k);
            d.min(n - d) as f32 * ds > 60.0 && v::flat(path.pos[i], e) < path.half[i] + 4.0
        });
        v::mad(path.pos[k], path.left[k], u * (path.half[k] + if other { 0.0 } else { MORE }))
    };
    [side(1.0), side(-1.0)]
}

fn gates(p: &Project, path: &Path, g: &Ground) -> Vec<Gate> {
    let mut out: Vec<Gate> = Vec::new();
    let at = |[a, b]: [V3; 2]| { let i = path.nearest(v::lerp3(a, b, 0.5)).0; (i, path.fwd(i)) };
    let start = p.of_kind("start_line").next().and_then(|o| ends(o, Some(path)));
    let finish = p.of_kind("finish_line").next().and_then(|o| ends(o, Some(path)));
    let mut sectors: Vec<(usize, [V3; 2], V3)> = p.ordered("sector_line").iter().filter_map(|o| ends(o, Some(path))).map(|e| { let (i, f) = at(e); (i, e, f) }).collect();
    let across = |i: usize| [v::mad(path.pos[i], path.left[i], path.half[i]), v::mad(path.pos[i], path.left[i], -path.half[i])];
    let n = path.pos.len();
    let first = if path.closed { 0 } else { start_at(p, path) };
    if sectors.is_empty() && path.closed && path.length > 900.0 {
        // three sectors, as most of the game's circuits
        for k in [n / 3, 2 * n / 3] {
            let k = calm(path, k, n / 14);
            sectors.push((k, wide(path, k), path.fwd(k)));
        }
    }
    let s0 = start.or(if path.closed { finish } else { None }).unwrap_or_else(|| across(first));
    if let Some(f) = finish.or((!path.closed).then(|| across(n - 1 - (25.0 / (path.length / n as f32)) as usize % n))) {
        // a finish of its own ends the last sector
        if v::flat(v::lerp3(f[0], f[1], 0.5), v::lerp3(s0[0], s0[1], 0.5)) > 20.0 {
            let (i, d) = at(f);
            sectors.push((i, f, d));
        }
    }
    sectors.sort_by_key(|x| (x.0 + n - first) % n);
    for (k, (_, e, f)) in sectors.into_iter().enumerate() {
        out.push(spawns::gate(k as u32 + 1, e[0], e[1], Some(f), g));
    }
    let (_, f) = at(s0);
    // the start / finish line comes last
    out.push(spawns::gate(0, s0[0], s0[1], Some(f), g));
    out
}

/// Metres from the edge of the road raced on, outwards.
fn beside_track(roads: &Roads, q: V3) -> f32 {
    roads.roads.iter().filter(|r| !r.pit).map(|r| {
        let (s, u) = r.nearest(q);
        let st = r.at(s);
        // (a road over or under the lane is no neighbour)
        if (st.pos[1] - q[1]).abs() > 4.0 { f32::INFINITY } else { v::flat(st.pos, q).max(u.abs()) - st.half }
    }).fold(f32::INFINITY, f32::min)
}

/// The pit lane: its AI line and its zones. `ideal` is the racing line.
pub fn pit_lane(p: &Project, roads: &Roads, ideal: &Line, g: &Ground, kinds: &[crate::track::classes::Kind], grid: &[V3], notes: &mut Vec<String>) -> (Option<Line>, Option<pits::Zones>) {
    let mut zones = None;
    let mut line = None;
    if let Some(r) = roads.roads.iter().find(|r| r.pit) {
        let mut raw: Vec<V3> = r.line.iter().map(|s| s.pos).collect();
        // on from the racing line and back to it
        for (at_end, take) in [(false, 40.0f32), (true, 40.0)] {
            let e = if at_end { raw[raw.len() - 1] } else { raw[0] };
            let (i, _) = ideal.nearest(e);
            let s = ideal.samples[i].dist + if at_end { take } else { -take };
            let s = if ideal.closed { s.rem_euclid(ideal.length) } else { s.clamp(0.0, ideal.length) };
            let q = ideal.at(s).pos;
            if at_end { raw.push(q) } else { raw.insert(0, q) }
        }
        let cut = pits::trim(&raw, ideal);
        let mut l = ai::build(&cut, false, ai::PIT_STEP, g, kinds, true, None);
        if l.samples.len() > 8 {
            let ends = (ideal.nearest(l.samples[0].pos).1, ideal.nearest(l.samples[l.samples.len() - 1].pos).1);
            if ends.0 > 20.0 || ends.1 > 20.0 {
                notes.push(format!("the pit lane does not join the track (its ends are {:.0} and {:.0} m away): the AI will not use it", ends.0, ends.1));
            } else {
                let edge = |q: V3| beside_track(roads, q);
                zones = Some(pits::zones_beside(&mut l, ideal, kinds, grid, Some(&edge)));
                line = Some(l);
            }
        }
    }
    if let Some(z) = own_pit_zones(p) {
        let sc = zones.as_ref().and_then(|z: &pits::Zones| z.sc_line.clone());
        // the limiter's stretch of the lane follows the zone that was drawn
        if let (Some(l), Some(m)) = (&mut line, z.polygons.iter().find(|p| p.0 == "pitlane_main")) {
            if let Some(r) = pits::under(l, &m.1) {
                pits::limit(l, r);
            }
        }
        zones = Some(pits::Zones { sc_line: sc, ..z });
    }
    (line, zones)
}

/// `pit_zone` objects: the outline cut where the entry and exit lines cross
/// it is the limiter; without lines the whole outline is.
fn own_pit_zones(p: &Project) -> Option<pits::Zones> {
    let mut z = pits::Zones::default();
    for o in p.of_kind("pit_zone") {
        let mut poly = o.points("points");
        if poly.len() < 3 {
            continue;
        }
        let quad = |l: [V3; 2], to: V3| -> Vec<V3> {
            // a line as a thin zone, 2 m deep towards the pit
            let m = v::lerp3(l[0], l[1], 0.5);
            let d = v::left_of(v::sub(l[1], l[0]));
            let d = if v::dot(d, v::sub(to, m)) < 0.0 { v::mul(d, -1.0) } else { d };
            vec![l[0], l[1], v::mad(l[1], d, 2.0), v::mad(l[0], d, 2.0)]
        };
        let c = { let mut s = [0.0; 3]; for q in &poly { s = v::add(s, *q); } v::mul(s, 1.0 / poly.len() as f32) };
        for (name, key) in [("pitlane_entry", "entry"), ("pitlane_exit", "exit")] {
            if let Some(l) = o.line(key) {
                z.polygons.push((name.into(), quad(l, c)));
            }
        }
        // the game's zones have at most 31 corners
        while poly.len() > 30 {
            let k = (0..poly.len()).min_by(|&a, &b| {
                let bend = |i: usize| { let n = poly.len(); let (p, q, r) = (poly[(i + n - 1) % n], poly[i], poly[(i + 1) % n]); ((q[0] - p[0]) * (r[2] - p[2]) - (q[2] - p[2]) * (r[0] - p[0])).abs() };
                bend(a).total_cmp(&bend(b))
            }).unwrap();
            poly.remove(k);
        }
        z.polygons.push(("pitlane_main".into(), poly));
    }
    (!z.polygons.is_empty()).then_some(z)
}

/// `drs_zone` objects -> the layout's DRS container.
pub fn drs(p: &Project, path: Option<&Line>, b: &mut SceneBuilder, stem: &str) -> Option<String> {
    let line = path?;
    let mut polys: Vec<Vec<V3>> = Vec::new();
    for o in p.of_kind("drs_zone") {
        let (Some(a), Some(z)) = (o.line("start"), o.line("end")) else { continue };
        let s = |l: [V3; 2]| line.samples[line.nearest(v::lerp3(l[0], l[1], 0.5)).0].dist / line.length.max(1.0);
        polys.push(crate::track::drs::polygon(&crate::track::drs::Zone { detection: 0.0, start: s(a), end: s(z) }, line));
    }
    if polys.is_empty() {
        return None;
    }
    let c = format!("drs_zones_{stem}");
    let mut inst = Msg::default();
    inst.push(118, Val::Msg(Msg::default()));
    b.add(Some(&c), pits::zone_entity("drs_zones", &polys, vec![inst]));
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{lines, project::Node, project::Road, roads};
    use crate::track::ground::Tri;

    fn flat() -> Ground {
        Ground::from_triangles(vec![Tri { v: [[-900.0, 0.0, -900.0], [-900.0, 0.0, 900.0], [900.0, 0.0, 900.0]], surface: 0 }, Tri { v: [[-900.0, 0.0, -900.0], [900.0, 0.0, 900.0], [900.0, 0.0, -900.0]], surface: 0 }], vec![true])
    }

    fn oval() -> Project {
        let n = 20;
        let nodes = (0..n).map(|i| { let a = i as f32 / n as f32 * std::f32::consts::TAU; Node { pos: [260.0 * a.sin(), 0.0, 420.0 * a.cos()], width: 12.0, ..Default::default() } }).collect();
        Project { roads: vec![Road { id: "r".into(), closed: true, nodes, markings: "race".into(), ..Default::default() }], ..Default::default() }
    }

    #[test]
    fn a_circuit_gets_everything_it_needs() {
        let p = oval();
        let rs = roads::build(&p);
        let mut path = lines::path(&p, &rs).unwrap();
        let i = start_at(&p, &path);
        path.rotate(i);
        let g = flat();
        let s = make(&p, Some(&path), &rs, &g);
        assert_eq!((s.grid.len(), s.hotlap.len(), s.gates.len()), (24, 1, 3));
        assert_eq!(s.gates[2].n, 0);
        // pole sits behind the line and looks at it
        let c = v::lerp3(s.gates[2].corners[0], s.gates[2].corners[1], 0.5);
        assert!(v::dot(v::sub(c, s.grid[0].pos), s.grid[0].fwd) > 5.0);
        for q in &s.grid {
            assert!(q.snapped && path.nearest(q.pos).1.abs() < 3.5);
        }
        assert!(!s.pits.is_empty());
    }

    #[test]
    fn an_open_road_starts_and_ends() {
        let mut p = oval();
        p.roads[0].closed = false;
        p.objects.push(serde_json::from_str(r#"{"id":"f","kind":"freeroam_place","pos":[0,0,0],"yaw":0,"name":"Car park","type":"parking","spots":[[5,0.2,5,90],[9,0,5,90]]}"#).unwrap());
        let rs = roads::build(&p);
        let path = lines::path(&p, &rs).unwrap();
        let g = flat();
        let s = make(&p, Some(&path), &rs, &g);
        // starts on the free roam places, a finish and a start line
        assert_eq!((s.pits.len(), s.gates.len()), (2, 2));
        // streets only: the grid is there too. With a road to race on it is
        // laid on that one
        assert_eq!(s.grid.len(), 2);
        p.layout.racing_line = Some(p.roads[0].id.clone());
        let on = make(&p, Some(&path), &rs, &g).grid;
        assert!(on.len() > 2 && on.iter().all(|q| path.nearest(q.pos).1.abs() < 3.5));
        assert!((v::yaw_of(s.pits[0].fwd) - 90.0).abs() < 0.1 && (s.pits[0].pos[1] - CLEARANCE).abs() < 1e-3);
    }

    /// A car on the racing line or the grid is never in the pits: with a
    /// zone over the line the game's AI drives in after a lap and stays.
    #[test]
    fn no_template_races_through_its_pits() {
        let mut lanes = 0;
        for (t, name, _) in crate::map::templates::LIST {
            let d = std::env::temp_dir().join(format!("aceconv_map_race_{t}"));
            let _ = std::fs::remove_dir_all(&d);
            crate::map::templates::new(&d, name, t, None).unwrap();
            let (line, zones, grid, track) = crate::map::build::race_of(Project::read(&d).unwrap()).unwrap();
            let _ = std::fs::remove_dir_all(&d);
            lanes += zones.iter().filter(|z| z.0 == "pitlane_main").count();
            for (z, poly) in &zones {
                assert!(poly.len() >= 4, "{t} {z}");
                assert!(pits::inside(poly, &line).is_empty(), "{t}: the line runs through {z}");
                assert!(pits::inside(poly, &grid).is_empty(), "{t}: a grid place in {z}");
                // nor is anybody who uses all of the track
                let on = pits::inside(poly, &track);
                assert!(on.is_empty(), "{t}: {z} reaches onto the track at {} places, first {:?}", on.len(), track[on[0]]);
            }
        }
        assert!(lanes >= 1);
    }

    /// A place drawn before the ground there was raised stands on it.
    #[test]
    fn a_start_is_never_under_the_ground() {
        use crate::track::ground::Tri;
        let quad = |y: f32| [Tri { v: [[-50.0, y, -50.0], [-50.0, y, 50.0], [50.0, y, 50.0]], surface: 0 }, Tri { v: [[-50.0, y, -50.0], [50.0, y, 50.0], [50.0, y, -50.0]], surface: 0 }];
        let mut t: Vec<Tri> = quad(5.0).into();
        let g = Ground::from_triangles(t.clone(), vec![true]);
        for y in [0.3f32, 4.0, 5.0, 6.5, 30.0] {
            let s = spot(&g, [1.0, y, 2.0], 0.0);
            assert!((s.pos[1] - 5.0 - CLEARANCE).abs() < 0.05, "{y}: {:?}", s.pos);
        }
        // under a bridge it stays there
        t.extend(quad(11.0));
        let g = Ground::from_triangles(t, vec![true]);
        assert!((spot(&g, [1.0, 4.6, 2.0], 0.0).pos[1] - 5.0 - CLEARANCE).abs() < 0.05);
        assert!((spot(&g, [1.0, 10.6, 2.0], 0.0).pos[1] - 11.0 - CLEARANCE).abs() < 0.05);
    }

    /// A circuit's own sector gates lie where the track is straight, and are
    /// wide enough for whoever runs wide.
    #[test]
    fn sector_gates_are_hard_to_miss() {
        let d = std::env::temp_dir().join("aceconv_map_sector_gates");
        let _ = std::fs::remove_dir_all(&d);
        let p = crate::map::templates::new(&d, "Gates", "small_circuit", None).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        let rs = roads::build(&p);
        let path = lines::path(&p, &rs).unwrap();
        let t = vec![Tri { v: [[-2000.0, 0.0, -2000.0], [2000.0, 0.0, -2000.0], [2000.0, 0.0, 2000.0]], surface: 0 }, Tri { v: [[-2000.0, 0.0, -2000.0], [2000.0, 0.0, 2000.0], [-2000.0, 0.0, 2000.0]], surface: 0 }];
        let gs = gates(&p, &path, &Ground::from_triangles(t, vec![true]));
        assert_eq!(gs.len(), 3);
        for g in &gs[..2] {
            assert!(v::flat(g.corners[0], g.corners[1]) > 26.0);
            let k = path.nearest(v::lerp3(g.corners[0], g.corners[1], 0.5)).0;
            let n = path.pos.len();
            let a = (20.0 / (path.length / n as f32)) as usize;
            let turn = v::dot(path.fwd((k + n - a) % n), path.fwd((k + a) % n)).clamp(-1.0, 1.0).acos().to_degrees();
            assert!(turn < 25.0, "{turn} degrees");
        }
    }
}
