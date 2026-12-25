//! dev: the AC1 meshes with triangles near (x, z) - name, role, surface,
//! material, the nearby triangles' height range and steepness.
//! `trackprobe <ac1 track dir> <x> <z> [radius]`
use aceconv::track::scan::{Role, Scan, Source};

pub fn main() {
    let a: Vec<String> = crate::args().collect();
    if a.len() < 4 {
        eprintln!("trackprobe <ac1 track dir> <x> <z> [radius]");
        std::process::exit(2);
    }
    let src = Source::open(std::path::Path::new(&a[1])).unwrap();
    let scan = Scan::new(&src).unwrap();
    let (x, z): (f32, f32) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let r: f32 = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(2.0);
    for m in &scan.meshes {
        let p = scan.positions(m);
        let (mut n, mut ylo, mut yhi, mut steep) = (0, f32::INFINITY, f32::NEG_INFINITY, 0);
        for t in scan.triangles(m) {
            let v = [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]];
            let c = [(v[0][0] + v[1][0] + v[2][0]) / 3.0, (v[0][2] + v[1][2] + v[2][2]) / 3.0];
            let near = v.iter().any(|q| (q[0] - x).hypot(q[2] - z) < r) || (c[0] - x).hypot(c[1] - z) < r;
            if !near {
                continue;
            }
            n += 1;
            for q in &v {
                ylo = ylo.min(q[1]);
                yhi = yhi.max(q[1]);
            }
            let e1 = [v[1][0] - v[0][0], v[1][1] - v[0][1], v[1][2] - v[0][2]];
            let e2 = [v[2][0] - v[0][0], v[2][1] - v[0][1], v[2][2] - v[0][2]];
            let cr = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            let l = (cr[0] * cr[0] + cr[1] * cr[1] + cr[2] * cr[2]).sqrt().max(1e-9);
            if (cr[1] / l).abs() < 0.5 {
                steep += 1;
            }
        }
        if n == 0 {
            continue;
        }
        let role = match m.role {
            Role::Visual => "visual".to_string(),
            Role::Physics { surface, drawn } => format!("physics {} drawn={drawn}", scan.surfaces[surface].key),
        };
        println!("{:40} {:28} mat {:24} layouts {:b} tris {n:5} steep {steep:5} y {ylo:.2}..{yhi:.2}", m.name, role, scan.material(m.material).name, m.layouts);
    }
}
