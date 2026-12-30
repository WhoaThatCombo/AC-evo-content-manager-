//! dev: the cabin's lit parts without a picture.
//! blanklit <ac1 car dir>...: one TSV row per lit mesh of the cabin whose
//! colour map is one colour all over it: car, mesh, material, kind, LED or
//! backlight (its colour), lit always, own glow, whether a CSP script draws on
//! it, area (cm2), its bounds' sides (cm), that colour, colour map.
use aceconv::car::{faint, frame, fx, geometry, leds, lights, materials};

pub fn main() -> anyhow::Result<()> {
    for d in crate::args().skip(1) {
        if let Err(e) = rows(&d) {
            println!("{d}\t!\t{e}");
        }
    }
    Ok(())
}

fn rows(d: &str) -> anyhow::Result<()> {
    let car = aceconv::ac1::car::Car::open(std::path::Path::new(d))?;
    let mut k = car.kn5()?;
    aceconv::car::csp::apply(&car.dir, &car.folder, &mut k);
    let f = frame::Frame::build(&car, &k);
    let insts = geometry::flatten(&k, &mut Vec::new());
    let mut h = materials::Hints::from_data(car.ini("lights.ini"), car.ini("mirrors.ini"), Default::default());
    let lp = lights::prepare(&car, &k, &insts, &f, &mut h);
    let backlights = h.backlights.clone();
    let _ = leds::prepare(&car, &k, &insts, &Default::default(), "x", &mut h);
    let drawn: Vec<String> = fx::csp_config(&car).map(|(_, s)| s.iter().filter(|s| s.name.starts_with("SCRIPTABLE_DISPLAY")).flat_map(|s| s.get("MESHES").or(s.get("NAME")).map(fx::name_list).unwrap_or_default()).collect()).unwrap_or_default();
    let tex = materials::Tex::new(&k, "x");
    for i in insts.iter() {
        let node = i.node.to_lowercase();
        let Some(m) = k.materials.get(i.material) else { continue };
        let em = m.prop("ksEmissive").map(|p| p.v3[0].max(p.v3[1]).max(p.v3[2])).unwrap_or(0.0);
        let interior = i.cockpit || h.cabin.contains(&node) || h.leds.contains(&node);
        if !interior || !(em > 0.05 || backlights.contains_key(&node)) {
            continue;
        }
        let Some((img, _, _)) = m.texture("txDiffuse").and_then(|t| tex.image(t, None)) else { continue };
        let s = faint::surface(std::iter::once(i), &img);
        let (lo, hi) = s.iter().fold(([255u8; 3], [0u8; 3]), |(l, h), (c, _)| ([0, 1, 2].map(|x| l[x].min(c[x])), [0, 1, 2].map(|x| h[x].max(c[x]))));
        if s.is_empty() || (0..3).any(|c| hi[c].saturating_sub(lo[c]) >= 13) {
            continue;
        }
        let (a, b) = geometry::world_box(i);
        println!("{}\t{}\t{}\t{:?}\t{}\t{}\t{}\t{em:.2}\t{}\t{:.0}\t{:.0?}\t{hi:?}\t{}", car.folder, i.node, m.name, materials::kind_of(m, &i.node, false, i.blur, true, &h),
            if h.leds.contains(&node) { "led" } else { "" }, backlights.get(&node).map(|c| format!("{c:.1?}")).unwrap_or_default(), lp.glowing.contains(&node) as u8,
            drawn.contains(&node) as u8, s.iter().map(|x| x.1).sum::<f64>(), [0, 1, 2].map(|c| (b[c] - a[c]) * 100.0), m.texture("txDiffuse").unwrap_or(""));
    }
    Ok(())
}
