//! The stock cars' AI steering slip hints (AiSteer 10 front_slip_deg_per_g,
//! 11 rear_slip_deg_per_g) beside the tyre numbers that predict them, and
//! the AI shift points (AiGears 1 up, 2 down, 5 redline) beside the engine
//! limiter and the closest gear step min(g[k+1] / g[k]), one TSV row per
//! car, for the fits in src/car/physics/ai.rs (`slip_deg_per_g`, `gears`).
//!
//! Per axle, from the default compound (sctm.rs) at the static wheel load:
//! the peak slip angle (deg), the peak lateral mu, the brush exponent and
//! `lin` = the slip angle (deg) that makes 1 g of lateral force on the
//! brush's initial slope, atan(tan_peak / (n mu)).
//!
//! cargo run --release --example dev -- aislip <unpacked game root> > tools/aislip_stock.tsv
//! (the root holds content\cars\<id>\data\...)

use aceconv::car::physics::pbx::rf;
use aceconv::car::physics::sctm::Sctm;
use aceconv::car::physics::stats::{cardata_of, derive};
use aceconv::car::physics::G;
use aceconv::io::pb::Msg;
use std::path::PathBuf;

pub fn main() -> anyhow::Result<()> {
    let a: Vec<String> = crate::args().collect();
    let root = PathBuf::from(&a[1]);
    let get = |p: &str| std::fs::read(root.join(p.replace('\\', "/"))).ok();
    println!("id\tcg_front\tfla_f\tmu_f\tn_f\tlin_f\tfla_r\tmu_r\tn_r\tlin_r\tlat_low\tslip_f\tslip_r\tlimiter\tmin_step\tai_up\tai_down\tai_redline\tdown_of_landing");
    let mut ids: Vec<_> = std::fs::read_dir(root.join("content/cars"))?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    ids.sort();
    for id in ids {
        let dir = root.join("content/cars").join(&id).join("data");
        let names: Vec<String> = std::fs::read_dir(&dir).map(|r| r.filter_map(|e| e.ok()).map(|e| format!("content\\cars\\{id}\\data\\{}", e.file_name().to_string_lossy())).collect()).unwrap_or_default();
        let Some(cdp) = cardata_of(names.iter().map(|s| s.as_str())) else { continue };
        let Some(cd) = get(&cdp).and_then(|b| Msg::parse(&b).ok()) else { continue };
        let d = derive(&cd, &get);
        let ai = cd.str(29).and_then(|p| get(&p)).and_then(|b| Msg::parse(&b).ok()).unwrap_or_default();
        let steer = ai.sub(4).unwrap_or_default();
        let (sf, sr) = (rf(&steer, 10).unwrap_or(f64::NAN), rf(&steer, 11).unwrap_or(f64::NAN));
        let lat = ai.sub(5).and_then(|h| h.sub(5)).and_then(|p| rf(&p, 1)).unwrap_or(f64::NAN);
        let mut row = vec![id.clone(), format!("{:.4}", d.cg_front)];
        for (ax, num) in [(0usize, 10u32), (1, 11)] {
            let fz = d.mass_static * G * if ax == 0 { d.cg_front } else { 1.0 - d.cg_front } / 2.0;
            let t = cd.str(num).and_then(|p| get(&p)).and_then(|b| Msg::parse(&b).ok()).and_then(|t| Sctm::from_compound(&t));
            let Some(t) = t else {
                row.extend(["NaN"; 4].map(String::from));
                continue;
            };
            let tp = t.tan_peak(fz);
            let mu = t.d_y(fz);
            let lin = (tp / (t.brush_exp * mu)).atan().to_degrees();
            row.extend([tp.atan().to_degrees(), mu, t.brush_exp, lin].map(|x| format!("{x:.4}")));
        }
        let g = ai.sub(1).unwrap_or_default();
        let [up, down, red] = [1, 2, 5].map(|k| rf(&g, k).unwrap_or(f64::NAN));
        let step = d.gears.windows(2).filter(|w| w[0] > 0.0 && w[1] > 0.0 && w[1] < w[0]).map(|w| w[1] / w[0]).fold(f64::NAN, f64::min);
        row.extend([lat, sf, sr, d.limiter, step, up, down, red, down / (up * step)].map(|x| format!("{x:.4}")));
        println!("{}", row.join("\t"));
    }
    Ok(())
}
