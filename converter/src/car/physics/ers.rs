//! ERS / KERS: AC1 `ers.ini` (or the older `kers.ini`) and its
//! `ctrl_ers_<n>.ini` controllers -> CarData f15 ERSData.
//!
//! ERSData (CarData.proto, embedded in the executable): 2 torqueLut,
//! 3 coastLut, 4 batteryChargeKj, 5 hasButtonOverride, 6 maxKjPerLap,
//! 7 heatChargePerc, 8 heatPowerKw, 9 defaultPowerControllerIndex,
//! 11 powerControllersFront, 12 powerControllersRear (DynamicControllerData),
//! 13 brakeRearCorrection, 14 hasCockpitControls, 15 cockpitControls
//! {1 deliveryProfile, 2 mguHMode, 3 recovery}, 16 hasFrontMotors,
//! 17 frontMotors {1 torqueLut, 3 torqueVectoringBias}, 18 maxChargeKjPerLap,
//! 19 maxPowerKw. Stock users: ks_ferrari_sf_25, ks_ferrari_296_gtb,
//! ks_lamborghini_temerario (front motors), ks_mercedes_amg_g_63.
//!
//! EVO kept AC1's ERS vocabulary, and the SF-25's data is AC1's SF15-T's:
//! its stale field f1 is AC1 [KINETIC] CHARGE_K (0.00018, the SF15-T's), its
//! unused `ers_kinetic_coast.curve` is the SF15-T's kers_torque_coast.lut
//! point for point, maxKjPerLap 4000 = MAX_KJ_PER_LAP, and its battery 4000 kJ
//! = 120 kW (200 N m at 5730 rpm, its torque curve's peak power) x AC1's
//! DISCHARGE_TIME 33.33 s. So:
//! - TORQUE_CURVE -> torqueLut (crank N m by engine rpm, added at the
//!   controller's output, which runs -1..1);
//! - COAST_CURVE -> coastLut x 2: the game recovers coastLut x output x 0.5
//!   (the step at 0x14238da70, as evoview ports it); Kunos point the
//!   SF-25's and 296's coastLut at the torque curve, which the 0.5 brings
//!   to the SF15-T's coast curve (half its torque curve). No COAST_CURVE ->
//!   the torque curve (the stock pattern);
//! - battery = peak power of the torque curve (to the limiter) x
//!   DISCHARGE_TIME, plus the front motors' peak power x their own
//!   DISCHARGE_TIME (one battery in EVO);
//! - MAX_KJ_PER_LAP -> maxKjPerLap; at or above 1e6 kJ (AC1's "no limit":
//!   McLaren P1 1e7, 918 1e13) it is left out, as on the stock road hybrids;
//! - HAS_BUTTON_OVERRIDE, DEFAULT_CONTROLLER, BRAKE_REAR_CORRECTION (same
//!   name in EVO), [FRONT_MOTORS] TORQUE_CURVE (wheel rpm on both sides,
//!   918) / FRONT_TORQUE_VECTORING_BIAS, [COCKPIT_CONTROLS] RECOVERY /
//!   DELIVERY_PROFILE / MGU_H_MODE map one to one; without the section AC1
//!   leaves all three on (ERS::ERS's defaults, read only when the section
//!   is there): the SF15-T has none and the SF-25 carries cockpitControls
//!   {1, 1, 1} with hasCockpitControls 1;
//! - controllers: `ctrl_ers_<n>.ini` -> powerControllersRear,
//!   `ctrl_ers_front_<n>.ini` -> powerControllersFront, stage for stage
//!   (`ctrl.rs`); [HEADER] NAME is the map name. AC1's SLIPRATIO_MAX / AVG
//!   are the driven (rear) wheels' (SlipRatioRearMAX 28 / AVG 26); on a
//!   front motor's controller the front wheels' (27 / 25).
//!
//! OURS:
//! - AC1 recovers kinetic energy from the brakes by itself ([KINETIC]
//!   CHARGE_K x brake torque x speed); the game recovers only through a
//!   negative controller output. Every stock ERS controller ends with the
//!   same harvest pair, so each converted controller of a car with
//!   CHARGE_K > 0 gets it too: Gas Add (-0.2 closed, 0 from 2 % throttle;
//!   SF-25 PSH, 296, Temerario) then Brake Mult (1 to 5 % pedal, 5 at full;
//!   the 296's);
//! - [HEAT] TORQUE_PERC (the share of the kinetic motor's torque the MGU-H
//!   can feed) -> heatPowerKw = TORQUE_PERC % x the kinetic peak power,
//!   heatChargePerc 1 (the SF-25's);
//! - the setup: ers_deployment_map = the default controller, modifiable
//!   over the maps; ers_recharge_lv 100 (the stock road hybrids');
//!   ers_heat_charging 1 with an MGU-H (the SF-25's).
//!
//! The old `kers.ini` ([KERS] TORQUE_CURVE, CHARGE_K, DISCHARGE_TIME,
//! CONTROLLER, HAS_BUTTON_OVERRIDE, MAX_KJ_PER_LAP; ks_ferrari_f138) maps the
//! same way; with no CONTROLLER the deploy is the button alone (a constant 0
//! stage). ATTACH=WHEELS has no EVO equivalent (the motor drives the crank;
//! KersAttachment is in no message) and is noted.

use anyhow::Result;

use super::ctrl::{self, Stage};
use super::pbx::{self, f, i};
use super::Ctx;
use crate::ac1::ini::Ini;
use crate::io::pb::{Msg, Val};

/// What the setup stage needs.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct ErsInfo {
    pub maps: usize,
    pub default_map: usize,
    pub heat: bool,
    pub battery_kj: f64,
    pub peak_kw: f64,
}

/// Peak power (kW) of a torque-by-rpm curve up to `max_rpm`.
pub fn peak_kw(l: &[(f64, f64)], max_rpm: f64) -> f64 {
    let mut best = 0.0f64;
    let top = l.iter().map(|p| p.0).fold(0.0, f64::max).min(max_rpm);
    let mut r = 0.0;
    while r <= top {
        best = best.max(pbx::lerp_lut(l, r) * r * std::f64::consts::TAU / 60.0);
        r += 25.0;
    }
    best / 1000.0
}

fn slip_input(name: &str, front: bool) -> Option<u64> {
    let n = name.trim().to_uppercase().replace(['_', ' '], "");
    match n.as_str() {
        "SLIPRATIOMAX" => Some(if front { 27 } else { 28 }),
        "SLIPRATIOAVG" | "SLIPRATIOAVERAGE" => Some(if front { 25 } else { 26 }),
        _ => None,
    }
}

/// An AC1 ERS controller file -> (name, stages); None when absent.
fn controller(c: &mut Ctx, file: &str, front: bool) -> Option<(String, Vec<Stage>)> {
    let t = c.data_text(file).map(crate::ac1::ini::parse)?;
    let name = t.get("HEADER", "NAME").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| file.trim_end_matches(".ini").to_string());
    let mut out = Vec::new();
    for s in ctrl::sections(&t, "CONTROLLER_") {
        let s = s.as_str();
        let input = t.get(s, "INPUT").unwrap_or("").split_whitespace().next().unwrap_or("").to_string();
        let Some(code) = slip_input(&input, front).or_else(|| ctrl::input_code(&input)) else {
            c.note(format!("physics: ERS controller {file} input {input} has no EVO equivalent; stage dropped"));
            continue;
        };
        let mut lut = t.get(s, "LUT").map(|v| c.lut(v)).unwrap_or_default();
        if code == 17 && lut.is_empty() {
            lut = vec![(0.0, t.num(s, "CONST_VALUE").unwrap_or(0.0))];
        }
        if lut.is_empty() {
            continue;
        }
        out.push(Stage {
            input: code,
            add: !t.get(s, "COMBINATOR").unwrap_or("ADD").trim().eq_ignore_ascii_case("MULT"),
            lut,
            filter: t.num(s, "FILTER").unwrap_or(0.96),
            up: t.num(s, "UP_LIMIT"),
            down: t.num(s, "DOWN_LIMIT"),
        });
    }
    Some((name, out))
}

/// The stock harvest pair (module header).
fn harvest(filter: f64) -> [Stage; 2] {
    [
        Stage { input: 2, add: true, lut: vec![(0.0, -0.2), (0.01, -0.2), (0.02, 0.0), (1.0, 0.0)], filter, up: Some(1.0), down: Some(-1.0) },
        Stage { input: 1, add: false, lut: vec![(0.0, 1.0), (0.05, 1.0), (1.0, 5.0)], filter, up: Some(1.0), down: Some(-1.0) },
    ]
}

struct Src {
    torque: Vec<(f64, f64)>,
    coast: Vec<(f64, f64)>,
    charge_k: f64,
    discharge_s: f64,
    button: bool,
    max_kj_lap: f64,
    default: usize,
    rear_correction: f64,
    heat_perc: f64,
    front: Option<(Vec<(f64, f64)>, f64, f64)>,
    cockpit: [bool; 3],
    rear: Vec<(String, Vec<Stage>)>,
    front_ctrl: Vec<(String, Vec<Stage>)>,
}

fn read(c: &mut Ctx) -> Option<Src> {
    if let Some(t) = c.data_text("ers.ini").map(crate::ac1::ini::parse) {
        let k = "KINETIC";
        let torque = t.get(k, "TORQUE_CURVE").map(|v| c.lut(v)).unwrap_or_default();
        if torque.len() < 2 {
            c.note("physics: ers.ini has no usable [KINETIC] TORQUE_CURVE; no ERS");
            return None;
        }
        let coast = t.get(k, "COAST_CURVE").map(|v| c.lut(v)).unwrap_or_default();
        let front = t.has("FRONT_MOTORS").then(|| {
            let l = t.get("FRONT_MOTORS", "TORQUE_CURVE").map(|v| c.lut(v)).unwrap_or_default();
            (l, t.num("FRONT_MOTORS", "DISCHARGE_TIME").unwrap_or(0.0) / 1000.0, t.num("FRONT_MOTORS", "FRONT_TORQUE_VECTORING_BIAS").unwrap_or(0.0))
        }).filter(|f| f.0.len() >= 2);
        let mut rear = Vec::new();
        let mut front_ctrl = Vec::new();
        for n in 0..32 {
            match controller(c, &format!("ctrl_ers_{n}.ini"), false) {
                Some(x) => rear.push(x),
                None => break,
            }
        }
        for n in 0..32 {
            match controller(c, &format!("ctrl_ers_front_{n}.ini"), true) {
                Some(x) => front_ctrl.push(x),
                None => break,
            }
        }
        let cockpit = cockpit_controls(&t);
        return Some(Src {
            torque,
            coast,
            charge_k: t.num(k, "CHARGE_K").unwrap_or(0.0),
            discharge_s: t.num(k, "DISCHARGE_TIME").unwrap_or(0.0) / 1000.0,
            button: t.num(k, "HAS_BUTTON_OVERRIDE").unwrap_or(0.0) > 0.0,
            max_kj_lap: t.num(k, "MAX_KJ_PER_LAP").unwrap_or(0.0),
            default: t.num(k, "DEFAULT_CONTROLLER").unwrap_or(0.0).max(0.0) as usize,
            rear_correction: t.num(k, "BRAKE_REAR_CORRECTION").unwrap_or(0.0),
            heat_perc: t.num("HEAT", "TORQUE_PERC").unwrap_or(0.0),
            front,
            cockpit,
            rear,
            front_ctrl,
        });
    }
    let t: Ini = c.data_text("kers.ini").map(crate::ac1::ini::parse)?;
    let k = "KERS";
    if !t.has(k) {
        return None;
    }
    let torque = t.get(k, "TORQUE_CURVE").map(|v| c.lut(v)).unwrap_or_default();
    if torque.len() < 2 {
        c.note("physics: kers.ini has no usable TORQUE_CURVE; no KERS");
        return None;
    }
    if t.get(k, "ATTACH").map(|a| a.trim().eq_ignore_ascii_case("WHEELS")).unwrap_or(false) {
        c.note("physics: kers.ini ATTACH=WHEELS: EVO's motor drives the crank; the torque curve is read against engine rpm");
    }
    let file = t.get(k, "CONTROLLER").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let rear = match file.and_then(|f| controller(c, &f, false)) {
        Some(x) => vec![x],
        None => vec![("KERS".to_string(), vec![Stage { input: 17, add: true, lut: vec![(0.0, 0.0)], filter: 0.96, up: Some(1.0), down: Some(-1.0) }])],
    };
    Some(Src {
        torque,
        coast: Vec::new(),
        charge_k: t.num(k, "CHARGE_K").unwrap_or(0.0),
        discharge_s: t.num(k, "DISCHARGE_TIME").unwrap_or(0.0) / 1000.0,
        button: t.num(k, "HAS_BUTTON_OVERRIDE").unwrap_or(1.0) > 0.0,
        max_kj_lap: t.num(k, "MAX_KJ_PER_LAP").unwrap_or(0.0),
        default: 0,
        rear_correction: 0.0,
        heat_perc: 0.0,
        front: None,
        cockpit: [false; 3],
        rear,
        front_ctrl: Vec::new(),
    })
}

/// ers.ini [COCKPIT_CONTROLS] DELIVERY_PROFILE, MGU_H_MODE, RECOVERY (the
/// order of cockpitControls 1..3); all on without the section, as AC1.
fn cockpit_controls(t: &Ini) -> [bool; 3] {
    if !t.has("COCKPIT_CONTROLS") {
        return [true; 3];
    }
    ["DELIVERY_PROFILE", "MGU_H_MODE", "RECOVERY"].map(|k| t.num("COCKPIT_CONTROLS", k).unwrap_or(0.0) != 0.0)
}

pub fn write(c: &mut Ctx) -> Result<()> {
    c.cd.remove(15);
    let Some(mut s) = read(c) else { return Ok(()) };
    if s.rear.is_empty() {
        c.note("physics: ers.ini without ctrl_ers_<n>.ini controllers: deploy by the button alone");
        s.rear.push(("ERS".to_string(), vec![Stage { input: 17, add: true, lut: vec![(0.0, 0.0)], filter: 0.96, up: Some(1.0), down: Some(-1.0) }]));
    }
    let dir = format!("{}\\data\\ers", c.base);
    let p_torque = format!("{dir}\\ers_torque.curve");
    let p_coast = format!("{dir}\\ers_coast.curve");
    let coast: Vec<(f64, f64)> = if s.coast.len() >= 2 { s.coast.iter().map(|p| (p.0, p.1.abs() * 2.0)).collect() } else { s.torque.clone() };
    let kin_kw = peak_kw(&s.torque, c.d.limiter);
    let front_kw = s.front.as_ref().map(|f| peak_kw(&f.0, f64::MAX)).unwrap_or(0.0);
    // a torque curve that never drives is no hybrid: nohesituned's
    // porsche_cayman_718_gt4_rs brakes the crank with it (6500 | 0,
    // 7000 | -7520, 7200 | 0: a rev limiter); it would be an ERS of 0 kW
    // and a 0 kJ battery
    if kin_kw <= 0.0 && front_kw <= 0.0 {
        c.note("physics: the ERS torque curve never drives (no positive torque) - no ERS");
        return Ok(());
    }
    let mut battery = kin_kw * s.discharge_s + s.front.as_ref().map(|f| front_kw * f.1).unwrap_or(0.0);
    if battery <= 0.0 {
        // no DISCHARGE_TIME: one lap's deploy allowance, else 33 s of the peak (the SF15-T's)
        battery = if s.max_kj_lap > 0.0 && s.max_kj_lap < 1e6 { s.max_kj_lap } else { kin_kw * 33.33 };
        c.note(format!("physics: ERS without DISCHARGE_TIME: battery {battery:.0} kJ"));
    }
    let mut files: Vec<(String, Vec<u8>)> = vec![(p_torque.clone(), pbx::curve(&s.torque)), (p_coast.clone(), pbx::curve(&coast))];
    let mut e = Msg::default();
    e.set_str(2, &p_torque);
    e.set_str(3, &p_coast);
    f(&mut e, 4, battery);
    pbx::b(&mut e, 5, s.button);
    if s.max_kj_lap > 0.0 && s.max_kj_lap < 1e6 {
        f(&mut e, 6, s.max_kj_lap);
    }
    if s.heat_perc > 0.0 {
        f(&mut e, 7, 1.0);
        f(&mut e, 8, s.heat_perc / 100.0 * kin_kw);
    }
    let maps = s.rear.len();
    let default = s.default.min(maps - 1);
    if default > 0 {
        i(&mut e, 9, default as i64);
    }
    let charge = s.charge_k > 0.0;
    let add_ctrls = |e: &mut Msg, num: u32, list: &[(String, Vec<Stage>)], tag: &str, files: &mut Vec<(String, Vec<u8>)>| {
        for (n, (name, stages)) in list.iter().enumerate() {
            let mut st = stages.clone();
            if charge && num == 12 {
                st.extend(harvest(stages.first().map(|x| x.filter).unwrap_or(0.96)));
            }
            let (m, fl) = ctrl::message(&st, &format!("{dir}\\ers_{tag}{n}_"));
            let mut dc = Msg::default();
            dc.set_str(1, name);
            dc.fields.extend(m.fields);
            e.push(num, Val::Msg(dc));
            files.extend(fl);
        }
    };
    add_ctrls(&mut e, 11, &s.front_ctrl, "front", &mut files);
    add_ctrls(&mut e, 12, &s.rear, "rear", &mut files);
    pbx::fo(&mut e, 13, (s.rear_correction > 0.0).then_some(s.rear_correction));
    let mut cock = Msg::default();
    for (k, on) in s.cockpit.iter().enumerate() {
        pbx::b(&mut cock, k as u32 + 1, *on);
    }
    pbx::b(&mut e, 14, s.cockpit.iter().any(|x| *x));
    e.push(15, Val::Msg(cock));
    let mut fm = Msg::default();
    if let Some((l, _, bias)) = &s.front {
        let p = format!("{dir}\\ers_front_torque.curve");
        files.push((p.clone(), pbx::curve(l)));
        fm.set_str(1, &p);
        pbx::fo(&mut fm, 3, (*bias != 0.0).then_some(*bias));
        i(&mut e, 16, 1);
        if s.front_ctrl.is_empty() {
            c.note("physics: ERS front motors without ctrl_ers_front_<n>.ini: the front motors stay idle");
        }
    }
    e.push(17, Val::Msg(fm));
    e.fields.sort_by_key(|x| x.num);
    c.cd.set(15, Val::Msg(e));
    for (p, b) in files {
        c.put(&p, b);
    }
    let heat = s.heat_perc > 0.0;
    c.d.ers = s.torque.clone();
    c.d.ers_front = s.front.as_ref().map(|f| f.0.clone()).unwrap_or_default();
    c.d.ers_info = Some(ErsInfo { maps, default_map: default, heat, battery_kj: battery, peak_kw: kin_kw });
    c.note(format!(
        "physics: ERS {kin_kw:.0} kW peak ({:.0} N m), battery {battery:.0} kJ, {maps} map(s) (default {default}){}{}{}",
        s.torque.iter().map(|p| p.1).fold(0.0, f64::max),
        if s.front.is_some() { format!(", front motors {front_kw:.0} kW / {} map(s)", s.front_ctrl.len()) } else { String::new() },
        if heat { format!(", MGU-H {:.0} kW", s.heat_perc / 100.0 * kin_kw) } else { String::new() },
        if charge { ", brake harvest stages added" } else { "" },
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn cockpit_controls_follow_ac1() {
        use crate::ac1::ini::parse;
        // ks_ferrari_sf15t: no [COCKPIT_CONTROLS] -> AC1 allows all three
        // (stock SF-25, its data: cockpitControls 1 / 1 / 1)
        let sf15t = parse("[KINETIC]\nCHARGE_K=0.00018\nDISCHARGE_TIME=33330\n[HEAT]\nCHARGE_K=0.002\nTORQUE_PERC=25\n");
        assert_eq!(super::cockpit_controls(&sf15t), [true; 3]);
        // ks_porsche_919_hybrid_2016: RECOVERY=0 DELIVERY_PROFILE=1 MGU_H_MODE=0
        let p919 = parse("[KINETIC]\nCHARGE_K=0.00019\n[COCKPIT_CONTROLS]\nRECOVERY=0\nDELIVERY_PROFILE=1\nMGU_H_MODE=0\n");
        assert_eq!(super::cockpit_controls(&p919), [true, false, false]);
    }

    #[test]
    fn peak_power_of_a_flat_curve() {
        // 200 N m up to 5730 rpm: 120 kW (the SF-25's MGU-K)
        let l = vec![(0.0, 200.0), (5730.0, 200.0), (5731.0, 0.0)];
        let p = super::peak_kw(&l, 15000.0);
        assert!((p - 120.0).abs() < 0.5, "{p}");
        // the limiter caps the search
        assert!(super::peak_kw(&l, 3000.0) < 63.0);
    }
}
