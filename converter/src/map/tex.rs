//! The builder's own surfaces: ground, roads, paint, building materials,
//! bark and leaves, all drawn by code (paint.rs). `make(name)` gives one.
//!
//! Ground details (`det_*`) carry the pattern only, near grey: the colour of
//! the ground comes from the map's own large picture (terrain.rs).

use super::paint::{cells, chance, luma, mix, rgb, scale, tfbm, tnoise, Canvas, C3};
use super::v::{smooth, Rng};

/// Draw one picture by name.
pub fn make(name: &str) -> Option<Canvas> {
    Some(match name {
        "det_grass" => det_grass(),
        "det_soil" => det_soil(),
        "det_rock" => det_rock(),
        "det_asphalt" => det_asphalt(),
        "road_asphalt" => road(false),
        "road_old_asphalt" => road(true),
        "road_race" => raced(),
        "road_concrete" => road_concrete(),
        "road_loose" => road_loose(),
        "road_cobbles" => cobbles(),
        "kerb" => kerb(),
        "paint_line" => paint_line(),
        "tyre_marks" => tyre_marks(),
        "edge_frayed" => edge(false),
        "edge_swept" => edge(true),
        "concrete" => concrete(),
        "pavement" => pavement(),
        "front" => front(),
        "front_glow" => lit_panes(front()),
        "facade_glow" => lit_panes(facade()),
        "plaster" => plaster(),
        "brick" => brick(),
        "roof_tiles" => roof_tiles(),
        "metal_sheet" => metal_sheet(),
        "metal_plain" => metal_plain(),
        "wood" => wood(),
        "tyres" => tyres(),
        "chain_link" => chain_link(),
        "bark" => bark(),
        "leaves_broad" => sprigs(0),
        "leaves_oak" => sprigs(1),
        "leaves_needle" => needles(),
        "leaves_bush" => sprigs(3),
        n if n.starts_with("far_") => super::trees::far_picture(&n[4..])?,
        "stone" => stone(),
        "facade" => facade(),
        "water" => water(),
        "signs" => super::signs::signs(),
        "boards" => super::signs::boards(),
        _ => return None,
    })
}

pub const ALL: [&str; 37] = [
    "road_race", "edge_frayed", "edge_swept", "det_grass", "det_soil", "det_rock", "det_asphalt", "road_asphalt", "road_old_asphalt", "road_concrete", "road_loose", "road_cobbles", "kerb", "paint_line",
    "concrete", "pavement", "plaster", "brick", "roof_tiles", "metal_sheet", "metal_plain", "wood", "tyres", "chain_link", "bark", "leaves_broad", "leaves_oak", "leaves_needle",
    "leaves_bush", "stone", "facade", "front", "front_glow", "facade_glow", "water", "signs", "boards",
];

/// Mean brightness of the ground and road details: the material multiplies
/// them by its inverse (materials.rs LAYER_MEAN).
pub const DETAIL: f32 = crate::track::materials::LAYER_MEAN;

fn det_grass() -> Canvas {
    let size = 2.4;
    let mut c = Canvas::new(1024, 1024, [size; 2]).fill(|u, v| {
        let n = tfbm(u, v, [24, 24], 4, 3);
        (scale([0.16, 0.17, 0.12], 0.8 + 0.4 * n), 0.004 * n, 0.95, 1.0)
    });
    let mut r = Rng::new(11);
    // clumps lean together; long blades last
    for k in 0..34000u32 {
        let p = [r.f() * size, r.f() * size];
        let field = tfbm(p[0] / size, p[1] / size, [5, 5], 3, 21);
        let lean = 6.28 * tfbm(p[0] / size, p[1] / size, [4, 4], 2, 5) + r.range(-1.3, 1.3);
        let grow = k as f32 / 34000.0;
        let l = r.range(0.035, 0.085) * (0.8 + 0.5 * field) * (0.7 + 0.5 * grow);
        let w = r.range(0.0022, 0.0042);
        let z = r.range(0.006, 0.02) + 0.03 * grow;
        let dry = chance(k, 1) < 0.10 + 0.10 * field.max(0.0);
        let tone = r.range(0.55, 1.35);
        let col = if dry { [0.62 * tone, 0.55 * tone, 0.36 * tone] } else { [0.40 * tone, 0.46 * tone, 0.28 * tone] };
        let q = [p[0] + lean.cos() * l, p[1] + lean.sin() * l];
        c.stroke(p, q, w, |t, a| {
            if a.abs() > 1.0 - t * t { return None; }
            // darker at the foot, a light middle rib
            Some((scale(col, 0.45 + 0.75 * t - 0.18 * a.abs()), z * (0.3 + 0.7 * t) - 0.002 * a.abs()))
        });
    }
    c.each(|_, _, _, z, r, _| {
        *r = 0.9 - 2.0 * (*z).max(0.0);
    });
    c.even(8);
    c.level(DETAIL);
    c
}

fn det_soil() -> Canvas {
    let size = 2.0;
    let mut c = Canvas::new(1024, 1024, [size; 2]).fill(|u, v| {
        let n = tfbm(u, v, [10, 10], 6, 7);
        let g = tnoise(u * 340.0, v * 340.0, 340, 340, 9);
        (scale([0.40, 0.385, 0.36], 1.0 + 0.35 * n + 0.18 * g), 0.010 * n + 0.0008 * g, 0.95, 1.0)
    });
    let mut r = Rng::new(17);
    for k in 0..15000u32 {
        let t = r.f();
        // many small, few big
        let rad = 0.0028 + 0.013 * t.powf(6.0);
        let tone = r.range(0.6, 1.5);
        let warm = r.range(-0.03, 0.05);
        let p = [r.f() * size, r.f() * size];
        let base = 0.010 * tfbm(p[0] / size, p[1] / size, [10, 10], 6, 7) - 0.2 * rad;
        c.stone(p, rad, rad * 0.9, base, [(0.42 + warm) * tone, 0.41 * tone, (0.39 - warm) * tone], k);
    }
    c.even(8);
    c.level(DETAIL);
    c
}

fn det_rock() -> Canvas {
    let mut c = Canvas::new(1024, 1024, [5.0; 2]).fill(|u, v| {
        // worn faces and ledges: folded noise, broken here and there
        let wx = 0.06 * tfbm(u, v, [5, 5], 5, 31);
        let wy = 0.06 * tfbm(u, v, [5, 5], 5, 32);
        let fold = |cx: i32, cy: i32, s: u32| 1.0 - tfbm(u + wx, v + wy, [cx, cy], 5, s).abs() * 2.0;
        let ridge = fold(5, 9, 36);
        let ledge = ((v + wy) * 14.0 + 1.6 * tfbm(u, v, [4, 4], 4, 34)).fract();
        let ledge = smooth(0.0, 0.18, ledge) * (1.0 - 0.35 * ledge);
        let (a, b, id) = cells(u + wx * 1.6, v + wy * 1.6, [9, 13], 5);
        let gone = smooth(-0.15, 0.25, tfbm(u, v, [6, 6], 3, 37));
        let crack = smooth(0.0, 0.05, b - a).max(gone);
        let n = tfbm(u, v, [20, 20], 6, 33);
        let h = 0.10 * ridge + 0.055 * ledge + 0.03 * chance(id, 3) * (1.0 - gone) + 0.022 * n - 0.05 * (1.0 - crack);
        let tone = 0.72 + 0.22 * ridge + 0.16 * ledge + 0.24 * n;
        let lichen = smooth(0.2, 0.6, tfbm(u, v, [9, 9], 5, 35));
        let col = mix(scale([0.42, 0.40, 0.37], tone), scale([0.45, 0.45, 0.33], tone), lichen * 0.55);
        (scale(col, 0.55 + 0.45 * crack), h, 0.88, 1.0)
    });
    c.even(8);
    c.level(DETAIL);
    c
}

/// Rough stone blocks: walls and boulders.
fn blocks() -> Canvas {
    let mut c = Canvas::new(1024, 1024, [5.0; 2]).fill(|u, v| {
        // broken faces: warped cells with their own tilt
        let wx = 0.05 * tfbm(u, v, [6, 6], 4, 31);
        let wy = 0.05 * tfbm(u, v, [6, 6], 4, 32);
        let (a, b, id) = cells(u + wx, v + wy, [7, 9], 5);
        let (a2, b2, id2) = cells(u + wx * 0.6, v + wy * 0.6, [23, 27], 6);
        let crack = smooth(0.0, 0.07, b - a);
        let crack2 = smooth(0.0, 0.10, b2 - a2);
        let t = [chance(id, 1) - 0.5, chance(id, 2) - 0.5];
        let face = chance(id, 3) * 0.16 + (t[0] * u * 7.0).sin() * 0.05 + (t[1] * v * 9.0).sin() * 0.05;
        let small = chance(id2, 4) * 0.035;
        let n = tfbm(u, v, [16, 16], 6, 33);
        let layer = (v * 60.0 + 5.0 * tfbm(u, v, [4, 4], 3, 34)).sin() * 0.5;
        let h = face + small + 0.02 * n + 0.004 * layer - 0.09 * (1.0 - crack) - 0.02 * (1.0 - crack2);
        let tone = 0.75 + 0.35 * chance(id, 5) + 0.22 * n + 0.05 * layer;
        let lichen = smooth(0.25, 0.6, tfbm(u, v, [9, 9], 5, 35));
        let col = mix(scale([0.42, 0.40, 0.37], tone), scale([0.44, 0.44, 0.32], tone), lichen * 0.6);
        (scale(col, 0.4 + 0.6 * crack * (0.7 + 0.3 * crack2)), h, 0.86, 1.0)
    });
    c.even(8);
    c.level(DETAIL);
    c
}

fn det_asphalt() -> Canvas {
    let size = 1.6;
    let mut c = Canvas::new(1024, 1024, [size; 2]).fill(|u, v| {
        let g = tnoise(u * 400.0, v * 400.0, 400, 400, 2);
        let n = tfbm(u, v, [12, 12], 4, 3);
        (scale([0.24, 0.24, 0.245], 1.0 + 0.2 * g + 0.12 * n), -0.0010 + 0.0003 * g, 0.92, 1.0)
    });
    let mut r = Rng::new(23);
    for k in 0..52000u32 {
        let rad = r.range(0.0017, 0.0052);
        let tone = r.range(0.45, 1.5) * if chance(k, 7) < 0.05 { 1.45 } else { 1.0 };
        let warm = r.range(-0.025, 0.03);
        let p = [r.f() * size, r.f() * size];
        c.stone(p, rad, rad * 0.42, -0.0012, [(0.42 + warm) * tone, 0.42 * tone, (0.42 - warm) * tone], k);
    }
    c.each(|u, v, col, z, r, _| {
        // the wheels polish the stones' tops
        *r = 0.93 - 60.0 * (*z).max(0.0);
        *col = scale(*col, 1.0 + 0.10 * tfbm(u, v, [7, 7], 3, 41));
    });
    c.even(8);
    c.level(DETAIL);
    c
}

/// A crack wandering from `p` in direction `a` (metres, radians).
fn crack(c: &mut Canvas, r: &mut Rng, p: [f32; 2], a: f32, len: f32, half: f32, tone: C3, branch: u32) {
    let mut line = vec![p];
    let (mut q, mut d, mut l) = (p, a, 0.0);
    let mut subs = Vec::new();
    while l < len {
        let step = r.range(0.04, 0.16);
        d += r.range(-0.55, 0.55);
        d += (a - d) * 0.25;
        q = [q[0] + d.cos() * step, q[1] + d.sin() * step];
        line.push(q);
        l += step;
        if branch > 0 && r.f() < 0.05 {
            subs.push((q, d + if r.f() < 0.5 { 1.0 } else { -1.0 }));
        }
    }
    c.groove(&line, half, 0.006, tone, 0.8);
    for (q, d) in subs {
        let l = len * r.range(0.15, 0.4);
        crack(c, r, q, d, l, half * 0.7, tone, branch - 1);
    }
}

/// Tarmac as laid and driven on: u across the road (8 m), v along it (32 m).
/// The stones come from `det_asphalt`; this has what is larger.
fn road(old: bool) -> Canvas {
    let size = [8.0, 32.0];
    let base = if old { rgb(0x5c5a55) } else { rgb(0x484744) };
    let mut c = Canvas::new(1024, 4096, size).fill(|u, v| {
        let big = tfbm(u, v, [2, 8], 4, 51);
        let mid = tfbm(u, v, [12, 48], 4, 52);
        // laid in two passes: a seam in the middle, lanes a shade apart
        let lane = if u < 0.5 { 0.03 } else { -0.03 };
        // two wheel tracks a lane, polished; a darker strip of oil between
        let x = (u * 4.0).fract();
        let _ = x;
        let track = |m: f32| (-((u * 8.0 - m) / 0.33).powi(2)).exp();
        let wheels = track(1.2) + track(2.85) + track(5.15) + track(6.8);
        let oil = track(2.0) + track(6.0);
        let mut col = scale(base, 1.0 + 0.12 * big + 0.07 * mid + lane + 0.07 * wheels - 0.05 * oil);
        // dust and grit gather at the edges
        let edge = (u.min(1.0 - u) * 8.0 + 0.18 * tfbm(u, v, [4, 60], 4, 53)).max(0.0);
        let dust = (1.0 - smooth(0.05, 0.75, edge)) * (0.55 + 0.45 * tfbm(u, v, [8, 90], 3, 54));
        col = mix(col, rgb(0x857b69), 0.42 * dust);
        let streak = tfbm(u, v, [60, 6], 3, 55);
        col = scale(col, 1.0 + 0.045 * streak);
        (col, 0.0015 * big, (0.86 - 0.05 * wheels.min(1.0) + 0.04 * dust).min(1.0), 1.0)
    });
    let mut r = Rng::new(if old { 61 } else { 62 });
    let dark = scale(base, 0.42);
    // the middle seam
    let seam: Vec<[f32; 2]> = (0..=80).map(|i| [4.0 + 0.03 * tnoise(i as f32 * 0.4, 0.5, 32, 4, 9), i as f32 * 0.4]).collect();
    c.groove(&seam, 0.008, 0.004, dark, 0.55);
    // patches: a cut edge sealed with bitumen, new tarmac inside
    for _ in 0..if old { 7 } else { 2 } {
        let (x, y) = (r.range(0.4, 5.2), r.range(0.0, 32.0));
        let (w, l) = (r.range(0.7, 2.2), r.range(0.9, 5.0));
        let t = r.range(0.72, 1.16);
        let (sx, sy) = (1024.0 / size[0], 4096.0 / size[1]);
        for j in (y * sy) as i64..((y + l) * sy) as i64 {
            for i in (x * sx) as i64..((x + w) * sx) as i64 {
                let k = j.rem_euclid(4096) as usize * 1024 + (i.clamp(0, 1023)) as usize;
                c.col[k] = scale(mix(c.col[k], base, 0.6), t);
                c.hgt[k] += 0.003;
            }
        }
        c.groove(&[[x, y], [x + w, y], [x + w, y + l], [x, y + l], [x, y]], 0.018, 0.0, scale(base, 0.33), 0.85);
    }
    for _ in 0..if old { 46 } else { 9 } {
        let p = [r.range(0.2, 7.8), r.range(0.0, 32.0)];
        let across = r.f() < 0.35;
        let a = if across { r.range(-0.25, 0.25) } else { std::f32::consts::FRAC_PI_2 + r.range(-0.3, 0.3) };
        let len = if across { r.range(0.8, 3.2) } else { r.range(1.0, 7.0) };
        let half = r.range(0.0025, if old { 0.008 } else { 0.005 });
        if r.f() < 0.35 {
            // sealed: a black band laid over the crack
            let mut line = vec![p];
            let mut q = p;
            while q[1] - p[1] < len {
                q = [q[0] + r.range(-0.12, 0.12), q[1] + r.range(0.12, 0.3)];
                line.push(q);
            }
            c.groove(&line, r.range(0.022, 0.04), -0.001, scale(base, 0.36), 0.8);
        } else {
            crack(&mut c, &mut r, p, a, len, half, dark, if old { 2 } else { 1 });
        }
    }
    if old {
        // crazed areas
        for _ in 0..5 {
            let (cx, cy, rr) = (r.range(1.0, 7.0), r.range(0.0, 32.0), r.range(0.6, 1.5));
            c.each(|u, v, col, z, _, _| {
                let dy = { let d = (v * 32.0 - cy).abs(); d.min(32.0 - d) };
                let d = (((u * 8.0 - cx).powi(2) + dy * dy).sqrt()) / rr;
                if d < 1.0 {
                    let (a, b, _) = cells(u, v, [64, 256], 77);
                    let k = (1.0 - smooth(0.02, 0.09, b - a)) * (1.0 - d * d);
                    *col = mix(*col, dark, 0.7 * k);
                    *z -= 0.004 * k;
                }
            });
        }
    }
    c
}

/// A race track's tarmac: no lanes, few repairs; streaks and long patches of
/// rubber where cars run, grey and dusty at the sides. u across 8 m, v along
/// 32 m.
fn raced() -> Canvas {
    let size = [8.0, 32.0];
    let base = rgb(0x55534f);
    let mut c = Canvas::new(1024, 4096, size).fill(|u, v| {
        let big = tfbm(u, v, [2, 6], 4, 151);
        let mid = tfbm(u, v, [10, 24], 4, 152);
        // long streaks, some fine, some a tyre wide
        let fine = tfbm(u, v, [90, 3], 3, 153);
        let tyre = tfbm(u, v, [22, 2], 3, 154);
        // most of it off the sides
        let run = smooth(0.04, 0.24, u + 0.05 * big) * smooth(0.96, 0.76, u + 0.05 * big);
        let band = tfbm(u, v, [5, 3], 3, 155);
        let rubber = (run * (0.34 + 0.55 * tyre + 0.40 * band + 0.22 * fine)).clamp(0.0, 0.85);
        let col = scale(base, 1.0 + 0.12 * big + 0.09 * mid + 0.05 * fine);
        let col = mix(col, rgb(0x1f1f1f), rubber);
        let edge = (u.min(1.0 - u) * 8.0 + 0.25 * tfbm(u, v, [4, 60], 4, 156)).max(0.0);
        let dust = (1.0 - smooth(0.05, 1.1, edge)) * (0.55 + 0.45 * tfbm(u, v, [8, 90], 3, 157));
        (mix(col, rgb(0x857b69), 0.38 * dust), 0.0015 * big, (0.88 - 0.10 * rubber + 0.04 * dust).min(1.0), 1.0)
    });
    let mut r = Rng::new(158);
    let seam: Vec<[f32; 2]> = (0..=80).map(|i| [4.0 + 0.03 * tnoise(i as f32 * 0.4, 0.5, 32, 4, 9), i as f32 * 0.4]).collect();
    c.groove(&seam, 0.008, 0.004, scale(base, 0.42), 0.45);
    for _ in 0..3 {
        let p = [r.range(0.6, 7.4), r.range(0.0, 32.0)];
        let len = r.range(1.0, 4.0);
        crack(&mut c, &mut r, p, std::f32::consts::FRAC_PI_2, len, 0.003, scale(base, 0.42), 1);
    }
    // (the stones' relief is det_asphalt's; six megabytes for this one's
    // seam are not worth it)
    c.hgt.fill(0.0);
    c
}

/// Concrete slabs 5 m long, u across 8 m, v along 20 m.
fn road_concrete() -> Canvas {
    let size = [8.0, 20.0];
    let mut c = Canvas::new(1024, 2048, size).fill(|u, v| {
        let slab = (v * 4.0).floor() as u32 * 2 + (u >= 0.5) as u32;
        let t = 0.90 + 0.2 * chance(slab, 5);
        let n = tfbm(u, v, [10, 25], 5, 81);
        let broom = tnoise(u * 8.0, v * 900.0, 8, 900, 82);
        let stain = smooth(0.2, 0.7, tfbm(u, v, [5, 12], 5, 83));
        let col = mix(scale(rgb(0x9a968c), t * (1.0 + 0.10 * n + 0.03 * broom)), rgb(0x6a665e), 0.4 * stain);
        (col, 0.0008 * broom + 0.001 * n, 0.85, 1.0)
    });
    let j = rgb(0x3a3834);
    for k in 0..4 {
        let y = k as f32 * 5.0;
        c.groove(&[[0.0, y], [8.0, y]], 0.014, 0.012, j, 0.9);
    }
    c.groove(&[[4.0, 0.0], [4.0, 20.0]], 0.012, 0.012, j, 0.9);
    let mut r = Rng::new(84);
    for _ in 0..10 {
        let p = [r.range(0.3, 7.5), r.range(0.0, 20.0)];
        let a = r.range(0.0, 3.1);
        let l = r.range(1.0, 4.0);
        crack(&mut c, &mut r, p, a, l, 0.003, j, 1);
    }
    c
}

/// A dirt or gravel road: two worn ruts, loose stuff between and beside.
/// Grey-brown; the material tints it. u across 6 m, v along 24 m.
fn road_loose() -> Canvas {
    let size = [6.0, 24.0];
    let mut c = Canvas::new(1024, 4096, size).fill(|u, v| {
        let wob = 0.10 * tfbm(u, v, [1, 6], 3, 91);
        let rut = |m: f32| (-(((u - m) * 6.0 + wob) / 0.42).powi(2)).exp();
        let ruts = rut(0.28) + rut(0.72);
        let n = tfbm(u, v, [8, 32], 6, 92);
        let puddle = smooth(0.25, 0.55, tfbm(u, v, [3, 9], 4, 93)) * ruts;
        let g = tnoise(u * 300.0, v * 1200.0, 300, 1200, 94);
        let col = scale(mix(rgb(0x8f7f68), rgb(0xa39479), ruts), 1.0 + 0.22 * n + 0.1 * g);
        (mix(col, rgb(0x5e5140), 0.45 * puddle), -0.05 * ruts + 0.02 * n + 0.001 * g - 0.015 * puddle, 0.95 - 0.12 * puddle, 1.0)
    });
    let mut r = Rng::new(95);
    for k in 0..26000u32 {
        let u = r.f();
        // the wheels throw stones out of the ruts
        let rut = (-((u - 0.28) * 6.0 / 0.4).powi(2)).exp() + (-((u - 0.72) * 6.0 / 0.4).powi(2)).exp();
        if r.f() < rut * 0.85 {
            continue;
        }
        let rad = 0.006 + 0.026 * r.f().powf(5.0);
        let t = r.range(0.7, 1.4);
        c.stone([u * 6.0, r.f() * 24.0], rad, rad * 0.8, -0.03 * rut, scale(rgb(0x8d8576), t), k);
    }
    c
}

fn cobbles() -> Canvas {
    let size = [4.0, 4.0];
    let mut c = Canvas::new(1024, 1024, size).fill(|u, v| {
        let n = tfbm(u, v, [30, 30], 3, 101);
        (scale(rgb(0x4d473d), 1.0 + 0.3 * n), -0.012 + 0.002 * n, 0.95, 1.0)
    });
    let mut r = Rng::new(102);
    let n = 36;
    for j in 0..n {
        for i in 0..n {
            let s = 4.0 / n as f32;
            let off = if j % 2 == 0 { 0.0 } else { 0.5 };
            let p = [(i as f32 + 0.5 + off) * s + r.range(-0.006, 0.006), (j as f32 + 0.5) * s + r.range(-0.006, 0.006)];
            let t = r.range(0.7, 1.25);
            let w = r.range(-0.02, 0.02);
            let b = rgb(0x85817a);
            c.stone(p, s * r.range(0.46, 0.53), 0.018, -0.012, [(b[0] + w) * t, b[1] * t, (b[2] - w) * t], (j * n + i) as u32);
        }
    }
    c.each(|_, _, _, z, r, _| *r = 0.85 - 12.0 * (*z).max(0.0));
    c
}

/// A racing kerb: red and white blocks of 2 m, u across (outside right), v
/// along 4 m.
fn kerb() -> Canvas {
    let mut c = Canvas::new(256, 1024, [1.0, 4.0]).fill(|u, v| {
        let white = v < 0.5;
        let worn = smooth(0.18, 0.62, tfbm(u, v, [7, 28], 6, 111) + 0.25 * (1.0 - u) - 0.1);
        let paint = if white { rgb(0xd6d4cd) } else { rgb(0xa8231d) };
        let n = tfbm(u, v, [20, 80], 4, 112);
        let mut col = scale(paint, 1.0 + 0.07 * n);
        col = mix(col, rgb(0x84807a), 0.75 * worn);
        // rubber on the side the tyres run over
        let rub = (1.0 - smooth(0.0, 0.7, u)) * (0.35 + 0.5 * tfbm(u, v, [3, 40], 4, 113)).clamp(0.0, 1.0);
        col = mix(col, rgb(0x242426), 0.55 * rub);
        (col, 0.0006 * n - 0.0008 * worn, 0.62 + 0.25 * worn, 1.0)
    });
    for y in [0.0, 1.0, 2.0, 3.0] {
        c.groove(&[[0.0, y], [1.0, y]], 0.005, 0.006, rgb(0x2c2a28), 0.8);
    }
    c
}

/// Road paint, white: alpha has the wear. u across the line, v along 4 m.
fn paint_line() -> Canvas {
    Canvas::new(128, 1024, [0.5, 4.0]).fill(|u, v| {
        let n = tfbm(u, v, [6, 48], 6, 121);
        let g = tnoise(u * 100.0, v * 800.0, 100, 800, 122);
        let edge = smooth(0.0, 0.04, u.min(1.0 - u) + 0.012 * tnoise(u * 4.0, v * 160.0, 4, 160, 123));
        let gone = smooth(0.30, 0.75, n + 0.25 * g + 0.1);
        (scale(rgb(0xd8d7d0), 0.95 + 0.1 * n), 0.002, 0.6, edge * (0.95 - 0.8 * gone))
    })
}

/// Rubber left by a sliding tyre: dark, streaked along, soft at its sides.
fn tyre_marks() -> Canvas {
    Canvas::new(128, 1024, [0.25, 4.0]).fill(|u, v| {
        let streak = 0.5 + 0.5 * tfbm(u, v, [22, 3], 4, 127);
        let along = 0.55 + 0.45 * tfbm(u, v, [2, 5], 4, 128);
        let side = smooth(0.0, 0.42, u.min(1.0 - u));
        (scale(rgb(0x191919), 0.8 + 0.4 * streak), 0.0, 0.62, side * (0.12 + 0.42 * streak * along))
    })
}

/// What lies over a road's edge: u from 0.4 m on the road to 1.2 m beside
/// it, v along (roadmesh::FRAY). `swept`: a race track's, only a line of
/// earth at the edge and thin grass behind it.
fn edge(swept: bool) -> Canvas {
    let size = super::roadmesh::FRAY;
    let mut c = Canvas::new(512, 2048, size).fill(|u, v| {
        let d = u * size[0] - 0.4;
        let n = tfbm(u, v, [2, 16], 5, 141);
        let fine = tfbm(u, v, [14, 110], 4, 142);
        let long = tfbm(0.5, v, [1, 5], 3, 143);
        // earth runs out ragged to both sides
        let (inn, outer) = if swept { (0.03, 0.50 + 0.22 * long) } else { (0.10 + 0.09 * long, 0.55 + 0.25 * long) };
        let e = d + 0.16 * n + 0.10 * fine;
        let body = smooth(-inn - 0.10, -inn + 0.05, e) * (1.0 - smooth(outer - 0.18, outer + 0.32, e + 0.12 * n));
        // grit thrown on the tarmac
        let grit = if swept { 0.0 } else { smooth(0.18, 0.55, fine + 0.35 * n) * smooth(-0.4, -0.05, d) * (1.0 - smooth(0.0, 0.3, d)) };
        // grass grows in from outside
        let grass = smooth(0.0, 0.4, fine + 0.8 * n) * smooth(0.0, 0.3, d);
        let earth = mix(rgb(0x514637), rgb(0x7f745f), (0.5 + 0.8 * fine).clamp(0.0, 1.0));
        // most of it dry
        let col = mix(earth, mix(rgb(0x3b4424), rgb(0x857b55), (0.55 + 1.0 * fine + 0.5 * n).clamp(0.0, 1.0)), 0.75 * grass);
        // the very edge of the tarmac lies in its own shade
        let crack = (-((d + 0.02 * n) / 0.035).powi(2)).exp();
        let a = body.max(0.75 * grit).max(0.6 * crack) * smooth(0.0, 0.06, u) * smooth(1.0, 0.86, u);
        (scale(col, 1.0 - 0.5 * crack), 0.0, 0.95, 0.92 * a)
    });
    // single stones
    let mut r = Rng::new(if swept { 144 } else { 145 });
    for k in 0..if swept { 1500u32 } else { 2600 } {
        let p = [0.4 + if swept { r.range(0.0, 0.55) } else { r.range(-0.25, 0.75) }, r.f() * size[1]];
        let rad = 0.005 + 0.012 * r.f().powf(3.0);
        let t = r.range(0.6, 1.4);
        let (sx, sy) = (c.w as f32 / size[0], c.h as f32 / size[1]);
        for j in ((p[1] - rad) * sy).floor() as i64..=((p[1] + rad) * sy) as i64 {
            for i in ((p[0] - rad) * sx).floor() as i64..=((p[0] + rad) * sx) as i64 {
                let q = [(i as f32 + 0.5) / sx - p[0], (j as f32 + 0.5) / sy - p[1]];
                if q[0].hypot(q[1]) < rad && i > 1 && (i as usize) < c.w - 2 {
                    let o = j.rem_euclid(c.h as i64) as usize * c.w + i as usize;
                    c.col[o] = scale(rgb([0x6e695f, 0x625b4c, 0x7c766b][k as usize % 3]), t);
                    c.alpha[o] = c.alpha[o].max(0.9);
                }
            }
        }
    }
    c
}

fn concrete() -> Canvas {
    let mut c = Canvas::new(1024, 1024, [4.0; 2]).fill(|u, v| {
        let n = tfbm(u, v, [5, 5], 6, 131);
        let g = tnoise(u * 420.0, v * 420.0, 420, 420, 132);
        // water runs down from the top
        let run = smooth(0.15, 0.7, tfbm(u, v, [34, 3], 4, 133)) * smooth(-0.3, 0.5, tfbm(u, v, [6, 2], 3, 134));
        let col = scale(rgb(0x9c9992), 1.0 + 0.13 * n + 0.05 * g);
        (mix(col, rgb(0x625e55), 0.4 * run), 0.0015 * n + 0.0005 * g, 0.88, 1.0)
    });
    let mut r = Rng::new(135);
    // blow holes of the casting
    for k in 0..700u32 {
        let rad = 0.002 + 0.007 * r.f().powf(3.0);
        let p = [r.f() * 4.0, r.f() * 4.0];
        c.groove(&[p, [p[0] + 0.0005, p[1]]], rad, rad * 0.8, rgb(0x57534c), 0.4 + 0.4 * chance(k, 1));
    }
    c
}

/// A town's pavement: slabs of 50 cm in courses across it, worn and stained,
/// a few newer ones. u away from the road, v along it, 4 m each.
fn pavement() -> Canvas {
    const N: u32 = 8;
    let mut c = Canvas::new(1024, 1024, [4.0; 2]).fill(|u, v| {
        let row = (v * N as f32).floor();
        let x = u * N as f32 + if row as i32 % 2 == 0 { 0.0 } else { 0.5 };
        let id = (row as u32) << 8 | (x.floor() as i32).rem_euclid(N as i32) as u32;
        let (fx, fy) = (x.fract(), (v * N as f32).fract());
        let d = (fx.min(1.0 - fx)).min(fy.min(1.0 - fy)) * 0.5 + 0.0010 * tfbm(u, v, [50, 50], 3, 161);
        let k = smooth(0.0035, 0.0085, d);
        let n = tfbm(u, v, [24, 24], 5, 162);
        let g = tnoise(u * 380.0, v * 380.0, 380, 380, 163);
        let stain = smooth(0.12, 0.6, tfbm(u, v, [5, 5], 5, 164));
        let t = 0.90 + 0.17 * chance(id, 3) + if chance(id, 4) > 0.93 { 0.10 } else { 0.0 };
        let slab = mix(scale(rgb(0x8d887d), t * (1.0 + 0.09 * n + 0.07 * g)), rgb(0x5f5b52), 0.38 * stain);
        // (a slab lies a little askew)
        let tilt = (chance(id, 5) - 0.5) * 0.003 * (fx - 0.5) + (chance(id, 6) - 0.5) * 0.003 * (fy - 0.5);
        (mix(rgb(0x45423b), slab, k), 0.0045 * k + tilt + 0.0005 * g * k, 0.86, 1.0)
    });
    let mut r = Rng::new(165);
    // chewing gum
    for k in 0..260u32 {
        let rad = r.range(0.006, 0.016);
        let p = [r.f() * 4.0, r.f() * 4.0];
        c.groove(&[p, [p[0] + 0.003, p[1]]], rad, 0.0, if chance(k, 9) < 0.7 { rgb(0x4d4a44) } else { rgb(0xa39f95) }, 0.35);
    }
    c
}

fn plaster() -> Canvas {
    Canvas::new(1024, 1024, [3.0; 2]).fill(|u, v| {
        let g = tfbm(u, v, [60, 60], 3, 141);
        let n = tfbm(u, v, [4, 4], 5, 142);
        let run = smooth(0.2, 0.7, tfbm(u, v, [26, 2], 4, 143));
        (mix(scale(rgb(0xc9c4b8), 1.0 + 0.05 * n + 0.03 * g), rgb(0x908a7d), 0.28 * run), 0.0016 * g, 0.9, 1.0)
    })
}

fn brick() -> Canvas {
    let (nx, ny) = (8, 26);
    Canvas::new(1024, 1024, [2.0, 2.0]).fill(|u, v| {
        let row = (v * ny as f32).floor();
        let x = u * nx as f32 + if row as i32 % 2 == 0 { 0.0 } else { 0.5 };
        let id = (row as u32) << 8 | (x.floor() as i32).rem_euclid(nx) as u32;
        let (fx, fy) = (x.fract(), (v * ny as f32).fract());
        let d = ((fx.min(1.0 - fx)) * 0.25).min(fy.min(1.0 - fy) * 0.077) + 0.0012 * tfbm(u, v, [40, 40], 3, 151);
        let k = smooth(0.004, 0.008, d);
        let t = 0.7 + 0.55 * chance(id, 1);
        let n = tfbm(u, v, [40, 40], 4, 152);
        let b = mix(rgb(0x8f4630), rgb(0x6d3a2c), chance(id, 2));
        let b = mix(b, rgb(0xa86a4a), 0.6 * chance(id, 3).powi(3));
        (mix(scale(rgb(0x9b9488), 1.0 + 0.1 * n), scale(b, t * (1.0 + 0.16 * n)), k), 0.008 * k + 0.001 * n * k, 0.9, 1.0)
    })
}

/// Roof tiles: u along the eaves 2 m, v down the slope 2 m.
fn roof_tiles() -> Canvas {
    let (nx, ny) = (8, 6);
    Canvas::new(1024, 1024, [2.0, 2.0]).fill(|u, v| {
        let (x, y) = (u * nx as f32, v * ny as f32);
        let id = (y.floor() as u32) << 8 | (x.floor() as i32).rem_euclid(nx) as u32;
        let (fx, fy) = (x.fract(), y.fract());
        let wave = (fx * std::f32::consts::TAU).cos() * 0.5 + 0.5;
        let lap = smooth(0.0, 0.06, fy);
        let t = 0.72 + 0.5 * chance(id, 1);
        let n = tfbm(u, v, [30, 30], 4, 161);
        let moss = smooth(0.25, 0.65, tfbm(u, v, [6, 6], 5, 162));
        let col = mix(scale(mix(rgb(0x9c4a30), rgb(0x7d3b2a), chance(id, 2)), t * (1.0 + 0.15 * n)), rgb(0x5a5a3c), 0.35 * moss);
        (scale(col, (0.45 + 0.55 * lap) * (0.72 + 0.28 * wave)), 0.030 * wave + 0.024 * fy * lap, 0.85, 1.0)
    })
}

/// Trapezoidal steel sheet, light grey (tinted by the material).
fn metal_sheet() -> Canvas {
    Canvas::new(512, 512, [1.0, 1.0]).fill(|u, v| {
        let x = (u * 5.0).fract();
        let rib = smooth(0.08, 0.18, x) * (1.0 - smooth(0.42, 0.52, x));
        let n = tfbm(u, v, [6, 3], 5, 171);
        let run = smooth(0.2, 0.7, tfbm(u, v, [22, 2], 4, 172));
        (mix(scale(rgb(0xc4c6c6), 1.0 + 0.05 * n), rgb(0x8a8478), 0.25 * run), 0.035 * rib, 0.45 + 0.1 * run, 1.0)
    })
}

/// Galvanised or painted steel, light grey.
fn metal_plain() -> Canvas {
    Canvas::new(512, 512, [1.0, 1.0]).fill(|u, v| {
        let (a, b, id) = cells(u, v, [26, 26], 181);
        let n = tfbm(u, v, [5, 5], 5, 182);
        let run = smooth(0.25, 0.75, tfbm(u, v, [24, 3], 4, 183));
        let sp = 0.94 + 0.10 * chance(id, 1);
        let _ = (a, b);
        (mix(scale(rgb(0xb9bcbd), sp * (1.0 + 0.06 * n)), rgb(0x8c867a), 0.3 * run), 0.0004 * n, 0.48 + 0.15 * run, 1.0)
    })
}

fn wood() -> Canvas {
    Canvas::new(512, 1024, [1.0, 2.0]).fill(|u, v| {
        // boards along v, 12.5 cm wide
        let x = u * 8.0;
        let id = x.floor() as u32;
        let fx = x.fract();
        let gap = smooth(0.0, 0.05, fx.min(1.0 - fx));
        let wob = 0.25 * tfbm(u, v, [8, 3], 3, 191 + id);
        let grain = tnoise((u + wob * 0.05) * 90.0, v * 5.0, 90, 5, 192);
        let fine = tnoise(u * 256.0, v * 14.0, 256, 14, 193);
        let t = 0.75 + 0.4 * chance(id, 1);
        (scale(scale(rgb(0x7d6449), t * (1.0 + 0.2 * grain + 0.1 * fine)), 0.35 + 0.65 * gap), 0.004 * gap + 0.0006 * grain, 0.85, 1.0)
    })
}

/// The side of stacked tyres: u round (half a metre), v up 0.6 m (3 tyres),
/// dark; the material may tint a painted band.
fn tyres() -> Canvas {
    Canvas::new(512, 512, [0.62, 0.66]).fill(|u, v| {
        let y = (v * 3.0).fract();
        let id = (v * 3.0).floor() as u32;
        // tread in the middle of each, round shoulders
        let k = 1.0 - ((y - 0.5) * 2.0).abs();
        let tread = smooth(0.25, 0.4, k);
        let groove = ((y * 26.0).sin() * 0.5 + 0.5) * tread;
        let block = smooth(0.35, 0.5, ((u * 14.0 + (y - 0.5) * 3.0).fract() - 0.5).abs() * 2.0) * tread;
        let n = tfbm(u, v, [12, 12], 4, 201);
        let dust = 0.5 + 0.5 * tfbm(u, v, [4, 4], 4, 202);
        let col = scale(rgb(0x2b2b2c), (0.75 + 0.35 * chance(id, 1)) * (1.0 + 0.2 * n) * (0.35 + 0.65 * smooth(0.0, 0.35, k)));
        (mix(col, rgb(0x6d665a), 0.18 * dust), 0.05 * smooth(0.0, 0.8, k) - 0.006 * groove - 0.006 * block, 0.92, 1.0)
    })
}

/// Chain link: alpha has the wires. 0.5 m square.
fn chain_link() -> Canvas {
    let n = 8.0;
    Canvas::new(512, 512, [0.5, 0.5]).fill(|u, v| {
        let (a, b) = ((u + v) * n, (u - v) * n);
        let d = |t: f32| (t.fract().abs().min(1.0 - t.fract().abs())).min((t - t.floor()).min(1.0 - (t - t.floor())));
        let (da, db) = (d(a), d(b));
        let w = 0.055;
        let on = (1.0 - smooth(w * 0.75, w * 1.35, da.min(db))).clamp(0.0, 1.0);
        let over = ((a.floor() + b.floor()) as i32).rem_euclid(2) == 0;
        let k = if over { da } else { db };
        let shade = 0.65 + 0.35 * (1.0 - (k / w).min(1.0));
        (scale(rgb(0xa8abab), shade), 0.002 * on, 0.5, on)
    })
}

fn bark() -> Canvas {
    let mut c = Canvas::new(512, 1024, [1.0, 2.0]).fill(|u, v| {
        let w = 0.05 * tfbm(u, v, [4, 4], 4, 211);
        let (a, b, id) = cells(u + w, v + w * 0.4, [9, 5], 212);
        let (a2, b2, _) = cells(u + w, v, [22, 9], 213);
        let ridge = smooth(0.02, 0.30, b - a) * (0.65 + 0.35 * smooth(0.0, 0.2, b2 - a2));
        let n = tfbm(u, v, [30, 40], 4, 214);
        let col = scale(mix(rgb(0x3b332a), rgb(0x857868), ridge), (0.85 + 0.3 * chance(id, 1)) * (1.0 + 0.18 * n));
        let moss = smooth(0.3, 0.7, tfbm(u, v, [4, 6], 5, 215));
        (mix(col, rgb(0x5c6138), 0.35 * moss), 0.028 * ridge + 0.002 * n, 0.95, 1.0)
    });
    c.each(|_, _, _, _, r, _| *r = 0.95);
    c
}

fn stone() -> Canvas {
    let mut c = blocks();
    c.size = [3.0, 3.0];
    c.hgt.iter_mut().for_each(|h| *h *= 0.6);
    c.level(luma(rgb(0x8b867c)));
    c
}

/// Four different leaf sprigs, one in each quarter of the picture (the cards
/// take one each). Much of a sprig is air: the game's own leaf pictures
/// cover 20 to 30 % of theirs, and a crown is as airy as they are.
/// 0 broad leaves, 1 oak, 3 the small leaves of a bush.
fn sprigs(kind: u32) -> Canvas {
    let n = 1024usize;
    let mut c = Canvas { wrap: false, ..Canvas::new(n, n, [1.0, 1.0]) }.fill(|_, _| ([0.0; 3], -1.0, 0.7, 0.0));
    let greens: [u32; 4] = match kind {
        0 => [0x455a22, 0x526827, 0x384c1d, 0x64762f],
        1 => [0x465626, 0x52612b, 0x3a4920, 0x626a30],
        _ => [0x4a5d2d, 0x576a32, 0x3d4e26, 0x687538],
    };
    let bark = rgb(0x3b3127);
    let mut r = Rng::new(610 + kind as u64);
    // (centre line, direction, reach as a share of the whole picture)
    for cell in 0..4 {
        let o = [(cell % 2) as f32 * 0.5, (cell / 2) as f32 * 0.5];
        let at = |p: [f32; 2]| [o[0] + 0.5 * p[0], o[1] + 0.5 * p[1]];
        // nothing over the quarter's edge
        let inside = |p: [f32; 2]| p[0] > 0.035 && p[0] < 0.965 && p[1] > 0.035 && p[1] < 0.995;
        let mut leaves: Vec<([f32; 2], f32, f32)> = Vec::new();
        let mut twigs: Vec<([f32; 2], f32, f32, f32, u32)> = vec![([0.5 + r.range(-0.04, 0.04), 0.99], -std::f32::consts::FRAC_PI_2 + r.range(-0.12, 0.12), 0.76, 0.0085, 0)];
        while let Some((a, d, l, w, depth)) = twigs.pop() {
            let steps = if depth == 0 { 14 } else { 7 };
            let bend = r.range(-0.55, 0.55) * if depth == 0 { 0.5 } else { 1.0 };
            let (mut p, mut d) = (a, d);
            for s in 0..steps {
                let t = s as f32 / steps as f32;
                let q = [p[0] + d.cos() * l / steps as f32, p[1] + d.sin() * l / steps as f32];
                if !inside(q) {
                    break;
                }
                let h = w * (1.0 - 0.75 * t);
                c.stroke(at(p), at(q), h * 0.5, |_, a| Some((scale(bark, 1.1 - 0.5 * a.abs()), 0.0)));
                d += bend / steps as f32 + r.range(-0.08, 0.08);
                p = q;
                if depth == 0 && s >= 2 {
                    // side twigs in turn, the longest a third of the way up; one left out now and then
                    let long = 0.43 * (1.0 - (t - 0.36).abs() * 1.35).max(0.2);
                    for sg in [-1.0f32, 1.0] {
                        if r.f() < 0.80 {
                            twigs.push((p, d + sg * r.range(0.55, 1.05), long * r.range(0.65, 1.1), w * 0.55, 1));
                        }
                    }
                } else if depth == 1 && s >= 1 {
                    if r.f() < 0.42 && l > 0.2 {
                        twigs.push((p, d + if s % 2 == 0 { 1.0 } else { -1.0 } * r.range(0.5, 1.0), l * 0.42, w * 0.6, 2));
                    }
                }
                if depth > 0 && s >= 1 || t > 0.75 {
                    for sg in [-1.0f32, 1.0] {
                        if r.f() < 0.72 {
                            leaves.push((p, d + sg * r.range(0.45, 1.25), r.f()));
                        }
                    }
                }
            }
            leaves.push((p, d + r.range(-0.3, 0.3), 1.0));
        }
        let count = leaves.len();
        for (k, (p, d, t)) in leaves.into_iter().enumerate() {
            let z = 0.004 + 0.012 * k as f32 / count as f32 + 0.004 * r.f();
            let g = scale(mix(rgb(greens[r.below(4)]), rgb(greens[r.below(4)]), r.f()), r.range(0.72, 1.28));
            let l = match kind { 0 => r.range(0.050, 0.078), 1 => r.range(0.052, 0.080), _ => r.range(0.036, 0.054) } * (0.8 + 0.3 * t);
            // turned away leaves look narrower
            let w = l * match kind { 0 => 0.33, 1 => 0.31, _ => 0.33 } * r.range(0.55, 1.0);
            let q = [p[0] + d.cos() * l, p[1] + d.sin() * l];
            if !inside(q) {
                continue;
            }
            let fold = r.range(-0.3, 0.3);
            c.stroke(at(p), at(q), w * 0.5, |s, a| {
                // the outline: a leaf, or lobes
                let e = (s * std::f32::consts::PI).sin().powf(0.75) * (1.15 - 0.4 * s);
                let e = if kind == 1 { e * (0.78 + 0.26 * (s * 19.0).sin()) } else { e };
                if a.abs() > e { return None; }
                let rib = (1.0 - (a.abs() / 0.12).min(1.0)) * 0.18;
                Some((scale(g, 0.88 + rib + fold * a + 0.18 * s), z + 0.0015 * (1.0 - a.abs())))
            });
        }
    }
    cut_out(&mut c, mix(rgb(greens[0]), rgb(greens[1]), 0.5));
    c
}

/// Alpha from what was painted; the colour outside is the leaves' own, so
/// the edges do not darken.
fn cut_out(c: &mut Canvas, g: C3) {
    for i in 0..c.hgt.len() {
        if c.hgt[i] >= 0.0 {
            c.alpha[i] = 1.0;
        } else {
            c.col[i] = g;
            c.alpha[i] = 0.0;
            c.hgt[i] = 0.0;
        }
    }
}

/// A branch of needles filling the picture, for conifers.
fn needles() -> Canvas {
    let n = 1024usize;
    let mut c = Canvas { wrap: false, ..Canvas::new(n, n, [1.0, 1.0]) }.fill(|_, _| ([0.0; 3], -1.0, 0.7, 0.0));
    let mut r = Rng::new(232);
    let greens: [u32; 4] = [0x2b4127, 0x354c2c, 0x243825, 0x3e5535];
    let twig = rgb(0x4d4030);
    struct T { a: [f32; 2], d: f32, l: f32, w: f32, depth: u32 }
    let mut todo = vec![T { a: [0.5, 0.985], d: -std::f32::consts::FRAC_PI_2, l: 0.70, w: 0.007, depth: 0 }];
    let mut put: Vec<([f32; 2], f32)> = Vec::new();
    while let Some(t) = todo.pop() {
        let steps = 10;
        let (mut p, mut d) = (t.a, t.d);
        for s in 0..steps {
            let q = [p[0] + d.cos() * t.l / steps as f32, p[1] + d.sin() * t.l / steps as f32];
            let w = t.w * (1.0 - 0.7 * s as f32 / steps as f32);
            c.stroke(p, q, w, |_, a| Some((scale(twig, 1.0 - 0.4 * a.abs()), 0.0)));
            d += r.range(-0.10, 0.10);
            p = q;
            if t.depth < 2 && s >= 1 {
                for side in [-1.0f32, 1.0] {
                    todo.push(T { a: p, d: d + side * r.range(0.6, 1.05), l: t.l * r.range(0.34, 0.52) * if t.depth == 0 { (1.15 - 1.0 * (s as f32 / steps as f32 - 0.25).abs()).max(0.3) } else { 0.9 - 0.4 * s as f32 / steps as f32 }, w: t.w * 0.6, depth: t.depth + 1 });
                }
            }
            if t.depth >= 1 || s > steps / 2 {
                for _ in 0..5 {
                    put.push((p, d + r.range(-1.5, 1.5)));
                }
            }
        }
        put.push((p, d));
    }
    let count = put.len();
    for (k, (p, d)) in put.into_iter().enumerate() {
        let z = 0.01 + 0.05 * k as f32 / count as f32 + 0.02 * r.f();
        let g = scale(mix(rgb(greens[r.below(4)]), rgb(greens[r.below(4)]), r.f()), r.range(0.75, 1.25));
        let l = r.range(0.035, 0.06);
        let q = [p[0] + d.cos() * l, p[1] + d.sin() * l];
        c.stroke(p, q, 0.0019, |s, a| Some((scale(g, 0.7 + 0.5 * s - 0.2 * a.abs()), z)));
    }
    cut_out(&mut c, mix(rgb(greens[0]), rgb(greens[1]), 0.5));
    c
}

/// A sea with a light wind on it, 24 m square.
fn water() -> Canvas {
    Canvas::new(1024, 1024, [24.0; 2]).fill(|u, v| {
        let w = 0.35 * tfbm(u, v, [3, 5], 3, 251);
        let swell = ((v * 7.0 + w) * std::f32::consts::TAU).sin() * 0.035 + ((u * 3.0 + v * 11.0 + w) * std::f32::consts::TAU).sin() * 0.022;
        let chop = tfbm(u + 0.02 * w, v, [26, 34], 4, 252);
        (scale(rgb(0x1f3d46), 1.0 + 0.15 * w), swell + 0.03 * chop, 0.08, 1.0)
    })
}

/// House fronts, four cells of 2 x 2: window, window with shutters, door,
/// shop window. Each cell is 3 m wide and high.
fn facade() -> Canvas {
    let mut c = Canvas::new(1024, 1024, [6.0, 6.0]);
    let glass = |u: f32, v: f32, s: u32| -> C3 {
        // the sky low in the pane, a dark room above, curtains
        let sky = mix(rgb(0x20262c), rgb(0x5a6a78), smooth(0.2, 1.0, 1.0 - v) * 0.7);
        mix(sky, rgb(0x8d8778), 0.35 * smooth(0.65, 0.95, (u - 0.5).abs() * 2.0) * (0.7 + 0.3 * (u * 40.0 + s as f32).sin()))
    };
    let wall = |u: f32, v: f32| scale(rgb(0xc4beb0), 1.0 + 0.05 * tfbm(u, v, [30, 30], 4, 241));
    c = c.fill(|u, v| {
        let (i, j) = ((u * 2.0).floor() as u32, (v * 2.0).floor() as u32);
        let (x, y) = ((u * 2.0).fract() * 3.0, (v * 2.0).fract() * 3.0);
        let k = j * 2 + i;
        let mut col = wall(u, v);
        let (mut h, mut r) = (0.0006 * tfbm(u, v, [80, 80], 2, 242), 0.9);
        let frame = |x0: f32, y0: f32, x1: f32, y1: f32, nx: u32, ny: u32, s: u32, fc: C3| -> Option<(C3, f32, f32)> {
            if x < x0 || x > x1 || y < y0 || y > y1 {
                return None;
            }
            let (fx, fy) = ((x - x0) / (x1 - x0), (y - y0) / (y1 - y0));
            let (gx, gy) = ((fx * nx as f32).fract() / nx as f32 * (x1 - x0), (fy * ny as f32).fract() / ny as f32 * (y1 - y0));
            let (cw, ch) = ((x1 - x0) / nx as f32, (y1 - y0) / ny as f32);
            let e = gx.min(cw - gx).min(gy.min(ch - gy));
            let o = (x - x0).min(x1 - x).min((y - y0).min(y1 - y));
            if e < 0.03 || o < 0.06 { Some((fc, -0.03, 0.6)) } else { Some((glass(fx, fy, s), -0.05, 0.08)) }
        };
        let sill = |x0: f32, x1: f32, y0: f32| x > x0 - 0.08 && x < x1 + 0.08 && y > y0 && y < y0 + 0.09;
        let hit = match k {
            0 => frame(0.85, 0.65, 2.15, 2.1, 2, 2, 1, rgb(0xdedbd2)),
            1 => frame(0.95, 0.65, 2.05, 2.1, 2, 1, 2, rgb(0xd8d4c8)),
            2 => {
                if x > 1.0 && x < 2.0 && y > 0.75 {
                    let p = ((x - 1.0) * 2.0).fract().min(1.0 - ((x - 1.0) * 2.0).fract()).min(((y - 0.75) * 1.33).fract().min(1.0 - ((y - 0.75) * 1.33).fract()));
                    Some((scale(rgb(0x4e3423), 0.85 + 0.35 * smooth(0.05, 0.12, p)), -0.05 + 0.01 * smooth(0.05, 0.12, p), 0.55))
                } else if x > 0.9 && x < 2.1 && y > 0.65 {
                    Some((rgb(0xbdb8aa), 0.01, 0.8))
                } else { None }
            }
            _ => frame(0.2, 0.7, 2.8, 2.75, 3, 1, 3, rgb(0x3a3d40)),
        };
        if k == 1 && y > 0.65 && y < 2.1 && ((x > 0.42 && x < 0.92) || (x > 2.08 && x < 2.58)) {
            let s = (y * 16.0).fract();
            col = scale(rgb(0x4c6350), 0.6 + 0.5 * s);
            h = 0.02 + 0.006 * s;
            r = 0.7;
        }
        if (k == 0 && sill(0.85, 2.15, 2.1)) || (k == 1 && sill(0.95, 2.05, 2.1)) {
            col = rgb(0xaaa598);
            h = 0.03;
        }
        if let Some((a, b, d)) = hit {
            col = a;
            h = b;
            r = d;
        }
        // rain below the sills
        if k < 2 && y > 2.2 && x > 0.85 && x < 2.15 {
            col = mix(col, rgb(0x8a8475), 0.35 * smooth(0.1, 0.7, tfbm(u, v, [70, 3], 3, 243)) * (1.0 - (y - 2.2) / 0.8));
        }
        (col, h, r, 1.0)
    });
    c
}

/// The light behind the windows of a front: its panes (nothing else on it is
/// as smooth), one colour a cell, brighter under the ceiling, here and there
/// a curtain or somebody's shelf before it.
fn lit_panes(mut c: Canvas) -> Canvas {
    c.each(|u, v, col, h, r, _| {
        let pane = *r < 0.1;
        let (i, j) = ((u * 2.0).floor() as u32, (v * 2.0).floor() as u32);
        let (x, y) = ((u * 2.0).fract(), (v * 2.0).fract());
        let light = [rgb(0xffcf96), rgb(0xffe6c4), rgb(0xffd9a6), rgb(0xfff0da)][(j * 2 + i) as usize % 4];
        let room = 1.0 - 0.45 * smooth(0.2, 0.95, y);
        let shelf = smooth(-0.15, 0.25, tnoise(x * 5.0, 0.5, 64, 64, 271) + 0.6 * smooth(0.5, 0.2, y));
        let fold = 0.88 + 0.12 * (x * 70.0).sin();
        *col = if pane { scale(light, room * fold * (0.55 + 0.45 * shelf)) } else { [0.0; 3] };
        (*h, *r) = (0.0, 0.9);
    });
    c
}

/// Fronts of city buildings, four cells of 2 x 2, 3 m wide and high each: a
/// wide window, all glass, a glass door, a shop under its sign.
fn front() -> Canvas {
    let glass = |u: f32, v: f32, s: f32| -> C3 {
        // what stands over the street in the pane, here and there a blind
        let sky = mix(rgb(0x1d242b), rgb(0x66798a), smooth(0.1, 1.0, 1.0 - v) * 0.75);
        mix(sky, rgb(0xa9a697), if v < 0.35 * (0.5 + 0.5 * (s * 12.9).sin()) { 0.45 } else { 0.0 } + 0.08 * (u * 17.0 + s).sin().abs())
    };
    let wall = |u: f32, v: f32| scale(rgb(0xc4beb0), 1.0 + 0.04 * tfbm(u, v, [30, 30], 4, 251));
    Canvas::new(1024, 1024, [6.0, 6.0]).fill(|u, v| {
        let (i, j) = ((u * 2.0).floor() as u32, (v * 2.0).floor() as u32);
        let (x, y) = ((u * 2.0).fract() * 3.0, (v * 2.0).fract() * 3.0);
        // a pane between its bars
        let pane = |x0: f32, y0: f32, x1: f32, y1: f32, n: f32, bar: C3, s: f32| -> Option<(C3, f32, f32)> {
            if x < x0 || x > x1 || y < y0 || y > y1 {
                return None;
            }
            let f = (x - x0) / (x1 - x0) * n;
            let e = (f.fract().min(1.0 - f.fract()) * (x1 - x0) / n).min((y - y0).min(y1 - y));
            Some(if e < 0.035 { (bar, -0.02, 0.5) } else { (glass(f.fract(), (y - y0) / (y1 - y0), s + f.floor()), -0.05, 0.07) })
        };
        let (bright, dark) = (rgb(0xd9d8d2), rgb(0x3b3f43));
        let hit = match j * 2 + i {
            0 => pane(0.45, 0.6, 2.55, 2.15, 2.0, bright, 1.0),
            // from floor to floor, a closed panel before the slab
            1 => pane(0.0, 0.55, 3.0, 3.0, 2.0, dark, 4.0).or(Some((scale(wall(u, v), if y < 0.06 || y > 0.49 { 0.5 } else { 0.86 }), -0.01, 0.55))),
            2 => pane(0.65, 0.75, 2.35, 3.0, 2.0, dark, 7.0),
            _ => pane(0.12, 0.8, 2.88, 2.72, 2.0, dark, 9.0).or((y > 0.18 && y < 0.68).then_some((scale(wall(u, v), 0.42), 0.02, 0.5))),
        };
        let sill = i + j == 0 && x > 0.4 && x < 2.6 && y > 2.15 && y < 2.23;
        match hit {
            Some((c, h, r)) => (c, h, r, 1.0),
            None if sill => (rgb(0x9c9a93), 0.025, 0.8, 1.0),
            None => {
                let rain = if j == 0 && y > 2.23 && x > 0.45 && x < 2.55 { 0.3 * smooth(0.1, 0.7, tfbm(u, v, [70, 3], 3, 253)) * (1.0 - (y - 2.23) / 0.77) } else { 0.0 };
                (mix(wall(u, v), rgb(0x8a8475), rain), 0.0006 * tfbm(u, v, [80, 80], 2, 252), 0.9, 1.0)
            }
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_are_known() {
        // (drawing them all takes a while: only that the small ones work)
        for n in ["chain_link", "metal_plain", "paint_line", "kerb"] {
            let c = super::make(n).unwrap();
            assert!(c.col.iter().all(|c| c.iter().all(|x| x.is_finite() && *x >= -1e-3)), "{n}");
        }
        assert!(super::make("nothing").is_none());
    }
}
