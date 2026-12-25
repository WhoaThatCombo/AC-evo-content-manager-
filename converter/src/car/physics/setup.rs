//! The stock setup (`.carsetup`) and its limits (`.carsetuplimits`).
//!
//! - Every value of the setup lies inside its limit; every limit covers the
//!   car's own value.
//! - Items AC1's setup.ini adjusts are modifiable with AC1's range and step
//!   (units converted: AC1 differential locks, brake bias and brake power
//!   are percent; EVO's diff locks are 0..1). Everything else is fixed at
//!   the car's value (min = max), as on stock road cars.
//! - Ranges are AC1's own, wider than any stock car's too; only what no car
//!   can have is cut off (`ENVELOPE`). The levels the game counts (ABS, TC,
//!   turbo, power, diff locks, steering ratio) keep to the stock cars', and so
//!   do the smallest steps (all 81 stock `.carsetuplimits`, measured with
//!   examples/dev/setupenv.rs).
//! - Ride height: the setup's `front/rear_target_height` (mm) is the ride
//!   height at the car.ini pickup points (PICKUP_FRONT/REAR_HEIGHT below
//!   the CoG) over the tyres' contacts at AC1's rest (suspension.rs: the
//!   game's setup screen measures them there and solves collars for them;
//!   spawning uses the stored collars), per axle; the collar positions (mm)
//!   are the CarData collars that give that rest. Stock setups are solved
//!   from the targets: their collars differ from CarData's (mx5_na 106 / 98
//!   mm against 122 / 107). AC1 ROD_LENGTH_xx ranges become a target-height
//!   range.
//! - AC1 setup.ini units (each proven on the fleet the way ROD_LENGTH was:
//!   the physics ini default x the unit lies in MIN .. MAX):
//!   SPRING_RATE kN/m (204 of 211 items; EVO wheel_rate N/m), ROD_LENGTH
//!   0.1 mm, TOE_OUT 0.01 mm of tie rod (278 of 281 non-zero defaults),
//!   CAMBER degrees with STEP in tenths (343 of 358 step 1), PRESSURE psi,
//!   DAMP_* N s/m, ARB N/m, FRONT_BIAS / BRAKE_POWER_MULT / DIFF_POWER /
//!   COAST percent, DIFF_PRELOAD N m, FUEL litres, WING_n degrees (the
//!   aero.ini ANGLE).
//! - Toe: the setup's `toe` is an angle (degrees, + toe-in) and
//!   `toe_out_linear` the tie-rod offset (m, AC1's TOE_OUT, + toe-out) the
//!   game solves for it; on the stock cars toe = -atan(toe_out_linear /
//!   |arm|), arm the tie rod's hub point ahead of / behind the steering axis
//!   (ks_mazda_mx5_na: 0.000096 m over 0.104 m = -0.053, file -0.05; r8 v10
//!   rear +0.30 / +0.30; camaro rear +0.25 / +0.25). AC1's TOE_OUT is
//!   + toe-out only with the arm ahead of the axis (-atan(TOE_OUT / arm)
//!   with the arm's sign); its setup range becomes that angle, so a toe
//!   click keeps AC1's toe.
//! - Alignment (align.rs): `camber` / `toe` are targets AT REST (the setup
//!   screen solves `static_camber` / `toe_out_linear` for them on the flat
//!   plane): AC1's camber / toe at its rest, the geometry's camber gain and
//!   bump steer included; `static_camber` / `toe_out_linear` give them at
//!   the converted car's rest. AC1's CAMBER / TOE_OUT ranges shift with
//!   them. `caster` (fronts) is the top point z the setup apply writes over
//!   the geometry's whether the file has it or not (an absent one is 0).
//! - Wing angles: the game sets every wing named FRONT / REAR to the setup's
//!   front / rear_wing_angle (degrees, replacing CarData's angle; unset = 0),
//!   so both are written for the wings `aero::setup_wings` picks: AC1
//!   setup.ini [WING_n] ranges where the driver could adjust them, else
//!   fixed at the wing's aero.ini ANGLE.

use anyhow::Result;

use super::pbx::{self, f};
use super::{suspension, Ctx};
use crate::ac1::ini::Ini;
use crate::io::pb::{Msg, Val};
use crate::source::Geometry;

/// (item, min, max, smallest step). The step is the smallest of a modifiable
/// limit in the 81 stock `.carsetuplimits` (examples/dev/setupenv.rs,
/// tools/setupenv_stock.tsv), and so are min and max of abs, diff,
/// steer_ratio, tc, torque_multiplier and turbo. The others only keep
/// nonsense out: AC1's own range counts (stock: arbs to 130000, bump_rate
/// 10000, camber -6 .. 1.5, damper 26500, front_bias 48 .. 90, fuel 150,
/// preload 300, pressure 13 .. 45, target_height 30 .. 190, toe +-0.5,
/// wheel_rate 400000).
const ENVELOPE: [(&str, f64, f64, f64); 17] = [
    ("abs", 0.0, 11.0, 1.0),
    ("arbs", 0.0, 2e6, 1.0),
    ("bump_rate", 0.0, 1e6, 100.0),
    ("camber", -20.0, 20.0, 0.01),
    ("damper", 0.0, 2e5, 1.0),
    ("diff", 0.0, 1.0, 0.01),
    ("front_bias", 0.0, 100.0, 0.1),
    ("fuel", 0.0, 1000.0, 1.0),
    ("preload", 0.0, 5000.0, 1.0),
    ("pressure", 5.0, 100.0, 0.1),
    ("steer_ratio", -18.0, 20.0, 0.5),
    ("target_height", 5.0, 500.0, 0.5),
    ("tc", 0.0, 12.0, 1.0),
    ("toe", -5.0, 5.0, 0.01),
    ("torque_multiplier", 75.0, 110.0, 1.0),
    ("turbo", 0.0, 100.0, 10.0),
    ("wheel_rate", 0.0, 2e6, 1.0),
];

fn env(item: &str) -> (f64, f64, f64) {
    ENVELOPE.iter().find(|e| e.0 == item).map(|e| (e.1, e.2, e.3)).unwrap_or((f64::MIN, f64::MAX, 0.0))
}

/// A SetupSettingLimits {1 step, 2 min, 3 max, 4 is_modifiable}.
fn lim(item: &str, value: f64, range: Option<(f64, f64, f64)>) -> Msg {
    let (emin, emax, estep) = env(item);
    let mut m = Msg::default();
    match range {
        Some((lo, hi, step)) => {
            let lo = lo.max(emin).min(value);
            let hi = hi.min(emax).max(value);
            f(&mut m, 1, step.max(estep));
            f(&mut m, 2, lo);
            f(&mut m, 3, hi);
            pbx::b(&mut m, 4, hi > lo);
        }
        None => {
            let _ = estep;
            f(&mut m, 1, if value.abs() < 10.0 { 0.01 } else { 1.0 });
            f(&mut m, 2, value);
            f(&mut m, 3, value);
        }
    }
    m
}

/// mm per AC1 ROD_LENGTH setup unit.
const ROD_MM: f64 = 0.1;
/// N/m per AC1 SPRING_RATE setup unit (kN/m: ks_ferrari_488_gt3's front
/// SPRING_RATE 130000 N/m sits in its 80 .. 140, bmw_m3_e30_dtm 200000 in
/// 120 .. 320). Read as N/m (and dropped by a `max > 1000` filter) no
/// AC1 spring was ever adjustable.
const SPRING_N: f64 = 1000.0;
/// Degrees per AC1 CAMBER STEP unit: MIN / MAX are degrees (the
/// suspensions.ini STATIC_CAMBER lies in them), the step counts tenths.
const CAMBER_STEP_DEG: f64 = 0.1;
/// Metres of tie rod per AC1 TOE_OUT setup unit (0.01 mm: ks_mazda_miata's
/// rear TOE_OUT 0.00007 m = 7 in its -90 .. 90).
const TOE_M: f64 = 1e-5;
/// The steering arm (m) where the geometry has none (axle, multi-link):
/// the fleet median |arm| (front 0.10 .. 0.15 m p10 .. p90).
const STEER_ARM: f64 = 0.13;

/// An AC1 setup.ini item's (min, max, step) times `scale`, when present.
fn ac1_range(s: &Ini, sec: &str, scale: f64) -> Option<(f64, f64, f64)> {
    let lo = s.num(sec, "MIN")?;
    let hi = s.num(sec, "MAX")?;
    let step = s.num(sec, "STEP").filter(|v| *v > 0.0).unwrap_or(1.0);
    (hi > lo).then(|| (lo * scale, hi * scale, step * scale))
}

/// psi under the tyre's idealPressure (TyresCompoundData 6 pressureData, 5)
/// a stock setup starts at, cold: ideal - setup over the 35 stock cars'
/// setups is 3.0 median (p10 1.5, p90 5; mx5_na 28 on eco 31, 992 GT3 Cup
/// 26 on slicks 27). AC1's PRESSURE_STATIC sits ~7 psi under AC1's own
/// PRESSURE_IDEAL (median), a warm-up the EVO tyre (the template's) lacks.
const COLD_PSI_BELOW_IDEAL: f64 = 3.0;
/// The cold pressure without a tyre file: the stock road-car setups' 28.
const COLD_PSI_DEFAULT: f64 = 28.0;

/// The setup's cold pressures (psi) from the front / rear tyres' ideal.
fn cold_pressure(ideal: [Option<f64>; 2]) -> [f64; 2] {
    ideal.map(|i| i.filter(|v| *v > COLD_PSI_BELOW_IDEAL + 5.0).map_or(COLD_PSI_DEFAULT, |v| v - COLD_PSI_BELOW_IDEAL))
}

/// AC1 SPRING_RATE_xx as a wheel-rate range in N/m (a value over 5000
/// would be N/m already: no spring reaches 5 000 kN/m).
fn spring_range(s: &Ini, sec: &str) -> Option<(f64, f64, f64)> {
    let scale = if s.num(sec, "MAX").is_some_and(|v| v > 5000.0) { 1.0 } else { SPRING_N };
    ac1_range(s, sec, scale)
}

/// AC1 CAMBER_xx in degrees, the step in tenths of a degree.
fn camber_range(s: &Ini, sec: &str) -> Option<(f64, f64, f64)> {
    ac1_range(s, sec, 1.0).map(|(lo, hi, st)| (lo, hi, st * CAMBER_STEP_DEG))
}

/// The steering arm (m): how far the tie rod's hub point (WBTYRE_STEER) is
/// ahead of (+) or behind (-) the steering axis (tyre top - tyre bottom,
/// strut top - tyre bottom) at its height; None without one.
pub fn steer_arm(g: &Geometry) -> Option<f64> {
    let (top, bot, st) = match g {
        Geometry::DoubleWishbone(p) => (p[4], p[5], p[7]),
        Geometry::Strut(p) => (p[0], p[4], p[6]),
        _ => return None,
    };
    let dy = top[1] - bot[1];
    if dy.abs() < 1e-6 {
        return None;
    }
    let u = (st[1] - bot[1]) / dy;
    let arm = st[2] - (bot[2] + u * (top[2] - bot[2]));
    (arm.abs() >= 0.03).then_some(arm)
}

/// The setup toe angle (degrees, + toe-in) of an EVO toe_out_linear (m,
/// + toe-out on every axle) on a steering arm.
fn toe_deg(toe_out: f64, arm: f64) -> f64 {
    // (+ 0.0: no negative zero for a zero offset)
    -(toe_out / arm.abs()).atan().to_degrees() + 0.0
}

/// The toe angle (degrees, + toe-in) of an AC1 TOE_OUT (m): AC1 moves the
/// rod's body end outward for +, which is toe-out with the arm ahead of the
/// axis and toe-in behind it.
fn ac1_toe_deg(toe_out: f64, arm: f64) -> f64 {
    toe_deg(toe_out * arm.signum(), arm)
}

/// AC1 TOE_OUT_xx as a toe-angle range (degrees, to 0.01): the angle of
/// each setting less that of the default `toe_out`, on the default's
/// `toe` (the target at rest).
fn toe_range(s: &Ini, sec: &str, arm: f64, toe_out: f64, toe: f64) -> Option<(f64, f64, f64)> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0 + 0.0;
    let at = |v: f64| toe + ac1_toe_deg(v, arm) - ac1_toe_deg(toe_out, arm);
    ac1_range(s, sec, TOE_M).map(|(lo, hi, st)| (r2(at(lo).min(at(hi))), r2(at(lo).max(at(hi))), r2(ac1_toe_deg(st, arm).abs()).max(0.01)))
}

/// SetupSettingLimits of the front's caster (m): fixed at the top point z.
fn caster_lim(z: f64) -> Msg {
    let mut m = Msg::default();
    f(&mut m, 1, 0.0001);
    f(&mut m, 2, z);
    f(&mut m, 3, z);
    m
}

fn msg(fields: Vec<(u32, Val)>) -> Msg {
    let mut m = Msg::default();
    for (n, v) in fields {
        m.push(n, v);
    }
    m
}

fn fv(x: f64) -> Val {
    Val::F32((x as f32).to_le_bytes())
}

fn mv(m: Msg) -> Val {
    Val::Msg(m)
}

pub fn write(c: &mut Ctx) -> Result<()> {
    let s = c.ini("setup.ini").clone();
    let si = c.ini("suspensions.ini").clone();
    let d = c.d.clone();
    let corners = ["LF", "RF", "LR", "RR"];
    let ax = |k: usize| if k < 2 { 0 } else { 1 };
    // heave springs: the setup's springs / dampers 5 and 6 (front, rear),
    // applied by the game only when it has all six (as stock ks_ferrari_f2004;
    // 20260907 FUN_142231810); an axle without one gets the inert k 0
    let inert = suspension::Heave { up: 1.0, dn: 1.0, ..Default::default() };
    let heave: Vec<suspension::Heave> = if d.heave.iter().any(|h| h.is_some()) { d.heave.iter().map(|h| h.unwrap_or(inert)).collect() } else { Vec::new() };
    // AC1's live axle: no camber / toe adjustment (its wheels sit square on the axle)
    let live: [bool; 2] = [0, 1].map(|a| c.src.axles[a].kind == "AXLE");
    let arb = [si.num("ARB", "FRONT").unwrap_or(0.0), si.num("ARB", "REAR").unwrap_or(0.0)];
    // the diff the drivetrain stage made `differential_data` (the rear diff
    // of the four-wheel types), so a setup load never undoes it
    let diff = c.d.diff;
    let dampers = [0, 1].map(|a| c.src.axles[a].dampers);
    // cold pressures (psi) per axle: the default compound's front / rear
    // tyre (CarData 10 / 11) idealPressure less what the stock setups leave
    // for warm-up. (The old read of the tyre's top-level field 11, which
    // only some F1 / wet tyres carry, gave most cars 30 psi - slicks, ideal
    // 27, 3 .. 6 psi over - and F1-template cars 15.)
    let ideal = |num: u32| c.cd.str(num).and_then(|p| c.read_any(&p)).and_then(|b| Msg::parse(&b).ok()).and_then(|m| m.sub(6)).and_then(|m| pbx::rf(&m, 5));
    let pressure = cold_pressure([ideal(10), ideal(11).or(ideal(10))]);
    let ac1_camber = |a: usize| si.num(if a == 0 { "FRONT" } else { "REAR" }, "STATIC_CAMBER").unwrap_or(0.0);
    let ac1_toe_out = |a: usize| si.num(if a == 0 { "FRONT" } else { "REAR" }, "TOE_OUT").unwrap_or(0.0);
    let arm: [f64; 2] = [0, 1].map(|a| steer_arm(&c.src.axles[a].geometry).unwrap_or(STEER_ARM));
    // align.rs's solve; unsolved layouts (axle, multi-link) keep AC1's
    // numbers as they are
    let al = d.align;
    let camber = |a: usize| al[a].map_or(ac1_camber(a), |l| l.camber);
    let static_camber = |a: usize| al[a].map_or(ac1_camber(a), |l| l.static_camber);
    // an unsolved axle: AC1's TOE_OUT in EVO's sign (toe-out on every
    // axle; AC1's is toe-in with the arm behind the axis)
    let toe = |a: usize| al[a].map_or(ac1_toe_deg(ac1_toe_out(a), arm[a]), |l| l.toe);
    let toe_lin = |a: usize| al[a].map_or(ac1_toe_out(a) * arm[a].signum(), |l| l.toe_out_linear);
    let bump_rate = |a: usize| d.bump_force[a];
    // AC1 DEFAULT_TURBO_ADJUSTMENT is a fraction (Lotus 98T 0.6, 935 0.9, 962C 0.8);
    // the game's turbo_boost_lv is percent (the level is lv / 100, which
    // caps the wastegate; stock F40 LM 80, Giulia GTAm 100)
    let turbo_default = c.ini("engine.ini").num("ENGINE_DATA", "DEFAULT_TURBO_ADJUSTMENT").filter(|v| *v > 0.0)
        .map(|v| if v <= 1.0 { v * 100.0 } else { v }).unwrap_or(100.0).min(100.0);
    // ---- values
    let mut set = Msg::default();
    set.push(1, mv(msg(vec![
        (1, fv(arb[0])),
        (1, fv(arb[1])),
        (2, fv(d.steer_ratio)),
        (3, mv(msg(vec![(1, fv(d.front_bias)), (2, fv(100.0))]))),
        (4, mv(msg(vec![(1, fv(diff[0])), (2, fv(diff[1])), (3, fv(diff[2]))]))),
    ])));
    for k in 0..4 {
        let a = ax(k);
        set.push(2, mv(msg(vec![
            (1, fv(d.spring[a])),
            (2, mv(msg(vec![(1, fv(d.bump_up[a])), (2, fv(bump_rate(a)))]))),
            (3, mv(msg(vec![(1, fv(d.bump_dn[a])), (2, fv(bump_rate(a)))]))),
        ])));
    }
    for h in &heave {
        set.push(2, mv(msg(vec![
            (1, fv(h.k)),
            (2, mv(msg(vec![(1, fv(h.up)), (2, fv(h.up_force))]))),
            (3, mv(msg(vec![(1, fv(h.dn)), (2, fv(h.dn_force))]))),
        ])));
    }
    for k in 0..4 {
        let a = ax(k);
        let dm = dampers[a];
        set.push(3, mv(msg(vec![(1, fv(dm.bump)), (2, fv(dm.fast_bump)), (3, fv(dm.rebound)), (4, fv(dm.fast_rebound))])));
    }
    for h in &heave {
        set.push(3, mv(msg(vec![(1, fv(h.damp[0])), (2, fv(h.damp[2])), (3, fv(h.damp[1])), (4, fv(h.damp[3]))])));
    }
    for k in 0..4 {
        let a = ax(k);
        let mut al = msg(vec![(1, fv(pressure[a])), (2, fv(camber(a))), (3, fv(toe(a)))]);
        if let Some(z) = d.caster_z.filter(|_| a == 0) {
            al.push(4, fv(z));
        }
        al.push(5, fv(static_camber(a)));
        al.push(6, fv(toe_lin(a)));
        if d.default_compound > 0 {
            al.push(7, fv(d.default_compound as f64));
        }
        set.push(4, mv(al));
    }
    let mut el = Msg::default();
    // TC / ABS: AC1's starting levels (chassis.rs orders the levels loosest first)
    if d.has_tc {
        el.push(1, fv(d.tc_default as f64));
    }
    el.push(3, fv(d.abs_default as f64));
    if d.turbo_adjustable {
        el.push(7, fv(turbo_default));
    }
    // ERS (ers.rs): the default map, full recharge (stock road hybrids: 100),
    // MGU-H charging on (the SF-25's 1)
    if let Some(e) = &d.ers_info {
        if e.default_map > 0 {
            el.push(8, fv(e.default_map as f64));
        }
        el.push(9, fv(100.0));
        if e.heat {
            el.push(10, fv(1.0));
        }
    }
    set.push(5, mv(el));
    let mut aero = Msg::default();
    for k in 0..4 {
        aero.push(1, fv(d.collar[ax(k)] * 1000.0));
    }
    aero.push(2, fv(d.target_height_mm[0]));
    aero.push(3, fv(d.target_height_mm[1]));
    // the wing angles: the game sets every wing named FRONT / REAR to them
    // (an unset one = 0 deg), so they are always the wings' own angles
    let (wings, _, _) = super::aero::setup_wings(c.ini("aero.ini"), &s);
    for (k, w) in wings.iter().enumerate() {
        if let Some(w) = w {
            aero.push(4 + k as u32, fv(w.angle));
        }
    }
    set.push(6, mv(aero));
    set.push(7, mv(msg(vec![(1, fv(d.fuel))])));
    // ---- limits
    let mut li = Msg::default();
    let ab = |sec: &str| ac1_range(&s, sec, 1.0).filter(|r| r.1 > 100.0);
    // the four-wheel types' setup diff is the rear one: AC1 [AWD] / [AWD2]
    // REAR_DIFF_* (percent / N m as DIFF_*; ks_alfa_romeo_155_v6 10 .. 60)
    let awd = matches!(d.ac1_traction.as_str(), "AWD" | "AWD2" | "4WD");
    let dr = |k: &str, scale: f64| awd.then(|| ac1_range(&s, &format!("REAR_{k}"), scale)).flatten().or_else(|| ac1_range(&s, k, scale));
    // the limits also bound what an electronic balance gives (both games):
    // without a FRONT_BIAS item AC1's are 0 .. 1, as the stock EBB cars'
    // fixed item (step 1, max 100); [bias, bias] would pin it
    let bias = match ac1_range(&s, "FRONT_BIAS", 1.0) {
        None if d.ebb => msg(vec![(1, fv(1.0)), (3, fv(100.0))]),
        r => lim("front_bias", d.front_bias, r),
    };
    li.push(1, mv(msg(vec![
        (1, mv(lim("arbs", arb[0], ab("ARB_FRONT")))),
        (1, mv(lim("arbs", arb[1], ab("ARB_REAR")))),
        (2, mv(lim("steer_ratio", d.steer_ratio, None))),
        (3, mv(msg(vec![
            (1, mv(bias)),
            (2, mv(lim("torque_multiplier", 100.0, ac1_range(&s, "BRAKE_POWER_MULT", 1.0)))),
        ]))),
        (4, mv(msg(vec![
            (1, mv(lim("diff", diff[0], dr("DIFF_POWER", 0.01)))),
            (2, mv(lim("diff", diff[1], dr("DIFF_COAST", 0.01)))),
            (3, mv(lim("preload", diff[2], dr("DIFF_PRELOAD", 1.0)))),
        ]))),
    ])));
    for (k, cn) in corners.iter().enumerate() {
        let a = ax(k);
        let mut sl = msg(vec![
            (1, mv(lim("wheel_rate", d.spring[a], spring_range(&s, &format!("SPRING_RATE_{cn}"))))),
            (2, mv(msg(vec![(1, mv(lim("bump_range", d.bump_up[a], None))), (2, mv(lim("bump_rate", bump_rate(a), None)))]))),
            (3, mv(msg(vec![(1, mv(lim("bump_range", d.bump_dn[a], None))), (2, mv(lim("bump_rate", bump_rate(a), None)))]))),
        ]);
        sl.push(4, mv(msg(vec![(1, fv(1.0))])));
        sl.push(5, mv(msg(vec![(1, fv(1.0))])));
        li.push(2, mv(sl));
    }
    // heave: AC1's SPRING_RATE_HF / HR (an inert axle's k 0 stays fixed)
    for (h, cn) in heave.iter().zip(["HF", "HR"]) {
        let mut sl = msg(vec![
            (1, mv(lim("wheel_rate", h.k, spring_range(&s, &format!("SPRING_RATE_{cn}")).filter(|_| h.k > 0.0)))),
            (2, mv(msg(vec![(1, mv(lim("bump_range", h.up, None))), (2, mv(lim("bump_rate", h.up_force, None)))]))),
            (3, mv(msg(vec![(1, mv(lim("bump_range", h.dn, None))), (2, mv(lim("bump_rate", h.dn_force, None)))]))),
        ]);
        sl.push(4, mv(msg(vec![(1, fv(1.0))])));
        sl.push(5, mv(msg(vec![(1, fv(1.0))])));
        li.push(2, mv(sl));
    }
    for (k, cn) in corners.iter().enumerate() {
        let a = ax(k);
        let dm = dampers[a];
        let r = |key: &str| ac1_range(&s, &format!("{key}_{cn}"), 1.0).filter(|r| r.1 > 100.0);
        li.push(3, mv(msg(vec![
            (1, mv(lim("damper", dm.bump, r("DAMP_BUMP")))),
            (2, mv(lim("damper", dm.fast_bump, r("DAMP_FAST_BUMP")))),
            (3, mv(lim("damper", dm.rebound, r("DAMP_REBOUND")))),
            (4, mv(lim("damper", dm.fast_rebound, r("DAMP_FAST_REBOUND")))),
        ])));
    }
    for (h, cn) in heave.iter().zip(["HF", "HR"]) {
        let r = |key: &str| ac1_range(&s, &format!("{key}_{cn}"), 1.0).filter(|r| r.1 > 100.0 && h.k > 0.0);
        li.push(3, mv(msg(vec![
            (1, mv(lim("damper", h.damp[0], r("DAMP_BUMP")))),
            (2, mv(lim("damper", h.damp[2], r("DAMP_FAST_BUMP")))),
            (3, mv(lim("damper", h.damp[1], r("DAMP_REBOUND")))),
            (4, mv(lim("damper", h.damp[3], r("DAMP_FAST_REBOUND")))),
        ])));
    }
    for (k, cn) in corners.iter().enumerate() {
        let a = ax(k);
        // AC1's STATIC_CAMBER range, moved with the default to the target at rest
        let shift = camber(a) - ac1_camber(a);
        let cam = camber_range(&s, &format!("CAMBER_{cn}")).map(|(lo, hi, st)| (lo + shift, hi + shift, st)).filter(|_| !live[a]);
        let toe_r = toe_range(&s, &format!("TOE_OUT_{cn}"), arm[a], ac1_toe_out(a), toe(a)).filter(|_| !live[a]);
        let caster = match d.caster_z.filter(|_| a == 0) {
            Some(z) => caster_lim(z),
            None => Msg::default(),
        };
        let mut al = msg(vec![
            (1, mv(lim("pressure", pressure[a], ac1_range(&s, &format!("PRESSURE_{cn}"), 1.0)))),
            (2, mv(lim("camber", camber(a), cam))),
            (3, mv(lim("toe", toe(a), toe_r))),
            (4, mv(caster)),
            (5, mv(lim("camber", static_camber(a), None))),
            (6, mv(lim("toe_lin", toe_lin(a), None))),
        ]);
        let n = d.compounds.max(1) as f64 - 1.0;
        al.push(7, mv(lim("compound", d.default_compound as f64, (n > 0.0).then_some((0.0, n, 1.0)))));
        li.push(4, mv(al));
    }
    let mut el = Msg::default();
    el.push(1, mv(lim("tc", d.tc_default as f64, d.has_tc.then_some((0.0, d.tc_levels as f64, 1.0)))));
    el.push(2, mv(lim("tc", 0.0, None)));
    el.push(3, mv(lim("abs", d.abs_default as f64, d.has_abs.then_some((0.0, d.abs_levels.max(1) as f64, 1.0)))));
    el.push(4, mv(lim("engine_map", 0.0, None)));
    el.push(5, mv(msg(vec![(1, fv(1.0)), (3, fv(99.0)), (4, Val::Varint(1))])));
    el.push(6, mv(lim("esc", 0.0, None)));
    let tl = s.with_prefix("TURBO_").next().and_then(|(sec, _)| ac1_range(&s, sec, 1.0))
        .map(|(lo, hi, st)| if hi <= 1.0 { (lo * 100.0, hi * 100.0, st * 100.0) } else { (lo, hi, st) });
    el.push(7, mv(lim("turbo", if d.turbo_adjustable { turbo_default } else { 0.0 }, if d.turbo_adjustable { tl.or(Some((0.0, 100.0, 1.0))) } else { None })));
    if let Some(e) = &d.ers_info {
        el.push(8, mv(lim("ers_map", e.default_map as f64, (e.maps > 1).then_some((0.0, e.maps as f64 - 1.0, 1.0)))));
        el.push(9, mv(lim("ers_recharge", 100.0, None)));
        el.push(10, mv(lim("ers_heat", if e.heat { 1.0 } else { 0.0 }, e.heat.then_some((0.0, 1.0, 1.0)))));
    }
    li.push(5, mv(el));
    let mut aero = Msg::default();
    for k in 0..4 {
        aero.push(1, mv(lim("collar", d.collar[ax(k)] * 1000.0, None)));
    }
    for (a, cns) in [(0usize, ["LF", "RF"]), (1, ["LR", "RR"])] {
        // AC1's ROD_LENGTH setup values are tenths of a millimetre (x 0.0001
        // = the suspensions.ini ROD_LENGTH in metres: ks_porsche_911_gt3_rs
        // 0.045 m in its 300 .. 600, ks_ferrari_488_gt3 0.005 in -100 .. 200);
        // read as metres they gave ranges 10 000 times too wide (a 30 mm
        // span became 300 m, a step 10 m). Stock steps are 1 mm.
        let rod = cns.iter().find_map(|cn| ac1_range(&s, &format!("ROD_LENGTH_{cn}"), ROD_MM));
        let t = d.target_height_mm[a];
        let r = rod.map(|(lo, hi, st)| (t - (hi - lo) / 2.0, t + (hi - lo) / 2.0, st.abs().max(0.5)));
        aero.push(2 + a as u32, mv(lim("target_height", t, r)));
    }
    for (k, w) in wings.iter().enumerate() {
        let m = match w {
            // AC1's range in degrees, as the stock GT3 rear wings (unit "deg")
            Some(w) => {
                let mut m = lim("wing_angle", w.angle, w.range);
                if w.range.is_some() {
                    m.set_str(7, "deg");
                }
                m
            }
            None => Msg::default(),
        };
        aero.push(4 + k as u32, mv(m));
    }
    li.push(6, mv(aero));
    li.push(7, mv(msg(vec![(1, mv(lim("fuel", d.fuel, Some((1.0, d.max_fuel, 1.0)))))])));
    // write over the donor's files (CarData names them)
    for (num, new) in [(19u32, set), (16u32, li)] {
        let Some(p) = c.cd.str(num) else { continue };
        let mut out = new;
        if num == 19 {
            // keep the donor's final state name and version
            if let Some(old) = c.files.find_ci(&p).and_then(|k| c.files.get(&k)).and_then(|b| Msg::parse(b).ok()) {
                for k in [9u32, 10, 11] {
                    if let Some(v) = old.get(k) {
                        out.push(k, v.clone());
                    }
                }
            }
        }
        c.put(&p, out.encode());
    }
    // the AI and wet setups are the stock one
    for num in [190u32, 191] {
        c.cd.remove(num);
    }
    c.note(format!(
        "physics: setup: ride height targets {:.0} / {:.0} mm, collars {:.0} / {:.0} mm; modifiable: {}",
        d.target_height_mm[0], d.target_height_mm[1], d.collar[0] * 1000.0, d.collar[1] * 1000.0,
        s.names().filter(|n| !n.is_empty() && *n != "DISPLAY_METHOD" && *n != "GEARS").collect::<Vec<_>>().join(" ")
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ac1::ini;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn ranges_are_ac1s_own() {
        // wider than any stock car's (camber -6 .. 1.5, wheel rate 400000)
        let r = |item: &str, v: f64, x: (f64, f64, f64)| { let m = lim(item, v, Some(x)); (pbx::rf(&m, 2).unwrap(), pbx::rf(&m, 3).unwrap()) };
        assert_eq!(r("camber", -3.0, (-10.0, 5.0, 0.1)), (-10.0, 5.0));
        assert_eq!(r("wheel_rate", 200000.0, (50000.0, 900000.0, 1000.0)), (50000.0, 900000.0));
        assert_eq!(r("pressure", 26.0, (5.0, 60.0, 1.0)), (5.0, 60.0));
        // what the game counts keeps to its own levels
        assert_eq!(r("tc", 3.0, (0.0, 40.0, 1.0)), (0.0, 12.0));
    }

    #[test]
    fn spring_rate_is_kn_per_m() {
        // ks_ferrari_488_gt3: SPRING_RATE_LF 80 .. 140 step 10, suspensions.ini [FRONT] SPRING_RATE=130000
        let s = ini::parse("[SPRING_RATE_LF]\nMIN=80\nMAX=140\nSTEP=10\n");
        let (lo, hi, st) = spring_range(&s, "SPRING_RATE_LF").unwrap();
        assert_eq!((lo, hi, st), (80000.0, 140000.0, 10000.0));
        assert!((lo..=hi).contains(&130000.0));
        // a range written in N/m stays N/m
        let s = ini::parse("[SPRING_RATE_LF]\nMIN=60000\nMAX=120000\nSTEP=5000\n");
        assert_eq!(spring_range(&s, "SPRING_RATE_LF"), Some((60000.0, 120000.0, 5000.0)));
    }

    #[test]
    fn camber_steps_in_tenths() {
        // ks_ferrari_488_gt3: CAMBER_LF -4 .. -0.5 step 1, STATIC_CAMBER=-3.1
        let s = ini::parse("[CAMBER_LF]\nMIN=-4\nMAX=-0.5\nSTEP=1\n[CAMBER_LR]\nMIN=-3\nMAX=0.5\nSTEP=2\n");
        let (lo, hi, st) = camber_range(&s, "CAMBER_LF").unwrap();
        assert_eq!((lo, hi), (-4.0, -0.5));
        assert!(close(st, 0.1, 1e-12) && (lo..=hi).contains(&-3.1));
        assert!(close(camber_range(&s, "CAMBER_LR").unwrap().2, 0.2, 1e-12));
    }

    #[test]
    fn cold_pressure_below_ideal() {
        // stock slicks ideal 27 -> 24 (992 GT3 Cup setup 26 / 25.5), road 31 -> 28 (mx5_na 28)
        assert_eq!(cold_pressure([Some(27.0), Some(31.0)]), [24.0, 28.0]);
        assert_eq!(cold_pressure([None, Some(0.0)]), [COLD_PSI_DEFAULT; 2]);
    }

    #[test]
    fn rod_length_is_tenths_of_mm() {
        // ks_porsche_911_gt3_rs: ROD_LENGTH_LF 300 .. 600 step 10, [FRONT] ROD_LENGTH=0.045 m
        let s = ini::parse("[ROD_LENGTH_LF]\nMIN=300\nMAX=600\nSTEP=10\n");
        let (lo, hi, st) = ac1_range(&s, "ROD_LENGTH_LF", ROD_MM).unwrap();
        assert!(close(lo, 30.0, 1e-9) && close(hi, 60.0, 1e-9) && close(st, 1.0, 1e-9));
        assert!((lo..=hi).contains(&45.0));
    }

    fn dwb(top: [f64; 3], bot: [f64; 3], steer: [f64; 3]) -> Geometry {
        Geometry::DoubleWishbone([[0.0; 3], [0.0; 3], [0.0; 3], [0.0; 3], top, bot, [0.0; 3], steer])
    }

    #[test]
    fn toe_angle_matches_the_stock_solve() {
        // AC1 ks_mazda_miata hard points; stock ks_mazda_mx5_na's setup
        // pairs toe_out_linear 0.000096 with toe -0.05 (front) and
        // -0.000371 with +0.12 (rear)
        let front = dwb([0.12921, 0.12008, -0.01286], [0.08764, -0.09195, 0.00361], [0.07407, -0.07123, 0.10616]);
        let rear = dwb([0.151872, 0.120070, 0.036855], [0.136869, -0.099061, 0.0], [0.136869, -0.098061, -0.160159]);
        let (af, ar) = (steer_arm(&front).unwrap(), steer_arm(&rear).unwrap());
        assert!(close(af, 0.104, 0.002) && close(ar, -0.160, 0.002), "{af} {ar}");
        assert!(close(toe_deg(0.000096, af), -0.05, 0.01));
        assert!(close(toe_deg(-0.000371, ar), 0.12, 0.02));
        // TOE_OUT_LF -65 .. 60 step 5 (x 0.00001 m), [FRONT] TOE_OUT=-0.00009
        let s = ini::parse("[TOE_OUT_LF]\nMIN=-65\nMAX=60\nSTEP=5\n[TOE_OUT_LR]\nMIN=-90\nMAX=90\nSTEP=5\n");
        let t0 = ac1_toe_deg(-0.00009, af);
        let (lo, hi, st) = toe_range(&s, "TOE_OUT_LF", af, -0.00009, t0).unwrap();
        assert!(close(lo, -0.33, 0.005) && close(hi, 0.36, 0.005) && close(st, 0.03, 1e-9), "{lo} {hi} {st}");
        assert!((lo..=hi).contains(&t0));
        // the arm ahead: AC1 and EVO signs agree
        assert_eq!(ac1_toe_deg(0.0001, af), toe_deg(0.0001, af));
        // ks_mazda_miata's rear TOE_OUT +0.00007 behind the axle is toe-in
        // (+0.025), and its -90 .. 90 range spans -0.30 .. +0.35 around a
        // target of +0.05 at rest
        let tr = ac1_toe_deg(0.00007, ar);
        assert!(close(tr, 0.025, 0.002), "{tr}");
        let (lo, hi, _) = toe_range(&s, "TOE_OUT_LR", ar, 0.00007, 0.05).unwrap();
        assert!(close(lo, -0.30, 0.005) && close(hi, 0.35, 0.005), "{lo} {hi}");
        // no steering points: no arm
        assert_eq!(steer_arm(&Geometry::Unknown), None);
    }
}
