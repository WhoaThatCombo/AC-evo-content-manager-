//! Free roam for the eye and for an in-game test:
//!   freeroam_demo track <track dir> <out dir> [left]   the track with two-way traffic along its AI
//!        line, people and parked cars beside the road and two places; <out dir> gets only the
//!        files that are new or changed
//!   freeroam_demo town <out dir> [left]                a made-up town (roads only) for evoview --traffic-test

use aceconv::map::{people, places, traffic};
use aceconv::io::pb::Msg;
use aceconv::track::ground::{Ground, Tri};
use aceconv::track::scene::matrix_of;
use traffic::{At, Junction, Point, Road, Rule, Side};

fn line(pts: &[[f32; 2]], width: f32) -> Vec<Point> {
    let mut v = Vec::new();
    let y = |x: f32, z: f32| 4.0 * (x * 0.004).sin() + 3.0 * (z * 0.005).cos();
    for w in pts.windows(2) {
        let l = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
        let n = (l / 2.0).ceil() as usize;
        for i in 0..n {
            let t = i as f32 / n as f32;
            let (x, z) = (w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t);
            v.push(Point { pos: [x, y(x, z), z], half: width / 2.0, bank: 0.0 });
        }
    }
    let p = pts[pts.len() - 1];
    v.push(Point { pos: [p[0], y(p[0], p[1]), p[1]], half: width / 2.0, bank: 0.0 });
    v
}

/// An avenue with two lanes each way, a grid of streets, a roundabout, a
/// one-way street, side roads joining in the middle, dead ends, a winding road.
fn town(side: Side) -> traffic::Input {
    let mut roads = Vec::new();
    let mut junctions = Vec::new();
    let mut road = |id: &str, pts: &[[f32; 2]], width: f32, f: u32, b: u32| {
        roads.push(Road { id: id.into(), line: line(pts, width), closed: false, forward: f, back: b, speed_kmh: 50.0, traffic: true });
    };
    let mut cross = |id: &str, x: f32, z: f32, ends: &[(&str, At)], rule: Rule| {
        let p = line(&[[x, z], [x, z + 1.0]], 1.0)[0].pos;
        junctions.push(Junction { id: id.into(), pos: p, ends: ends.iter().map(|e| (e.0.to_string(), e.1)).collect(), rule, radius: None });
    };
    road("avenue_w", &[[-600.0, 0.0], [0.0, 0.0]], 14.6, 2, 2);
    road("avenue_e", &[[0.0, 0.0], [600.0, 0.0]], 14.6, 2, 2);
    road("north", &[[0.0, 0.0], [0.0, 400.0]], 7.0, 1, 1);
    road("south", &[[0.0, 0.0], [0.0, -400.0]], 7.0, 1, 1);
    cross("middle", 0.0, 0.0, &[("avenue_w", At::End), ("avenue_e", At::Start), ("north", At::Start), ("south", At::Start)], Rule::Lights);
    road("park", &[[0.0, 400.0], [400.0, 400.0]], 7.0, 1, 1);
    road("hill", &[[0.0, 400.0], [-400.0, 460.0]], 7.0, 1, 1);
    road("mill", &[[0.0, 400.0], [40.0, 800.0]], 6.0, 1, 1);
    cross("ring", 0.0, 400.0, &[("north", At::End), ("park", At::Start), ("hill", At::Start), ("mill", At::Start)], Rule::Roundabout);
    road("market", &[[400.0, 400.0], [400.0, 0.0]], 5.0, 1, 0);
    cross("park_corner", 400.0, 400.0, &[("park", At::End), ("market", At::Start)], Rule::Plain);
    cross("market_end", 400.0, 0.0, &[("market", At::End), ("avenue_e", At::Along(400.0))], Rule::GiveWay);
    // winding out of the town and back into the avenue's end
    let bends: Vec<[f32; 2]> = (0..=60).map(|i| { let a = i as f32 / 60.0; [600.0 - 1200.0 * a, -520.0 * (a * std::f32::consts::PI).sin() - 60.0 * (a * 25.0).sin() * (a * std::f32::consts::PI).sin()] }).collect();
    road("loop_road", &bends, 6.5, 1, 1);
    cross("east", 600.0, 0.0, &[("avenue_e", At::End), ("loop_road", At::Start)], Rule::Plain);
    cross("west", -600.0, 0.0, &[("avenue_w", At::Start), ("loop_road", At::End)], Rule::Plain);
    road("hill_down", &[[-400.0, 460.0], [-400.0, 0.0]], 6.0, 1, 1);
    cross("hill_top", -400.0, 460.0, &[("hill", At::End), ("hill_down", At::Start)], Rule::Plain);
    cross("hill_foot", -400.0, 0.0, &[("hill_down", At::End), ("avenue_w", At::Along(200.0))], Rule::Stop);
    traffic::Input { track: "town".into(), roads, junctions, side, density: 1.0 }
}

/// The solid ground of a finished track: the meshes of its scenes that have
/// a surface.
fn ground(dir: &std::path::Path, id: &str) -> anyhow::Result<Ground> {
    let mut tris = Vec::new();
    let mut scenes = vec![dir.join(format!("{id}.scene"))];
    scenes.extend(std::fs::read_dir(dir.join("containers"))?.flatten().map(|e| e.path()).filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("layout_")));
    for f in scenes {
        for e in Msg::parse(&std::fs::read(f)?)?.subs(2) {
            let Some(m) = e.sub(50).and_then(|a| a.sub(100)) else { continue };
            let (Some(path), Some(kind)) = (m.str(1), m.str(2)) else { continue };
            let Some((_, rel)) = path.split_once(&format!("\\{id}\\")) else { continue };
            if kind.to_lowercase().contains("wall") {
                continue;
            }
            let t = e.sub(4).unwrap_or_default();
            let v = |f: u32, d: f32| { let q = t.sub(f).unwrap_or_default(); [1, 2, 3].map(|i| q.f32(i).unwrap_or(d)) };
            let (pos, rot, scale) = (v(1, 0.0), matrix_of(v(2, 0.0)), v(3, 1.0));
            let Ok(b) = std::fs::read(dir.join(rel.replace('\\', "/"))) else { continue };
            let Some(lod) = Msg::parse(&b)?.sub(5) else { continue };
            let f: Vec<f32> = lod.bytes(5).unwrap_or(&[]).chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            let p: Vec<[f32; 3]> = f.chunks_exact(3).map(|c| {
                let q = [c[0] * scale[0], c[1] * scale[1], c[2] * scale[2]];
                [0, 1, 2].map(|i| pos[i] + rot[i][0] * q[0] + rot[i][1] * q[1] + rot[i][2] * q[2])
            }).collect();
            for c in aceconv::io::pb::varints(lod.bytes(11).unwrap_or(&[])).chunks_exact(3) {
                tris.push(Tri { v: [p[c[0] as usize], p[c[1] as usize], p[c[2] as usize]], surface: 0 });
            }
        }
    }
    println!("ground: {} triangles", tris.len());
    Ok(Ground::from_triangles(tris, vec![true]))
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let side = if a.iter().any(|x| x == "left") { Side::Left } else { Side::Right };
    if a[1] == "town" {
        let mut i = town(side);
        let out = std::path::Path::new(&a[2]);
        let id = out.file_name().unwrap().to_string_lossy().into_owned();
        i.track = id.clone();
        let t = traffic::build(&i);
        println!("{:?} {:?}", t.stats, t.notes);
        std::fs::create_dir_all(out)?;
        std::fs::write(out.join(format!("{id}.scene")), traffic::put_in_scene(&[], &t.entities, &|_| false)?)?;
        std::fs::write(out.join(traffic::CACHE), &t.files[0].1)?;
        return Ok(());
    }
    let (dir, out) = (std::path::Path::new(&a[2]), std::path::Path::new(&a[3]));
    let id = dir.file_name().unwrap().to_string_lossy().into_owned();
    let ai = std::fs::read_dir(dir.join("layouts"))?.flatten().find(|e| e.file_name().to_string_lossy().ends_with(".ideal_line.aisplinedata")).unwrap();
    let r = traffic::road_of_ai_line(&std::fs::read(ai.path())?, Some(true))?;
    let l = r.line.clone();
    let land = ground(dir, &id)?;
    // the road's height beside a point
    let near = |p: [f32; 3]| l.iter().min_by(|a, b| { let d = |q: &Point| (q.pos[0] - p[0]).powi(2) + (q.pos[2] - p[2]).powi(2); d(a).total_cmp(&d(b)) }).unwrap().pos[1];
    let beside = |i: usize, off: f32| {
        let (p, q) = (l[i].pos, l[(i + 1) % l.len()].pos);
        let d = [q[0] - p[0], q[2] - p[2]];
        let n = d[0].hypot(d[1]).max(1e-6);
        // right of the road: (-z, x)
        ([p[0] - d[1] / n * off, p[1], p[2] + d[0] / n * off], d[0].atan2(d[1]).to_degrees())
    };
    // near the start: thirty people behind the edge, one of each kind, six cars at the edge
    let k = l.len().min(60);
    let h = l[k].half;
    let crowd = people::Crowd { points: [(k, h + 1.0), (k + 25, h + 1.0), (k + 25, h + 5.0), (k, h + 5.0)].iter().map(|x| beside(x.0, x.1).0).collect(),
                                per_100m2: 25.0, seed: 1, pose: people::Pose::Stand, look: None };
    let persons: Vec<people::Person> = people::Pose::ALL.iter().enumerate().map(|(i, (n, _))| people::Person { pos: beside(k + i * 2, -h - 1.5).0, yaw: None, pose: people::Pose::of(n) }).collect();
    let cars: Vec<people::Parked> = (0..6).map(|i| { let (pos, yaw) = beside(k + 32 + i * 4, h - 0.9); people::Parked { pos, yaw, model: ["golf", "van", "porsche", "", "camper", "bmw_e30"][i].into() } }).collect();
    let road = people::RoadLine { line: l.iter().map(|p| (p.pos, p.half)).collect(), closed: r.closed };
    let who = people::place(&id, &persons, &[crowd], &cars, 1.0, &[road], &|p| {
        // within 6 m of the road's height, else the road's own
        let y = near(p);
        let at = |x: f32, z: f32| land.nearest(x, y, z).map(|h| h.y).filter(|h| (h - y).abs() < 6.0);
        let h = at(p[0], p[2])?;
        let (a, b) = (at(p[0] + 0.5, p[2]).unwrap_or(h) - h, at(p[0], p[2] + 0.5).unwrap_or(h) - h);
        let l = (a * a * 4.0 + b * b * 4.0 + 1.0).sqrt();
        Some(([p[0], h, p[2]], [-2.0 * a / l, 1.0 / l, -2.0 * b / l]))
    });
    println!("{} people, {} parked cars, {:?}", who.count, cars.len(), who.notes);
    let spot = |i: usize| { let (p, y) = beside(i, l[i].half * 0.5); ([p[0], p[1] + 0.05, p[2]], y) };
    let q = l.len() / 3;
    let pl = places::build(&id, &[
        places::Place { id: "start".into(), name: "Start".into(), kind: places::Kind::Parking, pos: l[10].pos, spots: (0..6).map(|i| spot(10 + i * 5)).collect() },
        places::Place { id: "fuel".into(), name: "Petrol".into(), kind: places::Kind::Gas, pos: l[q].pos, spots: vec![spot(q)] }]);
    let t = traffic::build(&traffic::Input { track: id.clone(), roads: vec![r], junctions: vec![], side, density: 1.0 });
    println!("{:?} {:?}", t.stats, t.notes);
    let mut main = t.entities.clone();
    main.extend(pl.entities.iter().cloned());
    std::fs::create_dir_all(out.join("containers"))?;
    std::fs::create_dir_all(out.join("ui"))?;
    for (stem, e) in [(people::CONTAINER, who.people), (people::CAR_CONTAINER, who.cars)] {
        let (c, f) = people::container(&id, stem, e);
        main.push(c);
        std::fs::write(out.join(f.0), f.1)?;
    }
    let ours = |n: &str| [traffic::PREFIX, places::PREFIX, people::CONTAINER, people::CAR_CONTAINER].iter().any(|p| n.starts_with(p));
    std::fs::write(out.join(format!("{id}.scene")), traffic::put_in_scene(&std::fs::read(dir.join(format!("{id}.scene")))?, &main, &ours)?)?;
    std::fs::write(out.join(traffic::CACHE), &t.files[0].1)?;
    std::fs::write(out.join(places::JSON), places::json_file(&id, &pl, Some(&t)))?;
    Ok(())
}
