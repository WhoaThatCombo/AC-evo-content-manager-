//! A map project -> a track folder, as it is installed under
//! `mods\content\tracks\<id>\`.
//!
//! A new map is made here; a project based on an installed track goes to
//! `change`. Both end in the files the converter writes for a track
//! (src/track/build.rs), through the same writers: scene and containers, AI
//! splines, dynamic track, light bakes, menu pictures, declaration rows.

use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::matout::Store;
use super::meshout::{self, Buf, Flags, Level};
use super::project::{Ground as Painted, Project};
use super::props::{self, Put, Shapes};
use super::roadmesh::{self, LineColour, Part, Skin};
use super::roads::{self, Index, Paving};
use super::terrain::{self, Land};
use super::v::{self, V3};
use super::{auto, cameras, chart, cover, fields, gaps, lines, pads, preview, roadside, roam, shelf, starts, street, tunnel};
use crate::io::kspkg::Pkg;
use crate::io::pb::{Msg, Val};
use crate::track::ai::{self, Line};
use crate::track::bakes::{self, MeshRef};
use crate::track::classes::{surface_kind, Kind};
use crate::track::declare::{self, LayoutDecl};
use crate::track::gameplay::{self, Play};
use crate::track::geo;
use crate::track::ground::{Ground, Tri};
use crate::track::scan::Surface;
use crate::track::scene::{Entity, SceneBuilder};
use crate::track::{dyntrack, spawns, surfaces};

/// Told how far the build is (0..1) and what it is doing.
pub type Progress<'a> = &'a (dyn Fn(f32, &str) + Sync);

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// the game's content.kspkg (None = the installed game's)
    pub content: Option<PathBuf>,
    /// the folder installed tracks are in (None = the game's mods folder)
    pub tracks: Option<PathBuf>,
    /// for trying a map while making it: no baked light, smaller pictures,
    /// thinner grass; the shapes and all one drives on are the same
    pub quick: bool,
    /// only what is to be seen, for the editor to show: a quick build without
    /// what only the game needs (menu pictures, maps, colliders under the
    /// ground, the rows that make it a track), and at the heights as drawn
    pub look: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Built {
    pub id: String,
    pub name: String,
    pub dir: PathBuf,
    /// what was made, for the log
    pub report: Vec<String>,
    /// what the map maker should know (plain words)
    pub notes: Vec<String>,
}

/// Build a project into `<out_root>\<id>\`.
pub fn build(project: &Path, out_root: &Path, progress: impl Fn(f32, &str) + Sync) -> Result<Built> {
    build_with(project, out_root, &Options::default(), &progress)
}

pub fn build_with(project: &Path, out_root: &Path, opt: &Options, progress: Progress) -> Result<Built> {
    progress(0.0, "Reading the map");
    let p = Project::read(project)?;
    let content = opt.content.clone().unwrap_or_else(crate::io::gamedir::evo_content);
    let pkg = shelf::archive(&content);
    if p.from_track() { super::change::build(p, out_root, opt, pkg.as_ref(), progress) } else { fresh(p, out_root, opt.quick || opt.look, opt.look, pkg.as_ref().map(|k| (k, content.as_path())), progress) }
}

/// What cars feel on each surface the builder uses, as an AC1-style
/// definition the converter's surface stage turns into the game's.
/// (key, friction, wav, damping, pit lane, valid track, sin height, sin
/// length, vibration gain)
const SURFACES: [(&str, f32, &str, f32, bool, bool, f32, f32, f32); 13] = [
    ("ROAD", 0.98, "", 0.0, false, true, 0.0, 0.0, 0.0),
    ("PIT", 0.96, "", 0.0, true, true, 0.0, 0.0, 0.0),
    ("KERB", 0.93, "kerb.wav", 0.0, false, true, 0.006, 0.6, 0.3),
    ("CONCRETE", 0.92, "", 0.0, false, true, 0.0, 0.0, 0.0),
    ("COBBLES", 0.88, "", 0.0, false, true, 0.004, 0.22, 0.12),
    ("LOOSE", 0.72, "gravel.wav", 0.02, false, true, 0.012, 0.9, 0.05),
    ("GRASS", 0.60, "grass.wav", 0.0, false, false, 0.03, 0.5, 0.1),
    ("DIRT", 0.62, "grass.wav", 0.0, false, false, 0.02, 0.6, 0.08),
    ("GRAVEL", 0.80, "gravel.wav", 0.1, false, false, 0.03, 0.4, 0.1),
    ("SAND", 0.75, "sand.wav", 0.1, false, false, 0.03, 0.4, 0.1),
    ("ROCK", 0.85, "", 0.0, false, true, 0.02, 0.7, 0.1),
    ("OUT", 0.95, "", 0.0, false, false, 0.0, 0.0, 0.0),
    (props::WALL, 1.0, "", 0.0, false, true, 0.0, 0.0, 0.0),
];

fn surface(k: usize) -> Surface {
    let s = SURFACES[k];
    Surface { key: s.0.into(), friction: s.1, wav: s.2.into(), damping: s.3, pitlane: s.4, valid_track: s.5, sin_height: s.6, sin_length: s.7, vibration_gain: s.8, vibration_length: 0.6, dirt_additive: if matches!(s.0, "GRASS" | "DIRT" | "GRAVEL" | "SAND") { 1.0 } else if s.0 == "LOOSE" { 0.3 } else { 0.0 }, ..Default::default() }
}

pub fn surface_index(key: &str) -> u16 {
    SURFACES.iter().position(|s| s.0 == key).unwrap_or(0) as u16
}

pub fn kinds() -> Vec<Kind> {
    (0..SURFACES.len()).map(|k| surface_kind(&surface(k))).collect()
}

/// The Surface Def entries of the given keys.
pub fn surface_defs(keys: &BTreeSet<&str>, pkg: Option<&Pkg>) -> Vec<surfaces::Converted> {
    let fac = surfaces::factory(pkg);
    SURFACES.iter().enumerate().filter(|(_, s)| keys.contains(s.0)).map(|(k, _)| surfaces::convert(&surface(k), &fac)).collect()
}

/// The country of a map: its name, or the code the editor writes.
pub fn place(p: &Project) -> (geo::Geo, Option<String>) {
    let c = p.place.country.trim();
    let name = crate::track::countries().into_iter().find(|x| x.alpha2.eq_ignore_ascii_case(c) || x.alpha3.eq_ignore_ascii_case(c)).map(|x| x.name).unwrap_or_else(|| c.to_string());
    let at = match (p.place.lat, p.place.lon) { (Some(a), Some(b)) if a.abs() <= 90.0 && b.abs() <= 180.0 && (a, b) != (0.0, 0.0) => Some((a, b)), _ => None };
    geo::of_with(&name, at, None, None)
}

/// A display name no other track of the game has.
pub fn free_name(want: &str, id: &str, pkg: Option<&Pkg>) -> String {
    let table = pkg.and_then(|p| p.find("system\\tracks.table").and_then(|e| p.read(e).ok())).and_then(|b| Msg::parse(&b).ok());
    let others: BTreeSet<String> = table.and_then(|t| t.sub(2)).map(|x| x.subs(3)).unwrap_or_default().iter().filter_map(|l| l.sub(2))
        .filter(|d| d.str(3).map(|f| !f.eq_ignore_ascii_case(&format!("content\\tracks\\{id}"))).unwrap_or(true)).filter_map(|d| d.str(1)).map(|n| n.to_lowercase()).collect();
    let base = Some(crate::ids::display_name(want)).filter(|n| !n.is_empty()).unwrap_or_else(|| id.to_string());
    let mut n = base.clone();
    let mut k = 2;
    while others.contains(&n.to_lowercase()) {
        n = format!("{base} {k}");
        k += 1;
    }
    n
}

/// The ground with its level places, the things on it moved along.
fn levelled<'a>(p: &mut Project, painted: Painted, ix: &'a Index<'a>, report: &mut Vec<String>) -> Land<'a> {
    let mut land = Land::new(painted, ix);
    let level = pads::find(p, &land);
    if !level.is_empty() {
        report.push(format!("level ground under {} building(s) and place(s)", level.iter().filter(|q| q.rise == 0.0).count()));
        let was = Land::new(land.ground.clone(), ix);
        land.pads = pads::Pads::new(level).ending(&was);
        land.walls = super::walls::find(&land);
        pads::shift(p, &|x, z| was.height(x, z), &|x, z| land.height(x, z));
    }
    land.fields = fields::read(p);
    land
}

/// What cars drive on, as triangles.
pub(crate) fn drive_on<'a>(meshes: impl Iterator<Item = (&'a Buf, &'a str)>) -> Vec<Tri> {
    let mut tris: Vec<Tri> = Vec::new();
    for (b, s) in meshes {
        let k = surface_index(s);
        tris.extend(b.idx.chunks_exact(3).map(|t| Tri { v: [0, 1, 2].map(|i| b.pos[t[i] as usize]), surface: k }));
    }
    tris
}

/// The holes in the ground of a map (gaps.rs), without building it.
#[cfg(test)]
pub fn holes_of(mut p: Project) -> Result<Vec<(V3, Option<f32>)>> {
    auto::pits(&mut p);
    auto::roundabouts(&mut p);
    let rs = roads::build(&p);
    let painted = match Painted::of(&p)? {
        Some(g) => g,
        None => around(&rs),
    };
    let ix = Index::new(&rs, 75.0);
    let land = levelled(&mut p, painted, &ix, &mut Vec::new());
    Ok(holes_in(&p, &land, &ix))
}

#[cfg(test)]
pub fn holes_in(p: &Project, land: &Land, ix: &Index) -> Vec<(V3, Option<f32>)> {
    let (parts, under) = (roadmesh::build(ix.roads, land), gaps::under(ix));
    let ground = terrain::mesh(land, &terrain::Strips::among(&parts));
    let tunnels = tunnel::build(ix.roads, land);
    let all = ground.iter().map(|c| (&c.buf, c.surface)).chain(parts.iter().filter_map(|c| c.surface.map(|s| (&c.buf, s)))).chain(under.iter().map(|u| (&u.2, u.1)))
        .chain(tunnels.iter().flat_map(|t| [(&t.lining, "WALL"), (&t.walls, "WALL")]));
    let g = Ground::from_triangles(drive_on(all), kinds().iter().map(|k| k.track()).collect());
    gaps::find(p, land, &g, &gaps::Fences::default(), false).0
}

/// The racing line, the pit lane's zones and the grid of a map, without
/// building it: (points of the line, zones, places, points all over the
/// track).
#[allow(clippy::type_complexity)]
#[cfg(test)]
pub fn race_of(mut p: Project) -> Result<(Vec<V3>, Vec<(String, Vec<V3>)>, Vec<V3>, Vec<V3>)> {
    auto::pits(&mut p);
    auto::roundabouts(&mut p);
    let rs = roads::build(&p);
    let painted = match Painted::of(&p)? {
        Some(g) => g,
        None => around(&rs),
    };
    let ix = Index::new(&rs, 75.0);
    let land = levelled(&mut p, painted, &ix, &mut Vec::new());
    let parts = roadmesh::build(&rs, &land);
    let ground = terrain::mesh(&land, &terrain::Strips::among(&parts));
    let ks = kinds();
    let g = Ground::from_triangles(drive_on(ground.iter().map(|c| (&c.buf, c.surface)).chain(parts.iter().filter_map(|c| c.surface.map(|s| (&c.buf, s))))), ks.iter().map(|k| k.track()).collect());
    let Some(mut q) = lines::path(&p, &rs) else { return Ok(Default::default()) };
    if q.closed {
        let i = starts::start_at(&p, &q);
        q.rotate(i);
    }
    let pts = lines::racing(&q, 1.35f32.min(q.half.iter().fold(9.0f32, |a, b| a.min(*b)) * 0.6));
    let ideal = ai::build(&pts, q.closed, ai::IDEAL_STEP, &g, &ks, false, None);
    let sp = starts::make(&p, Some(&q), &rs, &g);
    let grid: Vec<V3> = sp.grid.iter().map(|s| s.pos).collect();
    let (_, zones) = starts::pit_lane(&p, &rs, &ideal, &g, &ks, &grid, &mut Vec::new());
    let track = (0..q.pos.len()).flat_map(|i| (-4..=4).map(move |k| (i, k))).map(|(i, k)| v::mad(q.pos[i], q.left[i], q.half[i] * 0.98 * k as f32 / 4.0)).collect();
    Ok((ideal.samples.iter().map(|s| s.pos).collect(), zones.map(|z| z.polygons).unwrap_or_default(), grid, track))
}

pub(super) struct Mesh {
    pub name: String,
    pub material: String,
    pub surface: Option<&'static str>,
    pub buf: Buf,
    pub cast: bool,
    /// levels of detail for the distance
    pub lod: bool,
}

/// Seconds since the last one, printed when ACECONV_TIMES is set.
pub fn lap(t: &mut std::time::Instant, what: &str) {
    if std::env::var_os("ACECONV_TIMES").is_some() {
        eprintln!("  {:6.2} s  {what}", t.elapsed().as_secs_f32());
    }
    *t = std::time::Instant::now();
}

fn fresh(mut p: Project, out_root: &Path, quick: bool, look: bool, game: Option<(&Pkg, &Path)>, progress: Progress) -> Result<Built> {
    let t0 = std::time::Instant::now();
    let pkg = game.map(|g| g.0);
    let id = p.track_id();
    if !crate::ids::valid("tracks", &id) {
        bail!("the map needs a short name of small letters, digits and _ (3 to 16)");
    }
    let out = out_root.join(&id);
    if look {
        // (the pictures every map has stay from the last time)
        let _ = std::fs::remove_dir_all(out.join("static_mesh"));
    } else {
        crate::track::build::clean_out(&out)?;
    }
    std::fs::create_dir_all(out.join("static_mesh"))?;
    let mut report: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    // before anything looks at a height
    let lifted = if look { None } else { super::lift::above_zero(&mut p) };
    if let Some(by) = lifted {
        notes.push(format!("the map goes deep below height 0, where the game shows a black sky and no light from it: all of it is built {by:.0} m higher"));
    }
    if pkg.is_none() {
        notes.push("the game's files were not found: no standing grass, and simple stand-ins for its materials".into());
    }
    if let Some(n) = auto::pits(&mut p) {
        notes.push(n);
    }
    notes.extend(auto::roundabouts(&mut p));
    // ---- roads and ground
    progress(0.03, "Laying the roads");
    let mut t = std::time::Instant::now();
    let rs = roads::build(&p);
    lap(&mut t, "roads");
    notes.extend(rs.notes.iter().cloned());
    let painted = match Painted::of(&p)? {
        Some(g) => g,
        None => around(&rs),
    };
    let ix = Index::new(&rs, 75.0);
    let land = levelled(&mut p, painted, &ix, &mut report);
    let p = p;
    lap(&mut t, "level places");
    progress(0.06, "Shaping the ground");
    let mut parts = roadmesh::build(&rs, &land);
    let strips = terrain::Strips::among(&parts);
    lap(&mut t, "road meshes");
    let ground = terrain::mesh(&land, &strips);
    lap(&mut t, "ground meshes");
    parts.extend(super::walls::build(&land));
    let long = land.walls.iter().flatten().flatten().map(|w| w.1 - w.0).sum::<f32>();
    if long > 0.0 {
        report.push(format!("{long:.0} m of walls hold the land back beside the streets"));
        if std::env::var_os("ACECONV_TIMES").is_some() {
            for (ri, l) in land.walls.iter().enumerate() {
                l.iter().enumerate().flat_map(|(k, l)| l.iter().map(move |w| (k, w))).for_each(|(k, w)| {
                    let q = rs.roads[ri].at((w.0 + w.1) * 0.5).pos;
                    eprintln!("  wall {} {} {:.0}..{:.0} at {:.0},{:.1},{:.0}", rs.roads[ri].id, ["left", "right"][k], w.0, w.1, q[0], q[1], q[2]);
                });
            }
        }
    }
    let tunnels = tunnel::build(&rs, &land);
    for (r, l) in rs.roads.iter().zip(&land.bores).filter(|x| !x.0.tunnels.is_empty()) {
        let (want, got) = (r.tunnels.iter().map(|b| b.1 - b.0).sum::<f32>(), l.iter().map(|b| b.1 - b.0).sum::<f32>());
        if got < want - 60.0 || got == 0.0 {
            notes.push(format!("{}: {got:.0} of the {want:.0} m marked as a tunnel have the {:.0} m of hill over the road that one needs, the rest lies in a cutting", r.id, terrain::ROOF + 0.2));
        }
    }
    if !tunnels.is_empty() {
        report.push(format!("{} tunnel(s), {:.0} m", tunnels.len(), land.bores.iter().flatten().map(|b| b.1 - b.0).sum::<f32>()));
    }
    lap(&mut t, "road meshes");
    let ks = kinds();
    let flags: Vec<bool> = ks.iter().map(|k| k.track()).collect();
    let mut tris = drive_on(ground.iter().map(|c| (&c.buf, c.surface)).chain(parts.iter().filter_map(|c| c.surface.map(|s| (&c.buf, s)))).chain(tunnels.iter().flat_map(|t| [(&t.lining, "WALL"), (&t.walls, "WALL")])));
    let g = Ground::from_triangles(tris.clone(), flags.clone());
    lap(&mut t, "triangles");
    let mut under = if look { Vec::new() } else { gaps::under(&ix) };
    tris.extend(drive_on(under.iter().map(|u| (&u.2, u.1))));
    let all = Ground::from_triangles(tris, flags.clone());
    report.push(format!("ground {} x {} m, {} meshes; {} road(s), {:.1} km, {} junction(s); {} triangles to drive on", land.ground.hi()[0] - land.ground.x0, land.ground.hi()[1] - land.ground.z0,
        ground.len(), rs.roads.len(), rs.roads.iter().map(|r| r.length).sum::<f32>() / 1000.0, rs.joints.len(), g.triangle_count()));

    // ---- the lines
    progress(0.10, "Finding the racing line");
    let mut path = lines::path(&p, &rs);
    if let Some(q) = &mut path {
        if q.closed {
            let i = starts::start_at(&p, q);
            q.rotate(i);
        }
    }
    let sp = starts::make(&p, path.as_ref(), &rs, &g);
    let mut play = Play::default();
    if let Some(q) = &path {
        let margin = 1.35f32.min(q.half.iter().fold(9.0f32, |a, b| a.min(*b)) * 0.6);
        let pts = lines::racing(q, margin);
        let ideal = ai::build(&pts, q.closed, ai::IDEAL_STEP, &g, &ks, false, None);
        report.push(format!("racing line {:.0} m ({}), {:.0} % on the ground, about {:.0} s a lap", ideal.length, if ideal.closed { "closed" } else { "open" }, ideal.snapped * 100.0, ideal.lap_time()));
        if ideal.snapped < 0.98 {
            notes.push(format!("{:.0} % of the racing line has no road under it", (1.0 - ideal.snapped) * 100.0));
        }
        play.cps = ai::control_points(&ideal);
        let (pit, zones) = starts::pit_lane(&p, &rs, &ideal, &g, &ks, &sp.grid.iter().map(|s| s.pos).collect::<Vec<_>>(), &mut notes);
        play.pit = pit;
        play.zones = zones;
        play.ideal = Some(ideal);
    } else {
        // the game wants a line and the track's limits all the same: a round
        // one past the place cars start from, the way they look
        let (at, yaw) = ["grid_spot", "pit_spot", "freeroam_place"].iter().find_map(|k| p.ordered(k).first().map(|o| o.spots()[0])).unwrap_or(([0.0; 3], 0.0));
        let hi = land.ground.hi();
        let r = 60.0f32.min((hi[0] - land.ground.x0).min(hi[1] - land.ground.z0) * 0.2);
        let c = v::mad(at, v::left_of(v::heading(yaw)), r);
        let first = (at[0] - c[0]).atan2(at[2] - c[2]);
        let ring: Vec<V3> = (0..96).map(|k| {
            let a = first + k as f32 / 96.0 * std::f32::consts::TAU;
            let (x, z) = ((c[0] + r * a.sin()).clamp(land.ground.x0 + 3.0, hi[0] - 3.0), (c[2] + r * a.cos()).clamp(land.ground.z0 + 3.0, hi[1] - 3.0));
            [x, land.height(x, z), z]
        }).collect();
        let line = ai::build(&ring, true, ai::IDEAL_STEP, &g, &ks, false, None);
        play.cps = ai::control_points(&line);
        play.ideal = Some(line);
        notes.push("no road for a racing line: free driving only, no lap times (the game gets a small round line as a stand-in)".into());
    }
    notes.extend(sp.notes.iter().cloned());
    report.push(format!("{} grid, {} pit, {} hotlap place(s), {} timing line(s)", sp.grid.len(), sp.pits.len(), sp.hotlap.len(), sp.gates.len()));

    // ---- things
    progress(0.13, "Putting the things in place");
    let mut store = Store::new(&id, &out, pkg);
    store.quick = quick;
    store.look = look;
    let mut shapes = Shapes::new(&p.dir);
    shapes.game = pkg;
    let clear = |x: f32, z: f32| ix.near(x, z).iter().map(|n| n.out).fold(land.pads.out(x, z), f32::min);
    // (nothing grows in the water)
    let dry = |x: f32, z: f32| land.ground.water.as_ref().map_or(f32::INFINITY, |w| 0.8 - w.depth(x, z)).min(clear(x, z));
    let mut puts = props::collect(&p, &mut shapes, &mut store, &g, &dry);
    let own = puts.len();
    for (steel, l) in roadmesh::rails(&rs, &land) {
        props::row(&mut puts, if steel { "armco" } else { "concrete_wall" }, &l, None, Some(true), &mut shapes, &mut store, &g);
    }

    let n = roadside::add(&p, &rs, &land, &mut puts, &mut shapes, &mut store, &g);
    if n > 0 {
        report.push(format!("{n} rails, posts and signs along the country roads"));
    }
    // (one road's rail is no barrier across the next one; what the map's maker
    // put there stays)
    let rails = puts.split_off(own);
    let n = rails.len();
    puts.extend(rails.into_iter().filter(|q| gaps::Fences::places(std::slice::from_ref(q), &mut shapes, &mut store).iter().all(|q| !gaps::on_a_road(&ix, *q))));
    if n + own > puts.len() {
        report.push(format!("{} pieces of rail left out: another road runs there", n + own - puts.len()));
    }
    // (now that the rails stand)
    let (bad, mend) = if look { Default::default() } else { gaps::find(&p, &land, &all, &gaps::Fences::of(&puts, &mut shapes, &mut store), true) };
    drop(all);
    if std::env::var_os("ACECONV_TIMES").is_some() {
        eprintln!("  {:?} points with a step, and edges with a barrier", mend.count());
    }
    under.extend(mend.meshes());
    if bad.len() > 5 {
        notes.push(format!("{} holes or steps in the ground, the first five:", bad.len()));
    }
    if std::env::var_os("ACECONV_TIMES").is_some() {
        bad.iter().for_each(|b| eprintln!("  hole or step {b:?}"));
    }
    for (h, d) in bad.iter().take(5) {
        let what = d.map_or("a hole in the ground".to_string(), |d| format!("a step of {d:.1} m"));
        notes.push(format!("{what} at {:.0}, {:.0}, {:.0}: a car driving over it can stop the game", h[0], h[1], h[2]));
    }
    if !look {
        let rows = gaps::Fences::places(&puts, &mut shapes, &mut store);
        let l = gaps::blocked(&ix, &g, &rows);
        for (r, q, h, what) in l.iter().take(5) {
            notes.push(format!("{what} stands {:.1} m out of road {r} at {:.0}, {:.0}, {:.0}: cars hit it", h.max(0.1), q[0], q[1], q[2]));
        }
        if l.len() > 5 {
            notes.push(format!("... and at {} more places on the roads", l.len() - 5));
        }
        if std::env::var_os("ACECONV_TIMES").is_some() {
            // (and which pieces lie there, the highest first)
            let all: Vec<(&str, &Buf)> = ground.iter().map(|c| (&*c.name, &c.buf)).chain(parts.iter().filter(|c| c.surface.is_some()).map(|c| (&*c.name, &c.buf))).chain(tunnels.iter().flat_map(|t| [(&*t.name, &t.lining), (&*t.name, &t.walls)])).collect();
            let told: Vec<String> = l.par_iter().map(|b| {
                let q = b.1;
                let mut on: Vec<(f32, &str)> = Vec::new();
                for (dx, dz) in [(0.0, 0.0), (0.45, 0.0), (-0.45, 0.0), (0.0, 0.45), (0.0, -0.45)] {
                    for (n, m) in &all {
                        for t in m.idx.chunks_exact(3) {
                            let v = [0, 1, 2].map(|i| m.pos[t[i] as usize]);
                            let (x, z) = (q[0] + dx, q[2] + dz);
                            let side = |a: V3, b: V3| (b[0] - a[0]) * (z - a[2]) - (b[2] - a[2]) * (x - a[0]);
                            let (a, b, c) = (side(v[1], v[2]), side(v[2], v[0]), side(v[0], v[1]));
                            let sum = a + b + c;
                            if sum.abs() > 1e-6 && (a >= 0.0) == (sum > 0.0) && (b >= 0.0) == (sum > 0.0) && (c >= 0.0) == (sum > 0.0) {
                                let y = (v[0][1] * a + v[1][1] * b + v[2][1] * c) / sum - q[1];
                                if (-0.6..2.3).contains(&y) { on.push((y, n)); }
                            }
                        }
                    }
                }
                on.sort_by(|a, b| b.0.total_cmp(&a.0));
                on.dedup_by(|a, b| a.1 == b.1);
                format!("  blocked {b:?} {}", on.iter().take(5).map(|o| format!("{} {:+.2}", o.1, o.0)).collect::<Vec<_>>().join(", "))
            }).collect();
            told.iter().for_each(|t| eprintln!("{t}"));
        }
    }
    lap(&mut t, "holes");
    let lively = super::life::add(&p, &rs, &land, &mut puts, &mut shapes, &mut store, &g);
    if lively.lamps + lively.trees + lively.cars.len() + lively.people.len() > 0 {
        report.push(format!("along the streets: {} lamps, {} trees, {} parked cars, {} people", lively.lamps, lively.trees, lively.cars.len(), lively.people.len()));
    }
    lap(&mut t, "street life");
    let n = roadside::thickets(&rs, &land, &mut puts, &mut shapes, &mut store, &g);
    if n > 0 {
        report.push(format!("{n} bushes along the country roads"));
    }
    if shapes.get("traffic_light", &mut store).is_some() {
        street::lights(&rs, &land, &mut puts);
    }
    let wires = roadside::wires(&puts);
    let sea = p.sea_level();
    for (q, k) in terrain::Far::new(&land, sea).trees() {
        let id = if k < 0.42 { "tree_beech" } else if k < 0.55 { "tree_oak" } else if k < 0.68 { "tree_pine" } else { "tree_spruce" };
        if shapes.get(id, &mut store).is_some() {
            let mut t = Put::new(id, q, (k * 9973.0) % 360.0);
            let s = 0.8 + 0.5 * (k * 611.0).fract();
            t.scale = [s, s * 1.05, s];
            (t.solid, t.far) = (false, true);
            puts.push(t);
        }
    }

    lap(&mut t, "lines and things");
    // ---- materials of the ground and the roads
    progress(0.16, "Painting the ground");
    let mut meshes: Vec<Mesh> = Vec::new();
    let mut tiles: BTreeMap<(i32, i32), String> = BTreeMap::new();
    let mut ground_maps = crate::det::HashMap::default();
    let need: BTreeSet<(i32, i32)> = ground.iter().map(|c| c.tile).chain(parts.iter().filter_map(|p| if let Skin::Ground(t) = p.skin { Some(t) } else { None })).collect();
    for (k, t) in need.iter().enumerate() {
        progress(0.16 + 0.14 * k as f32 / need.len() as f32, "Painting the ground");
        let (m, var) = terrain::paint(&land, *t, &mut store);
        if let Some(v) = var {
            ground_maps.insert(m.to_lowercase(), v);
        }
        tiles.insert(*t, m);
    }
    lap(&mut t, "ground pictures");
    for c in ground {
        meshes.push(Mesh { name: c.name, material: tiles[&c.tile].clone(), surface: Some(c.surface), buf: c.buf, cast: true, lod: true });
    }
    let mut skins: BTreeMap<Skin, String> = BTreeMap::new();
    for part in joined(parts) {
        let m = match &part.skin {
            Skin::Ground(t) => tiles[t].clone(),
            s => match skins.get(s) {
                Some(m) => m.clone(),
                None => {
                    let m = skin(s, &mut store);
                    skins.insert(s.clone(), m.clone());
                    m
                }
            },
        };
        meshes.push(Mesh { name: part.name, material: m, surface: part.surface, buf: part.buf, cast: part.cast, lod: false });
    }
    if let (Some(q), true) = (&path, rs.roads.iter().any(|r| r.race)) {
        // the line and the grid boxes painted on the road
        let mut b = Buf::default();
        start_paint(&mut b, q, &rs, &sp);
        meshes.push(Mesh { name: "paint_start".into(), material: skins.entry(Skin::Line(LineColour::White)).or_insert_with(|| skin(&Skin::Line(LineColour::White), &mut store)).clone(), surface: None, buf: b, cast: false, lod: false });
    }
    let (kerbs, lanes) = street::furnish(&rs, &land);
    if !kerbs.is_empty() {
        meshes.push(Mesh { name: "kerbstones".into(), material: store.own("concrete"), surface: Some("CONCRETE"), buf: kerbs, cast: false, lod: false });
    }
    for t in &tunnels {
        for (name, look, buf, solid) in [("lining", "concrete", &t.lining, true), ("walls", "concrete", &t.walls, true), ("glow", "glow_white", &t.glow, false)] {
            if !buf.is_empty() {
                meshes.push(Mesh { name: format!("{}_{name}", t.name), material: store.own(look), surface: solid.then_some("WALL"), buf: buf.clone(), cast: solid, lod: false });
            }
        }
    }
    let mut painted: Vec<(LineColour, &str, Buf)> = vec![(LineColour::White, "paint_parking", lanes)];
    painted.extend(street::markings(&p, &g).into_iter().map(|(c, b)| (c, match c { LineColour::White => "marks_white", LineColour::Yellow => "marks_yellow", LineColour::Red => "marks_red", LineColour::Blue => "marks_blue", LineColour::Rubber => "marks_rubber" }, b)));
    for (c, name, buf) in painted {
        if !buf.is_empty() {
            meshes.push(Mesh { name: name.into(), material: skins.entry(Skin::Line(c)).or_insert_with(|| skin(&Skin::Line(c), &mut store)).clone(), surface: None, buf, cast: false, lod: false });
        }
    }
    let bays = pads::bays(&p, &land, &|x, z| g.below(x, land.height(x, z) + 1.5, z).map(|h| h.y));
    if !bays.is_empty() {
        meshes.push(Mesh { name: "paint_bays".into(), material: skins.entry(Skin::Line(LineColour::White)).or_insert_with(|| skin(&Skin::Line(LineColour::White), &mut store)).clone(), surface: None, buf: bays, cast: false, lod: false });
    }
    if let Some(y) = sea {
        let pic = store.own_picture("water");
        let m = store.thing("water", &pic, [1.0; 3], 0.06, 0.0, super::mats::Look::Solid);
        meshes.push(Mesh { name: "sea".into(), material: m, surface: None, buf: terrain::sea(&land, y), cast: false, lod: false });
    }
    if let Some(w) = &land.ground.water {
        let pic = store.own_picture("water");
        let m = store.thing("water", &pic, [1.0; 3], 0.06, 0.0, super::mats::Look::Solid);
        let (sheets, low) = terrain::waters(&land, w);
        let (mut lakes, mut long) = (0, 0.0);
        for b in &w.bodies {
            if b.is_stream() { long += b.length() } else { lakes += 1 }
        }
        report.push(format!("{lakes} lake(s) and river(s), {:.1} km of streams", long / 1000.0));
        for (r, q) in low.iter().take(5) {
            notes.push(format!("{} runs lower than the water at {:.0}, {:.0}: there is none on the road, but it stands over it beside it. Lift the road there", rs.roads[*r].def.name, q[0], q[2]));
        }
        for (name, buf) in sheets {
            // (the water of the land beyond the map is out of reach)
            if name != "water_beyond" && !look {
                under.push((format!("wade_{}", &name[6..]), "SAND", terrain::wading(&buf)));
            }
            meshes.push(Mesh { name, material: m.clone(), surface: None, buf, cast: false, lod: false });
        }
    }
    let (far, img, mean) = terrain::beyond(&land, sea, quick);
    let far_pic = store.plain("far_land", img, mean, [1.0; 2]);
    let far_mat = store.thing("grass_far_land", &far_pic, [1.0; 3], 0.95, 0.0, super::mats::Look::Solid);
    meshes.push(Mesh { name: "far_land".into(), material: far_mat, surface: None, buf: far, cast: false, lod: false });

    lap(&mut t, "far land");
    // ---- the scene
    progress(0.32, "Writing the shapes");
    let mut b = SceneBuilder::new(&id);
    let stem = Some(crate::ids::slug(&p.layout.id)).filter(|s| !s.is_empty()).unwrap_or_else(|| "main".into());
    let lstem = format!("layout_{stem}");
    b.container(&lstem, true);
    let mut used: BTreeSet<&str> = BTreeSet::new();
    let mut refs: Vec<MeshRef> = Vec::new();
    // (parts of one road may share a name: other ground, another surface)
    let mut names: BTreeSet<String> = BTreeSet::new();
    for m in &mut meshes {
        let base = m.name.clone();
        let mut k = 1;
        while !names.insert(crate::track::materials::safe(&m.name)) {
            k += 1;
            m.name = format!("{base}_n{k}");
        }
    }
    let made: Vec<Result<Vec<(String, V3, V3, usize)>>> = meshes.par_iter().map(|m| write_mesh(m, &out)).collect();
    let mut tri_count = 0;
    for (m, w) in meshes.iter().zip(made) {
        for (name, lo, hi, n) in w? {
            tri_count += n;
            let path = format!("content\\tracks\\{id}\\static_mesh\\{name}.mesh");
            let e = meshout::smesh(&name, &path, lo, hi, m.surface, false);
            b.add(m.surface.map(|_| lstem.as_str()), e);
            if let Some(s) = m.surface {
                used.insert(s);
            }
            if m.name != "far_land" && m.name != "sea" && !m.name.starts_with("water_") {
                refs.push(MeshRef { file: out.join("static_mesh").join(format!("{name}.mesh")), lo, hi, drawn: true, ground: m.surface.is_some(), drivable: m.surface.map_or(false, |s| flags[surface_index(s) as usize]) });
            }
        }
    }
    let dark = store.own("paint_black");
    for (k, buf) in wires.into_iter().enumerate() {
        let name = format!("wires_{k}");
        if let Some((bytes, lo, hi)) = meshout::encode(&name, &[Level { from: 0.0, parts: vec![(dark.clone(), buf)] }], Flags { cast: false, until: 450.0, ..Default::default() }) {
            std::fs::write(out.join("static_mesh").join(format!("{name}.mesh")), bytes)?;
            b.add(None, meshout::smesh(&name, &format!("content\\tracks\\{id}\\static_mesh\\{name}.mesh"), lo, hi, None, false));
        }
    }
    for (name, s, buf) in under {
        // (never seen: collision only)
        let l = [Level { from: 0.0, parts: vec![(crate::track::meshes::COLLIDER_MATERIAL.to_string(), buf)] }];
        let Some((bytes, lo, hi)) = meshout::encode(&name, &l, Flags { collider: true, ..Default::default() }) else { continue };
        std::fs::create_dir_all(out.join("static_mesh").join("physics"))?;
        std::fs::write(out.join("static_mesh").join("physics").join(format!("{name}.mesh")), bytes)?;
        b.add(Some(&lstem), meshout::smesh(&name, &format!("content\\tracks\\{id}\\static_mesh\\physics\\{name}.mesh"), lo, hi, Some(s), true));
        used.insert(s);
    }
    let real = props::real_trees(&mut puts, &mut shapes, &clear);
    if real > 0 {
        report.push(format!("{real} trees and bushes are the game's own"));
    }
    let things = props::write(&puts, &shapes, &store, &mut b, &[lstem.clone()])?;
    if look {
        write_file(&out, "ui\\look.json", serde_json::to_string(&props::stand_ins(&shapes, &id))?.as_bytes())?;
    }
    notes.extend(shapes.notes.iter().cloned());
    let life = roam::add(&p, &rs, None, &g, game.map(|x| x.0), lively, &mut b);
    notes.extend(life.notes.iter().cloned());
    report.extend(life.report.iter().cloned());
    if puts.iter().any(|q| q.solid) || life.walls {
        used.insert(props::WALL);
    }
    let mut lamps = things.lamps + props::lights(&p, &mut b);
    for t in &tunnels {
        for (k, q) in t.lamps.iter().enumerate() {
            // (on by day too)
            props::light(&mut b, &format!("light_{}_{k}", t.name), &props::lamp(*q, [0.0, -1.0, 0.0], [1.0, 0.93, 0.8], 15.0, 150.0, 6000.0, false), false);
            lamps += 1;
        }
    }
    report.push(format!("{} mesh triangles; {} things of {} kinds, {lamps} lamp(s)", tri_count, things.instances, things.meshes));

    lap(&mut t, "meshes written");
    // ---- grass
    let (geo, geo_note) = place(&p);
    notes.extend(geo_note);
    // (standing grass needs the picture of the ground's colours: too long for
    // a quick look at a whole town)
    let grass = !quick || g.triangle_count() < 1_500_000;
    if let Some((pk, content)) = game.filter(|_| grass) {
        progress(0.42, "Growing the grass");
        let cat = shelf::plants(content, pk);
        let keep: cover::Keep = puts.iter().filter_map(|q| {
            let s = shapes.have[&q.asset].as_ref()?;
            let r = if s.plant { 0.25 } else { (s.hi[0] - s.lo[0]).min(s.hi[2] - s.lo[2]) * 0.5 };
            (r > 0.2).then_some(([q.pos[0], q.pos[2]], r.min(14.0)))
        }).collect();
        let n = cover::grow(&land, &cat, pk, &g, &keep, if quick { 0.3 } else { 1.0 }, &mut b);
        report.push(format!("{n} tufts of grass"));
    }

    // ---- main scene: where it is, what its surfaces are, the haze
    let name = free_name(&p.name, &id, pkg);
    if !name.eq_ignore_ascii_case(p.name.trim()) {
        notes.push(format!("the map is called {name:?} in the game"));
    }
    let info = gameplay::track_info(&name, &geo);
    let mut ti = Msg::default();
    ti.push(1, Val::Msg(info.clone()));
    let mut e = Entity::new("track_info", "Track Info", 111, ti);
    e.distance_override = Some(100_000.0);
    b.add(None, e);
    let defs = surface_defs(&used, pkg);
    b.add(None, Entity::new("surfaces", "Surface Def", 109, surfaces::actor_data(&defs)));
    let low = g.bounds().0[1];
    let mut gs = Msg::default();
    gs.set_f32(1, (low - 50.0).floor());
    gs.set_f32(50, 1.0);
    gs.set_f32(51, 0.02);
    gs.set_varint(60, 1);
    gs.set_str(61, "content\\tracks\\common_assets\\curves\\omni_haze_density_by_sun_elevation.curve");
    b.main.graphics = Some(gs);

    // ---- the layout: lines, places, zones, cameras, sound
    let centre: Vec<V3> = play.ideal.as_ref().map(|i| i.samples.iter().map(|s| s.pos).collect()).unwrap_or_default();
    let closed = play.ideal.as_ref().map_or(false, |i| i.closed);
    for e in crate::track::build::layout_splines(&stem, &centre, closed, play.ideal.as_ref(), play.pit.as_ref()) {
        b.add(Some(&lstem), e);
    }
    let made = spawns::write(&mut b, &stem, &sp);
    let pick = |x: &str| made.iter().find(|m| m.starts_with(x)).cloned();
    let mut extra: Vec<String> = Vec::new();
    if let Some(z) = &play.zones {
        extra.extend(crate::track::pits::write(&mut b, &stem, z));
    }
    extra.extend(starts::drs(&p, play.ideal.as_ref(), &mut b, &stem));
    extra.extend(cameras::flyover(&p, path.as_ref(), &g, &mut b, &stem));
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut tv = Vec::new();
    if let Some(l) = &play.ideal {
        let w = cameras::write_tv(&mut b, &stem, &cameras::tv(&p, l, path.as_ref(), &g), l);
        report.push(format!("{} TV cameras", w.cameras));
        tv = w.stems;
        files.extend(w.files);
    }
    let bounds = extent(&rs, play.ideal.as_ref(), &land);
    sound(&p, &mut b, &id, bounds, low, play.ideal.as_ref(), &tunnels.iter().flat_map(|t| t.along.iter().enumerate().map(move |(k, q)| (format!("{}_{k}", t.name), *q))).collect::<Vec<_>>());
    files.extend(life.files.iter().cloned());

    lap(&mut t, "grass, lines");
    // ---- light
    progress(0.48, "Writing the pictures");
    let nm = store.finish()?;
    report.push(format!("{nm} materials, {} pictures ({:.0} MB)", store.textures, store.bytes as f64 / 1048576.0));
    if !store.missing_templates().is_empty() {
        notes.push(format!("material templates not found in the game: {}", store.missing_templates().join(", ")));
    }
    progress(0.62, "Baking the light");
    let all = refs.clone();
    let roads_box = road_box(&rs, &land);
    let inp = bakes::Inputs { out: &out, track: &id, meshes: refs, materials: store.info.clone(), ground_maps, drivable: roads_box, extra_occluders: things.shade.solid, extra_foliage: things.shade.leaves };
    let mut gs = b.main.graphics.take().unwrap_or_default();
    let r = bakes::run(&inp, if quick { bakes::Switches { ao: false, probes: false, pigment: grass } } else { bakes::Switches::from_env() }, &mut b, &mut gs)?;
    b.main.graphics = Some(gs);
    report.extend(r.lines);

    lap(&mut t, "pictures written, light");
    // ---- the tarmac's rubber and grip
    progress(0.84, "Writing the lines");
    let (glo, ghi) = drivable_box(&g, &flags);
    let frame = glo[0].is_finite().then(|| dyntrack::frame_for(glo, ghi));
    let layout_name = layout_name(&p);
    let mut preset = false;
    if let Some(f) = &frame {
        if let Some(st) = gameplay::write_preset(&out, &gameplay::preset_name(&layout_name), &g, &ks, &play, f)? {
            preset = true;
            report.push(format!("dynamic track: {} tiles, {} road cells", st.tiles, st.road_cells));
        }
    }
    gameplay::write_splines(&out, &id, &stem, &play, &info)?;
    b.external("camera_sequence_car", declare::CAMERA_SEQUENCE, &declare::CAMERA_SEQUENCE_KINDS);
    for (rel, bytes) in files.into_iter().chain(b.finish()) {
        write_file(&out, &rel, &bytes)?;
    }
    let mut dt = Msg::default();
    dt.set_varint(2, 1);
    dt.set_f32(4, 0.98);
    match (&frame, preset) {
        (Some(f), true) => {
            dt.push(8, Val::Msg(crate::track::scene::v3(f.centre)));
            dt.set_f32(9, f.extent);
        }
        _ => dt.set_f32(9, dyntrack::STOCK_EXTENT),
    }
    let mut tr = Msg::default();
    tr.push(1, Val::Msg(dt));
    tr.push(2, Val::Msg(Msg::default()));
    if let Some(a) = p.place.extra.get("altitude").and_then(|x| x.as_f64()).filter(|a| a.abs() < 9000.0) {
        tr.set_f32(3, a as f32);
    }
    std::fs::write(out.join(format!("{id}.track")), tr.encode())?;

    lap(&mut t, "tarmac");
    if look {
        progress(1.0, "Done");
        return Ok(Built { id, name, dir: out, report, notes });
    }
    // ---- pictures for the menus, the rows that make it a track
    progress(0.90, "Taking the map's picture");
    std::fs::create_dir_all(out.join("ui"))?;
    let own = p.dir.join("preview.png");
    if quick && own.is_file() {
        // (the editor's)
        std::fs::copy(&own, out.join("ui").join("preview.png"))?;
    } else {
        let img = if quick { from_above(&land, &rs) } else { picture(&all, &store, &land, &rs, path.as_ref(), &puts, &shapes)? };
        super::cli::png(&out.join("ui").join("preview.png"), &img)?;
    }
    lap(&mut t, "map's picture");
    let ways: Vec<chart::Way> = rs.roads.iter().map(|r| chart::way(&r.line.iter().map(|s| s.pos).collect::<Vec<_>>(), r.line.iter().map(|s| s.half).sum::<f32>() / r.line.len().max(1) as f32, r.closed)).collect();
    let gh = land.ground.hi();
    let n = chart::write(&out, &id, &ways, ([land.ground.x0, land.ground.z0], [gh[0], gh[1]]), &|x, z| terrain::seen(&land, x, z), pkg, quick)?;
    report.push(format!("free roam map: {n} tiles"));
    lap(&mut t, "free roam map");
    let mut ui_notes = Vec::new();
    // without a racing line the map pictures show the first road
    let shown: Vec<V3> = if centre.is_empty() { rs.roads.iter().max_by(|a, b| a.length.total_cmp(&b.length)).map(|r| r.line.iter().map(|s| s.pos).collect()).unwrap_or_default() } else { centre.clone() };
    let ui_files = crate::track::uiimages::write(&out, &name, &layout_name, Some(&out.join("ui")), &shown, closed, bounds, &mut ui_notes)?;
    let decl = LayoutDecl {
        name: layout_name.clone(), ac1: String::new(), layout_container: lstem, timelines: pick("timelines_"), grid: pick("spawnpoints_grid_"), pits: pick("spawnpoints_pitlane_"), hotlap: pick("spawnpoints_hotlap_"),
        extra, tv, length_m: play.ideal.as_ref().map_or(0, |i| i.length.round() as u32), grid_slots: sp.grid.len(), pit_slots: sp.pits.len(), bounds, ..Default::default()
    };
    let mut j = declare::json(&id, &name, "", &geo, &[decl], &ui_files, &notes);
    // (a race track with a car park stays a race track)
    if quick {
        j["quick"] = serde_json::json!(true);
    }
    if let Some(by) = lifted {
        // (for who lays the project over the built map)
        j["lifted"] = serde_json::json!(by);
    }
    map_fields(&mut j, &p, life.roam && !rs.roads.iter().any(|r| r.race));
    write_decl(&out, &j)?;
    report.push(format!("{:.0} s", t0.elapsed().as_secs_f32()));
    std::fs::write(out.join("ui").join("build_report.txt"), report.iter().cloned().chain(notes.iter().map(|n| format!("note: {n}"))).collect::<Vec<_>>().join("\n"))?;
    progress(1.0, "Done");
    Ok(Built { id, name, dir: out, report, notes })
}

pub fn write_decl(out: &Path, j: &serde_json::Value) -> Result<()> {
    write_file(out, "ui\\track_decl.json", serde_json::to_string_pretty(j)?.as_bytes())?;
    crate::track::build::finished(out);
    Ok(())
}

/// What the declaration says beyond a converted track's.
/// (`freeroam`: made for driving about; the places and the traffic are in
/// `ui\free_roam.json`)
pub fn map_fields(j: &mut serde_json::Value, p: &Project, free_roam: bool) {
    j["made_with"] = serde_json::json!("ACECM track editor");
    j["author"] = serde_json::json!(p.author);
    j["description"] = serde_json::json!(p.description);
    j["freeroam"] = serde_json::json!(free_roam);
    j["terrainchart"] = serde_json::json!(super::chart::name(j["track_id"].as_str().unwrap_or_default()));
}

pub fn layout_name(p: &Project) -> String {
    let want = p.layout.extra.get("name").and_then(|x| x.as_str()).unwrap_or(&p.layout.id);
    let n = crate::track::build::layout_word(want);
    if n.is_empty() { "Main".into() } else { n }
}

pub fn write_file(out: &Path, rel: &str, bytes: &[u8]) -> Result<()> {
    let f = out.join(rel.replace('\\', "/"));
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&f, bytes).with_context(|| format!("write {}", f.display()))
}

/// Flat meadows round the roads of a map without any ground.
fn around(rs: &roads::Roads) -> Painted {
    let (mut lo, mut hi, mut y, mut n) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2], 0.0f64, 0usize);
    for s in rs.roads.iter().flat_map(|r| &r.line) {
        lo = [lo[0].min(s.pos[0]), lo[1].min(s.pos[2])];
        hi = [hi[0].max(s.pos[0]), hi[1].max(s.pos[2])];
        y += s.pos[1] as f64;
        n += 1;
    }
    if n == 0 {
        return Painted::flat(512.0, 8.0, 0.0);
    }
    let (c, m) = (8.0f32, 300.0);
    let (nx, nz) = (((hi[0] - lo[0] + 2.0 * m) / c).ceil() as usize + 1, ((hi[1] - lo[1] + 2.0 * m) / c).ceil() as usize + 1);
    Painted { nx, nz, cell: c, x0: ((lo[0] - m) / c).floor() * c, z0: ((lo[1] - m) / c).floor() * c, h: vec![(y / n as f64) as f32; nx * nz], paint: vec![0; nx * nz], water: None }
}

/// The parts of a block that look and drive alike in one mesh. The game pays
/// for each mesh on its own, seen or not: a city of 5300 (every crossing,
/// corner and line had one) ran at 75 pictures a second on a card that was
/// half asleep.
fn joined(parts: Vec<Part>) -> Vec<Part> {
    let mut all: BTreeMap<(Skin, Option<&'static str>, bool, (i32, i32)), Buf> = BTreeMap::new();
    for p in parts {
        if p.buf.is_empty() {
            continue;
        }
        let (lo, hi) = p.buf.bounds();
        let c = |k: usize| ((lo[k] + hi[k]) * 0.5 / terrain::CHUNK).floor() as i32;
        all.entry((p.skin, p.surface, p.cast, (c(0), c(2)))).or_default().add(&p.buf, |q| q, |n| n);
    }
    all.into_iter().map(|((skin, surface, cast, (x, z)), buf)| {
        let what = match &skin {
            Skin::Paved(_) | Skin::Raced => "road", Skin::Joint(_) => "joint", Skin::Ground(_) => "side", Skin::Slabs => "pavement", Skin::Kerb => "kerb", Skin::Line(_) => "paint", Skin::Concrete => "concrete", Skin::Stone => "stone", Skin::Edge(_) => "fray",
        };
        Part { name: format!("{what}_{x}_{z}"), skin, surface, buf, cast }
    }).collect()
}

/// The material of a road part.
pub(super) fn skin(s: &Skin, store: &mut Store) -> String {
    let asphalt = Some(("det_asphalt", 1.6));
    let one = [1.0; 3];
    let paved = |p: &Paving, joint: bool, store: &mut Store| -> String {
        let (pic, name, layer, tint, rough) = match p {
            Paving::Asphalt => ("road_asphalt", "asphalt", asphalt, one, 0.85),
            Paving::OldAsphalt => ("road_old_asphalt", "asphalt_old", asphalt, one, 0.88),
            Paving::Concrete => ("road_concrete", "road_concrete", None, one, 0.85),
            Paving::Gravel => ("road_loose", "road_gravel", Some(("det_soil", 2.0)), [0.95, 0.98, 1.05], 0.93),
            Paving::Dirt => ("road_loose", "road_dirt", Some(("det_soil", 2.0)), [0.80, 0.72, 0.62], 0.94),
            Paving::Sand => ("road_loose", "road_sand", Some(("det_soil", 2.0)), [1.25, 1.12, 0.92], 0.94),
            Paving::Cobbles => ("road_cobbles", "road_cobbles", None, one, 0.8),
        };
        let _ = joint;
        let pic = store.own_picture(pic);
        store.layered(name, &pic, tint, [layer, None, None], "", rough)
    };
    match s {
        Skin::Paved(p) => paved(p, false, store),
        Skin::Joint(p) => paved(p, true, store),
        Skin::Raced => {
            let pic = store.own_picture("road_race");
            store.layered("asphalt_race", &pic, one, [asphalt, None, None], "", 0.84)
        }
        Skin::Kerb => {
            let pic = store.own_picture("kerb");
            store.layered("kerb", &pic, one, [None; 3], "", 0.65)
        }
        Skin::Line(c) => {
            let pic = store.own_picture("paint_line");
            let (n, t) = match c { LineColour::White => ("line_white", one), LineColour::Yellow => ("line_yellow", [1.0, 0.72, 0.16]), LineColour::Red => ("line_red", [0.72, 0.06, 0.05]), LineColour::Blue => ("line_blue", [0.05, 0.16, 0.55]), LineColour::Rubber => ("tyre_marks", one) };
            let pic = if *c == LineColour::Rubber { store.own_picture("tyre_marks") } else { pic };
            store.decal(n, &pic, t, 0.6)
        }
        Skin::Concrete => store.own("concrete"),
        Skin::Stone => store.own("stone"),
        Skin::Slabs => {
            let pic = store.own_picture("pavement");
            store.layered("pavement", &pic, [0.86, 0.85, 0.83], [None; 3], "", 0.86)
        }
        Skin::Edge(race) => {
            let pic = store.own_picture(if *race { "edge_swept" } else { "edge_frayed" });
            store.decal(if *race { "edge_swept" } else { "edge_frayed" }, &pic, one, 0.95)
        }
        Skin::Ground(_) => String::new(),
    }
}

/// Write one mesh, in pieces the game's own sizes allow.
pub(super) fn write_mesh(m: &Mesh, out: &Path) -> Result<Vec<(String, V3, V3, usize)>> {
    const MAX: usize = 48_000;
    let mut r = Vec::new();
    let mut parts: Vec<Buf> = Vec::new();
    if m.buf.tris() <= MAX {
        parts.push(m.buf.clone());
    } else {
        parts.extend(m.buf.idx.chunks(MAX * 3).map(|i| m.buf.compact(i)));
    }
    for (k, b) in parts.into_iter().enumerate() {
        let name = crate::track::materials::safe(&if k == 0 { m.name.clone() } else { format!("{}_p{k}", m.name) });
        let n = b.tris();
        let mut levels = vec![Level { from: 0.0, parts: vec![(m.material.clone(), b)] }];
        if m.lod && n > 1500 {
            let mut last = n;
            for (from, ratio, error) in [(260.0f32, 0.30f32, 0.004f32), (700.0, 0.10, 0.012)] {
                let s = levels[0].parts[0].1.simplify(ratio, error);
                if (s.tris() as f32) < 0.75 * last as f32 && !s.is_empty() {
                    last = s.tris();
                    levels.push(Level { from, parts: vec![(m.material.clone(), s)] });
                }
            }
        }
        let f = Flags { cast: m.cast, far: false, ground: m.surface.is_some(), ..Default::default() };
        if let Some((bytes, lo, hi)) = meshout::encode(&name, &levels, f) {
            std::fs::write(out.join("static_mesh").join(format!("{name}.mesh")), bytes)?;
            r.push((name, lo, hi, n));
        }
    }
    Ok(r)
}

/// The start line, a chequered one, and the grid boxes.
fn start_paint(b: &mut Buf, path: &lines::Path, rs: &roads::Roads, sp: &spawns::Spawns) {
    let at = |p: V3| -> Option<(&roads::BuiltRoad, f32, f32)> {
        rs.roads.iter().filter(|r| r.race).map(|r| { let (s, u) = r.nearest(p); (r, s, u, v::dist(r.at(s).pos, p)) }).min_by(|a, b| a.3.total_cmp(&b.3)).map(|x| (x.0, x.1, x.2))
    };
    if let Some(gt) = sp.gates.iter().find(|g| g.n == 0) {
        let c = v::mul(gt.corners.iter().fold([0.0; 3], |a, x| v::add(a, *x)), 0.25);
        if let Some((r, s, _)) = at(c) {
            let h = r.at(s).half - 0.2;
            roadmesh::bar(b, r, s, -h, h, 0.5);
        }
    }
    for g in &sp.grid {
        let Some((r, s, u)) = at(g.pos) else { continue };
        // which way the car looks along this road
        let d = if v::dot(r.at(s).fwd, g.fwd) >= 0.0 { 1.0 } else { -1.0 };
        let front = s + d * 2.7;
        roadmesh::bar(b, r, front, u - 1.25, u + 1.25, 0.12);
        for sg in [-1.0f32, 1.0] {
            roadmesh::bar(b, r, front - d * 0.55, u + sg * 1.25 - 0.06, u + sg * 1.25 + 0.06, 1.0);
        }
    }
    let _ = path;
}

/// The part of the map the menus show: the layout, else every road.
fn extent(rs: &roads::Roads, ideal: Option<&Line>, land: &Land) -> ([f32; 2], [f32; 2]) {
    let pts: Vec<V3> = match ideal {
        Some(l) => l.samples.iter().map(|s| s.pos).collect(),
        None => rs.roads.iter().flat_map(|r| r.line.iter().map(|s| s.pos)).collect(),
    };
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in pts {
        lo = [lo[0].min(p[0]), lo[1].min(p[2])];
        hi = [hi[0].max(p[0]), hi[1].max(p[2])];
    }
    // (room round the line: the map's picture ends at this frame)
    let m = 0.035 * (hi[0] - lo[0]).max(hi[1] - lo[1]);
    if lo[0].is_finite() { ([lo[0] - m, lo[1] - m], [hi[0] + m, hi[1] + m]) } else { ([land.ground.x0, land.ground.z0], land.ground.hi()) }
}

fn road_box(rs: &roads::Roads, land: &Land) -> ([f32; 2], [f32; 2]) {
    let (lo, hi) = extent(rs, None, land);
    ([lo[0] - 20.0, lo[1] - 20.0], [hi[0] + 20.0, hi[1] + 20.0])
}

fn drivable_box(g: &Ground, flags: &[bool]) -> (V3, V3) {
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for t in g.triangles().iter().filter(|t| flags.get(t.surface as usize).copied().unwrap_or(false)) {
        for p in t.v {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    (lo, hi)
}

/// The map's sounds: its air, tunnels, and what the map maker put down.
pub fn sound(p: &Project, b: &mut SceneBuilder, id: &str, bounds: ([f32; 2], [f32; 2]), low: f32, line: Option<&Line>, bores: &[(String, V3)]) -> usize {
    let mut rev: Vec<crate::track::audio::Reverb> = Vec::new();
    for (n, q) in bores {
        rev.push(crate::track::audio::Reverb { name: format!("fmod_snap_underpass_{n}"), at: *q, underpass: true, half: 14.0, height: 9.0 });
    }
    for o in &p.objects {
        if o.kind == "prop" && o.s("asset") == Some("tunnel") {
            rev.push(crate::track::audio::Reverb { name: format!("fmod_snap_underpass_{}", o.id), at: o.pos, underpass: true, half: 14.0, height: 9.0 });
        }
    }
    let (lo, hi) = bounds;
    crate::track::audio::write(b, id, ([lo[0], low, lo[1]], [hi[0], low + 40.0, hi[1]]), &rev, line);
    own_sounds(p, b, &format!("fmod_{id}_track"))
}

/// `sound` objects as Zone Sound entities (sphere), and what crowds are
/// heard as where the editor did not say it (it spreads them out into
/// `sound` objects with `of` when it saves a map).
pub fn own_sounds(p: &Project, b: &mut SceneBuilder, container: &str) -> usize {
    let mut n = 0;
    let mut put = |id: &str, ev: &str, bank: &str, at: V3, r: f32, volume: f32, fade: bool| {
        let r = r.clamp(1.0, 5000.0);
        let mut e = Entity::new(&format!("sound_{id}"), "Zone Sound", 125, crate::track::audio::sphere(ev, bank, r, volume.clamp(0.0, 4.0), fade));
        e.position = at;
        e.bounds = Some(([-r, -r], [r, r]));
        b.container(container, false);
        b.add(Some(container), e);
        n += 1;
    };
    for o in p.of_kind("sound") {
        let Some(ev) = o.s("event").filter(|e| e.starts_with("event:/")) else { continue };
        let bank = o.s("bank").unwrap_or(if ev.starts_with("event:/free_roam/") { "content\\sfx\\free_roam.bank" } else { "content\\sfx\\environment.bank" });
        put(&o.id, ev, bank, o.pos, o.f("radius").unwrap_or(40.0), o.f("volume").unwrap_or(1.0), o.b("fade") == Some(true));
    }
    for o in p.of_kind("crowd") {
        let l = o.points("points");
        let told = p.of_kind("sound").any(|s| s.s("of") == Some(&o.id));
        if l.len() < 3 || told || o.b("heard") == Some(false) {
            continue;
        }
        let many = super::people::area(&l) / 100.0 * o.f("per_100m2").unwrap_or(12.0);
        let (ev, r) = match many {
            m if m >= 300.0 => ("crowd_wide", 150.0),
            m if m >= 60.0 => ("crowd_mid", 125.0),
            m if m >= 12.0 => ("crowd_narrow", 100.0),
            _ => continue,
        };
        let (lo, hi) = l.iter().fold(([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]), |a, q| ([0, 1, 2].map(|k| a.0[k].min(q[k])), [0, 1, 2].map(|k| a.1[k].max(q[k]))));
        let at = v::add(v::lerp3(lo, hi, 0.5), [0.0, 1.5, 0.0]);
        put(&format!("{}_heard", o.id), &format!("event:/environment/{ev}"), "content\\sfx\\environment.bank", at, (r + v::flat(lo, hi) * 0.5).round(), 1.0, true);
    }
    n
}

/// Cast rays at the built map for its menu picture.
/// The map from above, for a quick build.
fn from_above(land: &Land, rs: &roads::Roads) -> crate::io::texture::Image {
    let (w, h) = (640usize, 360usize);
    let (lo, hi) = extent(rs, None, land);
    let m = ((hi[0] - lo[0]) / w as f32).max((hi[1] - lo[1]) / h as f32).max(0.5);
    let c = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
    let px: Vec<u8> = (0..w * h).into_par_iter().flat_map_iter(|k| {
        let (x, z) = (c[0] + ((k % w) as f32 - w as f32 * 0.5) * m, c[1] + ((k / w) as f32 - h as f32 * 0.5) * m);
        let s = land.spot(x, z);
        let l = 0.75 + 0.45 * land.normal(x, z, m.max(1.0))[0];
        let col = if s.out < 0.0 { [0.16; 3] } else { terrain::seen(land, x, z).map(|v| v * l) };
        [0, 1, 2].map(|i| crate::track::textures::srgb(col[i].clamp(0.0, 1.0))).into_iter().chain([255])
    }).collect();
    crate::io::texture::Image { w: w as u32, h: h as u32, px }
}

fn picture(refs: &[MeshRef], store: &Store, land: &Land, rs: &roads::Roads, path: Option<&lines::Path>, puts: &[Put], shapes: &Shapes) -> Result<crate::io::texture::Image> {
    let mut tris: Vec<[V3; 3]> = Vec::new();
    let mut pay: Vec<u32> = Vec::new();
    let mut pal: Vec<Option<[f32; 3]>> = vec![None];
    let mut of: BTreeMap<String, u32> = BTreeMap::new();
    let mut mat = |m: &str, pal: &mut Vec<Option<[f32; 3]>>| -> u32 {
        let k = m.to_lowercase();
        *of.entry(k.clone()).or_insert_with(|| {
            // (0 = the ground: its colour depends on the place)
            if k.contains("\\grass_ground") { return 0; }
            pal.push(Some(store.info.get(&k).map(|i| i.albedo).unwrap_or([0.3; 3])));
            (pal.len() - 1) as u32
        })
    };
    for r in refs {
        let Ok(g) = bakes::read_geo(&r.file) else { continue };
        let k = mat(&g.material, &mut pal);
        for t in g.idx.chunks_exact(3) {
            tris.push([0, 1, 2].map(|i| g.pos[t[i] as usize]));
            pay.push(k);
        }
    }
    for p in puts {
        let Some(s) = shapes.have[&p.asset].as_ref() else { continue };
        if s.plant {
            // leaves as they stand, every card half as wide (it is half air)
            let Some(l) = s.levels.last() else { continue };
            for (m, b) in &l.parts {
                let k = mat(m, &mut pal);
                for q in b.pos.chunks_exact(4).filter(|_| m.contains("leaves")) {
                    let c = v::mul(v::add(v::add(q[0], q[1]), v::add(q[2], q[3])), 0.25);
                    let z = q.iter().map(|x| p.at(v::lerp3(c, *x, 0.72))).collect::<Vec<_>>();
                    tris.push([z[0], z[1], z[2]]);
                    pay.push(k);
                }
            }
            continue;
        }
        let Some(l) = s.levels.get(1).or(s.levels.last()) else { continue };
        for (m, b) in &l.parts {
            let k = mat(m, &mut pal);
            for t in b.idx.chunks_exact(3) {
                tris.push([0, 1, 2].map(|i| p.at(b.pos[t[i] as usize])));
                pay.push(k);
            }
        }
    }
    if tris.is_empty() {
        return Ok(crate::io::texture::Image { w: 1920, h: 1080, px: [30u8, 30, 34, 255].iter().copied().cycle().take(1920 * 1080 * 4).collect() });
    }
    let bvh = crate::track::bvh::Bvh::build(tris, pay);
    // look along the start straight, or the longest road, from above
    let (at, dir) = match path {
        Some(q) => { let n = q.pos.len(); let k = (110.0 / q.length * n as f32) as usize % n; (q.pos[k], q.fwd(k)) }
        None => rs.roads.iter().max_by(|a, b| a.length.total_cmp(&b.length)).map(|r| { let s = r.at(r.length * 0.4); (s.pos, s.fwd) }).unwrap_or(([0.0, land.height(0.0, 0.0), 0.0], [0.0, 0.0, 1.0])),
    };
    let f = v::norm([dir[0], 0.0, dir[2]]);
    let side = v::left_of(f);
    let mut eye = v::add(v::mad(v::mad(at, f, -70.0), side, 34.0), [0.0, 24.0, 0.0]);
    eye[1] = eye[1].max(land.height(eye[0], eye[2]) + 14.0);
    // out of whatever stands there: up until the view ahead is free
    let look = v::mad(at, f, 60.0);
    for _ in 0..14 {
        let d = v::norm(v::sub(look, eye));
        if bvh.hit(eye, d, 0.1, 45.0).is_none() && bvh.hit(eye, [0.0, 1.0, 0.0], 0.1, 60.0).is_none() {
            break;
        }
        eye[1] += 4.0;
    }
    let colour = |k: u32, p: V3| -> [f32; 3] { pal[k as usize].unwrap_or_else(|| terrain::seen(land, p[0], p[2])) };
    Ok(preview::draw(&bvh, &colour, eye, look, 1920, 1080))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_are_what_they_say() {
        let k = kinds();
        let of = |s: &str| k[surface_index(s) as usize];
        assert_eq!((of("ROAD"), of("PIT"), of("KERB"), of("GRASS"), of("GRAVEL"), of("OUT"), of("WALL"), of("LOOSE")), (Kind::Road, Kind::Pit, Kind::Kerb, Kind::Grass, Kind::Sand, Kind::Verge, Kind::Wall, Kind::Sand));
        assert_eq!((of("CONCRETE"), of("ROCK"), of("COBBLES"), of("DIRT")), (Kind::Concrete, Kind::Road, Kind::Road, Kind::Grass));
        let used: BTreeSet<&str> = ["ROAD", "WALL", "LOOSE"].into_iter().collect();
        let d = surface_defs(&used, None);
        assert_eq!(d.len(), 3);
        // a loose road does not brake a car like a gravel trap
        let l = d.iter().find(|x| x.key == "LOOSE").unwrap();
        assert!(l.msg.f32(12).unwrap_or(0.0) <= 0.021 && l.grip > 0.7, "{:?}", l.msg);
    }

    #[test]
    fn country_codes_and_names() {
        let mut p = Project::default();
        p.place.country = "DE".into();
        assert_eq!(place(&p).0.nation, "DEU");
        p.place.country = "Italy".into();
        assert_eq!(place(&p).0.nation, "ITA");
    }

    /// Sounds as stock writes them, and a crowd is heard unless the editor
    /// said so already or it is told not to be.
    #[test]
    fn crowds_and_sounds_are_heard() {
        let crowd = |id: &str, more: &str| format!(r#"{{"id":"{id}","kind":"crowd","pos":[0,0,0],"points":[[0,1,0],[40,1,0],[40,1,20],[0,1,20]],"per_100m2":10{more}}}"#);
        let l = [crowd("a", ""), crowd("b", r#","heard":false"#), crowd("c", ""),
            r#"{"id":"c_heard","kind":"sound","pos":[20,2,10],"event":"event:/environment/crowd_mid","bank":"content\\sfx\\environment.bank","radius":120,"fade":true,"of":"c"}"#.to_string(),
            r#"{"id":"w","kind":"sound","pos":[1,2,3],"event":"event:/free_roam/forest","radius":750,"fade":true}"#.to_string(),
            r#"{"id":"s","kind":"sound","pos":[1,2,3],"event":"event:/environment/swoosh","radius":15}"#.to_string()];
        let p = Project { objects: l.iter().map(|x| serde_json::from_str(x).unwrap()).collect(), ..Default::default() };
        let mut b = SceneBuilder::new("t");
        assert_eq!(own_sounds(&p, &mut b, "fmod_t_track"), 4);
        let z: std::collections::BTreeMap<String, Msg> = b.containers["fmod_t_track"].scene.entities.iter().map(|e| (e.1.name.clone(), e.1.actor.1.clone())).collect();
        let a = &z["sound_a_heard"];
        assert_eq!((a.str(7).as_deref(), a.varint(24), a.f32(11)), (Some("event:/environment/crowd_mid"), Some(1), Some(147.0)));
        assert!(!z.contains_key("sound_b_heard"));
        let w = &z["sound_w"];
        assert_eq!((w.str(6).as_deref(), w.varint(24), w.varint(21)), (Some("content\\sfx\\free_roam.bank"), Some(1), Some(1)));
        assert!(w.sub(15).is_some() && w.sub(30).is_some());
        assert_eq!((z["sound_s"].varint(24), z["sound_s"].varint(22)), (None, Some(1)));
    }
}
