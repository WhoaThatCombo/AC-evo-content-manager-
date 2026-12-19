//! AC1 moving parts -> EVO bones, car animation clips and dash needles.
//!
//! The donor's own clips (doors, wipers, pedals, shifter) animate donor
//! geometry, so the actor clean-up strips them; without this stage every
//! converted car bound no car animation at all and kept the donor's turbo
//! needle on a bone with no geometry. Here:
//!
//! - car ksanims (`animations\car_door_l.ksanim`, `car_wiper`, `car_shift*`,
//!   `car_hood`, `lights.ksanim` pop-ups...) -> one bone per animated kn5
//!   node, in the exterior AND interior mesh (`AC1_<node>` / `AC1_<node>_I`),
//!   the node's meshes skinned to it, one `.animation` per mesh side, the
//!   actor slot (f103.27) pointed at them;
//! - suspension ksanims (`CAR_SUSP_xx`) -> slots 109..112 (LF, RF, LR, RR,
//!   as the stock F2004 / Lotus Emira): the arm bones plus a HUB_xx track
//!   that moves the hub as the AC1 clip moves its hub (the game picks the
//!   frame from the hub);
//! - `wing_animations.ini` clips -> optional animations (slot 118) played by
//!   speed, as the stock Giulia GTAm / AMG GT 63 splitters, by speed and
//!   brake (airbrakes), DRS or the setup (`WingDrive`); CSP speed / rpm
//!   gauge clips -> optional animations played by speed / engine rpm;
//! - `analog_instruments.ini` needles -> an interior bone at the needle node
//!   (its frame: the needle turns about its local Z), the needle meshes
//!   forced interior and skinned to it, a `.caranalogicsystem` written from
//!   the ini. A car without a convertible needle gets NO analogic system
//!   (f103.103 removed), like the stock cars with digital dashes - the donor's
//!   turbo gauge on a bone without geometry is never left behind.
//!
//! Bones: rest local = the node's kn5 rest relative to the nearest animated
//! ancestor (or, under the mesh root, its kn5 world + the datum offset), so
//! the bind pose is the kn5 pose and vertices stay in car space. Clip frames
//! = the ksanim locals in the same frame (row-vector, translation 12..14).

use anyhow::Result;
use std::collections::BTreeMap;
use crate::det::{HashMap, HashSet};

use crate::ac1::kn5::{Kn5, Node, NodeKind};
use crate::ac1::ksanim::{read as ksanim, Track};
use crate::car::anim::encode_clip;
use crate::car::frame::M4;
use crate::files::Files;
use crate::io::pb::{Msg, Val};

/// Insert field `num` before the first field with a higher number (keeps
/// the stock field order of the actor's slot blocks).
fn put(m: &mut Msg, num: u32, val: Val) {
    let at = m.fields.iter().position(|f| f.num > num).unwrap_or(m.fields.len());
    m.fields.insert(at, crate::io::pb::Field { num, val });
}

pub const EXT_ROOT: &str = "CAR_BODY";
pub const INT_ROOT: &str = "COCKPIT_HR";

const I4: M4 = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

fn mul(a: &M4, b: &M4) -> M4 {
    let mut o = [0f64; 16];
    for r in 0..4 {
        for c in 0..4 {
            o[r * 4 + c] = (0..4).map(|k| a[r * 4 + k] * b[k * 4 + c]).sum();
        }
    }
    o
}

fn f64m(m: &[f32; 16]) -> M4 {
    m.map(|x| x as f64)
}

/// Affine inverse (row-vector, translation in 12..14).
fn inv4(m: &M4) -> Option<M4> {
    let a = [[m[0], m[1], m[2]], [m[4], m[5], m[6]], [m[8], m[9], m[10]]];
    let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0]) + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
    if det.abs() < 1e-12 {
        return None;
    }
    let c = |r: usize, k: usize| -> f64 {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (k1, k2) = ((k + 1) % 3, (k + 2) % 3);
        a[r1][k1] * a[r2][k2] - a[r1][k2] * a[r2][k1]
    };
    // inverse 3x3 = adjugate / det (adj[i][j] = cofactor[j][i])
    let mut o = [0f64; 16];
    for i in 0..3 {
        for j in 0..3 {
            o[i * 4 + j] = c(j, i) / det;
        }
    }
    let t = [m[12], m[13], m[14]];
    for j in 0..3 {
        o[12 + j] = -(t[0] * o[j] + t[1] * o[4 + j] + t[2] * o[8 + j]);
    }
    o[15] = 1.0;
    Some(o)
}

struct NodeInfo {
    name: String,
    /// '/'-joined names from the root (root excluded) - geometry::flatten's Inst.path
    path: String,
    parent: Option<usize>,
    /// kn5 local (transforms) or identity (mesh / other nodes)
    local: M4,
    world: M4,
    is_transform: bool,
    /// renderable meshes in the subtree (this node included)
    meshes: usize,
}

fn index(k: &Kn5) -> Vec<NodeInfo> {
    let mut out: Vec<NodeInfo> = Vec::new();
    fn walk(n: &Node, parent: Option<usize>, pw: &M4, path: &str, root: bool, out: &mut Vec<NodeInfo>) -> usize {
        let (local, is_t) = match &n.kind {
            NodeKind::Transform(m) => (f64m(m), true),
            _ => (I4, false),
        };
        let world = mul(&local, pw);
        let p = if root { String::new() } else if path.is_empty() { n.name.clone() } else { format!("{path}/{}", n.name) };
        let me = out.len();
        let own = matches!(&n.kind, NodeKind::Mesh(m) if m.renderable) as usize;
        out.push(NodeInfo { name: n.name.clone(), path: p.clone(), parent, local, world, is_transform: is_t, meshes: own });
        let mut sum = own;
        for c in &n.children {
            sum += walk(c, if root { None } else { Some(me) }, &world, &p, false, out);
        }
        out[me].meshes = sum;
        sum
    }
    walk(&k.root, None, &I4, "", true, &mut out);
    out
}

/// One output clip: (stem, slot numbers, play type, ext bytes, int bytes).
pub struct Clip {
    pub stem: String,
    pub slots: Vec<u32>,
    pub play: u64,
    pub frames: usize,
    /// (bone base name, local per frame)
    tracks: Vec<(String, Vec<M4>)>,
    /// a suspension clip's hub motion (the HUB_xx track)
    hub: Option<Hub>,
    /// a wing animation's drive (an optional animation, slot 118)
    opt: Option<WingDrive>,
}

/// How an AC1 wing animation moves: `wing_animations.ini` [ANIMATION_n]
/// plays FILE at (wing angle - MIN) / (MAX - MIN), the angle being aero.ini
/// [WING_n] ANGLE through the wing's DYNAMIC_CONTROLLERs in order (COMBINATOR
/// ADD / MULT of LUT(INPUT), each clamped to DOWN_LIMIT .. UP_LIMIT). EVO's
/// optional animations take one input; the stock speed-driven ones (the
/// Giulia GTAm / AMG GT 63 splitters) are a speed -> 0..1 LUT, so the wing's
/// speed controllers are sampled with the other inputs (gas, steer, g) at
/// rest. A wing that a BRAKE controller also moves (an airbrake: LaFerrari,
/// Huayra BC) becomes an Advanced drive, a speed LUT and a brake LUT
/// combined by max or min (`airbrake_fit`), as the stock AMG GT 63 Aero
/// Wing, when that follows AC1 (the P1's +5 degrees do not: left out); a
/// wing only the brake moves becomes a CarControlInputs brake LUT.
/// A wing without a speed controller that `drs.ini` names opens with DRS, as the
/// stock SF-25 DRS flap (DRS on: the angle x EFFECT, or ANGLE in MODE=ANGLE).
/// A wing with neither whose angle the driver sets in the setup (AC1
/// setup.ini [WING_n], `aero::setup_wings`) follows the setup, as the stock
/// GTAm / RX-7 / E30 / 190E / STO wings: the playhead of each setup click.
/// INVERTED=1 plays the clip from its end.
#[derive(Clone)]
pub struct WingDrive {
    pub name: String,
    /// (km/h, 0..1 playhead); empty for a DRS or setup drive
    pub speed: Vec<(f64, f64)>,
    /// DRS: the playhead closed and open
    pub drs: Option<(f64, f64)>,
    /// setup: (front wing, the playhead at each setup click)
    pub setup: Option<(bool, Vec<f64>)>,
    /// AC1 SPEED: how fast the animation follows
    pub rate: f64,
    /// (brake 0..1, playhead): with `speed` an Advanced drive (the two LUTs
    /// combined by max when `greatest`, else by min), alone a
    /// CarControlInputs brake drive; empty = no brake input
    pub brake: Vec<(f64, f64)>,
    pub greatest: bool,
    /// (rpm, playhead): a CarEngineRpm drive (a CSP rpm gauge clip)
    pub rpm: Vec<(f64, f64)>,
}

/// CSP `[ANIMATION_...]` gauge clips: INPUT = SPEED / RPM with
/// INPUT_AS_PROGRESS = 1 plays FILE at INPUT_LUT(input) (0..1 of the clip),
/// the needles of the No Hesi BMW M5 / X3 M / X5 M dashes (speed.ksanim,
/// rpm.ksanim; their nodes rotate about a pivot off the node origin, so
/// they stay clips rather than analogic needles). -> an optional animation
/// driven by CarSpeedKmh / CarEngineRpm, the CSP LUT clamped to 0..1 (with
/// the points where it crosses 0 and 1). FUEL has no EVO drive (noted).
/// TIME (s) -> rate 1 / TIME. By lower-case file stem.
fn csp_gauges(secs: &[crate::car::fx::CspSection], notes: &mut Vec<String>) -> HashMap<String, WingDrive> {
    let mut out = HashMap::default();
    for s in secs.iter().filter(|s| s.name.to_uppercase().starts_with("ANIMATION")) {
        let num = |k: &str| s.get(k).and_then(crate::ac1::ini::num_of);
        if num("INPUT_AS_PROGRESS") != Some(1.0) {
            continue;
        }
        let input = s.get("INPUT").unwrap_or("").trim().to_uppercase();
        let (Some(file), Some(lut)) = (s.get("FILE"), s.get("INPUT_LUT")) else { continue };
        let file = file.trim().to_lowercase();
        if file.contains(',') || !file.ends_with(".ksanim") {
            continue;
        }
        let stem = file.trim_end_matches(".ksanim").to_string();
        let pts = crate::ac1::ini::lut(lut.trim());
        if pts.len() < 2 || !matches!(input.as_str(), "SPEED" | "RPM") {
            if matches!(input.as_str(), "FUEL" | "OIL_TEMP" | "OIL_PRESSURE" | "WATER_TEMP") {
                notes.push(format!("CSP animation {stem} ({input}): no EVO optional-animation drive reads it - left at its kn5 pose"));
            }
            continue;
        }
        // clamp to 0..1, keeping the crossings
        let mut l: Vec<(f64, f64)> = Vec::new();
        for w in pts.windows(2) {
            let ((x0, y0), (x1, y1)) = (w[0], w[1]);
            if l.is_empty() {
                l.push((x0, y0.clamp(0.0, 1.0)));
            }
            for edge in [0.0, 1.0] {
                if (y0 - edge) * (y1 - edge) < 0.0 {
                    l.push((x0 + (x1 - x0) * (edge - y0) / (y1 - y0), edge));
                }
            }
            l.push((x1, y1.clamp(0.0, 1.0)));
        }
        l.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let rate = num("TIME").filter(|t| *t > 0.0).map_or(1.0, |t| 1.0 / t).clamp(0.25, 8.0);
        let (speed, rpm, name) = if input == "SPEED" { (l, Vec::new(), "AC1 speed gauge") } else { (Vec::new(), l, "AC1 rpm gauge") };
        out.insert(stem, WingDrive { name: name.into(), speed, drs: None, setup: None, rate, brake: Vec::new(), greatest: false, rpm });
    }
    out
}

/// EVO's optional animations read gas and brake as 0 below this speed
/// (km/h; exe 2026-12-09 FUN_14114c910, DAT_14349a694).
const EVO_INPUT_KMH: f64 = 5.0;

/// Fit an AC1 wing that the brake moves - `play(km/h, brake)` = its playhead
/// - with EVO's Advanced drive: speed LUT and brake LUT, the greater of the
/// two (`greatest`) or the smaller. Max: the speed LUT is the wing at rest
/// (the brake lifts it, LaFerrari); min: the speed LUT is the wing at full
/// brake (a speed gate, the Huayra BC flaps that open only above 60 km/h).
/// Each brake sample's value is fitted (0.01 steps) over 0..300 km/h, as EVO
/// plays it (brake 0 below `EVO_INPUT_KMH`). Error: RMS playhead over 0..300
/// km/h x brake 0..1 (0.1 steps), the no-brake row weighted 10 (most of a
/// lap); a fit that moves the wing off the brake (0.02 at any speed) is
/// refused. Returns (speed LUT at `knots`, brake LUT, greatest, error,
/// speed-only error); no fit = empty LUTs and error f64::MAX.
fn airbrake_fit(play: &dyn Fn(f64, f64) -> f64, knots: &[f64]) -> (Vec<(f64, f64)>, Vec<(f64, f64)>, bool, f64, f64) {
    let ss: Vec<f64> = (0..=60).map(|i| i as f64 * 5.0).collect();
    let bs: Vec<f64> = (0..=10).map(|i| i as f64 / 10.0).collect();
    let truth: Vec<Vec<f64>> = bs.iter().map(|&b| ss.iter().map(|&s| play(s, b)).collect()).collect();
    let w = |k: usize| if k == 0 { 10.0 } else { 1.0 };
    let wsum: f64 = (0..bs.len()).map(|k| w(k) * ss.len() as f64).sum();
    // model(s, b) for b index k: comb(spd(s), q[k] or q[0] below EVO_INPUT_KMH)
    let err = |model: &dyn Fn(usize, usize) -> f64| -> f64 {
        let mut e = 0.0;
        for k in 0..bs.len() {
            for j in 0..ss.len() {
                e += w(k) * (model(j, k) - truth[k][j]).powi(2);
            }
        }
        (e / wsum).sqrt()
    };
    let e_speed = err(&|j, _| truth[0][j]);
    let mut best: Option<(Vec<(f64, f64)>, Vec<(f64, f64)>, bool, f64)> = None;
    for greatest in [true, false] {
        let comb = |a: f64, b: f64| if greatest { a.max(b) } else { a.min(b) };
        let spd: Vec<f64> = ss.iter().map(|&s| play(s, if greatest { 0.0 } else { 1.0 })).collect();
        let mut q = vec![0.0; bs.len()];
        for k in 0..bs.len() {
            let mut fit = (f64::MAX, 0.0);
            for v in (0..=100).map(|i| i as f64 / 100.0) {
                let e: f64 = (0..ss.len()).map(|j| {
                    let qv = if ss[j] >= EVO_INPUT_KMH || k == 0 { v } else { q[0] };
                    (comb(spd[j], qv) - truth[k][j]).powi(2)
                }).sum();
                if e < fit.0 - 1e-12 {
                    fit = (e, v);
                }
            }
            q[k] = fit.1;
        }
        // off the brake the wing must stay where AC1 puts it (the showroom
        // pose at 0 km/h included): a min fit that would tilt it is no fit
        if (0..ss.len()).any(|j| (comb(spd[j], q[0]) - truth[0][j]).abs() > 0.02) {
            continue;
        }
        let e = err(&|j, k| comb(spd[j], if ss[j] >= EVO_INPUT_KMH { q[k] } else { q[0] }));
        if best.as_ref().map_or(true, |b| e < b.3 - 1e-9) {
            let sl = knots.iter().map(|&s| (s, play(s, if greatest { 0.0 } else { 1.0 }))).collect();
            best = Some((sl, bs.iter().copied().zip(q.iter().copied()).collect(), greatest, e));
        }
    }
    match best {
        Some((sl, bl, g, e)) => (sl, bl, g, e, e_speed),
        None => (Vec::new(), Vec::new(), false, f64::MAX, e_speed),
    }
}

/// Pedal clips listed in `wing_animations.ini` (the BDC drift cars' throttle
/// / brake / clutch / handbrake.ksanim, which CSP plays from the pedals):
/// the stock pedal and handbrake slots, the input as the playhead.
fn wing_pedals(data: &BTreeMap<String, String>) -> HashMap<String, (Vec<u32>, u64)> {
    let mut out = HashMap::default();
    let Some(wa) = data.get("wing_animations.ini").map(|t| crate::ac1::ini::parse(t)) else { return out };
    for (_, kv) in wa.with_prefix("ANIMATION_") {
        let Some(file) = kv.get("FILE").map(|f| f.trim().to_lowercase()) else { continue };
        let stem = file.trim_end_matches(".ksanim").to_string();
        if let Some(s) = pedal_slot(&stem) {
            out.insert(stem, (vec![s], 1));
        }
    }
    out
}

fn pedal_slot(stem: &str) -> Option<u32> {
    Some(match stem {
        "throttle" | "gas" | "accelerator" | "pedal_gas" | "pedal_throttle" => 113,
        "brake" | "pedal_brake" => 114,
        "clutch" | "pedal_clutch" => 115,
        "handbrake" | "hand_brake" => 120,
        _ => return None,
    })
}

/// `wing_animations.ini` animations with a speed drive, by lower-case file
/// stem.
fn wing_animations(data: &BTreeMap<String, String>, notes: &mut Vec<String>) -> HashMap<String, WingDrive> {
    let mut out = HashMap::default();
    let Some(wa) = data.get("wing_animations.ini").map(|t| crate::ac1::ini::parse(t)) else { return out };
    let aero = crate::ac1::ini::parse(data.get("aero.ini").map(|s| s.as_str()).unwrap_or(""));
    for (sec, kv) in wa.with_prefix("ANIMATION_") {
        let num = |k: &str| kv.get(k).and_then(|v| crate::ac1::ini::num_of(v));
        let Some(file) = kv.get("FILE").map(|f| f.trim().to_lowercase()) else { continue };
        let stem = file.trim_end_matches(".ksanim").to_string();
        if pedal_slot(&stem).is_some() {
            continue;
        }
        let (Some(wing), min, max) = (num("WING"), num("MIN").unwrap_or(0.0), num("MAX").unwrap_or(1.0)) else { continue };
        let wing = wing as i64;
        if (max - min).abs() < 1e-6 {
            continue;
        }
        let base = aero.num(&format!("WING_{wing}"), "ANGLE").unwrap_or(0.0);
        let setup = crate::car::physics::aero::setup_wings(&aero, &crate::ac1::ini::parse(data.get("setup.ini").map(|s| s.as_str()).unwrap_or(""))).0;
        // the wing's controllers, in file order
        let ctrl: Vec<(String, bool, Vec<(f64, f64)>, Option<f64>, Option<f64>)> = aero.with_prefix("DYNAMIC_CONTROLLER_")
            .filter(|(_, c)| c.get("WING").and_then(|v| crate::ac1::ini::num_of(v)).map(|w| w as i64) == Some(wing))
            .map(|(_, c)| {
                let lut = c.get("LUT").map(|l| {
                    let l = l.trim();
                    if l.starts_with('(') { crate::ac1::ini::lut(l) } else { data.get(&l.to_lowercase()).map(|t| crate::ac1::ini::lut(t)).unwrap_or_default() }
                }).unwrap_or_default();
                (c.get("INPUT").map(|s| s.trim().to_uppercase()).unwrap_or_default(),
                 c.get("COMBINATOR").map(|s| s.trim().eq_ignore_ascii_case("MULT")).unwrap_or(false),
                 lut,
                 c.get("UP_LIMIT").and_then(|v| crate::ac1::ini::num_of(v)),
                 c.get("DOWN_LIMIT").and_then(|v| crate::ac1::ini::num_of(v)))
            }).collect();
        let inverted = num("INVERTED").map_or(false, |v| v > 0.5);
        let pos = |angle: f64| {
            let p = ((angle - min) / (max - min)).clamp(0.0, 1.0);
            if inverted { 1.0 - p } else { p }
        };
        // the wing's angle from `base` through its controllers at speed s
        // and brake b, other inputs at rest
        let chain_from = |base: f64, s: f64, b: f64| {
            let mut angle = base;
            for (input, mult, lut, up, down) in &ctrl {
                let x = match input.as_str() {
                    "SPEED_KMH" => s,
                    "BRAKE" => b,
                    _ => 0.0,
                };
                let v = crate::ac1::ini::lut_at(lut, x).unwrap_or(if *mult { 1.0 } else { 0.0 });
                angle = if *mult { angle * v } else { angle + v };
                if let Some(u) = up {
                    angle = angle.min(*u);
                }
                if let Some(d) = down {
                    angle = angle.max(*d);
                }
            }
            angle
        };
        let chain = |s: f64| chain_from(base, s, 0.0);
        let play = |s: f64, b: f64| pos(chain_from(base, s, b));
        let rate = num("SPEED").filter(|v| *v > 0.0).unwrap_or(1.0).clamp(0.25, 8.0);
        let has_brake = ctrl.iter().any(|c| c.0 == "BRAKE" && c.2.len() >= 2);
        let drive = |speed: Vec<(f64, f64)>, brake: Vec<(f64, f64)>, greatest: bool| WingDrive {
            name: format!("AC1 wing {wing}"), speed, drs: None, setup: None, rate, brake, greatest, rpm: Vec::new(),
        };
        if !ctrl.iter().any(|c| c.0 == "SPEED_KMH" && c.2.len() >= 2) {
            let drs = crate::ac1::ini::parse(data.get("drs.ini").map(|s| s.as_str()).unwrap_or(""));
            let ws = format!("WING_{wing}");
            if drs.has(&ws) {
                let closed = chain(0.0);
                let open = if drs.get(&ws, "MODE").map_or(false, |m| m.trim().eq_ignore_ascii_case("ANGLE")) {
                    drs.num(&ws, "ANGLE").unwrap_or(closed)
                } else {
                    closed * drs.num(&ws, "EFFECT").unwrap_or(0.0)
                };
                out.insert(stem.clone(), WingDrive { name: "DRS".into(), speed: Vec::new(), drs: Some((pos(closed), pos(open))), setup: None, rate, brake: Vec::new(), greatest: false, rpm: Vec::new() });
            } else if let Some((k, w)) = setup.iter().enumerate().find_map(|(k, w)| w.as_ref().filter(|w| w.range.is_some() && w.secs.contains(&ws)).map(|w| (k, w))) {
                // the playhead at each setup click (the game's click index
                // into lut_normalized_positions), other inputs at rest
                let stops: Vec<f64> = w.clicks().iter().map(|&a| pos(chain_from(a, 0.0, 0.0))).collect();
                out.insert(stem.clone(), WingDrive { name: format!("AC1 wing {wing}"), speed: Vec::new(), drs: None, setup: Some((k == 0, stops)), rate, brake: Vec::new(), greatest: false, rpm: Vec::new() });
            } else if has_brake {
                // only the brake moves it (a brake duct, an airbrake flap)
                let brake = (0..=10).map(|i| i as f64 / 10.0).map(|b| (b, play(0.0, b))).collect();
                out.insert(stem.clone(), drive(Vec::new(), brake, true));
            } else {
                notes.push(format!("animation {stem} ({sec}): wing {wing} has no speed controller or DRS - left at its kn5 pose"));
            }
            continue;
        }
        let mut xs: Vec<f64> = vec![0.0, 400.0];
        for c in ctrl.iter().filter(|c| c.0 == "SPEED_KMH") {
            xs.extend(c.2.iter().map(|p| p.0.clamp(0.0, 400.0)));
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        xs.dedup_by(|a, b| (*a - *b).abs() < 0.01);
        let speed: Vec<(f64, f64)> = xs.iter().map(|&s| (s, pos(chain(s)))).collect();
        if has_brake {
            // an airbrake: speed + brake LUTs when they follow AC1 clearly
            // better than the speed LUT alone (else the brake is left out)
            let (sl, bl, greatest, e, e0) = airbrake_fit(&play, &xs);
            if e < 0.9 * e0 && e0 - e > 0.005 {
                out.insert(stem.clone(), drive(sl, bl, greatest));
                continue;
            }
            let e = if e == f64::MAX { "-".to_string() } else { format!("{e:.3}") };
            notes.push(format!("animation {stem} ({sec}): wing {wing}'s brake controller left out (speed + brake LUTs no closer to AC1: rms {e} vs {e0:.3} by speed alone)"));
        }
        out.insert(stem.clone(), drive(speed, Vec::new(), false));
    }
    out
}

/// The hub of a suspension clip: its corner (0..3 = LF, RF, LR, RR) and, per
/// frame, how far the AC1 hub has moved from its kn5 place (car space, m).
/// Only the translation: the wheels hang off HUB_xx, and AC1 draws them
/// where the physics puts them, not turned with the clip's upright.
pub struct Hub {
    pub corner: usize,
    pub delta: Vec<[f64; 3]>,
}

const CORNER: [&str; 4] = ["LF", "RF", "LR", "RR"];

/// The exact wheel node names AC1 moves by itself (WHEEL_ / SUSP_ / HUB_ /
/// DISC_ + corner).
fn wheel_node(name: &str) -> bool {
    let u = name.to_uppercase();
    ["WHEEL_", "SUSP_", "HUB_", "DISC_"].iter().any(|p| CORNER.iter().any(|c| u.len() == p.len() + 2 && u.starts_with(p) && u.ends_with(c)))
}

fn anc_wheel(nodes: &[NodeInfo], mut i: usize) -> bool {
    while let Some(p) = nodes[i].parent {
        if wheel_node(&nodes[p].name) {
            return true;
        }
        i = p;
    }
    false
}

/// Make a suspension clip symmetric about the kn5 pose (the frame where the
/// hub is at rest): that frame becomes the middle one and the shorter side
/// is completed by mirroring the longer (frame -j = F0 x inv(Fj) x F0, hub
/// 2 d0 - dj). AC1 clips run from droop to bump with the model posed
/// anywhere along them - apex_indycar's at full droop, where a clip-driven
/// hub could never drop below its rest height. The stock clips hold their
/// rest pose about the middle frame (ks_ferrari_f2004 0.330 of 0.255..0.361,
/// bind 0.327). Returns the new frame count.
fn centre_on_rest(h: &mut Hub, keyed: &mut [(String, Vec<M4>)]) -> usize {
    let n = h.delta.len();
    let i0 = (0..n).min_by(|&a, &b| {
        let l = |d: &[f64; 3]| d.iter().map(|x| x * x).sum::<f64>();
        l(&h.delta[a]).partial_cmp(&l(&h.delta[b])).unwrap()
    }).unwrap_or(0);
    let (before, after) = (i0, n - 1 - i0);
    let k = before.max(after).min(100);
    // (source frame, mirrored)
    let mut plan: Vec<(usize, bool)> = Vec::with_capacity(2 * k + 1);
    for j in (1..=k).rev() {
        plan.push(if j <= before { (i0 - j, false) } else { (i0 + j, true) });
    }
    plan.push((i0, false));
    for j in 1..=k {
        plan.push(if j <= after { (i0 + j, false) } else { (i0 - j, true) });
    }
    let d0 = h.delta[i0];
    h.delta = plan.iter().map(|&(s, m)| {
        let d = h.delta[s];
        if m { [2.0 * d0[0] - d[0], 2.0 * d0[1] - d[1], 2.0 * d0[2] - d[2]] } else { d }
    }).collect();
    for (_, keys) in keyed.iter_mut() {
        let f0 = keys[i0.min(keys.len() - 1)];
        *keys = plan.iter().map(|&(s, m)| {
            let f = keys[s.min(keys.len() - 1)];
            match (m, inv4(&f)) {
                (true, Some(inv)) => mul(&mul(&f0, &inv), &f0),
                _ => f,
            }
        }).collect();
    }
    plan.len()
}

/// The hub motion of a CAR_SUSP_xx clip: the HUB_xx node (else SUSP_xx,
/// WHEEL_xx, DISC_xx: some rear clips move SUSP_xx), as its world place per
/// frame minus its kn5 place. The world goes through every track of the
/// node's chain: the ks_porsche_917_k / ks_maserati_250f rear clips leave
/// HUB_xx / SUSP_xx still and move the arm it hangs under (L_SUSP_1 >
/// L_SUSP_2 > HUB_LR; main_suspension_LR > SUSP_LR, a de Dion half), as AC1
/// plays them. None when no such node moves 2 mm.
fn susp_hub(nodes: &[NodeInfo], by_name: &HashMap<String, usize>, tracks: &[Track], corner: usize) -> Option<Hub> {
    let by_track: HashMap<String, &Track> = tracks.iter().filter(|t| !t.frames.is_empty()).map(|t| (t.node.to_lowercase(), t)).collect();
    let n = by_track.values().map(|t| t.frames.len()).max()?;
    for pre in ["HUB_", "SUSP_", "WHEEL_", "DISC_"] {
        let want = format!("{pre}{}", CORNER[corner]).to_lowercase();
        let Some(&i) = by_name.get(&want) else { continue };
        let world = |f: usize| {
            let mut m = I4;
            let mut j = Some(i);
            while let Some(x) = j {
                let l = by_track.get(&nodes[x].name.to_lowercase()).map(|t| t.frames[f.min(t.frames.len() - 1)]).unwrap_or(nodes[x].local);
                m = mul(&m, &l);
                j = nodes[x].parent;
            }
            m
        };
        let rest = nodes[i].world;
        let delta: Vec<[f64; 3]> = (0..n).map(|f| {
            let w = world(f);
            [w[12] - rest[12], w[13] - rest[13], w[14] - rest[14]]
        }).collect();
        let (lo, hi) = delta.iter().fold((f64::MAX, f64::MIN), |a, d| (a.0.min(d[1]), a.1.max(d[1])));
        if hi - lo > 0.002 {
            return Some(Hub { corner, delta });
        }
    }
    None
}

pub struct Needle {
    pub field: u32,
    pub bone: String,
    pub lut: Vec<(f64, f64)>,
    pub clock: bool,
    pub what: String,
}

#[derive(Default)]
pub struct Plan {
    /// path prefix -> bone base name (longest prefix wins)
    bind: Vec<(String, String)>,
    /// (base name, parent base name or None, rest local; for a bone on the
    /// steering wheel (`steer`) the rest WORLD, made local to STEER_BASE once
    /// that bone is placed - see fix_steer)
    bones: Vec<(String, Option<String>, M4)>,
    /// bones hanging off STEER_BASE (paddles): base names
    steer: HashSet<String>,
    /// STEER_BASE's world once the interior rig is placed
    steer_world: std::cell::Cell<Option<M4>>,
    /// paths whose meshes must go to the interior mesh (needles)
    interior: Vec<String>,
    pub clips: Vec<Clip>,
    pub needles: Vec<Needle>,
    pub notes: Vec<String>,
    /// bones that carry geometry (or a child that does) per mesh side; None = not settled yet
    used: Option<(HashSet<String>, HashSet<String>)>,
}

fn ext_name(base: &str) -> String {
    format!("AC1_{base}")
}
fn int_name(base: &str) -> String {
    format!("AC1_{base}_I")
}

/// `prefix` is `path` or one of its ancestors (whole segments, ASCII case
/// ignored). Byte-wise: kn5 node names may hold any bytes (fd_adam_lz_e36_25
/// has U+FFBF in one), so no str slicing.
fn seg_prefix(path: &str, prefix: &str) -> bool {
    let (p, q) = (path.as_bytes(), prefix.as_bytes());
    p.len() >= q.len() && p[..q.len()].eq_ignore_ascii_case(q) && (p.len() == q.len() || p[q.len()] == b'/')
}

impl Plan {
    /// The bone (mesh-side name) an instance at `path` follows, if any. Not
    /// a part under a wheel node below the moving part (the 917 K's HUB_LR
    /// under its arm L_SUSP_2, the 250F's SUSP_LR under its de Dion half):
    /// AC1 places those with the wheel, and so does the body stage.
    pub fn bone_for(&self, path: &str, interior: bool) -> Option<String> {
        let (p, b) = self.bind.iter().filter(|(p, _)| seg_prefix(path, p)).max_by_key(|(p, _)| p.len())?;
        if String::from_utf8_lossy(&path.as_bytes()[p.len()..]).split('/').any(wheel_node) {
            return None;
        }
        Some(if interior { int_name(b) } else { ext_name(b) })
    }
    pub fn force_interior(&self, path: &str) -> bool {
        self.interior.iter().any(|p| seg_prefix(path, p))
    }
    /// After routing: which side (exterior / interior mesh) each bone has
    /// geometry on - bones and clip tracks go only where they move something.
    /// `bound` = (instance path, interior?) of every part that may follow a bone.
    pub fn settle<'a>(&mut self, bound: impl Iterator<Item = (&'a str, bool)>) {
        let (mut ext, mut int) = (HashSet::default(), HashSet::default());
        for (path, interior) in bound {
            let Some((_, b)) = self.bind.iter().filter(|(p, _)| seg_prefix(path, p)).max_by_key(|(p, _)| p.len()) else { continue };
            if interior { int.insert(b.clone()); } else { ext.insert(b.clone()); }
        }
        // a used bone's ancestors are used
        let parent: HashMap<String, Option<String>> = self.bones.iter().map(|(n, p, _)| (n.clone(), p.clone())).collect();
        // steering-wheel parts live in the interior mesh only
        ext.retain(|b| !self.steer.contains(b));
        for set in [&mut ext, &mut int] {
            let mut add = Vec::new();
            for b in set.iter() {
                let mut q = parent.get(b).cloned().flatten();
                while let Some(x) = q {
                    add.push(x.clone());
                    q = parent.get(&x).cloned().flatten();
                }
            }
            set.extend(add);
        }
        // needles that lost their geometry (routed away) are not written
        self.needles.retain(|n| int.iter().any(|b| int_name(b) == n.bone));
        self.used = Some((ext, int));
    }
    fn on_side(&self, base: &str, interior: bool) -> bool {
        match &self.used {
            None => true,
            Some((e, i)) => if interior { i.contains(base) } else { e.contains(base) },
        }
    }
    /// The new bone messages for one mesh (appended after the donor's).
    pub fn bone_msgs(&self, interior: bool) -> Vec<Msg> {
        let root = if interior { INT_ROOT } else { EXT_ROOT };
        self.bones.iter().filter(|(n, _, _)| self.on_side(n, interior)).map(|(n, p, m)| {
            let name = if interior { int_name(n) } else { ext_name(n) };
            let parent = match p {
                Some(x) => if interior { int_name(x) } else { ext_name(x) },
                None if self.steer.contains(n) => "STEER_BASE".to_string(),
                None => root.to_string(),
            };
            bone_msg(&name, &parent, m)
        }).collect()
    }
    /// After STEER_BASE is recentred on the wheel: the paddle bones (rest
    /// worlds until now) become local to it. `bones` = the interior mesh's.
    pub fn fix_steer(&self, bones: &mut [Msg]) {
        if self.steer.is_empty() {
            return;
        }
        let names: Vec<String> = bones.iter().map(|b| b.str(1).unwrap_or_default()).collect();
        let Some(si) = names.iter().position(|n| n == "STEER_BASE") else { return };
        let sw = f64m(&crate::car::geometry::bone_worlds(bones)[si]);
        let Some(inv) = inv4(&sw) else { return };
        self.steer_world.set(Some(sw));
        for (n, p, m) in &self.bones {
            if p.is_some() || !self.steer.contains(n) {
                continue;
            }
            if let Some(i) = names.iter().position(|x| *x == int_name(n)) {
                bones[i] = bone_msg(&int_name(n), "STEER_BASE", &mul(m, &inv));
            }
        }
    }
    pub fn is_empty(&self) -> bool {
        self.bones.is_empty()
    }
    /// `bone_msgs` as skeleton entries (for the body stage).
    pub fn bone_list(&self, interior: bool) -> Vec<crate::car::geometry::Bone> {
        self.bone_msgs(interior).iter().map(msg_bone).collect()
    }
    /// `fix_steer` on a skeleton of `Bone`s.
    pub fn fix_steer_bones(&self, bones: &mut [crate::car::geometry::Bone]) {
        let mut msgs: Vec<Msg> = bones.iter().map(crate::car::geometry::bone_msg).collect();
        self.fix_steer(&mut msgs);
        for (b, m) in bones.iter_mut().zip(&msgs) {
            *b = msg_bone(m);
        }
    }
}

fn msg_bone(m: &Msg) -> crate::car::geometry::Bone {
    let t = m.sub(3).unwrap_or_default();
    let mut l = [0f64; 16];
    for (i, v) in l.iter_mut().enumerate() {
        *v = t.f32(i as u32 + 1).unwrap_or(0.0) as f64;
    }
    crate::car::geometry::Bone { name: m.str(1).unwrap_or_default(), parent: m.str(2).unwrap_or_default(), local: l }
}

fn bone_msg(name: &str, parent: &str, m: &M4) -> Msg {
    let mut b = Msg::default();
    b.set_str(1, name);
    b.set_str(2, parent);
    let mut mm = Msg::default();
    for (k, v) in m.iter().enumerate() {
        let v = *v as f32;
        if v != 0.0 {
            mm.push(k as u32 + 1, Val::F32(v.to_le_bytes()));
        }
    }
    b.push(3, Val::Msg(mm));
    b
}

/// Which actor slots a car ksanim drives (file stem, lower case).
fn slots_for(stem: &str) -> Option<(Vec<u32>, u64)> {
    let s = stem.trim_start_matches("car_").replace(['-', ' '], "_");
    let r = match s.as_str() {
        "door_l" | "door_fl" | "doors_l" => (vec![105], 3),
        "door_r" | "door_fr" | "doors_r" => (vec![106], 3),
        "door_rl" => (vec![107], 3),
        "door_rr" => (vec![108], 3),
        "wiper" | "wipers" => (vec![102], 2),
        "hood" | "bonnet" => (vec![103], 3),
        "trunk" | "boot" | "tailgate" => (vec![104], 3),
        "lights" | "light" | "headlights" | "popup" | "popups" => (vec![119], 3),
        "shift" | "shifter" | "gear" | "gearlever" => (vec![116, 117], 0),
        "shift_up" | "shiftup" => (vec![116], 0),
        "shift_dw" | "shift_down" | "shiftdw" | "shiftdown" => (vec![117], 0),
        "paddle_up" | "paddleup" | "shiftpad_up" => (vec![121], 0),
        "paddle_dw" | "paddle_down" | "paddledw" | "shiftpad_dw" | "shiftpad_down" => (vec![122], 0),
        "handbrake" => (vec![120], 1),
        "pedal_gas" | "pedal_accel" | "pedal_throttle" | "gas" | "throttle" => (vec![113], 1),
        "pedal_brake" | "brake" => (vec![114], 1),
        "pedal_clutch" | "clutch" => (vec![115], 1),
        // suspension per corner (stock F2004 / Lotus Emira: 109..112 = LF,
        // RF, LR, RR, no play type; the game picks the frame from the hub)
        "susp_lf" => (vec![109], 0),
        "susp_rf" => (vec![110], 0),
        "susp_lr" => (vec![111], 0),
        "susp_rr" => (vec![112], 0),
        _ => return None,
    };
    // the bare names are only car animations with the car_ prefix (shift.ksanim,
    // steer.ksanim... without it are DRIVER animations); lights.ksanim is the pop-ups
    if !stem.starts_with("car_") && s != "lights" {
        return None;
    }
    Some(r)
}

pub struct Input<'a> {
    pub k: &'a Kn5<'a>,
    pub ac1_dir: &'a std::path::Path,
    pub data: &'a BTreeMap<String, String>,
    pub ah: [f32; 3],
}

pub fn plan(inp: &Input) -> Plan {
    let nodes = index(inp.k);
    let mut by_name: HashMap<String, usize> = HashMap::default();
    for (i, n) in nodes.iter().enumerate() {
        // first transform of that name wins (ksanim tracks name transforms)
        if n.is_transform {
            by_name.entry(n.name.to_lowercase()).or_insert(i);
        }
    }
    let mut p = Plan::default();
    // ---- car ksanims: which nodes they move
    let mut clips_src: Vec<(String, Vec<u32>, u64, Vec<Track>, Option<Hub>)> = Vec::new();
    let mut wings = wing_animations(inp.data, &mut p.notes);
    // CSP speed / rpm gauge clips (a wing_animations.ini clip of the same name wins)
    let folder = inp.ac1_dir.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    if let Some((_, secs)) = crate::car::fx::csp_config_at(inp.ac1_dir, &folder) {
        for (k, v) in csp_gauges(&secs, &mut p.notes) {
            wings.entry(k).or_insert(v);
        }
    }
    let pedals = wing_pedals(inp.data);
    if let Ok(rd) = std::fs::read_dir(inp.ac1_dir.join("animations")) {
        let mut files: Vec<std::path::PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().map(|e| e.eq_ignore_ascii_case("ksanim")).unwrap_or(false)).collect();
        files.sort();
        for f in files {
            let stem = f.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
            // a wing_animations.ini clip: an optional animation (slot 118)
            // bare gas / brake / clutch / handbrake.ksanim (drift cars, and the
            // BDC pack's wing_animations.ini pedals): the car parts they move
            // (the driver's tracks name no kn5 node and drop out below)
            let Some((slots, play)) = slots_for(&stem).or_else(|| pedals.get(&stem).cloned()).or_else(|| pedal_slot(&stem).map(|s| (vec![s], 1)))
                .or_else(|| wings.contains_key(&stem).then(|| (vec![118], 4))) else { continue };
            let tracks = match std::fs::read(&f).map_err(anyhow::Error::from).and_then(|b| ksanim(&b)) {
                Ok(t) => t,
                Err(e) => {
                    p.notes.push(format!("animation {stem}: unreadable ({e})"));
                    continue;
                }
            };
            // a suspension clip (CAR_SUSP_xx): the game picks its frame from
            // the hub, so the clip's own hub motion becomes the HUB_xx track
            // and the wheel nodes (which the body stage puts on the HUB bones)
            // are left out of the AC1_ bones
            let susp = slots.first().copied().filter(|s| (109..=112).contains(s)).map(|s| (s - 109) as usize);
            let hub = susp.and_then(|c| susp_hub(&nodes, &by_name, &tracks, c));
            if susp.is_some() && hub.is_none() {
                p.notes.push(format!("animation {stem}: its hub does not move - skipped"));
                continue;
            }
            // tracks that MOVE a node with geometry under it (AC1 exporters
            // write every node of the scene into each ksanim, static ones too)
            let mut odd = 0;
            let live: Vec<Track> = tracks.into_iter().filter(|t| {
                let Some(&i) = by_name.get(&t.node.to_lowercase()) else { return false };
                if t.frames.is_empty() || nodes[i].meshes == 0 {
                    return false;
                }
                if susp.is_some() && (wheel_node(&nodes[i].name) || anc_wheel(&nodes, i)) {
                    return false;
                }
                let moves = t.frames.iter().any(|f| f.iter().zip(&t.frames[0]).any(|(a, b)| (a - b).abs() > 1e-4));
                // frame 0 must be the node's kn5 pose (else the part would jump);
                // a suspension clip holds the kn5 pose somewhere between droop
                // and bump, so there any frame may be it
                let l = &nodes[i].local;
                let off = |f: &M4| ((f[12] - l[12]).powi(2) + (f[13] - l[13]).powi(2) + (f[14] - l[14]).powi(2)).sqrt();
                let off = if susp.is_some() { t.frames.iter().map(off).fold(f64::MAX, f64::min) } else { off(&t.frames[0]) };
                if moves && off > 0.05 {
                    odd += 1;
                    return false;
                }
                moves
            }).collect();
            if odd > 0 {
                p.notes.push(format!("animation {stem}: {odd} track(s) whose first frame is not the kn5 pose - left out"));
            }
            if live.is_empty() {
                p.notes.push(format!("animation {stem}: moves no geometry of the kn5{} - skipped", if susp.is_some() { " but the hub" } else { "" }));
                continue;
            }
            clips_src.push((stem, slots, play, live, hub));
        }
    }
    // a later clip for the same slot (car_shift vs car_shift_up) replaces nothing: keep the first per slot
    let mut taken: HashSet<u32> = HashSet::default();
    clips_src.retain_mut(|c| {
        // optional animations (118) are a list
        c.1.retain(|s| *s == 118 || taken.insert(*s));
        !c.1.is_empty()
    });
    let mut animated: Vec<usize> = Vec::new();
    for (_, _, _, tr, _) in &clips_src {
        for t in tr {
            let i = by_name[&t.node.to_lowercase()];
            if !animated.contains(&i) {
                animated.push(i);
            }
        }
    }
    // ---- needles
    let needles = crate::car::needles::car_specs(inp.ac1_dir, inp.data, &mut p.notes);
    let mut needle_nodes: Vec<(usize, Option<usize>, NeedleSpec)> = Vec::new();
    for spec in needles {
        // the node: a transform (rotates about its own frame) or a mesh node
        // (rotates in its parent's frame - its vertices are in that frame)
        let want = spec.object.to_lowercase();
        let hit = by_name.get(&want).copied().filter(|&i| nodes[i].meshes > 0)
            .map(|i| (i, None))
            .or_else(|| nodes.iter().position(|n| !n.is_transform && n.meshes > 0 && n.name.to_lowercase() == want)
                .map(|m| (nodes[m].parent.unwrap_or(m), Some(m))));
        match hit {
            Some((i, mesh)) => needle_nodes.push((i, mesh, spec)),
            None => p.notes.push(format!("needle [{}] {}: no such node with geometry in the kn5 - left out", spec.section, spec.object)),
        }
    }
    // ---- bones (animated nodes; needles last, never under a moving part's bone chain)
    let anc_animated = |mut i: usize, set: &[usize]| -> Option<usize> {
        while let Some(pp) = nodes[i].parent {
            if set.contains(&pp) {
                return Some(pp);
            }
            i = pp;
        }
        None
    };
    let base_of = |i: usize| -> String { nodes[i].name.replace(['/', '\\', ' '], "_") };
    let mut used: HashSet<String> = HashSet::default();
    let mut base_names: HashMap<usize, String> = HashMap::default();
    let unique = |i: usize, used: &mut HashSet<String>| -> String {
        let mut b = base_of(i);
        let mut n = 2;
        while used.contains(&b.to_lowercase()) {
            b = format!("{}_{n}", base_of(i));
            n += 1;
        }
        used.insert(b.to_lowercase());
        b
    };
    // parent-first order so each bone's parent exists before it
    animated.sort_by_key(|&i| {
        let mut d = 0;
        let mut j = i;
        while let Some(pp) = nodes[j].parent {
            d += 1;
            j = pp;
        }
        d
    });
    // nodes on the steering wheel: their bones hang off STEER_BASE
    let on_wheel = |i: usize| nodes[i].path.split('/').any(|s| s.eq_ignore_ascii_case("STEER_HR") || s.eq_ignore_ascii_case("STEER_LR"));
    // relative local of node i under ancestor a (exclusive), with i's own local = li
    let rel = |i: usize, li: &M4, a: Option<usize>| -> M4 {
        let mut m = *li;
        let mut j = nodes[i].parent;
        while let Some(x) = j {
            if Some(x) == a {
                break;
            }
            m = mul(&m, &nodes[x].local);
            j = nodes[x].parent;
        }
        if a.is_none() {
            m[12] += inp.ah[0] as f64;
            m[13] += inp.ah[1] as f64;
            m[14] += inp.ah[2] as f64;
        }
        m
    };
    for &i in &animated {
        let b = unique(i, &mut used);
        let a = anc_animated(i, &animated);
        if on_wheel(i) {
            p.steer.insert(b.clone());
        }
        p.bones.push((b.clone(), a.map(|x| base_names[&x].clone()), rel(i, &nodes[i].local, a)));
        p.bind.push((nodes[i].path.clone(), b.clone()));
        base_names.insert(i, b);
    }
    for (i, mesh, spec) in needle_nodes {
        let b = unique(i, &mut used);
        let b = if b.to_lowercase().starts_with("arrow") || b.to_lowercase().contains("needle") { b } else { format!("NEEDLE_{b}") };
        // rotating with a moving parent part is not supported: a needle hangs off the cockpit
        let w = {
            let mut w = nodes[i].world;
            w[12] += inp.ah[0] as f64;
            w[13] += inp.ah[1] as f64;
            w[14] += inp.ah[2] as f64;
            w
        };
        p.bones.push((b.clone(), None, w));
        let path = match mesh { Some(m) => nodes[m].path.clone(), None => nodes[i].path.clone() };
        p.bind.push((path.clone(), b.clone()));
        p.interior.push(path);
        p.needles.push(Needle { field: spec.field, bone: int_name(&b), lut: spec.lut, clock: spec.clock, what: format!("{} -> {}", spec.section, spec.channel) });
    }
    // ---- clips
    for (stem, slots, play, tracks, hub) in clips_src {
        let n = tracks.iter().map(|t| t.frames.len()).max().unwrap_or(1);
        let mut keyed: Vec<(String, Vec<M4>)> = Vec::new();
        for t in &tracks {
            let i = by_name[&t.node.to_lowercase()];
            let a = anc_animated(i, &animated);
            let keys: Vec<M4> = (0..n).map(|f| rel(i, &t.frames[f.min(t.frames.len() - 1)], a)).collect();
            keyed.push((base_names[&i].clone(), keys));
        }
        // a shift clip moving the steering wheel's paddles drives the paddle slots
        let slots = if !keyed.is_empty() && keyed.iter().all(|(b, _)| p.steer.contains(b)) {
            slots.iter().map(|s| match s { 116 => 121, 117 => 122, x => *x }).collect()
        } else {
            slots
        };
        let mut hub = hub.map(|h| Hub { corner: h.corner, delta: (0..n).map(|f| h.delta[f.min(h.delta.len() - 1)]).collect() });
        let mut n = n;
        if let Some(h) = hub.as_mut() {
            n = centre_on_rest(h, &mut keyed);
        }
        let opt = wings.get(&stem).cloned();
        p.clips.push(Clip { stem: stem.clone(), slots, play, frames: n, tracks: keyed, hub, opt });
    }
    p
}

// ------------------------------------------------------------ needles --

// Needles: `analog_instruments.ini` -> `.caranalogicsystem`, in
// `car::needles` (requirements car-animations-needles.md).

pub use crate::car::needles::NeedleSpec;

fn analogic_bytes(needles: &[Needle]) -> Vec<u8> {
    crate::car::needles::analogic(needles)
}

fn at(l: &[(f64, f64)], x: f64) -> f64 {
    crate::ac1::ini::lut_at(l, x).unwrap_or(0.0)
}

/// The HUB_xx bone's rest local in the exterior mesh.
fn hub_bind(files: &Files, base: &str, corner: usize) -> Option<M4> {
    let ep = files.under(&format!("{base}\\meshes")).into_iter().find(|k| k.to_lowercase().ends_with("_exterior.mesh"))?;
    let want = format!("HUB_{}", CORNER[corner]);
    crate::car::body::bones_of(files.get(&ep)?).into_iter().find(|b| b.name == want).map(|b| b.local)
}

/// Write clips + analogic system and point the actor at them. Runs after
/// finish::convert (which empties the donor's car animation slots).
pub fn write(files: &mut Files, id: &str, p: &Plan) -> Result<Vec<String>> {
    let base = format!("content\\cars\\{id}");
    let ap = format!("{base}\\{id}.actor");
    let Some(ab) = files.get(&ap).cloned() else { return Ok(vec![]) };
    let mut actor = Msg::parse(&ab)?;
    let mut notes = p.notes.clone();
    let mut slot_paths: BTreeMap<u32, (u64, Vec<String>)> = BTreeMap::new();
    let mut optional: Vec<(WingDrive, Vec<String>)> = Vec::new();
    for c in &p.clips {
        let mut paths = Vec::new();
        for (interior, side) in [(false, "ext"), (true, "int")] {
            let steer_inv = p.steer_world.get().and_then(|w| inv4(&w));
            let top = |b: &str| p.bones.iter().any(|(n, par, _)| n == b && par.is_none());
            let mut tr: Vec<(String, Vec<M4>)> = c.tracks.iter().filter(|(b, _)| p.on_side(b, interior))
                .filter(|(b, _)| !(p.steer.contains(b) && top(b) && steer_inv.is_none()))
                .map(|(b, k)| {
                    let k = match steer_inv {
                        Some(inv) if p.steer.contains(b) && top(b) => k.iter().map(|m| mul(m, &inv)).collect(),
                        _ => k.clone(),
                    };
                    (if interior { int_name(b) } else { ext_name(b) }, k)
                }).collect();
            if tr.is_empty() {
                continue;
            }
            // a suspension clip drives the hub: without its HUB_xx track the
            // wheel would not follow the travel, so no track, no clip
            if let Some(h) = &c.hub {
                if interior {
                    continue;
                }
                let Some(hl) = hub_bind(files, &base, h.corner) else {
                    notes.push(format!("animation {}: no HUB_{} bone in the exterior mesh - skipped", c.stem, CORNER[h.corner]));
                    continue;
                };
                let keys = h.delta.iter().map(|d| {
                    let mut m = hl;
                    m[12] += d[0];
                    m[13] += d[1];
                    m[14] += d[2];
                    m
                }).collect();
                tr.push((format!("HUB_{}", CORNER[h.corner]), keys));
            }
            let refs: Vec<(&str, Vec<M4>)> = tr.iter().map(|(a, b)| (a.as_str(), b.clone())).collect();
            let path = format!("{base}\\animations\\{id}_ac1_{}_{side}.animation", c.stem);
            files.put(&path, encode_clip(&format!("{}_{side}", c.stem), &refs));
            paths.push(path);
        }
        if paths.is_empty() {
            notes.push(format!("animation {}: its parts were not converted - skipped", c.stem));
            continue;
        }
        if let Some(o) = &c.opt {
            optional.push((o.clone(), paths.clone()));
            match (o.drs, &o.setup) {
                (Some((cl, op)), _) => notes.push(format!("animation {} -> optional \"{}\" ({} frames, {} bones; closed {cl:.2}, open {op:.2})", c.stem, o.name, c.frames, c.tracks.len())),
                (None, Some((front, stops))) => notes.push(format!("animation {} -> optional \"{}\" by the setup's {} wing angle ({} frames, {} bones; {} clicks {:.2} .. {:.2})",
                    c.stem, o.name, if *front { "front" } else { "rear" }, c.frames, c.tracks.len(), stops.len(), stops.first().copied().unwrap_or(0.0), stops.last().copied().unwrap_or(0.0))),
                (None, None) if !o.rpm.is_empty() => notes.push(format!("animation {} -> optional \"{}\" by engine rpm ({} frames, {} bones; at 1000 / 4000 / 7000 rpm {:.2} / {:.2} / {:.2})",
                    c.stem, o.name, c.frames, c.tracks.len(), at(&o.rpm, 1000.0), at(&o.rpm, 4000.0), at(&o.rpm, 7000.0))),
                (None, None) if o.speed.is_empty() => notes.push(format!("animation {} -> optional \"{}\" by the brake ({} frames, {} bones; brake 0 / 0.5 / 1 {:.2} / {:.2} / {:.2})",
                    c.stem, o.name, c.frames, c.tracks.len(), at(&o.brake, 0.0), at(&o.brake, 0.5), at(&o.brake, 1.0))),
                (None, None) => notes.push(format!("animation {} -> optional \"{}\" by speed{} ({} frames, {} bones; at 0 / 100 / 200 / 300 km/h {:.2} / {:.2} / {:.2} / {:.2}{})",
                    c.stem, o.name, if o.brake.is_empty() { "" } else if o.greatest { " + brake (greater)" } else { " + brake (smaller)" },
                    c.frames, c.tracks.len(), at(&o.speed, 0.0), at(&o.speed, 100.0), at(&o.speed, 200.0), at(&o.speed, 300.0),
                    if o.brake.is_empty() { String::new() } else { format!("; brake 0.5 / 1 {:.2} / {:.2}", at(&o.brake, 0.5), at(&o.brake, 1.0)) })),
            }
            continue;
        }
        for s in &c.slots {
            let e = slot_paths.entry(*s).or_insert((c.play, Vec::new()));
            e.1.extend(paths.iter().cloned());
        }
        notes.push(format!("animation {} -> slot {:?} ({} frames, {} bones)", c.stem, c.slots, c.frames, c.tracks.len()));
    }
    {
        let a = actor.msg_mut(103)?;
        if !slot_paths.is_empty() || !optional.is_empty() {
            if a.get(27).is_none() {
                put(a, 27, Val::Msg(Msg::default()));
            }
            let i27 = a.fields.iter().position(|f| f.num == 27).unwrap();
            let an = a.open(i27)?;
            // optional animations (GenericRendererOptionalAnimation), as the
            // stock speed-driven splitters: {1 name, 2 {1 clip refs, 2 rate,
            // 13 SequentialLut, 14 lut_normalized_positions}, 31 Wing {oneof:
            // 1 SetupWing {1 is_front_wing}, 2 CarSpeedKmh {1 (km/h, 0..1)...},
            // 4 CarControlInputs, 7 StaticWing + 10 has_drs, 20 Advanced}}
            // (exe 2026-12-09 descriptor; f31.f11 and SetupWing f2 are
            // reserved there, so ignored)
            for (o, paths) in &optional {
                let mut g = Msg::default();
                for pth in paths {
                    let mut r = Msg::default();
                    r.set_str(1, pth);
                    r.set_f32(2, 1.0);
                    g.push(1, Val::Msg(r));
                }
                g.set_f32(2, o.rate as f32);
                g.set_varint(13, 4);
                // lut_normalized_positions: the playheads the value picks
                // between (closed / open for DRS, one per click for a setup
                // wing, whose value is the click index)
                let stops: Vec<f32> = match (o.drs, &o.setup) {
                    (Some((c, op)), _) => vec![c as f32, op as f32],
                    (None, Some((_, s))) => s.iter().map(|v| *v as f32).collect(),
                    (None, None) => vec![0.0, 1.0],
                };
                g.set(14, Val::Bytes(stops.iter().flat_map(|v| v.to_le_bytes()).collect()));
                let mut spec = Msg::default();
                if let (None, Some((front, _))) = (o.drs, &o.setup) {
                    // SetupWing {1 is_front_wing} (the stock GTAm rear wing: {})
                    let mut sw = Msg::default();
                    if *front {
                        sw.set_varint(1, 1);
                    }
                    spec.push(1, Val::Msg(sw));
                } else if o.drs.is_some() {
                    // the stock SF-25 DRS flap: {7 {}, 10 has_drs, 11 value when open}
                    spec.push(7, Val::Msg(Msg::default()));
                    spec.set_varint(10, 1);
                    spec.set_f32(11, 1.0);
                } else {
                    // repeated Vector2Data {1 x, 2 y} as field `f`
                    let lut = |m: &mut Msg, f: u32, pts: &[(f64, f64)]| {
                        for (x, y) in pts {
                            let mut pt = Msg::default();
                            if *x != 0.0 {
                                pt.set_f32(1, *x as f32);
                            }
                            if *y != 0.0 {
                                pt.set_f32(2, *y as f32);
                            }
                            m.push(f, Val::Msg(pt));
                        }
                    };
                    // CarControlInputs {2 brake LUT, 100 use_greatest_value}:
                    // greatest, so the empty gas LUT never wins (the stock
                    // Emira bypass valve: {1 gas LUT, 100 1})
                    let inputs = || {
                        let mut m = Msg::default();
                        lut(&mut m, 2, &o.brake);
                        m.set_varint(100, 1);
                        m
                    };
                    if !o.rpm.is_empty() {
                        // CarEngineRpm {1 lut}
                        let mut m = Msg::default();
                        lut(&mut m, 1, &o.rpm);
                        spec.push(5, Val::Msg(m));
                    } else if o.speed.is_empty() {
                        spec.push(4, Val::Msg(inputs()));
                    } else {
                        // CarSpeedKmh {1 lut}
                        let mut sp = Msg::default();
                        lut(&mut sp, 1, &o.speed);
                        if o.brake.is_empty() {
                            spec.push(2, Val::Msg(sp));
                        } else {
                            // Advanced {1 use speed, 2 CarSpeedKmh, 5 use
                            // inputs, 6 CarControlInputs, 20 use_greatest_value}
                            // (the stock AMG GT 63 Aero Wing: speed + g +
                            // brake, greatest); the game takes the max of
                            // the used drives, or the min without f20
                            let mut adv = Msg::default();
                            adv.set_varint(1, 1);
                            adv.push(2, Val::Msg(sp));
                            adv.set_varint(5, 1);
                            adv.push(6, Val::Msg(inputs()));
                            if o.greatest {
                                adv.set_varint(20, 1);
                            }
                            spec.push(20, Val::Msg(adv));
                        }
                    }
                }
                let mut e = Msg::default();
                e.set_str(1, &o.name);
                e.push(2, Val::Msg(g));
                e.push(31, Val::Msg(spec));
                put(an, 118, Val::Msg(e));
            }
            for (slot, (play, paths)) in &slot_paths {
                let pos = an.fields.iter().position(|f| f.num == *slot);
                let i = match pos {
                    Some(i) => {
                        if let Val::Bytes(b) = &an.fields[i].val {
                            if Msg::parse(b).is_err() || b.is_empty() {
                                an.fields[i].val = Val::Msg(Msg::default());
                            }
                        }
                        i
                    }
                    None => {
                        put(an, *slot, Val::Msg(Msg::default()));
                        an.fields.iter().position(|f| f.num == *slot).unwrap()
                    }
                };
                let s = an.open(i)?;
                s.remove(1);
                let mut refs = Vec::new();
                for pth in paths {
                    let mut r = Msg::default();
                    r.set_str(1, pth);
                    r.set_f32(2, 1.0);
                    refs.push(crate::io::pb::Field { num: 1, val: Val::Msg(r) });
                }
                // f1 refs first, then the slot's own params
                let rest = std::mem::take(&mut s.fields);
                s.fields = refs;
                s.fields.extend(rest);
                if s.f32(2).is_none() {
                    s.set_f32(2, 1.0);
                }
                s.remove(13);
                if *play != 0 {
                    s.set_varint(13, *play);
                }
                // legacy mirror (2..19 = 102..119; 18 is the optional list)
                let legacy = slot - 100;
                if (2..=19).contains(&legacy) {
                    let mut l = Msg::default();
                    for pth in paths {
                        l.push(1, Val::Bytes(pth.as_bytes().to_vec()));
                    }
                    if let Some(j) = an.fields.iter().position(|f| f.num == legacy) {
                        an.fields[j].val = Val::Msg(l);
                    } else {
                        put(an, legacy, Val::Msg(l));
                    }
                }
            }
        }
        // dash needles: our analogic system, or none at all
        let old = a.str(103);
        if p.needles.is_empty() {
            a.remove(103);
            if let Some(o) = &old {
                files.remove(o);
            }
            notes.push("needles: none convertible - analogic system removed (no donor turbo gauge)".into());
        } else {
            let path = old.clone().unwrap_or_else(|| format!("{base}\\instruments\\{id}.caranalogicsystem"));
            files.put(&path, analogic_bytes(&p.needles));
            if old.is_none() {
                a.set_str(103, &path);
            }
            notes.push(format!("needles: {}", p.needles.iter().map(|n| format!("{} ({})", n.what, n.bone)).collect::<Vec<_>>().join(", ")));
        }
    }
    files.put(&ap, actor.encode());
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suspension_clips_drive_the_corner_slots() {
        assert_eq!(slots_for("car_susp_lf"), Some((vec![109], 0)));
        assert_eq!(slots_for("car_susp_rr"), Some((vec![112], 0)));
        // the bare name is not a car animation
        assert_eq!(slots_for("susp_lf"), None);
    }

    #[test]
    fn suspension_clip_is_centred_on_its_rest_pose() {
        // apex_indycar: the model rests at frame 0 (full droop), 3 frames up
        let mut h = Hub { corner: 0, delta: vec![[0.0, 0.0, 0.0], [0.0, 0.01, 0.0], [0.0, 0.02, 0.0]] };
        let rot = |a: f64| -> M4 { let (s, c) = a.sin_cos(); [1., 0., 0., 0., 0., c, s, 0., 0., -s, c, 0., 0.3, 0.5, 1.2, 1.] };
        let mut keyed = vec![("ARM".to_string(), vec![rot(0.0), rot(0.1), rot(0.2)])];
        assert_eq!(centre_on_rest(&mut h, &mut keyed), 5);
        let ys: Vec<f64> = h.delta.iter().map(|d| d[1]).collect();
        assert_eq!(ys, vec![-0.02, -0.01, 0.0, 0.01, 0.02]);
        // the arm turns the other way below rest, about the same pivot
        let k = &keyed[0].1;
        assert!((k[0][6] - (-0.2f64).sin()).abs() < 1e-9 && (k[0][12] - 0.3).abs() < 1e-9 && (k[0][13] - 0.5).abs() < 1e-9);
        assert_eq!(k[2], rot(0.0));
    }

    #[test]
    fn wing_follows_its_speed_controller() {
        // ks_mclaren_p1's rear wing: ANGLE 60 x speed LUT, clamped 0..60,
        // animation over 0..60 degrees
        let mut d = BTreeMap::new();
        d.insert("wing_animations.ini".to_string(), "[ANIMATION_0]\nWING=2\nFILE=car_rear_wing.ksanim\nMIN=0\nMAX=60\nSPEED=4\n[ANIMATION_1]\nWING=4\nFILE=car_flap.ksanim\nMIN=0\nMAX=10\n".to_string());
        d.insert("aero.ini".to_string(), "[WING_2]\nANGLE=60\n[WING_4]\nANGLE=1\n[DYNAMIC_CONTROLLER_0]\nWING=2\nCOMBINATOR=MULT\nINPUT=SPEED_KMH\nLUT=speedr.lut\nUP_LIMIT=60\nDOWN_LIMIT=0\n".to_string());
        d.insert("speedr.lut".to_string(), "0|0\n15|0\n16|0.5\n40|0.5\n41|1\n257|1\n280|0.75\n".to_string());
        let mut notes = Vec::new();
        let w = wing_animations(&d, &mut notes);
        let r = &w["car_rear_wing"];
        assert_eq!(at(&r.speed, 0.0), 0.0);
        assert!((at(&r.speed, 30.0) - 0.5).abs() < 1e-9);
        assert!((at(&r.speed, 100.0) - 1.0).abs() < 1e-9);
        assert!((at(&r.speed, 280.0) - 0.75).abs() < 1e-9);
        assert_eq!(r.rate, 4.0);
        assert!(r.brake.is_empty());
        // no speed controller: not driven, said so
        assert!(!w.contains_key("car_flap"));
        assert!(notes.iter().any(|n| n.contains("car_flap")));
        // ks_ferrari_sf70h: DRS flap (wing 7 at 15 deg, EFFECT 0 = flat when
        // open), animation 0..16 deg inverted
        let mut d = BTreeMap::new();
        d.insert("wing_animations.ini".to_string(), "[ANIMATION_0]\nWING=7\nFILE=car_wing.ksanim\nMIN=0\nMAX=16\nINVERTED=1\nSPEED=8\n".to_string());
        d.insert("aero.ini".to_string(), "[WING_7]\nANGLE=15\n".to_string());
        d.insert("drs.ini".to_string(), "[WING_7]\nEFFECT=0.0\n".to_string());
        let w = wing_animations(&d, &mut notes);
        let (closed, open) = w["car_wing"].drs.unwrap();
        assert!((closed - 1.0 / 16.0).abs() < 1e-9 && open == 1.0, "{closed} {open}");
        assert_eq!(w["car_wing"].rate, 8.0);
    }

    #[test]
    fn setup_wing_follows_the_setup_clicks() {
        // ks_lamborghini_aventador_sv: REAR (WING_2) 20 deg, setup.ini
        // [WING_2] 0..30 step 10, no controller or DRS; car_rear_wing over
        // 0..80 deg, car_front_wing over 0..8 (clamped beyond)
        let mut d = BTreeMap::new();
        d.insert("wing_animations.ini".to_string(), "[ANIMATION_0]\nWING=2\nFILE=car_rear_wing.ksanim\nMIN=0\nMAX=80\n[ANIMATION_1]\nWING=3\nFILE=car_rear_wing_lower.ksanim\nMIN=0\nMAX=80\n\
            [ANIMATION_2]\nWING=2\nFILE=car_front_wing.ksanim\nMIN=0\nMAX=8\n".to_string());
        d.insert("aero.ini".to_string(), "[WING_1]\nNAME=FRONT\nPOSITION=0,-0.34,2.300\nANGLE=0\n[WING_2]\nNAME=REAR\nPOSITION=0,0.36,-1.600\nANGLE=20\n\
            [WING_3]\nNAME=DIFFUSER\nPOSITION=0,-0.34, -0.050\nANGLE=0\n".to_string());
        d.insert("setup.ini".to_string(), "[WING_2]\nSHOW_CLICKS=2\nTAB=AERO\nNAME=Rear wing\nMIN=0\nMAX=30\nSTEP=10\n".to_string());
        let mut notes = Vec::new();
        let w = wing_animations(&d, &mut notes);
        let (front, stops) = w["car_rear_wing"].setup.clone().unwrap();
        assert!(!front);
        assert_eq!(stops, vec![0.0, 0.125, 0.25, 0.375]);
        assert_eq!(w["car_front_wing"].setup.clone().unwrap().1, vec![0.0, 1.0, 1.0, 1.0]);
        assert!(w["car_rear_wing"].speed.is_empty() && w["car_rear_wing"].drs.is_none());
        // the fixed diffuser has no drive
        assert!(!w.contains_key("car_rear_wing_lower"));
        // ks_porsche_919_hybrid_2015: setup-adjustable REAR with a speed
        // controller keeps the speed drive
        let mut d = BTreeMap::new();
        d.insert("wing_animations.ini".to_string(), "[ANIMATION_0]\nWING=2\nFILE=wing_1.ksanim\nMIN=1\nMAX=3\n".to_string());
        d.insert("aero.ini".to_string(), "[WING_2]\nNAME=REAR\nPOSITION=0,0.5,-2\nANGLE=8\n[DYNAMIC_CONTROLLER_0]\nWING=2\nCOMBINATOR=ADD\nINPUT=SPEED_KMH\nLUT=(|0=0|300=-6|)\n".to_string());
        d.insert("setup.ini".to_string(), "[WING_2]\nMIN=1\nMAX=10\nSTEP=1\n".to_string());
        let w = wing_animations(&d, &mut notes);
        assert!(w["wing_1"].setup.is_none() && !w["wing_1"].speed.is_empty());
    }

    #[test]
    fn braking_wings_become_airbrakes() {
        let mut notes = Vec::new();
        // ferrari_laferrari rear wing: speed ADD + brake ADD, both 0..80 deg,
        // animation over 0..80: the brake lifts it -> the greater of a speed
        // LUT (the wing at rest) and a brake LUT, full brake = fully up
        let mut d = BTreeMap::new();
        d.insert("wing_animations.ini".to_string(), "[ANIMATION_0]\nWING=2\nFILE=car_rear_wing.ksanim\nMIN=0\nMAX=80\n".to_string());
        d.insert("aero.ini".to_string(), "[WING_2]\nNAME=REAR\nANGLE=0\n[DYNAMIC_CONTROLLER_1]\nWING=2\nCOMBINATOR=ADD\nINPUT=SPEED_KMH\nLUT=wing_controller_speed.lut\nFILTER=0.99\nUP_LIMIT=80\nDOWN_LIMIT=0\n\
            [DYNAMIC_CONTROLLER_3]\nWING=2\nCOMBINATOR=ADD\nINPUT=BRAKE\nLUT=wing_controller_brake.lut\nFILTER=0.99\nUP_LIMIT=80\nDOWN_LIMIT=0\n".to_string());
        d.insert("wing_controller_speed.lut".to_string(), "0|0\n10|0\n70|0\n100|25\n120|25\n150|40\n190|40\n230|40\n280|30\n300|10\n".to_string());
        d.insert("wing_controller_brake.lut".to_string(), "0|0\n0.30|20\n0.5|40\n0.65|80\n1|80\n".to_string());
        let w = &wing_animations(&d, &mut notes)["car_rear_wing"];
        assert!(w.greatest);
        assert!((at(&w.speed, 150.0) - 0.5).abs() < 1e-9 && at(&w.speed, 50.0) == 0.0);
        assert_eq!(at(&w.brake, 0.0), 0.0);
        assert_eq!(at(&w.brake, 1.0), 1.0);
        // ks_pagani_huayra_bc rear flap: brake ADD (0..70 deg) x a speed
        // gate (0 below 58 km/h, 1 above 61), animation 0..90: the smaller
        // of the gate at full brake and a brake LUT
        let mut d = BTreeMap::new();
        d.insert("wing_animations.ini".to_string(), "[ANIMATION_2]\nWING=3\nFILE=car_WING_LR.ksanim\nMIN=0\nMAX=90\n".to_string());
        d.insert("aero.ini".to_string(), "[WING_3]\nNAME=REARL\nANGLE=0\n[DYNAMIC_CONTROLLER_2]\nWING=3\nCOMBINATOR=ADD\nINPUT=BRAKE\nLUT=wing_controller_Rbrake.lut\nUP_LIMIT=70\nDOWN_LIMIT=0\n\
            [DYNAMIC_CONTROLLER_6]\nWING=3\nCOMBINATOR=MULT\nINPUT=SPEED_KMH\nLUT=wing_controller_Rfinalspeed.lut\nUP_LIMIT=70\nDOWN_LIMIT=0\n".to_string());
        d.insert("wing_controller_rbrake.lut".to_string(), "0|0\n0.40|25\n0.6|35\n0.80|70\n1|70\n".to_string());
        d.insert("wing_controller_rfinalspeed.lut".to_string(), "0|0\n58|0\n61|1\n".to_string());
        let w = &wing_animations(&d, &mut notes)["car_wing_lr"];
        assert!(!w.greatest);
        assert_eq!(at(&w.speed, 40.0), 0.0);
        assert!((at(&w.speed, 100.0) - 70.0 / 90.0).abs() < 1e-9);
        assert_eq!(at(&w.brake, 0.0), 0.0);
        assert!((at(&w.brake, 1.0) - 0.78).abs() < 0.006 && (at(&w.brake, 0.4) - 25.0 / 90.0).abs() < 0.006);
        // ks_mclaren_p1 REAR_ROT: 60 x speed LUT, + 0..5 deg on the brake,
        // capped at 40: neither max nor min of two LUTs follows the 5 deg
        // add without tilting the wing off the brake -> speed only, noted
        let mut d = BTreeMap::new();
        d.insert("wing_animations.ini".to_string(), "[ANIMATION_1]\nWING=3\nFILE=car_rear_wing2.ksanim\nMIN=0\nMAX=60\nSPEED=1\n".to_string());
        d.insert("aero.ini".to_string(), "[WING_3]\nNAME=REAR_ROT\nANGLE=60\n[DYNAMIC_CONTROLLER_1]\nWING=3\nCOMBINATOR=MULT\nINPUT=SPEED_KMH\nLUT=wing_controller_speedR2.lut\nUP_LIMIT=60\nDOWN_LIMIT=0\n\
            [DYNAMIC_CONTROLLER_4]\nWING=3\nCOMBINATOR=ADD\nINPUT=BRAKE\nLUT=wing_controller_brake.lut\nUP_LIMIT=40\nDOWN_LIMIT=0\n".to_string());
        d.insert("wing_controller_speedr2.lut".to_string(), "0|0\n25|0\n26|0.25\n50|0.25\n51|0.5\n257|0.5\n280|0.4\n300|0.3\n320|0.2\n350|0.2\n".to_string());
        d.insert("wing_controller_brake.lut".to_string(), "0|0\n0.30|1\n0.5|3\n0.65|5\n1|5\n".to_string());
        let mut notes = Vec::new();
        let w = &wing_animations(&d, &mut notes)["car_rear_wing2"];
        assert!(w.brake.is_empty() && (at(&w.speed, 100.0) - 0.5).abs() < 1e-9);
        assert!(notes.iter().any(|n| n.contains("car_rear_wing2") && n.contains("brake controller left out")), "{notes:?}");
        // nohesi_mazda_rx7_fc_vlct brake duct: only the brake moves it
        let mut d = BTreeMap::new();
        d.insert("wing_animations.ini".to_string(), "[ANIMATION_1]\nWING=3\nFILE=car_brake_duct.ksanim\nMIN=0\nMAX=10\n".to_string());
        d.insert("aero.ini".to_string(), "[WING_3]\nANGLE=0\n[DYNAMIC_CONTROLLER_2]\nWING=3\nCOMBINATOR=ADD\nINPUT=BRAKE\nLUT=(|0=0|1=10|)\nUP_LIMIT=10\nDOWN_LIMIT=0\n".to_string());
        let w = &wing_animations(&d, &mut notes)["car_brake_duct"];
        assert!(w.speed.is_empty() && w.drs.is_none() && w.setup.is_none());
        assert!((at(&w.brake, 0.5) - 0.5).abs() < 1e-9 && at(&w.brake, 1.0) == 1.0);
    }

    #[test]
    fn csp_gauge_clips_follow_speed_and_rpm() {
        // nohesi_bmw_f90_m5cs_vlct extension/ext_config.ini
        let sec = |kv: &[(&str, &str)]| crate::car::fx::CspSection { name: "ANIMATION_0".into(), keys: kv.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() };
        let secs = vec![
            sec(&[("INPUT", "SPEED"), ("INPUT_LUT", "(| 0=0| 3500=5.5 |)"), ("FILE", "speed.ksanim"), ("TIME", "0.1"), ("INPUT_AS_PROGRESS", "1")]),
            sec(&[("INPUT", "RPM"), ("INPUT_LUT", "(| 0=0| 15000=0.8 |)"), ("FILE", "rpm.ksanim"), ("TIME", "0.5"), ("INPUT_AS_PROGRESS", "1")]),
            sec(&[("INPUT", "FUEL"), ("INPUT_LUT", "(| 0=0| 750=3 |)"), ("FILE", "fuel_anim.ksanim"), ("TIME", "0.5"), ("INPUT_AS_PROGRESS", "1")]),
            sec(&[("INPUT", "EXTRA_A"), ("FILE", "car_hood.ksanim"), ("INPUT_AS_PROGRESS", "0")]),
        ];
        let mut notes = Vec::new();
        let g = csp_gauges(&secs, &mut notes);
        let s = &g["speed"];
        // progress 5.5 / 3500 per km/h: the clip's end at 636 km/h
        assert!(s.rpm.is_empty() && (at(&s.speed, 318.18) - 0.5).abs() < 1e-3 && at(&s.speed, 1000.0) == 1.0);
        assert!((s.speed[1].0 - 3500.0 / 5.5).abs() < 1e-6 && s.speed[1].1 == 1.0);
        assert_eq!(s.rate, 8.0);
        let r = &g["rpm"];
        assert!(r.speed.is_empty() && (at(&r.rpm, 7500.0) - 0.4).abs() < 1e-9 && r.rate == 2.0);
        assert!(!g.contains_key("fuel_anim") && !g.contains_key("car_hood"));
        assert!(notes.iter().any(|n| n.contains("fuel_anim")));
    }

    #[test]
    fn pedal_clips_in_wing_animations_drive_the_pedals() {
        let mut d = BTreeMap::new();
        d.insert("wing_animations.ini".to_string(), "[ANIMATION_1]\nWING=1\nFILE=throttle.ksanim\nMIN=0\nMAX=100\n[ANIMATION_4]\nWING=1\nFILE=handbrake.ksanim\nMIN=0\nMAX=100\n".to_string());
        let p = wing_pedals(&d);
        assert_eq!(p["throttle"], (vec![113], 1));
        assert_eq!(p["handbrake"], (vec![120], 1));
        let mut notes = Vec::new();
        assert!(wing_animations(&d, &mut notes).is_empty() && notes.is_empty());
    }

    #[test]
    fn path_prefix_by_segments_any_bytes() {
        assert!(seg_prefix("CAR/Pedal_Gas/mesh", "car/pedal_gas"));
        assert!(!seg_prefix("CAR/Pedal_Gas2", "CAR/Pedal_Gas"));
        assert!(!seg_prefix("CAR/p\u{ffbf}dal", "CAR/p\u{ff}"));
        assert!(seg_prefix("CAR/p\u{ffbf}dal/x", "CAR/p\u{ffbf}dal"));
    }

    #[test]
    fn only_the_exact_wheel_names_are_wheel_nodes() {
        assert!(wheel_node("HUB_LF") && wheel_node("susp_rr") && wheel_node("WHEEL_LR"));
        assert!(!wheel_node("SUSP_ARM_LF") && !wheel_node("HUB_LF_2") && !wheel_node("Wheel_Hub_LF"));
    }
}
