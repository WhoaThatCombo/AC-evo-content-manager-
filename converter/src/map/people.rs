//! People and parked cars: the game's own figures and cars, placed by path
//! (nothing of the game is copied).
//!
//! How stock does it (docs/FORMATS.md, "People and parked cars"): everybody
//! who stands, sits or cheers is an instance of an ISMesh entity. The figure's mesh names
//! its own looped movement, so there is nothing to start. A mesh has its
//! origin between the feet (seated ones: on the seat, 0.5 m up) and looks along
//! +z. Parked cars are ISMesh too, with a collider mesh of their own.
//!
//! Ours: crowds are laid out from the outline, the density and the seed, never on
//! a road, never two on one spot, facing the nearest road.

use std::collections::BTreeMap;

use crate::io::pb::{Msg, Val};
use crate::track::ids::Ids;
use crate::track::scene::Entity;
use crate::track::vegetation::{ismesh, Inst};

const NPC: &str = "content\\characters\\npc_characters\\";
const CARS: &str = "content\\tracks\\common_assets\\meshes\\props\\ow_cars\\static\\";
/// one entity per figure and per tile of this size
const TILE: f32 = 200.0;
/// the closest two people of a crowd stand (m)
const ELBOW: f32 = 0.6;
/// clear of the road's edge
const KERB: f32 = 0.8;
/// people of one crowd (stock's biggest stands hold a few thousand)
const MOST: usize = 4000;
/// different figures in one crowd: each costs an entity per tile
const FACES: usize = 10;
pub const PREFIX: &str = "people_";
pub const CAR_PREFIX: &str = "parked_";
pub const CONTAINER: &str = "map_people";
pub const CAR_CONTAINER: &str = "map_parked_cars";

/// Light figures for crowds (60..100 KB, seen up to 250..500 m; the ones on
/// every stock track).
const STANDING: &str = "abcdefghilmnopqr";
const SEATED: &str = "abdefghilmnopqr";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Pose {
    /// close-up figures for one person, light ones for a crowd
    #[default]
    Stand,
    Sit,
    Cheer,
    Fan,
    Flag,
    Phone,
    Film,
    Talk,
    Walk,
    Dog,
    Marshal,
    Photographer,
    Worker,
    Medic,
    Mechanic,
}

impl Pose {
    pub fn of(s: &str) -> Pose {
        match s {
            "sit" => Pose::Sit,
            "cheer" => Pose::Cheer,
            "fan" => Pose::Fan,
            "flag" => Pose::Flag,
            "phone" => Pose::Phone,
            "film" => Pose::Film,
            "talk" => Pose::Talk,
            "walk" => Pose::Walk,
            "dog" => Pose::Dog,
            "marshal" => Pose::Marshal,
            "photographer" => Pose::Photographer,
            "worker" => Pose::Worker,
            "medic" => Pose::Medic,
            "mechanic" => Pose::Mechanic,
            _ => Pose::Stand,
        }
    }

    /// The names an editor can offer: (value, text).
    pub const ALL: [(&'static str, &'static str); 15] = [
        ("stand", "Standing"), ("sit", "Sitting"), ("cheer", "Cheering"), ("fan", "Fan"), ("flag", "Waving a flag"),
        ("phone", "On the phone"), ("film", "Filming"), ("talk", "Two or three talking"), ("walk", "Walking up and down"),
        ("dog", "With a dog"), ("marshal", "Marshal"), ("photographer", "Photographer"), ("worker", "Road worker"),
        ("medic", "Medic"), ("mechanic", "Mechanic"),
    ];

    /// Walkers go 6 m ahead and back: along the road, not on to it.
    fn turned(self) -> f32 {
        if self == Pose::Walk { 90.0 } else { 0.0 }
    }

    /// The figures: (mesh, seen up to (m), height of its origin above the ground).
    fn figures(self, crowd: bool) -> Vec<(String, f32, f32)> {
        let f = |v: &[&str], cull: f32| v.iter().map(|m| (format!("{NPC}{m}.mesh"), cull, 0.0)).collect::<Vec<_>>();
        let letters = |kind: &str, l: &str, up: f32| l.chars().map(|c| (format!("{NPC}spectartors_etc\\meshes\\spectator_{kind}_{c}.mesh"), 400.0, up)).collect::<Vec<_>>();
        match self {
            Pose::Stand if crowd => letters("standing", STANDING, 0.0),
            Pose::Stand => (1..=23).map(|i| (format!("{NPC}fr_spectators\\meshes\\spec{i:02}.mesh"), 320.0, 0.0)).collect(),
            Pose::Sit => letters("seated", SEATED, 0.5),
            Pose::Cheer => letters("gesture", "abcd", 0.0),
            Pose::Fan => f(&["fr_spectators\\meshes\\fan\\fan_v1", "fr_spectators\\meshes\\fan\\fan_v2", "fr_spectators\\meshes\\fan\\fan_v3"], 320.0),
            Pose::Flag => f(&["spectartors_etc\\meshes\\spectator_flagger_a"], 600.0),
            Pose::Phone => f(&["fr_spectators\\meshes\\spec07_phone", "fr_spectators\\meshes\\spec13_phone"], 320.0),
            Pose::Film => f(&["pitlane_crew\\mesh\\pitlane_cellphone_photo_a", "pitlane_crew\\mesh\\pitlane_cellphone_photo_b"], 250.0),
            Pose::Talk => f(&["fr_spectators\\meshes\\talkers\\talkersv1", "fr_spectators\\meshes\\talkers\\talkersv2"], 300.0),
            Pose::Walk => f(&["spectartors_etc\\meshes\\spectator_3_walkers", "spectartors_etc\\meshes\\spectator_3_walkers_2"], 350.0),
            Pose::Dog => f(&["fr_spectators\\meshes\\spec05_dog", "fr_spectators\\meshes\\spec15_dog", "fr_spectators\\meshes\\spec16_dog"], 320.0),
            Pose::Marshal => f(&["marshall\\marshall_summer_a", "marshall\\marshall_summer_b", "marshall\\marshall_summer_c"], 250.0),
            Pose::Photographer => f(&["pitlane_crew\\mesh\\photographer_a", "pitlane_crew\\mesh\\photographer_b", "pitlane_crew\\mesh\\photographer_c", "pitlane_crew\\mesh\\photographer_d"], 250.0),
            Pose::Worker => ["a", "b", "c", "d", "e"].iter().map(|c| (format!("{NPC}workers\\meshes\\worker_{c}_lod0.mesh"), 320.0, 0.0)).collect(),
            Pose::Medic => f(&["pitlane_crew\\mesh\\pitcrew_medic_a", "pitlane_crew\\mesh\\pitcrew_medic_b"], 250.0),
            Pose::Mechanic => f(&["pitlane_crew\\mesh\\mechanic_generic_a", "pitlane_crew\\mesh\\mechanic_generic_b", "pitlane_crew\\mesh\\mechanic_generic_c"], 250.0),
        }
    }
}

/// The parked cars: (name, mesh, collider, length m).
pub const PARKED: [(&str, &str, &str, f32); 14] = [
    ("golf", "ow_static_car_wolkswagen_golf", "vw_golf_collider", 4.3),
    ("audi", "ow_static_car_audi_sportback", "audi_sportback_collider", 4.4),
    ("bmw", "ow_static_car_bmw_coupe", "bmw_coupe_collider", 4.6),
    ("bmw_e30", "ow_static_car_bmw_m3e30", "bmw_m3_e30_collider", 4.4),
    ("fiat", "ow_static_car_fiat_695_biposto", "695_collider", 3.7),
    ("hyundai", "ow_static_car_hyundai-i30", "hyundai_i30_collider", 4.3),
    ("mercedes", "ow_static_car_mercedesa45", "mercedes_a45_collider", 4.5),
    ("nissan", "ow_static_car_nissan_gtr", "gtr_collider", 4.6),
    ("porsche", "ow_static_car_porsche911", "911_collider", 4.3),
    ("toyota", "ow_static_car_toyota_gr86", "toyota_gr86_collider", 4.3),
    ("van", "ow_static_van", "van_collider", 5.8),
    ("truck", "ow_static_car_truck", "truck_collider", 6.4),
    ("truck_low", "ow_static_car_trucklower", "truck_lower_collider", 6.4),
    ("camper", "ow_static_camper", "van_collider", 7.7),
];

/// A road for the people: they face it and keep off it.
#[derive(Clone, Debug, Default)]
pub struct RoadLine {
    /// centre and half width
    pub line: Vec<([f32; 3], f32)>,
    pub closed: bool,
}

#[derive(Clone, Debug)]
pub struct Person {
    pub pos: [f32; 3],
    /// degrees, 0 = +z; None = towards the nearest road
    pub yaw: Option<f32>,
    pub pose: Pose,
}

/// One of the game's figures put down as it is: not on the ground, not
/// turned to a road (cows, the tube man, deer; people of a walkway).
#[derive(Clone, Debug)]
pub struct Figure {
    pub mesh: String,
    pub pos: [f32; 3],
    /// degrees, 0 = +z
    pub yaw: f32,
    pub scale: f32,
}

/// What becomes of the figures: entities for [`CONTAINER`], how many, notes.
/// As stock places cows (eifel) and the tube man (kyalami, sebring): an
/// ISMesh without a collider, whose mesh names its own movement. `has`: is
/// the mesh in the game's files? (a scene naming one that is not there does
/// not load).
pub fn figures(track: &str, list: &[Figure], has: &dyn Fn(&str) -> bool) -> (Vec<(u64, Entity)>, usize, Vec<String>) {
    let mut sets: BTreeMap<(String, i32, i32), Vec<Inst>> = BTreeMap::new();
    let (mut count, mut birds) = (0, 0);
    let mut unknown: Vec<String> = Vec::new();
    for f in list {
        let m = f.mesh.replace('/', "\\");
        let low = m.to_lowercase();
        // the birds' meshes hold no movement: stock flies them along a
        // spline (f142), an ISMesh of one hangs still in the air
        if low.contains("\\pigeons\\") {
            birds += 1;
            continue;
        }
        if !low.starts_with("content\\characters\\") || !low.ends_with(".mesh") || low.contains("..") || !has(&m) {
            if !unknown.contains(&m) {
                unknown.push(m);
            }
            continue;
        }
        if !f.pos.iter().chain([&f.yaw, &f.scale]).all(|v| v.is_finite()) {
            continue;
        }
        let k = (m, (f.pos[0] / TILE).floor() as i32, (f.pos[2] / TILE).floor() as i32);
        sets.entry(k).or_default().push(Inst { pos: f.pos, rot: [0.0, f.yaw, 0.0], scale: [f.scale.clamp(0.05, 20.0); 3] });
        count += 1;
    }
    let mut ids = Ids::new(track);
    let out = sets.iter().map(|((mesh, x, z), inst)| {
        let stem = mesh.rsplit('\\').next().unwrap_or("");
        let stem = stem.get(..stem.len() - 5).unwrap_or(stem);
        let mut e = ismesh(&format!("figure_{stem}_{x}_{z}"), mesh, inst, 450.0, 3.0);
        e.distance_override = None;
        (ids.unique("ISMesh", &e.name), e)
    }).collect();
    let mut notes = Vec::new();
    if birds > 0 {
        notes.push(format!("{birds} bird figure(s) left out: the game only moves them along a path, they would hang still in the air"));
    }
    if !unknown.is_empty() {
        notes.push(format!("figures left out, the game has no such mesh: {}", unknown.join(", ")));
    }
    (out, count, notes)
}

#[derive(Clone, Debug)]
pub struct Crowd {
    /// outline
    pub points: Vec<[f32; 3]>,
    pub per_100m2: f32,
    pub seed: u32,
    pub pose: Pose,
    /// what they look at; None = the nearest road
    pub look: Option<[f32; 3]>,
}

#[derive(Clone, Debug)]
pub struct Parked {
    pub pos: [f32; 3],
    pub yaw: f32,
    /// a name of [`PARKED`]; anything else = one of the cars, by its place
    pub model: String,
}

/// Height and slope (up vector) of the ground under a point, near its own
/// height; None = nothing there.
pub type GroundAt<'a> = dyn Fn([f32; 3]) -> Option<([f32; 3], [f32; 3])> + 'a;

#[derive(Default)]
pub struct Placed {
    /// container [`CONTAINER`]
    pub people: Vec<(u64, Entity)>,
    /// container [`CAR_CONTAINER`]
    pub cars: Vec<(u64, Entity)>,
    pub count: usize,
    pub notes: Vec<String>,
}

struct Rng(u64);
impl Rng {
    fn new(seed: u32, salt: u64) -> Rng {
        Rng((seed as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ salt)
    }
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }
    fn pick(&mut self, n: usize) -> usize {
        ((self.next() * n as f32) as usize).min(n - 1)
    }
}

/// Road segments by tile, for "how far is the road".
struct Near {
    cells: BTreeMap<(i32, i32), Vec<([f32; 2], [f32; 2], f32)>>,
}

const CELL: f32 = 50.0;

impl Near {
    fn new(roads: &[RoadLine]) -> Near {
        let mut cells: BTreeMap<(i32, i32), Vec<_>> = BTreeMap::new();
        for r in roads {
            let n = r.line.len();
            for i in 0..n {
                let j = if i + 1 < n { i + 1 } else if r.closed { 0 } else { break };
                let (a, b) = (&r.line[i], &r.line[j]);
                let seg = ([a.0[0], a.0[2]], [b.0[0], b.0[2]], a.1.max(b.1));
                let c = |x: f32| (x / CELL).floor() as i32;
                for x in c(seg.0[0].min(seg.1[0]))..=c(seg.0[0].max(seg.1[0])) {
                    for z in c(seg.0[1].min(seg.1[1]))..=c(seg.0[1].max(seg.1[1])) {
                        cells.entry((x, z)).or_default().push(seg);
                    }
                }
            }
        }
        Near { cells }
    }
    /// (distance from the road's edge, nearest point of its middle)
    fn at(&self, p: [f32; 3]) -> Option<(f32, [f32; 2])> {
        let (cx, cz) = ((p[0] / CELL).floor() as i32, (p[2] / CELL).floor() as i32);
        let mut best: Option<(f32, [f32; 2])> = None;
        for ring in 0..=8i32 {
            if best.map_or(false, |b| b.0 < (ring - 1) as f32 * CELL - 20.0) {
                break;
            }
            for dx in -ring..=ring {
                for dz in -ring..=ring {
                    if dx.abs().max(dz.abs()) != ring {
                        continue;
                    }
                    for (a, b, half) in self.cells.get(&(cx + dx, cz + dz)).into_iter().flatten() {
                        let d = [b[0] - a[0], b[1] - a[1]];
                        let t = (((p[0] - a[0]) * d[0] + (p[2] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-9)).clamp(0.0, 1.0);
                        let q = [a[0] + d[0] * t, a[1] + d[1] * t];
                        let e = ((p[0] - q[0]).powi(2) + (p[2] - q[1]).powi(2)).sqrt() - half;
                        if best.map_or(true, |b| e < b.0) {
                            best = Some((e, q));
                        }
                    }
                }
            }
        }
        best
    }
}

fn inside(points: &[[f32; 3]], x: f32, z: f32) -> bool {
    let mut c = false;
    let n = points.len();
    for i in 0..n {
        let (a, b) = (points[i], points[(i + n - 1) % n]);
        if (a[2] > z) != (b[2] > z) && x < (b[0] - a[0]) * (z - a[2]) / (b[2] - a[2]) + a[0] {
            c = !c;
        }
    }
    c
}

pub fn area(points: &[[f32; 3]]) -> f32 {
    let n = points.len();
    (0..n).map(|i| { let (a, b) = (points[i], points[(i + 1) % n]); a[0] * b[2] - b[0] * a[2] }).sum::<f32>().abs() * 0.5
}

fn towards(p: [f32; 3], q: [f32; 2]) -> f32 {
    (q[0] - p[0]).atan2(q[1] - p[2]).to_degrees()
}

/// Everybody and every parked car. `density`: 1 = as asked for.
pub fn place(track: &str, persons: &[Person], crowds: &[Crowd], parked: &[Parked], density: f32, roads: &[RoadLine], ground: &GroundAt) -> Placed {
    let mut out = Placed::default();
    let near = Near::new(roads);
    // (mesh, tile) -> instances
    let mut sets: BTreeMap<(String, i32, i32), (f32, Vec<Inst>)> = BTreeMap::new();
    let mut put = |fig: &(String, f32, f32), p: [f32; 3], yaw: f32| {
        let k = (fig.0.clone(), (p[0] / TILE).floor() as i32, (p[2] / TILE).floor() as i32);
        sets.entry(k).or_insert((fig.1, Vec::new())).1.push(Inst { pos: [p[0], p[1] + fig.2, p[2]], rot: [0.0, yaw, 0.0], scale: [1.0; 3] });
    };
    for (i, p) in persons.iter().enumerate() {
        let mut rng = Rng::new(i as u32, crate::ids::fnv1a64(&format!("{:.1} {:.1}", p.pos[0], p.pos[2])));
        let figs = p.pose.figures(false);
        let fig = &figs[rng.pick(figs.len())];
        let pos = ground(p.pos).map_or(p.pos, |g| g.0);
        let yaw = p.yaw.unwrap_or_else(|| near.at(pos).map_or(0.0, |r| towards(pos, r.1) + p.pose.turned()));
        put(fig, pos, yaw);
        out.count += 1;
    }
    for (ci, c) in crowds.iter().enumerate() {
        if c.points.len() < 3 {
            out.notes.push(format!("Crowd {}: its outline needs three points or more.", ci + 1));
            continue;
        }
        let a = area(&c.points);
        // (0.6 m apart: no more than about two to a square metre)
        let want = (a / 100.0 * c.per_100m2.clamp(0.0, 200.0) * density.max(0.0)).round() as usize;
        if want > MOST {
            out.notes.push(format!("Crowd {}: {want} people asked for, {MOST} placed. Use several smaller crowds.", ci + 1));
        }
        let want = want.min(MOST);
        let mut rng = Rng::new(c.seed, 0x5eed);
        let all = c.pose.figures(true);
        // the crowd's own cast
        let mut cast: Vec<usize> = (0..all.len()).collect();
        for i in (1..cast.len()).rev() {
            let j = rng.pick(i + 1);
            cast.swap(i, j);
        }
        cast.truncate(FACES);
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for p in &c.points {
            lo = [lo[0].min(p[0]), lo[1].min(p[2])];
            hi = [hi[0].max(p[0]), hi[1].max(p[2])];
        }
        let y = c.points.iter().map(|p| p[1]).sum::<f32>() / c.points.len() as f32;
        let mut taken: BTreeMap<(i32, i32), Vec<[f32; 2]>> = BTreeMap::new();
        let mut placed = 0;
        for _ in 0..want * 30 {
            if placed == want {
                break;
            }
            let (x, z) = (lo[0] + (hi[0] - lo[0]) * rng.next(), lo[1] + (hi[1] - lo[1]) * rng.next());
            if !inside(&c.points, x, z) {
                continue;
            }
            let cell = ((x / ELBOW).floor() as i32, (z / ELBOW).floor() as i32);
            let free = (-1..=1).all(|i| (-1..=1).all(|j| taken.get(&(cell.0 + i, cell.1 + j)).map_or(true, |v| v.iter().all(|q| (q[0] - x).powi(2) + (q[1] - z).powi(2) >= ELBOW * ELBOW))));
            if !free {
                continue;
            }
            let road = near.at([x, y, z]);
            if road.map_or(false, |r| r.0 < KERB) {
                continue;
            }
            let Some((p, up)) = ground([x, y, z]) else { continue };
            // nobody stands on a cliff
            if up[1] < 0.7 {
                continue;
            }
            let yaw = c.look.map(|q| [q[0], q[2]]).or(road.map(|r| r.1)).map(|q| towards(p, q) + c.pose.turned()).unwrap_or(360.0 * rng.next()) + (rng.next() - 0.5) * 40.0;
            put(&all[cast[rng.pick(cast.len())]], p, yaw);
            taken.entry(cell).or_default().push([x, z]);
            placed += 1;
        }
        out.count += placed;
        if placed < want {
            out.notes.push(format!("Crowd {}: room for {placed} of {want} people (they keep off the road and off each other).", ci + 1));
        }
    }
    let mut ids = Ids::new(track);
    for ((mesh, x, z), (cull, inst)) in &sets {
        let stem = mesh.rsplit('\\').next().unwrap_or("").trim_end_matches(".mesh");
        let mut e = ismesh(&format!("{PREFIX}{stem}_{x}_{z}"), mesh, inst, *cull, 1.0);
        // (seen as far as the figure's own mesh goes, like stock)
        e.distance_override = None;
        out.people.push((ids.unique("ISMesh", &e.name), e));
    }

    // ---- parked cars
    let mut cars: BTreeMap<(usize, i32, i32), Vec<Inst>> = BTreeMap::new();
    for c in parked {
        let m = PARKED.iter().position(|p| p.0 == c.model).unwrap_or_else(|| {
            // (the everyday ones; the same place keeps its car)
            (crate::ids::fnv1a64(&format!("{:.1} {:.1} {}", c.pos[0], c.pos[2], c.model)) % 11) as usize
        });
        let (mut pos, mut up) = ground(c.pos).unwrap_or((c.pos, [0.0, 1.0, 0.0]));
        let y = c.yaw.to_radians();
        // the heading stays, the car lies in the slope
        let f = [y.sin(), 0.0, y.cos()];
        // on its four wheels, not on the slope under its middle: ground that
        // bends within a car's length left 9 cm of air under a tyre
        let (ax, half) = (PARKED[m].3 * 0.3, if PARKED[m].3 > 5.0 { 0.85 } else { 0.75 });
        let at = |a: f32, b: f32| ground([pos[0] + f[0] * a + f[2] * b, pos[1], pos[2] + f[2] * a - f[0] * b]).map(|g| g.0[1]);
        if let (Some(fl), Some(fr), Some(rl), Some(rr)) = (at(ax, half), at(ax, -half), at(-ax, half), at(-ax, -half)) {
            // slopes ahead and to the left; the twist no stiff car follows
            let (a, b) = ((fl + fr - rl - rr) / (4.0 * ax), (fl + rl - fr - rr) / (4.0 * half));
            let twist = (fl - fr - rl + rr).abs() * 0.25;
            if a.abs().max(b.abs()) < 0.5 && twist < 0.2 {
                let n = [-(f[0] * a + f[2] * b), 1.0, -(f[2] * a - f[0] * b)];
                let l = (n[0] * n[0] + 1.0 + n[2] * n[2]).sqrt();
                up = n.map(|v| v / l);
                // rather a tyre a little in the ground than one in the air
                pos[1] = (fl + fr + rl + rr) * 0.25 - twist.min(0.06);
            }
        }
        let k = f[0] * up[0] + f[2] * up[2];
        let rot = if up[1] > 0.7 { crate::track::scene::euler_of([f[0], -k / up[1], f[2]], up) } else { [0.0, c.yaw, 0.0] };
        cars.entry((m, (pos[0] / TILE).floor() as i32, (pos[2] / TILE).floor() as i32)).or_default().push(Inst { pos, rot, scale: [1.0; 3] });
    }
    for ((m, x, z), inst) in &cars {
        let (name, mesh, collider, l) = PARKED[*m];
        let mut e = ismesh(&format!("{CAR_PREFIX}{name}_{x}_{z}"), &format!("{CARS}{mesh}.mesh"), inst, 450.0, l * 0.6);
        // solid, as in the stock villages
        e.actor.1.set_str(3, "wall");
        let mut c = Msg::default();
        c.set_varint(1, 3);
        c.push(5, Val::Bytes(vec![]));
        c.push(6, Val::Bytes(vec![]));
        c.set_str(7, &format!("{CARS}{collider}.mesh"));
        e.actor.1.set(10, Val::Msg(c));
        e.distance_override = Some(500.0);
        out.cars.push((ids.unique("ISMesh", &e.name), e));
    }
    out
}

/// A container file for `entities` and the entity that loads it with the
/// main scene: ((id, entity) for the main scene, (path, bytes)).
pub fn container(track: &str, stem: &str, entities: Vec<(u64, Entity)>) -> ((u64, Entity), (String, Vec<u8>)) {
    let s = crate::track::scene::Scene { entities, graphics: None };
    let mut d = Msg::default();
    d.set_str(1, &format!("content\\tracks\\{track}\\containers\\{stem}.scene"));
    let mut e = Entity::new(stem, "Container", 121, d);
    // the game loads only the kinds named here
    e.kinds.extend(s.tags());
    ((Ids::new(track).of("Container", stem), e), (format!("containers\\{stem}.scene"), s.encode()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(p: [f32; 3]) -> Option<([f32; 3], [f32; 3])> {
        Some(([p[0], 2.0, p[2]], [0.0, 1.0, 0.0]))
    }

    fn positions(e: &Entity) -> Vec<[f32; 3]> {
        let b = e.actor.1.sub(7).unwrap();
        let f: Vec<f32> = b.bytes(2).unwrap().chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        f.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect()
    }

    fn yaws(e: &Entity) -> Vec<f32> {
        let b = e.actor.1.sub(7).unwrap();
        b.bytes(3).unwrap().chunks_exact(12).map(|c| f32::from_le_bytes(c[4..8].try_into().unwrap())).collect()
    }

    #[test]
    fn a_crowd_keeps_off_the_road_and_looks_at_it() {
        let road = RoadLine { line: (0..=20).map(|i| ([0.0, 0.0, i as f32 * 10.0 - 100.0], 4.0)).collect(), closed: false };
        let c = Crowd { points: vec![[-10.0, 0.0, -20.0], [30.0, 0.0, -20.0], [30.0, 0.0, 20.0], [-10.0, 0.0, 20.0]], per_100m2: 20.0, seed: 3, pose: Pose::Stand, look: None };
        let a = place("t", &[], std::slice::from_ref(&c), &[], 1.0, std::slice::from_ref(&road), &flat);
        assert_eq!(a.count, 320);
        let mut all = Vec::new();
        for (_, e) in &a.people {
            for (p, y) in positions(e).into_iter().zip(yaws(e)) {
                assert!(p[0].abs() > 4.79 && p[1] == 2.0, "{p:?}");
                // yaw 90 looks along +x
                let want = if p[0] > 0.0 { -90.0 } else { 90.0 };
                assert!((y - want).abs() < 21.0, "{p:?} {y}");
                all.push(p);
            }
        }
        assert_eq!(all.len(), 320);
        for (i, p) in all.iter().enumerate() {
            assert!(all[..i].iter().all(|q| (p[0] - q[0]).hypot(p[2] - q[2]) > 0.59));
        }
        // the same seed is the same crowd, half the density half the people
        let b = place("t", &[], std::slice::from_ref(&c), &[], 1.0, std::slice::from_ref(&road), &flat);
        assert!(a.people.iter().zip(&b.people).all(|(x, y)| x.0 == y.0 && x.1.actor.1.encode() == y.1.actor.1.encode()));
        assert_eq!(place("t", &[], &[c.clone()], &[], 0.5, std::slice::from_ref(&road), &flat).count, 160);
        // or at something else
        let l = place("t", &[], &[Crowd { look: Some([10.0, 0.0, 500.0]), ..c }], &[], 1.0, &[road], &flat);
        assert!(l.people.iter().flat_map(|e| yaws(&e.1)).all(|y| y.abs() < 23.0));
    }

    #[test]
    fn parked_cars_follow_the_slope_and_are_solid() {
        // ground rising along +z by 1 in 10
        let l = (1.0f32 + 0.01).sqrt();
        let g = move |p: [f32; 3]| Some(([p[0], p[2] * 0.1, p[2]], [0.0, 1.0 / l, -0.1 / l]));
        let a = place("t", &[], &[], &[Parked { pos: [5.0, 0.0, 30.0], yaw: 0.0, model: "golf".into() }], 1.0, &[], &g);
        let e = &a.cars[0].1;
        let at = positions(e);
        assert!(at.len() == 1 && at[0][0] == 5.0 && (at[0][1] - 3.0).abs() < 1e-4 && at[0][2] == 30.0, "{at:?}");
        let b = e.actor.1.sub(7).unwrap();
        let r: Vec<f32> = b.bytes(3).unwrap().chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        let m = crate::track::scene::matrix_of([r[0], r[1], r[2]]);
        // nose up the hill
        assert!((m[1][2] - 0.1 / l).abs() < 1e-4 && m[2][2] > 0.99, "{r:?}");
        let c = e.actor.1.sub(10).unwrap();
        assert!(c.varint(1) == Some(3) && c.str(7).unwrap().ends_with("vw_golf_collider.mesh"));
        assert_eq!(e.actor.1.str(3).as_deref(), Some("wall"));
    }

    #[test]
    fn figures_stand_where_they_are_put() {
        let cow = "content\\characters\\npc_characters\\Animated_various\\cattle\\anim_mesh\\cow_standing.mesh";
        let f = |mesh: &str, y: f32| Figure { mesh: mesh.into(), pos: [5.0, y, 7.0], yaw: 30.0, scale: 0.41 };
        let list = [f(cow, 12.0), f(cow, 3.0), f("content\\cars\\x.mesh", 0.0), f("content\\characters\\none.mesh", 0.0), f("content\\characters\\npc_characters\\Animated_various\\pigeons\\bird\\bird_anim.mesh", 20.0)];
        let (e, n, notes) = figures("t", &list, &|m| !m.contains("none"));
        assert_eq!((e.len(), n, notes.len()), (1, 2, 2), "{notes:?}");
        assert_eq!(e[0].1.actor.0, 105);
        // no collider, the game's own mesh
        assert!(e[0].1.actor.1.str(3).is_none());
        assert_eq!(e[0].1.actor.1.str(1).as_deref(), Some(cow));
    }

    /// On ground with an edge under the car no tyre hangs in the air.
    #[test]
    fn parked_cars_stand_on_their_wheels() {
        let h = |x: f32, z: f32| 0.08 * x.max(0.0) + 0.05 * (z - 1.0).max(0.0) - 0.02 * x * (z > 0.0) as i32 as f32;
        let g = |p: [f32; 3]| -> Option<([f32; 3], [f32; 3])> { Some(([p[0], h(p[0], p[2]), p[2]], [0.0, 1.0, 0.0])) };
        for yaw in [0.0f32, 40.0, 130.0] {
            let a = place("t", &[], &[], &[Parked { pos: [0.3, 0.0, 0.4], yaw, model: "van".into() }], 1.0, &[], &g);
            let t = a.cars[0].1.actor.1.sub(7).unwrap();
            let v = |n: u32| -> Vec<f32> { t.bytes(n).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect() };
            let (p, r) = (v(2), v(3));
            let [(sx, cx), (sy, cy), (sz, cz)] = [r[0], r[1], r[2]].map(|a| a.to_radians().sin_cos());
            for (x, z) in [(0.85f32, 1.74f32), (-0.85, 1.74), (0.85, -1.74), (-0.85, -1.74)] {
                let q = [x, -sx * z, cx * z];
                let q = [q[0] * cy + q[2] * sy, q[1], q[2] * cy - q[0] * sy];
                let q = [q[0] * cz - q[1] * sz + p[0], q[0] * sz + q[1] * cz + p[1], q[2] + p[2]];
                let air = q[1] - h(q[0], q[2]);
                assert!((-0.13..0.015).contains(&air), "{yaw} {x} {z}: {air}");
            }
        }
    }
}
