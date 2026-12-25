//! AI car data (`.aicardata`), the performance indicator and the
//! mechanical preset's spec sheet.
//!
//! Physics hints (AiPhysicsHints): models fitted on the 71 stock cars by
//! tools/aifit.py from the per-car table examples/dev/aifit.rs writes
//! (tools/aifit_stock.tsv; fit report tools/aifit_summary.txt, per-car
//! residuals tools/aifit_fit.tsv; docs/FORMATS.md, "Car physics"). Inputs are
//! the `Derived` numbers (stats.rs reads the same ones off stock CarData):
//! - `aero_hint` (1) = AERO_A + AERO_B x CL.A rho / (2 m g), m with fuel:
//!   linear in the wings' downforce over weight; the slope is a speed
//!   squared, so the form reads "x at 30.9 m/s" (fitted on the 50 stock cars
//!   without CZ aero maps);
//! - lateral plateau, low speed, end (5.1) = LAT_A + LAT_B x mu_y, mu_y the
//!   default compound's static-load lateral mu averaged over the axles by
//!   weight; the high-speed end (7.1) is it times `aero_hint` (stock: median
//!   7.1 / 5.1 / aero_hint = 0.999); the plateau starts (4.1, 6.1) are the
//!   stock median start / end ratios;
//! - braking (11) = min(BRAKE_MU x mu_x, BRAKE_T x T / (r m g)), T the
//!   brake torque, r the mean tyre radius (median regression);
//! - every hint clamped to the stock min / max widened by 10 % of the stock
//!   span (OURS);
//! - tyre slips (4.2 .. 7.2): the stock median slip at the low-speed end on
//!   either side of the mu_y split that best separates the stock values, and
//!   the stock median ratios of the other three to it;
//! - top speed, the acceleration table (one point per 10 km/h and per shift,
//!   gear counted with R = 0 and N = 1 like stock) and the forward
//!   acceleration (stock values match the run's acceleration at 120 km/h)
//!   from check::run.
//!
//! AI gears (AiGears 1 upshift, 2 downshift, 5 redline; `gears`):
//! - redline: the engine limiter x the stock median measured redline over
//!   the limiter (0.9886, 69 stock cars);
//! - upshift: what the AC1 AI shifts at, ai.ini [GEARS] UP (else the
//!   drivetrain.ini [AUTO_SHIFTER] UP, else the stock median 0.9721 x the
//!   limiter), capped at the stock maximum 0.9889 x the redline so the AI
//!   never waits for an rpm the limiter keeps it from (supra: AUTO_SHIFTER
//!   UP = LIMITER);
//! - downshift: every stock car's sits 0.9147 (median of 75, p10 .. p90
//!   0.910 .. 0.925; tools/aislip_stock.tsv) x the rpm its upshift lands at
//!   over the closest gear step, upshift x min(g[k+1] / g[k]), so an
//!   upshift never falls under it (no hunting). AC1's DOWN is not used: the
//!   twins do not carry it (miata 4700 -> mx5_na 3834, supra 4300 -> 3866)
//!   and ai.ini VERSION 4 writes it as 80 / 85 (ae86, f2004).
//!
//! AI steering (AiSteer 10 front_slip_deg_per_g, 11 rear_slip_deg_per_g;
//! `slip_deg_per_g`): the stock values fall in two groups by tyre, with no
//! clear trend on the tyre's slope or peak slip angle inside the road group
//! (examples/dev/aislip.rs -> tools/aislip_stock.tsv, 75 cars): road and sport
//! tyres (mu_y <= 1.37) median 3.88 / 2.50 (p10 .. p90 3.30 .. 4.32 /
//! 2.15 .. 2.88), slicks (mu_y >= 1.45) median 1.92 / 1.315 (1.73 .. 2.22 /
//! 1.23 .. 1.60); split at the gap's middle, 1.407. The donor's (the Abarth's 4.09 / 2.58) stood on
//! every car before, twice the stock value on a slick car. The donor's
//! own tuning (AiSteer 7 steer_min_lookahead 19.55, evo_adjustments 14,
//! the undeclared field 13) is dropped: 5 of the 6 twins carry none of it.
//! The AC1 ai.ini tuning keys (GASGAIN, BRAKE_HINT, TRAIL_HINT, STEER_GAIN,
//! LOOKAHEAD, ULTRA_GRIP, SLIP_THRESHOLD, AERO_HINT, TYRES HINT) are not
//! carried: their EVO fields are unset on every twin (only the F2004 sets
//! brake_hint, 0.807 for AC1's 0.93).
//!
//! PI (OURS): the average speed in km/h over a fixed synthetic circuit
//! (straights and corners of 15 .. 200 m radius, 4.0 km), divided by 10,
//! from the same model: corner speed from the lateral plateau, downforce
//! adding grip like weight (lat(v) = plateau x (1 + CL.A q / (m g))),
//! straights from the acceleration run, braking from the braking hint. The
//! scale is ours: the game's stock PIs are not in the content, so the
//! calibration to the game's numbers is a pending in-game reading.

use anyhow::Result;

use super::check::{self, RHO};
use super::pbx::{self, f, i};
use super::{Ctx, Derived, G};
use crate::io::pb::{Msg, Val};

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Hints {
    pub lat_low: f64,
    pub lat_high: f64,
    pub aero_hint: f64,
    pub braking: f64,
    pub forward: f64,
    pub top_kmh: f64,
    pub t_0_100: f64,
    pub slip: f64,
}

// Fitted by tools/aifit.py (tools/aifit_summary.txt), at the fit's precision.
/// aero_hint = AERO_A + AERO_B x CL.A rho / (2 m g)  (AERO_B in m^2/s^2)
const AERO_A: f64 = 0.9661846580562213;
const AERO_B: f64 = 953.254076311785;
const AERO_CLAMP: (f64, f64) = (0.8313454747200012, 1.5906376481056212);
/// low-speed lateral plateau end = LAT_A + LAT_B x mu_y
const LAT_A: f64 = -0.5324522251768861;
const LAT_B: f64 = 1.2523329716945453;
const LAT_CLAMP: (f64, f64) = (0.6489268004894256, 2.1296577394008636);
/// braking = min(BRAKE_MU x mu_x, BRAKE_T x T / (r m g))
const BRAKE_MU: f64 = 0.8945281017826807;
const BRAKE_T: f64 = 1.5323931245658833;
const BRAKE_CLAMP: (f64, f64) = (0.4012736439704895, 1.9354309678077697);
/// stock median plateau start / end (g): low speed, high speed
const LOW_START: f64 = 0.9936439966494767;
const HIGH_START: f64 = 0.9954129522668582;
/// stock median slip at the low-speed end at or below / above the mu_y split
const SLIP_SPLIT_MU: f64 = 1.230845746819114;
const SLIP_LOW_END: (f64, f64) = (1.7680517435073853, 1.1330105066299438);
/// stock median slips over the low-speed end's: low start, high start, high end
const SLIP_RATIO: [f64; 3] = [0.8708935561156503, 0.7637807288034041, 0.9167709543311205];
/// AiGears (tools/aifit_summary.txt "auto-shift rpm over the limiter"):
/// stock median redline / limiter, upshift / limiter, maximum upshift / redline
const REDLINE_OF_LIMITER: f64 = 0.9886;
const UP_OF_LIMITER: f64 = 0.9721;
const UP_OF_REDLINE_MAX: f64 = 0.9889;
/// stock median downshift / (upshift x the closest gear step)
const DOWN_OF_LANDING: f64 = 0.9147;
/// stock median downshift / redline (cars with one gear)
const DOWN_OF_REDLINE: f64 = 0.5716;
/// AiSteer 10 / 11 (deg per g) of road tyres, of slicks; the mu_y split
const SLIP_DEG_ROAD: (f64, f64) = (3.88, 2.50);
const SLIP_DEG_SLICK: (f64, f64) = (1.92, 1.315);
const SLIP_DEG_SPLIT_MU: f64 = 1.407;

/// AI (upshift, downshift, redline) rpm. `ac1_up`: ai.ini [GEARS] UP, then
/// drivetrain.ini [AUTO_SHIFTER] UP, the first inside the rev range wins.
pub fn gears(d: &Derived, ac1_up: &[Option<f64>]) -> (f64, f64, f64) {
    let redline = d.limiter * REDLINE_OF_LIMITER;
    let up = ac1_up.iter().flatten().copied().find(|v| *v > d.idle && *v <= d.limiter + 1.0).unwrap_or(d.limiter * UP_OF_LIMITER).min(redline * UP_OF_REDLINE_MAX);
    let step = d.gears.windows(2).filter(|w| w[0] > 0.0 && w[1] > 0.0 && w[1] < w[0]).map(|w| w[1] / w[0]).fold(f64::NAN, f64::min);
    let down = if step.is_finite() { DOWN_OF_LANDING * up * step } else { DOWN_OF_REDLINE * redline };
    (up, down.max(d.idle * 1.1).min(up * 0.95), redline)
}

/// AiSteer (front, rear) slip angle per g of cornering, deg.
pub fn slip_deg_per_g(d: &Derived) -> (f64, f64) {
    let muy = d.mu_y[0] * d.cg_front + d.mu_y[1] * (1.0 - d.cg_front);
    if muy <= SLIP_DEG_SPLIT_MU { SLIP_DEG_ROAD } else { SLIP_DEG_SLICK }
}

pub fn hints(d: &Derived) -> (Hints, check::Run) {
    let r = check::run(d);
    let muy = d.mu_y[0] * d.cg_front + d.mu_y[1] * (1.0 - d.cg_front);
    let mux = d.mu_x[0] * d.cg_front + d.mu_x[1] * (1.0 - d.cg_front);
    let lat_low = (LAT_A + LAT_B * muy).clamp(LAT_CLAMP.0, LAT_CLAMP.1);
    let s = d.cl_area * 0.5 * RHO / (d.mass_static * G);
    let aero_hint = (AERO_A + AERO_B * s).clamp(AERO_CLAMP.0, AERO_CLAMP.1);
    let radius = (d.tyre_radius[0] + d.tyre_radius[1]) / 2.0;
    let braking = (BRAKE_MU * mux).min(BRAKE_T * d.brake_torque / (radius * d.mass_static * G)).clamp(BRAKE_CLAMP.0, BRAKE_CLAMP.1);
    let slip = if muy <= SLIP_SPLIT_MU { SLIP_LOW_END.0 } else { SLIP_LOW_END.1 };
    let h = Hints { lat_low, lat_high: lat_low * aero_hint, aero_hint, braking, forward: r.a_at_120.max(0.0), top_kmh: r.top_speed * 3.6, t_0_100: r.t_0_100, slip };
    (h, r)
}

/// The synthetic circuit: (length m, corner radius m; 0 = straight).
const CIRCUIT: [(f64, f64); 12] = [
    (700.0, 0.0), (40.0, 25.0), (300.0, 0.0), (120.0, 60.0), (450.0, 0.0), (190.0, 120.0),
    (250.0, 0.0), (50.0, 15.0), (600.0, 0.0), (210.0, 200.0), (350.0, 0.0), (80.0, 40.0),
];

/// Lap time (s) on the synthetic circuit.
pub fn lap_time(d: &Derived, h: &Hints, run: &check::Run) -> f64 {
    let ds = 2.0;
    let mut vmax: Vec<f64> = Vec::new();
    for (len, rad) in CIRCUIT {
        let n = (len / ds).ceil() as usize;
        let v = if rad > 0.0 {
            // v^2 / R = g lat(v), lat(v) = lat_low (1 + CL.A q / (m g)):
            // downforce adds grip like weight does
            let k = d.cl_area.max(0.0) * 0.5 * RHO / (d.mass_static * G);
            let den = 1.0 / (rad * G * h.lat_low) - k;
            if den > 1e-6 { (1.0 / den).sqrt() } else { 120.0 }
        } else {
            f64::MAX
        };
        vmax.extend(std::iter::repeat(v.min(h.top_kmh / 3.6 + 0.01)).take(n));
    }
    // acceleration available at speed v: from the run's table
    let acc = |v: f64| -> f64 {
        let s = &run.samples;
        let a = s.windows(2).find(|w| v >= w[0].v && v <= w[1].v).map(|w| w[0].a_g.max(w[1].a_g)).unwrap_or(0.0);
        (a.max(0.0) * G).max(0.05)
    };
    let brk = |v: f64| -> f64 { h.braking * G * (1.0 + d.cl_area.max(0.0) * 0.5 * RHO * v * v / (d.mass_static * G)) };
    let n = vmax.len();
    let mut v = vec![0.0; n];
    // two laps forward so the start speed is the flying-lap one
    let mut cur = vmax[n - 1].min(30.0);
    for _ in 0..2 {
        for k in 0..n {
            cur = (cur * cur + 2.0 * acc(cur) * ds).sqrt().min(vmax[k]);
            v[k] = cur;
        }
    }
    for k in (0..n).rev() {
        let next = if k + 1 < n { v[k + 1] } else { v[0] };
        v[k] = v[k].min((next * next + 2.0 * brk(next) * ds).sqrt());
    }
    v.iter().map(|x| ds / x.max(1.0)).sum()
}

pub fn perf_indicator(d: &Derived) -> (f64, Hints, check::Run) {
    let (h, r) = hints(d);
    let len: f64 = CIRCUIT.iter().map(|s| s.0).sum();
    let t = lap_time(d, &h, &r);
    (((len / t) * 3.6 / 10.0 * 10.0).round() / 10.0, h, r)
}

fn acc(g: f64, slip: f64) -> Val {
    let mut m = Msg::default();
    f(&mut m, 1, g);
    f(&mut m, 2, slip);
    Val::Msg(m)
}

pub fn write(c: &mut Ctx) -> Result<f64> {
    let d = c.d.clone();
    let (pi, h, run) = perf_indicator(&d);
    let Some(path) = c.cd.str(29) else {
        c.note("physics: CarData names no .aicardata; AI hints not written");
        return Ok(pi);
    };
    let old = c.files.find_ci(&path).and_then(|k| c.files.get(&k).cloned()).and_then(|b| Msg::parse(&b).ok()).unwrap_or_default();
    let mut a = old.clone();
    let ac1_up = [c.ini("ai.ini").num("GEARS", "UP"), c.ini("drivetrain.ini").num("AUTO_SHIFTER", "UP")];
    let (up, down, redline) = gears(&d, &ac1_up);
    {
        let g = a.msg_mut(1)?;
        i(g, 1, up.round() as i64);
        i(g, 2, down.round() as i64);
        i(g, 5, redline.round() as i64);
    }
    let (slip_f, slip_r) = slip_deg_per_g(&d);
    {
        let s = a.msg_mut(4)?;
        // the donor's (the Abarth's) steering tuning: dropped
        s.remove(7);
        f(s, 10, slip_f);
        f(s, 11, slip_r);
        s.fields.sort_by_key(|x| x.num);
    }
    for k in [13u32, 14] {
        a.remove(k);
    }
    let mut ph = Msg::default();
    f(&mut ph, 1, h.aero_hint);
    ph.push(4, acc(h.lat_low * LOW_START, h.slip * SLIP_RATIO[0]));
    ph.push(5, acc(h.lat_low, h.slip));
    ph.push(6, acc(h.lat_high * HIGH_START, h.slip * SLIP_RATIO[1]));
    ph.push(7, acc(h.lat_high, h.slip * SLIP_RATIO[2]));
    f(&mut ph, 8, h.top_kmh);
    let last = run.samples.last().cloned().unwrap_or_default();
    f(&mut ph, 9, last.wheel_hp);
    f(&mut ph, 10, h.forward);
    f(&mut ph, 11, h.braking);
    for s in &run.samples {
        let mut p = Msg::default();
        f(&mut p, 1, (s.t * 1000.0).round());
        f(&mut p, 2, s.v);
        f(&mut p, 3, s.a_g.max(0.0));
        // gear index as stock: R = 0, N = 1, 1st = 2
        if s.gear > 0 {
            i(&mut p, 4, s.gear as i64 + 1);
            i(&mut p, 5, s.rpm.round() as i64);
        }
        f(&mut p, 6, s.wheel_hp);
        ph.push(12, Val::Msg(p));
    }
    a.set(5, Val::Msg(ph));
    // acceleration curves are the vehicle-analysis output of the SDK; ours has none
    for k in [15u32, 16, 17, 18] {
        a.remove(k);
    }
    a.fields.sort_by_key(|x| x.num);
    c.put(&path, a.encode());
    specs(c, &d, &h)?;
    c.note(format!(
        "physics: AI lat {:.2} g (high {:.2}), braking {:.2} g, top {:.0} km/h, 0-100 {:.1} s, PI {pi:.1}; shifts up {up:.0} / down {down:.0} / redline {redline:.0} rpm, slip {slip_f:.2} / {slip_r:.2} deg per g",
        h.lat_low, h.lat_high, h.braking, h.top_kmh, h.t_0_100
    ));
    Ok(pi)
}

/// The mechanical preset's `car_specs` (CarSpecsData items {1 key, 3 units, 4 value}).
fn specs(c: &mut Ctx, d: &Derived, h: &Hints) -> Result<()> {
    let (pw, _) = check::peak_power(d);
    let (tq, _) = check::peak_torque(d);
    // ui_car.json "specs" values are strings like "115bhp"; ours when absent
    let bhp = specs_num(&c.car.ui_text, "bhp").unwrap_or(pw / 745.7);
    let torque = specs_num(&c.car.ui_text, "torque").unwrap_or(tq);
    let items: Vec<(i64, i64, f64)> = vec![
        (1, 72, bhp.round()),
        (2, 62, torque.round()),
        (11, 40, d.mass.round()),
        (9, 60, specs_num(&c.car.ui_text, "topspeed").unwrap_or(h.top_kmh).round()),
        (8, 26, specs_num(&c.car.ui_text, "acceleration").unwrap_or((h.t_0_100 * 10.0).round() / 10.0)),
        (10, 0, d.gears.len() as f64),
        (19, 3, d.max_fuel.round()),
    ];
    let pre = format!("{}\\presets\\", c.base).to_lowercase();
    let mp: Vec<String> = c.files.map.keys().filter(|k| k.to_lowercase().starts_with(&pre) && k.to_lowercase().ends_with(".mechanicalcarpreset")).cloned().collect();
    for p in mp {
        let mut m = Msg::parse(c.files.get(&p).unwrap())?;
        let mut cs = Msg::default();
        for (key, unit, v) in &items {
            let mut it = Msg::default();
            pbx::i(&mut it, 1, *key);
            if *unit != 0 {
                pbx::i(&mut it, 3, *unit);
            }
            f(&mut it, 4, *v);
            cs.push(1, Val::Msg(it));
        }
        m.set(19, Val::Msg(cs));
        c.files.put(&p, m.encode());
    }
    Ok(())
}

/// A number from ui_car.json `"specs": {"<key>": "115bhp"}`.
fn specs_num(text: &str, key: &str) -> Option<f64> {
    let re = regex::Regex::new(&format!(r#""{key}"\s*:\s*"([^"]*)""#)).ok()?;
    let v = re.captures(text)?.get(1)?.as_str().to_string();
    let n: String = v.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
    n.replace(',', ".").parse().ok().filter(|x: &f64| *x > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(limiter: f64, idle: f64, gears: &[f64]) -> Derived {
        Derived { limiter, idle, gears: gears.to_vec(), ..Default::default() }
    }

    /// AC1 ks_mazda_miata: LIMITER 7250, MINIMUM 850, ai.ini UP 7150 /
    /// DOWN 4700, AUTO_SHIFTER UP 7150; stock ks_mazda_mx5_na AI 6974 /
    /// 3834 / redline 7070 (the same 7250 limiter).
    #[test]
    fn miata_gears_like_the_stock_twin() {
        let d = car(7250.0, 850.0, &[3.136, 1.888, 1.330, 1.000, 0.814]);
        let (up, down, red) = gears(&d, &[Some(7150.0), Some(7150.0)]);
        assert!((red - 7070.0).abs() < 7070.0 * 0.02, "{red}");
        assert!(up < red && (up - 6974.0).abs() < 6974.0 * 0.03, "{up}");
        assert!((down - 3834.0).abs() < 3834.0 * 0.03, "{down}");
        // 1st -> 2nd lands above the downshift: no hunting (AC1's 4700 would)
        assert!(up * 1.888 / 3.136 > down);
    }

    /// AC1 ks_ferrari_f2004: LIMITER 18800, MINIMUM 4000, ai.ini VERSION 4
    /// UP 17900 / DOWN 85 (not an rpm); stock f2004 AI down 12134.
    #[test]
    fn f2004_down_from_the_gear_steps() {
        let d = car(18800.0, 4000.0, &[2.8461, 2.0625, 1.8235, 1.6111, 1.4736, 1.3200, 1.2083]);
        let (up, down, red) = gears(&d, &[Some(17900.0), Some(18500.0)]);
        assert_eq!(up, 17900.0);
        assert!(red > up && red < 18800.0);
        assert!((down - 12134.0).abs() < 12134.0 * 0.03, "{down}");
    }

    /// AC1 ks_toyota_supra_mkiv: AUTO_SHIFTER UP 6800 = LIMITER 6800; the
    /// AI's own ai.ini UP 6500 wins, and without it the cap keeps the
    /// upshift under the redline.
    #[test]
    fn supra_upshift_under_the_redline() {
        let d = car(6800.0, 980.0, &[3.724, 2.246, 1.541, 1.205, 1.000, 0.818]);
        assert_eq!(gears(&d, &[Some(6500.0), Some(6800.0)]).0, 6500.0);
        let (up, _, red) = gears(&d, &[None, Some(6800.0)]);
        assert!(up < red && red < 6800.0, "{up} {red}");
        // an UP past the limiter falls back on the stock ratio
        let (up, down, _) = gears(&d, &[Some(9000.0), None]);
        assert!((up - 6800.0 * UP_OF_LIMITER).abs() < 1.0 && down > 980.0);
    }

    /// AC1 road tyres (ks_mazda_miata, EVO mu_y ~1.05) and slicks
    /// (ks_ferrari_f2004, ~1.97): stock mx5_na 3.35 / 2.48, f2004 2.22 / 1.60.
    #[test]
    fn slip_per_g_by_tyre() {
        let mut d = Derived { cg_front: 0.5, ..Default::default() };
        d.mu_y = [1.05, 1.06];
        assert_eq!(slip_deg_per_g(&d), SLIP_DEG_ROAD);
        d.mu_y = [1.97, 1.98];
        assert_eq!(slip_deg_per_g(&d), SLIP_DEG_SLICK);
    }
}
