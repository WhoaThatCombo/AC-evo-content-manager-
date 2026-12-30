//! dev: where the driver's hands are on the steering wheel.
//!
//! hands stock <content.kspkg> [car id filter]: every stock car: the rim's
//! radius and thickness, and where its middle is as each hand has it (the
//! hand bone's axes, centimetres). The medians are `car::rim::GRIP`. (Cars
//! whose wheel mesh is not in car space show hands a metre off.)
//!
//! hands cars <ac1 car dir>...: what the converter does with each car's
//! driver: how far the hands are from the rim (centimetres) by the clip and
//! as written, a hash of what is written both ways (a car whose hands fit has
//! one and the same), the hand on its way to the gear lever (from the one on
//! the wheel at its start, from the named lever at its end; - without) and the
//! converter's lines about both.
use aceconv::car::lever::Lever;
use aceconv::car::rim::{self, Rim};
use aceconv::car::{driver, frame};
use aceconv::files::Files;
use aceconv::io::pb::{self, Msg};

type V3 = [f64; 3];

/// The triangles of a stock mesh's first level that hang on the wheel's bone.
fn wheel(b: &[u8]) -> Option<(frame::M4, Vec<[V3; 3]>)> {
    let lod = Msg::parse(b).ok()?.subs(5).into_iter().next()?;
    let f = |n: u32| lod.bytes(n).map(|b| b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect::<Vec<f32>>()).unwrap_or_default();
    let bones = lod.subs(12);
    let names: Vec<String> = bones.iter().map(|b| b.str(1).unwrap_or_default()).collect();
    let parent: Vec<Option<usize>> = bones.iter().enumerate().map(|(i, b)| names.iter().position(|n| Some(n) == b.str(2).as_ref()).filter(|&j| j != i)).collect();
    let root = names.iter().position(|n| n.to_uppercase().contains("STEER"))?;
    let world = aceconv::car::geometry::bone_worlds(&bones);
    let under = |mut i: usize| {
        for _ in 0..64 {
            if i == root {
                return true;
            }
            match parent.get(i).copied().flatten() {
                Some(p) => i = p,
                None => return false,
            }
        }
        false
    };
    let (pos, bid) = (f(5), f(10));
    let idx: Vec<u32> = pb::varints(lod.bytes(11)?).into_iter().map(|x| x as u32).collect();
    let p = |i: u32| [0, 1, 2].map(|k| pos[i as usize * 3 + k] as f64);
    let on = |i: u32| bid.get(i as usize * 4).is_none_or(|&b| under(b.max(0.0) as usize));
    let t = idx.chunks_exact(3).filter(|t| t.iter().all(|&i| on(i))).map(|t| [p(t[0]), p(t[1]), p(t[2])]).collect();
    Some((frame::m64(&world[root]), t))
}

/// Of the clips and the actor.
fn hash(files: &Files) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    files.map.iter().for_each(|f| f.hash(&mut h));
    h.finish()
}

fn cars(dirs: &[String]) -> anyhow::Result<()> {
    let id = aceconv::car::identity::DONOR_ID;
    let donor = aceconv::files::load_donor(&aceconv::donor::paths()?.0, id)?;
    for d in dirs {
        let one = || -> anyhow::Result<String> {
            let mut car = aceconv::ac1::car::Car::open(std::path::Path::new(d))?;
            aceconv::car::script::apply(&mut car);
            let mut k = car.kn5()?;
            aceconv::car::csp::apply(&car.dir, &car.folder, &mut k);
            let f = frame::Frame::build(&car, &k);
            let insts = aceconv::car::geometry::flatten(&k, &mut Vec::new());
            let rim = Rim::of_car(&insts, &f);
            let lever = Lever::of_car(&insts, &f);
            let run = |rim: Option<&Rim>| -> anyhow::Result<(Files, Vec<String>)> {
                let mut files = Files::default();
                files.map = donor.map.iter().filter(|(p, _)| [".actor", ".animation", ".mechanicalcarpreset"].iter().any(|e| p.to_lowercase().ends_with(e))).map(|(a, b)| (a.clone(), b.clone())).collect();
                let notes = driver::write(&mut files, id, &car, &f, rim, lever.as_ref())?;
                Ok((files, notes))
            };
            let (clip, _) = run(None)?;
            let (now, notes) = run(rim.as_ref())?;
            let Some(rim) = rim else { return Ok("no rim".into()) };
            let off = |f: &Files| driver::hands(f, id, 101).map_or(f64::NAN, |h| driver::off_rim(&h, &rim) * 100.0);
            // (the hand that moves)
            let way = driver::hands(&now, id, 107).and_then(|w| {
                let (a, b) = (w[0], w[w.len() - 1]);
                let side = (0..2).find(|&s| a[s] != b[s])?;
                let on = driver::hands(&now, id, 101)?;
                let g = |m: &[frame::M4; 2]| rim::grip(&m[side], side);
                let (p, q) = (g(&a), g(&on[on.len() / 2]));
                let start = (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f64>().sqrt() * 100.0;
                Some(format!("{start:.1}\t{}", lever.as_ref().map_or("-".into(), |l| format!("{:.1}", l.off(g(&b)) * 100.0))))
            }).unwrap_or("-\t-".into());
            Ok(format!("{:.1}\t{:.1}\t{:016x}\t{:016x}\trim {:.1}+-{:.1}\t{way}\t{}\t{}", off(&clip), off(&now), hash(&clip), hash(&now), rim.radius().0 * 100.0, rim.radius().1 * 100.0,
                notes.iter().find(|n| n.contains("rim")).map_or("", |n| n), notes.iter().find(|n| n.contains("layers from shift")).map_or("", |n| n)))
        };
        println!("{}\t{}", d.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(d), one().unwrap_or_else(|e| format!("! {e:#}")));
    }
    Ok(())
}

pub fn main() -> anyhow::Result<()> {
    let a: Vec<String> = crate::args().collect();
    if a[1] == "cars" {
        return cars(&a[2..]);
    }
    let pkg = aceconv::io::kspkg::Pkg::open(std::path::Path::new(&a[2]))?;
    let filt = a.get(3).cloned().unwrap_or_default();
    let get = |p: &str| pkg.find(p).and_then(|e| pkg.read(e).ok());
    let mut ids: Vec<String> = pkg.entries.iter().filter_map(|e| {
        let r = e.path.strip_prefix("content\\cars\\")?;
        let (id, file) = r.split_once('\\')?;
        (file == format!("{id}.actor") && id.contains(&filt)).then(|| id.to_string())
    }).collect();
    ids.sort();
    let mut held = [Vec::new(), Vec::new()];
    for id in ids {
        let ap = format!("content\\cars\\{id}\\{id}.actor");
        let Some(ab) = get(&ap) else { continue };
        let Some(car) = Msg::parse(&ab).ok().and_then(|m| m.sub(103)) else { continue };
        let mut files = Files::default();
        for s in car.sub(31).into_iter().flat_map(|d| [109, 101].map(|n| d.sub(n))).flatten() {
            if let Some((p, b)) = s.sub(1).and_then(|m| m.str(1)).and_then(|p| Some((p.clone(), get(&p)?))) {
                files.put(&p, b);
            }
        }
        files.put(&ap, ab);
        let bm = car.sub(12).unwrap_or_default();
        let w = [11, 10].iter().filter_map(|&s| bm.sub(s)?.str(1)).filter_map(|p| get(&p)).find_map(|b| wheel(&b).filter(|w| w.1.len() > 100));
        let Some((node, tris)) = w else { println!("{id}\tno wheel"); continue };
        let Some(rim) = Rim::of(&node, &tris) else { println!("{id}\tno rim ({} triangles)", tris.len()); continue };
        let Some(h) = driver::hands(&files, &id, 101) else { println!("{id}\tno clips"); continue };
        for (side, m) in h[(h.len() - 1) / 2].iter().enumerate() {
            let g = rim::grip(m, side);
            let Some((p, clock)) = rim.nearest(g) else { continue };
            let c = rim.cut(clock).unwrap();
            let far = (0..3).map(|k| (p[k] - g[k]).powi(2)).sum::<f64>().sqrt();
            // (the left hand's bone is scaled to 0.89 on two axes)
            let at = frame::xform(&frame::inv(m).unwrap(), p).map(|v| v * 100.0);
            if far < 0.05 {
                held[side].push(at);
            }
            println!("{id}\t{}\tr {:.1}+-{:.1}\tthick {:.1} x {:.1}\tclock {:.0}\toff {:.1}\trim at {at:.2?}", ["left", "right"][side], rim.radius().0 * 100.0, rim.radius().1 * 100.0,
                c.half_r * 200.0, c.half_h * 200.0, clock.to_degrees(), far * 100.0);
        }
    }
    for (side, v) in held.iter().enumerate() {
        let mid = [0, 1, 2].map(|k| { let mut x: Vec<f64> = v.iter().map(|p| p[k]).collect(); x.sort_by(f64::total_cmp); x.get(x.len() / 2).copied().unwrap_or(0.0) });
        println!("{} hand, {} cars: {mid:.2?}", ["left", "right"][side], v.len());
    }
    Ok(())
}
