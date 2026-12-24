//! CarData general block, colliders, body offset, brakes, steering and the
//! electronics (ABS / TC / EDL / ESP).
//!
//! Field meanings checked on stock twins: `general.totalMass`, `fuel`,
//! `maxFuel`, `tankPosition` (from the CoG), `pickupFront/RearHeight` and
//! the box colliders are car.ini / colliders.ini values unchanged on
//! ks_mazda_mx5_na; `bodyMeshOffset.position` is AC1's GRAPHICS_OFFSET
//! (mx5_na: (0, -0.5, -0.08) against AC1 (0, -0.47, -0.075)), i.e. the
//! mesh origin relative to the physics CoG. Controls are car.ini [CONTROLS].
//! `bodyMeshOffset.rotation.x` is AC1's GRAPHICS_PITCH_ROTATION, same sign
//! and unit (degrees, nose down for +): both turn the drawn body on the
//! physics so its wheel arches sit over the wheels. Checked by what the turn
//! does: the angle between the model's wheel line and the one the wheels rest
//! on follows it with slope 0.81 on 66 AC1 cars (r 0.63) and with slope 0.70
//! on the 75 stock cars (r 0.77). It was written as 0: 251 of 397 cars were
//! drawn at the wrong rake, bmw_m3_e30_dtm by 1.6 degrees.
//!
//! Mass and inertia. Both games build the body the same way (AC1
//! `Car::initCarData` / `Car::updateBodyMass`, rustyAC chassis.rs; the
//! game's body init, "LOCAL INERTIA", and its once-a-second body update
//! 0x14223b220 in the 2026-09-07 build): ODE `dMassSetBoxTotal(body mass,
//! box x, y, z)` with body mass = total mass - the four suspensions'
//! masses + ballast (the game's 0x14221f460), and the fuel a separate
//! 0.5 m box of fuel x kg/l fixed at the tank position. So `totalMass` is
//! TOTALMASS (driver in, fuel out), `body_box_sizes` is [BASIC] INERTIA and
//! `tankPosition` is [FUELTANK] POSITION, all unchanged: the same box with
//! the same body mass is the same tensor. The box was clamped to the stock
//! range (71 cars, x 1.5 .. 2.06, y 0.55 .. 1.46, z 3.0 .. 5.0): 83 of the
//! 397 fleet cars moved, the Maserati 250F's roll inertia +76 %, the
//! traffic sedans' yaw -47 %. The game reads the box for nothing else, and
//! the twins carry it unchanged (f2004 1.8 / 0.55 / 3.6) or re-tuned with
//! no common scale (mx5_na x 1.66 -> 1.8, y 1.13 -> 0.8; 288 gto yaw +36 %,
//! ae86 -27 %), so AC1's box goes as it is and only a note marks one
//! outside the stock range. [EXPLICIT_INERTIA] INERTIA (no fleet car; AC1
//! reads no box then, and CSP sets the tensor diagonal) becomes the box
//! with that tensor at the game's body mass. A missing [FUELTANK] POSITION
//! is the CoG, as AC1 reads it (0, 0, 0). Fuel weighs [FUEL_EXT]
//! KG_PER_LITER when the car has one (r18 0.832, alpine a424 0.78), else
//! the stock 0.755 (every twin; AC1's own default is 0.74).
//!
//! Brakes. Both games put the pedal's torque the same way: each front
//! wheel gets total x front share, each rear wheel total x (1 - share),
//! and the handbrake torque goes to each rear wheel, the wheel taking the
//! larger of (ABS x pedal torque) and the handbrake (AC1 BrakeSystem::step
//! and Tyre::updateLockedState; the game's brake step and wheel torque, as
//! evoview's numeric cross-check transcribes them). So `totalTorque` is
//! MAX_TORQUE, `frontBias` FRONT_SHARE in percent and `handBrakeTorque`
//! HANDBRAKE_TORQUE, unchanged (supra_mkiv 2800 / 0.695 -> 2800 / 69.5; a
//! missing HANDBRAKE_TORQUE reads 0 in AC1). The other stock twins were
//! re-tuned, not rescaled (MAX_TORQUE x 0.78 F2004 .. x 1.86 MX-5 NA).
//!
//! Brake temperatures: AC1 runs disc temperatures (and fades the torque
//! with [TEMPS_xx] PERF_CURVE, deg C -> factor) only when brakes.ini has
//! [TEMPS_REAR]. The game's disc has the same two terms and three more, so
//! a BrakeDiscData with those three off is AC1's disc (`disc_record`). It
//! has to be a `.brakes` file named by BrakesData f12 / f13: the car
//! assembler empties the inline lists (f6 / f7) and fills them from those
//! files alone (20261209 FUN_1418cd280). The records used to be inline, as
//! ks_ferrari_288_gto's and ks_ferrari_f40_lm's old ones still are, so no
//! converted car faded, or braked weaker cold, as in AC1. A car without
//! temperatures names no file and gets the game's own disc (no fade), as the
//! stock road cars do; the discs heat either way, which is what the disc
//! shader's glow reads.
//!
//! ABS: AC1 cuts a wheel's brake while its slip ratio is below
//! -SLIP_RATIO_LIMIT; the game below -(max .. min slip ratio, max going
//! straight, min at the level's reference slip angle). The twins carried
//! the AC1 limit as `maxSlipRatio` with `minSlipRatio` half of it
//! (supra_mkiv 0.125 -> 0.0625 / 0.125, ae86 0.13 -> 0.065 / 0.13, f40
//! 0.12 -> max 0.12). Stock level lists run loosest first (GT3 0.14 ..
//! 0.02, r8 v10 0.11 / 0.10); AC1's CURVE tables run tightest first
//! (r8_lms_2016 0.08 .. 0.16), so the levels are sorted, and the setup
//! starts at the level of AC1's SLIP_RATIO_LIMIT.
//!
//! TC: AC1 cuts the engine outright while the driven wheels' largest slip
//! ratio is above SLIP_RATIO_LIMIT, from MIN_SPEED_KMH at RATE_HZ
//! (TractionControl::step); its CURVE table (index -> limit) runs tightest
//! first and the car starts at the entry equal to SLIP_RATIO_LIMIT. The
//! game cuts the throttle progressively up to the allowed slip
//! (`maxSlipRatio` straight on, `minSlipRatio` at the level's reference
//! slip angle). The F2004 twin (AC1 traction_control.lut 0.04 .. 0.16,
//! limit 0.08, 80 Hz, 40 km/h) has 80 Hz, 40 km/h, ten levels loosest first
//! (0.13 .. 0.03) and starts at level 5, whose `minSlipRatio` is AC1's 0.08
//! (max 0.12); every stock multi-level list runs loosest first. So the AC1
//! levels are sorted loosest first like ABS's, `minSlipRatio` is the AC1
//! level, and the setup starts at the level of SLIP_RATIO_LIMIT (it started
//! at 1: the tightest AC1 level once the list was sorted, the loosest
//! before). `maxSlipRatio` stays level + 0.05 (the twin's ladder was
//! re-tuned: +0.04 at its default level, +0.07 .. +0.17 elsewhere).

use anyhow::Result;

use super::ctrl;
use super::pbx::{self, at, f, i};
use super::{ac1_v3, Ctx, KG_PER_LITRE};
use crate::ac1::ini::Ini;
use crate::io::pb::{Msg, Val};

/// The stock body boxes (71 cars), x / y / z: a box outside them is kept
/// (module docs) and noted.
pub const BOX_STOCK: [(f64, f64); 3] = [(1.5, 2.06), (0.55, 1.46), (3.0, 5.0)];
/// The converter's box when the car has no usable one.
const BOX_DEFAULT: [f64; 3] = [1.8, 1.2, 4.2];
/// Stock range the converter clamps to; outside it a note says so.
const FF_MULT: (f64, f64) = (0.7, 5.5);

/// Fuel density (kg/l): car.ini [FUEL_EXT] KG_PER_LITER, else the stock
/// 0.755 (module docs).
pub fn kg_per_litre(ci: &Ini) -> f64 {
    ci.num("FUEL_EXT", "KG_PER_LITER").filter(|v| *v > 0.3 && *v < 1.5).unwrap_or(KG_PER_LITRE)
}

/// The box of an inertia tensor (diagonal, kg m^2) at a body mass: ODE's
/// Ixx = m/12 (y^2 + z^2) etc. solved for the sides. None when the tensor
/// is no box's (a side would be imaginary).
pub fn explicit_box(i: [f64; 3], body_mass: f64) -> Option<[f64; 3]> {
    let sq = |a: f64, b: f64, c: f64| 6.0 * (a + b - c) / body_mass;
    let s = [sq(i[1], i[2], i[0]), sq(i[0], i[2], i[1]), sq(i[0], i[1], i[2])];
    (body_mass > 0.0 && s.iter().all(|v| v.is_finite() && *v > 0.0)).then(|| s.map(f64::sqrt))
}

/// `bodyMeshOffset.position` for a model AC1 turns by `pitch` degrees
/// (GRAPHICS_PITCH_ROTATION, nose down for +, about the kn5's own origin):
/// AC1 draws a kn5 point k at R k + GRAPHICS_OFFSET from the CoG, the game a
/// mesh point m = k + datum at R m + position. Untilted that is -cog.
fn mesh_offset(cog: [f64; 3], datum: [f64; 3], pitch: f64) -> [f64; 3] {
    let (s, c) = pitch.to_radians().sin_cos();
    let turned = [datum[0], c * datum[1] - s * datum[2], s * datum[1] + c * datum[2]];
    [0, 1, 2].map(|k| datum[k] - cog[k] - turned[k])
}

/// `body_box_sizes` from car.ini: [EXPLICIT_INERTIA] INERTIA as a box at
/// `body_mass` (AC1 then reads no [BASIC] INERTIA), else [BASIC] INERTIA
/// unchanged. The string says where it came from (None: the default).
pub fn body_box(ci: &Ini, body_mass: f64) -> ([f64; 3], Option<&'static str>) {
    if ci.has("EXPLICIT_INERTIA") {
        if let Some(b) = ac1_v3(ci, "EXPLICIT_INERTIA", "INERTIA").and_then(|i| explicit_box(i, body_mass)) {
            return (b, Some("[EXPLICIT_INERTIA]"));
        }
        return (BOX_DEFAULT, None);
    }
    match ac1_v3(ci, "BASIC", "INERTIA").filter(|b| b.iter().all(|v| v.is_finite() && *v > 0.0)) {
        Some(b) => (b, Some("INERTIA")),
        None => (BOX_DEFAULT, None),
    }
}

pub fn clamp_note(c: &mut Ctx, what: &str, v: f64, r: (f64, f64)) -> f64 {
    let o = v.clamp(r.0, r.1);
    if (o - v).abs() > 1e-9 {
        c.note(format!("physics: {what} {v:.4} is outside the stock range {:.4} .. {:.4}; clamped", r.0, r.1));
    }
    o
}

pub fn general(c: &mut Ctx) -> Result<()> {
    let ci = c.ini("car.ini").clone();
    let mass = ci.num("BASIC", "TOTALMASS").filter(|m| *m > 100.0).unwrap_or(1200.0);
    let fuel = ci.num("FUEL", "FUEL").filter(|v| *v > 0.0).unwrap_or(30.0);
    let max_fuel = ci.num("FUEL", "MAX_FUEL").filter(|v| *v > 0.0).unwrap_or(fuel.max(50.0));
    let cg = c.ini("suspensions.ini").num("BASIC", "CG_LOCATION").filter(|v| *v > 0.05 && *v < 0.95).unwrap_or(0.5);
    let wb = c.ini("suspensions.ini").num("BASIC", "WHEELBASE").or(c.frame.wheelbase()).unwrap_or(2.5);
    let kgl = kg_per_litre(&ci);
    c.d.mass = mass;
    c.d.fuel = fuel.min(max_fuel);
    c.d.max_fuel = max_fuel;
    c.d.mass_static = mass + c.d.fuel * kgl;
    c.d.cg_front = cg;
    c.d.wheelbase = wb;
    // the body mass: the total less the four suspensions (AC1: each hub, a
    // live axle half its mass per side)
    let hubs: f64 = c.src.axles.iter().map(|a| if matches!(a.geometry, crate::source::Geometry::Axle { .. }) { a.hub_mass } else { 2.0 * a.hub_mass }).sum();
    let (bx, from) = body_box(&ci, mass - hubs);
    match from {
        None => c.note(format!("physics: no usable car.ini INERTIA; body box {:.2} x {:.2} x {:.2} m", bx[0], bx[1], bx[2])),
        Some(src) => {
            let out: Vec<String> = (0..3).filter(|k| bx[*k] < BOX_STOCK[*k].0 || bx[*k] > BOX_STOCK[*k].1).map(|k| format!("{} {:.3}", ["x", "y", "z"][k], bx[k])).collect();
            if !out.is_empty() {
                c.note(format!("physics: body box ({src}) {} outside the stock range; kept as AC1 has it", out.join(", ")));
            }
        }
    }
    let tank = ac1_v3(&ci, "FUELTANK", "POSITION").unwrap_or([0.0; 3]);
    let cog = c.frame.cog;
    let g = at(&mut c.cd, &[1])?;
    f(g, 1, mass);
    pbx::set_v3(g, 4, tank);
    f(g, 5, c.d.fuel);
    f(g, 6, max_fuel);
    f(g, 8, kgl);
    pbx::set_v3(g, 9, bx);
    f(g, 10, ci.num("RIDE", "PICKUP_FRONT_HEIGHT").unwrap_or(-0.3));
    f(g, 11, ci.num("RIDE", "PICKUP_REAR_HEIGHT").unwrap_or(-0.3));
    // mm, as the setup's ride heights (stock R8 LMS GT3 45, Sport Quattro 90);
    // AC1's is in metres and went over as 0.055
    pbx::fo(g, 13, ci.num("RULES", "MIN_HEIGHT").filter(|v| *v > 0.0).map(|v| v * 1000.0));
    // the mesh origin (on the ground, between the axles) relative to the CoG
    let pitch = ci.num("BASIC", "GRAPHICS_PITCH_ROTATION").filter(|v| v.abs() < 30.0).unwrap_or(0.0) + 0.0;
    let bmo = at(&mut c.cd, &[18])?;
    pbx::set_v3(bmo, 1, mesh_offset(cog, c.frame.datum, pitch));
    pbx::set_v3(bmo, 2, [pitch, 0.0, 0.0]);
    pbx::set_v3(bmo, 3, [1.0, 1.0, 1.0]);
    // box colliders (from the CoG): colliders.ini, else one floor plate
    let col = c.ini("colliders.ini").clone();
    let mut boxes: Vec<([f64; 3], [f64; 3])> = col.with_prefix("COLLIDER_").filter_map(|(s, _)| Some((ac1_v3(&col, s, "CENTRE")?, ac1_v3(&col, s, "SIZE")?))).collect();
    if boxes.is_empty() {
        let tr = c.frame.track_width(true).unwrap_or(1.5);
        boxes.push(([0.0, 0.15 - cog[1], 0.0], [tr * 0.9, 0.1, wb * 0.95]));
        c.note("physics: no colliders.ini - one floor plate collider from the track and wheelbase");
    }
    c.cd.remove(9);
    for (centre, size) in boxes {
        let mut b = Msg::default();
        b.set(1, pbx::v3(centre));
        b.set(2, pbx::v3(size));
        c.cd.push(9, Val::Msg(b));
    }
    // no tuning-part performance modes (stock road cars carry none)
    c.cd.remove(30);
    Ok(())
}

/// brakes.ini [DATA] -> (totalTorque N m, frontBias %, handBrakeTorque N m),
/// AC1's numbers unchanged (module docs). A missing or negative
/// HANDBRAKE_TORQUE is 0, as AC1 reads it.
pub fn brake_data(bi: &crate::ac1::ini::Ini) -> (f64, f64, f64) {
    let torque = bi.num("DATA", "MAX_TORQUE").filter(|v| *v > 0.0).unwrap_or(2000.0);
    let share = bi.num("DATA", "FRONT_SHARE").filter(|v| *v > 0.0 && *v < 1.0).unwrap_or(0.65);
    (torque, share * 100.0, bi.num("DATA", "HANDBRAKE_TORQUE").filter(|v| *v >= 0.0).unwrap_or(0.0))
}

pub fn brakes_steering(c: &mut Ctx) -> Result<()> {
    let bi = c.ini("brakes.ini").clone();
    let (torque, bias, handbrake) = brake_data(&bi);
    c.d.brake_torque = torque;
    c.d.front_bias = bias;
    let temps = disc_temps(&bi, |v| c.lut(v));
    let base = c.base.clone();
    c.d.brake_temps = temps.is_some();
    let mut curves: Vec<(String, Vec<u8>)> = Vec::new();
    // AC1's electronic brake balance: ctrl_ebb.ini's output is the front
    // share every step in place of FRONT_SHARE (54 fleet cars), an [EBB]
    // section the front axle's load share x a multiplier of 1.1 or more.
    // EVO's (20261209 FUN_142535110): ebbMode 2 takes the controller's
    // output, 1 the load share. The controller goes in controllersEbb (16),
    // the list the game copies the selected one from (stock ks_ferrari_296_gtb:
    // mode 2, one entry); its single controllerEbb (8) is never loaded.
    let ebb = ctrl::read_unknown_at_0(c, "ctrl_ebb.ini", "EBB").filter(|s| !s.is_empty());
    let ebb_msg = ebb.as_ref().map(|s| ctrl::message(s, &format!("{base}\\data\\ctrl_ebb_controller")));
    c.d.ebb = ebb.is_some() || bi.has("EBB");
    // steer_brake_controller.ini (torque vectoring: + N m on the right rear
    // brake, - on the left, both games) -> steerBrakeController (9)
    let steer_brake = ctrl::read_unknown_at_0(c, "steer_brake_controller.ini", "steer brake").filter(|s| !s.is_empty());
    let steer_msg = steer_brake.as_ref().map(|s| ctrl::message(s, &format!("{base}\\data\\steer_brake_controller")));
    let b = at(&mut c.cd, &[5])?;
    f(b, 1, torque);
    f(b, 2, bias);
    f(b, 3, handbrake);
    pbx::b(b, 4, bi.num("DATA", "COCKPIT_ADJUSTABLE").unwrap_or(0.0) > 0.0);
    f(b, 5, bi.num("DATA", "ADJUST_STEP").filter(|v| *v > 0.0).unwrap_or(0.5));
    for n in [8u32, 9, 14] {
        b.set(n, Val::Msg(Msg::default()));
    }
    for n in [10u32, 11, 15, 16] {
        b.remove(n);
    }
    if let Some((m, files)) = ebb_msg {
        i(b, 10, 2);
        b.push(16, Val::Msg(m));
        curves.extend(files);
    } else if bi.has("EBB") {
        i(b, 10, 1);
        f(b, 11, bi.num("EBB", "FRONT_SHARE_MULTIPLIER").unwrap_or(0.0).max(1.1));
        f(b, 15, 10.0);
    }
    if let Some((m, files)) = steer_msg {
        b.set(9, Val::Msg(m));
        curves.extend(files);
    }
    // discs: only the files f12 / f13 name count (module docs)
    for n in [6u32, 7, 12, 13] {
        b.remove(n);
    }
    if let Some(axles) = &temps {
        for (k, disc) in axles.iter().enumerate() {
            let end = if k == 0 { "front" } else { "rear" };
            let perf = disc.perf.as_ref().map(|p| {
                let path = format!("{base}\\data\\temps_{end}_perf.curve");
                curves.push((path.clone(), pbx::curve(p)));
                path
            });
            let path = format!("{base}\\data\\temps_{end}.brakes");
            curves.push((path.clone(), disc_record(disc, perf.as_deref()).encode()));
            b.push(12 + k as u32, Val::Bytes(path.into_bytes()));
        }
    }
    b.fields.sort_by_key(|x| x.num);
    for (p, data) in curves {
        c.put(&p, data);
    }
    if let Some(a) = &temps {
        let fmt = |d: &DiscTemps| d.perf.as_ref().map(|p| format!("{} points, {:.2} .. {:.2}", p.len(), p.iter().map(|x| x.1).fold(f64::MAX, f64::min), p.iter().map(|x| x.1).fold(f64::MIN, f64::max))).unwrap_or_else(|| "none".into());
        c.note(format!("physics: brake temperatures (AC1 [TEMPS_xx]) as AC1 runs them, perf curve front {} / rear {}", fmt(&a[0]), fmt(&a[1])));
    }
    if let Some(s) = &ebb {
        c.note(format!("physics: electronic brake balance from ctrl_ebb.ini ({} stages) in place of FRONT_SHARE", s.len()));
    }
    if let Some(s) = &steer_brake {
        c.note(format!("physics: steer brake from steer_brake_controller.ini ({} stages)", s.len()));
    }
    rear_steer(c)?;
    let ci = c.ini("car.ini").clone();
    let lock = ci.num("CONTROLS", "STEER_LOCK").filter(|v| *v > 30.0).unwrap_or(450.0);
    let ratio = ci.num("CONTROLS", "STEER_RATIO").filter(|v| v.abs() > 1.0).unwrap_or(14.0);
    c.d.steer_lock = lock;
    c.d.steer_ratio = ratio;
    let ff = clamp_note(c, "FFMULT", ci.num("CONTROLS", "FFMULT").unwrap_or(2.0), FF_MULT);
    // rod travel per degree at the road wheel: the source's belongs to its own
    // arm, and a free multibody (CSP's COSMIC) has none (the T-180s' 0.027
    // asks PLAIN's 0.12 m arm for 0.3 m at full lock)
    let own = ci.num("CONTROLS", "LINEAR_STEER_ROD_RATIO").unwrap_or(0.002);
    let plain = c.src.axles[0].geometry == crate::source::Geometry::DoubleWishbone(crate::source::ac1::PLAIN);
    let rod = if plain { crate::source::ac1::plain_arm() * 1f64.to_radians().tan() } else { own };
    if plain && (own - rod).abs() > 0.0005 {
        c.note(format!("physics: LINEAR_STEER_ROD_RATIO {own} is for the car's own suspension; {rod:.5} fits the wishbones it gets"));
    }
    let k = at(&mut c.cd, &[8])?;
    f(k, 1, ff);
    f(k, 2, lock);
    f(k, 3, ratio);
    f(k, 4, rod);
    f(k, 5, ci.num("CONTROLS", "STEER_ASSIST").unwrap_or(1.0));
    Ok(())
}

/// AC1's rear-wheel steering (ctrl_4ws.ini: the shift in m of both rear tie
/// rods) -> SteeringSystemData (CarData 6) controllers, evaluated and
/// applied alike (EVO 20261209 FUN_14268cb40 hands it to both rear
/// suspensions' setSteerLengthOffset as the front rack's, unscaled). Same
/// sign: AC1 ks_mazda_rx7_spirit_r's -0.0008 .. 0.0005 table is stock
/// ks_mazda_rx7_fd's, and with the arm ahead of the axle a positive shift
/// turns against the fronts in both (AC1 991, arm +0.26 m; stock RS 6, arm
/// -0.17 m, negative). Not on a rear axle whose geometry is the template's; a CSP
/// multibody (COSMIC) gets our own wishbones, whose arm is known.
fn rear_steer(c: &mut Ctx) -> Result<()> {
    let mut m = Msg::default();
    let stages = ctrl::read_unknown_at_0(c, "ctrl_4ws.ini", "rear steer").unwrap_or_default();
    if stages.is_empty() {
        m.set(1, Val::Msg(Msg::default()));
    } else if super::setup::steer_arm(&c.src.axles[1].geometry).is_none() || !matches!(c.src.axles[1].kind.as_str(), "DWB" | "STRUT" | "COSMIC") {
        c.note("physics: ctrl_4ws.ini on a rear axle without AC1's own steering links: no rear steer");
        m.set(1, Val::Msg(Msg::default()));
    } else {
        let (ctl, files) = ctrl::message(&stages, &format!("{}\\data\\ctrl_4ws_controller", c.base));
        m.set(1, Val::Msg(ctl));
        for (p, b) in files {
            c.put(&p, b);
        }
        c.note(format!("physics: rear-wheel steering from ctrl_4ws.ini ({} stages)", stages.len()));
    }
    c.cd.set(6, Val::Msg(m));
    c.cd.fields.sort_by_key(|x| x.num);
    Ok(())
}

/// One axle's AC1 disc ([TEMPS_FRONT] / [TEMPS_REAR]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiscTemps {
    /// COOL_TRANSFER: cooling at standstill, 1/s
    pub cool: f64,
    /// COOL_SPEED_FACTOR: more of it per km/h
    pub cool_speed: f64,
    /// TORQUE_K: deg C per kJ of brake work
    pub heat: f64,
    /// PERF_CURVE: deg C -> torque factor
    pub perf: Option<Vec<(f64, f64)>>,
}

/// J/K of the converted disc's one mass, and its area in m2. Only the ratios
/// below count; these are near the stock records' (1600 + 100, 0.2 .. 0.4).
const DISC_CAP: f64 = 1000.0;
const DISC_AREA: f64 = 0.2;

/// AC1's disc as a BrakeDiscData, with its perf curve's path (12). Per step
/// AC1 (BrakeSystem::stepTemps) and the game (20261209 FUN_142535560), T the
/// disc, A the air, w the wheel's rad/s, M the faded torque, v km/h:
/// - AC1:  dT = (A - T) COOL_TRANSFER (1 + COOL_SPEED_FACTOR v)
///   + |w| M TORQUE_K / 1000
/// - EVO:  dT = ((A - T) f6 f1 (1 + f3 v) + |w| M f2 + radiation (f5)
///   + conduction to a core (f10)) / f8
///
/// so with f5 and f10 at 0 the game's is AC1's to the digit. 1 coolTransfer,
/// 2 torqueK, 3 coolSpeedFactor, 4 rainCoolFactor, 5 emissivity, 6 surface,
/// 7 tReferenceWear, 8 / 9 thermal capacities, 10 conductivity, 11 conduction
/// thickness, 13-16 pad wear fade, 17 / 18 pad / disc mm, 19 / 20 wear
/// rates; 4, 7 and the wear are the game's own disc's, which a car without
/// temperatures has (AC1 has no pad wear).
pub fn disc_record(d: &DiscTemps, perf: Option<&str>) -> Msg {
    let mut m = Msg::default();
    for (n, v) in [
        (1u32, d.cool * DISC_CAP / DISC_AREA), (2, d.heat * DISC_CAP / 1000.0), (3, d.cool_speed), (4, 0.8), (6, DISC_AREA), (7, 600.0), (8, DISC_CAP),
        (9, 1600.0), (11, 0.02), (13, 15.0), (14, 1.5), (15, 0.01), (16, 0.15), (17, 30.0), (18, 30.0), (19, 0.2), (20, 0.2),
    ] {
        f(&mut m, n, v);
    }
    if let Some(p) = perf {
        m.set_str(12, p);
    }
    m.fields.sort_by_key(|x| x.num);
    m
}

/// AC1 brake temperatures: None unless brakes.ini has [TEMPS_REAR] (AC1's
/// flag: the rear section is read last and decides it); else the front /
/// rear discs, each with its PERF_CURVE when that is usable (two points or
/// more, factors in 0 .. 2).
pub fn disc_temps(bi: &crate::ac1::ini::Ini, lut: impl Fn(&str) -> Vec<(f64, f64)>) -> Option<[DiscTemps; 2]> {
    if !bi.has("TEMPS_REAR") {
        return None;
    }
    let perf = |sec: &str| -> Option<Vec<(f64, f64)>> {
        let mut p = lut(bi.get(sec, "PERF_CURVE")?);
        p.sort_by(|a, b| a.0.total_cmp(&b.0));
        p.dedup_by(|a, b| a.0 == b.0);
        (p.len() >= 2 && p.iter().all(|x| x.1 >= 0.0 && x.1 <= 2.0)).then_some(p)
    };
    Some(["TEMPS_FRONT", "TEMPS_REAR"].map(|sec| {
        let n = |k: &str| bi.num(sec, k).filter(|v| *v > 0.0).unwrap_or(0.0);
        DiscTemps { cool: n("COOL_TRANSFER"), cool_speed: n("COOL_SPEED_FACTOR"), heat: n("TORQUE_K"), perf: perf(sec) }
    }))
}

/// Share of AC1's SLIP_RATIO_LIMIT the game's `minSlipRatio` gets (the
/// slip ratio the ABS allows at the level's reference slip angle; the
/// limit itself is `maxSlipRatio`, going straight): supra_mkiv 0.0625 /
/// 0.125, ae86 0.065 / 0.13.
pub const ABS_MIN_SHARE: f64 = 0.5;

/// AC1 ABS / TC levels in the game's order (loosest first) and the
/// 1-based level of AC1's SLIP_RATIO_LIMIT (the nearest one: AC1 starts at
/// the table entry equal to it).
pub fn level_order(levels: &[f64], limit: f64) -> (Vec<f64>, usize) {
    let mut l = levels.to_vec();
    l.sort_by(|a, b| b.total_cmp(a));
    l.dedup();
    let at = l.iter().enumerate().min_by(|a, b| (a.1 - limit).abs().total_cmp(&(b.1 - limit).abs())).map(|x| x.0).unwrap_or(0);
    (l, at + 1)
}

/// Levels of an AC1 electronics LUT (`CURVE=abs.lut`: index -> slip ratio),
/// else the single SLIP_RATIO_LIMIT.
fn levels(c: &Ctx, sec: &str, ini: &crate::ac1::ini::Ini) -> Vec<f64> {
    let l: Vec<f64> = ini.get(sec, "CURVE").filter(|v| !v.trim().is_empty()).map(|v| c.lut(v)).unwrap_or_default().into_iter().map(|(_, y)| y).filter(|y| *y > 0.0 && *y < 1.0).collect();
    if !l.is_empty() {
        return l;
    }
    vec![ini.num(sec, "SLIP_RATIO_LIMIT").filter(|v| *v > 0.0 && *v < 1.0).unwrap_or(0.12)]
}

pub fn electronics(c: &mut Ctx) -> Result<()> {
    let ei = c.ini("electronics.ini").clone();
    let on = |s: &str, k: &str| ei.num(s, k).unwrap_or(0.0) > 0.0;
    // [ABS_V2] stands in for [ABS] where there is one, and has the channels
    // (AC1 ABS::init): 14 cars came out without their ABS
    let abs = if ei.has("ABS_V2") { "ABS_V2" } else { "ABS" };
    c.d.has_abs = on(abs, "PRESENT");
    c.d.abs_on = c.d.has_abs && on(abs, "ACTIVE");
    c.d.has_tc = on("TRACTION_CONTROL", "PRESENT");
    c.d.tc_on = c.d.has_tc && on("TRACTION_CONTROL", "ACTIVE");
    let abs_limit = ei.num(abs, "SLIP_RATIO_LIMIT").filter(|v| *v > 0.0 && *v < 1.0).unwrap_or(0.12);
    let (abs_levels, abs_at) = level_order(&levels(c, abs, &ei), abs_limit);
    c.d.abs_levels = abs_levels.len();
    c.d.abs_default = if c.d.abs_on { abs_at } else { 0 };
    let tc_limit = ei.num("TRACTION_CONTROL", "SLIP_RATIO_LIMIT").filter(|v| *v > 0.0 && *v < 1.0).unwrap_or(0.12);
    let (tc_levels, tc_at) = level_order(&levels(c, "TRACTION_CONTROL", &ei), tc_limit);
    c.d.tc_levels = if c.d.has_tc { tc_levels.len() } else { 0 };
    c.d.tc_default = if c.d.tc_on { tc_at } else { 0 };
    let e = at(&mut c.cd, &[7])?;
    // ABS (f2): stock cars keep the block as the game's assist even when
    // the real car has none; the setup decides whether it is available
    {
        let a = e.msg_mut(2)?;
        let tmpl = a.subs(1).get(1).cloned().unwrap_or_default();
        a.remove(1);
        let mut off = Msg::default();
        f(&mut off, 1, -1.0);
        f(&mut off, 2, -1.0);
        f(&mut off, 5, 0.7);
        a.push(1, Val::Msg(off));
        for s in &abs_levels {
            let mut m = tmpl.clone();
            f(&mut m, 1, s * ABS_MIN_SHARE);
            f(&mut m, 2, *s);
            if m.get(4).is_none() {
                f(&mut m, 4, 0.35);
            }
            if m.get(5).is_none() {
                f(&mut m, 5, 0.8);
            }
            a.push(1, Val::Msg(m));
        }
        a.fields.sort_by_key(|x| x.num);
        f(a, 2, ei.num(abs, "RATE_HZ").filter(|v| *v > 1.0).unwrap_or(40.0));
        let channels = if abs == "ABS_V2" { ei.num(abs, "CHANNELS").unwrap_or(4.0).round() as i64 } else { 4 };
        // (the game knows 1, 2 and 4)
        let channels = match channels { ..=1 => 1, 2 | 3 => 2, _ => 4 };
        pbx::i(a, 3, channels);
        // AC1's ABS works above 20 km/h (ABS::step)
        f(a, 4, 20.0);
    }
    // TC (f1): only when the AC1 car has it (stock road cars without TC carry no block)
    if c.d.has_tc {
        let t = e.msg_mut(1)?;
        let tmpl = t.subs(7).get(1).cloned().unwrap_or_default();
        t.remove(7);
        let mut off = Msg::default();
        f(&mut off, 1, -1.0);
        f(&mut off, 2, -1.0);
        t.push(7, Val::Msg(off));
        for s in &tc_levels {
            let mut m = tmpl.clone();
            f(&mut m, 1, *s);
            f(&mut m, 2, s + 0.05);
            t.push(7, Val::Msg(m));
        }
        t.fields.sort_by_key(|x| x.num);
        f(t, 2, ei.num("TRACTION_CONTROL", "RATE_HZ").filter(|v| *v > 1.0).unwrap_or(150.0));
        f(t, 3, ei.num("TRACTION_CONTROL", "MIN_SPEED_KMH").unwrap_or(20.0));
    } else {
        e.remove(1);
    }
    // EDL (f3): AC1 [EDL] 1:1
    if ei.num("EDL", "PRESENT").unwrap_or(0.0) > 0.0 {
        let d = e.msg_mut(3)?;
        pbx::b(d, 1, true);
        let g = |k: &str, dflt: f64| ei.num("EDL", k).unwrap_or(dflt);
        f(d, 2, g("BRAKE_TORQUE_POWER", 200.0));
        f(d, 3, g("BRAKE_TORQUE_COAST", 200.0));
        f(d, 4, g("DEAD_ZONE_COAST", 0.05));
        f(d, 5, g("DEAD_ZONE_POWER", 0.1));
        f(d, 6, g("MAX_SPIN_POWER", 0.2));
        f(d, 7, g("MAX_SPIN_COAST", 0.3));
        // (AC1's has no lowest speed; EVO's 0 is none)
        f(d, 8, g("MIN_SPEED_KMH", 0.0));
    } else {
        e.remove(3);
    }
    // ESP (f4): an empty block, like stock road cars without stability control
    e.set(4, Val::Msg(Msg::default()));
    c.note(format!("physics: electronics ABS {} level(s) {}{}{} TC {}{}", c.d.abs_levels, abs_levels.iter().map(|s| format!("{s:.3}")).collect::<Vec<_>>().join("/"), if c.d.has_abs { "" } else { " (assist only)" }, if c.d.abs_on { format!(", on at {}", c.d.abs_default) } else { String::new() }, if c.d.has_tc { format!("{} level(s) {}", c.d.tc_levels, tc_levels.iter().map(|s| format!("{s:.3}")).collect::<Vec<_>>().join("/")) } else { "no".into() }, if c.d.tc_on { format!(", on at {}", c.d.tc_default) } else { String::new() }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ac1::ini::{lut, parse};

    #[test]
    fn brakes_carry_unchanged() {
        // ks_toyota_supra_mkiv -> stock 2800 / 69.5 (the twin kept them)
        let s = parse("[DATA]\nMAX_TORQUE=2800\nFRONT_SHARE=0.695\nHANDBRAKE_TORQUE=1600\n");
        let (t, b, h) = brake_data(&s);
        assert_eq!(t, 2800.0);
        assert!((b - 69.5).abs() < 1e-9);
        assert_eq!(h, 1600.0);
        // ks_ferrari_f2004: no handbrake (stock twin: none either)
        assert_eq!(brake_data(&parse("[DATA]\nMAX_TORQUE=4000\nFRONT_SHARE=0.55\nHANDBRAKE_TORQUE=0\n")).2, 0.0);
        // a missing key reads 0 in AC1, not a share of the pedal torque
        assert_eq!(brake_data(&parse("[DATA]\nMAX_TORQUE=1400\nFRONT_SHARE=0.67\n")).2, 0.0);
    }

    #[test]
    fn a_turned_model_lands_where_ac1_draws_it() {
        // bmw_m3_e30_dtm turns its model 1.6 degrees nose down
        let (go, datum, pitch) = ([0.0, -0.47, 0.12], [0.0, 0.03, -0.2], 1.6f64);
        let cog = [0, 1, 2].map(|k| datum[k] - go[k]);
        assert_eq!(mesh_offset(cog, datum, 0.0), cog.map(|v| -v));
        let pos = mesh_offset(cog, datum, pitch);
        let (s, c) = pitch.to_radians().sin_cos();
        let turn = |p: [f64; 3]| [p[0], c * p[1] - s * p[2], s * p[1] + c * p[2]];
        for k in [[0.7, 0.3, 1.4], [-0.7, 0.3, -1.2]] {
            let ac1 = turn(k);
            let evo = turn([0, 1, 2].map(|n| k[n] + datum[n]));
            for n in 0..3 {
                assert!((ac1[n] + go[n] - (evo[n] + pos[n])).abs() < 1e-12);
            }
        }
        // + is nose down
        assert!(turn([0.0, 0.0, 1.0])[1] < 0.0);
    }

    #[test]
    fn disc_temps_follow_ac1() {
        // ks_ferrari_288_gto brakes.ini
        let gto = parse("[DATA]\nMAX_TORQUE=2300\nFRONT_SHARE=0.63\nHANDBRAKE_TORQUE=1000\n\n[TEMPS_FRONT]\nCOOL_TRANSFER=0.015\nTORQUE_K=1.35\nPERF_CURVE=(|0=0.70|300=0.8|500=1.0|600=1.0|800=0.7|1200=0.2|)\nCOOL_SPEED_FACTOR=0.034\n\n[TEMPS_REAR]\nCOOL_TRANSFER=0.012\nTORQUE_K=1.25\nPERF_CURVE=(|0=0.70|300=0.8|500=1.0|600=1.0|800=0.7|1200=0.2|)\nCOOL_SPEED_FACTOR=0.03\n");
        let [fr, rr] = disc_temps(&gto, lut).expect("temps");
        assert_eq!((fr.cool, fr.cool_speed, fr.heat), (0.015, 0.034, 1.35));
        let (gto_front, fr) = (fr.clone(), fr.perf.expect("front curve"));
        assert_eq!(fr.len(), 6);
        assert_eq!(fr[0], (0.0, 0.7));
        assert_eq!(fr[5], (1200.0, 0.2));
        assert_eq!(rr.perf.map(|r| r.len()), Some(6));
        // ks_mazda_miata: no temperatures (stock mx5_na: no disc record)
        assert!(disc_temps(&parse("[DATA]\nMAX_TORQUE=1400\n[DISCS_GRAPHICS]\nFRONT_MAX_GLOW=0\n"), lut).is_none());
        // AC1 decides on [TEMPS_REAR]: a front section alone runs no temperatures
        assert!(disc_temps(&parse("[TEMPS_FRONT]\nPERF_CURVE=(|0=0.9|600=1.0|)\n"), lut).is_none());
        // the game's disc step on our record goes through AC1's temperatures:
        // stops from 200 km/h (3 s, 700 N m on the wheel) with 10 s between
        let m = disc_record(&gto_front, Some("content\\cars\\x\\data\\temps_front_perf.curve"));
        assert!(m.str(12).is_some_and(|p| p.ends_with("temps_front_perf.curve")));
        assert!(disc_record(&gto_front, None).str(12).is_none());
        let g = |n: u32| m.f32(n).unwrap_or(0.0) as f64;
        assert_eq!((g(5), g(10)), (0.0, 0.0), "no radiation, no core");
        let (mut ac1, mut evo, mut top) = (26.0f64, 26.0f64, 0.0f64);
        for k in 0..40_000 {
            let t = (k as f64 * 0.003) % 13.0;
            let (kmh, torque) = if t < 3.0 { (200.0 - 40.0 * t, 700.0) } else { (80.0 + 12.0 * (t - 3.0), 0.0) };
            let w = kmh / 3.6 / 0.32;
            let fade = |x: f64| pbx::lerp_lut(&fr, x);
            ac1 += 0.003 * ((26.0 - ac1) * (1.0 + 0.034 * kmh) * 0.015 + w * torque * fade(ac1) * 1.35 * 0.001);
            evo += 0.003 * ((26.0 - evo) * g(6) * g(1) * (1.0 + g(3) * kmh) + w * torque * fade(evo) * g(2)) / g(8);
            top = top.max(ac1);
            assert!((ac1 - evo).abs() < 0.01, "{ac1} {evo}");
        }
        assert!(top > 200.0 && top < 900.0, "{top}");
    }

    #[test]
    fn body_box_is_ac1s() {
        // ks_mazda_miata: INERTIA 1.66,1.13,3.52, carried as it is (the game
        // builds the same box tensor at the same body mass)
        let miata = parse("[BASIC]\nTOTALMASS=1080\nINERTIA=1.66,1.13,3.52\n[FUEL]\nFUEL=24\nMAX_FUEL=48\n[FUELTANK]\nPOSITION=0,0.08,-1.00\n");
        assert_eq!(body_box(&miata, 1080.0 - 2.0 * (29.5 + 28.0)), ([1.66, 1.13, 3.52], Some("INERTIA")));
        assert_eq!(kg_per_litre(&miata), KG_PER_LITRE);
        // ks_maserati_250f_12cyl 1.0,0.8,3.85 and ks_abarth_595ss
        // 1.0,1.3,2.8 were clamped to x 1.5 (roll +76 % / +46 %),
        // nohesi_traffic_toyota_camry 2.4,1.8,7.0 to 2.06,1.46,5.0 (yaw -47 %)
        for b in [[1.0, 0.8, 3.85], [1.0, 1.3, 2.8], [2.4, 1.8, 7.0]] {
            let ci = parse(&format!("[BASIC]\nINERTIA={},{},{}\n", b[0], b[1], b[2]));
            assert_eq!(body_box(&ci, 900.0).0, b);
        }
        // the stock range is still what the note reads
        assert!(1.0 < BOX_STOCK[0].0 && 7.0 > BOX_STOCK[2].1);
        // no usable box: the default
        assert_eq!(body_box(&parse("[BASIC]\nINERTIA=0,0,0\n"), 900.0).1, None);
    }

    #[test]
    fn explicit_inertia_becomes_its_box() {
        // the miata's box at its body mass (1080 - 2 x (29.5 + 28) = 965 kg)
        // as AC1 [EXPLICIT_INERTIA] (CSP: the tensor diagonal) comes back as
        // the same box; [BASIC] INERTIA is then not read
        let (m, b) = (965.0, [1.66f64, 1.13, 3.52]);
        let i = [m / 12.0 * (b[1] * b[1] + b[2] * b[2]), m / 12.0 * (b[0] * b[0] + b[2] * b[2]), m / 12.0 * (b[0] * b[0] + b[1] * b[1])];
        let ci = parse(&format!("[BASIC]\nINERTIA=1.8,1.2,4.2\n[EXPLICIT_INERTIA]\nINERTIA={},{},{}\n", i[0], i[1], i[2]));
        let (got, from) = body_box(&ci, m);
        assert_eq!(from, Some("[EXPLICIT_INERTIA]"));
        for k in 0..3 {
            assert!((got[k] - b[k]).abs() < 1e-9, "{got:?}");
        }
        // a tensor no box has (Izz > Ixx + Iyy)
        assert!(explicit_box([100.0, 100.0, 300.0], m).is_none());
    }

    #[test]
    fn fuel_density_from_fuel_ext() {
        // ks_audi_r18_etron_quattro (diesel) and yzd_alpine_a424
        assert_eq!(kg_per_litre(&parse("[FUEL_EXT]\nKG_PER_LITER=0.832\n")), 0.832);
        assert_eq!(kg_per_litre(&parse("[FUEL]\nFUEL=30\n[FUEL_EXT]\nKG_PER_LITER=0.78\n")), 0.78);
        assert_eq!(kg_per_litre(&parse("[FUEL]\nFUEL=30\n")), 0.755);
    }

    #[test]
    fn abs_levels_loosest_first() {
        // ks_audi_r8_lms_2016 abs_control.lut (0.08 .. 0.16), SLIP_RATIO_LIMIT 0.12
        let (l, at) = level_order(&[0.08, 0.09, 0.10, 0.105, 0.11, 0.115, 0.12, 0.125, 0.14, 0.16], 0.12);
        assert_eq!(l.first(), Some(&0.16));
        assert_eq!(l.last(), Some(&0.08));
        assert_eq!((l.len(), at), (10, 4));
        assert_eq!(l[at - 1], 0.12);
        // one level (ks_toyota_supra_mkiv 0.125): min / max as the stock twin's
        let (l, at) = level_order(&[0.125], 0.125);
        assert_eq!((l.len(), at), (1, 1));
        assert!((l[0] * ABS_MIN_SHARE - 0.0625).abs() < 1e-12);
    }

    #[test]
    fn tc_levels_loosest_first() {
        // ks_ferrari_f2004 traction_control.lut (index -> slip ratio, tightest
        // first), SLIP_RATIO_LIMIT 0.08: AC1 starts at the 0.08 entry; the
        // stock twin runs its ten levels loosest first and starts at the one
        // whose minSlipRatio is 0.08
        let lut = [0.04, 0.05, 0.06, 0.08, 0.09, 0.10, 0.11, 0.12, 0.14, 0.16];
        let (l, at) = level_order(&lut, 0.08);
        assert_eq!(l, vec![0.16, 0.14, 0.12, 0.11, 0.10, 0.09, 0.08, 0.06, 0.05, 0.04]);
        assert_eq!(at, 7);
        assert_eq!(l[at - 1], 0.08);
        // ks_toyota_supra_mkiv: no CURVE, one level at SLIP_RATIO_LIMIT 0.08
        assert_eq!(level_order(&[0.08], 0.08), (vec![0.08], 1));
        // a limit between two entries starts at the nearer one
        assert_eq!(level_order(&lut, 0.135).1, 2);
    }
}
