//! The map builder: a track editor project (`map.json`) -> a complete
//! Assetto Corsa EVO track folder.
//!
//! `build` reads the project, makes the ground, the roads, the things put on
//! the map and the lines, and writes the folder the way a converted track is
//! written (src/track). A project based on an installed mod track gets a copy
//! of it under a new name with the changes in it (`change`).

pub mod auto;
pub mod build;
pub mod cameras;
pub mod change;
pub mod chart;
pub mod cli;
pub mod cover;
pub mod curve;
pub mod fields;
pub mod gaps;
pub mod houses;
pub mod gamethings;
pub mod import;
pub mod library;
pub mod life;
pub mod lift;
pub mod lines;
pub mod mats;
pub mod matout;
pub mod meshout;
pub mod over;
pub mod pads;
pub mod paint;
pub mod people;
pub mod places;

pub mod planting;
pub mod preview;
pub mod project;
pub mod props;
pub mod roadcheck;
pub mod roadmesh;
pub mod roadside;
pub mod roads;
pub mod roam;
pub mod scenery;
pub mod shelf;
pub mod signs;
pub mod street;
pub mod templates;
pub mod terrain;
pub mod starts;
pub mod stock;
pub mod tex;
pub mod traffic;
pub mod tunnel;
pub mod trees;
pub mod v;
pub mod walls;
pub mod water;

pub use build::{build, build_with, Built, Options};

/// What in a project will not build as it is drawn, in plain words.
pub fn check(dir: &std::path::Path) -> anyhow::Result<Vec<String>> {
    let p = project::Project::read(dir)?;
    let mut out = Vec::new();
    if let Some(t) = &p.terrain {
        if let Err(e) = project::Ground::read(&p.dir, t) {
            out.push(format!("the ground: {e:#}"));
        }
    }
    let mut ids = std::collections::BTreeSet::new();
    for r in &p.roads {
        let n = if r.name.is_empty() { &r.id } else { &r.name };
        if !ids.insert(&r.id) {
            out.push(format!("two roads have the id {:?}", r.id));
        }
        if r.nodes.iter().any(|n| n.width > 0.0 && n.width < 2.0) {
            out.push(format!("road {n:?} is narrower than a car somewhere"));
        }
    }
    let rs = roads::build(&p);
    out.extend(rs.notes.iter().cloned());
    for r in &rs.roads {
        let n = if r.def.name.is_empty() { &r.id } else { &r.def.name };
        // the inside of a bend folds over when the road is wider than it
        if let Some(s) = r.line.iter().find(|s| s.curv.abs() * s.half > 0.9) {
            out.push(format!("road {n:?} bends tighter than its width at {:.0}, {:.0}", s.pos[0], s.pos[2]));
        }
        if let Some(w) = r.line.windows(2).find(|w| (w[1].pos[1] - w[0].pos[1]).abs() > 0.35 * v::flat(w[0].pos, w[1].pos).max(0.1)) {
            out.push(format!("road {n:?} is steeper than 35 % at {:.0}, {:.0}", w[0].pos[0], w[0].pos[2]));
        }
    }
    for j in &p.junctions {
        for (r, _) in &j.ends {
            if p.road(r).is_none() {
                out.push(format!("junction {:?} names a road that is not there: {r:?}", j.id));
            }
        }
    }
    if let Some(l) = &p.layout.racing_line {
        if !p.from_track() && p.road(l).is_none() {
            out.push(format!("the racing line's road {l:?} is not there"));
        }
    }
    let known: std::collections::BTreeSet<String> = library::list().into_iter().map(|x| x.0).chain(gamethings::list().iter().map(|x| x.id.to_string())).collect();
    let mut missing = std::collections::BTreeSet::new();
    for o in &p.objects {
        for a in o.strings("assets").into_iter().chain(o.s("asset").map(String::from)) {
            if !known.contains(&a) && import::find(&p.dir, &a).is_none() {
                missing.insert(a);
            }
        }
    }
    out.extend(missing.into_iter().map(|a| format!("no thing called {a:?} in the library or the map's assets folder")));
    Ok(out)
}
