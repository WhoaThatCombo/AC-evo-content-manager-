//! Meshes the builder makes: a growing buffer with faces, boxes, tubes and
//! so on, and the `.mesh` writer (the layout src/track/meshes.rs documents:
//! f5 LOD bodies with one batch per material, tangents, the colour stream
//! at its neutral AO, bounds).

use rustc_hash::FxHashMap;

use super::v::{self, V2, V3};
use crate::io::pb::{self, Msg, Val};
use crate::track::meshes::NEUTRAL_AO;
use crate::track::scene::{Entity, v3};

/// Triangles with one normal and one texture position per corner.
#[derive(Clone, Debug, Default)]
pub struct Buf {
    pub pos: Vec<V3>,
    pub nrm: Vec<V3>,
    pub uv: Vec<V2>,
    pub idx: Vec<u32>,
    /// how much sky a corner sees, as the vertex colour wants it; empty = all
    pub ao: Vec<f32>,
}

impl Buf {
    pub fn tris(&self) -> usize {
        self.idx.len() / 3
    }
    pub fn is_empty(&self) -> bool {
        self.idx.is_empty()
    }
    pub fn vert(&mut self, p: V3, n: V3, uv: V2) -> u32 {
        self.pos.push(p);
        self.nrm.push(n);
        self.uv.push(uv);
        (self.pos.len() - 1) as u32
    }
    pub fn tri(&mut self, a: u32, b: u32, c: u32) {
        if a != b && b != c && a != c {
            self.idx.extend([a, b, c]);
        }
    }
    /// A flat face through its corners (counter-clockwise from its front),
    /// textured in metres: u along the first edge, v up from it.
    pub fn face(&mut self, c: &[V3], tile: f32) {
        self.face_at(c, tile, [0.0, 0.0]);
    }
    pub fn face_at(&mut self, c: &[V3], tile: f32, off: V2) {
        if c.len() < 3 {
            return;
        }
        let mut n = [0.0; 3];
        for i in 1..c.len() - 1 {
            n = v::add(n, v::cross(v::sub(c[i], c[0]), v::sub(c[i + 1], c[0])));
        }
        if v::len(n) < 1e-9 {
            return;
        }
        let n = v::norm(n);
        // walls: v runs down from the top so textures stand upright
        let u = if n[1].abs() > 0.7 { v::norm(v::sub(c[1], c[0])) } else { v::norm(v::cross([0.0, 1.0, 0.0], n)) };
        let w = v::cross(n, u);
        let base = self.pos.len() as u32;
        for p in c {
            // (metres from the shape's own origin: neighbours' textures meet)
            self.vert(*p, n, [v::dot(*p, u) / tile + off[0], -v::dot(*p, w) / tile + off[1]]);
        }
        for i in 1..c.len() as u32 - 1 {
            self.tri(base, base + i, base + i + 1);
        }
    }
    /// A face showing one picture: corners bottom left, bottom right, top
    /// right, top left (seen from the front); `uv` = [u0, v0, u1, v1] with v
    /// down from the picture's top.
    pub fn picture(&mut self, c: [V3; 4], uv: [f32; 4]) {
        let n = v::norm(v::cross(v::sub(c[1], c[0]), v::sub(c[3], c[0])));
        let t = [[uv[0], uv[3]], [uv[2], uv[3]], [uv[2], uv[1]], [uv[0], uv[1]]];
        let b = self.pos.len() as u32;
        for k in 0..4 {
            self.vert(c[k], n, t[k]);
        }
        self.tri(b, b + 1, b + 2);
        self.tri(b, b + 2, b + 3);
    }
    /// A box from `lo` to `hi`; `sides` leaves faces out: -x +x -y +y -z +z.
    pub fn cuboid(&mut self, lo: V3, hi: V3, tile: f32, sides: [bool; 6]) {
        let p = |x: usize, y: usize, z: usize| [[lo[0], hi[0]][x], [lo[1], hi[1]][y], [lo[2], hi[2]][z]];
        let f = [
            [p(0, 0, 0), p(0, 0, 1), p(0, 1, 1), p(0, 1, 0)],
            [p(1, 0, 1), p(1, 0, 0), p(1, 1, 0), p(1, 1, 1)],
            [p(0, 0, 0), p(1, 0, 0), p(1, 0, 1), p(0, 0, 1)],
            [p(0, 1, 1), p(1, 1, 1), p(1, 1, 0), p(0, 1, 0)],
            [p(1, 0, 0), p(0, 0, 0), p(0, 1, 0), p(1, 1, 0)],
            [p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)],
        ];
        for (k, q) in f.iter().enumerate() {
            if sides[k] {
                self.face(q, tile);
            }
        }
    }
    pub fn block(&mut self, lo: V3, hi: V3, tile: f32) {
        self.cuboid(lo, hi, tile, [true; 6]);
    }
    /// A round bar through points with a radius each; `ends` closes it.
    pub fn tube(&mut self, line: &[(V3, f32)], sides: usize, tile: f32, ends: bool) {
        if line.len() < 2 || sides < 3 {
            return;
        }
        let n = line.len();
        let dir = |i: usize| v::norm(v::sub(line[(i + 1).min(n - 1)].0, line[i.saturating_sub(1)].0));
        let d0 = dir(0);
        let mut x = v::norm(v::cross(d0, if d0[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
        let mut along = 0.0;
        let base = self.pos.len() as u32;
        let round = (std::f32::consts::TAU * line[0].1 / tile).round().max(1.0);
        for i in 0..n {
            let d = dir(i);
            x = v::norm(v::sub(x, v::mul(d, v::dot(x, d))));
            let y = v::cross(d, x);
            if i > 0 {
                along += v::dist(line[i - 1].0, line[i].0);
            }
            for s in 0..=sides {
                let a = s as f32 / sides as f32 * std::f32::consts::TAU;
                let r = v::add(v::mul(x, a.cos()), v::mul(y, a.sin()));
                self.vert(v::mad(line[i].0, r, line[i].1), r, [s as f32 / sides as f32 * round, along / tile]);
            }
        }
        let w = sides as u32 + 1;
        for i in 0..n as u32 - 1 {
            for s in 0..sides as u32 {
                let (a, b, c, d) = (base + i * w + s, base + i * w + s + 1, base + (i + 1) * w + s + 1, base + (i + 1) * w + s);
                self.tri(a, b, c);
                self.tri(a, c, d);
            }
        }
        if ends {
            for (i, sg) in [(0usize, -1.0f32), (n - 1, 1.0)] {
                let nn = v::mul(dir(i), sg);
                let c = self.vert(line[i].0, nn, [0.5, 0.5]);
                let ring: Vec<u32> = (0..sides).map(|s| {
                    let p = self.pos[(base + i as u32 * w + s as u32) as usize];
                    let q = v::sub(p, line[i].0);
                    self.vert(p, nn, [0.5 + q[0] / tile, 0.5 + q[2] / tile])
                }).collect();
                for s in 0..sides {
                    let (a, b) = (ring[s], ring[(s + 1) % sides]);
                    if sg > 0.0 { self.tri(c, a, b) } else { self.tri(c, b, a) }
                }
            }
        }
    }
    /// Add another buffer, moved by `f` (positions) and `g` (normals).
    pub fn add(&mut self, o: &Buf, f: impl Fn(V3) -> V3, g: impl Fn(V3) -> V3) {
        let b = self.pos.len() as u32;
        self.pos.extend(o.pos.iter().map(|p| f(*p)));
        self.nrm.extend(o.nrm.iter().map(|n| g(*n)));
        self.uv.extend_from_slice(&o.uv);
        self.idx.extend(o.idx.iter().map(|i| i + b));
    }
    /// Add another buffer standing at `pos`, turned by `yaw`, scaled.
    pub fn add_at(&mut self, o: &Buf, pos: V3, yaw: f32, scale: f32) {
        self.add(o, |p| v::place(p, pos, yaw, scale), |n| v::place(n, [0.0; 3], yaw, 1.0));
    }
    pub fn bounds(&self) -> (V3, V3) {
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for p in &self.pos {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        (lo, hi)
    }
    /// Normals from the faces, corners at one place smoothed together when
    /// their faces lie within `angle` degrees.
    pub fn smooth(&mut self, angle: f32) {
        let q = |p: V3| [(p[0] * 1000.0).round() as i64, (p[1] * 1000.0).round() as i64, (p[2] * 1000.0).round() as i64];
        let mut at: FxHashMap<[i64; 3], Vec<V3>> = FxHashMap::default();
        for t in self.idx.chunks_exact(3) {
            let p = [0, 1, 2].map(|k| self.pos[t[k] as usize]);
            let n = v::cross(v::sub(p[1], p[0]), v::sub(p[2], p[0]));
            for c in p {
                at.entry(q(c)).or_default().push(n);
            }
        }
        let cos = angle.to_radians().cos();
        let mut done = vec![false; self.pos.len()];
        for t in self.idx.chunks_exact(3) {
            let p = [0, 1, 2].map(|k| self.pos[t[k] as usize]);
            let f = v::norm(v::cross(v::sub(p[1], p[0]), v::sub(p[2], p[0])));
            for &i in t {
                if done[i as usize] {
                    continue;
                }
                done[i as usize] = true;
                let mut s = [0.0; 3];
                for n in &at[&q(self.pos[i as usize])] {
                    if v::dot(v::norm(*n), f) > cos {
                        s = v::add(s, *n);
                    }
                }
                self.nrm[i as usize] = v::norm(s);
            }
        }
    }
    /// Fewer triangles for the distance (at most `ratio` of them; the
    /// outline stays).
    pub fn simplify(&self, ratio: f32, error: f32) -> Buf {
        let vb: Vec<u8> = self.pos.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        let Ok(a) = meshopt::VertexDataAdapter::new(&vb, 12, 0) else { return self.clone() };
        let target = ((self.idx.len() as f32 * ratio) as usize / 3 * 3).max(3);
        let idx = meshopt::simplify(&self.idx, &a, target, error, meshopt::SimplifyOptions::LockBorder, None);
        self.compact(&idx)
    }
    /// About `ratio` of the triangles whatever it takes: small parts melt into
    /// each other.
    pub fn rough(&self, ratio: f32) -> Buf {
        let vb: Vec<u8> = self.pos.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        let Ok(a) = meshopt::VertexDataAdapter::new(&vb, 12, 0) else { return self.clone() };
        let target = ((self.idx.len() as f32 * ratio) as usize / 3 * 3).max(3);
        let idx = meshopt::simplify_sloppy(&self.idx, &a, target, 0.2, None);
        if idx.is_empty() { self.compact(&self.idx[..self.idx.len().min(target)]) } else { self.compact(&idx) }
    }
    /// Only the corners `idx` uses.
    pub fn compact(&self, idx: &[u32]) -> Buf {
        let mut o = Buf::default();
        let mut map: FxHashMap<u32, u32> = FxHashMap::default();
        for &i in idx {
            let n = *map.entry(i).or_insert_with(|| {
                let k = i as usize;
                o.vert(self.pos[k], self.nrm[k], self.uv[k])
            });
            o.idx.push(n);
        }
        o
    }
}

/// Tangents along +u (w = the side of +v).
fn tangents(b: &Buf) -> Vec<f32> {
    let n = b.pos.len();
    let (mut tu, mut tv) = (vec![[0f32; 3]; n], vec![[0f32; 3]; n]);
    for t in b.idx.chunks_exact(3) {
        let [i, j, k] = [t[0] as usize, t[1] as usize, t[2] as usize];
        let (e1, e2) = (v::sub(b.pos[j], b.pos[i]), v::sub(b.pos[k], b.pos[i]));
        let (a, c) = ([b.uv[j][0] - b.uv[i][0], b.uv[j][1] - b.uv[i][1]], [b.uv[k][0] - b.uv[i][0], b.uv[k][1] - b.uv[i][1]]);
        let r = a[0] * c[1] - c[0] * a[1];
        if r.abs() < 1e-12 {
            continue;
        }
        let u = v::mul(v::sub(v::mul(e1, c[1]), v::mul(e2, a[1])), 1.0 / r);
        let w = v::mul(v::sub(v::mul(e2, a[0]), v::mul(e1, c[0])), 1.0 / r);
        for x in [i, j, k] {
            tu[x] = v::add(tu[x], u);
            tv[x] = v::add(tv[x], w);
        }
    }
    let mut out = Vec::with_capacity(n * 4);
    for i in 0..n {
        let nn = b.nrm[i];
        let o = v::sub(tu[i], v::mul(nn, v::dot(nn, tu[i])));
        let t = if v::len(o) > 1e-9 { v::norm(o) } else { v::norm(v::cross(nn, if nn[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] })) };
        let w = if v::dot(v::cross(nn, t), tv[i]) < 0.0 { -1.0 } else { 1.0 };
        out.extend([t[0], t[1], t[2], w]);
    }
    out
}

/// One level of a mesh: shown from `from` metres on, one part per material
/// (archive path of the `.material`).
#[derive(Clone, Debug, Default)]
pub struct Level {
    pub from: f32,
    pub parts: Vec<(String, Buf)>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Flags {
    pub cast: bool,
    /// shadows in the far cascade too (things of 6 m and more)
    pub far: bool,
    /// ground cars drive on
    pub ground: bool,
    /// collision only
    pub collider: bool,
    /// not drawn past this distance (0 = always drawn)
    pub until: f32,
    /// the levels change over in a dither, as the game's trees do
    pub fade: bool,
}

/// The bytes of a `.mesh` and its bounds; None when nothing is in it.
/// A number to the nearest 1/`per`: what lies below (a quarter of a
/// millimetre, a twentieth of a degree) nobody sees or feels, and digits of
/// chance are what does not pack.
fn fine(x: f32, per: f32) -> f32 {
    (x * per).round() / per
}

pub fn encode(name: &str, levels: &[Level], f: Flags) -> Option<(Vec<u8>, V3, V3)> {
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    let mut top = Msg::default();
    top.set_varint(2, 1);
    top.set_varint(3, 1);
    let mut uvmax = 0f32;
    let mut some = false;
    for l in levels {
        let parts: Vec<&(String, Buf)> = l.parts.iter().filter(|p| !p.1.is_empty()).collect();
        if parts.is_empty() {
            continue;
        }
        let mut body = Msg::default();
        if f.cast && !f.collider {
            body.set_varint(1, 1);
        }
        if l.from > 0.0 {
            body.set_f32(3, l.from);
            if f.fade {
                body.set_f32(23, (l.from * 0.05).clamp(1.5, 12.0));
            }
        }
        let mut ao: Vec<f32> = Vec::new();
        let (mut pos, mut nrm, mut uv, mut tan, mut idx): (Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>, Vec<u32>) = Default::default();
        for (k, (mat, b)) in parts.iter().enumerate() {
            let mut batch = Msg::default();
            batch.set_str(1, &if parts.len() == 1 { name.to_string() } else { format!("{name}_{k}") });
            if !idx.is_empty() {
                batch.set_varint(2, idx.len() as u64);
            }
            batch.set_varint(3, b.idx.len() as u64);
            batch.set_str(4, mat);
            body.push(4, Val::Msg(batch));
            let base = (pos.len() / 3) as u32;
            pos.extend(b.pos.iter().flatten().map(|x| fine(*x, 2048.0)));
            nrm.extend(b.nrm.iter().flat_map(|n| if n.iter().all(|x| x.is_finite()) && v::len(*n) > 0.5 { v::norm(*n) } else { [0.0, 1.0, 0.0] }).map(|x| fine(x, 1024.0)));
            uv.extend(b.uv.iter().flatten().map(|x| fine(*x, 16384.0)));
            tan.extend(tangents(b).into_iter().map(|x| fine(x, 512.0)));
            // (the leaves' shader multiplies it by 505, others by 255)
            ao.extend((0..b.pos.len()).map(|i| b.ao.get(i).copied().unwrap_or(1.0)));
            idx.extend(b.idx.iter().map(|i| i + base));
        }
        uvmax = uv.iter().fold(uvmax, |a, x| a.max(x.abs()));
        let (mut l0, mut l1) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for c in pos.chunks_exact(3) {
            for k in 0..3 {
                l0[k] = l0[k].min(c[k]);
                l1[k] = l1[k].max(c[k]);
            }
        }
        for k in 0..3 {
            lo[k] = lo[k].min(l0[k]);
            hi[k] = hi[k].max(l1[k]);
        }
        let n = pos.len() / 3;
        let mut put = |fld: u32, d: &[f32]| body.push(fld, Val::Bytes(pb::f32_bytes(d)));
        put(5, &pos);
        put(6, &nrm);
        put(7, &uv);
        put(8, &tan);
        body.push(11, Val::Bytes(pb::varint_bytes(&idx)));
        body.push(13, Val::Bytes(pb::f32_bytes(&ao.iter().flat_map(|a| [0.0, 0.0, 0.0, a * NEUTRAL_AO]).collect::<Vec<_>>())));
        for x in [14, 15, 16] {
            body.push(x, Val::Bytes(vec![0; n * 8]));
        }
        body.push(17, Val::Msg(v3(l0)));
        body.push(18, Val::Msg(v3(l1)));
        top.push(5, Val::Msg(body));
        some = true;
    }
    if !some {
        return None;
    }
    if f.until > 0.0 {
        top.set_f32(4, f.until);
    }
    top.fields.sort_by_key(|x| x.num);
    top.push(6, Val::Msg(v3(lo)));
    top.push(7, Val::Msg(v3(hi)));
    if f.far {
        top.set_varint(8, 1);
    }
    if f.ground && !f.collider {
        top.set_varint(15, 1);
    }
    if f.collider {
        top.push(20, Val::Msg(Msg::default()));
    }
    if uvmax > 32.0 {
        top.set_varint(100, 1);
    }
    Some((top.encode(), lo, hi))
}

/// The entity that shows / collides a mesh written in world positions.
pub fn smesh(name: &str, path: &str, lo: V3, hi: V3, surface: Option<&str>, physics_only: bool) -> Entity {
    let mut d = Msg::default();
    d.set_str(1, path);
    if let Some(s) = surface {
        d.set_str(2, s);
    }
    if physics_only {
        d.set_varint(3, 1);
    }
    let mut col = Msg::default();
    col.push(5, Val::Msg(Msg::default()));
    col.push(6, Val::Msg(Msg::default()));
    d.push(4, Val::Msg(col));
    let mut e = Entity::new(name, "SMesh", 100, d);
    e.bounds = Some(([lo[0], lo[2]], [hi[0], hi[2]]));
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Faces must be counter-clockwise from the side their normal points to.
    fn check(b: &Buf) {
        for t in b.idx.chunks_exact(3) {
            let p = [0, 1, 2].map(|k| b.pos[t[k] as usize]);
            let n = v::cross(v::sub(p[1], p[0]), v::sub(p[2], p[0]));
            if v::len(n) > 1e-8 {
                assert!(v::dot(v::norm(n), b.nrm[t[0] as usize]) > 0.3, "{p:?} {:?}", b.nrm[t[0] as usize]);
            }
        }
    }

    #[test]
    fn shapes_face_outwards() {
        let mut b = Buf::default();
        b.block([-1.0, 0.0, -2.0], [1.0, 3.0, 2.0], 1.0);
        assert_eq!(b.tris(), 12);
        check(&b);
        // every face looks away from the middle
        for (p, n) in b.pos.iter().zip(&b.nrm) {
            assert!(v::dot(v::sub(*p, [0.0, 1.5, 0.0]), *n) > 0.0);
        }
        let mut t = Buf::default();
        t.tube(&[([0.0, 0.0, 0.0], 0.2), ([0.0, 1.0, 0.0], 0.2), ([0.5, 2.0, 0.0], 0.1)], 8, 1.0, true);
        check(&t);
        t.smooth(50.0);
        check(&t);
    }

    #[test]
    fn mesh_file_holds_it() {
        let mut b = Buf::default();
        b.block([0.0; 3], [1.0; 3], 1.0);
        let l = Level { from: 0.0, parts: vec![("a.material".into(), b.clone()), ("b.material".into(), b)] };
        let far = Level { from: 60.0, parts: vec![("a.material".into(), l.parts[0].1.clone())] };
        let (bytes, lo, hi) = encode("box", &[l, far], Flags { cast: true, until: 300.0, ..Default::default() }).unwrap();
        assert_eq!((lo, hi), ([0.0; 3], [1.0; 3]));
        let m = Msg::parse(&bytes).unwrap();
        assert_eq!(m.subs(5).len(), 2);
        let b0 = &m.subs(5)[0];
        assert_eq!(b0.subs(4)[1].varint(2), Some(36));
        assert_eq!(b0.bytes(13).unwrap().len(), 48 * 16);
        assert_eq!(m.f32(4), Some(300.0));
        assert!(encode("none", &[], Flags::default()).is_none());
    }
}
