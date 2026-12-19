//! Mechanical damage: the AC1 [DAMAGE] values each car carries, into the EVO
//! fields of the same name. Visual damage (dents, cracked glass) is one
//! game-wide file and the actor's damage parts; the damage-rate assist is a
//! session multiplier. Neither is per car, so neither is written here.
//!
//! AC1 -> EVO (stock twins, docs/FORMATS.md "Damage"):
//! - suspensions.ini [DAMAGE] MIN_VELOCITY / GAIN / MAX_DAMAGE / DEBUG_LOG ->
//!   SuspensionsData f4 SuspensionDamageData {1 minVelocity, 2 gain,
//!   3 maxDamage, 4 debugLog}, unchanged: ks_lamborghini_countach, ae86,
//!   e30, 288 GTO, F40, 935, rx7, Exige V6 Cup and S2000 carry AC1's
//!   40 / 0.0004 / 0.05 / 1. Kunos re-tuned three twins (miata 85 / 0.005 /
//!   0.11, f2004 30 / 0.0006, supra MAX_DAMAGE 0.05 -> 0.025), so the
//!   converter keeps the source's own. A car without the section keeps the
//!   template's (the stock 40 / 0.0004 / 0.05: Kunos gave the sport quattro,
//!   which has none in AC1, exactly that).
//! - drivetrain.ini [DAMAGE] RPM_WINDOW_K -> GearBoxData f20
//!   `damageRpmWindow`: AC1 100 = EVO 100 on mx5_na, F40, 935, supra,
//!   quattro, e30, rx7, Exige, Abarth; no section -> no field (f2004 on
//!   both sides).
//! - engine.ini [DAMAGE] RPM_THRESHOLD -> EngineData f15 `nominal_rpm`
//!   (miata 7700, f2004 20200, F40 7900, ae86 / supra / e30 7500, rx7 8500
//!   equal), TURBO_BOOST_THRESHOLD / TURBO_DAMAGE_K -> f16 / f17 (supra,
//!   rx7, Abarth 1.4 / 5, quattro 1.7 / 5 equal): written by engine.rs with
//!   `nominal_rpm()` below. The threshold may sit below the limiter: AC1
//!   Kunos cars do it (Miura 8550 / 9000, 250F, 718 Spyder RS, 908 LH) and
//!   39 of 84 stock EVO engines have nominal_rpm <= limiter (Countach 7000 /
//!   8000), so it is carried as it is.
//! - aero.ini wing ZONE_FRONT / REAR / LEFT / RIGHT _CL / _CD -> WingData
//!   f16 damage_CL / f15 damage_CD (aero.rs; equal on every twin).
//!
//! Not carried (no proven counterpart): engine [DAMAGE] RPM_DAMAGE_K. EVO's
//! EngineDamageData (EngineData f27: rpmDamageK and a second threshold set)
//! is on 7 of 84 stock engines only, all with the same template values
//! (1.8 or 2.0 / 5 / 7700 or 7800 / 1 / 0.2), and no twin carries AC1's
//! own (F40 4, 288 GTO 3 -> no f27). Engine and gearbox fatigue (EngineData
//! f30..33, GearBoxData f14..17) are EVO-only (1 stock engine, no gearbox).

use anyhow::Result;

use super::pbx::{self, at, f};
use super::Ctx;
use crate::ac1::ini::Ini;
use crate::io::pb::{Msg, Val};

/// A non-negative finite [DAMAGE] value.
fn val(ini: &Ini, key: &str) -> Option<f64> {
    ini.num("DAMAGE", key).filter(|v| v.is_finite() && *v >= 0.0)
}

/// SuspensionDamageData from suspensions.ini [DAMAGE] over the template's
/// (a key the section lacks keeps the template value); None when the
/// section is absent.
pub fn suspension(si: &Ini, tmpl: Option<Msg>) -> Option<Msg> {
    if !si.has("DAMAGE") {
        return None;
    }
    let mut m = tmpl.unwrap_or_default();
    for (num, key) in [(1u32, "MIN_VELOCITY"), (2, "GAIN"), (3, "MAX_DAMAGE")] {
        if let Some(v) = val(si, key) {
            f(&mut m, num, v);
        }
    }
    if let Some(v) = si.num("DAMAGE", "DEBUG_LOG") {
        pbx::b(&mut m, 4, v != 0.0);
    }
    m.fields.sort_by_key(|x| x.num);
    Some(m)
}

/// GearBoxData `damageRpmWindow` = drivetrain.ini [DAMAGE] RPM_WINDOW_K.
pub fn rpm_window(dt: &Ini) -> Option<f64> {
    val(dt, "RPM_WINDOW_K")
}

/// EngineData `nominal_rpm` = engine.ini [DAMAGE] RPM_THRESHOLD, even below
/// the limiter; a missing or nonsensical one (not above idle) -> limiter +
/// 500 (OURS: over-rev damage only past the limiter).
pub fn nominal_rpm(ei: &Ini, idle: f64, limiter: f64) -> f64 {
    ei.num("DAMAGE", "RPM_THRESHOLD").filter(|v| v.is_finite() && *v > idle.max(0.0)).unwrap_or(limiter + 500.0)
}

/// Suspension and gearbox damage (CarData f2.f4, f23.f20); runs after the
/// suspension and drivetrain stages.
pub fn write(c: &mut Ctx) -> Result<()> {
    let si = c.ini("suspensions.ini").clone();
    let dt = c.ini("drivetrain.ini").clone();
    let tmpl = c.cd.sub(2).and_then(|s| s.sub(4));
    let susp = suspension(&si, tmpl);
    let win = rpm_window(&dt);
    let mut parts = Vec::new();
    match &susp {
        Some(m) => {
            let g = |n| pbx::rf(m, n).unwrap_or(0.0);
            parts.push(format!("suspension min velocity {} / gain {} / max {} (AC1)", g(1) as f32, g(2) as f32, g(3) as f32));
            at(&mut c.cd, &[2])?.set(4, Val::Msg(m.clone()));
        }
        None => parts.push("suspension: the template's (no AC1 [DAMAGE])".into()),
    }
    {
        let gb = at(&mut c.cd, &[23])?;
        pbx::fo(gb, 20, win);
        gb.fields.sort_by_key(|x| x.num);
    }
    parts.push(match win {
        Some(w) => format!("gearbox rpm window K {w}"),
        None => "no gearbox damage window".into(),
    });
    let e = c.cd.sub(4).unwrap_or_default();
    if let Some(n) = pbx::rf(&e, 15) {
        let below = if n <= c.d.limiter { " (below the limiter, as AC1)" } else { "" };
        parts.push(format!("engine over-rev from {n:.0} rpm{below}"));
    }
    c.note(format!("physics: damage: {}", parts.join(", ")));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ac1::ini::parse;

    fn stock() -> Msg {
        // the template's (ks_abarth_695_biposto): 40 / 0.0004 / 0.05, no debugLog
        let mut m = Msg::default();
        f(&mut m, 1, 40.0);
        f(&mut m, 2, 0.0004);
        f(&mut m, 3, 0.05);
        m
    }

    fn get(m: &Msg, n: u32) -> Option<f32> {
        m.f32(n)
    }

    #[test]
    fn suspension_takes_the_cars_own() {
        // AC1 ks_mazda_miata suspensions.ini
        let miata = parse("[DAMAGE]\nMIN_VELOCITY=85\nGAIN=0.005\nMAX_DAMAGE=0.11\nDEBUG_LOG=0\n");
        let m = suspension(&miata, Some(stock())).unwrap();
        assert_eq!((get(&m, 1), get(&m, 2), get(&m, 3)), (Some(85.0), Some(0.005), Some(0.11)));
        assert_eq!(m.varint(4), None);
        // AC1 ks_ferrari_f2004
        let f2004 = parse("[DAMAGE]\nMIN_VELOCITY=30\nGAIN=0.0006\nMAX_DAMAGE=0.05\nDEBUG_LOG=1\n");
        let m = suspension(&f2004, Some(stock())).unwrap();
        assert_eq!((get(&m, 1), get(&m, 2), get(&m, 3), m.varint(4)), (Some(30.0), Some(0.0006), Some(0.05), Some(1)));
        // 14 AC1 cars switch it off (60 / 0 / 0): no damage, not the template's
        let off = parse("[DAMAGE]\nMIN_VELOCITY=60\nGAIN=0.0\nMAX_DAMAGE=0.0\nDEBUG_LOG=0\n");
        let m = suspension(&off, Some(stock())).unwrap();
        assert_eq!((get(&m, 2), get(&m, 3)), (Some(0.0), Some(0.0)));
        // AC1 ks_audi_sport_quattro has no section: the template stays
        assert!(suspension(&parse("[FRONT]\nTYPE=STRUT\n"), Some(stock())).is_none());
        // a missing key keeps the template's value
        let m = suspension(&parse("[DAMAGE]\nGAIN=0.0003\n"), Some(stock())).unwrap();
        assert_eq!((get(&m, 1), get(&m, 2), get(&m, 3)), (Some(40.0), Some(0.0003), Some(0.05)));
    }

    #[test]
    fn gearbox_window() {
        assert_eq!(rpm_window(&parse("[GEARBOX]\nCHANGE_UP_TIME=60\n[DAMAGE]\nRPM_WINDOW_K=100\n")), Some(100.0));
        // AC1 ks_ferrari_f2004 has none (and stock EVO f2004 neither)
        assert_eq!(rpm_window(&parse("[GEARBOX]\nCHANGE_UP_TIME=40\n")), None);
    }

    #[test]
    fn over_rev_threshold() {
        // ks_mazda_miata: 7700 over a 7250 limiter (stock mx5_na 7700)
        let miata = parse("[ENGINE_DATA]\nLIMITER=7250\n[DAMAGE]\nTURBO_BOOST_THRESHOLD=1.40\nTURBO_DAMAGE_K=5\nRPM_THRESHOLD=7700\nRPM_DAMAGE_K=1\n");
        assert_eq!(nominal_rpm(&miata, 900.0, 7250.0), 7700.0);
        // ks_lamborghini_miura_sv: 8550 under its 9000 limiter, carried as AC1 has it
        let miura = parse("[DAMAGE]\nRPM_THRESHOLD=8550\nRPM_DAMAGE_K=1\n");
        assert_eq!(nominal_rpm(&miura, 1000.0, 9000.0), 8550.0);
        // none, or not above idle: past the limiter
        assert_eq!(nominal_rpm(&parse("[ENGINE_DATA]\nLIMITER=7000\n"), 900.0, 7000.0), 7500.0);
        assert_eq!(nominal_rpm(&parse("[DAMAGE]\nRPM_THRESHOLD=0\n"), 900.0, 7000.0), 7500.0);
    }
}
