//! dev: mesh instances near a null, in the null's frame (x, y range, z range = depth, +z away
//! from the driver): `kn5depth <ac1 car dir> <null> [radius m]`;
//! `kn5depth <dir> <null> at <x> <y>`: every tri over that point, its depth and diffuse texel
use aceconv::car::frame;
pub fn main() {
    let a: Vec<String> = crate::args().collect();
    let car = aceconv::ac1::car::Car::open(std::path::Path::new(&a[1])).unwrap();
    let k = car.kn5().unwrap();
    let r: f64 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.15);
    let mut notes = Vec::new();
    let insts = aceconv::car::geometry::flatten(&k, &mut notes);
    let nw = {
        let f = aceconv::car::frame::Frame::build(&car, &k);
        f.node_world.iter().find(|(n, _)| n.eq_ignore_ascii_case(&a[2])).map(|(_, m)| *m).expect("null")
    };
    let inv = frame::inv(&nw).unwrap();
    if a.get(3).map(|s| s.as_str()) == Some("at") {
        let (x, y): (f64, f64) = (a[4].parse().unwrap(), a[5].parse().unwrap());
        for i in &insts {
            let m = frame::mul(&i.world, &inv);
            let mat = k.materials.get(i.material);
            for t in 0..i.mesh.index_count() / 3 {
                let ix = [0, 1, 2].map(|j| i.mesh.index(t * 3 + j) as usize);
                let p = ix.map(|v| { let q = i.mesh.position(v); frame::xform(&m, [q[0] as f64, q[1] as f64, q[2] as f64]) });
                let d = (p[1][1] - p[2][1]) * (p[0][0] - p[2][0]) + (p[2][0] - p[1][0]) * (p[0][1] - p[2][1]);
                if d.abs() < 1e-14 { continue; }
                let l0 = ((p[1][1] - p[2][1]) * (x - p[2][0]) + (p[2][0] - p[1][0]) * (y - p[2][1])) / d;
                let l1 = ((p[2][1] - p[0][1]) * (x - p[2][0]) + (p[0][0] - p[2][0]) * (y - p[2][1])) / d;
                let l = [l0, l1, 1.0 - l0 - l1];
                if l.iter().any(|q| *q < 0.0) { continue; }
                let z: f64 = (0..3).map(|j| l[j] * p[j][2]).sum();
                if z.abs() > 0.1 { continue; }
                let uv = [0, 1].map(|c| (0..3).map(|j| l[j] * i.mesh.uv(ix[j])[c] as f64).sum::<f64>());
                let tex = mat.and_then(|m| m.texture("txDiffuse")).and_then(|n| k.textures.iter().find(|t| t.name.eq_ignore_ascii_case(n)))
                    .and_then(|t| aceconv::io::texture::decode_any(t.data).ok());
                let px = tex.map(|im| {
                    let (u, v) = (uv[0].rem_euclid(1.0), uv[1].rem_euclid(1.0));
                    let (xx, yy) = (((u * im.w as f64) as u32).min(im.w - 1), ((v * im.h as f64) as u32).min(im.h - 1));
                    let o = ((yy * im.w + xx) * 4) as usize;
                    [im.px[o], im.px[o + 1], im.px[o + 2], im.px[o + 3]]
                });
                println!("{:40} {:22} blend {} z {:+.4} uv {:.3},{:.3} texel {:?}", i.path.rsplit('/').take(2).collect::<Vec<_>>().join("<"),
                    mat.map_or("", |m| m.name.as_str()), mat.map_or(0, |m| m.blend_mode), z, uv[0], uv[1], px);
            }
        }
        return;
    }
    for i in &insts {
        let m = frame::mul(&i.world, &inv);
        let ps: Vec<[f64; 3]> = (0..i.mesh.vertex_count).map(|v| { let p = i.mesh.position(v); frame::xform(&m, [p[0] as f64, p[1] as f64, p[2] as f64]) }).collect();
        if !ps.iter().any(|p| p[0].abs() < r && p[1].abs() < r && p[2].abs() < r) { continue; }
        let mn = |c: usize| ps.iter().map(|p| p[c]).fold(f64::MAX, f64::min);
        let mx = |c: usize| ps.iter().map(|p| p[c]).fold(f64::MIN, f64::max);
        let mat = k.materials.get(i.material);
        println!("{:40} {:22} blend {} at {} x {:+.4}..{:+.4} y {:+.4}..{:+.4} z {:+.4}..{:+.4} tris {}", i.path.rsplit('/').take(2).collect::<Vec<_>>().join("<"),
            mat.map_or("", |m| m.name.as_str()), mat.map_or(0, |m| m.blend_mode), mat.map_or(false, |m| m.alpha_tested) as u8,
            mn(0), mx(0), mn(1), mx(1), mn(2), mx(2), i.mesh.index_count() / 3);
    }
}
