//! New roads on a track that is there already: a way through the infield, a
//! link between two bends, a yard's road. The track's own ground cannot be
//! shaped, so a road is laid along it (`curve::lay`) and its edges come down
//! to it; where a point is lifted or marked as a bridge it stands on pillars.

use anyhow::Result;
use std::collections::BTreeMap;
use std::path::Path;

use super::build::{self, Mesh};
use super::curve;
use super::matout::Store;
use super::meshout;
use super::project::{Ground as Painted, Object, Project};
use super::props::{self, Put, Shapes};
use super::roadmesh::{self, Skin};
use super::roads::{self, Index, Roads};
use super::terrain::{self, Land};
use super::v;
use crate::track::ground::{Ground, Tri};
use crate::track::scene::SceneBuilder;

/// The roads of the project on the base's ground.
pub fn lay(p: &Project, g: &Ground) -> Roads {
    let mut p = p.clone();
    for r in &mut p.roads {
        r.shape_terrain = Some(0.0);
    }
    let raised: Vec<Vec<bool>> = p.roads.iter().map(|r| r.nodes.iter().map(|n| g.below(n.pos[0], n.pos[1] + 0.5, n.pos[2]).map_or(false, |h| n.pos[1] - h.y > 1.2)).collect()).collect();
    let marked: Vec<Vec<bool>> = p.roads.iter().map(|r| r.nodes.iter().map(|n| n.extra.get("bridge").and_then(|b| b.as_bool()).unwrap_or(false)).collect()).collect();
    roads::build_on(&p, &|i, l, closed| {
        let (up, br) = (&raised[i], &marked[i]);
        let n = up.len();
        let air = |node: f32| {
            let a = (node as usize).min(n - 1);
            let b = if closed { (a + 1) % n } else { (a + 1).min(n - 1) };
            up[a] || up[b] || (br[a] && br[b])
        };
        curve::lay(l, closed, &air, &|x, y, z| g.below(x, y, z).map(|h| h.y));
    })
}

/// The base's ground round the roads as a map's own ground, for the strips
/// beside them to come down to.
fn sampled(rs: &Roads, g: &Ground) -> Option<Painted> {
    const CELL: f32 = 2.0;
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for s in rs.roads.iter().flat_map(|r| &r.line) {
        lo = [lo[0].min(s.pos[0]), lo[1].min(s.pos[2])];
        hi = [hi[0].max(s.pos[0]), hi[1].max(s.pos[2])];
    }
    if !lo[0].is_finite() {
        return None;
    }
    let near = Index::new(rs, 40.0);
    // (a very wide map: coarser, and only what is near a road is looked at)
    let big = ((hi[0] - lo[0] + 80.0) * (hi[1] - lo[1] + 80.0)).max(1.0);
    let cell = CELL.max((big / 9.0e6).sqrt());
    let (nx, nz) = (((hi[0] - lo[0] + 80.0) / cell).ceil() as usize + 1, ((hi[1] - lo[1] + 80.0) / cell).ceil() as usize + 1);
    let (x0, z0) = (lo[0] - 40.0, lo[1] - 40.0);
    use rayon::prelude::*;
    let (h, paint): (Vec<f32>, Vec<u8>) = (0..nx * nz).into_par_iter().map(|k| {
        let (x, z) = (x0 + (k % nx) as f32 * cell, z0 + (k / nx) as f32 * cell);
        match near.near(x, z).iter().min_by(|a, b| a.out.total_cmp(&b.out)) {
            Some(n) => g.below(x, n.y + 4.0, z).map_or((n.y - 0.05, 0), |h| (h.y, h.surface as u8)),
            None => (0.0, 0),
        }
    }).unzip();
    Some(Painted { nx, nz, cell, x0, z0, h, paint, water: None })
}

/// What grows where the roads lie goes: as cleared areas (scenery.rs), one
/// for every 40 m of road.
pub fn mown(rs: &Roads) -> Vec<Object> {
    let mut out = Vec::new();
    for r in &rs.roads {
        let n = r.line.len();
        let mut from = 0;
        while from + 1 < n {
            let mut to = from + 1;
            while to + 1 < n && r.line[to].s - r.line[from].s < 40.0 {
                to += 1;
            }
            let edge = |k: usize, sg: f32| { let s = &r.line[k]; v::mad(s.pos, s.left, sg * (s.half + 0.4)) };
            let mut p: Vec<v::V3> = (from..=to).map(|k| edge(k, 1.0)).collect();
            p.extend((from..=to).rev().map(|k| edge(k, -1.0)));
            // (on a bridge the ground under it keeps what it has)
            if !(from..=to).all(|k| r.bridges.iter().any(|b| r.line[k].s > b.0 && r.line[k].s < b.1)) {
                let mut more = serde_json::Map::new();
                more.insert("points".into(), serde_json::json!(p));
                for k in ["things", "people", "walls"] {
                    more.insert(k.into(), serde_json::json!(false));
                }
                out.push(Object { id: format!("mown_{}", out.len()), kind: "clear_area".into(), pos: r.line[from].pos, yaw: 0.0, more });
            }
            from = to;
        }
    }
    out
}

pub struct Laid {
    /// what is driven on
    pub tris: Vec<Tri>,
    pub surfaces: Vec<&'static str>,
    pub meshes: usize,
}

/// The meshes of the roads into the main scene, their rails among the things.
#[allow(clippy::too_many_arguments)]
pub fn add(rs: &Roads, g: &Ground, out: &Path, id: &str, store: &mut Store, shapes: &mut Shapes, puts: &mut Vec<Put>, b: &mut SceneBuilder) -> Result<Laid> {
    let mut laid = Laid { tris: Vec::new(), surfaces: Vec::new(), meshes: 0 };
    let Some(painted) = sampled(rs, g) else { return Ok(laid) };
    let ix = Index::new(rs, 75.0);
    let mut land = Land::new(painted, &ix);
    land.given = true;
    let land = land;
    let parts = roadmesh::build(rs, &land);
    laid.tris = build::drive_on(parts.iter().filter_map(|c| c.surface.map(|s| (&c.buf, s))));
    let mut skins: BTreeMap<Skin, String> = BTreeMap::new();
    let mut meshes: Vec<Mesh> = Vec::new();
    for part in parts {
        let m = match skins.get(&part.skin) {
            Some(m) => m.clone(),
            None => {
                let m = match &part.skin { Skin::Ground(t) => terrain::paint(&land, *t, store).0, s => build::skin(s, store) };
                skins.insert(part.skin.clone(), m.clone());
                m
            }
        };
        meshes.push(Mesh { name: format!("map_{}", part.name), material: m, surface: part.surface, buf: part.buf, cast: part.cast, lod: false });
    }
    let (kerbs, lanes) = super::street::furnish(rs, &land);
    if !kerbs.is_empty() {
        meshes.push(Mesh { name: "map_kerbstones".into(), material: store.own("concrete"), surface: Some("CONCRETE"), buf: kerbs, cast: false, lod: false });
    }
    if !lanes.is_empty() {
        let white = Skin::Line(roadmesh::LineColour::White);
        let m = build::skin(&white, store);
        meshes.push(Mesh { name: "map_paint_parking".into(), material: m, surface: None, buf: lanes, cast: false, lod: false });
    }
    let mut names = std::collections::BTreeSet::new();
    std::fs::create_dir_all(out.join("static_mesh"))?;
    for m in &mut meshes {
        let first = m.name.clone();
        let mut k = 1;
        while !names.insert(crate::track::materials::safe(&m.name)) {
            k += 1;
            m.name = format!("{first}_n{k}");
        }
        for (name, lo, hi, _) in build::write_mesh(m, out)? {
            b.add(None, meshout::smesh(&name, &format!("content\\tracks\\{id}\\static_mesh\\{name}.mesh"), lo, hi, m.surface, false));
            laid.meshes += 1;
        }
        if let Some(s) = m.surface.filter(|s| !laid.surfaces.contains(s)) {
            laid.surfaces.push(s);
        }
    }
    for (steel, l) in roadmesh::rails(rs, &land) {
        props::row(puts, if steel { "armco" } else { "concrete_wall" }, &l, None, Some(true), shapes, store, g);
    }
    Ok(laid)
}
