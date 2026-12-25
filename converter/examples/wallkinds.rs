//! Which of a track's solid meshes are only felt (physics_only) and which are
//! seen as well, by the kind of surface: what opening a wall has to cut.
//!
//! cargo run --release --example wallkinds -- <content.kspkg> <track>...

use aceconv::io::kspkg::Pkg;
use aceconv::io::pb::Msg;
use std::collections::BTreeMap;

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let pkg = Pkg::open(std::path::Path::new(&a[1]))?;
    for t in &a[2..] {
        let pre = format!("content\\tracks\\{}\\", t.to_lowercase());
        let scenes: Vec<(String, Msg)> = pkg.entries.iter().filter(|e| { let p = e.path.to_lowercase(); p.starts_with(&pre) && p.ends_with(".scene") && e.size > 0 && e.size < 20 << 20 }).filter_map(|e| Some((e.path[pre.len()..].to_string(), Msg::parse(&pkg.read(e).ok()?).ok()?))).collect();
        let mut kinds: BTreeMap<String, u64> = BTreeMap::new();
        for d in scenes.iter().flat_map(|s| s.1.subs(2)).filter_map(|e| e.sub(50).and_then(|a| a.sub(109))) {
            for s in d.subs(1) { kinds.insert(s.str(1).unwrap_or_default().to_lowercase(), s.varint(2).unwrap_or(1)); }
        }
        println!("== {t}: surface kinds {kinds:?}");
        let mut n: BTreeMap<(String, u64, bool), (usize, usize)> = BTreeMap::new();
        let mut inst: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for (_, m) in &scenes {
            for e in m.subs(2) {
                let at = e.sub(50).unwrap_or_default();
                if let Some(d) = at.sub(100) {
                    let s = d.str(2).unwrap_or_default().to_lowercase();
                    let k = kinds.get(&s).copied().unwrap_or(0);
                    let only = d.varint(3) == Some(1);
                    let c = n.entry((s.clone(), k, only)).or_default();
                    c.0 += 1;
                    if k >= 2 {
                        let l = d.str(1).and_then(|p| pkg.find(&p)).and_then(|e| pkg.read(e).ok()).and_then(|b| Msg::parse(&b).ok()).and_then(|m| m.sub(5));
                        if let Some(l) = l {
                            c.1 += l.bytes(11).map(aceconv::io::pb::varints).map_or(0, |v| v.len() / 3);
                            if c.0 == 1 { println!("   {} streams {:?}", d.str(1).unwrap_or_default(), l.fields.iter().map(|f| (f.num, match &f.val { aceconv::io::pb::Val::Bytes(b) => b.len(), _ => 0 })).filter(|x| x.1 > 0).collect::<Vec<_>>()); }
                        }
                    }
                }
                if let Some(d) = at.sub(105) {
                    let c = d.sub(7).and_then(|i| i.bytes(2).map(|b| b.len() / 12)).unwrap_or(0);
                    let k = format!("surface {:?} collider {} only {}", d.str(3).unwrap_or_default(), d.get(10).is_some(), d.varint(4) == Some(1));
                    let q = inst.entry(k).or_default();
                    q.0 += 1; q.1 += c;
                }
            }
        }
        for ((s, k, o), (c, tris)) in n { println!("  SMesh {s:?} kind {k} physics only {o}: {c}, {tris} triangles"); }
        for (k, (c, i)) in inst { println!("  ISMesh {k}: {c} sets, {i} instances"); }
    }
    Ok(())
}
