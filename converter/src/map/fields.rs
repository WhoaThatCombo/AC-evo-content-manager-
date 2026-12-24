//! Fields: outlines with a crop, drawn into the ground's picture in rows.
//! They end where a road's verge, a yard or a garden begins.

use super::paint::{mix, rgb, scale, C3};
use super::project::Project;
use super::v::{self, fbm, noise, smooth, V3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Crop {
    Wheat,
    Barley,
    Maize,
    Rape,
    Plough,
    Potatoes,
    Stubble,
    Meadow,
}

impl Crop {
    pub fn of(s: &str) -> Crop {
        match s {
            "wheat" => Crop::Wheat,
            "barley" => Crop::Barley,
            "maize" | "corn" => Crop::Maize,
            "rape" => Crop::Rape,
            "plough" | "ploughed" => Crop::Plough,
            "potatoes" => Crop::Potatoes,
            "stubble" => Crop::Stubble,
            _ => Crop::Meadow,
        }
    }
    /// The ground kind it counts as (terrain.rs).
    pub fn kind(self) -> u8 {
        match self { Crop::Plough | Crop::Potatoes => 2, Crop::Meadow => 0, _ => 1 }
    }
}

pub struct Field {
    poly: Vec<V3>,
    pub crop: Crop,
    /// across the rows
    across: [f32; 2],
    seed: u32,
    lo: [f32; 2],
    hi: [f32; 2],
}

/// `field` objects: `points`, `crop`, `yaw` = the way of the rows.
pub fn read(p: &Project) -> Vec<Field> {
    p.of_kind("field").filter_map(|o| {
        let poly = o.points("points");
        if poly.len() < 3 {
            return None;
        }
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for q in &poly {
            lo = [lo[0].min(q[0]), lo[1].min(q[2])];
            hi = [hi[0].max(q[0]), hi[1].max(q[2])];
        }
        let l = v::left_of(v::heading(o.yaw));
        Some(Field { poly, crop: Crop::of(o.s("crop").unwrap_or("")), across: [l[0], l[2]], seed: crate::ids::fnv1a64(&o.id) as u32 & 0xffff, lo, hi })
    }).collect()
}

impl Field {
    /// Metres inside its edge (negative outside).
    pub fn depth(&self, x: f32, z: f32) -> f32 {
        if x < self.lo[0] || x > self.hi[0] || z < self.lo[1] || z > self.hi[1] || !v::inside(&self.poly, x, z) {
            return -1.0;
        }
        let n = self.poly.len();
        (0..n).map(|i| {
            let (p, q) = (self.poly[i], self.poly[(i + 1) % n]);
            let (dx, dz) = (q[0] - p[0], q[2] - p[2]);
            let t = (((x - p[0]) * dx + (z - p[2]) * dz) / (dx * dx + dz * dz).max(1e-6)).clamp(0.0, 1.0);
            (x - p[0] - dx * t).hypot(z - p[2] - dz * t)
        }).fold(f32::INFINITY, f32::min)
    }

    /// Its colour at a point.
    pub fn colour(&self, x: f32, z: f32) -> C3 {
        let s = self.seed;
        // rows waver a little
        let w = x * self.across[0] + z * self.across[1] + 0.35 * noise(x / 34.0, z / 34.0, s);
        let big = fbm(x / 60.0, z / 60.0, 4, s + 1);
        let small = noise(x / 1.3, z / 1.3, s + 2);
        let row = |wide: f32| (w / wide * std::f32::consts::TAU).cos() * 0.5 + 0.5;
        // the tractor's lanes, 18 m apart, two wheels each
        let q = (w / 18.0).rem_euclid(1.0) * 18.0;
        let lane = smooth(0.55, 0.2, (q - 8.0).abs()).max(smooth(0.55, 0.2, (q - 9.9).abs()));
        let t = 1.0 + 0.13 * big + 0.07 * small;
        let soil = scale(rgb(0x6b5740), 1.0 + 0.12 * big + 0.1 * small);
        match self.crop {
            Crop::Wheat => mix(scale(rgb(0x94814b), t * (0.96 + 0.04 * row(3.0))), scale(rgb(0x6d5c38), t), 0.75 * lane),
            Crop::Barley => mix(scale(rgb(0x767b4a), t * (0.96 + 0.04 * row(3.0))), scale(rgb(0x55552f), t), 0.75 * lane),
            Crop::Maize => mix(scale(rgb(0x46592a), t), scale(rgb(0x35401f), t), 0.6 * row(2.4)),
            Crop::Rape => mix(scale(rgb(0x9c9234), t), scale(rgb(0x5f6a2c), t), (0.18 + 0.6 * lane + 0.25 * big).clamp(0.0, 0.9)),
            Crop::Plough => scale(soil, 0.80 + 0.28 * row(2.6)),
            Crop::Potatoes => mix(soil, scale(rgb(0x46582c), t), smooth(0.35, 0.65, row(2.4) + 0.12 * small)),
            Crop::Stubble => mix(scale(rgb(0x8d7f56), t), scale(rgb(0x77684a), t), 0.35 * row(5.0) + 0.25 * small.abs()),
            Crop::Meadow => {
                // mown in strips, up and down
                let up = smooth(-0.12, 0.12, (w / 12.0 * std::f32::consts::TAU).sin());
                scale(mix(rgb(0x55673a), rgb(0x647544), up), t)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_has_an_inside_and_rows() {
        let mut p = Project::default();
        p.objects.push(serde_json::from_str(r#"{"id":"f","kind":"field","pos":[0,0,0],"yaw":0,"crop":"plough","points":[[0,0,0],[60,0,0],[60,0,40],[0,0,40]]}"#).unwrap());
        let f = &read(&p)[0];
        assert!(f.depth(-1.0, 5.0) < 0.0 && (f.depth(30.0, 6.0) - 6.0).abs() < 1e-3);
        assert_eq!(f.crop.kind(), 2);
        let l: Vec<f32> = (0..40).map(|k| crate::map::paint::luma(f.colour(20.0 + k as f32 * 0.25, 20.0))).collect();
        assert!(l.iter().cloned().fold(0.0, f32::max) > 1.15 * l.iter().cloned().fold(1.0, f32::min));
    }
}
