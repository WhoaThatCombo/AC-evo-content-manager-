//! The scenery of the track a map is based on, moved, copied and taken away.
//! The same rules as the editor's (evoview src/edit/scenery.rs), which shows
//! what comes out:
//!
//! - `removed`: "<mesh> @ x y z" leaves out the instance (or the mesh of its
//!   own) of that mesh which stands there.
//! - a `scenery` object is one of them somewhere else: `mesh`, `was` (where it
//!   stands on the base), `pivot` (the point it is held by), `yaw0` (how the
//!   object was turned then) and its `pos`, `yaw`, `scale` now. It keeps what
//!   the scene says about it: its collider, its distances.
//! - a `clear_area` leaves out what stands in its outline: `plants`, `things`,
//!   `people`; `walls` opens the invisible walls there.
//!
//! Positions are the world's: a set's instances are relative to its entity,
//! an entity in a container to the container's place.

use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};

use super::change::{kinds_of, place_of, Scene};
use super::project::{Object, Project};
use super::v::{self, V3};
use crate::io::pb::{self, Msg, Val};
use crate::track::scene::{euler_of, transform};

/// Two of one mesh nearer than this are the same one.
const SAME: f32 = 0.16;

/// A place, turn and size: x' = m x + t.
#[derive(Clone, Copy, Debug)]
pub struct Xf {
    /// columns
    m: [V3; 3],
    t: V3,
}

impl Xf {
    pub const ONE: Xf = Xf { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3] };

    /// Of a scene: R = Rz Ry Rx on columns, sizes first.
    pub fn new(t: V3, e: V3, s: V3) -> Xf {
        let (sx, cx) = e[0].to_radians().sin_cos();
        let (sy, cy) = e[1].to_radians().sin_cos();
        let (sz, cz) = e[2].to_radians().sin_cos();
        let r = [[cz * cy, sz * cy, -sy], [cz * sy * sx - sz * cx, sz * sy * sx + cz * cx, cy * sx], [cz * sy * cx + sz * sx, sz * sy * cx - cz * sx, cy * cx]];
        Xf { m: [0, 1, 2].map(|k| v::mul(r[k], s[k])), t }
    }
    fn turn(&self, p: V3) -> V3 {
        v::mad(v::mad(v::mul(self.m[0], p[0]), self.m[1], p[1]), self.m[2], p[2])
    }
    pub fn at(&self, p: V3) -> V3 {
        v::add(self.turn(p), self.t)
    }
    pub fn then(&self, o: &Xf) -> Xf {
        Xf { m: [0, 1, 2].map(|k| self.turn(o.m[k])), t: self.at(o.t) }
    }
    pub fn back(&self) -> Xf {
        let c = [v::cross(self.m[1], self.m[2]), v::cross(self.m[2], self.m[0]), v::cross(self.m[0], self.m[1])];
        let d = v::dot(self.m[0], c[0]);
        let d = if d.abs() < 1e-12 { 1.0 } else { d };
        let m = [0, 1, 2].map(|k| [c[0][k] / d, c[1][k] / d, c[2][k] / d]);
        let mut x = Xf { m, t: [0.0; 3] };
        x.t = v::mul(x.turn(self.t), -1.0);
        x
    }
    /// Place, turn and size as a scene has them.
    pub fn parts(&self) -> (V3, V3, V3) {
        let mut s = self.m.map(v::len);
        // (a mirrored one: across)
        if v::dot(self.m[0], v::cross(self.m[1], self.m[2])) < 0.0 {
            s[0] = -s[0];
        }
        (self.t, euler_of(v::norm(self.m[2]), v::norm(self.m[1])), s)
    }
}

fn vec3(m: Option<Msg>, d: f32) -> V3 {
    m.map_or([d; 3], |p| [1, 2, 3].map(|k| p.f32(k).unwrap_or(0.0)))
}

/// Where the main scene puts each container (by its file in the track's
/// folder). Most of the game's tracks have some that lie and look elsewhere:
/// imola's pit places are written from the middle of its pit lane. One put
/// in several places is left out.
pub(super) fn places(main: &Scene) -> BTreeMap<String, Xf> {
    let mut out: BTreeMap<String, Xf> = BTreeMap::new();
    let mut twice = BTreeSet::new();
    for e in main.entities() {
        if let Some(c) = e.sub(50).and_then(|a| a.sub(121)).and_then(|c| c.str(1)) {
            let k = format!("containers\\{}", c.to_lowercase().rsplit('\\').next().unwrap_or(""));
            if out.insert(k.clone(), xf_of(&e)).is_some() {
                twice.insert(k);
            }
        }
    }
    out.retain(|k, _| !twice.contains(k));
    out
}

/// An entity written for the world, put into a container that lies elsewhere.
pub fn into_container(e: &mut Msg, within: &Xf) {
    let (t, r, s) = within.back().then(&xf_of(e)).parts();
    e.set(4, Val::Msg(transform(t, r, s)));
}

pub fn xf_of(e: &Msg) -> Xf {
    let t = e.sub(4).unwrap_or_default();
    Xf::new(place_of(e), vec3(t.sub(2), 0.0), t.sub(3).map_or([1.0; 3], |s| vec3(Some(s), 1.0)))
}

fn f3s(b: Option<&[u8]>) -> Vec<V3> {
    b.unwrap_or(&[]).chunks_exact(12).map(|c| [0, 1, 2].map(|k| f32::from_le_bytes([c[k * 4], c[k * 4 + 1], c[k * 4 + 2], c[k * 4 + 3]]))).collect()
}

fn raw(l: &[V3]) -> Val {
    Val::Bytes(l.iter().flatten().flat_map(|x| x.to_le_bytes()).collect())
}

/// "<mesh> @ x y z"
fn unkey(s: &str) -> Option<(String, V3)> {
    let (p, at) = s.split_once(" @ ")?;
    let l: Vec<f32> = at.split(' ').filter_map(|x| x.parse().ok()).collect();
    (l.len() == 3).then(|| (base_name(p), [l[0], l[1], l[2]]))
}

fn base_name(p: &str) -> String {
    let n = p.rsplit(['/', '\\']).next().unwrap_or(p).to_lowercase();
    n.strip_suffix(".mesh").map(String::from).unwrap_or(n)
}

struct Area<'a> {
    o: &'a Object,
    p: Vec<V3>,
}

impl Area<'_> {
    fn on(&self, k: &str) -> bool {
        self.o.b(k).unwrap_or(true)
    }
    fn takes(&self, mesh: &str) -> bool {
        let l = mesh.to_lowercase().replace('\\', "/");
        self.on(if l.contains("/vegetation/") || l.contains("/grass/") { "plants" } else if l.contains("content/characters/") { "people" } else { "things" })
    }
    fn has(&self, x: f32, z: f32) -> bool {
        v::inside(&self.p, x, z)
    }
}

/// The box a mesh file says it has.
fn box_of(m: &Msg) -> Option<(V3, V3)> {
    let l = m.sub(5)?;
    let f = f3s(l.bytes(5));
    (!f.is_empty()).then(|| f.iter().fold(([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]), |(a, b), p| ([0, 1, 2].map(|k| a[k].min(p[k])), [0, 1, 2].map(|k| b[k].max(p[k])))))
}

fn world_box(x: &Xf, lo: V3, hi: V3) -> (V3, V3) {
    (0..8).map(|k| x.at([if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }]))
        .fold(([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]), |(a, b), p| ([0, 1, 2].map(|k| a[k].min(p[k])), [0, 1, 2].map(|k| b[k].max(p[k]))))
}

/// From where the base has a thing to where the object has it.
fn put(o: &Object) -> Xf {
    let pivot = o.v3("pivot").unwrap_or(o.pos);
    let k = o.f("scale").unwrap_or(1.0).clamp(0.05, 20.0);
    let turn = Xf::new(o.pos, [0.0, o.yaw - o.f("yaw0").unwrap_or(o.yaw), 0.0], [k; 3]);
    turn.then(&Xf { t: v::mul(pivot, -1.0), ..Xf::ONE })
}

/// The wall triangles outside the areas: a long one is cut into short ones
/// first, so that only the opening goes.
fn open_wall(p: &[V3], t: &[[u32; 3]], x: &Xf, areas: &[&Area]) -> Option<(Vec<V3>, usize)> {
    let hits = |q: &[V3; 3]| areas.iter().any(|a| {
        let b = a.p.iter().fold(([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]), |(l, h), c| ([l[0].min(c[0]), l[1].min(c[2])], [h[0].max(c[0]), h[1].max(c[2])]));
        let r = |k: usize| (q.iter().map(|c| c[k]).fold(f32::INFINITY, f32::min), q.iter().map(|c| c[k]).fold(f32::NEG_INFINITY, f32::max));
        let ((x0, x1), (z0, z1)) = (r(0), r(2));
        x0 <= b.1[0] && x1 >= b.0[0] && z0 <= b.1[1] && z1 >= b.0[1]
    });
    let (mut out, mut gone): (Vec<V3>, usize) = Default::default();
    for t in t {
        let Some(l) = (|| Some([*p.get(t[0] as usize)?, *p.get(t[1] as usize)?, *p.get(t[2] as usize)?]))() else { continue };
        let mut todo = vec![(l, 0)];
        while let Some((q, n)) = todo.pop() {
            let w = q.map(|c| x.at(c));
            if !hits(&w) {
                out.extend(q);
                continue;
            }
            let e = [0, 1, 2].map(|k| v::flat(w[k], w[(k + 1) % 3]));
            let k = (0..3).max_by(|a, b| e[*a].total_cmp(&e[*b])).unwrap();
            if e[k] > 0.5 && n < 16 {
                let (a, b, c) = (q[k], q[(k + 1) % 3], q[(k + 2) % 3]);
                let m = v::lerp3(a, b, 0.5);
                todo.push(([a, m, c], n + 1));
                todo.push(([m, b, c], n + 1));
                continue;
            }
            let m = v::mul(v::add(v::add(w[0], w[1]), w[2]), 1.0 / 3.0);
            if areas.iter().any(|a| a.has(m[0], m[2])) { gone += 1 } else { out.extend(q) }
        }
    }
    (gone > 0).then_some((out, gone))
}

/// A wall nobody sees: places, normals and indices are all it needs.
fn wall_mesh(m: &Msg, tris: &[V3]) -> Msg {
    let mut m = m.clone();
    let Some(mut l) = m.sub(5) else { return m };
    let n = tris.len();
    let mut normals = Vec::with_capacity(n);
    for t in tris.chunks_exact(3) {
        normals.extend([v::norm(v::cross(v::sub(t[1], t[0]), v::sub(t[2], t[0]))); 3]);
    }
    let (lo, hi) = tris.iter().fold(([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]), |(a, b), p| ([0, 1, 2].map(|k| a[k].min(p[k])), [0, 1, 2].map(|k| b[k].max(p[k]))));
    let had = l.bytes(5).map_or(0, |b| b.len() / 12);
    let first = |l: &Msg, f: u32| -> Option<Vec<u8>> { let b = l.bytes(f)?; let k = b.len() / had.max(1); (k > 0 && b.len() == had * k).then(|| b[..k].repeat(n)) };
    // (the other streams keep their length a vertex)
    for f in [7u32, 8, 13, 14, 15, 16] {
        if let Some(b) = first(&l, f) {
            l.set(f, Val::Bytes(b));
        }
    }
    l.set(5, raw(tris));
    l.set(6, raw(&normals));
    let mut idx = Vec::new();
    for i in 0..n as u64 {
        let mut i = i;
        while i > 127 {
            idx.push(i as u8 | 128);
            i >>= 7;
        }
        idx.push(i as u8);
    }
    l.set(11, Val::Bytes(idx));
    // one part with all of them
    let mut part = l.sub(4).unwrap_or_default();
    part.set_varint(3, n as u64);
    part.remove(2);
    l.fields.retain(|f| f.num != 4);
    let at = l.fields.iter().position(|f| f.num > 4).unwrap_or(l.fields.len());
    l.fields.insert(at, pb::Field { num: 4, val: Val::Msg(part) });
    let v3 = crate::track::scene::v3;
    for (x, a, b) in [(&mut l, 17u32, 18u32)] {
        x.set(a, Val::Msg(v3(lo)));
        x.set(b, Val::Msg(v3(hi)));
    }
    m.fields.retain(|f| f.num != 5);
    let at = m.fields.iter().position(|f| f.num > 5).unwrap_or(m.fields.len());
    m.fields.insert(at, pb::Field { num: 5, val: Val::Msg(l) });
    if m.get(6).is_some() || m.get(7).is_some() {
        m.set(6, Val::Msg(v3(lo)));
        m.set(7, Val::Msg(v3(hi)));
    }
    m
}

#[derive(Default)]
pub struct Did {
    pub taken: usize,
    pub moved: usize,
    pub opened: usize,
    /// (file in the track's folder, bytes)
    pub files: Vec<(String, Vec<u8>)>,
    pub notes: Vec<String>,
}

/// Is there anything here for `change`?
pub fn wanted(p: &Project) -> bool {
    p.removed.iter().any(|r| unkey(r).is_some()) || p.objects.iter().any(|o| o.kind == "scenery" || o.kind == "clear_area")
}

/// `scenes`: the new track's, by their file in its folder; `main`: the key of
/// the main one; `reach`: which of them the layout loads that is changed.
/// `read`: a mesh by its path. `guid`: a new entity's number.
#[allow(clippy::too_many_arguments)]
pub(super) fn change(p: &Project, id: &str, scenes: &mut BTreeMap<String, Scene>, main: &str, reach: &dyn Fn(&str) -> bool, read: &dyn Fn(&str) -> Option<Vec<u8>>, guid: &mut dyn FnMut(&str) -> u64) -> Result<Did> {
    let mut did = Did::default();
    let mut gone: Vec<(String, V3, bool)> = p.removed.iter().filter_map(|r| unkey(r)).map(|(n, at)| (n, at, false)).collect();
    let moved: Vec<(&Object, String, V3)> = p.of_kind("scenery").filter_map(|o| Some((o, base_name(o.s("mesh")?), o.v3("was")?))).collect();
    let mut done = vec![false; moved.len()];
    let areas: Vec<Area> = p.of_kind("clear_area").map(|o| Area { o, p: o.points("points") }).filter(|a| a.p.len() >= 3).collect();
    let open: Vec<&Area> = areas.iter().filter(|a| a.on("walls")).collect();
    // where the main scene puts each container
    let places = places(&scenes[main]);
    let known: BTreeSet<String> = scenes[main].entities().iter().filter_map(|e| e.sub(50).and_then(|a| a.sub(121)).and_then(|c| c.str(1))).map(|c| format!("containers\\{}", c.to_lowercase().rsplit('\\').next().unwrap_or(""))).collect();
    let mut walls: BTreeSet<String> = BTreeSet::new();
    let mut solid: BTreeSet<String> = BTreeSet::new();
    for e in scenes[main].entities() {
        let a = e.sub(50).unwrap_or_default();
        for s in a.sub(109).map(|d| d.subs(1)).unwrap_or_default() {
            let (n, k) = (s.str(1).unwrap_or_default().to_lowercase(), s.varint(2).unwrap_or(1));
            if k == 2 { walls.insert(n); } else if k > 2 { solid.insert(n); }
        }
    }
    let mut boxes: BTreeMap<String, Option<(V3, V3)>> = BTreeMap::new();
    let mut size = |mesh: &str| -> Option<(V3, V3)> { *boxes.entry(mesh.to_lowercase()).or_insert_with(|| read(mesh).and_then(|b| Msg::parse(&b).ok()).and_then(|m| box_of(&m))) };
    // (one that stands in several places is each of them at once: left alone)
    let keys: Vec<String> = scenes.keys().filter(|k| reach(k) && (places.contains_key(*k) || !known.contains(*k))).cloned().collect();
    for k in keys {
        let within = places.get(&k).copied().unwrap_or(Xf::ONE);
        let scene = scenes.get_mut(&k).unwrap();
        let mut fresh: Vec<Msg> = Vec::new();
        let mut out: Vec<pb::Field> = Vec::with_capacity(scene.m.fields.len());
        let mut dirty = false;
        for f in std::mem::take(&mut scene.m.fields) {
            let e = match &f.val { Val::Bytes(b) if f.num == 2 => Msg::parse(b).ok(), Val::Msg(m) if f.num == 2 => Some(m.clone()), _ => None };
            let Some(mut e) = e else { out.push(f); continue };
            let act = e.sub(50).unwrap_or_default();
            let node = within.then(&xf_of(&e));
            // ---- many of one mesh
            if let Some(d) = act.sub(105) {
                let mesh = d.str(1).unwrap_or_default();
                let name = base_name(&mesh);
                let set = d.sub(7).unwrap_or_default();
                let (ps, rs, ss) = (f3s(set.bytes(2)), f3s(set.bytes(3)), f3s(set.bytes(4)));
                let by_area: Vec<&Area> = areas.iter().filter(|a| a.takes(&mesh)).collect();
                let named = gone.iter().any(|g| g.0 == name) || moved.iter().any(|m| m.1 == name);
                if ps.is_empty() || (by_area.is_empty() && !named) {
                    out.push(f);
                    continue;
                }
                let own = |i: usize| Xf::new(ps[i], rs.get(i).copied().unwrap_or([0.0; 3]), ss.get(i).copied().filter(|s| *s != [0.0; 3]).unwrap_or([1.0; 3]));
                let mut keep = vec![true; ps.len()];
                for i in 0..ps.len() {
                    let w = node.at(ps[i]);
                    if named {
                        for (n, m) in moved.iter().enumerate().filter(|(_, m)| m.1 == name && v::dist(m.2, w) < SAME) {
                            if done[n] {
                                continue;
                            }
                            // the same set with only this one in it, where it is now
                            let mut one = e.clone();
                            let (t, r, s) = within.back().then(&put(m.0)).then(&node.then(&own(i))).parts();
                            let a = one.msg_mut(50)?.msg_mut(105)?;
                            let mut set = set.clone();
                            for (f, x) in [(2u32, t), (3, r), (4, s)] {
                                set.set(f, raw(&[x]));
                            }
                            a.set(7, Val::Msg(set));
                            // (a list worked out before belongs to the whole set)
                            a.remove(9);
                            place(&mut one, [0.0; 3], [0.0; 3], [1.0; 3], within.then(&Xf::new(t, r, s)), size(&mesh), &mut *guid, &m.0.id);
                            fresh.push(one);
                            done[n] = true;
                            did.moved += 1;
                        }
                        for g in gone.iter_mut().filter(|g| g.0 == name && v::dist(g.1, w) < SAME) {
                            (keep[i], g.2) = (false, true);
                        }
                    }
                    if by_area.iter().any(|a| a.has(w[0], w[2])) {
                        keep[i] = false;
                    }
                }
                let n = keep.iter().filter(|k| !**k).count();
                if n == 0 {
                    out.push(f);
                    continue;
                }
                did.taken += n;
                dirty = true;
                if n == ps.len() {
                    continue;
                }
                let some = |l: &[V3]| -> Vec<V3> { l.iter().zip(&keep).filter(|x| *x.1).map(|x| *x.0).collect() };
                let a = e.msg_mut(50)?.msg_mut(105)?;
                let mut set = set.clone();
                set.set(2, raw(&some(&ps)));
                for (f, l) in [(3u32, &rs), (4, &ss)] {
                    if l.len() == ps.len() {
                        set.set(f, raw(&some(l)));
                    }
                }
                a.set(7, Val::Msg(set));
                a.remove(9);
                out.push(pb::Field { num: 2, val: Val::Msg(e) });
                continue;
            }
            // ---- a mesh of its own
            if let Some(d) = act.sub(100) {
                let (mesh, surf) = (d.str(1).unwrap_or_default(), d.str(2).unwrap_or_default().to_lowercase());
                let name = base_name(&mesh);
                let unseen = d.varint(3) == Some(1);
                if walls.contains(&surf) && unseen {
                    // what cars run into, seen or not: opened where an area says
                    if !open.is_empty() {
                        let m = read(&mesh).and_then(|b| Msg::parse(&b).ok());
                        if let Some((m, l)) = m.and_then(|m| { let l = m.sub(5)?; Some((m, l)) }) {
                            let i: Vec<[u32; 3]> = l.bytes(11).map(pb::varints).unwrap_or_default().chunks_exact(3).map(|t| [t[0] as u32, t[1] as u32, t[2] as u32]).collect();
                            if let Some((t, n)) = open_wall(&f3s(l.bytes(5)), &i, &node, &open) {
                                did.opened += n;
                                dirty = true;
                                if t.is_empty() {
                                    continue;
                                }
                                let rel = format!("static_mesh\\physics\\open_{}_{}.mesh", crate::ids::slug(&name), did.files.len() + 1);
                                did.files.push((rel.clone(), wall_mesh(&m, &t).encode()));
                                e.msg_mut(50)?.msg_mut(100)?.set_str(1, &format!("content\\tracks\\{id}\\{rel}"));
                                out.push(pb::Field { num: 2, val: Val::Msg(e) });
                                continue;
                            }
                        }
                    }
                    out.push(f);
                    continue;
                }
                let at = node.t;
                let mut stays = true;
                for (n, m) in moved.iter().enumerate().filter(|(_, m)| m.1 == name && v::dist(m.2, at) < SAME) {
                    if done[n] {
                        continue;
                    }
                    let w = put(m.0).then(&node);
                    let (t, r, s) = within.back().then(&w).parts();
                    let mut one = e.clone();
                    place(&mut one, t, r, s, w, size(&mesh), &mut *guid, &m.0.id);
                    fresh.push(one);
                    done[n] = true;
                    did.moved += 1;
                }
                for g in gone.iter_mut().filter(|g| g.0 == name && v::dist(g.1, at) < SAME) {
                    (stays, g.2) = (false, true);
                }
                let by_area: Vec<&Area> = if stays { areas.iter().filter(|a| a.takes(&mesh)).collect() } else { Vec::new() };
                let drivable = !surf.is_empty() && !walls.contains(&surf) && !solid.contains(&surf);
                if !by_area.is_empty() && !drivable && !unseen {
                    // (a box far from every area needs no mesh read)
                    let near = e.sub(13).and_then(|b| Some((b.sub(1)?, b.sub(2)?))).map_or(true, |(a, b)| {
                        let (a, b) = (within.at([a.f32(1).unwrap_or(0.0), 0.0, a.f32(2).unwrap_or(0.0)]), within.at([b.f32(1).unwrap_or(0.0), 0.0, b.f32(2).unwrap_or(0.0)]));
                        by_area.iter().any(|q| q.p.iter().any(|c| c[0] >= a[0].min(b[0]) - 50.0 && c[0] <= a[0].max(b[0]) + 50.0 && c[2] >= a[2].min(b[2]) - 50.0 && c[2] <= a[2].max(b[2]) + 50.0)) || a == b
                    });
                    if let Some((lo, hi)) = near.then(|| size(&mesh)).flatten() {
                        let flat = hi[1] - lo[1] < 0.4;
                        let (lo, hi) = world_box(&node, lo, hi);
                        if !flat && by_area.iter().any(|a| [(lo[0], lo[2]), (hi[0], lo[2]), (hi[0], hi[2]), (lo[0], hi[2])].iter().all(|c| a.has(c.0, c.1))) {
                            stays = false;
                        }
                    }
                }
                if stays {
                    out.push(f);
                } else {
                    did.taken += 1;
                    dirty = true;
                }
                continue;
            }
            // ---- lamps and marshals in an area
            let kind = kinds_of(&e).first().cloned().unwrap_or_default();
            let sort = match kind.as_str() { "Light" => "things", "Marshal" => "people", _ => "" };
            if !sort.is_empty() && areas.iter().any(|a| a.on(sort) && a.has(node.t[0], node.t[2])) {
                did.taken += 1;
                dirty = true;
                continue;
            }
            out.push(f);
        }
        scene.m.fields = out;
        scene.dirty |= dirty;
        for e in fresh {
            let k = kinds_of(&e);
            scene.push(e, &k);
        }
    }
    let lost = gone.iter().filter(|g| !g.2).count() + done.iter().filter(|d| !**d).count();
    if lost > 0 {
        did.notes.push(format!("{lost} thing(s) of the track you moved or took away are not where they were: the game's track has changed since, look at them in the editor"));
    }
    Ok(did)
}

/// A copied entity's place, box, name and number.
#[allow(clippy::too_many_arguments)]
fn place(e: &mut Msg, t: V3, r: V3, s: V3, world: Xf, size: Option<(V3, V3)>, guid: &mut dyn FnMut(&str) -> u64, id: &str) {
    e.set(4, Val::Msg(transform(t, r, s)));
    let name = format!("scenery_{id}");
    e.set_str(1, &name);
    e.set(12, Val::F64(guid(&name).to_le_bytes()));
    if let (Some(mut b), Some((lo, hi))) = (e.sub(13), size) {
        let (lo, hi) = world_box(&world, lo, hi);
        b.set(1, Val::Msg(crate::track::scene::v2([lo[0], lo[2]])));
        b.set(2, Val::Msg(crate::track::scene::v2([hi[0], hi[2]])));
        e.set(13, Val::Msg(b));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_go_there_and_back() {
        let a = Xf::new([3.0, 1.0, -7.0], [10.0, 140.0, -30.0], [1.0, 2.0, 0.5]);
        let (t, r, s) = a.parts();
        let b = Xf::new(t, r, s);
        for p in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [4.0, -2.0, 9.0]] {
            assert!(v::dist(a.at(p), b.at(p)) < 1e-3, "{:?} {:?}", a.at(p), b.at(p));
            assert!(v::dist(a.back().at(a.at(p)), p) < 1e-3);
        }
    }

    #[test]
    fn a_wall_is_opened_where_the_area_is() {
        let o: Object = serde_json::from_str(r#"{"id":"c","kind":"clear_area","pos":[0,0,0],"yaw":0,"points":[[-5,0,-5],[5,0,-5],[5,0,5],[-5,0,5]]}"#).unwrap();
        let a = Area { p: o.points("points"), o: &o };
        assert_eq!(a.p.len(), 4);
        // 200 m long, 1 m high, two triangles
        let p = [[-100.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0, 1.0, 0.0], [-100.0, 1.0, 0.0]];
        let (t, n) = open_wall(&p, &[[0, 1, 2], [0, 2, 3]], &Xf::ONE, &[&a]).unwrap();
        assert!(n > 10 && t.len() % 3 == 0);
        let len: f32 = t.chunks_exact(3).map(|t| v::len(v::cross(v::sub(t[1], t[0]), v::sub(t[2], t[0]))) * 0.5).sum();
        assert!((len - 190.0).abs() < 1.5, "{len}");
        assert!(t.chunks_exact(3).all(|t| { let x = (t[0][0] + t[1][0] + t[2][0]) / 3.0; x.abs() > 4.9 }));
        assert!(open_wall(&p, &[[0, 1, 2]], &Xf { t: [0.0, 0.0, 50.0], ..Xf::ONE }, &[&a]).is_none());
    }
}
