//! What makes a street of houses look lived in: lamps along its pavements,
//! trees where there is room for them, parked cars, benches, a few people.
//! Streets of a real place come with nothing but their houses.
//!
//! Every street with a pavement gets it, wherever there is room between the
//! kerb and the houses; where the map maker put lamps, cars or people of their
//! own, nothing is added. A road with `"life": false` is left alone.

use super::library;
use super::people::{Parked, Person, Pose};
use super::project::Project;
use super::props::{self, Put, Shapes};
use super::matout::Store;
use super::roads::{surface, BuiltRoad, Edge, Roads};
use super::terrain::Land;
use super::v::{self, V3};
use crate::track::ground::Ground;

/// Between two lamps of a street.
const LAMPS: f32 = 34.0;
/// Between two trees.
const TREES: f32 = 11.0;
/// So many parked cars and people a map gets at most.
const CARS: usize = 800;
const PEOPLE: usize = 160;
const CELL: f32 = 24.0;

/// Cars and people to put in the scene with the map's own.
#[derive(Default)]
pub struct Life {
    pub cars: Vec<Parked>,
    pub people: Vec<Person>,
    pub lamps: usize,
    pub trees: usize,
}

/// A thing's outline on the ground.
struct Box2 {
    c: [f32; 2],
    f: [f32; 2],
    lo: [f32; 2],
    hi: [f32; 2],
    house: bool,
}

impl Box2 {
    /// Metres outside it.
    fn out(&self, x: f32, z: f32) -> f32 {
        let d = [x - self.c[0], z - self.c[1]];
        let (u, w) = (d[0] * self.f[1] - d[1] * self.f[0], d[0] * self.f[0] + d[1] * self.f[1]);
        let q = [(self.lo[0] - u).max(u - self.hi[0]), (self.lo[1] - w).max(w - self.hi[1])];
        if q[0] > 0.0 && q[1] > 0.0 { q[0].hypot(q[1]) } else { q[0].max(q[1]) }
    }
}

/// What stands on the map, found by place.
#[derive(Default)]
struct Busy {
    list: Vec<Box2>,
    at: std::collections::BTreeMap<(i32, i32), Vec<u32>>,
}

impl Busy {
    fn add(&mut self, b: Box2) {
        let r = b.lo.iter().chain(&b.hi).fold(0f32, |a, x| a.max(x.abs())) * 1.42 + 7.0;
        let c = |v: f32| (v / CELL).floor() as i32;
        for j in c(b.c[1] - r)..=c(b.c[1] + r) {
            for i in c(b.c[0] - r)..=c(b.c[0] + r) {
                self.at.entry((i, j)).or_default().push(self.list.len() as u32);
            }
        }
        self.list.push(b);
    }
    /// Metres to the nearest thing (7 or more: as good as none).
    fn near(&self, x: f32, z: f32) -> f32 {
        self.at.get(&((x / CELL).floor() as i32, (z / CELL).floor() as i32)).into_iter().flatten().map(|k| self.list[*k as usize].out(x, z)).fold(f32::INFINITY, f32::min)
    }
    /// Is there a house within about 25 m?
    fn lived(&self, x: f32, z: f32) -> bool {
        let (i, j) = ((x / CELL).floor() as i32, (z / CELL).floor() as i32);
        (-1..=1).any(|a| (-1..=1).any(|b| self.at.get(&(i + a, j + b)).is_some_and(|l| l.iter().any(|k| { let b = &self.list[*k as usize]; b.house && b.out(x, z) < 25.0 }))))
    }
}

/// A number all things of a block share. The game draws equal things of a
/// block in one go, each other kind costs it time again: a block has three
/// kinds of cars and two of people, the next one others.
fn block(q: V3) -> u64 {
    let c = |v: f32| (v / 200.0).floor() as i64;
    crate::ids::fnv1a64(&format!("{} {}", c(q[0]), c(q[2])))
}

fn beside(r: &BuiltRoad, s: f32, left: bool, d: f32) -> V3 {
    let t = r.at(s);
    let sg = if left { 1.0 } else { -1.0 };
    let e = surface(&t, sg * t.half, r.race);
    [e[0] + t.left[0] * sg * d, e[1], e[2] + t.left[2] * sg * d]
}

/// Do any of these stand within `r` metres?
fn within(l: &[V3], q: V3, r: f32) -> bool {
    l.iter().any(|p| v::flat(*p, q) < r)
}

pub fn add(p: &Project, rs: &Roads, land: &Land, puts: &mut Vec<Put>, shapes: &mut Shapes, store: &mut Store, g: &Ground) -> Life {
    let mut out = Life::default();
    // (to find out what costs what: ACECONV_LIFE=lamps,trees has only those)
    let only = std::env::var("ACECONV_LIFE").ok();
    let on = |k: &str| only.as_ref().is_none_or(|o| o.split(',').any(|x| x == k));
    let wants = |r: &BuiltRoad| !r.race && !r.pit && !r.paving.loose() && r.def.extra.get("life").and_then(|x| x.as_bool()) != Some(false) && r.def.extra.get("roadside").and_then(|x| x.as_str()) != Some("none");
    let paved = |r: &BuiltRoad, s: f32, left: bool| r.edge(&r.at(s), left) == Edge::Concrete;
    if land.given || !rs.roads.iter().any(|r| wants(r) && (paved(r, r.length * 0.5, true) || paved(r, r.length * 0.5, false))) {
        return out;
    }
    // ---- what is there
    let houses: std::collections::BTreeSet<String> = library::list().into_iter().filter(|x| x.2 == "Buildings").map(|x| x.0).collect();
    let mut busy = Busy::default();
    for t in puts.iter() {
        let Some(s) = shapes.get(&t.asset, store) else { continue };
        if s.hi[1] - s.lo[1] < 0.25 {
            continue;
        }
        // (a tree's trunk, not its crown)
        let slim = s.plant && s.hi[1] > 2.5;
        let k = |i: usize, x: f32| if slim { x.clamp(-0.5, 0.5) } else { x * t.scale[i] };
        busy.add(Box2 { c: [t.pos[0], t.pos[2]], f: { let f = v::norm([t.fwd[0], 0.0, t.fwd[2]]); [f[0], f[2]] }, lo: [k(0, s.lo[0]), k(2, s.lo[2])], hi: [k(0, s.hi[0]), k(2, s.hi[2])], house: houses.contains(&t.asset) });
    }
    let lamps: Vec<V3> = puts.iter().filter(|t| t.asset.starts_with("lamp") || t.asset == "power_pole").map(|t| t.pos).collect();
    let own = |k: &str| -> Vec<V3> { p.of_kind(k).map(|o| o.pos).collect() };
    let cars = own("parked_car");
    let crowd: Vec<V3> = own("person").into_iter().chain(own("crowd")).collect();
    let joints: Vec<V3> = rs.joints.iter().map(|j| j.pos).collect();
    let left_hand = rs.left_hand;
    let (mut cars2, mut people2): (Vec<(f32, Parked)>, Vec<(f32, Person)>) = Default::default();
    // (nobody lives on the island of a roundabout)
    for (ri, r) in rs.roads.iter().enumerate().filter(|r| wants(r.1) && !(r.1.closed && r.1.length < 260.0)) {
        let mut rng = v::Rng::new(crate::ids::fnv1a64(&r.id) ^ 0x11fe);
        let (shady, side, crowded) = (rng.f(), rng.f() < 0.5, rng.range(0.25, 0.75));
        // a place `d` beside the road with `room` round it
        let free = |busy: &Busy, s: f32, left: bool, d: f32, room: f32| -> Option<V3> {
            if s < 5.0 || s > r.length - 5.0 || !paved(r, s, left) || rs.open(ri, left, s) || land.on_deck(ri, s).is_some() || land.in_bore(ri, s).is_some() {
                return None;
            }
            // (a wall stands there)
            if d + room > super::walls::FACE - 0.15 && land.walls.get(ri).is_some_and(|w| w[!left as usize].iter().any(|w| s > w.0 - 3.0 && s < w.1 + 3.0)) {
                return None;
            }
            let q = beside(r, s, left, d);
            if land.roads.near(q[0], q[2]).iter().any(|n| if n.road == Some(ri) { n.out < d - 0.3 } else { n.out < (room + 1.2).min(1.8) }) || busy.near(q[0], q[2]) < room {
                return None;
            }
            let y = land.height(q[0], q[2]);
            // (not up a bank)
            ((y - q[1]).abs() < 0.16 + 0.1 * d).then_some([q[0], y, q[2]])
        };
        let wide = r.at(r.length * 0.5).half * 2.0;
        // ---- lamps: on one side of a lane, in turn along a street, on both
        // sides of an avenue
        let (step, both) = if wide < 6.5 { (LAMPS, false) } else if wide < 10.5 { (LAMPS * 0.55, false) } else { (LAMPS * 0.9, true) };
        let high = if wide < 6.5 { 0.68 } else if wide < 9.0 { 0.84 } else { 1.0 };
        let n = ((r.length - 12.0) / step).floor().max(0.0) as usize;
        if on("lamps") && shapes.get("lamp", store).is_some() {
            for i in 0..=n {
                let s = 6.0 + (r.length - 12.0 - n as f32 * step) * 0.5 + i as f32 * step;
                let turn = if wide < 6.5 { side } else { (i % 2 == 0) == side };
                for left in [true, false] {
                    if !both && left != turn {
                        continue;
                    }
                    // (a few steps on when a door is in the way)
                    let Some((q, s)) = [0.0, 2.5, -2.5, 5.0, -5.0].iter().find_map(|d| free(&busy, s + d, left, 0.5, 0.45).map(|q| (q, s + d))) else { continue };
                    if within(&lamps, q, 30.0) {
                        continue;
                    }
                    let t = r.at(s);
                    let sg = if left { -1.0 } else { 1.0 };
                    let mut t = Put::new("lamp", props::settle(g, q, 1.0), v::yaw_of([t.left[0] * sg, 0.0, t.left[2] * sg]));
                    t.scale = [high; 3];
                    busy.add(Box2 { c: [q[0], q[2]], f: [0.0, 1.0], lo: [-0.15; 2], hi: [0.15; 2], house: false });
                    puts.push(t);
                    out.lamps += 1;
                }
            }
        }
        // ---- trees in a row, where the houses leave room for their crowns
        let kind = if wide > 9.0 && shady < 0.5 { "tree_beech" } else { "tree_small" };
        if on("trees") && (shady < 0.45 || wide > 9.0) && shapes.get(kind, store).is_some() {
            for left in [true, false] {
                let mut s = 9.0 + rng.range(0.0, 6.0);
                while s < r.length - 9.0 {
                    let size = rng.range(0.42, 0.56) * if kind == "tree_small" { 1.8 } else { 1.0 };
                    if let Some(q) = free(&busy, s, left, 1.5, 1.6).filter(|q| busy.lived(q[0], q[2]) && { let o = beside(r, s, left, 3.0); busy.near(o[0], o[2]) > 1.9 } && !within(&joints, *q, 16.0)) {
                        let mut t = Put::new(kind, props::settle(g, q, 1.0), rng.range(0.0, 360.0));
                        t.scale = [size, size * 1.05, size];
                        busy.add(Box2 { c: [q[0], q[2]], f: [0.0, 1.0], lo: [-0.3; 2], hi: [0.3; 2], house: false });
                        puts.push(t);
                        out.trees += 1;
                    }
                    s += TREES;
                }
            }
        }
        // ---- parked cars: along the kerb, or side by side on a forecourt
        for left in [true, false] {
            let mut s = 10.0 + rng.range(0.0, 8.0);
            while s < r.length - 10.0 {
                let (roll, turn, rank, gap) = (rng.f(), rng.f(), rng.f(), rng.range(0.0, 1.4));
                // (cars stand in groups)
                let thick = v::smooth(-0.25, 0.35, v::noise(s / 31.0, ri as f32 * 7.7 + left as u8 as f32 * 3.1, 731));
                let t = r.at(s);
                let (along, sg) = (v::yaw_of(t.fwd), if left { 1.0 } else { -1.0 });
                let clear = |busy: &Busy, d: f32, l: &[f32], room: f32| l.iter().all(|k| free(busy, s + k, left, d, room).is_some());
                let here = beside(r, s, left, 2.0);
                if roll > crowded * thick || !busy.lived(here[0], here[2]) || within(&joints, here, 14.0) || within(&cars, here, 25.0) {
                    s += 5.5;
                    continue;
                }
                if clear(&busy, 4.2, &[-1.0, 1.0], 2.7) && clear(&busy, 2.0, &[-1.0, 1.0], 1.3) {
                    // nose in, its tail clear of the road
                    let q = beside(r, s, left, 3.3);
                    let yaw = v::yaw_of([t.left[0] * sg, 0.0, t.left[2] * sg]) + if turn < 0.25 { 180.0 } else { 0.0 } + (gap - 0.7) * 4.0;
                    let f = v::heading(yaw);
                    busy.add(Box2 { c: [q[0], q[2]], f: [f[0], f[2]], lo: [-0.95, -2.3], hi: [0.95, 2.3], house: false });
                    cars2.push((rank, Parked { pos: [q[0], land.height(q[0], q[2]), q[2]], yaw, model: String::new() }));
                    s += 2.75 + gap * 0.3;
                } else if clear(&busy, 1.5, &[-2.0, 0.0, 2.0], 0.95) && free(&busy, s, left, 3.2, 0.7).is_some() {
                    let q = beside(r, s, left, 1.5);
                    let yaw = along + if (left == left_hand) != (turn < 0.12) { 0.0 } else { 180.0 };
                    let f = v::heading(yaw);
                    busy.add(Box2 { c: [q[0], q[2]], f: [f[0], f[2]], lo: [-0.95, -2.3], hi: [0.95, 2.3], house: false });
                    cars2.push((rank, Parked { pos: [q[0], land.height(q[0], q[2]), q[2]], yaw, model: String::new() }));
                    s += 5.6 + gap;
                } else {
                    s += 3.0;
                }
            }
        }
        // ---- benches and people
        for left in [true, false] {
            let mut s = 12.0 + rng.range(0.0, 25.0);
            while s < r.length - 8.0 {
                let (roll, pick, rank, d, yaw) = (rng.f(), rng.f(), rng.f(), rng.range(1.0, 2.6), rng.range(0.0, 360.0));
                let at = s;
                s += 9.0 + 24.0 * rng.f();
                let Some(q) = free(&busy, at, left, d, 0.6).filter(|q| busy.lived(q[0], q[2])) else { continue };
                if roll < 0.14 {
                    if let Some(q) = free(&busy, at, left, 2.4, 1.1).filter(|_| shapes.get("bench", store).is_some()) {
                        let (t, sg) = (r.at(at), if left { -1.0 } else { 1.0 });
                        let t = Put::new("bench", props::settle(g, q, 1.0), v::yaw_of([t.left[0] * sg, 0.0, t.left[2] * sg]));
                        busy.add(Box2 { c: [q[0], q[2]], f: [t.fwd[0], t.fwd[2]], lo: [-1.0, -0.4], hi: [1.0, 0.4], house: false });
                        puts.push(t);
                    }
                } else if !within(&crowd, q, 80.0) && p.crowd.density > 0.0 {
                    let b = block(q);
                    let pose = match (pick < 0.5, b % 3) { (true, _) => Pose::Talk, (_, 0) => Pose::Phone, (_, 1) => Pose::Dog, _ => Pose::Stand };
                    busy.add(Box2 { c: [q[0], q[2]], f: [0.0, 1.0], lo: [-0.4; 2], hi: [0.4; 2], house: false });
                    people2.push((rank, Person { pos: q, yaw: Some(yaw), pose, who: Some((b / 3 % 97) as u32) }));
                }
            }
        }
    }
    const MODELS: [&str; 11] = ["golf", "fiat", "audi", "hyundai", "toyota", "bmw", "golf", "mercedes", "bmw_e30", "van", "nissan"];
    for (rank, c) in &mut cars2 {
        let b = block(c.pos) as usize;
        c.model = MODELS[(b + (*rank * 2999.0) as usize % 3 * (1 + b / 11 % 3)) % MODELS.len()].into();
    }
    // (a large town: the same share of every street's)
    cars2.sort_by(|a, b| a.0.total_cmp(&b.0));
    people2.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.cars = cars2.into_iter().take(if on("cars") { CARS } else { 0 }).map(|c| c.1).collect();
    out.people = people2.into_iter().take(if on("people") { (PEOPLE as f32 * p.crowd.density.min(2.0)) as usize } else { 0 }).map(|c| c.1).collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::project::{Ground as Grid, Node, Road};
    use crate::map::roads::{self, Index};
    use crate::track::ground::Tri;

    /// A street 300 m long, houses on its left side, one of them right at it.
    #[test]
    fn a_street_is_lived_in_but_free() {
        let node = |z: f32| Node { pos: [0.0, 0.0, z], width: 7.0, ..Default::default() };
        let street = |id: &str, edge: &str| Road { id: id.into(), edge_left: edge.into(), edge_right: edge.into(), markings: "two_lane".into(), nodes: vec![node(-150.0), node(0.0), node(150.0)], ..Default::default() };
        let p = Project { roads: vec![street("r7", "concrete")], ..Default::default() };
        let rs = roads::build(&p);
        let ix = Index::new(&rs, 75.0);
        let land = Land::new(Grid { x0: -200.0, z0: -200.0, cell: 4.0, nx: 101, nz: 101, h: vec![0.0; 101 * 101], paint: vec![7; 101 * 101], water: None }, &ix);
        let s = |a: V3, b: V3, c: V3| Tri { v: [a, b, c], surface: 0 };
        let g = Ground::from_triangles(vec![s([-500.0, 0.0, -500.0], [-500.0, 0.0, 500.0], [500.0, 0.0, 500.0]), s([-500.0, 0.0, -500.0], [500.0, 0.0, 500.0], [500.0, 0.0, -500.0])], vec![true]);
        let dir = std::env::temp_dir();
        let (mut sh, mut st) = (Shapes::new(&dir), Store::new("t", &dir, None));
        let house = |x: f32, z: f32| Put::new("house_a", [x, 0.0, z], 90.0);
        let mut puts: Vec<Put> = (0..7).map(|k| house(if k == 3 { 9.5 } else { 18.0 }, k as f32 * 40.0 - 120.0)).chain((0..7).map(|k| house(-18.0, k as f32 * 40.0 - 120.0))).collect();
        let n = puts.len();
        let l = add(&p, &rs, &land, &mut puts, &mut sh, &mut st, &g);
        assert!(l.lamps > 8 && !l.cars.is_empty() && !l.people.is_empty(), "{} lamps {} trees {} cars {} people", l.lamps, l.trees, l.cars.len(), l.people.len());
        // nothing on the road, nothing in a house
        let (lo, hi) = { let s = sh.get("house_a", &mut st).unwrap(); (s.lo, s.hi) };
        let deep = lo[2].abs().max(hi[2]);
        let _ = hi;
        for q in puts[n..].iter().map(|t| (t.pos, 0.3)).chain(l.cars.iter().map(|c| (c.pos, 0.9))).chain(l.people.iter().map(|c| (c.pos, 0.3))) {
            assert!(q.0[0].abs() > 3.5 + q.1 - 0.15 && q.0[0].abs() < 18.0 - deep, "{q:?}");
        }
        // every time the same
        let mut again: Vec<Put> = puts[..n].to_vec();
        let m = add(&p, &rs, &land, &mut again, &mut sh, &mut st, &g);
        assert!(m.cars.len() == l.cars.len() && again.len() == puts.len() && again.iter().zip(&puts).all(|(a, b)| a.pos == b.pos));
        // a road of the country, and one that wants none
        for (edge, off) in [("grass", false), ("concrete", true)] {
            let mut p = Project { roads: vec![street("r7", edge)], ..Default::default() };
            if off {
                p.roads[0].extra.insert("life".into(), false.into());
            }
            let rs = roads::build(&p);
            let ix = Index::new(&rs, 75.0);
            let land = Land::new(land.ground.clone(), &ix);
            let mut puts: Vec<Put> = puts[..n].to_vec();
            let l = add(&p, &rs, &land, &mut puts, &mut sh, &mut st, &g);
            assert!(puts.len() == n && l.cars.is_empty() && l.people.is_empty());
        }
    }
}
