//! The actor's audio slots (`<id>.actor` f103.f9, AudioEventData: f1 event path, f2 slot type,
//! f5 transform, f6 bank) pointed at the converted events. Slots of roles that were not built
//! keep the donor's (the game's shared events: brakes, wheels, wind, the factory backfire ...).
//!
//! Emitter positions (f5 position, EVO car space: origin on the ground halfway between the axles,
//! +Z forward): AC1 places a car's sounds by its `sounds.ini` `[ENGINE] POSITION` (AC Audio
//! Pipeline 1.9, "Sound emitters position", Kunos' SDK): `front` = the front axle, `rear` = 0.5 m
//! ahead of the rear axle ("to cover reasonably both cases of mid-engine and rear-engine
//! vehicles"), absent = the CoG. engine_int / engine_ext, gear, limiter, transmission and turbo
//! play from that point, backfire_int / _ext from 0.5 m behind the rear axle, horn / bodywork /
//! wind from the CoG. The donor leaves every slot at the origin (as 71 of 77 stock actors do; the
//! rear-engined 911s / 935 / 205 T16 put the engines at (0, 0.4, -1.25) and the backfire at
//! (0, 0, -1.6), the NSX at (0, 0.8, -1.0) / (0, 0.5, -2.1)), so a mid- or rear-engined
//! conversion sounded from the middle of the wheelbase. `place` moves the engine-point slots
//! (engine, turbo, gearbox, transmission), the backfire and the horn to AC1's points; the game's
//! shared wheel / wind / bodywork / brake / hub slots stay where the donor has them. Heights (OURS:
//! the SDK figure is a plan view): the axle's wheel-centre height, the CoG's for the CoG.

use anyhow::{anyhow, Result};

use super::map::Role;
use crate::car::frame::Frame;
use crate::files::Files;
use crate::io::pb::{Msg, Val};

/// The car's own bank, as the actor names it.
pub fn bank_path(id: &str) -> String {
    format!("content\\cars\\{id}\\sfx\\master_bank.bank")
}

pub fn apply(files: &mut Files, id: &str, events: &[(Role, String)]) -> Result<Vec<String>> {
    let ap = format!("content\\cars\\{id}\\{id}.actor");
    let b = files.get(&ap).cloned().ok_or_else(|| anyhow!("no {ap}"))?;
    let mut a = Msg::parse(&b)?;
    let car = a.msg_mut(103)?;
    let bank = bank_path(id);
    let mut done = Vec::new();
    for i in car.idx(9) {
        let s = car.open(i)?;
        let ty = s.varint(2).unwrap_or(0);
        if let Some((r, path)) = events.iter().find(|(r, _)| r.slot() == ty) {
            s.set_str(1, path);
            s.set_str(6, &bank);
            done.push(*r);
        }
    }
    let mut notes = Vec::new();
    for (r, path) in events {
        if !done.contains(r) {
            // the donor has no slot of this type: add one at the car's origin
            let mut m = Msg::default();
            m.set_str(1, path);
            if r.slot() != 0 {
                m.set_varint(2, r.slot());
            }
            let mut tr = Msg::default();
            let mut sc = Msg::default();
            for f in 1..=3 {
                sc.set_f32(f, 1.0);
            }
            tr.push(1, Val::Msg(Msg::default()));
            tr.push(2, Val::Msg(Msg::default()));
            tr.push(3, Val::Msg(sc));
            m.push(5, Val::Msg(tr));
            m.set_str(6, &bank);
            car.push(9, Val::Msg(m));
            notes.push(format!("sound: actor had no {} slot - added", r.name()));
        }
    }
    files.put(&ap, a.encode());
    notes.push(format!("sound: actor slots -> {} ({})", bank, events.iter().map(|e| e.0.name()).collect::<Vec<_>>().join(", ")));
    Ok(notes)
}

/// AC1's emitter points of a car, in EVO car space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emitters {
    /// engine_int / engine_ext and the sounds AC1 plays with them (gear, limiter, transmission, turbo)
    pub engine: [f32; 3],
    /// backfire_int / backfire_ext: 0.5 m behind the rear axle
    pub backfire: [f32; 3],
    /// horn (and AC1's bodywork / wind)
    pub cog: [f32; 3],
}

/// AC1's engine emitter by `sounds.ini [ENGINE] POSITION`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnginePos {
    Front,
    Rear,
    Cog,
}

/// `[ENGINE] POSITION` as AC1 names it: `front` / `rear`; absent = the CoG (the SDK's "optional:
/// if not present, the engine emitter is on the CoG"). Anything else (one installed car of 399 says
/// `middle`) is not one of AC1's two values: the CoG too (noted).
pub fn engine_pos(v: Option<&str>) -> (EnginePos, Option<String>) {
    match v.map(|s| s.trim().to_ascii_lowercase()) {
        None => (EnginePos::Cog, None),
        Some(s) if s == "front" => (EnginePos::Front, None),
        Some(s) if s == "rear" => (EnginePos::Rear, None),
        Some(s) if s.is_empty() => (EnginePos::Cog, None),
        Some(s) => (EnginePos::Cog, Some(format!("sound: sounds.ini [ENGINE] POSITION={s} is neither front nor rear - engine sound at the CoG"))),
    }
}

/// AC1's points from the axle centres and the CoG (EVO car space; x is put on the centre line).
pub fn emitters(pos: EnginePos, front: [f64; 3], rear: [f64; 3], cog: [f64; 3]) -> Emitters {
    let p = |y: f64, z: f64| [0.0f32, y as f32, z as f32];
    let c = p(cog[1], cog[2]);
    Emitters {
        engine: match pos {
            EnginePos::Front => p(front[1], front[2]),
            EnginePos::Rear => p(rear[1], rear[2] + 0.5),
            EnginePos::Cog => c,
        },
        backfire: p(rear[1], rear[2] - 0.5),
        cog: c,
    }
}

/// The car's emitters from its sounds.ini and the frame's AC1 physics points (the wheel centres
/// where suspensions.ini gives none). None without wheel positions.
pub fn car_emitters(sounds_ini: &crate::ac1::ini::Ini, f: &Frame) -> Option<(Emitters, EnginePos, Option<String>)> {
    let src = if f.physics_wheels.len() == 4 { &f.physics_wheels } else { &f.wheel_centres };
    let axle = |a: &str, b: &str| -> Option<[f64; 3]> {
        let (l, r) = (src.get(a)?, src.get(b)?);
        Some([0.5 * (l[0] + r[0]), 0.5 * (l[1] + r[1]), 0.5 * (l[2] + r[2])])
    };
    let (front, rear) = (axle("LF", "RF")?, axle("LR", "RR")?);
    let (pos, note) = engine_pos(sounds_ini.get("ENGINE", "POSITION"));
    Some((emitters(pos, front, rear, f.cog), pos, note))
}

/// The point a slot type plays from (None: the slot stays where it is).
fn slot_point(ty: u64, e: &Emitters) -> Option<[f32; 3]> {
    match ty {
        0 | 1 | 8 | 12 | 13 => Some(e.engine),
        9 => Some(e.backfire),
        14 => Some(e.cog),
        _ => None,
    }
}

/// Move the actor's audio slots to AC1's emitter points (rotation and scale kept).
pub fn place(files: &mut Files, id: &str, e: &Emitters) -> Result<usize> {
    let ap = format!("content\\cars\\{id}\\{id}.actor");
    let b = files.get(&ap).cloned().ok_or_else(|| anyhow!("no {ap}"))?;
    let mut a = Msg::parse(&b)?;
    let car = a.msg_mut(103)?;
    let mut n = 0;
    for i in car.idx(9) {
        let s = car.open(i)?;
        let Some(p) = slot_point(s.varint(2).unwrap_or(0), e) else { continue };
        let tr = s.msg_mut(5)?;
        tr.set(1, Val::Msg(crate::car::fx::vec_msg(&p)));
        if tr.get(3).is_none() {
            tr.set(3, Val::Msg(crate::car::fx::vec_msg(&[1.0, 1.0, 1.0])));
        }
        n += 1;
    }
    files.put(&ap, a.encode());
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_position_values() {
        assert_eq!(engine_pos(Some("front")).0, EnginePos::Front);
        assert_eq!(engine_pos(Some(" Rear ")).0, EnginePos::Rear);
        assert_eq!(engine_pos(None), (EnginePos::Cog, None));
        let (p, n) = engine_pos(Some("middle"));
        assert_eq!(p, EnginePos::Cog);
        assert!(n.unwrap().contains("middle"));
    }

    #[test]
    fn ac1_emitter_points() {
        // a 2.6 m wheelbase: axles at +-1.3, wheel centres 0.3 m up, CoG 0.45 m up, 0.2 m behind the middle
        let (f, r, c) = ([0.0, 0.3, 1.3], [0.0, 0.32, -1.3], [0.0, 0.45, -0.2]);
        let front = emitters(EnginePos::Front, f, r, c);
        assert_eq!(front.engine, [0.0, 0.3, 1.3]);
        let rear = emitters(EnginePos::Rear, f, r, c);
        assert!((rear.engine[2] - -0.8).abs() < 1e-6 && (rear.engine[1] - 0.32).abs() < 1e-6, "{:?}", rear.engine);
        assert!((rear.backfire[2] - -1.8).abs() < 1e-6, "{:?}", rear.backfire);
        let cog = emitters(EnginePos::Cog, f, r, c);
        assert_eq!(cog.engine, cog.cog);
        assert!((cog.cog[1] - 0.45).abs() < 1e-6 && (cog.cog[2] - -0.2).abs() < 1e-6);
    }

    #[test]
    fn place_moves_engine_backfire_horn_only() {
        let mut car = Msg::default();
        for (ty, ev) in [(1u64, "event:/evo_cars/x/engine_ext"), (2, "event:/wheel/wheel_int"), (9, "event:/parts/backfires/b"), (13, "event:/parts/transmissions/t"), (14, "event:/x/horn")] {
            let mut m = Msg::default();
            m.set_str(1, ev);
            m.set_varint(2, ty);
            m.push(5, Val::Msg(crate::car::fx::transform([0.0; 3], [0.0; 3])));
            car.push(9, Val::Msg(m));
        }
        let mut a = Msg::default();
        a.push(103, Val::Msg(car));
        let mut files = Files::default();
        files.put("content\\cars\\x\\x.actor", a.encode());
        let e = Emitters { engine: [0.0, 0.3, -0.8], backfire: [0.0, 0.3, -1.8], cog: [0.0, 0.45, 0.0] };
        assert_eq!(place(&mut files, "x", &e).unwrap(), 4);
        let a = Msg::parse(files.get("content\\cars\\x\\x.actor").unwrap()).unwrap();
        let got: Vec<(u64, [f32; 3])> = a.sub(103).unwrap().subs(9).iter().map(|s| {
            let (p, _) = crate::car::fx::transform_of(&s.sub(5).unwrap());
            (s.varint(2).unwrap_or(0), p)
        }).collect();
        assert_eq!(got, vec![(1, e.engine), (2, [0.0; 3]), (9, e.backfire), (13, e.engine), (14, e.cog)]);
    }
}
