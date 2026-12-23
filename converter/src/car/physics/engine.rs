//! Engine: torque curve, coast, throttle, limiter, idle, inertia, turbos and
//! their boost controllers.
//!
//! - `powerCurve` is AC1's power.lut as it is (rpm -> N m): stock
//!   ks_mazda_mx5_na's HEADER_POWER_NA16 peaks at 135 N m / 5500 like AC1
//!   ks_mazda_miata's power.lut.
//! - `minimum`, `limiter`, `limiterCycles`, `inertia` are MINIMUM, LIMITER,
//!   LIMITER_HZ, INERTIA ([ENGINE_DATA]); `nominal_rpm` is [DAMAGE]
//!   RPM_THRESHOLD (mx5_na 7700 = AC1 7700), even below the limiter; the
//!   turbo damage pair is TURBO_BOOST_THRESHOLD / TURBO_DAMAGE_K (damage.rs).
//! - Turbos (TurboData) keep AC1's [TURBO_n] names: MAX_BOOST, WASTEGATE,
//!   LAG_UP / LAG_DN, REFERENCE_RPM -> rpm_Ref, GAMMA -> gamma_Rpm and
//!   gamma_Gas (quattro: AC1 1.8 / 1.03 -> EVO 1.8 / 1.04). The engine's
//!   `max_turbo_boost` (34, which the engine step does not read) is the
//!   turbos' summed boost: f40_lm 2.6 = 2 x 1.3.
//! - Boost controllers, alike in both games (AC1 Engine::stepTurbos, EVO
//!   20261209 FUN_14262f5a0 / FUN_14277abf0): ctrl_turbo<n>.ini's output
//!   replaces MAX_BOOST (stock turbos with one often have no max_boost at
//!   all) -> turbo controllers (25), ctrl_wastegate<n>.ini's replaces
//!   WASTEGATE -> wastegate controllers (26); the wastegate caps the boost
//!   (0 = no cap) and the turbos' boosts add up. Stage inputs are the
//!   game's enum (DynamicControllerStageData.Input: 18 RPMS, 2 Gas, 6
//!   Speed, 7 Gear, 17 Const, ...).
//!   Lag is the same keep factor on both sides: AC1 (Engine::loadINI) and
//!   EVO's engine loader both turn it into a rate of (1 - lag) x 1.3333 /
//!   0.003 per second, so it is carried as it is (AC1 ferrari_f40 LAG_DN /
//!   LAG_UP 0.985 / 0.9965 -> stock ks_ferrari_f40_lm 0.985 / 0.997).
//! - Idle and coast. AC1 holds the idle itself (below MINIMUM the engine
//!   gives at least 15 N m) and its engine braking is zero at MINIMUM:
//!   coast = c1 (rpm - MINIMUM) - c2 (rpm - MINIMUM)^2 with c1 = -TORQUE /
//!   ((1 - NON_LINEARITY) RPM - MINIMUM), c2 = TORQUE / (NON_LINEARITY RPM)^2
//!   (Engine::loadCoastSettings). EVO has no idle control: at or under
//!   EngineData `minimum` its engine step gives -0.05 x rpm, above it
//!   power x gas + coast x (1 - gas) with the coast curve SIGNED, so the
//!   idle is where the coast curve crosses zero. Every stock combustion
//!   engine (all 74) has that shape: a positive hump under the idle, zero
//!   there, drag above, and `minimum` near half the idle (mx5_na: 500, zero
//!   at 1050; f40_lm 500 / 1000; f2004 2000 / 4000 = AC1's MINIMUM 4000).
//!   Ours: a hump of 0.25 x peak torque (20 .. 50 N m; stock median 35)
//!   under AC1's MINIMUM, zero at MINIMUM, AC1's own coast above it to 1.2 x
//!   the limiter; `minimum` = max(MINIMUM / 2, min(500, 0.8 MINIMUM)). The
//!   old curve (0 at 0 rpm, -TORQUE x rpm / RPM, `minimum` = MINIMUM) left
//!   the engine to sink to the stall line at idle and braked harder than
//!   AC1 low in the revs (mx5 at 3000 rpm: 26.9 against AC1's 21.8 N m).
//!   A coast .lut (AC1 itself ignores one) is kept above MINIMUM, negated
//!   when positive.
//! - No throttle lag (EngineData 40 / 41): AC1 has none, and neither do
//!   the twins mx5_na, ae86, f40_lm, f2004; the donor's 0.975 / 0.955 went.
//! - LIMITER_HZ 0 / missing: AC1 cuts for 50 steps (150 ms); 7 Hz is the
//!   nearest the game's (1000 / Hz) / 3 steps gets (47).

use anyhow::Result;

use super::pbx::{self, at, f, i};
use super::Ctx;
use crate::io::pb::{Msg, Val};

use super::ctrl::Stage;

/// AC1 `ctrl_turbo<n>.ini` / `ctrl_wastegate<n>.ini` (absent -> no controller).
fn controller(c: &mut Ctx, what: &str, n: usize) -> Vec<Stage> {
    super::ctrl::read(c, &format!("ctrl_{what}{n}.ini"), &format!("{what} {n}")).unwrap_or_default()
}

/// A boost controller's steady output at `rpm`, full throttle, in `gear`
/// when given, else with its other inputs at each stage's maximum.
fn steady(stages: &[Stage], rpm: f64, gear: Option<f64>) -> f64 {
    let mut v = 0.0;
    for s in stages {
        let x = match s.input {
            18 => pbx::lerp_lut(&s.lut, rpm),
            2 => pbx::lerp_lut(&s.lut, 1.0),
            7 if gear.is_some() => pbx::lerp_lut(&s.lut, gear.unwrap_or(0.0)),
            17 => s.lut.first().map(|p| p.1).unwrap_or(0.0),
            _ => s.lut.iter().fold(0.0f64, |a, p| a.max(p.1)),
        };
        if s.add { v += x } else { v *= x }
        // the stage's limits (both 0: none)
        let (up, down) = (s.up.unwrap_or(0.0), s.down.unwrap_or(0.0));
        if up != 0.0 || down != 0.0 {
            v = if v > up { up } else { v.max(down) };
        }
    }
    v.max(0.0)
}

#[derive(Clone, Default, PartialEq)]
struct Turbo {
    max_boost: f64,
    wastegate: f64,
    lag_up: f64,
    lag_dn: f64,
    ref_rpm: f64,
    gamma: f64,
    adjustable: bool,
    /// the setup's default turbo level (0..1) of an adjustable turbo
    level: f64,
    stages: Vec<Stage>,
    wastegate_stages: Vec<Stage>,
}

impl Turbo {
    /// Steady boost at full throttle and full lag settling, in `gear` (the
    /// controllers' Gear input) when given, else at each stage's maximum.
    fn boost(&self, rpm: f64, gear: Option<f64>) -> f64 {
        let spool = if self.ref_rpm > 0.0 { (rpm / self.ref_rpm).max(0.0).powf(self.gamma.max(0.1)).min(1.0) } else { 1.0 };
        let target = if self.stages.is_empty() { self.max_boost } else { steady(&self.stages, rpm, gear) };
        let wastegate = if self.wastegate_stages.is_empty() { self.wastegate } else { steady(&self.wastegate_stages, rpm, gear) };
        // the game caps an adjustable turbo at wastegate x level (setup.rs)
        let cap = if self.adjustable { wastegate * self.level } else { wastegate };
        (target * spool).min(if wastegate > 0.0 { cap } else { f64::MAX }).max(0.0)
    }
}

pub fn write(c: &mut Ctx) -> Result<()> {
    let ei = c.ini("engine.ini").clone();
    let power_file = ei.get("HEADER", "POWER_CURVE").unwrap_or("power.lut").to_string();
    let mut torque = c.lut(&power_file);
    torque.retain(|p| p.0.is_finite() && p.1.is_finite());
    torque.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    if torque.len() < 2 || torque.iter().all(|p| p.1 <= 0.0) {
        // ohyeah2389_t180_fumee: power.lut `0 | 0`, its turbine driven by
        // script.lua / script_customdrivetrain.lua (CSP); EVO runs no scripts
        let scripts: Vec<&str> = c.car.data.keys().filter(|k| k.starts_with("script") && k.ends_with(".lua")).map(|k| k.as_str()).collect();
        if let Some(first) = scripts.first() {
            let more = if scripts.len() > 1 { format!(" and {} more", scripts.len() - 1) } else { String::new() };
            anyhow::bail!("engine.ini POWER_CURVE {power_file} has no torque: the car's power comes from its CSP script ({first}{more}), which EVO cannot run");
        }
        if torque.len() < 2 {
            anyhow::bail!("engine.ini POWER_CURVE {power_file}: no usable torque curve");
        }
    }
    let peak = torque.iter().fold(0.0f64, |a, p| a.max(p.1));
    let idle = ei.num("ENGINE_DATA", "MINIMUM").filter(|v| *v > 100.0).unwrap_or(900.0);
    let limiter = match ei.num("ENGINE_DATA", "LIMITER").filter(|v| *v > idle) {
        Some(l) => l,
        None => {
            let l = torque.iter().filter(|p| p.1 > 0.05 * peak).map(|p| p.0).fold(0.0, f64::max) - 200.0;
            c.note(format!("physics: engine.ini has no limiter; {l:.0} rpm (where the torque curve ends)"));
            l
        }
    };
    // turbos
    let mut turbos = Vec::new();
    let level = ei.num("ENGINE_DATA", "DEFAULT_TURBO_ADJUSTMENT").filter(|v| *v > 0.0).map(|v| if v <= 1.0 { v } else { v / 100.0 }).unwrap_or(1.0).min(1.0);
    for n in 0..64 {
        let s = format!("TURBO_{n}");
        if !ei.has(&s) {
            continue;
        }
        let mb = ei.num(&s, "MAX_BOOST").unwrap_or(0.0);
        let stages = controller(c, "turbo", n);
        let wastegate_stages = controller(c, "wastegate", n);
        turbos.push(Turbo {
            max_boost: mb,
            wastegate: ei.num(&s, "WASTEGATE").unwrap_or(0.0).max(0.0),
            lag_up: ei.num(&s, "LAG_UP").unwrap_or(0.99),
            lag_dn: ei.num(&s, "LAG_DN").unwrap_or(0.99),
            ref_rpm: ei.num(&s, "REFERENCE_RPM").unwrap_or(3000.0),
            gamma: ei.num(&s, "GAMMA").unwrap_or(2.0),
            adjustable: ei.num(&s, "COCKPIT_ADJUSTABLE").unwrap_or(0.0) > 0.0,
            level,
            stages,
            wastegate_stages,
        });
    }
    let read = turbos.len();
    let turbos = few_enough(turbos);
    if turbos.len() < read {
        c.note(format!("physics: {read} turbos: twins put together as {}", turbos.len()));
    }
    let mut turbos = turbos;
    c.d.torque = torque.clone();
    c.d.idle = idle;
    c.d.limiter = limiter;
    c.d.turbo = !turbos.is_empty();
    c.d.turbo_adjustable = turbos.iter().any(|t| t.adjustable);
    // A Gear (7) stage is evaluated per gear value: ks_ferrari_488_gtb has
    // a turbo per gear (Mult 0.5 in its gear, 0 elsewhere), so only one
    // boosts at a time; every stage at its maximum ran all 8 at once (1105 kW
    // reported for a 492 kW car). The boost per rpm is the best gear's.
    let by_gear = turbos.iter().any(|t| t.stages.iter().any(|s| s.input == 7));
    let gears: Vec<Option<f64>> = if by_gear { (0..10).map(|g| Some(g as f64)).collect() } else { vec![None] };
    let mut boost = Vec::new();
    let mut r = 0.0;
    while r <= limiter + 1000.0 {
        let b = gears.iter().map(|&g| turbos.iter().map(|t| t.boost(r, g)).sum::<f64>()).fold(0.0f64, f64::max);
        boost.push((r, b));
        r += 250.0;
    }
    c.d.boost = boost;
    // curves
    let e_cd = c.cd.sub(4).unwrap_or_default();
    let path_of = |num: u32, file: &str| e_cd.str(num).unwrap_or_else(|| format!("{}\\data\\{file}", c.base));
    let p_power = path_of(2, "header_power.curve");
    let p_coast = path_of(3, "coast.curve");
    let p_throttle = path_of(14, "throttle.curve");
    c.put(&p_power, pbx::curve(&torque));
    let coast = coast_curve(c, &ei, idle, limiter, peak);
    c.put(&p_coast, pbx::curve(&coast));
    let throttle: Vec<(f64, f64)> = c.data_text("throttle.lut").map(crate::ac1::ini::lut).filter(|l| l.len() >= 2).map(|l| {
        // AC1 throttle.lut: pedal % -> throttle % (0..100); a 0..1 table is scaled
        let s = if l.iter().all(|p| p.0 <= 1.0 && p.1 <= 1.0) { 100.0 } else { 1.0 };
        l.iter().map(|p| (p.0 * s, p.1 * s)).collect()
    }).unwrap_or_else(|| vec![(0.0, 0.0), (100.0, 100.0)]);
    c.put(&p_throttle, pbx::curve(&throttle));
    // EngineData (CarData f4; the .carengine is written from it)
    let base = c.base.clone();
    let id = c.id.clone();
    let mut ctrl_files: Vec<(String, Vec<u8>)> = Vec::new();
    let e = at(&mut c.cd, &[4])?;
    e.remove(51);
    f(e, 1, ei.num("ENGINE_DATA", "INERTIA").filter(|v| *v > 0.0).unwrap_or(0.12));
    e.set_str(2, &p_power);
    e.set_str(3, &p_coast);
    e.remove(4);
    i(e, 5, evo_minimum(idle).round() as i64);
    i(e, 6, limiter.round() as i64);
    i(e, 7, ei.num("ENGINE_DATA", "LIMITER_HZ").filter(|v| *v >= 0.5).unwrap_or(7.0).round() as i64);
    e.set_str(14, &p_throttle);
    f(e, 15, super::damage::nominal_rpm(&ei, idle, limiter));
    pbx::fo(e, 16, ei.num("DAMAGE", "TURBO_BOOST_THRESHOLD"));
    pbx::fo(e, 17, ei.num("DAMAGE", "TURBO_DAMAGE_K"));
    // 40 / 41 throttle_lag_up / _dn: the donor's (0.975 / 0.955) slowed
    // every converted throttle; AC1 has no throttle lag (nor have the
    // twins mx5_na, ae86, f40_lm, f2004)
    for n in [24u32, 25, 26, 29, 34, 40, 41] {
        e.remove(n);
    }
    let any_ctrl = turbos.iter().any(|t| !t.stages.is_empty());
    let any_wastegate = turbos.iter().any(|t| !t.wastegate_stages.is_empty());
    for (k, t) in turbos.iter().enumerate() {
        let mut m = Msg::default();
        f(&mut m, 1, t.max_boost);
        f(&mut m, 2, t.lag_up);
        f(&mut m, 3, t.lag_dn);
        f(&mut m, 4, t.ref_rpm);
        f(&mut m, 5, t.gamma);
        f(&mut m, 6, t.gamma);
        f(&mut m, 7, t.wastegate);
        pbx::b(&mut m, 8, t.adjustable);
        e.push(24, Val::Msg(m));
        e.push(29, Val::Bytes(format!("{base}\\data\\{id}{k}.turbo").into_bytes()));
        // controllers pair with turbos by index: when any turbo has one,
        // every turbo gets one (a constant MAX_BOOST stage for the others)
        for (num, what, any, own, value) in [(25u32, "turbo", any_ctrl, &t.stages, t.max_boost), (26, "wastegate", any_wastegate, &t.wastegate_stages, t.wastegate)] {
            if !any {
                continue;
            }
            let konst = [Stage { input: 17, add: true, lut: vec![(0.0, value)], filter: 0.99, up: None, down: None }];
            let stages: &[Stage] = if own.is_empty() { &konst } else { own };
            let (dc, files) = super::ctrl::message(stages, &format!("{base}\\data\\ctrl_{what}{k}_controller"));
            ctrl_files.extend(files);
            e.push(num, Val::Msg(dc));
        }
    }
    if !turbos.is_empty() {
        // the most the turbos give together at full setup level
        let full: Vec<Turbo> = turbos.into_iter().map(|t| Turbo { level: 1.0, ..t }).collect();
        let most = c.d.boost.iter().flat_map(|p| gears.iter().map(|&g| full.iter().map(|t| t.boost(p.0, g)).sum::<f64>())).fold(0.0f64, f64::max);
        f(e, 34, most);
        turbos = full;
    }
    e.fields.sort_by_key(|x| x.num);
    for (p, b) in ctrl_files {
        c.put(&p, b);
    }
    let (pk, at_rpm) = super::check::peak_power(&c.d);
    // the peak with boost, as the power figure (`peak` is the AC1 power.lut's,
    // before boost: the 488 GTB read 266 N m against its 760)
    let boosted = super::check::peak_torque(&c.d).0;
    let base = if turbos.is_empty() || (boosted - peak).abs() < 1.0 { String::new() } else { format!(" ({peak:.0} before boost)") };
    c.note(format!("physics: engine {boosted:.0} N m peak{base}, {:.0} kW at {at_rpm:.0} rpm, idle {idle:.0}, limiter {limiter:.0}, {} turbo(s)", pk / 1000.0, turbos.len()));
    Ok(())
}

/// More turbos than any stock car's: the ks_ferrari_488_gtb has ten, a pair
/// a gear (its last, for 5th up, had been left behind: no boost there). Two
/// that are the same in everything are one with twice the pressure, exactly:
/// the spool runs on the throttle and the revs alone.
fn few_enough(t: Vec<Turbo>) -> Vec<Turbo> {
    const MOST: usize = 8;
    if t.len() <= MOST {
        return t;
    }
    let mut out: Vec<(Turbo, f64)> = Vec::new();
    for t in t {
        match out.iter_mut().find(|o| o.0 == t) {
            Some(o) => o.1 += 1.0,
            None => out.push((t, 1.0)),
        }
    }
    out.into_iter().map(|(t, k)| Turbo {
        max_boost: t.max_boost * k,
        wastegate: t.wastegate * k,
        stages: super::ctrl::scaled(&t.stages, k),
        wastegate_stages: super::ctrl::scaled(&t.wastegate_stages, k),
        ..t
    }).collect()
}

/// EVO EngineData `minimum` for AC1's idle (MINIMUM): under it the game's
/// engine has no torque of its own, so it sits well below the idle, as on
/// stock cars (about half: mx5_na 500 under 1050, f2004 2000 under 4000).
pub fn evo_minimum(idle: f64) -> f64 {
    (0.5 * idle).max((0.8 * idle).min(500.0))
}

/// AC1's engine braking at `rpm` (Engine::loadCoastSettings + step): zero up
/// to MINIMUM (`idle`), then c1 (rpm - idle) - c2 (rpm - idle)^2, negative.
pub fn ac1_coast(torque: f64, ref_rpm: f64, nl: f64, idle: f64, rpm: f64) -> f64 {
    if rpm <= idle {
        return 0.0;
    }
    let lin = (1.0 - nl) * ref_rpm - idle;
    // a reference under the idle makes AC1's c1 positive (the engine drives
    // itself); the drag through 0 rpm instead
    let c1 = if lin > 1.0 { -torque / lin } else if nl < 1.0 { -torque / ref_rpm.max(1.0) } else { 0.0 };
    let q = nl * ref_rpm;
    let c2 = if q > 0.0 { torque / (q * q) } else { 0.0 };
    let x = rpm - idle;
    c1 * x - c2 * x * x
}

/// The positive hump under the idle that holds an EVO engine there: zero
/// at 0 rpm and at the idle, `h` N m at half the idle.
fn idle_hump(idle: f64, peak: f64) -> Vec<(f64, f64)> {
    let h = (0.25 * peak).clamp(20.0, 50.0);
    vec![(0.0, 0.0), (0.25 * idle, 0.5 * h), (0.5 * idle, h), (0.8 * idle, 0.5 * h), (idle, 0.0)]
}

fn coast_curve(c: &mut Ctx, ei: &crate::ac1::ini::Ini, idle: f64, limiter: f64, peak: f64) -> Vec<(f64, f64)> {
    let mut out = idle_hump(idle, peak);
    let mode = ei.get("HEADER", "COAST_CURVE").unwrap_or("FROM_COAST_REF").trim().to_uppercase();
    if mode != "FROM_COAST_REF" && mode != "FROM_COAST_DATA" {
        let file = ei.get("COAST_CURVE", "FILENAME").map(|s| s.to_string()).unwrap_or_else(|| mode.to_lowercase());
        let l = c.lut(&file);
        if l.len() >= 2 {
            let sign = if l.iter().map(|p| p.1).sum::<f64>() > 0.0 { -1.0 } else { 1.0 };
            out.extend(l.iter().filter(|p| p.0 > idle).map(|p| (p.0, (p.1 * sign).min(0.0))));
            return out;
        }
    }
    let rpm = ei.num("COAST_REF", "RPM").filter(|v| *v > 0.0).unwrap_or(limiter);
    let tq = ei.num("COAST_REF", "TORQUE").filter(|v| *v > 0.0).unwrap_or(40.0);
    let nl = ei.num("COAST_REF", "NON_LINEARITY").unwrap_or(0.0).clamp(0.0, 1.0);
    let top = (limiter * 1.2).max(rpm).max(idle * 2.0);
    let n = 12;
    for k in 1..=n {
        let r = idle + (top - idle) * k as f64 / n as f64;
        out.push((r, ac1_coast(tq, rpm, nl, idle, r)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ctrl_turbo<n> stands in for MAX_BOOST and ctrl_wastegate<n> for
    /// WASTEGATE, neither capped by the ini value: ks_porsche_962c_longtail
    /// makes 0.5 bar at 2500 rpm where its engine.ini alone reads 0.9.
    #[test]
    fn boost_controllers_replace() {
        let st = |lut: &[(f64, f64)]| vec![Stage { input: 18, add: true, lut: lut.to_vec(), filter: 0.0, up: None, down: None }];
        let t = Turbo { max_boost: 1.4, ref_rpm: 2000.0, gamma: 1.0, wastegate: 0.9, level: 1.0, ..Default::default() };
        assert_eq!(t.boost(2500.0, None), 0.9);
        let w = Turbo { wastegate_stages: st(&[(0.0, 0.5), (3000.0, 0.5), (4000.0, 1.2)]), ..t.clone() };
        assert_eq!((w.boost(2500.0, None), w.boost(5000.0, None)), (0.5, 1.2));
        let m = Turbo { stages: st(&[(0.0, 1.8)]), wastegate: 0.0, ..t };
        assert_eq!(m.boost(2500.0, None), 1.8);
    }

    #[test]
    fn ten_turbos_become_five_of_the_same_boost() {
        let of = |gear: f64| Turbo {
            max_boost: 1.4, wastegate: 0.69, ref_rpm: 1500.0, gamma: 2.5, level: 1.0,
            stages: vec![
                Stage { input: 18, add: true, lut: vec![(0.0, 0.0), (6000.0, 1.28)], filter: 0.99, up: Some(10000.0), down: Some(0.0) },
                Stage { input: 7, add: false, lut: vec![(gear - 1.0, 0.0), (gear, 0.5), (gear + 1.0, 0.0)], filter: 0.99, up: Some(10000.0), down: Some(0.0) },
            ],
            ..Default::default()
        };
        let all: Vec<Turbo> = (1..=5).flat_map(|g| [of(g as f64), of(g as f64)]).collect();
        let few = few_enough(all.clone());
        assert_eq!(few.len(), 5);
        let sum = |t: &[Turbo], g: f64| t.iter().map(|t| t.boost(5000.0, Some(g))).sum::<f64>();
        for g in 1..=5 {
            assert!((sum(&all, g as f64) - sum(&few, g as f64)).abs() < 1e-9 && sum(&few, g as f64) > 1.0);
        }
        assert_eq!(few_enough(all[..6].to_vec()).len(), 6);
    }

    #[test]
    fn coast_is_ac1s_above_the_idle() {
        // AC1 ks_mazda_miata: COAST_REF RPM 7250 TORQUE 65, MINIMUM 850
        assert_eq!(ac1_coast(65.0, 7250.0, 0.0, 850.0, 850.0), 0.0);
        assert!((ac1_coast(65.0, 7250.0, 0.0, 850.0, 7250.0) + 65.0).abs() < 1e-9);
        // half way: half the torque (the old curve through 0 rpm gave 36.3)
        assert!((ac1_coast(65.0, 7250.0, 0.0, 850.0, 4050.0) + 32.5).abs() < 1e-9);
        // ks_ferrari_f2004: 100 at 19000 over MINIMUM 4000
        assert!((ac1_coast(100.0, 19000.0, 0.0, 4000.0, 19000.0) + 100.0).abs() < 1e-9);
        // NON_LINEARITY > 0: AC1 sizes c1 and c2 each on its own, so the sum
        // passes TORQUE before RPM (kept: that is how AC1 brakes)
        let q = ac1_coast(60.0, 7000.0, 0.5, 1000.0, 7000.0);
        assert!(q < -60.0 && q.is_finite());
    }

    #[test]
    fn idle_is_where_the_coast_crosses_zero() {
        // AC1 ks_mazda_miata: MINIMUM 850, peak 135 N m -> a 33.75 N m hump
        let h = idle_hump(850.0, 135.0);
        assert_eq!(h.last(), Some(&(850.0, 0.0)));
        assert!((h.iter().map(|p| p.1).fold(0.0, f64::max) - 33.75).abs() < 1e-9);
        assert!(h.iter().all(|p| p.1 >= 0.0));
        // EVO minimum well under the idle: stock mx5_na 500, f40_lm 500, f2004 2000
        assert_eq!(evo_minimum(850.0), 500.0);
        assert_eq!(evo_minimum(1000.0), 500.0);
        assert_eq!(evo_minimum(4000.0), 2000.0);
        assert_eq!(evo_minimum(600.0), 480.0);
    }
}
