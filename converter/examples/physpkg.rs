//! AC1 cars converted as far as their physics only, each as a package of its
//! own (its data files and tyres): what a drive test needs, half a minute of
//! one core a car, so a whole library can be driven under EVO's rules.
//!
//! cargo run --release --example physpkg -- <out dir> <car dir>...

use aceconv::car::{csp, frame, identity, physics, script};
use aceconv::files::Files;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let content = aceconv::io::gamedir::evo_content();
    let (donor, _) = aceconv::batch::donor_paths()?;
    let pd = aceconv::car::physics_donor(&donor)?;
    let out = Path::new(&a[1]);
    std::fs::create_dir_all(out)?;
    let next = AtomicUsize::new(2);
    let threads = std::env::var("ACECONV_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(3usize);
    rayon::ThreadPoolBuilder::new().num_threads(threads).build_global()?;
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let Some(dir) = a.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
                let p = Path::new(dir);
                let name = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                let one = || -> anyhow::Result<String> {
                    let mut car = aceconv::ac1::car::Car::open(p)?;
                    for n in script::apply(&mut car) {
                        eprintln!("{name}: {n}");
                    }
                    let ident = identity::identity(&car, None, &Default::default(), &Default::default());
                    let mut d = Files::default();
                    for (k, v) in &pd {
                        d.put(k, v.clone());
                    }
                    let mut files = identity::clone_donor(d, &ident);
                    let mut k = car.kn5()?;
                    csp::apply(&car.dir, &car.folder, &mut k);
                    let frame = frame::Frame::build(&car, &k);
                    physics::write(&mut files, &ident.id, &ident.stem, &car, &frame, Some(&content))?;
                    let base = ident.base();
                    let data = format!("{base}\\data\\").to_lowercase();
                    let mut keep: Vec<(String, Vec<u8>)> = files.map.into_iter().filter(|(k, _)| k.to_lowercase().starts_with(&data) || k.to_lowercase().contains("\\tyres")).collect();
                    aceconv::io::kspkg::write(&out.join(format!("{}.kspkg", ident.id)), &mut keep)?;
                    Ok(ident.id.clone())
                };
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(one)) {
                    Ok(Ok(id)) => println!("{id}\t{name}"),
                    Ok(Err(e)) => println!("ERROR\t{name}\t{e:#}"),
                    Err(_) => println!("ERROR\t{name}\tpanic"),
                }
            });
        }
    });
    Ok(())
}
