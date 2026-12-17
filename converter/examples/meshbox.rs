//! dev: local-space position box of the kn5 meshes whose NODE name matches a pattern
//! cargo run --release --example meshbox -- <file.kn5> <node regex>
use aceconv::ac1::kn5::{self, Node, NodeKind};

fn walk(n: &Node, path: &str, re: &regex::Regex, k: &kn5::Kn5) {
    let p = format!("{path}/{}", n.name);
    if let NodeKind::Mesh(m) = &n.kind {
        if re.is_match(&n.name) {
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for v in 0..m.vertex_count {
                let q = m.position(v);
                for c in 0..3 {
                    lo[c] = lo[c].min(q[c]);
                    hi[c] = hi[c].max(q[c]);
                }
            }
            let mat = k.materials.get(m.material_id as usize).map(|x| format!("{} [{} b{}]", x.name, x.shader, x.blend_mode)).unwrap_or("?".into());
            println!("{p:60} {mat:28} lo {:.3?} hi {:.3?} ({} verts)", lo, hi, m.vertex_count);
        }
    }
    for c in &n.children {
        walk(c, &p, re, k);
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let f = std::fs::File::open(&a[1]).unwrap();
    let map = unsafe { memmap2::Mmap::map(&f).unwrap() };
    let k = kn5::parse(&map).unwrap();
    let re = regex::Regex::new(&format!("(?i){}", a.get(2).map(|s| s.as_str()).unwrap_or("."))).unwrap();
    walk(&k.root, "", &re, &k);
}
