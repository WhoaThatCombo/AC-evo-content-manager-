//! Aero: AC1 aero.ini wings and fins -> EVO WingData (CarData f12.f3 /
//! f12.f4 and one `.wing` file per wing).
//!
//! Same vocabulary on both sides (ks_mazda_mx5_na against ks_mazda_miata):
//! NAME, CHORD, SPAN, POSITION (from the CoG), LUT_AOA_CL / LUT_AOA_CD (AoA
//! degrees -> coefficient, positive CL = downforce), CL_GAIN / CD_GAIN,
//! ANGLE; the four damage values per coefficient are ZONE_FRONT / REAR /
//! LEFT / RIGHT. Ground-height LUTs (LUT_GH_*) become `lutGH_*_mult`.
//! AC1 wing controllers (DYNAMIC_CONTROLLER) and adjustable wing angles in
//! the setup are not converted (a note says so).
//!
//! DRS: AC1 drs.ini -> CarData f14 DRSData, the same vocabulary as AC1
//! (`drs()` below).

use anyhow::Result;

use super::pbx::{self, f};
use super::{ac1_v3, Ctx};
use crate::ac1::ini::Ini;
use crate::io::pb::{Msg, Val};

/// The largest believable total drag area (m2): road cars 0.5 .. 1,
/// prototypes 1 .. 3.
const MAX_CDA: f64 = 20.0;

pub fn write(c: &mut Ctx) -> Result<()> {
    let a = c.ini("aero.ini").clone();
    let tmpl = c.cd.sub(12).and_then(|x| x.subs(3).into_iter().next()).unwrap_or_default();
    let mut wings: Vec<(Msg, bool)> = Vec::new();
    // the horizontal wings in f12.f3 order: (section, NAME, ANGLE)
    let mut wing_secs: Vec<(String, String, f64)> = Vec::new();
    let mut curves: Vec<(String, Vec<u8>)> = Vec::new();
    let (mut cl_area, mut cd_area) = (0.0, 0.0);
    let mut n = 0;
    for (prefix, vertical) in [("WING_", false), ("FIN_", true)] {
        for (sec, _) in a.with_prefix(prefix).map(|(s, m)| (s.to_string(), m.clone())).collect::<Vec<_>>() {
            let mut w = tmpl.clone();
            for k in [1u32, 2, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17] {
                w.remove(k);
            }
            pbx::b(&mut w, 1, vertical);
            w.set_str(2, a.get(&sec, "NAME").unwrap_or(&sec));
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
                let Some(v) = a.get(&sec, key).filter(|v| !v.trim().is_empty()) else { continue };
                let l = c.lut(v);
                if l.is_empty() {
                    continue;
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
            if vertical {
                if let Some(y) = a.num(&sec, "YAW_CL_GAIN") {
                    f(&mut w, 14, y);
                }
            }
            for (field, kind) in [(15u32, "CD"), (16, "CL")] {
                for z in ["FRONT", "REAR", "LEFT", "RIGHT"] {
                    w.push(field, Val::F32((a.num(&sec, &format!("ZONE_{z}_{kind}")).unwrap_or(0.0) as f32).to_le_bytes()));
                }
            }
            if !vertical {
                cl_area += cl_at * cl_gain * chord * span;
                cd_area += cd_at * cd_gain * chord * span;
            }
            w.fields.sort_by_key(|x| x.num);
            if !vertical {
                wing_secs.push((sec.clone(), a.get(&sec, "NAME").unwrap_or(&sec).to_string(), angle));
            }
            wings.push((w, vertical));
            n += 1;
        }
    }
    if a.sections.keys().any(|k| k.starts_with("DYNAMIC_CONTROLLER")) || a.has("WING_ANIMATIONS") {
        c.note("physics: AC1 dynamic wing controllers are not converted (fixed angles)");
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
    ae.remove(10);
    let mut k = 0;
    for (w, vertical) in wings {
        if vertical {
            ae.push(4, Val::Msg(w));
        } else {
            ae.push(3, Val::Msg(w));
            ae.push(10, Val::Bytes(format!("{base}\\data\\{id}{k}.wing").into_bytes()));
            k += 1;
        }
    }
    ae.fields.sort_by_key(|x| x.num);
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

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn drs_on_a_missing_wing_is_dropped() {
        let w = wings(&[("WING_0", "BODY", 0.0)]);
        let mut notes = Vec::new();
        assert!(drs(&crate::ac1::ini::parse("[WING_4]\nEFFECT=0\n[DRS_ZONES]\nIGNORE_ZONES=1\n"), &w, &mut notes).is_none());
        assert!(notes[0].contains("names no aero.ini wing"));
        assert!(drs(&crate::ac1::ini::parse(""), &w, &mut notes).is_none());
    }
}
