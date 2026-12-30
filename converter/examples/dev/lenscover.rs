//! dev: which glass `car::covers` takes for a lamp's lens.
//! lenscover <ac1 car dir>...: one TSV row per mesh with such glass: car,
//! material, mesh, triangles, area (cm2) and diagonal (m) of the lenses, and
//! the area of what stays window in the mesh.
use aceconv::ac1::kn5::Kn5;
use aceconv::car::{covers, frame, geometry};

pub fn main() -> anyhow::Result<()> {
    for d in crate::args().skip(1) {
        let row = || -> anyhow::Result<()> {
            let car = aceconv::ac1::car::Car::open(std::path::Path::new(&d))?;
            let mut k: Kn5 = car.kn5()?;
            aceconv::car::csp::apply(&car.dir, &car.folder, &mut k);
            let insts = geometry::flatten(&k, &mut Vec::new());
            let is_lens = |i: &geometry::Inst| k.materials.get(i.material).is_some_and(covers::marked);
            let area = |i: &geometry::Inst| {
                (0..i.mesh.index_count() / 3).map(|t| {
                    let p = [0, 1, 2].map(|j| {
                        let q = i.mesh.position(i.mesh.index(t * 3 + j) as usize);
                        frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64])
                    });
                    let (a, b) = ([0, 1, 2].map(|c| p[1][c] - p[0][c]), [0, 1, 2].map(|c| p[2][c] - p[0][c]));
                    let c = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
                    c.iter().map(|v| v * v).sum::<f64>().sqrt() / 2.0
                }).sum::<f64>() * 1e4
            };
            for i in insts.iter().filter(|i| is_lens(i)) {
                let rest: f64 = insts.iter().filter(|o| !is_lens(o) && o.path == i.path).map(area).sum();
                let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
                for v in 0..i.mesh.index_count() {
                    let q = i.mesh.position(i.mesh.index(v) as usize);
                    let w = frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64]);
                    lo = [0, 1, 2].map(|c| lo[c].min(w[c]));
                    hi = [0, 1, 2].map(|c| hi[c].max(w[c]));
                }
                println!("{}\t{}\t{}\t{}\t{:.0}\t{:.2}\t{:.0}\t{:.1?}..{:.1?}", car.folder, k.materials[i.material].name, i.node, i.mesh.index_count() / 3, area(i),
                    (0..3).map(|c| (hi[c] - lo[c]).powi(2)).sum::<f64>().sqrt(), rest, lo, hi);
            }
            Ok(())
        };
        if let Err(e) = row() {
            println!("{d}\t!\t{e}");
        }
    }
    Ok(())
}
