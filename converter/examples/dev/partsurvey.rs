//! dev: a car's parts as the converter reads them.
//! partsurvey <ac1 car dir>...: one TSV row per mesh: car, mesh, material,
//! shader, kn5 blend mode, in the cockpit, inside its bounds, kind, whether a
//! lamp by the car's data, area (cm2), centre (m, x left, y up, z ahead),
//! the steering wheel's, the part's bounds, colour map, properties.
use aceconv::car::{frame, geometry, lights, materials};

pub fn main() -> anyhow::Result<()> {
    for d in crate::args().skip(1) {
        let row = || -> anyhow::Result<()> {
            let car = aceconv::ac1::car::Car::open(std::path::Path::new(&d))?;
            let mut k = car.kn5()?;
            aceconv::car::csp::apply(&car.dir, &car.folder, &mut k);
            let f = frame::Frame::build(&car, &k);
            let insts = geometry::flatten(&k, &mut Vec::new());
            let mut h = materials::Hints::from_data(car.ini("lights.ini"), car.ini("mirrors.ini"), Default::default());
            let lp = lights::prepare(&car, &k, &insts, &f, &mut h);
            // the steering wheel, by which the cabin is found
            let wheel = f.node_world.iter().find(|(n, _)| n.eq_ignore_ascii_case("STEER_HR")).map(|(_, m)| format!("{:.2?}", f.evo([m[12], m[13], m[14]]))).unwrap_or_default();
            let cb = geometry::cockpit_box(&insts);
            for i in insts.iter() {
                let Some(m) = k.materials.get(i.material) else { continue };
                let p = |v: usize| { let q = i.mesh.position(v); f.evo(frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64])) };
                let (mut area, mut c) = (0f64, [0f64; 3]);
                let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
                for t in 0..i.mesh.index_count() / 3 {
                    let q = [0, 1, 2].map(|j| p(i.mesh.index(t * 3 + j) as usize));
                    let (a, b) = ([0, 1, 2].map(|c| q[1][c] - q[0][c]), [0, 1, 2].map(|c| q[2][c] - q[0][c]));
                    let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
                    let s = n.iter().map(|v| v * v).sum::<f64>().sqrt() * 0.5e4;
                    for v in &q {
                        lo = [0, 1, 2].map(|x| lo[x].min(v[x]));
                        hi = [0, 1, 2].map(|x| hi[x].max(v[x]));
                    }
                    area += s;
                    c = [0, 1, 2].map(|x| c[x] + s * (q[0][x] + q[1][x] + q[2][x]) / 3.0);
                }
                let c = c.map(|v| v / area.max(1e-9));
                let node = i.node.to_lowercase();
                let fs = lp.funcs.get(&node).map(|s| format!("{s:?}")).unwrap_or_default();
                let props: Vec<String> = m.props.iter().map(|(n, p)| format!("{n}={}", p.value)).collect();
                println!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:?}\t{fs}\t{area:.0}\t{:.2?}\t{}\t{:.2?}\t{:.2?}\t{}\t{}", car.folder, i.node, m.name, m.shader, m.blend_mode, i.cockpit as u8,
                    geometry::in_cockpit_box(i, cb) as u8, materials::kind_of(m, &i.node, i.under == geometry::Under::Wheel, i.blur, i.cockpit, &h), c, wheel, lo, hi, m.texture("txDiffuse").unwrap_or(""), props.join(" "));
            }
            Ok(())
        };
        if let Err(e) = row() {
            println!("{d}\t!\t{e}");
        }
    }
    Ok(())
}
