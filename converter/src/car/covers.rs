//! Glass over a lamp is a lens, whatever AC1 calls it.
//!
//! A converted car has one window section, the stock privacy tint, and one
//! for the clear lenses of its lamps. The names decide which one a glass
//! goes to (`materials::kind_of`), and many cars have one glass for both:
//! lotus_exige_240's `CAR_glass` covers its oval lamps and fog lamps,
//! ks_corvette_c7_stingray's `EXT_Glass` on `GEO_Chassis_SUB7` its headlamps.
//! Under window glass a lamp is a grey sheet in the game.
//!
//! So, before any stage reads the model: every connected piece of exterior
//! glass is looked through (rays from its triangles into the car). What
//! shows a lamp over more than half of its area gets a copy of its material
//! marked as a lens (`materials::LENS_PROP`), in a mesh of its own when the
//! rest of the mesh stays window.

use crate::ac1::kn5::{Kn5, Mesh, Node, NodeKind, Prop};
use crate::car::frame;
use crate::car::geometry::{self, Inst, Under};
use crate::car::materials::{self, Hints, Kind};
use crate::det::HashMap;

/// How deep a lamp lies behind its glass (m).
const DEPTH: f64 = 0.35;
/// The triangles of a piece that are looked through.
const RAYS: usize = 48;
/// A lens this close under the housing's edge still sees the housing.
const START: f64 = 0.004;

type V3 = [f64; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Where the ray `o + t d` meets the triangle, from either side.
fn hit(o: V3, d: V3, t: &[V3; 3]) -> Option<f64> {
    let (a, b) = (sub(t[1], t[0]), sub(t[2], t[0]));
    let p = cross(d, b);
    let det = dot(a, p);
    if det.abs() < 1e-14 {
        return None;
    }
    let s = sub(o, t[0]);
    let u = dot(s, p) / det;
    let q = cross(s, a);
    let v = dot(d, q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0).then(|| dot(b, q) / det).filter(|t| *t >= 0.0)
}

/// The triangles of an instance in the car's space.
fn triangles(i: &Inst) -> Vec<[V3; 3]> {
    let p: Vec<V3> = (0..i.mesh.vertex_count).map(|v| {
        let q = i.mesh.position(v);
        frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64])
    }).collect();
    (0..i.mesh.index_count() / 3).map(|t| [0, 1, 2].map(|j| p[i.mesh.index(t * 3 + j) as usize])).collect()
}

/// The connected pieces of `tris` (corners closer than half a millimetre
/// are one): the triangles of each, in the order of their first one.
fn pieces(tris: &[[V3; 3]]) -> Vec<Vec<usize>> {
    let mut ids: HashMap<[i64; 3], usize> = HashMap::default();
    let mut up: Vec<usize> = Vec::new();
    fn root(up: &mut [usize], mut v: usize) -> usize {
        while up[v] != v {
            up[v] = up[up[v]];
            v = up[v];
        }
        v
    }
    let corner: Vec<usize> = tris.iter().map(|t| {
        let r = t.map(|p| {
            let n = up.len();
            let i = *ids.entry(p.map(|v| (v * 2000.0).round() as i64)).or_insert(n);
            if i == n {
                up.push(n);
            }
            root(&mut up, i)
        });
        let lo = r[0].min(r[1]).min(r[2]);
        for x in r {
            up[x] = lo;
        }
        lo
    }).collect();
    let mut at: HashMap<usize, usize> = HashMap::default();
    let mut out: Vec<Vec<usize>> = Vec::new();
    for (t, c) in corner.into_iter().enumerate() {
        let r = root(&mut up, c);
        let n = out.len();
        let i = *at.entry(r).or_insert(n);
        if i == n {
            out.push(Vec::new());
        }
        out[i].push(t);
    }
    out
}

struct Solid {
    lo: V3,
    hi: V3,
    lamp: bool,
    tris: Vec<[V3; 3]>,
}

fn bounds<'a>(it: impl Iterator<Item = &'a [V3; 3]>) -> (V3, V3) {
    it.flatten().fold(([f64::MAX; 3], [f64::MIN; 3]), |(lo, hi), p| ([0, 1, 2].map(|c| lo[c].min(p[c])), [0, 1, 2].map(|c| hi[c].max(p[c]))))
}

fn apart(a: (V3, V3), b: (V3, V3)) -> bool {
    (0..3).any(|c| a.0[c] > b.1[c] || b.0[c] > a.1[c])
}

/// The share of a piece's area through which a lamp is seen.
fn lamp_share(tris: &[[V3; 3]], piece: &[usize], solids: &[Solid], centre: V3) -> f64 {
    let b = bounds(piece.iter().map(|&t| &tris[t]));
    let around = (b.0.map(|v| v - DEPTH), b.1.map(|v| v + DEPTH));
    let near: Vec<(bool, &[V3; 3])> = solids.iter().filter(|s| !apart(around, (s.lo, s.hi)))
        .flat_map(|s| s.tris.iter().map(move |t| (s.lamp, t))).filter(|(_, t)| !apart(around, bounds(std::iter::once(*t)))).collect();
    if !near.iter().any(|(l, _)| *l) {
        return 0.0;
    }
    let (mut all, mut seen) = (0.0, 0.0);
    for &t in piece.iter().step_by(piece.len().div_ceil(RAYS)) {
        let q = &tris[t];
        let n = cross(sub(q[1], q[0]), sub(q[2], q[0]));
        let area = dot(n, n).sqrt();
        if area < 1e-12 {
            continue;
        }
        let c = [0, 1, 2].map(|k| (q[0][k] + q[1][k] + q[2][k]) / 3.0);
        // into the car, whichever way the triangle is wound
        let s = if dot(n, sub(c, centre)) > 0.0 { -1.0 } else { 1.0 };
        let d = n.map(|v| v * s / area);
        let o = [0, 1, 2].map(|k| c[k] - d[k] * START);
        let first = near.iter().filter_map(|(lamp, t)| hit(o, d, t).map(|x| (x, *lamp))).filter(|(x, _)| *x < DEPTH).min_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        all += area;
        seen += if first.is_some_and(|f| f.1) { area } else { 0.0 };
    }
    if all > 0.0 { seen / all } else { 0.0 }
}

/// The triangles of each mesh (by its vertex data) that are lenses, and how
/// many there are in all.
fn find(k: &Kn5) -> HashMap<usize, (Vec<usize>, usize)> {
    let insts = geometry::flatten(k, &mut Vec::new());
    let none = Hints::default();
    let outside = |i: &&Inst| !i.cockpit && i.under == Under::Body && !i.blur;
    let glass = |i: &&Inst| k.materials.get(i.material).is_some_and(|m| {
        let own = i.node.to_lowercase();
        !["mirror", "specch", "retrov"].iter().any(|w| own.contains(w) || m.name.to_lowercase().contains(w))
            && materials::kind_of(m, &i.node, false, false, false, &none) == Kind::Glass
    });
    let mut out = HashMap::default();
    if !insts.iter().filter(outside).any(|i| glass(&i)) {
        return out;
    }
    let solids: Vec<Solid> = insts.iter().filter(outside).filter_map(|i| {
        let m = k.materials.get(i.material)?;
        let lamp = materials::lamp_name(&m.name) || materials::lamp_name(&i.node);
        // (a lamp's picture can be blended too, a window or its print is
        // looked through)
        if materials::blended(m) && !(lamp && materials::kind_of(m, &i.node, false, false, false, &none) == Kind::Generic) {
            return None;
        }
        let tris = triangles(i);
        let (lo, hi) = bounds(tris.iter());
        Some(Solid { lo, hi, lamp, tris })
    }).collect();
    let (lo, hi) = solids.iter().fold(([f64::MAX; 3], [f64::MIN; 3]), |(lo, hi), s| ([0, 1, 2].map(|c| lo[c].min(s.lo[c])), [0, 1, 2].map(|c| hi[c].max(s.hi[c]))));
    let centre = [0, 1, 2].map(|c| (lo[c] + hi[c]) / 2.0);
    for i in insts.iter().filter(outside).filter(glass) {
        let tris = triangles(i);
        let mut lens: Vec<usize> = pieces(&tris).into_iter().filter(|p| lamp_share(&tris, p, &solids, centre) > 0.5).flatten().collect();
        if !lens.is_empty() {
            lens.sort_unstable();
            out.insert(i.mesh.vertex_bytes.as_ptr() as usize, (lens, tris.len()));
        }
    }
    out
}

/// Whether `mark` made this material.
pub fn marked(m: &crate::ac1::kn5::Material) -> bool {
    materials::prop(m, materials::LENS_PROP).is_some()
}

/// Marks the glass over lamps (see the module's head). Notes for the report.
pub fn mark(k: &mut Kn5) -> Vec<String> {
    let found = find(k);
    if found.is_empty() {
        return Vec::new();
    }
    let mut lens_of: HashMap<i32, i32> = HashMap::default();
    let mut names: Vec<String> = Vec::new();
    let Kn5 { materials: mats, root, .. } = k;
    let mut lens = |id: i32| *lens_of.entry(id).or_insert_with(|| {
        let mut m = mats[id as usize].clone();
        names.push(m.name.clone());
        m.name.push_str("_lens");
        m.props.push((materials::LENS_PROP.into(), Prop { value: 1.0, v2: [0.0; 2], v3: [0.0; 3], v4: [0.0; 4] }));
        mats.push(m);
        mats.len() as i32 - 1
    });
    fn walk<'a>(n: &mut Node<'a>, found: &HashMap<usize, (Vec<usize>, usize)>, lens: &mut impl FnMut(i32) -> i32) {
        let mut more: Vec<(usize, Node<'a>)> = Vec::new();
        for (at, c) in n.children.iter_mut().enumerate() {
            walk(c, found, lens);
            let NodeKind::Mesh(m) = &mut c.kind else { continue };
            let Some((tris, all)) = found.get(&(m.vertex_bytes.as_ptr() as usize)) else { continue };
            let id = lens(m.material_id);
            if tris.len() == *all {
                m.material_id = id;
                continue;
            }
            let pick = |want: bool| -> Vec<u8> {
                (0..m.index_count() / 3).filter(|t| tris.binary_search(t).is_ok() == want).flat_map(|t| m.index_bytes[t * 6..t * 6 + 6].to_vec()).collect()
            };
            let (own, rest) = (pick(true), pick(false));
            more.push((at + 1, Node { kind: NodeKind::Mesh(Mesh { index_bytes: own.into(), material_id: id, ..m.clone() }), name: c.name.clone(), active: c.active, children: Vec::new() }));
            m.index_bytes = rest.into();
        }
        for (at, node) in more.into_iter().rev() {
            n.children.insert(at, node);
        }
    }
    walk(root, &found, &mut lens);
    names.sort();
    vec![format!("lamps: glass over a lamp is its lens: {}", names.join(", "))]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ac1::kn5::Material;

    /// A square of `s` m in the plane z = `z` round (x, 0), facing +z.
    fn square(x: f32, z: f32, s: f32) -> (Vec<u8>, Vec<u8>) {
        let v: Vec<u8> = [[-s, -s], [s, -s], [s, s], [-s, s]].iter().flat_map(|c| [x + c[0], c[1], z, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0]).flat_map(f32::to_le_bytes).collect();
        (v, [0u16, 1, 2, 0, 2, 3].iter().flat_map(|i| i.to_le_bytes()).collect())
    }

    #[test]
    fn glass_over_a_lamp_becomes_a_lens() {
        let mat = |name: &str, blend: u8| Material { name: name.into(), shader: "ksPerPixelReflection".into(), blend_mode: blend, alpha_tested: false, depth_mode: 0, props: vec![], textures: vec![] };
        // one mesh of two panes: over a lamp at x = 0, over the body at x = 1
        let (mut v, mut ix) = square(0.0, 2.0, 0.1);
        let (v2, i2) = square(1.0, 2.0, 0.1);
        v.extend(v2);
        ix.extend(i2.chunks_exact(2).flat_map(|b| (u16::from_le_bytes([b[0], b[1]]) + 4).to_le_bytes()));
        let (lamp, li) = square(0.0, 1.9, 0.12);
        let (body, bi) = square(1.0, 1.9, 0.12);
        let (tail, ti) = square(0.0, -2.0, 0.12);
        let node = |name: &str, v: &'static [u8], ix: Vec<u8>, m: i32| Node { name: name.into(), active: true, children: vec![], kind: NodeKind::Mesh(Mesh {
            cast_shadows: true, visible: true, transparent: false, skin_bones: vec![], vertex_count: v.len() / 44, stride: 11, vertex_bytes: v, index_bytes: ix.into(), material_id: m, layer: 0, lod_in: 0.0, lod_out: 0.0, renderable: true }) };
        let own = |v: Vec<u8>| -> &'static [u8] { v.leak() };
        let mut k = Kn5 { version: 6, textures: vec![], materials: vec![mat("EXT_Glass", 1), mat("EXT_Lights", 0), mat("EXT_Body", 0)],
            root: Node { kind: NodeKind::Transform([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]), name: "root".into(), active: true,
                children: vec![node("glass", own(v), ix, 0), node("lamp", own(lamp), li, 1), node("panel", own(body), bi, 2), node("bumper", own(tail), ti, 2)] } };
        assert_eq!(mark(&mut k), ["lamps: glass over a lamp is its lens: EXT_Glass"]);
        let got: Vec<(i32, usize)> = k.root.children.iter().map(|n| match &n.kind { NodeKind::Mesh(m) => (m.material_id, m.index_count()), _ => (-1, 0) }).collect();
        assert_eq!(got, [(0, 6), (3, 6), (1, 6), (2, 6), (2, 6)]);
        let kind = |i: usize| materials::kind_of(&k.materials[i], "glass", false, false, false, &Hints::default());
        assert_eq!((kind(0), kind(3), k.materials[3].name.as_str()), (Kind::Glass, Kind::LampGlass, "EXT_Glass_lens"));
        // a second look finds nothing more
        assert!(mark(&mut k).is_empty());
    }
}
