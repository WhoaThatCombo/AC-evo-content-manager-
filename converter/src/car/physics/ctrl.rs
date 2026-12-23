//! AC1 dynamic controllers (`ctrl_*.ini`) -> EVO DynamicControllerData.
//!
//! AC1 controller sections `[CONTROLLER_n]` (INPUT, COMBINATOR ADD / MULT,
//! LUT, FILTER, UP_LIMIT, DOWN_LIMIT) map one to one onto
//! DynamicControllerStageData (1 inputVar, 2 combinatorMode 1 Add / 2 Mult,
//! 3 lut path, 4 filterGain, 5 upLimit, 6 downLimit, 8 constValue). Stock
//! Kunos cars converted that way keep AC1's file names: ks_bmw_m8_competition's
//! rear lock controller stages are `ctrl_single_lockCONTROLLER_<n>.curve`.
//! The input enum is the game's DynamicControllerStageData.Input.
//! Both games evaluate the stages alike (AC1 DynamicController::eval, EVO
//! 20261209 FUN_14267cf20). AC1 numbers them from 0 and stops at the first
//! missing one: Kunos parks unused stages as [CONTROLLER_20] / [CONTROLLER_100]
//! (ks_ferrari_fxx_k, ks_alfa_giulia_qv, ks_mclaren_p1), which never run.

use super::pbx::{self, f, i};
use super::Ctx;
use crate::ac1::ini::Ini;
use crate::io::pb::{Msg, Val};

/// AC1 controller INPUT -> DynamicControllerStageData.Input.
pub fn input_code(name: &str) -> Option<u64> {
    let n = name.trim().to_uppercase().replace(['_', ' '], "");
    Some(match n.as_str() {
        "BRAKE" => 1,
        "GAS" | "THROTTLE" => 2,
        "LATG" => 3,
        "LONG" | "LONGG" => 4,
        "STEER" => 5,
        "SPEEDKMH" | "SPEED" => 6,
        "GEAR" => 7,
        "SLIPANGLEFRONTAVERAGE" | "SLIPANGLEFRONTAVG" => 10,
        "SLIPANGLEREARAVERAGE" | "SLIPANGLEREARAVG" => 11,
        "SLIPANGLEFRONTMAX" => 12,
        "SLIPANGLEREARMAX" => 13,
        "OVERSTEERFACTOR" => 14,
        "REARSPEEDRATIO" => 15,
        "STEERDEG" => 16,
        "CONST" => 17,
        "RPMS" | "RPM" => 18,
        "WHEELSTEERDEG" => 19,
        "LOADSPREADLF" => 20,
        "LOADSPREADRF" => 21,
        "AVGTRAVELREAR" => 22,
        "SUSTRAVELLR" => 23,
        "SUSTRAVELRR" => 24,
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stage {
    pub input: u64,
    pub add: bool,
    pub lut: Vec<(f64, f64)>,
    pub filter: f64,
    pub up: Option<f64>,
    pub down: Option<f64>,
}

/// The controller sections AC1 runs: `<prefix>0`, `<prefix>1`, ... up to the
/// first number without one, in that order.
pub fn sections<'a>(t: &'a Ini, prefix: &'a str) -> impl Iterator<Item = String> + 'a {
    (0..).map(move |n| format!("{prefix}{n}")).take_while(move |s| t.has(s))
}

/// The stages of an AC1 controller file (None when the car has no such file).
/// Stages whose input has no EVO equivalent are dropped with a note; when
/// that leaves nothing to multiply (no ADD stage: CSP's
/// AXLES_DIFFERENCE_ABSOLUTE is the only one of nohesi_realistic_*'s
/// ctrl_awd2.ini) the rest could only answer 0 and is dropped too.
pub fn read(c: &mut Ctx, file: &str, what: &str) -> Option<Vec<Stage>> {
    read_file(c, file, what, false)
}

/// As `read`, but a stage on an input AC1 does not know either (CSP's
/// SCRIPT_n, a typo) stays as AC1 runs it: its table at 0, a constant.
pub fn read_unknown_at_0(c: &mut Ctx, file: &str, what: &str) -> Option<Vec<Stage>> {
    read_file(c, file, what, true)
}

fn read_file(c: &mut Ctx, file: &str, what: &str, unknown_at_0: bool) -> Option<Vec<Stage>> {
    let t = c.data_text(file).map(crate::ac1::ini::parse)?;
    let (out, notes) = stages(&t, &|v| c.lut(v), what, unknown_at_0);
    for n in notes {
        c.note(n);
    }
    Some(out)
}

/// The stages of a parsed controller file, and what to note.
fn stages(t: &Ini, luts: &dyn Fn(&str) -> Vec<(f64, f64)>, what: &str, unknown_at_0: bool) -> (Vec<Stage>, Vec<String>) {
    let mut out = Vec::new();
    let mut notes = Vec::new();
    let mut lost_add = false;
    for s in sections(t, "CONTROLLER_") {
        let s = s.as_str();
        let add = !t.get(s, "COMBINATOR").unwrap_or("ADD").trim().eq_ignore_ascii_case("MULT");
        let input = t.get(s, "INPUT").unwrap_or("").split_whitespace().next().unwrap_or("").to_string();
        let mut lut = t.get(s, "LUT").map(luts).unwrap_or_default();
        let known = input_code(&input).or_else(|| {
            let at_0 = crate::ac1::ini::lut_at(&lut, 0.0).filter(|_| unknown_at_0)?;
            lut = vec![(0.0, at_0)];
            Some(17)
        });
        let Some(code) = known else {
            notes.push(format!("physics: {what} controller input {input} has no EVO equivalent; stage dropped"));
            lost_add |= add;
            continue;
        };
        // a CONST stage reads CONST_VALUE, not a table
        if input_code(&input) == Some(17) {
            lut = vec![(0.0, t.num(s, "CONST_VALUE").unwrap_or(0.0))];
        }
        if lut.is_empty() {
            continue;
        }
        out.push(Stage {
            input: code,
            add,
            lut,
            filter: t.num(s, "FILTER").unwrap_or(0.0),
            up: t.num(s, "UP_LIMIT"),
            down: t.num(s, "DOWN_LIMIT"),
        });
    }
    if lost_add && !out.iter().any(|s: &Stage| s.add) {
        notes.push(format!("physics: {what} controller has no input left to add; not used"));
        out.clear();
    }
    (out, notes)
}

/// Scale a controller's output by `k` (ADD stage values and every limit;
/// MULT factors stay): the clamps are linear, so the output scales exactly.
pub fn scaled(stages: &[Stage], k: f64) -> Vec<Stage> {
    stages.iter().map(|s| Stage {
        lut: if s.add { s.lut.iter().map(|p| (p.0, p.1 * k)).collect() } else { s.lut.clone() },
        up: s.up.map(|v| v * k),
        down: s.down.map(|v| v * k),
        ..s.clone()
    }).collect()
}

/// DynamicControllerData {2 stages} with one `.curve` per stage, named
/// `<prefix><n>.curve`; the curve files are returned for the caller to put.
pub fn message(stages: &[Stage], prefix: &str) -> (Msg, Vec<(String, Vec<u8>)>) {
    let mut dc = Msg::default();
    let mut files = Vec::new();
    for (j, s) in stages.iter().enumerate() {
        let p = format!("{prefix}{j}.curve");
        let mut st = Msg::default();
        i(&mut st, 1, s.input as i64);
        i(&mut st, 2, if s.add { 1 } else { 2 });
        st.set_str(3, &p);
        f(&mut st, 4, s.filter);
        pbx::fo(&mut st, 5, s.up);
        pbx::fo(&mut st, 6, s.down);
        if s.input == 17 {
            f(&mut st, 8, s.lut.first().map(|p| p.1).unwrap_or(0.0));
        }
        dc.push(2, Val::Msg(st));
        files.push((p, pbx::curve(&s.lut)));
    }
    (dc, files)
}

#[cfg(test)]
mod ac1_rules {
    use super::*;

    fn of(ini: &str, unknown_at_0: bool) -> Vec<Stage> {
        stages(&crate::ac1::ini::parse(ini), &|v| crate::ac1::ini::lut(v), "t", unknown_at_0).0
    }

    /// Parked sections after a gap never run (ks_ferrari_fxx_k's
    /// CONTROLLER_20), a CONST stage is its CONST_VALUE
    /// (nohesi_realistic_*'s MULT 3.15; it went over as 0) and a missing
    /// FILTER is 0.
    #[test]
    fn sections_const_and_filter() {
        let s = of("[CONTROLLER_0]\nINPUT=GAS\nCOMBINATOR=ADD\nLUT=(|0=1|1=2|)\n[CONTROLLER_1]\nINPUT=CONST\nCOMBINATOR=MULT\nCONST_VALUE=3.15\nFILTER=0.9\n[CONTROLLER_20]\nINPUT=GAS\nCOMBINATOR=ADD\nLUT=(|0=9|)\n", false);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].input, s[0].filter), (2, 0.0));
        assert_eq!((s[1].input, s[1].add, s[1].lut[0].1), (17, false, 3.15));
    }

    /// An input neither game has: dropped, and the multipliers with it when
    /// it was the only sum; or kept at its table's 0 where asked.
    #[test]
    fn unknown_inputs() {
        let ini = "[CONTROLLER_0]\nINPUT=AXLES_DIFFERENCE_ABSOLUTE\nCOMBINATOR=ADD\nLUT=(|0=20000|1=5|)\n[CONTROLLER_1]\nINPUT=GAS\nCOMBINATOR=MULT\nLUT=(|0=1|1=2|)\n";
        assert!(of(ini, false).is_empty());
        let s = of(ini, true);
        assert_eq!((s.len(), s[0].input, s[0].lut[0].1), (2, 17, 20000.0));
    }
}
