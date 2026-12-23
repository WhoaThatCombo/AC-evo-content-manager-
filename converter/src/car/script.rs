//! CSP car physics scripts (`script.lua` in the car's data) -> plain AC1 data.
//!
//! CSP runs a car's Lua every physics step; EVO runs no car code. What such a
//! script does to the car is still a function of a few things both games know
//! (speed, throttle, ride height, a button), so the script is run here, in a
//! sandbox (`script_host.lua`), over a grid of them, and what it pushes with is
//! written back as AC1 data the physics stages already carry over:
//!
//! - a push along the car (`ac.addForce`: a jet) -> a wing with NEGATIVE drag,
//!   its angle = throttle table x speed table. The game's drag is
//!   0.5 rho v^2 area cd(angle), with no floor at 0 (20261209 FUN_14266acf0),
//!   so an angle that falls as 1/v^2 is a force that does not depend on speed.
//!   The controller's FILTER is the turbine's spool-up.
//! - a push down (ground suction) -> a fan (the game's: lift that goes with
//!   the fan's speed, none in reverse), its angle a speed table, with a
//!   ground-height table where the script reads the ride height.
//! - a push on a button (afterburner) -> the DRS: a wing with the extra push
//!   and one that takes it away again, which the DRS flattens (EFFECT 0).
//! - `ac.overrideTurboBoost` -> [TURBO_0].
//!
//! The sandbox has no files, no processes, no network and no loading of code
//! but the car's own data files, and stops at a limit of work and of memory.
//! A script is measured, never copied: none of its text reaches the package.

use anyhow::{anyhow, bail, Result};
use mlua::{Function, HookTriggers, Lua, LuaOptions, StdLib, Table, Value, VmState};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::ac1::ini::Ini;

const DT: f64 = 1.0 / 333.0;
/// Air at 20 C, as both games have it (1.2922 - 0.0041 T).
const RHO: f64 = 1.2102;
/// Speeds measured (km/h) and throttles.
const SPEEDS: [f64; 6] = [0.0, 80.0, 150.0, 300.0, 500.0, 750.0];
/// The column of SPEEDS the shapes over throttle are read at (150 km/h).
const MID: usize = 2;
const GAS: [f64; 6] = [0.0, 0.1, 0.25, 0.5, 0.75, 1.0];
const HEIGHTS: [f64; 13] = [0.0, 0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.35, 0.4, 0.45, 0.5, 0.6, 0.8];
/// Speeds the steering is measured at (km/h).
const STEER_AT: [f64; 6] = [15.0, 40.0, 80.0, 150.0, 250.0, 400.0];
/// Seconds a setting is held before it is read (a turbine spools in 2 .. 3).
const HOLD: f64 = 5.0;
/// Below this speed (m/s) a wing cannot hold the push (it goes with v^2).
pub const LOW: f64 = 4.0;
/// Forces smaller than this (N) are not worth a wing.
const SMALL: f64 = 100.0;
/// Limits of one car's script.
/// (the work is counted, not timed: on a busy or a slow PC a minute was not
/// enough, and the car went over without its script. The clock is for a
/// script that hangs in one long call.)
const TIME: Duration = Duration::from_secs(900);
/// Lua instructions, all of a car's runs together, by the thousand (the
/// T-180s, the longest known, take 1.4 million).
const WORK: u64 = 14_000_000;
const EVERY: u32 = 20_000;
const MEMORY: usize = 128 << 20;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Push {
    /// force on the car (N): x left / right, y up, z ahead
    pub f: [f64; 3],
    /// its moment about the CoG
    pub m: [f64; 3],
    /// wheel torques lf rf lr rr (N m)
    pub wheel: [f64; 4],
    pub boost: Option<f64>,
    pub engine: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Measured {
    /// [gas][speed]
    pub grid: Vec<Vec<Push>>,
    /// full throttle at 300 km/h, over HEIGHTS
    pub heights: Vec<Push>,
    /// full throttle with the button that pushes most, over SPEEDS
    pub burner: Option<(String, Vec<Push>)>,
    /// seconds to 63 % of the push after idle -> full throttle
    pub spool: f64,
    /// (km/h, front, rear) wheel angles at full lock (rad, + into the turn)
    pub steer: Vec<(f64, f64, f64)>,
    pub unknown: Vec<String>,
    pub sets_wings: bool,
}

/// The masses `corner` drives with.
struct Chassis {
    mass: f64,
    front: f64,
    wheelbase: f64,
    yaw_inertia: f64,
}

/// A wheel on a swivel two script-driven rods turn (CSP's COSMIC): the
/// script gives two controller inputs, the rods' lengths follow, the angle
/// is the one that fits both.
#[derive(Clone, Debug)]
struct Swivel {
    input: [i64; 2],
    /// rod n: its table (input -> length change, m), body end and wheel end (x, z)
    lut: [Vec<(f64, f64)>; 2],
    ends: [[[f64; 2]; 2]; 2],
}

impl Swivel {
    fn read(data: &BTreeMap<String, String>, susp: &Ini, setup: &Ini, sec: &str, corner: &str) -> Option<Swivel> {
        let rod = |n: usize| -> Option<(i64, Vec<(f64, f64)>, [[f64; 2]; 2])> {
            let s = format!("DJ{n}_LENGTH_OFFSET_{corner}");
            let file = setup.get(&s, "EXT_CONTROLLER")?.trim().to_lowercase();
            let c = crate::ac1::ini::parse(data.get(&file)?);
            let input = c.get("CONTROLLER_0", "INPUT")?.trim().to_uppercase().strip_prefix("SCRIPT_")?.parse().ok()?;
            // the setup counts in 0.1 mm
            let lut = crate::ac1::ini::lut(c.get("CONTROLLER_0", "LUT")?).iter().map(|p| (p.0, p.1 * 1e-4)).collect();
            let end = |k: &str| -> Option<[f64; 2]> {
                let p = susp.nums(sec, &format!("DJ{n}_POS_{k}"));
                Some([*p.first()?, *p.get(2)?])
            };
            Some((input, lut, [end("A")?, end("B")?]))
        };
        let (a, b) = (rod(0)?, rod(1)?);
        Some(Swivel { input: [a.0, b.0], lut: [a.1, b.1], ends: [a.2, b.2] })
    }

    fn length(&self, n: usize, angle: f64) -> f64 {
        let ([ax, az], [bx, bz]) = (self.ends[n][0], self.ends[n][1]);
        let (s, c) = angle.sin_cos();
        (ax - (bx * c + bz * s)).hypot(az - (bz * c - bx * s))
    }

    fn angle(&self, a: f64, b: f64) -> f64 {
        let want = [a, b].iter().enumerate().map(|(n, &x)| self.length(n, 0.0) + crate::ac1::ini::lut_at(&self.lut[n], x).unwrap_or(0.0)).collect::<Vec<_>>();
        let miss = |t: f64| (0..2).map(|n| (self.length(n, t) - want[n]).powi(2)).sum::<f64>();
        let mut best = (-180..180).map(|d| (d as f64).to_radians()).min_by(|x, y| miss(*x).total_cmp(&miss(*y))).unwrap_or(0.0);
        let mut step = 0.5f64.to_radians();
        while step > 1e-5 {
            for t in [best - step, best + step] {
                if miss(t) < miss(best) {
                    best = t;
                }
            }
            step *= 0.5;
        }
        best
    }
}

/// One running script.
struct Host {
    _lua: Lua,
    host: Table,
    tick: Function,
    radius: Table,
    load: f64,
}

/// The parts of the car the script can read.
struct Source<'a> {
    folder: &'a str,
    data: &'a BTreeMap<String, String>,
    mass: f64,
    offset: f64,
    lock: f64,
    radius: [f64; 4],
    setup: Vec<(String, f64)>,
}

/// What one car's script has used of its limits.
struct Spent {
    work: AtomicU64,
    end: Instant,
}

impl Host {
    fn new(s: &Source, spent: &Arc<Spent>) -> Result<Host> {
        let e = |e: mlua::Error| anyhow!("{}", e.to_string().lines().next().unwrap_or("").trim());
        let lua = Lua::new_with(StdLib::MATH | StdLib::STRING | StdLib::TABLE | StdLib::COROUTINE, LuaOptions::default()).map_err(e)?;
        lua.set_memory_limit(MEMORY).map_err(e)?;
        let spent = spent.clone();
        lua.set_global_hook(HookTriggers::new().every_nth_instruction(EVERY), move |_, _| {
            if spent.work.fetch_add(EVERY as u64 / 1000, Ordering::Relaxed) > WORK || Instant::now() > spent.end {
                return Err(mlua::Error::RuntimeError("the script takes too long".into()));
            }
            Ok(VmState::Continue)
        }).map_err(e)?;
        let g = lua.globals();
        for k in ["dofile", "loadfile", "load", "loadstring", "collectgarbage", "io", "os", "package", "debug"] {
            g.set(k, Value::Nil).map_err(e)?;
        }
        g.get::<Table>("string").and_then(|t| t.set("dump", Value::Nil)).map_err(e)?;
        let host = lua.create_table().map_err(e)?;
        host.set("car", s.folder).map_err(e)?;
        host.set("mass", s.mass).map_err(e)?;
        host.set("offset", s.offset).map_err(e)?;
        host.set("lock", s.lock).map_err(e)?;
        let setup = lua.create_table().map_err(e)?;
        for (k, v) in &s.setup {
            let r = lua.create_table().map_err(e)?;
            r.set("value", *v).map_err(e)?;
            setup.set(k.as_str(), r).map_err(e)?;
        }
        host.set("setup", setup).map_err(e)?;
        let data: BTreeMap<String, String> = s.data.iter().filter(|(k, _)| k.ends_with(".lut") || k.ends_with(".lua")).map(|(k, v)| (k.clone(), v.clone())).collect();
        let luts = data.clone();
        host.set("lut", lua.create_function(move |_, f: String| Ok(luts.get(&f.to_lowercase()).cloned())).map_err(e)?).map_err(e)?;
        lua.load(include_str!("script_host.lua")).set_name("=host").set_mode(mlua::chunk::ChunkMode::Text).call::<()>(host.clone()).map_err(e)?;
        // require: the car's own data files, each run once
        let done = lua.create_table().map_err(e)?;
        let require = lua.create_function(move |lua, name: String| {
            let key = name.trim_start_matches("./").to_lowercase();
            if let Some(v) = done.get::<Option<Value>>(key.as_str())? {
                return Ok(v);
            }
            let Some(src) = data.get(&format!("{key}.lua")).or_else(|| data.get(&key)) else {
                return Err(mlua::Error::RuntimeError(format!("module {name} is not in the car's data")));
            };
            done.set(key.as_str(), true)?;
            let v: Value = lua.load(src.trim_start_matches('\u{feff}')).set_name(format!("={key}.lua")).set_mode(mlua::chunk::ChunkMode::Text).call(())?;
            let v = if v.is_nil() { Value::Boolean(true) } else { v };
            done.set(key.as_str(), v.clone())?;
            Ok(v)
        }).map_err(e)?;
        g.set("require", require).map_err(e)?;
        let main = s.data.get("script.lua").ok_or_else(|| anyhow!("no script.lua"))?;
        lua.load(main.trim_start_matches('\u{feff}')).set_name("=script.lua").set_mode(mlua::chunk::ChunkMode::Text).call::<()>(()).map_err(e)?;
        let radius = lua.create_sequence_from(s.radius).map_err(e)?;
        let tick = host.get("tick").map_err(e)?;
        Ok(Host { _lua: lua, host, tick, radius, load: s.mass * 9.81 / 4.0 })
    }

    fn step(&self, speed: f64, gas: f64, clutch: f64, h: f64) -> mlua::Result<()> {
        self.tick.call((DT, speed / 3.6, gas, clutch, h, self.radius.clone(), self.load, 0.0, 0.0, 0.0, 0.0, 0.0))
    }

    /// The front and rear wheel angles (rad, + into the turn) the script
    /// settles on at a steering input: it steers by the tyres' slip angles,
    /// so a single-track car (saturating tyres) drives under it.
    fn corner(&self, speed: f64, steer: f64, rods: &[Swivel; 2], c: &Chassis) -> Result<[f64; 2]> {
        let v = speed / 3.6;
        let (a, b) = (c.wheelbase * (1.0 - c.front), c.wheelbase * c.front);
        let (mut vy, mut r, mut slip, mut sum, mut n) = (0.0f64, 0.0f64, [0.0f64; 2], [0.0f64; 2], 0.0);
        let steps = (4.0 / DT) as usize;
        for k in 0..steps {
            let run = || -> mlua::Result<[f64; 2]> {
                self.tick.call::<()>((DT, v, 0.3, 1.0, 0.0, self.radius.clone(), self.load, steer, vy, r, slip[0], slip[1]))?;
                let t: Table = self.host.get("inputs")?;
                Ok([rods[0].angle(t.get(rods[0].input[0])?, t.get(rods[0].input[1])?), rods[1].angle(t.get(rods[1].input[0])?, t.get(rods[1].input[1])?)])
            };
            let d = run().map_err(|e| anyhow!("{}", e.to_string().lines().next().unwrap_or("").trim()))?;
            slip = [((vy + r * a) / v).atan() - d[0], ((vy - r * b) / v).atan() - d[1]];
            // friction 1.5, at its peak by about 9 deg
            let f = [0, 1].map(|i| -1.5 * 9.81 * c.mass * [c.front, 1.0 - c.front][i] * (slip[i] / 0.08).tanh());
            vy += ((f[0] + f[1]) / c.mass - r * v) * DT;
            r += (f[0] * a - f[1] * b) / c.yaw_inertia * DT;
            if k >= steps * 3 / 4 {
                (sum[0], sum[1], n) = (sum[0] + d[0], sum[1] + d[1], n + 1.0);
            }
        }
        let out = sum.map(|s| s / n);
        if !out.iter().all(|x| x.is_finite()) {
            bail!("no steady corner at {speed} km/h");
        }
        Ok(out)
    }

    fn read(&self) -> mlua::Result<Push> {
        let v = |k: &str| -> mlua::Result<[f64; 3]> {
            let t: Table = self.host.get(k)?;
            Ok([t.get("x")?, t.get("y")?, t.get("z")?])
        };
        let t: Table = self.host.get("torque")?;
        let b: Table = self.host.get("boost")?;
        Ok(Push {
            f: v("force")?, m: v("moment")?,
            wheel: [t.get(0)?, t.get(1)?, t.get(2)?, t.get(3)?],
            boost: b.get(0)?, engine: self.host.get("engine_torque")?,
        })
    }

    /// Hold a setting and read the mean over the last 0.1 s.
    fn hold(&self, secs: f64, speed: f64, gas: f64, clutch: f64, h: f64) -> Result<Push> {
        let run = || -> mlua::Result<Push> {
            let n = (secs / DT) as usize;
            let last = 33.min(n);
            for _ in 0..n - last {
                self.step(speed, gas, clutch, h)?;
            }
            let mut sum = Push::default();
            for _ in 0..last {
                self.step(speed, gas, clutch, h)?;
                let p = self.read()?;
                for k in 0..3 {
                    sum.f[k] += p.f[k] / last as f64;
                    sum.m[k] += p.m[k] / last as f64;
                }
                for k in 0..4 {
                    sum.wheel[k] += p.wheel[k] / last as f64;
                }
                (sum.boost, sum.engine) = (p.boost, p.engine);
            }
            Ok(sum)
        };
        let p = run().map_err(|e| anyhow!("{}", e.to_string().lines().next().unwrap_or("").trim()))?;
        if p.f.iter().chain(&p.m).chain(&p.wheel).any(|v| !v.is_finite()) {
            bail!("the script's forces are not numbers at {speed} km/h, throttle {gas}");
        }
        Ok(p)
    }

    fn press(&self, button: &str, on: bool) -> mlua::Result<()> {
        self.host.get::<Table>("down")?.set(button, on)
    }
}

/// Run the car's script over the grid. None: the car has none.
pub fn measure(folder: &str, data: &BTreeMap<String, String>, inis: &dyn Fn(&str) -> Ini) -> Result<Option<Measured>> {
    if !data.contains_key("script.lua") {
        return Ok(None);
    }
    let (car, tyres, setup) = (inis("car.ini"), inis("tyres.ini"), inis("setup.ini"));
    let r = |s: &str| tyres.num(s, "RADIUS").filter(|v| *v > 0.1).unwrap_or(0.32);
    let (rf, rr) = (r("FRONT"), r("REAR"));
    let src = Source {
        folder,
        data,
        mass: car.num("BASIC", "TOTALMASS").unwrap_or(1200.0),
        offset: car.nums("BASIC", "GRAPHICS_OFFSET").get(1).copied().unwrap_or(0.0),
        lock: car.num("CONTROLS", "STEER_LOCK").unwrap_or(450.0),
        radius: [rf, rf, rr, rr],
        // an item with a LUT counts its lines: DEFAULT is a line's number (the
        // T-180s' "Steering Range" 3 is `180|2`)
        setup: setup.names().filter_map(|n| {
            let d = setup.num(n, "DEFAULT").or(n.starts_with("CUSTOM_SCRIPT_ITEM").then_some(0.0))?;
            let lines: Vec<f64> = setup.get(n, "LUT").and_then(|f| data.get(&f.trim().to_lowercase()))
                .map(|t| t.lines().filter_map(|l| crate::ac1::ini::num_of(l.split_once('|')?.1)).collect()).unwrap_or_default();
            Some((n.to_string(), lines.get(d.max(0.0) as usize).copied().unwrap_or(d)))
        }).collect(),
    };
    let spent = Arc::new(Spent { work: AtomicU64::new(0), end: Instant::now() + TIME });
    let mut out = Measured::default();
    // a script instance keeps heat, wear and spool: each point gets its own
    let at: Vec<(f64, f64)> = GAS.iter().flat_map(|&g| SPEEDS.iter().map(move |&v| (g, v))).collect();
    let all: Result<Vec<Push>> = at.par_iter().map(|&(g, v)| Host::new(&src, &spent)?.hold(HOLD, v, g, 1.0, 0.0)).collect();
    out.grid = all?.chunks(SPEEDS.len()).map(|c| c.to_vec()).collect();
    let full = out.grid[GAS.len() - 1].clone();
    let h = Host::new(&src, &spent)?;
    h.hold(HOLD, 300.0, 1.0, 1.0, 0.0)?;
    for y in HEIGHTS {
        out.heights.push(h.hold(0.3, 300.0, 1.0, 1.0, y)?);
    }
    // spool-up: idle, then the pedal down
    let h = Host::new(&src, &spent)?;
    let from = h.hold(HOLD, 150.0, 0.0, 1.0, 0.0)?.f[2];
    let to = full[MID].f[2];
    if to - from > SMALL {
        let mut t = 0.0;
        while t < 8.0 {
            t += 0.1;
            if h.hold(0.1, 150.0, 1.0, 1.0, 0.0)?.f[2] - from >= 0.632 * (to - from) {
                break;
            }
        }
        out.spool = t;
    }
    // the button that pushes most
    let mut names: Vec<String> = h.host.get::<Table>("buttons").and_then(|t| t.pairs::<String, bool>().map(|p| Ok(p?.0)).collect()).unwrap_or_default();
    names.sort();
    let mut best: Option<(f64, String)> = None;
    for n in names {
        let h = Host::new(&src, &spent)?;
        h.press(&n, true).ok();
        let d = h.hold(HOLD, 150.0, 1.0, 1.0, 0.0)?.f[2] - to;
        if d > SMALL && best.as_ref().is_none_or(|b| d > b.0) {
            best = Some((d, n));
        }
    }
    if let Some((_, n)) = best {
        let row: Result<Vec<Push>> = SPEEDS.par_iter().map(|&v| {
            let h = Host::new(&src, &spent)?;
            h.press(&n, true).ok();
            h.hold(HOLD, v, 1.0, 1.0, 0.0)
        }).collect();
        out.burner = Some((n, row?));
    }
    let susp = inis("suspensions.ini");
    if let (Some(f), Some(r)) = (Swivel::read(data, &susp, &setup, "FRONT", "LF"), Swivel::read(data, &susp, &setup, "REAR", "LR")) {
        let i = car.nums("BASIC", "INERTIA");
        let w = |k: usize| i.get(k).copied().filter(|v| *v > 0.1).unwrap_or(2.0);
        let c = Chassis {
            mass: src.mass, front: susp.num("BASIC", "CG_LOCATION").unwrap_or(0.5), wheelbase: susp.num("BASIC", "WHEELBASE").unwrap_or(2.7),
            yaw_inertia: src.mass * (w(0).powi(2) + w(2).powi(2)) / 12.0,
        };
        let rods = [f, r];
        let all: Result<Vec<_>> = STEER_AT.par_iter().map(|&v| {
            let d = Host::new(&src, &spent)?.corner(v, 1.0, &rods, &c)?;
            Ok((v, d[0], d[1]))
        }).collect();
        out.steer = all?;
    }
    out.unknown = h.host.get::<Table>("unknown").and_then(|t| t.pairs::<String, bool>().map(|p| Ok(p?.0)).collect()).unwrap_or_default();
    out.unknown.sort();
    out.sets_wings = h.host.get::<Option<bool>>("wing_gain").ok().flatten().unwrap_or(false);
    Ok(Some(out))
}

/// Angle units per m2 of drag / lift area on the wings below: large, so the
/// air's own angle of attack (degrees, added to it) does not count.
const UNIT: f64 = 1000.0;

/// The speed (m/s) of the game's fans these wings are (aero.rs FAN_SPEED):
/// their lift is 0.5 rho FAN^2 x area, whatever the car does.
const FAN: f64 = 100.0;
/// The largest angle (10 000 m2: 100 kN at LOW).
const MOST: f64 = 10_000.0 * UNIT;

/// The coefficient table of a wing whose area is its angle: k = 1 / UNIT
/// (or -1 / UNIT, a push the other way) per degree.
fn line(k: f64) -> String {
    inline(&[(-MOST, -MOST * k), (MOST, MOST * k)])
}

/// `(|x=y|...|)`.
fn inline(l: &[(f64, f64)]) -> String {
    let num = |v: f64| {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    format!("(|{}|)", l.iter().map(|p| format!("{}={}", num(p.0), num(p.1))).collect::<Vec<_>>().join("|"))
}

/// Speed (km/h) -> wing angle that makes the force `f(km/h)` (N) whatever the
/// speed: f / (0.5 rho v^2), held under LOW. Steps of 6 %: the game draws
/// straight lines between points.
fn over_speed(f: &dyn Fn(f64) -> f64) -> Vec<(f64, f64)> {
    let mut out = vec![(0.0, UNIT * f(LOW * 3.6) / (0.5 * RHO * LOW * LOW))];
    let mut v = LOW;
    while v < 240.0 {
        out.push((v * 3.6, UNIT * f(v * 3.6) / (0.5 * RHO * v * v)));
        v *= 1.06;
    }
    out
}

/// The road-wheel angle (deg) at full lock of a car whose script steers: its
/// own is a servo's, up to 180; this leaves a slide room to be caught.
const SCRIPT_LOCK: f64 = 25.0;
/// The most the rears turn against the fronts at full lock (rad), up to 40
/// km/h and from 80 km/h on. The T-180s' own servos go to 10 deg at any speed,
/// but they answer the car's yaw every step; EVO's table does not, and on
/// evoview's pad the Mach 6 spun with 10 deg at 120 km/h and holds 2 - 3 g
/// from 80 to 160 with 4.6.
const REAR_MOST: [f64; 2] = [0.18, 0.08];
/// A driven-by-script car's one forward gear: this many rpm at 800 km/h.
const TOP_RPM: f64 = 10_000.0;

/// Add what a car's script does to its AC1 data (see the module's head).
/// Returns the notes; a script that cannot run leaves the car as it is.
pub fn apply(car: &mut crate::ac1::car::Car) -> Vec<String> {
    let pushes = ["addForce", "addElectricTorque", "overrideTurboBoost", "overrideEngineTorque", "setExtraTorque"];
    if !car.data.iter().any(|(k, v)| k.ends_with(".lua") && pushes.iter().any(|p| v.contains(p))) {
        return Vec::new();
    }
    let m = match measure(&car.folder, &car.data, &|n| car.ini(n).clone()) {
        Ok(Some(m)) => m,
        Ok(None) => return Vec::new(),
        Err(e) => return vec![format!("script: its physics script could not be run ({e:#}); the car goes over without what it does")],
    };
    translate(car, &m)
}

fn translate(car: &mut crate::ac1::car::Car, m: &Measured) -> Vec<String> {
    let mut notes = Vec::new();
    let full = &m.grid[GAS.len() - 1];
    let over = |row: &[Push], k: usize| -> Vec<(f64, f64)> { SPEEDS.iter().zip(row).map(|(v, p)| (*v, p.f[k])).collect() };
    let at = |l: &[(f64, f64)], v: f64| crate::ac1::ini::lut_at(l, v).unwrap_or(0.0);
    let (mut aero, mut drs) = (car.ini("aero.ini").clone(), car.ini("drs.ini").clone());
    let mut wing = (0..).find(|n| !aero.has(&format!("WING_{n}"))).unwrap_or(0);
    let mut ctl = (0..).find(|n| !aero.has(&format!("DYNAMIC_CONTROLLER_{n}"))).unwrap_or(0);
    let zero = inline(&[(-90.0, 0.0), (90.0, 0.0)]);
    let mut add = |name: &str, pos: [f64; 3], cl: f64, cd: f64, gh: Option<String>, ctls: &[(&str, bool, Vec<(f64, f64)>, f64)]| -> i32 {
        let mut kv = vec![
            ("NAME", name.to_string()), ("CHORD", "1".into()), ("SPAN", "1".into()), ("POSITION", pos.map(|v| format!("{v:.4}")).join(",")),
            ("LUT_AOA_CL", if cl == 0.0 { zero.clone() } else { line(cl) }), ("CL_GAIN", "1".into()),
            ("LUT_AOA_CD", if cd == 0.0 { zero.clone() } else { line(cd) }), ("CD_GAIN", "1".into()), ("ANGLE", "0".into()),
            // off in reverse: a push would be one backwards, and lift turns over
            ("FAN_SPEED", FAN.to_string()),
        ];
        if let Some(g) = gh {
            kv.push(("LUT_GH_CL", g));
        }
        aero.put(&format!("WING_{wing}"), &kv);
        for (input, mult, lut, filter) in ctls {
            let up = if *mult || ctls.len() == 1 { MOST } else { 1.0 };
            aero.put(&format!("DYNAMIC_CONTROLLER_{ctl}"), &[("WING", wing.to_string()), ("COMBINATOR", if *mult { "MULT" } else { "ADD" }.into()),
                ("INPUT", (*input).into()), ("LUT", inline(lut)), ("FILTER", format!("{filter:.5}")), ("UP_LIMIT", format!("{up}")), ("DOWN_LIMIT", "0".into())]);
            ctl += 1;
        }
        wing += 1;
        wing - 1
    };
    // a push along the car goes at the CoG, not at the nozzle's height: a wing's
    // drag is along the way the car travels, and in a slide the T-180 Talon's
    // 19 kN at 0.62 m rolled it over (evoview's pad). Going straight this loses
    // the nozzle's nose-down moment
    const AT: [f64; 3] = [0.0; 3];
    // the jet: throttle shape (0 .. 1) x speed
    let jet = over(full, 2);
    let push = full[MID].f[2];
    if push > 3.0 * SMALL {
        let shape: Vec<(f64, f64)> = GAS.iter().zip(&m.grid).map(|(g, r)| (*g, (r[MID].f[2] / push).clamp(0.0, 1.0))).collect();
        // the game's controller: a first-order lag of (1 - FILTER) x 444 a second
        let filter = if m.spool > 0.0 { (1.0 - 1.0 / (444.4 * m.spool.max(0.01))).clamp(0.0, 0.9995) } else { 0.0 };
        add("SCRIPT_JET", AT, 0.0, -1.0 / UNIT, None, &[("GAS", false, shape, filter), ("SPEED_KMH", true, over_speed(&|v| at(&jet, v)), 0.0)]);
        notes.push(format!("script: its jet pushes {push:.0} N at full throttle ({:.0} N off it) -> a wing with negative drag on the throttle, spool-up {:.1} s; it pushes the way the car travels, not the way it points", m.grid[0][MID].f[2], m.spool));
    }
    // the afterburner: extra push, and the same taken away until the DRS opens
    if let Some((button, row)) = &m.burner {
        let more: Vec<(f64, f64)> = over(row, 2).iter().zip(&jet).map(|(a, b)| (a.0, (a.1 - b.1).max(0.0))).collect();
        if drs.names().any(|s| s.starts_with("WING_")) {
            notes.push(format!("script: {button} pushes {:.0} N more; the car has a DRS of its own, so there is no button left for it", more[MID].1));
        } else {
            let f = over_speed(&|v| at(&more, v));
            add("SCRIPT_BURNER", AT, 0.0, -1.0 / UNIT, None, &[("SPEED_KMH", false, f.clone(), 0.0)]);
            let off = add("SCRIPT_BURNER_OFF", AT, 0.0, 1.0 / UNIT, None, &[("SPEED_KMH", false, f, 0.0)]);
            drs.put("DRS_ZONES", &[("IGNORE_ZONES", "1".into())]);
            drs.put(&format!("WING_{off}"), &[("EFFECT", "0".into())]);
            notes.push(format!("script: its button {button} pushes {:.0} N more -> the DRS button", more[MID].1));
        }
    }
    // the push down, by ride height where the script reads it
    let down: Vec<(f64, f64)> = over(full, 1).iter().map(|p| (p.0, -p.1)).collect();
    if down[MID].1 > SMALL {
        let rest = -car.ini("car.ini").nums("BASIC", "GRAPHICS_OFFSET").get(1).copied().unwrap_or(0.0);
        let h0 = m.heights[0].f[1];
        let by_h: Vec<(f64, f64)> = HEIGHTS.iter().zip(&m.heights).map(|(h, p)| (h + rest, (p.f[1] / h0).clamp(0.0, 4.0))).collect();
        let gh = by_h.iter().any(|p| (p.1 - 1.0).abs() > 0.02).then(|| inline(&by_h));
        let reads = gh.is_some();
        let angle: Vec<(f64, f64)> = down.iter().map(|p| (p.0, UNIT * p.1.max(0.0) / (0.5 * RHO * FAN * FAN))).collect();
        add("SCRIPT_SUCTION", [0.0; 3], 1.0 / UNIT, 0.0, gh, &[("SPEED_KMH", false, angle, 0.0)]);
        notes.push(format!("script: it presses the car down with {:.0} N at 150 km/h, {:.0} N at 300{} -> a wing", at(&down, 150.0), at(&down, 300.0), if reads { ", less off the ground" } else { "" }));
    }
    car.set_ini("aero.ini", aero);
    car.set_ini("drs.ini", drs);
    boost(car, full, &mut notes);
    drive(car, full, &jet, &mut notes);
    steer(car, m, &mut notes);
    if m.sets_wings {
        notes.push("script: it also changes the wings' gains while driving; not carried over".into());
    }
    notes
}

/// A turbo the script holds at a boost: the same boost from the first rpm on.
fn boost(car: &mut crate::ac1::car::Car, full: &[Push], notes: &mut Vec<String>) {
    let Some(b) = full[MID].boost.filter(|b| *b > 0.01) else { return };
    let mut e = car.ini("engine.ini").clone();
    let was = (e.num("TURBO_0", "MAX_BOOST").unwrap_or(0.0), e.num("TURBO_0", "REFERENCE_RPM").unwrap_or(0.0));
    let s = format!("{b:.3}");
    e.put("TURBO_0", &[("MAX_BOOST", s.clone()), ("WASTEGATE", s.clone()), ("DISPLAY_MAX_BOOST", s), ("REFERENCE_RPM", "1".into()), ("GAMMA", "1".into())]);
    car.set_ini("engine.ini", e);
    notes.push(format!("script: it holds the turbo at {b:.2} bar from the first rpm on (engine.ini alone: {:.2} at {:.0} rpm); torque goes with 1 + boost", was.0, was.1));
}

/// A car the script drives, its engine switched off: wheel torques become an
/// engine and one gear with that torque at the wheels; a car only jets push
/// gets a short first gear to roll off with (a wing pushes from LOW on).
fn drive(car: &mut crate::ac1::car::Car, full: &[Push], jet: &[(f64, f64)], notes: &mut Vec<String>) {
    if !full.iter().all(|p| p.engine == Some(0.0)) {
        return;
    }
    let r = car.ini("tyres.ini").num("REAR", "RADIUS").filter(|v| *v > 0.1).unwrap_or(0.32);
    let mass = car.ini("car.ini").num("BASIC", "TOTALMASS").unwrap_or(1000.0);
    let (mut e, mut d) = (car.ini("engine.ini").clone(), car.ini("drivetrain.ini").clone());
    let fin = d.num("GEARS", "FINAL").filter(|v| (0.5..=20.0).contains(v)).unwrap_or(4.0);
    let rpm = |v: f64, ratio: f64| v / 3.6 / r * ratio * 60.0 / std::f64::consts::TAU;
    let top = TOP_RPM / rpm(800.0, 1.0);
    let wheel: Vec<(f64, f64, f64)> = SPEEDS.iter().zip(full).map(|(v, p)| (*v, p.wheel[0] + p.wheel[1], p.wheel[2] + p.wheel[3])).collect();
    let most = wheel.iter().map(|w| w.1 + w.2).fold(0.0, f64::max);
    let (gears, torque) = if most > 200.0 {
        let share = wheel[0].1 / (wheel[0].1 + wheel[0].2).max(1.0);
        let kind = if share < 0.02 { "RWD" } else if share > 0.98 { "FWD" } else { "AWD" };
        d.put("TRACTION", &[("TYPE", kind.into())]);
        if kind == "AWD" {
            d.put("AWD", &[("FRONT_SHARE", format!("{:.0}", share * 100.0))]);
        }
        notes.push(format!("script: it drives the wheels itself, {:.0} N m front and {:.0} N m rear at full throttle -> an engine with that torque and one gear", wheel[0].1, wheel[0].2));
        (vec![top], wheel.iter().map(|w| (rpm(w.0, top), (w.1 + w.2) / top)).collect::<Vec<_>>())
    } else {
        // 40 km/h at the limiter in first; the jet has it long before
        let first = TOP_RPM / rpm(40.0, 1.0);
        let t = at0(jet).min(0.8 * mass * 9.81) * r / first;
        notes.push(format!("script: only its jets push it -> a small engine ({t:.0} N m, first gear to 40 km/h) rolls it off, second gear is for the jets"));
        (vec![first, top], vec![(0.0, t), (TOP_RPM, t)])
    };
    let peak = torque.iter().map(|p| p.1).fold(0.0, f64::max);
    e.put("HEADER", &[("POWER_CURVE", inline(&torque))]);
    e.put("ENGINE_DATA", &[("LIMITER", format!("{:.0}", TOP_RPM + 200.0)), ("MINIMUM", "1000".into())]);
    let turbos: Vec<String> = e.names().filter(|n| n.starts_with("TURBO_")).map(|s| s.to_string()).collect();
    for t in turbos {
        e.sections.shift_remove(&t);
    }
    let mut g: Vec<(String, String)> = vec![("COUNT".into(), gears.len().to_string())];
    gears.iter().enumerate().for_each(|(k, v)| g.push((format!("GEAR_{}", k + 1), format!("{:.4}", v / fin))));
    let g: Vec<(&str, String)> = g.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    d.put("GEARS", &g);
    let clutch = d.num("CLUTCH", "MAX_TORQUE").unwrap_or(0.0).max(1.5 * peak);
    d.put("CLUTCH", &[("MAX_TORQUE", format!("{clutch:.0}"))]);
    d.put("AUTO_SHIFTER", &[("UP", format!("{:.0}", TOP_RPM * 0.95)), ("DOWN", "1100".into())]);
    // the setup's own ratio lists are the switched-off engine's
    let mut s = car.ini("setup.ini").clone();
    s.sections.retain(|k, _| !(k.starts_with("GEAR_") || k == "FINAL_GEAR_RATIO" || k == "GEARS"));
    car.set_ini("engine.ini", e);
    car.set_ini("drivetrain.ini", d);
    car.set_ini("setup.ini", s);
}

fn at0(l: &[(f64, f64)]) -> f64 {
    l.first().map_or(0.0, |p| p.1)
}

/// Wheels the script steers one by one. EVO's go as far as a tie rod does:
/// what turns the car - the fronts into the corner, the rears out of it - is
/// kept; turning the body away from the way it travels is not.
fn steer(car: &mut crate::ac1::car::Car, m: &Measured, notes: &mut Vec<String>) {
    if m.steer.is_empty() || car.data.contains_key("ctrl_4ws.ini") {
        return;
    }
    let half: Vec<(f64, f64)> = m.steer.iter().map(|(v, f, r)| (*v, ((f - r) / 2.0).clamp(0.0, REAR_MOST[(*v > 60.0) as usize]))).collect();
    let high = half.last().map_or(0.0, |p| p.1);
    if high < 0.01 {
        return;
    }
    let mut c = car.ini("car.ini").clone();
    let lock = c.num("CONTROLS", "STEER_LOCK").unwrap_or(180.0);
    c.put("CONTROLS", &[("STEER_RATIO", format!("{:.2}", lock / SCRIPT_LOCK))]);
    car.set_ini("car.ini", c);
    // + shifts the rods against the fronts with the arm ahead of the axle
    let rod = crate::source::ac1::plain_arm() * high.tan();
    let mut w = Ini::default();
    let row = |input: &str, comb: &str, lut: &[(f64, f64)], lim: f64| [("INPUT", input.to_string()), ("COMBINATOR", comb.into()), ("LUT", inline(lut)),
        ("FILTER", "0.98".into()), ("UP_LIMIT", format!("{lim}")), ("DOWN_LIMIT", format!("-{lim}"))];
    w.put("CONTROLLER_0", &row("STEER", "ADD", &[(-1.0, -rod), (0.0, 0.0), (1.0, rod)], 0.03));
    w.put("CONTROLLER_1", &row("SPEED_KMH", "MULT", &half.iter().map(|p| (p.0, p.1.tan() / high.tan())).collect::<Vec<_>>(), 0.03));
    car.set_ini("ctrl_4ws.ini", w);
    notes.push(format!("script: it steers all four wheels -> the rears turn against the fronts, {:.1} deg at {:.0} km/h and {:.1} deg at {:.0}; it cannot swing the body round while the wheels follow the road, as the script does",
        half[1].1.to_degrees(), half[1].0, high.to_degrees(), half[half.len() - 1].0));
}

/// The measurement as a table to read (`aceconv car-script`).
pub fn table(m: &Measured) -> String {
    let mut s = String::from("push ahead / up (N), wheel torque f / r (N m), boost, engine torque over km/h\n  gas");
    SPEEDS.iter().for_each(|v| s += &format!("{v:>22}"));
    let row = |r: &[Push]| r.iter().map(|p| format!(" {:>6.0}/{:<6.0}{:>5.0}/{:<5.0}{}{}", p.f[2], p.f[1], p.wheel[0] + p.wheel[1], p.wheel[2] + p.wheel[3],
        p.boost.map_or(String::new(), |b| format!(" b{b:.2}")), p.engine.map_or(String::new(), |b| format!(" e{b:.0}")))).collect::<String>();
    for (g, r) in GAS.iter().zip(&m.grid) {
        s += &format!("\n {g:>4}{}", row(r));
    }
    if let Some((n, r)) = &m.burner {
        s += &format!("\n {n}\n     {}", row(r));
    }
    s += "\nup over height (m): ";
    HEIGHTS.iter().zip(&m.heights).for_each(|(h, p)| s += &format!(" {h}:{:.0}", p.f[1]));
    if !m.steer.is_empty() {
        s += "\nfull lock, front / rear (deg): ";
        m.steer.iter().for_each(|(v, f, r)| s += &format!(" {v}:{:.1}/{:.1}", f.to_degrees(), r.to_degrees()));
    }
    let p = &m.grid[GAS.len() - 1][MID];
    s += &format!("\nmoment at 150 km/h {:?}, spool-up {:.1} s, sets wing gains: {}\nnot known here: {}", p.m, m.spool, m.sets_wings, m.unknown.join(" "));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(lua: &str) -> Result<Option<Measured>> {
        let mut d = BTreeMap::new();
        d.insert("script.lua".to_string(), lua.to_string());
        d.insert("part.lua".to_string(), "return { k = 200 }".to_string());
        measure("t", &d, &|_| Ini::default())
    }

    /// A jet on the throttle, suction by ride height (a ray), and a button.
    #[test]
    fn measures_what_a_script_does() {
        let m = run("local p = require('part')\nlocal b = ac.ControlButton('X')\nfunction script.update(dt)\n\
            local h = physics.raycastTrack(car.position + car.up * 0.4, -car.up, 1)\n\
            ac.addForce(vec3(0, 0.5, -2), true, vec3(0, 0, 1000 * car.gas + (b:down() and 3000 or 0)), true)\n\
            ac.addForce(vec3(), true, vec3(0, h > 0 and h < 0.6 and -p.k * #car.localVelocity or 0, 0), true)\n\
            ac.overrideTurboBoost(0, 1.5, 1.5)\nend").unwrap().unwrap();
        let p = &m.grid[3][MID];
        assert!((p.f[2] - 500.0).abs() < 1e-6 && (p.m[0] - 250.0).abs() < 1e-6 && p.boost == Some(1.5), "{p:?}");
        assert!((m.grid[5][3].f[1] + 200.0 * 300.0 / 3.6).abs() < 1.0);
        assert_eq!((m.heights[0].f[1] < -1000.0, m.heights[12].f[1]), (true, 0.0));
        let (n, row) = m.burner.unwrap();
        assert_eq!((n.as_str(), row[MID].f[2].round()), ("X", 4000.0));
    }

    /// No way out, and no way to hang the converter.
    #[test]
    fn a_script_stays_in_its_box() {
        for bad in ["io.open('x', 'w')", "os.execute('x')", "os.remove('x')", "require('../../x')", "load('return 1')()", "dofile('x')",
            "local t = {} while true do t[#t + 1] = ('x'):rep(1000000) end", "while true do end", "error('no')", "function script.update() script.update() end", "x = = 1"] {
            assert!(run(bad).is_err(), "{bad}");
        }
        // LuaJIT's names are there
        assert!(run("assert(bit.bxor(0xffffffff, 1) == -2 and bit.rshift(-1, 28) == 15 and bit.arshift(-16, 2) == -4 and bit.rol(0x80000001, 1) == 3 and math.pow(2, 3) == 8 and unpack({7}) == 7)").is_ok());
        assert!(run("package = package; debug = debug; assert(package == nil and debug == nil and string.dump == nil and loadfile == nil)").is_ok());
    }

    /// The wing's angle gives back the force at any speed (the game's drag
    /// formula, straight lines between the points).
    #[test]
    fn a_wing_holds_a_force() {
        let l = over_speed(&|_| 5000.0);
        for v in [4.0f64, 5.1, 20.0, 77.0, 139.0, 222.0] {
            let a = crate::ac1::ini::lut_at(&l, v * 3.6).unwrap();
            // (the wing's drag along the car's travel, its curve read at the angle)
            let cd = crate::ac1::ini::lut_at(&crate::ac1::ini::lut(&line(-1.0 / UNIT)), a).unwrap();
            let f = -0.5 * RHO * v * v * cd;
            assert!((f / 5000.0 - 1.0).abs() < 0.005, "{v}: {f}");
        }
    }

    /// Two rods on a swivel, as the T-180s' (one ahead, one beside).
    #[test]
    fn a_swivel_reads_its_rods() {
        let l = vec![(-1.0, -1.0), (1.0, 1.0)];
        let s = Swivel { input: [0, 1], lut: [l.clone(), l], ends: [[[0.0, 1.0], [0.0, 0.5]], [[1.0, 0.0], [0.0, 0.5]]] };
        for d in [-170.0f64, -90.0, -12.0, 0.0, 33.0, 120.0] {
            let t = d.to_radians();
            let (x, z) = (0.5 * t.sin(), 0.5 * t.cos());
            let (p1, p2) = (x.hypot(1.0 - z) - 0.5, (1.0 - x).hypot(z) - 1.25f64.sqrt());
            assert!((s.angle(p1, p2) - t).abs() < 1e-3, "{d}: {}", s.angle(p1, p2).to_degrees());
        }
    }
}
