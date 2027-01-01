//! The project folder a map is made from: `map.json` (docs of the track
//! editor, version 1) with its ground files. Everything has a default, an
//! unknown field is kept in `extra`, and reading never writes.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

use super::v::V3;
use super::water::{self, Water};

fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.0
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub format: String,
    pub version: u32,
    pub id: String,
    pub name: String,
    pub author: String,
    pub description: String,
    pub base: Base,
    pub place: Place,
    pub layout: Layout,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terrain: Option<TerrainDef>,
    pub roads: Vec<Road>,
    pub junctions: Vec<Junction>,
    pub objects: Vec<Object>,
    pub removed: Vec<String>,
    pub traffic: Traffic,
    pub crowd: Crowd,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
    /// the project folder
    #[serde(skip)]
    pub dir: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Base {
    /// "new" or "track"
    pub kind: String,
    /// folder in mods\content\tracks (or a full path)
    #[serde(skip_serializing_if = "String::is_empty")]
    pub folder: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
impl Default for Base {
    fn default() -> Self {
        Base { kind: "new".into(), folder: String::new(), extra: Map::new() }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// ISO 3166 code or a country's name
    pub country: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub id: String,
    pub closed: bool,
    /// the road the racing line follows
    pub racing_line: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainDef {
    pub nx: usize,
    pub nz: usize,
    pub cell: f32,
    pub x0: f32,
    pub z0: f32,
    pub heights: String,
    pub paint: String,
    /// metres to add to every height when they are read (lift.rs); not in
    /// the file
    #[serde(skip)]
    pub lift: f32,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Road {
    pub id: String,
    pub name: String,
    pub preset: String,
    pub closed: bool,
    pub nodes: Vec<Node>,
    /// asphalt, concrete, gravel, dirt, sand, cobbles
    pub surface: String,
    /// none, two_lane, one_way, edge_lines, race
    pub markings: String,
    pub edge_left: String,
    pub edge_right: String,
    pub lanes: Lanes,
    #[serde(default = "yes")]
    pub traffic: bool,
    /// how far beside the road the ground is shaped to it (0 = not at all)
    pub shape_terrain: Option<f32>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
impl Default for Road {
    fn default() -> Self {
        Road {
            id: String::new(), name: String::new(), preset: String::new(), closed: false, nodes: Vec::new(), surface: "asphalt".into(), markings: String::new(),
            edge_left: String::new(), edge_right: String::new(), lanes: Lanes::default(), traffic: true, shape_terrain: Some(12.0), extra: Map::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Node {
    pub pos: V3,
    pub width: f32,
    /// degrees, positive = the left edge is the higher one
    pub bank: f32,
    /// what lies beside the road from this node on (null = the road's edge)
    pub left: Option<Value>,
    pub right: Option<Value>,
    /// a sharp corner: the curve does not run through this node
    pub tight: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
impl Default for Node {
    fn default() -> Self {
        Node { pos: [0.0; 3], width: 7.0, bank: 0.0, left: None, right: None, tight: false, extra: Map::new() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Lanes {
    pub forward: u32,
    pub back: u32,
    pub speed_kmh: f32,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
impl Default for Lanes {
    fn default() -> Self {
        Lanes { forward: 1, back: 1, speed_kmh: 80.0, extra: Map::new() }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Junction {
    pub id: String,
    pub pos: V3,
    /// [road id, "start" | "end"]
    pub ends: Vec<(String, String)>,
    /// give_way, stop, lights, roundabout, plain
    pub kind: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A thing put on the map. The fields of its kind are in `more`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Object {
    pub id: String,
    pub kind: String,
    pub pos: V3,
    pub yaw: f32,
    #[serde(flatten)]
    pub more: Map<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Traffic {
    /// the side of the road cars keep to: "right" or "left"
    pub side: String,
    pub density: f32,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
impl Default for Traffic {
    fn default() -> Self {
        Traffic { side: "right".into(), density: 1.0, extra: Map::new() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Crowd {
    #[serde(default = "one")]
    pub density: f32,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
impl Default for Crowd {
    fn default() -> Self {
        Crowd { density: 1.0, extra: Map::new() }
    }
}

fn v3_of(v: &Value) -> Option<V3> {
    let a = v.as_array()?;
    let f = |i: usize| a.get(i).and_then(|x| x.as_f64()).map(|x| x as f32).filter(|x| x.is_finite());
    Some([f(0)?, f(1)?, f(2)?])
}

impl Object {
    pub fn f(&self, k: &str) -> Option<f32> {
        self.more.get(k).and_then(|v| v.as_f64()).map(|x| x as f32).filter(|x| x.is_finite())
    }
    pub fn s(&self, k: &str) -> Option<&str> {
        self.more.get(k).and_then(|v| v.as_str())
    }
    pub fn b(&self, k: &str) -> Option<bool> {
        self.more.get(k).and_then(|v| v.as_bool())
    }
    pub fn v3(&self, k: &str) -> Option<V3> {
        self.more.get(k).and_then(v3_of)
    }
    pub fn points(&self, k: &str) -> Vec<V3> {
        self.more.get(k).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(v3_of).collect()).unwrap_or_default()
    }
    /// A line across the road given as [left, right].
    pub fn line(&self, k: &str) -> Option<[V3; 2]> {
        let p = self.points(k);
        (p.len() >= 2).then(|| [p[0], p[1]])
    }
    /// Several lists of points (`holes`).
    pub fn lists(&self, k: &str) -> Vec<Vec<V3>> {
        self.more.get(k).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|l| Some(l.as_array()?.iter().filter_map(v3_of).collect())).collect()).unwrap_or_default()
    }
    pub fn strings(&self, k: &str) -> Vec<String> {
        match self.more.get(k) {
            Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => Vec::new(),
        }
    }
    pub fn order(&self) -> i64 {
        self.more.get("order").and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|x| x as i64))).unwrap_or(0)
    }
    /// `spots` of a free roam place: position and yaw; without any, the
    /// object's own place.
    pub fn spots(&self) -> Vec<(V3, f32)> {
        let v: Vec<(V3, f32)> = self.more.get("spots").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|s| {
            let p = v3_of(s)?;
            Some((p, s.as_array()?.get(3).and_then(|x| x.as_f64()).unwrap_or(self.yaw as f64) as f32))
        }).collect()).unwrap_or_default();
        if v.is_empty() { vec![(self.pos, self.yaw)] } else { v }
    }
}

impl Project {
    pub fn read(dir: &Path) -> Result<Project> {
        // the folder, or map.json itself
        let (dir, file) = if dir.is_file() { (dir.parent().unwrap_or(Path::new(".")).to_path_buf(), dir.to_path_buf()) } else { (dir.to_path_buf(), dir.join("map.json")) };
        let b = std::fs::read(&file).with_context(|| format!("no map in {}", dir.display()))?;
        let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b);
        let mut p: Project = serde_json::from_slice(b).with_context(|| format!("{} cannot be read", file.display()))?;
        if !p.format.is_empty() && p.format != "acecm-map" {
            bail!("{} is not a map (format {:?})", file.display(), p.format);
        }
        if p.version > 1 {
            bail!("this map was made with a newer version of the track editor (map version {})", p.version);
        }
        p.dir = dir;
        if p.name.trim().is_empty() {
            p.name = if p.id.is_empty() { "My map".into() } else { p.id.clone() };
        }
        Ok(p)
    }

    pub fn from_track(&self) -> bool {
        self.base.kind == "track"
    }

    pub fn of_kind<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a Object> + 'a {
        self.objects.iter().filter(move |o| o.kind == kind)
    }

    /// The objects of a kind in their `order`.
    pub fn ordered<'a>(&'a self, kind: &'a str) -> Vec<&'a Object> {
        let mut v: Vec<&Object> = self.of_kind(kind).collect();
        v.sort_by_key(|o| o.order());
        v
    }

    pub fn road(&self, id: &str) -> Option<&Road> {
        self.roads.iter().find(|r| r.id == id)
    }

    pub fn sea_level(&self) -> Option<f32> {
        self.extra.get("sea_level").and_then(|x| x.as_f64()).map(|x| x as f32).filter(|x| x.is_finite())
    }

    /// Its lakes, rivers and streams (the editor reads them the same way:
    /// its src/edit/waters.rs).
    pub fn water(&self) -> Option<Water> {
        let bodies = self.objects.iter().filter_map(|o| match o.kind.as_str() {
            "water" => water::Body::area(&o.id, &[vec![o.points("points")], o.lists("holes")].concat(), o.points("course"), o.f("deep").unwrap_or(1.8)),
            "stream" => water::Body::stream(&o.id, o.points("points"), o.f("width").unwrap_or(3.0), o.f("deep").unwrap_or(0.5)),
            _ => None,
        }).collect();
        Water::new(bodies, self.sea_level())
    }

    /// The folder name the built track gets: the map's id when the game
    /// takes it, else one made from it.
    pub fn track_id(&self) -> String {
        let raw = if self.id.trim().is_empty() { &self.name } else { &self.id };
        let s = crate::ids::slug(raw);
        if crate::ids::valid("tracks", &s) { s } else { crate::ids::track_id(raw, &Default::default()) }
    }
}

/// The ground kinds of the paint file.
pub const PAINT: [&str; 9] = ["grass", "dry_grass", "dirt", "gravel", "sand", "rock", "asphalt", "concrete", "forest_floor"];

/// The ground as painted: heights and kinds on a square grid.
#[derive(Clone)]
pub struct Ground {
    pub nx: usize,
    pub nz: usize,
    pub cell: f32,
    pub x0: f32,
    pub z0: f32,
    pub h: Vec<f32>,
    pub paint: Vec<u8>,
    /// what lies in it: `height` knows about it, `h` and `paint` are the
    /// land as drawn
    pub water: Option<std::sync::Arc<Water>>,
}

/// What lies under water, and along its edge.
const BED: u8 = 4;
pub const SHORE: u8 = 2;

impl Ground {
    /// The ground of a project, its waters in it. None: it has none.
    pub fn of(p: &Project) -> Result<Option<Ground>> {
        let Some(t) = &p.terrain else { return Ok(None) };
        let mut g = Ground::read(&p.dir, t)?;
        g.water = p.water().map(std::sync::Arc::new);
        Ok(Some(g))
    }

    pub fn grid(&self) -> water::Grid {
        water::Grid { x0: self.x0, z0: self.z0, cell: self.cell, nx: self.nx, nz: self.nz }
    }

    pub fn read(dir: &Path, d: &TerrainDef) -> Result<Ground> {
        let n = d.nx.checked_mul(d.nz).unwrap_or(0);
        if d.nx < 2 || d.nz < 2 || n > 20_000_000 || !(d.cell > 0.05) {
            bail!("the ground's size {} x {} at {} m is not usable", d.nx, d.nz, d.cell);
        }
        let read = |name: &str| -> Result<Vec<u8>> {
            // a map from someone else must not read outside its folder
            if name.is_empty() || !crate::slim::safe_rel(&name.replace('/', "\\")) {
                bail!("unsafe file name {name:?} in the map");
            }
            let p = dir.join(name);
            std::fs::read(&p).with_context(|| format!("read {}", p.display()))
        };
        let b = read(if d.heights.is_empty() { "terrain.f32" } else { &d.heights })?;
        if b.len() != n * 4 {
            bail!("the ground heights hold {} values, {} x {} expected", b.len() / 4, d.nx, d.nz);
        }
        let h: Vec<f32> = b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).map(|v| if v.is_finite() { v + d.lift } else { d.lift }).collect();
        let paint = match read(if d.paint.is_empty() { "terrain.u8" } else { &d.paint }) {
            Ok(p) if p.len() == n => p.into_iter().map(|v| if (v as usize) < PAINT.len() { v } else { 0 }).collect(),
            Ok(p) => bail!("the ground paint holds {} values, {n} expected", p.len()),
            Err(_) if d.paint.is_empty() => vec![0; n],
            Err(e) => return Err(e),
        };
        Ok(Ground { nx: d.nx, nz: d.nz, cell: d.cell, x0: d.x0, z0: d.z0, h, paint, water: None })
    }

    /// Flat grass of the given size round the origin.
    pub fn flat(size: f32, cell: f32, y: f32) -> Ground {
        let n = (size / cell).ceil() as usize + 1;
        let half = (n - 1) as f32 * cell / 2.0;
        Ground { nx: n, nz: n, cell, x0: -half, z0: -half, h: vec![y; n * n], paint: vec![0; n * n], water: None }
    }

    pub fn hi(&self) -> [f32; 2] {
        [self.x0 + (self.nx - 1) as f32 * self.cell, self.z0 + (self.nz - 1) as f32 * self.cell]
    }

    /// The height at (x, z): smooth between the grid points, the nearest
    /// edge outside.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        let fx = ((x - self.x0) / self.cell).clamp(0.0, (self.nx - 1) as f32);
        let fz = ((z - self.z0) / self.cell).clamp(0.0, (self.nz - 1) as f32);
        let (i, j) = ((fx as usize).min(self.nx - 2), (fz as usize).min(self.nz - 2));
        let (tx, tz) = (fx - i as f32, fz - j as f32);
        let at = |i: i64, j: i64| self.h[j.clamp(0, self.nz as i64 - 1) as usize * self.nx + i.clamp(0, self.nx as i64 - 1) as usize];
        // Catmull-Rom both ways: a coarse grid still rolls
        let cr = |a: f32, b: f32, c: f32, d: f32, t: f32| b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)));
        let row = |j: i64| cr(at(i as i64 - 1, j), at(i as i64, j), at(i as i64 + 1, j), at(i as i64 + 2, j), tx);
        let j = j as i64;
        let y = cr(row(j - 1), row(j), row(j + 1), row(j + 2), tz);
        match &self.water { Some(w) => w.shape(x, z, y), None => y }
    }

    /// The kind water lays at a place: its bed, a strip of earth beside it.
    pub fn wet(&self, x: f32, z: f32) -> Option<u8> {
        let d = self.water.as_ref()?.depth(x, z);
        if d > 0.6 { Some(BED) } else if d > -1.3 - 0.5 * super::v::noise(x / 2.3, z / 2.3, 91) { Some(SHORE) } else { None }
    }

    pub fn kind(&self, x: f32, z: f32) -> u8 {
        let i = ((x - self.x0) / self.cell).round().clamp(0.0, (self.nx - 1) as f32) as usize;
        let j = ((z - self.z0) / self.cell).round().clamp(0.0, (self.nz - 1) as f32) as usize;
        self.paint[j * self.nx + i]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_keeps_unknown_fields() {
        let t = r#"{"format":"acecm-map","version":1,"id":"m","name":"M","new_thing":{"a":1},
          "roads":[{"id":"r1","nodes":[{"pos":[0,1,2],"width":9,"later":true}],"lanes":{"forward":2}}],
          "objects":[{"id":"o1","kind":"tv_camera","pos":[1,2,3],"yaw":90,"target":"car","fov_near":30},
                     {"id":"o2","kind":"start_line","left":[5,0,0],"right":[-5,0,0]}],
          "junctions":[{"id":"j","ends":[["r1","start"]]}]}"#;
        let p: Project = serde_json::from_str(t).unwrap();
        assert_eq!(p.roads[0].nodes[0].width, 9.0);
        assert_eq!((p.roads[0].lanes.forward, p.roads[0].lanes.back), (2, 1));
        assert_eq!(p.objects[0].f("fov_near"), Some(30.0));
        assert_eq!(p.objects[1].v3("left"), Some([5.0, 0.0, 0.0]));
        assert_eq!(p.junctions[0].ends[0], ("r1".to_string(), "start".to_string()));
        let back = serde_json::to_value(&p).unwrap();
        assert_eq!(back["new_thing"]["a"], 1);
        assert_eq!(back["roads"][0]["nodes"][0]["later"], true);
        assert_eq!(back["objects"][0]["target"], "car");
    }

    #[test]
    fn ground_passes_through_its_points() {
        let mut g = Ground::flat(40.0, 4.0, 2.0);
        let k = 5 * g.nx + 5;
        g.h[k] = 6.0;
        assert!((g.height(0.0, 0.0) - 6.0).abs() < 1e-4);
        assert!((g.height(-20.0, -20.0) - 2.0).abs() < 1e-4);
        assert!(g.height(2.0, 0.0) > 3.0);
    }

    #[test]
    fn ids_the_game_takes() {
        let p = Project { id: "my_map".into(), ..Default::default() };
        assert_eq!(p.track_id(), "my_map");
        let p = Project { id: "A very long name of a map".into(), ..Default::default() };
        assert!(crate::ids::valid("tracks", &p.track_id()));
    }
}
