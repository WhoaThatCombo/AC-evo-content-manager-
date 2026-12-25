//! What the scenes of the game's own tracks are made of, for building a new
//! track from one: entities by kind and scene, how many carry a surface (are
//! driven on or hit), and whether names and guids tell them apart.
//!
//! cargo run --release --example scenekinds -- <content.kspkg> <track>...

use aceconv::io::kspkg::Pkg;
use aceconv::io::pb::{Msg, Val};
use std::collections::{BTreeMap, HashMap};

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let pkg = Pkg::open(std::path::Path::new(&a[1]))?;
    for t in &a[2..] {
        let pre = format!("content\\tracks\\{}\\", t.to_lowercase());
        let (mut names, mut ids): (HashMap<String, usize>, HashMap<[u8; 8], usize>) = Default::default();
        let mut surf: BTreeMap<(String, String), usize> = BTreeMap::new();
        println!("== {t}");
        for e in pkg.entries.iter().filter(|e| { let p = e.path.to_lowercase(); p.starts_with(&pre) && p.ends_with(".scene") }) {
            let Ok(m) = Msg::parse(&pkg.read(e)?) else { println!("  ?? {}", e.path); continue };
            let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
            let (mut inst, mut withsurf, mut moved, mut par) = (0usize, 0, 0, 0);
            for x in m.subs(2) {
                let k = x.str(3).unwrap_or_default();
                *names.entry(x.str(1).unwrap_or_default()).or_default() += 1;
                if let Some(Val::F64(g)) = x.get(12) { *ids.entry(*g).or_default() += 1; }
                let at = x.sub(50).unwrap_or_default();
                if let Some(d) = at.sub(100) {
                    if let Some(s) = d.str(2).filter(|s| !s.is_empty()) {
                        withsurf += 1;
                        *surf.entry((e.path[pre.len()..].to_string(), s)).or_default() += 1;
                    }
                    if x.sub(4).and_then(|t| t.sub(1)).map_or(false, |p| [1, 2, 3].iter().any(|n| p.f32(*n).unwrap_or(0.0).abs() > 0.01)) { moved += 1; }
                }
                if let Some(n) = at.sub(105).and_then(|d| d.sub(7)).and_then(|i| i.bytes(2).map(|b| b.len() / 12)) { inst += n; }
                if x.get(5).is_some() || x.get(6).is_some() { par += 1; }
                *kinds.entry(k).or_default() += 1;
            }
            println!("  {} {} B: {:?} instances {inst} surfaced {withsurf} placed {moved} f5/f6 {par}", &e.path[pre.len()..], e.size, kinds);
        }
        println!("  names {} ({} used twice), guids {} ({} twice)", names.len(), names.values().filter(|n| **n > 1).count(), ids.len(), ids.values().filter(|n| **n > 1).count());
        println!("  surfaces {surf:?}");
    }
    Ok(())
}
