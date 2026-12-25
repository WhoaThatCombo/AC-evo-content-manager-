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
//!   median -25 mm, mx5_na -39 / -43 mm; examples/dev/ridetwins.rs), and the
//!   game spawns on the stored collars. AC1 models are often drawn at droop:
//!   ks_mazda_miata's AC1 rest is 30 / 35 mm lower than its model (the same
//!   size as Kunos' own mx5_na), ks_lamborghini_countach's front 33 mm,
//!   ks_ferrari_f2004's front 26 mm.
//!   The body mesh stays on the CoG (`bodyMeshOffset` = GRAPHICS_OFFSET), so
//!   it sits over the wheels as AC1 shows it.
//! - Travel: the ranges are measured from the design position in the
//!   coilover's own travel (up acts at x > range, down at x < -range: many
//!   stock ranges are negative), as AC1's stops are, so AC1's go over as
//!   they are (`stops_of`): in bump whichever it meets first of BUMPSTOP_UP
//!   and the corner's packer (PACKER_RANGE - ROD_LENGTH; the packer comes
//!   first on 387 of the fleet's axles, abarth500's front 35 mm against 75).
//!   OURS: at most 0.09 / 0.05 m of bump / droop from the rest (from the
//!   design position when the car rests short of it), and the rest itself
//!   at least STOP_CLEAR inside.
//! - Alignment (align.rs): AC1's camber / toe at its own rest become the
//!   setup's targets; the basic data's static camber / toe_out_linear (and
//!   the setup's) are what gives them at the converted car's rest (the same
//!   rest now, so AC1's STATIC_CAMBER / TOE_OUT carry over), with EVO's toe
//!   sign. The front's top point z is also the setup's caster. A live axle
//!   (AC1 AXLE: wheels square on the rigid axle, STATIC_CAMBER / TOE_OUT
//!   without effect) gets camber / toe 0 everywhere, as stock ae86's rear.
//!   ML (no fleet car uses it; EVO's multi-link has no stock car to check
//!   its toe against) keeps STATIC_CAMBER / TOE_OUT as they are.
//! - Heave springs (`heave_of`): AC1 [HEAVE_FRONT] / [HEAVE_REAR] ->
//!   CarData heaveSprings (front [0], rear [1]: stock ks_ferrari_f2004 has
//!   AC1's SPRING_RATE 130000 / 90000 and HEAVE_FRONT's dampers there) and
//!   the setup's fifth / sixth spring and damper. The game, like AC1, runs
//!   it on the axle's mean hub height with the corners' mean collar, so the
//!   corner collar is solved for corner + heave spring together.
//! - CSP's COSMIC (36 fleet cars, both axles) is a free multibody (bodies,
//!   hinges, coilovers between any two) with no EVO counterpart: it keeps
//!   the drawn pose, takes its coilovers' rates at the wheel and gets plain
//!   wishbones (`source::ac1::PLAIN`).

use anyhow::Result;

use super::align::{self, Ac1Springs, Alignment, Kin};
use super::pbx::{self, at, f, i};
use super::{Ctx, G};
use crate::ac1::ini::Ini;
use crate::io::pb::{Msg, Val};
use crate::source::{Axle, Geometry};

/// The least travel left at rest before a stop (m): the setup's collars
/// hold the rest with the springs alone, so it must not sit on a stop.
const STOP_CLEAR: f64 = 0.005;
/// Travel caps (OURS): the stock p90 of bumpStopUp Range and the p50 of
/// bumpStopDown Range (0.09 / 0.045 m). AC1 BUMPSTOP_DN is often a far hard
/// limit (0.16 m on ks_mazda_miata's rear) that lets the wheel hang into
/// the arch at full droop (evoview anim_tyre_in_body).
const BUMP_MAX: f64 = 0.09;
/// BumpStopData 6 `damping`: the stock median over the stops that carry it,
/// bump 400 (135 of 142 stock stops) / droop 500 (132 of 142), measured by
/// examples/dev/bumpstops.rs (tools/bumpstops_stock.tsv).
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

/// AC1's bump and droop stops in the coilover's travel from design (m, the
/// droop one positive; infinite = none): a wishbone's BUMPSTOP_UP / DN (0 =
/// none) and packer, a strut's packer on the strut and stops on the hub
/// height (never none: 0 stops at design), a live axle's stops only, none on
/// a multi-link; another TYPE's as the source has them.
fn stops_of(si: &Ini, sec: &str, ax: &Axle, kin: Option<&Kin>, rack: f64) -> (f64, f64) {
    let n = |k: &str| si.num(sec, k).unwrap_or(0.0);
    let some = |v: f64| if v != 0.0 { v } else { f64::INFINITY };
    let packer = some(n("PACKER_RANGE")) - ax.rod_length;
    match ax.kind.as_str() {
        "DWB" => (some(n("BUMPSTOP_UP")).min(packer), some(n("BUMPSTOP_DN"))),
        "STRUT" => {
            let at = |y: f64| align::spring_at(kin, y, rack, &mut [0.0; 6]).map_or(y, |v| v.0);
            (at(n("BUMPSTOP_UP")).min(packer), -at(-n("BUMPSTOP_DN")))
        }
        "AXLE" => (some(n("BUMPSTOP_UP")), some(n("BUMPSTOP_DN"))),
        "ML" => (f64::INFINITY, f64::INFINITY),
        _ => (ax.bump_stop_up, ax.bump_stop_down),
    }
}

/// The coilover's stop ranges from AC1's, at the rest travel `x`.
fn stop_ranges((up, dn): (f64, f64), x: f64) -> (f64, f64) {
    (up.min(BUMP_MAX + x.max(0.0)).max(x + STOP_CLEAR), dn.min(DROOP_MAX - x.min(0.0)).max(-x + STOP_CLEAR))
}

/// AC1's springs of one corner as its rest sees them (suspensions.ini
/// `sec`; the [HEAVE_*] spring only on all-wishbone cars, as AC1's
/// Car::initHeaveSprings). AC1's AXLE has no packer and stops of a fixed
/// 500000 N/m (SuspensionAxle::step); its ML neither packer (never loaded)
/// nor stops (SuspensionML::step).
fn ac1_springs(si: &Ini, sec: &str, a: &Axle, heave_ok: bool) -> Ac1Springs {
    let n = |s: &str, k: &str| si.num(s, k).unwrap_or(0.0);
    let rate = |s: &str| Some(n(s, "BUMP_STOP_RATE")).filter(|v| *v != 0.0).unwrap_or(500000.0);
    let hv = format!("HEAVE_{sec}");
    let heave = (heave_ok && si.has(&hv) && n(&hv, "SPRING_RATE") != 0.0).then(|| {
        [n(&hv, "SPRING_RATE"), n(&hv, "PROGRESSIVE_SPRING_RATE"), n(&hv, "PACKER_RANGE"), rate(&hv), n(&hv, "BUMPSTOP_UP"), -n(&hv, "BUMPSTOP_DN")]
    });
    let (axle, ml) = (a.kind == "AXLE", a.kind == "ML");
    Ac1Springs {
        k: a.spring,
        progressive: a.progressive.unwrap_or(0.0),
        rod: a.rod_length,
        packer_range: if axle || ml { 0.0 } else { n(sec, "PACKER_RANGE") },
        bump_rate: if axle { 500000.0 } else { rate(sec) },
        bump_progressive: if axle || ml { 0.0 } else { n(sec, "BUMP_STOP_PROGRESSIVE") },
        bump_up: if ml { 0.0 } else { n(sec, "BUMPSTOP_UP") },
        bump_dn: if ml { 0.0 } else { -n(sec, "BUMPSTOP_DN") },
        heave,
    }
}

/// An axle's heave (third) spring in EVO's terms: CarData heaveSprings
/// (a CoiloverData per axle) and the setup's springs / dampers 5 and 6.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct Heave {
    pub k: f64,
    pub progressive: f64,
    /// stop ranges on the axle's mean hub height from design (m; the down
    /// one positive, the game negates it) and their Force at `HEAVE_STOP_REF`
    pub up: f64,
    pub up_force: f64,
    pub dn: f64,
    pub dn_force: f64,
    /// slow bump, slow rebound, fast bump, fast rebound, fast thresholds
    /// bump / rebound
    pub damp: [f64; 6],
}

/// The heave stops' Reference (m): Force = rate x 0.01 with Gamma 1 is
/// AC1's linear rate.
const HEAVE_STOP_REF: f64 = 0.01;

/// AC1's [HEAVE_`sec`] as EVO's heave coilover; None without one (or a
/// SPRING_RATE of 0, which AC1 skips). `y` = the axle's rest (hub height
/// over design), `rod` = the corners' ROD_LENGTH.
///
/// Both games build the heave spring only when all four corners are
/// double wishbones (AC1 Car::initHeaveSprings; EVO 20260907
/// FUN_142229670 "IGNORING HEAVE SPRING BECAUSE SUSPENSION {} IS NOT
/// DOUBLE WISHBONE") and run it the same way (AC1 HeaveSpring::step, EVO
/// FUN_1423f7fe0 + FUN_142418da0): travel = the mean of the two hubs'
/// heights over design, the spring compressed travel + the MEAN OF THE TWO
/// CORNERS' rod / collar (the heave's own ROD_LENGTH / collar is replaced
/// whenever a corner spring is non-zero), and the full force on each hub.
/// So EVO's heave holds the same (k + kp c) c as AC1's at the same rest.
/// AC1's stops (BUMPSTOP_UP / DN on the mean height, a fixed 500000 N/m)
/// and packer (PACKER_RANGE on the compression, BUMP_STOP_RATE) become the
/// coilover's bump stops (EVO: x > up.range, x < -down.range, x the mean
/// height): the up stop is whichever of the two AC1 meets first, both kept
/// clear of the rest (as the corners') so the rest holds.
pub fn heave_of(si: &Ini, sec: &str, y: f64, rod: f64) -> Option<Heave> {
    let hv = format!("HEAVE_{sec}");
    let n = |k: &str| si.num(&hv, k).unwrap_or(0.0);
    if !si.has(&hv) || n("SPRING_RATE") == 0.0 {
        return None;
    }
    let mut up = (1.0, 500000.0);
    if n("BUMPSTOP_UP") != 0.0 {
        up = (n("BUMPSTOP_UP"), 500000.0);
    }
    if n("PACKER_RANGE") != 0.0 && n("PACKER_RANGE") - rod < up.0 {
        up = (n("PACKER_RANGE") - rod, Some(n("BUMP_STOP_RATE")).filter(|v| *v != 0.0).unwrap_or(500000.0));
    }
    let dn = if n("BUMPSTOP_DN") != 0.0 { n("BUMPSTOP_DN") } else { 1.0 };
    // AC1 Damper::load: a threshold of 0 is 0.2 m/s, a fast rate of 0 the slow one
    let or = |v: f64, d: f64| if v != 0.0 { v } else { d };
    let (b, r) = (n("DAMP_BUMP"), n("DAMP_REBOUND"));
    Some(Heave {
        k: n("SPRING_RATE"),
        progressive: n("PROGRESSIVE_SPRING_RATE"),
        up: up.0.max(y + STOP_CLEAR),
        up_force: up.1 * HEAVE_STOP_REF,
        dn: dn.max(-y + STOP_CLEAR),
        dn_force: 500000.0 * HEAVE_STOP_REF,
        damp: [b, r, or(n("DAMP_FAST_BUMP"), b), or(n("DAMP_FAST_REBOUND"), r), or(n("DAMP_FAST_BUMPTHRESHOLD"), 0.2), or(n("DAMP_FAST_REBOUNDTHRESHOLD"), 0.2)],
    })
}

/// The heave spring's CoiloverData, on the axle's corner coilover `co`
/// (the template's message layout); `h` None = an inert one (k 0) for an
/// axle without one beside one that has it: the game reads the front's
/// as heaveSprings[0] and the rear's as [1] whenever the list is not empty.
fn heave_coilover(co: &Msg, h: Option<&Heave>) -> Result<Msg> {
    let z = Heave { up: 1.0, up_force: 0.0, dn: 1.0, dn_force: 0.0, ..Default::default() };
    let h = h.unwrap_or(&z);
    let mut m = co.clone();
    f(&mut m, 1, h.k);
    pbx::fo(&mut m, 2, Some(h.progressive).filter(|v| *v != 0.0));
    for (num, range, force) in [(3u32, h.up, h.up_force), (4u32, h.dn, h.dn_force)] {
        let b = m.msg_mut(num)?;
        f(b, 1, range);
        f(b, 2, HEAVE_STOP_REF);
        f(b, 3, force);
        f(b, 4, 1.0);
        f(b, 5, 0.02);
        b.remove(6);
    }
    let d = m.msg_mut(6)?;
    {
        let fa = d.msg_mut(1)?;
        f(fa, 1, h.damp[2]);
        f(fa, 2, h.damp[3]);
    }
    {
        let sl = d.msg_mut(2)?;
        f(sl, 1, h.damp[0]);
        f(sl, 2, h.damp[1]);
    }
    f(d, 3, h.damp[4]);
    f(d, 4, h.damp[5]);
    Ok(m)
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
    // unsolved: AC1's TOE_OUT in EVO's sign (see setup::ac1_toe_deg)
    f(&mut basic, 4, al.map_or_else(|| a.toe_out * super::setup::steer_arm(&a.geometry).map_or(1.0, f64::signum), |x| x.toe_out_linear));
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
        // a heave spring (wishbones only: travel t = y) shares the collar
        // (the game sets it to the corners' mean) and carries its share
        let heave = if all_dwb { heave_of(&si, sec, y, ax.rod_length) } else { None };
        let (kc, kpc) = (k + heave.map_or(0.0, |h| h.k), ax.progressive.unwrap_or(0.0) + heave.map_or(0.0, |h| h.progressive));
        let collar = collar_for(kc, kpc, sag * k / mr, t);
        c.d.heave[a] = heave;
        if let Some(h) = heave {
            c.note(format!(
                "physics: HEAVE_{sec} k {:.0} N/m + {:.0} N/m^2 at {:+.1} mm compression (corner {:.0} N/m); stops up {:.3} / down {:.3} m; dampers {:.0} / {:.0} (fast {:.0} / {:.0}) N s/m",
                h.k, h.progressive, (y + collar) * 1000.0, k, h.up, h.dn, h.damp[0], h.damp[1], h.damp[2], h.damp[3]
            ));
        }
        let x = t;
        let ac1_stops = stops_of(&si, sec, ax, kin.as_ref(), rack);
        let (up, dn) = stop_ranges(ac1_stops, x);
        let bump_force = ax.bump_stop_rate * 0.01;
        if ac1_stops.0 < x + STOP_CLEAR {
            c.note(format!("physics: {sec} rests on AC1's packer / bump stop ({:+.1} mm travel, stop at {:+.1}); the springs hold it here", x * 1000.0, ac1_stops.0 * 1000.0));
        }
        c.d.spring[a] = k;
        c.d.sag[a] = sag * k / kc;
        c.d.rest_x[a] = x;
        c.d.collar[a] = collar;
        c.d.bump_up[a] = up;
        c.d.bump_dn[a] = dn;
        c.d.bump_force[a] = bump_force;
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
            f(b, 3, bump_force);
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
        // AC1's live axle has no camber and no toe of its own: the wheels
        // sit square on the rigid axle (SuspensionAxle::getHubWorldMatrix),
        // STATIC_CAMBER / TOE_OUT unread or unused; so zero targets and
        // zero static camber / toe_out_linear (as stock ae86's rear
        // setups: no camber / toe targets)
        let al = match ax.kind.as_str() {
            "AXLE" => Some(Alignment { rest_ac1: solved.unwrap_or(y), rest_ours: y, ..Default::default() }),
            _ => al,
        };
        c.d.align[a] = al;
        match al {
            Some(_) if ax.kind == "AXLE" => c.note(format!(
                "physics: {sec} AXLE alignment: camber / toe 0 (AC1's rigid axle ignores STATIC_CAMBER {:+.2} / TOE_OUT {:+.6})",
                ax.static_camber_deg, ax.toe_out
            )),
            Some(l) => c.note(format!(
                "physics: {sec} alignment: AC1 at rest ({:+.1} mm) camber {:+.2} toe {:+.3} caster {:+.2} KPI {:+.2} deg; ours at {:+.1} mm: static camber {:+.2} (AC1 {:+.2}), toe_out_linear {:+.6} m (AC1 TOE_OUT {:+.6})",
                l.rest_ac1 * 1000.0, l.camber, l.toe, l.caster, l.kpi, l.rest_ours * 1000.0, l.static_camber, ax.static_camber_deg, l.toe_out_linear, ax.toe_out
            )),
            None => c.note(format!("physics: {sec} {} alignment not solved: STATIC_CAMBER / TOE_OUT as they are", ax.kind)),
        }
        if ax.geometry == Geometry::DoubleWishbone(crate::source::ac1::PLAIN) {
            c.note(format!("physics: {sec} suspension TYPE={} has no counterpart in the game: plain wishbones with the car's own spring and damper rates", ax.kind));
        }
        geos.push(geometry(c, ax, al, sec));
        c.note(format!(
            "physics: {sec} {} k {k:.0} N/m, sag {:.3} m, rest x {:+.3} m, collar {collar:.3} m, bump {up:.3} / droop {dn:.3} m, ride target {:.0} mm",
            ax.kind, sag, x, c.d.target_height_mm[a]
        ));
    }
    c.d.track = track;
    let arb = [axles[0].arb, axles[1].arb];
    // an active bar (ctrl_arb_front / _rear.ini): the controller's output is
    // the rate every step in place of the file's, in both games (AC1
    // AntirollBar::step, EVO 20261209 FUN_142697a20); ks_mclaren_p1 has
    // FRONT=0 / REAR=0 and 78000 N/m from its controllers
    let mut arb_ctrl = [Msg::default(), Msg::default()];
    for (a, side) in ["front", "rear"].into_iter().enumerate() {
        let st = super::ctrl::read_unknown_at_0(c, &format!("ctrl_arb_{side}.ini"), "anti-roll bar").unwrap_or_default();
        if st.is_empty() {
            continue;
        }
        let (m, files) = super::ctrl::message(&st, &format!("{}\\data\\ctrl_arb_{side}_controller", c.base));
        for (p, b) in files {
            c.put(&p, b);
        }
        arb_ctrl[a] = m;
        c.note(format!("physics: {side} anti-roll bar rate from ctrl_arb_{side}.ini ({} stages) in place of {:.0} N/m", st.len(), arb[a]));
    }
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
    if c.d.heave.iter().any(|h| h.is_some()) {
        for a in 0..2 {
            sp.push(17, Val::Msg(heave_coilover(&coil[a], c.d.heave[a].as_ref())?));
        }
    }
    for ((num, v), ctl) in [(18u32, arb[0]), (19, arb[1])].into_iter().zip(arb_ctrl) {
        let a = sp.msg_mut(num)?;
        f(a, 1, v.max(0.0));
        a.set(2, Val::Msg(ctl));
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

    /// The layout for sources without one: the wheel neither steers itself
    /// nor leans much over the travel.
    #[test]
    fn plain_wishbones_behave() {
        let kin = Kin::new(&Geometry::DoubleWishbone(crate::source::ac1::PLAIN), 0.0).unwrap();
        let mut u = [0.0; 6];
        let at = |y: f64, u: &mut [f64; 6]| { let p = kin.pose(y, 0.0, u).unwrap(); (p.toe(), p.camber()) };
        let (t0, c0) = at(0.0, &mut u);
        for y in [0.03, 0.06, 0.03, -0.03, -0.06] {
            let (t, c) = at(y, &mut u);
            println!("{y:+.2} toe {:+.3} camber {:+.3}", t - t0, c - c0);
            assert!((t - t0).abs() < 0.15 && (c - c0).abs() < 2.5, "{y}: toe {} camber {}", t - t0, c - c0);
        }
        let p = kin.pose(0.0, 0.0, &mut [0.0; 6]).unwrap();
        let (caster, kpi) = kin.axis_angles(&p);
        println!("caster {caster} kpi {kpi}");
        assert!((4.0..8.0).contains(&caster) && (6.0..12.0).contains(&kpi), "{caster} {kpi}");
    }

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

    /// AC1 ks_ferrari_f2004's suspensions.ini (the springs / heave parts).
    const F2004: &str = "[FRONT]\nTYPE=DWB\nROD_LENGTH=-0.010\nHUB_MASS=19\nSPRING_RATE=40000\nPROGRESSIVE_SPRING_RATE=20000\nBUMP_STOP_RATE=150000\nBUMPSTOP_UP=0.060\nBUMPSTOP_DN=0.100\nPACKER_RANGE=0.050\n\
        [HEAVE_FRONT]\nROD_LENGTH=0.00\nSPRING_RATE=130000\nPROGRESSIVE_SPRING_RATE=50000\nBUMP_STOP_RATE=250000\nBUMPSTOP_UP=0.060\nBUMPSTOP_DN=0.080\nPACKER_RANGE=0.100\nDAMP_BUMP=4610\nDAMP_FAST_BUMP=1700\nDAMP_FAST_BUMPTHRESHOLD=0.088\nDAMP_REBOUND=5560\nDAMP_FAST_REBOUND=2660\nDAMP_FAST_REBOUNDTHRESHOLD=0.180\n\
        [REAR]\nTYPE=DWB\nROD_LENGTH=-0.0400\nHUB_MASS=28.5\nSPRING_RATE=60000\nPROGRESSIVE_SPRING_RATE=10000\nBUMP_STOP_RATE=150000\nBUMPSTOP_UP=0.100\nBUMPSTOP_DN=0.200\nPACKER_RANGE=0.060\n\
        [HEAVE_REAR]\nROD_LENGTH=0.080\nSPRING_RATE=90000\nPROGRESSIVE_SPRING_RATE=10000\nBUMP_STOP_RATE=150000\nBUMPSTOP_UP=0.100\nBUMPSTOP_DN=0.300\nPACKER_RANGE=0.150\nDAMP_BUMP=4800\nDAMP_FAST_BUMP=1340\nDAMP_FAST_BUMPTHRESHOLD=0.088\nDAMP_REBOUND=4990\nDAMP_FAST_REBOUND=2180\nDAMP_FAST_REBOUNDTHRESHOLD=0.180\n";

    /// ks_ferrari_f2004's heave springs become EVO's: AC1's rates and
    /// dampers (stock EVO ks_ferrari_f2004 heaveSprings[0] holds the same
    /// k 130000 and HEAVE_FRONT's 4610 / 5560 / 1700 / 2660 / 0.088 / 0.18),
    /// the stop AC1 meets first (the 0.06 m hard stop before the packer at
    /// 0.10 + 0.01 m compression) at AC1's 500000 N/m. With the heave spring
    /// in the game the corner collar that holds AC1's rest is ROD_LENGTH
    /// again (it carried the heave's load too while the heave was dropped).
    #[test]
    fn f2004_heave() {
        let si = crate::ac1::ini::parse(F2004);
        let front = Geometry::DoubleWishbone([
            [0.6554, 0.08421, 0.04061], [0.6281, 0.05491, -0.3009], [0.7827, -0.1233, 0.01249], [0.7789, -0.1217, -0.4213],
            [0.19779, 0.11579, -0.01037], [0.13715, -0.10163, 0.0017], [0.6554, 0.08421, 0.1061], [0.15779, 0.11579, 0.1061],
        ]);
        let ax = Axle { kind: "DWB".into(), spring: 40000.0, progressive: Some(20000.0), rod_length: -0.01, hub_mass: 19.0, ..Default::default() };
        let s = ac1_springs(&si, "FRONT", &ax, true);
        assert_eq!(s.heave, Some([130000.0, 50000.0, 0.1, 250000.0, 0.06, -0.08]));
        // 605 kg + 80 l, CG_LOCATION 0.448, RIM_OFFSET 0.06, TOE_OUT 0.00012
        let load = (605.0 + 80.0 * crate::car::physics::KG_PER_LITRE) * G * 0.448 / 2.0;
        let f = load - 19.0 * G;
        let kin = Kin::new(&front, 0.06).unwrap();
        let y = align::ac1_rest(Some(&kin), &s, f, -0.00012).unwrap();
        // the corner and heave springs share it: (40000 + 130000) N/m on
        // (y - 0.01) compression and no packer / stop reached
        assert!(y - 0.01 < 0.05 && y < 0.06 && y > -0.08, "rest {y}");
        let h = heave_of(&si, "FRONT", y, -0.01).unwrap();
        assert_eq!((h.k, h.progressive, h.up, h.dn), (130000.0, 50000.0, 0.06, 0.08));
        assert_eq!((h.up_force, h.dn_force), (5000.0, 5000.0));
        assert_eq!(h.damp, [4610.0, 5560.0, 1700.0, 2660.0, 0.088, 0.18]);
        let c = collar_for(40000.0 + h.k, 20000.0 + h.progressive, f, y);
        assert!((c - -0.01).abs() < 1e-9, "collar {c}");
        // without the heave spring the corner alone had to carry it
        let alone = collar_for(40000.0, 20000.0, f, y);
        assert!(alone - c > 0.02, "corner-only collar {alone}");
        // the rear: the packer (0.15 + 0.04 m) lies past the 0.10 m stop
        let h = heave_of(&si, "REAR", 0.0, -0.04).unwrap();
        assert_eq!((h.k, h.up, h.dn), (90000.0, 0.1, 0.3));
        assert_eq!(h.damp, [4800.0, 4990.0, 1340.0, 2180.0, 0.088, 0.18]);
        // no section / a zero rate: none (AC1 skips a zero rate)
        assert!(heave_of(&crate::ac1::ini::parse("[HEAVE_FRONT]\nSPRING_RATE=0\n"), "FRONT", 0.0, 0.0).is_none());
        assert!(heave_of(&si, "SIDE", 0.0, 0.0).is_none());
    }

    /// The stops count from design, not from the rest. ks_toyota_ae86's
    /// front rests 44.3 mm into bump with 100 mm to its stop: measured from
    /// the rest the range came out 59 mm and left 15. abarth500's front meets
    /// its packer (0.115 - 0.08) before BUMPSTOP_UP 0.075.
    #[test]
    fn stops_from_design() {
        let ini = "[A]\nPACKER_RANGE=0.115\nBUMPSTOP_UP=0.075\nBUMPSTOP_DN=0\n[B]\nBUMPSTOP_UP=0.100\nBUMPSTOP_DN=0.045\nPACKER_RANGE=0.180\n";
        let si = crate::ac1::ini::parse(ini);
        let ax = |kind: &str, rod: f64| Axle { kind: kind.into(), rod_length: rod, ..Default::default() };
        let (up, dn) = stops_of(&si, "A", &ax("DWB", 0.08), None, 0.0);
        assert!((up - 0.035).abs() < 1e-12 && dn.is_infinite(), "{up} {dn}");
        // a live axle has no packer
        assert_eq!(stops_of(&si, "A", &ax("AXLE", 0.08), None, 0.0).0, 0.075);
        // (a strut without its linkage: the hub height)
        let s = stops_of(&si, "B", &ax("STRUT", 0.08), None, 0.0);
        assert!((s.0 - 0.1).abs() < 1e-12 && s.1 == 0.045, "{s:?}");
        let r = stop_ranges(s, 0.0443);
        assert!((r.0 - 0.1).abs() < 1e-12 && r.1 == 0.045, "{r:?}");
        // resting 30 mm into droop: the caps count from there
        let r = stop_ranges((0.2, 0.2), -0.03);
        assert!((r.0 - 0.09).abs() < 1e-12 && (r.1 - 0.08).abs() < 1e-12, "{r:?}");
        // a stop the rest sits on moves just clear of it
        let r = stop_ranges((0.02, f64::INFINITY), 0.03);
        assert!((r.0 - 0.035).abs() < 1e-12 && r.1 == 0.05, "{r:?}");
    }

    /// AC1's live axle (ks_toyota_ae86 [REAR]: PACKER_RANGE 0.12,
    /// BUMP_STOP_RATE 50000) has no packer and stops of 500000 N/m; its
    /// heave section would be ignored (not all wishbones).
    #[test]
    fn ae86_axle_springs() {
        let si = crate::ac1::ini::parse("[REAR]\nTYPE=AXLE\nROD_LENGTH=0.020\nSPRING_RATE=22000\nBUMP_STOP_RATE=50000\nBUMPSTOP_UP=0.120\nBUMPSTOP_DN=0.160\nPACKER_RANGE=0.120\n");
        let ax = Axle { kind: "AXLE".into(), spring: 22000.0, rod_length: 0.02, ..Default::default() };
        let s = ac1_springs(&si, "REAR", &ax, false);
        assert_eq!((s.packer_range, s.bump_rate, s.bump_up, s.bump_dn), (0.0, 500000.0, 0.12, -0.16));
        // spring on the hub height: (y + 0.02) 22000 = the load
        let y = align::ac1_rest(None, &s, 2000.0, 0.0).unwrap();
        assert!((y - (2000.0 / 22000.0 - 0.02)).abs() < 1e-9, "{y}");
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
