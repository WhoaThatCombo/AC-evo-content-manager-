//! Stock cars' ride height against their own drawn pose, from unpacked
//! stock content (read-only): per axle the WHEEL_xx bones' bind height in
//! the CoG frame (exterior mesh LOD0 + CarData bodyMeshOffset), the pickup
//! height that pose gives with the default tyre touching the ground
//! (drawn_ride), the setup's target height (the rest the game solves the
//! collars for) and a rough physics rest (x = sag - collar, vertical).
//! Stock targets sit below the drawn pose on 132 of 150 axles (median
//! -25 mm): the model's pose is not the rest in EVO either; the body sits
//! where the physics rests it, the wheels where the physics puts them.
//! RIDE_BONES=1 lists every bone.
//!
//! cargo run --release --example dev -- ridetwins <content/cars dir> [car id ...]
//! cargo run --release --example dev -- ridetwins dump <file>

use aceconv::car::physics::pbx::{rf, rf_at};
use aceconv::io::pb::{Msg, Val};
use std::path::Path;

fn dump(m: &Msg, depth: usize) {
    let pad = "  ".repeat(depth);
    for f in &m.fields {
        match &f.val {
            Val::Varint(v) => println!("{pad}f{} = {v}", f.num),
            Val::F32(b) => println!("{pad}f{} = {}f", f.num, f32::from_le_bytes(*b)),
            Val::F64(b) => println!("{pad}f{} = {}d", f.num, f64::from_le_bytes(*b)),
            Val::Msg(s) => {
                println!("{pad}f{} {{", f.num);
                dump(s, depth + 1);
            }
            Val::Bytes(b) => {
                if !b.is_empty() && b.iter().all(|c| (0x20..0x7f).contains(c)) {
                    println!("{pad}f{} = \"{}\"", f.num, String::from_utf8_lossy(b));
                } else if b.len() < 4096 {
                    match Msg::parse(b) {
                        Ok(s) => {
                            println!("{pad}f{} {{", f.num);
                            dump(&s, depth + 1);
                        }
                        Err(_) => println!("{pad}f{} = <{} bytes>", f.num, b.len()),
                    }
                } else {
                    println!("{pad}f{} = <{} bytes>", f.num, b.len());
                }
            }
        }
    }
}

fn read(p: &Path) -> Option<Msg> {
    Msg::parse(&std::fs::read(p).ok()?).ok()
}

pub fn main() -> anyhow::Result<()> {
    let a: Vec<String> = crate::args().collect();
    if a[1] == "dump" {
        dump(&read(Path::new(&a[2])).expect("parse"), 0);
        return Ok(());
    }
    let root = Path::new(&a[1]);
    let ids: Vec<String> = if a.len() > 2 {
        a[2..].to_vec()
    } else {
        let mut v: Vec<String> = std::fs::read_dir(root)?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("ks_")).collect();
        v.sort();
        v
    };
    println!("car\taxle\tR\trest_ride_mm\tdrawn_ride_mm\trest-drawn_mm\tbasey\twheel_cog_y\twheel-basey_mm\tsag_mm\tcollar_mm\trest_x_mm\twheel-(basey+x)_mm\tpickup\ttarget_mm\tcog_h_mm");
    for id in ids {
        let dir = root.join(&id);
        let car_file = std::fs::read_dir(dir.join("data")).ok().and_then(|rd| rd.flatten().map(|e| e.path()).find(|p| p.extension().map_or(false, |x| x == "car")));
        let Some(cd) = car_file.and_then(|p| read(&p)) else { continue };
        // the default tyres (f10 front / f11 rear paths): radius, vertical rate
        let tyre = |n: u32| -> (f64, f64) {
            cd.str(n).and_then(|p| read(&root.join("../..").join(p.replace('\\', "/")))).and_then(|t| t.sub(3)).map_or((f64::NAN, f64::NAN), |m| (rf(&m, 2).unwrap_or(f64::NAN), rf(&m, 3).unwrap_or(f64::NAN)))
        };
        let tyres = [tyre(10), tyre(11)];
        let g = cd.sub(1).unwrap_or_default();
        let sp = cd.sub(2).unwrap_or_default();
        let bmo_y = rf_at(&cd, &[18, 1, 2]).unwrap_or(0.0);
        let mass = rf(&g, 1).unwrap_or(0.0) + rf(&g, 5).unwrap_or(0.0) * rf(&g, 8).unwrap_or(0.75);
        let cgf = rf(&sp, 3).unwrap_or(0.5);
        // exterior mesh: the one whose LOD0 carries HUB_ bones
        let mut hubs = [f64::NAN; 4];
        if let Ok(rd) = std::fs::read_dir(dir.join("meshes")) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if !n.ends_with("exterior.mesh") {
                    continue;
                }
                let Some(m) = read(&e.path()) else { continue };
                let Some(lod) = m.subs(5).into_iter().next() else { continue };
                let bones = lod.subs(12);
                let names: Vec<String> = bones.iter().map(|b| b.str(1).unwrap_or_default()).collect();
                let w = aceconv::car::geometry::bone_worlds(&bones);
                if std::env::var_os("RIDE_BONES").is_some() {
                    for (n, m) in names.iter().zip(&w) {
                        println!("# {id} {n} {:.4} {:.4} {:.4}", m[12], m[13], m[14]);
                    }
                }
                for (k, c) in ["LF", "RF", "LR", "RR"].iter().enumerate() {
                    if let Some(i) = names.iter().position(|x| x.eq_ignore_ascii_case(&format!("WHEEL_{c}"))) {
                        hubs[k] = w[i][13] as f64;
                    }
                }
            }
        }
        // setup targets (first .carsetup)
        let mut tgt = [f64::NAN; 2];
        if let Ok(rd) = std::fs::read_dir(dir.join("data/setup")) {
            let mut v: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().map_or(false, |x| x == "carsetup")).collect();
            v.sort();
            if let Some(s) = v.first().and_then(|p| read(p)) {
                tgt = [find_target(&s, 2), find_target(&s, 3)];
            }
        }
        for (ax, name) in [(0usize, "F"), (1, "R")] {
            let by = rf(&sp, 50 + ax as u32).unwrap_or(f64::NAN);
            let co = sp.sub(8 + ax as u32).unwrap_or_default();
            let k = rf(&co, 1).unwrap_or(f64::NAN);
            let collar = rf(&co, 5).unwrap_or(f64::NAN);
            let hub_mass = rf_at(&sp, &[40 + ax as u32, 1, 3]).unwrap_or(0.0);
            let share = if ax == 0 { cgf } else { 1.0 - cgf };
            let load = mass * 9.81 * share / 2.0;
            let sag = (load - hub_mass * 9.81).max(load * 0.5) / k;
            let x = sag - collar;
            let hy = (hubs[ax * 2] + hubs[ax * 2 + 1]) / 2.0 + bmo_y;
            let pickup = rf(&g, 10 + ax as u32).unwrap_or(f64::NAN);
            let (r, rate) = tyres[ax];
            let tdef = mass * 9.81 * share / 2.0 / rate;
            let rest_ride = (r - tdef - (by + x) + pickup) * 1e3;
            let drawn_ride = (r - hy + pickup) * 1e3;
            println!(
                "{id}\t{name}\t{r:.4}\t{rest_ride:.1}\t{drawn_ride:.1}\t{:+.1}\t{by:.4}\t{hy:.4}\t{:+.1}\t{:.1}\t{:.1}\t{:+.1}\t{:+.1}\t{pickup:.3}\t{:.1}\t{:.1}",
                rest_ride - drawn_ride,
                (hy - by) * 1e3, sag * 1e3, collar * 1e3, x * 1e3, (hy - by - x) * 1e3, tgt[ax], -bmo_y * 1e3
            );
        }
    }
    Ok(())
}

/// A setup's front (2) / rear (3) target height: the first sub-message
/// holding both f2 and f3 floats in the 20..300 mm range.
fn find_target(s: &Msg, n: u32) -> f64 {
    for f in &s.fields {
        if let Some(sub) = s.sub(f.num) {
            if let (Some(a), Some(b)) = (rf(&sub, 2), rf(&sub, 3)) {
                if (20.0..300.0).contains(&a) && (20.0..300.0).contains(&b) && sub.fields.len() <= 8 {
                    return if n == 2 { a } else { b };
                }
            }
        }
    }
    f64::NAN
}
