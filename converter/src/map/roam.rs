//! Life on the map: traffic lanes from the roads, people, parked cars and
//! the places a free drive starts from. The work is done in traffic.rs,
//! people.rs and places.rs; here the project becomes their input and their
//! output goes into the scene.
//!
//! Roads, crossings and places stay in the main scene: inside a container
//! the game changes their ids, and `traffic.roadcache` and the server's list
//! of places would name nobody.

use super::people::{self, Crowd, Parked, Person, Pose, RoadLine};
use super::places::{self, Kind, Place};
use super::project::Project;
use super::props;
use super::roads::{Joint, Roads};
use super::starts;
use super::traffic::{self, At, Junction, Point, Road, Rule, Side};
use super::v::V3;
use crate::track::ai::Line;
use crate::track::ground::Ground;
use crate::track::scene::SceneBuilder;

pub const PEOPLE: &str = "decor_people";
pub const CARS: &str = "decor_parked_cars";

/// The crossing a joint is to the traffic.
fn crossing(rs: &Roads, j: &Joint) -> Junction {
    let mut ends: Vec<(String, At)> = Vec::new();
    for a in &j.arms {
        let r = &rs.roads[a.road];
        let at = if a.at < 1.0 && !r.closed { At::Start } else if a.at > r.length - 1.0 && !r.closed { At::End } else { At::Along(a.at) };
        // (a road that gives way in the middle has an arm on both sides)
        if !ends.iter().any(|e| e.0 == r.id && e.1 == at) {
            ends.push((r.id.clone(), at));
        }
    }
    if let Some((t, s)) = j.through {
        ends.push((rs.roads[t].id.clone(), At::Along(s)));
    }
    Junction { id: j.id.clone(), pos: j.pos, ends, rule: Rule::of(&j.kind), radius: None }
}

/// The lanes of a map; None where no road carries traffic.
pub fn lanes(p: &Project, rs: &Roads, track: &str) -> Option<traffic::Output> {
    let drives = |i: usize| { let r = &rs.roads[i]; r.def.traffic && !r.race && !r.pit };
    if p.traffic.density <= 0.0 || !(0..rs.roads.len()).any(drives) {
        return None;
    }
    let roads = rs.roads.iter().enumerate().map(|(i, r)| Road {
        id: r.id.clone(), line: r.line.iter().map(|s| Point { pos: s.pos, half: s.half, bank: s.bank }).collect(), closed: r.closed,
        forward: r.def.lanes.forward, back: r.def.lanes.back, speed_kmh: r.def.lanes.speed_kmh, traffic: drives(i),
    }).collect();
    let junctions = rs.joints.iter().filter(|j| j.arms.iter().any(|a| drives(a.road))).map(|j| crossing(rs, j)).collect();
    let out = traffic::build(&traffic::Input { track: track.into(), roads, junctions, side: if rs.left_hand { Side::Left } else { Side::Right }, density: p.traffic.density });
    (out.stats.lanes > 0).then_some(out)
}

/// What came of it, for the report and the files.
#[derive(Default)]
pub struct Done {
    pub files: Vec<(String, Vec<u8>)>,
    pub report: Vec<String>,
    pub notes: Vec<String>,
    /// there is something to roam for
    pub roam: bool,
    /// parked cars need the wall surface
    pub walls: bool,
}

/// Put it all into the scene. `line`: the road of a base track; `more`: what
/// the streets got by themselves.
pub fn add(p: &Project, rs: &Roads, line: Option<&Line>, g: &Ground, game: Option<&crate::io::kspkg::Pkg>, more: super::life::Life, b: &mut SceneBuilder) -> Done {
    let mut d = Done::default();
    let track = b.track.clone();
    // ---- traffic
    let t = lanes(p, rs, &track);
    if let Some(t) = &t {
        b.main.entities.extend(t.entities.iter().cloned());
        d.files.extend(t.files.iter().cloned());
        d.notes.extend(t.notes.iter().cloned());
        d.report.push(format!("traffic: {} lanes, {:.1} km, {} crossings", t.stats.lanes, t.stats.lane_km, t.stats.crossings));
    }
    // ---- places
    let list: Vec<Place> = p.of_kind("freeroam_place").map(|o| {
        let spots: Vec<(V3, f32)> = o.spots().into_iter().map(|(q, yaw)| (starts::spot(g, q, yaw).pos, yaw)).collect();
        Place { id: o.id.clone(), name: o.s("name").filter(|n| !n.trim().is_empty()).unwrap_or("Place").into(), kind: Kind::of(o.s("type").unwrap_or("")), pos: props::settle(g, o.pos, 2.0), spots }
    }).collect();
    let pl = places::build(&track, &list);
    b.main.entities.extend(pl.entities.iter().cloned());
    d.notes.extend(pl.notes.iter().cloned());
    d.roam = !list.is_empty() || t.is_some();
    if d.roam {
        d.files.push((places::JSON.into(), places::json_file(&track, &pl, t.as_ref())));
    }
    // ---- people and parked cars
    let ground = |q: V3| -> Option<(V3, V3)> {
        let h = g.hits(q[0], q[2]).into_iter().filter(|h| (h.y - q[1]).abs() < 6.0).min_by(|a, b| (a.y - q[1]).abs().total_cmp(&(b.y - q[1]).abs()))?;
        Some(([q[0], h.y, q[2]], h.normal))
    };
    let mut persons: Vec<Person> = p.of_kind("person").map(|o| Person { pos: o.pos, yaw: Some(o.yaw), pose: Pose::of(o.s("pose").unwrap_or("")), who: None }).collect();
    let crowds: Vec<Crowd> = p.of_kind("crowd").map(|o| Crowd { points: o.points("points"), per_100m2: o.f("per_100m2").unwrap_or(12.0), seed: o.f("seed").unwrap_or(1.0) as u32, pose: Pose::of(o.s("pose").unwrap_or("")), look: o.v3("look") }).collect();
    let mut cars: Vec<Parked> = p.of_kind("parked_car").map(|o| Parked { pos: o.pos, yaw: o.yaw, model: o.s("model").unwrap_or("").into() }).collect();
    persons.extend(more.people);
    cars.extend(more.cars);
    let mut roads: Vec<RoadLine> = rs.roads.iter().map(|r| RoadLine { line: r.line.iter().map(|s| (s.pos, s.half)).collect(), closed: r.closed }).collect();
    roads.extend(line.map(|l| RoadLine { line: l.samples.iter().map(|s| (s.pos, s.sides[0].max(s.sides[1]).max(2.0))).collect(), closed: l.closed }));
    let figures: Vec<people::Figure> = p.of_kind("figure").map(|o| people::Figure { mesh: o.s("mesh").unwrap_or("").into(), pos: o.pos, yaw: o.yaw, scale: o.f("scale").unwrap_or(1.0) }).collect();
    if persons.is_empty() && crowds.is_empty() && cars.is_empty() && figures.is_empty() {
        return d;
    }
    let mut w = people::place(&track, &persons, &crowds, &cars, p.crowd.density, &roads, &ground);
    d.notes.append(&mut w.notes);
    let (mut more, n, mut notes) = people::figures(&track, &figures, &|m| game.map_or(true, |g| g.find(m).is_some()));
    w.people.append(&mut more);
    d.notes.append(&mut notes);
    if n > 0 {
        d.report.push(format!("{n} other figure(s)"));
    }
    // the cars are hit as this map's own wall surface
    for (_, e) in &mut w.cars {
        e.actor.1.set_str(3, props::WALL);
    }
    d.walls = !w.cars.is_empty();
    d.report.push(format!("{} people, {} parked car(s)", w.count, cars.len()));
    for (stem, list) in [(PEOPLE, w.people), (CARS, w.cars)] {
        if !list.is_empty() {
            b.container(stem, false);
            b.containers[stem].scene.entities.extend(list);
        }
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::project::{Junction as J, Node, Road as R};
    use crate::map::roads;

    #[test]
    fn a_t_crossing_joins_the_lanes() {
        let road = |id: &str, pts: &[V3]| R { id: id.into(), markings: "two_lane".into(), nodes: pts.iter().map(|p| Node { pos: *p, width: 7.0, ..Default::default() }).collect(), ..Default::default() };
        let mut p = Project {
            roads: vec![road("a", &[[0.0, 0.0, -300.0], [0.0, 0.0, 300.0]]), road("b", &[[300.0, 0.0, 0.0], [0.0, 0.0, 0.0]])],
            junctions: vec![J { id: "j".into(), ends: vec![("b".into(), "end".into())], ..Default::default() }],
            ..Default::default()
        };
        let rs = roads::build(&p);
        let c = crossing(&rs, &rs.joints[0]);
        assert_eq!(c.ends, vec![("b".to_string(), At::End), ("a".to_string(), At::Along(300.0))]);
        let t = lanes(&p, &rs, "t").unwrap();
        assert!(t.stats.crossings >= 1 && t.stats.movements >= 6, "{:?}", t.stats);
        assert_eq!(t.files[0].0, traffic::CACHE);
        p.traffic.density = 0.0;
        assert!(lanes(&p, &rs, "t").is_none());
        // two roads crossing in the open: both run through
        p.junctions.clear();
        p.roads[1] = road("b", &[[300.0, 0.0, 0.0], [-300.0, 0.0, 0.0]]);
        let rs = roads::build(&p);
        assert_eq!(crossing(&rs, &rs.joints[0]).ends, vec![("b".to_string(), At::Along(300.0)), ("a".to_string(), At::Along(300.0))]);
    }
}
