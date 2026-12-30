//! dev: AC1's brake discs as they are lit.
//! disclook <ac1 car dir>...: one TSV row per disc material: car, material,
//! shader, ksAmbient, ksDiffuse, ksSpecular, ksSpecularEXP, reflection, its
//! picture on the discs (brightest channel, sRGB: quarter, half, three quarters
//! and nine tenths of the area are under), the alpha half of it is under.
use aceconv::car::materials::{self, Kind};
use aceconv::car::{faint, geometry};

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
    let insts = geometry::flatten(&k, &mut Vec::new());
    let h = materials::Hints::from_data(car.ini("lights.ini"), car.ini("mirrors.ini"), Default::default());
    let tex = materials::Tex::new(&k, "x");
    for (mi, m) in k.materials.iter().enumerate() {
        let on: Vec<&geometry::Inst> = insts.iter().filter(|i| i.material == mi && !i.cockpit && materials::kind_of(m, &i.node, i.under == geometry::Under::Wheel, i.blur, false, &h) == Kind::Disc).collect();
        if on.is_empty() {
            continue;
        }
        let Some((img, _, _)) = m.texture("txDiffuse").and_then(|t| tex.image(t, None)) else { continue };
        let s = faint::surface(on.into_iter(), &img);
        let all: f64 = s.iter().map(|x| x.1).sum();
        let under = |f: &dyn Fn(&[u8; 4]) -> u8, q: f64| {
            let mut of = [0f64; 256];
            s.iter().for_each(|(c, a)| of[f(c) as usize] += a);
            let mut u = 0.0;
            of.iter().position(|a| { u += a; u >= q * all }).unwrap_or(255)
        };
        let hi = |c: &[u8; 4]| c[0].max(c[1]).max(c[2]);
        let p = |n: &str| materials::prop(m, n).unwrap_or(-1.0);
        println!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.3}\t{}\t{}\t{}\t{}\t{}", car.folder, m.name, m.shader, p("ksAmbient"), p("ksDiffuse"), p("ksSpecular"), p("ksSpecularEXP"),
            materials::reflection(m), under(&hi, 0.25), under(&hi, 0.5), under(&hi, 0.75), under(&hi, 0.9), under(&|c| c[3], 0.5));
    }
    Ok(())
}
