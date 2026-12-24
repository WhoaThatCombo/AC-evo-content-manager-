//! Pictures made from numbers: the tools the builder's own textures are
//! drawn with. Every picture repeats without a seam; colours are linear,
//! heights in metres (they become the normal map).

use rayon::prelude::*;

use super::v::Rng;
use crate::io::texture::Image;
use crate::track::textures::srgb;

pub type C3 = [f32; 3];

/// A picture with its relief and roughness.
#[derive(Clone)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    /// metres one picture covers across and down
    pub size: [f32; 2],
    pub col: Vec<C3>,
    pub hgt: Vec<f32>,
    pub rgh: Vec<f32>,
    pub alpha: Vec<f32>,
    /// strokes leaving one side come in at the other
    pub wrap: bool,
}

/// Noise that repeats every `period` cells, -1..1.
pub fn tnoise(x: f32, y: f32, px: i32, py: i32, seed: u32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (x - xi, y - yi);
    let h = |i: i32, j: i32| -> f32 {
        let (i, j) = (i.rem_euclid(px.max(1)) as u64, j.rem_euclid(py.max(1)) as u64);
        let mut n = i.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ j.wrapping_mul(0xc2b2_ae3d_27d4_eb4f) ^ (seed as u64).wrapping_mul(0x1656_67b1_9e37_79f9);
        n = (n ^ (n >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        n ^= n >> 31;
        (n & 0xffff) as f32 / 32767.5 - 1.0
    };
    let s = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (i, j) = (xi as i32, yi as i32);
    let (a, b, c, d) = (h(i, j), h(i + 1, j), h(i, j + 1), h(i + 1, j + 1));
    let (u, w) = (s(fx), s(fy));
    a + (b - a) * u + (c - a) * w + (a - b - c + d) * u * w
}

/// Several octaves of repeating noise; `cells` across the picture (u, v 0..1).
pub fn tfbm(u: f32, v: f32, cells: [i32; 2], octaves: u32, seed: u32) -> f32 {
    let (mut a, mut s, mut t) = (1.0, 0.0, 0.0);
    let mut c = cells;
    for o in 0..octaves {
        s += a * tnoise(u * c[0] as f32, v * c[1] as f32, c[0], c[1], seed.wrapping_add(o * 71));
        t += a;
        a *= 0.55;
        c = [c[0] * 2, c[1] * 2];
    }
    s / t
}

/// Distance to the nearest and second nearest scattered point (in cells)
/// and the nearest one's number.
pub fn cells(u: f32, v: f32, n: [i32; 2], seed: u32) -> (f32, f32, u32) {
    let (x, y) = (u * n[0] as f32, v * n[1] as f32);
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (mut a, mut b, mut id) = (9.0f32, 9.0f32, 0u32);
    for j in -1..=1 {
        for i in -1..=1 {
            let (ci, cj) = ((xi + i).rem_euclid(n[0]) as u32, (yi + j).rem_euclid(n[1]) as u32);
            let mut r = Rng::new(((ci as u64) << 32 | cj as u64) ^ ((seed as u64) << 17));
            let (px, py) = ((xi + i) as f32 + r.range(0.1, 0.9), (yi + j) as f32 + r.range(0.1, 0.9));
            let d = ((px - x).powi(2) + (py - y).powi(2)).sqrt();
            if d < a {
                b = a;
                a = d;
                id = (r.next() >> 32) as u32;
            } else if d < b {
                b = d;
            }
        }
    }
    (a, b, id)
}

pub fn mix(a: C3, b: C3, t: f32) -> C3 {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
pub fn scale(a: C3, k: f32) -> C3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn luma(c: C3) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}
/// An sRGB colour as people write it, 0xrrggbb.
pub fn rgb(x: u32) -> C3 {
    [16, 8, 0].map(|s| crate::track::textures::lin((x >> s) as u8))
}
/// A number 0..1 from an id.
pub fn chance(id: u32, k: u32) -> f32 {
    Rng::new((id as u64) << 8 | k as u64).f()
}

impl Canvas {
    pub fn new(w: usize, h: usize, size: [f32; 2]) -> Canvas {
        Canvas { w, h, size, col: vec![[0.0; 3]; w * h], hgt: vec![0.0; w * h], rgh: vec![0.8; w * h], alpha: vec![1.0; w * h], wrap: true }
    }

    /// Fill from a function of (u, v): colour, height (m), roughness, alpha.
    pub fn fill(mut self, f: impl Fn(f32, f32) -> (C3, f32, f32, f32) + Sync) -> Canvas {
        let (w, h) = (self.w, self.h);
        let px: Vec<(C3, f32, f32, f32)> = (0..w * h).into_par_iter().map(|i| f(((i % w) as f32 + 0.5) / w as f32, ((i / w) as f32 + 0.5) / h as f32)).collect();
        for (i, p) in px.into_iter().enumerate() {
            self.col[i] = p.0;
            self.hgt[i] = p.1;
            self.rgh[i] = p.2;
            self.alpha[i] = p.3;
        }
        self
    }

    /// Change every texel: (u, v, index) with its values.
    pub fn each(&mut self, f: impl Fn(f32, f32, &mut C3, &mut f32, &mut f32, &mut f32) + Sync) {
        let (w, h) = (self.w, self.h);
        self.col.par_iter_mut().zip(&mut self.hgt).zip(&mut self.rgh).zip(&mut self.alpha).enumerate().for_each(|(i, (((c, z), r), a))| {
            f(((i % w) as f32 + 0.5) / w as f32, ((i / w) as f32 + 0.5) / h as f32, c, z, r, a);
        });
    }

    fn at(&self, x: i64, y: i64) -> usize {
        y.rem_euclid(self.h as i64) as usize * self.w + x.rem_euclid(self.w as i64) as usize
    }

    /// Set the texels a stroke covers, higher things over lower ones.
    /// `f(along 0..1, across -1..1)` = colour, height, or None.
    pub fn stroke(&mut self, a: [f32; 2], b: [f32; 2], half: f32, f: impl Fn(f32, f32) -> Option<(C3, f32)>) {
        let (sx, sy) = (self.w as f32 / self.size[0], self.h as f32 / self.size[1]);
        // metres -> texels
        let (ax, ay, bx, by) = (a[0] * sx, a[1] * sy, b[0] * sx, b[1] * sy);
        let r = half * sx.max(sy) + 1.0;
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l2 = (dx * dx + dy * dy).max(1e-12);
        let l = l2.sqrt();
        for y in (ay.min(by) - r).floor() as i64..=(ay.max(by) + r).ceil() as i64 {
            for x in (ax.min(bx) - r).floor() as i64..=(ax.max(bx) + r).ceil() as i64 {
                let (px, py) = ((x as f32 + 0.5) / sx - a[0], (y as f32 + 0.5) / sy - a[1]);
                let t = (px * dx + py * dy) / l2;
                let d = (px * dy - py * dx) / l;
                if !(0.0..=1.0).contains(&t) || d.abs() > half {
                    continue;
                }
                if !self.wrap && (x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64) {
                    continue;
                }
                if let Some((c, z)) = f(t, d / half) {
                    let i = self.at(x, y);
                    if z >= self.hgt[i] {
                        self.hgt[i] = z;
                        self.col[i] = c;
                    }
                }
            }
        }
    }

    /// A stone: an uneven dome of radius `r` and height `z` (metres) lying
    /// on `base`.
    pub fn stone(&mut self, at: [f32; 2], r: f32, z: f32, base: f32, c: C3, seed: u32) {
        let (sx, sy) = (self.w as f32 / self.size[0], self.h as f32 / self.size[1]);
        let (cx, cy) = (at[0] * sx, at[1] * sy);
        let m = r * 1.35;
        let mut g = Rng::new(seed as u64 ^ 0x5bd1);
        let (p1, p2, p3) = (g.range(0.0, 6.28), g.range(0.0, 6.28), g.range(0.0, 6.28));
        let (e, tilt) = (g.range(0.75, 1.25), [g.range(-0.35, 0.35), g.range(-0.35, 0.35)]);
        for y in (cy - m * sy).floor() as i64..=(cy + m * sy).ceil() as i64 {
            for x in (cx - m * sx).floor() as i64..=(cx + m * sx).ceil() as i64 {
                let (px, py) = (((x as f32 + 0.5) / sx - at[0]) * e, ((y as f32 + 0.5) / sy - at[1]) / e);
                let a = py.atan2(px);
                let edge = r * (1.0 + 0.16 * (2.0 * a + p1).sin() + 0.1 * (3.0 * a + p2).sin() + 0.05 * (5.0 * a + p3).sin());
                let d = (px * px + py * py).sqrt() / edge;
                if d >= 1.0 {
                    continue;
                }
                let dome = (1.0 - d.powf(3.2)).powf(0.6);
                let hh = base + z * dome * (1.0 + tilt[0] * px / r + tilt[1] * py / r);
                let i = self.at(x, y);
                if hh >= self.hgt[i] {
                    self.hgt[i] = hh;
                    self.col[i] = scale(c, 0.62 + 0.38 * dome);
                }
            }
        }
    }

    /// A crack or a joint: darkens and digs along a line of points (metres).
    pub fn groove(&mut self, line: &[[f32; 2]], half: f32, depth: f32, c: C3, strength: f32) {
        let (sx, sy) = (self.w as f32 / self.size[0], self.h as f32 / self.size[1]);
        for w in line.windows(2) {
            let (a, b) = (w[0], w[1]);
            let r = half + 1.0 / sx.min(sy);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let l2 = (dx * dx + dy * dy).max(1e-12);
            for y in ((a[1].min(b[1]) - r) * sy).floor() as i64..=((a[1].max(b[1]) + r) * sy).ceil() as i64 {
                for x in ((a[0].min(b[0]) - r) * sx).floor() as i64..=((a[0].max(b[0]) + r) * sx).ceil() as i64 {
                    let (px, py) = ((x as f32 + 0.5) / sx - a[0], (y as f32 + 0.5) / sy - a[1]);
                    let t = ((px * dx + py * dy) / l2).clamp(0.0, 1.0);
                    let d = ((px - dx * t).powi(2) + (py - dy * t).powi(2)).sqrt();
                    let k = (1.0 - ((d - half) * sx.min(sy)).max(0.0)).clamp(0.0, 1.0) * strength;
                    if k > 0.0 {
                        let i = self.at(x, y);
                        self.col[i] = mix(self.col[i], c, k);
                        self.hgt[i] = self.hgt[i].min(-depth * k);
                    }
                }
            }
        }
    }

    pub fn mean(&self) -> C3 {
        let n = self.col.len() as f64;
        let mut s = [0f64; 3];
        let mut w = 0f64;
        for (c, a) in self.col.iter().zip(&self.alpha) {
            for k in 0..3 {
                s[k] += (c[k].clamp(0.0, 1.0) * a) as f64;
            }
            w += *a as f64;
        }
        let _ = n;
        s.map(|x| (x / w.max(1e-9)) as f32)
    }

    /// Scale the colours to a mean brightness.
    pub fn level(&mut self, luma_to: f32) {
        for _ in 0..3 {
            let k = luma_to / luma(self.mean()).max(1e-5);
            self.col.par_iter_mut().for_each(|c| *c = scale(*c, k).map(|x| x.min(1.0)));
        }
    }

    /// Take out what is lighter or darker over larger parts of the picture:
    /// laid side by side a thousand times, such parts line up into stripes
    /// one sees from far. `n` = parts to a side.
    pub fn even(&mut self, n: usize) {
        for _ in 0..2 {
            let mean = luma(self.mean()).max(1e-5);
            let mut s = vec![(0f64, 0u32); n * n];
            let at = |i: usize, w: usize, h: usize| ((i / w) * n / h) * n + (i % w) * n / w;
            for (i, c) in self.col.iter().enumerate() {
                let k = at(i, self.w, self.h);
                s[k].0 += luma(*c) as f64;
                s[k].1 += 1;
            }
            let g: Vec<f32> = s.iter().map(|x| mean / ((x.0 / x.1.max(1) as f64) as f32).max(1e-5)).collect();
            let (w, h) = (self.w, self.h);
            self.col.par_iter_mut().enumerate().for_each(|(i, c)| {
                let (x, y) = (((i % w) as f32 + 0.5) / w as f32 * n as f32 - 0.5, ((i / w) as f32 + 0.5) / h as f32 * n as f32 - 0.5);
                let (a, b) = (x.floor(), y.floor());
                let (fx, fy) = (x - a, y - b);
                let q = |i: f32, j: f32| g[(j as i32).rem_euclid(n as i32) as usize * n + (i as i32).rem_euclid(n as i32) as usize];
                let k = (q(a, b) * (1.0 - fx) + q(a + 1.0, b) * fx) * (1.0 - fy) + (q(a, b + 1.0) * (1.0 - fx) + q(a + 1.0, b + 1.0) * fx) * fy;
                *c = scale(*c, k);
            });
        }
    }

    pub fn mean_rough(&self) -> f32 {
        self.rgh.iter().sum::<f32>() / self.rgh.len() as f32
    }

    pub fn albedo(&self, alpha: bool) -> Image {
        let px = self.col.par_iter().zip(&self.alpha).flat_map_iter(|(c, a)| [srgb(c[0].clamp(0.0, 1.0)), srgb(c[1].clamp(0.0, 1.0)), srgb(c[2].clamp(0.0, 1.0)), if alpha { (a.clamp(0.0, 1.0) * 255.0).round() as u8 } else { 255 }]).collect();
        Image { w: self.w as u32, h: self.h as u32, px }
    }

    /// The normal map of the relief (green tilts up the picture, as the
    /// game's do); `k` strengthens it.
    pub fn normal(&self, k: f32) -> Image {
        let (dx, dy) = (self.size[0] / self.w as f32, self.size[1] / self.h as f32);
        let (w, h) = (self.w as i64, self.h as i64);
        let px: Vec<u8> = (0..w * h).into_par_iter().flat_map_iter(|i| {
            let (x, y) = (i % w, i / w);
            let z = |a: i64, b: i64| self.hgt[self.at(x + a, y + b)];
            let gx = (z(1, 0) - z(-1, 0)) / (2.0 * dx) * k;
            let gy = (z(0, 1) - z(0, -1)) / (2.0 * dy) * k;
            let l = (gx * gx + gy * gy + 1.0).sqrt();
            let e = |v: f32| ((v * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
            [e(-gx / l), e(gy / l), e(1.0 / l), 255]
        }).collect();
        Image { w: self.w as u32, h: self.h as u32, px }
    }

    pub fn rough(&self) -> Image {
        let px = self.rgh.par_iter().flat_map_iter(|r| { let v = (r.clamp(0.0, 1.0) * 255.0).round() as u8; [v, v, v, 255] }).collect();
        Image { w: self.w as u32, h: self.h as u32, px }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_and_normals() {
        for k in 0..20 {
            let t = k as f32 / 20.0;
            assert!((tfbm(0.0, t, [4, 8], 4, 9) - tfbm(1.0, t, [4, 8], 4, 9)).abs() < 1e-3);
        }
        // a ridge across the middle: its upper slope looks up the picture
        let c = Canvas::new(16, 16, [1.0, 1.0]).fill(|_, v| ([0.5; 3], 0.2 - (v - 0.5).abs() * 0.4, 0.8, 1.0));
        let n = c.normal(1.0);
        let g = |y: usize| n.px[(y * 16 + 8) * 4 + 1];
        assert!(g(4) > 140 && g(11) < 116, "{} {}", g(4), g(11));
        let mut c = c;
        c.level(0.3);
        assert!((luma(c.mean()) - 0.3).abs() < 1e-3);
    }
}
