//! Analogue needles (requirements car-animations-needles.md):
//! `analog_instruments.ini` -> `.caranalogicsystem`.
//!
//! # The convention (checked on the calibration twins)
//!
//! AC1 turns a needle node about its own local Z by the instrument angle;
//! the stock EVO needle bone sits at the same node frame and turns about
//! `Axis_Z` by the LUT degrees with the same sign. ks_mazda_miata's
//! ARROW_RPM node axes (rows) x (-0.707, -0.694, -0.135), z (0, -0.191,
//! 0.982) at (0.414, 0.777, 0.348) are exactly ks_mazda_mx5_na's ARROW_RPM
//! bone, and the AC1 rpm LUT (1000=24 | 6000=206 | 7000=237 | 8000=268) is the
//! stock LUT; `analog_speed_curve.lut` (220 km/h = 266) is the stock speed
//! LUT (220 = 267). So: one bone at the node, Axis_Z, the AC1 degrees.
//!
//! # From AC1
//!
//! Per section: OBJECT_NAME, LUT (inline) or ZERO + (value - MIN_VALUE) x
//! STEP; `analog_speed_curve.lut` / `analog_rpm_curve.lut` /
//! `analog_turbo_curve.lut` files replace the speed / rpm / turbo mapping
//! (rpm: 8 cars of the 399-car fleet survey, all mods). Channels: RPM_INDICATOR rpm, SPEED_INDICATOR
//! speed_kmh, FUEL_INDICATOR fuel_liters, WATER_TEMP water_temperature_c,
//! OIL_TEMP oil_temperature_c, OIL_PRESSURE oil_pressure_bar,
//! TURBO_INDICATOR turbo_pressure_bar (only with a turbo: a boost gauge
//! without one is dropped), PLACE_HOLDER_n place_holder (AC1 parks these at
//! ZERO while running: LUT 0 -> 0, 1 -> ZERO, value 1 with the ignition on).
//!
//! Sampling ranges (ours): rpm 0 .. 1.15 x limiter, speed 0 .. 400 km/h,
//! fuel 0 .. MAX_FUEL, temperatures 0 .. 160 C, boost 0 .. 1.3 x MAX_BOOST,
//! oil pressure 0 .. 10 bar; 9 points per ZERO / STEP needle.
//!
//! # From the CSP config
//!
//! `[ANALOG_INDICATOR_...]` sections of the car's CSP config (`csp_specs`;
//! 116 of the 399 installed cars, 576 sections) add needles or replace the
//! `analog_instruments.ini` one on the same node (the CSP configs shipped for
//! Kunos cars turn PLACE_HOLDER oil gauges into live ones). Keys (fleet
//! counts): NAME / OBJECT_NAME the node; INPUT (mods also write BIND_TO) the
//! channel; the value passes INPUT_MIN / INPUT_MAX (clamp), INPUT_MULT,
//! INPUT_ADD, INPUT_LUT, then maps to degrees by LUT (258), else by RANGE /
//! START over LOWER_BOUND .. UPPER_BOUND (new style, UPPER 1 by default),
//! else by ZERO + (value - MIN_VALUE) x STEP (original style, MAX_VALUE
//! clamps). Same node frame and sign as `analog_instruments.ini`: of the
//! 65 nodes both files drive, the same live channel has the same sign
//! (ddm_mugen_civic_ek9 rpm 8000 = 193 / 192, nohesi_bmw_1m_e82 STEP 0.0335 /
//! 0.032, ...). Clock hands with no mapping sweep 360 degrees over 12 h /
//! 60 min / 60 s (stock clocks: 0 = 0 | 12 = 360), and RANGE on a clock
//! input without UPPER_BOUND spans those (nohesi_porsche_992_gt3_adro
//! seconds: START 180, RANGE 360). Left out: inputs EVO has
//! no gauge for (G_FORCE, GAS, STEER, ENGINE_POWER), POS_OFFSET / SCALE
//! movers, lag / G_FACTOR wobble, ACTIVE = 0.

use std::collections::BTreeMap;

use crate::ac1::ini::{self, Ini};
use crate::car::fx::CspSection;
use crate::car::animparts::Needle;
use crate::io::pb::{Msg, Val};

/// One convertible AC1 needle.
pub struct NeedleSpec {
    pub section: String,
    pub object: String,
    /// CarAnalogicSystemData field
    pub field: u32,
    /// (value, degrees)
    pub lut: Vec<(f64, f64)>,
    pub clock: bool,
    pub channel: String,
}

fn channel(sec: &str) -> Option<(u32, &'static str)> {
    let s = sec.to_uppercase();
    Some(if s.starts_with("RPM") {
        (1, "rpm")
    } else if s.starts_with("SPEED") {
        (3, "speed_kmh")
    } else if s.starts_with("FUEL") {
        (4, "fuel_liters")
    } else if s.starts_with("WATER") {
        (9, "water_temperature_c")
    } else if s.starts_with("OIL_TEMP") {
        (10, "oil_temperature_c")
    } else if s.starts_with("OIL_PRESS") {
        (7, "oil_pressure_bar")
    } else if s.starts_with("TURBO") || s.starts_with("BOOST") {
        (8, "turbo_pressure_bar")
    } else if s.starts_with("PLACE_HOLDER") {
        (12, "place_holder")
    } else {
        return None;
    })
}

pub fn specs(ai: &Ini, data: &BTreeMap<String, String>, notes: &mut Vec<String>) -> Vec<NeedleSpec> {
    let eng = ini::parse(data.get("engine.ini").map(|s| s.as_str()).unwrap_or(""));
    let car = ini::parse(data.get("car.ini").map(|s| s.as_str()).unwrap_or(""));
    let limiter = eng.num("ENGINE_DATA", "LIMITER").unwrap_or(8000.0).max(1000.0);
    let turbo = eng.names().any(|n| n.starts_with("TURBO_"));
    let boost = eng.with_prefix("TURBO_").filter_map(|(_, kv)| kv.get("MAX_BOOST").and_then(|v| ini::num_of(v))).fold(0.0f64, f64::max).max(1.0);
    let tank = car.num("FUEL", "MAX_FUEL").unwrap_or(60.0).max(10.0);
    let mut out = Vec::new();
    for (sec, kv) in ai.sections.iter() {
        let Some((field, ch)) = channel(sec) else { continue };
        // AC1 falls back to ARROW_RPM / ARROW_SPEED when the rpm / speed
        // section names no object (181 such sections in the fleet survey)
        let default = match sec.to_uppercase().as_str() {
            "RPM_INDICATOR" => Some("ARROW_RPM"),
            "SPEED_INDICATOR" => Some("ARROW_SPEED"),
            _ => None,
        };
        let Some(obj) = kv.get("OBJECT_NAME").map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
            .or(default.map(String::from)) else { continue };
        if field == 8 && !turbo {
            notes.push(format!("needle [{sec}] {obj}: a boost gauge on a car without a turbo - left out"));
            continue;
        }
        let num = |k: &str, d: f64| kv.get(k).and_then(|v| ini::num_of(v)).unwrap_or(d);
        let (zero, step, min) = (num("ZERO", 0.0), num("STEP", 1.0), num("MIN_VALUE", 0.0));
        let file_lut = match field {
            1 => data.get("analog_rpm_curve.lut"),
            3 => data.get("analog_speed_curve.lut"),
            8 => data.get("analog_turbo_curve.lut"),
            _ => None,
        }.map(|t| ini::lut(t)).filter(|l| l.len() >= 2);
        let inline = kv.get("LUT").map(|t| ini::lut(t)).filter(|l| l.len() >= 2);
        let lut: Vec<(f64, f64)> = if field == 12 {
            vec![(0.0, 0.0), (1.0, zero)]
        } else if let Some(l) = inline.or(file_lut) {
            l
        } else {
            let hi = match field {
                1 => limiter * 1.15,
                3 => 400.0,
                4 => tank,
                7 => 10.0,
                8 => boost * 1.3,
                _ => 160.0,
            };
            let lo = min.min(hi - 1.0);
            (0..=8).map(|k| {
                let v = lo + (hi - lo) * k as f64 / 8.0;
                (v, zero + (v - min) * step)
            }).collect()
        };
        out.push(NeedleSpec { section: sec.clone(), object: obj, field, lut, clock: false, channel: ch.to_string() });
    }
    out
}

/// The CSP INPUT (or BIND_TO) -> (CarAnalogicSystemData field, channel).
fn csp_channel(input: &str) -> Option<(u32, &'static str)> {
    Some(match input.trim().to_uppercase().as_str() {
        "RPM" => (1, "rpm"),
        "SPEED" | "SPEED_WHEELS" => (3, "speed_kmh"),
        "FUEL" => (4, "fuel_liters"),
        "OIL_PRESSURE" | "OIL" => (7, "oil_pressure_bar"),
        "TURBO" | "TURBO_BOOST" => (8, "turbo_pressure_bar"),
        "WATER_TEMP" | "WATER_TEMPERATURE" => (9, "water_temperature_c"),
        "OIL_TEMP" | "OIL_TEMPERATURE" => (10, "oil_temperature_c"),
        "TIME_HOURS" => (13, "hours"),
        "TIME_MINUTES" => (14, "minutes"),
        "TIME_SECONDS" => (15, "seconds"),
        "BATTERY" => (16, "battery_v"),
        _ => return None,
    })
}

/// The car facts the sampling ranges need.
struct Ranges {
    limiter: f64,
    turbo: bool,
    boost: f64,
    tank: f64,
}

fn ranges(data: &BTreeMap<String, String>) -> Ranges {
    let eng = ini::parse(data.get("engine.ini").map(|s| s.as_str()).unwrap_or(""));
    let car = ini::parse(data.get("car.ini").map(|s| s.as_str()).unwrap_or(""));
    let boost = eng.with_prefix("TURBO_").filter_map(|(_, kv)| kv.get("MAX_BOOST").and_then(|v| ini::num_of(v))).fold(0.0f64, f64::max).max(1.0);
    let turbo = eng.names().any(|n| n.starts_with("TURBO_"));
    Ranges {
        limiter: eng.num("ENGINE_DATA", "LIMITER").unwrap_or(8000.0).max(1000.0),
        turbo,
        boost,
        tank: car.num("FUEL", "MAX_FUEL").unwrap_or(60.0).max(10.0),
    }
}

/// One CSP analog indicator -> a needle, or why not.
fn csp_needle(sec: &CspSection, r: &Ranges) -> Result<NeedleSpec, String> {
    let obj = sec.get("NAME").or(sec.get("OBJECT_NAME")).map(|s| s.trim().trim_matches('"').trim().to_string()).unwrap_or_default();
    if obj.is_empty() {
        return Err("no NAME".into());
    }
    if sec.get("ACTIVE").and_then(ini::num_of) == Some(0.0) {
        return Err(format!("{obj}: ACTIVE = 0"));
    }
    let input = sec.get("INPUT").or(sec.get("BIND_TO")).unwrap_or("").trim().to_string();
    let Some((field, ch)) = csp_channel(&input) else {
        return Err(format!("{obj}: input '{input}' has no EVO gauge"));
    };
    if field == 8 && !r.turbo {
        return Err(format!("{obj}: a boost gauge on a car without a turbo"));
    }
    let num = |k: &str| sec.get(k).and_then(ini::num_of);
    let sorted = |k: &str| {
        let mut l = sec.get(k).map(ini::lut).unwrap_or_default();
        l.sort_by(|a, b| a.0.total_cmp(&b.0));
        Some(l).filter(|l| l.len() >= 2)
    };
    let (in_min, in_max) = (num("INPUT_MIN"), num("INPUT_MAX"));
    let mult = num("INPUT_MULT").unwrap_or(1.0);
    let add = num("INPUT_ADD").unwrap_or(0.0);
    let in_lut = sorted("INPUT_LUT");
    let lut = sorted("LUT");
    let (lower, upper) = (num("LOWER_BOUND"), num("UPPER_BOUND"));
    let range = num("RANGE").filter(|v| *v != 0.0);
    let start = num("START").unwrap_or(0.0);
    let (zero, step, min_v, max_v) = (num("ZERO"), num("STEP"), num("MIN_VALUE"), num("MAX_VALUE"));
    let clock_sweep = match field {
        13 => Some(12.0),
        14 | 15 => Some(60.0),
        _ => None,
    };
    // value (after the input stage) -> degrees
    enum Map {
        Lut(Vec<(f64, f64)>),
        Range(f64, f64, f64, f64),
        Step(f64, f64, f64, Option<f64>),
    }
    let map = if let Some(l) = lut {
        Map::Lut(l)
    } else if let Some(rg) = range {
        // clock hands sweep over 12 h / 60 min / 60 s unless bounded
        Map::Range(lower.unwrap_or(0.0), upper.or(clock_sweep).unwrap_or(1.0), start, rg)
    } else if upper.is_none() && (zero.is_some() || step.is_some()) {
        Map::Step(zero.unwrap_or(0.0), step.unwrap_or(0.0), min_v.unwrap_or(0.0), max_v)
    } else if let Some(top) = clock_sweep {
        Map::Range(0.0, top, start, 360.0)
    } else {
        return Err(format!("{obj}: no LUT, RANGE or STEP"));
    };
    let angle = |raw: f64| -> f64 {
        let mut x = raw;
        if let Some(a) = in_min {
            x = x.max(a);
        }
        if let Some(b) = in_max {
            x = x.min(b);
        }
        x = x * mult + add;
        if let Some(l) = &in_lut {
            x = ini::lut_at(l, x).unwrap_or(x);
        }
        match &map {
            Map::Lut(l) => {
                let x = lower.map_or(x, |a| x.max(a));
                let x = upper.map_or(x, |b| x.min(b));
                ini::lut_at(l, x).unwrap_or(0.0)
            }
            Map::Range(lo, hi, st, rg) => {
                let t = if hi != lo { ((x - lo) / (hi - lo)).clamp(0.0, 1.0) } else { 0.0 };
                st + rg * t
            }
            Map::Step(z, s, mn, mx) => {
                let x = mx.map_or(x, |b| x.min(b)).max(*mn);
                z + (x - mn) * s
            }
        }
    };
    // the raw range the gauge reads
    let (lo, hi) = match field {
        1 => (0.0, r.limiter * 1.15),
        3 => (0.0, 400.0),
        4 => (0.0, r.tank),
        7 => (0.0, 10.0),
        8 => (-1.0, r.boost * 1.3),
        13 => (0.0, 12.0),
        14 | 15 => (0.0, 60.0),
        16 => (0.0, 16.0),
        _ => (0.0, 160.0),
    };
    // samples: an even grid plus every break point mapped back to the raw value
    let mut xs: Vec<f64> = (0..=32).map(|k| lo + (hi - lo) * k as f64 / 32.0).collect();
    xs.extend(in_min.into_iter().chain(in_max));
    if mult != 0.0 {
        let mut keys: Vec<f64> = lower.into_iter().chain(upper).chain(min_v).chain(max_v).collect();
        if let Some(l) = &in_lut {
            keys.extend(l.iter().map(|p| p.0));
        } else if let Map::Lut(l) = &map {
            keys.extend(l.iter().map(|p| p.0));
        }
        xs.extend(keys.into_iter().map(|k| (k - add) / mult));
    }
    xs.retain(|x| x.is_finite() && *x >= lo && *x <= hi);
    xs.sort_by(f64::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let pts: Vec<(f64, f64)> = xs.iter().map(|&x| (x, angle(x))).collect();
    // drop points on the line through their neighbours
    let mut lut: Vec<(f64, f64)> = Vec::new();
    for (i, &p) in pts.iter().enumerate() {
        if i > 0 && i + 1 < pts.len() {
            let (a, b) = (*lut.last().unwrap(), pts[i + 1]);
            let y = a.1 + (b.1 - a.1) * (p.0 - a.0) / (b.0 - a.0);
            if (y - p.1).abs() < 0.01 {
                continue;
            }
        }
        lut.push(p);
    }
    if lut.iter().all(|p| (p.1 - lut[0].1).abs() < 0.01) {
        return Err(format!("{obj}: does not move over {lo} .. {hi}"));
    }
    Ok(NeedleSpec { section: sec.name.clone(), object: obj, field, lut, clock: false, channel: ch.to_string() })
}

/// The needles of the CSP config's `[ANALOG_INDICATOR_...]` sections.
pub fn csp_specs(secs: &[CspSection], data: &BTreeMap<String, String>, notes: &mut Vec<String>) -> Vec<NeedleSpec> {
    let r = ranges(data);
    let mut out: Vec<NeedleSpec> = Vec::new();
    for s in secs.iter().filter(|s| s.name.starts_with("ANALOG_INDICATOR")) {
        match csp_needle(s, &r) {
            Ok(n) => {
                // a later section on the same node wins
                out.retain(|o| !o.object.eq_ignore_ascii_case(&n.object));
                out.push(n);
            }
            Err(e) => notes.push(format!("CSP needle [{}] {e} - left out", s.name)),
        }
    }
    out
}

/// Every needle of the car: `analog_instruments.ini`, then the CSP config's
/// indicators, which replace an AC1 needle on the same node.
pub fn car_specs(dir: &std::path::Path, data: &BTreeMap<String, String>, notes: &mut Vec<String>) -> Vec<NeedleSpec> {
    let ai = ini::parse(data.get("analog_instruments.ini").map(|s| s.as_str()).unwrap_or(""));
    let mut out = specs(&ai, data, notes);
    let folder = dir.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    if let Some((_, secs)) = crate::car::fx::csp_config_at(dir, &folder) {
        let mut csp = csp_specs(&secs, data, notes);
        placeholder_base(&out, &mut csp);
        out.retain(|a| !csp.iter().any(|c| c.object.eq_ignore_ascii_case(&a.object)));
        out.extend(csp);
    }
    out
}

/// A CSP indicator on a PLACE_HOLDER node turns it from where AC1 parked
/// it (ZERO), not from the modelled pose: the CSP configs of 11 Kunos cars
/// put value 0 at minus the placeholder's ZERO (ks_mazda_miata ARROW_OIL
/// ZERO 53, CSP 0 bar = -53 | 6 bar = 30; ks_ford_gt40 177 / -175;
/// ks_nissan_skyline_r34 -64 / 61), and AC1 renders of ks_mazda_miata and
/// ks_toyota_ae86 show the modelled pose on the dial's zero mark and ZERO
/// on a running reading. So the ZERO is added to the CSP degrees.
fn placeholder_base(ac1: &[NeedleSpec], csp: &mut [NeedleSpec]) {
    for c in csp.iter_mut() {
        let Some(z) = ac1.iter().find(|a| a.field == 12 && a.object.eq_ignore_ascii_case(&c.object)).and_then(|a| a.lut.last()).map(|p| p.1) else { continue };
        for p in c.lut.iter_mut() {
            p.1 += z;
        }
    }
}

/// The `.caranalogicsystem` bytes (fields in number order, like stock).
pub fn analogic(needles: &[Needle]) -> Vec<u8> {
    let mut by: BTreeMap<u32, Vec<Msg>> = BTreeMap::new();
    for n in needles {
        let mut i = Msg::default();
        i.set_str(1, &n.bone);
        i.set_varint(2, 2); // Axis_Z
        for (v, d) in &n.lut {
            let mut l = Msg::default();
            if *v != 0.0 {
                l.set_f32(1, *v as f32);
            }
            if *d != 0.0 {
                l.set_f32(2, *d as f32);
            }
            i.push(3, Val::Msg(l));
        }
        if n.field == 12 {
            i.set_f32(7, 1.0);
        }
        i.set_f32(30, 10.0);
        i.set_f32(31, 10.0);
        by.entry(n.field).or_default().push(i);
    }
    let mut m = Msg::default();
    for (f, v) in by {
        for i in v {
            m.push(f, Val::Msg(i));
        }
    }
    m.encode()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_arrow_names() {
        let ai = ini::parse("[RPM_INDICATOR]\nZERO=20\nSTEP=0.03\nOBJECT_NAME=\n[SPEED_INDICATOR]\nZERO=-8\nSTEP=1.1\n");
        let v = specs(&ai, &BTreeMap::new(), &mut Vec::new());
        assert_eq!(v.iter().map(|n| n.object.as_str()).collect::<Vec<_>>(), ["ARROW_RPM", "ARROW_SPEED"]);
    }

    #[test]
    fn miata_needles() {
        let ai = ini::parse("[RPM_INDICATOR]\nZERO=0\nSTEP=0.034\nOBJECT_NAME=ARROW_RPM\nLUT=(0=0|1000=24|8000=268)\n[SPEED_INDICATOR]\nZERO=0\nSTEP=1.2\nOBJECT_NAME=ARROW_SPEED\n[TURBO_INDICATOR]\nOBJECT_NAME=ARROW_TURBO\n[PLACE_HOLDER_0]\nOBJECT_NAME=ARROW_OIL\nZERO=53\nSTEP=-1.77\n");
        let mut data = BTreeMap::new();
        data.insert("analog_speed_curve.lut".to_string(), "0|2\n220|266\n".to_string());
        data.insert("engine.ini".to_string(), "[ENGINE_DATA]\nLIMITER=7200\n".to_string());
        let mut notes = Vec::new();
        let s = specs(&ai, &data, &mut notes);
        assert_eq!(s.len(), 3, "no turbo -> the boost gauge goes");
        assert_eq!(s[0].lut[2], (8000.0, 268.0));
        assert_eq!(s[1].lut[1], (220.0, 266.0));
        assert_eq!(s[2].lut, vec![(0.0, 0.0), (1.0, 53.0)]);
        let n = Needle { field: 1, bone: "AC1_ARROW_RPM_I".into(), lut: s[0].lut.clone(), clock: false, what: String::new() };
        let m = Msg::parse(&analogic(&[n])).unwrap();
        let i = m.sub(1).unwrap();
        assert_eq!(i.str(1).as_deref(), Some("AC1_ARROW_RPM_I"));
        assert_eq!(i.varint(2), Some(2));
        assert_eq!(i.subs(3).len(), 3);
    }

    #[test]
    fn csp_on_a_placeholder_turns_from_zero() {
        let ai = ini::parse("[PLACE_HOLDER_0]\nOBJECT_NAME=ARROW_OIL\nZERO=53\nSTEP=-1.77\n[RPM_INDICATOR]\nOBJECT_NAME=ARROW_RPM\nLUT=(0=0|8000=268)\n");
        let mut notes = Vec::new();
        let ac1 = specs(&ai, &BTreeMap::new(), &mut notes);
        let (mut c, _) = csp("[ANALOG_INDICATOR_0]\nINPUT=OIL_PRESSURE\nOBJECT_NAME=ARROW_OIL\nLUT=(| 0=-53| 2=-20| 6=30 |)\n[ANALOG_INDICATOR_1]\nINPUT=RPM\nOBJECT_NAME=ARROW_RPM\nLUT=(0=0|8000=270)\n", "");
        placeholder_base(&ac1, &mut c);
        let oil = c.iter().find(|n| n.object == "ARROW_OIL").unwrap();
        assert_eq!(oil.lut.first().map(|p| p.1), Some(0.0));
        assert_eq!(oil.lut.last().map(|p| p.1), Some(83.0));
        // a live AC1 needle is replaced as it is
        assert_eq!(c.iter().find(|n| n.object == "ARROW_RPM").unwrap().lut.last().map(|p| p.1), Some(270.0));
    }

    fn csp(text: &str, engine: &str) -> (Vec<NeedleSpec>, Vec<String>) {
        let mut data = BTreeMap::new();
        data.insert("engine.ini".to_string(), engine.to_string());
        let mut notes = Vec::new();
        let v = csp_specs(&crate::car::fx::parse_csp(text), &data, &mut notes);
        (v, notes)
    }

    fn at(n: &NeedleSpec, x: f64) -> f64 {
        ini::lut_at(&n.lut, x).unwrap()
    }

    #[test]
    fn csp_lut_bounds_and_mult() {
        // ks_mazda_miata's shipped CSP config: oil pressure clamped to 0..6 bar
        let (v, _) = csp("[ANALOG_INDICATOR_...]\nINPUT = OIL_PRESSURE\nOBJECT_NAME=ARROW_OIL\nUPPER_BOUND = 6\nLOWER_BOUND = 0\nINPUT_MULT = 1.3\nLUT = (| 0=-53| 2=-20| 6=30 |)\n", "");
        assert_eq!((v[0].field, v[0].object.as_str()), (7, "ARROW_OIL"));
        assert!((at(&v[0], 0.0) + 53.0).abs() < 1e-6);
        assert!((at(&v[0], 2.0 / 1.3) + 20.0).abs() < 1e-6);
        assert!((at(&v[0], 10.0) - 30.0).abs() < 1e-6, "held at the upper bound");
    }

    #[test]
    fn csp_range_step_clock_and_skips() {
        let t = "[ANALOG_INDICATOR_...]\nINPUT = OIL_PRESSURE\nNAME = n_oil\nUPPER_BOUND = 8\nRANGE = 80\n\
                 [ANALOG_INDICATOR_...]\nBIND_TO = RPM\nNAME = REV\nZERO = 2\nSTEP = 0.03\nMIN_VALUE = 1000\n\
                 [ANALOG_INDICATOR_...]\nINPUT = TIME_SECONDS\nNAME = SEC\nSTART = 180\nRANGE = 360\n\
                 [ANALOG_INDICATOR_...]\nINPUT = TIME_HOURS\nNAME = HOUR\n\
                 [ANALOG_INDICATOR_...]\nINPUT = G_FORCE\nNAME = gx\nRANGE = 10\n\
                 [ANALOG_INDICATOR_...]\nACTIVE = 0\nINPUT = RPM\nNAME = off\nRANGE = 10\n\
                 [ANALOG_INDICATOR_...]\nINPUT = TURBO\nNAME = boost\nRANGE = 10\n";
        let (v, notes) = csp(t, "[ENGINE_DATA]\nLIMITER=7000\n");
        assert_eq!(v.iter().map(|n| n.object.as_str()).collect::<Vec<_>>(), ["n_oil", "REV", "SEC", "HOUR"]);
        assert!((at(&v[0], 4.0) - 40.0).abs() < 1e-6 && (at(&v[0], 10.0) - 80.0).abs() < 1e-6);
        assert!((at(&v[1], 500.0) - 2.0).abs() < 1e-6 && (at(&v[1], 5000.0) - 122.0).abs() < 1e-6);
        assert!((at(&v[2], 15.0) - 270.0).abs() < 1e-6);
        assert_eq!((v[3].field, at(&v[3], 6.0)), (13, 180.0));
        assert_eq!(notes.len(), 3, "{notes:?}");
    }

    #[test]
    fn csp_replaces_the_ac1_needle_on_its_node() {
        let d = std::env::temp_dir().join(format!("aceconv_cspneedle_{}", std::process::id())).join("somecar");
        std::fs::create_dir_all(d.join("extension")).unwrap();
        std::fs::write(d.join("extension").join("ext_config.ini"), "[INCLUDE]\nINCLUDE = dash.ini\n").unwrap();
        std::fs::write(d.join("extension").join("dash.ini"), "[ANALOG_INDICATOR_...]\nINPUT = OIL_PRESSURE\nOBJECT_NAME = arrow_oil\nLUT = (| 0=-53| 6=30 |)\n").unwrap();
        let mut data = BTreeMap::new();
        data.insert("analog_instruments.ini".to_string(), "[RPM_INDICATOR]\nZERO=0\nSTEP=0.03\n[PLACE_HOLDER_0]\nOBJECT_NAME=ARROW_OIL\nZERO=53\n".to_string());
        let v = car_specs(&d, &data, &mut Vec::new());
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
        assert_eq!(v.iter().map(|n| (n.object.as_str(), n.field)).collect::<Vec<_>>(), [("ARROW_RPM", 1), ("arrow_oil", 7)]);
    }
}
