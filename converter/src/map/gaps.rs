//! No holes to fall into: the game stops with an error when a wheel's middle
//! has nothing under it (within about a metre of the hub) while its edge
//! still touches something.
//!
//! - [`under`] lays a second, hidden ground a little below every road, so
//!   the hairline between two road meshes never opens onto nothing. (Beside
//!   the roads the ground mesh does that: it runs on under them.)
//! - [`find`] looks for what is left: it drops a fine raster of points on
//!   the roads, the ground beside them and the places cars start from.

use rayon::prelude::*;

use super::build::surface_index;
use super::meshout::Buf;
use super::project::Project;
use super::roadmesh::surface_of;
use super::roads::{self, Index};
use super::terrain::Land;
use super::v::{self, V3};
use crate::track::ground::Ground;

/// The hidden ground lies this far under the road.
const BELOW: f32 = 0.3;
/// A drop the wheels may meet (the hub is about 0.33 m up and finds the
/// ground to 0.96 m below it).
const DROP: f32 = 0.55;
/// Raster and the reach of a wheel's edge (m).
const STEP: f32 = 0.21;
const WHEEL: usize = 2;
/// This far beside the roads is looked at.
const BESIDE: f32 = 7.0;

/// The hidden ground: one sheet per road.
pub fn under(ix: &Index) -> Vec<(String, &'static str, Buf)> {
    let mut out = Vec::new();
    for r in &ix.roads.roads {
        let mut st = r.line.clone();
        if r.closed {
            st.push(roads::at(&r.line, false, r.length, 0.0));
        }
        for (part, w) in (0..st.len().saturating_sub(1)).collect::<Vec<_>>().chunks(1200).enumerate() {
            let mut b = Buf::default();
            for s in &st[w[0]..=w[w.len() - 1] + 1] {
                let h = (s.half - 0.35).max(0.4);
                for u in [h, 0.0, -h] {
                    let mut p = roads::surface(s, u, r.race);
                    p[1] = ix.near(p[0], p[2]).iter().filter(|n| n.out < 0.0 && (n.y - p[1]).abs() < 1.5).map(|n| n.y).fold(p[1], f32::min) - BELOW;
                    b.vert(p, [0.0, 1.0, 0.0], [0.0, 0.0]);
                }
            }
            for j in 0..w.len() as u32 {
                for i in 0..2u32 {
                    let (a, c) = (j * 3 + i, (j + 1) * 3 + i);
                    b.tri(a, c, c + 1);
                    b.tri(a, c + 1, a + 1);
                }
            }
            out.push((format!("under_{}_{part}", crate::track::materials::safe(&r.id)), surface_of(r), b));
        }
    }
    out
}

/// One line of the raster: what lies under each point.
fn holes(g: &Ground, wall: usize, w: usize, pts: &[(V3, f32)]) -> Vec<(V3, Option<f32>)> {
    // rows of `w` points; (height, stands on something cars cannot reach)
    // (NaN: not to be looked at)
    let y: Vec<Option<(f32, bool)>> = pts.iter().map(|(p, from)| if p[0].is_nan() { None } else { g.below(p[0], *from, p[2]).map(|h| (h.y, h.surface == wall)) }).collect();
    let mut bad = Vec::new();
    for (k, (p, _)) in pts.iter().enumerate() {
        if p[0].is_nan() {
            continue;
        }
        let (i, j) = (k % w, k / w);
        let mut top = f32::NEG_INFINITY;
        for b in j.saturating_sub(WHEEL)..=(j + WHEEL).min(pts.len() / w - 1) {
            for a in i.saturating_sub(WHEEL)..=(i + WHEEL).min(w - 1) {
                // (a wheel is round)
                if a.abs_diff(i).pow(2) + b.abs_diff(j).pow(2) > WHEEL * WHEEL {
                    continue;
                }
                if let Some((h, false)) = y[b * w + a] {
                    top = top.max(h);
                }
            }
        }
        // (nothing near: outside the map)
        if top.is_finite() && y[k].map_or(true, |h| h.0 < top - DROP) {
            bad.push(([p[0], top, p[2]], y[k].map(|h| top - h.0)));
        }
    }
    bad
}

/// Holes and ledges in the ground cars drive on: where, one per spot, and
/// how far down it goes (None = no ground at all).
/// `g` holds all collision, the hidden ground included.
pub fn find(p: &Project, land: &Land, g: &Ground) -> Vec<(V3, Option<f32>)> {
    let ix = land.roads;
    let wall = surface_index(super::props::WALL) as usize;
    let mut jobs: Vec<(usize, f32, f32)> = Vec::new();
    for (ri, r) in ix.roads.roads.iter().enumerate() {
        let mut s = 0.0;
        while s < r.length {
            jobs.push((ri, s, (s + 20.0).min(r.length)));
            s += 20.0;
        }
    }
    let mut bad: Vec<(V3, Option<f32>)> = jobs.par_iter().flat_map_iter(|&(ri, a, e)| {
        let r = &ix.roads.roads[ri];
        let wide = r.at(a).half.max(r.at(e).half) + BESIDE;
        let w = (2.0 * wide / STEP) as usize + 1;
        let n = ((e - a) / STEP) as usize + 2;
        let mut pts = Vec::with_capacity(w * n);
        for j in 0..n {
            let st = r.at(a + j as f32 * STEP);
            // (the ground's height, of which only the start of the drop
            // depends, every fifth point)
            let mut far = [0.0f32; 2];
            for i in 0..w {
                // (off the lines the meshes are built on)
                let u = -wide + i as f32 * STEP + 0.0137 * (j % 7) as f32;
                let q = roads::surface(&st, u.clamp(-st.half, st.half), r.race);
                let q = v::mad(q, st.left, u - u.clamp(-st.half, st.half));
                if i % 5 == 0 {
                    let at = |i: usize| { let u = -wide + i as f32 * STEP; let q = v::mad(roads::surface(&st, u.clamp(-st.half, st.half), r.race), st.left, u - u.clamp(-st.half, st.half)); land.height(q[0], q[2]) };
                    far = [if i == 0 { at(0) } else { far[1] }, at(i + 5)];
                }
                // under a hill there is nothing beside the walls, and nobody
                // drives on top of them
                if u.abs() > st.half + super::tunnel::WALK - 0.1 && land.in_bore(ri, (a + j as f32 * STEP + 0.8).min(r.length)).or(land.in_bore(ri, a + j as f32 * STEP - 0.8)).is_some() {
                    pts.push(([f32::NAN; 3], 0.0));
                    continue;
                }
                let up = if u.abs() <= st.half + super::tunnel::WALK && land.in_bore(ri, st.s).is_some() || u.abs() <= st.half { q[1] } else { q[1].max((v::lerp(far[0], far[1], (i % 5) as f32 / 5.0) + 0.3).min(q[1] + 8.0)) };
                pts.push((q, up + 0.9));
            }
        }
        holes(g, wall, w, &pts)
    }).collect();
    let spots: Vec<V3> = p.objects.iter().filter(|o| matches!(o.kind.as_str(), "freeroam_place" | "pit_spot" | "grid_spot" | "hotlap_start")).flat_map(|o| o.spots()).map(|s| s.0).collect();
    bad.par_extend(spots.par_iter().flat_map_iter(|c| {
        let w = (18.0 / STEP) as usize;
        let pts: Vec<(V3, f32)> = (0..w * w).map(|k| {
            let (x, z) = (c[0] - 9.0 + (k % w) as f32 * STEP, c[2] - 9.0 + (k / w) as f32 * STEP + 0.0137 * (k % 7) as f32);
            let y = land.height(x, z);
            ([x, y, z], y.max(if (y - c[1]).abs() < 3.0 { c[1] } else { y }) + 0.9)
        }).collect();
        holes(g, wall, w, &pts)
    }));
    let mut one: Vec<(V3, Option<f32>)> = Vec::new();
    for q in bad {
        if one.len() < 200 && one.iter().all(|o| v::flat(o.0, q.0) > 3.0) {
            one.push(q);
        }
    }
    one
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::build;
    use crate::map::templates;

    /// Every template: no hole beside, under or between its roads.
    #[test]
    fn no_template_has_a_hole() {
        for (t, name, _) in templates::LIST {
            let d = std::env::temp_dir().join(format!("aceconv_map_gaps_{t}"));
            let _ = std::fs::remove_dir_all(&d);
            templates::new(&d, name, t, None).unwrap();
            let p = Project::read(&d).unwrap();
            let h = build::holes_of(p).unwrap();
            let _ = std::fs::remove_dir_all(&d);
            assert!(h.is_empty(), "{t}: {} holes, first at {:?}", h.len(), &h[..h.len().min(5)]);
        }
    }

    #[test]
    fn a_missing_piece_is_found() {
        use crate::map::project::{Ground as Painted, Node, Road};
        use crate::track::ground::Tri;
        let p = Project { roads: vec![Road { id: "r".into(), nodes: [-60.0f32, 60.0].iter().map(|z| Node { pos: [0.0, 0.5, *z], width: 7.0, ..Default::default() }).collect(), ..Default::default() }], ..Default::default() };
        let rs = roads::build(&p);
        let ix = Index::new(&rs, 75.0);
        let land = Land::new(Painted::flat(300.0, 8.0, 0.0), &ix);
        let quad = |x0: f32, z0: f32, x1: f32, z1: f32| [Tri { v: [[x0, 0.5, z0], [x0, 0.5, z1], [x1, 0.5, z1]], surface: 0 }, Tri { v: [[x0, 0.5, z0], [x1, 0.5, z1], [x1, 0.5, z0]], surface: 0 }];
        let mut t: Vec<Tri> = quad(-40.0, -90.0, 40.0, 10.0).into();
        t.extend(quad(-40.0, 10.5, 40.0, 90.0));
        let g = Ground::from_triangles(t.clone(), vec![true]);
        assert!(!find(&p, &land, &g).is_empty());
        t.extend(quad(-40.0, 9.0, 40.0, 11.0));
        assert!(find(&p, &land, &Ground::from_triangles(t, vec![true])).is_empty());
    }

    /// A road on a bridge over another one in a cutting-free plain: the lower
    /// road and the ground beside it stay as they are, and nothing opens.
    #[test]
    fn a_bridge_leaves_the_road_below_alone() {
        use crate::map::project::{Ground as Painted, Node, Road};
        let road = |id: &str, l: &[(V3, bool)]| {
            let nodes = l.iter().map(|(q, b)| { let mut n = Node { pos: *q, width: 7.0, ..Default::default() }; if *b { n.extra.insert("bridge".into(), true.into()); } n }).collect();
            Road { id: id.into(), nodes, markings: "two_lane".into(), ..Default::default() }
        };
        for skew in [0.0f32, 25.0] {
            let low = road("low", &[([-150.0, 0.1, -skew], false), ([0.0, 0.1, 0.0], false), ([150.0, 0.1, skew], false)]);
            let high = road("high", &[([0.0, 0.1, -160.0], false), ([0.0, 6.2, -34.0], true), ([0.0, 6.6, 0.0], true), ([0.0, 6.2, 34.0], true), ([0.0, 0.1, 160.0], false)]);
            let alone = Project { roads: vec![low.clone()], ..Default::default() };
            let p = Project { roads: vec![low, high], ..Default::default() };
            let (ra, rb) = (roads::build(&alone), roads::build(&p));
            assert_eq!(rb.roads[1].bridges.len(), 1);
            assert!(rb.joints.is_empty());
            let (ia, ib) = (Index::new(&ra, 75.0), Index::new(&rb, 75.0));
            let (la, lb) = (Land::new(Painted::flat(400.0, 4.0, 0.0), &ia), Land::new(Painted::flat(400.0, 4.0, 0.0), &ib));
            // on the lower road and three metres beside it nothing has moved
            for k in 0..60 {
                let st = rb.roads[0].at(110.0 + k as f32 * 1.5);
                for u in [-6.5f32, -4.0, 0.0, 4.0, 6.5] {
                    let q = v::mad(st.pos, st.left, u);
                    let d = lb.height(q[0], q[2]) - la.height(q[0], q[2]);
                    assert!(d.abs() < 0.06, "skew {skew}, {q:?}: {d}");
                }
            }
            let h = build::holes_in(&p, &lb, &ib);
            assert!(h.is_empty(), "skew {skew}: {:?}", &h[..h.len().min(5)]);
            // a slab with an underside, walls and pillars
            let parts = crate::map::roadmesh::build(&rb, &lb);
            let deck = parts.iter().filter(|p| p.name.starts_with("deck_high")).flat_map(|p| p.buf.idx.chunks_exact(3).map(|t| t.iter().map(|i| p.buf.pos[*i as usize]).collect::<Vec<_>>())).collect::<Vec<_>>();
            assert!(deck.iter().any(|t| v::cross(v::sub(t[1], t[0]), v::sub(t[2], t[0]))[1] < -0.1) && parts.iter().any(|p| p.name.starts_with("pillars_high")));
        }
    }

    /// A road through a hill: the hill stays, the tunnel is open all along,
    /// and nothing under or beside the road is missing.
    #[test]
    fn a_tunnel_goes_through_the_hill() {
        use crate::map::project::{Ground as Painted, Node, Road};
        use crate::map::{roadmesh, terrain, tunnel};
        for skew in [0.0f32, 60.0] {
            let nodes = [(-260.0f32, false), (-120.0, true), (0.0, true), (120.0, true), (260.0, false)].iter().map(|(z, t)| { let mut n = Node { pos: [skew * z / 120.0 + skew * 0.4 * (z / 90.0).cos(), 0.4, *z], width: 8.0, ..Default::default() }; if *t { n.extra.insert("tunnel".into(), true.into()); } n }).collect();
            let p = Project { roads: vec![Road { id: "r".into(), nodes, markings: "two_lane".into(), ..Default::default() }], ..Default::default() };
            let rs = roads::build(&p);
            let ix = Index::new(&rs, 75.0);
            let mut painted = Painted::flat(640.0, 8.0, 0.0);
            for j in 0..painted.nz {
                for i in 0..painted.nx {
                    let z = painted.z0 + j as f32 * painted.cell;
                    painted.h[j * painted.nx + i] = 30.0 * (1.0 - v::smooth(20.0, 115.0, z.abs()));
                }
            }
            let land = Land::new(painted, &ix);
            assert_eq!(land.bores[0].len(), 1, "{:?}", land.bores);
            let (a, b) = land.bores[0][0];
            assert!(b - a > 90.0 && b - a < 230.0, "{a} {b}");
            assert!((land.height(0.0, 0.0) - 30.0).abs() < 0.2);
            let (ground, parts, t) = (terrain::mesh(&land), roadmesh::build(&rs, &land), tunnel::build(&rs, &land));
            let mut tris = build::drive_on(ground.iter().map(|c| (&c.buf, c.surface)).chain(parts.iter().filter_map(|c| c.surface.map(|s| (&c.buf, s)))));
            let hill = Ground::from_triangles(tris.clone(), vec![true; 32]);
            tris.extend(build::drive_on(t.iter().flat_map(|t| [(&t.lining, "WALL"), (&t.walls, "WALL")])));
            let all = Ground::from_triangles(tris.clone(), vec![true; 32]);
            let r = &rs.roads[0];
            // free to the roof, and a roof over it: no ground hangs in it
            let mut s = a - 12.0;
            while s < b + 12.0 {
                let st = r.at(s);
                for u in [-3.8f32, -2.0, 0.0, 2.0, 3.8] {
                    let q = v::mad(st.pos, st.left, u);
                    let l: Vec<f32> = hill.hits(q[0], q[2]).iter().map(|h| h.y - q[1]).collect();
                    assert!(l.iter().all(|y| *y < 0.3 || *y > 6.0), "skew {skew} at {s} {u}: ground at {l:?}");
                    let l: Vec<f32> = all.hits(q[0], q[2]).iter().map(|h| h.y - q[1]).collect();
                    assert!(l.iter().any(|y| y.abs() < 0.1), "{s} {u}: no road");
                    assert!(l.iter().all(|y| *y < 0.3 || *y > 3.9), "skew {skew} at {s} {u}: {l:?}");
                    if s > a + 0.5 && s < b - 0.5 {
                        assert!(l.iter().any(|y| *y > 3.9 && *y < 6.6), "skew {skew} at {s} {u}: no roof, {l:?}");
                    }
                }
                s += 0.7;
            }
            // over the mouths one stands on something
            for (_, s, dir, _) in &land.mouths {
                for d in 0..30 {
                    let st = r.at(s + dir * d as f32 * 0.3);
                    for u in [-6.0f32, -3.0, 0.0, 3.0, 6.0] {
                        let q = v::mad(st.pos, st.left, u);
                        assert!(all.hits(q[0], q[2]).iter().any(|h| h.y > q[1] + 6.2), "skew {skew}, mouth at {s}, {d} {u}: open from above");
                    }
                }
            }
            tris.extend(build::drive_on(under(&ix).iter().map(|u| (&u.2, u.1))));
            let h = find(&p, &land, &Ground::from_triangles(tris, vec![true; 32]));
            assert!(h.is_empty(), "skew {skew}: {:?}", &h[..h.len().min(6)]);
        }
    }

    /// A race track whose start straight goes through a steep hill: the pit
    /// lane the builder lays by itself keeps away from the tunnel. (It cut
    /// the hill away beside the tube: 25 cliffs, and no ground at all in one
    /// place at the mouth.)
    #[test]
    fn no_pit_lane_is_laid_beside_a_tunnel() {
        use crate::map::project::{Ground as Painted, Node, Road};
        let d = std::env::temp_dir().join("aceconv_map_gaps_pits");
        // (the second one goes on straight for 600 m behind the hill)
        let short: &[(f32, f32)] = &[(-300.0, -120.0), (-90.0, 0.0), (90.0, 10.0), (300.0, -60.0), (320.0, -220.0), (0.0, -300.0), (-280.0, -240.0)];
        let long: &[(f32, f32)] = &[(-300.0, -120.0), (-90.0, 5.0), (90.0, 10.0), (390.0, 12.0), (700.0, 12.0), (770.0, -160.0), (520.0, -330.0), (260.0, -190.0), (0.0, -330.0), (-280.0, -260.0)];
        for (track, lane) in [(short, false), (long, true)] {
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let mut g = Painted::flat(1800.0, 8.0, 0.0);
            for j in 0..g.nz {
                for i in 0..g.nx {
                    let (x, z) = (g.x0 + i as f32 * g.cell, g.z0 + j as f32 * g.cell);
                    g.h[j * g.nx + i] = [0.0f32, 50.0].iter().map(|c| 20.0 * v::smooth(60.0, 0.0, x.hypot(z - c))).sum();
                }
            }
            std::fs::write(d.join("terrain.f32"), g.h.iter().flat_map(|h| h.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
            std::fs::write(d.join("terrain.u8"), vec![0u8; g.nx * g.nz]).unwrap();
            let nodes = track.iter().enumerate().map(|(i, (x, z))| {
                let mut n = Node { pos: [*x, 0.1, *z], width: 12.0, ..Default::default() };
                if i == 1 || i == 2 { n.extra.insert("tunnel".into(), true.into()); }
                n
            }).collect();
            let mut p = Project { roads: vec![Road { id: "r1".into(), preset: "race".into(), markings: "race".into(), closed: true, nodes, ..Default::default() }], dir: d.clone(), ..Default::default() };
            p.layout.racing_line = Some("r1".into());
            p.layout.closed = true;
            p.terrain = Some(crate::map::project::TerrainDef { nx: g.nx, nz: g.nz, cell: g.cell, x0: g.x0, z0: g.z0, ..Default::default() });
            let mut q = p.clone();
            let said = crate::map::auto::pits(&mut q).unwrap();
            let r = q.roads.iter().find(|r| r.preset == "pit_lane");
            assert_eq!(r.is_some(), lane, "{said}");
            assert!(r.map_or(true, |r| r.nodes.iter().all(|n| n.pos[0] > 105.0)), "{said}");
            let h = build::holes_of(p).unwrap();
            assert!(h.is_empty(), "{} holes, first at {:?}", h.len(), &h[..h.len().min(5)]);
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
