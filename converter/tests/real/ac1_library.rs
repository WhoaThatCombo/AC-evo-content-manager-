//! Runs against the user's AC1 install when it is there (skipped otherwise):
//! every car's data decrypts to an ini set with car.ini [BASIC], and cars that
//! ship both forms give identical text from data.acd and from data\ (for
//! every file whose two copies have the same length; a different length is a
//! loose file edited after packing - proview_nodes.ini, tyres.ini).

use std::path::PathBuf;

use crate::cars_dir;

#[test]
fn every_car_decrypts() {
    let Some(dir) = cars_dir() else { return };
    let (mut acd, mut bad, mut paired, mut same) = (0, Vec::new(), 0, 0);
    let mut cars: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.join("data.acd").is_file()).collect();
    cars.sort();
    for car in cars {
        acd += 1;
        let name = car.file_name().unwrap().to_string_lossy().into_owned();
        let d = match aceconv::ac1::acd::read_car_data(&car) {
            Ok(d) => d,
            Err(e) => {
                bad.push(format!("{name}: {e:#}"));
                continue;
            }
        };
        let ok = d.get("car.ini").map(|t| aceconv::ac1::acd::looks_plain(t) && aceconv::ac1::ini::parse(t).has("BASIC")).unwrap_or(false);
        if !ok {
            bad.push(format!("{name}: car.ini missing, unreadable or without [BASIC]"));
            continue;
        }
        let loose = car.join("data");
        if loose.is_dir() {
            paired += 1;
            let mut all = true;
            for (k, v) in &d {
                if let Ok(b) = std::fs::read(loose.join(k)) {
                    let t: String = b.iter().map(|&c| c as char).collect();
                    if t.len() == v.len() && &t != v {
                        all = false;
                    }
                }
            }
            if all {
                same += 1;
            }
        }
    }
    println!("{acd} cars with data.acd, {} failed, {paired} paired, {same} paired identical", bad.len());
    for b in &bad {
        println!("  {b}");
    }
    assert_eq!(same, paired, "a paired car's data.acd differs from its data folder");
    // mods may pack data.acd for a different folder name: allow a few, report them
    assert!(bad.len() * 20 <= acd, "{} of {acd} cars failed", bad.len());
}

/// Brake discs (EXT_DISC: the game dereferences the slot without a null
/// check). Cars whose disc the body plan must find in the model, and cars
/// with no disc in the model, which get the generated fallback on DISC_xx.
#[test]
fn every_car_gets_a_disc() {
    use aceconv::car::{body, frame::Frame, geometry, materials};
    let Some(dir) = cars_dir() else { return };
    let model = ["ks_ford_mustang_2015", "ks_lotus_72d", "ks_audi_r18_etron_quattro", "ks_maserati_250f_12cyl", "ma_t180_augury", "mg_mga1965"];
    let fallback = ["ks_audi_sport_quattro", "ks_audi_sport_quattro_s1", "ks_porsche_718_spyder_rs", "chevrolet_impala"];
    for name in model.iter().chain(fallback.iter()) {
        let p = dir.join(name);
        let Ok(car) = aceconv::ac1::car::Car::open(&p) else { continue };
        let Ok(k) = car.kn5() else { continue };
        let f = Frame::build(&car, &k);
        let insts = geometry::flatten(&k, &mut Vec::new());
        let hints = materials::Hints::from_data(car.ini("lights.ini"), car.ini("mirrors.ini"), Default::default());
        let plan = body::plan(&k, &insts, &f, &hints, &[], None);
        let parts: Vec<&String> = plan.sections.iter().filter(|s| s.kind == materials::Kind::Disc && !s.interior).flat_map(|s| s.parts.iter().map(|x| &x.1)).collect();
        if model.contains(name) {
            assert!(!parts.is_empty(), "{name}: no disc found in the model");
            assert!(parts.iter().filter(|b| b.starts_with("DISC_")).count() * 2 >= parts.len(), "{name}: discs off DISC_xx {parts:?}");
        } else {
            assert!(parts.is_empty(), "{name}: unexpected model disc {parts:?}");
            let (g, _) = body::fallback_disc(None, &f, &plan.ext_bones);
            assert!(g.tris() > 0, "{name}: empty fallback disc");
            assert!(g.verts.iter().all(|v| plan.ext_bones[v.bone as usize].name.starts_with("DISC_")), "{name}");
        }
    }
}

/// The clips and the actor of the donor.
fn donor_clips() -> Option<impl Fn() -> aceconv::files::Files> {
    let donor = aceconv::files::load_donor(&aceconv::donor::paths().ok()?.0, aceconv::car::identity::DONOR_ID).unwrap();
    Some(move || {
        let mut files = aceconv::files::Files::default();
        files.map = donor.map.iter().filter(|(p, _)| p.ends_with(".actor") || p.ends_with(".animation")).map(|(a, b)| (a.clone(), b.clone())).collect();
        files
    })
}

/// The hand that changes gear ends at the car's own lever on mods whose shift
/// clip has its driver in another seat, both where the clip hits it as it is
/// and where its arm alone does. Measured against the lever's own triangles;
/// without the lever the converter takes the arm alone, as AC1 does (skipped
/// without the cars or the donor).
#[test]
fn the_hand_finds_the_gear_lever() {
    use aceconv::car::{driver, lever::Lever, rim::{self, Rim}};
    let Some((cars, donor)) = cars_dir().zip(donor_clips()) else { return };
    let id = aceconv::car::identity::DONOR_ID;
    // (centimetres from the lever by the arm alone, and what is written)
    for (name, arm, now) in [
        ("tspl_monster_vamotora_zEdit_FIXED", 20.0, 2.0), ("fredric_aasbo_a90_2024", 10.0, 1.0), ("bdc_streetspec_aristo_v4", 15.0, 2.0), ("avrp_falcon_xa_72", 15.0, 2.0),
        ("nohesi_volkswagen_golf_r_mk8", 5.0, 2.0), ("nohesi_realistic_toyota_supra_mk5_adro", 8.0, 4.0),
        ("chevrolet_impala", 0.0, 4.0), ("nohesituned_nsx-r", 0.0, 7.0), ("ks_mazda_miata", 0.0, 2.0),
    ] {
        let Ok(car) = aceconv::ac1::car::Car::open(&cars.join(name)) else { continue };
        let k = car.kn5().unwrap();
        let f = aceconv::car::frame::Frame::build(&car, &k);
        let insts = aceconv::car::geometry::flatten(&k, &mut Vec::new());
        let lever = Lever::of_car(&insts, &f).unwrap();
        let rim = Rim::of_car(&insts, &f);
        let run = |l: Option<&Lever>| {
            let mut files = donor();
            driver::write(&mut files, id, &car, &f, rim.as_ref(), l).unwrap();
            let (way, wheel) = (driver::hands(&files, id, 107).unwrap(), driver::hands(&files, id, 101).unwrap());
            let (a, b) = (way[0], way[way.len() - 1]);
            let side = (0..2).find(|&s| a[s] != b[s]).unwrap();
            let g = |m: &[f64; 16]| rim::grip(m, side);
            let (p, q) = (g(&a[side]), g(&wheel[wheel.len() / 2][side]));
            let start = (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f64>().sqrt();
            // (no jump on the way)
            let step = way.windows(2).map(|w| { let (a, b) = (g(&w[0][side]), g(&w[1][side])); (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt() }).fold(0.0, f64::max);
            (lever.off(g(&b[side])) * 100.0, start * 100.0, step * 100.0, files.map)
        };
        let (a, b) = (run(None), run(Some(&lever)));
        println!("{name}: {:.1} {:.1} {:.1}, {:.1} {:.1} {:.1}", a.0, a.1, a.2, b.0, b.1, b.2);
        assert!(a.0 >= arm && b.0 < now, "{name}: {:.1} {:.1}", a.0, b.0);
        assert!(b.1 < a.1 + 0.1 && b.2 < 10.0, "{name}: {:.1} {:.1} {:.1}", a.1, b.1, b.2);
        assert_eq!(a.3 == b.3, arm == 0.0, "{name}");
    }
}

/// The driver holds the wheel of the car he sits in: on a car with its own
/// clip nothing is touched, on mods with another car's clip (17 and 6 cm off)
/// the hands come onto the rim (skipped without the cars or the donor).
#[test]
fn hands_are_on_the_rim() {
    use aceconv::car::{driver, lever::Lever, rim::Rim};
    let Some((cars, donor)) = cars_dir().zip(donor_clips()) else { return };
    let id = aceconv::car::identity::DONOR_ID;
    for (name, own) in [("ks_mazda_miata", true), ("ks_ferrari_f2004", true), ("nohesi_kimera_evo37_kz", false), ("nohesi_370z_widebody", false), ("j8_subaru_typer_ver6_99", false)] {
        let Ok(car) = aceconv::ac1::car::Car::open(&cars.join(name)) else { continue };
        let k = car.kn5().unwrap();
        let f = aceconv::car::frame::Frame::build(&car, &k);
        let insts = aceconv::car::geometry::flatten(&k, &mut Vec::new());
        let rim = Rim::of_car(&insts, &f).unwrap();
        let lever = Lever::of_car(&insts, &f);
        let run = |r: Option<&Rim>| {
            let mut files = donor();
            driver::write(&mut files, id, &car, &f, r, lever.as_ref()).unwrap();
            let steer = driver::hands(&files, id, 101).unwrap();
            // (the way to the lever, after the hands on the wheel)
            let way = driver::hands(&files, id, 107).map(|w| (steer[(steer.len() - 1) / 2], w[0], w[w.len() - 1]));
            (files.map, driver::off_rim(&steer, &rim), way)
        };
        let (clip, was, clip_way) = run(None);
        let (now, is, way) = run(Some(&rim));
        assert_eq!(clip == now, own, "{name}: {was} {is}");
        assert_eq!(was < driver::OFF_RIM, own, "{name}: {was}");
        assert!(is < if own { driver::OFF_RIM } else { 0.015 }, "{name}: {is}");
        // the way to the gear lever begins as far from the hand on this wheel
        // as from the clip's on its own, and ends at the clip's lever (which
        // a shoulder that comes forward reaches better)
        if let (Some(a), Some(b), false) = (clip_way, way, own) {
            let s = (0..2).find(|&s| a.1[s] != a.2[s]).unwrap();
            let d = |a: &[f64; 16], b: &[f64; 16]| (12..15).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt();
            let (was, is) = (d(&a.0[s], &a.1[s]), d(&b.0[s], &b.1[s]));
            assert!((was - is).abs() < 0.03 && d(&a.2[s], &b.2[s]) < 0.05, "{name}: {was} {is} {}", d(&a.2[s], &b.2[s]));
        }
    }
}
