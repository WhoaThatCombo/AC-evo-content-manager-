//! Trees, bushes and hedges, grown by code from leaf cards (tex.rs sprigs).
//!
//! A broad crown is a number of leaf clumps at the ends of limbs, with sky
//! between them; its shading normals are bent to the round of the clump and
//! of the crown, and the vertex colour darkens the inside. Farther off there
//! are fewer, larger cards, and from `CARDS_END` on three crossed planes
//! with a picture of the tree itself ([`far_picture`], drawn from the same
//! leaves), so that a wood at a distance keeps its outline and costs little.

use std::sync::OnceLock;

use super::library::{Asset, Parts};
use super::meshout::Buf;
use super::paint::{scale, Canvas, C3};
use super::v::{self, Rng, V3};

/// Where the levels with fewer cards begin (m).
const FEWER: f32 = 32.0;
const FEW: f32 = 85.0;
/// Where a big tree's picture takes over.
const CARDS_END: f32 = 210.0;

#[derive(Clone, Copy, PartialEq)]
enum Form {
    Broad,
    Slim,
    Pine,
    Spruce,
    Bush,
    Hedge,
}

struct Grow {
    height: f32,
    /// where the crown starts and its widest radius
    crown: f32,
    radius: f32,
    trunk: f32,
    form: Form,
    clumps: usize,
    /// cards of a clump and their size
    cards: usize,
    size: f32,
    leaf: &'static str,
    /// the picture for the distance ("" = none)
    far: &'static str,
    tone: [u8; 3],
}

fn kind(id: &str) -> Grow {
    let g = |height, crown, radius, trunk, form, clumps, cards, size, leaf, far, tone| Grow { height, crown, radius, trunk, form, clumps, cards, size, leaf, far, tone };
    match id {
        "tree_oak" => g(12.5, 2.4, 5.4, 0.36, Form::Broad, 21, 30, 1.55, "leaves_oak", "far_tree_oak", [66, 78, 38]),
        "tree_beech" => g(17.0, 3.0, 4.9, 0.33, Form::Broad, 24, 29, 1.65, "leaves_broad", "far_tree_beech", [68, 86, 38]),
        "tree_poplar" => g(19.0, 1.4, 1.75, 0.24, Form::Slim, 22, 20, 1.35, "leaves_broad", "far_tree_poplar", [68, 84, 40]),
        "tree_small" => g(6.2, 1.7, 2.1, 0.11, Form::Broad, 11, 20, 1.0, "leaves_broad", "far_tree_small", [72, 90, 42]),
        "tree_pine" => g(16.0, 7.5, 4.0, 0.27, Form::Pine, 13, 18, 1.7, "leaves_needle", "far_tree_pine", [52, 72, 44]),
        "tree_spruce" => g(19.0, 1.0, 3.4, 0.26, Form::Spruce, 0, 330, 2.1, "leaves_needle", "far_tree_spruce", [44, 64, 42]),
        "bush" => g(1.4, 0.0, 0.95, 0.0, Form::Bush, 6, 13, 0.66, "leaves_bush", "", [70, 86, 46]),
        "bush_big" => g(3.0, 0.0, 1.8, 0.0, Form::Bush, 9, 18, 0.98, "leaves_bush", "", [66, 82, 44]),
        _ => g(1.5, 0.0, 0.5, 0.0, Form::Hedge, 0, 120, 0.62, "leaves_bush", "", [60, 78, 42]),
    }
}

/// One leaf card.
struct Card {
    from: V3,
    dir: V3,
    side: V3,
    size: f32,
    /// middle of its clump and the clump's radius
    clump: (V3, f32),
    /// quarter of the picture
    cell: usize,
}

struct Tree {
    g: Grow,
    mid: V3,
    cards: Vec<Card>,
    /// limbs: points with a radius each; the first ones are the thickest
    limbs: Vec<Vec<(V3, f32)>>,
    trunk: Vec<(V3, f32)>,
}

fn sphere(r: &mut Rng) -> V3 {
    let y = r.range(-1.0, 1.0);
    let a = r.range(0.0, std::f32::consts::TAU);
    let k = (1.0 - y * y).max(0.0).sqrt();
    [k * a.cos(), y, k * a.sin()]
}

fn card(r: &mut Rng, p: V3, dir: V3, size: f32, clump: (V3, f32)) -> Card {
    let s0 = v::norm(v::cross(dir, if dir[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
    let u0 = v::cross(s0, dir);
    let a = r.range(0.0, 3.14);
    Card { from: v::mad(p, dir, -0.5 * size), dir, side: v::add(v::mul(s0, a.cos()), v::mul(u0, a.sin())), size, clump, cell: r.below(4) }
}

fn grow(id: &str) -> Tree {
    let g = kind(id);
    let mut r = Rng::new(crate::ids::fnv1a64(id) ^ 5);
    let ch = g.height - g.crown;
    let mid = [0.0, g.crown + ch * 0.46, 0.0];
    let mut t = Tree { mid, cards: Vec::new(), limbs: Vec::new(), trunk: Vec::new(), g };
    let g = &t.g;
    if g.form == Form::Hedge {
        for _ in 0..g.cards {
            // 2 m of hedge along z, 0.9 m thick
            let (z, y, s) = (r.range(-1.0, 1.0), r.range(0.05, g.height - 0.2), if r.f() < 0.5 { -1.0 } else { 1.0 });
            let top = y > g.height - 0.45;
            let p = [if top { r.range(-0.35, 0.35) } else { s * r.range(0.24, 0.36) }, y, z];
            let d = if top { v::norm([r.range(-0.4, 0.4), 1.0, r.range(-0.5, 0.5)]) } else { v::norm([s * 0.7, r.range(0.2, 0.9), r.range(-0.7, 0.7)]) };
            let s = g.size * r.range(0.8, 1.2);
            t.cards.push(card(&mut r, p, d, s, ([0.0, y, z], 0.45)));
        }
        return t;
    }
    // ---- the trunk
    let lean = r.range(-0.03, 0.03);
    let top = match g.form { Form::Broad => g.crown + ch * 0.62, Form::Bush => 0.0, _ => g.height * 0.95 };
    let at = |y: f32| -> V3 { [lean * y + 0.12 * g.trunk * (y / top.max(0.1) * 9.0).sin(), y, -lean * y * 0.6] };
    let thick = |y: f32| g.trunk * (1.0 - 0.85 * (y / top.max(0.1)).min(1.0));
    if g.trunk > 0.0 {
        t.trunk = (0..=7).map(|k| { let y = k as f32 / 7.0 * top; let mut p = at(y); if k == 0 { p[1] = -0.3; } (p, thick(y) * if k == 0 { 1.5 } else { 1.0 }) }).collect();
    }
    if g.form == Form::Spruce {
        let wide = |q: f32| (1.0 - q).powf(0.85) * 0.97 + 0.03;
        for k in 0..g.cards {
            let mut q = r.f();
            for _ in 0..4 {
                if r.f() < wide(q) { break; }
                q = r.f();
            }
            let a = k as f32 * 2.399963 + r.range(-0.3, 0.3);
            let d = wide(q) * g.radius * if r.f() < 0.72 { r.range(0.72, 1.0) } else { r.range(0.25, 0.72) };
            let out = [a.cos(), 0.0, a.sin()];
            let p = [out[0] * d, g.crown + q * ch * 0.94, out[2] * d];
            let dir = v::norm([out[0] + r.range(-0.4, 0.4), -0.25 + r.range(-0.25, 0.25), out[2] + r.range(-0.4, 0.4)]);
            let s = g.size * r.range(0.8, 1.2) * (0.45 + 0.65 * (1.0 - q));
            if k % 6 == 0 {
                let y0 = (p[1] + d * 0.1).clamp(g.crown * 0.6, top * 0.98);
                let w = (thick(y0) * 0.42).clamp(0.02, 0.16);
                t.limbs.push(vec![(at(y0), w), (p, w * 0.22)]);
            }
            t.cards.push(card(&mut r, p, dir, s, ([0.0, p[1], 0.0], wide(q) * g.radius)));
        }
        return t;
    }
    // ---- the clumps: where the limbs end
    let n = g.clumps;
    for i in 0..n {
        let q = (i as f32 + 0.5) / n as f32;
        let a = i as f32 * 2.399963 + r.range(-0.35, 0.35);
        let (c, rc, flat) = match g.form {
            Form::Slim => {
                let w = (q * 3.0).sin().max(0.0).powf(0.45) * (1.0 - 0.35 * q);
                ([a.cos() * g.radius * 0.5 * w, g.crown + ch * (0.06 + 0.88 * q), a.sin() * g.radius * 0.5 * w], g.radius * (0.35 + 0.45 * w), 1.35)
            }
            Form::Pine => {
                let w = (1.0 - ((q - 0.35) / 0.68).powi(2)).max(0.05).sqrt();
                ([a.cos() * g.radius * 0.68 * w, g.crown + ch * (0.05 + 0.88 * q), a.sin() * g.radius * 0.68 * w], g.radius * (0.26 + 0.18 * w) * r.range(0.85, 1.15), 0.55)
            }
            _ => {
                // over a round crown, most on its upper side; a few inside
                let y = -0.62 + 1.58 * q;
                let k = (1.0 - y * y).max(0.0).sqrt();
                let deep = if i % 6 == 5 { 0.25 } else { r.range(0.56, 0.74) };
                let c = v::add(mid, [a.cos() * k * g.radius * deep, y * ch * 0.5 * deep.max(0.4) * 1.15, a.sin() * k * g.radius * deep]);
                (c, g.radius * r.range(0.30, 0.42), if g.form == Form::Bush { 0.9 } else { 0.78 })
            }
        };
        // the limb: out of the trunk, up and over
        if g.trunk > 0.0 {
            let y0 = match g.form { Form::Pine => c[1] - 0.2, Form::Slim => c[1] - v::flat(c, [0.0; 3]) * 1.8, _ => g.crown * 0.85 + (c[1] - g.crown).max(0.0) * 0.42 }.clamp(g.crown * 0.7, top * 0.97);
            let (a, w) = (at(y0), (thick(y0) * 0.5).clamp(0.025, 0.2));
            let up = 0.10 * v::dist(a, c);
            let m = v::add(v::lerp3(a, c, 0.45), [0.0, up, 0.0]);
            t.limbs.push(vec![(a, w), (m, w * 0.66), (c, w * 0.30)]);
        }
        let out = v::norm(v::sub(c, mid));
        for k in 0..g.cards {
            let u = v::norm(v::mad(sphere(&mut r), out, 0.55));
            let d = r.f().powf(0.45) * rc;
            let mut p = v::add(c, [u[0] * d, u[1] * d * flat, u[2] * d]);
            let mut dir = v::norm(v::add(v::mad(u, out, 0.35), [r.range(-0.35, 0.35), match g.form { Form::Slim => 1.3, Form::Pine => 0.35, _ => 0.18 } + r.range(-0.3, 0.3), r.range(-0.35, 0.35)]));
            if g.form == Form::Bush {
                // every third one fills the air under its clump, down to the
                // ground: the bush hung there on one stem
                if k % 3 == 0 { p[1] *= (k / 3) as f32 / (g.cards / 3) as f32; }
                p[1] = p[1].max(0.06);
                if p[1] < 0.5 { dir = v::norm([dir[0], dir[1].abs().max(0.35), dir[2]]); }
            }
            if g.trunk > 0.0 && k % 5 == 0 {
                // a twig out to it
                let w = (g.trunk * 0.09).clamp(0.012, 0.035);
                t.limbs.push(vec![(v::lerp3(c, p, -0.1), w), (p, w * 0.4)]);
            }
            let s = g.size * r.range(0.78, 1.2);
            t.cards.push(card(&mut r, p, dir, s, (c, rc)));
        }
    }
    t
}

impl Tree {
    /// Sky a point sees (0..1) and its bent normal.
    fn light(&self, p: V3, c: (V3, f32)) -> (f32, V3) {
        let g = &self.g;
        let ch = (g.height - g.crown).max(0.1);
        if g.form == Form::Hedge {
            let y = (p[1] / g.height).clamp(0.0, 1.0);
            return (0.35 + 0.65 * y, v::norm([p[0].signum() * (0.9 - 0.5 * y), 0.25 + y, 0.0]));
        }
        let o = v::sub(p, self.mid);
        let e = [o[0] / g.radius, o[1] / (ch * 0.55), o[2] / g.radius];
        let deep = v::len(e).min(1.0);
        let q = v::mul(v::sub(p, c.0), 1.0 / c.1.max(0.1));
        let low = ((p[1] - g.crown) / ch).clamp(0.0, 1.0);
        let (clump, own) = if g.form == Form::Spruce { (0.0, 0.0) } else { (0.55, 0.22 * (q[1] * 0.6 + 0.4 * v::len(q)).clamp(-0.6, 1.0)) };
        let ao = (0.40 + 0.34 * deep * deep + 0.22 * low + own).clamp(0.12, 1.0);
        let n = v::add(v::add(v::mul(v::norm(o), 1.0 - clump * 0.5), v::mul(v::norm(q), clump)), [0.0, 0.38, 0.0]);
        (ao, v::norm(n))
    }

    /// One card into a buffer; `fold` = bent along its middle.
    fn put(&self, b: &mut Buf, c: &Card, grow: f32, fold: bool) {
        let s = c.size * grow;
        let from = v::mad(c.from, c.dir, -0.5 * (s - c.size));
        let (h, e) = (v::mul(c.side, s * 0.5), v::mad(from, c.dir, s));
        // the sprigs come four to a picture, needles fill theirs
        let (u0, v0, k) = if self.g.leaf == "leaves_needle" { (0.0, 0.0, 1.0) } else { ((c.cell % 2) as f32 * 0.5, (c.cell / 2) as f32 * 0.5, 0.5) };
        let vert = |b: &mut Buf, p: V3, u: f32, w: f32| {
            let (ao, n) = self.light(p, c.clump);
            // (what the leaves' shader multiplies the vertex colour by, 505)
            b.ao.push(ao * 255.0 / 505.0);
            b.vert(p, n, [u0 + u * k, v0 + w * k])
        };
        if fold {
            let lift = v::mul(v::cross(c.side, c.dir), s * 0.13);
            let (m0, m1) = (v::add(from, lift), v::mad(v::add(e, lift), c.dir, -0.04 * s));
            let l = [vert(b, v::sub(from, h), 0.0, 1.0), vert(b, m0, 0.5, 1.0), vert(b, v::add(from, h), 1.0, 1.0), vert(b, v::sub(e, h), 0.0, 0.0), vert(b, m1, 0.5, 0.0), vert(b, v::add(e, h), 1.0, 0.0)];
            for t in [[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]] {
                b.tri(l[t[0]], l[t[1]], l[t[2]]);
            }
        } else {
            let l = [vert(b, v::sub(from, h), 0.0, 1.0), vert(b, v::add(from, h), 1.0, 1.0), vert(b, v::add(e, h), 1.0, 0.0), vert(b, v::sub(e, h), 0.0, 0.0)];
            b.tri(l[0], l[1], l[2]);
            b.tri(l[0], l[2], l[3]);
        }
    }

    fn level(&self, d: usize) -> Parts {
        let mut p = Parts::new();
        let g = &self.g;
        if g.trunk > 0.0 {
            let b = p.entry("bark").or_default();
            let line: Vec<(V3, f32)> = match d { 0 => self.trunk.clone(), 1 => self.trunk.iter().step_by(2).chain(self.trunk.last()).copied().collect(), _ => vec![self.trunk[0], self.trunk[3], self.trunk[7]] };
            b.tube(&line, [9, 6, 4][d], 0.8, false);
            for l in &self.limbs {
                // thin twigs are not seen from far
                if d == 0 || (d == 1 && l[0].1 > 0.05) || (d == 2 && l[0].1 > 0.10) {
                    b.tube(l, [5, 4, 3][d], 0.8, false);
                }
            }
        }
        let b = p.entry(g.leaf).or_default();
        let (every, size) = if g.form == Form::Spruce { [(1usize, 1.0f32), (2, 1.35), (5, 2.0)][d] } else { [(1, 1.0), (2, 1.33), (5, 1.95)][d] };
        for c in self.cards.iter().step_by(every) {
            self.put(b, c, size, d == 0);
        }
        p
    }

    /// Half width of the picture for the distance.
    fn wide(&self) -> f32 {
        self.cards.iter().map(|c| { let e = v::mad(c.from, c.dir, c.size); c.from[0].hypot(c.from[2]).max(e[0].hypot(e[2])) + 0.4 * c.size }).fold(self.g.radius, f32::max)
    }

    /// Three crossed planes with the tree's picture.
    fn planes(&self) -> Parts {
        let mut p = Parts::new();
        let b = p.entry(self.g.far).or_default();
        let (w, h) = (self.wide(), self.g.height * 1.05);
        for k in 0..3 {
            let a = k as f32 * std::f32::consts::PI / 3.0;
            let x = [a.cos(), 0.0, a.sin()];
            let base = b.pos.len() as u32;
            for j in 0..3 {
                for i in 0..3 {
                    let (u, y) = (i as f32 - 1.0, j as f32 * 0.5);
                    // lit from above and from the side it leans to, the same from both faces
                    let n = v::norm(v::add(v::mul(x, u * 0.8), [0.0, 0.35 + 0.45 * y, 0.0]));
                    b.ao.push(255.0 / 505.0);
                    b.vert(v::add(v::mul(x, u * w), [0.0, y * h, 0.0]), n, [0.5 + 0.5 * u, 1.0 - y]);
                }
            }
            for j in 0..2 {
                for i in 0..2 {
                    let q = base + j * 3 + i;
                    b.tri(q, q + 1, q + 4);
                    b.tri(q, q + 4, q + 3);
                }
            }
        }
        p
    }
}

/// The leaf pictures, kept for drawing the far ones.
fn leaf(name: &str) -> &'static Canvas {
    static L: OnceLock<[Canvas; 3]> = OnceLock::new();
    let l = L.get_or_init(|| ["leaves_broad", "leaves_oak", "leaves_needle"].map(|n| super::tex::make(n).unwrap()));
    &l[match name { "leaves_broad" => 0, "leaves_oak" => 1, _ => 2 }]
}

/// The picture of a whole tree, seen from the side.
pub fn far_picture(id: &str) -> Option<Canvas> {
    let t = grow(id);
    if t.g.far.is_empty() {
        return None;
    }
    const N: usize = 512;
    const F: usize = 3;
    let n = N * F;
    let (w, h) = (t.wide(), t.g.height * 1.05);
    let mut z = vec![f32::NEG_INFINITY; n * n];
    let mut col = vec![[0f32; 3]; n * n];
    let img = leaf(t.g.leaf);
    let bark: C3 = [0.055, 0.045, 0.036];
    for (m, b) in &t.level(0) {
        for tri in b.idx.chunks_exact(3) {
            let q = [0, 1, 2].map(|k| tri[k] as usize);
            let s = q.map(|i| [(b.pos[i][0] / w * 0.5 + 0.5) * n as f32, (1.0 - b.pos[i][1] / h) * n as f32]);
            let area = (s[1][0] - s[0][0]) * (s[2][1] - s[0][1]) - (s[1][1] - s[0][1]) * (s[2][0] - s[0][0]);
            if area.abs() < 0.01 {
                continue;
            }
            let (lo, hi) = ([0, 1].map(|k| s.iter().map(|p| p[k]).fold(f32::INFINITY, f32::min).floor().max(0.0) as usize), [0, 1].map(|k| (s.iter().map(|p| p[k]).fold(0.0, f32::max).ceil() as usize).min(n)));
            for y in lo[1]..hi[1] {
                for x in lo[0]..hi[0] {
                    let p = [x as f32 + 0.5, y as f32 + 0.5];
                    let e = |a: usize, c: usize| ((s[c][0] - s[a][0]) * (p[1] - s[a][1]) - (s[c][1] - s[a][1]) * (p[0] - s[a][0])) / area;
                    let k = [e(1, 2), e(2, 0), e(0, 1)];
                    if k.iter().any(|x| *x < 0.0) {
                        continue;
                    }
                    let mixv = |f: &dyn Fn(usize) -> f32| k[0] * f(q[0]) + k[1] * f(q[1]) + k[2] * f(q[2]);
                    let depth = mixv(&|i| b.pos[i][2]);
                    if depth <= z[y * n + x] {
                        continue;
                    }
                    let c = if *m == "bark" { bark } else {
                        let (u, w) = (mixv(&|i| b.uv[i][0]), mixv(&|i| b.uv[i][1]));
                        let i = ((w * img.h as f32) as usize).min(img.h - 1) * img.w + ((u * img.w as f32) as usize).min(img.w - 1);
                        if img.alpha[i] < 0.5 {
                            continue;
                        }
                        scale(img.col[i], (0.45 + 0.75 * mixv(&|i| b.ao[i]) * 505.0 / 255.0).min(1.15))
                    };
                    z[y * n + x] = depth;
                    col[y * n + x] = c;
                }
            }
        }
    }
    let mut out = Canvas { wrap: false, ..Canvas::new(N, N, [2.0 * w, h]) };
    let mut mean = [0f32; 3];
    let mut tot = 0.0f32;
    for j in 0..N {
        for i in 0..N {
            let (mut c, mut a) = ([0f32; 3], 0.0f32);
            for y in 0..F {
                for x in 0..F {
                    let k = (j * F + y) * n + i * F + x;
                    if z[k].is_finite() {
                        c = v::add(c, col[k]);
                        a += 1.0;
                    }
                }
            }
            let o = j * N + i;
            out.alpha[o] = a / (F * F) as f32;
            if a > 0.0 {
                out.col[o] = v::mul(c, 1.0 / a);
                mean = v::add(mean, c);
                tot += a;
            }
        }
    }
    let mean = v::mul(mean, 1.0 / tot.max(1.0));
    for o in 0..N * N {
        if out.alpha[o] <= 0.0 {
            out.col[o] = mean;
        }
    }
    Some(out)
}

pub fn plant(id: &str, name: &str) -> Asset {
    let t = grow(id);
    let g = &t.g;
    let big = !g.far.is_empty();
    // small things change over sooner
    let k = if big { 1.0 } else { 0.55 };
    let mut levels = vec![(0.0, t.level(0)), (FEWER * k, t.level(1)), (FEW * k, t.level(2))];
    if big {
        levels.push((CARDS_END * if g.height < 8.0 { 0.6 } else { 1.0 }, t.planes()));
    }
    let mut a = Asset { id: id.into(), name: name.into(), group: "Plants", levels, hits: g.trunk > 0.15, upright: true, plant: true, until: if g.height > 5.0 { 2200.0 } else { 260.0 }, ..Default::default() };
    if g.trunk > 0.0 {
        let q = g.trunk * 1.1;
        a.solid = vec![([-q, 0.0, -q], [q, g.crown.max(3.0), q])];
    }
    if g.form == Form::Hedge {
        a.step = 2.0;
    }
    // the editor's form: a trunk and lumps of green
    let mut trunk = Buf::default();
    if g.trunk > 0.0 {
        trunk.tube(&[([0.0; 3], g.trunk), ([0.0, g.crown + (g.height - g.crown) * 0.3, 0.0], g.trunk * 0.6)], 6, 1.0, false);
    }
    let mut crown = Buf::default();
    match g.form {
        Form::Hedge => crown.block([-0.45, 0.0, -1.0], [0.45, g.height, 1.0], 1.0),
        Form::Spruce => crown.tube(&[([0.0, g.crown, 0.0], g.radius), ([0.0, g.height * 0.5, 0.0], g.radius * 0.6), ([0.0, g.height, 0.0], 0.05)], 9, 1.0, true),
        _ => {
            let mut last = None;
            for c in &t.cards {
                if last != Some(c.clump.0) {
                    last = Some(c.clump.0);
                    let (m, q) = c.clump;
                    let q = q * 1.15;
                    crown.tube(&[(v::add(m, [0.0, -0.75 * q, 0.0]), q * 0.35), (v::add(m, [0.0, -0.2 * q, 0.0]), q * 0.95), (v::add(m, [0.0, 0.35 * q, 0.0]), q * 0.85), (v::add(m, [0.0, 0.85 * q, 0.0]), q * 0.2)], 7, 1.0, true);
                }
            }
        }
    }
    a.preview = Some(vec![([84, 70, 54], trunk), (g.tone, crown)]);
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_has_air_and_gets_lighter_with_distance() {
        for id in ["tree_oak", "tree_beech", "tree_poplar", "tree_small", "tree_pine", "tree_spruce"] {
            let a = plant(id, id);
            let n: Vec<usize> = a.levels.iter().map(|l| l.1.values().map(|b| b.tris()).sum()).collect();
            assert!(n.windows(2).all(|w| w[1] * 2 < w[0] + w[0] / 4) && n[0] < 5200 && n[3] < 30, "{id} {n:?}");
            for b in a.levels.iter().flat_map(|l| l.1.values()) {
                assert!(b.ao.is_empty() || b.ao.len() == b.pos.len());
                assert!(b.nrm.iter().all(|n| (v::len(*n) - 1.0).abs() < 0.01));
            }
            let c = far_picture(id).unwrap();
            let on = c.alpha.iter().filter(|a| **a > 0.5).count() as f32 / c.alpha.len() as f32;
            assert!((0.12..0.75).contains(&on), "{id} covers {on}");
        }
        for (k, most) in [("leaves_broad", 0.36), ("leaves_oak", 0.36), ("leaves_bush", 0.36)] {
            let c = super::super::tex::make(k).unwrap();
            let on = c.alpha.iter().filter(|a| **a > 0.5).count() as f32 / c.alpha.len() as f32;
            assert!(on > 0.15 && on < most, "{k} covers {on}");
        }
    }

    /// A bush stands on its leaves all round, not on a stem.
    #[test]
    fn bushes_reach_the_ground() {
        for n in ["bush", "bush_big"] {
            let a = plant(n, n);
            let (lo, hi) = super::super::library::bounds(&a);
            assert!(lo[1] < 0.12 && hi[1] > 0.8, "{n} {lo:?} {hi:?}");
            let t = grow(n);
            for c in &t.cards {
                let under = t.cards.iter().filter(|q| q.clump.0 == c.clump.0).map(|q| q.from[1]).fold(f32::INFINITY, f32::min);
                assert!(under < 0.2, "{n}: a clump {under} m over the ground");
            }
        }
    }
}
