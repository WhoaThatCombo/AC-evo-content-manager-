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

/// Look for the known faults of a track folder and mend them; `check` writes
/// nothing. An error means that the folder was refused, or that a file could
/// not be replaced (the ones before it may be: run it again).
pub fn run(dir: &Path, check: bool) -> Result<Report> {
    let lays = layouts(dir)?;
    let mut r = Report::default();
    let mut write: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    // ---- pit zones
    let scene = |stem: &str| dir.join("containers").join(format!("{stem}.scene"));
    for l in &lays {
        let mut say = |state, why: String| r.found.push(Found { step: "pit zones", layout: l.name.clone(), state, why });
        let file = |kind: &str| dir.join("layouts").join(format!("{}.{kind}.aisplinedata", l.layout));
        let zones: Vec<(PathBuf, Vec<u8>)> = l.zones.iter().map(|z| scene(z)).filter_map(|p| std::fs::read(&p).ok().map(|b| (p, b))).collect();
        let Some(ideal) = std::fs::read(file("ideal_line")).ok().filter(|_| !zones.is_empty()) else {
            say(State::Fine, String::new());
            continue;
        };
        let ideal = match ai::read_line(&ideal) {
            Ok(x) => x,
            Err(e) => {
                say(State::Stuck, format!("its racing line cannot be read: {e:#}"));
                continue;
            }
        };
        let line: Vec<[f32; 3]> = ideal.samples.iter().map(|s| s.pos).collect();
        let step = ideal.length / line.len().max(1) as f32;
        let grid = l.grid.as_ref().and_then(|g| std::fs::read(scene(g)).ok()).map(|b| places(&b)).unwrap_or_default();
        let faults: Vec<String> = zones.iter().flat_map(|z| zone_faults(&z.1, &line, step, &grid)).collect();
        if faults.is_empty() {
            say(State::Fine, String::new());
            continue;
        }
        let new = (|| -> Result<(PathBuf, Vec<u8>)> {
            let [(p, old)] = &zones[..] else { bail!("several files with pit lane zones") };
            if write.iter().any(|w| w.0 == *p) || lays.iter().any(|o| o.layout != l.layout && o.zones.iter().any(|z| scene(z) == *p)) {
                bail!("its zones are another layout's too");
            }
            let pit = ai::read_line(&std::fs::read(file("pitlane")).context("no pit lane file")?)?;
            let new = relaid(old, &pit, &ideal, &grid)?;
            let left = zone_faults(&new, &line, step, &grid);
            if !left.is_empty() {
                bail!("laid anew, {}", left.join("; "));
            }
            Ok((p.clone(), new))
        })();
        match new {
            Ok(w) => {
                write.push(w);
                say(if check { State::Wrong } else { State::Mended }, faults.join("; "));
            }
            Err(e) => say(State::Stuck, format!("{}; {e:#}", faults.join("; "))),
        }
    }
    // ---- pit limiter
    for l in &lays {
        let mut say = |state, why: String| r.found.push(Found { step: "pit limiter", layout: l.name.clone(), state, why });
        let p = dir.join("layouts").join(format!("{}.pitlane.aisplinedata", l.layout));
        let done = (|| -> Result<Option<(Vec<u8>, String)>> {
            let ([z], Ok(b)) = (&l.zones[..], std::fs::read(&p)) else { return Ok(None) };
            let Ok(z) = std::fs::read(scene(z)) else { return Ok(None) };
            let pit = ai::read_line(&b)?;
            match main_of(&z, &pit) {
                Some(main) => limited(&b, &pit, main),
                None => Ok(None),
            }
        })();
        match done {
            Ok(None) => say(State::Fine, String::new()),
            Ok(Some((b, why))) => {
                write.push((p, b));
                say(if check { State::Wrong } else { State::Mended }, why);
            }
            Err(e) => say(State::Stuck, format!("{e:#}")),
        }
    }
    r.files = write.iter().map(|w| w.0.clone()).collect();
    if !check {
        put(&write)?;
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
        assert_eq!((r.found.len(), r.found[0].state, r.found[1].state, r.files.len()), (2, State::Wrong, State::Wrong, 2), "{:?}", r.found);
        assert_eq!(files(&old), before, "a check writes nothing");
        assert!(run(&old, false).unwrap().found.iter().all(|f| f.state == State::Mended));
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
        assert_eq!(r.found[0].state, State::Stuck);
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
}
