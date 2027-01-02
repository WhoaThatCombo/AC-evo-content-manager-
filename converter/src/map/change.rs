//! A project based on an installed mod track or on one of the game's own: a
//! copy of the track under a new name, with the project's changes in it.
//!
//! - The copy: every file, with the paths inside that name the track's own
//!   folder pointing at the new one. The original is only read. Of a track of
//!   the game only the small files are copied, and go on naming the game's
//!   meshes and textures where they are (stock.rs).
//! - The changes go into the layout the project names (else the first one);
//!   things, lamps, sounds and parked cars into every layout.
//! - An object replaces the entity of the base its `from_track` (or its `id`)
//!   names
//!   and one of its kind within half a metre; `removed` leaves entities out by
//!   name. Timing lines, pit zones and DRS zones given replace the base's.
//! - Files nothing was changed in keep their bytes.

use anyhow::{anyhow, bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::build::{self, Built, Options, Progress};
use super::matout::Store;
use super::project::{Object, Project};
use super::props::{self, Shapes};
use super::scenery::{into_container, places as places_of, xf_of, Xf};
use super::v::{self, V3};
use super::stock::{self, Stock};
use super::{cameras, over, places, roam, scenery, starts};
use crate::io::kspkg::Pkg;
use crate::io::pb::{self, Msg, Val};
use crate::track::ai::{self, Line, Sample};
use crate::track::declare::{self, LayoutDecl};
use crate::track::geo::{Geo, Source};
use crate::track::ground::{Ground, Tri};
use crate::track::scene::{Entity, SceneBuilder};
use crate::track::{pits, spawns, surfaces};

/// One scene file, changed entity by entity.
pub(super) struct Scene {
    pub m: Msg,
    pub dirty: bool,
}

pub(super) fn name_of(e: &Msg) -> String {
    e.str(1).unwrap_or_default()
}

pub(super) fn kinds_of(e: &Msg) -> Vec<String> {
    e.all(3).filter_map(|v| if let Val::Bytes(b) = v { Some(String::from_utf8_lossy(b).into_owned()) } else { None }).collect()
}

pub(super) fn place_of(e: &Msg) -> V3 {
    e.sub(4).and_then(|t| t.sub(1)).map(|p| [p.f32(1).unwrap_or(0.0), p.f32(2).unwrap_or(0.0), p.f32(3).unwrap_or(0.0)]).unwrap_or([0.0; 3])
}

impl Scene {
    fn parse(b: &[u8]) -> Result<Scene> {
        Ok(Scene { m: Msg::parse(b)?, dirty: false })
    }
    fn empty() -> Scene {
        Scene { m: Msg::default(), dirty: true }
    }
    pub fn entities(&self) -> Vec<Msg> {
        self.m.subs(2)
    }
    /// Leave out the entities `f` picks; returns how many went.
    fn drop(&mut self, f: impl Fn(&Msg) -> bool) -> usize {
        let n = self.m.fields.len();
        self.m.fields.retain(|x| x.num != 2 || !match &x.val { Val::Bytes(b) => Msg::parse(b).map(|e| f(&e)).unwrap_or(false), Val::Msg(e) => f(e), _ => false });
        let gone = n - self.m.fields.len();
        self.dirty |= gone > 0;
        gone
    }
    fn add(&mut self, id: u64, e: &Entity) {
        self.push(e.encode(id), &e.kinds);
    }
    pub fn push(&mut self, e: Msg, kinds: &[String]) {
        for k in kinds {
            if !self.m.all(1).any(|v| matches!(v, Val::Bytes(b) if b == k.as_bytes())) {
                let at = self.m.fields.iter().rposition(|f| f.num == 1).map_or(0, |i| i + 1);
                self.m.fields.insert(at, pb::Field { num: 1, val: Val::Bytes(k.as_bytes().to_vec()) });
            }
        }
        let at = self.m.fields.iter().rposition(|f| f.num <= 2).map_or(0, |i| i + 1);
        self.m.fields.insert(at, pb::Field { num: 2, val: Val::Msg(e) });
        self.dirty = true;
    }
    /// Change entities in place; `f` says whether it did.
    fn edit(&mut self, f: impl Fn(&mut Msg) -> bool) {
        for x in &mut self.m.fields {
            if x.num != 2 {
                continue;
            }
            let Some(mut e) = (match &x.val { Val::Bytes(b) => Msg::parse(b).ok(), Val::Msg(m) => Some(m.clone()), _ => None }) else { continue };
            if f(&mut e) {
                x.val = Val::Msg(e);
                self.dirty = true;
            }
        }
    }
}

/// What a map is based on: a folder, or a track in the game's package.
enum Base {
    Folder(PathBuf),
    Game(Stock),
}

fn base(p: &Project, opt: &Options, pkg: Option<&Pkg>) -> Result<Base> {
    match source(p, opt) {
        Ok(d) => Ok(Base::Folder(d)),
        Err(e) => pkg.and_then(|k| stock::find(k, p.base.folder.trim())).map(Base::Game).ok_or(e),
    }
}

/// The folder a base track is in.
fn source(p: &Project, opt: &Options) -> Result<PathBuf> {
    let f = p.base.folder.trim();
    if f.is_empty() {
        bail!("the map does not say which track it is based on");
    }
    let direct = Path::new(f);
    if direct.is_absolute() {
        return direct.is_dir().then(|| direct.to_path_buf()).ok_or_else(|| anyhow!("the track this map is based on is not there any more: {f}"));
    }
    if !crate::slim::safe_name(f) {
        bail!("{f:?} is not a track folder's name");
    }
    let root = opt.tracks.clone().or_else(|| std::env::var_os("USERPROFILE").map(|h| Path::new(&h).join("Saved Games").join("ACE").join("mods").join("content").join("tracks"))).unwrap_or_default();
    let d = root.join(f);
    if d.is_dir() { Ok(d) } else { bail!("the track {f:?} this map is based on is not installed (looked in {})", root.display()) }
}

/// Every file of a folder, relative with backslashes.
fn list(dir: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).with_context(|| format!("read {}", d.display()))? {
            let e = e?;
            if e.file_type()?.is_dir() {
                todo.push(e.path());
            } else {
                out.push(e.path().strip_prefix(dir)?.to_string_lossy().replace('/', "\\"));
            }
        }
    }
    out.sort();
    Ok(out)
}

struct Lay {
    decl: LayoutDecl,
}

/// The layouts of an installed track: from its declaration when a converter
/// or this builder wrote it, else read off the names of its containers.
fn layouts(dir: &Path, files: &[String], main: &Scene) -> (Vec<Lay>, Option<serde_json::Value>) {
    let j: Option<serde_json::Value> = std::fs::read(dir.join("ui").join("track_decl.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let line = |c: &str| std::fs::read(dir.join("layouts").join(format!("{c}.ideal_line.aisplinedata"))).ok().and_then(|b| ai::parse(&b).ok());
    let bounds = |c: &str, l: Option<&ai::Parsed>| -> ([f32; 2], [f32; 2]) {
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        if let Some(l) = l {
            for p in &l.points {
                lo = [lo[0].min(p[0]), lo[1].min(p[2])];
                hi = [hi[0].max(p[0]), hi[1].max(p[2])];
            }
        } else if let Some(s) = std::fs::read(dir.join("containers").join(format!("{c}.scene"))).ok().and_then(|b| Scene::parse(&b).ok()) {
            for b in s.entities().iter().filter_map(|e| e.sub(13)) {
                if let (Some(a), Some(c)) = (b.sub(1), b.sub(2)) {
                    lo = [lo[0].min(a.f32(1).unwrap_or(0.0)), lo[1].min(a.f32(2).unwrap_or(0.0))];
                    hi = [hi[0].max(c.f32(1).unwrap_or(0.0)), hi[1].max(c.f32(2).unwrap_or(0.0))];
                }
            }
        }
        if lo[0].is_finite() { (lo, hi) } else { ([-500.0; 2], [500.0; 2]) }
    };
    // the picture frame of a declared layout, from its Race row
    let framed = |j: &serde_json::Value, i: usize| -> Option<([f32; 2], [f32; 2])> {
        let r = j["layouts"][i]["row_indices"][0].as_u64()? as usize;
        let h = j["container_rows"][r].as_str()?;
        let b: Option<Vec<u8>> = (0..h.len() / 2).map(|k| h.get(k * 2..k * 2 + 2).and_then(|x| u8::from_str_radix(x, 16).ok())).collect();
        let f = Msg::parse(&b?).ok()?.sub(8)?.sub(18)?;
        let (lo, k) = ([f.f32(2).unwrap_or(0.0), f.f32(3).unwrap_or(0.0)], f.f32(4)?);
        Some((lo, [lo[0] + k - f.f32(5).unwrap_or(0.0), lo[1] + k - f.f32(6).unwrap_or(0.0)]))
    };
    if let Some(j) = j.as_ref().filter(|j| j["format"] == declare::FORMAT) {
        let s = |v: &serde_json::Value| v.as_str().map(String::from);
        let l: Vec<Lay> = j["layouts"].as_array().into_iter().flatten().enumerate().filter_map(|(i, l)| {
            let c = &l["containers"];
            let lc = s(&c["layout"])?;
            let strs = |v: &serde_json::Value| v.as_array().map(|a| a.iter().filter_map(s).collect::<Vec<_>>()).unwrap_or_default();
            let b = framed(j, i).unwrap_or_else(|| bounds(&lc, line(&lc).as_ref()));
            Some(Lay { decl: LayoutDecl {
                name: s(&l["name"])?, ac1: s(&l["ac1_layout"]).unwrap_or_default(), timelines: s(&c["timelines"]), grid: s(&c["spawnpoints_grid"]), pits: s(&c["spawnpoints_pitlane"]), hotlap: s(&c["spawnpoints_hotlap"]),
                extra: strs(&c["extra"]), tv: strs(&c["tv"]), length_m: l["length_m"].as_u64().unwrap_or(0) as u32, grid_slots: l["grid_slots"].as_u64().unwrap_or(0) as usize, pit_slots: l["pit_slots"].as_u64().unwrap_or(0) as usize,
                bounds: b, layout_container: lc, ..Default::default()
            } })
        }).collect();
        if !l.is_empty() {
            return (l, Some(j.clone()));
        }
    }
    // ---- another tool's track
    let stems: Vec<String> = files.iter().filter_map(|f| f.to_lowercase().strip_prefix("containers\\").and_then(|x| x.strip_suffix(".scene")).filter(|x| !x.contains('\\')).map(|_| f["containers\\".len()..f.len() - 6].to_string())).collect();
    let lays: Vec<&String> = stems.iter().filter(|s| s.to_lowercase().starts_with("layout")).collect();
    // containers the scene loads on demand need a row
    let asked: BTreeSet<String> = main.entities().iter().filter_map(|e| e.sub(50).and_then(|a| a.sub(121))).filter(|c| c.varint(3) == Some(1)).filter_map(|c| c.str(1)).filter_map(|p| p.to_lowercase().rsplit('\\').next().map(|x| x.trim_end_matches(".scene").to_string())).collect();
    let out = lays.iter().map(|l| {
        let tail = l.to_lowercase().trim_start_matches("layout").trim_start_matches('_').to_string();
        let others: Vec<String> = lays.iter().filter(|o| o != &l).map(|o| o.to_lowercase().trim_start_matches("layout").trim_start_matches('_').to_string()).collect();
        let mine = |s: &str| { let low = s.to_lowercase(); low.ends_with(&format!("_{tail}")) || !others.iter().any(|o| !o.is_empty() && low.ends_with(&format!("_{o}"))) };
        let find = |p: &str| {
            let v: Vec<&String> = stems.iter().filter(|s| s.to_lowercase().starts_with(p) && mine(s)).collect();
            v.iter().find(|s| s.to_lowercase().ends_with(&format!("_{tail}"))).or(v.first()).map(|s| s.to_string())
        };
        let tv: Vec<String> = stems.iter().filter(|s| { let l = s.to_lowercase(); l.starts_with("tv") && l.contains("camera") && mine(s) }).cloned().collect();
        let extra: Vec<String> = stems.iter().filter(|s| {
            let l = s.to_lowercase();
            !["layout", "spawnpoints_", "timelines", "fmod_", "decor_"].iter().any(|p| l.starts_with(p)) && !tv.contains(s) && mine(s) && asked.contains(&l)
        }).cloned().collect();
        let pl = line(l);
        Lay { decl: LayoutDecl {
            name: crate::track::build::layout_word(&tail).chars().next().map(|_| crate::track::build::layout_word(&tail)).unwrap_or_else(|| "Full".into()), ac1: String::new(), timelines: find("timelines"), grid: find("spawnpoints_grid"), pits: find("spawnpoints_pitlane"),
            hotlap: find("spawnpoints_hotlap"), extra, tv, length_m: pl.as_ref().map_or(0, |p| p.length.round() as u32), grid_slots: 0, pit_slots: 0, bounds: bounds(l, pl.as_ref()), layout_container: l.to_string(), ..Default::default()
        } }
    }).collect();
    (out, None)
}

/// A racing line read back from its file.
fn line_of(b: &[u8]) -> Option<Line> {
    let p = ai::parse(b).ok()?;
    let n = p.points.len();
    let samples = (0..n).map(|i| {
        let (a, c) = if p.closed { ((i + n - 1) % n, (i + 1) % n) } else { (i.saturating_sub(1), (i + 1).min(n - 1)) };
        let s = p.sides[i];
        Sample { pos: p.points[i], dist: p.point_length[i], fwd: ai::norm(v::sub(p.points[c], p.points[a])), normal: [0.0, 1.0, 0.0], sides: s, curbs: [s[0].max(1.055), s[1].max(1.055)], walls: [80.0; 2], ..Default::default() }
    }).collect();
    Some(Line { samples, closed: p.closed, length: p.length as f32, ..Default::default() })
}

/// The ground of a layout: the meshes its scenes give a surface.
fn ground_of(scenes: &[(&Scene, Xf)], main: &Scene, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Vec<Tri> {
    // a wall is no ground
    let mut walls: BTreeSet<String> = BTreeSet::new();
    // (as the paint of a map's own ground: 0 grass, 4 sand, 6 paved)
    let mut paint: BTreeMap<String, u16> = BTreeMap::new();
    for d in main.entities().iter().filter_map(|e| e.sub(50).and_then(|a| a.sub(109))) {
        paint.extend(d.subs(1).iter().filter_map(|s| Some((s.str(1)?.to_lowercase(), match s.varint(20).unwrap_or(0) { 3 => 0, 4 => 4, _ => 6 }))));
        walls.extend(d.subs(1).iter().filter(|s| s.varint(2).unwrap_or(1) >= 2).filter_map(|s| s.str(1)).map(|s| s.to_lowercase()));
    }
    let mut tris = Vec::new();
    for (e, within) in scenes.iter().flat_map(|(s, x)| s.entities().into_iter().map(move |e| (e, *x))) {
        let Some(d) = e.sub(50).and_then(|a| a.sub(100)) else { continue };
        let (Some(mesh), Some(surf)) = (d.str(1), d.str(2).filter(|s| !s.is_empty())) else { continue };
        if walls.contains(&surf.to_lowercase()) {
            continue;
        }
        let Some(l) = read(&mesh).and_then(|b| Msg::parse(&b).ok()).and_then(|m| m.sub(5)) else { continue };
        let at = within.then(&xf_of(&e));
        let p: Vec<V3> = l.bytes(5).unwrap_or(&[]).chunks_exact(12).map(|c| [0, 1, 2].map(|k| f32::from_le_bytes([c[k * 4], c[k * 4 + 1], c[k * 4 + 2], c[k * 4 + 3]]))).map(|p| at.at(p)).collect();
        for t in l.bytes(11).map(pb::varints).unwrap_or_default().chunks_exact(3) {
            if let (Some(a), Some(b), Some(c)) = (p.get(t[0] as usize), p.get(t[1] as usize), p.get(t[2] as usize)) {
                tris.push(Tri { v: [*a, *b, *c], surface: paint.get(&surf.to_lowercase()).copied().unwrap_or(6) });
            }
        }
    }
    tris
}

/// Where the map has something of its own: squares seen from above, (from, to).
fn busy(p: &Project) -> Vec<([f32; 2], [f32; 2])> {
    let around = |a: V3, b: V3, m: f32| ([a[0].min(b[0]) - m, a[2].min(b[2]) - m], [a[0].max(b[0]) + m, a[2].max(b[2]) + m]);
    let mut out = Vec::new();
    for r in &p.roads {
        let n = &r.nodes;
        // (a curve swings out beside the straight way from point to point)
        out.extend(n.windows(2).map(|w| around(w[0].pos, w[1].pos, 50.0 + 0.3 * v::flat(w[0].pos, w[1].pos))));
        if let (true, Some(a), Some(b)) = (r.closed, n.first(), n.last()) {
            out.push(around(a.pos, b.pos, 50.0 + 0.3 * v::flat(a.pos, b.pos)));
        }
    }
    for o in p.objects.iter().filter(|o| o.kind != "flyover_camera") {
        let l = o.points("points");
        let (lo, hi) = l.iter().fold((o.pos, o.pos), |(a, b), q| ([0, 1, 2].map(|k| a[k].min(q[k])), [0, 1, 2].map(|k| b[k].max(q[k]))));
        out.push(around(lo, hi, 20.0));
    }
    out
}

/// The ground a track draws and names no surface for: the lawns of the
/// game's own tracks. Without it a road over one hung between its points or
/// lay under the grass. Of what stands about only what lies on the ground
/// counts: nothing half a metre over a named surface, nor over another piece.
fn lawns(scenes: &[(&Scene, Xf)], named: &Ground, near: &[([f32; 2], [f32; 2])], known: &mut crate::det::HashMap<String, [f32; 6]>, read: &(dyn Fn(&str) -> Option<Vec<u8>> + Sync)) -> Vec<Tri> {
    use rayon::prelude::*;
    let met = |lo: [f32; 2], hi: [f32; 2]| near.iter().any(|n| lo[0] <= n.1[0] && hi[0] >= n.0[0] && lo[1] <= n.1[1] && hi[1] >= n.0[1]);
    let bare: Vec<(String, Xf)> = scenes.iter().flat_map(|(s, x)| s.entities().into_iter().map(move |e| (e, *x))).filter_map(|(e, within)| {
        let d = e.sub(50)?.sub(100)?;
        let named = d.str(2).map_or(false, |s| !s.is_empty()) || d.varint(3) == Some(1);
        (!named).then_some((d.str(1)?, within.then(&xf_of(&e))))
    }).collect();
    let had = &*known;
    let made: Vec<(Option<[f32; 6]>, Vec<Tri>)> = bare.par_iter().map(|(mesh, at)| {
        let mut out = Vec::new();
        let open = || read(mesh).and_then(|b| Msg::parse(&b).ok());
        let (c6, top) = match had.get(mesh) {
            Some(c) => (*c, None),
            None => {
                let Some(top) = open() else { return (None, out) };
                let c = |f: u32| top.sub(f).map(|q| [1, 2, 3].map(|k| q.f32(k).unwrap_or(0.0)));
                let (Some(a), Some(b)) = (c(6), c(7)) else { return (None, out) };
                ([a[0], a[1], a[2], b[0], b[1], b[2]], Some(top))
            }
        };
        let (a, b) = ([c6[0], c6[1], c6[2]], [c6[3], c6[4], c6[5]]);
        let corners = (0..8).map(|k| at.at([if k & 1 == 0 { a[0] } else { b[0] }, if k & 2 == 0 { a[1] } else { b[1] }, if k & 4 == 0 { a[2] } else { b[2] }]));
        let (lo, hi) = corners.fold(([f32::MAX; 2], [f32::MIN; 2]), |(l, h), q| ([l[0].min(q[0]), l[1].min(q[2])], [h[0].max(q[0]), h[1].max(q[2])]));
        if !met(lo, hi) {
            return (Some(c6), out);
        }
        let Some(l) = top.or_else(open).and_then(|t| t.sub(5)) else { return (Some(c6), out) };
        let p: Vec<V3> = l.bytes(5).unwrap_or(&[]).chunks_exact(12).map(|c| [0, 1, 2].map(|k| f32::from_le_bytes([c[k * 4], c[k * 4 + 1], c[k * 4 + 2], c[k * 4 + 3]]))).map(|p| at.at(p)).collect();
        for t in l.bytes(11).map(pb::varints).unwrap_or_default().chunks_exact(3) {
            let (Some(a), Some(b), Some(c)) = (p.get(t[0] as usize), p.get(t[1] as usize), p.get(t[2] as usize)) else { continue };
            let n = v::cross(v::sub(*b, *a), v::sub(*c, *a));
            let e = |k: usize| (a[k].min(b[k]).min(c[k]), a[k].max(b[k]).max(c[k]));
            let (x, z) = (e(0), e(2));
            if n[1].abs() > 0.55 * v::len(n) && met([x.0, z.0], [x.1, z.1]) {
                out.push(Tri { v: [*a, *b, *c], surface: 0 });
            }
        }
        (Some(c6), out)
    }).collect();
    let mut tris: Vec<Tri> = Vec::new();
    for ((mesh, _), (c, t)) in bare.into_iter().zip(made) {
        if let Some(c) = c {
            known.insert(mesh, c);
        }
        tris.extend(t);
    }
    let all = Ground::from_triangles(tris.clone(), vec![true; 9]);
    tris.into_iter().filter(|t| {
        let m = [0, 1, 2].map(|k| (t.v[0][k] + t.v[1][k] + t.v[2][k]) / 3.0);
        match named.below(m[0], m[1], m[2]) {
            Some(h) => m[1] - h.y < 0.5,
            None => all.below(m[0], m[1] - 0.3, m[2]).map_or(true, |h| m[1] - h.y > 60.0),
        }
    }).collect()
}

fn slot_of(e: &Msg) -> i64 {
    e.sub(50).and_then(|a| a.sub(104)).and_then(|s| s.varint(2)).unwrap_or(0) as i64
}

/// What a start place is for: 3 grid, 4 pit lane, 5 box.
fn types_of(e: &Msg) -> Vec<u64> {
    let s = e.sub(50).and_then(|a| a.sub(104)).unwrap_or_default();
    s.bytes(6).map(pb::varints).unwrap_or_else(|| s.varint(6).into_iter().collect())
}

/// Does an object stand for this entity of the base?
fn stands_for(o: &Object, e: &Msg) -> bool {
    let n = name_of(e);
    n == o.id || o.s("from_track") == Some(n.as_str()) || o.s("entity") == Some(n.as_str())
}

pub fn build(p: Project, out_root: &Path, opt: &Options, pkg: Option<&Pkg>, progress: Progress) -> Result<Built> {
    let t0 = std::time::Instant::now();
    let base = base(&p, opt, pkg)?;
    // (a track of the game has no folder: nothing is found in this one)
    let (src, old) = match &base {
        Base::Folder(d) => (d.clone(), d.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()),
        Base::Game(s) => (PathBuf::from("?"), s.folder.clone()),
    };
    let id = p.track_id();
    if !crate::ids::valid("tracks", &id) {
        bail!("the map needs a short name of small letters, digits and _ (3 to 16)");
    }
    if pkg.map_or(false, |k| stock::find(k, &id).is_some()) {
        bail!("{id} is the name of one of the game's own tracks: give the map another id");
    }
    if id.eq_ignore_ascii_case(&old) {
        bail!("the new track cannot have the name of the track it is based on ({old}): give the map another id");
    }
    let (main_file, track_file) = match &base { Base::Folder(_) => (format!("{old}.scene"), format!("{old}.track")), Base::Game(s) => (s.scene.clone(), s.track.clone()) };
    if matches!(base, Base::Folder(_)) && !src.join(&main_file).is_file() {
        bail!("{} has no {main_file}: not a track of the game", src.display());
    }
    let out = out_root.join(&id);
    // (to look at: only what the map adds, as a track of its own; its base is
    // on the screen already)
    let look = opt.look;
    if look {
        let _ = std::fs::remove_dir_all(out.join("static_mesh"));
        let _ = std::fs::remove_dir_all(out.join("containers"));
    } else {
        crate::track::build::clean_out(&out)?;
    }
    std::fs::create_dir_all(&out)?;
    let (mut report, mut notes): (Vec<String>, Vec<String>) = Default::default();
    // ---- the copy
    let given: Vec<(String, Option<&crate::io::kspkg::Entry>)> = match (&base, pkg) {
        (Base::Game(s), Some(k)) => s.files(k).into_iter().map(|(f, e)| (f, Some(e))).collect(),
        _ => list(&src)?.into_iter().map(|f| (f, None)).collect(),
    };
    let files: Vec<String> = given.iter().map(|f| f.0.clone()).collect();
    let pairs = [(format!("tracks\\{old}\\"), format!("tracks\\{id}\\")), (format!("tracks/{old}/"), format!("tracks/{id}/"))];
    let pairs: Vec<(&str, &str)> = pairs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let own = regex::bytes::Regex::new(&format!("(?i-u)tracks[\\\\/]{}[\\\\/]", regex::escape(&old)))?;
    let rename = |rel: &str| -> String {
        let low = rel.to_lowercase();
        if low == main_file.to_lowercase() { return format!("{id}.scene"); }
        if low == track_file.to_lowercase() { return format!("{id}.track"); }
        rel.to_string()
    };
    // a path of the base to the new track's, for what is copied of a track of
    // the game; everything else goes on being the game's
    let copied: BTreeSet<String> = files.iter().filter(|_| !look).map(|f| f.to_lowercase()).collect();
    let mut line_file: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let folders: BTreeSet<String> = copied.iter().filter_map(|f| f.rsplit_once('\\').map(|x| x.0.to_string())).collect();
    let path_re = regex::bytes::Regex::new(&format!(r"(?i-u)(content[\\/]tracks[\\/]){}([\\/][^\x00-\x1f\x22<>|*?]*)?", regex::escape(&old)))?;
    let point = |b: &[u8]| -> Vec<u8> {
        path_re.replace_all(b, |c: &regex::bytes::Captures| {
            let all = c[0].to_vec();
            let Some(r) = c.get(2) else { return all };
            let rel = String::from_utf8_lossy(r.as_bytes()).replace('/', "\\");
            let rel = rel.trim_start_matches('\\');
            let low = rel.trim_end_matches('\\').to_lowercase();
            // (some name a scene without its ending)
            if copied.contains(&low) || copied.contains(&format!("{low}.scene")) || folders.contains(&low) {
                let mut o = c[1].to_vec();
                o.extend(id.as_bytes());
                o.push(r.as_bytes()[0]);
                o.extend(rename(rel).as_bytes());
                o
            } else { all }
        }).into_owned()
    };
    let mut scenes: BTreeMap<String, Scene> = BTreeMap::new();
    let mut have: BTreeSet<String> = BTreeSet::new();
    let total = files.len().max(1);
    for (k, (f, stored)) in given.iter().enumerate() {
        if k % 40 == 0 {
            progress(0.02 + 0.55 * k as f32 / total as f32, "Copying the track");
        }
        let low = f.to_lowercase();
        // the menus' files are made again under the new name
        if low.starts_with("ui\\") {
            continue;
        }
        let to = rename(f);
        if look {
            if !low.ends_with(".scene") && !low.ends_with(".ideal_line.aisplinedata") {
                continue;
            }
            let b = match (stored, pkg) {
                (Some(e), Some(k)) => k.read(e).with_context(|| format!("read {}", e.path))?,
                _ => std::fs::read(src.join(f.replace('\\', "/")))?,
            };
            if low.ends_with(".scene") {
                scenes.insert(to.to_lowercase(), Scene::parse(&b).with_context(|| format!("{f} is not a scene"))?);
            } else {
                line_file.insert(low, b);
            }
            continue;
        }
        have.insert(to.to_lowercase());
        let from = src.join(f.replace('\\', "/"));
        let dst = out.join(to.replace('\\', "/"));
        if let Some(d) = dst.parent() {
            std::fs::create_dir_all(d)?;
        }
        if let (Some(e), Some(k)) = (stored, pkg) {
            let b = k.read(e).with_context(|| format!("read {}", e.path))?;
            // (a text file names no paths a game reads)
            let b = if path_re.is_match(&b) { crate::donor::map_text(&b, &point).ok_or_else(|| anyhow!("{f} of {old} cannot be read"))? } else { b };
            if low.ends_with(".scene") {
                scenes.insert(to.to_lowercase(), Scene::parse(&b).with_context(|| format!("{f} is not a scene"))?);
            }
            std::fs::write(&dst, &b).with_context(|| format!("write {}", dst.display()))?;
            continue;
        }
        if low.ends_with(".texturemips") || low.ends_with(".bank") {
            std::fs::copy(&from, &dst).with_context(|| format!("copy {}", from.display()))?;
            continue;
        }
        let b = std::fs::read(&from).with_context(|| format!("read {}", from.display()))?;
        let b = if own.is_match(&b) { crate::donor::rename_content(f, &b, &pairs) } else { b };
        if own.is_match(&b) {
            bail!("{f} names the original track in a form that cannot be changed");
        }
        if low.ends_with(".scene") {
            scenes.insert(to.to_lowercase(), Scene::parse(&b).with_context(|| format!("{f} is not a scene"))?);
        }
        std::fs::write(&dst, &b).with_context(|| format!("write {}", dst.display()))?;
    }
    report.push(match &base {
        Base::Folder(_) => format!("{} files of {old} copied", have.len()),
        Base::Game(s) => format!("{} small files of {} copied; its meshes and textures stay the game's", have.len(), s.name),
    });
    progress(0.58, "Making the changes");
    let mk = format!("{}.scene", id.to_lowercase());
    let (mut lays, old_decl) = match (&base, pkg) {
        (Base::Game(s), Some(k)) => {
            let l = s.layouts(k, &|p| String::from_utf8_lossy(&point(p.as_bytes())).into_owned())?;
            (l.into_iter().map(|decl| Lay { decl }).collect(), None)
        }
        _ => layouts(&src, &files, &scenes[&mk]),
    };
    for l in lays.iter_mut().filter(|l| !l.decl.given.is_empty()) {
        let n = |s: &Option<String>, t: u64| s.as_ref().and_then(|s| scenes.get(&format!("containers\\{}.scene", s.to_lowercase()))).map_or(0, |s| crate::validate::decl::spawn_types(&s.m.encode()).get(&t).copied().unwrap_or(0));
        l.decl.was_slots = (n(&l.decl.grid, 3), n(&l.decl.pits, 4).max(n(&l.decl.pits, 5)));
    }
    if lays.is_empty() {
        bail!("{old} has no layout container: not a track this can change");
    }
    let want = p.layout.id.trim().to_lowercase();
    let li = lays.iter().position(|l| !want.is_empty() && (l.decl.name.to_lowercase() == want || l.decl.layout_container.to_lowercase() == format!("layout_{want}") || crate::ids::slug(&l.decl.name) == crate::ids::slug(&want)));
    if let (Base::Game(s), None, false) = (&base, li, want.is_empty()) {
        bail!("{} has no session on the layout {want:?}: start the map from another of its layouts ({})", s.name, lays.iter().map(|l| l.decl.name.as_str()).collect::<Vec<_>>().join(", "));
    }
    let li = li.unwrap_or(0);
    if !want.is_empty() && lays.len() > 1 && lays[li].decl.name.to_lowercase() != want {
        notes.push(format!("the changes go into the layout {:?}", lays[li].decl.name));
    }
    let key = |stem: &str| format!("containers\\{}.scene", stem.to_lowercase());

    // ---- ids already in use
    let mut b = SceneBuilder::new(&id);
    for s in scenes.values() {
        for e in s.entities() {
            if let Some(Val::F64(x)) = e.get(12) {
                b.ids.reserve(u64::from_le_bytes(*x));
            }
        }
    }
    // the scenes the changed layout loads: what another layout has of its own
    // stays as it is
    let mine: Option<BTreeSet<String>> = (!lays[li].decl.given.is_empty()).then(|| {
        let mut l: BTreeSet<String> = lays[li].decl.stems().iter().map(|s| key(s)).collect();
        l.insert(mk.clone());
        let other: BTreeSet<String> = lays.iter().flat_map(|l| l.decl.stems()).map(|s| key(&s)).collect();
        // (and the ones that are always there)
        l.extend(scenes[&mk].entities().iter().filter_map(|e| e.sub(50).and_then(|a| a.sub(121))).filter(|c| c.varint(3) != Some(1)).filter_map(|c| c.str(1)).filter_map(|p| p.to_lowercase().rsplit('\\').next().map(|x| format!("containers\\{x}"))).filter(|k| !other.contains(k)));
        l
    });
    let reach = |k: &str| mine.as_ref().map_or(true, |m| m.contains(k));
    // ---- what is left out
    let gone: BTreeSet<&str> = p.removed.iter().map(|s| s.as_str()).filter(|s| !s.contains(" @ ")).collect();
    if !gone.is_empty() {
        let mut found = BTreeSet::new();
        for s in scenes.values() {
            for e in s.entities() {
                let n = name_of(&e);
                if gone.contains(n.as_str()) {
                    found.insert(n);
                }
            }
        }
        let n: usize = scenes.iter_mut().filter(|(k, _)| reach(k)).map(|(_, s)| s.drop(|e| gone.contains(name_of(e).as_str()) && kinds_of(e).first().map(|k| k != "Container" && k != "Track Info" && k != "Surface Def").unwrap_or(true))).sum();
        report.push(format!("{n} entities left out"));
        for m in gone.iter().filter(|g| !found.contains(**g)) {
            notes.push(format!("{m:?} is not in the track any more: nothing to leave out"));
        }
    }
    // where the containers lie: what goes into one is written from there
    let places = places_of(&scenes[&mk]);
    let within = |k: &str| places.get(k).copied().unwrap_or(Xf::ONE);
    // ---- the ground and the line things are put on
    let read = |path: &str| -> Option<Vec<u8>> {
        let pre = format!("content\\tracks\\{id}\\").to_lowercase();
        let l = path.to_lowercase();
        // (nothing was copied: the base's own files)
        if let (true, Some(r)) = (look && matches!(base, Base::Folder(_)), l.strip_prefix(&format!("content\\tracks\\{}\\", old.to_lowercase()))) {
            return std::fs::read(src.join(r.replace('\\', "/"))).ok();
        }
        l.strip_prefix(&pre).and_then(|_| std::fs::read(out.join(path[pre.len()..].replace('\\', "/"))).ok()).or_else(|| pkg.and_then(|k| k.find(path).and_then(|e| k.read(e).ok())))
    };
    let lc = lays[li].decl.layout_container.clone();
    let line = if look { line_file.get(&format!("layouts\\{lc}.ideal_line.aisplinedata").to_lowercase()).cloned() } else { std::fs::read(out.join("layouts").join(format!("{lc}.ideal_line.aisplinedata"))).ok() }.and_then(|b| line_of(&b));
    let needs = !p.roads.is_empty() || p.objects.iter().any(|o| o.kind != "flyover_camera");
    let own_tris = if needs {
        let mut from: Vec<(&Scene, Xf)> = vec![(&scenes[&mk], Xf::ONE)];
        match &mine {
            Some(m) => from.extend(m.iter().filter(|k| **k != mk).filter_map(|k| Some((scenes.get(k)?, within(k))))),
            None => from.extend(scenes.get(&key(&lc)).map(|s| (s, within(&key(&lc))))),
        }
        let mut t = ground_of(&from, &scenes[&mk], &read);
        let named = Ground::from_triangles(t.clone(), vec![true; 9]);
        // (the game's meshes are the same next time, a mod's may not be)
        let content = opt.content.clone().unwrap_or_else(crate::io::gamedir::evo_content);
        let game = matches!(base, Base::Game(_));
        let mut known = if game { super::shelf::corners(&content) } else { Default::default() };
        let had = known.len();
        t.extend(lawns(&from, &named, &busy(&p), &mut known, &read));
        if game && known.len() > had {
            super::shelf::keep_corners(&content, &known);
        }
        t
    } else {
        Vec::new()
    };
    let g = Ground::from_triangles(own_tris.clone(), vec![true; 9]);
    let mut store = Store::new(&id, &out, pkg);
    (store.quick, store.look) = (opt.quick || look, look);
    let mut shapes = Shapes::new(&p.dir);
    shapes.game = pkg;
    // ---- new roads, and the ground with them
    let rs = if p.roads.is_empty() { Default::default() } else { over::lay(&p, &g) };
    // ---- the track's own things moved, copied, taken away; and what grows
    // where a new road lies
    let mut q = p.clone();
    q.objects.extend(over::mown(&rs));
    if !look && scenery::wanted(&q) {
        // the big containers of a track of the game, when something in them goes
        let mut big: Vec<(String, String)> = Vec::new();
        if let (Base::Game(s), Some(k)) = (&base, pkg) {
            let pre = s.prefix().to_lowercase();
            for c in scenes[&mk].entities().iter().filter_map(|e| e.sub(50).and_then(|a| a.sub(121)).and_then(|c| c.str(1))) {
                let low = c.to_lowercase();
                let Some(rel) = low.strip_prefix(&pre).filter(|r| r.starts_with("containers\\")) else { continue };
                if let Some(x) = k.find(&c).and_then(|e| k.read(e).ok()).filter(|b| !b.is_empty()).and_then(|b| Scene::parse(&b).ok()) {
                    scenes.insert(rel.to_string(), x);
                    big.push((rel.to_string(), low.clone()));
                }
            }
        }
        progress(0.60, "Moving and clearing");
        let ids = &mut b.ids;
        let did = scenery::change(&q, &id, &mut scenes, &mk, &reach, &read, &mut |n| ids.unique("Scenery", n))?;
        for (rel, was) in big {
            if !scenes[&rel].dirty {
                scenes.remove(&rel);
                continue;
            }
            let to = format!("content\\tracks\\{id}\\{rel}");
            scenes.get_mut(&mk).unwrap().edit(|e| {
                if !e.sub(50).and_then(|a| a.sub(121)).and_then(|c| c.str(1)).map_or(false, |p| p.eq_ignore_ascii_case(&was)) {
                    return false;
                }
                e.msg_mut(50).and_then(|a| a.msg_mut(121)).map(|c| c.set_str(1, &to)).is_ok()
            });
            for r in lays.iter_mut().flat_map(|l| &mut l.decl.given) {
                for f in r.fields.iter_mut().filter(|f| f.num == 11) {
                    if matches!(&f.val, Val::Bytes(b) if b.eq_ignore_ascii_case(was.as_bytes())) {
                        f.val = Val::Bytes(to.clone().into_bytes());
                    }
                }
            }
        }
        for (rel, bytes) in &did.files {
            build::write_file(&out, rel, bytes)?;
        }
        report.push(format!("{} of the track's things left out, {} moved or copied, {} pieces of wall opened", did.taken, did.moved, did.opened));
        notes.extend(did.notes);
    }
    let mut puts = Vec::new();
    let mut felt: Vec<&'static str> = Vec::new();
    let g = if rs.roads.is_empty() { g } else {
        progress(0.62, "Laying the roads");
        let laid = over::add(&rs, &g, &out, &id, &mut store, &mut shapes, &mut puts, &mut b)?;
        notes.extend(rs.notes.iter().cloned());
        report.push(format!("{} road(s) laid over the track, {:.1} km, {} meshes", rs.roads.len(), rs.roads.iter().map(|r| r.length).sum::<f32>() / 1000.0, laid.meshes));
        felt = laid.surfaces;
        let mut all = own_tris;
        all.extend(laid.tris.into_iter().map(|t| Tri { surface: 6, ..t }));
        Ground::from_triangles(all, vec![true; 9])
    };

    // ---- start places
    let mut counts: [Option<usize>; 2] = [None, None];
    for (kind, which) in [("grid_spot", 0usize), ("pit_spot", 1), ("hotlap_start", 2)] {
        let objs = p.ordered(kind);
        let d = &mut lays[li].decl;
        let (cont, types, prefix) = match which { 0 => (&mut d.grid, &[3u64][..], "grid"), 1 => (&mut d.pits, &[4, 5][..], "pit"), _ => (&mut d.hotlap, &[3][..], "hotlap_start_") };
        if objs.is_empty() {
            continue;
        }
        let stem = cont.get_or_insert_with(|| format!("{}_map", match which { 0 => "spawnpoints_grid", 1 => "spawnpoints_pitlane", _ => "spawnpoints_hotlap" })).clone();
        let here = within(&key(&stem));
        let s = scenes.entry(key(&stem)).or_insert_with(Scene::empty);
        // (a file of another tool may hold more than one kind of place)
        let ours = |e: &Msg| kinds_of(e).first().map(|k| k == "Start Pos").unwrap_or(false);
        let keep: Vec<Msg> = s.entities().into_iter().filter(|e| ours(e) && !objs.iter().any(|o| stands_for(o, e) || v::dist(here.at(place_of(e)), o.pos) < 0.5)).collect();
        s.drop(ours);
        // the project's places by their number among the ones that stay
        enum One<'a> { Old(Msg), New(&'a Object) }
        let mut all: Vec<(i64, u8, One)> = keep.into_iter().map(|e| (slot_of(&e), 1, One::Old(e))).chain(objs.iter().map(|o| (o.order(), 0, One::New(o)))).collect();
        all.sort_by_key(|x| (x.0, x.1));
        // a place in the lane and the box beside it have one number (stock)
        let role = |one: &One| -> (bool, bool) { match one {
            One::Old(e) => { let t = types_of(e); (t.contains(&4), t.contains(&5)) }
            One::New(o) => match o.s("place") { Some("lane") => (true, false), Some("box") => (false, true), _ => (true, true) },
        } };
        let (mut n, mut last, mut held) = (0usize, None, (false, false));
        for (at, first, one) in &all {
            let r = if which == 1 { role(one) } else { (true, true) };
            if last.is_some() && (last != Some((*at, *first)) || (r.0 && held.0) || (r.1 && held.1)) {
                n += 1;
                held = (false, false);
            }
            (last, held) = (Some((*at, *first)), (held.0 || r.0, held.1 || r.1));
            let types: Vec<u64> = if which == 1 { types.iter().copied().filter(|t| if *t == 4 { r.0 } else { r.1 }).collect() } else { types.to_vec() };
            match one {
                One::Old(e) => {
                    let mut e = e.clone();
                    if which < 2 {
                        if let Ok(x) = e.msg_mut(50).and_then(|a| a.msg_mut(104)) {
                            if n > 0 { x.set_varint(2, n as u64) } else { x.remove(2) }
                        }
                    }
                    let k = kinds_of(&e);
                    s.push(e, &k);
                }
                One::New(o) => {
                    let e = spawns::start_pos(&format!("{prefix}{}", o.id), &starts::spot(&g, o.pos, o.yaw), &types, (which < 2).then_some(n as u32));
                    let mut m = e.encode(b.ids.unique("Start Pos", &format!("{stem}/{}", o.id)));
                    into_container(&mut m, &here);
                    s.push(m, &e.kinds);
                }
            }
        }
        if which < 2 {
            counts[which] = Some(n + 1);
        }
        report.push(format!("{} {} ({} given)", all.len(), match which { 0 => "grid places", 1 => "pit places", _ => "hotlap starts" }, objs.len()));
    }
    // ---- timing lines
    let timed = ["start_line", "finish_line", "sector_line"].iter().any(|k| p.of_kind(k).next().is_some());
    if timed {
        let stem = lays[li].decl.timelines.get_or_insert_with(|| "timelines_map".into()).clone();
        let here = within(&key(&stem));
        let s = scenes.entry(key(&stem)).or_insert_with(Scene::empty);
        // the base's lines, the start / finish last
        let mut base: Vec<Vec<V3>> = s.entities().iter().filter_map(|e| Some((e.sub(50).and_then(|a| a.sub(112)).and_then(|z| z.sub(1000))?, here.then(&xf_of(e))))).flat_map(|(z, x)| z.subs(1).into_iter().map(move |q| (q, x)))
            .map(|(q, x)| q.subs(1).iter().filter_map(|c| c.sub(1)).map(|c| x.at([c.f32(1).unwrap_or(0.0), c.f32(2).unwrap_or(0.0), c.f32(3).unwrap_or(0.0)])).collect()).collect();
        let last = base.pop();
        let heading = |c: V3| line.as_ref().map(|l| l.samples[l.nearest(c).0].fwd);
        let gate = |o: &Object, n: u32| -> Option<spawns::Gate> {
            let e = starts::ends(o, None)?;
            Some(spawns::gate(n, e[0], e[1], heading(v::lerp3(e[0], e[1], 0.5)), &g))
        };
        let sectors = p.ordered("sector_line");
        let mut gates: Vec<Vec<V3>> = if sectors.is_empty() { base } else { sectors.iter().filter_map(|o| gate(o, 1)).map(|g| g.corners.to_vec()).collect() };
        let start = p.of_kind("start_line").next().and_then(|o| gate(o, 0)).map(|g| g.corners.to_vec());
        let finish = p.of_kind("finish_line").next().and_then(|o| gate(o, 0)).map(|g| g.corners.to_vec());
        let mid = |c: &Vec<V3>| v::mul(c.iter().fold([0.0; 3], |a, x| v::add(a, *x)), 1.0 / c.len().max(1) as f32);
        let s0 = start.clone().or_else(|| finish.clone()).or(last).ok_or_else(|| anyhow!("the track has no start line: put one on the map"))?;
        if let (Some(_), Some(f)) = (&start, finish) {
            if v::flat(mid(&f), mid(&s0)) > 20.0 {
                gates.push(f);
            }
        }
        if let Some(l) = &line {
            let from = l.samples[l.nearest(mid(&s0)).0].dist;
            gates.sort_by(|a, b| { let d = |c: &Vec<V3>| (l.samples[l.nearest(mid(c)).0].dist - from).rem_euclid(l.length.max(1.0)); d(a).total_cmp(&d(b)) });
        }
        gates.push(s0);
        s.drop(|e| kinds_of(e).first().map(|k| k == "Zone").unwrap_or(false));
        let mut inst = Msg::default();
        inst.push(100, Val::Msg(Msg::default()));
        let e = pits::zone_entity(&stem, &gates, vec![inst]);
        let mut m = e.encode(b.ids.unique("Zone", &stem));
        into_container(&mut m, &here);
        s.push(m, &e.kinds);
        report.push(format!("{} timing lines", gates.len()));
    }
    // ---- everything new goes through a scene builder and is added after
    let stem = "map";
    let kinds = build::kinds();
    if p.of_kind("pit_zone").next().is_some() {
        if let Some(l) = &line {
            let (_, z) = starts::pit_lane(&p, &Default::default(), l, &g, &kinds, &[], &mut notes);
            if let Some(c) = z.and_then(|z| pits::write(&mut b, stem, &z)) {
                lays[li].decl.extra.retain(|x| !x.to_lowercase().starts_with("pitlane_zones"));
                lays[li].decl.extra.push(c);
            }
        }
    }
    if let Some(c) = starts::drs(&p, line.as_ref(), &mut b, stem) {
        lays[li].decl.extra.retain(|x| !x.to_lowercase().starts_with("drs_zones"));
        lays[li].decl.extra.push(c);
    }
    let mut extra_files: Vec<(String, Vec<u8>)> = Vec::new();
    if p.of_kind("tv_camera").next().is_some() {
        match &line {
            Some(l) => {
                let w = cameras::write_tv(&mut b, stem, &cameras::tv(&p, l, None, &g), l);
                // the base's cameras the project's stand for
                for s in lays[li].decl.tv.clone() {
                    if let Some(s) = scenes.get_mut(&key(&s)) {
                        s.drop(|e| p.of_kind("tv_camera").any(|o| stands_for(o, e)));
                    }
                }
                report.push(format!("{} TV cameras added", w.cameras));
                lays[li].decl.tv.extend(w.stems);
                extra_files.extend(w.files);
            }
            None => notes.push("the track has no racing line: TV cameras cannot follow it, left out".into()),
        }
    }
    if let Some(c) = cameras::flyover(&p, None, &g, &mut b, stem) {
        lays[li].decl.extra.push(c);
    }
    // ---- things, in every layout
    let conts: Vec<String> = lays.iter().map(|l| l.decl.layout_container.clone()).collect();
    let clear = |x: f32, z: f32| line.as_ref().map_or(1e6, |l| { let (i, d) = l.nearest([x, l.samples[0].pos[1], z]); d - l.samples[i].sides[0].max(l.samples[i].sides[1]) });
    puts.extend(props::collect(&p, &mut shapes, &mut store, &g, &clear));
    props::real_trees(&mut puts, &mut shapes, &clear);
    let w = props::write(&puts, &shapes, &store, &mut b, &conts)?;
    notes.extend(shapes.notes.iter().cloned());
    let mut life = roam::add(&p, &rs, line.as_ref(), &g, pkg, Default::default(), &mut b);
    notes.append(&mut life.notes);
    report.append(&mut life.report);
    let lamps = w.lamps + props::lights(&p, &mut b);
    build::own_sounds(&p, &mut b, "fmod_map");
    if puts.len() + lamps > 0 {
        report.push(format!("{} things of {} kinds, {lamps} lamp(s) added", w.instances, w.meshes));
    }
    if w.instances > 0 || !rs.roads.is_empty() {
        store.finish()?;
    } else {
        for d in ["static_mesh/physics", "static_mesh"] {
            // (made for nothing)
            let _ = std::fs::remove_dir(out.join(d));
        }
    }
    if look {
        build::write_file(&out, "ui\\look.json", serde_json::to_string(&props::stand_ins(&shapes, &id))?.as_bytes())?;
        for (rel, bytes) in b.finish() {
            build::write_file(&out, &rel, &bytes)?;
        }
        progress(1.0, "Done");
        return Ok(Built { id, name: p.name.clone(), dir: out, report, notes });
    }
    let walls = puts.iter().any(|q| q.solid) || life.walls;
    for (rel, bytes) in &extra_files {
        build::write_file(&out, rel, bytes)?;
    }
    // ---- the new entities into the copy
    let containers = std::mem::take(&mut b.containers);
    for (stem, c) in containers {
        if c.scene.entities.is_empty() {
            continue;
        }
        let k = key(&stem);
        let mut tags = c.scene.tags();
        tags.extend(c.extra.iter().filter(|t| !c.scene.tags().contains(t)).cloned());
        let fresh = !scenes.contains_key(&k);
        let s = scenes.entry(k.clone()).or_insert_with(Scene::empty);
        let here = within(&k);
        for (i, e) in &c.scene.entities {
            let mut m = e.encode(*i);
            into_container(&mut m, &here);
            s.push(m, &e.kinds);
        }
        declare_in(scenes.get_mut(&mk).unwrap(), &mut b, &stem, &tags, fresh.then_some(c.on_demand));
    }
    // start places some tool added that no session of the track loads: the
    // new track's rows could not name them either
    let listed: BTreeSet<String> = lays.iter().flat_map(|l| { let d = &l.decl; [&d.grid, &d.pits, &d.hotlap, &d.timelines].into_iter().flatten().chain(&d.extra).chain(&d.tv).chain([&d.layout_container]).map(|s| key(s)).collect::<Vec<_>>() }).collect();
    let orphans: Vec<String> = scenes.keys().filter(|k| k.starts_with("containers\\spawnpoints_") && !listed.contains(*k)).cloned().collect();
    for o in orphans {
        scenes.remove(&o);
        let _ = std::fs::remove_file(out.join(o.replace('\\', "/")));
        let end = format!("\\{o}");
        scenes.get_mut(&mk).unwrap().drop(|e| e.sub(50).and_then(|a| a.sub(121)).and_then(|c| c.str(1)).map_or(false, |p| p.to_lowercase().ends_with(&end)));
    }
    let direct = std::mem::take(&mut b.main.entities);
    for (i, e) in &direct {
        scenes.get_mut(&mk).unwrap().add(*i, e);
    }
    // containers made above for start places or lines the base did not have
    for d in lays.iter().flat_map(|l| [&l.decl.grid, &l.decl.pits, &l.decl.hotlap, &l.decl.timelines]).flatten().cloned().collect::<BTreeSet<_>>() {
        if !have.contains(&key(&d)) {
            let tags = if d.starts_with("timelines") { vec!["Zone".to_string(), "timelines".into()] } else { vec!["Start Pos".to_string()] };
            declare_in(scenes.get_mut(&mk).unwrap(), &mut b, &d, &tags, Some(true));
        }
    }
    if walls {
        felt.push(props::WALL);
    }
    if !felt.is_empty() {
        own_surfaces(scenes.get_mut(&mk).unwrap(), &felt, pkg);
    }

    // ---- its name and place
    progress(0.80, "Writing the track");
    let name = build::free_name(&p.name, &id, pkg);
    let base_name = old_decl.as_ref().and_then(|j| j["display_name"].as_str().map(String::from));
    let name = if base_name.as_deref().map_or(false, |b| b.eq_ignore_ascii_case(&name)) { format!("{name} 2") } else { name };
    let geo = geo_of(&p, old_decl.as_ref(), &scenes[&mk]);
    let place_given = !p.place.country.trim().is_empty();
    scenes.get_mut(&mk).unwrap().edit(|e| {
        if kinds_of(e).first().map(|k| k != "Track Info").unwrap_or(true) {
            return false;
        }
        let Ok(i) = e.msg_mut(50).and_then(|a| a.msg_mut(111)).and_then(|t| t.msg_mut(1)) else { return false };
        i.set_str(2, &name);
        if place_given {
            let mut c = Msg::default();
            c.push(1, Val::F64(geo.longitude.to_le_bytes()));
            c.push(2, Val::F64(geo.latitude.to_le_bytes()));
            i.set(4, Val::Msg(c));
            i.set_varint(5, geo.timezone as u64);
        }
        true
    });
    for (k, s) in &scenes {
        if s.dirty {
            // (the file's own spelling)
            let rel = files.iter().map(|f| rename(f)).find(|f| f.to_lowercase() == *k).unwrap_or_else(|| k.clone());
            build::write_file(&out, &rel, &s.m.encode())?;
        }
    }
    for l in &mut lays {
        let count = |s: &Option<String>, t: u64| s.as_ref().and_then(|s| scenes.get(&key(s))).map_or(0, |s| crate::validate::decl::spawn_types(&s.m.encode()).get(&t).copied().unwrap_or(0));
        l.decl.grid_slots = count(&l.decl.grid, 3);
        l.decl.pit_slots = count(&l.decl.pits, 4).max(count(&l.decl.pits, 5));
    }
    let _ = counts;
    // the shared camera sequence the rows name needs its entity in the scene
    if !scenes[&mk].entities().iter().any(|e| e.sub(50).and_then(|a| a.sub(121)).and_then(|c| c.str(1)).map_or(false, |p| p.eq_ignore_ascii_case(declare::CAMERA_SEQUENCE))) {
        let mut d = Msg::default();
        d.set_str(1, declare::CAMERA_SEQUENCE);
        d.set_varint(3, 1);
        let mut e = Entity::new("camera_sequence_car", "Container", 121, d);
        e.kinds.extend(declare::CAMERA_SEQUENCE_KINDS.iter().map(|k| k.to_string()));
        let i = b.ids.unique("Container", "camera_sequence_car");
        let s = scenes.get_mut(&mk).unwrap();
        s.add(i, &e);
        build::write_file(&out, &format!("{id}.scene"), &s.m.encode())?;
    }

    // ---- menus and rows
    progress(0.88, "Writing the menu pictures");
    let mut ui_files = Vec::new();
    std::fs::create_dir_all(out.join("ui"))?;
    for l in &lays {
        let d = &l.decl;
        let ln = std::fs::read(out.join("layouts").join(format!("{}.ideal_line.aisplinedata", d.layout_container))).ok().and_then(|b| ai::parse(&b).ok());
        let pts = ln.as_ref().map(|l| l.points.clone()).unwrap_or_default();
        let mut quiet = Vec::new();
        let mut made = crate::track::uiimages::write(&out, &name, &d.name, Some(&p.dir), &pts, ln.map_or(false, |l| l.closed), d.bounds, &mut quiet)?;
        // the base's own picture, unless the project has one
        if let (Some(j), false) = (&old_decl, p.dir.join("preview.png").is_file()) {
            let was = declare::ui_track_id(j["display_name"].as_str().unwrap_or(""), &d.name);
            for ext in ["texture", "texturemips"] {
                let from = src.join("ui").join("uiresources").join("images").join("tracks").join(format!("{was}.{ext}"));
                if from.is_file() {
                    std::fs::copy(&from, out.join("ui").join("uiresources").join("images").join("tracks").join(format!("{}.{ext}", declare::ui_track_id(&name, &d.name))))?;
                }
            }
        }
        ui_files.append(&mut made);
    }
    let decls: Vec<LayoutDecl> = lays.into_iter().map(|l| l.decl).collect();
    let mut j = declare::json(&id, &name, old_decl.as_ref().and_then(|j| j["aceconv_source"].as_str()).unwrap_or(""), &geo, &decls, &ui_files, &notes);
    // the base's own places and traffic stay, the new ones come first
    let old_roam = std::fs::read(src.join("ui").join("free_roam.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    let new_roam = life.files.iter().find(|f| f.0 == places::JSON).and_then(|f| serde_json::from_slice::<serde_json::Value>(&f.1).ok());
    let both = match (new_roam, old_roam) {
        (Some(mut n), Some(o)) => {
            let ids: Vec<&Object> = p.of_kind("freeroam_place").collect();
            let had = o["places"].as_array().cloned().unwrap_or_default();
            if let Some(a) = n["places"].as_array_mut() {
                a.extend(had.into_iter().filter(|x| !ids.iter().any(|i| i.s("name") == x["name"].as_str())));
            }
            if n["traffic"].is_null() {
                n["traffic"] = o["traffic"].clone();
            }
            Some(n)
        }
        (n, o) => n.or(o),
    };
    let both = both.map(|mut r| { r["chart"] = serde_json::json!(super::chart::name(&id)); r });
    if let Some(r) = &both {
        build::write_file(&out, places::JSON, &serde_json::to_vec_pretty(r)?)?;
    }
    chart(&out, &id, &old, pkg)?;
    build::map_fields(&mut j, &p, old_decl.as_ref().map_or(false, |o| o["freeroam"] == true) || (both.is_some() && !line.as_ref().map_or(false, |l| l.closed)));
    j["based_on"] = serde_json::json!(old);
    build::write_decl(&out, &j)?;
    report.push(format!("{:.0} s", t0.elapsed().as_secs_f32()));
    std::fs::write(out.join("ui").join("build_report.txt"), report.iter().cloned().chain(notes.iter().map(|n| format!("note: {n}"))).collect::<Vec<_>>().join("\n"))?;
    progress(1.0, "Done");
    Ok(Built { id, name, dir: out, report, notes })
}

/// The free roam map of a changed track: the base's own when it has one,
/// else one with its racing lines.
fn chart(out: &Path, id: &str, old: &str, pkg: Option<&Pkg>) -> Result<()> {
    use super::chart;
    let was = out.join(chart::name(old));
    if let Some(mut c) = std::fs::read(&was).ok().and_then(|b| Msg::parse(&b).ok()) {
        std::fs::remove_file(&was)?;
        chart::own(&mut c, id);
        return build::write_file(out, &chart::name(id), &c.encode());
    }
    chart_of_lines(out, out, id, pkg)
}

/// A free roam map of a track's racing lines (`dir`: the finished track).
pub fn chart_of_lines(dir: &Path, out: &Path, id: &str, pkg: Option<&Pkg>) -> Result<()> {
    use super::chart;
    let mut ways = Vec::new();
    for f in list(&dir.join("layouts")).unwrap_or_default().iter().filter(|f| f.ends_with(".aisplinedata")) {
        if let Some(l) = std::fs::read(dir.join("layouts").join(f)).ok().and_then(|b| ai::parse(&b).ok()) {
            ways.push(chart::way(&l.points, 4.5, l.closed));
        }
    }
    chart::write(out, id, &ways, chart::area(&ways, 200.0), &|_, _| [0.09, 0.13, 0.06], pkg, false)?;
    Ok(())
}

/// Make the main scene's Container entity of `stem` declare `tags`;
/// `fresh` = Some(on demand) adds the entity.
fn declare_in(main: &mut Scene, b: &mut SceneBuilder, stem: &str, tags: &[String], fresh: Option<bool>) {
    let path = b.container_path(stem);
    if let Some(on_demand) = fresh {
        let mut d = Msg::default();
        d.set_str(1, &path);
        if on_demand {
            d.set_varint(3, 1);
        }
        let mut e = Entity::new(stem, "Container", 121, d);
        e.kinds.extend(tags.iter().cloned());
        let i = b.ids.unique("Container", stem);
        main.add(i, &e);
        return;
    }
    main.edit(|e| {
        if !e.sub(50).and_then(|a| a.sub(121)).and_then(|c| c.str(1)).map_or(false, |p| p.eq_ignore_ascii_case(&path)) {
            return false;
        }
        let have = kinds_of(e);
        // (some of the game's say nothing about what they hold and are loaded
        // whole: they stay so)
        if have.len() < 2 {
            return false;
        }
        let new: Vec<&String> = tags.iter().filter(|t| !have.contains(t)).collect();
        for t in &new {
            let at = e.fields.iter().rposition(|f| f.num == 3).map_or(0, |i| i + 1);
            e.fields.insert(at, pb::Field { num: 3, val: Val::Bytes(t.as_bytes().to_vec()) });
        }
        !new.is_empty()
    });
}

/// The surfaces of the new things and roads, those the track has none of
/// that name of.
fn own_surfaces(main: &mut Scene, keys: &[&'static str], pkg: Option<&Pkg>) {
    let used: BTreeSet<&str> = keys.iter().copied().collect();
    let entries: Vec<Msg> = build::surface_defs(&used, pkg).into_iter().map(|c| c.msg).collect();
    if !main.entities().iter().any(|e| e.sub(50).and_then(|a| a.sub(109)).is_some()) {
        let mut d = Msg::default();
        entries.into_iter().for_each(|m| d.push(1, Val::Msg(m)));
        main.add(crate::ids::fnv1a64("map/surfaces"), &Entity::new("surfaces_map", "Surface Def", 109, d));
        return;
    }
    main.edit(|e| {
        let Some(d) = e.sub(50).and_then(|a| a.sub(109)) else { return false };
        let have: BTreeSet<String> = d.subs(1).iter().filter_map(|s| s.str(1)).map(|s| s.to_lowercase()).collect();
        let new: Vec<&Msg> = entries.iter().filter(|m| m.str(1).map_or(false, |n| !have.contains(&n.to_lowercase()))).collect();
        if new.is_empty() {
            return false;
        }
        let Ok(d) = e.msg_mut(50).and_then(|a| a.msg_mut(109)) else { return false };
        new.into_iter().for_each(|m| d.push(1, Val::Msg(m.clone())));
        true
    });
    let _ = surfaces::stock_grip_range;
}

/// Where the track is: what the project says, else the base's.
fn geo_of(p: &Project, decl: Option<&serde_json::Value>, main: &Scene) -> Geo {
    if !p.place.country.trim().is_empty() {
        return build::place(p).0;
    }
    let info = main.entities().iter().find_map(|e| e.sub(50).and_then(|a| a.sub(111)).and_then(|t| t.sub(1))).unwrap_or_default();
    let c = info.sub(4).unwrap_or_default();
    let f = |n: u32| match c.get(n) { Some(Val::F64(x)) => f64::from_le_bytes(*x), _ => 0.0 };
    let g = decl.map(|d| d["geo"].clone()).unwrap_or_default();
    Geo {
        country: g["country"].as_str().and_then(crate::track::geo::find_country), nation: g["nation"].as_str().unwrap_or("").into(), continent: g["continent"].as_str().unwrap_or("").into(),
        timezone: info.varint(5).unwrap_or(0) as u32, latitude: f(2), longitude: f(1), located: g["located"].as_bool().unwrap_or(true), source: Source::Geotags,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::meshout::{self, Buf, Flags, Level};

    /// A lawn without a surface's name is ground; a roof over it, one over a
    /// named surface and what is far from the map's own things are not.
    #[test]
    fn a_lawn_without_a_name_is_ground() {
        let sheet = |x: f32, y: f32, w: f32| {
            let mut b = Buf::default();
            b.face(&[[x, y, 0.0], [x, y, w], [x + w, y, w], [x + w, y, 0.0]], 1.0);
            meshout::encode("m", &[Level { from: 0.0, parts: vec![("x".into(), b)] }], Flags::default()).unwrap()
        };
        let files: BTreeMap<&str, _> = [("lawn", sheet(0.0, 5.0, 40.0)), ("roof", sheet(5.0, 9.0, 8.0)), ("named", sheet(100.0, 5.0, 40.0)), ("grass", sheet(100.0, 5.1, 40.0)), ("shed", sheet(110.0, 8.0, 8.0)), ("far", sheet(900.0, 5.0, 40.0))].into_iter().collect();
        let mut b = SceneBuilder::new("t");
        for (n, (_, lo, hi)) in &files {
            b.add(None, meshout::smesh(n, n, *lo, *hi, (*n == "named").then_some("ROAD"), false));
        }
        let (_, bytes) = b.finish().pop().unwrap();
        let s = Scene::parse(&bytes).unwrap();
        let read = |p: &str| files.get(p).map(|f| f.0.clone());
        let from = [(&s, Xf::ONE)];
        let named = Ground::from_triangles(ground_of(&from, &s, &read), vec![true; 9]);
        assert!(named.below(120.0, 20.0, 20.0).is_some() && named.below(20.0, 20.0, 20.0).is_none());
        let mut known = Default::default();
        let near = [([-10.0, -10.0], [200.0, 60.0])];
        for _ in 0..2 {
            // (the second time the sheets' sizes are known)
            let g = Ground::from_triangles(lawns(&from, &named, &near, &mut known, &read), vec![true; 9]);
            let y = |x: f32, z: f32| g.below(x, 50.0, z).map(|h| (h.y * 10.0).round() / 10.0);
            assert_eq!((y(20.0, 20.0), y(7.0, 5.0), y(130.0, 30.0), y(113.0, 4.0), y(920.0, 20.0)), (Some(5.0), Some(5.0), Some(5.1), Some(5.1), None));
            assert_eq!(known.len(), 5);
        }
    }
}
