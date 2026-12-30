//! dev: the parts of the cabin the headlamps light, and pictures with a 1-bit alpha.
//! dialsurvey <ac1 car dir>...: TSV rows
//! `lit`: car, mesh, material, cut out, ksAmbient, ksDiffuse, light by day, hue,
//! value, area (cm2), the picture's light on its surface (linear, brightest
//! channel; percentiles 10, 50, 90, 99), the share under a tenth of the last,
//! under alpha 26 of 255 the share and the mean colour, the print's mean colour,
//! needles over it, colour map;
//! `bit`: car, material, shader, blend, cut out, area (cm2), the share that DXT1
//! leaves out, colour map;
//! `mask`: car, mesh, material, an LED, lit picture of the parts whose lit picture
//! is a mask per channel.
use aceconv::car::{faint, frame, geometry, leds, lights, materials};
use aceconv::io::texture::srgb_to_lin;

pub fn main() -> anyhow::Result<()> {
    for d in crate::args().skip(1) {
        if let Err(e) = row(&d) {
            println!("err\t{d}\t{e}");
        }
    }
    Ok(())
}

fn mean(s: &[([u8; 4], f64)], of: &dyn Fn(&[u8; 4]) -> bool) -> (f64, [f64; 3]) {
    let (mut m, mut n, mut all) = ([0f64; 3], 0f64, 0f64);
    for (c, a) in s {
        all += a;
        if of(c) {
            n += a;
            (0..3).for_each(|i| m[i] += srgb_to_lin(c[i]) as f64 * a);
        }
    }
    (n / all.max(1e-9), m.map(|v| v / n.max(1e-9)))
}

fn row(d: &str) -> anyhow::Result<()> {
    let car = aceconv::ac1::car::Car::open(std::path::Path::new(d))?;
    let mut k = car.kn5()?;
    aceconv::car::csp::apply(&car.dir, &car.folder, &mut k);
    let f = frame::Frame::build(&car, &k);
    let insts = geometry::flatten(&k, &mut Vec::new());
    let mut h = materials::Hints::from_data(car.ini("lights.ini"), car.ini("mirrors.ini"), Default::default());
    lights::prepare(&car, &k, &insts, &f, &mut h);
    let led = leds::prepare(&car, &k, &insts, &Default::default(), "x", &mut h);
    let tex = materials::Tex::new(&k, "x");
    let specs = aceconv::car::needles::car_specs(&car.dir, &car.data, &mut Vec::new());
    let needles: Vec<_> = insts.iter().filter(|i| specs.iter().any(|s| i.path.split('/').any(|p| p.eq_ignore_ascii_case(&s.object)) || i.node.eq_ignore_ascii_case(&s.object))).map(geometry::world_box).collect();
    for l in led.leds.iter() {
        let leds::LedKind::Lights(v, hot, day) = l.what else { continue };
        let Some(i) = insts.iter().find(|i| i.node.to_lowercase() == l.node) else { continue };
        let m = &k.materials[i.material];
        let Some((img, _, _)) = m.texture("txDiffuse").and_then(|t| tex.image(t, None)) else { continue };
        let s = faint::surface(insts.iter().filter(|i| i.node.to_lowercase() == l.node), &img);
        let cut = materials::cuts_out(m, 0.0);
        let mut lum: Vec<(f32, f64)> = s.iter().map(|(c, a)| (srgb_to_lin(c[0].max(c[1]).max(c[2])) * if cut { c[3] as f32 / 255.0 } else { 1.0 }, *a)).collect();
        lum.sort_by(|a, b| a.0.total_cmp(&b.0));
        let all: f64 = lum.iter().map(|x| x.1).sum();
        let at = |q: f64| { let mut u = 0.0; lum.iter().find(|x| { u += x.1; u >= q * all }).map_or(0.0, |x| x.0) };
        let top = at(0.99);
        let dark = lum.iter().filter(|x| x.0 < 0.1 * top).map(|x| x.1).sum::<f64>() / all.max(1e-9);
        let (hs, hc) = mean(&s, &|c| c[3] < 26);
        let (_, pc) = mean(&s, &|c| c[3] > 128);
        let (a, b) = geometry::world_box(i);
        let over = needles.iter().filter(|(p, q)| (0..3).all(|c| q[c] > a[c] - 0.02 && p[c] < b[c] + 0.02)).count();
        let p = |n: &str, d: f32| materials::prop(m, n).unwrap_or(d);
        let (amb, dif) = (p("ksAmbient", 0.3), p("ksDiffuse", 0.4));
        println!("lit\t{}\t{}\t{}\t{}\t{amb}\t{dif}\t{:.3}\t{:.2?}\t{v:.3}{}\t{day}\t{all:.1}\t{:.4}\t{:.4}\t{:.4}\t{top:.4}\t{dark:.3}\t{hs:.3}\t{hc:.3?}\t{pc:.3?}\t{over}\t{}", car.folder, i.node, m.name, cut as u8,
            materials::cabin_tint(amb, dif), l.colour, if hot { "hot" } else { "" }, at(0.1), at(0.5), at(0.9), m.texture("txDiffuse").unwrap_or(""));
    }
    for i in insts.iter().filter(|i| h.channels.contains(&i.node.to_lowercase()) && (i.cockpit || h.cabin.contains(&i.node.to_lowercase()))) {
        let Some(m) = k.materials.get(i.material).filter(|m| m.shader.to_lowercase().contains("emissive")) else { continue };
        println!("mask\t{}\t{}\t{}\t{}\t{}", car.folder, i.node, m.name, h.leds.contains(&i.node.to_lowercase()) as u8, m.texture(leds::LIT_PICTURE).unwrap_or("-"));
    }
    let mut bits: std::collections::BTreeMap<usize, Vec<&geometry::Inst>> = Default::default();
    insts.iter().for_each(|i| bits.entry(i.material).or_default().push(i));
    for (mi, is) in bits {
        let Some(m) = k.materials.get(mi) else { continue };
        let Some(t) = m.texture("txDiffuse").and_then(|n| k.textures.iter().find(|t| t.name.eq_ignore_ascii_case(n))) else { continue };
        if t.data.len() < 128 || &t.data[..4] != b"DDS " || !(&t.data[84..88] == b"DXT1" || &t.data[84..88] == b"DX10" && matches!(t.data[128], 71 | 72)) {
            continue;
        }
        let Ok(img) = aceconv::io::texture::decode_any(t.data) else { continue };
        let s = faint::surface(is.iter().copied(), &img);
        let (all, out) = (s.iter().map(|x| x.1).sum::<f64>(), s.iter().filter(|x| x.0[3] < 128).map(|x| x.1).sum::<f64>());
        if out > 0.0 {
            println!("bit\t{}\t{}\t{}\t{}\t{}\t{all:.1}\t{:.4}\t{}", car.folder, m.name, m.shader, m.blend_mode, materials::cuts_out(m, 0.0) as u8, out / all, t.name);
        }
    }
    Ok(())
}
