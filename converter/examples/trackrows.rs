//! The rows of system\track_containers.table for some tracks: event, layout,
//! drivers, length and the containers each loads.
//!
//! cargo run --release --example trackrows -- <content.kspkg> [display name]...

use aceconv::io::kspkg::Pkg;
use aceconv::io::pb::{Msg, Val};

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let pkg = Pkg::open(std::path::Path::new(&a[1]))?;
    let table = |n: &str| -> anyhow::Result<Vec<Msg>> {
        let b = pkg.read(pkg.find(n).ok_or_else(|| anyhow::anyhow!("no {n}"))?)?;
        Ok(Msg::parse(&b)?.sub(2).map(|t| t.subs(3)).unwrap_or_default())
    };
    for l in table("system\\tracks.table")? {
        if let Some(d) = l.sub(2) {
            println!("{:?} {:?} {:?} {:?}", d.str(1).unwrap_or_default(), d.str(3).unwrap_or_default(), d.str(4).unwrap_or_default(), d.str(5).unwrap_or_default());
        }
    }
    for l in table("system\\track_containers.table")? {
        let Some(d) = l.sub(8) else { continue };
        let of = d.str(10).unwrap_or_default();
        if !a[2..].iter().any(|n| n.eq_ignore_ascii_case(&of)) {
            continue;
        }
        let c: Vec<String> = d.all(11).filter_map(|v| if let Val::Bytes(b) = v { Some(String::from_utf8_lossy(b).rsplit('\\').next().unwrap_or("").replace(".scene", "")) } else { None }).collect();
        let nums: Vec<String> = d.fields.iter().filter(|f| ![1, 10, 11, 14, 18].contains(&f.num)).map(|f| format!("f{}={}", f.num, match &f.val { Val::Varint(v) => v.to_string(), Val::Bytes(b) => String::from_utf8_lossy(b).into_owned(), v => format!("{v:?}") })).collect();
        println!("{of} | {:?} | {:?} | {} | {}", d.str(1).unwrap_or_default(), d.str(14).unwrap_or_default(), nums.join(" "), c.join(", "));
    }
    Ok(())
}
