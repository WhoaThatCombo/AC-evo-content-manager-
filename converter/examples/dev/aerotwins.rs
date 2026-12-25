//! Stock twins' wings side by side: for each `<evo car id>=<AC1 car dir>`
//! pair, every AC1 aero.ini [WING_n] (CHORD, SPAN, gains, ANGLE, CL / CD at
//! ANGLE) and every stock EVO wing (.wing files, else CarData f12.f3) with
//! the same, plus each car's CL.A / CD.A (m2) at its static angles (the
//! default setup's angle on wings named FRONT / REAR in EVO), no pitch, no
//! ground-height factor. Read-only on both installs.
//!
//! cargo run --release --example dev -- aerotwins <AC1 content/cars> <EVO content/cars> evo_id=ac1_dir ...

use aceconv::car::physics::pbx::{lerp_lut, read_curve, rf};
use aceconv::io::pb::Msg;
use std::path::Path;

pub fn main() -> anyhow::Result<()> {
    let a: Vec<String> = crate::args().collect();
    let (ac, evo) = (Path::new(&a[1]), Path::new(&a[2]));
    println!("car\tgame\twing\tchord\tspan\tangle\tCL(angle)\tcl_gain\tCD(angle)\tcd_gain\tCL.A\tCD.A");
    for pair in &a[3..] {
        let (eid, aid) = pair.split_once('=').expect("evo=ac1");
        // AC1
        let data = aceconv::ac1::acd::read_car_data(&ac.join(aid))?;
        let ini = aceconv::ac1::ini::parse(data.get("aero.ini").map(|s| s.as_str()).unwrap_or(""));
        let lut = |v: &str| -> Vec<(f64, f64)> {
            let v = v.trim();
            if v.starts_with('(') {
                aceconv::ac1::ini::lut(v)
            } else {
                data.iter().find(|(k, _)| k.eq_ignore_ascii_case(v)).map(|(_, t)| aceconv::ac1::ini::lut(t)).unwrap_or_default()
            }
        };
        let (mut tl, mut td) = (0.0, 0.0);
        for (sec, _) in ini.with_prefix("WING_") {
            let g = |k: &str| ini.num(sec, k).unwrap_or(0.0);
            let ang = g("ANGLE");
            let cl = lerp_lut(&lut(ini.get(sec, "LUT_AOA_CL").unwrap_or("")), ang);
            let cd = lerp_lut(&lut(ini.get(sec, "LUT_AOA_CD").unwrap_or("")), ang);
            let area = g("CHORD") * g("SPAN");
            let (l, d) = (area * cl * g("CL_GAIN"), area * cd * g("CD_GAIN"));
            tl += l;
            td += d;
            println!("{eid}\tAC1\t{} {}\t{:.3}\t{:.3}\t{ang}\t{cl:.3}\t{}\t{cd:.3}\t{}\t{l:+.3}\t{d:.3}", sec, ini.get(sec, "NAME").unwrap_or(""), g("CHORD"), g("SPAN"), g("CL_GAIN"), g("CD_GAIN"));
        }
        println!("{eid}\tAC1\tTOTAL\t\t\t\t\t\t\t\t{tl:+.3}\t{td:.3}");
        // EVO
        let root = evo.join("../..");
        let read = |p: &str| std::fs::read(root.join(p.replace('\\', "/"))).ok();
        let dir = evo.join(eid).join("data");
        let car = std::fs::read_dir(&dir)?.flatten().map(|e| e.path()).find(|p| p.extension().map_or(false, |x| x == "car")).expect(".car");
        let cd = Msg::parse(&std::fs::read(car)?)?;
        let ae = cd.sub(12).unwrap_or_default();
        let mut wings: Vec<Msg> = ae.all(10).filter_map(|v| match v {
            aceconv::io::pb::Val::Bytes(b) => read(&String::from_utf8_lossy(b)),
            _ => None,
        }).filter_map(|b| Msg::parse(&b).ok()).collect();
        if wings.is_empty() {
            wings = ae.subs(3);
        }
        // the default setup's wing angles (AeroSettings f4 / f5)
        let setup = std::fs::read_dir(dir.join("setup")).ok().and_then(|rd| {
            let mut v: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().map_or(false, |x| x == "carsetup")).collect();
            v.sort_by_key(|p| p.to_string_lossy().len());
            v.first().and_then(|p| Msg::parse(&std::fs::read(p).ok()?).ok())
        });
        let aero_set = setup.as_ref().and_then(|s| s.sub(6));
        let (mut tl, mut td) = (0.0, 0.0);
        for w in wings {
            if w.varint(1) == Some(1) {
                continue;
            }
            let name = w.str(2).unwrap_or_default();
            let mut ang = rf(&w, 13).unwrap_or(0.0);
            let set = match name.as_str() {
                "FRONT" => aero_set.as_ref().map(|s| rf(s, 4).unwrap_or(0.0)),
                "REAR" => aero_set.as_ref().map(|s| rf(s, 5).unwrap_or(0.0)),
                _ => None,
            };
            if let Some(s) = set {
                ang = s;
            }
            let c = |n: u32| w.str(n).and_then(|p| read(&p)).map(|b| read_curve(&b)).unwrap_or_default();
            let (cl, cdv) = (lerp_lut(&c(7), ang), lerp_lut(&c(8), ang));
            let (ch, sp) = (rf(&w, 3).unwrap_or(0.0), rf(&w, 4).unwrap_or(0.0));
            let (clg, cdg) = (rf(&w, 12).unwrap_or(0.0), rf(&w, 11).unwrap_or(0.0));
            let (l, d) = (ch * sp * cl * clg, ch * sp * cdv * cdg);
            tl += l;
            td += d;
            println!("{eid}\tEVO\t{name}{}\t{ch:.3}\t{sp:.3}\t{ang}\t{cl:.3}\t{clg}\t{cdv:.3}\t{cdg}\t{l:+.3}\t{d:.3}", if set.is_some() { " (setup)" } else { "" });
        }
        println!("{eid}\tEVO\tTOTAL wings\t\t\t\t\t\t\t\t{tl:+.3}\t{td:.3}");
        println!("{eid}\tslipstream\tAC1 [SLIPSTREAM] EFFECT_GAIN_MULT {:?} SPEED_FACTOR_MULT {:?} (absent = 1, 1); EVO f12 slip_gain_mult {:?} speed_factor_mult {:?}",
            ini.num("SLIPSTREAM", "EFFECT_GAIN_MULT"), ini.num("SLIPSTREAM", "SPEED_FACTOR_MULT"), rf(&ae, 1), rf(&ae, 2));
        // body maps (front lift f7, rear lift f8, drag f9): Surface3dData
        // {1 nx, 2 ny, 3/4 x range, 5/6 y range, 7 values}, over (front,
        // rear) ride height mm, read at the setup's target heights
        let (fh, rh) = aero_set.as_ref().map_or((0.0, 0.0), |s| (rf(s, 2).unwrap_or(0.0), rf(s, 3).unwrap_or(0.0)));
        let map = |n: u32| -> Option<f64> {
            let s = Msg::parse(&read(&ae.str(n)?)?).ok()?;
            let (nx, ny) = (rf(&s, 1)? as usize, rf(&s, 2)? as usize);
            let v: Vec<f64> = s.all(7).flat_map(|x| match x {
                aceconv::io::pb::Val::F32(b) => vec![f32::from_le_bytes(*b) as f64],
                aceconv::io::pb::Val::Bytes(b) => b.chunks(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64).collect(),
                _ => vec![],
            }).collect();
            let at = |lo: f64, hi: f64, n: usize, x: f64| ((x - lo) / (hi - lo).max(1e-9) * (n - 1) as f64).clamp(0.0, (n - 1) as f64);
            let (fx, fy) = (at(rf(&s, 3)?, rf(&s, 4)?, nx, fh), at(rf(&s, 5)?, rf(&s, 6)?, ny, rh));
            let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
            let (x1, y1) = ((x0 + 1).min(nx - 1), (y0 + 1).min(ny - 1));
            let g = |x: usize, y: usize| v.get(y * nx + x).copied().unwrap_or(0.0);
            let (tx, ty) = (fx - x0 as f64, fy - y0 as f64);
            Some((g(x0, y0) * (1.0 - tx) + g(x1, y0) * tx) * (1.0 - ty) + (g(x0, y1) * (1.0 - tx) + g(x1, y1) * tx) * ty)
        };
        if let (Some(f), Some(r), Some(d)) = (map(7), map(8), map(9)) {
            println!("{eid}\tEVO\tBODY MAPS at {fh}/{rh} mm\t\t\t\t\t\t\t\t{:+.3}\t{d:.3}\t(front {f:+.3} rear {r:+.3}, {} downforce points)", f + r, ae.subs(5).len());
            println!("{eid}\tEVO\tTOTAL\t\t\t\t\t\t\t\t{:+.3}\t{:.3}", tl + f + r, td + d);
        }
    }
    Ok(())
}
