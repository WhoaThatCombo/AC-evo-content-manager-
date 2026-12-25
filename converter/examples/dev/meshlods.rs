//! meshlods <list of mesh paths> : per mesh its size, where it stops, and each level: from, triangles, materials
use aceconv::io::pb::Msg;
pub fn main() {
    let pkg = aceconv::io::kspkg::Pkg::open(&aceconv::io::gamedir::evo_content()).unwrap();
    for l in std::fs::read_to_string(crate::args().nth(1).unwrap()).unwrap().lines() {
        let Some(m) = pkg.find(&l.replace('/', "\\")).and_then(|e| pkg.read(e).ok()).and_then(|b| Msg::parse(&b).ok()) else { continue };
        let v = |f: u32| m.sub(f).map(|m| [1, 2, 3].map(|k| m.f32(k).unwrap_or(0.0))).unwrap_or_default();
        let (lo, hi) = (v(6), v(7));
        let lods: Vec<String> = m.subs(5).iter().map(|b| format!("{:.0}:{}{}", b.f32(3).unwrap_or(0.0), b.subs(4).iter().map(|s| s.varint(3).unwrap_or(0) / 3).sum::<u64>(), if b.varint(10022).unwrap_or(0) != 0 { "s" } else { "" })).collect();
        let mats: Vec<String> = m.subs(5).first().map(|b| b.subs(4).iter().map(|s| format!("{}*{}", s.str(4).unwrap_or_default().rsplit('\\').next().unwrap_or("").trim_end_matches(".material"), s.varint(3).unwrap_or(0) / 3)).collect()).unwrap_or_default();
        println!("{}\t{:.1}x{:.1}\ty{:.2}\tout {:.0}\t{}\t{}", l.split("vegetation/").last().unwrap(), (hi[0] - lo[0]).max(hi[2] - lo[2]), hi[1], lo[1], m.f32(4).unwrap_or(0.0), lods.join(" "), mats.join(" "));
    }
}
