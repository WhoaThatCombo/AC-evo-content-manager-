//! Aero: AC1 aero.ini wings and fins -> EVO WingData (CarData f12.f3 /
//! f12.f4 and one `.wing` file per wing).
//!
//! Same vocabulary on both sides (ks_mazda_mx5_na against ks_mazda_miata):
//! NAME, CHORD, SPAN, POSITION (from the CoG), LUT_AOA_CL / LUT_AOA_CD (AoA
//! degrees -> coefficient, positive CL = downforce), CL_GAIN / CD_GAIN,
//! ANGLE; the four damage values per coefficient are ZONE_FRONT / REAR /
//! LEFT / RIGHT. Ground-height LUTs (LUT_GH_*) become `lutGH_*_mult`.
//! AC1 wing controllers ([DYNAMIC_CONTROLLER_n]) become the wing's
//! `wing_controllers` (WingData f17, `controllers()` below). The setup's
//! wing angles set the wings named FRONT / REAR (`setup_wings()` below; the
//! setup stage writes them).
//!
//! DRS: AC1 drs.ini -> CarData f14 DRSData, the same vocabulary as AC1
//! (`drs()` below).
//!
//! Force scale (checked 2026-12-19): the game's wing is AC1's, so the values
//! carry one to one. Per wing, in body axes at POSITION, with v the air speed
//! there: aoa = atan(v.y / v.z) (fins: atan(v.x / v.z)); drag = 0.5 rho |v|^2
//! x chord x span x LUT_AOA_CD(angle_mult x ANGLE + aoa) x CD_GAIN x GH_CD(h)
//! along -v; lift = 0.5 rho (v.y^2 + v.z^2) x chord x span x
//! LUT_AOA_CL(same) x CL_GAIN x GH_CL(h) x clamp01(1 + YAW_CL_GAIN sin|yaw|)
//! square to v; rho = 1.2922 - 0.0041 T(C) (AC1 Engine::getAirDensity; the
//! game subtracts 0.0001333 x altitude), thinned by a wake the same way. AC1:
//! Wing::step / addDrag / addLift (acs 1.16.4 0x1402b2420 / 0x1402b2730);
//! the game (20260907): FUN_1423c1f10 (aoa, yaw), FUN_1423c14e0 (drag),
//! FUN_1423c1890 (lift), FUN_14229d2d0 (rho). Only in the game: drag adds
//! WingData f20 drag_per_cool_transfer x the cooling term (never written
//! here), and no force below 1 m/s forward air speed. The stock twins differ
//! by Kunos's own re-tunes, not by a scale (mx5 BODY CD_GAIN 1.4 -> 1.0,
//! F2004 BODY 1.0 -> 0.45 and wings 1.0 / 0.88 -> 1.1, Countach body
//! redrawn, 935 moved to body maps; Supra / AE86 kept): `examples/dev/aerotwins.rs`.

use anyhow::Result;

use super::pbx::{self, f};
use super::{ac1_v3, Ctx};
use crate::ac1::ini::Ini;
use crate::io::pb::{Msg, Val};

/// The largest believable total drag area (m2): road cars 0.5 .. 1,
/// prototypes 1 .. 3.
const MAX_CDA: f64 = 20.0;

/// The gains (CL, CD) a car's own CSP script gives wing `n` while it drives
/// (`ac.setWingGain(n, cl, cd)` with plain numbers).
fn script_gain<'a>(scripts: impl Iterator<Item = &'a str>, n: usize) -> Option<(f64, f64)> {
    for s in scripts {
        for call in s.split("setWingGain").skip(1) {
            let Some(args) = call.trim_start().strip_prefix('(').and_then(|r| r.split(')').next()) else { continue };
            let v: Vec<f64> = args.split(',').map_while(|x| x.trim().parse().ok()).collect();
            if let [w, cl, cd] = v[..] {
                if w == n as f64 && cl.abs() <= 10.0 && (0.0..=10.0).contains(&cd) {
                    return Some((cl, cd));
                }
            }
        }
    }
    None
}

/// The nohesi_* cars stand still by a wing: WING_0 has CL_GAIN / CD_GAIN 750
/// (CD.A ~500 m2, top speed ~30 km/h), and their script gives it the gains
/// they drive with. EVO does not run it, so the wing gets them here. Of the
/// 78: 54 set 1 and 1, 21 1.429, one 1.1; two set the drag to 0 and would
/// have next to no air resistance, their curve as it is (gain 1) is a car's
/// (0.6 .. 0.7 m2).
fn free_wings(a: &mut Ini, scripts: &[String]) -> Vec<String> {
    let mut notes = Vec::new();
    for (sec, n) in a.with_prefix("WING_").filter_map(|(s, _)| Some((s.to_string(), s[5..].parse::<usize>().ok()?))).collect::<Vec<_>>() {
        let area = a.num(&sec, "CHORD").unwrap_or(1.0) * a.num(&sec, "SPAN").unwrap_or(1.0);
        let gain = a.num(&sec, "CD_GAIN").unwrap_or(0.0);
        // (no wing of a car that drives: 100 times its own area)
        if gain * area.abs() < 100.0 {
            continue;
        }
        if let Some((cl, cd)) = script_gain(scripts.iter().map(|s| s.as_str()), n) {
            let cd = if cd > 0.0 { cd } else { 1.0 };
            a.put(&sec, &[("CL_GAIN", cl.to_string()), ("CD_GAIN", cd.to_string())]);
            notes.push(format!("physics: aero.ini [{sec}] CD_GAIN {gain} holds the car until its script sets the gains; it has those now: CL {cl}, CD {cd}"));
        }
    }
    notes
}

pub fn write(c: &mut Ctx) -> Result<()> {
    let mut a = c.ini("aero.ini").clone();
    let scripts: Vec<String> = c.car.data.iter().filter(|(k, _)| k.starts_with("script") && k.ends_with(".lua")).map(|(_, v)| v.to_string()).collect();
    for s in free_wings(&mut a, &scripts) {
        c.note(s);
    }
    let tmpl = c.cd.sub(12).and_then(|x| x.subs(3).into_iter().next()).unwrap_or_default();
    let mut wings: Vec<(Msg, bool)> = Vec::new();
    // the horizontal wings in f12.f3 order: (section, NAME, ANGLE)
    let mut wing_secs: Vec<(String, String, f64)> = Vec::new();
    let mut curves: Vec<(String, Vec<u8>)> = Vec::new();
    let mut ctl_notes: Vec<String> = Vec::new();
    let mut ctl_n = 0;
    let (mut cl_area, mut cd_area) = (0.0, 0.0);
    let mut n = 0;
    // the setup's wing angles set every wing named FRONT / REAR
    let (_, renamed, setup_notes) = setup_wings(&a, c.ini("setup.ini"));
    let name_of = |sec: &str| renamed.iter().find(|r| r.0 == sec).map(|r| r.1.clone()).unwrap_or_else(|| a.get(sec, "NAME").unwrap_or(sec).to_string());
    for (prefix, vertical) in [("WING_", false), ("FIN_", true)] {
        for (sec, _) in a.with_prefix(prefix).map(|(s, m)| (s.to_string(), m.clone())).collect::<Vec<_>>() {
            let mut w = tmpl.clone();
            for k in [1u32, 2, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19] {
                w.remove(k);
            }
            pbx::b(&mut w, 1, vertical);
            w.set_str(2, &name_of(&sec));
            let chord = a.num(&sec, "CHORD").unwrap_or(1.0);
            let span = a.num(&sec, "SPAN").unwrap_or(1.0);
            f(&mut w, 3, chord);
            f(&mut w, 4, span);
            w.set(6, pbx::v3(ac1_v3(&a, &sec, "POSITION").unwrap_or([0.0; 3])));
            let angle = a.num(&sec, "ANGLE").unwrap_or(0.0);
            let cl_gain = a.num(&sec, "CL_GAIN").unwrap_or(0.0);
            let cd_gain = a.num(&sec, "CD_GAIN").unwrap_or(0.0);
            let mut cl_at = 0.0;
            let mut cd_at = 0.0;
            for (key, field, lo) in [("LUT_AOA_CL", 7u32, "aoa_cl"), ("LUT_AOA_CD", 8, "aoa_cd"), ("LUT_GH_CL", 9, "gh_cl"), ("LUT_GH_CD", 10, "gh_cd")] {
                let mut l = a.get(&sec, key).filter(|v| !v.trim().is_empty()).map(|v| c.lut(v)).unwrap_or_default();
                if l.is_empty() {
                    if field > 8 {
                        continue;
                    }
                    // the angle curves are not optional: the game loads both
                    // by path and closes on an empty one (a lift-only wing,
                    // nohesi_realistic_bmw_f90_m5cs_vlct WING_3; all 246
                    // stock wings have both). AC1 takes a missing one as 0
                    l = vec![(-90.0, 0.0), (90.0, 0.0)];
                }
                if field == 7 {
                    cl_at = pbx::lerp_lut(&l, angle);
                }
                if field == 8 {
                    cd_at = pbx::lerp_lut(&l, angle);
                }
                let p = format!("{}\\data\\wing_{n}_{lo}.curve", c.base);
                w.set_str(field, &p);
                curves.push((p, pbx::curve(&l)));
            }
            if cl_gain != 0.0 {
                f(&mut w, 12, cl_gain);
            }
            if cd_gain != 0.0 {
                f(&mut w, 11, cd_gain);
            }
            if angle != 0.0 {
                f(&mut w, 13, angle);
            }
            // both games use it on the horizontal wings only (the stock
            // F2004's FRONT -0.15 is AC1's); AC1 reads it from VERSION 3 on
            if let Some(y) = a.num(&sec, "YAW_CL_GAIN").filter(|y| *y != 0.0 && a.num("HEADER", "VERSION").unwrap_or(0.0) >= 3.0) {
                f(&mut w, 14, y);
            }
            // not AC1's: car::script's wings are the game's fans (f18
            // has_fan, f19 fan_speed m/s; no stock car has one). Their lift
            // goes with the fan's speed, not the car's, and they stop while
            // the car travels backwards, where a wing's lift turns round
            // (20261209 FUN_14266b6f0 / FUN_14266b0a0)
            if let Some(v) = a.num(&sec, "FAN_SPEED") {
                pbx::b(&mut w, 18, true);
                f(&mut w, 19, v);
            }
            for (field, kind) in [(15u32, "CD"), (16, "CL")] {
                for z in ["FRONT", "REAR", "LEFT", "RIGHT"] {
                    w.push(field, Val::F32((a.num(&sec, &format!("ZONE_{z}_{kind}")).unwrap_or(0.0) as f32).to_le_bytes()));
                }
            }
            if !vertical {
                cl_area += cl_at * cl_gain * chord * span;
                cd_area += cd_at * cd_gain * chord * span;
                let base = c.base.clone();
                let (ctl, files) = controllers(&a, &sec, &mut |v| c.lut(v), &|k| format!("{base}\\data\\wing_controller_{k}.curve"), &mut ctl_notes);
                ctl_n += ctl.len();
                for m in ctl {
                    w.push(17, Val::Msg(m));
                }
                curves.extend(files);
            }
            w.fields.sort_by_key(|x| x.num);
            if !vertical {
                wing_secs.push((sec.clone(), name_of(&sec), angle));
            }
            wings.push((w, vertical));
            n += 1;
        }
    }
    // controllers on a wing that is not there (WING=n without [WING_n])
    for (s, kv) in a.with_prefix("DYNAMIC_CONTROLLER_") {
        let wing = kv.get("WING").and_then(|v| crate::ac1::ini::num_of(v)).map(|v| v as i64);
        if !wing.map_or(false, |n| a.has(&format!("WING_{n}"))) {
            ctl_notes.push(format!("physics: aero.ini [{s}] WING={} names no wing - left out", kv.get("WING").map_or("(none)", |v| v.as_str())));
        }
    }
    if ctl_n > 0 {
        c.note(format!("physics: {ctl_n} AC1 wing controller(s) -> WingData wing_controllers (active aero)"));
    }
    for s in ctl_notes.into_iter().chain(setup_notes) {
        c.note(s);
    }
    if wings.iter().all(|w| w.1) {
        c.note("physics: aero.ini has no wings; the car has no drag (top speed unlimited by aero)");
    }
    c.d.cl_area = cl_area;
    c.d.cd_area = cd_area;
    for (p, b) in curves {
        c.put(&p, b);
    }
    let base = c.base.clone();
    let id = c.id.clone();
    let ae = pbx::at(&mut c.cd, &[12])?;
    ae.remove(3);
    ae.remove(4);
    ae.remove(5);
    let k = wings.iter().filter(|w| !w.1).count();
    list_wings(ae, wings, &format!("{base}\\data\\{id}"));
    c.note(format!("physics: aero {k} wings, CL.A {cl_area:+.3} m2, CD.A {cd_area:.3} m2"));
    // DRS: never keep the donor's
    c.cd.remove(14);
    let mut notes = Vec::new();
    if let Some(m) = drs(c.ini("drs.ini"), &wing_secs, &mut notes) {
        let at = c.cd.fields.iter().position(|x| x.num > 14).unwrap_or(c.cd.fields.len());
        c.cd.fields.insert(at, crate::io::pb::Field { num: 14, val: Val::Msg(m) });
    }
    for s in notes {
        c.note(s);
    }
    // a drag area no car has (road cars 0.5 .. 1, prototypes 1 .. 3): the 78
    // nohesi_* cars ship WING_0 at CL_GAIN / CD_GAIN 750 (CD.A ~500 m2, top
    // speed ~30 km/h) and set the gains at run time from their CSP script
    // (ac.setWingGain), which EVO does not run
    if cd_area > MAX_CDA {
        let script = c.car.data.iter().any(|(k, v)| k.starts_with("script") && k.ends_with(".lua") && v.contains("setWingGain"));
        c.note(format!("physics: UNDRIVABLE - aero.ini drag CD.A {cd_area:.0} m2 - the car will not pass ~30 km/h{}",
            if script { "; its CSP script changes the wing gains while driving (ac.setWingGain), which EVO cannot run" } else { "" }));
    }
    Ok(())
}

/// The wings one axle's setup angle sets (`.carsetup` AeroSettings f4
/// front_wing_angle / f5 rear_wing_angle).
#[derive(Clone, Debug, PartialEq)]
pub struct SetupWing {
    /// the aero.ini sections (`WING_n` / `FIN_n`) named FRONT / REAR in
    /// CarData, so the setup angle sets theirs
    pub secs: Vec<String>,
    /// the setup's angle (degrees): the first section's aero.ini ANGLE
    pub angle: f64,
    /// AC1 setup.ini [WING_n] (MIN, MAX, STEP) when the driver may adjust it,
    /// widened to cover `angle` (the game's limits, `limits()`)
    pub range: Option<(f64, f64, f64)>,
}

impl SetupWing {
    /// The clicks of an adjustable wing, as the game counts them: angle of
    /// click i = min + i x step (exe FUN_141141bf0: the setup value's click
    /// index is the i whose angle EQUALS it; none = click 0).
    pub fn clicks(&self) -> Vec<f64> {
        let Some((lo, hi, st)) = self.range else { return Vec::new() };
        let n = (((hi - lo) / st) + 1e-6).floor().clamp(0.0, 999.0) as usize;
        (0..=n).map(|i| (i as f32 * st as f32 + lo as f32) as f64).collect()
    }
}

/// Which converted wings the setup's wing angles drive. The game (exe
/// 2026-12-09, applySetup at 0x142475a16) sets the angle (base and current,
/// wing +0x2ac / +0x2b0) of EVERY wing named exactly `FRONT` to
/// front_wing_angle and of every wing named exactly `REAR` to
/// rear_wing_angle, on each setup load, whatever CarData says: the value
/// REPLACES the angle, in degrees, and an unset one is 0. Stock agrees: the
/// F2004 keeps AC1's FRONT 14 and sets REAR to 0 in CarData, its setup has 14 /
/// 22; GT3s carry two wings both named REAR at 0, set by the setup. AC1's
/// setup [WING_n] also sets wing n's angle in degrees (the F2004's 0..30
/// FRONT around ANGLE 14).
///
/// So: AC1 setup.ini [WING_n] (MIN < MAX, no CSP EXT_CONTROLLER) whose
/// aero.ini wing sits ahead of the CoG (POSITION z >= 0) drives the front
/// angle, else the rear; the first per axle (setup.ini order) drives, a later
/// one with the same range and ANGLE follows it (the SF70H's FRONT Left /
/// Right, as the stock SF-25's two FRONT wings), any other stays fixed. An
/// axle without an adjustable wing keeps the first wing already named FRONT
/// / REAR at its ANGLE (fixed). The driving wings are named FRONT / REAR; any
/// other wing or fin with that exact name is renamed `<NAME> (<section>)`,
/// so the setup never sets an angle AC1 did not. Returns [front, rear], the
/// CarData name per renamed section, and notes.
pub fn setup_wings(a: &Ini, s: &Ini) -> ([Option<SetupWing>; 2], Vec<(String, String)>, Vec<String>) {
    const AXLE: [&str; 2] = ["FRONT", "REAR"];
    let mut out: [Option<SetupWing>; 2] = [None, None];
    let mut notes = Vec::new();
    let angle = |sec: &str| a.num(sec, "ANGLE").unwrap_or(0.0);
    for sec in s.names().filter(|n| n.strip_prefix("WING_").map_or(false, |k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()))) {
        if s.get(sec, "EXT_CONTROLLER").is_some() {
            notes.push(format!("physics: setup.ini [{sec}] drives a CSP controller (EXT_CONTROLLER) - not a wing angle, left out"));
            continue;
        }
        let (Some(lo), Some(hi)) = (s.num(sec, "MIN"), s.num(sec, "MAX")) else { continue };
        if hi <= lo {
            continue;
        }
        if !a.has(sec) {
            notes.push(format!("physics: setup.ini [{sec}] names no aero.ini wing - left out"));
            continue;
        }
        let step = s.num(sec, "STEP").filter(|v| *v > 0.0).unwrap_or(1.0);
        let z = a.nums(sec, "POSITION").get(2).copied().unwrap_or(0.0);
        let k = if z >= 0.0 { 0 } else { 1 };
        let ang = angle(sec);
        match &mut out[k] {
            None => {
                if ang < lo || ang > hi {
                    notes.push(format!("physics: setup.ini [{sec}] range {lo} .. {hi} does not hold aero.ini ANGLE {ang}; the setup range is widened to it"));
                }
                out[k] = Some(SetupWing { secs: vec![sec.to_string()], angle: ang, range: Some((lo.min(ang), hi.max(ang), step)) });
            }
            Some(w) => {
                let r = w.range.unwrap_or_default();
                if ang == w.angle && (lo.min(ang), hi.max(ang), step) == r {
                    w.secs.push(sec.to_string());
                } else {
                    notes.push(format!("physics: setup.ini [{sec}] is a second {} wing setting (EVO has one per axle) - {} {} stays fixed at {ang} deg, {} drives",
                        AXLE[k].to_lowercase(), sec, a.get(sec, "NAME").unwrap_or(""), w.secs[0]));
                }
            }
        }
    }
    let secs: Vec<&str> = a.names().filter(|n| n.starts_with("WING_") || n.starts_with("FIN_")).collect();
    for k in 0..2 {
        if out[k].is_none() {
            // the first horizontal wing named exactly FRONT / REAR (and not
            // the other axle's adjustable one), fixed
            let other: Vec<String> = out[1 - k].as_ref().map(|w| w.secs.clone()).unwrap_or_default();
            let free = |n: &&&str| a.get(n, "NAME") == Some(AXLE[k]) && !other.iter().any(|o| o == **n);
            if let Some(first) = secs.iter().filter(free).find(|n| n.starts_with("WING_")) {
                let ang = angle(first);
                let follow: Vec<String> = secs.iter().filter(free).filter(|n| angle(n) == ang).map(|n| n.to_string()).collect();
                out[k] = Some(SetupWing { secs: follow, angle: ang, range: None });
            }
        }
    }
    let mut names = Vec::new();
    for n in &secs {
        let name = a.get(n, "NAME").unwrap_or(*n);
        let mine = (0..2).find(|&k| out[k].as_ref().map_or(false, |w| w.secs.iter().any(|x| x == n)));
        match mine {
            Some(k) if name != AXLE[k] => names.push((n.to_string(), AXLE[k].to_string())),
            Some(_) => {}
            None if AXLE.contains(&name) => {
                let new = format!("{name} ({n})");
                notes.push(format!("physics: aero.ini [{n}] {name} renamed {new}: the game sets every wing named {name} to the setup's {} wing angle", name.to_lowercase()));
                names.push((n.to_string(), new));
            }
            None => {}
        }
    }
    for (k, w) in out.iter().enumerate() {
        if let Some(w) = w {
            let how = match w.range {
                Some((lo, hi, st)) => format!("adjustable {lo} .. {hi} step {st}"),
                None => "fixed".into(),
            };
            notes.push(format!("physics: setup {}_wing_angle {} deg ({how}) sets {}", AXLE[k].to_lowercase(), w.angle, w.secs.join(" ")));
        }
    }
    (out, names, notes)
}

/// AC1 aero.ini [DYNAMIC_CONTROLLER_n] (INPUT) -> WingControllerData.Input
/// (CarData.proto). None: EVO has no such input, or none that works:
/// SUS_TRAVEL_LR / _RR (7, 8) are in the schema, but the game reads them off
/// a suspension that is not there and closes on the first physics step
/// (ks_porsche_908_lh in the game, RVA 0x27A50B5; no stock car uses them).
fn ctl_input(v: &str) -> Option<i64> {
    Some(match v.trim().to_uppercase().as_str() {
        "BRAKE" => 1,
        "GAS" => 2,
        "LATG" => 3,
        "LONG" | "LONGG" | "LONG_G" | "LONGITUDINAL_G" => 4,
        "STEER" => 5,
        "SPEED_KMH" | "SPEED" => 6,
        _ => return None,
    })
}

/// AC1 aero.ini [DYNAMIC_CONTROLLER_n] of wing `sec` ([WING_k]: the ones
/// with WING=k), in file order -> WingData f17 `wing_controllers`
/// (CarData.proto WingControllerData): {1 combinator_mode (1 Add, 2 Mult),
/// 2 input (1 Brake, 2 Gas, 3 LatG, 4 LonG, 5 Steer, 6 Speed, 7 SusTravelLR,
/// 8 SusTravelRR), 3 filter, 4 up_limit, 5 down_limit, 6 lut (a `.curve`
/// path)} - AC1's COMBINATOR, INPUT, FILTER, UP_LIMIT, DOWN_LIMIT and LUT
/// one to one. Stock cars are AC1 ports with the same values: the
/// ks_toyota_supra_mkiv FRONT {1 Add, 6 Speed, 0.9986, 10, speed curve}
/// and the ks_ferrari_f2004 diffusers (Speed Add then Gas Mult on one wing,
/// in AC1's file order; Steer Mult on DIFFUSER_F) carry AC1's numbers and
/// LUT points unchanged, so the game combines them as AC1 does (ANGLE, then
/// each controller adds or multiplies its LUT(input), limited to DOWN_LIMIT
/// .. UP_LIMIT, smoothed by FILTER). Stock leaves zero values out
/// (down_limit is never written), and so does this.
///
/// AC1 inputs EVO has no counterpart for (RPM, CSP's HEADLIGHTS /
/// LIGHT_EXTRA_*) and controllers without a LUT are left out with a note.
/// `lut` resolves a LUT value (file or inline), `path` gives the curve path
/// for a controller section's number. Returns the messages and the curves.
pub fn controllers(a: &Ini, sec: &str, lut: &mut dyn FnMut(&str) -> Vec<(f64, f64)>, path: &dyn Fn(&str) -> String,
    notes: &mut Vec<String>) -> (Vec<Msg>, Vec<(String, Vec<u8>)>) {
    let (mut out, mut files) = (Vec::new(), Vec::new());
    let Some(k) = sec.strip_prefix("WING_").and_then(|s| s.parse::<i64>().ok()) else { return (out, files) };
    for (cs, kv) in a.with_prefix("DYNAMIC_CONTROLLER_") {
        let num = |key: &str| kv.get(key).and_then(|v| crate::ac1::ini::num_of(v));
        if num("WING").map(|v| v as i64) != Some(k) {
            continue;
        }
        let input = kv.get("INPUT").map(|s| s.trim()).unwrap_or("");
        let Some(inp) = ctl_input(input) else {
            notes.push(format!("physics: aero.ini [{cs}] on {sec}: INPUT={input} has no EVO counterpart - controller left out"));
            continue;
        };
        let l = kv.get("LUT").map(|v| lut(v)).unwrap_or_default();
        if l.is_empty() {
            notes.push(format!("physics: aero.ini [{cs}] on {sec}: LUT {} not found or empty - controller left out", kv.get("LUT").map_or("(none)", |v| v.as_str())));
            continue;
        }
        let mult = kv.get("COMBINATOR").map_or(false, |v| v.trim().eq_ignore_ascii_case("MULT"));
        let mut m = Msg::default();
        pbx::i(&mut m, 1, if mult { 2 } else { 1 });
        pbx::i(&mut m, 2, inp);
        for (field, key) in [(3u32, "FILTER"), (4, "UP_LIMIT"), (5, "DOWN_LIMIT")] {
            if let Some(v) = num(key).filter(|v| *v != 0.0) {
                f(&mut m, field, v);
            }
        }
        let p = path(cs.trim_start_matches("DYNAMIC_CONTROLLER_"));
        m.set_str(6, &p);
        files.push((p, pbx::curve(&l)));
        out.push(m);
    }
    (out, files)
}

/// AC1 drs.ini -> CarData f14 DRSData (CarData.proto): {1 ignore_zones,
/// 2 limit_g, 3 wing_connections (repeated) {1 mode (0 UseEffect,
/// 1 UseAngle), 2 effect, 3 angle, 4 connected_wing}} - AC1's
/// [DRS_ZONES] IGNORE_ZONES, [DEACTIVATION] LIMIT_G and one connection per
/// [WING_n] (MODE=ANGLE: the wing at ANGLE while DRS is open; else EFFECT:
/// its angle x EFFECT).
///
/// `connected_wing` counts the f12.f3 wings from 1: the game's DRS loader
/// takes wing `connected_wing - 1` and silently skips one out of range
/// (client 2026-12-09, FUN_14268c280 "LOADING DRS"). Stock agrees: the
/// SF-25 connects 7 = its seventh wing `DRS` (EFFECT 0: flat when open), the
/// 992 GT3 RS 5 = `DRS` (34 -> -5 deg) and 2 = `DRF` (35 -> -6.8 deg), with
/// ignore_zones set. `wings` = the converted f12.f3 wings in order
/// (section, NAME, ANGLE). None when drs.ini names no converted wing.
pub fn drs(d: &Ini, wings: &[(String, String, f64)], notes: &mut Vec<String>) -> Option<Msg> {
    let mut m = Msg::default();
    for sec in d.names().filter(|s| s.starts_with("WING_")) {
        let Some(k) = wings.iter().position(|w| w.0 == sec) else {
            notes.push(format!("physics: drs.ini [{sec}] names no aero.ini wing - ignored"));
            continue;
        };
        let (_, name, closed) = &wings[k];
        let by_angle = d.get(sec, "MODE").map_or(false, |v| v.trim().eq_ignore_ascii_case("ANGLE"));
        let mut w = Msg::default();
        let open = if by_angle {
            let a = d.num(sec, "ANGLE").unwrap_or(0.0);
            pbx::i(&mut w, 1, 1);
            if a != 0.0 {
                f(&mut w, 3, a);
            }
            a
        } else {
            let e = d.num(sec, "EFFECT").unwrap_or(0.0);
            if e != 0.0 {
                f(&mut w, 2, e);
            }
            closed * e + 0.0
        };
        pbx::i(&mut w, 4, k as i64 + 1);
        m.push(3, Val::Msg(w));
        notes.push(format!("physics: DRS opens wing {k} {name} ({sec}): {closed} -> {open} deg"));
    }
    if m.fields.is_empty() {
        return None;
    }
    if d.num("DRS_ZONES", "IGNORE_ZONES").map_or(false, |v| v != 0.0) {
        pbx::b(&mut m, 1, true);
        notes.push("physics: DRS usable anywhere (IGNORE_ZONES)".into());
    }
    if let Some(g) = d.num("DEACTIVATION", "LIMIT_G").filter(|g| *g != 0.0) {
        f(&mut m, 2, g);
        notes.push(format!("physics: DRS closes above {g} g (LIMIT_G)"));
    }
    m.fields.sort_by_key(|x| x.num);
    Some(m)
}

/// AeroData's wings (f3), fins (f4) and `wings_path` (f10: a file each, the
/// wings first, then the fins). The game's car assembler empties both lists
/// and fills them again from wings_path alone, a WingData with `vertical` (f1)
/// set going to the fins (20261209 FUN_1418cd280); the three stock cars with
/// a fin name its file there too. Ours named the wings only, so every AC1
/// [FIN_n] (53 of 281 cars) was lost on loading.
pub fn list_wings(ae: &mut Msg, wings: Vec<(Msg, bool)>, stem: &str) {
    for n in [3, 4, 10] {
        ae.remove(n);
    }
    for (n, _) in wings.iter().enumerate() {
        ae.push(10, Val::Bytes(format!("{stem}{n}.wing").into_bytes()));
    }
    for (w, vertical) in wings {
        ae.push(if vertical { 4 } else { 3 }, Val::Msg(w));
    }
    ae.fields.sort_by_key(|x| x.num);
}

/// The `.wing` files `list_wings` names: (path, WingData).
pub fn wing_files(ae: &Msg) -> Vec<(String, Vec<u8>)> {
    let paths = ae.all(10).filter_map(|v| match v { Val::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()), _ => None });
    paths.zip(ae.all(3).chain(ae.all(4)).filter_map(super::encoded)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// what the game keeps of the aero: the files wings_path names
    #[test]
    fn a_locked_wing_gets_the_scripts_gains() {
        // nohesi_*: WING_0 at 750, the script sets (0, 1, 1) to drive
        let ini = "[WING_0]\nCHORD=1.2\nSPAN=1.8\nCL_GAIN=750\nCD_GAIN=750\n[WING_1]\nCHORD=1\nSPAN=1\nCD_GAIN=1.4\n";
        let mut a = crate::ac1::ini::parse(ini);
        let lock = "if ok then ac.setWingGain(0, 1, 1) else ac.setWingGain(0, n, n) end".to_string();
        assert_eq!(free_wings(&mut a, &[lock.clone()]).len(), 1);
        assert_eq!((a.num("WING_0", "CL_GAIN"), a.num("WING_0", "CD_GAIN"), a.num("WING_1", "CD_GAIN")), (Some(1.0), Some(1.0), Some(1.4)));
        // no drag at all: the curve as it is; its own number otherwise
        for (script, cd) in [("ac.setWingGain(0,1,0)", 1.0), ("ac.setWingGain(0,1.429,1.429)", 1.429)] {
            let mut a = crate::ac1::ini::parse(ini);
            free_wings(&mut a, &[script.to_string()]);
            assert_eq!(a.num("WING_0", "CD_GAIN"), Some(cd));
        }
        // no script, another wing's gains, a wing a car can have: as it was
        for (ini, s) in [(ini, ""), (ini, "ac.setWingGain(1, 1, 1)"), ("[WING_0]\nCHORD=1\nSPAN=2\nCD_GAIN=3\n", lock.as_str())] {
            let mut a = crate::ac1::ini::parse(ini);
            let was = a.num("WING_0", "CD_GAIN");
            assert!(free_wings(&mut a, &[s.to_string()]).is_empty() && a.num("WING_0", "CD_GAIN") == was);
        }
    }

    #[test]
    fn fins_are_named_in_wings_path() {
        let w = |name: &str, vertical: bool| {
            let mut m = Msg::default();
            pbx::b(&mut m, 1, vertical);
            m.set_str(2, name);
            (m, vertical)
        };
        let mut ae = Msg::default();
        list_wings(&mut ae, vec![w("BODY", false), w("FIN", true), w("REAR", false)], "content\\cars\\x\\data\\x");
        let files: Vec<(String, Msg)> = wing_files(&ae).into_iter().map(|(p, b)| (p, Msg::parse(&b).unwrap())).collect();
        let got: Vec<_> = files.iter().map(|(p, m)| (p.rsplit('\\').next().unwrap(), m.str(2).unwrap(), m.varint(1).is_some())).collect();
        // the wings keep their order (drs.ini counts them), the fins follow
        assert_eq!(got, [("x0.wing", "BODY".into(), false), ("x1.wing", "REAR".into(), false), ("x2.wing", "FIN".into(), true)]);
    }

    fn wings(v: &[(&str, &str, f64)]) -> Vec<(String, String, f64)> {
        v.iter().map(|(s, n, a)| (s.to_string(), n.to_string(), *a)).collect()
    }

    #[test]
    fn sf70h_drs_flap_flattens() {
        // ks_ferrari_sf70h: WING_0..8, WING_7 = DRS at 15 deg; drs.ini EFFECT=0.0
        let w = wings(&[("WING_0", "BODY", 2.0), ("WING_1", "FRONT Right", 14.0), ("WING_2", "FRONT Left", 14.0), ("WING_3", "REAR", 16.0),
            ("WING_4", "DIFF_Front", 3.5), ("WING_5", "DIFFUSER_RL", 3.5), ("WING_6", "DIFFUSER_RR", 3.5), ("WING_7", "DRS", 15.0), ("WING_8", "Monkeyseat", 1.0)]);
        let mut notes = Vec::new();
        let m = drs(&crate::ac1::ini::parse("[WING_7]\nEFFECT=0.0\n"), &w, &mut notes).unwrap();
        // as the stock SF-25: f14 {f3 {f4 <wing, from 1>}}, nothing else
        assert_eq!(m.fields.len(), 1);
        let c = m.sub(3).unwrap();
        assert_eq!(c.varint(4), Some(8));
        assert_eq!(c.varint(1), None);
        assert_eq!(c.f32(2), None);
        assert_eq!(c.f32(3), None);
        assert!(notes[0].contains("15 -> 0 deg"), "{notes:?}");
    }

    #[test]
    fn p1_drs_angle_mode_zones_and_g() {
        // ks_mclaren_p1: WING_3 REAR_ROT 60 deg, MODE=ANGLE ANGLE=10 (EFFECT 0.1
        // unused), IGNORE_ZONES=1, LIMIT_G=0.5
        let w = wings(&[("WING_0", "BODY", 0.0), ("WING_1", "FRONT", 2.0), ("WING_2", "REAR_H", 60.0), ("WING_3", "REAR_ROT", 60.0), ("WING_4", "DIFFUSER", 1.0)]);
        let ini = "[HEADER]\nVERSION=2\n[WING_3]\nMODE=ANGLE   ; comment\nEFFECT=0.1\nANGLE=10\n[DRS_ZONES]\nIGNORE_ZONES=1\n[DEACTIVATION]\nLIMIT_G=0.5\n";
        let mut notes = Vec::new();
        let m = drs(&crate::ac1::ini::parse(ini), &w, &mut notes).unwrap();
        assert_eq!(m.varint(1), Some(1));
        assert_eq!(m.f32(2), Some(0.5));
        let c = m.sub(3).unwrap();
        assert_eq!(c.varint(1), Some(1));
        assert_eq!(c.f32(3), Some(10.0));
        assert_eq!(c.f32(2), None);
        assert_eq!(c.varint(4), Some(4));
        // field order as stock (992 GT3 RS: f1, f3)
        assert_eq!(m.fields.iter().map(|x| x.num).collect::<Vec<_>>(), vec![1, 2, 3]);
    }

    /// ks_mclaren_p1 aero.ini controllers (file order) and their LUTs
    const P1_CTL: &str = "[WING_1]\nNAME=FRONT\nANGLE=2\n[WING_2]\nNAME=REAR_H\nANGLE=60\n[WING_3]\nNAME=REAR_ROT\nANGLE=60\n[WING_4]\nNAME=DIFFUSER\nANGLE=1\n\
        [DYNAMIC_CONTROLLER_0]\nWING=2\nCOMBINATOR=MULT \nINPUT=SPEED_KMH\nLUT=wing_controller_speedR.lut\nFILTER=0.994\nUP_LIMIT=60\nDOWN_LIMIT=0\n\
        [DYNAMIC_CONTROLLER_1]\nWING=3\nCOMBINATOR=MULT \nINPUT=SPEED_KMH\nLUT=wing_controller_speedR2.lut\nFILTER=0.98\nUP_LIMIT=60\nDOWN_LIMIT=0\n\
        [DYNAMIC_CONTROLLER_2]\nWING=1\nCOMBINATOR=MULT \nINPUT=SPEED_KMH\nLUT=wing_controller_speedF.lut\nFILTER=0.80\nUP_LIMIT=2\nDOWN_LIMIT=0\n\
        [DYNAMIC_CONTROLLER_3]\nWING=4\nCOMBINATOR=ADD \nINPUT=SPEED_KMH\nLUT=wing_controller_speedD.lut\nFILTER=0.80\nUP_LIMIT=10\nDOWN_LIMIT=0\n\
        [DYNAMIC_CONTROLLER_4]\nWING=3\nCOMBINATOR=ADD \nINPUT=BRAKE\nLUT=wing_controller_brake.lut\nFILTER=0.90\nUP_LIMIT=40\nDOWN_LIMIT=0\n";

    fn p1_lut(v: &str) -> Vec<(f64, f64)> {
        crate::ac1::ini::lut(match v.trim() {
            "wing_controller_speedR2.lut" => "0|0\n25|0\n26|0.25\n50|0.25\n51|0.5\n257|0.5\n280|0.4\n300|0.3\n320|0.2\n350|0.2\n",
            "wing_controller_brake.lut" => "0|0\n0.30|1\n0.5|3\n0.65|5\n1|5\n",
            "wing_controller_speedD.lut" => "0|0\n200|0\n260|7\n280|9\n320|10\n350|10\n",
            "wing_controller_speedF.lut" => "0|1\n200|1\n260|0.4\n300|0.2\n320|0.0\n350|0.0\n",
            "wing_controller_speedR.lut" => "0|0\n15|0\n16|0.50\n40|0.50\n41|1\n257|1\n280|0.75\n300|0.55\n320|0.43\n350|0.43\n",
            other => other,
        })
    }

    fn ctl(ini: &str, sec: &str, notes: &mut Vec<String>) -> (Vec<Msg>, Vec<(String, Vec<u8>)>) {
        controllers(&crate::ac1::ini::parse(ini), sec, &mut |v| p1_lut(v), &|k| format!("content\\cars\\x\\data\\wing_controller_{k}.curve"), notes)
    }

    #[test]
    fn p1_rear_wing_speed_then_airbrake() {
        // REAR_ROT (WING_3): speed MULT (controller 1) then brake ADD
        // (controller 4), in file order
        let mut notes = Vec::new();
        let (m, files) = ctl(P1_CTL, "WING_3", &mut notes);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].varint(1), m[0].varint(2)), (Some(2), Some(6)));
        assert_eq!(m[0].f32(3), Some(0.98));
        assert_eq!(m[0].f32(4), Some(60.0));
        // DOWN_LIMIT=0 left out, as stock
        assert_eq!(m[0].f32(5), None);
        assert_eq!(m[0].str(6).as_deref(), Some("content\\cars\\x\\data\\wing_controller_1.curve"));
        assert_eq!((m[1].varint(1), m[1].varint(2)), (Some(1), Some(1)));
        assert_eq!(m[1].f32(3), Some(0.9));
        assert_eq!(m[1].f32(4), Some(40.0));
        assert_eq!(m[1].str(6).as_deref(), Some("content\\cars\\x\\data\\wing_controller_4.curve"));
        // field order as stock (f1 f2 f3 f4 f6)
        assert_eq!(m[1].fields.iter().map(|x| x.num).collect::<Vec<_>>(), vec![1, 2, 3, 4, 6]);
        assert_eq!(files.len(), 2);
        assert_eq!(pbx::read_curve(&files[1].1), vec![(0.0, 0.0), (0.3, 1.0), (0.5, 3.0), (0.65, 5.0), (1.0, 5.0)]
            .into_iter().map(|(x, y): (f64, f64)| ((x as f32) as f64, (y as f32) as f64)).collect::<Vec<_>>());
    }

    #[test]
    fn p1_every_wing_gets_its_own() {
        let mut notes = Vec::new();
        let counts: Vec<usize> = ["WING_0", "WING_1", "WING_2", "WING_3", "WING_4"].iter().map(|s| ctl(P1_CTL, s, &mut notes).0.len()).collect();
        assert_eq!(counts, vec![0, 1, 1, 2, 1]);
        let (d, _) = ctl(P1_CTL, "WING_4", &mut notes);
        assert_eq!((d[0].varint(1), d[0].varint(2), d[0].f32(3), d[0].f32(4)), (Some(1), Some(6), Some(0.8), Some(10.0)));
        let (fr, _) = ctl(P1_CTL, "WING_1", &mut notes);
        assert_eq!((fr[0].varint(1), fr[0].f32(4)), (Some(2), Some(2.0)));
    }

    #[test]
    fn f2004_matches_stock() {
        // ks_ferrari_f2004 DIFFUSER_RL (WING_4): AC1 speed ADD then gas MULT;
        // stock f2004 wing 4 = {1 1, 2 6, 3 0.8, 4 12, 6 ..speed.curve},
        // {1 2, 2 2, 3 0.8, 4 12, 6 ..gas.curve}
        let ini = "[WING_4]\nANGLE=1.5\n[DYNAMIC_CONTROLLER_1]\nWING=4\nCOMBINATOR=ADD \nINPUT=SPEED_KMH\nLUT=(|0=12|30=12|120=0|)\nFILTER=0.80\nUP_LIMIT=12\nDOWN_LIMIT=0\n\
            [DYNAMIC_CONTROLLER_3]\nWING=4\nCOMBINATOR=MULT \nINPUT=GAS\nLUT=(|0=0.92|1=1.0|)\nFILTER=0.80\nUP_LIMIT=12\nDOWN_LIMIT=0\n\
            [DYNAMIC_CONTROLLER_0]\nWING=3\nCOMBINATOR=MULT\nINPUT=STEER\nLUT=(|-0.7=0.4|0=1|0.7=0.4|)\nFILTER=0.99\nUP_LIMIT=30\nDOWN_LIMIT=0\n";
        let mut notes = Vec::new();
        let (m, _) = controllers(&crate::ac1::ini::parse(ini), "WING_4", &mut |v| crate::ac1::ini::lut(v), &|k| k.to_string(), &mut notes);
        let got: Vec<_> = m.iter().map(|c| (c.varint(1), c.varint(2), c.f32(3), c.f32(4), c.f32(5))).collect();
        assert_eq!(got, vec![(Some(1), Some(6), Some(0.8), Some(12.0), None), (Some(2), Some(2), Some(0.8), Some(12.0), None)]);
    }

    #[test]
    fn unknown_inputs_and_negative_limits() {
        // j8_honda_nsx_tuned: INPUT=HEADLIGHTS (CSP); ks_porsche_908_lh:
        // DOWN_LIMIT=-10, INPUT=SUS_TRAVEL_RR (closes the game)
        let ini = "[WING_1]\n[DYNAMIC_CONTROLLER_0]\nWING=1\nCOMBINATOR=ADD\nINPUT=HEADLIGHTS\nLUT=(|0=0|1=10|)\nFILTER=0.9\nUP_LIMIT=10\nDOWN_LIMIT=0\n\
            [DYNAMIC_CONTROLLER_1]\nWING=1\nCOMBINATOR=ADD\nINPUT=BRAKE\nLUT=(|0=0|1=10|)\nFILTER=0.9\nUP_LIMIT=10\nDOWN_LIMIT=-10\n\
            [DYNAMIC_CONTROLLER_2]\nWING=1\nCOMBINATOR=ADD\nINPUT=LATG\nLUT=missing.lut\nFILTER=0.9\nUP_LIMIT=10\nDOWN_LIMIT=0\n\
            [DYNAMIC_CONTROLLER_3]\nWING=1\nCOMBINATOR=ADD\nINPUT=RPM\nLUT=(|0=0|1=10|)\nFILTER=0.9\nUP_LIMIT=10\nDOWN_LIMIT=0\n";
        let mut notes = Vec::new();
        let (m, _) = ctl(ini, "WING_1", &mut notes);
        assert_eq!(m.len(), 1);
        assert_eq!((m[0].varint(2), m[0].f32(5)), (Some(1), Some(-10.0)));
        assert_eq!(notes.len(), 3, "{notes:?}");
        assert!(notes[0].contains("INPUT=HEADLIGHTS"));
        assert!(notes[1].contains("missing.lut"));
        assert!(notes[2].contains("INPUT=RPM"));
        assert_eq!(ctl_input("SUS_TRAVEL_LR"), None);
        assert_eq!(ctl_input("LATG"), Some(3));
        assert_eq!(ctl_input("long"), Some(4));
    }

    fn sw(aero: &str, setup: &str) -> ([Option<SetupWing>; 2], Vec<(String, String)>, Vec<String>) {
        setup_wings(&crate::ac1::ini::parse(aero), &crate::ac1::ini::parse(setup))
    }

    #[test]
    fn f2004_setup_wings_are_its_front_and_rear() {
        // ks_ferrari_f2004 (AC1): [WING_1] 0..30, [WING_2] 5..35, step 1;
        // aero FRONT 14 deg at z 2.14, REAR 25 deg at z -1.783 (the stock
        // EVO F2004 sets 14 / 22 in its setup)
        let aero = "[WING_0]\nNAME=BODY\nPOSITION=0,0.12,-0.05\nANGLE=0.5\n[WING_1]\nNAME=FRONT\nPOSITION=0.0,-0.08,2.14\nANGLE=14\n\
            [WING_2]\nNAME=REAR\nPOSITION=0,0.45,-1.783\nANGLE=25\n[WING_3]\nNAME=DIFFUSER_F\nPOSITION=0,-0.15,0.1\nANGLE=1.5\n[FIN_0]\nNAME=FIN\nANGLE=0\n";
        let setup = "[WING_1]\nSHOW_CLICKS=0\nTAB=AERO\nNAME=Front\nMIN=0\nMAX=30\nSTEP=1\n[WING_2]\nNAME=Rear wing\nMIN=5\nMAX=35\nSTEP=1\n[PRESSURE_LF]\nMIN=6\nMAX=28\n";
        let ([f, r], names, _) = sw(aero, setup);
        assert_eq!(f, Some(SetupWing { secs: vec!["WING_1".into()], angle: 14.0, range: Some((0.0, 30.0, 1.0)) }));
        assert_eq!(r, Some(SetupWing { secs: vec!["WING_2".into()], angle: 25.0, range: Some((5.0, 35.0, 1.0)) }));
        assert!(names.is_empty(), "{names:?}");
        assert_eq!(r.unwrap().clicks().len(), 31);
    }

    #[test]
    fn sf70h_front_pair_follows_one_setting() {
        // ks_ferrari_sf70h: FRONT Right / FRONT Left both 0..30 at 14 deg
        // -> both named FRONT (as the stock SF-25's two FRONT wings)
        let aero = "[WING_1]\nNAME=FRONT Right\nPOSITION=-0.49,-0.17,2.70\nANGLE=14\n[WING_2]\nNAME=FRONT Left\nPOSITION=0.49,-0.17,2.70\nANGLE=14\n\
            [WING_3]\nNAME=REAR\nPOSITION=0,0.55,-1.700\nANGLE=16\n[WING_7]\nNAME=DRS\nPOSITION=0,0.7,-1.8\nANGLE=15\n";
        let setup = "[WING_1]\nMIN=0\nMAX=30\nSTEP=1\n[WING_2]\nMIN=0\nMAX=30\nSTEP=1\n[WING_3]\nMIN=0\nMAX=30\nSTEP=1\n";
        let ([f, r], names, _) = sw(aero, setup);
        assert_eq!(f.unwrap().secs, vec!["WING_1".to_string(), "WING_2".into()]);
        assert_eq!(r.unwrap().angle, 16.0);
        assert_eq!(names, vec![("WING_1".to_string(), "FRONT".to_string()), ("WING_2".into(), "FRONT".into())]);
    }

    #[test]
    fn fixed_wings_keep_their_angle() {
        // ks_mclaren_p1: no setup wings; FRONT 2 deg is set by the setup
        // (fixed), REAR_H / REAR_ROT are not named REAR (no rear angle)
        let ([f, r], names, _) = sw("[WING_0]\nNAME=BODY\n[WING_1]\nNAME=FRONT\nANGLE=2\n[WING_2]\nNAME=REAR_H\nANGLE=60\n[WING_3]\nNAME=REAR_ROT\nANGLE=60\n", "[PRESSURE_LF]\nMIN=1\nMAX=2\n");
        assert_eq!(f, Some(SetupWing { secs: vec!["WING_1".into()], angle: 2.0, range: None }));
        assert_eq!(r, None);
        assert!(names.is_empty());
        assert!(f.unwrap().clicks().is_empty());
    }

    #[test]
    fn porsche_917_30_flap_takes_the_rear_name() {
        // ks_porsche_917_30: setup [WING_3] REAR FLAP 7..10 (7 deg) and
        // [WING_4] GURNEY FLAP 0..90 step 90 (90 deg); aero WING_2 REAR 0 deg
        // is not adjustable -> renamed, so the setup leaves it at 0
        let aero = "[WING_1]\nNAME=FRONT\nPOSITION=0,-0.321,2.29\nANGLE=0\n[WING_2]\nNAME=REAR\nPOSITION=0,0.29,-1.33\nANGLE=0\n\
            [WING_3]\nNAME=REAR FLAP\nPOSITION=0,0.49,-1.43\nANGLE=7\n[WING_4]\nNAME=GURNEY FLAP\nPOSITION=0,0.56,-1.71\nANGLE=90\n[FIN_0]\nNAME=FIN\n";
        let setup = "[WING_3]\nMIN=7\nMAX=10\nSTEP=1\n[WING_4]\nMIN=0\nMAX=90\nSTEP=90\n";
        let ([f, r], names, notes) = sw(aero, setup);
        assert_eq!(f, Some(SetupWing { secs: vec!["WING_1".into()], angle: 0.0, range: None }));
        assert_eq!(r, Some(SetupWing { secs: vec!["WING_3".into()], angle: 7.0, range: Some((7.0, 10.0, 1.0)) }));
        assert_eq!(names, vec![("WING_2".to_string(), "REAR (WING_2)".to_string()), ("WING_3".into(), "REAR".into())]);
        assert!(notes.iter().any(|n| n.contains("[WING_4] is a second rear wing")), "{notes:?}");
    }

    #[test]
    fn setup_range_widens_and_csp_controllers_are_skipped() {
        // lotus_2_eleven_gt4: rear 0..6 but ANGLE 9; ks_mazda_787b: front
        // 0..4 at ANGLE 0.8 (off the clicks, the game shows click 0);
        // nohesi_realistic_lexus_is500 [WING_4] EXT_CONTROLLER (CSP)
        let ([_, r], _, notes) = sw("[WING_2]\nNAME=REAR\nPOSITION=0,0.60,-1.590\nANGLE=9\n", "[WING_2]\nMIN=0\nMAX=6\nSTEP=1\n");
        assert_eq!(r.unwrap().range, Some((0.0, 9.0, 1.0)));
        assert!(notes[0].contains("widened"), "{notes:?}");
        let ([f, _], _, _) = sw("[WING_1]\nNAME=FRONT\nPOSITION=0,-0.250,2.3\nANGLE=0.8\n", "[WING_1]\nMIN=0\nMAX=4\nSTEP=1\n");
        let f = f.unwrap();
        assert_eq!(f.clicks(), vec![0.0, 1.0, 2.0, 3.0, 4.0]);
        assert!(!f.clicks().contains(&f.angle));
        let ([f, r], names, notes) = sw("[WING_0]\nNAME=FRONT\nPOSITION=0.000, 0.05, 1.82\nANGLE=0\n[WING_2]\nNAME=REAR\nPOSITION=0.000, 0.10, -2.3\nANGLE=0\n\
            [WING_4]\nNAME=GT Wing\nPOSITION=0, 0.65, -2.45\nANGLE=45\n[FIN_3]\nNAME=GT Wing\n", "[WING_4]\nMIN=0\nMAX=45\nSTEP=45\nEXT_CONTROLLER=setup_aero_special.ini\n");
        assert_eq!((f.unwrap().range, r.unwrap().secs), (None, vec!["WING_2".to_string()]));
        assert!(names.is_empty() && notes[0].contains("EXT_CONTROLLER"));
    }

    #[test]
    fn drs_on_a_missing_wing_is_dropped() {
        let w = wings(&[("WING_0", "BODY", 0.0)]);
        let mut notes = Vec::new();
        assert!(drs(&crate::ac1::ini::parse("[WING_4]\nEFFECT=0\n[DRS_ZONES]\nIGNORE_ZONES=1\n"), &w, &mut notes).is_none());
        assert!(notes[0].contains("names no aero.ini wing"));
        assert!(drs(&crate::ac1::ini::parse(""), &w, &mut notes).is_none());
    }
}
