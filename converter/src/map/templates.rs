//! New projects to start from (`aceconv map new`): an empty meadow, a small
//! circuit, a mountain road, a drift lot, a city block, an island; or one
//! based on an installed track.

use anyhow::{bail, Context, Result};
use serde_json::json;
use std::path::Path;

use super::planting::{Planter, Street};
use super::project::{Base, Ground, Junction, Lanes, Layout, Node, Object, Place, Project, Road, TerrainDef};
use super::roads;
use super::v::{self, fbm, smooth, V3};

/// (id, name, what it is)
pub const LIST: [(&str, &str, &str); 6] = [
    ("empty", "Empty meadow", "2 km of rolling grass, nothing on it"),
    ("small_circuit", "Small circuit", "a 2.5 km race track with pits"),
    ("touge", "Mountain road", "a road climbing a mountain in hairpins"),
    ("drift_lot", "Drift lot", "a big paved lot with cones and walls"),
    ("city_block", "City block", "streets, houses and lamps"),
    ("island", "Island", "a coast road round a small island"),
];

fn ground(n: usize, cell: f32, f: impl Fn(f32, f32) -> (f32, u8)) -> Ground {
    let half = (n - 1) as f32 * cell / 2.0;
    let mut g = Ground { nx: n, nz: n, cell, x0: -half, z0: -half, h: Vec::with_capacity(n * n), paint: Vec::with_capacity(n * n), water: None };
    for j in 0..n {
        for i in 0..n {
            let (h, p) = f(i as f32 * cell - half, j as f32 * cell - half);
            g.h.push(h);
            g.paint.push(p);
        }
    }
    g
}

struct Make {
    p: Project,
    g: Ground,
}

impl Make {
    fn put(&mut self, kind: &str, x: f32, z: f32, yaw: f32, more: serde_json::Value) {
        let mut o = Object { id: format!("o{}", self.p.objects.len() + 1), kind: kind.into(), pos: [x, self.g.height(x, z), z], yaw, ..Default::default() };
        if let serde_json::Value::Object(m) = more {
            o.more = m;
        }
        self.p.objects.push(o);
    }
    fn prop(&mut self, asset: &str, x: f32, z: f32, yaw: f32) {
        self.put("prop", x, z, yaw, json!({"asset": asset}));
    }
    fn on(&self, l: &[[f32; 2]]) -> Vec<V3> {
        l.iter().map(|p| [p[0], self.g.height(p[0], p[1]), p[1]]).collect()
    }
    fn row(&mut self, asset: &str, l: &[[f32; 2]], spacing: Option<f32>) {
        let pts = self.on(l);
        let mut m = json!({"asset": asset, "points": pts});
        if let Some(s) = spacing {
            m["spacing"] = json!(s);
        }
        self.put("line_of_props", l[0][0], l[0][1], 0.0, m);
    }
    fn wood(&mut self, l: &[[f32; 2]], per: f32, assets: &[&str]) {
        let pts = self.on(l);
        let seed = self.p.objects.len();
        self.put("scatter", l[0][0], l[0][1], 0.0, json!({"assets": assets, "points": pts, "per_100m2": per, "seed": seed}));
        for j in 0..self.g.nz {
            for i in 0..self.g.nx {
                let (x, z) = (self.g.x0 + i as f32 * self.g.cell, self.g.z0 + j as f32 * self.g.cell);
                if v::inside(&pts, x, z) {
                    self.g.paint[j * self.g.nx + i] = 8;
                }
            }
        }
    }
    /// A road over the ground, its height smoothed along the way.
    #[allow(clippy::too_many_arguments)]
    fn road(&mut self, id: &str, name: &str, preset: &str, l: &[[f32; 2]], width: f32, closed: bool, passes: usize) -> &mut Road {
        let n = l.len();
        let mut y: Vec<f32> = l.iter().map(|p| self.g.height(p[0], p[1])).collect();
        for _ in 0..passes {
            let o = y.clone();
            for i in 0..n {
                if closed || (i > 0 && i + 1 < n) {
                    y[i] = 0.25 * o[(i + n - 1) % n] + 0.5 * o[i] + 0.25 * o[(i + 1) % n];
                }
            }
        }
        let nodes = l.iter().zip(y).map(|(p, y)| Node { pos: [p[0], y, p[1]], width, ..Default::default() }).collect();
        let race = preset == "race";
        self.p.roads.push(Road {
            id: id.into(), name: name.into(), preset: preset.into(), closed, nodes, surface: "asphalt".into(), markings: preset.into(), edge_left: "grass".into(), edge_right: "grass".into(),
            lanes: Lanes { forward: 1, back: if race { 0 } else { 1 }, speed_kmh: if race { 200.0 } else { 60.0 }, ..Default::default() }, traffic: !race, shape_terrain: Some(if race { 16.0 } else { 10.0 }), ..Default::default()
        });
        self.p.roads.last_mut().unwrap()
    }
}

fn start(template: &str) -> Result<Make> {
    let hills = |x: f32, z: f32, a: f32| a * fbm(x / 330.0 + 3.0, z / 330.0 + 7.0, 4, 11);
    let dry = |x: f32, z: f32| if fbm(x / 140.0, z / 140.0, 3, 77) > 0.2 { 1u8 } else { 0 };
    let place = |c: &str, a: f64, b: f64| Place { country: c.into(), lat: Some(a), lon: Some(b), ..Default::default() };
    let mk = |g: Ground, pl: Place, id: &str, closed: bool, line: Option<&str>| Make { p: Project { place: pl, layout: Layout { id: id.into(), closed, racing_line: line.map(String::from), ..Default::default() }, ..Default::default() }, g };
    Ok(match template {
        "empty" => mk(ground(257, 8.0, |x, z| (hills(x, z, 7.0), dry(x, z))), place("DE", 50.3, 6.9), "main", false, None),
        "small_circuit" => {
            let mut m = mk(ground(177, 8.0, |x, z| (hills(x, z, 8.0), dry(x, z))), place("GB", 52.4, -1.3), "full", true, Some("track"));
            let l = [[-330.0, -300.0], [-150.0, -304.0], [40.0, -304.0], [215.0, -290.0], [330.0, -235.0], [372.0, -130.0], [318.0, -40.0], [205.0, -10.0], [120.0, 40.0], [150.0, 130.0], [255.0, 172.0], [300.0, 262.0],
                [225.0, 338.0], [105.0, 322.0], [30.0, 232.0], [-55.0, 160.0], [-150.0, 190.0], [-232.0, 270.0], [-352.0, 262.0], [-405.0, 160.0], [-360.0, 60.0], [-300.0, -30.0], [-352.0, -120.0], [-432.0, -190.0], [-425.0, -268.0]];
            let r = m.road("track", "Track", "race", &l, 11.5, true, 6);
            for (i, side) in [(3usize, "gravel"), (5, "grass"), (10, "gravel"), (13, "grass")] {
                r.nodes[i].right = Some(json!(side));
            }
            let woods: Vec<Vec<[f32; 2]>> = vec![vec![[-690.0, 330.0], [-300.0, 340.0], [100.0, 410.0], [690.0, 400.0], [690.0, 690.0], [-690.0, 690.0]], vec![[450.0, -690.0], [690.0, -690.0], [690.0, 380.0], [470.0, 380.0]],
                vec![[-690.0, -690.0], [-500.0, -690.0], [-490.0, 320.0], [-690.0, 320.0]], vec![[-140.0, 20.0], [90.0, 60.0], [60.0, 170.0], [-40.0, 110.0], [-150.0, 140.0]]];
            {
                let mut q = Planter::new(&mut m.p, &mut m.g, 7);
                for k in 0..3 {
                    q.building("grandstand", -120.0 + 28.0 * k as f32, -334.0, 0.0, json!({}));
                }
                q.prop("start_gantry", 30.0, -304.0, -90.0);
                for (a, x) in [("board_200", 50.0f32), ("board_150", 100.0), ("board_100", 150.0), ("board_50", 200.0)] {
                    q.prop(a, x, -314.0, -90.0);
                }
                q.row("catch_fence", &[[-30.0, -318.0], [-150.0, -318.0]], None);
                q.row("armco", &[[200.0, -318.0], [-30.0, -318.0]], None);
                q.row("armco", &[[-160.0, -318.0], [-280.0, -318.0]], None);
                q.row("tyre_wall", &[[396.0, -240.0], [352.0, -296.0], [300.0, -322.0]], None);
                q.row("tyre_wall", &[[330.0, 300.0], [344.0, 250.0], [318.0, 196.0]], None);
                q.row("banner", &[[50.0, -317.0], [-6.0, -317.0]], None);
                q.row("fence", &[[-470.0, -330.0], [-470.0, 330.0], [380.0, 420.0], [470.0, 200.0], [470.0, -330.0]], None);
                for (x, z, a) in [(226.0f32, -322.0f32, 0.0f32), (396.0, -120.0, -90.0), (178.0, 172.0, -130.0), (-430.0, 170.0, 90.0), (-268.0, -60.0, -60.0)] {
                    q.prop("marshal_post", x, z, a);
                    q.put("person", x + 2.2, z + 2.0, a, json!({"pose": "marshal"}));
                }
                for (a, x, z, y) in [("billboard_1", 352.0f32, -330.0f32, -40.0f32), ("billboard_3", 92.0, 96.0, 230.0), ("billboard_7", -200.0, 330.0, 180.0)] {
                    q.prop(a, x, z, y);
                }
                for x in [-250.0f32, -170.0, -90.0, -10.0, 70.0] {
                    q.prop("floodlight", x, -345.0, 0.0);
                }
                // the paddock inside the straight
                for j in 0..q.g.nz {
                    for i in 0..q.g.nx {
                        let (x, z) = (q.g.x0 + i as f32 * q.g.cell, q.g.z0 + j as f32 * q.g.cell);
                        if (-190.0..=-30.0).contains(&x) && (-230.0..=-178.0).contains(&z) {
                            let k = j * q.g.nx + i;
                            q.g.paint[k] = 6;
                        }
                    }
                }
                // level, running out over 24 m round it
                let y = q.g.height(-110.0, -204.0);
                for j in 0..q.g.nz {
                    for i in 0..q.g.nx {
                        let (x, z) = (q.g.x0 + i as f32 * q.g.cell, q.g.z0 + j as f32 * q.g.cell);
                        let d = ((-190.0 - x).max(x + 30.0).max(0.0)).hypot((-230.0 - z).max(z + 178.0).max(0.0));
                        let k = j * q.g.nx + i;
                        q.g.h[k] = v::lerp(y, q.g.h[k], v::smooth(0.0, 24.0, d));
                    }
                }
                q.building("warehouse", -170.0, -205.0, 90.0, json!({"ground": "asphalt"}));
                for k in 0..4 {
                    q.prop("tent", -110.0 + 9.0 * k as f32, -205.0, 0.0);
                    q.put("parked_car", -109.0 + 9.0 * k as f32, -196.0, 20.0 * k as f32, json!({"model": (["golf", "bmw_e30", "van", "truck"][k])}));
                }
                q.put("freeroam_place", -80.0, -188.0, 180.0, json!({"name": "Paddock", "type": "parking", "spots": [[-86.0, q.g.height(-86.0, -188.0), -188.0, 180.0], [-82.8, q.g.height(-83.0, -188.0), -188.0, 180.0], [-79.6, q.g.height(-80.0, -188.0), -188.0, 180.0], [-76.4, q.g.height(-76.0, -188.0), -188.0, 180.0]]}));
                q.keep(-100.0, -198.0, 0.0, 130.0, 44.0);
                // people by the stands
                let c: Vec<V3> = [[-140.0f32, -327.0f32], [-40.0, -327.0], [-40.0, -320.5], [-140.0, -320.5]].iter().map(|p| [p[0], q.g.height(p[0], p[1]), p[1]]).collect();
                q.put("crowd", -90.0, -324.0, 0.0, json!({"points": c, "per_100m2": 14.0, "seed": 4, "pose": "stand", "look": [-90.0, 0.0, -304.0]}));
                // a farm in the infield, fields round the track
                q.building("house_c", 20.0, 100.0, 200.0, json!({}));
                q.building("barn", -20.0, 210.0, 100.0, json!({}));
                q.farmland(&[[-480.0, -680.0], [440.0, -680.0], [440.0, -350.0], [-480.0, -350.0]], 8.0, (110.0, 80.0), &woods);
                q.farmland(&[[-290.0, -170.0], [300.0, -170.0], [180.0, -60.0], [90.0, 20.0], [-290.0, 30.0]], 25.0, (90.0, 60.0), &woods);
            }
            m.wood(&woods[3], 0.7, &["tree_oak", "tree_beech", "tree_small", "bush_big"]);
            m.wood(&[[-690.0, 330.0], [-300.0, 340.0], [100.0, 410.0], [690.0, 400.0], [690.0, 690.0], [-690.0, 690.0]], 0.5, &["tree_oak", "tree_beech", "tree_spruce", "bush"]);
            m.wood(&[[450.0, -690.0], [690.0, -690.0], [690.0, 380.0], [470.0, 380.0]], 0.5, &["tree_spruce", "tree_pine", "tree_beech", "bush"]);
            m.wood(&[[-690.0, -690.0], [-500.0, -690.0], [-490.0, 320.0], [-690.0, 320.0]], 0.5, &["tree_beech", "tree_oak", "bush_big"]);
            m
        }
        "touge" => touge(mk),
        "drift_lot" => {
            let lot = |x: f32, z: f32| x.abs() < 130.0 && z.abs() < 90.0;
            let mut m = mk(ground(161, 4.0, |x, z| {
                let k = smooth(95.0, 170.0, (x.abs() - 40.0).max(z.abs()));
                (hills(x, z, 5.0) * k, if lot(x, z) { 6 } else { dry(x, z) })
            }), place("JP", 35.4, 139.4), "lot", false, None);
            m.row("concrete_barrier", &[[132.0, -92.0], [132.0, 92.0], [-132.0, 92.0], [-132.0, -92.0], [100.0, -92.0]], None);
            for (cx, cz) in [(-60.0f32, 0.0f32), (60.0, 0.0)] {
                for k in 0..10 {
                    let a = k as f32 * std::f32::consts::TAU / 10.0;
                    m.prop("cone", cx + 9.0 * a.cos(), cz + 9.0 * a.sin(), 0.0);
                }
            }
            for x in [-90.0f32, 0.0, 90.0] {
                m.prop("floodlight", x, 98.0, 180.0);
                m.prop("floodlight", x, -98.0, 0.0);
            }
            {
                let mut q = Planter::new(&mut m.p, &mut m.g, 3);
                for x in [-24.0f32, 0.0, 24.0] {
                    q.building("bleachers", x, 105.0, 180.0, json!({}));
                }
                let c: Vec<V3> = [[-34.0f32, 95.5f32], [34.0, 95.5], [34.0, 99.0], [-34.0, 99.0]].iter().map(|p| [p[0], q.g.height(p[0], p[1]), p[1]]).collect();
                q.put("crowd", 0.0, 97.0, 180.0, json!({"points": c, "per_100m2": 22.0, "seed": 2, "pose": "stand", "look": [0.0, 0.0, 0.0]}));
                // walls to drift along, tyres at the ends
                q.row("concrete_wall", &[[-20.0, 52.0], [28.0, 52.0]], None);
                q.row("tyre_wall", &[[34.0, 50.0], [34.0, 40.0]], None);
                q.row("concrete_wall", &[[20.0, -52.0], [-34.0, -48.0]], None);
                for (x, z) in [(-100.0f32, 30.0f32), (-104.0, 10.0), (-100.0, -10.0), (100.0, 30.0), (104.0, 10.0), (100.0, -10.0), (0.0, 26.0), (0.0, -26.0)] {
                    q.prop("cone", x, z, 0.0);
                }
                // the teams
                for k in 0..6 {
                    let x = -40.0 + 16.0 * k as f32;
                    q.prop("tent", x, -84.0, 0.0);
                    q.put("parked_car", x + 5.0, -83.0, 10.0 + 9.0 * k as f32, json!({"model": (["nissan", "bmw_e30", "toyota", "van", "nissan", "bmw"][k])}));
                    q.put("person", x + 2.5, -80.0, 40.0 * k as f32, json!({"pose": "stand"}));
                }
                // the course: an outer line, two rings, clipping boxes, a start box
                q.arc(-60.0, 0.0, 26.0, 0.0, 360.0, "yellow", 0.15, Some([2.0, 1.0]));
                q.arc(60.0, 0.0, 26.0, 0.0, 360.0, "yellow", 0.15, Some([2.0, 1.0]));
                q.arc(-60.0, 0.0, 9.0, 0.0, 360.0, "white", 0.12, None);
                q.arc(60.0, 0.0, 9.0, 0.0, 360.0, "white", 0.12, None);
                q.line(&[[-112.0, -66.0], [-70.0, -66.0]], "white", 0.15, Some([3.0, 3.0]));
                q.line(&[[-112.0, -58.0], [-70.0, -58.0]], "white", 0.15, Some([3.0, 3.0]));
                q.frame(-104.0, -62.0, 90.0, 5.0, 10.0, "white");
                q.line(&[[-98.0, -65.0], [-98.0, -59.0]], "red", 0.4, None);
                for (x, z, a) in [(-60.0f32, 33.0f32, 90.0f32), (60.0, -33.0, 90.0), (0.0, 46.0, 90.0), (6.0, -46.0, 86.0), (94.0, 8.0, 0.0), (-94.0, -6.0, 0.0)] {
                    q.frame(x, z, a, 4.0, 14.0, "red");
                }
                // where they slid: pairs of tyre marks
                let mut r = v::Rng::new(12);
                for k in 0..34 {
                    let c = [-60.0f32, 60.0][k % 2];
                    let (rad, a0, len) = (r.range(12.0, 25.0), r.range(0.0, 360.0), r.range(60.0, 260.0));
                    let (cx, cz) = (c + r.range(-3.0, 3.0), r.range(-3.0, 3.0));
                    for w in [0.0f32, 1.45] {
                        q.arc(cx, cz, rad + w, a0, a0 + len, "rubber", 0.24, None);
                    }
                }
                for k in 0..10 {
                    let (z, x0) = (r.range(-40.0, 40.0), -30.0 + 4.0 * k as f32);
                    for w in [0.0f32, 1.45] {
                        let l: Vec<[f32; 2]> = (0..14).map(|i| { let t = i as f32 / 13.0; [x0 - 20.0 + 46.0 * t, z + w + 7.0 * (t * 5.0 + k as f32).sin()] }).collect();
                        q.line(&l, "rubber", 0.24, None);
                    }
                }
                // walls of containers and barriers close to the driving
                for (k, (x, z, a)) in [(-122.0f32, 40.0f32, 0.0f32), (-122.0, 47.0, 0.0), (-122.0, 54.0, 0.0), (121.0, -44.0, 0.0), (121.0, -51.0, 0.0), (30.0, 82.0, 90.0), (37.0, 82.0, 90.0), (44.0, 82.0, 90.0)].into_iter().enumerate() {
                    q.prop("container", x, z, a);
                    if k % 2 == 0 {
                        // (one on top)
                        let y = q.g.height(x, z) + 2.6;
                        q.put("prop", x, z, a + 3.0, json!({"asset": "container", "float": true}));
                        let o = q.p.objects.last_mut().unwrap();
                        o.pos[1] = y;
                    }
                }
                q.row("plastic_barrier", &[[-20.0, 24.0], [20.0, 24.0]], None);
                q.row("tyre_wall", &[[90.0, 60.0], [90.0, 74.0]], None);
                q.row("tyre_wall", &[[-90.0, -30.0], [-90.0, -42.0]], None);
                // the industry round it
                q.building("warehouse", -165.0, 30.0, 90.0, json!({"ground": "asphalt"}));
                q.building("warehouse", -165.0, -30.0, 90.0, json!({"ground": "asphalt"}));
                q.building("warehouse", 172.0, 0.0, -90.0, json!({"ground": "asphalt"}));
                for (x, z, a) in [(150.0f32, 60.0f32, 90.0f32), (150.0, 63.0, 90.0), (152.0, 72.0, 60.0), (-60.0, 128.0, 4.0), (-52.0, 129.0, -8.0), (60.0, -112.0, 0.0), (68.0, -112.0, 0.0)] {
                    q.prop("container", x, z, a);
                }
                for (a, x, z, y) in [("billboard_3", -100.0f32, 112.0f32, 180.0f32), ("billboard_5", 90.0, 112.0, 180.0), ("billboard_8", 100.0, -112.0, 0.0)] {
                    q.prop(a, x, z, y);
                }
                q.row("fence", &[[-200.0, -140.0], [-200.0, 140.0], [205.0, 140.0], [205.0, -140.0], [-120.0, -140.0]], None);
                q.row("power_pole", &[[-300.0, 160.0], [300.0, 168.0]], Some(42.0));
                q.farmland(&[[-318.0, 180.0], [318.0, 180.0], [318.0, 318.0], [-318.0, 318.0]], 5.0, (90.0, 56.0), &[]);
            }
            m.wood(&[[-318.0, -318.0], [318.0, -318.0], [318.0, -170.0], [-318.0, -160.0]], 0.7, &["tree_beech", "tree_oak", "tree_pine", "bush_big"]);
            for k in 0..6 {
                m.put("pit_spot", -118.0 + 5.0 * k as f32, -78.0, 0.0, json!({"order": k}));
            }
            m.put("freeroam_place", -100.0, -78.0, 0.0, json!({"name": "Lot", "type": "parking"}));
            m
        }
        "city_block" => {
            let mut m = mk(ground(161, 6.0, |x, z| (hills(x, z, 2.0) * smooth(260.0, 420.0, x.abs().max(z.abs())), {
                // paved along the streets, green in the yards and the park
                let near = [-180.0f32, 0.0, 180.0].iter().map(|s| (x - s).abs().min((z - s).abs())).fold(1e6, f32::min);
                let park = x > -165.0 && x < -15.0 && z > 15.0 && z < 165.0;
                // the square by the roundabout, the car park, yards of tarmac behind the houses
                let square = x > -52.0 && x < -10.0 && z > 10.0 && z < 52.0;
                let cars = (x - 90.0).abs() < 46.0 && (z + 74.0).abs() < 34.0;
                if cars { 6 } else if x.abs().max(z.abs()) < 206.0 && (square || near < if park { 13.0 } else { 26.0 }) { 7 } else { dry(x, z) }
            })), place("US", 40.7, -74.0), "city", false, None);
            let (a, b) = (180.0f32, 0.0f32);
            let xs = [-a, b, a];
            for (i, &x) in xs.iter().enumerate() {
                for k in 0..2 {
                    let (z0, z1) = (xs[k], xs[k + 1]);
                    m.road(&format!("ns{i}{k}"), "Street", "two_lane", &[[x, z0], [x, (z0 + z1) / 2.0], [x, z1]], 9.0, false, 0);
                    m.road(&format!("ew{i}{k}"), "Street", "two_lane", &[[z0, x], [(z0 + z1) / 2.0, x], [z1, x]], 9.0, false, 0);
                }
            }
            for r in &mut m.p.roads {
                r.edge_left = "concrete".into();
                r.edge_right = "concrete".into();
                r.lanes.speed_kmh = 50.0;
                r.extra.insert("parking".into(), json!(true));
            }
            for (i, &x) in xs.iter().enumerate() {
                for (k, &z) in xs.iter().enumerate() {
                    let mut ends: Vec<(String, String)> = Vec::new();
                    if k > 0 { ends.push((format!("ns{i}{}", k - 1), "end".into())); }
                    if k < 2 { ends.push((format!("ns{i}{k}"), "start".into())); }
                    if i > 0 { ends.push((format!("ew{k}{}", i - 1), "end".into())); }
                    if i < 2 { ends.push((format!("ew{k}{i}"), "start".into())); }
                    let kind = if (i, k) == (1, 1) { "roundabout" } else if i == 1 || k == 1 { "lights" } else { "stop" };
                    let mut j = Junction { id: format!("j{i}{k}"), pos: [x, 0.0, z], ends, kind: kind.into(), ..Default::default() };
                    if kind == "roundabout" {
                        j.extra.insert("radius".into(), json!(17));
                    }
                    m.p.junctions.push(j);
                }
            }
            city(&mut m);
            m
        }
        "island" => {
            // land that falls to a flat sandy shore
            let r = |x: f32, z: f32| (x * x + z * z).sqrt() + 60.0 * fbm(x / 240.0, z / 240.0, 3, 61);
            let mut m = mk(ground(193, 8.0, |x, z| {
                let d = r(x, z);
                (3.0 + 42.0 * smooth(470.0, 60.0, d) * (1.0 + 0.5 * fbm(x / 150.0, z / 150.0, 4, 62)) - 5.0 * smooth(520.0, 640.0, d), if d > 500.0 { 4 } else { dry(x, z) })
            }), place("ES", 28.1, -15.5), "coast", true, Some("coast"));
            let l: Vec<[f32; 2]> = (0..22).map(|k| {
                let a = k as f32 / 22.0 * std::f32::consts::TAU;
                let d = 420.0 + 45.0 * (3.0 * a + 0.6).sin() + 25.0 * (5.0 * a).cos();
                [d * a.sin(), d * a.cos()]
            }).collect();
            m.road("coast", "Coast road", "two_lane", &l, 7.5, true, 4);
            let long = roads::build(&m.p).roads[0].length;
            {
                let mut q = Planter::new(&mut m.p, &mut m.g, 23);
                let houses = ["house_a", "house_d", "house_b", "house_f", "house_h", "house_i", "house_e", "bakery"];
                // a fishing village in the north, some houses in the south
                q.street(&Street { road: "coast", from: 30.0, to: 420.0, houses: &houses, setback: (3.4, 7.0), gap: (0.5, 8.0), sides: (true, true), gardens: true, joined: false });
                q.street(&Street { road: "coast", from: long * 0.5, to: long * 0.5 + 220.0, houses: &houses, setback: (4.0, 9.0), gap: (4.0, 26.0), sides: (true, true), gardens: true, joined: false });
                q.along("coast", "lamp", 30.0, 420.0, 34.0, 1.6, true, true);
                q.building("lighthouse", 30.0, 505.0, 0.0, json!({}));
                q.building("church", 60.0, 330.0, 20.0, json!({}));
                let mut r = v::Rng::new(9);
                for k in 0..60 {
                    let a = k as f32 * 6.0 + r.range(-2.0, 2.0);
                    let f = v::heading(a);
                    let d = r.range(500.0, 560.0);
                    let id = ["rock_big", "boulder", "rock_small"][r.below(3)];
                    q.prop(id, f[0] * d, f[2] * d, a * 7.0);
                }
                q.farmland(&[[-330.0, -330.0], [330.0, -330.0], [330.0, 330.0], [-330.0, 330.0]], 33.0, (74.0, 50.0), &[vec![[-190.0, -190.0], [190.0, -190.0], [210.0, 190.0], [-210.0, 190.0]]]);
            }
            m.wood(&[[-180.0, -180.0], [180.0, -180.0], [200.0, 180.0], [-200.0, 180.0]], 0.95, &["tree_pine", "tree_pine", "tree_small", "bush", "rock_big"]);
            m.p.extra.insert("sea_level".into(), json!(0.0));
            beach(&mut m);
            m
        }
        t => bail!("there is no template {t:?}: use {}", LIST.iter().map(|x| x.0).collect::<Vec<_>>().join(", ")),
    })
}

/// The island's first start: a car park on the sand, the sea before it, with
/// a lane down from the coast road.
fn beach(m: &mut Make) {
    let r = roads::build(&m.p).roads[0].at(470.0);
    let sg = if r.left[0] * r.pos[0] + r.left[2] * r.pos[2] > 0.0 { 1.0 } else { -1.0 };
    let out = v::mul(r.left, sg);
    let to = |d: f32, u: f32| { let p = v::mad(v::mad(r.pos, out, d), r.fwd, u); [p[0], m.g.height(p[0], p[2]), p[2]] };
    // the water's edge, and a place 24 m before it
    let shore = (10..400).map(|d| d as f32).find(|d| to(*d, 0.0)[1] < 0.15).unwrap_or(120.0);
    let d = (shore - 24.0).max(26.0);
    // looking along the shore a little, not straight out
    let yaw = v::yaw_of(out) + 24.0;
    let c = to(d, 0.0);
    let side = v::left_of(v::heading(yaw));
    let spots: Vec<serde_json::Value> = (0..4).map(|k| { let p = v::mad(c, side, -5.1 + 3.4 * k as f32); json!([p[0], c[1], p[2], yaw]) }).collect();
    let l: Vec<[f32; 2]> = [r.half - 0.5, d * 0.35, d * 0.7, d - 5.0].iter().map(|k| { let p = to(*k, 6.0 * (k / d * 3.1).sin()); [p[0], p[2]] }).collect();
    let people: Vec<(V3, f32)> = [(d + 14.0, -14.0, 20.0), (d + 15.0, -12.8, 200.0), (d + 17.0, 12.0, -10.0), (d + 16.0, 24.0, 90.0), (d + 16.6, 25.2, 250.0), (d + 9.0, 18.0, 10.0)].iter().map(|q: &(f32, f32, f32)| (to(q.0, q.1), v::yaw_of(out) + q.2)).collect();
    let things: Vec<(&str, V3, f32)> = [("bench", d + 8.0, -9.0, 0.0), ("bench", d + 8.0, 13.0, 0.0), ("bin", d + 8.0, 15.0, 0.0), ("boulder", d + 21.0, -30.0, 40.0), ("rock_big", d + 26.0, 34.0, 10.0), ("rock_small", d + 23.0, 29.0, 70.0)].iter().map(|q: &(&str, f32, f32, f32)| (q.0, to(q.1, q.2), v::yaw_of(out) + q.3)).collect();
    let cars: Vec<V3> = [(d - 8.0, -15.0), (d - 7.5, -19.0), (d - 7.0, 14.0)].iter().map(|q: &(f32, f32)| to(q.0, q.1)).collect();
    // no stones on the lane and the car park
    m.p.objects.retain(|o| !o.s("asset").map_or(false, |a| a.starts_with("rock") || a == "boulder") || (v::flat(o.pos, c) > 24.0 && l.iter().all(|q| (q[0] - o.pos[0]).hypot(q[1] - o.pos[2]) > 14.0)));
    m.road("beach", "Beach lane", "lane", &l, 5.0, false, 1).traffic = false;
    m.put("freeroam_place", c[0], c[2], yaw, json!({"name": "Beach", "type": "parking", "ground": "gravel", "spots": spots}));
    for (p, a) in people {
        m.put("person", p[0], p[2], a, json!({"pose": "stand"}));
    }
    for (id, p, a) in things {
        m.prop(id, p[0], p[2], a);
    }
    for (k, p) in cars.into_iter().enumerate() {
        m.put("parked_car", p[0], p[2], yaw + [4.0, 0.0, 176.0][k], json!({"model": (["camper", "fiat", "golf"][k])}));
    }
}

/// The houses, squares and people of the city block.
fn city(m: &mut Make) {
    let mut q = Planter::new(&mut m.p, &mut m.g, 17);
    // the park with its square: north-west of the roundabout; a car park: south-east
    q.keep(-90.0, 90.0, 0.0, 146.0, 146.0);
    q.keep(90.0, -74.0, 0.0, 92.0, 68.0);
    // (its way in from the street)
    q.keep(90.0, -24.0, 0.0, 8.0, 46.0);
    let high = ["tower_block", "house_f", "house_i", "tower_block", "bakery", "house_f"];
    let low = ["house_i", "shop", "house_f", "bakery", "inn", "house_f", "house_e"];
    for (axis, list) in [("ew", &low[..]), ("ns", &high[..])] {
        for i in 0..3 {
            for k in 0..2 {
                // 2.4 m to park, 3 m to walk, then the walls, one house on the other
                q.street(&Street { road: &format!("{axis}{i}{k}"), from: 10.5, to: -10.5, houses: list, setback: (5.3, 5.3), gap: (0.0, 0.0), sides: (true, true), gardens: false, joined: true });
            }
        }
    }
    for i in 0..3 {
        for k in 0..2 {
            for axis in ["ns", "ew"] {
                let r = format!("{axis}{i}{k}");
                // trees in the lane to park in, a lamp every second gap
                q.along(&r, "tree_small", 28.7, -24.0, 37.2, 3.0, true, true);
                q.along(&r, "tree_small", 47.3, -24.0, 37.2, 3.0, false, true);
                q.along(&r, "lamp", 38.0, -20.0, 37.2, 2.75, true, true);
                q.along(&r, "lamp", 56.6, -20.0, 37.2, 2.75, false, true);
                q.along(&r, "bin", 41.0, -20.0, 74.4, 2.9, true, true);
                q.along(&r, "drain", 26.0, -20.0, 37.2, 0.1, true, true);
                q.parked(&r, 0.62);
            }
        }
    }
    q.along("ew10", "bus_stop", 76.0, 77.0, 9.0, 3.4, true, true);
    for (x, z, a) in [(30.0f32, 8.2f32, 180.0f32), (-34.0, -8.6, 0.0), (9.0, 40.0, -90.0), (-150.0, 8.4, 180.0), (188.0, 60.0, -90.0), (60.0, 188.2, 180.0)] {
        q.put("person", x, z, a, json!({"pose": "stand"}));
        q.put("person", x + 0.9, z + 0.5, a + 160.0, json!({"pose": "stand"}));
    }
    // ---- the square and the park
    q.put("freeroam_place", -27.0, 27.0, 135.0, json!({"name": "City square", "type": "parking", "spots": (0..4).map(|k| { let d = -5.1 + 3.4 * k as f32; let (x, z) = (-27.0 + d * 0.7071, 27.0 + d * 0.7071); json!([x, q.g.height(x, z), z, 135.0]) }).collect::<Vec<_>>()}));
    q.prop("well", -44.0, 44.0, 0.0);
    for k in 0..4 {
        let f = v::heading(k as f32 * 90.0 + 45.0);
        q.prop("bench", -44.0 + 5.0 * f[0], 44.0 + 5.0 * f[2], k as f32 * 90.0 + 225.0);
        q.prop("garden_bed", -44.0 + 5.6 * v::heading(k as f32 * 90.0)[0], 44.0 + 5.6 * v::heading(k as f32 * 90.0)[2], k as f32 * 90.0);
        q.put("person", -44.0 + 4.0 * f[0], 44.0 + 4.0 * f[2], k as f32 * 77.0, json!({"pose": "stand"}));
    }
    q.row("hedge", &[[-54.0, 16.0], [-162.0, 16.0]], None);
    q.row("hedge", &[[-16.0, 162.0], [-16.0, 54.0]], None);
    q.row("garden_wall", &[[-164.0, 18.0], [-164.0, 164.0]], None);
    q.row("garden_wall", &[[-162.0, 164.0], [-18.0, 164.0]], None);
    let mut r = v::Rng::new(5);
    for _ in 0..46 {
        let (x, z) = (r.range(-156.0, -24.0), r.range(24.0, 156.0));
        if x > -58.0 && z < 58.0 { continue; }
        let id = ["tree_oak", "tree_beech", "tree_beech", "tree_small", "bush_big"][r.below(5)];
        let a = r.range(0.0, 360.0);
        q.prop(id, x, z, a);
    }
    for (x, z, a) in [(-90.0f32, 60.0f32, 0.0f32), (-120.0, 100.0, 60.0), (-60.0, 110.0, 200.0)] {
        q.prop("bench", x, z, a);
        q.put("person", x + 1.2, z + 1.4, a + 30.0, json!({"pose": "stand"}));
    }
    // ---- the car park: four rows of bays, two thirds taken
    for (z, a) in [(-100.0f32, 0.0f32), (-78.5, 180.0), (-73.4, 0.0), (-48.0, 180.0)] {
        let n = 30;
        for k in 0..=n {
            let x = 90.0 - 42.0 + 2.8 * k as f32;
            q.line(&[[x, z - 2.5], [x, z + 2.5]], "white", 0.1, None);
            // (players start in the last row's middle)
            if k < n && r.f() < 0.55 && !(z == -48.0 && (11..19).contains(&k)) {
                let model = ["golf", "audi", "fiat", "porsche", "hyundai", "mercedes", "toyota", "bmw", "nissan", "van"][r.below(10)];
                q.put("parked_car", x + 1.4, z, a + if r.f() < 0.15 { 180.0 } else { 0.0 }, json!({"model": model}));
            }
        }
    }
    q.put("freeroam_place", 90.0, -48.0, 0.0, json!({"name": "Car park", "type": "parking", "spots": (12..18).map(|k| { let x = 48.0 + 2.8 * k as f32 + 1.4; json!([x, q.g.height(x, -48.0), -48.0, 0.0]) }).collect::<Vec<_>>()}));
    for x in [60.0f32, 90.0, 120.0] {
        q.prop("lamp_double", x, -75.95, 0.0);
    }
    for k in 0..12 {
        let x = 48.0 + 7.6 * k as f32;
        if k != 5 && k != 6 {
            q.prop("tree_small", x, -37.0, 31.0 * k as f32);
        }
        q.prop("tree_small", x, -111.0, 47.0 * k as f32);
    }
    // ---- yards behind the houses
    for (cx, cz) in [(-90.0f32, -90.0f32), (90.0, 90.0)] {
        for k in 0..22 {
            let (x, z) = (cx + r.range(-48.0, 48.0), cz + r.range(-48.0, 48.0));
            if q.free(x, z, 3.5) {
                q.prop(["tree_oak", "tree_small", "garage_small", "bush_big", "tree_beech", "garage_small", "shed"][k % 7], x, z, 90.0 * (k % 4) as f32);
            }
        }
    }
    q.farmland(&[[-470.0, -470.0], [470.0, -470.0], [470.0, 470.0], [-470.0, 470.0]], 11.0, (110.0, 80.0), &[vec![[-250.0, -250.0], [250.0, -250.0], [250.0, 250.0], [-250.0, 250.0]]]);
}

/// A mountain road over a valley with a village, its fields and its woods.
fn touge(mk: impl Fn(Ground, Place, &str, bool, Option<&str>) -> Make) -> Make {
    let place = Place { country: "JP".into(), lat: Some(36.5), lon: Some(138.7), ..Default::default() };
    let up = |x: f32, z: f32| {
        let hill = 150.0 * (-((x + 40.0 + 60.0 * (z / 260.0).sin()) / 330.0).powi(2)).exp() * (0.35 + 0.65 * smooth(-500.0, 250.0, z)) + 24.0 * fbm(x / 260.0, z / 260.0, 5, 21) + 5.0 * fbm(x / 60.0, z / 60.0, 3, 31);
        // the valley floor in the south is gentle
        let floor = 16.0 + 9.0 * fbm(x / 420.0, z / 420.0, 3, 22) + 1.2 * fbm(x / 90.0, z / 90.0, 3, 23) + 0.022 * (z + 600.0) + 0.012 * (x - 200.0).abs();
        v::lerp(hill, floor, smooth(-330.0, -500.0, z + 30.0 * fbm(x / 200.0, 3.0, 3, 24)))
    };
    let mut m = mk(ground(225, 8.0, |x, z| (up(x, z), if fbm(x / 150.0, z / 150.0, 3, 78) > 0.26 { 1 } else { 0 })), place, "uphill", false, Some("pass"));
    // up the flank in hairpins
    let l = [[640.0, -780.0], [585.0, -690.0], [520.0, -590.0], [474.0, -470.0], [505.0, -360.0], [450.0, -285.0], [350.0, -300.0], [268.0, -262.0], [300.0, -182.0], [395.0, -150.0], [440.0, -80.0], [380.0, -22.0], [270.0, -48.0], [178.0, -20.0],
        [205.0, 62.0], [300.0, 92.0], [352.0, 160.0], [290.0, 222.0], [185.0, 200.0], [95.0, 226.0], [110.0, 312.0], [200.0, 352.0], [235.0, 432.0], [165.0, 498.0], [60.0, 470.0], [-40.0, 500.0], [-130.0, 590.0]];
    let r = m.road("pass", "Pass road", "two_lane", &l, 7.0, false, 6);
    r.surface = "old_asphalt".into();
    (r.edge_left, r.edge_right) = ("dirt".into(), "dirt".into());
    r.extra.insert("edge_width".into(), json!(0.9));
    for (i, b) in [(7usize, -4.0f32), (11, 4.0), (13, -4.0), (17, 4.0), (19, -4.0), (23, 4.0)] {
        r.nodes[i].bank = -b;
        r.nodes[i].width = 8.5;
    }
    let start = r.nodes[2].pos;
    // the village: a main street off the pass road, a lane round the church, one out to the farms
    let street = |m: &mut Make, id: &str, name: &str, l: &[[f32; 2]], w: f32, edge: &str, speed: f32| {
        let r = m.road(id, name, "two_lane", l, w, false, 3);
        (r.edge_left, r.edge_right) = (edge.into(), edge.into());
        r.lanes.speed_kmh = speed;
        r.shape_terrain = Some(14.0);
    };
    street(&mut m, "main", "Main street", &[[520.0, -590.0], [440.0, -596.0], [350.0, -604.0], [255.0, -590.0], [150.0, -596.0], [30.0, -628.0], [-120.0, -640.0], [-300.0, -600.0]], 6.6, "concrete", 50.0);
    street(&mut m, "church", "Church lane", &[[350.0, -604.0], [344.0, -545.0], [310.0, -500.0], [240.0, -492.0], [180.0, -520.0], [150.0, -596.0]], 5.6, "concrete", 30.0);
    street(&mut m, "farm", "Farm lane", &[[255.0, -590.0], [262.0, -650.0], [300.0, -715.0], [380.0, -745.0], [480.0, -735.0], [585.0, -690.0]], 5.2, "dirt", 50.0);
    m.p.roads[3].markings = "none".into();
    m.p.roads[0].nodes[2].pos = start;
    // side roads meet the others at their height
    let at = |m: &Make, road: usize, node: usize| m.p.roads[road].nodes[node].pos;
    let join = |m: &mut Make, road: usize, node: usize, y: f32| m.p.roads[road].nodes[node].pos[1] = y;
    let y = at(&m, 0, 2)[1];
    join(&mut m, 1, 0, y);
    let y = at(&m, 1, 2)[1];
    join(&mut m, 2, 0, y);
    let y = at(&m, 1, 4)[1];
    join(&mut m, 2, 5, y);
    let y = at(&m, 1, 3)[1];
    join(&mut m, 3, 0, y);
    let y = at(&m, 0, 1)[1];
    join(&mut m, 3, 5, y);
    for (id, road, node, ends) in [("j_pass", 0usize, 2usize, vec![("main", "start")]), ("j_church", 1, 2, vec![("church", "start")]), ("j_square", 1, 4, vec![("church", "end")]), ("j_farm", 1, 3, vec![("farm", "start")]), ("j_foot", 0, 1, vec![("farm", "end")])] {
        let pos = at(&m, road, node);
        m.p.junctions.push(Junction { id: id.into(), pos, ends: ends.into_iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), kind: "give_way".into(), ..Default::default() });
    }
    let woods: Vec<Vec<[f32; 2]>> = vec![
        vec![[-860.0, -440.0], [-260.0, -430.0], [60.0, -400.0], [180.0, -300.0], [120.0, 100.0], [60.0, 440.0], [-200.0, 480.0], [-860.0, 860.0]],
        vec![[560.0, -300.0], [860.0, -330.0], [860.0, 860.0], [300.0, 860.0], [270.0, 500.0], [420.0, 200.0], [505.0, 0.0]],
        vec![[330.0, -262.0], [420.0, -232.0], [420.0, -180.0], [320.0, -205.0]],
        vec![[180.0, 90.0], [300.0, 130.0], [280.0, 190.0], [180.0, 170.0], [120.0, 190.0], [110.0, 60.0]],
        vec![[-700.0, -870.0], [-520.0, -860.0], [-480.0, -760.0], [-560.0, -690.0], [-720.0, -700.0]],
    ];
    {
        let mut q = Planter::new(&mut m.p, &mut m.g, 41);
        // what stands for itself
        q.building("church", 268.0, -540.0, 180.0, json!({}));
        q.building("inn", 311.0, -580.5, 176.0, json!({"ground": "concrete", "apron": 7.0}));
        q.building("bakery", 402.0, -583.5, 175.0, json!({"ground": "concrete", "apron": 3.5}));
        q.building("petrol_station", 462.0, -620.0, 5.0, json!({}));
        q.building("barn", 420.0, -775.0, 160.0, json!({"drive": "gravel"}));
        q.building("stable", 385.0, -778.0, 164.0, json!({}));
        q.building("house_c", 455.0, -772.0, 175.0, json!({"drive": "gravel", "drive_at": 6.0}));
        q.put("freeroam_place", 208.0, -577.0, 180.0, json!({"name": "Village square", "type": "parking", "spots": [[200.0, q.g.height(200.0, -574.0), -574.0, 180.0], [203.2, q.g.height(203.0, -574.0), -574.0, 180.0], [206.4, q.g.height(206.0, -574.0), -574.0, 180.0], [209.6, q.g.height(209.0, -574.0), -574.0, 180.0], [212.8, q.g.height(212.0, -574.0), -574.0, 180.0], [216.0, q.g.height(216.0, -574.0), -574.0, 180.0]]}));
        q.keep(208.0, -574.0, 0.0, 26.0, 18.0);
        q.put("freeroam_place", 462.0, -620.0, 0.0, json!({"name": "Petrol station", "type": "gas", "spots": [[458.0, q.g.height(458.0, -620.0), -620.0, 5.0], [466.0, q.g.height(466.0, -620.0), -620.0, 5.0]]}));
        q.prop("well", 232.0, -571.0, 0.0);
        for (x, z, a) in [(226.0, -566.0, 90.0), (238.0, -566.0, -90.0), (226.0, -576.0, 90.0)] {
            q.prop("bench", x, z, a);
        }
        q.prop("garden_bed", 232.0, -563.5, 0.0);
        q.prop("tree_beech", 243.0, -560.0, 0.0);
        q.prop("tree_small", 222.0, -559.0, 40.0);
        q.keep(232.0, -568.0, 0.0, 26.0, 18.0);
        q.row("garden_wall", &[[256.0, -527.0], [280.0, -527.0]], None);
        // houses: close together in the middle, gardens farther out
        let old = ["house_i", "house_f", "house_e", "house_h", "shop", "house_f"];
        let new = ["house_a", "house_b", "house_d", "house_e", "house_g", "house_h", "house_c", "house_d", "house_g"];
        q.street(&Street { road: "main", from: 60.0, to: 330.0, houses: &old, setback: (2.6, 3.4), gap: (0.0, 3.0), sides: (true, true), gardens: false, joined: true });
        q.street(&Street { road: "church", from: 14.0, to: -14.0, houses: &new, setback: (3.6, 7.0), gap: (0.5, 4.0), sides: (true, true), gardens: true, joined: false });
        q.street(&Street { road: "main", from: 330.0, to: 640.0, houses: &new, setback: (4.0, 8.0), gap: (0.5, 9.0), sides: (true, true), gardens: true, joined: false });
        q.street(&Street { road: "farm", from: 14.0, to: 200.0, houses: &new, setback: (4.0, 8.0), gap: (1.0, 14.0), sides: (true, true), gardens: true, joined: false });
        q.along("main", "lamp", 14.0, 640.0, 34.0, 1.75, true, true);
        q.along("church", "lamp", 24.0, -20.0, 38.0, 1.75, false, true);
        q.along("main", "drain", 20.0, 640.0, 32.0, 0.1, false, true);
        q.along("main", "drain", 36.0, 640.0, 32.0, 0.1, true, true);
        q.along("main", "bin", 70.0, 400.0, 85.0, 2.2, false, true);
        q.along("main", "bus_stop", 205.0, 206.0, 10.0, 3.0, false, true);
        for (road, s, left, sign) in [("main", 40.0f32, true, "sign_limit_50"), ("main", 662.0, false, "sign_limit_50"), ("church", 20.0, true, "sign_limit_30"), ("church", 330.0, false, "sign_limit_30"), ("pass", 60.0, true, "sign_priority"), ("pass", 172.0, true, "sign_crossroads"), ("pass", 330.0, true, "sign_steep")] {
            q.along(road, sign, s, s + 1.0, 10.0, 1.6, left, false);
        }
        // power over the fields to the village
        q.row("power_pole", &[[-420.0, -690.0], [-180.0, -700.0], [60.0, -690.0], [235.0, -690.0], [330.0, -780.0], [560.0, -800.0], [760.0, -760.0]], Some(42.0));
        // fields round it
        q.farmland(&[[-560.0, -868.0], [868.0, -868.0], [868.0, -360.0], [560.0, -330.0], [420.0, -330.0], [240.0, -400.0], [60.0, -420.0], [-280.0, -450.0], [-600.0, -470.0]], 14.0, (112.0, 78.0), &woods);
        // smaller ones in the gaps
        q.farmland(&[[-560.0, -868.0], [868.0, -868.0], [868.0, -360.0], [560.0, -330.0], [420.0, -330.0], [240.0, -400.0], [60.0, -420.0], [-280.0, -450.0], [-600.0, -470.0]], 22.0, (62.0, 40.0), &woods);
        q.put("freeroam_place", -130.0, 590.0, -45.0, json!({"name": "Summit", "type": "landmark", "spots": [[-90.0, q.g.height(-90.0, 545.0), 545.0, -45.0]]}));
        q.prop("billboard_8", -20.0, 520.0, 150.0);
        for (x, z, a, pose) in [(228.5f32, -569.0f32, 90.0f32, "stand"), (230.0, -566.5, 160.0, "stand"), (236.0, -574.0, -60.0, "stand"), (306.0, -589.0, 176.0, "stand"), (399.0, -591.5, 170.0, "stand"), (404.5, -591.0, 200.0, "stand"), (268.0, -557.0, 180.0, "stand")] {
            q.put("person", x, z, a, json!({"pose": pose}));
        }
    }
    for (l, per, assets) in woods.iter().zip([0.62f32, 0.62, 0.8, 0.8, 0.6]).zip([&["tree_spruce", "tree_pine", "tree_spruce", "tree_beech", "bush_big", "rock_big"][..], &["tree_spruce", "tree_beech", "tree_oak", "tree_pine", "bush_big"], &["tree_spruce", "bush_big", "rock_small"], &["tree_spruce", "tree_pine", "bush_big", "boulder"], &["tree_beech", "tree_oak", "bush_big"]]).map(|((a, b), c)| (a, b, c)) {
        m.wood(l, per, assets);
    }
    m
}

/// Make a project folder. `from` = the folder of an installed track to
/// change, else a template of [`LIST`].
pub fn new(dir: &Path, name: &str, template: &str, from: Option<&Path>) -> Result<Project> {
    if dir.join("map.json").exists() {
        bail!("{} already holds a map", dir.display());
    }
    let name = Some(name.trim()).filter(|n| !n.is_empty()).unwrap_or("My map").to_string();
    // the folder's name is the map's id when it can be one
    let own = dir.file_name().map(|f| crate::ids::slug(&f.to_string_lossy())).unwrap_or_default();
    let id = Project { id: if crate::ids::valid("tracks", &own) { own } else { String::new() }, name: name.clone(), ..Default::default() }.track_id();
    let (mut p, g) = match from {
        Some(t) => {
            let f = t.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            if !t.join(format!("{f}.scene")).is_file() {
                bail!("{} is not an installed track (no {f}.scene in it)", t.display());
            }
            let j: serde_json::Value = std::fs::read(t.join("ui").join("track_decl.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            let layout = j["layouts"][0]["containers"]["layout"].as_str().map(|s| s.trim_start_matches("layout_").to_string()).unwrap_or_default();
            // a folder of the game's mods goes by its name: the map still
            // works when they are moved
            let folder = if t.parent().and_then(|x| x.file_name()).map_or(false, |x| x.eq_ignore_ascii_case("tracks")) { f } else { t.to_string_lossy().into_owned() };
            (Project { base: Base { kind: "track".into(), folder, ..Default::default() }, layout: Layout { id: layout, closed: true, ..Default::default() }, ..Default::default() }, None)
        }
        None => {
            let m = start(if template.is_empty() { "empty" } else { template })?;
            (m.p, Some(m.g))
        }
    };
    p.format = "acecm-map".into();
    p.version = 1;
    p.id = id;
    p.name = name;
    p.dir = dir.to_path_buf();
    std::fs::create_dir_all(dir.join("assets")).with_context(|| format!("make {}", dir.display()))?;
    if let Some(g) = g {
        std::fs::write(dir.join("terrain.f32"), g.h.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>())?;
        std::fs::write(dir.join("terrain.u8"), &g.paint)?;
        p.terrain = Some(TerrainDef { nx: g.nx, nz: g.nz, cell: g.cell, x0: g.x0, z0: g.z0, heights: "terrain.f32".into(), paint: "terrain.u8".into(), ..Default::default() });
    }
    std::fs::write(dir.join("map.json"), serde_json::to_string_pretty(&p)?)?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_reads_back() {
        for (t, name, _) in LIST {
            let d = std::env::temp_dir().join(format!("aceconv_map_new_{t}"));
            let _ = std::fs::remove_dir_all(&d);
            new(&d, name, t, None).unwrap();
            let p = Project::read(&d).unwrap();
            assert_eq!(p.name, name);
            assert!(crate::ids::valid("tracks", &p.track_id()), "{}", p.track_id());
            let g = Ground::read(&p.dir, p.terrain.as_ref().unwrap()).unwrap();
            assert!(g.h.iter().all(|h| h.is_finite()));
            let r = crate::map::roads::build(&p);
            assert_eq!(r.roads.len(), p.roads.len(), "{t}");
            // nothing solid stands on a road, nor on the pit lane that a
            // build lays by itself
            let mut full = p.clone();
            crate::map::auto::pits(&mut full);
            crate::map::auto::roundabouts(&mut full);
            let r = crate::map::roads::build(&full);
            let ix = crate::map::roads::Index::new(&r, 20.0);
            let mut on = Vec::new();
            for o in full.objects.iter().filter(|o| ["prop", "person", "parked_car", "building"].contains(&o.kind.as_str())) {
                let a = o.s("asset").unwrap_or(&o.kind);
                // (over the road, or put there for driving round)
                if ["start_gantry", "cone", "drain", "manhole"].iter().any(|x| a.starts_with(x)) {
                    continue;
                }
                let x = v::left_of(v::heading(o.yaw));
                let wide = if a.starts_with("billboard") { 4.2 } else { 0.0 };
                for q in [-wide, 0.0, wide].map(|w| v::mad(o.pos, x, w)) {
                    if let Some(n) = ix.near(q[0], q[2]).into_iter().find(|n| n.out < 0.0 && (n.y - q[1]).abs() < 4.0) {
                        on.push(format!("{t}: {a} at {q:?} stands on road {:?} ({:.1} m in)", n.road.map(|i| &r.roads[i].id), -n.out));
                    }
                }
            }
            assert!(on.is_empty(), "{}", on.join("\n"));
            for o in &p.objects {
                for a in o.strings("assets").into_iter().chain(o.s("asset").map(String::from)) {
                    assert!(crate::map::library::list().iter().any(|x| x.0 == a), "{t}: {a}");
                }
            }
            assert!(new(&d, name, t, None).is_err());
            let _ = std::fs::remove_dir_all(&d);
        }
        assert!(new(&std::env::temp_dir().join("aceconv_map_none"), "x", "nothing", None).is_err());
    }
}
