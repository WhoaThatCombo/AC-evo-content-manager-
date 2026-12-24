//! The things a map maker can put down. Every shape is made here by code.
//!
//! A shape stands on y = 0 with its middle at the origin and its front
//! towards +z (yaw 0). Things made to be put in a row (barriers, fences)
//! run along z, `step` metres each, and turn their front to +x: the LEFT of
//! the direction the row is drawn in.
//!
//! Every asset has up to three levels of detail, a rough collision shape
//! made of boxes, and for lamps where their light hangs.

use serde_json::{json, Value};
use std::collections::BTreeMap;

use super::meshout::Buf;
use super::signs;
use super::v::{self, Rng, V3};

/// Metres from which the second and third level show.
pub const NEAR: f32 = 45.0;
pub const FAR: f32 = 140.0;

pub type Parts = BTreeMap<&'static str, Buf>;

/// A lamp of an asset.
#[derive(Clone, Copy, Debug)]
pub struct Lamp {
    pub at: V3,
    pub dir: V3,
    pub colour: [f32; 3],
    pub range: f32,
    pub cone: f32,
    pub lumens: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Asset {
    pub id: String,
    pub name: String,
    pub group: &'static str,
    /// (shown from, parts by material)
    pub levels: Vec<(f32, Parts)>,
    /// boxes cars hit: (low corner, high corner)
    pub solid: Vec<(V3, V3)>,
    /// not drawn past this distance (0 = always)
    pub until: f32,
    /// usual spacing in a row; the length along z of one piece of a `chain`
    pub step: f32,
    /// pieces of a row touch: each runs along z and turns its front to +x
    pub chain: bool,
    /// cars hit it unless the map says otherwise
    pub hits: bool,
    pub lamps: Vec<Lamp>,
    /// a simple form for the editor when the real one is made of cards
    pub preview: Option<Vec<([u8; 3], Buf)>>,
    /// stands upright on a slope (false = follows the ground)
    pub upright: bool,
    /// a plant: shades like leaves, casts partial shade in the bakes
    pub plant: bool,
}

struct S {
    p: Parts,
    /// 0 close, 1 middle, 2 far
    d: usize,
}

impl S {
    fn new(d: usize) -> S {
        S { p: Parts::new(), d }
    }
    fn m(&mut self, mat: &'static str) -> &mut Buf {
        self.p.entry(mat).or_default()
    }
    fn block(&mut self, mat: &'static str, lo: V3, hi: V3) {
        let t = tile(mat);
        self.m(mat).block(lo, hi, t);
    }
    /// No bottom face: it stands on the ground.
    fn stand(&mut self, mat: &'static str, lo: V3, hi: V3) {
        let t = tile(mat);
        self.m(mat).cuboid(lo, hi, t, [true, true, false, true, true, true]);
    }
    fn face(&mut self, mat: &'static str, c: &[V3]) {
        let t = tile(mat);
        self.m(mat).face(c, t);
    }
    fn tube(&mut self, mat: &'static str, a: V3, b: V3, r: f32) {
        self.bar(mat, &[(a, r), (b, r)]);
    }
    fn bar(&mut self, mat: &'static str, l: &[(V3, f32)]) {
        let (n, ends) = ([10, 6, 4][self.d], self.d < 2);
        let t = tile(mat);
        self.m(mat).tube(l, n, t, ends);
    }
    /// A profile (x, y), counter-clockwise seen from +z... run along z.
    fn run(&mut self, mat: &'static str, prof: &[[f32; 2]], z0: f32, z1: f32, caps: bool) {
        let t = tile(mat);
        let b = self.m(mat);
        let n = prof.len();
        for i in 0..n {
            let (p, q) = (prof[i], prof[(i + 1) % n]);
            b.face(&[[p[0], p[1], z1], [p[0], p[1], z0], [q[0], q[1], z0], [q[0], q[1], z1]], t);
        }
        if caps {
            // (a profile may be hollow: cut into triangles by its ears)
            for e in ears(prof) {
                let c = e.map(|i| [prof[i][0], prof[i][1], z1]);
                b.face(&c, t);
                b.face(&[e[2], e[1], e[0]].map(|i| [prof[i][0], prof[i][1], z0]), t);
            }
        }
    }
}

/// A counter-clockwise outline as triangles.
fn ears(p: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let turn = |a: usize, b: usize, c: usize| (p[b][0] - p[a][0]) * (p[c][1] - p[a][1]) - (p[b][1] - p[a][1]) * (p[c][0] - p[a][0]);
    let mut left: Vec<usize> = (0..p.len()).collect();
    let mut out = Vec::new();
    while left.len() > 3 {
        let n = left.len();
        let ear = (0..n).find(|&i| {
            let (a, b, c) = (left[(i + n - 1) % n], left[i], left[(i + 1) % n]);
            turn(a, b, c) > 1e-9 && left.iter().all(|&q| q == a || q == b || q == c || !(turn(a, b, q) >= 0.0 && turn(b, c, q) >= 0.0 && turn(c, a, q) >= 0.0))
        });
        let Some(i) = ear else { break };
        out.push([left[(i + n - 1) % n], left[i], left[(i + 1) % n]]);
        left.remove(i);
    }
    if left.len() == 3 {
        out.push([left[0], left[1], left[2]]);
    }
    out
}

/// Metres one picture of a material covers (tex.rs sizes).
fn tile(mat: &str) -> f32 {
    match mat {
        "concrete" | "concrete_dark" => 4.0,
        "brick" | "roof_tiles" | "roof_dark" => 2.0,
        "stone" => 3.0,
        m if m.starts_with("plaster") || m.starts_with("tarp") => 3.0,
        "wood" | "wood_dark" => 1.0,
        "fence" => 0.5,
        _ => 1.0,
    }
}

fn levels(f: impl Fn(&mut S)) -> Vec<(f32, Parts)> {
    [0.0, NEAR, FAR].iter().enumerate().map(|(d, from)| {
        let mut s = S::new(d);
        f(&mut s);
        (*from, s.p)
    }).collect()
}

fn asset(id: &str, name: &str, group: &'static str, levels: Vec<(f32, Parts)>) -> Asset {
    let mut a = Asset { id: id.into(), name: name.into(), group, levels, hits: true, upright: true, until: 600.0, ..Default::default() };
    // levels as heavy as the one before are left out
    let mut keep: Vec<(f32, Parts)> = Vec::new();
    for l in a.levels.drain(..) {
        let n: usize = l.1.values().map(|b| b.tris()).sum();
        if keep.last().map_or(true, |p| n > 0 && (n as f32) < 0.75 * p.1.values().map(|b| b.tris()).sum::<usize>() as f32) {
            keep.push(l);
        }
    }
    a.levels = keep;
    a
}

/// Every asset: (id, name, group), in the order the editor shows them.
pub fn list() -> Vec<(String, String, &'static str)> {
    let mut v: Vec<(&str, &str, &'static str)> = vec![
        ("armco", "Steel barrier", "Barriers"), ("concrete_barrier", "Concrete barrier", "Barriers"), ("concrete_wall", "Track wall", "Barriers"), ("catch_fence", "Wall with catch fence", "Barriers"),
        ("tyre_wall", "Tyre wall", "Barriers"), ("plastic_barrier", "Plastic barrier", "Barriers"), ("fence", "Mesh fence", "Barriers"), ("fence_wood", "Wooden fence", "Barriers"),
        ("cone", "Cone", "Track"), ("bollard", "Bollard", "Track"), ("kerb_piece", "Kerb", "Track"), ("board_50", "50 m board", "Track"), ("board_100", "100 m board", "Track"), ("board_150", "150 m board", "Track"), ("board_200", "200 m board", "Track"),
        ("start_gantry", "Start gantry", "Track"), ("marshal_post", "Marshal post", "Track"),
        ("sign_bend_left", "Left bend", "Signs"), ("sign_bend_right", "Right bend", "Signs"), ("sign_limit_50", "50 km/h", "Signs"), ("sign_limit_80", "80 km/h", "Signs"), ("sign_give_way", "Give way", "Signs"), ("sign_stop", "Stop", "Signs"),
        ("sign_no_entry", "No entry", "Signs"), ("sign_danger", "Danger", "Signs"), ("sign_pit", "Pit", "Signs"), ("sign_parking", "Parking", "Signs"), ("traffic_light", "Traffic light", "Signs"),
        ("pit_wall", "Pit wall", "Pits"), ("pit_stand", "Pit wall stand", "Pits"), ("garage", "Garage", "Pits"), ("pit_building", "Pit building", "Pits"), ("tent", "Tent", "Pits"), ("container", "Container", "Pits"),
        ("grandstand", "Grandstand", "Buildings"), ("bleachers", "Small stand", "Buildings"), ("house_a", "House", "Buildings"), ("house_b", "House, two floors", "Buildings"), ("house_c", "Farm house", "Buildings"), ("shed", "Shed", "Buildings"),
        ("barn", "Barn", "Buildings"), ("shop", "Shop", "Buildings"), ("tower_block", "Tower block", "Buildings"), ("warehouse", "Warehouse", "Buildings"), ("petrol_station", "Petrol station", "Buildings"),
        ("lamp", "Street lamp", "Lights"), ("lamp_double", "Double street lamp", "Lights"), ("floodlight", "Floodlight", "Lights"),
        ("tree_oak", "Oak", "Plants"), ("tree_beech", "Beech", "Plants"), ("tree_poplar", "Poplar", "Plants"), ("tree_small", "Small tree", "Plants"), ("tree_pine", "Pine", "Plants"), ("tree_spruce", "Spruce", "Plants"), ("bush", "Bush", "Plants"), ("bush_big", "Big bush", "Plants"), ("hedge", "Hedge", "Plants"),
        ("rock_small", "Stone", "Rocks"), ("rock_big", "Rock", "Rocks"), ("boulder", "Boulder", "Rocks"),
        ("footbridge", "Footbridge", "Bridges"), ("bridge", "Bridge deck", "Bridges"), ("tunnel", "Tunnel", "Bridges"), ("retaining_wall", "Stone wall", "Bridges"),
        ("bench", "Bench", "Small things"), ("power_pole", "Power pole", "Small things"), ("hay_bale", "Hay bale", "Small things"), ("banner", "Advert banner", "Small things"),
    ];
    v.sort_by_key(|_| 0);
    let mut o: Vec<(String, String, &'static str)> = v.into_iter().map(|(a, b, c)| (a.into(), b.into(), c)).collect();
    for (i, b) in signs::BOARDS.iter().enumerate() {
        let n = b.to_lowercase();
        let n = n[..1].to_uppercase() + &n[1..];
        o.push((format!("billboard_{}", i + 1), format!("Billboard: {n}"), "Billboards"));
    }
    o
}

/// Things whose pieces join up into one row.
const CHAINS: [&str; 15] = ["armco", "concrete_barrier", "concrete_wall", "catch_fence", "tyre_wall", "plastic_barrier", "fence", "fence_wood", "kerb_piece", "pit_wall", "hedge",
    "bridge", "tunnel", "retaining_wall", "banner"];

/// The asset of an id.
pub fn make(id: &str) -> Option<Asset> {
    let mut a = shape(id)?;
    a.chain = CHAINS.contains(&id);
    Some(a)
}

fn shape(id: &str) -> Option<Asset> {
    let (id, name, group) = list().into_iter().find(|x| x.0 == id)?;
    let mk = |l: Vec<(f32, Parts)>| asset(&id, &name, group, l);
    let half = |s: f32| s / 2.0;
    Some(match id.as_str() {
        "armco" => {
            // a W-beam, 31 cm high, twice; posts behind
            let mut a = mk(levels(|s| {
                let w: Vec<[f32; 2]> = if s.d == 0 {
                    vec![[0.0, 0.0], [0.055, 0.035], [0.075, 0.075], [0.055, 0.11], [0.0, 0.14], [0.0, 0.17], [0.055, 0.2], [0.075, 0.235], [0.055, 0.275], [0.0, 0.31]]
                } else {
                    vec![[0.0, 0.0], [0.07, 0.075], [0.0, 0.155], [0.07, 0.235], [0.0, 0.31]]
                };
                for y in [0.14f32, 0.52] {
                    // front, and the same line back 12 mm behind it
                    let mut p: Vec<[f32; 2]> = w.iter().map(|q| [q[0] + 0.06, q[1] + y]).collect();
                    if s.d < 2 {
                        p.extend(w.iter().rev().map(|q| [q[0] + 0.045, q[1] + y]));
                    } else {
                        p = vec![[0.05, y], [0.11, y], [0.11, y + 0.31], [0.05, y + 0.31]];
                    }
                    s.run("steel", &p, -2.0, 2.0, false);
                }
                for z in [-1.0f32, 1.0] {
                    s.stand("steel", [-0.09, -0.3, z - 0.04], [0.04, 0.86, z + 0.04]);
                    if s.d == 0 {
                        for y in [0.295f32, 0.675] {
                            s.block("steel", [0.04, y - 0.05, z - 0.03], [0.065, y + 0.05, z + 0.03]);
                        }
                    }
                }
            }));
            a.step = 4.0;
            a.solid = vec![([-0.09, -0.3, -2.0], [0.14, 0.86, 2.0])];
            a
        }
        "concrete_barrier" => {
            let mut a = mk(levels(|s| {
                let p = [[0.30, 0.0], [0.30, 0.075], [0.13, 0.33], [0.075, 0.82], [-0.075, 0.82], [-0.13, 0.33], [-0.30, 0.075], [-0.30, 0.0]];
                s.run("concrete", &p, -1.98, 1.98, true);
            }));
            a.step = 4.0;
            a.solid = vec![([-0.2, 0.0, -2.0], [0.2, 0.82, 2.0])];
            a
        }
        "concrete_wall" | "catch_fence" => {
            let fence = id == "catch_fence";
            let mut a = mk(levels(|s| {
                s.stand("concrete", [-0.13, -0.3, -2.0], [0.13, 1.0, 2.0]);
                // a dark band along the foot
                if fence {
                    for z in [-2.0f32, 0.0] {
                        s.bar("steel", &[([-0.02, 0.9, z], 0.045), ([-0.02, 3.2, z], 0.045), ([0.45, 3.9, z], 0.04)]);
                    }
                    for y in if s.d == 0 { vec![1.35f32, 1.95, 2.55, 3.15] } else { vec![1.9, 3.15] } {
                        s.bar("steel", &[([0.03, y, -2.0], 0.012), ([0.03, y, 2.0], 0.012)]);
                    }
                    s.face("fence", &[[0.03, 1.0, 2.0], [0.03, 1.0, -2.0], [0.03, 3.2, -2.0], [0.03, 3.2, 2.0]]);
                    s.face("fence", &[[0.03, 3.2, 2.0], [0.03, 3.2, -2.0], [0.47, 3.88, -2.0], [0.47, 3.88, 2.0]]);
                }
            }));
            a.step = 4.0;
            a.solid = vec![([-0.13, -0.3, -2.0], [0.13, if fence { 3.2 } else { 1.0 }, 2.0])];
            a
        }
        "tyre_wall" => {
            let mut a = mk(levels(|s| {
                let sides = [12, 8, 4][s.d];
                for (row, x) in [(0, 0.0f32), (1, -0.6)] {
                    if s.d == 2 {
                        continue;
                    }
                    for k in 0..4 {
                        let z = -0.93 + 0.62 * k as f32 + if row == 1 { 0.0 } else { 0.0 };
                        s.m("tyres").tube(&[([x, -0.05, z], 0.31), ([x, 0.93, z], 0.31)], sides, 0.62, true);
                    }
                }
                if s.d == 2 {
                    s.stand("tyres", [-0.91, 0.0, -1.24], [0.31, 0.93, 1.24]);
                }
                // the belt round the front: red and white
                for k in 0..2 {
                    let (z0, z1) = (-1.24 + 1.24 * k as f32, 1.24 * k as f32);
                    s.block(if k == 0 { "paint_red" } else { "paint_white" }, [0.305, 0.12, z0], [0.335, 0.82, z1]);
                }
            }));
            a.step = 2.48;
            a.solid = vec![([-0.9, 0.0, -1.24], [0.33, 0.93, 1.24])];
            a
        }
        "plastic_barrier" => {
            let mut a = mk(levels(|s| {
                for k in 0..2 {
                    let m = if k == 0 { "paint_red" } else { "paint_white" };
                    let z = -1.0 + k as f32;
                    let p = [[0.25, 0.0], [0.25, 0.12], [0.11, 0.35], [0.09, 0.8], [-0.09, 0.8], [-0.11, 0.35], [-0.25, 0.12], [-0.25, 0.0]];
                    s.run(m, &p, z + 0.02, z + 0.98, true);
                }
            }));
            a.step = 2.0;
            a.solid = vec![([-0.18, 0.0, -1.0], [0.18, 0.8, 1.0])];
            a
        }
        "fence" => {
            let mut a = mk(levels(|s| {
                s.tube("steel", [0.0, -0.3, -1.5], [0.0, 2.05, -1.5], 0.03);
                s.bar("steel", &[([0.0, 2.0, -1.5], 0.02), ([0.0, 2.0, 1.5], 0.02)]);
                s.face("fence", &[[0.0, 0.05, 1.5], [0.0, 0.05, -1.5], [0.0, 2.0, -1.5], [0.0, 2.0, 1.5]]);
            }));
            a.step = 3.0;
            a.until = 350.0;
            a.solid = vec![([-0.04, 0.0, -1.5], [0.04, 2.0, 1.5])];
            a.upright = true;
            a
        }
        "fence_wood" => {
            let mut a = mk(levels(|s| {
                s.stand("wood_dark", [-0.06, -0.3, -1.31], [0.06, 1.15, -1.19]);
                for y in [0.35f32, 0.68, 1.0] {
                    s.block("wood_dark", [0.06, y - 0.06, -1.25], [0.1, y + 0.06, 1.25]);
                }
            }));
            a.step = 2.5;
            a.until = 350.0;
            a.solid = vec![([-0.06, 0.0, -1.25], [0.1, 1.1, 1.25])];
            a
        }
        "cone" => {
            let mut a = mk(levels(|s| {
                let n = [16, 10, 6][s.d];
                s.stand("cone", [-0.19, 0.0, -0.19], [0.19, 0.035, 0.19]);
                let r = |y: f32| 0.145 - 0.118 * y / 0.7;
                for (m, y0, y1) in [("cone", 0.035f32, 0.27f32), ("paint_white", 0.27, 0.42), ("cone", 0.42, 0.7)] {
                    s.m(m).tube(&[([0.0, y0, 0.0], r(y0)), ([0.0, y1, 0.0], r(y1))], n, 1.0, y1 > 0.6);
                }
            }));
            a.until = 180.0;
            a.hits = false;
            a.upright = false;
            a.step = 3.0;
            a.solid = vec![([-0.12, 0.0, -0.12], [0.12, 0.6, 0.12])];
            a
        }
        "bollard" => {
            let mut a = mk(levels(|s| {
                let n = [14, 8, 5][s.d];
                s.m("paint_white").tube(&[([0.0, -0.1, 0.0], 0.06), ([0.0, 0.72, 0.0], 0.06)], n, 1.0, false);
                s.m("paint_red").tube(&[([0.0, 0.72, 0.0], 0.0605), ([0.0, 0.9, 0.0], 0.0605)], n, 1.0, false);
                s.m("paint_white").tube(&[([0.0, 0.9, 0.0], 0.06), ([0.0, 1.0, 0.0], 0.055)], n, 1.0, true);
            }));
            a.until = 250.0;
            a.step = 5.0;
            a.solid = vec![([-0.06, 0.0, -0.06], [0.06, 1.0, 0.06])];
            a
        }
        "kerb_piece" => {
            let mut a = mk(levels(|s| {
                let prof: [[f32; 2]; 4] = [[-0.5, 0.0], [-0.38, 0.045], [0.25, 0.05], [0.5, 0.0]];
                let b = s.m("kerb");
                for w in prof.windows(2) {
                    let n = v::norm([-(w[1][1] - w[0][1]), w[1][0] - w[0][0], 0.0]);
                    let i: Vec<u32> = [(w[0], 2.0f32), (w[1], 2.0), (w[1], -2.0), (w[0], -2.0)].iter().map(|(p, z)| b.vert([p[0], p[1], *z], n, [0.5 - p[0], 0.5 - z / 4.0])).collect();
                    b.tri(i[0], i[1], i[2]);
                    b.tri(i[0], i[2], i[3]);
                }
            }));
            a.step = 4.0;
            a.hits = false;
            a.upright = false;
            a
        }
        n if n.starts_with("board_") => {
            let c = signs::cell(n);
            let mut a = mk(levels(|s| {
                for x in [-0.4f32, 0.4] {
                    s.stand("steel", [x - 0.03, -0.3, -0.06], [x + 0.03, 1.5, -0.01]);
                }
                plate(s, [-0.6, 0.5], [0.6, 1.7], 0.0, c);
            }));
            a.solid = vec![([-0.6, 0.0, -0.06], [0.6, 1.7, 0.02])];
            a
        }
        n if n.starts_with("sign_") => {
            let c = signs::cell(&n[5..]);
            let bend = n.contains("bend");
            let mut a = mk(levels(|s| {
                s.tube("steel", [0.0, -0.3, -0.035], [0.0, if bend { 1.5 } else { 2.85 }, -0.035], 0.03);
                let (w, y0) = if bend { (0.45, 0.7) } else { (0.36, 2.1) };
                plate(s, [-w, y0], [w, y0 + 2.0 * w], 0.0, c);
            }));
            a.solid = vec![([-0.05, 0.0, -0.08], [0.05, 2.8, 0.02])];
            a.until = 400.0;
            a
        }
        "traffic_light" => {
            let mut a = mk(levels(|s| {
                s.tube("steel", [0.0, -0.3, -0.1], [0.0, 3.2, -0.1], 0.055);
                s.block("paint_black", [-0.17, 2.25, -0.06], [0.17, 3.2, 0.1]);
                for (y, m) in [(2.97f32, "glow_red"), (2.72, "glass"), (2.47, "glass")] {
                    s.m(m).tube(&[([0.0, y, 0.1], 0.1), ([0.0, y, 0.115], 0.1)], 12, 1.0, true);
                }
            }));
            a.solid = vec![([-0.08, 0.0, -0.16], [0.08, 3.2, 0.0])];
            a
        }
        "start_gantry" => {
            let mut a = mk(levels(|s| {
                for x in [-8.5f32, 8.5] {
                    s.stand("concrete", [x - 0.6, -0.3, -0.6], [x + 0.6, 0.35, 0.6]);
                    lattice(s, [x, 0.35, 0.0], [x, 6.0, 0.0], 0.5);
                }
                lattice(s, [-8.75, 6.0, 0.0], [8.75, 6.0, 0.0], 0.6);
                // the board across the road, both ways
                for (sg, z) in [(1.0f32, 0.36f32), (-1.0, -0.36)] {
                    let c = signs::board(2);
                    for k in 0..4 {
                        let x0 = -6.0 + 3.0 * k as f32;
                        let (a, b) = if sg > 0.0 { (x0, x0 + 2.98) } else { (x0 + 2.98, x0) };
                        let cc = if k % 2 == 0 { c } else { signs::board(6) };
                        s.m("boards").picture([[a, 5.3, z], [b, 5.3, z], [b, 6.75, z], [a, 6.75, z]], cc);
                    }
                }
                // five red lamps
                for k in 0..5 {
                    let x = -1.4 + 0.7 * k as f32;
                    s.block("paint_black", [x - 0.25, 4.5, 0.1], [x + 0.25, 5.28, 0.32]);
                    if s.d < 2 {
                        let n = [14, 8, 5][s.d];
                        for y in [4.7f32, 5.08] {
                            s.m("glass").tube(&[([x, y, 0.32], 0.14), ([x, y, 0.34], 0.14)], n, 1.0, true);
                        }
                    }
                }
            }));
            a.solid = vec![([-9.1, 0.0, -0.6], [-7.9, 6.0, 0.6]), ([7.9, 0.0, -0.6], [9.1, 6.0, 0.6])];
            a.until = 0.0;
            a
        }
        "marshal_post" => {
            let mut a = mk(levels(|s| {
                // a raised platform with a hut open to the track
                for x in [-1.1f32, 1.1] {
                    for z in [-0.9f32, 0.9] {
                        s.stand("steel", [x - 0.05, -0.3, z - 0.05], [x + 0.05, 1.0, z + 0.05]);
                    }
                }
                s.block("wood", [-1.25, 1.0, -1.05], [1.25, 1.1, 1.05]);
                s.block("paint_white", [-1.2, 1.1, -1.0], [1.2, 3.2, -0.94]);
                s.block("paint_white", [-1.2, 1.1, -0.94], [-1.14, 3.2, 0.5]);
                s.block("paint_white", [1.14, 1.1, -0.94], [1.2, 3.2, 0.5]);
                s.block("paint_orange", [-1.2, 1.1, 0.9], [1.2, 1.95, 0.96]);
                for x in [-1.17f32, 1.17] {
                    s.stand("steel", [x - 0.03, 1.1, 0.88], [x + 0.03, 3.2, 0.94]);
                }
                s.face("sheet_grey", &[[-1.45, 3.15, 1.3], [1.45, 3.15, 1.3], [1.45, 3.45, -1.2], [-1.45, 3.45, -1.2]]);
                s.face("sheet_grey", &[[-1.45, 3.43, -1.2], [1.45, 3.43, -1.2], [1.45, 3.13, 1.3], [-1.45, 3.13, 1.3]]);
                // steps behind
                for k in 0..4 {
                    let y = 0.25 * (k + 1) as f32;
                    s.block("steel", [-0.4, y - 0.04, -2.05 + 0.25 * k as f32], [0.4, y, -1.8 + 0.25 * k as f32]);
                }
            }));
            a.solid = vec![([-1.25, 0.0, -1.05], [1.25, 3.4, 1.05])];
            a
        }
        "pit_wall" => {
            let mut a = mk(levels(|s| {
                s.stand("concrete", [-0.15, -0.3, -2.0], [0.15, 1.1, 2.0]);
                s.block("paint_white", [-0.17, 1.1, -2.0], [0.17, 1.16, 2.0]);
                for z in [-2.0f32, 0.0] {
                    s.tube("steel", [0.0, 1.16, z], [0.0, 2.3, z], 0.03);
                }
                s.bar("steel", &[([0.0, 2.3, -2.0], 0.02), ([0.0, 2.3, 2.0], 0.02)]);
                s.face("fence", &[[0.0, 1.16, 2.0], [0.0, 1.16, -2.0], [0.0, 2.3, -2.0], [0.0, 2.3, 2.0]]);
            }));
            a.step = 4.0;
            a.solid = vec![([-0.15, -0.3, -2.0], [0.15, 2.3, 2.0])];
            a
        }
        "pit_stand" => {
            let mut a = mk(levels(|s| {
                s.block("paint_black", [-1.5, 0.0, -0.75], [1.5, 0.6, 0.75]);
                s.block("paint_blue", [-1.5, 0.6, 0.35], [1.5, 1.45, 0.7]);
                for k in 0..if s.d == 0 { 4 } else { 0 } {
                    let x = -1.1 + 0.72 * k as f32;
                    s.block("glass", [x - 0.28, 1.5, 0.45], [x + 0.28, 1.86, 0.49]);
                    s.block("seat_black", [x - 0.2, 0.95, -0.45], [x + 0.2, 1.02, -0.05]);
                    s.block("seat_black", [x - 0.2, 1.02, -0.47], [x + 0.2, 1.45, -0.41]);
                }
                for x in [-1.45f32, 1.45] {
                    s.block("paint_black", [x - 0.04, 0.6, -0.74], [x + 0.04, 2.5, -0.66]);
                    s.block("paint_black", [x - 0.04, 0.6, 0.6], [x + 0.04, 2.5, 0.68]);
                }
                s.block("paint_blue", [-1.7, 2.5, -0.95], [1.7, 2.62, 1.0]);
            }));
            a.solid = vec![([-1.5, 0.0, -0.75], [1.5, 2.5, 0.75])];
            a
        }
        "garage" | "pit_building" => {
            let bays = if id == "garage" { 1 } else { 5 };
            let w = 6.0;
            let half_w = bays as f32 * w / 2.0;
            let mut a = mk(levels(|s| {
                let (h, depth) = (4.2, 9.0);
                // front at z = +4.5
                let (zf, zb) = (depth / 2.0, -depth / 2.0);
                for k in 0..=bays {
                    let x = -half_w + w * k as f32;
                    s.stand("concrete", [x - 0.2, -0.2, zb], [x + 0.2, h, zf]);
                }
                s.face("concrete_dark", &[[-half_w, 0.02, zf], [half_w, 0.02, zf], [half_w, 0.02, zb], [-half_w, 0.02, zb]]);
                s.block("plaster_white", [-half_w + 0.2, 0.0, zb], [half_w - 0.2, h, zb + 0.2]);
                s.block("concrete", [-half_w - 0.2, h, zb - 0.1], [half_w + 0.2, h + 0.35, zf + 0.9]);
                for k in 0..bays {
                    let x = -half_w + w * (k as f32 + 0.5);
                    // the door rolled up, a stripe over it, a lamp inside
                    s.block("paint_white", [x - 2.8, 3.35, zf - 0.35], [x + 2.8, h, zf]);
                    s.block(if k % 2 == 0 { "paint_red" } else { "paint_blue" }, [x - 2.8, 3.35, zf], [x + 2.8, 3.6, zf + 0.02]);
                    s.block("glow_white", [x - 1.4, h - 0.12, -0.12], [x + 1.4, h - 0.06, 0.12]);
                    if s.d < 2 {
                        s.block("paint_red", [x - 2.7, 0.0, zb + 0.25], [x - 1.5, 1.0, zb + 0.85]);
                        s.block("steel", [x - 0.6, 0.0, zb + 0.25], [x + 1.6, 0.9, zb + 0.95]);
                    }
                }
                if bays > 1 {
                    // a glass floor above with a balcony
                    let (y0, y1) = (h + 0.35, h + 3.6);
                    let zg = zf - 2.2;
                    s.block("concrete", [-half_w - 0.2, y0, zb], [half_w + 0.2, y1, zb + 0.2]);
                    for sx in [-1.0f32, 1.0] {
                        let x = sx * (half_w + 0.1);
                        s.block("concrete", [x - 0.1, y0, zb + 0.2], [x + 0.1, y1, zg]);
                    }
                    s.block("glass", [-half_w, y0, zg - 0.06], [half_w, y1, zg]);
                    let n = bays * 3;
                    for k in 0..=n {
                        let x = -half_w + 2.0 * half_w * k as f32 / n as f32;
                        s.block("paint_white", [x - 0.04, y0, zg], [x + 0.04, y1, zg + 0.06]);
                    }
                    s.block("sheet_grey", [-half_w - 0.4, y1, zb - 0.3], [half_w + 0.4, y1 + 0.3, zf - 0.4]);
                    for k in 0..=bays * 2 {
                        let x = -half_w + w * 0.5 * k as f32;
                        s.stand("steel", [x - 0.025, y0, zf + 0.75], [x + 0.025, y0 + 1.05, zf + 0.8]);
                    }
                    s.bar("steel", &[([-half_w, y0 + 1.05, zf + 0.775], 0.03), ([half_w, y0 + 1.05, zf + 0.775], 0.03)]);
                    s.block("glass", [-half_w, y0 + 0.1, zf + 0.77], [half_w, y0 + 0.95, zf + 0.78]);
                }
            }));
            let top = if bays > 1 { 8.0 } else { 4.5 };
            a.solid = vec![([-half_w, 0.0, -4.5], [half_w, 4.2, -4.3])];
            for k in 0..=bays {
                let x = -half_w + w * k as f32;
                a.solid.push(([x - 0.2, 0.0, -4.5], [x + 0.2, 4.2, 4.5]));
            }
            a.solid.push(([-half_w, 4.2, -4.5], [half_w, top, 4.5]));
            for k in 0..bays {
                a.lamps.push(Lamp { at: [-half_w + w * (k as f32 + 0.5), 3.9, 0.0], dir: [0.0, -1.0, 0.0], colour: [1.0, 0.96, 0.88], range: 9.0, cone: 130.0, lumens: 2500.0 });
            }
            a.step = 0.0;
            a.until = 0.0;
            a
        }
        "tent" => {
            let mut a = mk(levels(|s| {
                let (w, h) = (3.0f32, 2.6f32);
                for x in [-w, w] {
                    for z in [-w, w] {
                        s.tube("steel", [x, 0.0, z], [x, h, z], 0.035);
                    }
                }
                let top = [0.0, h + 1.5, 0.0];
                let c = [[-w, h, w], [w, h, w], [w, h, -w], [-w, h, -w]];
                for k in 0..4 {
                    let (p, q) = (c[k], c[(k + 1) % 4]);
                    s.face("tarp_white", &[p, q, top]);
                    let d = |x: V3| [x[0], h - 0.35, x[2]];
                    s.face(if k % 2 == 0 { "tarp_red" } else { "tarp_white" }, &[d(p), d(q), q, p]);
                }
            }));
            a.solid = [[-3.0f32, -3.0f32], [3.0, -3.0], [3.0, 3.0], [-3.0, 3.0]].iter().map(|c| ([c[0] - 0.05, 0.0, c[1] - 0.05], [c[0] + 0.05, 2.6, c[1] + 0.05])).collect();
            a
        }
        "container" => {
            let mut a = mk(levels(|s| {
                s.stand("sheet_red", [-1.22, 0.1, -3.0], [1.22, 2.55, 3.0]);
                for x in [-1.24f32, 1.16] {
                    for z in [-3.03f32, 2.95] {
                        s.stand("paint_red", [x, 0.0, z], [x + 0.08, 2.6, z + 0.08]);
                    }
                }
            }));
            a.solid = vec![([-1.24, 0.0, -3.03], [1.24, 2.6, 3.03])];
            a
        }
        "grandstand" | "bleachers" => {
            let big = id == "grandstand";
            let (hw, rows) = if big { (12.0f32, 14usize) } else { (5.0, 6) };
            let mut a = mk(levels(|s| {
                let (rise, run) = (0.42f32, 0.85f32);
                let base = if big { 1.2 } else { 0.3 };
                let z0 = rows as f32 * run / 2.0;
                let step = [1usize, 1, 2][s.d];
                let mut r = 0;
                while r < rows {
                    let y = base + rise * (r + step) as f32;
                    let z = z0 - run * r as f32;
                    let z1 = z - run * step as f32;
                    let yb = base + rise * r as f32;
                    // tread and riser
                    s.face("concrete", &[[-hw, y, z], [hw, y, z], [hw, y, z1], [-hw, y, z1]]);
                    s.face("concrete", &[[-hw, yb, z], [hw, yb, z], [hw, y, z], [-hw, y, z]]);
                    // seats: a run between the aisles
                    let m = ["seat_blue", "seat_blue", "seat_red", "seat_white"][(r / 3) % 4];
                    let n = if big { 3 } else { 1 };
                    for k in 0..n {
                        let (a, b) = (-hw + 0.3 + 2.0 * hw / n as f32 * k as f32, -hw - 0.9 + 2.0 * hw / n as f32 * (k + 1) as f32 + if n == 1 { 0.6 } else { 0.0 });
                        if s.d == 0 {
                            let mut x = a;
                            while x + 0.42 < b {
                                s.block(m, [x, y + 0.36, z1 + 0.12], [x + 0.42, y + 0.40, z1 + 0.5]);
                                s.block(m, [x, y + 0.40, z1 + 0.10], [x + 0.42, y + 0.74, z1 + 0.14]);
                                x += 0.5;
                            }
                        } else {
                            s.face(m, &[[a, y + 0.38, z1 + 0.5], [b, y + 0.38, z1 + 0.5], [b, y + 0.38, z1 + 0.12], [a, y + 0.38, z1 + 0.12]]);
                            s.face(m, &[[a, y + 0.38, z1 + 0.12], [b, y + 0.38, z1 + 0.12], [b, y + 0.74, z1 + 0.10], [a, y + 0.74, z1 + 0.10]]);
                        }
                    }
                    r += step;
                }
                let (yt, zt) = (base + rise * rows as f32, z0 - run * rows as f32);
                // front wall, back and sides
                s.stand("concrete", [-hw, -0.3, z0], [hw, base + 0.9, z0 + 0.15]);
                s.face("concrete", &[[hw, 0.0, zt], [-hw, 0.0, zt], [-hw, yt + 1.0, zt], [hw, yt + 1.0, zt]]);
                s.face("concrete", &[[-hw, yt + 1.0, zt + 0.15], [-hw, yt, zt + 0.15], [hw, yt, zt + 0.15], [hw, yt + 1.0, zt + 0.15]]);
                for sx in [-1.0f32, 1.0] {
                    let x = sx * hw;
                    let mut c = vec![[x, 0.0, z0], [x, 0.0, zt], [x, yt, zt], [x, base, z0]];
                    if sx > 0.0 { } else { c.reverse(); }
                    s.face("concrete", &c);
                }
                if big {
                    // the roof on beams from the back
                    let (yr, zr) = (yt + 4.4, z0 + 0.8);
                    let nb = 5;
                    for k in 0..nb {
                        let x = -hw + 2.0 * hw * k as f32 / (nb - 1) as f32;
                        s.stand("paint_white", [x - 0.15, 0.0, zt - 0.4], [x + 0.15, yr, zt - 0.05]);
                        s.bar("paint_white", &[([x, yr + 0.1, zt - 0.2], 0.2), ([x, yr + 0.55, zr], 0.09)]);
                    }
                    s.face("sheet_grey", &[[-hw - 0.5, yr + 0.72, zr + 0.3], [hw + 0.5, yr + 0.72, zr + 0.3], [hw + 0.5, yr + 0.3, zt - 0.6], [-hw - 0.5, yr + 0.3, zt - 0.6]]);
                    s.face("sheet_grey", &[[-hw - 0.5, yr + 0.27, zt - 0.6], [hw + 0.5, yr + 0.27, zt - 0.6], [hw + 0.5, yr + 0.69, zr + 0.3], [-hw - 0.5, yr + 0.69, zr + 0.3]]);
                    s.block("paint_blue", [-hw - 0.5, yr + 0.35, zr + 0.3], [hw + 0.5, yr + 1.05, zr + 0.36]);
                }
            }));
            let z0 = rows as f32 * 0.85 / 2.0;
            a.solid = (0..rows / 2).map(|k| {
                let y = if big { 1.2 } else { 0.3 } + 0.84 * (k + 1) as f32;
                ([-hw, 0.0, -z0], [hw, y, z0 - 1.7 * k as f32])
            }).collect();
            a.until = 0.0;
            a
        }
        "house_a" | "house_b" | "house_c" => {
            let (w, d, floors, wall, roof) = match id.as_str() {
                "house_a" => (9.0f32, 9.0f32, 1usize, "facade_cream", "roof_tiles"),
                "house_b" => (12.0, 9.0, 2, "facade_white", "roof_dark"),
                _ => (18.0, 9.0, 2, "facade_ochre", "roof_tiles"),
            };
            let mut a = mk(levels(|s| {
                house(s, w, d, floors, wall, roof, id.as_bytes()[6] as u32);
            }));
            a.solid = vec![([-w / 2.0, -0.5, -d / 2.0], [w / 2.0, 3.0 * floors as f32 + 1.5, d / 2.0])];
            a.until = 0.0;
            a
        }
        "shed" | "barn" => {
            let (w, d, h) = if id == "shed" { (3.0f32, 4.0f32, 2.2f32) } else { (11.0, 18.0, 4.6) };
            let mut a = mk(levels(|s| {
                let (hw, hd) = (half(w), half(d));
                let ridge = h + w * 0.28;
                s.m("wood").cuboid([-hw, -0.3, -hd], [hw, h, hd], 1.0, [true, true, false, false, false, false]);
                for sg in [1.0f32, -1.0] {
                    let z = hd * sg;
                    let mut c = vec![[-hw, -0.3, z], [hw, -0.3, z], [hw, h, z], [0.0, ridge, z], [-hw, h, z]];
                    if sg < 0.0 { c.reverse(); }
                    s.face("wood", &c);
                }
                gable(s, "sheet_grey", hw, hd, h, ridge, 0.35);
                let dw = w * 0.22;
                s.block("wood_dark", [-dw, 0.0, hd], [dw, h * 0.86, hd + 0.05]);
                for x in [-dw, dw] {
                    s.block("paint_white", [x - 0.05, 0.0, hd + 0.05], [x + 0.05, h * 0.88, hd + 0.08]);
                }
                s.block("paint_white", [-dw, h * 0.86, hd + 0.05], [dw, h * 0.88 + 0.05, hd + 0.08]);
            }));
            a.solid = vec![([-w / 2.0, -0.3, -d / 2.0], [w / 2.0, h, d / 2.0])];
            a.until = 0.0;
            a
        }
        "shop" => {
            let mut a = mk(levels(|s| {
                let (hw, hd, h) = (6.0f32, 4.5f32, 3.6f32);
                s.stand("brick", [-hw, -0.4, -hd], [hw, h, hd]);
                for k in 0..4 {
                    let x = -hw + 3.0 * k as f32;
                    if k != 2 {
                        s.m("facade_white").picture([[x + 0.1, 0.1, hd + 0.03], [x + 2.9, 0.1, hd + 0.03], [x + 2.9, 2.8, hd + 0.03], [x + 0.1, 2.8, hd + 0.03]], [0.52, 0.55, 0.98, 1.0]);
                    }
                }
                s.block("glass", [0.4, 0.0, hd], [2.6, 2.4, hd + 0.05]);
                s.block("paint_white", [0.3, 2.4, hd], [2.7, 2.5, hd + 0.1]);
                s.block("paint_green", [-hw - 0.1, 2.9, hd], [hw + 0.1, 3.5, hd + 0.18]);
                s.block("concrete", [-hw - 0.15, h, -hd - 0.15], [hw + 0.15, h + 0.3, hd + 0.25]);
                if s.d == 0 {
                    s.block("steel", [-3.0, h + 0.3, -2.0], [-1.4, h + 1.1, -1.0]);
                }
            }));
            a.solid = vec![([-6.0, -0.4, -4.5], [6.0, 3.9, 4.5])];
            a.until = 0.0;
            a
        }
        "tower_block" => {
            let mut a = mk(levels(|s| {
                let (nx, nz, fl) = (6usize, 4usize, 12usize);
                let (hw, hd) = (nx as f32 * 1.5, nz as f32 * 1.5);
                walls(s, "facade_white", hw, hd, fl, &|f, k, side| if f == 0 { if side == 0 && k == 3 { 2 } else { 3 } } else { 0 });
                for f in 1..fl {
                    if s.d == 2 { break; }
                    let y = f as f32 * 3.0;
                    // balconies on two bays of the front
                    for x in [-3.0f32, 3.0] {
                        s.block("concrete", [x - 1.4, y, hd], [x + 1.4, y + 0.12, hd + 1.2]);
                        s.block("paint_white", [x - 1.4, y + 0.12, hd + 1.14], [x + 1.4, y + 1.05, hd + 1.2]);
                    }
                }
                let h = fl as f32 * 3.0;
                s.block("concrete", [-hw - 0.2, h, -hd - 0.2], [hw + 0.2, h + 0.9, hd + 0.2]);
                s.block("concrete", [-2.0, h + 0.9, -1.5], [2.0, h + 3.4, 1.5]);
            }));
            a.solid = vec![([-9.0, -0.5, -6.0], [9.0, 37.0, 6.0])];
            a.until = 0.0;
            a
        }
        "warehouse" => {
            let mut a = mk(levels(|s| {
                let (hw, hd, h) = (12.0f32, 18.0f32, 7.0f32);
                s.m("sheet_blue").cuboid([-hw, -0.3, -hd], [hw, h, hd], 1.0, [true, true, false, false, true, true]);
                s.stand("concrete", [-hw - 0.05, -0.3, -hd - 0.05], [hw + 0.05, 0.9, hd + 0.05]);
                s.block("sheet_grey", [-hw - 0.3, h, -hd - 0.3], [hw + 0.3, h + 0.6, hd + 0.3]);
                for x in [-6.5f32, 0.0, 6.5] {
                    s.block("paint_white", [x - 2.0, 0.0, hd + 0.05], [x + 2.0, 4.4, hd + 0.12]);
                    s.block("paint_yellow", [x - 2.15, 0.0, hd + 0.05], [x - 2.0, 4.55, hd + 0.2]);
                    s.block("paint_yellow", [x + 2.0, 0.0, hd + 0.05], [x + 2.15, 4.55, hd + 0.2]);
                }
            }));
            a.solid = vec![([-12.0, -0.3, -18.0], [12.0, 7.6, 18.0])];
            a.until = 0.0;
            a
        }
        "petrol_station" => {
            let mut a = mk(levels(|s| {
                // the roof over two islands, the shop behind
                let (hw, hd, y) = (8.0f32, 5.0f32, 4.8f32);
                s.block("paint_white", [-hw, y, -hd], [hw, y + 0.75, hd]);
                for (lo, hi) in [([-hw - 0.03, y + 0.25, hd], [hw + 0.03, y + 0.6, hd + 0.03]), ([-hw - 0.03, y + 0.25, -hd - 0.03], [hw + 0.03, y + 0.6, -hd])] {
                    s.block("paint_red", lo, hi);
                }
                for sx in [-1.0f32, 1.0] {
                    s.block("paint_red", if sx < 0.0 { [-hw - 0.03, y + 0.25, -hd] } else { [hw, y + 0.25, -hd] }, if sx < 0.0 { [-hw, y + 0.6, hd] } else { [hw + 0.03, y + 0.6, hd] });
                }
                s.face("concrete", &[[-hw - 3.0, 0.03, hd + 3.0], [hw + 3.0, 0.03, hd + 3.0], [hw + 3.0, 0.03, -hd - 7.8], [-hw - 3.0, 0.03, -hd - 7.8]]);
                for x in [-4.0f32, 4.0] {
                    s.block("concrete", [x - 0.6, 0.0, -3.2], [x + 0.6, 0.18, 3.2]);
                    for z in [-2.6f32, 2.6] {
                        s.block("paint_white", [x - 0.15, 0.18, z - 0.15], [x + 0.15, y, z + 0.15]);
                    }
                    for z in [-1.0f32, 1.0] {
                        s.block("paint_red", [x - 0.3, 0.18, z - 0.45], [x + 0.3, 1.75, z + 0.45]);
                        for sx in [-1.0f32, 1.0] {
                            let q = x + sx * 0.301;
                            let (a, b) = if sx > 0.0 { (z + 0.35, z - 0.35) } else { (z - 0.35, z + 0.35) };
                            s.face("glass", &[[q + sx * 0.004, 1.15, a], [q + sx * 0.004, 1.15, b], [q + sx * 0.004, 1.6, b], [q + sx * 0.004, 1.6, a]]);
                            if s.d == 0 {
                                s.bar("seat_black", &[([q, 1.0, z - 0.3], 0.02), ([q + sx * 0.06, 0.62, z - 0.27], 0.02), ([q + sx * 0.09, 0.46, z - 0.14], 0.02), ([q + sx * 0.09, 0.5, z + 0.02], 0.02), ([q + sx * 0.07, 0.85, z + 0.19], 0.02), ([q + sx * 0.05, 1.3, z + 0.3], 0.02)]);
                            }
                        }
                    }
                    s.block("glow_white", [x - 0.9, y - 0.05, -2.0], [x + 0.9, y, 2.0]);
                }
                // the shop
                s.stand("plaster_white", [-6.0, -0.3, -12.5], [6.0, 3.4, -7.5]);
                s.block("glass", [-5.6, 0.2, -7.5], [2.2, 2.6, -7.44]);
                for k in 0..5 {
                    let x = -5.6 + 1.95 * k as f32;
                    s.block("paint_white", [x - 0.04, 0.2, -7.44], [x + 0.04, 2.6, -7.4]);
                }
                s.block("paint_red", [-6.05, 2.75, -7.5], [6.05, 3.4, -7.3]);
                s.block("glass", [3.2, 0.0, -7.5], [5.2, 2.4, -7.42]);
                // price sign by the road
                s.stand("steel", [9.4, 0.0, 6.6], [9.6, 1.2, 6.8]);
                s.block("paint_red", [8.8, 1.2, 6.55], [10.2, 4.6, 6.85]);
                for k in 0..3 {
                    let y = 1.5 + 0.75 * k as f32;
                    s.block("paint_black", [8.95, y, 6.85], [10.05, y + 0.5, 6.87]);
                }
            }));
            a.solid = vec![([-6.0, 0.0, -12.5], [6.0, 3.4, -7.4]), ([-8.0, 4.8, -5.0], [8.0, 5.5, 5.0]), ([8.8, 0.0, 6.5], [10.2, 4.6, 6.9])];
            for x in [-4.0f32, 4.0] {
                a.solid.push(([x - 0.5, 0.0, -3.0], [x + 0.5, 1.7, 3.0]));
                a.lamps.push(Lamp { at: [x, 4.6, 0.0], dir: [0.0, -1.0, 0.0], colour: [1.0, 0.98, 0.93], range: 14.0, cone: 140.0, lumens: 6000.0 });
            }
            a.until = 0.0;
            a
        }
        "lamp" | "lamp_double" => {
            let two = id == "lamp_double";
            let mut a = mk(levels(|s| {
                s.bar("steel", &[([0.0, -0.3, 0.0], 0.09), ([0.0, 4.0, 0.0], 0.075), ([0.0, 8.2, 0.0], 0.055)]);
                for sg in if two { vec![1.0f32, -1.0] } else { vec![1.0] } {
                    s.bar("steel", &[([0.0, 8.0, 0.0], 0.045), ([0.0, 8.5, 0.5 * sg], 0.04), ([0.0, 8.7, 1.6 * sg], 0.035)]);
                    let (z0, z1) = if sg > 0.0 { (1.45, 2.25) } else { (-2.25, -1.45) };
                    s.block("paint_black", [-0.14, 8.68, z0], [0.14, 8.8, z1]);
                    s.face("glow_warm", &[[-0.11, 8.675, z0 + 0.05], [0.11, 8.675, z0 + 0.05], [0.11, 8.675, z1 - 0.05], [-0.11, 8.675, z1 - 0.05]]);
                }
            }));
            a.solid = vec![([-0.1, 0.0, -0.1], [0.1, 8.0, 0.1])];
            for sg in if two { vec![1.0f32, -1.0] } else { vec![1.0] } {
                a.lamps.push(Lamp { at: [0.0, 8.6, 1.85 * sg], dir: [0.0, -1.0, 0.0], colour: [1.0, 0.82, 0.58], range: 24.0, cone: 125.0, lumens: 8000.0 });
            }
            a.step = 30.0;
            a.until = 900.0;
            a
        }
        "floodlight" => {
            let mut a = mk(levels(|s| {
                s.stand("concrete", [-0.7, -0.4, -0.7], [0.7, 0.4, 0.7]);
                s.bar("steel", &[([0.0, 0.4, 0.0], 0.28), ([0.0, 20.0, 0.0], 0.14)]);
                s.block("steel", [-1.9, 19.2, -0.08], [1.9, 19.3, 0.08]);
                s.block("steel", [-1.9, 20.4, -0.08], [1.9, 20.5, 0.08]);
                for y in [19.35f32, 20.55] {
                    for k in 0..4 {
                        let x = -1.5 + k as f32;
                        s.block("paint_black", [x - 0.38, y, -0.1], [x + 0.38, y + 0.62, 0.16]);
                        s.face("glow_white", &[[x - 0.33, y + 0.05, 0.165], [x + 0.33, y + 0.05, 0.165], [x + 0.33, y + 0.57, 0.165], [x - 0.33, y + 0.57, 0.165]]);
                    }
                }
            }));
            a.solid = vec![([-0.7, 0.0, -0.7], [0.7, 0.4, 0.7]), ([-0.28, 0.4, -0.28], [0.28, 20.0, 0.28])];
            a.lamps.push(Lamp { at: [0.0, 20.0, 0.4], dir: v::norm([0.0, -0.75, 0.66]), colour: [1.0, 0.97, 0.9], range: 75.0, cone: 100.0, lumens: 60000.0 });
            a.step = 60.0;
            a.until = 0.0;
            a
        }
        n if n.starts_with("tree_") || n.starts_with("bush") || n == "hedge" => plant(n, &name),
        "rock_small" | "rock_big" | "boulder" => {
            let (r, seed) = match id.as_str() { "rock_small" => (0.45f32, 5u32), "rock_big" => (1.3, 9), _ => (2.8, 14) };
            let mut a = mk(levels(|s| {
                let b = rock(r, seed, [3, 2, 1][s.d]);
                *s.m("stone") = b;
            }));
            a.solid = vec![([-0.8 * r, 0.0, -0.7 * r], [0.8 * r, 0.9 * r, 0.7 * r])];
            a.upright = false;
            a.until = if r < 1.0 { 250.0 } else { 900.0 };
            a
        }
        "footbridge" => {
            let mut a = mk(levels(|s| {
                let (hw, y) = (9.0f32, 5.6f32);
                s.block("steel", [-hw, y - 0.55, -1.15], [hw, y, -1.0]);
                s.block("steel", [-hw, y - 0.55, 1.0], [hw, y, 1.15]);
                s.block("concrete", [-hw, y - 0.12, -1.0], [hw, y, 1.0]);
                for z in [-1.08f32, 1.08] {
                    for k in 0..=9 {
                        let x = -hw + 2.0 * k as f32;
                        s.stand("paint_blue", [x - 0.03, y, z - 0.03], [x + 0.03, y + 1.15, z + 0.03]);
                    }
                    s.bar("paint_blue", &[([-hw, y + 1.15, z], 0.035), ([hw, y + 1.15, z], 0.035)]);
                    let mut c = vec![[-hw, y + 0.05, z], [hw, y + 0.05, z], [hw, y + 1.1, z], [-hw, y + 1.1, z]];
                    if z < 0.0 { c.reverse(); }
                    s.face("fence", &c);
                }
                for sx in [-1.0f32, 1.0] {
                    let x = sx * (hw + 0.6);
                    for z in [-0.95f32, 0.95] {
                        s.stand("concrete", [x - 0.25, -0.4, z - 0.2], [x + 0.25, y - 0.12, z + 0.2]);
                    }
                    s.block("concrete", [x - 0.6, y - 0.12, -1.15], [x + 0.6, y, 1.15]);
                    // stairs down along the road
                    let n = [20, 10, 5][s.d];
                    for k in 0..n {
                        let t = (k as f32 + 1.0) / n as f32;
                        let yy = y * (1.0 - t);
                        let z = 1.15 + 8.4 * (k as f32) / n as f32;
                        s.block("concrete", [x - 0.6, yy.max(0.0), z], [x + 0.6, yy + y / n as f32, z + 8.4 / n as f32 + 0.05]);
                    }
                    for q in [-0.6f32, 0.6] {
                        s.bar("paint_blue", &[([x + q, y + 1.1, 1.15], 0.03), ([x + q, 1.1, 9.4], 0.03)]);
                    }
                }
            }));
            a.solid = vec![([-10.2, 0.0, -1.15], [-9.0, 5.6, 9.5]), ([9.0, 0.0, -1.15], [10.2, 5.6, 9.5]), ([-9.0, 5.05, -1.15], [9.0, 6.7, 1.15])];
            a.until = 0.0;
            a
        }
        "bridge" => {
            // a deck 10 m wide, 12 m along z; its road is 7 m above the
            // foot of the pillars
            let mut a = mk(levels(|s| {
                let (hw, y) = (5.0f32, 7.0f32);
                s.block("concrete", [-hw, y - 0.35, -6.0], [hw, y - 0.02, 6.0]);
                for x in [-3.2f32, 0.0, 3.2] {
                    s.block("concrete", [x - 0.3, y - 1.35, -6.0], [x + 0.3, y - 0.35, 6.0]);
                }
                s.face("road_asphalt", &[[-hw + 0.4, y, 6.0], [hw - 0.4, y, 6.0], [hw - 0.4, y, -6.0], [-hw + 0.4, y, -6.0]]);
                for sx in [-1.0f32, 1.0] {
                    let x = sx * (hw - 0.2);
                    s.block("concrete", [x - 0.2, y - 0.02, -6.0], [x + 0.2, y + 0.9, 6.0]);
                }
                s.stand("concrete", [-4.2, -1.0, -0.6], [4.2, y - 1.35, 0.6]);
            }));
            a.step = 12.0;
            a.solid = vec![([-5.0, 5.65, -6.0], [5.0, 7.0, 6.0]), ([-5.0, 6.98, -6.0], [-4.6, 7.9, 6.0]), ([4.6, 6.98, -6.0], [5.0, 7.9, 6.0]), ([-4.2, 0.0, -0.6], [4.2, 5.65, 0.6])];
            a.until = 0.0;
            a
        }
        "tunnel" => {
            // 12 m along z over a road up to 9 m wide
            let mut a = mk(levels(|s| {
                let n = [16usize, 10, 6][s.d];
                let arc = |r: f32, h: f32| -> Vec<[f32; 2]> { (0..=n).map(|k| { let t = std::f32::consts::PI * k as f32 / n as f32; [r * t.cos(), 2.2 + h * t.sin()] }).collect() };
                let (inner, outer) = (arc(5.4, 4.0), arc(6.2, 4.8));
                let b = s.m("concrete");
                for k in 0..n {
                    let (p, q) = (inner[k], inner[k + 1]);
                    b.face(&[[p[0], p[1], -6.0], [q[0], q[1], -6.0], [q[0], q[1], 6.0], [p[0], p[1], 6.0]].iter().rev().copied().collect::<Vec<_>>(), 4.0);
                    let (p, q) = (outer[k], outer[k + 1]);
                    b.face(&[[p[0], p[1], 6.0], [p[0], p[1], -6.0], [q[0], q[1], -6.0], [q[0], q[1], 6.0]], 4.0);
                    // the ends
                    for (z, f) in [(6.0f32, false), (-6.0, true)] {
                        let mut c = vec![[inner[k][0], inner[k][1], z], [outer[k][0], outer[k][1], z], [outer[k + 1][0], outer[k + 1][1], z], [inner[k + 1][0], inner[k + 1][1], z]];
                        if f { c.reverse(); }
                        b.face(&c, 4.0);
                    }
                }
                for sx in [-1.0f32, 1.0] {
                    let (x0, x1) = if sx > 0.0 { (5.4, 6.2) } else { (-6.2, -5.4) };
                    b.cuboid([x0, -0.5, -6.0], [x1, 2.2, 6.0], 4.0, [true, true, false, false, true, true]);
                }
                for z in [-3.0f32, 3.0] {
                    s.block("glow_white", [-0.6, 6.02, z - 0.12], [0.6, 6.1, z + 0.12]);
                }
            }));
            a.step = 12.0;
            a.solid = vec![([5.4, 0.0, -6.0], [6.2, 3.5, 6.0]), ([-6.2, 0.0, -6.0], [-5.4, 3.5, 6.0]), ([-4.6, 5.7, -6.0], [4.6, 7.0, 6.0])];
            for z in [-3.0f32, 3.0] {
                a.lamps.push(Lamp { at: [0.0, 5.9, z], dir: [0.0, -1.0, 0.0], colour: [1.0, 0.9, 0.72], range: 12.0, cone: 150.0, lumens: 4000.0 });
            }
            a.until = 0.0;
            a
        }
        "retaining_wall" => {
            let mut a = mk(levels(|s| {
                s.run("stone", &[[0.35, -0.5], [0.2, 2.2], [-0.35, 2.2], [-0.35, -0.5]], -2.0, 2.0, true);
                s.block("concrete", [-0.4, 2.2, -2.0], [0.27, 2.34, 2.0]);
            }));
            a.step = 4.0;
            a.solid = vec![([-0.35, -0.5, -2.0], [0.3, 2.34, 2.0])];
            a.until = 0.0;
            a
        }
        "bench" => {
            let mut a = mk(levels(|s| {
                for x in [-0.7f32, 0.7] {
                    s.stand("concrete", [x - 0.06, 0.0, -0.22], [x + 0.06, 0.42, 0.22]);
                }
                for k in 0..3 {
                    let z = -0.2 + 0.15 * k as f32;
                    s.block("wood", [-0.95, 0.42, z], [0.95, 0.46, z + 0.12]);
                }
                for k in 0..2 {
                    let y = 0.6 + 0.16 * k as f32;
                    s.block("wood", [-0.95, y, -0.28], [0.95, y + 0.12, -0.24]);
                }
            }));
            a.solid = vec![([-0.95, 0.0, -0.28], [0.95, 0.85, 0.25])];
            a.until = 200.0;
            a
        }
        "power_pole" => {
            let mut a = mk(levels(|s| {
                s.bar("wood_dark", &[([0.0, -0.4, 0.0], 0.16), ([0.0, 9.5, 0.0], 0.11)]);
                for y in [8.4f32, 9.1] {
                    s.block("wood_dark", [-1.1, y, -0.06], [1.1, y + 0.12, 0.06]);
                    for x in [-1.0f32, -0.4, 0.4, 1.0] {
                        s.tube("plaster_white", [x, y + 0.12, 0.0], [x, y + 0.3, 0.0], 0.04);
                    }
                }
            }));
            a.solid = vec![([-0.16, 0.0, -0.16], [0.16, 9.0, 0.16])];
            a.step = 40.0;
            a.until = 900.0;
            a
        }
        "hay_bale" => {
            let mut a = mk(levels(|s| {
                let n = [18, 10, 6][s.d];
                s.m("straw").tube(&[([-0.6, 0.62, 0.0], 0.62), ([0.6, 0.62, 0.0], 0.62)], n, 1.0, true);
            }));
            a.solid = vec![([-0.6, 0.0, -0.5], [0.6, 1.2, 0.5])];
            a
        }
        "banner" => {
            let mut a = mk(levels(|s| {
                s.stand("steel", [-0.06, -0.2, -1.95], [-0.02, 0.95, -1.88]);
                s.stand("steel", [-0.06, -0.2, 1.88], [-0.02, 0.95, 1.95]);
                let c = |k: usize| signs::board(k);
                for k in 0..2 {
                    let (z0, z1) = (2.0 - 2.0 * k as f32, 0.0 - 2.0 * k as f32);
                    s.m("boards").picture([[0.0, 0.05, z0], [0.0, 0.05, z1], [0.0, 1.0, z1], [0.0, 1.0, z0]], c(k * 3 + 1));
                    s.m("boards").picture([[-0.02, 0.05, z1], [-0.02, 0.05, z0], [-0.02, 1.0, z0], [-0.02, 1.0, z1]], c(k * 3));
                }
            }));
            a.step = 4.0;
            a.solid = vec![([-0.06, 0.0, -2.0], [0.0, 1.0, 2.0])];
            a
        }
        n if n.starts_with("billboard_") => {
            let k: usize = n[10..].parse::<usize>().unwrap_or(1).saturating_sub(1);
            let mut a = mk(levels(|s| {
                for x in [-2.4f32, 2.4] {
                    s.stand("steel", [x - 0.1, -0.5, -0.32], [x + 0.1, 6.1, -0.12]);
                }
                s.block("paint_black", [-4.1, 2.4, -0.12], [4.1, 6.6, 0.0]);
                s.m("boards").picture([[-4.0, 2.5, 0.01], [4.0, 2.5, 0.01], [4.0, 6.5, 0.01], [-4.0, 6.5, 0.01]], signs::board(k));
            }));
            a.solid = vec![([-2.5, 0.0, -0.32], [-2.3, 6.0, -0.12]), ([2.3, 0.0, -0.32], [2.5, 6.0, -0.12])];
            a.until = 0.0;
            a
        }
        _ => return None,
    })
}

/// A sign plate with its picture in front and a grey back.
fn plate(s: &mut S, lo: [f32; 2], hi: [f32; 2], z: f32, uv: [f32; 4]) {
    s.m("signs").picture([[lo[0], lo[1], z], [hi[0], lo[1], z], [hi[0], hi[1], z], [lo[0], hi[1], z]], uv);
    // the back wears the same outline
    s.m("signs_back").picture([[hi[0], lo[1], z - 0.012], [lo[0], lo[1], z - 0.012], [lo[0], hi[1], z - 0.012], [hi[0], hi[1], z - 0.012]], [uv[2], uv[1], uv[0], uv[3]]);
}

/// A square lattice mast from a to b.
fn lattice(s: &mut S, a: V3, b: V3, w: f32) {
    let up = (b[1] - a[1]).abs() > (b[0] - a[0]).abs();
    let (h, r) = (w / 2.0, 0.035);
    let off = |i: usize| -> V3 { let (p, q) = ([-h, h, h, -h][i], [-h, -h, h, h][i]); if up { [p, 0.0, q] } else { [0.0, p, q] } };
    if s.d == 2 {
        let (lo, hi) = if up { ([a[0] - h, a[1], a[2] - h], [a[0] + h, b[1], a[2] + h]) } else { ([a[0], a[1] - h, a[2] - h], [b[0], a[1] + h, a[2] + h]) };
        s.block("steel", lo, hi);
        return;
    }
    for i in 0..4 {
        s.tube("steel", v::add(a, off(i)), v::add(b, off(i)), r);
    }
    let n = (v::dist(a, b) / w).round().max(1.0) as usize;
    if s.d == 0 {
        for k in 0..n {
            let (p, q) = (v::lerp3(a, b, k as f32 / n as f32), v::lerp3(a, b, (k + 1) as f32 / n as f32));
            for i in 0..4 {
                let j = (i + 1) % 4;
                let (x, y) = if k % 2 == 0 { (i, j) } else { (j, i) };
                s.m("steel").tube(&[(v::add(p, off(x)), 0.018), (v::add(q, off(y)), 0.018)], 5, 1.0, false);
            }
        }
    }
}

/// The two slopes of a gable roof (ridge along z) with their undersides.
fn gable(s: &mut S, mat: &'static str, hw: f32, hd: f32, h: f32, ridge: f32, over: f32) {
    let k = (ridge - h) / hw;
    let (xe, ye) = (hw + over, h - over * k);
    let z = hd + over;
    let t = 0.12;
    for sg in [1.0f32, -1.0] {
        let e = |zz: f32, y: f32| [sg * xe, ye + y, zz];
        let r = |zz: f32, y: f32| [0.0, ridge + y, zz];
        // the picture's v runs down the slope: a wall-like face
        let mut top = vec![e(z, t), e(-z, t), r(-z, t), r(z, t)];
        let mut low = vec![e(-z, 0.0), e(z, 0.0), r(z, 0.0), r(-z, 0.0)];
        let mut edge = vec![e(z, 0.0), e(-z, 0.0), e(-z, t), e(z, t)];
        if sg < 0.0 {
            for f in [&mut top, &mut low, &mut edge] { f.reverse(); }
        }
        roof_face(s, mat, &top);
        s.face("wood", &low);
        s.face("wood", &edge);
        for zz in [z, -z] {
            let mut c = vec![e(zz, 0.0), e(zz, t), r(zz, t), r(zz, 0.0)];
            if (sg > 0.0) != (zz > 0.0) { c.reverse(); }
            s.face("wood", &c);
        }
    }
}

/// A slope with its picture straight down it.
fn roof_face(s: &mut S, mat: &'static str, c: &[V3]) {
    let t = tile(mat);
    let n = v::norm(v::cross(v::sub(c[1], c[0]), v::sub(c[2], c[0])));
    let u = v::norm(v::cross([0.0, 1.0, 0.0], n));
    let w = v::cross(n, u);
    let b = s.m(mat);
    let i: Vec<u32> = c.iter().map(|p| b.vert(*p, n, [v::dot(*p, u) / t, -v::dot(*p, w) / t])).collect();
    for k in 1..i.len() - 1 {
        b.tri(i[0], i[k], i[k + 1]);
    }
}

/// Walls of `floors` storeys from the 3 m cells of the house front picture:
/// `pick(floor, bay, side)` = cell (0 window, 1 shutters, 2 door, 3 shop).
fn walls(s: &mut S, mat: &'static str, hw: f32, hd: f32, floors: usize, pick: &dyn Fn(usize, usize, usize) -> usize) {
    for side in 0..4 {
        let l = if side % 2 == 0 { hw } else { hd };
        let n = (2.0 * l / 3.0).round().max(1.0) as usize;
        let bay = 2.0 * l / n as f32;
        let at = |x: f32, y: f32| -> V3 {
            match side { 0 => [x, y, hd], 1 => [hw, y, -x], 2 => [-x, y, -hd], _ => [-hw, y, x] }
        };
        for f in 0..floors {
            for k in 0..n {
                let (x0, x1) = (-l + bay * k as f32, -l + bay * (k + 1) as f32);
                let (y0, y1) = (3.0 * f as f32, 3.0 * (f + 1) as f32);
                let c = pick(f, k, side);
                let (u, w) = ((c % 2) as f32 * 0.5, (c / 2) as f32 * 0.5);
                s.m(mat).picture([at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)], [u + 0.001, w + 0.001, u + 0.499, w + 0.499]);
            }
        }
        // the foot in the ground
        s.face("concrete", &[at(-l, -0.6), at(l, -0.6), at(l, 0.0), at(-l, 0.0)]);
    }
}

fn house(s: &mut S, w: f32, d: f32, floors: usize, wall: &'static str, roof: &'static str, seed: u32) {
    let (hw, hd) = (w / 2.0, d / 2.0);
    let h = floors as f32 * 3.0;
    let mid = (w / 3.0) as usize / 2;
    walls(s, wall, hw, hd, floors, &|f, k, side| if f == 0 && side == 0 && k == mid { 2 } else if (k + f + side + seed as usize) % 3 == 0 { 0 } else { 1 });
    // the roof's ridge runs along the front: turn a gable made along z
    let mut g = S::new(s.d);
    let ridge = h + hd * 0.78;
    gable(&mut g, roof, hd, hw, h, ridge, 0.5);
    for (m, b) in &g.p {
        s.m(m).add(b, |p| [p[2], p[1], -p[0]], |n| [n[2], n[1], -n[0]]);
    }
    let plain = match wall { "facade_cream" => "plaster_cream", "facade_ochre" => "plaster_ochre", _ => "plaster_white" };
    s.face(plain, &[[hw, h, hd], [hw, h, -hd], [hw, ridge, 0.0]]);
    s.face(plain, &[[-hw, h, -hd], [-hw, h, hd], [-hw, ridge, 0.0]]);
    let cx = hw * 0.45;
    s.block("brick", [cx - 0.35, ridge - 1.6, -hd * 0.35 - 0.3], [cx + 0.35, ridge + 0.75, -hd * 0.35 + 0.3]);
    s.block("concrete", [cx - 0.42, ridge + 0.75, -hd * 0.35 - 0.37], [cx + 0.42, ridge + 0.85, -hd * 0.35 + 0.37]);
    // the step and a small roof over the door
    let dx = -hw + 3.0 * (mid as f32 + 0.5);
    s.block("concrete", [dx - 0.9, -0.3, hd], [dx + 0.9, 0.14, hd + 1.1]);
    if s.d < 2 {
        s.block("wood_dark", [dx - 0.95, 2.45, hd], [dx + 0.95, 2.53, hd + 1.0]);
    }
}

/// A lump of stone.
fn rock(r: f32, seed: u32, detail: usize) -> Buf {
    // an octahedron divided `detail` times
    let mut p: Vec<V3> = vec![[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];
    let mut t: Vec<[usize; 3]> = vec![[2, 4, 0], [2, 0, 5], [2, 5, 1], [2, 1, 4], [3, 0, 4], [3, 5, 0], [3, 1, 5], [3, 4, 1]];
    for _ in 0..=detail {
        let mut mid: rustc_hash::FxHashMap<(usize, usize), usize> = Default::default();
        let mut n = Vec::with_capacity(t.len() * 4);
        for f in &t {
            let m = [(f[0], f[1]), (f[1], f[2]), (f[2], f[0])].map(|(a, b)| *mid.entry((a.min(b), a.max(b))).or_insert_with(|| {
                p.push(v::norm(v::add(p[a], p[b])));
                p.len() - 1
            }));
            n.extend([[f[0], m[0], m[2]], [m[0], f[1], m[1]], [m[2], m[1], f[2]], m]);
        }
        t = n;
    }
    let mut g = Rng::new(seed as u64);
    // flat faces: cut by random planes, then roughened
    let cuts: Vec<(V3, f32)> = (0..13).map(|_| (v::norm([g.range(-1.0, 1.0), g.range(-0.6, 1.0), g.range(-1.0, 1.0)]), g.range(0.55, 0.85))).collect();
    let shape = |d: V3| -> V3 {
        let mut k = 1.0f32;
        for (n, c) in &cuts {
            let q = v::dot(d, *n);
            if q * k > *c {
                k = c / q;
            }
        }
        let f = |a: f32, b: f32, o: u32| v::fbm(a * 2.3 + 7.0, b * 2.3 + 3.0, 3, seed + o);
        k *= 1.0 + 0.10 * f(d[0] + d[1], d[2], 1) + 0.06 * f(d[2] - d[1], d[0], 2);
        [d[0] * k * r * 1.15, (d[1] * k * 0.8 + 0.28) * r, d[2] * k * r]
    };
    let mut b = Buf::default();
    for f in &t {
        let q = f.map(|i| shape(p[i]));
        let n = v::norm(v::cross(v::sub(q[1], q[0]), v::sub(q[2], q[0])));
        // the picture on the axis the face looks along
        let ax = if n[1].abs() > 0.6 { 1 } else if n[0].abs() > n[2].abs() { 0 } else { 2 };
        let i = q.map(|c| b.vert(c, n, match ax { 1 => [c[0] / 3.0, c[2] / 3.0], 0 => [c[2] / 3.0, -c[1] / 3.0], _ => [c[0] / 3.0, -c[1] / 3.0] }));
        b.tri(i[0], i[1], i[2]);
    }
    b.smooth(38.0);
    b
}

/// What a plant looks like.
struct Grow {
    height: f32,
    /// where the crown starts and its widest radius
    crown: f32,
    radius: f32,
    trunk: f32,
    /// 0 ball, 1 cone, 2 column, 3 umbrella
    shape: u32,
    cards: usize,
    size: f32,
    leaf: &'static str,
    tone: [u8; 3],
}

fn plant(id: &str, name: &str) -> Asset {
    let g = match id {
        "tree_oak" => Grow { height: 13.0, crown: 2.6, radius: 5.6, trunk: 0.36, shape: 0, cards: 330, size: 2.3, leaf: "leaves_oak", tone: [74, 92, 44] },
        "tree_beech" => Grow { height: 17.0, crown: 3.2, radius: 5.0, trunk: 0.34, shape: 0, cards: 340, size: 2.3, leaf: "leaves_broad", tone: [82, 108, 46] },
        "tree_poplar" => Grow { height: 19.0, crown: 1.6, radius: 1.9, trunk: 0.24, shape: 2, cards: 210, size: 1.8, leaf: "leaves_broad", tone: [80, 104, 48] },
        "tree_small" => Grow { height: 6.0, crown: 1.7, radius: 2.3, trunk: 0.11, shape: 0, cards: 120, size: 1.4, leaf: "leaves_broad", tone: [88, 112, 50] },
        "tree_pine" => Grow { height: 16.0, crown: 7.5, radius: 4.2, trunk: 0.28, shape: 3, cards: 190, size: 2.2, leaf: "leaves_needle", tone: [60, 84, 50] },
        "tree_spruce" => Grow { height: 19.0, crown: 1.0, radius: 3.4, trunk: 0.26, shape: 1, cards: 330, size: 2.1, leaf: "leaves_needle", tone: [48, 72, 46] },
        "bush" => Grow { height: 1.4, crown: 0.0, radius: 0.95, trunk: 0.0, shape: 0, cards: 34, size: 0.95, leaf: "leaves_bush", tone: [82, 104, 54] },
        "bush_big" => Grow { height: 3.0, crown: 0.0, radius: 1.9, trunk: 0.0, shape: 0, cards: 70, size: 1.45, leaf: "leaves_bush", tone: [76, 98, 50] },
        _ => Grow { height: 1.5, crown: 0.0, radius: 0.5, trunk: 0.0, shape: 9, cards: 64, size: 0.85, leaf: "leaves_bush", tone: [70, 94, 48] },
    };
    let seed = crate::ids::fnv1a64(id);
    // half width of the crown at a height (0 its foot, 1 the top)
    let wide = |t: f32| -> f32 {
        match g.shape {
            1 => (1.0 - t).powf(0.85) * 0.97 + 0.03,
            2 => ((t * 3.14159).sin()).max(0.0).powf(0.45) * (1.0 - 0.35 * t),
            3 => (1.0 - ((t - 0.45) / 0.58).powi(2)).max(0.02).sqrt(),
            _ => (1.0 - ((t - 0.42) / 0.6).powi(2)).max(0.02).sqrt(),
        }
    };
    let ch = g.height - g.crown;
    let mid = [0.0, g.crown + ch * 0.42, 0.0];
    // the leaf twigs: where they start, their direction
    let mut r = Rng::new(seed);
    let mut twigs: Vec<(V3, V3, f32)> = Vec::new();
    for k in 0..g.cards {
        if g.shape == 9 {
            // a hedge: a row along z
            let z = r.range(-1.0, 1.0);
            let y = r.range(0.1, g.height - 0.35);
            let a = r.range(0.0, std::f32::consts::TAU);
            let p = [a.cos() * 0.22, y, z];
            twigs.push((p, v::norm([a.cos(), 0.7, a.sin() * 0.3]), g.size * r.range(0.8, 1.15)));
            continue;
        }
        // even over the crown: turned by an angle that never repeats, more where it is wide
        let mut t = r.f();
        for _ in 0..4 {
            if r.f() < wide(t) { break; }
            t = r.f();
        }
        let a = k as f32 * 2.399963 + r.range(-0.3, 0.3);
        // most near the skin, some inside
        let d = wide(t) * g.radius * if r.f() < 0.72 { r.range(0.72, 1.0) } else { r.range(0.25, 0.72) };
        let lump = 1.0 + 0.16 * v::noise(a.cos() * 1.7 + 5.0, a.sin() * 1.7 + t * 4.0, seed as u32);
        let out = [a.cos(), 0.0, a.sin()];
        let p = [out[0] * d * lump, g.crown + t * ch * 0.94, out[2] * d * lump];
        let droop = match g.shape { 1 => -0.25, 2 => 1.6, 3 => 0.35, _ => 0.35 + 0.5 * t };
        let dir = v::norm([out[0] + r.range(-0.4, 0.4), droop + r.range(-0.25, 0.25), out[2] + r.range(-0.4, 0.4)]);
        // small at the very top of a cone
        let s = g.size * r.range(0.8, 1.2) * if g.shape == 1 { 0.45 + 0.65 * (1.0 - t) } else { 1.0 };
        twigs.push((p, dir, s));
    }
    let lv = |d: usize| -> Parts {
        let mut p = Parts::new();
        let mut rr = Rng::new(seed ^ 77);
        if g.trunk > 0.0 {
            let sides = [9, 6, 4][d];
            let b = p.entry("bark").or_default();
            let lean = rr.range(-0.03, 0.03);
            let top = if g.shape == 0 { g.crown + ch * 0.55 } else { g.height * 0.94 };
            let n = [7, 4, 2][d];
            let line: Vec<(V3, f32)> = (0..=n).map(|k| {
                let t = k as f32 / n as f32;
                let y = t * top;
                let foot = if k == 0 { 1.55 } else { 1.0 };
                ([lean * y + 0.12 * g.trunk * (t * 9.0).sin(), if k == 0 { -0.25 } else { y }, -lean * y * 0.6], g.trunk * foot * (1.0 - 0.85 * t))
            }).collect();
            b.tube(&line, sides, 1.0, false);
            if d < 2 {
                // branches out to some of the twigs
                let every = [6, 14][d];
                for (k, (q, _, _)) in twigs.iter().enumerate() {
                    if k % every != 0 {
                        continue;
                    }
                    let y0 = match g.shape { 1 | 2 => q[1] - v::flat(*q, [0.0; 3]) * if g.shape == 1 { -0.1 } else { 1.8 }, _ => (g.crown * 0.8 + (q[1] - g.crown) * 0.45).min(top * 0.97) }.clamp(g.crown * 0.6, top * 0.98);
                    let t = y0 / top;
                    let a = [lean * y0, y0, -lean * y0 * 0.6];
                    let w = (g.trunk * (1.0 - 0.85 * t) * 0.42).clamp(0.02, 0.16);
                    let m = v::add(v::lerp3(a, *q, 0.55), [0.0, 0.05 * v::dist(a, *q), 0.0]);
                    b.tube(&[(a, w), (m, w * 0.6), (*q, w * 0.22)], [5, 4][d], 1.0, false);
                }
            }
        }
        let b = p.entry(g.leaf).or_default();
        let (every, grow) = [(1usize, 1.0f32), (3, 1.65), (11, 2.9)][d];
        for (k, (q, dir, s)) in twigs.iter().enumerate() {
            if k % every != 0 {
                continue;
            }
            let s = s * grow;
            let from = v::mad(*q, *dir, -0.45 * s);
            let side0 = v::norm(v::cross(*dir, if dir[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
            let spin = rr.range(0.0, 3.14);
            let up0 = v::cross(side0, *dir);
            for c in 0..if d == 0 { 2 } else { 1 } {
                let a = spin + c as f32 * 1.4;
                let side = v::add(v::mul(side0, a.cos()), v::mul(up0, a.sin()));
                let e = v::mad(from, *dir, s);
                let h = v::mul(side, s * 0.5);
                let corners = [v::sub(from, h), v::add(from, h), v::add(e, h), v::sub(e, h)];
                // shaded as part of the round crown, not as a flat card
                let base = b.pos.len() as u32;
                let uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
                for (p, t) in corners.iter().zip(uv) {
                    let o = v::norm(v::sub(*p, mid));
                    let n = v::norm([o[0], o[1] * 0.8 + 0.45, o[2]]);
                    b.vert(*p, n, t);
                }
                b.tri(base, base + 1, base + 2);
                b.tri(base, base + 2, base + 3);
            }
        }
        p
    };
    let mut a = Asset {
        id: id.into(), name: name.into(), group: "Plants", levels: vec![(0.0, lv(0)), (NEAR * 0.8, lv(1)), (FAR * 0.8, lv(2))], hits: g.trunk > 0.15, upright: true, plant: true,
        until: if g.height > 5.0 { 1600.0 } else { 350.0 }, ..Default::default()
    };
    if g.trunk > 0.0 {
        let t = g.trunk * 1.1;
        a.solid = vec![([-t, 0.0, -t], [t, g.crown.max(3.0), t])];
    }
    if g.shape == 9 {
        a.step = 2.0;
    }
    // the editor's form: a trunk and a lump of green
    let mut trunk = Buf::default();
    if g.trunk > 0.0 {
        trunk.tube(&[([0.0, 0.0, 0.0], g.trunk), ([0.0, g.crown + ch * 0.3, 0.0], g.trunk * 0.6)], 6, 1.0, false);
    }
    let mut crown = Buf::default();
    if g.shape == 9 {
        crown.block([-0.45, 0.0, -1.0], [0.45, g.height, 1.0], 1.0);
    } else {
        let line: Vec<(V3, f32)> = (0..=6).map(|k| { let t = k as f32 / 6.0; ([0.0, g.crown + t * ch, 0.0], (wide(t) * g.radius).max(0.05)) }).collect();
        crown.tube(&line, 9, 1.0, true);
    }
    a.preview = Some(vec![([84, 70, 54], trunk), (g.tone, crown)]);
    a
}

/// Size of the box round an asset and its corners.
pub fn bounds(a: &Asset) -> (V3, V3) {
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for b in a.levels.first().map(|l| l.1.values().collect::<Vec<_>>()).unwrap_or_default() {
        let (l, h) = b.bounds();
        for k in 0..3 {
            lo[k] = lo[k].min(l[k]);
            hi[k] = hi[k].max(h[k]);
        }
    }
    if lo[0].is_finite() { (lo, hi) } else { ([0.0; 3], [0.0; 3]) }
}

/// The library for the editor.
///
/// `mesh`: `pos` x y z per corner (metres), `idx` three corners per
/// triangle, `col` one sRGB colour per triangle.
pub fn json() -> Value {
    let assets: Vec<Value> = list().iter().filter_map(|(id, name, group)| {
        let a = make(id)?;
        let (lo, hi) = bounds(&a);
        let (mut pos, mut idx, mut col): (Vec<f64>, Vec<u32>, Vec<u8>) = Default::default();
        let mut add = |c: [u8; 3], b: &Buf| {
            let base = (pos.len() / 3) as u32;
            pos.extend(b.pos.iter().flatten().map(|x| (*x as f64 * 1000.0).round() / 1000.0));
            idx.extend(b.idx.iter().map(|i| i + base));
            col.extend((0..b.tris()).flat_map(|_| c));
        };
        match &a.preview {
            Some(p) => p.iter().for_each(|(c, b)| add(*c, b)),
            None => {
                // the level that stays light enough to draw many of
                let l = a.levels.iter().find(|l| l.1.values().map(|b| b.tris()).sum::<usize>() < 900).or(a.levels.last())?;
                for (m, b) in &l.1 {
                    add(super::mats::preview(m), b);
                }
            }
        }
        let cm = |p: V3| p.map(|x| (x as f64 * 100.0).round() / 100.0);
        let (size, min, max) = (cm(v::sub(hi, lo)), cm(lo), cm(hi));
        let mut v = json!({
            "id": id, "name": name, "group": group, "size": size, "min": min, "max": max,
            "solid": a.hits, "upright": a.upright, "mesh": {"pos": pos, "idx": idx, "col": col},
        });
        if a.step > 0.0 {
            v["spacing"] = json!(a.step);
        }
        if a.chain {
            v["chain"] = json!(true);
        }
        if !a.lamps.is_empty() {
            v["light"] = json!(true);
        }
        Some(v)
    }).collect();
    json!({
        "format": "acecm-map-library", "version": 1,
        "about": "Shapes stand on y = 0, front to +z. The pieces of a chain are `spacing` long and join up along z, their front to +x: put in a row they face the left of the way the row is drawn. Other things in a row turn their front (+z) to that side.",
        "assets": assets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_asset_is_sound() {
        for (id, ..) in list() {
            let a = make(&id).unwrap_or_else(|| panic!("{id}"));
            assert!(!a.levels.is_empty(), "{id}");
            let mut last = usize::MAX;
            for (_, l) in &a.levels {
                let n: usize = l.values().map(|b| b.tris()).sum();
                assert!(n > 0 && n < last, "{id}: {n} after {last}");
                last = n;
                for (m, b) in l {
                    assert!(super::super::mats::known(m), "{id}: material {m}");
                    assert!(b.idx.iter().all(|&i| (i as usize) < b.pos.len()));
                    assert!(b.pos.iter().flatten().chain(b.uv.iter().flatten()).all(|x| x.is_finite()), "{id} {m}");
                    if a.plant {
                        continue;
                    }
                    // every face looks the way its normals say
                    for t in b.idx.chunks_exact(3) {
                        let p = [0, 1, 2].map(|k| b.pos[t[k] as usize]);
                        let n = v::cross(v::sub(p[1], p[0]), v::sub(p[2], p[0]));
                        if v::len(n) > 1e-6 {
                            assert!(v::dot(v::norm(n), b.nrm[t[0] as usize]) > 0.0, "{id} {m} {p:?} {:?}", b.nrm[t[0] as usize]);
                        }
                    }
                }
            }
            let (lo, hi) = bounds(&a);
            assert!(hi[1] > 0.04 && lo[1] > -1.6 && hi[1] < 45.0, "{id} {lo:?} {hi:?}");
        }
    }

    #[test]
    fn library_file() {
        let j = json();
        let a = j["assets"].as_array().unwrap();
        assert_eq!(a.len(), list().len());
        for x in a {
            let m = &x["mesh"];
            assert_eq!(m["idx"].as_array().unwrap().len(), m["col"].as_array().unwrap().len(), "{}", x["id"]);
        }
        let ids: std::collections::BTreeSet<&str> = a.iter().map(|x| x["id"].as_str().unwrap()).collect();
        assert_eq!(ids.len(), a.len());
    }
}
