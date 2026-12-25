//! Containers the game's own tracks put somewhere else than at the origin.
//!
//! cargo run --release --example containerplaces -- <content.kspkg>

use aceconv::io::kspkg::Pkg;
use aceconv::io::pb::Msg;

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let pkg = Pkg::open(std::path::Path::new(&a[1]))?;
    for s in aceconv::map::stock::list(&pkg) {
        let Some(e) = pkg.find(&format!("{}{}", s.prefix(), s.scene)) else { continue };
        let m = Msg::parse(&pkg.read(e)?)?;
        let v = |m: Option<Msg>, d: f32| m.map_or([d; 3], |p| [1, 2, 3].map(|k| p.f32(k).unwrap_or(if d == 1.0 && p.fields.is_empty() { 1.0 } else { 0.0 })));
        for e in m.subs(2) {
            let Some(c) = e.sub(50).and_then(|x| x.sub(121)).and_then(|c| c.str(1)) else { continue };
            let t = e.sub(4).unwrap_or_default();
            let (p, r, k) = (v(t.sub(1), 0.0), v(t.sub(2), 0.0), v(t.sub(3), 1.0));
            if p.iter().chain(&r).any(|x| x.abs() > 1e-3) || k.iter().any(|x| (x - 1.0).abs() > 1e-3) {
                println!("{} {} at {p:.2?} turned {r:.2?} size {k:.3?}", s.folder, c.rsplit('\\').next().unwrap_or(""));
            }
        }
    }
    Ok(())
}
