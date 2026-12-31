//! `aceconv map ...`: the map builder on the command line.

use anyhow::{anyhow, bail, Result};
use std::path::Path;

pub const USAGE: &str = "  map build <project> <out dir> [--content <content.kspkg>] [--tracks <mods\\\\content\\\\tracks>] [--quick | --look]
                                            build a track editor project -> <out>\\\\<id>\\\\
  map new <project> --name <name> [--template <id> | --from <installed track folder>]
                                            make a project folder (templates: empty, small_circuit, touge,
                                            drift_lot, city_block, island)
  map check <project>                       read a project and list what will not build as drawn
  map library <out.json>                    the asset library's shapes for the editor
  map textures <out dir> [name...]          draw the builder's own surfaces as .png (to look at)";

/// Save a picture for people.
pub fn png(p: &Path, img: &crate::io::texture::Image) -> Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    image::save_buffer(p, &img.px, img.w, img.h, image::ColorType::Rgba8).map_err(|e| anyhow!("write {}: {e}", p.display()))
}

pub fn run(a: &[String]) -> Result<()> {
    let arg = |i: usize| a.get(i).ok_or_else(|| anyhow!("missing argument\n\n{USAGE}"));
    match a.first().map(|s| s.as_str()) {
        Some("textures") => {
            let out = Path::new(arg(1)?);
            let names: Vec<&str> = if a.len() > 2 { a[2..].iter().map(|s| s.as_str()).collect() } else { super::tex::ALL.to_vec() };
            for n in names {
                let t = std::time::Instant::now();
                let Some(c) = super::tex::make(n) else { bail!("no picture named {n}") };
                png(&out.join(format!("{n}.png")), &c.albedo(true))?;
                png(&out.join(format!("{n}_nm.png")), &c.normal(1.0))?;
                println!("{n}: {} x {}, mean {:.3}, rough {:.2}, {:.1} s", c.w, c.h, super::paint::luma(c.mean()), c.mean_rough(), t.elapsed().as_secs_f32());
            }
        }
        Some("build") => {
            let opt = |n: &str| a.iter().position(|x| x == n).and_then(|i| a.get(i + 1)).map(std::path::PathBuf::from);
            let o = super::Options { content: opt("--content"), tracks: opt("--tracks"), quick: a.iter().any(|x| x == "--quick"), look: a.iter().any(|x| x == "--look") };
            let last = std::sync::Mutex::new(String::new());
            let b = super::build_with(Path::new(arg(1)?), Path::new(arg(2)?), &o, &|f, what| {
                // one line per stage, for whoever reads the output
                let mut l = last.lock().unwrap();
                if *l != what {
                    println!("{:3.0} % {what}", f * 100.0);
                    *l = what.to_string();
                }
            })?;
            for l in &b.report {
                println!("{l}");
            }
            for n in &b.notes {
                println!("note: {n}");
            }
            println!("-> {}", b.dir.display());
        }
        Some("new") => {
            let opt = |n: &str| a.iter().position(|x| x == n).and_then(|i| a.get(i + 1)).map(|s| s.as_str());
            let p = super::templates::new(Path::new(arg(1)?), opt("--name").unwrap_or(""), opt("--template").unwrap_or(""), opt("--from").map(Path::new))?;
            println!("{} ({}) -> {}", p.name, p.id, p.dir.display());
        }
        Some("check") => {
            let n = super::check(Path::new(arg(1)?))?;
            for x in &n {
                println!("{x}");
            }
            println!("{}", if n.is_empty() { "nothing to complain about".to_string() } else { format!("{} thing(s) to look at", n.len()) });
        }
        Some("library") => {
            let out = Path::new(arg(1)?);
            let pkg = super::shelf::archive(&crate::io::gamedir::evo_content());
            let j = super::library::json_with(pkg.as_ref());
            if let Some(d) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(d)?;
            }
            std::fs::write(out, serde_json::to_vec(&j)?)?;
            println!("{} assets -> {}", j["assets"].as_array().map_or(0, |a| a.len()), out.display());
        }
        _ => bail!("{USAGE}"),
    }
    Ok(())
}
