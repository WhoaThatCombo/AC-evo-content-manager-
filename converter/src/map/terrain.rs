//! The ground of a new map.
//!
//! - **Shape** (`Land::height`): the painted heights, bent to the roads.
//!   Beside a road the ground keeps to the road's edge for a few metres and
//!   then runs back to its own height over the road's `shape_terrain`, wider
//!   where it has far to go, so cuttings and banks get slopes one can drive.
//! - **Mesh**: squares that halve towards the roads (down to about a metre),
//!   coarse where the ground is flat and far away. Under a road the ground is
//!   left out; at its edge it dips below the strip the road brings along
//!   (roadmesh.rs), which has the same material, so there is no seam.
//! - **Colour**: one large picture per 1024 m square with every ground kind
//!   in its colour, worn edges along the roads and rock on steep slopes; and
//!   a mask that says which fine pattern (grass, soil, rock or tarmac) lies
//!   where. The patterns are laid in metres from above.
//! - **Beyond the edge** the land runs on as hills and fields without
//!   collision, so no map ends in the sky.

use rayon::prelude::*;
use rustc_hash::FxHashMap;

use super::matout::Store;
use super::meshout::Buf;
use super::fields::Field;
use super::pads::Pads;
use super::paint::{mix, rgb, scale, C3};
use super::project::Ground;
use super::roads::{Edge, Index, Near};
use super::v::{self, fbm, noise, smooth, V3};
use super::water::{self, Water};
use crate::io::texture::{Fmt, Image};
use crate::track::pigment::VarMap;
use crate::track::textures::srgb;

/// Side of one picture square.
pub const TILE: f32 = 1024.0;
/// Side of one mesh.
pub const CHUNK: f32 = 256.0;
/// The strip a road lays beside itself is this wide.
pub const APRON: f32 = 3.2;
/// How far beyond the edge the far land runs.
const BEYOND: f32 = 5000.0;

pub const KINDS: usize = 9;

/// Colours of the ground kinds (project.rs PAINT order). The grass kinds are
/// as dark and as green as stock's: the ground alone has a linear
/// brightness of 0.084 at Brands Hatch, 0.088 at Monza, with its tufts 0.061
/// (0.039 at the Nurburgring), red over green 0.80 to 0.89. (Ours were 0.13
/// and 1.1: a bright straw yellow.)
const COLOUR: [u32; KINDS] = [0x4c5a32, 0x6a663f, 0x5e5142, 0x757067, 0x978662, 0x69655d, 0x4c4d50, 0x75726b, 0x383b24];
/// Which pattern a kind shows: 0 grass, 1 soil, 2 rock, 3 tarmac.
const PATTERN: [usize; KINDS] = [0, 0, 1, 1, 1, 2, 3, 3, 1];

/// The surface a car feels on a ground kind (surfaces.rs of this module).
pub const SURFACE: [&str; KINDS] = ["GRASS", "GRASS", "DIRT", "GRAVEL", "SAND", "ROCK", "OUT", "OUT", "GRASS"];

pub struct Land<'a> {
    pub ground: Ground,
    pub roads: &'a Index<'a>,
    /// the same for what lies right beside a road, much quicker
    beside: Index<'a>,
    /// level ground under buildings and parking places
    pub pads: Pads,
    pub fields: Vec<Field>,
    /// per road: the stretches it runs over the land on a bridge
    decks: Vec<Vec<(f32, f32)>>,
    /// per road: the stretches it runs through the land in a tunnel
    pub bores: Vec<Vec<(f32, f32)>>,
    /// the tunnels' ends: (road, distance, 1 = the tunnel begins, -1 = it
    /// ends there, place)
    pub mouths: Vec<(usize, f32, f32, V3)>,
    /// free of roads: nothing to bend to
    plain: bool,
    /// the ground is a track's that is there already (over.rs): beside a road
    /// on its tarmac there is nothing to lay
    pub given: bool,
    /// where a wall holds the land back beside a street
    pub walls: super::walls::Walls,
}

/// The ground at a point.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub y: f32,
    /// metres beyond the nearest paved edge (negative = under a road)
    pub out: f32,
}

/// Where a road marked as a bridge is really off the ground: a stretch from
/// a map may be marked far beyond its ends.
fn decks(r: &super::roads::BuiltRoad, g: &Ground) -> Vec<(f32, f32)> {
    const HIGH: f32 = 0.9;
    let mut out: Vec<(f32, f32)> = Vec::new();
    for &(a, b) in &r.bridges {
        let n = ((b - a) / 2.0).ceil().max(1.0) as usize;
        for k in 0..n {
            let (s, e) = (a + (b - a) * k as f32 / n as f32, a + (b - a) * (k + 1) as f32 / n as f32);
            let st = r.at((s + e) * 0.5);
            // (the higher edge's ground counts)
            let y = [-1.0f32, 0.0, 1.0].iter().map(|u| g.height(st.pos[0] + st.left[0] * u * st.half, st.pos[2] + st.left[2] * u * st.half)).fold(f32::NEG_INFINITY, f32::max);
            if st.pos[1] - y > HIGH {
                match out.last_mut() {
                    // (over a hump in between it stays a bridge)
                    Some(l) if s - l.1 < 12.0 => l.1 = e,
                    _ => out.push((s, e)),
                }
            }
        }
    }
    out.retain(|d| d.1 - d.0 > 3.0);
    out
}

/// Height of a tunnel's roof, outside, over the road.
pub const ROOF: f32 = 6.5;

/// Where a road marked as a tunnel really runs under the land: with less
/// than the roof's height of it over the road it lies in a cutting.
fn bores(r: &super::roads::BuiltRoad, g: &Ground) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    for &(a, b) in &r.tunnels {
        let n = ((b - a) / 1.0).ceil().max(1.0) as usize;
        for k in 0..n {
            let (s, e) = (a + (b - a) * k as f32 / n as f32, a + (b - a) * (k + 1) as f32 / n as f32);
            let st = r.at((s + e) * 0.5);
            let y = [-1.3f32, 0.0, 1.3].iter().map(|u| g.height(st.pos[0] + st.left[0] * u * st.half, st.pos[2] + st.left[2] * u * st.half)).fold(f32::INFINITY, f32::min);
            if y - st.pos[1] > ROOF + 0.2 {
                match out.last_mut() {
                    // (a dip in the hill is filled over the roof)
                    Some(l) if s - l.1 < 25.0 => l.1 = e,
                    _ => out.push((s, e)),
                }
            }
        }
    }
    // no closer to a road's end than its mouth needs
    out.iter_mut().for_each(|d| if !r.closed { *d = (d.0.max(6.0), d.1.min(r.length - 6.0)) });
    out.retain(|d| d.1 - d.0 > 12.0);
    out
}

/// So far a road says what ground lies beside it.
const BESIDE: f32 = 14.0;

/// How much more the nearer one of two roads counts that lie side by side at
/// different heights (the legs of a hairpin): on its own tarmac a road has
/// the ground to itself. 1 from the end of its strip on.
fn nearer(out: f32) -> f32 {
    (APRON / (out.max(0.0) + 0.1).min(APRON)).powi(4)
}

impl<'a> Land<'a> {
    pub fn new(ground: Ground, roads: &'a Index<'a>) -> Land<'a> {
        let decks = roads.roads.roads.iter().map(|r| decks(r, &ground)).collect();
        let bores: Vec<Vec<(f32, f32)>> = roads.roads.roads.iter().map(|r| bores(r, &ground)).collect();
        let mouths = bores.iter().enumerate().flat_map(|(i, l)| l.iter().flat_map(move |b| [(i, b.0, 1.0f32), (i, b.1, -1.0)])).map(|(i, s, d)| (i, s, d, roads.roads.roads[i].at(s).pos)).collect();
        Land { beside: Index::new(roads.roads, BESIDE.min(roads.reach)), decks, bores, mouths, ground, plain: roads.roads.roads.is_empty(), roads, pads: Pads::default(), fields: Vec::new(), given: false, walls: Vec::new() }
    }

    /// On a bridge at `s`: metres to its nearer end, and where that is.
    pub fn on_deck(&self, road: usize, s: f32) -> Option<(f32, f32)> {
        self.decks[road].iter().find(|b| s > b.0 && s < b.1).map(|b| if s - b.0 < b.1 - s { (s - b.0, b.0) } else { (b.1 - s, b.1) })
    }
    /// In a tunnel at `s`: metres to its nearer end.
    pub fn in_bore(&self, road: usize, s: f32) -> Option<f32> {
        self.bores[road].iter().find(|b| s > b.0 && s < b.1).map(|b| (s - b.0).min(b.1 - s))
    }
    /// Is the road under the land here (the first metre of a tunnel still
    /// lies open, behind the wall round its mouth)?
    fn buried(&self, n: &Near) -> bool {
        n.road.and_then(|r| self.in_bore(r, n.s)).map_or(false, |d| d > 1.0)
    }
    /// Metres to the nearest tunnel's end, seen from above.
    fn mouth(&self, x: f32, z: f32) -> f32 {
        self.mouths.iter().map(|m| (m.3[0] - x).hypot(m.3[2] - z)).fold(f32::INFINITY, f32::min)
    }
    pub(super) fn deck(&self, n: &Near) -> Option<(f32, f32)> {
        let i = n.road?;
        self.on_deck(i, n.s).map(|(d, e)| (d, self.roads.roads.roads[i].at(e).pos[1]))
    }

    /// Does a place lie in a tunnel's opening?
    fn across_mouth(&self, x: f32, z: f32) -> bool {
        self.mouths.iter().any(|&(r, s, dir, p)| {
            let st = self.roads.roads.roads[r].at(s);
            let d = [x - p[0], z - p[2]];
            let (a, u) = (d[0] * st.fwd[0] + d[1] * st.fwd[2], d[0] * st.left[0] + d[1] * st.left[2]);
            (-1.5..4.0).contains(&(a * dir)) && u.abs() < st.half + super::tunnel::WALK + 0.9
        })
    }

    /// How wide the ground is shaped beside a road; None = not at all.
    fn shape_of(&self, n: &Near) -> Option<f32> {
        match n.road {
            Some(r) => self.roads.roads.roads[r].def.shape_terrain.map_or(Some(12.0), |s| (s > 0.0).then_some(s)),
            None => Some(12.0),
        }
    }

    /// Does a wall hold the land back at a place beside a road? (0..1: how
    /// much of it is there)
    fn walled(&self, n: &Near, all: bool) -> f32 {
        let Some(r) = n.road else { return 0.0 };
        if n.out < 0.0 || n.out > super::walls::BACK + 30.0 {
            return 0.0;
        }
        if all {
            return super::walls::may(&self.roads.roads.roads[r]) as u8 as f32;
        }
        let Some(w) = self.walls.get(r) else { return 0.0 };
        w[(n.u <= 0.0) as usize].iter().map(|w| 1.0 - ((w.0 - n.s).max(n.s - w.1) / super::walls::LET_GO).clamp(0.0, 1.0)).fold(0.0, f32::max)
    }

    pub fn spot(&self, x: f32, z: f32) -> Spot {
        self.spot_with(x, z, false)
    }
    /// The land's height where every street had its walls.
    pub fn held(&self, x: f32, z: f32) -> f32 {
        self.spot_with(x, z, true).y
    }

    fn spot_with(&self, x: f32, z: f32, all: bool) -> Spot {
        use super::walls::{BACK, MOST, RISE};
        let own = self.ground.height(x, z);
        if self.plain {
            return Spot { y: self.pads.height(x, z, own, 1e6), out: 1e6 };
        }
        let (mut keep, mut sum, mut tot, mut out) = (1.0f32, 0.0f32, 0.0f32, 1e6f32);
        let mut cap = f32::INFINITY;
        let near = self.roads.near(x, z);
        // (how much of a wall, the street's height, metres beside it, which road)
        let mut wall: Option<(f32, f32, f32, Option<usize>)> = None;
        for n in &near {
            if self.buried(n) {
                continue;
            }
            if let Some((ds, end)) = self.deck(n) {
                // under a bridge the land is left alone; only the banks its
                // two ends stand on run out under it
                let d = ds.hypot(n.out.max(0.0));
                let edge = end - 0.35 * smooth(0.0, 1.5, ds);
                // (as wide as beside the road at first)
                let beside = self.shape_of(n).unwrap_or(3.0).max(1.9 * (edge - own).abs()).min(62.0);
                let wide = v::lerp(beside, (1.6 * (edge - own).abs()).clamp(3.0, 40.0), smooth(0.0, 9.0, ds));
                let w = 1.0 - smooth(APRON - 0.6, APRON - 0.6 + wide, d);
                if w > 0.0 {
                    keep *= 1.0 - w;
                    let k = w * w / (1.0001 - w) + 1e-4;
                    sum += k.min(400.0) * edge;
                    tot += k.min(400.0);
                }
                continue;
            }
            let Some(shape) = self.shape_of(n) else {
                // a bridge, or a road laid on the ground as it is: only never
                // poke through it
                if n.out < 0.6 && own > n.y - 0.25 && own < n.y + 1.2 {
                    cap = cap.min(n.y - 0.25);
                    out = out.min(n.out);
                }
                continue;
            };
            let edge = n.y - 0.02 * n.out.clamp(0.0, 4.0);
            let wide = shape.max(1.9 * (edge - own).abs()).min(62.0);
            let mut w = 1.0 - smooth(APRON - 0.6, APRON - 0.6 + wide, n.out);
            out = out.min(n.out);
            let hold = if all || !self.walls.is_empty() { self.walled(n, all) } else { 0.0 };
            if hold > 0.0 {
                w = v::lerp(w, 1.0 - ((n.out - RISE) / (BACK - RISE)).clamp(0.0, 1.0), hold);
                if wall.map_or(true, |o| n.out < o.2) {
                    wall = Some((hold, edge, n.out, n.road));
                }
            }
            if w <= 0.0 {
                continue;
            }
            keep *= 1.0 - w;
            let k = (w * w / (1.0001 - w) + 1e-4) * nearer(n.out);
            sum += k * edge;
            tot += k;
        }
        let y = if tot > 0.0 { own * keep + sum / tot * (1.0 - keep) } else { own };
        let y = match wall {
            // (no wall is higher than that: above it a slope)
            Some((hold, edge, d, road)) => {
                let over = near.iter().filter(|n| n.road != road && n.y > edge + 1.3 && !self.buried(n)).map(|n| n.out).fold(f32::INFINITY, f32::min);
                v::lerp(y, y.min(edge + MOST + 1.1 * (d - BACK).max(0.0)), hold * smooth(7.0, 16.0, over))
            }
            None => y,
        };
        let mut y = self.pads.height(x, z, y, out - wall.map_or(0.0, |w| (RISE - APRON + 0.2) * w.0)).min(cap);
        if let Some((hold, edge, d, road)) = wall {
            // before the wall the street's own ground, whatever pulls at it
            let front = 1.0 - ((d - RISE) / (BACK - RISE)).clamp(0.0, 1.0);
            let other = near.iter().filter(|n| n.road != road && !self.buried(n)).map(|n| n.out).fold(f32::INFINITY, f32::min);
            y = v::lerp(y, edge, hold * front * smooth(0.5, 2.6, other));
        }
        // the deck's own height is free of it
        for n in near.iter().filter(|n| n.out < 0.9 && self.deck(n).is_some()) {
            if y > n.y - 1.4 {
                out = out.min(n.out);
                y = y.min(n.y - 0.35);
            }
        }
        // the hill stays over a tunnel's roof
        for n in near.iter().filter(|n| n.out < 1.5 && self.buried(n)) {
            y = y.max(n.y + ROOF + 0.3);
        }
        Spot { y, out }
    }

    pub fn height(&self, x: f32, z: f32) -> f32 {
        self.spot(x, z).y
    }

    /// How deep the ground mesh lies under the strips and roads.
    fn sink(out: f32) -> f32 {
        if out >= APRON - 0.2 { 0.0 } else { 0.10 * smooth(APRON - 0.2, APRON - 1.4, out) + 0.30 * smooth(1.2, -0.3, out) }
    }

    /// The field a point lies in and how far inside.
    pub fn field_at(&self, x: f32, z: f32) -> Option<(&Field, f32)> {
        self.fields.iter().map(|f| (f, f.depth(x, z))).find(|f| f.1 > 0.0)
    }

    /// The field at a point and how much of it shows (0..1).
    fn field(&self, x: f32, z: f32, out: f32) -> Option<(&Field, f32)> {
        let (f, d) = self.field_at(x, z)?;
        let e = 0.7 * noise(x / 2.1, z / 2.1, 73);
        let k = smooth(0.1, 1.5, d + e) * smooth(3.2, 5.0, out + e) * smooth(0.3, 2.5, self.pads.out(x, z) + e);
        (k > 0.0).then_some((f, k))
    }

    pub fn normal(&self, x: f32, z: f32, d: f32) -> V3 {
        v::norm([self.height(x - d, z) - self.height(x + d, z), 2.0 * d, self.height(x, z - d) - self.height(x, z + d)])
    }

    /// What water lays at a place (not on a road's bank in it).
    fn wet(&self, x: f32, z: f32) -> Option<u8> {
        let k = self.ground.wet(x, z)?;
        let q = self.ground.water.as_ref()?.at(x, z)?;
        // (sand is what lies under water, not what was filled up)
        let over = self.height(x, z) - q.level;
        if over < 0.0 { Some(k) } else { (over < 0.8 && q.depth < 1.0).then_some(super::project::SHORE) }
    }

    /// The ground kind at a point: painted, or what the road lays beside it.
    pub fn kind(&self, x: f32, z: f32) -> u8 {
        let own = if let Some(k) = self.wet(x, z) { k } else { match self.fields.iter().find(|f| f.depth(x, z) > 0.0) {
            Some(f) if self.pads.out(x, z) > 1.0 => f.crop.kind(),
            _ => self.ground.kind(x, z),
        } };
        if let Some(k) = self.pads.kind(x, z, 0.5 * noise(x * 0.8, z * 0.8, 72)) {
            return k;
        }
        if self.plain {
            return own;
        }
        let mut best = (f32::INFINITY, own);
        for n in self.beside.near(x, z) {
            let Some(ri) = n.road else { continue };
            let r = &self.roads.roads.roads[ri];
            if n.out < 0.0 || n.out > BESIDE || self.deck(&n).is_some() || self.buried(&n) {
                continue;
            }
            // (paved up to the wall)
            if n.out < super::walls::RISE && n.out < best.0 && !self.walls.is_empty() && r.edge(&r.at(n.s), n.u > 0.0) == Edge::Concrete && self.walled(&n, false) > 0.5 && !(super::street::parking(r) && n.out < super::street::PARK) {
                best = (n.out, 7);
                continue;
            }
            // a lane to park in, the pavement behind it
            if super::street::parking(r) {
                let k = if n.out < super::street::PARK { 6 } else { 7 };
                if n.out < super::street::PARK + 2.2 && n.out < best.0 {
                    best = (n.out, k);
                }
                continue;
            }
            let wide = r.def.extra.get("edge_width").and_then(|x| x.as_f64()).map(|x| x as f32).unwrap_or(if r.race { 9.0 } else { 1.6 });
            let k = match r.edge(&r.at(n.s), n.u > 0.0) {
                Edge::Gravel => 3,
                Edge::Dirt => 2,
                Edge::Sand => 4,
                Edge::Concrete => 7,
                Edge::Asphalt => 6,
                _ => continue,
            };
            let ragged = if k >= 6 { 0.0 } else { 0.35 * noise(x * 0.35, z * 0.35, 71) };
            if n.out < wide + ragged * wide.min(3.0) && n.out < best.0 {
                best = (n.out, k);
            }
        }
        best.1
    }
}

/// A finished piece of ground.
pub struct Chunk {
    pub name: String,
    /// picture square it belongs to
    pub tile: (i32, i32),
    pub surface: &'static str,
    pub buf: Buf,
}

pub fn tile_of(x: f32, z: f32) -> (i32, i32) {
    ((x / TILE).floor() as i32, (z / TILE).floor() as i32)
}

/// A picture shows this share more on every side than its square: in its
/// smaller levels the far side would show through at the edges, a line across
/// the land.
const RIM: f32 = 1.0 / 64.0;

/// Texture position of a point in its picture square.
pub fn uv_of(t: (i32, i32), x: f32, z: f32) -> [f32; 2] {
    let f = |v: f32, t: i32| 0.5 + (v / TILE - t as f32 - 0.5) * (1.0 - 2.0 * RIM);
    [f(x, t.0), f(z, t.1)]
}

/// The point a picture's position shows.
fn at_uv(t: (i32, i32), u: f32, w: f32) -> (f32, f32) {
    let f = |v: f32, t: i32| (t as f32 + 0.5 + (v - 0.5) / (1.0 - 2.0 * RIM)) * TILE;
    (f(u, t.0), f(w, t.1))
}

/// Where the strips beside the roads lie (roadmesh.rs), by cells of 40 cm.
#[derive(Default)]
pub struct Strips(rustc_hash::FxHashSet<(i32, i32)>);

impl Strips {
    const CELL: f32 = 0.4;
    fn of<'b>(bufs: impl Iterator<Item = &'b Buf>) -> Strips {
        let mut s = Strips::default();
        for b in bufs {
            for t in b.idx.chunks_exact(3) {
                let p = [0, 1, 2].map(|i| b.pos[t[i] as usize]);
                let n = (v::flat(p[0], p[1]).max(v::flat(p[1], p[2])).max(v::flat(p[2], p[0])) / (Self::CELL * 0.7)).ceil().clamp(1.0, 60.0) as i32;
                for i in 0..=n {
                    for j in 0..=n - i {
                        let (a, c) = (i as f32 / n as f32, j as f32 / n as f32);
                        let q = |k: usize| p[0][k] + (p[1][k] - p[0][k]) * a + (p[2][k] - p[0][k]) * c;
                        s.0.insert(((q(0) / Self::CELL).floor() as i32, (q(2) / Self::CELL).floor() as i32));
                    }
                }
            }
        }
        s
    }
    /// The strips among the parts of the roads.
    pub fn among(parts: &[super::roadmesh::Part]) -> Strips {
        Strips::of(parts.iter().filter(|p| ["side_", "corner_", "end_"].iter().any(|k| p.name.starts_with(k))).map(|p| &p.buf))
    }
    /// Does one lie at a place `out` of the road's edge, or right beside it?
    /// Under the road: does one begin at the edge there?
    fn at(&self, x: f32, z: f32, out: f32) -> bool {
        let (i, j) = ((x / Self::CELL).floor() as i32, (z / Self::CELL).floor() as i32);
        let r = 1 + ((-out).max(0.0) / Self::CELL).ceil() as i32;
        (-r..=r).any(|a| (-r..=r).any(|b| self.0.contains(&(i + a, j + b))))
    }
}

/// The ground meshes.
pub fn mesh(land: &Land, strips: &Strips) -> Vec<Chunk> {
    // (where no strip covers it the ground itself goes to the road's edge: it
    // used to lie up to 35 cm lower there, a hole at many a crossing's corner)
    let sink = |x: f32, z: f32, out: f32| -> f32 {
        let s = Land::sink(out);
        if s > 0.02 && out > -1.3 && !strips.at(x, z, out) { s.min(if out < 0.05 { 0.07 } else { 0.02 }) } else { s }
    };
    let g = &land.ground;
    // the finest square: about a metre
    let fine = ((g.cell / 1.3).log2().ceil().max(0.0)) as u32;
    let unit = g.cell / (1u32 << fine) as f32;
    // the coarsest: 32 m
    let up = ((32.0 / g.cell).log2().floor().max(0.0)) as u32;
    let root = 1i64 << (fine + up);
    let (wx, wz) = ((g.nx as i64 - 1) << fine, (g.nz as i64 - 1) << fine);
    let pos = |i: i64, j: i64| (g.x0 + i as f32 * unit, g.z0 + j as f32 * unit);
    // ---- the squares
    let roots: Vec<(i64, i64)> = (0..(wz + root - 1) / root).flat_map(|j| (0..(wx + root - 1) / root).map(move |i| (i * root, j * root))).collect();
    let leaves: Vec<(i64, i64, i64)> = roots.par_iter().flat_map_iter(|&(i, j)| {
        let mut out = Vec::new();
        let mut todo = vec![(i, j, root)];
        while let Some((i, j, s)) = todo.pop() {
            if i >= wx || j >= wz {
                continue;
            }
            let size = s as f32 * unit;
            let (x, z) = pos(i, j);
            let c = land.spot(x + size / 2.0, z + size / 2.0);
            let near = c.out - size * 0.71;
            let mut split = i + s > wx || j + s > wz;
            if !split && s > 1 && c.out < 1e5 {
                let want = if near < 3.6 { unit } else if near < 9.0 { unit * 2.0 } else if near < 26.0 { unit * 4.0 } else { f32::INFINITY };
                split = size > want * 1.01;
            }
            if !split && s > 1 && !land.mouths.is_empty() {
                // the wall round a tunnel's mouth hides a cliff a metre thick
                split = land.mouth(x + size / 2.0, z + size / 2.0) - size * 0.71 < 30.0 && size > unit * 1.01;
            }
            if !split && s > 1 && !land.pads.list.is_empty() {
                // fine round level ground, not inside it
                let d = land.pads.out(x + size / 2.0, z + size / 2.0);
                let want = if d < -size * 0.75 { f32::INFINITY } else if d - size * 0.71 < 1.0 { unit } else if d - size * 0.71 < 14.0 { unit * 2.0 } else { f32::INFINITY };
                split = size > want * 1.01;
            }
            if let (Some(w), false) = (&g.water, split || s == 1) {
                // the banks: about two metres, a stream's channel one
                if let Some(q) = w.at(x + size / 2.0, z + size / 2.0) {
                    let (near, want) = if w.bodies[q.body].is_stream() { (-q.depth - size * 0.71 < 2.5, unit) } else { (q.depth.abs() - size * 0.71 < 7.0, unit * 2.0) };
                    split = near && size > want * 1.01;
                }
            }
            if !split && size > g.cell * 1.01 {
                // coarse only where the grid's own points lie on it
                let h = |a: f32, b: f32| g.height(x + a * size, z + b * size);
                let (h00, h10, h01, h11) = (h(0.0, 0.0), h(1.0, 0.0), h(0.0, 1.0), h(1.0, 1.0));
                let n = (size / g.cell).round() as i32;
                split = (0..=n).any(|b| (0..=n).any(|a| {
                    let (u, w) = (a as f32 / n as f32, b as f32 / n as f32);
                    let flat = h00 * (1.0 - u) * (1.0 - w) + h10 * u * (1.0 - w) + h01 * (1.0 - u) * w + h11 * u * w;
                    (h(u, w) - flat).abs() > 0.12
                })) || (land.roads.reach < 1e5 && c.out < 1e5);
            }
            if split && s > 1 {
                let k = s / 2;
                todo.extend([(i, j, k), (i + k, j, k), (i, j + k, k), (i + k, j + k, k)]);
            } else if split {
                continue;
            } else {
                out.push((i, j, s));
            }
        }
        out
    }).collect();
    // ---- every corner there is
    let mut corner: FxHashMap<(i64, i64), Spot> = FxHashMap::default();
    for &(i, j, s) in &leaves {
        for c in [(i, j), (i + s, j), (i, j + s), (i + s, j + s)] {
            corner.entry(c).or_insert(Spot { y: 0.0, out: 0.0 });
        }
    }
    let keys: Vec<(i64, i64)> = corner.keys().copied().collect();
    let spots: Vec<Spot> = keys.par_iter().map(|&(i, j)| {
        let (x, z) = pos(i, j);
        let s = land.spot(x, z);
        Spot { y: s.y - sink(x, z, s.out), out: s.out }
    }).collect();
    for (k, s) in keys.iter().zip(spots) {
        corner.insert(*k, s);
    }
    // ---- triangles, by chunk and surface
    let mut groups: FxHashMap<((i32, i32), &'static str), Vec<(i64, i64, i64)>> = FxHashMap::default();
    let named: Vec<((i32, i32), &'static str)> = leaves.par_iter().map(|&(i, j, s)| {
        let (x, z) = pos(i, j);
        let h = s as f32 * unit / 2.0;
        (((( x + h) / CHUNK).floor() as i32, ((z + h) / CHUNK).floor() as i32), SURFACE[land.kind(x + h, z + h) as usize])
    }).collect();
    for (l, k) in leaves.iter().zip(named) {
        groups.entry(k).or_default().push(*l);
    }
    let mut list: Vec<_> = groups.into_iter().collect();
    list.sort_by(|a, b| a.0.cmp(&b.0));
    list.into_par_iter().filter_map(|(((cx, cz), surface), mut ls)| {
        ls.sort();
        let tile = (cx.div_euclid((TILE / CHUNK) as i32), cz.div_euclid((TILE / CHUNK) as i32));
        let mut b = Buf::default();
        let mut have: FxHashMap<(i64, i64), u32> = FxHashMap::default();
        let vert = |b: &mut Buf, have: &mut FxHashMap<(i64, i64), u32>, c: (i64, i64), size: f32| -> u32 {
            *have.entry(c).or_insert_with(|| {
                let (x, z) = pos(c.0, c.1);
                b.vert([x, corner[&c].y, z], land.normal(x, z, (size * 0.5).clamp(0.6, 6.0)), uv_of(tile, x, z))
            })
        };
        for (i, j, s) in ls {
            let ring = [(i, j), (i, j + s), (i + s, j + s), (i + s, j)];
            // under a road nothing shows
            if ring.iter().all(|c| corner[c].out < -1.2) {
                continue;
            }
            let size = s as f32 * unit;
            // the mouth of a tunnel is open: the cliff's faces across it go
            if !land.mouths.is_empty() && size < 3.0 {
                let y = ring.map(|c| corner[&c].y);
                let (lo, hi) = (y.iter().fold(f32::INFINITY, |a, b| a.min(*b)), y.iter().fold(f32::NEG_INFINITY, |a, b| a.max(*b)));
                let (x, z) = pos(i, j);
                if hi - lo > 2.0 && land.across_mouth(x + size / 2.0, z + size / 2.0) {
                    continue;
                }
            }
            // corners of smaller neighbours on the sides
            let mut rim: Vec<(i64, i64)> = Vec::with_capacity(8);
            for k in 0..4 {
                let (a, e) = (ring[k], ring[(k + 1) % 4]);
                let d = ((e.0 - a.0).signum(), (e.1 - a.1).signum());
                rim.push(a);
                for t in 1..s {
                    let c = (a.0 + d.0 * t, a.1 + d.1 * t);
                    if corner.contains_key(&c) {
                        rim.push(c);
                    }
                }
            }
            let ids: Vec<u32> = rim.iter().map(|c| vert(&mut b, &mut have, *c, size)).collect();
            if ids.len() == 4 {
                // the diagonal that follows the ground
                let y = [0, 1, 2, 3].map(|k| corner[&ring[k]].y);
                if (y[0] - y[2]).abs() <= (y[1] - y[3]).abs() {
                    b.tri(ids[0], ids[1], ids[2]);
                    b.tri(ids[0], ids[2], ids[3]);
                } else {
                    b.tri(ids[0], ids[1], ids[3]);
                    b.tri(ids[1], ids[2], ids[3]);
                }
            } else {
                let (x, z) = pos(i, j);
                let (x, z) = (x + size / 2.0, z + size / 2.0);
                let sp = land.spot(x, z);
                let c = b.vert([x, sp.y - sink(x, z, sp.out), z], land.normal(x, z, (size * 0.5).clamp(0.6, 6.0)), uv_of(tile, x, z));
                for k in 0..ids.len() {
                    b.tri(c, ids[k], ids[(k + 1) % ids.len()]);
                }
            }
        }
        (!b.is_empty()).then(|| Chunk { name: format!("ground_{}_{cx}_{cz}", surface.to_lowercase()), tile, surface, buf: b })
    }).collect()
}

/// The colour of a ground kind at a point, before wear.
fn colour(kind: usize, x: f32, z: f32) -> C3 {
    let big = fbm(x / 190.0, z / 190.0, 4, 401 + kind as u32);
    let mid = fbm(x / 23.0, z / 23.0, 4, 421 + kind as u32);
    let small = fbm(x / 3.1, z / 3.1, 3, 441 + kind as u32);
    let c = rgb(COLOUR[kind]);
    let t = 1.0 + 0.16 * big + 0.12 * mid + 0.09 * small;
    match kind {
        // meadows: greener in the hollows, straw where it is dry
        0 | 1 => {
            // tufts of a dark green, dry stalks and thin places among them,
            // a step or two across: what stock's lawns are made of near the car
            let tuft = smooth(-0.1, 0.5, noise(x / 1.7, z / 1.7, 471) + 0.5 * fbm(x / 6.5, z / 6.5, 3, 472));
            let dry = smooth(0.12, 0.62, noise(x / 2.6, z / 2.6, 473) + 0.7 * mid + 0.5 * big);
            let thin = smooth(0.48, 0.8, noise(x / 1.4, z / 1.4, 474) + 0.6 * fbm(x / 9.0, z / 9.0, 3, 475));
            let (other, share) = if kind == 0 { (rgb(0x6b683f), 0.08 + 0.45 * big + 0.3 * mid) } else { (rgb(0x4f5a34), 0.2 + 0.8 * big + 0.5 * mid) };
            let q = mix(scale(c, t), scale(other, t), share.clamp(0.0, 0.6));
            let q = mix(q, scale(rgb(0x3a4c22), t), 0.55 * tuft);
            let q = mix(q, scale(rgb(0x837c52), t), 0.42 * dry * (1.0 - 0.6 * tuft));
            mix(q, scale(rgb(0x675b45), t), 0.5 * thin)
        }
        8 => mix(scale(c, t), scale(rgb(0x453a2e), t), (0.22 + 0.7 * mid + 0.4 * big).clamp(0.0, 0.75)),
        6 | 7 => {
            // laid in strips, patched and stained
            let strip = 0.05 * noise((x / 4.0).floor() * 3.7, (z / 40.0).floor() * 1.3, 7);
            let stain = smooth(0.25, 0.65, fbm(x / 5.0, z / 5.0, 4, 463));
            mix(scale(c, 1.0 + 0.10 * big + 0.05 * small + strip), scale(c, 0.6), 0.35 * stain)
        }
        _ => scale(c, t),
    }
}

/// The ground's height and the way to the nearest road over a picture square,
/// taken every metre once and read in between: asking the roads for each of
/// four million points, six times over, was most of a build.
struct Relief {
    x0: f32,
    z0: f32,
    step: f32,
    n: usize,
    y: Vec<f32>,
    out: Vec<f32>,
}

impl Relief {
    fn new(land: &Land, t: (i32, i32), step: f32) -> Relief {
        let m = RIM * TILE + 3.0 * step;
        let (x0, z0) = (t.0 as f32 * TILE - m, t.1 as f32 * TILE - m);
        let n = ((TILE + 2.0 * m) / step).ceil() as usize + 2;
        let l: Vec<Spot> = (0..n * n).into_par_iter().map(|k| land.spot(x0 + (k % n) as f32 * step, z0 + (k / n) as f32 * step)).collect();
        Relief { x0, z0, step, n, y: l.iter().map(|s| s.y).collect(), out: l.iter().map(|s| s.out).collect() }
    }
    fn at(&self, v: &[f32], x: f32, z: f32) -> f32 {
        let (u, w) = (((x - self.x0) / self.step).clamp(0.0, self.n as f32 - 1.001), ((z - self.z0) / self.step).clamp(0.0, self.n as f32 - 1.001));
        let (a, b) = (u as usize, w as usize);
        let (f, g) = (u - a as f32, w - b as f32);
        let k = b * self.n + a;
        (v[k] * (1.0 - f) + v[k + 1] * f) * (1.0 - g) + (v[k + self.n] * (1.0 - f) + v[k + self.n + 1] * f) * g
    }
    fn normal(&self, x: f32, z: f32) -> V3 {
        let d = self.step * 1.5;
        v::norm([self.at(&self.y, x - d, z) - self.at(&self.y, x + d, z), 2.0 * d, self.at(&self.y, x, z - d) - self.at(&self.y, x, z + d)])
    }
}

/// Paint the large picture and the pattern mask of a square. Returns the
/// material's archive path and its colours for the grass and the bakes.
pub fn paint(land: &Land, t: (i32, i32), store: &mut Store) -> (String, Option<VarMap>) {
    let near = land.roads.roads.roads.iter().any(|r| r.line.iter().any(|s| {
        let q = [s.pos[0] / TILE - t.0 as f32, s.pos[2] / TILE - t.1 as f32];
        q.iter().all(|x| *x > -0.06 && *x < 1.06)
    }));
    let n: usize = match (near, store.quick) { (true, false) => 2048, (true, true) => 1024, (_, false) => 512, _ => 256 };
    let relief = Relief::new(land, t, if !near { 4.0 } else if store.quick { 2.0 } else { 1.0 });
    let g = &land.ground;
    let rows: Vec<(Vec<C3>, Vec<[f32; 4]>)> = (0..n).into_par_iter().map(|j| {
        let (mut cs, mut ws) = (Vec::with_capacity(n), Vec::with_capacity(n));
        for i in 0..n {
            let (x, z) = at_uv(t, (i as f32 + 0.5) / n as f32, (j as f32 + 0.5) / n as f32);
            // the painted kinds, their borders ragged
            let r = g.cell.min(8.0);
            let (qx, qz) = (x + r * (0.7 * fbm(x / 7.0, z / 7.0, 3, 481) + 0.9 * noise(x / 26.0, z / 26.0, 483)), z + r * (0.7 * fbm(x / 7.0, z / 7.0, 3, 482) + 0.9 * noise(x / 26.0, z / 26.0, 484)));
            let mut w = [0f32; KINDS];
            let (fx, fz) = (((qx - g.x0) / g.cell).clamp(0.0, g.nx as f32 - 1.001), ((qz - g.z0) / g.cell).clamp(0.0, g.nz as f32 - 1.001));
            let (a, b) = (fx as usize, fz as usize);
            let (u, k) = (smooth(0.0, 1.0, fx.fract()), smooth(0.0, 1.0, fz.fract()));
            for (da, db, s) in [(0, 0, (1.0 - u) * (1.0 - k)), (1, 0, u * (1.0 - k)), (0, 1, (1.0 - u) * k), (1, 1, u * k)] {
                w[g.paint[(b + db).min(g.nz - 1) * g.nx + (a + da).min(g.nx - 1)] as usize] += s;
            }
            let mut own = land.ground.kind(x, z);
            if let Some(k) = land.wet(x, z) {
                w = [0.0; KINDS];
                w[k as usize] = 1.0;
                own = k;
            }
            let sp = Spot { y: 0.0, out: relief.at(&relief.out, x, z) };
            let field = land.field(x, z, sp.out);
            // (roads lay nothing farther out than that)
            let road = if sp.out < 16.0 || land.pads.out(x, z) < 1.0 { land.kind(x, z) } else { own };
            // (a field's own kind is only what cars feel)
            if road != own && (field.is_none() || matches!(road, 6 | 7)) && !land.field_at(x, z).map_or(false, |f| f.0.crop.kind() == road) {
                w = [0.0; KINDS];
                w[road as usize] = 1.0;
            }
            // rock shows where grass cannot hold
            let nn = relief.normal(x, z);
            let steep = smooth(0.80, 0.66, nn[1] + 0.05 * noise(x / 4.0, z / 4.0, 91));
            if steep > 0.0 {
                let soft: f32 = [0, 1, 2, 8].iter().map(|k| w[*k]).sum();
                for k in [0, 1, 2, 8] {
                    w[k] *= 1.0 - steep;
                }
                w[5] += soft * steep;
            }
            let mut c = [0.0; 3];
            let mut p = [0f32; 4];
            for k in 0..KINDS {
                if w[k] > 0.004 {
                    let q = colour(k, x, z);
                    c = [0, 1, 2].map(|i| c[i] + q[i] * w[k]);
                    p[PATTERN[k]] += w[k];
                }
            }
            if let Some((f, k)) = field {
                c = mix(c, f.colour(x, z), k);
                let q = PATTERN[f.crop.kind() as usize];
                for (i, w) in p.iter_mut().enumerate() {
                    *w = *w * (1.0 - k) + if i == q { k } else { 0.0 };
                }
            }
            // the verge: bare earth where wheels cut the corner
            let grass = w[0] + w[1] + w[8];
            if sp.out < 3.0 && grass > 0.0 {
                let e = sp.out + 0.45 * fbm(x / 1.7, z / 1.7, 3, 495) + 0.5 * fbm(x / 14.0, z / 14.0, 2, 496);
                let bare = grass * smooth(0.95, 0.1, e);
                c = mix(c, scale(rgb(0x5f5442), 1.0 + 0.15 * noise(x, z, 497)), 0.85 * bare);
                p[1] += bare;
                p[0] *= 1.0 - bare;
            }
            // hollows hold damp, ridges dry out
            cs.push(c);
            ws.push(p);
        }
        (cs, ws)
    }).collect();
    // which patterns the square needs: grass and soil, and rock or tarmac
    let mut tot = [0f64; 4];
    for (_, w) in &rows {
        for p in w {
            for k in 0..4 {
                tot[k] += p[k] as f64;
            }
        }
    }
    let third = if tot[3] > tot[2] { 3 } else { 2 };
    let mut mean = [0f64; 3];
    for c in rows.iter().flat_map(|r| &r.0) {
        for k in 0..3 {
            mean[k] += c[k] as f64;
        }
    }
    let img: Vec<u8> = rows.par_iter().flat_map_iter(|r| r.0.iter().flat_map(|c| [srgb(c[0].clamp(0.0, 1.0)), srgb(c[1].clamp(0.0, 1.0)), srgb(c[2].clamp(0.0, 1.0)), 255])).collect();
    let mask: Vec<u8> = rows.par_iter().flat_map_iter(|r| r.1.iter().flat_map(|w| {
        // the one left out wears the soil's pattern
        let q = [w[0], w[1] + if third == 3 { w[2] } else { w[3] }, w[third]];
        let s: f32 = q.iter().sum::<f32>().max(1e-3);
        [(q[0] / s * 255.0) as u8, (q[1] / s * 255.0) as u8, (q[2] / s * 255.0) as u8, 255]
    })).collect();
    drop(rows);
    let mean = mean.map(|x| (x / (n * n) as f64) as f32);
    let stem = format!("ground_{}_{}", t.0, t.1);
    let img = Image { w: n as u32, h: n as u32, px: img };
    let var = VarMap::new(&img, 1024);
    let pic = store.plain(&stem, img, mean, [TILE; 2]);
    let m = Image { w: n as u32, h: n as u32, px: mask };
    let m = if near { crate::io::texture::half(&m, false) } else { m };
    let mask = store.image(&format!("{stem}_mask"), m, Fmt::Bc7Linear, false);
    let path = store.layered(&format!("grass_{stem}"), &pic, [1.0; 3], [Some(("det_grass", 2.4)), Some(("det_soil", 2.0)), Some(if third == 3 { ("det_asphalt", 1.6) } else { ("det_rock", 5.0) })], &mask, 0.92);
    (path, var)
}

/// The colour of the ground at a point as it is painted, roughly (for the
/// map's picture).
pub fn seen(land: &Land, x: f32, z: f32) -> C3 {
    let r = land.ground.cell.min(6.0);
    let (qx, qz) = (x + r * fbm(x / 7.0, z / 7.0, 3, 481), z + r * fbm(x / 7.0, z / 7.0, 3, 482));
    let out = land.spot(x, z).out;
    if let Some((f, k)) = land.field(x, z, out) {
        if k > 0.5 {
            return f.colour(x, z);
        }
    }
    if land.ground.water.as_ref().map_or(false, |w| out > 0.0 && w.depth(x, z) > 0.0) {
        return rgb(WATER);
    }
    // (what a road lays beside itself has its own edge)
    let k = land.kind(x, z);
    colour(if k != land.ground.kind(x, z) { k } else { land.ground.kind(qx, qz) } as usize, x, z)
}

/// Water as seen from above: what its picture mirrors of the sky too.
const WATER: u32 = 0x4f6d7c;

/// The sheets of the map's lakes, rivers and streams, and the roads that lie
/// lower than the water beside them (road, where): there is none on those.
pub fn waters(land: &Land, w: &Water) -> (Vec<(String, Buf)>, Vec<(usize, V3)>) {
    let low: std::sync::Mutex<std::collections::BTreeMap<usize, V3>> = Default::default();
    let skip = |x: f32, z: f32, level: f32, r: f32| {
        let n = land.roads.near(x, z).into_iter().find(|n| n.road.is_some() && n.out < 1.5 + r && n.y < level + 0.04 && land.deck(n).is_none() && !land.buried(n));
        if let (Some(i), true) = (n.and_then(|n| n.road), r < 2.5) {
            low.lock().unwrap().entry(i).or_insert([x, level, z]);
        }
        n.is_some()
    };
    let grid = land.ground.grid();
    let mut all: Vec<(String, water::Sheet)> = (0..w.bodies.len()).into_par_iter().map(|k| (format!("water_{}", w.bodies[k].id), w.sheet(k, grid, &skip))).collect();
    all.push(("water_beyond".into(), w.beyond(grid)));
    let sheets = all.into_iter().filter(|s| !s.1.idx.is_empty()).map(|(name, s)| {
        let mut b = Buf::default();
        for p in s.pos {
            b.vert(p, [0.0, 1.0, 0.0], [p[0] / 24.0, p[2] / 24.0]);
        }
        b.idx = s.idx;
        (name, b)
    }).collect();
    (sheets, low.into_inner().unwrap().into_iter().collect())
}

/// So deep a car goes into the water.
pub const WADE: f32 = 0.45;

/// What a car stands on in the water, never drawn. The bed itself has to lie
/// deeper, or it shows through the water from far away; but down there the
/// driver's eyes are under the sheet, which has no other side: the river
/// turned into a desert. Beside the shore the bank lies higher than this.
pub fn wading(sheet: &Buf) -> Buf {
    let mut b = sheet.clone();
    for p in &mut b.pos {
        p[1] -= WADE;
    }
    b
}

/// The water: a flat sheet out to the horizon, textured in metres.
pub fn sea(land: &Land, y: f32) -> Buf {
    let (lo, hi) = ([land.ground.x0 - BEYOND, land.ground.z0 - BEYOND], land.ground.hi().map(|x| x + BEYOND));
    let n = 40usize;
    let mut b = Buf::default();
    for j in 0..=n {
        for i in 0..=n {
            let (x, z) = (v::lerp(lo[0], hi[0], i as f32 / n as f32), v::lerp(lo[1], hi[1], j as f32 / n as f32));
            b.vert([x, y, z], [0.0, 1.0, 0.0], [x / 24.0, z / 24.0]);
        }
    }
    for j in 0..n as u32 {
        for i in 0..n as u32 {
            let a = j * (n as u32 + 1) + i;
            b.tri(a, a + n as u32 + 1, a + n as u32 + 2);
            b.tri(a, a + n as u32 + 2, a + 1);
        }
    }
    b
}

/// The land round the map.
pub struct Far<'a> {
    land: &'a Land<'a>,
    sea: Option<f32>,
    lo: [f32; 2],
    hi: [f32; 2],
    relief: f32,
    mean: f32,
    /// the lines of its mesh
    xs: Vec<f32>,
    zs: Vec<f32>,
}

/// How much of a wood stands at a point `d` metres outside the map.
fn wooded(x: f32, z: f32, d: f32) -> f32 {
    smooth(0.02, 0.10, fbm(x / 620.0, z / 620.0, 5, 511) + 0.10 * noise(x / 40.0, z / 40.0, 512) + 0.00005 * d + 0.02)
}

impl<'a> Far<'a> {
    pub fn new(land: &'a Land<'a>, sea: Option<f32>) -> Far<'a> {
        let g = &land.ground;
        let (a, b) = g.h.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |s, h| (s.0.min(*h), s.1.max(*h)));
        let mean = g.h.iter().step_by(97).sum::<f32>() / g.h.iter().step_by(97).count().max(1) as f32;
        let (lo, hi) = ([g.x0, g.z0], g.hi());
        let (mut xs, mut zs) = (axis(lo[0], hi[0]), axis(lo[1], hi[1]));
        // (where a river leaves the map its banks are lines of it)
        for (side, from, to) in g.water.iter().filter(|_| sea.is_none()).flat_map(|w| w.rim(g.grid())) {
            let l = if side < 2 { &mut zs } else { &mut xs };
            for v in [from - 4.0, from + 6.0, to - 6.0, to + 4.0] {
                if l.iter().all(|x| (x - v).abs() > 2.0) {
                    l.push(v);
                }
            }
            l.sort_by(f32::total_cmp);
        }
        Far { land, sea, lo, hi, relief: (b - a).max(25.0), mean, xs, zs }
    }
    /// Metres outside the map.
    fn out(&self, x: f32, z: f32) -> f32 {
        (x - x.clamp(self.lo[0], self.hi[0])).hypot(z - z.clamp(self.lo[1], self.hi[1]))
    }
    fn height(&self, x: f32, z: f32) -> f32 {
        let (cx, cz) = (x.clamp(self.lo[0], self.hi[0]), z.clamp(self.lo[1], self.hi[1]));
        let d = self.out(x, z);
        let rim = self.land.height(cx, cz);
        if let Some(s) = self.sea {
            return v::lerp(rim, rim.min(s) - 9.0, smooth(0.0, 250.0, d)) - 0.25 - if d <= 0.0 { 2.0 } else { 0.0 };
        }
        let hills = self.relief * (0.55 * fbm(x / 1500.0, z / 1500.0, 5, 501) + 0.42) + 0.022 * d.min(4000.0) * (0.6 + 0.9 * fbm(x / 2600.0, z / 2600.0, 4, 503));
        let base = v::lerp(rim, self.mean, smooth(0.0, 1500.0, d));
        // ranges behind each other, higher the farther: no plain ends in a line
        let range = |from: f32, wide: f32, high: f32, seed: u32| high * smooth(from, from + 900.0, d) * (0.35 + 1.1 * fbm(x / wide, z / wide, 4, seed)).max(0.0);
        let hills = hills + range(700.0, 1100.0, 38.0, 505) + range(2100.0, 1900.0, 95.0, 506) + range(3600.0, 2600.0, 120.0, 507);
        let y = base + hills * smooth(60.0, 1400.0, d) - 0.25 - 1.2 * smooth(60.0, 0.0, d) * if d <= 0.0 { 2.0 } else { 0.0 };
        // a river runs on between its banks, a lake to its far shore
        match self.land.ground.water.as_ref().filter(|_| d > 0.0).and_then(|w| w.open(cx, cz)) {
            Some(l) => v::lerp(rim.min(l - 1.0) - 0.25, y.max(l + 2.0), water::hills_beyond(d)),
            None => y,
        }
    }
    /// The height of its mesh at a point: a tree stands on what is drawn, and
    /// the squares out there are up to 200 m wide.
    fn drawn(&self, xs: &[f32], zs: &[f32], x: f32, z: f32) -> f32 {
        let at = |l: &[f32], v: f32| l.partition_point(|q| *q <= v).clamp(1, l.len() - 1) - 1;
        let (i, j) = (at(xs, x), at(zs, z));
        let (u, w) = ((x - xs[i]) / (xs[i + 1] - xs[i]), (z - zs[j]) / (zs[j + 1] - zs[j]));
        let h = |a: usize, b: usize| self.height(xs[i + a], zs[j + b]);
        let (o, d) = (h(0, 0), h(1, 1));
        // (the diagonal `beyond` cuts them with)
        if w > u { let c = h(0, 1); o + (c - o) * w + (d - c) * u } else { let c = h(1, 0); o + (c - o) * u + (d - c) * w }
    }
    /// Trees for the woods one sees beyond the rim: the near ones all, then
    /// fewer and fewer. (place on the ground, a number 0..1 to pick by)
    pub fn trees(&self) -> Vec<(V3, f32)> {
        const STEP: f32 = 15.0;
        const REACH: f32 = 1500.0;
        const MOST: usize = 7000;
        if self.sea.is_some() {
            return Vec::new();
        }
        let n = [0, 1].map(|k| ((self.hi[k] - self.lo[k] + 2.0 * REACH) / STEP) as usize);
        let (xs, zs) = (&self.xs, &self.zs);
        let wet = |x: f32, z: f32, y: f32| self.land.ground.water.as_ref().and_then(|w| w.at(x.clamp(self.lo[0], self.hi[0]), z.clamp(self.lo[1], self.hi[1]))).map_or(false, |q| q.depth > -12.0 && y < q.level + 0.8);
        let mut out: Vec<(V3, f32, f32)> = (0..n[1]).into_par_iter().flat_map_iter(|j| {
            let mut r = v::Rng::new(j as u64 ^ 0x5151);
            let mut l = Vec::new();
            for i in 0..n[0] {
                let (x, z) = (self.lo[0] - REACH + (i as f32 + r.f()) * STEP, self.lo[1] - REACH + (j as f32 + r.f()) * STEP);
                let (roll, pick) = (r.f(), r.f());
                let d = self.out(x, z);
                if d < 14.0 || d > REACH || roll > (170.0 / d).min(0.8) || wooded(x, z, d) < 0.45 {
                    continue;
                }
                // whole woods of one kind, a few strangers
                let kind = (0.5 + 1.4 * fbm(x / 420.0, z / 420.0, 3, 521) + 0.35 * (pick - 0.5)).clamp(0.0, 0.999);
                let y = self.drawn(xs, zs, x, z);
                if wet(x, z, y) {
                    continue;
                }
                l.push(([x, y - 0.3, z], kind, d));
            }
            l
        }).collect();
        if out.len() > MOST {
            // the near ones all, the farther woods thinner but none left bare
            const ALL: f32 = 350.0;
            let near = out.iter().filter(|t| t.2 < ALL).count();
            let keep = MOST.saturating_sub(near) as f32 / (out.len() - near).max(1) as f32;
            let mut r = v::Rng::new(0x7171);
            out.retain(|t| r.f() < if t.2 < ALL { 1.0 } else { keep });
            out.sort_by(|a, b| a.2.total_cmp(&b.2));
            out.truncate(MOST);
        }
        out.into_iter().map(|t| (t.0, t.1)).collect()
    }
}

/// The lines of the far land's mesh along one side, closer together near the
/// map.
fn axis(a: f32, b: f32) -> Vec<f32> {
    let mut v = Vec::new();
    let steps = [(-BEYOND, 400.0f32), (-2600.0, 200.0), (-1000.0, 80.0), (-280.0, 35.0)];
    for (k, (from, st)) in steps.iter().enumerate() {
        let to = if k + 1 < steps.len() { steps[k + 1].0 } else { 0.0 };
        let mut x = *from;
        while x < to - 1.0 {
            v.push(a + x);
            x += st;
        }
    }
    let n = ((b - a) / 48.0).ceil() as usize;
    v.extend((0..=n).map(|i| a + (b - a) * i as f32 / n as f32));
    let m = v.len();
    for i in (0..m).rev() {
        if v[i] < a {
            v.push(b + (a - v[i]));
        }
    }
    v
}

/// The far land: a sheet under the map's rim running out to hills.
/// `sea` = the height of the water round an island: the bottom goes on
/// under it instead.
pub fn beyond(land: &Land, sea: Option<f32>, quick: bool) -> (Buf, Image, C3) {
    let far = Far::new(land, sea);
    let (lo, hi) = (far.lo, far.hi);
    let size = [hi[0] - lo[0] + 2.0 * BEYOND, hi[1] - lo[1] + 2.0 * BEYOND];
    let o = [lo[0] - BEYOND, lo[1] - BEYOND];
    let (xs, zs) = (&far.xs, &far.zs);
    let h: Vec<f32> = (0..xs.len() * zs.len()).into_par_iter().map(|k| far.height(xs[k % xs.len()], zs[k / xs.len()])).collect();
    let mut b = Buf::default();
    let w = xs.len();
    for (j, z) in zs.iter().enumerate() {
        for (i, x) in xs.iter().enumerate() {
            let y = |a: usize, c: usize| h[c.min(zs.len() - 1) * w + a.min(w - 1)];
            let (i0, j0) = (i.saturating_sub(1), j.saturating_sub(1));
            let (dx, dz) = ((xs[(i + 1).min(w - 1)] - xs[i0]).max(1.0), (zs[(j + 1).min(zs.len() - 1)] - zs[j0]).max(1.0));
            let n = v::norm([-(y(i + 1, j) - y(i0, j)) / dx, 1.0, -(y(i, j + 1) - y(i, j0)) / dz]);
            b.vert([*x, h[j * w + i], *z], n, [(x - o[0]) / size[0], (z - o[1]) / size[1]]);
        }
    }
    let inside = |x: f32, z: f32| x > lo[0] + 1.0 && x < hi[0] - 1.0 && z > lo[1] + 1.0 && z < hi[1] - 1.0;
    for j in 0..zs.len() - 1 {
        for i in 0..w - 1 {
            // (the map itself covers the middle)
            if inside((xs[i] + xs[i + 1]) / 2.0, (zs[j] + zs[j + 1]) / 2.0) && !(i == 0 || j == 0) {
                continue;
            }
            let k = |a: usize, c: usize| (c * w + a) as u32;
            b.tri(k(i, j), k(i, j + 1), k(i + 1, j + 1));
            b.tri(k(i, j), k(i + 1, j + 1), k(i + 1, j));
        }
    }
    let used = b.compact(&b.idx.clone());
    // fields, meadows and woods from afar
    let n = if quick { 1024usize } else { 2048 };
    let px: Vec<C3> = (0..n * n).into_par_iter().map(|k| {
        let (x, z) = (o[0] + ((k % n) as f32 + 0.5) / n as f32 * size[0], o[1] + ((k / n) as f32 + 0.5) / n as f32 * size[1]);
        let (cx, cz) = (x.clamp(lo[0], hi[0]), z.clamp(lo[1], hi[1]));
        let d = ((x - cx).powi(2) + (z - cz).powi(2)).sqrt();
        let wood = wooded(x, z, d);
        let (a, b2, id) = super::paint::cells((x / 2600.0 + 0.02 * noise(x / 300.0, z / 300.0, 513)).rem_euclid(1.0), (z / 2600.0).rem_euclid(1.0), [11, 11], 514);
        let tone = super::paint::chance(id, 1);
        let field = scale([rgb(0x4f5c35), rgb(0x706a43), rgb(0x445230), rgb(0x78714b)][(tone * 3.99) as usize], 0.85 + 0.3 * super::paint::chance(id, 2));
        let hedge = smooth(0.035, 0.01, b2 - a);
        let c = mix(field, rgb(0x2b3620), hedge * 0.85);
        let c = mix(c, scale(rgb(0x435a2e), 0.85 + 0.45 * noise(x / 21.0, z / 21.0, 515)), wood);
        if d > 420.0 { c } else { mix(colour(land.ground.kind(cx, cz) as usize, x, z), c, smooth(20.0, 420.0, d)) }
    }).collect();
    let mut mean = [0f64; 3];
    for c in &px {
        for k in 0..3 {
            mean[k] += c[k] as f64 / (n * n) as f64;
        }
    }
    let img = Image { w: n as u32, h: n as u32, px: px.iter().flat_map(|c| [srgb(c[0].clamp(0.0, 1.0)), srgb(c[1].clamp(0.0, 1.0)), srgb(c[2].clamp(0.0, 1.0)), 255]).collect() };
    (used, img, mean.map(|x| x as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::project::{Node, Project, Road};
    use crate::map::roads;

    fn flat_with_road(y: f32) -> (Project, Ground) {
        let p = Project {
            roads: vec![Road { id: "r".into(), nodes: [[-60.0f32, y, 0.0], [60.0, y, 0.0]].iter().map(|p| Node { pos: *p, width: 8.0, ..Default::default() }).collect(), ..Default::default() }],
            ..Default::default()
        };
        (p, Ground::flat(256.0, 8.0, 0.0))
    }

    #[test]
    fn far_trees_stand_on_the_far_land() {
        let (p, g) = flat_with_road(1.0);
        let r = roads::build(&p);
        let ix = Index::new(&r, 80.0);
        let l = Land::new(g, &ix);
        let (land, ..) = beyond(&l, None, true);
        let tris = land.idx.chunks_exact(3).map(|t| crate::track::ground::Tri { v: [0, 1, 2].map(|k| land.pos[t[k] as usize]), surface: 0 }).collect();
        let m = crate::track::Ground::from_triangles(tris, vec![true]);
        let far = Far::new(&l, None);
        let trees = far.trees();
        assert!(trees.len() > 500);
        let (mut off, mut before) = (0.0f32, 0.0f32);
        for (q, _) in &trees {
            let y = m.below(q[0], 2000.0, q[2]).unwrap().y;
            off = off.max((q[1] + 0.3 - y).abs());
            before = before.max((far.height(q[0], q[2]) - y).abs());
        }
        println!("trees off the drawn land by {off} m, by the formula {before} m");
        assert!(off < 0.05, "{off}");
    }

    /// Lawns are as dark and as green as stock's and never one flat colour.
    #[test]
    fn lawns_have_stocks_colour() {
        let l: Vec<C3> = (0..90_000).map(|k| colour(0, (k % 300) as f32 * 0.9, (k / 300) as f32 * 0.9)).collect();
        let y = |c: &C3| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let m = [0, 1, 2].map(|i| l.iter().map(|c| c[i]).sum::<f32>() / l.len() as f32);
        let sd = (l.iter().map(|c| (y(c) - y(&m)).powi(2)).sum::<f32>() / l.len() as f32).sqrt();
        assert!((0.070..0.100).contains(&y(&m)), "{m:?}");
        assert!((0.76..0.95).contains(&(m[0] / m[1])), "{m:?}");
        assert!(sd / y(&m) > 0.18, "{}", sd / y(&m));
    }

    #[test]
    fn ground_comes_up_to_the_road_and_back() {
        let (p, g) = flat_with_road(3.0);
        let r = roads::build(&p);
        let ix = Index::new(&r, 80.0);
        let l = Land::new(g, &ix);
        // beside the edge at the road's height, far away its own
        assert!((l.height(0.0, 5.0) - 2.95).abs() < 0.12, "{}", l.height(0.0, 5.0));
        assert!(l.height(0.0, 60.0).abs() < 0.01);
        // no cliff on the way
        let mut last = l.height(0.0, 4.0);
        for i in 1..200 {
            let h = l.height(0.0, 4.0 + i as f32 * 0.25);
            assert!((h - last).abs() < 0.25, "{i}: {last} -> {h}");
            last = h;
        }
    }

    #[test]
    fn mesh_has_no_cracks_and_no_ground_on_the_road() {
        let (p, g) = flat_with_road(1.0);
        let r = roads::build(&p);
        let ix = Index::new(&r, 80.0);
        let l = Land::new(g, &ix);
        let m = mesh(&l, &Strips::among(&crate::map::roadmesh::build(l.roads.roads, &l)));
        // every inner edge has two triangles (corners compared by place)
        let mut edges: FxHashMap<([i32; 2], [i32; 2]), i32> = FxHashMap::default();
        let mut hole = 0;
        for c in &m {
            for t in c.buf.idx.chunks_exact(3) {
                let q = [0, 1, 2].map(|k| { let p = c.buf.pos[t[k] as usize]; [(p[0] * 8.0).round() as i32, (p[2] * 8.0).round() as i32] });
                for k in 0..3 {
                    let (a, b) = (q[k], q[(k + 1) % 3]);
                    *edges.entry(if a < b { (a, b) } else { (b, a) }).or_default() += 1;
                }
                let n = v::cross(v::sub(c.buf.pos[t[1] as usize], c.buf.pos[t[0] as usize]), v::sub(c.buf.pos[t[2] as usize], c.buf.pos[t[0] as usize]));
                assert!(n[1] > 0.0);
            }
        }
        for ((a, b), n) in &edges {
            let rim = |v: i32| v.abs() == 128 * 8;
            let on_rim = (rim(a[0]) && a[0] == b[0]) || (rim(a[1]) && a[1] == b[1]);
            if *n == 1 && !on_rim {
                // only the hole under the road is open
                assert!(a[1].abs() <= 32 && b[1].abs() <= 32, "{a:?} {b:?}");
                hole += 1;
            }
            assert!(*n <= 2);
        }
        assert!(hole > 50);
        // nothing of the ground stands above the road
        assert!(m.iter().flat_map(|c| &c.buf.pos).filter(|p| p[0].abs() < 58.0 && p[2].abs() < 4.0).all(|p| p[1] < 1.0 - 0.15));
    }

    /// A river with a road along it, one over it on a bank without a bridge
    /// and one on a bridge.
    fn river(along: f32, over: f32, bridge: f32) -> Project {
        let road = |id: &str, l: [[f32; 3]; 2], deck: bool| {
            let n: Vec<Node> = (0..9).map(|k| { let t = k as f32 / 8.0; let mut n = Node { pos: v::lerp3(l[0], l[1], t), width: 7.0, ..Default::default() }; if deck && (3..6).contains(&k) { n.extra.insert("bridge".into(), true.into()); } n }).collect();
            Road { id: id.into(), name: id.into(), nodes: n, ..Default::default() }
        };
        let o = serde_json::json!([{"id": "r", "kind": "water", "pos": [0, 2, 0], "points": [[-300, 2, -20], [300, 1, -20], [300, 1, 20], [-300, 2, 20]], "course": [[-300, 2, 0], [300, 1, 0]], "deep": 1.8},
            {"id": "s", "kind": "stream", "pos": [0, 3, 100], "points": [[-60, 4, 120], [-40, 3, 60], [-30, 2.5, 10]], "width": 3, "deep": 0.5}]);
        Project {
            roads: vec![road("along", [[-200.0, along, 26.0], [200.0, along, 26.0]], false), road("over", [[-120.0, over, -120.0], [-120.0, over, 20.0]], false), road("bridge", [[120.0, bridge, -100.0], [120.0, bridge, 100.0]], true)],
            objects: serde_json::from_value(o).unwrap(),
            ..Default::default()
        }
    }

    fn wet(p: &Project) -> Ground {
        let mut g = Ground::flat(512.0, 4.0, 2.4);
        g.water = p.water().map(std::sync::Arc::new);
        g
    }

    #[test]
    fn roads_win_over_the_water() {
        let p = river(3.0, 2.9, 6.5);
        let r = roads::build(&p);
        let ix = Index::new(&r, 75.0);
        let l = Land::new(wet(&p), &ix);
        let w = l.ground.water.clone().unwrap();
        // the bed, under the bridge as well; the bank the middle road runs on
        assert!((l.height(0.0, -11.0) - (1.5 - 1.92)).abs() < 0.03, "{}", l.height(0.0, -11.0));
        assert!(l.height(120.0, 0.0) < 0.0 && !l.decks[2].is_empty());
        assert!((l.height(-120.0, 5.0) - 2.9).abs() < 0.1);
        let (sheets, low) = waters(&l, &w);
        assert!(low.is_empty(), "{low:?}");
        assert!(sheets.iter().any(|s| s.0 == "water_r") && sheets.iter().any(|s| s.0 == "water_s") && sheets.iter().any(|s| s.0 == "water_beyond"));
        // what a car wades on: over the bed in the middle, under the ground at the shore
        let floor = wading(&sheets.iter().find(|s| s.0 == "water_r").unwrap().1);
        let at = |x: f32, z: f32| {
            let t = floor.idx.chunks_exact(3).map(|t| crate::track::ground::Tri { v: [0, 1, 2].map(|k| floor.pos[t[k] as usize]), surface: 0 }).collect();
            crate::track::Ground::from_triangles(t, vec![true]).below(x, 50.0, z).map(|h| h.y)
        };
        assert!((at(0.0, 0.0).unwrap() - (1.5 - WADE)).abs() < 0.02 && at(0.0, 0.0).unwrap() > l.height(0.0, 0.0) + 1.0);
        assert!(at(0.0, 20.5).map_or(true, |y| y < l.height(0.0, 20.5)), "{:?} {}", at(0.0, 20.5), l.height(0.0, 20.5));
        // no road lies under a sheet, no sheet over dry land
        let tris = |b: &Buf| b.idx.chunks_exact(3).map(|t| crate::track::ground::Tri { v: [0, 1, 2].map(|k| b.pos[t[k] as usize]), surface: 0 }).collect::<Vec<_>>();
        let g = crate::track::Ground::from_triangles(sheets.iter().flat_map(|s| tris(&s.1)).collect(), vec![true]);
        for r in &r.roads {
            for s in &r.line {
                for u in [-1.0f32, 0.0, 1.0] {
                    let q = [s.pos[0] + s.left[0] * s.half * u, s.pos[2] + s.left[2] * s.half * u];
                    if let Some(h) = g.below(q[0], 50.0, q[1]) { assert!(h.y < s.pos[1] - 0.2, "{} {q:?}", r.id) }
                }
            }
        }
        let land = mesh(&l, &Strips::default());
        let ground = crate::track::Ground::from_triangles(land.iter().flat_map(|c| tris(&c.buf)).collect(), vec![true]);
        for k in 0..250 {
            for j in 0..60 {
                let (x, z) = (-249.0 + k as f32 * 2.0, -40.0 + j as f32 * 1.37);
                let (Some(s), Some(y)) = (g.below(x, 50.0, z), ground.below(x, 50.0, z)) else { continue };
                // (where water shows it is inside its shore, or within a step of it)
                assert!(s.y < y.y || w.depth(x, z) > -1.0, "{x} {z}: {} over {}", s.y, y.y);
            }
        }
        // the bed is sand, a strip of earth beside it; no hole along the roads
        assert_eq!((l.kind(0.0, 0.0), l.kind(0.0, -21.0), l.kind(0.0, -60.0)), (4, 2, 0));
        assert!(land.iter().any(|c| c.surface == "SAND"));
        // (the bridge's sides have no walls in this test)
        let holes: Vec<_> = crate::map::build::holes_in(&p, &l, &ix).into_iter().filter(|h| (h.0[0] - 120.0).abs() > 14.0).collect();
        assert!(holes.is_empty(), "{holes:?}");
    }

    #[test]
    fn a_road_lower_than_the_water_stays_dry_and_is_told() {
        let p = river(1.0, 2.9, 6.5);
        let r = roads::build(&p);
        let ix = Index::new(&r, 75.0);
        let l = Land::new(wet(&p), &ix);
        let (sheets, low) = waters(&l, l.ground.water.as_ref().unwrap());
        assert!(low.iter().any(|q| q.0 == 0) && !low.iter().any(|q| q.0 == 2), "{low:?}");
        for (_, b) in &sheets {
            assert!(b.pos.iter().all(|q| !(q[0].abs() < 190.0 && (q[2] - 26.0).abs() < 3.4)));
        }
    }

    #[test]
    fn a_map_without_water_has_none() {
        let p: Project = serde_json::from_str(r#"{"objects":[{"id":"w","kind":"scatter","points":[[0,0,0],[9,0,0],[9,0,9]]},{"id":"x","kind":"water"},{"id":"y","kind":"stream","points":[[1,2,3]]}]}"#).unwrap();
        assert!(p.water().is_none());
    }

    #[test]
    fn a_river_goes_on_beyond_the_map() {
        let p = river(3.0, 2.9, 6.5);
        let r = roads::build(&p);
        let ix = Index::new(&r, 75.0);
        let l = Land::new(wet(&p), &ix);
        let far = Far::new(&l, None);
        for d in [5.0f32, 60.0, 200.0] {
            assert!(far.height(256.0 + d, 0.0) < 0.5 && far.height(256.0 + d, 60.0) > 1.0, "{d}: {} {}", far.height(256.0 + d, 0.0), far.height(256.0 + d, 60.0));
        }
        assert!(far.height(256.0 + water::FAR, 0.0) > 2.9);
        assert!(far.trees().iter().all(|t| t.0[0].abs() < 262.0 || t.0[2].abs() > 20.0 || t.0[1] > 1.5));
    }
}
