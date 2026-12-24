//! Gearbox, final drive, differential(s) and clutch from drivetrain.ini.
//!
//! Stock twins keep AC1's numbers: ae86_sprinter_trueno's gears, final
//! (4.3) and diff (power 0.25 / coast 0.25 / preload 5) are AC1's. Shift
//! times are milliseconds on both sides. The autoblip profile is (ms, level)
//! (stock mx5_na: 0|0, 17|0.89, 195|0.78, 250|0 for AC1 POINT_0..2 = 10 /
//! 150 / 180 ms at LEVEL 0.7); the autoclutch profiles are (seconds, clutch
//! engagement 1 = closed).
//!
//! Traction (docs/FORMATS.md, "Drivetrain"). EVO `TractionType` is 0 RWD,
//! 1 FWD, 2 FourWD (a centre differential with a fixed `front_share`), 3 AWD
//! (rear-driven; each front wheel joins through its own clutch,
//! `awd_clutches` position 0 / 1), 4 AWDF (front-driven; rear wheels through
//! clutches 2 / 3). Facts: every stock car's enum matches the real car
//! (Abarth, Junior, A290, Mini, R5, Golfs, i30 N FWD; quattro, Delta,
//! Escort Cosworth, 205 T16, RS 6 FourWD; R8 V10 and M8 AWD with front
//! clutches; RS 3 and Golf R AWDF with rear clutches), and the game's
//! drivetrain set-up (exe 0x1422e23d0 / 0x1422e3e00) wires exactly that:
//! the lock controllers it builds per type, and clutch slots 0..3 on the
//! wheels LF, RF, LR, RR, freed (slipping) for 0 / 1 under AWD and 2 / 3
//! under AWDF.
//!
//! AC1 -> EVO:
//! - RWD / FWD: `differential_data` = [DIFFERENTIAL]; no four-wheel parts.
//! - AWD (a centre differential): FourWD; front / rear diffs = [AWD]
//!   FRONT_ / REAR_DIFF_*, the centre an EpicyclicLSD (the epicyclic types
//!   are the ones that split unevenly; every stock FourWD centre is one) with
//!   CENTRE_DIFF_* and `front_share` = FRONT_SHARE / 100 (AC1 is always
//!   percent: Gallardo 1, A1 quattro 98, Sport quattro 50).
//! - AWD2 (rear-driven, the front axle through an electronic centre clutch,
//!   AC1's Haldex-style model used by R8, Huracan, GT-R, 991 Turbo, ...):
//!   AWD; front / rear diffs = [AWD2] FRONT_ / REAR_DIFF_*; two front clutches.
//!   With ctrl_awd2.ini (its output is the centre lock torque in N m) each
//!   clutch carries that controller at half the torque (two wheel clutches
//!   share the one AC1 centre clutch); without it each gets a constant one
//!   of min(4 x CENTRE_RAMP_TORQUE, CENTRE_MAX_TORQUE) / 2 (OURS).
//! - ctrl_single_lock.ini (AC1's electronic diff lock, read on RWD only):
//!   the rear lock controller (f5); an AWD car's ctrl_awd_center_lock.ini:
//!   the FourWD centre lock controller (f7).
//! - For the four-wheel types `differential_data` repeats the rear diff and
//!   the setup screen edits it (stock R8 V10: setup diff = rear diff).
//! - Locks are 0..1 on both sides (power = coast = 1 -> Spool); preload N m.
//!
//! Gearbox response (stock twins carry AC1's numbers, AC1 semantics from
//! Drivetrain::loadINI / AutoBlip / Autoclutch / AutoShifter):
//! - CHANGE_UP_TIME / CHANGE_DN_TIME / AUTO_CUTOFF_TIME are ms on both sides
//!   (mx5_na 300 / 300, f40_lm 250 / 270 = AC1); AC1 reads 0 as 100 / 150 ms.
//!   VALID_SHIFT_RPM_WINDOW (0 -> 500), CONTROLS_WINDOW_GAIN, GEARBOX
//!   INERTIA (also the clutch inertia), CLUTCH MAX_TORQUE (0 -> 450) and
//!   AUTO_SHIFTER UP / SLIP_THRESHOLD / GAS_CUTOFF_TIME (s) as they are. A
//!   missing SUPPORTS_SHIFTER is 0 in AC1 (paddles).
//! - [DOWNSHIFT_PROTECTION] -> GearBoxData f8 {1 isActive, 3 overrev, 4
//!   lockN} (ks_ferrari_f2004 ACTIVE 1 OVERREV 1500 LOCK_N 1 -> {1, 1500,
//!   1}). AC1 reads it only on a paddle gearbox (SUPPORTS_SHIFTER 0); a
//!   paddle gearbox without the section is protected with OVERREV 0, LOCK_N
//!   1; an H-pattern one never (stock mx5_na: empty). 97 of 402 fleet cars
//!   carry the section; it used to be dropped and the donor's kept.
//! - [AUTOBLIP] (ms, level): 0|0, POINT_0|LEVEL, POINT_1|LEVEL, POINT_2|0
//!   (f40 20 / 150 / 200 at 0.7 -> stock f40_lm the same); ELECTRONIC != 0.
//!   No section: LEVEL 0 (AC1 blips nothing).
//! - Autoclutch profiles (s, engagement) from [UPSHIFT_PROFILE] /
//!   [DOWNSHIFT_PROFILE] POINT_n / 1000 (f2004 1 / 15 / 20 -> 0.001 / 0.015
//!   / 0.02). MIN_RPM / MAX_RPM 0 -> 1500 / 2500 as AC1; FORCED_ON is read
//!   only with [HEADER] VERSION > 2 (AC1). AC1's UPSHIFT_PROFILE=NONE (324
//!   fleet cars) still gets the profile: Kunos gave the twins one in EVO
//!   (mx5_na, countach, f40_lm, ae86; only the f2004 has none).
//! - AUTO_SHIFTER DOWN has no field that is read: the game goes down 15 % of
//!   UP below where an upshift lands, as in every stock car.
//! - No [AUTO_SHIFTER]: AC1 takes ai.ini [GEARS] UP / DOWN / SLIP_THRESHOLD
//!   / GAS_CUTOFF_TIME; so does ours, else the defaults below.
//!
//! Auto-shift defaults, when neither file has UP / DOWN:
//! the stock medians measured by tools/aifit.py (tools/aifit_summary.txt,
//! "auto-shift rpm over the limiter"; the 69 stock cars with a redline):
//! up = GearBoxData.autoshifter.up / engine limiter, down = AiGears
//! downshift / redline (no stock gearbox carries a down threshold).

use anyhow::Result;

use super::pbx::{self, at, f, i};
use super::Ctx;
use crate::ac1::ini::Ini;
use crate::io::pb::{Msg, Val};

/// Default auto-shift up rpm over the limiter (stock median, tools/aifit.py).
pub const AUTO_UP_OF_LIMITER: f64 = 0.9538461538461539;
/// Default auto-shift down rpm over the limiter (stock median, tools/aifit.py).
pub const AUTO_DOWN_OF_LIMITER: f64 = 0.5716034271725826;

pub const TRACTION_NAMES: [&str; 5] = ["RWD", "FWD", "FourWD", "AWD", "AWDF"];

/// AC1 [TRACTION] TYPE (comments and anything after the first word dropped).
/// The final drive: drivetrain.ini FINAL when it is a ratio, else the
/// setup's final-drive list (setup.ini [FINAL_GEAR_RATIO] RATIOS, final.rto
/// lines "label|ratio") - the "stock" / "default" entry, else the first.
/// No Hesi cars carry FINAL=9999 and the real ratio only in that list (AC1
/// applies it from the setup); converted as 9999 they did 0 km/h in top.
/// Returns the ratio and, when it came from the list, a note.
pub fn final_drive(dt: &Ini, data: &std::collections::BTreeMap<String, String>) -> (f64, Option<String>) {
    let plain = dt.num("GEARS", "FINAL").filter(|v| (0.5..=20.0).contains(v));
    if let Some(v) = plain {
        return (v, None);
    }
    let setup = data.get("setup.ini").map(|t| crate::ac1::ini::parse(t));
    let file = setup.as_ref().and_then(|s| s.get("FINAL_GEAR_RATIO", "RATIOS")).map(|f| f.trim().to_lowercase()).unwrap_or_else(|| "final.rto".into());
    let list: Vec<(String, f64)> = data.get(&file).map(|t| t.lines().filter_map(|l| {
        let (label, r) = l.split_once('|')?;
        let r: f64 = r.trim().parse().ok()?;
        (0.5..=20.0).contains(&r).then(|| (label.trim().to_string(), r))
    }).collect()).unwrap_or_default();
    let pick = list.iter().find(|(l, _)| { let l = l.to_lowercase(); l.contains("stock") || l.contains("default") }).or(list.first());
    match pick {
        Some((label, r)) => (*r, Some(format!("physics: drivetrain.ini FINAL {} is no ratio - the setup's {file} \"{label}\" {r} is used",
            dt.get("GEARS", "FINAL").map(|s| s.trim().to_string()).unwrap_or_else(|| "(missing)".into())))),
        None => (4.0, dt.get("GEARS", "FINAL").map(|v| format!("physics: drivetrain.ini FINAL {} is no ratio and the setup lists none - 4.0 used", v.trim()))),
    }
}

pub fn ac1_traction(dt: &Ini) -> String {
    let v = dt.get("TRACTION", "TYPE").unwrap_or("RWD").to_uppercase();
    let w: String = v.trim().chars().take_while(|ch| ch.is_ascii_alphanumeric()).collect();
    if w.is_empty() { "RWD".into() } else { w }
}

/// AC1 traction -> EVO TractionType.
pub fn evo_traction(ac1: &str) -> u8 {
    match ac1 {
        "FWD" => 1,
        "AWD" | "4WD" => 2,
        "AWD2" => 3,
        _ => 0,
    }
}

/// (power, coast, preload)
pub type Lock = [f64; 3];

pub struct Diffs {
    /// `differential_data` (and the setup's)
    pub main: Lock,
    pub front: Option<Lock>,
    pub rear: Option<Lock>,
    /// centre lock and front share 0..1
    pub centre: Option<(Lock, f64)>,
    /// AWD front clutches: (preload per clutch N m, controller stages)
    pub clutches: Option<(f64, Vec<super::ctrl::Stage>)>,
    /// ctrl_single_lock.ini stages
    pub single_lock: Vec<super::ctrl::Stage>,
    /// ctrl_awd_center_lock.ini stages (AWD only)
    pub centre_lock: Vec<super::ctrl::Stage>,
}

/// AC1 locks above 1 (some mods write percent: 85 / 65) lock the diff
/// fully in AC1 too; they are clamped here so the diff and the setup agree.
fn lock3(dt: &Ini, sec: &str, pre: &str, d: Lock) -> Lock {
    [
        dt.num(sec, &format!("{pre}POWER")).unwrap_or(d[0]).clamp(0.0, 1.0),
        dt.num(sec, &format!("{pre}COAST")).unwrap_or(d[1]).clamp(0.0, 1.0),
        dt.num(sec, &format!("{pre}PRELOAD")).unwrap_or(d[2]).max(0.0),
    ]
}

/// Every differential the car gets, from drivetrain.ini (+ ctrl files).
pub fn diffs(c: &mut Ctx, dt: &Ini, trac: &str) -> Diffs {
    let single = lock3(dt, "DIFFERENTIAL", "", [0.0, 0.0, 0.0]);
    // AC1 opens ctrl_single_lock.ini on a rear-driven car only
    // (Drivetrain::initControllers); ks_porsche_cayenne / _macan (AWD2) have
    // one it never reads
    let single_lock = if evo_traction(trac) == 0 { super::ctrl::read(c, "ctrl_single_lock.ini", "diff lock").unwrap_or_default() } else { Vec::new() };
    match trac {
        "AWD" | "4WD" => {
            let rear = lock3(dt, "AWD", "REAR_DIFF_", single);
            let share = dt.num("AWD", "FRONT_SHARE").unwrap_or(40.0);
            Diffs {
                main: rear,
                front: Some(lock3(dt, "AWD", "FRONT_DIFF_", [0.0, 0.0, 0.0])),
                rear: Some(rear),
                centre: Some((lock3(dt, "AWD", "CENTRE_DIFF_", [0.0, 0.0, 0.0]), (share / 100.0).clamp(0.0, 1.0))),
                clutches: None,
                single_lock,
                centre_lock: super::ctrl::read(c, "ctrl_awd_center_lock.ini", "AWD centre lock").unwrap_or_default(),
            }
        }
        "AWD2" => {
            let rear = lock3(dt, "AWD2", "REAR_DIFF_", single);
            let ramp = dt.num("AWD2", "CENTRE_RAMP_TORQUE").unwrap_or(0.0).max(0.0);
            let max = dt.num("AWD2", "CENTRE_MAX_TORQUE").unwrap_or(ramp).max(0.0);
            let clutches = match super::ctrl::read(c, "ctrl_awd2.ini", "AWD2 centre") {
                Some(st) if !st.is_empty() => (0.0, super::ctrl::scaled(&st, 0.5)),
                // the game switches a clutch on only when it has a controller
                // (20261209 FUN_1425459b0; every stock one has): with a
                // preload alone 30 fleet cars stayed rear-driven. AC1's
                // torque is `ramp` a rad/s between the axles up to `max`;
                // the game's clutch, lock x dw / (|dw| + 1), gives that at
                // 3 rad/s with a lock of 4 x ramp
                _ => {
                    let lock = (4.0 * ramp).min(max) / 2.0;
                    let konst = super::ctrl::Stage { input: 17, add: true, lut: vec![(0.0, lock)], filter: 0.0, up: None, down: None };
                    (lock, if lock > 0.0 { vec![konst] } else { Vec::new() })
                }
            };
            Diffs {
                main: rear,
                front: Some(lock3(dt, "AWD2", "FRONT_DIFF_", [0.0, 0.0, 0.0])),
                rear: Some(rear),
                centre: None,
                clutches: Some(clutches),
                single_lock,
                centre_lock: Vec::new(),
            }
        }
        _ => Diffs { main: single, front: None, rear: None, centre: None, clutches: None, single_lock, centre_lock: Vec::new() },
    }
}

/// A DifferentialData's lock: type Spool when fully locked, else the given
/// type (None = the default LSD).
fn diff(m: &mut Msg, l: Lock, ty: Option<i64>) {
    m.fields.retain(|x| ![1, 2, 3, 4, 11, 12, 13].contains(&x.num));
    let (power, coast, preload) = (l[0], l[1], l[2]);
    if power >= 0.999 && coast >= 0.999 {
        i(m, 4, 1); // Spool
    } else if let Some(t) = ty {
        i(m, 4, t);
    }
    f(m, 1, power.clamp(0.0, 1.0));
    f(m, 2, coast.clamp(0.0, 1.0));
    f(m, 3, preload.max(0.0));
    m.fields.sort_by_key(|x| x.num);
}

fn put_files(c: &mut Ctx, files: Vec<(String, Vec<u8>)>) {
    for (p, b) in files {
        c.put(&p, b);
    }
}

/// DrivetrainData (CarData f3): type, diffs, AWD clutches, lock controllers.
/// Every four-wheel and controller field is rewritten, so nothing of the
/// donor's (an FWD Abarth) drivetrain survives into another layout.
fn write_drivetrain(c: &mut Ctx, tt: u8, ds: &Diffs) -> Result<()> {
    let base = c.base.clone();
    let mut files = Vec::new();
    {
        let d = at(&mut c.cd, &[3])?;
        match tt {
            0 => d.remove(2),
            t => i(d, 2, t as i64),
        }
        diff(d.msg_mut(39)?, ds.main, None);
        let w = d.msg_mut(15)?;
        for (k, l, ty) in [(1u32, ds.front, None), (2, ds.rear, None), (3, ds.centre.map(|x| x.0), Some(4))] {
            match l {
                Some(l) => diff(w.msg_mut(k)?, l, ty),
                None => w.set(k, Val::Msg(Msg::default())),
            }
        }
        if let Some((_, share)) = ds.centre {
            let ce = w.msg_mut(3)?;
            f(ce, 13, share);
            ce.fields.sort_by_key(|x| x.num);
        }
        w.fields.sort_by_key(|x| x.num);
        // lock controllers: the donor's are emptied; AC1's single lock goes on the rear one
        for k in [5u32, 6, 7, 8] {
            d.set(k, Val::Msg(Msg::default()));
        }
        d.remove(50);
        d.remove(51);
        d.remove(45);
        if !ds.single_lock.is_empty() {
            let (m, fl) = super::ctrl::message(&ds.single_lock, &format!("{base}\\data\\ctrl_single_lock_controller"));
            d.set(5, Val::Msg(m));
            files.extend(fl);
        }
        if !ds.centre_lock.is_empty() {
            let (m, fl) = super::ctrl::message(&ds.centre_lock, &format!("{base}\\data\\ctrl_awd_center_lock_controller"));
            d.set(7, Val::Msg(m));
            files.extend(fl);
        }
        if let Some((preload, stages)) = &ds.clutches {
            for pos in [0i64, 1] {
                let mut cl = Msg::default();
                if pos != 0 {
                    i(&mut cl, 1, pos);
                }
                if *preload > 0.0 {
                    f(&mut cl, 2, *preload);
                }
                if !stages.is_empty() {
                    let (m, fl) = super::ctrl::message(stages, &format!("{base}\\data\\ctrl_awd2_clutch{pos}_controller"));
                    cl.set(3, Val::Msg(m));
                    files.extend(fl);
                }
                d.push(45, Val::Msg(cl));
            }
        }
        d.fields.sort_by_key(|x| x.num);
    }
    put_files(c, files);
    if let Some((pre, st)) = &ds.clutches {
        c.note(if st.is_empty() || *pre > 0.0 {
            format!("physics: AWD2 -> AWD, front clutches with {pre:.0} N m each (no ctrl_awd2.ini controller to carry)")
        } else {
            format!("physics: AWD2 -> AWD, front clutches driven by ctrl_awd2.ini ({} stages, half torque each)", st.len())
        });
    }
    Ok(())
}

pub fn write(c: &mut Ctx) -> Result<()> {
    let dt: Ini = c.ini("drivetrain.ini").clone();
    let n = dt.num("GEARS", "COUNT").unwrap_or(0.0) as usize;
    let mut gears: Vec<f64> = (1..=n).filter_map(|k| dt.num("GEARS", &format!("GEAR_{k}"))).filter(|r| *r > 0.0).collect();
    if gears.is_empty() {
        gears = vec![3.2, 2.1, 1.5, 1.2, 1.0];
        c.note("physics: drivetrain.ini has no gears; a generic 5-speed");
    }
    let reverse = dt.num("GEARS", "GEAR_R").map(|r| r.abs()).filter(|r| *r > 0.1).unwrap_or(gears[0]);
    let (final_drive, why) = final_drive(&dt, &c.car.data);
    if let Some(n) = why {
        c.note(&n);
    }
    if dt.get("GEARS", "USE_GEARSET").is_some() || c.data_text("ratios.rto").is_some() {
        c.note("physics: AC1 gear sets (ratios.rto / final.rto) are not offered; the default ratios are used");
    }
    let trac = ac1_traction(&dt);
    let traction_type = evo_traction(&trac);
    let traction: u8 = match traction_type { 0 => 0, 1 => 1, _ => 2 };
    c.d.gears = gears.clone();
    c.d.reverse = reverse;
    c.d.final_drive = final_drive;
    c.d.traction = traction;
    c.d.traction_type = traction_type;
    c.d.ac1_traction = trac.clone();
    c.d.efficiency = match traction { 1 => 0.88, 2 => 0.82, _ => 0.85 };
    let ai = c.data_text("ai.ini").map(crate::ac1::ini::parse).unwrap_or_default();
    let shifter = auto_shifter(&dt, &ai);
    c.d.shift_up_rpm = up_point(shifter.0, c.d.idle, c.d.limiter);
    c.d.shift_down_rpm = shifter.1.filter(|v| *v > c.d.idle).unwrap_or(c.d.limiter * AUTO_DOWN_OF_LIMITER);
    let num = |s: &str, k: &str, d: f64| dt.num(s, k).unwrap_or(d);
    // AC1 reads 0 for a missing key, then falls back on some of them
    let nz = |s: &str, k: &str, d: f64| dt.num(s, k).filter(|v| *v != 0.0).unwrap_or(d);
    // profiles
    let gb_cd = c.cd.sub(23).unwrap_or_default();
    let blip_path = gb_cd.sub(12).and_then(|b| b.str(1)).unwrap_or_else(|| format!("{}\\data\\autoblipprofile.curve", c.base));
    let lvl = num("AUTOBLIP", "LEVEL", 0.0);
    let blip = vec![(0.0, 0.0), (num("AUTOBLIP", "POINT_0", 10.0), lvl), (num("AUTOBLIP", "POINT_1", 150.0), lvl), (num("AUTOBLIP", "POINT_2", 180.0), 0.0)];
    c.put(&blip_path, pbx::curve(&blip));
    let cl_cd = c.cd.sub(25).and_then(|x| x.sub(3)).unwrap_or_default();
    let up_path = cl_cd.str(1).unwrap_or_else(|| format!("{}\\data\\upshiftprofile.curve", c.base));
    let dn_path = cl_cd.str(2).unwrap_or_else(|| format!("{}\\data\\downshiftprofile.curve", c.base));
    let prof = |sec: &str, d: [f64; 3]| -> Vec<(f64, f64)> {
        let p = [num(sec, "POINT_0", d[0]), num(sec, "POINT_1", d[1]), num(sec, "POINT_2", d[2])];
        vec![(0.0, 1.0), (p[0] / 1000.0, 0.0), (p[1].max(p[0]) / 1000.0, 0.0), (p[2].max(p[1]) / 1000.0, 1.0)]
    };
    c.put(&up_path, pbx::curve(&prof("UPSHIFT_PROFILE", [30.0, 80.0, 100.0])));
    c.put(&dn_path, pbx::curve(&prof("DOWNSHIFT_PROFILE", [50.0, 300.0, 600.0])));
    // GearBoxData (CarData f23)
    let g = at(&mut c.cd, &[23])?;
    i(g, 1, gears.len() as i64);
    g.remove(2);
    let mut push = |name: &str, r: f64| {
        let mut m = Msg::default();
        m.set_str(1, name);
        if r != 0.0 {
            f(&mut m, 2, r);
        }
        g.push(2, Val::Msg(m));
    };
    push("R", -reverse);
    push("N", 0.0);
    for (k, r) in gears.iter().enumerate() {
        push(&(k + 1).to_string(), *r);
    }
    f(g, 3, final_drive);
    f(g, 4, nz("GEARBOX", "CHANGE_UP_TIME", 100.0));
    f(g, 5, nz("GEARBOX", "CHANGE_DN_TIME", 150.0));
    pbx::fo(g, 6, dt.num("GEARBOX", "AUTO_CUTOFF_TIME").filter(|v| *v > 0.0));
    let h_pattern = num("GEARBOX", "SUPPORTS_SHIFTER", 0.0) != 0.0;
    pbx::b(g, 7, h_pattern);
    g.set(8, Val::Msg(downshift_protection(&dt, h_pattern)));
    f(g, 9, nz("GEARBOX", "VALID_SHIFT_RPM_WINDOW", 500.0));
    f(g, 10, num("GEARBOX", "CONTROLS_WINDOW_GAIN", 0.4));
    f(g, 11, num("GEARBOX", "INERTIA", 0.02));
    {
        let b = g.msg_mut(12)?;
        b.set_str(1, &blip_path);
        pbx::b(b, 2, num("AUTOBLIP", "ELECTRONIC", 0.0) > 0.0);
    }
    let up = c.d.shift_up_rpm;
    let down = c.d.shift_down_rpm;
    {
        let a = at(&mut c.cd, &[23, 13])?;
        i(a, 1, up.round() as i64);
        // f2 is not in the game's descriptor, but every stock gearbox carries
        // it near AC1's DOWN (f40_lm 4000 = AC1 ferrari_f40 DOWN); the
        // donor's 3500 stood in every converted car
        i(a, 2, down.round() as i64);
        // f5 `down_rpm_threshold` is no rpm to go down at but how far below
        // the point where an upshift lands (AutoShifter's init and step: next
        // ratio / this one x up - f5). No stock car sets it: the game then
        // takes 15 % of `up`. AC1's DOWN stood here (3200 .. 13000), so an
        // automatic hardly ever went down
        a.remove(5);
        f(a, 3, shifter.2.unwrap_or(0.95));
        f(a, 4, shifter.3.unwrap_or(0.2));
        a.fields.sort_by_key(|x| x.num);
    }
    // DrivetrainData (CarData f3)
    let diffs = diffs(c, &dt, &trac);
    c.d.diff = diffs.main;
    write_drivetrain(c, traction_type, &diffs)?;
    let (p, co, pre) = (diffs.main[0], diffs.main[1], diffs.main[2]);
    let ac1 = autoclutch_window(&dt);
    let (lo, hi) = window_over_idle(ac1, c.d.idle, c.d.limiter);
    if lo != ac1.0 {
        c.note(format!("physics: autoclutch {:.0}-{:.0} rpm bites at the {:.0} rpm idle (EVO's engine would stall): {lo:.0}-{hi:.0}", ac1.0, ac1.1, c.d.idle));
    }
    // ClutchData (CarData f25)
    let cl = at(&mut c.cd, &[25])?;
    // the SDK sample's clutch carries a stale whole-car message in fields 1 /
    // 2 (length-delimited where ClutchData has floats): dropped
    cl.fields.retain(|x| !((x.num == 1 || x.num == 2) && matches!(x.val, Val::Bytes(_) | Val::Msg(_))));
    f(cl, 1, num("GEARBOX", "INERTIA", 0.02));
    f(cl, 2, nz("CLUTCH", "MAX_TORQUE", 450.0));
    let a = cl.msg_mut(3)?;
    a.set_str(1, &up_path);
    a.set_str(2, &dn_path);
    pbx::b(a, 3, num("HEADER", "VERSION", 0.0) > 2.0 && num("AUTOCLUTCH", "FORCED_ON", 0.0) != 0.0);
    f(a, 4, lo);
    f(a, 5, hi);
    pbx::b(a, 6, num("AUTOCLUTCH", "USE_ON_CHANGES", 0.0) > 0.0);
    a.fields.sort_by_key(|x| x.num);
    c.note(format!("physics: drivetrain {} (AC1 {}) {} gears {:?}, final {final_drive:.3}, diff {p:.2}/{co:.2}/{pre:.0}", TRACTION_NAMES[traction_type as usize], trac, gears.len(), gears));
    Ok(())
}

/// The automatic's upshift, rpm: AC1's where it is one, but short of the
/// limiter. AC1's box looks at the engine; EVO's at the road (faster than
/// the gear at UP rpm on 0.95 of the rear tyre's radius), so a driven axle
/// slipping a few per cent never gets there from the limiter: an Aventador
/// SV (UP 8500 = LIMITER) sat in 1st at 76 km/h for good.
pub fn up_point(own: Option<f64>, idle: f64, limiter: f64) -> f64 {
    own.filter(|v| *v > idle && *v <= limiter + 1.0).unwrap_or(limiter * AUTO_UP_OF_LIMITER).min(limiter * 0.97)
}

/// AC1's auto-shifter (up, down, slip threshold, gas cut-off s):
/// drivetrain.ini [AUTO_SHIFTER], or without that section ai.ini [GEARS].
pub fn auto_shifter(dt: &Ini, ai: &Ini) -> (Option<f64>, Option<f64>, Option<f64>, Option<f64>) {
    let (src, sec) = if dt.has("AUTO_SHIFTER") { (dt, "AUTO_SHIFTER") } else { (ai, "GEARS") };
    let g = |k: &str| src.num(sec, k);
    (g("UP"), g("DOWN"), g("SLIP_THRESHOLD"), g("GAS_CUTOFF_TIME"))
}

/// GearBoxData f8 DownshiftProtectionData {1 isActive, 3 overrev, 4 lockN}
/// as AC1 sets it up (Drivetrain::loadINI): read only on a paddle gearbox,
/// a paddle gearbox without the section protected (overrev 0, lock N),
/// an H-pattern one never. Zero fields are left out, as stock writes them.
pub fn downshift_protection(dt: &Ini, h_pattern: bool) -> Msg {
    let s = "DOWNSHIFT_PROTECTION";
    let (active, overrev, lock_n) = if h_pattern {
        (false, 0.0, true)
    } else if dt.has(s) {
        (dt.num(s, "ACTIVE").unwrap_or(0.0) != 0.0, dt.num(s, "OVERREV").unwrap_or(0.0), dt.num(s, "LOCK_N").unwrap_or(0.0) != 0.0)
    } else {
        (true, 0.0, true)
    };
    let mut m = Msg::default();
    if active {
        pbx::b(&mut m, 1, true);
        if overrev.round() != 0.0 {
            i(&mut m, 3, overrev.round() as i64);
        }
        if lock_n {
            pbx::b(&mut m, 4, true);
        }
    }
    m
}

/// The autoclutch rpm window: AC1 MIN_RPM / MAX_RPM, 1500 / 2500 when
/// either is 0 or missing (Autoclutch::init).
pub fn autoclutch_window(dt: &Ini) -> (f64, f64) {
    let lo = dt.num("AUTOCLUTCH", "MIN_RPM").unwrap_or(0.0).trunc();
    let hi = dt.num("AUTOCLUTCH", "MAX_RPM").unwrap_or(0.0).trunc();
    if lo == 0.0 || hi == 0.0 { (1500.0, 2500.0) } else { (lo, hi) }
}

/// The window moved over the idle. AC1's engine cannot stall, so its cars
/// may keep the clutch half or fully in at idle (54 of 281 looked at: the
/// Porsche 917/30 idles at 2700 with a 1150 - 1650 window); in EVO the
/// clutch drags such an engine under `minimum`, where it makes no power,
/// and the car never leaves the line. All 77 stock cars idle with the
/// clutch open, 9 in 10 with the window starting at 1.09 x the idle or
/// above.
pub fn window_over_idle((lo, hi): (f64, f64), idle: f64, limiter: f64) -> (f64, f64) {
    let from = (idle * 1.1).round();
    if !(idle > 0.0) || lo >= idle {
        return (lo, hi);
    }
    // wide enough to bite gently, and closed well before the limiter
    let hi = (from + (hi - lo).max(500.0)).min(limiter.max(from + 400.0) * 0.9).max(from + 200.0);
    (from, hi.round())
}

#[cfg(test)]
mod response_tests {
    use super::*;
    use crate::ac1::ini::parse;

    fn fields(m: &Msg) -> Vec<(u32, String)> {
        m.fields.iter().map(|x| (x.num, format!("{:?}", x.val))).collect()
    }

    #[test]
    fn downshift_protection_as_ac1() {
        // ks_ferrari_f2004: paddles, ACTIVE 1 OVERREV 1500 LOCK_N 1 -> stock {1, 1500, 1}
        let dt = parse("[GEARBOX]\nSUPPORTS_SHIFTER=0\n[DOWNSHIFT_PROTECTION]\nACTIVE=1\nDEBUG=0\nOVERREV=1500\nLOCK_N=1\n");
        let m = downshift_protection(&dt, false);
        assert_eq!(fields(&m).iter().map(|x| x.0).collect::<Vec<_>>(), vec![1, 3, 4]);
        assert_eq!(m.fields.iter().find(|x| x.num == 3).map(|x| format!("{:?}", x.val)), Some(format!("{:?}", Val::Varint(1500))));
        // ks_ferrari_488_gt3: OVERREV 500 LOCK_N 0
        let dt = parse("[DOWNSHIFT_PROTECTION]\nACTIVE=1\nOVERREV=500\nLOCK_N=0\n");
        assert_eq!(fields(&downshift_protection(&dt, false)).iter().map(|x| x.0).collect::<Vec<_>>(), vec![1, 3]);
        // ACTIVE=0 (5 fleet cars): off
        let dt = parse("[DOWNSHIFT_PROTECTION]\nACTIVE=0\nOVERREV=1000\nLOCK_N=0\n");
        assert!(downshift_protection(&dt, false).fields.is_empty());
        // ks_mazda_miata: H-pattern, never (stock mx5_na: empty)
        assert!(downshift_protection(&dt, true).fields.is_empty());
        // paddles, no section: on, overrev 0, lock N
        assert_eq!(fields(&downshift_protection(&parse(""), false)).iter().map(|x| x.0).collect::<Vec<_>>(), vec![1, 4]);
    }

    #[test]
    fn the_automatic_shifts_before_the_limiter() {
        assert_eq!(up_point(Some(8500.0), 900.0, 8500.0), 8245.0);
        assert_eq!(up_point(Some(7000.0), 900.0, 8500.0), 7000.0);
        assert!((up_point(None, 900.0, 8000.0) - 8000.0 * AUTO_UP_OF_LIMITER).abs() < 1e-9);
    }

    #[test]
    fn the_clutch_is_open_at_idle() {
        // the 917/30, the X-Bow GTX; one that is fine as it is
        assert_eq!(window_over_idle((1150.0, 1650.0), 2700.0, 8500.0), (2970.0, 3470.0));
        assert_eq!(window_over_idle((100.0, 200.0), 1500.0, 7100.0), (1650.0, 2150.0));
        assert_eq!(window_over_idle((1500.0, 2500.0), 900.0, 7000.0), (1500.0, 2500.0));
        // an Indycar's (1200 - 9000, idling at 5000) closes under its limiter
        let (lo, hi) = window_over_idle((1200.0, 9000.0), 5000.0, 12_000.0);
        assert!(lo == 5500.0 && hi <= 10_800.0 && hi > lo);
    }

    #[test]
    fn autoclutch_and_shifter_as_ac1() {
        // ks_mazda_miata 950 / 1250; a zero falls back to AC1's 1500 / 2500
        assert_eq!(autoclutch_window(&parse("[AUTOCLUTCH]\nMIN_RPM=950\nMAX_RPM=1250\n")), (950.0, 1250.0));
        assert_eq!(autoclutch_window(&parse("[AUTOCLUTCH]\nMIN_RPM=0\nMAX_RPM=3000\n")), (1500.0, 2500.0));
        // ks_ferrari_f2004 [AUTO_SHIFTER] wins over ai.ini
        let dt = parse("[AUTO_SHIFTER]\nUP=18500\nDOWN=9000\nSLIP_THRESHOLD=1.1\nGAS_CUTOFF_TIME=0.050\n");
        let ai = parse("[GEARS]\nUP=9000\nDOWN=6000\n");
        assert_eq!(auto_shifter(&dt, &ai), (Some(18500.0), Some(9000.0), Some(1.1), Some(0.05)));
        // no [AUTO_SHIFTER]: ai.ini [GEARS]
        assert_eq!(auto_shifter(&parse(""), &ai).0, Some(9000.0));
    }
}

#[cfg(test)]
mod final_tests {
    use super::*;
    use std::collections::BTreeMap;

    fn data(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn final_drive_from_the_setup_list() {
        let dt = crate::ac1::ini::parse("[GEARS]\nFINAL=9999\n");
        let d = data(&[("setup.ini", "[FINAL_GEAR_RATIO]\nRATIOS=final.rto\n"), ("final.rto", "Short|4.0\nStock|3.8\nVery short|4.2\n")]);
        let (r, note) = final_drive(&dt, &d);
        assert_eq!(r, 3.8);
        assert!(note.unwrap().contains("Stock"));
        // no stock entry: the first
        let d = data(&[("final.rto", "A|3.1\nB|3.5\n")]);
        assert_eq!(final_drive(&dt, &d).0, 3.1);
        // a real FINAL wins
        let dt = crate::ac1::ini::parse("[GEARS]\nFINAL=3.44\n");
        assert_eq!(final_drive(&dt, &d), (3.44, None));
    }
}
