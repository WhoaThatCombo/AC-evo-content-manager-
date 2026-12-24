//! `aceconv track repair`: mends known faults of tracks that were converted
//! or built with an earlier version, in the installed folder, without the
//! source track and without the game's archive.
//!
//! Each step looks at every layout, changes only a layout that shows the
//! fault, and touches only the files the fault is in; all else stays byte for
//! byte. Everything is worked out before the first file is written.
//!
//! # Steps
//!
//! - `pit lane`: a pit lane whose file runs on round the track after the pits
//!   (or begins long before them) is cut to its part at the pits
//!   (pits.rs `stretch`), in its file and in the layout's scene.
//! - `solid plants`: drawn grass or tree cards that cars crash into, because
//!   their AC1 name was taken for a wall's (scan.rs `is_plant`). Only a mesh
//!   that is drawn, has the surface WALL, and of which every material is a
//!   two-sided cut-out picture with a plant's name loses its surface: it is
//!   drawn as before.
//! - `pit zones`: an entry, main or exit zone of the pit lane over the racing
//!   line or a grid place (pits.rs): the AI drives into the pits after a lap
//!   and stays. The outlines are laid anew from the layout's own racing line
//!   and pit lane files, which hold all that is needed (places, sides, walls);
//!   where the main zone begins and ends, ids, the limiter and the safety car
//!   line stay. A layout whose zones are clear is left alone even when the outline
//!   would come out a little different: its zones may be the user's own.
//! - `pit limiter`: the pit lane file says "under the limiter" from end to end,
//!   also where the lane runs on the racing line, instead of within the main
//!   zone as on stock tracks (pits.rs `limit`). The surplus flags go.

use super::ai::{self, Line};
use super::pits;
use super::scene::transform;
use crate::io::pb::{Msg, Val};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

/// The game's own track folders (content.kspkg, content\\tracks).
const STOCK: [&str; 21] = [
    "brands_hatch", "common_assets", "cota", "donington", "eifel", "fuji", "imola", "interns", "kyalami", "laguna_seca", "monza", "mount_panorama", "nurburgring",
    "oulton_park", "paul_ricard", "redbull_ring", "road_atlanta", "sebring", "spa", "suzuka", "watkins_glen",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// the fault is not there
    Fine,
    /// it is, and can be mended (`check`: nothing was written)
    Wrong,
    /// it was, and is mended
    Mended,
    /// it is, and this step cannot mend it
    Stuck,
}

#[derive(Clone, Debug)]
pub struct Found {
    pub step: &'static str,
    pub layout: String,
    pub state: State,
    /// what was wrong, or why it cannot be mended
    pub why: String,
}

impl std::fmt::Display for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}: layout {}: ", self.step, self.layout)?;
        match self.state {
            State::Fine => write!(f, "nothing to do"),
            State::Wrong => write!(f, "is wrong, can be mended ({})", self.why),
            State::Mended => write!(f, "was wrong, is right now ({})", self.why),
            State::Stuck => write!(f, "is wrong and cannot be mended here, convert or build the track again ({})", self.why),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub found: Vec<Found>,
    /// files written (`check`: that would be)
    pub files: Vec<PathBuf>,
}

/// A layout as `track_decl.json` lists it.
struct Lay {
    name: String,
    layout: String,
    grid: Option<String>,
    zones: Vec<String>,
}

/// The id in `track_decl.json` ([`layouts`] has checked the file).
fn id_of(dir: &Path) -> Result<String> {
    let b = std::fs::read(dir.join("ui").join("track_decl.json"))?;
    let j: serde_json::Value = serde_json::from_slice(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b))?;
    j["track_id"].as_str().filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).map(String::from).context("track_decl.json has no usable track_id")
}

/// The layouts of a folder our converter or map builder made; an error for
/// every other folder.
fn layouts(dir: &Path) -> Result<Vec<Lay>> {
    let p = dir.join("ui").join("track_decl.json");
    let Ok(b) = std::fs::read(&p) else { bail!("not a track of this converter or map builder: no ui\\track_decl.json") };
    let j: serde_json::Value = serde_json::from_slice(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)).context("ui\\track_decl.json cannot be read")?;
    if j["format"] != super::declare::FORMAT {
        bail!("not a track of this converter or map builder: ui\\track_decl.json has another format");
    }
    let id = j["track_id"].as_str().unwrap_or_default().to_lowercase();
    let folder = dir.canonicalize().ok().and_then(|d| d.file_name().map(|x| x.to_string_lossy().to_lowercase())).unwrap_or_default();
    if let Some(s) = STOCK.iter().find(|s| **s == id || **s == folder) {
        bail!("{s} is one of the game's own tracks");
    }
    // (names go into paths: a shared track may say anything)
    let name = |v: &serde_json::Value| -> Option<String> { v.as_str().filter(|s| !s.is_empty() && !s.contains(['\\', '/', ':']) && !s.contains("..")).map(String::from) };
    Ok(j["layouts"].as_array().into_iter().flatten().filter_map(|l| {
        let c = &l["containers"];
        let layout = name(&c["layout"])?;
        Some(Lay {
            name: l["name"].as_str().unwrap_or(&layout).to_string(),
            grid: name(&c["spawnpoints_grid"]),
            zones: c["extra"].as_array().into_iter().flatten().filter_map(name).filter(|x| x.to_lowercase().starts_with("pitlane_zones")).collect(),
            layout,
        })
    }).collect())
}

/// What is wrong with the pit lane's zones of a scene: the racing line or a
/// grid place in one.
pub fn zone_faults(scene: &[u8], line: &[[f32; 3]], step: f32, grid: &[[f32; 3]]) -> Vec<String> {
    let mut out = Vec::new();
    for (zone, poly) in pits::read(scene) {
        let on = pits::inside(&poly, line).len();
        if on > 0 {
            out.push(format!("the racing line runs through the pit lane zone {zone} for about {:.0} m", (on as f32 * step).max(1.0)));
        }
        let n = pits::inside(&poly, grid).len();
        if n > 0 {
            out.push(format!("{n} grid place(s) lie in the pit lane zone {zone}"));
        }
    }
    out
}

/// The places of a container's Start Pos entities.
pub fn places(scene: &[u8]) -> Vec<[f32; 3]> {
    let Ok(m) = Msg::parse(scene) else { return Vec::new() };
    m.subs(2).iter().filter(|e| e.str(3).as_deref() == Some("Start Pos")).filter_map(|e| e.sub(4)?.sub(1)).map(|p| [p.f32(1).unwrap_or(0.0), p.f32(2).unwrap_or(0.0), p.f32(3).unwrap_or(0.0)]).collect()
}

/// The lane's samples under the one main zone of a scene.
fn main_of(scene: &[u8], pit: &Line) -> Option<(usize, usize)> {
    let l: Vec<_> = pits::read(scene).into_iter().filter(|z| z.0 == "pitlane_main").collect();
    let [(_, poly)] = &l[..] else { return None };
    pits::under(pit, poly)
}

/// The pit lane file with the limiter's flags outside `main` taken away, and
/// from where to where they went (m); None = they are right.
fn limited(file: &[u8], pit: &Line, main: (usize, usize)) -> Result<Option<(Vec<u8>, String)>> {
    let on = |i: &usize| pit.samples[*i].pit;
    let n = pit.samples.len();
    let (Some(a), Some(b)) = ((0..n).find(on), (0..n).rfind(on)) else { return Ok(None) };
    // (a sample or two is a matter of taste)
    if a + 2 >= main.0 && b <= main.1 + 2 {
        return Ok(None);
    }
    let mut m = Msg::parse(file)?;
    if m.encode() != file {
        bail!("its pit lane file holds something unknown");
    }
    for (k, i) in m.idx(2).into_iter().enumerate() {
        if (k < main.0 || k > main.1) && pit.samples[k].pit {
            m.open(i)?.remove(18);
        }
    }
    let d = |i: usize| pit.samples[i].dist;
    Ok(Some((m.encode(), format!("the limiter was on from {:.0} to {:.0} m of the pit lane, its zone is {:.0} to {:.0} m", d(a), d(b), d(main.0), d(main.1)))))
}

/// The scene with its three pit lane zones laid anew.
fn relaid(scene: &[u8], pit: &Line, ideal: &Line, grid: &[[f32; 3]]) -> Result<Vec<u8>> {
    let (a, b) = main_of(scene, pit).context("it has not one main zone on its pit lane")?;
    if a < 1 || b <= a || b + 1 >= pit.samples.len() || ideal.samples.len() < 4 {
        bail!("its main zone reaches to the very ends of the pit lane");
    }
    let mut m = Msg::parse(scene)?;
    if m.encode() != scene {
        bail!("its scene file holds something unknown");
    }
    // the zones' kinds: 0 entry, 1 exit, 3 main
    let kind = |e: &Msg| -> Option<u64> {
        let zd = e.sub(50)?.sub(112)?.sub(1000)?;
        let v = zd.subs(2).iter().find_map(|i| i.sub(101)).map(|p| p.varint(1).unwrap_or(0));
        v
    };
    let still = transform([0.0; 3], [0.0; 3], [1.0; 3]).encode();
    let polys = pits::outlines(pit, ideal, (a, b), grid);
    for (k, name) in [(0u64, "pitlane_entry"), (3, "pitlane_main"), (1, "pitlane_exit")] {
        let at: Vec<usize> = m.idx(2).into_iter().filter(|&i| match &m.fields[i].val { Val::Bytes(b) => Msg::parse(b).map_or(false, |e| kind(&e) == Some(k)), Val::Msg(e) => kind(e) == Some(k), _ => false }).collect();
        let [i] = at[..] else { bail!("{} zones of the kind {name}, not one", at.len()) };
        let poly = &polys.iter().find(|p| p.0 == name).context("no outline")?.1;
        let new = pits::zone_entity(name, std::slice::from_ref(poly), Vec::new()).encode(0);
        let e = m.open(i)?;
        if e.sub(4).map(|t| t.encode()) != Some(still.clone()) {
            bail!("the zone {name} was moved");
        }
        let zd = e.msg_mut(50)?.msg_mut(112)?.msg_mut(1000)?;
        let [g] = zd.idx(1)[..] else { bail!("the zone {name} has several outlines") };
        zd.fields[g].val = Val::Msg(new.sub(50).and_then(|a| a.sub(112)?.sub(1000)?.sub(1)).context("no outline")?);
        e.set(13, Val::Msg(new.sub(13).context("no box")?));
    }
    Ok(m.encode())
}

/// The scene of a layout with its pit lane spline cut to the points `a..=b`
/// of `pit`; None = it has none.
fn cut_spline(scene: &[u8], pit: &Line, a: usize, b: usize) -> Result<Option<Vec<u8>>> {
    let mut m = Msg::parse(scene)?;
    let at: Vec<usize> = m.idx(2).into_iter().filter(|&i| match &m.fields[i].val { Val::Bytes(b) => Msg::parse(b).map_or(false, |e| e.str(1).map_or(false, |n| n.ends_with("_pitlane_spline")) && e.str(3).as_deref() == Some("Spline")), _ => false }).collect();
    let i = match at[..] {
        [] => return Ok(None),
        [i] => i,
        _ => bail!("its scene has several pit lane splines"),
    };
    if m.encode() != scene {
        bail!("its scene holds something unknown");
    }
    let e = m.open(i)?;
    let sd = e.msg_mut(50)?.msg_mut(108)?.msg_mut(1)?;
    let v = |m: Msg| [m.f32(1).unwrap_or(0.0), m.f32(2).unwrap_or(0.0), m.f32(3).unwrap_or(0.0)];
    let nodes: Vec<[f32; 3]> = sd.subs(3).iter().map(|n| n.sub(1).and_then(|t| t.sub(1)).map(v).unwrap_or_default()).collect();
    if nodes.len() != pit.samples.len() || nodes.iter().zip(&pit.samples).any(|(n, s)| ai::dist3(*n, s.pos) > 0.01) {
        bail!("the pit lane in its scene is another one than in its file");
    }
    let mut k = 0;
    sd.fields.retain(|f| f.num != 3 || { k += 1; (a + 1..=b + 1).contains(&k) });
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in &nodes[a..=b] {
        lo = [lo[0].min(p[0]), lo[1].min(p[2])];
        hi = [hi[0].max(p[0]), hi[1].max(p[2])];
    }
    if e.get(13).is_some() {
        let bx = e.msg_mut(13)?;
        for (n, q) in [(1, lo), (2, hi)] {
            let mut p = Msg::default();
            for c in 0..2 {
                if q[c] != 0.0 {
                    p.set_f32(c as u32 + 1, q[c]);
                }
            }
            bx.set(n, Val::Msg(p));
        }
    }
    Ok(Some(m.encode()))
}

/// The files of a folder with what the steps so far made of them.
struct Work<'a> {
    dir: &'a Path,
    new: Vec<(PathBuf, Vec<u8>)>,
}

impl Work<'_> {
    fn scene(&self, stem: &str) -> PathBuf {
        self.dir.join("containers").join(format!("{stem}.scene"))
    }
    fn line(&self, l: &Lay, kind: &str) -> PathBuf {
        self.dir.join("layouts").join(format!("{}.{kind}.aisplinedata", l.layout))
    }
    fn read(&self, p: &Path) -> Option<Vec<u8>> {
        self.new.iter().find(|w| w.0 == p).map(|w| w.1.clone()).or_else(|| std::fs::read(p).ok())
    }
    fn put(&mut self, p: PathBuf, b: Vec<u8>) {
        match self.new.iter_mut().find(|w| w.0 == p) {
            Some(w) => w.1 = b,
            None => self.new.push((p, b)),
        }
    }
}

/// What a step found: None = nothing, Ok(why) = mended, Err = it cannot.
type Step = Option<std::result::Result<String, String>>;

fn told(s: Step, check: bool) -> (State, String) {
    match s {
        None => (State::Fine, String::new()),
        Some(Ok(why)) => (if check { State::Wrong } else { State::Mended }, why),
        Some(Err(why)) => (State::Stuck, why),
    }
}

/// `pit lane`: cut a lane that goes on round the track.
fn lane(w: &mut Work, l: &Lay) -> Step {
    let (Some(b), Some(i)) = (w.read(&w.line(l, "pitlane")), w.read(&w.line(l, "ideal_line"))) else { return None };
    let (Ok(pit), Ok(ideal)) = (ai::read_line(&b), ai::read_line(&i)) else { return None };
    if pit.samples.len() < 9 || ideal.samples.len() < 4 {
        return None;
    }
    let cum: Vec<f32> = pit.samples.iter().map(|s| s.dist).collect();
    let d: Vec<f32> = pit.samples.iter().map(|s| ideal.nearest(s.pos).1).collect();
    let (s, e) = pits::stretch(&d, &cum)?;
    let all = cum[cum.len() - 1];
    if cum[s] + all - cum[e] < 200.0 {
        return None;
    }
    let why = format!("the pit lane was {all:.0} m long and ran on round the track, at the pits it is {:.0} m", cum[e] - cum[s]);
    let done = (|| -> Result<()> {
        // all that the limiter's zone covers has to be in it
        for z in &l.zones {
            if let Some((a, b)) = w.read(&w.scene(z)).and_then(|z| main_of(&z, &pit)) {
                if a <= s || b >= e {
                    bail!("the limiter's zone is not at that part");
                }
            }
        }
        let new = ai::cut(&b, s, e)?;
        let p = w.scene(&l.layout);
        if let Some(sc) = w.read(&p) {
            if let Some(n) = cut_spline(&sc, &pit, s, e)? {
                w.put(p, n);
            }
        }
        w.put(w.line(l, "pitlane"), new);
        Ok(())
    })();
    Some(done.map(|_| why.clone()).map_err(|e| format!("{why}; {e:#}")))
}

/// `pit zones`: lay zones over the racing line or the grid anew.
fn zones(w: &mut Work, l: &Lay, lays: &[Lay]) -> Step {
    let files: Vec<(PathBuf, Vec<u8>)> = l.zones.iter().map(|z| w.scene(z)).filter_map(|p| w.read(&p).map(|b| (p, b))).collect();
    let ideal = w.read(&w.line(l, "ideal_line")).filter(|_| !files.is_empty())?;
    let ideal = match ai::read_line(&ideal) {
        Ok(x) => x,
        Err(e) => return Some(Err(format!("its racing line cannot be read: {e:#}"))),
    };
    let line: Vec<[f32; 3]> = ideal.samples.iter().map(|s| s.pos).collect();
    let step = ideal.length / line.len().max(1) as f32;
    let grid = l.grid.as_ref().and_then(|g| w.read(&w.scene(g))).map(|b| places(&b)).unwrap_or_default();
    let faults: Vec<String> = files.iter().flat_map(|z| zone_faults(&z.1, &line, step, &grid)).collect();
    if faults.is_empty() {
        return None;
    }
    let why = faults.join("; ");
    let done = (|| -> Result<()> {
        let [(p, old)] = &files[..] else { bail!("several files with pit lane zones") };
        if lays.iter().any(|o| o.layout != l.layout && o.zones.iter().any(|z| w.scene(z) == *p)) {
            bail!("its zones are another layout's too");
        }
        let pit = ai::read_line(&w.read(&w.line(l, "pitlane")).context("no pit lane file")?)?;
        let new = relaid(old, &pit, &ideal, &grid)?;
        let left = zone_faults(&new, &line, step, &grid);
        if !left.is_empty() {
            bail!("laid anew, {}", left.join("; "));
        }
        w.put(p.clone(), new);
        Ok(())
    })();
    Some(done.map(|_| why.clone()).map_err(|e| format!("{why}; {e:#}")))
}

/// `pit limiter`: the limiter's flags outside the main zone.
fn limiter(w: &mut Work, l: &Lay) -> Step {
    let p = w.line(l, "pitlane");
    let ([z], Some(b)) = (&l.zones[..], w.read(&p)) else { return None };
    let z = w.read(&w.scene(z))?;
    let done = (|| -> Result<Option<String>> {
        let pit = ai::read_line(&b)?;
        let Some(main) = main_of(&z, &pit) else { return Ok(None) };
        Ok(limited(&b, &pit, main)?.map(|(new, why)| {
            w.put(p, new);
            why
        }))
    })();
    done.map_err(|e| format!("{e:#}")).transpose()
}

/// `solid plants`: the files changed and how many meshes.
fn plants(w: &mut Work, id: &str) -> Step {
    let mut files: Vec<PathBuf> = std::fs::read_dir(w.dir.join("containers")).into_iter().flatten().filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().map_or(false, |x| x == "scene")).collect();
    files.sort();
    files.push(w.dir.join(format!("{id}.scene")));
    let here = format!("content\\tracks\\{id}\\");
    let local = |p: &str| -> Option<PathBuf> {
        let l = p.get(..here.len()).filter(|a| a.eq_ignore_ascii_case(&here)).map(|_| &p[here.len()..])?;
        (!l.contains("..") && !l.contains(':')).then(|| w.dir.join(l.replace('\\', "/")))
    };
    // a cut-out picture seen from both sides, called after a plant
    let mut known: crate::det::HashMap<String, bool> = Default::default();
    let mut plant = |m: &str| -> bool {
        *known.entry(m.to_lowercase()).or_insert_with(|| {
            let n = m.rsplit('\\').next().unwrap_or("").to_lowercase();
            ["gras", "tree", "bush", "leaf", "leaves", "plant", "foliage"].iter().any(|w| n.contains(w)) && !["wall", "fence", "tarmac", "road"].iter().any(|w| n.contains(w))
                && local(m).and_then(|p| std::fs::read(p).ok()).and_then(|b| Msg::parse(&b).ok()).map_or(false, |m| m.varint(2) == Some(1) && m.varint(6) == Some(2))
        })
    };
    let mut n = 0;
    let mut new: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for p in files {
        let Some(b) = w.read(&p).filter(|b| b.windows(6).any(|x| x == b"\x12\x04WALL")) else { continue };
        let Ok(mut m) = Msg::parse(&b) else { continue };
        let mut here = 0;
        for i in m.idx(2) {
            let hit = (|| -> Option<bool> {
                let e = match &m.fields[i].val { Val::Bytes(b) => Msg::parse(b).ok()?, _ => return None };
                let s = e.sub(50)?.sub(100)?;
                // (f3: collision only, not drawn)
                if s.str(2)? != "WALL" || s.varint(3).unwrap_or(0) != 0 {
                    return None;
                }
                let mesh = Msg::parse(&std::fs::read(local(&s.str(1)?)?).ok()?).ok()?;
                let mats: Vec<String> = mesh.subs(5).iter().flat_map(|l| l.subs(4)).filter_map(|b| b.str(4)).collect();
                Some(!mats.is_empty() && mats.iter().all(|m| plant(m)))
            })();
            if hit == Some(true) {
                let Ok(s) = m.open(i).and_then(|e| e.msg_mut(50)).and_then(|a| a.msg_mut(100)) else { continue };
                s.remove(2);
                here += 1;
            }
        }
        if here > 0 {
            if Msg::parse(&b).map_or(true, |x| x.encode() != b) {
                return Some(Err("a scene file holds something unknown".into()));
            }
            n += here;
            new.push((p, m.encode()));
        }
    }
    if n == 0 {
        return None;
    }
    for (p, b) in new {
        w.put(p, b);
    }
    Some(Ok(format!("{n} pieces of grass or trees were solid as walls")))
}

/// Look for the known faults of a track folder and mend them; `check` writes
/// nothing. An error means that the folder was refused, or that a file could
/// not be replaced (the ones before it may be: run it again).
pub fn run(dir: &Path, check: bool) -> Result<Report> {
    let lays = layouts(dir)?;
    let mut r = Report::default();
    let mut w = Work { dir, new: Vec::new() };
    let id = id_of(dir)?;
    let (state, why) = told(plants(&mut w, &id), check);
    r.found.push(Found { step: "solid plants", layout: "all".into(), state, why });
    for step in ["pit lane", "pit zones", "pit limiter"] {
        for l in &lays {
            let done = match step {
                "pit lane" => lane(&mut w, l),
                "pit zones" => zones(&mut w, l, &lays),
                _ => limiter(&mut w, l),
            };
            let (state, why) = told(done, check);
            r.found.push(Found { step, layout: l.name.clone(), state, why });
        }
    }
    r.files = w.new.iter().map(|w| w.0.clone()).collect();
    if !check {
        put(&w.new)?;
    }
    Ok(r)
}

/// All files beside their places first, then moved over the old ones.
fn put(files: &[(PathBuf, Vec<u8>)]) -> Result<()> {
    let tmp = |p: &Path| p.with_extension("repair");
    let clean = || files.iter().for_each(|f| { let _ = std::fs::remove_file(tmp(&f.0)); });
    for (p, b) in files {
        if let Err(e) = std::fs::write(tmp(p), b) {
            clean();
            bail!("cannot write beside {}: {e}", p.display());
        }
    }
    for (p, _) in files {
        if let Err(e) = std::fs::rename(tmp(p), p) {
            clean();
            bail!("cannot replace {} (is the game running?): {e}", p.display());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::{classes::Kind, ground, scene::SceneBuilder};

    /// A track folder with a pit lane beside a straight; `wide` = zones the
    /// old way, over the racing line.
    fn track(name: &str, wide: bool) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aceconv_repair_{name}")).join("some_track");
        let _ = std::fs::remove_dir_all(&d);
        for s in ["ui", "layouts", "containers"] {
            std::fs::create_dir_all(d.join(s)).unwrap();
        }
        let g = ground::Ground::from_triangles(vec![
            ground::Tri { v: [[-10.0, 0.0, -50.0], [900.0, 0.0, -50.0], [900.0, 0.0, 50.0]], surface: 0 },
            ground::Tri { v: [[-10.0, 0.0, -50.0], [900.0, 0.0, 50.0], [-10.0, 0.0, 50.0]], surface: 0 },
        ], vec![true]);
        let ideal = ai::build(&(0..400).map(|i| [i as f32 * 2.0, 0.0, 0.0]).collect::<Vec<_>>(), false, 2.0, &g, &[Kind::Road], false, None);
        let lane: Vec<[f32; 3]> = (0..250).map(|i| { let x = 150.0 + i as f32 * 2.0; [x, 0.0, 12.0 * ((x - 170.0) / 40.0).clamp(0.0, 1.0) * ((630.0 - x) / 40.0).clamp(0.0, 1.0)] }).collect();
        let mut pit = ai::build(&lane, false, ai::PIT_STEP, &g, &[Kind::Road], true, None);
        let mut z = pits::zones(&mut pit, &ideal, &[Kind::Road], &[]);
        if wide {
            let n = pit.samples.len() - 1;
            for (i, (a, b)) in [(0, z.main.0), z.main, (z.main.1, n)].into_iter().enumerate() {
                z.polygons[i].1 = pits::strip(&pit, a, b, &|_| [7.0, 7.0], 5.0);
            }
            pit.samples.iter_mut().for_each(|s| s.pit = true);
        }
        let mut b = SceneBuilder::new("some_track");
        pits::write(&mut b, "full", &z);
        std::fs::write(d.join("containers/pitlane_zones_full.scene"), b.containers["pitlane_zones_full"].scene.encode()).unwrap();
        for (l, k, lane) in [(&ideal, "ideal_line", false), (&pit, "pitlane", true)] {
            std::fs::write(d.join(format!("layouts/layout_full.{k}.aisplinedata")), ai::encode(l, &ai::Extra { layout_path: None, control_points: None, track_info: None, is_pitlane: lane })).unwrap();
        }
        decl(&d, crate::track::declare::FORMAT, "some_track");
        d
    }

    fn decl(d: &Path, format: &str, id: &str) {
        let j = serde_json::json!({"format": format, "track_id": id, "layouts": [{"name": "Full", "containers": {"layout": "layout_full", "extra": ["pitlane_zones_full"]}}]});
        std::fs::write(d.join("ui/track_decl.json"), j.to_string()).unwrap();
    }

    fn files(d: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        ["ui", "layouts", "containers"].iter().flat_map(|s| std::fs::read_dir(d.join(s)).unwrap()).map(|e| e.unwrap().path()).map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap())).collect()
    }

    /// The old zones become those a new conversion writes, byte for byte, and
    /// nothing else changes.
    #[test]
    fn mends_the_pit_zones_and_nothing_else() {
        let (old, new) = (track("old", true), track("new", false));
        let before = files(&old);
        let r = run(&old, true).unwrap();
        assert_eq!((r.found.len(), r.found[2].state, r.found[3].state, r.files.len()), (4, State::Wrong, State::Wrong, 2), "{:?}", r.found);
        assert_eq!(files(&old), before, "a check writes nothing");
        assert!(run(&old, false).unwrap().found[2..].iter().all(|f| f.state == State::Mended));
        assert_ne!(files(&old), before);
        assert_eq!(files(&old), files(&new));
        for d in [&old, &new] {
            let r = run(d, false).unwrap();
            assert!(r.found.iter().all(|f| f.state == State::Fine) && r.files.is_empty(), "{:?}", r.found);
        }
        // zones of the user's own are not guessed at
        let odd = track("odd", true);
        let p = odd.join("containers/pitlane_zones_full.scene");
        let mut m = Msg::parse(&std::fs::read(&p).unwrap()).unwrap();
        let i = m.idx(2)[0];
        m.fields.remove(i);
        std::fs::write(&p, m.encode()).unwrap();
        let before = files(&odd);
        let r = run(&odd, false).unwrap();
        assert_eq!(r.found[2].state, State::Stuck);
        assert_eq!(files(&odd)["pitlane_zones_full.scene"], before["pitlane_zones_full.scene"]);
        for d in [old, new, odd] {
            let _ = std::fs::remove_dir_all(d.parent().unwrap());
        }
    }

    #[test]
    fn leaves_other_tracks_alone() {
        let d = track("other", true);
        let before = files(&d)["pitlane_zones_full.scene"].clone();
        decl(&d, "something else", "some_track");
        assert!(run(&d, false).is_err());
        decl(&d, crate::track::declare::FORMAT, "imola");
        assert!(run(&d, false).is_err());
        std::fs::remove_file(d.join("ui/track_decl.json")).unwrap();
        assert!(run(&d, false).is_err());
        assert_eq!(files(&d)["pitlane_zones_full.scene"], before);
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    /// A lane recorded on round the track: cut in its file and its scene.
    #[test]
    fn cuts_a_pit_lane_that_goes_on() {
        let (long, short) = (track("lap", false), track("nolap", false));
        let p = long.join("layouts/layout_full.pitlane.aisplinedata");
        let mut l = ai::read_line(&std::fs::read(&p).unwrap()).unwrap();
        let (n, end) = (l.samples.len(), l.length);
        // back on the line for 300 m, then a little off it
        let last = l.samples[n - 1];
        for i in 1..160 {
            let x = i as f32 * ai::PIT_STEP;
            let off = if (138..150).contains(&i) { 4.0 } else { 0.0 };
            l.samples.push(ai::Sample { pos: [last.pos[0] - x, 0.0, off], dist: end + x, fwd: [-1.0, 0.0, 0.0], pit: false, ..last });
        }
        l.length = l.samples[l.samples.len() - 1].dist;
        std::fs::write(&p, ai::encode(&l, &ai::Extra { layout_path: None, control_points: None, track_info: None, is_pitlane: true })).unwrap();
        for (d, l) in [(&long, &l), (&short, &ai::read_line(&std::fs::read(short.join("layouts/layout_full.pitlane.aisplinedata")).unwrap()).unwrap())] {
            let mut b = SceneBuilder::new("some_track");
            for e in crate::track::build::layout_splines("full", &[], false, None, Some(l)) {
                b.add(Some("layout_full"), e);
            }
            std::fs::write(d.join("containers/layout_full.scene"), b.containers["layout_full"].scene.encode()).unwrap();
        }
        assert_eq!(run(&short, true).unwrap().found[1].state, State::Fine);
        let r = run(&long, false).unwrap();
        assert_eq!((r.found[1].state, r.files.len()), (State::Mended, 2), "{:?}", r.found);
        let new = ai::read_line(&std::fs::read(&p).unwrap()).unwrap();
        assert!(new.samples.len() < n + 20 && new.samples.len() + 20 > n && (new.length - new.samples[new.samples.len() - 1].dist).abs() < 0.01, "{} of {n}", new.samples.len());
        assert!(ai::parse(&std::fs::read(&p).unwrap()).unwrap().grid.is_some());
        let sc = Msg::parse(&std::fs::read(long.join("containers/layout_full.scene")).unwrap()).unwrap();
        assert_eq!(sc.subs(2)[0].sub(50).unwrap().sub(108).unwrap().sub(1).unwrap().subs(3).len(), new.samples.len());
        assert!(run(&long, false).unwrap().files.is_empty());
        for d in [long, short] {
            let _ = std::fs::remove_dir_all(d.parent().unwrap());
        }
    }

    /// Grass that is solid loses its surface, walls and hidden colliders do
    /// not, and the rest of the scene stays byte for byte.
    #[test]
    fn grass_is_no_wall() {
        let d = track("grass", false);
        for s in ["materials", "static_mesh"] {
            std::fs::create_dir_all(d.join(s)).unwrap();
        }
        let text = |m: &mut Msg, n: u32, s: &str| m.push(n, Val::Bytes(s.as_bytes().to_vec()));
        for (n, blend, sides) in [("3dgrass2_2s", 1u64, 2u64), ("fence", 1, 2), ("grass_flat", 0, 0)] {
            let mut m = Msg::default();
            text(&mut m, 1, "DefaultMaterial");
            m.set_varint(2, blend);
            m.set_varint(6, sides);
            std::fs::write(d.join(format!("materials/{n}.material")), m.encode()).unwrap();
        }
        let mut scene = Msg::default();
        for (k, (mesh, mat, hidden)) in [("wall_grass", "3dgrass2_2s", 0u64), ("wall_fence", "fence", 0), ("wall_bank", "grass_flat", 0), ("collider_wall", "3dgrass2_2s", 1)].into_iter().enumerate() {
            let (mut b, mut l, mut m) = (Msg::default(), Msg::default(), Msg::default());
            text(&mut b, 4, &format!("content\\tracks\\some_track\\materials\\{mat}.material"));
            l.push(4, Val::Msg(b));
            m.push(5, Val::Msg(l));
            std::fs::write(d.join(format!("static_mesh/{mesh}.mesh")), m.encode()).unwrap();
            let (mut s, mut a, mut e) = (Msg::default(), Msg::default(), Msg::default());
            text(&mut s, 1, &format!("content\\tracks\\some_track\\static_mesh\\{mesh}.mesh"));
            text(&mut s, 2, "WALL");
            if hidden != 0 {
                s.set_varint(3, hidden);
            }
            a.push(100, Val::Msg(s));
            text(&mut e, 1, mesh);
            e.set_varint(2, k as u64 + 1);
            e.push(50, Val::Msg(a));
            scene.push(2, Val::Msg(e));
        }
        let p = d.join("some_track.scene");
        std::fs::write(&p, scene.encode()).unwrap();
        let r = run(&d, true).unwrap();
        assert_eq!((r.found[0].state, r.files.len()), (State::Wrong, 1), "{:?}", r.found);
        assert_eq!(std::fs::read(&p).unwrap(), scene.encode());
        assert_eq!(run(&d, false).unwrap().found[0].state, State::Mended);
        let new = Msg::parse(&std::fs::read(&p).unwrap()).unwrap();
        let of = |m: &Msg| -> Vec<Option<String>> { m.subs(2).iter().map(|e| e.sub(50).unwrap().sub(100).unwrap().str(2)).collect() };
        assert_eq!(of(&new), [None, Some("WALL".into()), Some("WALL".into()), Some("WALL".into())]);
        for (a, b) in new.subs(2).iter().zip(scene.subs(2)).skip(1) {
            assert_eq!(a.encode(), b.encode());
        }
        assert!(run(&d, false).unwrap().files.is_empty());
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }
}
