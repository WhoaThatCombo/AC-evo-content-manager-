//! AC1 -> the source representation: car.ini, suspensions.ini, tyres.ini,
//! engine.ini, drivetrain.ini, brakes.ini, aero.ini and the car frame.
//!
//! Defaults for absent keys are the converter's long-standing ones (the
//! physics stages used them before this representation existed).

use super::*;
use crate::ac1::car::Car;
use crate::ac1::ini::{self, Ini};
use crate::ac1::tyre::Ac1Tyre;
use crate::car::frame::Frame;
use crate::car::physics::{ac1_v3, G};

/// AC1 rims are one inch over nominal (tyres.ini: "use 1 inch more than
/// nominal"); EVO stores the nominal rim (14" = 0.1778).
pub fn nominal_rim(rim: f64) -> f64 {
    let d = 2.0 * rim / 0.0254;
    let nom = (d - 1.0).round();
    if (d - 1.0 - nom).abs() < 0.3 { nom * 0.0254 / 2.0 } else { rim }
}

/// An AC1 lut by file name, or an inline `(|x=y|)` value.
pub fn lut(car: &Car, v: &str) -> Vec<(f64, f64)> {
    let v = v.trim();
    if v.starts_with('(') {
        return ini::lut(v);
    }
    car.data.get(&v.to_lowercase()).map(|s| ini::lut(s)).unwrap_or_default()
}

const DWB: [&str; 8] = ["WBCAR_TOP_FRONT", "WBCAR_TOP_REAR", "WBCAR_BOTTOM_FRONT", "WBCAR_BOTTOM_REAR", "WBTYRE_TOP", "WBTYRE_BOTTOM", "WBCAR_STEER", "WBTYRE_STEER"];
const STRUT: [&str; 7] = ["STRUT_CAR", "STRUT_TYRE", "WBCAR_BOTTOM_FRONT", "WBCAR_BOTTOM_REAR", "WBTYRE_BOTTOM", "WBCAR_STEER", "WBTYRE_STEER"];

fn pts<const N: usize>(s: &Ini, sec: &str, keys: [&str; N]) -> Option<[[f64; 3]; N]> {
    let mut o = [[0.0; 3]; N];
    for (k, p) in keys.iter().zip(o.iter_mut()) {
        *p = ac1_v3(s, sec, k)?;
    }
    Some(o)
}

fn geometry(s: &Ini, sec: &str) -> (Geometry, String) {
    let kind = s.get(sec, "TYPE").unwrap_or("DWB").trim().to_uppercase();
    let g = match kind.as_str() {
        "STRUT" => pts(s, sec, STRUT).map(Geometry::Strut),
        "AXLE" => {
            let n = (s.num("AXLE", "LINK_COUNT").unwrap_or(4.0) as usize).min(16);
            let links = (0..n).filter_map(|k| Some((ac1_v3(s, "AXLE", &format!("J{k}_CAR"))?, ac1_v3(s, "AXLE", &format!("J{k}_AXLE"))?))).collect();
            Some(Geometry::Axle {
                links,
                // read from VERSION 4 on; before, the springs stand at the wheels
                attach: s.num("AXLE", "ATTACH_REL_POS").filter(|_| s.num("HEADER", "VERSION").unwrap_or(0.0) >= 4.0).unwrap_or(1.0),
                leaf_lat_k: s.num("AXLE", "LEAF_SPRING_LAT_K").unwrap_or(0.0),
                torque_reaction: s.num("AXLE", "TORQUE_REACTION").unwrap_or(0.0),
            })
        }
        "ML" => {
            let j: Vec<_> = (0..5).filter_map(|k| Some((ac1_v3(s, sec, &format!("JOINT{k}_CAR"))?, ac1_v3(s, sec, &format!("JOINT{k}_TYRE"))?))).collect();
            if j.len() == 5 { Some(Geometry::MultiLink(j)) } else { pts(s, sec, DWB).map(Geometry::DoubleWishbone) }
        }
        _ => pts(s, sec, DWB).map(Geometry::DoubleWishbone),
    };
    // never without a layout: the game stops at "Cannot create suspension
    // type: 0" and closes (nohesi_realistic_bmw_f90_m5cs_vlct, in the game)
    (g.unwrap_or(Geometry::DoubleWishbone(PLAIN)), kind)
}

/// The layout of an axle the source has no usable points for (CSP's COSMIC,
/// a free multibody): plain wishbones between ks_mazda_miata's and stock
/// road cars', 8 deg KPI, 6 deg caster, the tie rod between the arms so toe
/// stays put through the travel.
pub const PLAIN: [[f64; 3]; 8] = [
    [0.40, 0.115, 0.12], [0.40, 0.115, -0.14], [0.43, -0.105, 0.14], [0.43, -0.105, -0.16],
    [0.13, 0.125, -0.014], [0.09, -0.11, 0.012], [0.4185, -0.0205, 0.12], [0.1053, -0.0202, 0.12],
];

/// PLAIN's steering arm (m, ahead of the steering axis).
pub fn plain_arm() -> f64 {
    crate::car::physics::setup::steer_arm(&Geometry::DoubleWishbone(PLAIN)).unwrap_or(0.118)
}

/// The rates a COSMIC axle keeps in its `[<sec>_COILOVER_n]`, at the wheel:
/// spring, bump, rebound, fast bump, fast rebound (0 = not given as a
/// number). Force and travel both go through the lever, so each counts by the
/// square of its motion ratio: the unit's lean from upright, and where it
/// stands on an arm (pivot about 0.45 m, ball joint 0.1 m from the wheel)
/// when it does not stand on the hub.
fn coilover_rates(s: &Ini, sec: &str) -> [f64; 5] {
    let mut out = [0.0; 5];
    for k in 0..8 {
        let c = format!("{sec}_COILOVER_{k}");
        let p = |a: &str, b: &str| ac1_v3(s, &c, a).or_else(|| ac1_v3(s, &c, b));
        let (Some(top), Some(foot)) = (p("POS_A", "POS0"), p("POS_B", "POS1")) else { continue };
        let d: Vec<f64> = (0..3).map(|i| top[i] - foot[i]).collect();
        let len = d.iter().map(|v| v * v).sum::<f64>().sqrt();
        if len < 1e-3 {
            continue;
        }
        let on_hub = s.get(&c, "BODY_B").is_none_or(|b| b.trim().to_uppercase().starts_with("HUB"));
        let lever = if on_hub { 1.0 } else { ((0.45 - foot[0].abs()) / 0.35).clamp(0.3, 1.0) };
        let r2 = (lever * d[1] / len).powi(2);
        for (o, k) in out.iter_mut().zip(["RATE", "DAMP_BUMP", "DAMP_REBOUND", "DAMP_FAST_BUMP", "DAMP_FAST_REBOUND"]) {
            *o += s.num(&c, k).unwrap_or(0.0).max(0.0) * r2;
        }
    }
    out
}

fn axle(s: &Ini, sec: &str, frame: &Frame) -> Axle {
    let n = |k: &str| s.num(sec, k);
    let pos = |k: &str, d: f64| n(k).filter(|v| *v > 0.0).unwrap_or(d);
    let (geometry, kind) = geometry(s, sec);
    let coil = if n("SPRING_RATE").is_none() { coilover_rates(s, sec) } else { [0.0; 5] };
    let or = |v: f64, d: f64| if v > 0.0 { v } else { d };
    let slow_b = pos("DAMP_BUMP", or(coil[1], 3000.0));
    let slow_r = pos("DAMP_REBOUND", or(coil[2], 6000.0));
    // a third spring can carry the axle alone (tatuusfa1's front: SPRING_RATE
    // and dampers 0 under HEAVE_FRONT's 80000 N/m): the corner stays at 0,
    // 1 N/m here as the game divides by it
    let heave = kind == "DWB" && s.num(&format!("HEAVE_{sec}"), "SPRING_RATE").unwrap_or(0.0) > 0.0;
    let undamped = heave && n("DAMP_BUMP") == Some(0.0) && n("DAMP_REBOUND") == Some(0.0);
    let (slow_b, slow_r) = if undamped { (0.0, 0.0) } else { (slow_b, slow_r) };
    // what AC1 makes of a missing (or 0) value: Damper::load the slow rate
    // and 0.2 m/s, Suspension::loadINI 500000 N/m. An axle without any
    // damper / spring of its own (CSP's COSMIC keeps them elsewhere) has the
    // converter's guesses throughout
    let (fast, threshold) = if n("DAMP_BUMP").is_some() { (1.0, 0.2) } else { (0.5, 0.1) };
    let stop_rate = if n("SPRING_RATE").is_some() { 500000.0 } else { 50000.0 };
    Axle {
        geometry,
        kind,
        track: n("TRACK").or(frame.track_width(sec == "FRONT")).unwrap_or(1.5),
        spring: match n("SPRING_RATE") {
            Some(v) if heave && v < 1000.0 => v.max(1.0),
            v => v.filter(|v| *v > 1000.0).unwrap_or(if coil[0] > 1000.0 { coil[0].clamp(15000.0, 400000.0) } else { 40000.0 }),
        },
        progressive: n("PROGRESSIVE_SPRING_RATE").filter(|v| *v > 0.0),
        dampers: Dampers {
            bump: slow_b,
            rebound: slow_r,
            fast_bump: pos("DAMP_FAST_BUMP", or(coil[3], slow_b * fast)),
            fast_rebound: pos("DAMP_FAST_REBOUND", or(coil[4], slow_r * fast)),
            fast_bump_threshold: pos("DAMP_FAST_BUMPTHRESHOLD", threshold),
            fast_rebound_threshold: pos("DAMP_FAST_REBOUNDTHRESHOLD", threshold),
        },
        arb: s.num("ARB", sec).unwrap_or(0.0).max(0.0),
        bump_stop_rate: pos("BUMP_STOP_RATE", stop_rate),
        bump_stop_up: n("BUMPSTOP_UP").unwrap_or(0.08),
        bump_stop_down: n("BUMPSTOP_DN").unwrap_or(0.08),
        rod_length: n("ROD_LENGTH").unwrap_or(0.0),
        base_y: n("BASEY").unwrap_or(-0.2),
        hub_mass: n("HUB_MASS").unwrap_or(40.0),
        toe_out: n("TOE_OUT").unwrap_or(0.0),
        static_camber_deg: n("STATIC_CAMBER").unwrap_or(0.0),
        // AC1 applies RIM_OFFSET from suspensions.ini VERSION 2 on
        // (Suspension / SuspensionStrut::loadINI); EVO always applies it
        rim_offset: if s.num("HEADER", "VERSION").unwrap_or(1.0) > 1.0 { n("RIM_OFFSET").unwrap_or(0.0) } else { 0.0 },
    }
}

/// The compounds of tyres.ini ([FRONT] / [REAR], [FRONT_1] / [REAR_1] ...),
/// at most 16. `fz` = static wheel loads (FZ0 of the older files).
pub fn compounds(t: &Ini, fz: [f64; 2], luts: &dyn Fn(&str) -> Vec<(f64, f64)>) -> Vec<Compound> {
    let mut out = Vec::new();
    for k in 0..16 {
        let (sf, sr) = if k == 0 { ("FRONT".to_string(), "REAR".to_string()) } else { (format!("FRONT_{k}"), format!("REAR_{k}")) };
        let (Some(f), Some(r)) = (Ac1Tyre::read(t, &sf, fz[0]), Ac1Tyre::read(t, &sr, fz[1])) else { continue };
        let curves = |a: Ac1Tyre, sec: &str| {
            let l = |k: &str| t.get(sec, k).map(|v| luts(v)).unwrap_or_default();
            a.with_curves(l("DY_CURVE"), l("DX_CURVE"))
        };
        let (f, r) = (curves(f, &sf), curves(r, &sr));
        // [FRONT_1] -> [THERMAL_FRONT_1]: PERFORMANCE_CURVE; WEAR_CURVE and
        // the pressures sit in the tyre's own section
        let thermal = |sec: &str| {
            let th = format!("THERMAL_{sec}");
            let perf_name = t.get(&th, "PERFORMANCE_CURVE").unwrap_or("").trim().to_string();
            Thermal {
                perf: if perf_name.is_empty() { Vec::new() } else { luts(&perf_name) },
                perf_name,
                wear: t.get(sec, "WEAR_CURVE").map(|v| luts(v)).unwrap_or_default(),
                ideal_psi: t.num(sec, "PRESSURE_IDEAL"),
                static_psi: t.num(sec, "PRESSURE_STATIC"),
            }
        };
        let tyre = |a: Ac1Tyre, sec: &str| {
            let law = match a.dy {
                crate::ac1::tyre::Law::Power { .. } => "DY_REF / FZ0 / LS_EXPY",
                crate::ac1::tyre::Law::Curve(_) => "DY_CURVE (mu by load)",
                _ => "DY0 + DY1 x Fz (no FZ0)",
            };
            Tyre {
                name: a.name.clone(),
                short: a.short.clone(),
                width: a.width,
                radius: a.radius,
                rim_radius: nominal_rim(a.rim_radius),
                rate: a.rate,
                notes: vec![format!("[{sec}] {law}")],
                thermal: thermal(sec),
                speed_sensitivity: Some(a.speed_sensitivity).filter(|v| *v > 0.0),
                // (a DCAMBER_LUT stands in for the two terms: no place for it)
                camber: a.camber.filter(|_| t.get(sec, "DCAMBER_LUT").is_none_or(|v| v.trim().is_empty())),
                curve: Box::new(a),
            }
        };
        out.push(Compound { tyres: [tyre(f, &sf), tyre(r, &sr)] });
    }
    out
}

pub fn read(car: &Car, frame: &Frame) -> SourceCar {
    let ci = car.ini("car.ini");
    let s = car.ini("suspensions.ini");
    let mass = ci.num("BASIC", "TOTALMASS").filter(|m| *m > 100.0).unwrap_or(1200.0);
    let fuel = ci.num("FUEL", "FUEL").filter(|v| *v > 0.0).unwrap_or(30.0);
    let max_fuel = ci.num("FUEL", "MAX_FUEL").filter(|v| *v > 0.0).unwrap_or(fuel.max(50.0));
    let cg_front = s.num("BASIC", "CG_LOCATION").filter(|v| *v > 0.05 && *v < 0.95).unwrap_or(0.5);
    let wheelbase = s.num("BASIC", "WHEELBASE").or(frame.wheelbase()).unwrap_or(2.5);
    let fuel_kg = fuel.min(max_fuel) * crate::car::physics::chassis::kg_per_litre(ci);
    let ms = mass + fuel_kg;
    let fz = [ms * G * cg_front / 2.0, ms * G * (1.0 - cg_front) / 2.0];
    let t = car.ini("tyres.ini");
    let compounds = compounds(t, fz, &|v| lut(car, v));
    let default_compound = (t.num("COMPOUND_DEFAULT", "INDEX").unwrap_or(0.0).max(0.0) as usize).min(compounds.len().saturating_sub(1));
    // engine
    let ei = car.ini("engine.ini");
    let mut torque = lut(car, ei.get("HEADER", "POWER_CURVE").unwrap_or("power.lut"));
    torque.retain(|p| p.0.is_finite() && p.1.is_finite());
    torque.sort_by(|a, b| a.0.total_cmp(&b.0));
    let dt = car.ini("drivetrain.ini");
    let n = (dt.num("GEARS", "COUNT").unwrap_or(0.0) as usize).min(32);
    let trac = crate::car::physics::drivetrain::ac1_traction(dt);
    let engine = Engine {
        idle: ei.num("ENGINE_DATA", "MINIMUM").filter(|v| *v > 100.0).unwrap_or(900.0),
        limiter: ei.num("ENGINE_DATA", "LIMITER").unwrap_or_else(|| torque.last().map(|p| p.0).unwrap_or(7000.0)),
        torque,
        gears: (1..=n).filter_map(|k| dt.num("GEARS", &format!("GEAR_{k}"))).filter(|r| *r > 0.0).collect(),
        final_drive: crate::car::physics::drivetrain::final_drive(dt, &car.data).0,
        driven: match crate::car::physics::drivetrain::evo_traction(&trac) { 0 => 0, 1 => 1, _ => 2 },
    };
    let bi = car.ini("brakes.ini");
    // aero: horizontal wings at their angle, split onto the axles by position
    let a = car.ini("aero.ini");
    let mut aero = Aero::default();
    let b_cg = cg_front * wheelbase; // CoG to the rear axle
    for (sec, _) in a.with_prefix("WING_") {
        let (chord, span) = (a.num(sec, "CHORD").unwrap_or(1.0), a.num(sec, "SPAN").unwrap_or(1.0));
        let angle = a.num(sec, "ANGLE").unwrap_or(0.0);
        let at = |k: &str| a.get(sec, k).map(|v| lut(car, v)).filter(|l| !l.is_empty()).map(|l| ini::lut_at(&l, angle).unwrap_or(0.0)).unwrap_or(0.0);
        let cl = at("LUT_AOA_CL") * a.num(sec, "CL_GAIN").unwrap_or(0.0) * chord * span;
        let cd = at("LUT_AOA_CD") * a.num(sec, "CD_GAIN").unwrap_or(0.0) * chord * span;
        let z = ac1_v3(a, sec, "POSITION").map(|p| p[2]).unwrap_or(0.0);
        let front = ((b_cg + z) / wheelbase).clamp(0.0, 1.0);
        aero.cl_area[0] += cl * front;
        aero.cl_area[1] += cl * (1.0 - front);
        aero.cd_area += cd;
    }
    SourceCar {
        game: "ac1",
        name: car.folder.clone(),
        mass,
        fuel_kg,
        cg_front,
        cg_height: frame.cog[1],
        wheelbase,
        axles: [axle(s, "FRONT", frame), axle(s, "REAR", frame)],
        compounds,
        default_compound,
        engine,
        brake_torque: bi.num("DATA", "MAX_TORQUE").filter(|v| *v > 0.0).unwrap_or(2000.0),
        brake_front: bi.num("DATA", "FRONT_SHARE").filter(|v| *v > 0.0 && *v < 1.0).unwrap_or(0.65),
        aero,
        materials: Vec::new(),
    }
}

/// The kn5's materials (name, shader, texture slots, scalar params).
pub fn materials(k: &crate::ac1::kn5::Kn5) -> Vec<Material> {
    k.materials.iter().map(|m| Material {
        name: m.name.clone(),
        shader: m.shader.clone(),
        textures: m.textures.clone(),
        params: m.props.iter().map(|(n, p)| (n.clone(), p.value)).collect(),
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CSP's COSMIC: a layout all the same, and the coilover's rates.
    #[test]
    fn cosmic_axles_have_a_layout() {
        let t = "[FRONT]\nTYPE=COSMIC\n[REAR]\nTYPE=COSMIC\n[FRONT_COILOVER_0]\nRATE=80000\nBODY_B=HUB_L\nPOS_A=0.2, 1, 0\nPOS_B=0.2, 0, 0\nDAMP_BUMP=4000\nDAMP_REBOUND=3000\n\
                 [REAR_COILOVER_0]\nRATE=180000\nBODY_B=LCA\nPOS0=0.275, 0.2, 0\nPOS1=0.275, -0.1, 0\n";
        let s = crate::ac1::ini::parse(t);
        for sec in ["FRONT", "REAR"] {
            assert_eq!(geometry(&s, sec).0, Geometry::DoubleWishbone(PLAIN));
        }
        assert_eq!(coilover_rates(&s, "FRONT"), [80000.0, 4000.0, 3000.0, 0.0, 0.0]);
        assert!((coilover_rates(&s, "REAR")[0] - 45000.0).abs() < 1.0); // half way along the arm
    }

    #[test]
    fn dwb_points_in_evo_order_and_compounds() {
        let s = ini::parse("[FRONT]\nTYPE=DWB\nWBCAR_TOP_FRONT=1,2,3\nWBCAR_TOP_REAR=4,5,6\nWBCAR_BOTTOM_FRONT=7,8,9\nWBCAR_BOTTOM_REAR=10,11,12\nWBTYRE_TOP=13,14,15\nWBTYRE_BOTTOM=16,17,18\nWBCAR_STEER=19,20,21\nWBTYRE_STEER=22,23,24\nSPRING_RATE=50000\n[ARB]\nFRONT=12000\n");
        let a = axle(&s, "FRONT", &Frame::default());
        match a.geometry {
            Geometry::DoubleWishbone(p) => {
                assert_eq!(p[0], [1.0, 2.0, 3.0]);
                assert_eq!(p[7], [22.0, 23.0, 24.0]);
            }
            g => panic!("{g:?}"),
        }
        assert_eq!((a.spring, a.arb), (50000.0, 12000.0));
        let t = ini::parse("[FRONT]\nRADIUS=0.3\n[REAR]\nRADIUS=0.31\n[FRONT_1]\nRADIUS=0.3\n[REAR_1]\nRADIUS=0.31\n");
        let c = compounds(&t, [3000.0, 3000.0], &|_| Vec::new());
        assert_eq!(c.len(), 2);
        assert!((c[1].tyres[1].radius - 0.31).abs() < 1e-9);
        assert!(c[0].tyres[0].thermal.perf.is_empty());
    }

    #[test]
    fn compound_thermal_wear_and_pressure() {
        // ks_mazda_miata's second compound (tyres.ini [FRONT_1] / [THERMAL_FRONT_1])
        let t = ini::parse("[FRONT]\nRADIUS=0.2888\n[REAR]\nRADIUS=0.2888\n[FRONT_1]\nRADIUS=0.2888\nWEAR_CURVE=street_front.lut\nPRESSURE_STATIC=28 \t\t\t\t; STATIC (COLD) PRESSURE\nPRESSURE_IDEAL=34\n[REAR_1]\nRADIUS=0.2888\n[THERMAL_FRONT_1]\nPERFORMANCE_CURVE=tcurve_street.lut\t\t\t\t;File to use\n");
        let luts = |v: &str| match v {
            "tcurve_street.lut" => ini::lut("0|0.80\n20|0.97\n40|0.98\n60|0.995\n75|1.0\n85|1.0\n100|0.98\n110|0.97\n140|0.97\n160|0.95\n220|0.90\n250|0.60\n"),
            "street_front.lut" => ini::lut("0|100\n0.25|100\n2.5|99\n10|98\n25|95\n35|90\n50|80\n"),
            _ => Vec::new(),
        };
        let c = compounds(&t, [3000.0, 3000.0], &luts);
        let th = &c[1].tyres[0].thermal;
        assert_eq!(th.perf_name, "tcurve_street.lut");
        assert_eq!((th.perf.len(), th.perf[4]), (12, (75.0, 1.0)));
        assert_eq!(th.wear.last(), Some(&(50.0, 80.0)));
        assert_eq!((th.ideal_psi, th.static_psi), (Some(34.0), Some(28.0)));
        // the rear has no thermal section: nothing to carry
        assert!(c[1].tyres[1].thermal.perf.is_empty() && c[1].tyres[1].thermal.perf_name.is_empty());
    }
}
