//! Fills a new project with what makes a place look lived in: houses with
//! gardens along its streets, fields with hedges between them. The templates
//! use it; everything it puts down is an ordinary object of the project.

use serde_json::{json, Value};

use super::library;
use super::project::{Ground, Object, Project};
use super::roads::{self, surface, Roads};
use super::v::{self, Rng, V3};

/// Ground that is taken: middle, forward, half sizes.
#[derive(Clone, Copy, Debug)]
struct Lot {
    c: [f32; 2],
    f: [f32; 2],
    h: [f32; 2],
}

impl Lot {
    fn out(&self, x: f32, z: f32) -> f32 {
        let d = [x - self.c[0], z - self.c[1]];
        let q = [(d[0] * self.f[1] - d[1] * self.f[0]).abs() - self.h[0], (d[0] * self.f[0] + d[1] * self.f[1]).abs() - self.h[1]];
        if q[0] > 0.0 && q[1] > 0.0 { q[0].hypot(q[1]) } else { q[0].max(q[1]) }
    }
    fn point(&self, u: f32, w: f32) -> [f32; 2] {
        [self.c[0] + self.f[1] * u + self.f[0] * w, self.c[1] - self.f[0] * u + self.f[1] * w]
    }
    fn rim(&self) -> Vec<[f32; 2]> {
        let mut v = Vec::new();
        for k in 0..=6 {
            let t = k as f32 / 3.0 - 1.0;
            v.extend([self.point(t * self.h[0], self.h[1]), self.point(t * self.h[0], -self.h[1]), self.point(self.h[0], t * self.h[1]), self.point(-self.h[0], t * self.h[1])]);
        }
        v
    }
}

pub struct Planter<'a> {
    pub p: &'a mut Project,
    pub g: &'a mut Ground,
    rs: Roads,
    lots: Vec<Lot>,
    /// outlines of the fields so far
    fields: Vec<Vec<V3>>,
    r: Rng,
}

/// What a street is lined with.
pub struct Street<'a> {
    pub road: &'a str,
    /// from .. to in metres along it (to <= 0: from its end)
    pub from: f32,
    pub to: f32,
    pub houses: &'a [&'a str],
    /// metres from the edge of the road to the house front
    pub setback: (f32, f32),
    /// free room between two lots
    pub gap: (f32, f32),
    pub sides: (bool, bool),
    /// gardens with fences, or bare town ground
    pub gardens: bool,
    /// wall to wall, as in a town
    pub joined: bool,
}

impl<'a> Planter<'a> {
    pub fn new(p: &'a mut Project, g: &'a mut Ground, seed: u64) -> Planter<'a> {
        // (as it will be built)
        let mut q = p.clone();
        super::auto::roundabouts(&mut q);
        let rs = roads::build(&q);
        Planter { p, g, rs, lots: Vec::new(), fields: Vec::new(), r: Rng::new(seed) }
    }

    pub fn put(&mut self, kind: &str, x: f32, z: f32, yaw: f32, more: Value) {
        let mut o = Object { id: format!("o{}", self.p.objects.len() + 1), kind: kind.into(), pos: [r2(x), r2(self.g.height(x, z)), r2(z)], yaw: (yaw * 10.0).round() / 10.0, ..Default::default() };
        if let Value::Object(m) = more {
            o.more = m;
        }
        self.p.objects.push(o);
    }
    pub fn prop(&mut self, asset: &str, x: f32, z: f32, yaw: f32) {
        self.put("prop", x, z, yaw, json!({"asset": asset}));
    }
    pub fn row(&mut self, asset: &str, l: &[[f32; 2]], spacing: Option<f32>) {
        let pts: Vec<V3> = l.iter().map(|p| [r2(p[0]), r2(self.g.height(p[0], p[1])), r2(p[1])]).collect();
        let mut m = json!({"asset": asset, "points": pts});
        if let Some(s) = spacing {
            m["spacing"] = json!(s);
        }
        self.put("line_of_props", l[0][0], l[0][1], 0.0, m);
    }
    /// Keep a place free: `w` x `d` metres round a point.
    pub fn keep(&mut self, x: f32, z: f32, yaw: f32, w: f32, d: f32) {
        let f = v::heading(yaw);
        self.lots.push(Lot { c: [x, z], f: [f[0], f[2]], h: [w / 2.0, d / 2.0] });
    }
    /// Metres to the nearest road's edge.
    fn road_out(&self, x: f32, z: f32) -> f32 {
        self.rs.roads.iter().map(|r| { let (s, _) = r.nearest([x, 0.0, z]); let t = r.at(s); v::flat(t.pos, [x, 0.0, z]) - t.half }).fold(1e6, f32::min)
    }
    fn taken(&self, x: f32, z: f32) -> f32 {
        self.lots.iter().map(|l| l.out(x, z)).fold(1e6, f32::min)
    }
    /// Is there `m` metres of room round a point?
    pub fn free(&self, x: f32, z: f32, m: f32) -> bool {
        self.taken(x, z) > m && self.road_out(x, z) > m
    }
    fn on_map(&self, x: f32, z: f32, m: f32) -> bool {
        let h = self.g.hi();
        x > self.g.x0 + m && z > self.g.z0 + m && x < h[0] - m && z < h[1] - m
    }

    /// A big building of its own with its ground kept free.
    pub fn building(&mut self, asset: &str, x: f32, z: f32, yaw: f32, more: Value) {
        let (lo, hi) = library::make(asset).map(|a| library::bounds(&a)).unwrap_or(([-4.0; 3], [4.0; 3]));
        self.keep(x, z, yaw, hi[0] - lo[0] + 5.0, hi[2] - lo[2] + 6.0);
        let mut m = json!({"asset": asset});
        if let (Value::Object(a), Value::Object(b)) = (&mut m, more) {
            a.extend(b);
        }
        self.put("prop", x, z, yaw, m);
    }

    /// Houses along a street. Returns how many.
    pub fn street(&mut self, s: &Street) -> usize {
        let Some(ri) = self.rs.roads.iter().position(|r| r.id == s.road) else { return 0 };
        let r = self.rs.roads[ri].clone();
        let to = if s.to > 0.0 { s.to.min(r.length) } else { r.length + s.to };
        let mut n = 0;
        let mut last = usize::MAX;
        for left in [true, false] {
            if !(if left { s.sides.0 } else { s.sides.1 }) {
                continue;
            }
            let mut at = s.from + if s.joined { 0.0 } else { self.r.range(0.0, 6.0) };
            let mut misses = 0;
            while at < to {
                let mut k = self.r.below(s.houses.len());
                if k == last && s.houses.len() > 1 {
                    k = (k + 1) % s.houses.len();
                }
                let id = s.houses[k];
                let Some(a) = library::make(id) else { return n };
                let (lo, hi) = library::bounds(&a);
                let (w, d) = (hi[0] - lo[0], hi[2] - lo[2]);
                let garden = if s.gardens { self.r.range(3.0, 6.5) } else if s.joined { 0.0 } else { 0.3 };
                let wide = w + 2.0 * garden;
                let mid = at + wide / 2.0;
                if mid + wide / 2.0 > to {
                    break;
                }
                let t = r.at(mid);
                let sg = if left { 1.0 } else { -1.0 };
                let e = surface(&t, sg * t.half, r.race);
                let out = [t.left[0] * sg, t.left[2] * sg];
                let set = self.r.range(s.setback.0, s.setback.1);
                // the house's middle, its front to the street
                let behind = set + hi[2];
                let c = [e[0] + out[0] * behind, e[2] + out[1] * behind];
                let f = [-out[0], -out[1]];
                let yard = if s.gardens { self.r.range(8.0, 15.0) } else { 1.0 };
                // the lot: from 1.9 m beside the road to the back of the garden
                let (near, deep) = (1.9, set + d + yard);
                let lm = (near + deep) / 2.0;
                let lot = Lot { c: [e[0] + out[0] * lm, e[2] + out[1] * lm], f, h: [wide / 2.0, (deep - near) / 2.0] };
                let rim = lot.rim();
                let hs: Vec<f32> = rim.iter().map(|q| self.g.height(q[0], q[1])).collect();
                let steep = hs.iter().fold(f32::NEG_INFINITY, |a, x| a.max(*x)) - hs.iter().fold(f32::INFINITY, |a, x| a.min(*x));
                // (joined houses may touch)
                let clear = if s.joined { -0.15 } else { 0.8 };
                let ok = !self.lots.iter().any(|l| l.rim().iter().any(|q| lot.out(q[0], q[1]) < clear - 0.6)) && rim.iter().all(|q| self.on_map(q[0], q[1], 15.0) && self.taken(q[0], q[1]) > clear && self.road_out(q[0], q[1]) > 1.7) && self.taken(lot.c[0], lot.c[1]) > 0.8 && steep < 0.24 * (wide + deep) / 2.0 + 1.0;
                if !ok {
                    at += if s.joined { 1.0 } else { 4.0 };
                    misses += 1;
                    if misses > 400 { break; }
                    continue;
                }
                last = k;
                self.lots.push(lot);
                n += 1;
                let yaw = v::yaw_of([f[0], 0.0, f[1]]);
                let side = if self.r.f() < 0.5 { 1.0f32 } else { -1.0 };
                // beside the house when there is room, else to its door
                let u = side * (w / 2.0 + garden - 1.9);
                let drive = s.gardens && garden > 3.6 && self.r.f() < 0.8;
                let mut m = json!({"asset": id});
                if !s.gardens {
                    // paved to the street
                    m["ground"] = json!("concrete");
                    let lane = if super::street::parking(&r) { super::street::PARK } else { 0.0 };
                    m["apron"] = json!(r2((set - 1.4 - lane).max(0.0)));
                }
                if drive {
                    m["drive"] = json!(if self.r.f() < 0.6 { "gravel" } else { "asphalt" });
                    m["drive_at"] = json!(r2(u + (lo[0] + hi[0]) * 0.5));
                }
                self.put("prop", c[0], c[1], yaw, m);
                if s.gardens {
                    self.garden(&lot, wide, deep - near, set - near, d, w, drive.then_some(u), yaw);
                }
                at = mid + wide / 2.0 + self.r.range(s.gap.0, s.gap.1);
            }
        }
        n
    }

    /// Fences, trees and small things of one garden. `front`: from the lot's
    /// front edge to the house, `d`, `w` = the house.
    #[allow(clippy::too_many_arguments)]
    fn garden(&mut self, lot: &Lot, wide: f32, deep: f32, front: f32, d: f32, w: f32, drive: Option<f32>, yaw: f32) {
        let hw = wide / 2.0 - 0.3;
        // (a, b): metres to the left and forward from the lot's middle
        let q = |u: f32, k: f32| lot.point(u, k);
        let (zf, zb) = (deep / 2.0 - 0.2, -deep / 2.0 + 0.3);
        let fence = ["hedge", "picket_fence", "garden_wall", "hedge", "fence_wood", ""][self.r.below(6)];
        if !fence.is_empty() {
            // the row's front looks to its left: out of the garden
            let gap = drive.map(|u| (u - 1.9, u + 1.9)).unwrap_or((-1.0, 1.0));
            for (a, b) in [(-hw, gap.0), (gap.1, hw)] {
                if b - a > 2.2 {
                    self.row(fence, &[q(b, zf), q(a, zf)], None);
                }
            }
            self.row(fence, &[q(-hw, zf - 0.4), q(-hw, zb)], None);
            if self.r.f() < 0.6 {
                self.row(fence, &[q(hw, zb), q(hw, zf - 0.4)], None);
            }
            if self.r.f() < 0.6 {
                let id = if self.r.f() < 0.5 { "hedge" } else { fence };
                self.row(id, &[q(-hw, zb), q(hw, zb)], None);
            }
        }
        let back = zf - front - d;
        let room = back - zb;
        for _ in 0..1 + self.r.below(3) {
            let id = ["tree_small", "tree_small", "bush_big", "tree_oak", "bush"][self.r.below(5)];
            let need = if id == "tree_oak" { 5.0 } else { 2.2 };
            if room > need + 1.0 {
                let (u, k) = (self.r.range(-hw + need * 0.6, hw - need * 0.6), zb + self.r.range(need * 0.5, room - need * 0.4));
                let c = q(u, k);
                let a = self.r.range(0.0, 360.0);
                self.prop(id, c[0], c[1], a);
            }
        }
        if front > 3.4 && self.r.f() < 0.55 {
            let u = -drive.map_or(1.0, |u| u.signum()) * w * 0.32;
            let c = q(u, zf - front * 0.5);
            let id = ["bush", "garden_bed", "tree_small", "bush"][self.r.below(4)];
            self.prop(id, c[0], c[1], yaw);
        }
        if let Some(u) = drive {
            if self.r.f() < 0.55 {
                let model = ["golf", "bmw_e30", "fiat", "toyota", "audi", "hyundai", "nissan", "van"][self.r.below(8)];
                let c = q(u, zf - front - 1.2);
                let turn = if self.r.f() < 0.5 { 180.0 } else { 0.0 };
                self.put("parked_car", c[0], c[1], yaw + turn, json!({"model": model}));
            }
            let c = q(u - u.signum() * 2.3, zf + 0.1);
            self.prop("letter_box", c[0], c[1], yaw);
        }
        if room > 6.0 {
            let id = ["shed", "log_pile", "garage_small", "bench", ""][self.r.below(5)];
            if !id.is_empty() {
                let u = (hw - 2.6) * if self.r.f() < 0.5 { 1.0 } else { -1.0 };
                let c = q(u, zb + 2.8);
                let turn = if self.r.f() < 0.3 { 180.0 } else { 0.0 };
                self.prop(id, c[0], c[1], yaw + turn);
            }
        }
    }

    /// Cars in a share of the bays of a street to park in.
    pub fn parked(&mut self, road: &str, share: f32) {
        const MODELS: [&str; 12] = ["golf", "audi", "bmw", "bmw_e30", "fiat", "hyundai", "mercedes", "nissan", "toyota", "golf", "fiat", "van"];
        let Some(r) = self.rs.roads.iter().find(|r| r.id == road).cloned() else { return };
        for left in [true, false] {
            for (q, yaw) in super::street::bays(&r, left) {
                let (roll, k, turn) = (self.r.f(), self.r.below(MODELS.len()), self.r.f());
                if roll < share {
                    // most stand the way their side drives
                    let own = left == (self.p.traffic.side == "left");
                    let y = yaw + if own != (turn < 0.1) { 0.0 } else { 180.0 };
                    self.put("parked_car", q[0], q[2], y, json!({"model": MODELS[k]}));
                }
            }
        }
    }

    /// A painted line (street.rs `marking`).
    pub fn line(&mut self, l: &[[f32; 2]], color: &str, width: f32, dash: Option<[f32; 2]>) {
        let pts: Vec<V3> = l.iter().map(|p| [r2(p[0]), r2(self.g.height(p[0], p[1])), r2(p[1])]).collect();
        let mut m = json!({"points": pts, "color": color, "width": width});
        if let Some(d) = dash {
            m["dash"] = json!(d);
        }
        self.put("marking", l[0][0], l[0][1], 0.0, m);
    }
    /// A line round a circle or a part of it (degrees, 0 = +z, on to +x).
    #[allow(clippy::too_many_arguments)]
    pub fn arc(&mut self, x: f32, z: f32, r: f32, from: f32, to: f32, color: &str, width: f32, dash: Option<[f32; 2]>) {
        let n = ((to - from).abs().to_radians() * r / 1.5).ceil().max(6.0) as usize;
        let l: Vec<[f32; 2]> = (0..=n).map(|k| { let a = (from + (to - from) * k as f32 / n as f32).to_radians(); [x + r * a.sin(), z + r * a.cos()] }).collect();
        self.line(&l, color, width, dash);
    }
    /// A box of lines.
    pub fn frame(&mut self, x: f32, z: f32, yaw: f32, w: f32, d: f32, color: &str) {
        let f = v::heading(yaw);
        let q = |u: f32, k: f32| [x + f[2] * u + f[0] * k, z - f[0] * u + f[2] * k];
        self.line(&[q(-w / 2.0, -d / 2.0), q(w / 2.0, -d / 2.0), q(w / 2.0, d / 2.0), q(-w / 2.0, d / 2.0), q(-w / 2.0, -d / 2.0)], color, 0.15, None);
    }

    /// Things along a street's edge every `step` metres, `d` metres out.
    #[allow(clippy::too_many_arguments)]
    pub fn along(&mut self, road: &str, asset: &str, from: f32, to: f32, step: f32, d: f32, left: bool, face_road: bool) {
        let Some(r) = self.rs.roads.iter().find(|r| r.id == road).cloned() else { return };
        let ri = self.rs.roads.iter().position(|x| x.id == road).unwrap();
        let to = if to > 0.0 { to.min(r.length) } else { r.length + to };
        let mut s = from;
        while s < to {
            let t = r.at(s);
            let sg = if left { 1.0 } else { -1.0 };
            let (x, z) = (t.pos[0] + t.left[0] * sg * (t.half + d), t.pos[2] + t.left[2] * sg * (t.half + d));
            if !self.rs.open(ri, left, s) && self.rs.roads.iter().enumerate().all(|(k, o)| k == ri || { let (q, _) = o.nearest([x, 0.0, z]); let t = o.at(q); v::flat(t.pos, [x, 0.0, z]) > t.half + 0.5 }) {
                let y = v::yaw_of([-t.left[0] * sg, 0.0, -t.left[2] * sg]);
                self.prop(asset, x, z, if face_road { y } else { y + 90.0 });
            }
            s += step;
        }
    }

    /// Fields in a patchwork over an outline, hedges and trees between some
    /// of them. `yaw` = the way the patchwork lies.
    pub fn farmland(&mut self, area: &[[f32; 2]], yaw: f32, size: (f32, f32), woods: &[Vec<[f32; 2]>]) -> usize {
        const CROPS: [&str; 10] = ["wheat", "barley", "maize", "rape", "plough", "meadow", "potatoes", "wheat", "stubble", "meadow"];
        let f = v::heading(yaw);
        let to = |u: f32, w: f32| [f[2] * u + f[0] * w, -f[0] * u + f[2] * w];
        let from = |p: [f32; 2]| [p[0] * f[2] - p[1] * f[0], p[0] * f[0] + p[1] * f[2]];
        let poly: Vec<V3> = area.iter().map(|p| [p[0], 0.0, p[1]]).collect();
        let wood: Vec<Vec<V3>> = woods.iter().map(|w| w.iter().map(|p| [p[0], 0.0, p[1]]).collect()).collect();
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for p in area {
            let q = from(*p);
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        let mut n = 0;
        let mut w = lo[1];
        while w < hi[1] {
            let dw = size.1 * self.r.range(0.75, 1.3);
            let mut u = lo[0] - self.r.range(0.0, size.0 * 0.6);
            while u < hi[0] {
                let du = size.0 * self.r.range(0.6, 1.5);
                let (roll, crop, hedge, seed) = (self.r.f(), self.r.below(CROPS.len()), self.r.f(), self.r.f());
                let (a, b) = ([u + 2.5, w + 2.5], [u + du - 2.5, w + dw - 2.5]);
                u += du;
                // a raster over it: on the map, in the area, no wood, not too steep
                let mut steep = 0.0f32;
                let mut ok = roll < 0.92;
                for i in 0..=4 {
                    for j in 0..=4 {
                        let c = to(v::lerp(a[0], b[0], i as f32 / 4.0), v::lerp(a[1], b[1], j as f32 / 4.0));
                        if !ok || !self.on_map(c[0], c[1], 6.0) || !v::inside(&poly, c[0], c[1]) || wood.iter().any(|w| v::inside(w, c[0], c[1])) || self.taken(c[0], c[1]) < 1.5 || self.fields.iter().any(|f| v::inside(f, c[0], c[1])) {
                            ok = false;
                            break;
                        }
                        let s = [self.g.height(c[0] + 6.0, c[1]) - self.g.height(c[0] - 6.0, c[1]), self.g.height(c[0], c[1] + 6.0) - self.g.height(c[0], c[1] - 6.0)];
                        steep = steep.max(s[0].hypot(s[1]) / 12.0);
                    }
                }
                if !ok || steep > 0.24 {
                    continue;
                }
                let k = if steep > 0.14 { "meadow" } else { CROPS[crop] };
                // the corners a little off, as real ones are
                let mut j = || self.r.range(-2.0, 2.0);
                let c: Vec<[f32; 2]> = [[a[0], a[1]], [b[0], a[1]], [b[0], b[1]], [a[0], b[1]]].iter().map(|q| to(q[0] + j(), q[1] + j())).collect();
                let pts: Vec<V3> = c.iter().map(|p| [r2(p[0]), r2(self.g.height(p[0], p[1])), r2(p[1])]).collect();
                let rows = yaw + if du > dw { 90.0 } else { 0.0 };
                self.fields.push(pts.clone());
                self.put("field", c[0][0], c[0][1], rows, json!({"crop": k, "points": pts}));
                n += 1;
                // a hedge along two of its sides, broken at roads
                for (s, (p, q)) in [(to(a[0] - 2.5, a[1]), to(a[0] - 2.5, b[1])), (to(a[0], b[1] + 2.5), to(b[0], b[1] + 2.5))].into_iter().enumerate() {
                    if hedge > 0.62 - 0.25 * s as f32 {
                        self.hedge(p, q, seed + s as f32);
                    }
                }
            }
            w += dw;
        }
        n
    }

    /// Bushes, hedge and a few trees between two points, not on roads or lots.
    fn hedge(&mut self, a: [f32; 2], b: [f32; 2], seed: f32) {
        let l = (b[0] - a[0]).hypot(b[1] - a[1]);
        let at = |d: f32| [a[0] + (b[0] - a[0]) * d / l, a[1] + (b[1] - a[1]) * d / l];
        let mut run: Vec<[f32; 2]> = Vec::new();
        let n = (l / 4.0) as usize;
        for k in 0..=n + 1 {
            let q = at((k as f32 * 4.0).min(l));
            let free = k <= n && self.road_out(q[0], q[1]) > 5.0 && self.taken(q[0], q[1]) > 2.0 && v::noise(q[0] / 17.0, q[1] / 17.0, (seed * 1000.0) as u32) > -0.45;
            if free {
                run.push(q);
            } else {
                if run.len() > 3 {
                    let pts = std::mem::take(&mut run);
                    self.row("hedge", &pts, None);
                    let trees = self.r.below(3);
                    for _ in 0..trees {
                        let c = pts[self.r.below(pts.len())];
                        let id = ["tree_oak", "tree_beech", "tree_small", "tree_poplar"][self.r.below(4)];
                        let y = self.r.range(0.0, 360.0);
                        self.prop(id, c[0], c[1], y);
                    }
                }
                run.clear();
            }
        }
    }
}

fn r2(x: f32) -> f32 {
    (x * 100.0).round() / 100.0
}
