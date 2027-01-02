//! Puts the things of a map in place: the library's shapes and the map
//! maker's own, one by one, in rows and scattered in woods; what cars hit
//! of them; their lamps.
//!
//! Every shape is one `.mesh` with its levels of detail; its copies are
//! instances (ISMesh), grouped by 512 m squares, in the container
//! `decor_props`, which loads with the scene. What cars hit is written as
//! collision-only boxes in world positions into the layout's container.

use anyhow::Result;
use rayon::prelude::*;
use std::collections::BTreeMap;

use super::gamethings;
use super::library::{self, Lamp};
use super::matout::Store;
use super::meshout::{self, Buf, Flags, Level};
use super::project::{Object, Project};
use super::v::{self, Rng, V3};
use crate::track::csplights;
use crate::track::ground::Ground;
use crate::track::scene::{euler_of, Entity, SceneBuilder};
use crate::track::vegetation::{ismesh, Inst};

pub const CONTAINER: &str = "decor_props";
const TILE: f32 = 512.0;
/// Copies of one thing in one place at most (ours).
const SCATTER_MAX: usize = 40_000;
const COLLIDER_TRIS: usize = 5_000;
pub const WALL: &str = "WALL";

/// One thing in its place.
#[derive(Clone, Debug)]
pub struct Put {
    pub asset: String,
    pub pos: V3,
    /// forward and up
    pub fwd: V3,
    pub up: V3,
    pub scale: V3,
    pub solid: bool,
    /// far outside the map: throws no shade on it
    pub far: bool,
    /// one of a wood
    pub wood: bool,
}

impl Put {
    pub fn new(asset: &str, pos: V3, yaw: f32) -> Put {
        Put { asset: asset.into(), pos, fwd: v::heading(yaw), up: [0.0, 1.0, 0.0], scale: [1.0; 3], solid: true, far: false, wood: false }
    }
    /// A point of the shape in the world.
    pub fn at(&self, p: V3) -> V3 {
        let x = v::norm(v::cross(self.up, self.fwd));
        let y = v::norm(v::cross(self.fwd, x));
        let q = [p[0] * self.scale[0], p[1] * self.scale[1], p[2] * self.scale[2]];
        v::add(self.pos, v::add(v::add(v::mul(x, q[0]), v::mul(y, q[1])), v::mul(self.fwd, q[2])))
    }
    fn dir(&self, d: V3) -> V3 {
        v::norm(v::sub(self.at(v::add(d, [0.0; 3])), self.pos))
    }
}

/// A thing's shape with its materials written.
#[derive(Clone)]
pub struct Shape {
    pub levels: Vec<Level>,
    pub solid: Vec<(V3, V3)>,
    /// (a map maker's own shape: cars hit its real form)
    pub solid_mesh: Option<Buf>,
    pub until: f32,
    pub step: f32,
    pub chain: bool,
    pub hits: bool,
    pub lamps: Vec<Lamp>,
    pub upright: bool,
    pub plant: bool,
    pub lo: V3,
    pub hi: V3,
    /// a thing of the game's: its mesh is named, not written
    pub stock: Option<Stock>,
}

/// Where the game keeps a thing and how its mesh becomes our shape: turned
/// by quarters (degrees), then moved.
#[derive(Clone, Debug)]
pub struct Stock {
    pub path: String,
    pub turn: f32,
    pub size: f32,
    pub shift: V3,
    /// its colour over all, in linear light
    pub mean: V3,
}

/// The shapes a map uses, made once.
pub struct Shapes<'a> {
    pub have: BTreeMap<String, Option<Shape>>,
    dir: &'a std::path::Path,
    /// the installed game, for its own things
    pub game: Option<&'a crate::io::kspkg::Pkg>,
    pub notes: Vec<String>,
}

impl<'a> Shapes<'a> {
    /// `dir`: the project folder (its `assets\`).
    pub fn new(dir: &'a std::path::Path) -> Shapes<'a> {
        Shapes { have: BTreeMap::new(), dir, game: None, notes: Vec::new() }
    }

    pub fn get(&mut self, id: &str, store: &mut Store) -> Option<&Shape> {
        if !self.have.contains_key(id) {
            let s = match library::make(id) {
                None if id.starts_with(gamethings::PREFIX) => match gamethings::shape(self.game, id) {
                    Ok(s) => Some(s),
                    Err(e) => {
                        self.notes.push(format!("{id}: {e:#} - left out"));
                        None
                    }
                },
                Some(a) => {
                    let levels: Vec<Level> = a.levels.iter().map(|(from, p)| Level { from: *from, parts: p.iter().map(|(m, b)| (store.own(m), b.clone())).collect() }).collect();
                    let (lo, hi) = library::bounds(&a);
                    Some(Shape { levels, solid: a.solid, solid_mesh: None, until: a.until, step: a.step, chain: a.chain, hits: a.hits, lamps: a.lamps, upright: a.upright, plant: a.plant, lo, hi, stock: None })
                }
                None => match super::import::load(self.dir, id, store) {
                    Ok(s) => Some(s),
                    Err(e) => {
                        self.notes.push(format!("{id}: {e:#} - left out"));
                        None
                    }
                },
            };
            self.have.insert(id.to_string(), s);
        }
        self.have[id].as_ref()
    }
}

/// Put a point on the ground when it is about there already (the editor's
/// ground and the built one differ a little where roads shape it).
pub fn settle(g: &Ground, p: V3, reach: f32) -> V3 {
    match g.hits(p[0], p[2]).iter().filter(|h| (h.y - p[1]).abs() < reach).min_by(|a, b| (a.y - p[1]).abs().total_cmp(&(b.y - p[1]).abs())) {
        Some(h) => [p[0], h.y, p[2]],
        None => p,
    }
}

fn normal(g: &Ground, p: V3) -> V3 {
    g.nearest(p[0], p[1], p[2]).filter(|h| (h.y - p[1]).abs() < 1.0 && h.normal[1] > 0.5).map(|h| h.normal).unwrap_or([0.0, 1.0, 0.0])
}

/// Every thing a project puts down. `clear(x, z)` = metres to the nearest
/// road's edge (woods keep off it).
pub fn collect(p: &Project, shapes: &mut Shapes, store: &mut Store, g: &Ground, clear: &dyn Fn(f32, f32) -> f32) -> Vec<Put> {
    let mut out = Vec::new();
    for o in &p.objects {
        match o.kind.as_str() {
            "prop" => {
                let Some(id) = o.s("asset") else { continue };
                let Some(s) = shapes.get(id, store) else { continue };
                let (upright, hits) = (s.upright, s.hits);
                let pos = if o.b("float") == Some(true) { o.pos } else { settle(g, o.pos, 1.5) };
                let (pitch, roll) = (o.f("pitch").unwrap_or(0.0), o.f("roll").unwrap_or(0.0));
                let mut t = Put::new(id, pos, o.yaw);
                if pitch != 0.0 || roll != 0.0 {
                    turn(&mut t, pitch, roll);
                } else if !upright {
                    lean(&mut t, normal(g, pos));
                }
                let k = o.f("scale").filter(|k| *k > 0.01 && *k < 100.0).unwrap_or(1.0);
                t.scale = o.v3("scale").unwrap_or([k; 3]);
                // (longer, higher or deeper than its shape: houses of a real place)
                if let Some(w) = o.v3("stretch").filter(|w| w.iter().all(|x| *x > 0.05 && *x < 20.0)) {
                    t.scale = [0, 1, 2].map(|i| t.scale[i] * w[i]);
                }
                t.solid = o.b("solid").unwrap_or(hits);
                out.push(t);
            }
            "line_of_props" => {
                let Some(id) = o.s("asset") else { continue };
                row(&mut out, id, &o.points("points"), o.f("spacing"), o.b("solid"), shapes, store, g);
            }
            "scatter" => scatter(&mut out, o, shapes, store, g, clear),
            _ => {}
        }
    }
    out
}

/// Nose up by `pitch` and lean by `roll` degrees, in the thing's own axes.
fn turn(t: &mut Put, pitch: f32, roll: f32) {
    let x = v::norm(v::cross(t.up, t.fwd));
    let (sp, cp) = pitch.to_radians().sin_cos();
    // stored pitch: positive looks down (rotation about local +X)
    let f = v::add(v::mul(t.fwd, cp), v::mul(t.up, -sp));
    let u = v::add(v::mul(t.up, cp), v::mul(t.fwd, sp));
    let (sr, cr) = roll.to_radians().sin_cos();
    t.fwd = f;
    t.up = v::add(v::mul(u, cr), v::mul(x, -sr));
}

/// Stand square on a slope.
fn lean(t: &mut Put, n: V3) {
    t.fwd = v::norm(v::sub(t.fwd, v::mul(n, v::dot(t.fwd, n))));
    t.up = n;
}

/// Things in a row along points.
#[allow(clippy::too_many_arguments)]
pub fn row(out: &mut Vec<Put>, id: &str, pts: &[V3], spacing: Option<f32>, solid: Option<bool>, shapes: &mut Shapes, store: &mut Store, g: &Ground) {
    let Some(s) = shapes.get(id, store) else { return };
    let (chain, upright, hits) = (s.chain, s.upright, s.hits);
    let step = if chain { s.step } else { spacing.filter(|x| *x > 0.2).unwrap_or(if s.step > 0.0 { s.step } else { 10.0 }) };
    let mut l: Vec<V3> = Vec::new();
    for p in pts {
        if l.last().map_or(true, |q| v::flat(*q, *p) > 0.05) {
            l.push(settle(g, *p, 1.5));
        }
    }
    if l.len() < 2 {
        return;
    }
    let mut cum = vec![0.0f32];
    for w in l.windows(2) {
        cum.push(cum[cum.len() - 1] + v::flat(w[0], w[1]));
    }
    let total = cum[cum.len() - 1];
    let at = |d: f32| -> V3 {
        let i = cum.partition_point(|x| *x <= d).clamp(1, l.len() - 1) - 1;
        let t = ((d - cum[i]) / (cum[i + 1] - cum[i]).max(1e-6)).clamp(0.0, 1.0);
        settle(g, v::lerp3(l[i], l[i + 1], t), 1.5)
    };
    if chain {
        // whole pieces, stretched a little to end at the last point
        let n = (total / step).round().max(1.0) as usize;
        for i in 0..n {
            let (a, b) = (at(total * i as f32 / n as f32), at(total * (i + 1) as f32 / n as f32));
            let d = v::sub(b, a);
            let long = v::len(d);
            if long < 0.05 {
                continue;
            }
            let mut t = Put::new(id, v::lerp3(a, b, 0.5), v::yaw_of(d));
            t.fwd = v::norm(d);
            t.up = v::norm(v::sub([0.0, 1.0, 0.0], v::mul(t.fwd, t.fwd[1])));
            // (a corner of the row leaves no gap)
            t.scale = [1.0, 1.0, long / step * 1.004];
            t.solid = solid.unwrap_or(hits);
            out.push(t);
        }
    } else {
        let n = (total / step).floor() as usize + 1;
        for i in 0..n {
            let d = (i as f32 * step).min(total);
            let p = at(d);
            let (a, b) = (at((d - 0.5).max(0.0)), at((d + 0.5).min(total)));
            // the front to the left of the row
            let mut t = Put::new(id, p, v::yaw_of(v::sub(b, a)) + 90.0);
            if !upright {
                lean(&mut t, normal(g, p));
            }
            t.solid = solid.unwrap_or(hits);
            out.push(t);
        }
    }
}

/// Every square of a wood has dice of its own: one long stream went on with
/// what stood where, and a hill raised in one corner shuffled all the trees.
/// (The editor strews by the same rule: its src/edit/things.rs `wood`.)
fn spot_dice(seed: u64, i: usize, j: usize) -> Rng {
    Rng::new(seed ^ (((j as u64) << 32 | i as u64) + 1).wrapping_mul(0xd6e8_feb8_6659_fd93))
}

fn scatter(out: &mut Vec<Put>, o: &Object, shapes: &mut Shapes, store: &mut Store, g: &Ground, clear: &dyn Fn(f32, f32) -> f32) {
    let poly = o.points("points");
    let mut ids = o.strings("assets");
    ids.retain(|id| shapes.get(id, store).is_some());
    if poly.len() < 3 || ids.is_empty() {
        return;
    }
    let info: Vec<(bool, bool, f32)> = ids.iter().map(|id| { let s = shapes.have[id].as_ref().unwrap(); (s.upright, s.hits, if s.plant { (s.hi[0] - s.lo[0]).max(0.5) * 0.28 } else { (s.hi[0] - s.lo[0]) * 0.5 }) }).collect();
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in &poly {
        lo = [lo[0].min(p[0]), lo[1].min(p[2])];
        hi = [hi[0].max(p[0]), hi[1].max(p[2])];
    }
    // one thing per square of this side, moved about inside it
    let per = o.f("per_100m2").unwrap_or(1.0).clamp(0.001, 100.0);
    let mut side = (100.0 / per).sqrt();
    while ((hi[0] - lo[0]) / side) * ((hi[1] - lo[1]) / side) > 4.0e6 {
        side *= 1.3;
    }
    let seed = o.f("seed").unwrap_or(1.0) as u64;
    let seed = seed ^ crate::ids::fnv1a64(&o.id);
    let top = g.bounds().1[1] + 5.0;
    let (nx, nz) = (((hi[0] - lo[0]) / side).ceil() as usize, ((hi[1] - lo[1]) / side).ceil() as usize);
    let mut n = 0;
    for j in 0..nz {
        for i in 0..nx {
            let mut r = spot_dice(seed, i, j);
            let (x, z) = (lo[0] + (i as f32 + r.f()) * side, lo[1] + (j as f32 + r.f()) * side);
            let (k, yaw, size) = (r.below(ids.len()), r.range(0.0, 360.0), r.range(0.78, 1.22));
            if n >= SCATTER_MAX || !v::inside(&poly, x, z) || clear(x, z) < 1.8 + info[k].2 {
                continue;
            }
            let Some(h) = g.below(x, top, z) else { continue };
            if h.normal[1] < 0.6 {
                continue;
            }
            let mut t = Put::new(&ids[k], [x, h.y - 0.04, z], yaw);
            if !info[k].0 {
                lean(&mut t, h.normal);
            }
            t.scale = [size, size * r.range(0.92, 1.1), size];
            t.solid = o.b("solid").unwrap_or(info[k].1);
            t.wood = true;
            out.push(t);
            n += 1;
        }
    }
}

/// The game's own trees in the place of ours, as high as ours, a different
/// one here and there. Deep in a wood, `DEEP` metres and more from any road,
/// ours stay: the game's have four times the triangles and nobody sees them
/// behind the first rows. Far outside the map stand the game's flat ones.
/// `clear`: as in [`collect`].
pub fn real_trees(puts: &mut [Put], shapes: &mut Shapes, clear: &dyn Fn(f32, f32) -> f32) -> usize {
    let mut n = 0;
    for p in puts.iter_mut() {
        let Some(kinds) = (if p.far { gamethings::flat_trees(&p.asset) } else { gamethings::trees(&p.asset) }) else { continue };
        let d = if p.wood && !p.far { clear(p.pos[0], p.pos[2]) } else { 0.0 };
        if d > DEEP && d < 1.0e6 {
            continue;
        }
        let at = |v: f32| (v * 10.0).round() as i64 as u64;
        let dice = crate::ids::fnv1a64(&format!("{} {}", at(p.pos[0]), at(p.pos[2]))) >> 7;
        let mesh = kinds[dice as usize % kinds.len()];
        let id = format!("{}#{mesh}", p.asset);
        if !shapes.have.contains_key(&id) {
            let s = shapes.game.and_then(|g| gamethings::tree(g, mesh, shapes.have.get(&p.asset)?.as_ref()?));
            shapes.have.insert(id.clone(), s);
        }
        if shapes.have[&id].is_some() {
            p.asset = id;
            if p.far {
                // (they turn to the camera by themselves)
                (p.fwd, p.up) = ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
            }
            n += 1;
        }
    }
    n
}
const DEEP: f32 = 45.0;

/// What the lighting bakes should know of the things.
#[derive(Default)]
pub struct Shade {
    pub solid: Vec<([V3; 3], V3)>,
    pub leaves: Vec<([V3; 3], V3)>,
}

pub struct Written {
    pub meshes: usize,
    pub instances: usize,
    pub lamps: usize,
    pub shade: Shade,
}

/// Write the shapes, their instances, what cars hit and the lamps.
/// `layouts`: the containers that get the collision.
pub fn write(puts: &[Put], shapes: &Shapes, store: &Store, b: &mut SceneBuilder, layouts: &[String]) -> Result<Written> {
    let id = b.track.clone();
    let dir = store.out.join("static_mesh");
    std::fs::create_dir_all(dir.join("physics"))?;
    let mut w = Written { meshes: 0, instances: puts.len(), lamps: 0, shade: Shade::default() };
    // ---- one mesh per shape
    let mut by: BTreeMap<&str, Vec<&Put>> = BTreeMap::new();
    for p in puts {
        by.entry(&p.asset).or_default().push(p);
    }
    let names: BTreeMap<&str, String> = by.keys().map(|k| (*k, format!("lib_{}", crate::track::materials::safe(k)))).collect();
    let made: Vec<Result<()>> = by.par_iter().map(|(k, _)| {
        let s = shapes.have[*k].as_ref().unwrap();
        if s.stock.is_some() {
            return Ok(());
        }
        let tall = s.hi[1] - s.lo[1] >= crate::track::meshes::FAR_SHADOW_HEIGHT;
        let f = Flags { cast: true, far: tall, until: s.until, fade: s.plant, ..Default::default() };
        if let Some((bytes, ..)) = meshout::encode(&names[*k], &s.levels, f) {
            std::fs::write(dir.join(format!("{}.mesh", names[*k])), bytes)?;
        }
        Ok(())
    }).collect();
    for m in made {
        m?;
    }
    w.meshes = by.len();
    if !puts.is_empty() {
        b.container(CONTAINER, false);
    }
    // ---- the copies
    let mut walls: BTreeMap<(i32, i32), Buf> = BTreeMap::new();
    let mut lamps: BTreeMap<&str, Vec<csplights::Lamp>> = BTreeMap::new();
    for (k, list) in &by {
        let s = shapes.have[*k].as_ref().unwrap();
        let mut tiles: BTreeMap<(i32, i32), Vec<Inst>> = BTreeMap::new();
        for p in list {
            tiles.entry(((p.pos[0] / TILE).floor() as i32, (p.pos[2] / TILE).floor() as i32)).or_default().push(inst(p, s));
            for l in &s.lamps {
                lamps.entry(k).or_default().push(lamp(p.at(l.at), p.dir(l.dir), l.colour, l.range, l.cone, l.lumens, false));
            }
            if p.solid {
                collide(&mut walls, p, s);
            }
            if !p.far {
                shade(&mut w.shade, p, s, store);
            }
        }
        let reach = s.lo.iter().chain(&s.hi).fold(0f32, |a, x| a.max(x.abs()));
        for ((x, z), list) in tiles {
            let big = list.iter().flat_map(|i| i.scale).fold(1.0f32, f32::max);
            let path = match &s.stock {
                Some(k) => k.path.clone(),
                None => format!("content\\tracks\\{id}\\static_mesh\\{}.mesh", names[*k]),
            };
            let mut e = ismesh(&format!("{}_{x}_{z}", names[*k]), &path, &list, if s.until > 0.0 { s.until } else { 6000.0 }, reach * big);
            // (its collider field stays away: what cars hit is written apart)
            e.actor.1.remove(10);
            b.add(Some(CONTAINER), e);
        }
    }
    // ---- what cars hit
    for ((x, z), buf) in walls {
        for (i, part) in buf.idx.chunks(COLLIDER_TRIS * 3).enumerate() {
            let c = buf.compact(part);
            let name = format!("collider_props_{x}_{z}_{i}");
            let l = [Level { from: 0.0, parts: vec![(crate::track::meshes::COLLIDER_MATERIAL.to_string(), c)] }];
            let Some((bytes, lo, hi)) = meshout::encode(&name, &l, Flags { collider: true, ..Default::default() }) else { continue };
            std::fs::write(dir.join("physics").join(format!("{name}.mesh")), bytes)?;
            let path = format!("content\\tracks\\{id}\\static_mesh\\physics\\{name}.mesh");
            for c in layouts {
                b.add(Some(c), meshout::smesh(&name, &path, lo, hi, Some(WALL), true));
            }
        }
    }
    let groups: Vec<csplights::Group> = lamps.into_iter().map(|(k, lamps)| csplights::Group { name: format!("lamps_{k}"), lamps }).collect();
    let r = csplights::add_most(b, &groups, csplights::MANY);
    w.lamps = r.singles + r.instances;
    Ok(w)
}

/// For the editor: which meshes stand for a thing of the library, and how
/// they become its shape: path, turn (degrees), size, shift. Of a tree the
/// game's in the order `real_trees` rolls for them ("" = not on this map).
pub fn stand_ins(shapes: &Shapes, track: &str) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    let one = |id: &str| match shapes.have.get(id)?.as_ref()? {
        Shape { stock: Some(k), .. } => Some(serde_json::json!([k.path, k.turn, k.size, k.shift[0], k.shift[1], k.shift[2]])),
        _ => Some(serde_json::json!([format!("content\\tracks\\{track}\\static_mesh\\lib_{}.mesh", crate::track::materials::safe(id)), 0.0, 1.0, 0.0, 0.0, 0.0])),
    };
    for id in shapes.have.keys().filter(|k| !k.contains('#')) {
        let l: Vec<serde_json::Value> = match gamethings::trees(id) {
            Some(kinds) if shapes.game.is_some() => kinds.iter().map(|m| one(&format!("{id}#{m}")).unwrap_or(serde_json::json!(["", 0.0, 1.0, 0.0, 0.0, 0.0]))).collect(),
            _ => one(id).into_iter().collect(),
        };
        out.insert(id.clone(), l.into());
    }
    out.into()
}

/// One copy as the game places it.
fn inst(p: &Put, s: &Shape) -> Inst {
    let Some(k) = &s.stock else { return Inst { pos: p.pos, rot: euler_of(p.fwd, p.up), scale: p.scale } };
    let [x, y, z] = p.scale;
    let across = (k.turn / 90.0).round() as i32 % 2 != 0;
    Inst { pos: p.at(k.shift), rot: euler_of(p.dir(v::heading(k.turn)), p.dir([0.0, 1.0, 0.0])), scale: if across { [z, y, x] } else { p.scale }.map(|c| c * k.size) }
}

/// A light: `lumens` against the median street lamp of the game's tracks.
pub fn lamp(pos: V3, dir: V3, colour: [f32; 3], range: f32, cone: f32, lumens: f32, shadows: bool) -> csplights::Lamp {
    csplights::Lamp { pos, dir: (cone < 300.0).then_some(dir), colour, level: 0.045 * (lumens / 8000.0).clamp(0.02, 60.0), range, spot: cone.min(160.0), sharpness: 0.55, shadows, volumetric: false }
}

fn collide(walls: &mut BTreeMap<(i32, i32), Buf>, p: &Put, s: &Shape) {
    let b = walls.entry(((p.pos[0] / TILE).floor() as i32, (p.pos[2] / TILE).floor() as i32)).or_default();
    let add = |b: &mut Buf, c: &Buf| {
        // (mirrored by nothing: scales are positive)
        b.add(c, |q| p.at(q), |n| p.dir(n));
    };
    if let Some(m) = &s.solid_mesh {
        add(b, m);
    }
    for (lo, hi) in &s.solid {
        let mut c = Buf::default();
        c.cuboid(*lo, *hi, 1.0, [true; 6]);
        add(b, &c);
    }
}

fn shade(sh: &mut Shade, p: &Put, s: &Shape, store: &Store) {
    if s.plant {
        // a crown: its box as an eight-sided double cone
        let (h, r) = ((s.hi[1] - s.lo[1]), (s.hi[0] - s.lo[0]) * 0.40);
        if h < 2.0 {
            return;
        }
        let c = [0.0, h * 0.58, 0.0];
        let ring: Vec<V3> = (0..6).map(|k| { let a = k as f32 * 1.0472; p.at([r * a.cos(), c[1], r * a.sin()]) }).collect();
        let (top, bot) = (p.at([0.0, h * 0.98, 0.0]), p.at([0.0, h * 0.18, 0.0]));
        for k in 0..6 {
            let (a, d) = (ring[k], ring[(k + 1) % 6]);
            sh.leaves.push(([top, d, a], [0.08, 0.11, 0.04]));
            sh.leaves.push(([bot, a, d], [0.08, 0.11, 0.04]));
        }
        return;
    }
    let big = v::len(v::sub(s.hi, s.lo));
    if big < 2.5 {
        return;
    }
    let Some(l) = s.levels.last() else { return };
    for (m, b) in &l.parts {
        let a = store.info.get(&m.to_lowercase()).map(|i| (i.albedo, i.opaque)).unwrap_or((s.stock.as_ref().map_or([0.3; 3], |k| k.mean), true));
        if !a.1 {
            continue;
        }
        for t in b.idx.chunks_exact(3) {
            sh.solid.push(([0, 1, 2].map(|k| p.at(b.pos[t[k] as usize])), a.0));
        }
    }
}

/// The lights a map maker put down.
pub fn lights(p: &Project, b: &mut SceneBuilder) -> usize {
    let mut n = 0;
    for o in p.of_kind("light") {
        let colour = match o.more.get("color") {
            Some(serde_json::Value::String(s)) => u32::from_str_radix(s.trim_start_matches('#'), 16).map(super::paint::rgb).unwrap_or([1.0; 3]),
            _ => o.v3("color").map(|c| if c.iter().any(|x| *x > 1.0) { c.map(|x| x / 255.0) } else { c }).unwrap_or([1.0, 0.93, 0.82]),
        };
        let cone = o.f("cone").unwrap_or(360.0);
        // down unless it is tilted (pitch) or aimed (`look`)
        let dir = match o.v3("look") {
            Some(l) => v::norm(v::sub(l, o.pos)),
            None => {
                let mut t = Put::new("", o.pos, o.yaw);
                turn(&mut t, o.f("pitch").unwrap_or(90.0), 0.0);
                t.fwd
            }
        };
        let l = lamp(o.pos, dir, colour, o.f("radius").unwrap_or(20.0).clamp(1.0, 400.0), cone, o.f("lumens").unwrap_or(8000.0), o.b("shadows").unwrap_or(false));
        light(b, &format!("light_{}", o.id), &l, o.b("night_only") != Some(false));
        n += 1;
    }
    n
}

/// One light by itself; `night_only`: the game puts it out by day.
pub fn light(b: &mut SceneBuilder, name: &str, l: &csplights::Lamp, night_only: bool) {
    let mut d = csplights::light_data(l);
    if !night_only {
        // (LightData disable_auto_switch_off)
        d.set_varint(17, 1);
    }
    b.container(csplights::CONTAINER, false);
    b.declare(csplights::CONTAINER, "Light");
    let mut e = Entity::new(name, "Light", 101, d);
    e.position = l.pos;
    e.rotation = l.dir.map(csplights::rotation_for).unwrap_or([0.0; 3]);
    e.bounds = Some(([l.pos[0] - l.range, l.pos[2] - l.range], [l.pos[0] + l.range, l.pos[2] + l.range]));
    b.add(Some(csplights::CONTAINER), e);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turned_things_match_their_stored_rotation() {
        let mut t = Put::new("x", [10.0, 0.0, 5.0], 30.0);
        t.scale = [2.0, 1.0, 1.0];
        turn(&mut t, 10.0, 20.0);
        let m = crate::track::scene::matrix_of(euler_of(t.fwd, t.up));
        let p = [1.0, 2.0, 3.0];
        let q = [p[0] * 2.0, p[1], p[2]];
        let w = [0, 1, 2].map(|i| t.pos[i] + m[i][0] * q[0] + m[i][1] * q[1] + m[i][2] * q[2]);
        assert!(v::dist(w, t.at(p)) < 1e-3, "{w:?} {:?}", t.at(p));
        // positive pitch looks down, as a stored x rotation does
        assert!(t.fwd[1] < 0.0);
        let e = crate::track::scene::matrix_of([10.0, 0.0, 0.0]);
        assert!(e[1][2] < 0.0);
    }

    /// (the same numbers as in the editor's src/edit/things.rs
    /// a_wood_stands_as_the_builder_sets_it)
    #[test]
    fn a_wood_stands_as_the_editor_shows_it() {
        let flat = |h: f32| Ground::from_triangles(vec![crate::track::ground::Tri { v: [[-500.0, 0.0, -500.0], [-500.0, 0.0, 500.0], [500.0, 0.0, 500.0]], surface: 0 }, crate::track::ground::Tri { v: [[-500.0, 0.0, -500.0], [500.0, 0.0, 500.0], [500.0, 0.0, -500.0]], surface: 0 },
            // (a steep roof over one corner: nothing stands on it)
            crate::track::ground::Tri { v: [[-1.0, h, -1.0], [-1.0, h, 12.0], [12.0, h * 40.0, 12.0]], surface: 0 }], vec![true]);
        let dir = std::env::temp_dir();
        let o: Object = serde_json::from_value(serde_json::json!({"id": "w1", "kind": "scatter", "pos": [0, 0, 0], "yaw": 0, "assets": ["tree_oak", "bush"], "points": [[0, 0, 0], [40, 0, 0], [40, 0, 40], [0, 0, 40]], "per_100m2": 2.0, "seed": 1})).unwrap();
        let at = |g: &Ground| {
            let (mut sh, mut st, mut out) = (Shapes::new(&dir), Store::new("t", &dir, None), Vec::new());
            scatter(&mut out, &o, &mut sh, &mut st, g, &|_, _| 1.0e6);
            out.iter().map(|p| (p.pos[0], p.pos[2], p.asset.clone())).collect::<Vec<_>>()
        };
        let l = at(&flat(-9.0));
        assert_eq!(l.len(), 33);
        for (g, w) in l.iter().zip([(1.166, 2.519, "bush"), (13.745, 5.607, "bush"), (16.254, 6.669, "tree_oak"), (22.432, 0.377, "bush")]) {
            assert!((g.0 - w.0).abs() < 2e-3 && (g.1 - w.1).abs() < 2e-3 && g.2 == w.2, "{g:?} {w:?}");
        }
        // what changes in one corner moves nothing elsewhere
        let k = at(&flat(1.0));
        assert!(k.len() < 33 && k.iter().all(|p| l.contains(p)), "{} left", k.len());
    }

    #[test]
    fn a_row_joins_up() {
        let g = Ground::from_triangles(vec![crate::track::ground::Tri { v: [[-500.0, 0.0, -500.0], [-500.0, 0.0, 500.0], [500.0, 0.0, 500.0]], surface: 0 }, crate::track::ground::Tri { v: [[-500.0, 0.0, -500.0], [500.0, 0.0, 500.0], [500.0, 0.0, -500.0]], surface: 0 }], vec![true]);
        let dir = std::env::temp_dir();
        let mut sh = Shapes::new(&dir);
        let mut st = Store::new("t", &dir, None);
        let mut out = Vec::new();
        row(&mut out, "armco", &[[0.0, 0.0, 0.0], [0.0, 0.2, 50.0]], None, None, &mut sh, &mut st, &g);
        assert_eq!(out.len(), 13);
        // ends meet
        for w in out.windows(2) {
            assert!(v::dist(w[0].at([0.0, 0.0, 2.0]), w[1].at([0.0, 0.0, -2.0])) < 0.05);
        }
        // the front (+x) looks left of the row: +x for a row along +z
        assert!(v::sub(out[0].at([1.0, 0.0, 0.0]), out[0].pos)[0] > 0.9);
        let mut out = Vec::new();
        row(&mut out, "lamp", &[[0.0, 0.0, 0.0], [0.0, 0.0, 90.0]], None, None, &mut sh, &mut st, &g);
        assert_eq!(out.len(), 4);
        assert!(v::sub(out[1].at([0.0, 0.0, 1.0]), out[1].pos)[0] > 0.9);
    }
}
