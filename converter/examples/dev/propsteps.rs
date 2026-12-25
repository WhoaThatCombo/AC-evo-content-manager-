//! propsteps <part of a mesh path>...: how the game's own tracks place a mesh: how often, how big, how far to the next one.
use aceconv::io::pb::Msg;
use aceconv::map::{scenery::xf_of, v};
pub fn main() {
    let pkg = aceconv::io::kspkg::Pkg::open(&aceconv::io::gamedir::evo_content()).unwrap();
    let want: Vec<String> = crate::args().skip(1).map(|a| a.to_lowercase().replace('/', "\\")).collect();
    let mut all: std::collections::BTreeMap<String, Vec<(String, [f32; 3], [f32; 3], [f32; 3])>> = Default::default();
    let f3 = |b: Option<&[u8]>| -> Vec<[f32; 3]> { b.map(|b| b.chunks_exact(12).map(|c| [0, 4, 8].map(|k| f32::from_le_bytes(c[k..k + 4].try_into().unwrap()))).collect()).unwrap_or_default() };
    for e in pkg.entries.iter().filter(|e| e.path.to_lowercase().starts_with("content\\tracks\\") && e.path.to_lowercase().ends_with(".scene")) {
        let Some(m) = pkg.read(e).ok().and_then(|b| Msg::parse(&b).ok()) else { continue };
        for n in m.subs(2) {
            let Some(d) = n.sub(50) else { continue };
            for k in [100u32, 105] {
                let Some(q) = d.sub(k) else { continue };
                let p = q.str(1).unwrap_or_default().to_lowercase();
                if !want.iter().any(|w| p.contains(w)) { continue }
                let l = all.entry(p).or_default();
                if k == 100 { let x = xf_of(&n); let (t, r, s) = x.parts(); l.push((e.path.clone(), t, r, s)); }
                else if let Some(i) = q.sub(7) { let (t, r, s) = (f3(i.bytes(2)), f3(i.bytes(3)), f3(i.bytes(4))); for a in 0..t.len() { l.push((e.path.clone(), t[a], r.get(a).copied().unwrap_or_default(), s.get(a).copied().unwrap_or([1.0; 3]))); } }
            }
        }
    }
    for (p, l) in all {
        // (against at most 3,000: plants come by the hundred thousand)
        let step = (l.len() / 3000).max(1);
        let mut near: Vec<f32> = if step > 1 { Vec::new() } else { l.iter().enumerate().filter_map(|(i, a)| l.iter().enumerate().filter(|(j, b)| *j != i && b.0 == a.0).map(|(_, b)| v::dist(a.1, b.1)).filter(|d| *d > 0.05).min_by(|a, b| a.total_cmp(b))).collect() };
        near.sort_by(|a, b| a.total_cmp(b));
        let mut size: Vec<f32> = l.iter().map(|a| a.3[0]).collect();
        size.sort_by(|a, b| a.total_cmp(b));
        let q = |v: &[f32], t: f32| v.get(((v.len() as f32 - 1.0) * t) as usize).copied().unwrap_or(0.0);
        let tracks: std::collections::BTreeSet<&str> = l.iter().filter_map(|a| a.0.split('\\').nth(2)).collect();
        println!("{:6} on {:2} next {:.2} {:.2} {:.2} size {:.2} {:.2} {:.2} {}", l.len(), tracks.len(), q(&near, 0.25), q(&near, 0.5), q(&near, 0.75), q(&size, 0.1), q(&size, 0.5), q(&size, 0.9), p.trim_start_matches("content\\tracks\\common_assets\\meshes\\props\\"));
        if std::env::var("WHERE").is_ok() { let m = &l[l.len() / 2]; println!("       {} {:.1?}", m.0, m.1); }
    }
}
