//! dev: the cabin's cut-out parts and the light AC1 gives them.
//! litsurvey <ac1 car dir>...: one TSV row per mesh with an alpha AC1 cuts or
//! blends by: car, mesh, material, shader, under COCKPIT_HR, kind, LED (value),
//! backlight colour, lit always, own glow (ksEmissive), the CSP / ini sections
//! that light it, area (cm2), alpha on its own surface (percentiles 50, 90,
//! 99.5 of 255), the share over half of the last and the share between a tenth
//! and half of it, its picture's brightness there; the same three (99.5 %, over,
//! between) for what is drawn, brightness times alpha; colour map.
use aceconv::car::{frame, fx, geometry, leds, lights, materials};

pub fn main() -> anyhow::Result<()> {
    for d in crate::args().skip(1) {
        if let Err(e) = row(&d) {
            println!("{d}\t!\t{e}");
        }
    }
    Ok(())
}

fn row(d: &str) -> anyhow::Result<()> {
    let car = aceconv::ac1::car::Car::open(std::path::Path::new(d))?;
    let mut k = car.kn5()?;
    aceconv::car::csp::apply(&car.dir, &car.folder, &mut k);
    let f = frame::Frame::build(&car, &k);
    let insts = geometry::flatten(&k, &mut Vec::new());
    let mut h = materials::Hints::from_data(car.ini("lights.ini"), car.ini("mirrors.ini"), Default::default());
    let lp = lights::prepare(&car, &k, &insts, &f, &mut h);
    let backlights = h.backlights.clone();
    let led = leds::prepare(&car, &k, &insts, &Default::default(), "x", &mut h);
    let mut by: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    if let Some((_, secs)) = fx::csp_config(&car) {
        for s in secs.iter().filter(|s| s.name.starts_with("EMISSIVE_")) {
            for n in s.get("NAME").or(s.get("MESHES")).map(fx::name_list).unwrap_or_default() {
                by.entry(n).or_default().push(format!("{}:{}/{}", s.name, s.get("COLOR").unwrap_or("-"), s.get("OFF_COLOR").unwrap_or("-")));
            }
        }
    }
    let tex = materials::Tex::new(&k, "x");
    for i in insts.iter() {
        let node = i.node.to_lowercase();
        let Some(m) = k.materials.get(i.material) else { continue };
        let interior = i.cockpit || h.cabin.contains(&node) || h.leds.contains(&node);
        if !interior || !materials::cuts_out(m, 0.0) {
            continue;
        }
        let Some((img, _, _)) = m.texture("txDiffuse").and_then(|t| tex.image(t, None)) else { continue };
        let (mut of, mut drawn, mut all, mut lum) = ([0f64; 256], vec![0f64; 65026], 0f64, 0f64);
        for t in 0..i.mesh.index_count() / 3 {
            let ix = [0, 1, 2].map(|j| i.mesh.index(t * 3 + j) as usize);
            let p = ix.map(|v| { let q = i.mesh.position(v); frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64]) });
            let (a, b) = ([0, 1, 2].map(|c| p[1][c] - p[0][c]), [0, 1, 2].map(|c| p[2][c] - p[0][c]));
            let area = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]].iter().map(|v| v * v).sum::<f64>().sqrt() * 0.5e4;
            let uv = ix.map(|v| i.mesh.uv(v));
            if !area.is_finite() || uv.iter().flatten().any(|v| !v.is_finite()) {
                continue;
            }
            let n = ((area * 20.0) as usize).clamp(4, 20000);
            for s in 0..n {
                let (mut r1, mut r2) = (((s as f32 + 0.5) * 0.618_034).fract(), ((s as f32 + 0.5) * 0.754_878).fract());
                if r1 + r2 > 1.0 {
                    (r1, r2) = (1.0 - r1, 1.0 - r2);
                }
                let q = [0, 1].map(|c| uv[0][c] + r1 * (uv[1][c] - uv[0][c]) + r2 * (uv[2][c] - uv[0][c]));
                let at = |t: f32, n: u32| ((t.rem_euclid(1.0) * n as f32) as u32).min(n - 1);
                let c = &img.px[((at(q[1], img.h) * img.w + at(q[0], img.w)) * 4) as usize..][..4];
                of[c[3] as usize] += area / n as f64;
                drawn[c[0].max(c[1]).max(c[2]) as usize * c[3] as usize] += area / n as f64;
                lum += c[0].max(c[1]).max(c[2]) as f64 * c[3] as f64 * area / n as f64;
                all += area / n as f64;
            }
        }
        if all <= 0.0 {
            continue;
        }
        let part = |s: f64| { let mut u = 0.0; of.iter().position(|a| { u += a; u >= s * all }).unwrap_or(255) };
        let top = part(0.995);
        let over = |lo: f64, hi: f64| of.iter().enumerate().filter(|(v, _)| *v as f64 > lo * top as f64 && *v as f64 <= hi * top as f64 || *v > top && hi >= 1.0).map(|x| x.1).sum::<f64>() / all;
        let w = of.iter().enumerate().map(|(v, a)| v as f64 * a).sum::<f64>().max(1e-9);
        let mut u = 0.0;
        let most = drawn.iter().rposition(|a| { u += a; u * 1000.0 >= all }).unwrap_or(0);
        let share = |lo: f64, hi: f64| drawn.iter().enumerate().filter(|(v, _)| *v as f64 > lo * most as f64 && *v as f64 <= hi * most as f64).map(|x| x.1).sum::<f64>() / all;
        let l = led.leds.iter().find(|l| l.node == node).map(|l| match l.what { leds::LedKind::Lights(v, hot, _) => format!("lights{v:.2}{}", if hot { "hot" } else { "" }), _ => "led".into() }).unwrap_or_default();
        let em = m.prop("ksEmissive").map(|p| p.v3[0].max(p.v3[1]).max(p.v3[2])).unwrap_or(0.0);
        println!("{}\t{}\t{}\t{}\t{}\t{:?}\t{l}\t{}\t{}\t{em:.2}\t{}\t{all:.1}\t{}\t{}\t{top}\t{:.3}\t{:.3}\t{:.0}\t{:.4}\t{:.4}\t{:.4}\t{}", car.folder, i.node, m.name, m.shader, i.cockpit as u8,
            materials::kind_of(m, &i.node, i.under == geometry::Under::Wheel, i.blur, true, &h),
            backlights.get(&node).map(|c| format!("{c:.2?}")).unwrap_or_default(), lp.glowing.contains(&node) as u8,
            by.get(&node).map(|v| v.join(" ")).unwrap_or_default(), part(0.5), part(0.9), over(0.5, 1.0), over(0.1, 0.5), lum / w, most as f64 / 65025.0, share(0.45, 99.0), share(0.1, 0.45), m.texture("txDiffuse").unwrap_or(""));
    }
    Ok(())
}
