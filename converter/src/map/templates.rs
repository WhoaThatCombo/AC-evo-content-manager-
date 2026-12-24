//! New projects to start from (`aceconv map new`): an empty meadow, a small
//! circuit, a mountain road, a drift lot, a city block, an island; or one
//! based on an installed track.

use anyhow::{bail, Context, Result};
use serde_json::json;
use std::path::Path;

use super::project::{Base, Ground, Junction, Lanes, Layout, Node, Object, Place, Project, Road, TerrainDef};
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
    let mut g = Ground { nx: n, nz: n, cell, x0: -half, z0: -half, h: Vec::with_capacity(n * n), paint: Vec::with_capacity(n * n) };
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
            for k in 0..3 {
                m.prop("grandstand", -120.0 + 28.0 * k as f32, -334.0, 0.0);
            }
            m.prop("start_gantry", 30.0, -304.0, -90.0);
            m.row("armco", &[[200.0, -318.0], [-280.0, -318.0]], None);
            m.row("tyre_wall", &[[396.0, -240.0], [352.0, -296.0], [300.0, -322.0]], None);
            m.wood(&[[-690.0, 330.0], [-300.0, 340.0], [100.0, 410.0], [690.0, 400.0], [690.0, 690.0], [-690.0, 690.0]], 0.5, &["tree_oak", "tree_beech", "tree_spruce", "bush"]);
            m.wood(&[[450.0, -690.0], [690.0, -690.0], [690.0, 380.0], [470.0, 380.0]], 0.5, &["tree_spruce", "tree_pine", "tree_beech", "bush"]);
            m.wood(&[[-690.0, -690.0], [-500.0, -690.0], [-490.0, 320.0], [-690.0, 320.0]], 0.5, &["tree_beech", "tree_oak", "bush_big"]);
            m
        }
        "touge" => {
            let up = |x: f32, z: f32| 150.0 * (-((x + 40.0 + 60.0 * (z / 260.0).sin()) / 330.0).powi(2)).exp() * (0.35 + 0.65 * smooth(-500.0, 250.0, z)) + 24.0 * fbm(x / 260.0, z / 260.0, 5, 21) + 5.0 * fbm(x / 60.0, z / 60.0, 3, 31);
            let mut m = mk(ground(209, 8.0, |x, z| (up(x, z), if fbm(x / 90.0, z / 90.0, 4, 78) > 0.0 { 8 } else { 0 })), place("JP", 36.5, 138.7), "uphill", false, Some("pass"));
            let l = [[560.0, -640.0], [500.0, -560.0], [470.0, -460.0], [505.0, -360.0], [450.0, -285.0], [350.0, -300.0], [268.0, -262.0], [300.0, -182.0], [395.0, -150.0], [440.0, -80.0], [380.0, -22.0], [270.0, -48.0], [178.0, -20.0],
                [205.0, 62.0], [300.0, 92.0], [352.0, 160.0], [290.0, 222.0], [185.0, 200.0], [95.0, 226.0], [110.0, 312.0], [200.0, 352.0], [235.0, 432.0], [165.0, 498.0], [60.0, 470.0], [-40.0, 500.0], [-130.0, 590.0]];
            let r = m.road("pass", "Pass road", "two_lane", &l, 7.0, false, 5);
            r.surface = "old_asphalt".into();
            r.edge_left = "gravel".into();
            r.edge_right = "gravel".into();
            for i in (3..24).step_by(2) {
                r.nodes[i].right = Some(json!("barrier"));
                r.nodes[i + 1].right = Some(json!("gravel"));
            }
            m.wood(&[[-780.0, -780.0], [150.0, -700.0], [180.0, -300.0], [120.0, 100.0], [60.0, 440.0], [-200.0, 480.0], [-780.0, 780.0]], 0.5, &["tree_spruce", "tree_pine", "bush_big", "rock_big"]);
            m.wood(&[[540.0, -300.0], [780.0, -300.0], [780.0, 780.0], [300.0, 780.0], [270.0, 500.0], [420.0, 200.0]], 0.5, &["tree_spruce", "tree_beech", "tree_pine", "bush"]);
            m.put("freeroam_place", 560.0, -640.0, -30.0, json!({"name": "Foot of the pass", "type": "parking"}));
            m
        }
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
            m.prop("bleachers", 0.0, 104.0, 180.0);
            for k in 0..6 {
                m.put("pit_spot", -118.0 + 5.0 * k as f32, -78.0, 0.0, json!({"order": k}));
            }
            m.put("freeroam_place", -100.0, -78.0, 0.0, json!({"name": "Lot", "type": "parking"}));
            m
        }
        "city_block" => {
            let mut m = mk(ground(161, 6.0, |x, z| (hills(x, z, 2.0) * smooth(260.0, 420.0, x.abs().max(z.abs())), if x.abs().max(z.abs()) < 230.0 { 7 } else { dry(x, z) })), place("US", 40.7, -74.0), "city", false, None);
            let (a, b) = (180.0f32, 0.0f32);
            let xs = [-a, b, a];
            let mut n = 0;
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
            }
            for (i, &x) in xs.iter().enumerate() {
                for (k, &z) in xs.iter().enumerate() {
                    let mut ends: Vec<(String, String)> = Vec::new();
                    if k > 0 { ends.push((format!("ns{i}{}", k - 1), "end".into())); }
                    if k < 2 { ends.push((format!("ns{i}{k}"), "start".into())); }
                    if i > 0 { ends.push((format!("ew{k}{}", i - 1), "end".into())); }
                    if i < 2 { ends.push((format!("ew{k}{i}"), "start".into())); }
                    m.p.junctions.push(Junction { id: format!("j{i}{k}"), pos: [x, 0.0, z], ends, kind: "stop".into(), ..Default::default() });
                }
            }
            for (cx, cz) in [(-90.0f32, -90.0f32), (90.0, -90.0), (-90.0, 90.0), (90.0, 90.0)] {
                for (dx, dz, yaw) in [(0.0f32, 62.0f32, 0.0f32), (0.0, -62.0, 180.0), (62.0, 0.0, 90.0), (-62.0, 0.0, -90.0)] {
                    for s in [-36.0f32, 0.0, 36.0] {
                        let asset = ["tower_block", "shop", "house_c", "house_b"][n % 4];
                        n += 1;
                        let (x, z) = if dx == 0.0 { (cx + s, cz + dz) } else { (cx + dx, cz + s) };
                        if (dx != 0.0) && s != 0.0 { continue; }
                        m.prop(asset, x, z, yaw);
                    }
                }
            }
            for &x in &xs {
                for z in [-135.0f32, -90.0, -45.0, 45.0, 90.0, 135.0] {
                    m.prop("lamp", x + 6.6, z, -90.0);
                    m.prop("lamp", z, x - 6.6, 0.0);
                }
            }
            for k in 0..5 {
                m.put("parked_car", -5.9 - 180.0 + 180.0 + 0.0, 30.0 + 12.0 * k as f32, 180.0, json!({}));
            }
            m.put("freeroam_place", -120.0, 0.0, 90.0, json!({"name": "Main street", "type": "parking", "spots": [[-120.0, 0.0, 2.2, 90.0], [-110.0, 0.0, 2.2, 90.0]]}));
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
            m.wood(&[[-180.0, -180.0], [180.0, -180.0], [200.0, 180.0], [-200.0, 180.0]], 0.45, &["tree_pine", "tree_small", "bush", "rock_big"]);
            m.p.extra.insert("sea_level".into(), json!(0.0));
            m.put("freeroam_place", l[0][0], l[0][1], 90.0, json!({"name": "North shore", "type": "landmark"}));
            m
        }
        t => bail!("there is no template {t:?}: use {}", LIST.iter().map(|x| x.0).collect::<Vec<_>>().join(", ")),
    })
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
