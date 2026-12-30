//! dev: AC1's windows and panes over the instruments.
//! glasssurvey <ac1 car dir>...: one TSV row per glass material, role and side:
//! car, material, shader, kind, cabin side, meshes, its picture's mean
//! (sRGB, alpha last), the alpha half of it is under, its reflection
//! (`materials::reflection`), ksAmbient, ksDiffuse, ksSpecular.
use aceconv::car::materials::{self, Kind};
use aceconv::car::{covers, frame, geometry, leds, lights};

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
    lights::prepare(&car, &k, &insts, &f, &mut h);
    leds::prepare(&car, &k, &insts, &Default::default(), "x", &mut h);
    let mut tex = materials::Tex::new(&k, "x");
    let mut by: std::collections::BTreeMap<(usize, String, bool), usize> = Default::default();
    for i in &insts {
        let m = &k.materials[i.material];
        let inside = i.cockpit || h.cabin.contains(&i.node.to_lowercase());
        let kind = materials::kind_of(m, &i.node, i.under == geometry::Under::Wheel, i.blur, inside, &h);
        if matches!(kind, Kind::Glass | Kind::GaugeGlass) && !covers::marked(m) {
            *by.entry((i.material, format!("{kind:?}"), inside)).or_default() += 1;
        }
    }
    for ((mi, kind, inside), n) in by {
        let m = &k.materials[mi];
        let Some((mu, a)) = tex.pane(m, None) else { continue };
        let p = |n: &str| materials::prop(m, n).unwrap_or(-1.0);
        println!("{}\t{}\t{}\t{kind}\t{}\t{n}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{a:.2}\t{:.3}\t{}\t{}\t{}", car.folder, m.name, m.shader, inside as u8, mu[0], mu[1], mu[2], mu[3],
            materials::reflection(m), p("ksAmbient"), p("ksDiffuse"), p("ksSpecular"));
    }
    Ok(())
}
