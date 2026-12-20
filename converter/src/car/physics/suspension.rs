//! Suspension: geometry and hard points, springs, dampers, anti-roll bars,
//! bump stops, the collar (ride height) and the track / wheelbase / CoG.
//!
//! - Hard points are AC1's suspensions.ini points unchanged (relative to the
//!   wheel centre at the design position, x positive inboard): stock
//!   ks_mazda_mx5_na's double-wishbone points equal AC1 ks_mazda_miata's.
//!   DWB -> `dW_data`, STRUT -> `strut` (STRUT_CAR / STRUT_TYRE + the lower
//!   arm and steering points), AXLE -> `axle` (the [AXLE] J<n>_CAR / J<n>_AXLE
//!   links, ATTACH_REL_POS, TORQUE_REACTION, LEAF_SPRING_LAT_K), ML ->
//!   `multi_link_data` (JOINT<n>_CAR / JOINT<n>_TYRE).
//! - `springRate` is AC1's SPRING_RATE (a wheel rate on both sides: the
//!   setup calls it `wheel_rate`), dampers are DAMP_BUMP / DAMP_REBOUND
//!   (slow) and DAMP_FAST_* (fast) with the fast thresholds, anti-roll bars
//!   are [ARB] FRONT / REAR, base_y is BASEY: all equal on ae86 / supra.
//! - Bump stops (BumpStopData): Force at Reference with exponent Gamma;
//!   stock 350 N at 0.01 m is AC1 mx5's BUMP_STOP_RATE 35000 N/m (ae86 30000
//!   / 50000 -> 300 / 500), so Force = BUMP_STOP_RATE x 0.01 with the stock
//!   Reference 0.01 and Gamma 1.5. Damping (6) is written only when the
//!   template car's stop has it, at the stock median (`BUMP_DAMPING_*`).
//! - Ride height: the converted car rests where AC1's physics rests it,
//!   not where the AC1 model is drawn. EVO's coilover pushes
//!   (kp c + k) c with c = travel + collar, the travel measured from the
//!   design position (a strut's along the strut), as AC1's with c = travel
//!   + ROD_LENGTH. align.rs solves AC1's rest (hub height y over design:
//!   springs, packers, bump stops, heave springs, fuel in the load) for DWB
//!   / STRUT on the hard points and AXLE / ML with the spring on the hub
//!   height; the collar is the one that holds the same load at that travel
//!   (`collar_for`: sag - y on a wishbone). Other TYPEs (CSP's COSMIC) and a
//!   rest that does not solve keep the drawn pose (wheel centre at
//!   `wheel_centres.y - cog.y` from the CoG less the tyre's deflection).
//!   Why not the drawn pose: neither game draws its body at the model's
//!   pose. AC1 draws body and wheels where the physics puts them; the stock
//!   EVO cars rest below their own drawn pose (setup target heights vs the
//!   WHEEL_xx binds touching the ground: 132 of 150 stock axles lower,
//!   median -25 mm, mx5_na -39 / -43 mm; examples/ridetwins.rs), and the
//!   game spawns on the stored collars. AC1 models are often drawn at droop:
//!   ks_mazda_miata's AC1 rest is 30 / 35 mm lower than its model (the same
//!   size as Kunos' own mx5_na), ks_lamborghini_countach's front 33 mm,
//!   ks_ferrari_f2004's front 26 mm.
//!   The body mesh stays on the CoG (`bodyMeshOffset` = GRAPHICS_OFFSET), so
//!   it sits over the wheels as AC1 shows it.
//! - Travel (OURS): bump / droop room at rest = AC1's (BUMPSTOP_UP - y,
//!   BUMPSTOP_DN + y), capped at 0.09 / 0.05 m (stock p90 / p50), at least
//!   |x| + 1.5 cm (x the coilover's rest travel) so the rest pose is inside
//!   the stops whether the game measures the ranges from rest or from the
//!   design position.
//! - Alignment (align.rs): AC1's camber / toe at its own rest become the
//!   setup's targets; the basic data's static camber / toe_out_linear (and
//!   the setup's) are what gives them at the converted car's rest (the same
//!   rest now, so AC1's STATIC_CAMBER / TOE_OUT carry over), with EVO's toe
//!   sign. The front's top point z is also the setup's caster.

use anyhow::Result;

use super::align::{self, Ac1Springs, Alignment, Kin};
use super::pbx::{self, at, f, i};
use super::{Ctx, G};
use crate::ac1::ini::Ini;
use crate::io::pb::{Msg, Val};
use crate::source::{Axle, Geometry};

/// Travel caps (OURS): the stock p90 of bumpStopUp Range and the p50 of
/// bumpStopDown Range (0.09 / 0.045 m). AC1 BUMPSTOP_DN is often a far hard
/// limit (0.16 m on ks_mazda_miata's rear) that lets the wheel hang into
/// the arch at full droop (evoview anim_tyre_in_body).
const BUMP_MAX: f64 = 0.09;
/// BumpStopData 6 `damping`: the stock median over the stops that carry it,
/// bump 400 (135 of 142 stock stops) / droop 500 (132 of 142), measured by
/// examples/bumpstops.rs (tools/bumpstops_stock.tsv).
const BUMP_DAMPING_UP: f64 = 400.0;
const BUMP_DAMPING_DOWN: f64 = 500.0;
const DROOP_MAX: f64 = 0.05;

fn pts_msg(p: &[[f64; 3]]) -> Msg {
    let mut m = Msg::default();
    for (k, v) in p.iter().enumerate() {
        m.set(k as u32 + 1, pbx::v3(*v));
    }
    m
}

/// AC1's springs of one corner as its rest sees them (suspensions.ini
/// `sec`; the [HEAVE_*] spring only on all-wishbone cars, as AC1's
/// Car::initHeaveSprings).
fn ac1_springs(si: &Ini, sec: &str, a: &Axle, heave_ok: bool) -> Ac1Springs {
    let n = |s: &str, k: &str| si.num(s, k).unwrap_or(0.0);
    let rate = |s: &str| Some(n(s, "BUMP_STOP_RATE")).filter(|v| *v != 0.0).unwrap_or(500000.0);
    let hv = format!("HEAVE_{sec}");
    let heave = (heave_ok && si.has(&hv) && n(&hv, "SPRING_RATE") != 0.0).then(|| {
        [n(&hv, "SPRING_RATE"), n(&hv, "PROGRESSIVE_SPRING_RATE"), n(&hv, "PACKER_RANGE"), rate(&hv), n(&hv, "BUMPSTOP_UP"), -n(&hv, "BUMPSTOP_DN")]
    });
    Ac1Springs {
        k: a.spring,
        progressive: a.progressive.unwrap_or(0.0),
        rod: a.rod_length,
        packer_range: n(sec, "PACKER_RANGE"),
        bump_rate: rate(sec),
        bump_progressive: n(sec, "BUMP_STOP_PROGRESSIVE"),
        bump_up: n(sec, "BUMPSTOP_UP"),
        bump_dn: -n(sec, "BUMPSTOP_DN"),
        heave,
    }
}

/// The collar (m) at which EVO's coilover holds the spring force `f` (N,
/// along its own travel measure) at travel `t`: its spring pushes
/// (kp c + k) c with c = t + collar (as AC1's with c = t + ROD_LENGTH).
pub fn collar_for(k: f64, kp: f64, f: f64, t: f64) -> f64 {
    let c = if kp > 0.0 { (-k + (k * k + 4.0 * kp * f).sqrt()) / (2.0 * kp) } else { f / k.max(1.0) };
    c - t
}

/// The ride height (mm) of a pickup point (`pickup` m below the CoG) over
/// the tyres' contacts with the hub `y` m above its design height
/// (`base_y` from the CoG) and the tyre (radius) squashed `tdef` m: what
/// the game measures for the setup's target heights.
pub fn ride_mm(radius: f64, tdef: f64, base_y: f64, y: f64, pickup: f64) -> f64 {
    (radius - tdef - (base_y + y) + pickup) * 1000.0
}

/// The front's top point z the setup's caster carries: the double
/// wishbone's WBTYRE_TOP, the strut's STRUT_CAR.
pub fn caster_z(g: &Geometry) -> Option<f64> {
    match g {
        Geometry::DoubleWishbone(p) => Some(p[4][2]),
        Geometry::Strut(p) => Some(p[0][2]),
        _ => None,
    }
}

/// The geometry message of one axle.
fn geometry(c: &mut Ctx, a: &Axle, al: Option<Alignment>, sec: &str) -> Msg {
    let mut g = Msg::default();
    let mut basic = Msg::default();
    let is_axle = matches!(a.geometry, Geometry::Axle { .. });
    f(&mut basic, 3, if is_axle { (a.hub_mass * 0.3).max(20.0) } else { a.hub_mass });
    f(&mut basic, 4, al.map_or(a.toe_out, |x| x.toe_out_linear));
    f(&mut basic, 5, al.map_or(a.static_camber_deg, |x| x.static_camber));
    f(&mut basic, 6, a.rim_offset);
    g.set(1, Val::Msg(basic));
    match &a.geometry {
        Geometry::DoubleWishbone(p) => g.set(2, Val::Msg(pts_msg(p))),
        Geometry::Strut(p) => g.set(3, Val::Msg(pts_msg(p))),
        Geometry::Axle { links, attach, leaf_lat_k, torque_reaction } => {
            let mut m = Msg::default();
            f(&mut m, 1, *attach);
            for (cs, ax) in links {
                m.push(3, pbx::v3(*cs));
                m.push(4, pbx::v3(*ax));
            }
            i(&mut m, 2, links.len() as i64);
            f(&mut m, 5, a.hub_mass);
            f(&mut m, 6, *leaf_lat_k);
            f(&mut m, 7, *torque_reaction);
            m.fields.sort_by_key(|x| x.num);
            g.set(4, Val::Msg(m));
        }
        Geometry::MultiLink(j) => {
            let mut m = Msg::default();
            for (cs, ty) in j {
                m.push(1, pbx::v3(*cs));
                m.push(2, pbx::v3(*ty));
            }
            m.fields.sort_by_key(|x| x.num);
            g.set(5, Val::Msg(m));
        }
        Geometry::Unknown => c.note(format!("physics: [{sec}] {} without all its points", a.kind)),
    }
    g
}

pub fn write(c: &mut Ctx) -> Result<()> {
    let ci = c.ini("car.ini").clone();
    let si = c.ini("suspensions.ini").clone();
    let m = c.d.mass_static;
    let share = [c.d.cg_front, 1.0 - c.d.cg_front];
    let cog = c.frame.cog;
    let axles = c.src.axles.clone();
    // AC1 builds heave springs only when every suspension is TYPE=DWB
    let all_dwb = axles.iter().all(|a| a.kind == "DWB");
    c.d.caster_z = caster_z(&axles[0].geometry);
    let mut coil: Vec<Msg> = Vec::new();
    let mut geos: Vec<Msg> = Vec::new();
    let mut base_y = [0.0; 2];
    let mut track = [0.0; 2];
    for (a, sec) in ["FRONT", "REAR"].iter().enumerate() {
        let ax = &axles[a];
        let k = ax.spring;
        let load = m * G * share[a] / 2.0;
        let sag = (load - ax.hub_mass * G).max(load * 0.5) / k;
        let by = ax.base_y;
        base_y[a] = by;
        track[a] = ax.track;
        // where the source model draws the wheel, from the CoG
        let cs = if a == 0 { ["LF", "RF"] } else { ["LR", "RR"] };
        let wy: Vec<f64> = cs.iter().filter_map(|k| c.frame.wheel_centres.get(*k)).map(|p| p[1]).collect();
        let w_vis = if wy.is_empty() { by } else { wy.iter().sum::<f64>() / wy.len() as f64 } - cog[1];
        let tdef = load / c.d.tyre_rate[a].max(1e5);
        let radius = Some(c.d.tyre_radius[a]).filter(|r| *r > 0.05).unwrap_or(c.frame.tyres[a].radius);
        // AC1's rest (hub height over design): its springs, packers, stops
        // and heave spring against the static load (AC1 runs DWB / STRUT on
        // these points, AXLE / ML with the spring on the hub height; other
        // TYPEs, e.g. CSP's COSMIC, rest on their own model: the drawn pose)
        let ac1_kin = matches!(ax.kind.as_str(), "DWB" | "STRUT");
        let kin = Kin::new(&ax.geometry, ax.rim_offset).filter(|_| ac1_kin);
        let springs = ac1_springs(&si, sec, ax, all_dwb);
        let rack = -ax.toe_out;
        let solved = match (&kin, ax.kind.as_str()) {
            (Some(kn), _) => align::ac1_rest(Some(kn), &springs, sag * k, rack),
            (None, "AXLE" | "ML") => align::ac1_rest(None, &springs, sag * k, rack),
            _ => None,
        };
        let drawn = w_vis - by - tdef;
        let y = solved.unwrap_or(drawn);
        // the coilover's own travel (a strut's along the strut) and the
        // collar that carries the load there: (kp c + k) c = load / ratio
        let (t, mr) = align::spring_at(kin.as_ref(), y, rack, &mut [0.0; 6]).filter(|v| v.1 > 0.2).unwrap_or((y, 1.0));
        let collar = collar_for(k, ax.progressive.unwrap_or(0.0), sag * k / mr, t);
        let x = t;
        let up = (ax.bump_stop_up - y).clamp(0.01, BUMP_MAX).max(x.abs() + 0.015);
        let dn = (ax.bump_stop_down + y).clamp(0.01, DROOP_MAX).max(x.abs() + 0.015);
        c.d.spring[a] = k;
        c.d.sag[a] = sag;
        c.d.rest_x[a] = x;
        c.d.collar[a] = collar;
        c.d.bump_up[a] = up;
        c.d.bump_dn[a] = dn;
        let pickup = ci.num("RIDE", if a == 0 { "PICKUP_FRONT_HEIGHT" } else { "PICKUP_REAR_HEIGHT" }).unwrap_or(-0.3);
        let ride = |y: f64| ride_mm(radius, tdef, by, y, pickup);
        c.d.target_height_mm[a] = ride(y).round();
        match solved {
            Some(_) => c.note(format!(
                "physics: {sec} ride height at rest: AC1's {:.0} mm at the pickups ({:+.1} mm travel); the drawn model's {:.0} mm ({:+.1} mm)",
                ride(y), y * 1000.0, ride(drawn), drawn * 1000.0
            )),
            None => c.note(format!("physics: {sec} {} rest not solved: ride height {:.0} mm at the pickups as the model is drawn", ax.kind, ride(drawn))),
        }
        // CoiloverData
        let mut co = c.cd.sub(2).and_then(|x| x.sub(if a == 0 { 8 } else { 9 })).unwrap_or_default();
        f(&mut co, 1, k);
        pbx::fo(&mut co, 2, ax.progressive);
        for (num, range, damping) in [(3u32, up, BUMP_DAMPING_UP), (4u32, dn, BUMP_DAMPING_DOWN)] {
            // damping only where the template's stop has one (stock cars omit it on some stops)
            let template_damped = co.sub(num).map(|b| b.get(6).is_some()).unwrap_or(false);
            let b = co.msg_mut(num)?;
            f(b, 1, range);
            f(b, 2, 0.01);
            f(b, 3, ax.bump_stop_rate * 0.01);
            f(b, 4, 1.5);
            f(b, 5, 0.02);
            pbx::fo(b, 6, template_damped.then_some(damping));
        }
        f(&mut co, 5, collar);
        {
            let d = co.msg_mut(6)?;
            let dm = &ax.dampers;
            {
                let fa = d.msg_mut(1)?;
                f(fa, 1, dm.fast_bump);
                f(fa, 2, dm.fast_rebound);
            }
            {
                let sl = d.msg_mut(2)?;
                f(sl, 1, dm.bump);
                f(sl, 2, dm.rebound);
            }
            f(d, 3, dm.fast_bump_threshold);
            f(d, 4, dm.fast_rebound_threshold);
            d.remove(13);
            d.remove(14);
        }
        co.remove(7);
        co.remove(8);
        co.fields.sort_by_key(|x| x.num);
        coil.push(co);
        // alignment: AC1's at its rest, carried to ours (the same rest
        // unless AC1's did not solve: AC1's linear one, sag - ROD_LENGTH)
        let al = kin.as_ref().and_then(|kn| align::carry(kn, ax.static_camber_deg, ax.toe_out, solved.unwrap_or(sag - ax.rod_length), y));
        c.d.align[a] = al;
        match al {
            Some(l) => c.note(format!(
                "physics: {sec} alignment: AC1 at rest ({:+.1} mm) camber {:+.2} toe {:+.3} caster {:+.2} KPI {:+.2} deg; ours at {:+.1} mm: static camber {:+.2} (AC1 {:+.2}), toe_out_linear {:+.6} m (AC1 TOE_OUT {:+.6})",
                l.rest_ac1 * 1000.0, l.camber, l.toe, l.caster, l.kpi, l.rest_ours * 1000.0, l.static_camber, ax.static_camber_deg, l.toe_out_linear, ax.toe_out
            )),
            None => c.note(format!("physics: {sec} {} alignment not solved: STATIC_CAMBER / TOE_OUT as they are", ax.kind)),
        }
        geos.push(geometry(c, ax, al, sec));
        c.note(format!(
            "physics: {sec} {} k {k:.0} N/m, sag {:.3} m, rest x {:+.3} m, collar {collar:.3} m, bump {up:.3} / droop {dn:.3} m, ride target {:.0} mm",
            ax.kind, sag, x, c.d.target_height_mm[a]
        ));
    }
    c.d.track = track;
    let arb = [axles[0].arb, axles[1].arb];
    let sp = at(&mut c.cd, &[2])?;
    f(sp, 2, c.d.wheelbase);
    f(sp, 3, c.d.cg_front);
    f(sp, 50, base_y[0]);
    f(sp, 51, base_y[1]);
    f(sp, 52, track[0]);
    f(sp, 53, track[1]);
    sp.set(8, Val::Msg(coil[0].clone()));
    sp.set(9, Val::Msg(coil[1].clone()));
    sp.set(40, Val::Msg(geos[0].clone()));
    sp.set(41, Val::Msg(geos[1].clone()));
    sp.remove(17);
    for (num, v) in [(18u32, arb[0]), (19, arb[1])] {
        let a = sp.msg_mut(num)?;
        f(a, 1, v.max(0.0));
        a.set(2, Val::Msg(Msg::default()));
    }
    // flex bars (twist beams) are the donor's: the source has none
    for num in [24u32, 25] {
        let mut fb = Msg::default();
        fb.set(2, Val::Msg(Msg::default()));
        sp.set(num, Val::Msg(fb));
    }
    sp.remove(60);
    sp.remove(61);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC1 ks_mazda_miata (suspensions.ini, car.ini, tyres.ini): AC1's own
    /// rest is 6.3 mm into droop at the front (sag 129 mm < ROD_LENGTH
    /// 135 mm) and 0.6 mm into bump at the rear, the pickups 144 / 148 mm
    /// over the contacts with the converted car's tyres; the drawn model
    /// (35.7 / 34.8 mm into droop) had them 30 / 35 mm higher. The collars
    /// then reproduce that rest in EVO's coilover.
    #[test]
    fn miata_rest_ride() {
        let front = Geometry::DoubleWishbone([
            [0.39155, 0.08791, 0.09822], [0.40073, 0.06834, -0.11636], [0.43256, -0.09858, -0.01857], [0.43256, -0.09858, -0.35385],
            [0.12921, 0.12008, -0.01286], [0.08764, -0.09195, 0.00361], [0.43253, -0.083015, 0.11588], [0.07407, -0.07123, 0.10616],
        ]);
        let rear = Geometry::DoubleWishbone([
            [0.364486, 0.113219, 0.122937], [0.364486, 0.113219, -0.049422], [0.499486, -0.068281, 0.160305], [0.499486, -0.068281, -0.160159],
            [0.151872, 0.120070, 0.036855], [0.136869, -0.099061, 0.0], [0.499486, -0.068281, -0.160159], [0.136869, -0.098061, -0.160159],
        ]);
        // 1080 kg + 24 l, CG_LOCATION 0.515, HUB_MASS 29.5 / 28
        let m = 1080.0 + 24.0 * crate::car::physics::KG_PER_LITRE;
        // (geometry, share, hub mass, k, ROD_LENGTH, BUMPSTOP_UP / DN, TOE_OUT, PICKUP, rest mm, ride mm)
        for (g, share, hub, k, rod, up, dn, toe, pickup, y_mm, ride) in [
            (front, 0.515, 29.5, 19300.0, 0.135, 0.06, 0.105, -0.00009, -0.30, -6.3, 144.0),
            (rear, 0.485, 28.0, 17900.0, 0.130, 0.07, 0.165, 0.00007, -0.29, 0.6, 148.0),
        ] {
            let load = m * G * share / 2.0;
            let sag = (load - hub * G).max(load * 0.5) / k;
            let s = Ac1Springs { k, rod, packer_range: 0.28, bump_rate: 35000.0, bump_up: up, bump_dn: -dn, ..Default::default() };
            let kin = Kin::new(&g, 0.045).unwrap();
            let y = align::ac1_rest(Some(&kin), &s, sag * k, -toe).unwrap();
            assert!((y * 1000.0 - y_mm).abs() < 0.1, "rest {} for {y_mm}", y * 1000.0);
            // the converted car's tyre: radius 0.2888, the template's 254200 N/m
            let r = ride_mm(0.2888, load / 254200.0, -0.16, y, pickup);
            assert!((r - ride).abs() < 1.0, "ride {r} for {ride}");
            // a wishbone's spring is the hub height: EVO's coilover holds
            // the load at the same travel with the collar sag - y
            let (t, mr) = align::spring_at(Some(&kin), y, -toe, &mut [0.0; 6]).unwrap();
            assert_eq!((t, mr), (y, 1.0));
            let c = collar_for(k, 0.0, sag * k, t);
            assert!((c - (sag - y)).abs() < 1e-12 && (k * (t + c) - sag * k).abs() < 1e-6);
        }
    }

    /// AC1 ks_toyota_ae86's front strut at its rest (44.3 mm, align.rs):
    /// the coilover travel is the strut's shortening, and the collar holds
    /// the load through the strut's motion ratio; with a progressive rate
    /// the quadratic is solved, not the linear sag.
    #[test]
    fn ae86_strut_collar() {
        let g = Geometry::Strut([
            [0.177, 0.5262, -0.018], [0.135, -0.1238, 0.01125], [0.440, -0.0688, 0.425], [0.440, -0.0688, 0.0],
            [0.135, -0.1238, 0.01125], [0.440, -0.0688, -0.100], [0.135, -0.1238, -0.100],
        ]);
        let kin = Kin::new(&g, 0.098).unwrap();
        let s = Ac1Springs { k: 18000.0, rod: 0.08, packer_range: 0.18, bump_rate: 30000.0, bump_up: 0.1, bump_dn: -0.045, ..Default::default() };
        let load = 2194.27;
        let y = align::ac1_rest(Some(&kin), &s, load, -0.0001).unwrap();
        let (t, mr) = align::spring_at(Some(&kin), y, -0.0001, &mut [0.0; 6]).unwrap();
        assert!(t < y && mr > 0.9 && mr < 1.0, "t {t} mr {mr}");
        // AC1's own collar is ROD_LENGTH: the same balance
        let c = collar_for(18000.0, 0.0, load / mr, t);
        assert!((c - 0.08).abs() < 1e-6, "{c}");
        // progressive: (kp c + k) c = f at c = t + collar
        let c = collar_for(18000.0, 50000.0, load / mr, t);
        let cc = t + c;
        assert!(((50000.0 * cc + 18000.0) * cc - load / mr).abs() < 1e-6);
    }
}
