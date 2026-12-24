//! Small vector helpers of the map builder (f32, x / y up / z).

pub type V3 = [f32; 3];
pub type V2 = [f32; 2];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn mul(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
/// a + b * k
pub fn mad(a: V3, b: V3, k: f32) -> V3 {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn len(a: V3) -> f32 {
    dot(a, a).sqrt()
}
pub fn dist(a: V3, b: V3) -> f32 {
    len(sub(a, b))
}
/// Distance seen from above.
pub fn flat(a: V3, b: V3) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}
pub fn norm(a: V3) -> V3 {
    let l = len(a);
    if l > 1e-12 && l.is_finite() { mul(a, 1.0 / l) } else { [0.0, 1.0, 0.0] }
}
pub fn lerp3(a: V3, b: V3, t: f32) -> V3 {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
/// 0 below a, 1 above b, smooth in between.
pub fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// The left of a heading (up x forward), level.
pub fn left_of(f: V3) -> V3 {
    let l = (f[0] * f[0] + f[2] * f[2]).sqrt().max(1e-9);
    [f[2] / l, 0.0, -f[0] / l]
}
/// The heading of a stored yaw (degrees; 0 looks along +z).
pub fn heading(yaw: f32) -> V3 {
    let r = yaw.to_radians();
    [r.sin(), 0.0, r.cos()]
}
pub fn yaw_of(f: V3) -> f32 {
    f[0].atan2(f[2]).to_degrees()
}
/// A point of a shape standing at `pos`, turned by `yaw`, scaled.
pub fn place(p: V3, pos: V3, yaw: f32, scale: f32) -> V3 {
    let r = yaw.to_radians();
    let (s, c) = (r.sin(), r.cos());
    let q = mul(p, scale);
    [pos[0] + q[0] * c + q[2] * s, pos[1] + q[1], pos[2] - q[0] * s + q[2] * c]
}

/// Is (x, z) inside the outline (even-odd)?
pub fn inside(poly: &[V3], x: f32, z: f32) -> bool {
    let n = poly.len();
    let mut c = false;
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a[2] > z) != (b[2] > z) && x < (b[0] - a[0]) * (z - a[2]) / (b[2] - a[2]) + a[0] {
            c = !c;
        }
        j = i;
    }
    c
}

/// A fixed pseudo-random stream: the same seed gives the same map.
#[derive(Clone)]
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5851_f42d_4c95_7f2d)
    }
    pub fn of(text: &str) -> Rng {
        Rng::new(crate::ids::fnv1a64(text))
    }
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// 0..1
    pub fn f(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }
}

/// Smooth value noise, about -1..1; `seed` picks another field.
pub fn noise(x: f32, z: f32, seed: u32) -> f32 {
    let (xi, zi) = (x.floor(), z.floor());
    let (fx, fz) = (x - xi, z - zi);
    let h = |i: i64, j: i64| -> f32 {
        let mut n = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (j as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f) ^ (seed as u64).wrapping_mul(0x1656_67b1_9e37_79f9);
        n = (n ^ (n >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        n ^= n >> 32;
        (n & 0xffff) as f32 / 32767.5 - 1.0
    };
    let (ux, uz) = (fx * fx * fx * (fx * (fx * 6.0 - 15.0) + 10.0), fz * fz * fz * (fz * (fz * 6.0 - 15.0) + 10.0));
    let (i, j) = (xi as i64, zi as i64);
    lerp(lerp(h(i, j), h(i + 1, j), ux), lerp(h(i, j + 1), h(i + 1, j + 1), ux), uz)
}

/// `octaves` of noise, each half as strong and twice as fine.
pub fn fbm(x: f32, z: f32, octaves: u32, seed: u32) -> f32 {
    let (mut a, mut s, mut t, mut f) = (1.0, 0.0, 0.0, 1.0);
    for o in 0..octaves {
        s += a * noise(x * f, z * f, seed.wrapping_add(o * 101));
        t += a;
        a *= 0.5;
        f *= 2.03;
    }
    s / t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings() {
        // yaw 90 looks along +x; its left is up x forward
        let f = heading(90.0);
        assert!((f[0] - 1.0).abs() < 1e-6 && f[2].abs() < 1e-6);
        assert!((yaw_of(f) - 90.0).abs() < 1e-4);
        assert_eq!(left_of([0.0, 0.0, 1.0]), [1.0, 0.0, 0.0]);
        // a shape's front (+z) turned by yaw 90 points along +x
        let p = place([0.0, 0.0, 2.0], [10.0, 1.0, 5.0], 90.0, 1.0);
        assert!(dist(p, [12.0, 1.0, 5.0]) < 1e-5, "{p:?}");
        let m = crate::track::scene::matrix_of([0.0, 90.0, 0.0]);
        assert!((m[0][2] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn outline_test() {
        let sq = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 0.0, 4.0], [0.0, 0.0, 4.0]];
        assert!(inside(&sq, 2.0, 2.0) && !inside(&sq, 5.0, 2.0));
        let mut r = Rng::new(3);
        assert!((0..100).all(|_| (0.0..1.0).contains(&r.f())));
        assert!(noise(3.3, 9.1, 1).abs() <= 1.0);
    }
}
