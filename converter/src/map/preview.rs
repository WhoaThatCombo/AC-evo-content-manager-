//! The picture of a new map for the game's menus: the map itself, seen from
//! above its longest straight, with sun, shade and haze. Rays are cast
//! against the built meshes.

use rayon::prelude::*;

use super::paint::{mix, rgb, scale, C3};
use super::v::{self, smooth, V3};
use crate::io::texture::Image;
use crate::track::bvh::Bvh;
use crate::track::textures::srgb;

/// `colour(payload, point)` = what a hit triangle shows there.
pub fn draw(bvh: &Bvh, colour: &(dyn Fn(u32, V3) -> C3 + Sync), eye: V3, look: V3, w: u32, h: u32) -> Image {
    let f = v::norm(v::sub(look, eye));
    let r = v::norm(v::cross(f, [0.0, 1.0, 0.0]));
    let u = v::cross(r, f);
    let sun = v::norm([-0.55, 0.62, 0.42]);
    let tan = 0.46f32;
    let sky = |d: V3| -> C3 {
        let t = d[1].max(0.0);
        let c = mix(rgb(0xc6d6e2), rgb(0x3f76b8), t.powf(0.55) * 1.15);
        // a few clouds
        let k = if d[1] > 0.03 { let p = [d[0] / d[1] * 1.3, d[2] / d[1] * 1.3]; smooth(0.12, 0.5, v::fbm(p[0], p[1], 5, 601)) * smooth(0.03, 0.2, d[1]) } else { 0.0 };
        mix(c, [0.86, 0.88, 0.9], 0.75 * k)
    };
    let shade = |x: f32, y: f32| -> C3 {
        let (sx, sy) = ((x / w as f32 * 2.0 - 1.0) * tan * w as f32 / h as f32, (1.0 - y / h as f32 * 2.0) * tan);
        let d = v::norm(v::add(f, v::add(v::mul(r, sx), v::mul(u, sy))));
        let Some(hit) = bvh.hit(eye, d, 0.5, 9000.0) else { return sky(d) };
        let p = v::mad(eye, d, hit.t);
        let n = if v::dot(hit.normal, d) > 0.0 { v::mul(hit.normal, -1.0) } else { hit.normal };
        let a = colour(hit.payload, p);
        let lit = v::dot(n, sun).max(0.0);
        let shadow = lit > 0.0 && bvh.hit(v::mad(p, n, 0.12), sun, 0.05, 600.0).is_some();
        let l = [2.5, 2.35, 2.05].map(|c| c * if shadow { 0.0 } else { lit });
        let amb = [0.46, 0.55, 0.70].map(|c| c * (0.6 + 0.4 * n[1]));
        let c = [0, 1, 2].map(|k| a[k] * (l[k] + amb[k]));
        mix(c, sky([d[0], 0.03, d[2]]), 1.0 - (-hit.t / 5200.0).exp())
    };
    let px: Vec<u8> = (0..(w * h) as usize).into_par_iter().flat_map_iter(|i| {
        let (x, y) = ((i as u32 % w) as f32, (i as u32 / w) as f32);
        let (a, b) = (shade(x + 0.25, y + 0.3), shade(x + 0.75, y + 0.7));
        let c = scale([a[0] + b[0], a[1] + b[1], a[2] + b[2]], 0.5);
        // a soft shoulder instead of clipped whites
        let t = c.map(|x| { let x = x * 1.05; srgb((x * (1.0 + x / 6.0) / (1.0 + x) * 1.35).clamp(0.0, 1.0)) });
        [t[0], t[1], t[2], 255]
    }).collect();
    Image { w, h, px }
}
