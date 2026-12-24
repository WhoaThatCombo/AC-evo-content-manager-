//! The free roam map: what the game's small map and its big map page show.
//!
//! Game facts (uiresources\js\components.js `FreeroamMapManager`, the Eifel's
//! files, message TerrainChartData):
//! - `<track>.terrainchart` names a folder (f1) of picture tiles, the side of
//!   a level 0 tile in metres (f5.f4 512) and its pixels (f5.f5 1024);
//! - `<folder>\roads_<level>_<x>_<z>.texture`: roads on nothing (the small
//!   map shows only these), and `background_...` the land under them. A tile
//!   covers x .. x + 1 times 512 m x 2^level, x to the right, z down
//!   (checked: 38 of 40 of the Eifel's free roam places lie on a road of its
//!   tiles that way, at most 2 any other way). Tiles without a road are
//!   left out; levels 0 to 6;
//! - a road is a light grey line as wide as the road itself.
//!
//! ⚠ The game's page always loads `content\tracks\eifel\eifel.terrainchart`,
//! whatever the track. For another map to show, that name must lead to its
//! own chart: `ui\free_roam.json` names it (`chart`) for whoever starts the
//! game.

use anyhow::Result;
use rayon::prelude::*;
use std::path::Path;

use super::build::write_file;
use super::paint::C3;
use super::v::{self, V3};
use crate::io::kspkg::Pkg;
use crate::io::pb::{Msg, Val};
use crate::io::texture::{self, Fmt, Image};
use crate::track::textures::srgb;

/// Side of a level 0 tile (m).
const SIDE: f32 = 512.0;
const LEVELS: u32 = 7;
/// Pixels of our tiles (the page stretches them to their place).
const PX: usize = 512;
const ROAD: [u8; 3] = [168, 164, 168];
const STOCK: &str = "content\\tracks\\eifel\\eifel.terrainchart";

pub struct Way {
    pub line: Vec<V3>,
    pub half: f32,
    pub closed: bool,
}

pub fn name(id: &str) -> String {
    format!("{id}.terrainchart")
}

/// Roads of one tile; None when there is none on it.
fn roads(ways: &[Way], x0: f32, z0: f32, side: f32, px: usize) -> Option<Image> {
    let m = side / px as f32;
    let mut a = vec![0u8; px * px];
    let mut any = false;
    for w in ways {
        // never thinner than the eye can follow
        let r = (w.half / m).max(0.75);
        let n = w.line.len();
        for i in 0..if w.closed { n } else { n.saturating_sub(1) } {
            let (p, q) = (w.line[i], w.line[(i + 1) % n]);
            let (p, q) = ([(p[0] - x0) / m, (p[2] - z0) / m], [(q[0] - x0) / m, (q[2] - z0) / m]);
            let lo = [0, 1].map(|k| (p[k].min(q[k]) - r - 1.0).floor().max(0.0));
            let hi = [0, 1].map(|k| (p[k].max(q[k]) + r + 1.0).ceil().min(px as f32));
            if lo[0] >= hi[0] || lo[1] >= hi[1] {
                continue;
            }
            let d = [q[0] - p[0], q[1] - p[1]];
            let l = (d[0] * d[0] + d[1] * d[1]).max(1e-9);
            for j in lo[1] as usize..hi[1] as usize {
                for i in lo[0] as usize..hi[0] as usize {
                    let e = [i as f32 + 0.5 - p[0], j as f32 + 0.5 - p[1]];
                    let t = ((e[0] * d[0] + e[1] * d[1]) / l).clamp(0.0, 1.0);
                    let s = (e[0] - d[0] * t).hypot(e[1] - d[1] * t);
                    let c = ((r + 0.5 - s).clamp(0.0, 1.0) * 255.0) as u8;
                    if c > a[j * px + i] {
                        a[j * px + i] = c;
                        any = true;
                    }
                }
            }
        }
    }
    any.then(|| Image { w: px as u32, h: px as u32, px: a.into_iter().flat_map(|c| [ROAD[0], ROAD[1], ROAD[2], c]).collect() })
}

/// Write the chart of a map: its file beside the scene, its tiles in
/// `generated\chart`. `area`: the land there is, `land` its colour.
/// Returns the number of tiles.
pub fn write(out: &Path, id: &str, ways: &[Way], area: ([f32; 2], [f32; 2]), land: &(dyn Fn(f32, f32) -> C3 + Sync), pkg: Option<&Pkg>, quick: bool) -> Result<usize> {
    let (lo, hi) = area;
    if !(lo[0].is_finite() && hi[0] > lo[0] && hi[1] > lo[1] && hi[0] - lo[0] < 60_000.0 && hi[1] - lo[1] < 60_000.0) {
        return Ok(0);
    }
    let mut jobs: Vec<(u32, i32, i32)> = Vec::new();
    for z in 0..LEVELS {
        let side = SIDE * (1u32 << z) as f32;
        for b in (lo[1] / side).floor() as i32..=((hi[1] - 0.1) / side).floor() as i32 {
            for a in (lo[0] / side).floor() as i32..=((hi[0] - 0.1) / side).floor() as i32 {
                jobs.push((z, a, b));
            }
        }
    }
    // the land once, every 4 m, for all levels
    let (gn, gm) = {
        let l = (hi[0] - lo[0]).max(hi[1] - lo[1]);
        let m = (l / 1024.0).max(4.0);
        ([((hi[0] - lo[0]) / m) as usize + 2, ((hi[1] - lo[1]) / m) as usize + 2], m)
    };
    let raster: Vec<C3> = if quick { Vec::new() } else { (0..gn[0] * gn[1]).into_par_iter().map(|k| land(lo[0] + ((k % gn[0]) as f32 + 0.5) * gm, lo[1] + ((k / gn[0]) as f32 + 0.5) * gm)).collect() };
    let land = |x: f32, z: f32| -> C3 {
        let (u, w) = (((x - lo[0]) / gm - 0.5).clamp(0.0, gn[0] as f32 - 1.001), ((z - lo[1]) / gm - 0.5).clamp(0.0, gn[1] as f32 - 1.001));
        let (a, b) = (u as usize, w as usize);
        let (f, g) = (u - a as f32, w - b as f32);
        let p = |i: usize, j: usize| raster[(b + j) * gn[0] + a + i];
        super::paint::mix(super::paint::mix(p(0, 0), p(1, 0), f), super::paint::mix(p(0, 1), p(1, 1), f), g)
    };
    let made: Vec<Result<usize>> = jobs.par_iter().map(|&(z, a, b)| {
        let side = SIDE * (1u32 << z) as f32;
        let (x0, z0) = (a as f32 * side, b as f32 * side);
        let px = if z < 3 { PX } else { PX / 2 };
        let mut n = 0;
        let mut put = |kind: &str, img: &Image, fmt: Fmt| -> Result<()> {
            let e = texture::encode(img, fmt, true, &format!("{kind}_{z}_{a}_{b}.png"));
            let f = format!("generated\\chart\\{kind}_{z}_{a}_{b}");
            write_file(out, &format!("{f}.texture"), &e.header)?;
            write_file(out, &format!("{f}.texturemips"), &e.mips)?;
            n += 1;
            Ok(())
        };
        if let Some(i) = roads(ways, x0, z0, side, px) {
            put("roads", &i, Fmt::Bc7)?;
        }
        // (the small map shows only the roads)
        if quick {
            return Ok(n);
        }
        let m = side / px as f32;
        let mut rgb = Vec::with_capacity(px * px * 4);
        for j in 0..px {
            for i in 0..px {
                let (x, y) = (x0 + (i as f32 + 0.5) * m, z0 + (j as f32 + 0.5) * m);
                let c = if x > lo[0] && x < hi[0] && y > lo[1] && y < hi[1] { land(x, y).map(|c| c * 0.55) } else { [0.012, 0.042, 0.022] };
                rgb.extend([srgb(c[0].clamp(0.0, 1.0)), srgb(c[1].clamp(0.0, 1.0)), srgb(c[2].clamp(0.0, 1.0)), 255]);
            }
        }
        put("background", &Image { w: px as u32, h: px as u32, px: rgb }, Fmt::Bc1)?;
        Ok(n)
    }).collect();
    let mut n = 0;
    for m in made {
        n += m?;
    }
    // the game's own chart file with our folder and our scene
    let mut c = pkg.and_then(|p| p.find(STOCK).and_then(|e| p.read(e).ok())).and_then(|b| Msg::parse(&b).ok()).unwrap_or_else(|| {
        let mut a = Msg::default();
        a.set_f32(4, SIDE);
        a.set_varint(5, 1024);
        a.set_f32(11, 40960.0);
        let mut c = Msg::default();
        c.push(5, Val::Msg(a));
        c
    });
    own(&mut c, id);
    write_file(out, &name(id), &c.encode())?;
    Ok(n)
}

/// Make a chart file speak of the map `id`.
pub fn own(c: &mut Msg, id: &str) {
    for f in [1, 2, 3, 4] {
        c.remove(f);
    }
    c.set_str(1, &format!("content\\tracks\\{id}\\generated\\chart"));
    let mut g = Msg::default();
    g.set_str(1, &format!("content\\tracks\\{id}\\{id}.scene"));
    c.push(3, Val::Msg(g));
    c.fields.sort_by_key(|f| f.num);
}

/// The land and the roads together need this much room round the roads.
pub fn area(ways: &[Way], margin: f32) -> ([f32; 2], [f32; 2]) {
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in ways.iter().flat_map(|w| &w.line) {
        lo = [lo[0].min(p[0] - margin), lo[1].min(p[2] - margin)];
        hi = [hi[0].max(p[0] + margin), hi[1].max(p[2] + margin)];
    }
    (lo, hi)
}

/// A line thinned out to one point per about 2 m.
pub fn way(line: &[V3], half: f32, closed: bool) -> Way {
    let mut l: Vec<V3> = Vec::new();
    for p in line {
        if l.last().map_or(true, |q| v::flat(*q, *p) > 1.8) {
            l.push(*p);
        }
    }
    Way { line: l, half, closed }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_road_lies_where_it_is() {
        let d = std::env::temp_dir().join("aceconv_map_chart");
        let _ = std::fs::remove_dir_all(&d);
        let w = [way(&[[-100.0, 0.0, 200.0], [300.0, 0.0, 200.0]], 4.0, false)];
        let i = roads(&w, 0.0, 0.0, 512.0, 512).unwrap();
        let a = |x: usize, y: usize| i.px[(y * 512 + x) * 4 + 3];
        assert!(a(5, 200) == 255 && a(150, 198) == 255 && a(150, 208) == 0 && a(320, 200) == 0);
        assert!(roads(&w, 512.0, 0.0, 512.0, 512).is_none());
        let n = write(&d, "t", &w, area(&w, 50.0), &|_, _| [0.1; 3], None, false).unwrap();
        assert!(n > 10, "{n}");
        for f in ["roads_0_-1_0", "roads_0_0_0", "background_0_0_0", "roads_6_-1_0"] {
            assert!(d.join("generated").join("chart").join(format!("{f}.texture")).is_file(), "{f}");
        }
        let c = Msg::parse(&std::fs::read(d.join("t.terrainchart")).unwrap()).unwrap();
        assert_eq!(c.str(1).as_deref(), Some("content\\tracks\\t\\generated\\chart"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
