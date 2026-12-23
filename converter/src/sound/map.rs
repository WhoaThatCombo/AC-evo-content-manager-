//! AC1 car sound bank -> the events of an EVO car: which AC1 event feeds which EVO role,
//! the parameter translation (AC1 names / units -> the game's parameters), the bus routing
//! onto the game's mixer, and the restructuring of AC1's one-shot events into the parameter
//! sheets the game drives.
//!
//! Roles (the actor's audio slot type, the game event it replaces):
//! * engine_int / engine_ext / turbo / transmission: AC1 events of the same name, whole: their
//!   sheets, automation and effects are kept and re-pointed at the game's parameters;
//! * gearbox: AC1 `gear_int` (else `gear_ext`) - started once per shift in AC1, with a
//!   `state` sheet for down (0) / up (1). The game keeps one gearbox event running and pulses
//!   `gear_up` / `gear_dn`, so the sounds move onto those sheets;
//! * backfire: AC1 `backfire_ext` (else `backfire_int`) - a one-shot in AC1. The game drives a
//!   running event with `throttle_position`, so the pops sit on a throttle-lift region (OURS);
//! * horn: AC1 `horn` - started / stopped in AC1, held on `horn_sound` = 1 in the game.
//!
//! Every GUID that is not the game's is re-seeded from (car id, role, AC1 GUID), so two
//! conversions of one AC1 car under different ids never collide in FMOD.

use anyhow::{anyhow, bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use crate::det::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use super::ac1bank::{self, Ac1Bank};
use super::bankread::{self as br, Bank, Curve, Effect, Instrument, Modu, Prop};
use super::bankwrite::prj::Guid;
use super::mkfmod::{self, ParamDef};

/// The AC1 car's bank and its event names.
pub struct Source {
    pub ac1: Ac1Bank,
    pub bank_path: PathBuf,
    /// event id -> AC1 path (event:/cars/<car>/engine_ext)
    pub names: HashMap<Guid, String>,
    /// every (path, event) GUIDs.txt gives for the bank's events (one event can carry two names)
    pub paths: Vec<(String, Guid)>,
    /// how the events were named, when not by GUIDs.txt
    pub notes: Vec<String>,
}

/// Names for a bank whose events no GUIDs.txt lists (No Hesi's traffic cars ship one bank,
/// built in another project, under each car's own GUIDs.txt): every AC1 car event plays through
/// its own group bus in common.bank (`bus:/grp_<leaf>`; those ids are the same in every
/// project), so an event that is the only one on its group bus gets `event:/cars/<car>/<leaf>`.
/// Events sharing a group bus (gear_int and gear_grind both use grp_gear_int) stay unnamed.
fn route_names(bk: &Bank, guids: &[(Guid, String)], car: &str) -> Vec<(String, Guid)> {
    let leaf_of = |g: &Guid| guids.iter().find(|(k, _)| k == g).and_then(|(_, p)| p.strip_prefix("bus:/grp_")).map(str::to_string)
        .or_else(|| AC1_BUSES.iter().find(|b| !b.0.is_empty() && Guid::parse(b.1) == Some(*g)).map(|b| b.0.to_string()));
    let mut by_bus: BTreeMap<Guid, Vec<Guid>> = BTreeMap::new();
    for e in bk.events.values() {
        if let Some(b) = bk.buses.get(&e.mixer_input) {
            by_bus.entry(b.output).or_default().push(e.id);
        }
    }
    let mut out: Vec<(String, Guid)> = by_bus.iter().filter(|(_, evs)| evs.len() == 1)
        .filter_map(|(b, evs)| leaf_of(b).filter(|l| !l.contains('/')).map(|l| (format!("event:/cars/{car}/{l}"), evs[0]))).collect();
    out.sort();
    out
}

/// `<car>\sfx\<car>.bank` (else the largest bank in sfx) and its GUIDs.txt (the car's own,
/// else the AC1 install's content\sfx\GUIDs.txt).
pub fn open_source(car_dir: &Path) -> Result<Source> {
    let sfx = crate::ac1::car::find_ci(car_dir, "sfx").filter(|p| p.is_dir()).ok_or_else(|| anyhow!("no sfx folder"))?;
    let folder = car_dir.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    // <car>.bank first, then the others by size: the first whose events GUIDs.txt names
    let mut cands: Vec<PathBuf> = std::fs::read_dir(&sfx).map(|r| r.flatten().map(|e| e.path()).filter(|p| {
        let n = p.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
        n.ends_with(".bank") && !n.ends_with(".strings.bank")
    }).collect()).unwrap_or_default();
    cands.sort_by_key(|p| {
        let own = p.file_stem().map(|f| f.to_string_lossy().eq_ignore_ascii_case(&folder)).unwrap_or(false);
        (!own, std::cmp::Reverse(std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)), p.clone())
    });
    if cands.is_empty() {
        bail!("no .bank in {}", sfx.display());
    }
    let mut guids: Vec<(Guid, String)> = Vec::new();
    let shared = car_dir.parent().and_then(|p| p.parent()).map(|c| c.join("sfx").join("GUIDs.txt"));
    // a Kunos car copied out of the install still has its names in the
    // install's shared GUIDs.txt
    let install = crate::io::gamedir::ac1_dir().map(|d| d.join("content").join("sfx").join("GUIDs.txt")).filter(|g| Some(g) != shared.as_ref());
    for g in [crate::ac1::car::find_ci(&sfx, "GUIDs.txt"), shared, install].into_iter().flatten() {
        if let Ok(t) = std::fs::read(&g) {
            guids.extend(ac1bank::guids_txt(&String::from_utf8_lossy(&t)));
        }
    }
    let mut last = anyhow!("no bank");
    let mut routed: Option<(PathBuf, Ac1Bank)> = None;
    for bank in cands {
        let data = std::fs::read(&bank).with_context(|| format!("{}", bank.display()))?;
        let ac1 = match ac1bank::read(&data).with_context(|| format!("{}", bank.display())) {
            Ok(a) => a,
            Err(e) => {
                last = e;
                continue;
            }
        };
        drop(data);
        let mut names = HashMap::default();
        let mut paths = Vec::new();
        for (k, v) in &guids {
            if ac1.bank.events.contains_key(k) {
                names.entry(*k).or_insert(v.clone());
                paths.push((v.clone(), *k));
            }
        }
        if names.is_empty() {
            // a bank that GUIDs.txt cannot name: the first one the group buses name, should no
            // other bank match GUIDs.txt
            if !route_names(&ac1.bank, &guids, &folder).is_empty() {
                routed.get_or_insert((bank, ac1));
            } else {
                last = anyhow!("{}: no GUIDs.txt names its events", bank.display());
            }
            continue;
        }
        return Ok(Source { ac1, bank_path: bank, names, paths, notes: Vec::new() });
    }
    let Some((bank, ac1)) = routed else { return Err(last) };
    let paths = route_names(&ac1.bank, &guids, &folder);
    let notes = vec![format!("sound: GUIDs.txt names none of {}'s events (the bank was built in another project) - events named by the AC1 group bus they play through: {}",
        bank.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
        paths.iter().map(|p| p.0.rsplit('/').next().unwrap_or("")).collect::<Vec<_>>().join(", "))];
    let names = paths.iter().map(|(p, g)| (*g, p.clone())).collect();
    Ok(Source { ac1, bank_path: bank, names, paths, notes })
}

/// The bank's own parameters as generator definitions.
/// What the game sets by name on the events of a role: the inputs every stock
/// event of that kind declares (53 engine, 51 backfire, 50 turbo, 14 gearbox,
/// 14 horn and 12 transmission events of 20261209). One the event lacks is a
/// warning in the game's log every frame.
fn game_inputs(role: Role) -> &'static [&'static str] {
    match role {
        Role::EngineInt | Role::EngineExt => &["throttle_position", "backfire_type", "boost", "torque", "ignition", "gear", "limiter", "rpms",
            "brake_position", "traction_control", "bov", "gear_up", "gear_dn", "speed", "starter"],
        Role::Turbo => &["bov", "throttle_position", "boost", "rpms", "step"],
        Role::Backfire => &["limiter", "throttle_position", "launch_control", "backfire_type", "boost", "rpms", "step"],
        Role::GearBox => &["gear_up", "throttle_position", "gear_dn", "rpms", "gearbox_compressor", "gear_damage", "gear"],
        Role::Transmission => &["drivetrain_speed", "gear", "step", "rpms", "throttle_position", "gear_up", "torque", "gear_dn"],
        Role::Horn => &["horn_sound"],
    }
}

fn param_defs(a: &Ac1Bank) -> BTreeMap<Guid, ParamDef> {
    a.bank.params.iter().map(|(g, p)| (*g, ParamDef { p: p.clone(), seek: a.seek.get(g).cloned(), bank: "ac1".into(), cursor: Vec::new() })).collect()
}

fn game_dir_of(content: &Path) -> Option<PathBuf> {
    if content.is_dir() { Some(content.to_path_buf()) } else { content.parent().map(Path::to_path_buf) }
}

/// Debug: each named event's parameters (name, range, initial, seek speed).
pub fn event_params(car_dir: &Path) -> Result<Vec<String>> {
    let s = open_source(car_dir)?;
    let mut out = Vec::new();
    for (path, g) in &s.paths {
        let Some(e) = s.ac1.bank.events.get(g) else { continue };
        let ps: Vec<String> = s.ac1.bank.params.values().filter(|p| e.pinst.iter().any(|i| i.xor(g) == p.id || *i == p.id)).map(|p| {
            let sk = s.ac1.seek.get(&p.id).map(|sk| format!(" seek {:?}", sk.data.chunks_exact(4).map(|b| (u32::from_le_bytes(b.try_into().unwrap()), f32::from_le_bytes(b.try_into().unwrap()))).collect::<Vec<_>>())).unwrap_or_default();
            format!("{} {}..{} init {} flags {} type {}{sk}", p.name, p.min, p.max, p.init, p.flags, p.ptype)
        }).collect();
        out.push(format!("{path}: {}", ps.join(" | ")));
    }
    Ok(out)
}

/// Debug: every named event of the AC1 bank, decompiled unchanged into a Studio project.
pub fn dump(car_dir: &Path, content: &Path, out: &Path) -> Result<Vec<String>> {
    let s = open_source(car_dir)?;
    let src = mkfmod::Src::open(content)?;
    let gp = mkfmod::game_params(&src)?;
    let mut evs: Vec<(Guid, String, String)> = s.names.iter().map(|(g, p)| {
        let leaf = p.trim_start_matches("event:/").to_string();
        (*g, leaf.clone(), format!("ac1/{}", leaf.rsplit('/').next().unwrap_or("x")))
    }).collect();
    evs.sort_by(|a, b| a.1.cmp(&b.1));
    let f = mkfmod::Foreign { bank: &s.ac1.bank, params: param_defs(&s.ac1), curve_param: s.ac1.curve_param.clone(), events: evs, bank_id: s.ac1.bank.id,
        bank_name: "ac1_dump".into() };
    let o = mkfmod::generate_foreign(&src, &gp, &f, game_dir_of(content).as_deref())?;
    mkfmod::write(&o, out, "ac1_dump")?;
    let mut notes = s.notes.clone();
    notes.extend(s.ac1.bank.notes.iter().cloned());
    notes.extend(o.notes);
    Ok(notes)
}

// ------------------------------------------------------------------ roles
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    EngineInt,
    EngineExt,
    Turbo,
    Backfire,
    GearBox,
    Transmission,
    Horn,
}

impl Role {
    pub const ALL: [Role; 7] = [Role::EngineInt, Role::EngineExt, Role::Turbo, Role::Backfire, Role::GearBox, Role::Transmission, Role::Horn];
    /// The output event's name (event:/evo_cars/<id>/<name>).
    pub fn name(self) -> &'static str {
        match self {
            Role::EngineInt => "engine_int",
            Role::EngineExt => "engine_ext",
            Role::Turbo => "turbo",
            Role::Backfire => "backfire",
            Role::GearBox => "gearbox",
            Role::Transmission => "transmission",
            Role::Horn => "horn",
        }
    }
    /// The actor's AudioEventDataType.
    pub fn slot(self) -> u64 {
        match self {
            Role::EngineInt => 0,
            Role::EngineExt => 1,
            Role::Turbo => 8,
            Role::Backfire => 9,
            Role::GearBox => 12,
            Role::Transmission => 13,
            Role::Horn => 14,
        }
    }
    /// AC1 events that feed the role, first found wins.
    fn sources(self) -> &'static [&'static str] {
        match self {
            Role::EngineInt => &["engine_int"],
            Role::EngineExt => &["engine_ext"],
            Role::Turbo => &["turbo"],
            Role::Backfire => &["backfire_ext", "backfire_int"],
            Role::GearBox => &["gear_int", "gear_ext"],
            Role::Transmission => &["transmission"],
            Role::Horn => &["horn"],
        }
    }
    /// The template role (mkfmod::ROLES) whose stock event gives the mixer bus.
    fn template(self) -> &'static str {
        match self {
            Role::EngineInt => "engine_int",
            Role::EngineExt => "engine_ext",
            Role::Turbo => "turbo",
            Role::Backfire => "backfire",
            Role::GearBox => "gearbox",
            Role::Transmission => "transmission",
            Role::Horn => "horn",
        }
    }
    /// OURS: level offset (dB) on top of the AC1 event's own mix (docs/FMOD_BANK.md, section 13).
    /// The starting point of the level pass, and the gains used without the game's fmodstudio.dll.
    /// The level pass keeps each role's offset from engine_ext: the game routes the other roles through
    /// buses 4.4-5.1 dB quieter than engine_ext's, AC1 through its own group buses. Fitted on 71 cars
    /// (sweep, game runtime vs AC1's): conv - AC1 - this gain is one constant per role (engine_ext 9.3,
    /// IQR 9.2-9.4; gearbox 9.0, turbo 10.4, backfire 3.9, transmission 11.5 dB), so each role's offset
    /// from engine_ext is the difference (gearbox +0.5, turbo -1, backfire +5.5, transmission -2) and the
    /// role keeps its AC1 balance with the engine. The level pass then sets the horn to its own target
    /// (TARGET_HORN).
    fn gain(self) -> f32 {
        match self {
            Role::EngineInt => -18.0,
            Role::EngineExt => -14.0,
            Role::Turbo => -15.0,
            Role::Transmission => -16.0,
            Role::Horn => -12.0,
            Role::GearBox => -13.5,
            Role::Backfire => -8.5,
        }
    }
}

/// AC1 parameter -> the game's parameter of the same meaning (same units on stock events).
fn evo_name(p: &br::Param) -> Option<&'static str> {
    match (p.ptype, p.name.as_str()) {
        (1, _) => Some("engine_distance"),
        (2, _) => Some("Event Cone Angle"),
        (0, "rpms" | "rpm") => Some("rpms"),
        (0, "throttle") => Some("throttle_position"),
        (0, "boost") => Some("boost"),
        (0, "bov") => Some("bov"),
        (0, "drivetrain_speed") => Some("drivetrain_speed"),
        (0, "speed") => Some("speed"),
        (0, "brake") => Some("brake_position"),
        (0, "gear") => Some("gear"),
        _ => None,
    }
}

// ------------------------------------------------------------------ game side (cached per content path)
struct Game {
    params: mkfmod::GameParams,
    /// parameter name -> GUID (the parameters the template role events use)
    by_name: HashMap<String, Guid>,
    /// template role -> the mixer bus its stock event feeds
    bus: HashMap<String, Guid>,
}

fn game(content: &Path) -> Result<Arc<Game>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<Game>>>> = OnceLock::new();
    let m = CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(x) = g.get(content) {
        return Ok(x.clone());
    }
    let src = mkfmod::Src::open(content)?;
    let params = mkfmod::game_params(&src)?;
    let strings = br::strings(&src.bank("master_bank.strings.bank")?)?;
    let mut by_name = HashMap::default();
    let mut bus = HashMap::default();
    let mut banks: HashMap<&str, Bank> = HashMap::default();
    for (role, bank, path, _) in mkfmod::ROLES {
        if !banks.contains_key(bank) {
            banks.insert(bank, br::read_meta(&src.bank(&format!("{bank}.bank"))?)?);
        }
        let bk = &banks[bank];
        let id = strings.iter().find(|(p, _)| p.eq_ignore_ascii_case(path)).map(|x| x.1).ok_or_else(|| anyhow!("the game has no {path} (game update?)"))?;
        let ev = bk.events.get(&id).ok_or_else(|| anyhow!("{path} not in {bank}.bank"))?;
        let mi = bk.buses.get(&ev.mixer_input).ok_or_else(|| anyhow!("{path}: no mixer input"))?;
        bus.insert(role.to_string(), mi.output);
        for p in &ev.pinst {
            let gp = p.xor(&id);
            if let Some(d) = params.params.get(&gp) {
                by_name.entry(d.p.name.clone()).or_insert(gp);
            }
        }
    }
    let x = Arc::new(Game { params, by_name, bus });
    g.insert(content.to_path_buf(), x.clone());
    Ok(x)
}

// ------------------------------------------------------------------ building
pub struct Opts {
    pub car_id: String,
    /// the game's content.kspkg (or game folder)
    pub content: PathBuf,
    /// AC1 engine limiter rpm (gates the backfire)
    pub limiter: Option<f32>,
    /// project folder (kept for inspection); the caller removes it
    pub work: PathBuf,
    /// Vorbis quality; None = automatic (Vorbis when the AC1 bank is Vorbis, else PCM16)
    pub vorbis: Option<Option<f32>>,
}

/// What the stage reads from the AC1 car's data besides the bank (engine.ini, sounds.ini).
#[derive(Clone, Debug)]
pub struct CarData {
    /// game boost per AC1 boost (summed turbo caps / the largest cap; 1 without turbos)
    pub boost_scale: f32,
    /// sounds.ini [BACKFIRE]: (MAXGAS, MINRPM, MAXRPM, VOLUME_OUT)
    pub backfire: Option<(f32, f32, f32, f32)>,
    /// AC1 drivetrain_speed (km/h) per the game's (the driven wheels' spin, rad/s): 3.6 x their radius (m)
    pub drive_kmh: f32,
}

/// OURS: the driven wheels' radius when the car's tyres.ini gives none (m)
const WHEEL_RADIUS: f32 = 0.32;

impl Default for CarData {
    fn default() -> Self {
        CarData { boost_scale: 1.0, backfire: None, drive_kmh: 3.6 * WHEEL_RADIUS }
    }
}

pub fn car_data(car_dir: &Path) -> CarData {
    let mut c = CarData::default();
    let Ok(d) = crate::ac1::acd::read_car_data(car_dir) else { return c };
    if let Some(e) = d.get("engine.ini").map(|t| crate::ac1::ini::parse(t)) {
        // the engine stage's cap: min(MAX_BOOST, WASTEGATE) per turbo, the largest
        let caps: Vec<f64> = e.with_prefix("TURBO_").filter_map(|(_, kv)| {
            let mb = kv.get("MAX_BOOST").and_then(|v| crate::ac1::ini::num_of(v))?;
            let wg = kv.get("WASTEGATE").and_then(|v| crate::ac1::ini::num_of(v)).unwrap_or(0.0);
            Some(if wg > 0.0 { mb.min(wg) } else { mb })
        }).filter(|c| *c > 0.0).collect();
        let max = caps.iter().copied().fold(0.0, f64::max);
        if max > 0.0 {
            c.boost_scale = (caps.iter().sum::<f64>() / max) as f32;
        }
    }
    // the driven wheels' radius (tyres.ini, the default compound; both axles' mean for AWD)
    if let Some(ty) = d.get("tyres.ini").map(|t| crate::ac1::ini::parse(t)) {
        let idx = ty.num("COMPOUND_DEFAULT", "INDEX").unwrap_or(0.0) as i64;
        let r = |axle: &str| {
            let s = format!("{axle}_{idx}");
            let s = if idx > 0 && ty.has(&s) { s } else { axle.to_string() };
            ty.num(&s, "RADIUS").filter(|v| *v > 0.1 && *v < 1.0).map(|v| v as f32)
        };
        let trac = d.get("drivetrain.ini").map(|t| crate::car::physics::drivetrain::ac1_traction(&crate::ac1::ini::parse(t))).unwrap_or_default();
        let rad = match trac.as_str() {
            "FWD" => r("FRONT"),
            "RWD" | "" => r("REAR"),
            _ => match (r("FRONT"), r("REAR")) {
                (Some(f), Some(b)) => Some(0.5 * (f + b)),
                (f, b) => f.or(b),
            },
        };
        if let Some(rad) = rad.or_else(|| r("REAR")) {
            c.drive_kmh = 3.6 * rad;
        }
    }
    if let Some(si) = d.get("sounds.ini").map(|t| crate::ac1::ini::parse(t)) {
        let n = |k: &str| si.num("BACKFIRE", k).map(|v| v as f32);
        if let (Some(g), Some(lo)) = (n("MAXGAS"), n("MINRPM")) {
            c.backfire = Some((g.clamp(0.0, 1.0), lo.max(0.0), n("MAXRPM").unwrap_or(25000.0), n("VOLUME_OUT").filter(|v| *v > 0.0).unwrap_or(1.0)));
        }
    }
    c
}

/// ACECONV_BANK_VORBIS set: its quality (`0` = PCM16) for every car; unset: automatic.
pub fn vorbis_env() -> Option<Option<f32>> {
    std::env::var_os("ACECONV_BANK_VORBIS").map(|_| super::bankwrite::vorbisenc::quality())
}

pub struct Built {
    pub bank: Vec<u8>,
    pub strings: Vec<u8>,
    /// (role, event path)
    pub events: Vec<(Role, String)>,
    pub notes: Vec<String>,
}

/// A deterministic GUID from (car, role, original).
fn seeded(car: &str, role: &str, g: &Guid) -> Guid {
    use md5::{Digest, Md5};
    let mut h = Md5::new();
    h.update(b"aceconv-sound\0");
    h.update(car.as_bytes());
    h.update([0]);
    h.update(role.as_bytes());
    h.update(g.0);
    let mut b: [u8; 16] = h.finalize().into();
    b[7] = (b[7] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    Guid(b)
}

fn g(s: &str) -> Guid {
    Guid::parse(s).unwrap()
}
/// EventMixerGroup / Master volume mapping (fader domain)
const MAP_BUS_VOLUME: &str = "{d65ba128-a6f5-41d9-b6a1-a7c402f329ac}";

/// The objects of one AC1 event (ids as in the AC1 bank).
#[derive(Default)]
struct Sub {
    buses: BTreeSet<Guid>,
    effects: BTreeSet<Guid>,
    /// top-level instruments
    top: Vec<Guid>,
    insts: BTreeSet<Guid>,
    curves: BTreeSet<Guid>,
    mods: BTreeSet<Guid>,
}

fn props_into(props: &[Prop], s: &mut Sub) {
    for p in props {
        s.curves.extend(p.curves.iter().copied());
        s.mods.extend(p.mods.iter().copied());
    }
}

fn collect(a: &Ac1Bank, ev: Guid) -> Result<Sub> {
    let bk = &a.bank;
    let e = bk.events.get(&ev).ok_or_else(|| anyhow!("event {ev} missing"))?;
    let mut s = Sub::default();
    props_into(&e.props, &mut s);
    s.buses.insert(e.mixer_input);
    s.buses.insert(e.master_bus);
    s.buses.extend(e.buses.iter().copied());
    for b in s.buses.clone() {
        let bus = bk.buses.get(&b).ok_or_else(|| anyhow!("bus {b} missing"))?;
        props_into(&bus.props, &mut s);
        for fx in bus.pre.iter().chain(bus.post.iter()) {
            s.effects.insert(*fx);
            if let Some(x) = bk.effects.get(fx) {
                props_into(x.props(), &mut s);
            }
        }
    }
    let busset: BTreeSet<Guid> = s.buses.iter().copied().collect();
    let mut top: Vec<Guid> = a.event_insts.get(&ev).cloned().unwrap_or_default();
    // instruments on the event's buses that no list places (kept on the timeline at 0)
    for i in bk.instruments.values() {
        if busset.contains(&i.inst().bus) && !top.contains(&i.id()) && !is_nested(bk, i.id()) {
            top.push(i.id());
        }
    }
    top.sort();
    top.dedup();
    let mut todo = top.clone();
    while let Some(i) = todo.pop() {
        if !s.insts.insert(i) {
            continue;
        }
        // an AC1 bank can name a sound it does not hold (a nested event / programmer sound): skipped
        let Some(it) = bk.instruments.get(&i) else {
            s.insts.remove(&i);
            continue;
        };
        props_into(&it.inst().props, &mut s);
        match it {
            Instrument::Multi { sounds, .. } => todo.extend(sounds.iter().map(|x| x.0)),
            Instrument::Scatter { sound, .. } => todo.push(*sound),
            Instrument::Wave { .. } => {}
        }
    }
    s.top = top;
    Ok(s)
}

/// Every top-level instrument of the event is held at -60 dB or below (no volume automation
/// replaces it; a modulator - the horn's ADSR - only adds to it): Kunos mute what a car has not
/// got (the MX-5 Cup's horn) that way.
fn muted(a: &Ac1Bank, s: &Sub) -> bool {
    s.top.iter().all(|i| match a.bank.instruments.get(i) {
        Some(it) => {
            let ins = it.inst();
            ins.volume <= -60.0 && !ins.props.iter().any(|p| p.index == 0 && !p.curves.is_empty())
        }
        None => true,
    })
}

fn is_nested(bk: &Bank, id: Guid) -> bool {
    bk.instruments.values().any(|i| match i {
        Instrument::Multi { sounds, .. } => sounds.iter().any(|x| x.0 == id),
        Instrument::Scatter { sound, .. } => *sound == id,
        _ => false,
    })
}

/// An AC1 effect as the in-house writer can build it, or None (dropped, noted): FMOD 1.08 shipped
/// several FMOD effects as plugins (built in since 2.0); automation without a known Studio mapping
/// keeps the effect at its set value.
fn writable(e: Effect, notes: &mut Vec<String>, role: &str) -> Option<Effect> {
    use super::bankwrite::effects;
    let e = match e {
        Effect::Plugin { id, ident, params, props } => {
            let f = |i: usize| match params.get(i) {
                Some(br::PVal::F(v)) => Some(*v),
                _ => None,
            };
            match ident.as_str() {
                "FMOD Distance Filter" => Effect::Plugin { id, ident, params, props },
                "FMOD Lowpass Simple" => Effect::Builtin { id, dsp: 20, params: vec![br::PVal::F(f(0).unwrap_or(22000.0))], props },
                "FMOD Gain" => Effect::Builtin { id, dsp: 7, params: vec![br::PVal::F(f(0).unwrap_or(0.0)), br::PVal::D(Vec::new())], props },
                "FMOD Highpass Simple" => Effect::Builtin { id, dsp: 26, params: vec![br::PVal::F(f(0).unwrap_or(10.0))], props },
                // 1.08's pitch shifter plugin = the built-in pitch shift DSP (pitch, FFT size, overlap, max channels;
                // AC1 plays it: the Hellcat's engines at 1.27), held to 2.03's ranges
                "FMOD Pitch Shifter" => {
                    let (p, n) = (f(0).unwrap_or(1.0), f(1).unwrap_or(1024.0));
                    if !(0.5..=2.0).contains(&p) || !(256.0..=4096.0).contains(&n) {
                        notes.push(format!("sound: {role}: pitch shifter {p} / FFT {n} held to [0.5, 2] / [256, 4096]"));
                    }
                    Effect::Builtin { id, dsp: 13, params: vec![br::PVal::F(p.clamp(0.5, 2.0)), br::PVal::F(n.clamp(256.0, 4096.0)), br::PVal::F(f(2).unwrap_or(4.0)),
                        br::PVal::F(f(3).unwrap_or(0.0))], props }
                }
                // 1.08's tremolo plugin = the built-in tremolo DSP (same 8 parameters), held to the 2.03 ranges
                "FMOD Tremolo" => {
                    const R: [(f32, f32, f32); 8] = [(0.1, 20.0, 5.0), (0.0, 1.0, 1.0), (0.0, 1.0, 0.0), (-1.0, 1.0, 0.0), (0.0, 1.0, 0.5),
                        (0.0, 1.0, 0.0), (0.0, 1.0, 0.0), (-1.0, 1.0, 0.0)];
                    let mut ps = Vec::new();
                    for (i, (lo, hi, d)) in R.iter().enumerate() {
                        let v = f(i).unwrap_or(*d);
                        if v < *lo || v > *hi {
                            notes.push(format!("sound: {role}: tremolo parameter {i} = {v} held to [{lo}, {hi}]"));
                        }
                        ps.push(br::PVal::F(v.clamp(*lo, *hi)));
                    }
                    // its automation (the Hobson's transmission: the rate by throttle) carries over where the
                    // writer has a mapping (the frequency, held to 2.03's range); modulators on it do not
                    if props.iter().any(|p| !p.mods.is_empty()) {
                        notes.push(format!("sound: {role}: a modulator on the tremolo is left out"));
                    }
                    let props = props.into_iter().map(|p| Prop { mods: Vec::new(), ..p }).collect();
                    Effect::Builtin { id, dsp: 22, params: ps, props }
                }
                _ => {
                    notes.push(format!("sound: {role}: AC1 effect {ident} has no counterpart in the writer - left out"));
                    return None;
                }
            }
        }
        x => x,
    };
    let class = match &e {
        Effect::Builtin { dsp: 27, params, .. } => {
            if matches!(params.get(17), Some(br::PVal::F(v)) if *v == 1.0) { "SpatialiserEffect" } else { "MixerBusPanner" }
        }
        Effect::Builtin { dsp, .. } => match effects::class_of_dsp(*dsp) {
            Some(c) => c,
            None => {
                notes.push(format!("sound: {role}: AC1 effect (DSP type {dsp}) has no counterpart in the writer - left out"));
                return None;
            }
        },
        Effect::Plugin { .. } => "PluginEffect",
        Effect::Send { .. } => "MixerSend",
    };
    let keep = |p: &Prop| (p.curves.is_empty() && p.mods.is_empty()) || effects::mapping(class, p.index).is_some();
    let fix = |props: Vec<Prop>, notes: &mut Vec<String>| -> Vec<Prop> {
        let (k, d): (Vec<Prop>, Vec<Prop>) = props.into_iter().partition(keep);
        for p in d {
            notes.push(format!("sound: {role}: automation of {class} parameter {} has no known mapping - held at its value", p.index));
        }
        k
    };
    Some(match e {
        Effect::Builtin { id, dsp, params, props } => Effect::Builtin { id, dsp, params, props: fix(props, notes) },
        Effect::Plugin { id, ident, params, props } => Effect::Plugin { id, ident, params, props: fix(props, notes) },
        Effect::Send { id, ret, level, props } => Effect::Send { id, ret, level, props: fix(props, notes) },
    })
}

/// A timeline volume ramp (fader-mapped `m0` -> `m1` over `span` ms, curve shape `shape`) as an AHDSR hold
/// and a decay to -80 dB (ms). The ramp's fader value is m0 + (m1 - m0) u^p, u = t / span, p = e^(2.77 shape)
/// (OURS: fitted to AC1 1.08 renders of the R8 / Lotus / SF15-T backfires, shape 0.42: -1 dB at 0.5 s, -5 dB at
/// 1 s of a 1.84 s ramp).
fn ramp_as_decay(m0: f32, m1: f32, shape: f32, span: f32) -> (f32, f32) {
    let p = (2.77 * shape).exp();
    let db = |u: f32| super::ac1bank::fader_db(m0 + (m1 - m0) * u.powf(p)) - super::ac1bank::fader_db(m0);
    let at = |lvl: f32| (0..=1000).map(|k| k as f32 / 1000.0).find(|u| db(*u) <= lvl).map(|u| u * span);
    match (at(-1.0), at(-20.0)) {
        (Some(t1), Some(t20)) if t20 > t1 => (t1, (t20 - t1) * 79.0 / 19.0),
        _ => (0.0, span),
    }
}

/// An instrument fade-out (linear gain y0 -> y1 over `span` ms, bent by `shape` as Studio bends it:
/// y0 + (y1 - y0) u^(16^shape)) as an AHDSR hold + decay, the way ramp_as_decay does a fader ramp.
fn fade_as_decay(y0: f32, y1: f32, shape: f32, span: f32) -> (f32, f32) {
    let g = |u: f32| y0 + (y1 - y0) * u.powf(16f32.powf(shape));
    let db = |u: f32| 20.0 * (g(u).max(1e-4) / y0.max(1e-4)).log10();
    let at = |lvl: f32| (0..=1000).map(|k| k as f32 / 1000.0).find(|u| db(*u) <= lvl).map(|u| u * span);
    match (at(-1.0), at(-20.0)) {
        (Some(t1), Some(t20)) if t20 > t1 => (t1, (t20 - t1) * 79.0 / 19.0),
        _ => (0.0, span),
    }
}

/// The modulators the writer builds: ADSR on volume (instruments and buses), randomizers on an
/// instrument's pitch or start offset and on an event master's pitch (AC1 backfires). Others are left
/// out (noted). `inst`: an instrument; `master`: an event master bus.
fn keep_mods(props: &[Prop], mods: &BTreeMap<Guid, Modu>, inst: bool, master: bool, notes: &mut Vec<String>, role: &str) -> Vec<Prop> {
    props.iter().map(|p| {
        let mut q = p.clone();
        q.mods.retain(|m| {
            let ok = mods.get(m).map(|mo| match (mo.typ, p.index) {
                (0, 0) => true,
                (0, 1) => inst,
                (1, 0) => true,
                (1, 1 | 11) => inst || (master && p.index == 1),
                _ => false,
            }).unwrap_or(false);
            if !ok {
                notes.push(format!("sound: {role}: a modulator (type {}) on property {} is left out", mods.get(m).map(|x| x.typ).unwrap_or(99), p.index));
            }
            ok
        });
        q
    }).collect()
}

/// Does a sound of `secs` play more than once in its `region` of a timeline loop of `period`, leaving no gap?
fn repeats(region: f32, period: f32, secs: f32) -> bool {
    secs > 0.0 && region > 1.05 * secs && region > 0.95 * period
}

/// The parameters a code tests.
fn code_params(code: &[u8]) -> Vec<Guid> {
    let mut v = Vec::new();
    let mut i = 0;
    while i + 4 <= code.len() {
        let t = u32::from_le_bytes(code[i..i + 4].try_into().unwrap());
        i += 4;
        if t == 0x11 && i + 28 <= code.len() {
            v.push(Guid(code[i..i + 16].try_into().unwrap()));
            i += 28;
        }
    }
    v
}

fn term(gp: &Guid, tag: u32, lo: f32, hi: f32) -> Vec<u8> {
    let mut v = 0x11u32.to_le_bytes().to_vec();
    v.extend_from_slice(&gp.0);
    v.extend_from_slice(&tag.to_le_bytes());
    v.extend_from_slice(&lo.to_le_bytes());
    v.extend_from_slice(&hi.to_le_bytes());
    v
}

fn inst_mut(i: &mut Instrument) -> &mut br::Inst {
    match i {
        Instrument::Wave { inst, .. } | Instrument::Multi { inst, .. } | Instrument::Scatter { inst, .. } => inst,
    }
}

/// One output event under construction (AC1 ids; parameters already the game's where mapped).
struct Work<'a> {
    a: &'a Ac1Bank,
    s: Sub,
    /// instrument edits
    insts: BTreeMap<Guid, Instrument>,
    buses: BTreeMap<Guid, br::Bus>,
    curves: BTreeMap<Guid, Curve>,
    curve_param: HashMap<Guid, Guid>,
    timeline: br::Timeline,
    extra_insts: Vec<Guid>,
    /// buses merged in from another AC1 event (now group buses of this one)
    extra_buses: Vec<Guid>,
}

/// How one-shot instruments move onto a game parameter's sheet.
#[derive(Clone)]
struct Trigger {
    /// (parameter, lo, hi, parameter maximum for the end-tag rule)
    sheet: (Guid, f32, f32, f32),
    extra: Vec<u8>,
    looping: bool,
    prob: Option<f32>,
}

/// OURS: the level a converted engine is set to - loudness (LUFS, ungated K-weighted) of a 1000 rpm ->
/// limiter sweep at full throttle (exterior 6 m behind, interior 1 m): the stock cars' median RMS on this
/// sweep (-15.6 / -17.2 dBFS) + their median LUFS - RMS on one render each (+2.19 / +2.13, 75 cars;
/// docs/FMOD_BANK.md, section 13). K-weighting keeps a bright engine from reading quieter than it sounds.
const TARGET_EXT: f32 = -13.4;
const TARGET_INT: f32 = -15.1;

/// Above this a PCM16 car bank is written as Vorbis (OURS: stock car banks are 2-20 MB of Vorbis).
const PCM_LIMIT: usize = 96 << 20;

/// The level shots: exterior 6 m behind the car, interior 1 m, full-throttle rpm sweep.
fn level_shots<'a>(ext: &'a str, int: &'a str, lim: f32) -> Vec<super::render::Shot<'a>> {
    let mk = |e: &'a str, d: f32| super::render::Shot { event: e, distance: d, secs: 8.0,
        ramps: vec![("rpms", 1000.0, lim), ("throttle_position", 1.0, 1.0), ("ignition", 2.0, 2.0), ("starter", 2.0, 2.0)] };
    // + the limiter held at full throttle (2 s): checked against the sweep, not set from it
    let hold = |e: &'a str, d: f32| super::render::Shot { event: e, distance: d, secs: 2.0,
        ramps: vec![("rpms", lim, lim), ("limiter", 1.0, 1.0), ("throttle_position", 1.0, 1.0), ("ignition", 2.0, 2.0), ("starter", 2.0, 2.0)] };
    vec![mk(ext, 6.0), mk(int, 1.0), hold(ext, 6.0), hold(int, 1.0)]
}

/// OURS: the horn's level - loudness (LUFS) of the horn held 2 s, 6 m behind the car: the stock cars'
/// (19 measured: -11.1..-10.0, median -10.9; they share one level). AC1 horns sit anywhere from 10 dB
/// under to 11 dB over their engine (the M3 G80's clipped), so the horn is set to the stock level, not
/// kept at its AC1 balance.
const TARGET_HORN: f32 = -10.9;

fn horn_shot(e: &str) -> super::render::Shot<'_> {
    super::render::Shot { event: e, distance: 6.0, secs: 2.0, ramps: vec![("horn_sound", 1.0, 1.0)] }
}

/// AC1's mixer (content\sfx\common.bank, FMOD 1.08): the group bus each car event's mixer input
/// feeds on almost every car (event leaf, bus, volume in dB; all of them feed the master bus at
/// 0 dB), and the master itself. Of 422 installed car banks, 5-10 % route an event straight to the
/// master instead (the Hobson's transmission: 11.5 dB over the usual), so the role levels (fitted to
/// the usual routing) move by the difference.
const AC1_BUSES: [(&str, &str, f32); 11] = [
    ("engine_ext", "5206e42b-ae8f-49f6-b059-d613b2947b49", -4.0),
    ("engine_int", "db9dca15-49f5-4c00-93ca-e76ccaf1160e", -3.0),
    ("limiter", "37b936f8-165c-484d-a2f5-d06ae99a0822", -6.5),
    ("gear_int", "f09ce222-1e68-42a9-9e16-fcb45004fcb3", -9.0),
    ("gear_ext", "c9a0a35d-dcc0-4002-ae01-5487466de9f8", -10.0),
    ("turbo", "35927822-c7cf-43ab-b6a2-447a4386450e", -10.5),
    ("transmission", "dba03e3d-9c12-43da-a5b9-9c79b7673c7f", -11.5),
    ("backfire_int", "477be05a-5cbd-468a-b1d8-637af58bba28", -7.5),
    ("backfire_ext", "9e2b6406-bcd0-4f61-92a5-b3e5d68d4b97", -4.0),
    ("horn", "c89669bc-901a-4b52-91b7-46a85014ee0d", -7.5),
    ("", "08f6ba78-f576-4f9f-a232-47657d5fec19", 0.0),
];

/// How much louder AC1 plays the event (leaf name) through `out` than through its usual bus
/// (None: a bus outside AC1's mixer, or an event without a usual bus).
fn ac1_bus_offset(leaf: &str, out: Guid) -> Option<f32> {
    let vol = |g: Guid| AC1_BUSES.iter().find(|b| Guid::parse(b.1) == Some(g)).map(|b| b.2);
    let usual = AC1_BUSES.iter().find(|b| !b.0.is_empty() && b.0 == leaf)?.2;
    Some(vol(out)? - usual)
}

/// OURS: the converted engines' peak catcher: an FMOD compressor at these thresholds (dBFS; exterior,
/// interior), ratio 50:1, 0.1 ms attack, 50 ms release, after the event's level offset; `PEAK_CATCHER`
/// seeds its id. Behind the exterior the game's engine bus and the stereo fold-down add up to 7 dB of
/// peak (the 350Z's held limiter still clipped 2,279 samples at -4 dBFS, 4 at -8 dBFS, 1.8 dB of
/// loudness off); the interior needs less (the M3 G80 clips 27 samples at -2, none at -4; the MGA's
/// held limiter loses 0.8 dB at -2, 2.7 dB at -4, 6.6 dB at -8).
const PEAK_CEILING: (f32, f32) = (-8.0, -2.0);
const PEAK_CATCHER: &str = "{6a1f4c2e-8d3b-4e57-9c1a-2b7f0e5d9a43}";

/// AC1's engine_ext bus compressor (content\sfx\common.bank: threshold dB, ratio, attack / release
/// ms; pre-fader). `AC1_ENGINE_COMPRESSOR` seeds its id on a converted engine.
const AC1_ENGINE_COMP: (f32, f32, f32, f32) = (-6.0, 2.5, 50.0, 200.0);
const AC1_ENGINE_COMPRESSOR: &str = "{3d9b7e15-62c4-4f0a-8b1e-7c5a2f9d0e64}";

/// OURS: how far a held limiter may sit over the sweep target (LU). Stock limiters sit a median
/// 1.9 dB over their sweep and 7.7 dB at most; an AC1 limiter louder than this would clip the mix.
const LIMITER_HEADROOM: f32 = 6.0;

/// A measured loudness on a 0.1 LU grid (well under the 0.5 LU the fit stops at).
fn quantize_level(v: f32) -> f32 {
    ((v as f64 * 10.0).round() / 10.0) as f32
}

/// Convert the AC1 car's sounds: build, measure the engine level through the game's runtime,
/// rebuild at the target level.
pub fn build(car_dir: &Path, o: &Opts) -> Result<Built> {
    let src_bank = open_source(car_dir)?;
    let gm = game(&o.content)?;
    let cd = car_data(car_dir);
    let q = match o.vorbis {
        Some(q) => q,
        None => (src_bank.ac1.codec == super::fsb5::MODE_VORBIS).then_some(0.8),
    };
    let mut gains: HashMap<Role, f32> = Role::ALL.iter().map(|r| (*r, r.gain())).collect();
    let game_dir = game_dir_of(&o.content).unwrap_or_default();
    let lim = o.limiter.unwrap_or(7000.0);
    let master = mkfmod::Src::open(&o.content)?;
    let (ms, mb) = (master.bank("master_bank.strings.bank")?, master.bank("master_bank.bank")?);
    let mut level_note = String::from("level: not measured");
    let mut horn_note = String::new();
    // dB on the merged AC1 limiter of each engine event (<= 0)
    let mut lim_trim: HashMap<Role, f32> = HashMap::default();
    if game_dir.join("fmodstudio.dll").is_file() {
        for round in 0..3 {
            let b = pass(&src_bank, &gm, o, &cd, &gains, &lim_trim, None)?;
            let ext = b.events.iter().find(|e| e.0 == Role::EngineExt).map(|e| e.1.clone());
            let int = b.events.iter().find(|e| e.0 == Role::EngineInt).map(|e| e.1.clone());
            let (e, i) = (ext.clone().or(int.clone()), int.clone().or(ext.clone()));
            let (Some(e), Some(i)) = (e, i) else { break };
            let horn = b.events.iter().find(|e| e.0 == Role::Horn).map(|e| e.1.clone());
            let mut shots = level_shots(&e, &i, lim);
            if let Some(h) = &horn {
                shots.push(horn_shot(h));
            }
            let lv = match super::render::loudness(&game_dir, &[&ms, &mb, &b.strings, &b.bank], &shots, &o.work.join("level")) {
                Ok(v) => v,
                Err(err) => {
                    level_note = format!("level: render failed ({err:#}) - fixed role gains");
                    break;
                }
            };
            // the levels go into the bank: on a 0.1 LU grid, so the last bits of FMOD's float mix
            // (its SIMD path differs between CPUs) do not change the bytes
            let lv: Vec<f32> = lv.iter().map(|v| quantize_level(*v)).collect();
            // a silent sweep (an engine that needs parameters the game does not set) is left alone; the
            // other engine event still gets its level
            let offset = |target: f32, v: f32| if v < -60.0 { 0.0 } else { (target - v).clamp(-30.0, 30.0) };
            let (de, di) = (offset(TARGET_EXT, lv[0]), offset(TARGET_INT, lv[1]));
            // the horn on its own target (a silent render leaves it at its offset from engine_ext)
            let dh = match lv.get(4) {
                Some(h) if *h > -60.0 => Some((TARGET_HORN - h).clamp(-30.0, 30.0)),
                _ => None,
            };
            if let Some(h) = lv.get(4) {
                horn_note = format!(", horn {h:.1} LUFS (target {TARGET_HORN})");
            }
            // the held limiter, once this round's offset is on, over the headroom: the AC1 limiter
            // layer comes down (not the engine)
            let merged = |r: Role| b.notes.iter().any(|n| n.contains(&format!("{}: + AC1 limiter", r.name())));
            let xe = if merged(Role::EngineExt) { lv[2] + de - (TARGET_EXT + LIMITER_HEADROOM) } else { f32::MIN };
            let xi = if merged(Role::EngineInt) { lv[3] + di - (TARGET_INT + LIMITER_HEADROOM) } else { f32::MIN };
            let mut lim_move = false;
            for (r, x) in [(Role::EngineExt, xe), (Role::EngineInt, xi)] {
                let t = lim_trim.entry(r).or_insert(0.0);
                let nt = (*t - x).clamp(-30.0, 0.0);
                lim_move |= (nt - *t).abs() >= 0.5;
                *t = nt;
            }
            level_note = format!("level: engine ext {:.1} LUFS, int {:.1} LUFS (target {TARGET_EXT} / {TARGET_INT}), limiter {:.1} / {:.1} LUFS (trim {:+.1} / {:+.1}), after round {}",
                lv[0], lv[1], lv[2], lv[3], lim_trim[&Role::EngineExt], lim_trim[&Role::EngineInt], round);
            if std::env::var_os("ACECONV_SOUND_DEBUG").is_some() {
                eprintln!("level round {round}: gains ext {:+.1} int {:+.1} -> {:.1} / {:.1}", gains[&Role::EngineExt], gains[&Role::EngineInt], lv[0], lv[1]);
            }
            let quiet: Vec<&str> = [("ext", lv[0]), ("int", lv[1])].iter().filter(|x| x.1 < -60.0).map(|x| x.0).collect();
            if !quiet.is_empty() {
                level_note += &format!(" - engine {} too quiet to set, AC1's own level kept", quiet.join(" and "));
            }
            if de.abs() < 0.5 && di.abs() < 0.5 && dh.map(|x| x.abs() < 0.5).unwrap_or(true) && !lim_move {
                break;
            }
            if quiet.len() == 2 {
                gains = Role::ALL.iter().map(|r| (*r, r.gain())).collect();
                break;
            }
            for (r, g) in gains.iter_mut() {
                *g += match r {
                    Role::EngineInt if int.is_some() => di,
                    Role::Horn if dh.is_some() => dh.unwrap(),
                    _ => de,
                };
            }
            let _ = std::fs::remove_dir_all(o.work.join("level"));
        }
    }
    let mut b = pass(&src_bank, &gm, o, &cd, &gains, &lim_trim, q)?;
    // OURS: a PCM16 bank this large costs the game that much memory per car: Vorbis (the game's
    // own codec) unless a codec was asked for
    if q.is_none() && o.vorbis.is_none() && b.bank.len() > PCM_LIMIT {
        let mb = b.bank.len() >> 20;
        b = pass(&src_bank, &gm, o, &cd, &gains, &lim_trim, Some(0.8))?;
        b.notes.push(format!("sound: PCM16 would be {mb} MB - Vorbis"));
    }
    b.notes.push(format!("sound: {level_note}{horn_note}; gains {}", Role::ALL.iter().map(|r| format!("{} {:+.1}", r.name(), gains[r])).collect::<Vec<_>>().join(", ")));
    Ok(b)
}

fn pass(src_bank: &Source, gm: &Game, o: &Opts, cd: &CarData, gains: &HashMap<Role, f32>, lim_trim: &HashMap<Role, f32>, q: Option<f32>) -> Result<Built> {
    let a = &src_bank.ac1;
    let mut notes: Vec<String> = src_bank.notes.clone();
    // AC1 events by leaf name
    let mut by_leaf: HashMap<String, Guid> = HashMap::default();
    for (p, g) in &src_bank.paths {
        by_leaf.entry(p.rsplit('/').next().unwrap_or("").to_lowercase()).or_insert(*g);
    }
    // the AC1 mixer bus an event leaf plays through, against its usual one (dB)
    let bus_off = |leaf: &str| -> f32 {
        let Some(e) = by_leaf.get(leaf).and_then(|g| a.bank.events.get(g)) else { return 0.0 };
        let out = a.bank.buses.get(&e.mixer_input).map(|b| b.output).unwrap_or(Guid::ZERO);
        ac1_bus_offset(leaf, out).unwrap_or(0.0)
    };
    let silent = |ev: Guid| -> Result<bool> {
        let s = collect(a, ev)?;
        let e = &a.bank.events[&ev];
        let master_vol = a.bank.buses.get(&e.master_bus).map(|b| b.volume).unwrap_or(0.0);
        Ok(s.top.is_empty() || s.insts.is_empty() || master_vol <= -60.0 || muted(a, &s))
    };
    // a car whose CSP script plays its engine (the T180 family: graphics.lua starts /cars/<id>/engine_custom
    // with rpms and throttle, engine_ext / engine_int left empty) has a standard engine event under that
    // name: it stands in for both
    let custom = match (by_leaf.get("engine_ext").or(by_leaf.get("engine_int")), by_leaf.get("engine_custom")) {
        (Some(x), Some(c)) if silent(*x)? && !silent(*c)? => Some(*c),
        _ => None,
    };
    // roles levelled with engine_ext keep their offset from it
    let ext_off = match custom {
        Some(c) => {
            let out = a.bank.events.get(&c).and_then(|e| a.bank.buses.get(&e.mixer_input)).map(|b| b.output).unwrap_or(Guid::ZERO);
            ac1_bus_offset("engine_ext", out).unwrap_or(0.0)
        }
        None if by_leaf.contains_key("engine_ext") => bus_off("engine_ext"),
        None => bus_off("engine_int"),
    };
    // AC1 parameter -> game parameter
    let mut pmap: HashMap<Guid, Guid> = HashMap::default();
    for p in a.bank.params.values() {
        if let Some(n) = evo_name(p) {
            match gm.by_name.get(n) {
                Some(gp) => {
                    pmap.insert(p.id, *gp);
                }
                None => notes.push(format!("sound: the game has no parameter {n} (for AC1 {}) - kept local", p.name)),
            }
        }
    }
    // AC1 seek speeds: a 1.08 parameter is the event's own and can smooth itself (the M3 G80's rpms:
    // 75000 /s; Kunos' backfire throttle: 2.5 /s); the game's parameter of the same meaning does not.
    // Such a parameter becomes a follower: a built-in parameter whose cursor follows the game's,
    // through AC1's seek modulator - the construction the game's own banks use for
    // throttle_position_dn_rate. A follower also carries a unit change: the game's boost is the
    // summed boost over the largest turbo's cap (2 for twin turbos at full boost), AC1's ends at 1
    // (Kunos' turbo events span 0 .. 1 or 1.5 whatever the bar), so AC1 boost = game boost / scale.
    // The one-shot roles (backfire, gearbox, horn) do without: AC1 starts a fresh instance per pop
    // or shift, its cursors at the current values, with no seek behind them (a follower would play a
    // lift's pop at full throttle's volume). drivetrain_speed changes units the same way: AC1 sends km/h
    // (Kunos' sheets span 0 .. 350), the game the driven wheels' spin in rad/s (FMOD range 0 .. 300), so
    // AC1 = game x 3.6 r (read as km/h, the R8's transmission whine, autopitched on it, played 2.1 semitones flat).
    let plain = pmap.clone();
    let mut follow: HashMap<Guid, (Guid, f32)> = HashMap::default(); // follower -> (game parameter, game units per AC1 unit)
    for p in a.bank.params.values() {
        let Some(gp) = pmap.get(&p.id).copied() else { continue };
        let speed = a.seek.get(&p.id).and_then(|sk| sk.data.get(4..8)).map(|b| f32::from_le_bytes(b.try_into().unwrap())).unwrap_or(0.0);
        let scale = match evo_name(p) {
            Some("boost") => cd.boost_scale,
            Some("drivetrain_speed") => 1.0 / cd.drive_kmh,
            _ => 1.0,
        };
        // faster than the whole range in 50 ms: as good as instant
        let seeks = speed > 0.0 && speed < 20.0 * (p.max - p.min).abs();
        // AC1 holds a parameter at its maximum, the game's rpms go on to 25000: past the last sheet the
        // engine fell silent (a Maxima's sheets end at 7500 rpm, its limiter is at 9000)
        let past = evo_name(p) == Some("rpms") && o.limiter.is_some_and(|l| l > p.max);
        if seeks || past || (scale - 1.0).abs() > 1e-3 {
            let fid = seeded(&o.car_id, "follow", &p.id);
            follow.insert(fid, (gp, scale));
            pmap.insert(p.id, fid);
        }
    }
    // the turbine of a car whose script plays it (the T180s' jets: event `turbine`, started by
    // graphics.lua with rpm, throttle, afterburner) where the car's turbo event is empty: the game's
    // turbo slot plays it. The game knows no turbine, so the throttle works it - idling at 8000 rpm,
    // 18400 at full gas (their physics script's own two ends), up in some three seconds and down as
    // slowly through a seek modulator, the loudness in half a second. Its afterburner and damage
    // layers stay at 0
    let turbine = match (by_leaf.get("turbo"), by_leaf.get("turbine")) {
        (t, Some(j)) if t.map(|t| silent(*t)).transpose()?.unwrap_or(true) && !silent(*j)? => Some(*j),
        _ => None,
    };
    let mut bend: HashMap<Guid, ([(f32, f32); 2], f32)> = HashMap::default(); // follower -> (gas, AC1 value) ends, AC1 units a second
    if let (Some(j), Some(tp)) = (turbine, gm.by_name.get("throttle_position").copied()) {
        let own = &a.bank.events[&j].pinst;
        for p in a.bank.params.values().filter(|p| own.iter().any(|i| i.xor(&j) == p.id)) {
            let b = match p.name.as_str() {
                "rpm" => ([(0.0, 8000f32.min(p.max)), (1.0, 18400f32.min(p.max))], 3500.0),
                "throttle" => ([(0.0, 0.0), (1.0, 1.0)], 2.0),
                _ => continue,
            };
            let fid = seeded(&o.car_id, "follow", &p.id);
            follow.insert(fid, (tp, 1.0));
            bend.insert(fid, b);
            pmap.insert(p.id, fid);
        }
    }
    let gpar = |n: &str| -> Result<Guid> { gm.by_name.get(n).copied().ok_or_else(|| anyhow!("the game has no parameter {n} (game update?)")) };
    let pmax = |gp: &Guid| -> f32 {
        gm.params.params.get(gp).map(|d| if d.p.flags & 8 != 0 { d.p.max + 1.0 } else { d.p.max }).unwrap_or(1.0)
    };
    let mut out = Bank { id: seeded(&o.car_id, "bank", &a.bank.id), maps: a.bank.maps.clone(), ..Default::default() };
    let mut out_params: BTreeMap<Guid, ParamDef> = BTreeMap::new();
    let mut out_curve_param: HashMap<Guid, Guid> = HashMap::default();
    let mut events: Vec<(Guid, String, String)> = Vec::new();
    let mut built: Vec<(Role, String)> = Vec::new();
    let keep: BTreeSet<Guid> = gm.params.params.keys().copied().chain(gm.bus.values().copied()).collect();
    for role in Role::ALL {
        let own = role.sources().iter().find_map(|n| by_leaf.get(*n).map(|g| (*n, *g)));
        let Some((mut leaf, mut ev)) = own.or(turbine.filter(|_| role == Role::Turbo).map(|j| ("turbine", j))) else { continue };
        if let Some(j) = turbine.filter(|_| role == Role::Turbo) {
            notes.push(format!("sound: turbo from {} (the car's script plays it), on the throttle", src_bank.names[&j]));
            (leaf, ev) = ("turbine", j);
        } else if silent(ev)? {
            match custom.filter(|_| matches!(role, Role::EngineExt | Role::EngineInt)) {
                Some(c) => {
                    notes.push(format!("sound: AC1 {} is silent - {} from {} (the car's script plays it)", src_bank.names[&ev], role.name(), src_bank.names[&c]));
                    (leaf, ev) = ("engine_custom", c);
                }
                _ => {
                    notes.push(format!("sound: AC1 {} is silent (no instruments or muted) - the game's {} stays", src_bank.names[&ev], role.name()));
                    continue;
                }
            }
        }
        let s = collect(a, ev)?;
        let e = &a.bank.events[&ev];
        let bus_out = *gm.bus.get(role.template()).ok_or_else(|| anyhow!("no game bus for {}", role.name()))?;
        let mut w = Work { a, insts: s.insts.iter().map(|i| (*i, a.bank.instruments[i].clone())).collect(),
            buses: s.buses.iter().map(|b| (*b, a.bank.buses[b].clone())).collect(),
            curves: s.curves.iter().filter_map(|c| a.bank.curves.get(c).map(|x| (*c, x.clone()))).collect(),
            curve_param: s.curves.iter().filter_map(|c| a.curve_param.get(c).map(|p| (*c, *p))).collect(),
            timeline: a.bank.timelines.get(&e.timeline).cloned().unwrap_or(br::Timeline { id: e.timeline, insts: vec![], markers: vec![], trans: vec![] }),
            extra_insts: Vec::new(), extra_buses: Vec::new(), s };
        // the event's mixer input feeds the game's bus for the role
        if let Some(mi) = w.buses.get_mut(&e.mixer_input) {
            mi.output = bus_out;
        }
        // role restructuring
        match role {
            Role::GearBox => {
                let (up, dn) = (gpar("gear_up")?, gpar("gear_dn")?);
                let top = w.s.top.clone();
                for i in top {
                    let (is_up, is_dn) = match a.sheet.get(&i) {
                        Some((gp, lo, len)) if a.bank.params.get(gp).map(|p| p.name == "state").unwrap_or(false) => (lo + len > 0.5, *lo < 0.5),
                        _ => (true, true),
                    };
                    let mk = |p: Guid| Trigger { sheet: (p, 0.5, 1.0, pmax(&p)), extra: vec![], looping: false, prob: None };
                    match (is_up, is_dn) {
                        (true, true) => {
                            w.retrigger(i, &mk(up));
                            let c = w.clone_inst(i, &o.car_id)?;
                            w.retrigger(c, &mk(dn));
                        }
                        (true, false) => w.retrigger(i, &mk(up)),
                        (false, true) => w.retrigger(i, &mk(dn)),
                        _ => {}
                    }
                }
            }
            Role::Backfire => {
                let tp = gpar("throttle_position")?;
                let rp = gpar("rpms")?;
                let t = match cd.backfire {
                    // AC1 sounds.ini [BACKFIRE]: a pop when the gas falls to MAXGAS or below between MINRPM
                    // and MAXRPM; how often is the event's own business (its instruments' probabilities)
                    Some((maxgas, lo, hi, _)) => {
                        let extra = term(&rp, 0x5020, lo.round(), hi.min(pmax(&rp)).max(lo.round()));
                        Trigger { sheet: (tp, 0.0, (maxgas + 0.001).min(pmax(&tp)), pmax(&tp)), extra, looping: false, prob: None }
                    }
                    // OURS: pops when the throttle closes from above 25 % at more than half the limiter rpm, 60 % of the time
                    None => {
                        let lim = o.limiter.unwrap_or(7000.0);
                        let extra = term(&rp, 0x5020, (lim * 0.5).round(), pmax(&rp));
                        Trigger { sheet: (tp, 0.0, 0.25, pmax(&tp)), extra, looping: false, prob: Some(60.0) }
                    }
                };
                for i in w.s.top.clone() {
                    w.retrigger(i, &t);
                }
            }
            Role::Horn => {
                let hs = gpar("horn_sound")?;
                let t = Trigger { sheet: (hs, 1.0, 2.0, pmax(&hs)), extra: vec![], looping: true, prob: None };
                for i in w.s.top.clone() {
                    w.retrigger(i, &t);
                }
            }
            Role::EngineInt | Role::EngineExt => {
                // AC1 starts its limiter event on the limiter; the game raises `limiter` on the engine events
                if let Some(lv) = by_leaf.get("limiter").copied() {
                    let ls = collect(a, lv)?;
                    let lm = a.bank.buses.get(&a.bank.events[&lv].master_bus).map(|b| b.volume).unwrap_or(0.0);
                    if !ls.top.is_empty() && !ls.insts.is_empty() && lm > -60.0 {
                        let lp = gpar("limiter")?;
                        let t = Trigger { sheet: (lp, 0.5, 1.0, pmax(&lp)), extra: vec![], looping: true, prob: None };
                        let ts = Trigger { looping: false, ..t.clone() };
                        let lt = a.bank.timelines.get(&a.bank.events[&lv].timeline);
                        let own: Vec<Guid> = w.s.top.clone();
                        let n = w.merge(lv, ls, e.master_bus);
                        let mut n_sc = 0;
                        for i in n {
                            match lt.and_then(|lt| w.scatter(i, lt, &o.car_id)) {
                                Some(s) => {
                                    w.retrigger(s, &ts);
                                    n_sc += 1;
                                }
                                None => w.retrigger(i, &t),
                            }
                        }
                        if n_sc > 0 {
                            notes.push(format!("sound: {}: the AC1 limiter's timeline loop kept as {n_sc} scatterer(s)", role.name()));
                        }
                        // the level pass's limiter trim, on the limiter's own (now group) bus
                        let lmb = a.bank.events[&lv].master_bus;
                        if let Some(t) = lim_trim.get(&role).copied().filter(|t| *t < 0.0) {
                            w.gain(lmb, t);
                            // and the engine's own layers under it by as much, on the limiter parameter:
                            // AC1 plays its limiter over the running engine (the 350Z's 8.8 dB over it),
                            // the limiter's bounce dips down to the engine - trimmed alone, the engine
                            // fills them (bounce 9.9 -> 6.7 dB p-p)
                            let mut tops: Vec<Guid> = Vec::new();
                            for i in &own {
                                let Some(mut b) = w.insts.get(i).or(a.bank.instruments.get(i)).map(|x| x.inst().bus) else { continue };
                                for _ in 0..16 {
                                    match w.buses.get(&b).map(|x| x.output) {
                                        Some(o) if o != e.master_bus && b != e.master_bus => b = o,
                                        _ => break,
                                    }
                                }
                                if b != e.master_bus && !tops.contains(&b) {
                                    tops.push(b);
                                }
                            }
                            for b in &tops {
                                w.gate_tag("duck", *b, lp, &[(0.49, 0.0), (0.5, t)], &o.car_id);
                            }
                            if !tops.is_empty() {
                                notes.push(format!("sound: {}: engine layers {t:+.1} dB under the held AC1 limiter (its trim)", role.name()));
                            }
                        }
                        notes.push(format!("sound: {}: + AC1 limiter on the game's limiter parameter", role.name()));
                    }
                }
            }
            _ => {}
        }
        if w.timeline.insts.is_empty() {
            w.timeline.markers.clear();
            w.timeline.trans.clear();
        }
        // OURS: engines are silent when the engine is not turning (AC1 sheets often start at 0 rpm)
        if matches!(role, Role::EngineInt | Role::EngineExt) {
            let rp = gpar("rpms")?;
            w.gate(e.master_bus, rp, &[(0.0, -80.0), (100.0, -80.0), (300.0, 0.0)], &o.car_id);
        }
        // the level offset sits on the event's mixer input (never automated; the runtime caps a bus
        // at +10 dB), any boost beyond that on the master
        let mut g = gains.get(&role).copied().unwrap_or(role.gain());
        if role == Role::Turbo && turbine.is_some() {
            // a jet is no turbo's whistle: in AC1 the Mach 6's is 5 dB under its engine at full
            // gas, 6 m behind (their scripts' own volumes); at a turbo's level it came out 18 under
            g += 13.0;
        }
        // AC1's own mixer bus, where the car routes the event elsewhere than usual (engines and the
        // horn are levelled on their own)
        if !matches!(role, Role::EngineExt | Role::EngineInt | Role::Horn) {
            let d = bus_off(leaf) - ext_off;
            if d != 0.0 {
                notes.push(format!("sound: {}: AC1 mixes it {d:+.1} dB against engine_ext from the usual routing", role.name()));
                g += d;
            }
        }
        // AC1 sounds.ini [BACKFIRE] VOLUME_OUT: the volume AC1 plays its exterior backfire at
        if let (Role::Backfire, Some((_, _, _, v))) = (role, cd.backfire) {
            g += 20.0 * v.log10();
        }
        w.gain(e.mixer_input, g.min(10.0));
        if g > 10.0 {
            w.gain(e.master_bus, g - 10.0);
        }
        // ---- copy out with game parameters and re-seeded ids
        let rn = role.name();
        let car = o.car_id.clone();
        let pm = if matches!(role, Role::Backfire | Role::GearBox | Role::Horn) { &plain } else { &pmap };
        let f = |x: &Guid| -> Guid {
            if x.is_zero() || keep.contains(x) {
                return *x;
            }
            if let Some(p) = pm.get(x) {
                return *p;
            }
            seeded(&car, rn, x)
        };
        let nev = f(&ev);
        let mut used: BTreeSet<Guid> = BTreeSet::new();
        for (c, p) in &w.curve_param {
            out_curve_param.insert(f(c), f(p));
            // timeline automation: the curve follows the event's timeline, not a parameter
            if !a.bank.timelines.contains_key(p) {
                used.insert(f(p));
            }
        }
        for c in w.curves.values() {
            out.curves.insert(f(&c.id), Curve { id: f(&c.id), g2: f(&c.g2), pts: c.pts.clone() });
        }
        // a bus volume curve along the timeline that holds one value is a fixed level (the J8 GTO's
        // turbo: one point at -8.4 dB): it goes onto the bus
        let mut consts: Vec<(Guid, Guid, f32)> = Vec::new();
        for bus in w.buses.values() {
            for c in bus.props.iter().filter(|p| p.index == 0).flat_map(|p| p.curves.iter()) {
                let Some(cv) = w.curves.get(c) else { continue };
                let tl = w.curve_param.get(c).map(|p| a.bank.timelines.contains_key(p)).unwrap_or(false);
                if let Some(v0) = cv.pts.first().map(|p| p.1).filter(|v0| tl && cv.pts.iter().all(|p| p.1 == *v0)) {
                    consts.push((bus.id, *c, super::ac1bank::fader_db(v0)));
                }
            }
        }
        for (b, c, db) in &consts {
            if let Some(bus) = w.buses.get_mut(b) {
                for p in bus.props.iter_mut() {
                    p.curves.retain(|x| x != c);
                }
            }
            w.gain(*b, *db);
        }
        // automation along the event's timeline: the game starts a persistent event (engine, turbo, ...)
        // once, as AC1 does, so its timeline curves (the 812 Superfast's start-up fade-in) are kept on the
        // timeline; a one-shot role's are handled below
        let on_timeline = |c: &Guid| w.curve_param.get(c).map(|p| a.bank.timelines.contains_key(p)).unwrap_or(false);
        // AC1 starts a backfire / gear event per pop or shift, so a volume curve along its timeline is a
        // fade from each start; the game's event is persistent and its instruments trigger on sheets:
        // the fade becomes a volume AHDSR on the instruments under that bus (decay = the curve's span).
        // A curve that holds level before it falls (the 718 Cayman S: 0 dB to 1.7 s, then out in 0.2 s)
        // fades from its last point within 0.5 dB of the start.
        let one_shot = matches!(role, Role::Backfire | Role::GearBox);
        let n_tl = if one_shot { w.curves.keys().filter(|c| on_timeline(c)).count() - consts.len() } else { 0 };
        let mut fades: Vec<(Guid, [f32; 4])> = Vec::new();
        // an instrument's own fade-out along the timeline (property 4, linear gain: the 787B's backfire)
        let mut inst_fades: Vec<(Guid, [f32; 4])> = Vec::new();
        if one_shot {
            for b in w.buses.values() {
                for p in b.props.iter().filter(|p| p.index == 0) {
                    for c in p.curves.iter().filter(|c| on_timeline(c)) {
                        let Some(cv) = w.curves.get(c) else { continue };
                        let db = |m: f32| super::ac1bank::fader_db(m);
                        let falls = cv.pts.windows(2).all(|x| x[1].1 <= x[0].1);
                        let Some(p0) = cv.pts.iter().rev().find(|p| db(p.1) >= db(cv.pts[0].1) - 0.5) else { continue };
                        let Some(p1) = cv.pts.last() else { continue };
                        // positions: timeline samples (48 kHz); values: fader-mapped
                        let (x0, x1) = (p0.0 as f32 / 48.0, p1.0 as f32 / 48.0);
                        if x1 > x0 && (cv.pts.len() == 2 || falls) {
                            // the ramp runs in the fader domain, bent by its shape; the AHDSR decay is a dB
                            // line: hold to the ramp's -1 dB point, then fall at its slope from -1 to -20 dB (OURS)
                            let (m0, m1) = (p0.1, p1.1);
                            let (h, d) = ramp_as_decay(m0, m1, p0.2, x1 - x0);
                            fades.push((b.id, [x0 + h, db(cv.pts[0].1), d, db(m1)]));
                        }
                    }
                }
            }
            for (iid, it) in &w.insts {
                for p in it.inst().props.iter().filter(|p| p.index == 4) {
                    for c in p.curves.iter().filter(|c| on_timeline(c)) {
                        let Some(cv) = w.curves.get(c) else { continue };
                        if let [p0, p1] = cv.pts[..] {
                            let (x0, x1) = (p0.0 as f32 / 48.0, p1.0 as f32 / 48.0);
                            // relative to the instrument's start on the AC1 timeline
                            let st = a.bank.timelines.get(&e.timeline).and_then(|tl| tl.insts.iter().find(|x| x.0 == *iid)).map(|x| x.1 as f32 / 48.0).unwrap_or(0.0);
                            if x1 > x0 && p1.1 < p0.1 {
                                let (h, d) = fade_as_decay(p0.1, p1.1, p0.2, x1 - x0);
                                inst_fades.push((*iid, [(x0 - st).max(0.0) + h, 0.0, d, -80.0]));
                            }
                        }
                    }
                }
            }
        }
        let n_tl = n_tl - fades.len() - inst_fades.len();
        if n_tl > 0 {
            notes.push(format!("sound: {rn}: {n_tl} timeline automation curve(s) left out"));
        }
        if !fades.is_empty() {
            notes.push(format!("sound: {rn}: {} timeline volume fade(s) -> instrument AHDSR (decay {})", fades.len(),
                fades.iter().map(|x| format!("{:.0} ms from {:.1} to {:.0} dB at {:.0} ms", x.1[2], x.1[1], x.1[3], x.1[0])).collect::<Vec<_>>().join(", ")));
        }
        if !inst_fades.is_empty() {
            notes.push(format!("sound: {rn}: {} timeline instrument fade-out(s) -> instrument AHDSR (decay {})", inst_fades.len(),
                inst_fades.iter().map(|x| format!("{:.0} ms at {:.0} ms", x.1[2], x.1[0])).collect::<Vec<_>>().join(", ")));
        }
        let mut n_cut = 0usize;
        let outs: HashMap<Guid, Guid> = w.buses.values().map(|b| (b.id, b.output)).collect();
        let under = |mut bus: Guid, target: Guid| -> bool {
            for _ in 0..16 {
                if bus == target {
                    return true;
                }
                match outs.get(&bus) {
                    Some(o) if !o.is_zero() => bus = *o,
                    _ => return false,
                }
            }
            false
        };
        let fp = |props: &[Prop]| -> Vec<Prop> {
            props.iter().map(|p| Prop { index: p.index, a: p.a, b: p.b, map: p.map, curves: p.curves.iter().filter(|c| !(one_shot && on_timeline(c))).map(&f).collect(),
                mods: p.mods.iter().map(&f).collect() })
                .filter(|p| !(p.curves.is_empty() && p.mods.is_empty()) || props.iter().any(|q| q.index == p.index && q.curves.is_empty() && q.mods.is_empty()))
                .collect()
        };
        let mut kept: BTreeSet<Guid> = BTreeSet::new();
        for x in &w.s.effects {
            let Some(ef) = a.bank.effects.get(x) else { continue };
            // a modulator the bank names but does not hold does nothing in 1.08 either (the Huracan LP610's
            // transmission gain lists three)
            let mut ef = ef.clone();
            match &mut ef {
                Effect::Builtin { props, .. } | Effect::Plugin { props, .. } | Effect::Send { props, .. } => {
                    for p in props.iter_mut() {
                        p.mods.retain(|m| a.bank.mods.contains_key(m));
                    }
                }
            }
            let Some(ef) = writable(ef, &mut notes, rn) else { continue };
            let ne = match ef {
                Effect::Builtin { id, dsp, params, props } => Effect::Builtin { id: f(&id), dsp, params, props: fp(&props) },
                Effect::Plugin { id, ident, params, props } => Effect::Plugin { id: f(&id), ident, params, props: fp(&props) },
                Effect::Send { id, ret, level, props } => Effect::Send { id: f(&id), ret: f(&ret), level, props: fp(&props) },
            };
            if let Some(fb) = a.bank.effb.get(x) {
                out.effb.insert(ne.id(), *fb);
            }
            kept.insert(*x);
            out.effects.insert(ne.id(), ne);
        }
        for b in w.buses.values() {
            let mut nb = b.clone();
            nb.id = f(&b.id);
            nb.output = f(&b.output);
            nb.pre = b.pre.iter().filter(|x| kept.contains(x)).map(&f).collect();
            nb.post = b.post.iter().filter(|x| kept.contains(x)).map(&f).collect();
            nb.props = fp(&keep_mods(&b.props, &a.bank.mods, false, &b.list == b"MBSS", &mut notes, rn));
            out.buses.insert(nb.id, nb);
        }
        // OURS: on the engines a peak catcher after the level offset (the mixer input's fader): AC1 engines
        // levelled up to the game's loudness clipped where their samples peak far over their loudness
        // (the 350Z's held limiter); below the ceiling it passes the sound untouched. Not on the
        // backfire: its pops are all peak (a catcher took 5.6 dB off the 350Z's at -1 dBFS)
        let ceiling = match role {
            Role::EngineExt => Some(PEAK_CEILING.0),
            Role::EngineInt => Some(PEAK_CEILING.1),
            _ => None,
        };
        if let (Some(mi), Some(ceiling)) = (out.buses.get_mut(&f(&e.mixer_input)), ceiling) {
            let cid = seeded(&o.car_id, rn, &Guid::parse(PEAK_CATCHER).unwrap_or(Guid::ZERO));
            mi.post.push(cid);
            out.effects.insert(cid, Effect::Builtin { id: cid, dsp: 18, params: vec![br::PVal::F(ceiling), br::PVal::F(50.0), br::PVal::F(0.1),
                br::PVal::F(50.0), br::PVal::F(0.0), br::PVal::D(vec![0; 4]), br::PVal::B(true)], props: Vec::new() });
        }
        // AC1's engine_ext bus compresses what reaches it (common.bank: -6 dB, 2.5:1, 50 / 200 ms,
        // channels not linked, pre-fader), after the event's own master: the same compressor at the end of the master,
        // under whatever boost the master took over the mixer input's +10 dB
        let to_ext = a.bank.buses.get(&e.mixer_input).map(|b| b.output) == Guid::parse(AC1_BUSES[0].1);
        if let (true, true, Some(mb)) = (matches!(role, Role::EngineExt | Role::EngineInt), to_ext, out.buses.get_mut(&f(&e.master_bus))) {
            let cid = seeded(&o.car_id, rn, &Guid::parse(AC1_ENGINE_COMPRESSOR).unwrap_or(Guid::ZERO));
            mb.post.push(cid);
            let (th, ratio, att, rel) = AC1_ENGINE_COMP;
            out.effects.insert(cid, Effect::Builtin { id: cid, dsp: 18, params: vec![br::PVal::F(th + (g - 10.0).max(0.0)), br::PVal::F(ratio),
                br::PVal::F(att), br::PVal::F(rel), br::PVal::F(0.0), br::PVal::D(vec![0; 4]), br::PVal::B(false)], props: Vec::new() });
        }
        for m in &w.s.mods {
            if let Some(mo) = a.bank.mods.get(m) {
                out.mods.insert(f(m), Modu { id: f(m), target: f(&mo.target), ..mo.clone() });
            }
        }
        for it in w.insts.values() {
            let mut ni = it.clone();
            {
                let i = inst_mut(&mut ni);
                i.timeline = f(&i.timeline);
                i.bus = f(&i.bus);
                i.ap_param = f(&i.ap_param);
                i.code = ac1bank::remap_code(&i.code, &f);
                used.extend(code_params(&i.code));
                if !i.ap_param.is_zero() {
                    used.insert(i.ap_param);
                }
                i.props = fp(&keep_mods(&i.props, &a.bank.mods, true, false, &mut notes, rn));
                let top = w.s.top.contains(&it.id());
                let fade = fades.iter().find(|(fb, _)| top && under(it.inst().bus, *fb)).map(|x| x.1)
                    .or_else(|| inst_fades.iter().find(|(fi, _)| *fi == it.id()).map(|x| x.1));
                // a one-shot AC1 event plays its timeline once per start: a looping or cut-off instrument
                // sounds for its timeline length (the 350Z's 50 ms pop); on the game's sheet it would loop
                // for the whole lift - the AHDSR closes it at that length
                // (the AC1 timeline and instrument as the bank has them: the sheet placement moved both)
                let ac1_tl = a.bank.timelines.get(&e.timeline);
                let ac1_i = a.bank.instruments.get(&it.id()).map(|x| x.inst());
                let cut = match (ac1_tl, ac1_i) {
                    (Some(tl), Some(ai)) if one_shot && top && tl.trans.is_empty() && (ai.loops != 0 || ai.cutoff != 0) => {
                        tl.insts.iter().find(|x| x.0 == it.id()).map(|x| x.2 as f32 / 48.0)
                    }
                    _ => None,
                };
                if fade.is_some() || cut.is_some() {
                    // an AHDSR already on the volume is extended; else a new one
                    let old = i.props.iter().find(|p| p.index == 0).and_then(|p| p.mods.iter().find(|m| out.mods.get(m).map(|x| x.typ == 0).unwrap_or(false)).copied());
                    let mut v: Vec<f32> = match old.and_then(|m| out.mods.get(&m)) {
                        Some(mo) => mo.data.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect(),
                        None => vec![fade.map(|x| x[1]).unwrap_or(0.0), 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -80.0],
                    };
                    if v.len() >= 11 {
                        // [initial, peak, sustain, attack, hold, decay, release, 3 shapes, final] (dB, ms)
                        let att = v[3];
                        if let Some([x0, v0, span, v1]) = fade {
                            // the fade: peak / sustain in dB on top of the AHDSR's; hold until it starts, decay over it
                            v[1] += v0;
                            v[2] = (v[2] + v1).max(-80.0);
                            v[4] = (x0 - att).max(0.0);
                            v[5] = (span - (att - x0).max(0.0)).max(1.0);
                        }
                        if let Some(l) = cut {
                            if fade.is_none() || l < att + v[4] {
                                v[4] = (l - att).max(0.0);
                                v[5] = 10.0;
                            } else if l < att + v[4] + v[5] {
                                v[5] = (l - att - v[4]).max(1.0);
                            }
                            v[2] = -80.0;
                        }
                        let mid = old.unwrap_or_else(|| seeded(&car, rn, &it.id().xor(&Guid([0x4d; 16]))));
                        out.mods.insert(mid, Modu { id: mid, target: f(&it.id()), prop: 0, typ: 0, a: 1, b: 0,
                            data: v.iter().flat_map(|x| x.to_le_bytes()).collect() });
                        if old.is_none() {
                            match i.props.iter_mut().find(|p| p.index == 0) {
                                Some(p) => p.mods.push(mid),
                                None => i.props.push(Prop { index: 0, a: 2, b: 1, map: Guid::ZERO, curves: Vec::new(), mods: vec![mid] }),
                            }
                        }
                        n_cut += cut.is_some() as usize;
                    }
                }
            }
            let ni = match ni {
                Instrument::Wave { id, audio, inst } => {
                    let na = f(&audio);
                    if let Some(ix) = a.bank.waves.get(&audio) {
                        out.waves.insert(na, *ix);
                    }
                    Instrument::Wave { id: f(&id), audio: na, inst }
                }
                Instrument::Multi { id, mode, sounds, inst } => {
                    let sounds: Vec<(Guid, f32)> = sounds.iter().filter(|x| w.insts.contains_key(&x.0)).map(|(s, wt)| (f(s), *wt)).collect();
                    if sounds.is_empty() {
                        continue;
                    }
                    Instrument::Multi { id: f(&id), mode, sounds, inst }
                }
                Instrument::Scatter { id, poly, total, tmin, tmax, steal, rate, sound, inst } => {
                    if !w.insts.contains_key(&sound) {
                        continue;
                    }
                    Instrument::Scatter { id: f(&id), poly, total, tmin, tmax, steal, rate, sound: f(&sound), inst }
                }
            };
            out.instruments.insert(ni.id(), ni);
        }
        if n_cut > 0 {
            notes.push(format!("sound: {rn}: {n_cut} instrument(s) closed at their AC1 timeline length (one pass per start)"));
        }
        let tl = &w.timeline;
        out.timelines.insert(f(&tl.id), br::Timeline {
            id: f(&tl.id),
            insts: tl.insts.iter().map(|(i, s, l)| (f(i), *s, *l)).collect(),
            markers: tl.markers.iter().map(|m| br::Marker { id: f(&m.id), ..m.clone() }).collect(),
            trans: tl.trans.iter().map(|t| {
                used.extend(code_params(&ac1bank::remap_code(&t.code, &f)));
                br::Tran { id: f(&t.id), dest: f(&t.dest), code: ac1bank::remap_code(&t.code, &f), ..t.clone() }
            }).collect(),
        });
        // parameters: the game's, or the AC1 event's own (re-seeded)
        let mut drivers: BTreeSet<Guid> = BTreeSet::new();
        for gp in &used {
            if gm.params.params.contains_key(gp) {
                continue;
            }
            let Some((ap, p)) = a.bank.params.iter().find(|(k, _)| f(k) == *gp) else {
                notes.push(format!("sound: {rn}: parameter {gp} has no definition"));
                continue;
            };
            let mut np = p.clone();
            np.id = *gp;
            // built-ins other than distance / cone angle (direction, elevation ...): a plain
            // parameter at its initial value (the game never sets it)
            if np.flags & 16 != 0 && !matches!(np.ptype, 1 | 2) {
                notes.push(format!("sound: {rn}: AC1 built-in parameter {} (type {}) held at {}", np.name, np.ptype, np.init));
                np.flags = 0;
                np.ptype = 0;
            }
            let mut cursor = Vec::new();
            if let Some((drv, scale)) = follow.get(gp) {
                // the cursor follows the game's parameter (curve x in the game's units, y in the
                // follower's 0..1 domain)
                np.name = format!("ac1_{}", np.name);
                np.flags = 16;
                np.ptype = 0;
                let cid = seeded(&car, "follow-curve", gp);
                let unit = |v: f32| ((v - np.min) / (np.max - np.min).max(1e-6)).clamp(0.0, 1.0);
                let ends = bend.get(gp).map_or([(np.min * scale, 0.0), (np.max * scale, 1.0)], |(b, _)| b.map(|(x, y)| (x, unit(y))));
                cursor.push(Curve { id: cid, g2: cid, pts: ends.iter().map(|(x, y)| (x.to_bits(), *y, 0.0, 0)).collect() });
                out_curve_param.insert(cid, *drv);
                drivers.insert(*drv);
            }
            let mut seek = a.seek.get(ap).map(|m| Modu { id: f(&m.id), target: *gp, ..m.clone() });
            if let Some((_, speed)) = bend.get(gp) {
                // a seek modulator of the bank's own (Kunos' backfire throttle has one) at our speed, both ways
                seek = a.seek.values().filter(|m| m.data.len() == 12).min_by_key(|m| m.id).map(|m| {
                    let mut m = Modu { id: seeded(&car, "spool", gp), target: *gp, ..m.clone() };
                    m.data[4..8].copy_from_slice(&speed.to_le_bytes());
                    m.data[8..12].copy_from_slice(&speed.to_le_bytes());
                    m
                });
            }
            out_params.insert(*gp, ParamDef { p: np, seek, bank: "ac1".into(),
                cursor });
        }
        // a follower's game parameter is an input of the event (the game sets it by name)
        used.extend(drivers.iter().copied());
        // ... and what the game sets on every event of its kind (game_inputs)
        used.extend(game_inputs(role).iter().filter_map(|n| gm.by_name.get(*n).copied()));
        let mut ne = e.clone();
        ne.id = nev;
        ne.timeline = f(&e.timeline);
        ne.mixer_input = f(&e.mixer_input);
        ne.master_bus = f(&e.master_bus);
        ne.buses = e.buses.iter().chain(w.extra_buses.iter()).map(&f).collect();
        ne.buses.sort();
        ne.props = fp(&e.props);
        ne.pinst = used.iter().map(|p| p.xor(&nev)).collect();
        ne.pinst.sort();
        ne.user_props.clear();
        // the game keeps its backfire event running (stock: persistent) and drives it by parameters;
        // the horn waits for horn_sound (stock: a timeline loop until pressed, the same lifetime)
        if matches!(role, Role::Backfire | Role::Horn) {
            ne.flags |= 2;
        }
        out.events.insert(nev, ne);
        let path = format!("evo_cars/{}/{rn}", o.car_id);
        events.push((nev, path.clone(), format!("{}/{rn}", o.car_id)));
        built.push((role, format!("event:/{path}")));
        notes.push(format!("sound: {rn} <- AC1 {} ({} instruments)", src_bank.names[&ev], w.insts.len()));
    }
    if built.is_empty() {
        bail!("no AC1 event converts (all missing or silent)");
    }
    // only the samples the built events play (AC1 banks also hold wheels, skids, doors ...)
    let mut used_ix: Vec<u32> = out.waves.values().copied().collect();
    used_ix.sort();
    used_ix.dedup();
    let remap: HashMap<u32, u32> = used_ix.iter().enumerate().map(|(k, i)| (*i, k as u32)).collect();
    out.samples = used_ix.iter().map(|i| a.bank.samples.get(*i as usize).cloned()).collect::<Option<Vec<_>>>()
        .ok_or_else(|| anyhow!("the AC1 bank names a sample it does not hold"))?;
    for v in out.waves.values_mut() {
        *v = remap[v];
    }
    out.n_events = out.events.len() as u32;
    // ---- Studio project -> banks
    let src = mkfmod::Src::open(&o.content)?;
    let fr = mkfmod::Foreign { bank: &out, params: out_params, curve_param: out_curve_param, events, bank_id: out.id, bank_name: o.car_id.clone() };
    let prj = mkfmod::generate_foreign(&src, &gm.params, &fr, game_dir_of(&o.content).as_deref())?;
    // generator notes that only describe how a region / mapping was written are left out
    let quiet = ["has no strings path", "inclusive below the parameter maximum", "differs from the writer's table", "ends exclusively at the parameter maximum"];
    notes.extend(prj.notes.iter().filter(|n| !quiet.iter().any(|q| n.contains(q))).map(|n| format!("sound: {n}")));
    mkfmod::write(&prj, &o.work, &o.car_id)?;
    drop(prj);
    drop(out);
    let b = super::bankwrite::build_dir_with(&o.work, q).context("bank writer")?;
    let codec = super::fsb5::blobs_of(&b.bank).ok().and_then(|v| v.first().copied()).and_then(|o| super::fsb5::u32_(&b.bank, o + 24).ok());
    notes.push(format!("sound: {} events, bank {:.1} MB ({})", built.len(), b.bank.len() as f64 / 1048576.0, match codec {
        Some(super::fsb5::MODE_VORBIS) => "Vorbis",
        Some(super::fsb5::MODE_PCM16) => "PCM16",
        _ => "no samples",
    }));
    Ok(Built { bank: b.bank, strings: b.strings, events: built, notes })
}

impl Work<'_> {
    /// Move a top-level instrument onto a game parameter's sheet (its own conditions kept).
    fn retrigger(&mut self, i: Guid, t: &Trigger) {
        let cond = self.a.cond.get(&i).cloned().unwrap_or_default();
        let (gp, lo, hi, pmax) = t.sheet;
        let mut c = cond;
        if !t.extra.is_empty() {
            if !c.is_empty() {
                c.extend_from_slice(&0x1002u32.to_le_bytes());
            }
            c.extend_from_slice(&t.extra);
        }
        if let Some(it) = self.insts.get_mut(&i) {
            let ins = inst_mut(it);
            ins.timeline = Guid::ZERO;
            ins.code = ac1bank::with_sheet(&gp, lo, hi, pmax, &c);
            if t.looping {
                ins.loops = -1;
                ins.cutoff = 1;
            }
            if let Some(p) = t.prob {
                ins.prob = p;
            }
        }
        self.timeline.insts.retain(|x| x.0 != i);
    }

    /// AC1 loops a limiter on its timeline: each pass restarts the sound at the loop's period, silent
    /// for the rest of the pass where the sound is shorter (the 350Z's 0.102 s loop around ~78 ms pops).
    /// A looping instrument plays its sounds back to back instead (12.9 pops a second where AC1 plays
    /// 10.0); a scatterer spawning the sound once a period keeps AC1's rate (one voice: the next pass
    /// cuts a longer sound, as the loop does). Only an instrument that does not loop itself and starts
    /// on the loop's start; it is nested in the scatterer, which takes over its place, volume, pitch
    /// and automation. Returns the scatterer.
    fn scatter(&mut self, i: Guid, tl: &br::Timeline, car: &str) -> Option<Guid> {
        let (start, end) = tl.trans.iter().find_map(|tr| tl.markers.iter().find(|m| m.id == tr.dest && m.pos < tr.start).map(|m| (m.pos, tr.start)))?;
        let period = (end - start) as f32 / 48000.0;
        let (_, pos, len) = *tl.insts.iter().find(|x| x.0 == i)?;
        let it = self.insts.get(&i)?;
        // a sound shorter than its stretch of the timeline is repeated by AC1 until the stretch ends (42
        // library cars: 0.361 s in a 4 s loop, 0.187 s in 11.9 s); spawned once a period it plays once
        if let Instrument::Wave { audio, .. } = it {
            let smp = self.a.bank.waves.get(audio).and_then(|w| self.a.bank.samples.get(*w as usize));
            let secs = smp.map(|w| w.pcm.len() as f32 / (2 * w.channels.max(1) * w.rate.max(1)) as f32).unwrap_or(0.0);
            if repeats(len as f32 / 48000.0, period, secs) {
                return None;
            }
        }
        if it.inst().loops != 0 || pos.abs_diff(start) > 48 || !(0.02..=30.0).contains(&period) || matches!(it, Instrument::Scatter { .. }) {
            return None;
        }
        let sid = seeded(car, "limiter-scatter", &i);
        let outer = br::Inst { loops: 0, start_off: 0.0, ..it.inst().clone() };
        let mut nested = it.clone();
        {
            let n = inst_mut(&mut nested);
            *n = br::Inst { timeline: Guid::ZERO, volume: 0.0, pitch: 0.0, loops: 0, cutoff: 0, prob: 100.0, dmin: 0.0, dmax: 0.0, ap_param: Guid::ZERO,
                ap_root: 0.0, ap_min: 0.0, bus: Guid::ZERO, tl_off: 0, code: Vec::new(), props: Vec::new(), ..n.clone() };
        }
        self.insts.insert(i, nested);
        self.insts.insert(sid, Instrument::Scatter { id: sid, poly: 1, total: 33, tmin: period, tmax: period, steal: 2, rate: 100.0, sound: i, inst: outer });
        self.timeline.insts.retain(|x| x.0 != i);
        for v in [&mut self.s.top, &mut self.extra_insts] {
            for x in v.iter_mut().filter(|x| **x == i) {
                *x = sid;
            }
        }
        self.s.insts.insert(sid);
        Some(sid)
    }

    /// Another AC1 event's buses, effects and instruments, as a group inside this event: its master
    /// bus feeds `into` (its spatialiser dropped: this event spatialises), its mixer input goes.
    /// Returns its top-level instruments.
    fn merge(&mut self, ev: Guid, o: Sub, into: Guid) -> Vec<Guid> {
        let e = &self.a.bank.events[&ev];
        for b in &o.buses {
            if *b == e.mixer_input {
                continue;
            }
            let mut bus = self.a.bank.buses[b].clone();
            if *b == e.master_bus {
                bus.output = into;
                bus.post.retain(|x| !matches!(self.a.bank.effects.get(x), Some(Effect::Builtin { dsp: 27, .. })));
                bus.pre.retain(|x| !matches!(self.a.bank.effects.get(x), Some(Effect::Builtin { dsp: 27, .. })));
                bus.flags = 0;
            }
            for x in bus.pre.iter().chain(bus.post.iter()) {
                self.s.effects.insert(*x);
            }
            self.buses.insert(*b, bus);
            self.extra_buses.push(*b);
        }
        for i in &o.insts {
            self.insts.entry(*i).or_insert_with(|| self.a.bank.instruments[i].clone());
        }
        for c in &o.curves {
            if let Some(x) = self.a.bank.curves.get(c) {
                self.curves.insert(*c, x.clone());
            }
            if let Some(p) = self.a.curve_param.get(c) {
                self.curve_param.insert(*c, *p);
            }
        }
        self.s.mods.extend(o.mods.iter().copied());
        self.s.insts.extend(o.insts.iter().copied());
        self.s.buses.extend(self.extra_buses.iter().copied());
        o.top
    }

    /// A copy of a top-level instrument (and its nested sounds, curves, modulators) under new ids.
    fn clone_inst(&mut self, i: Guid, car: &str) -> Result<Guid> {
        let tag = format!("copy:{i}");
        let nid = |g: &Guid| seeded(car, &tag, g);
        let mut todo = vec![i];
        let mut map: HashMap<Guid, Guid> = HashMap::default();
        while let Some(x) = todo.pop() {
            if map.contains_key(&x) {
                continue;
            }
            map.insert(x, nid(&x));
            match self.insts.get(&x) {
                Some(Instrument::Multi { sounds, .. }) => todo.extend(sounds.iter().map(|s| s.0)),
                Some(Instrument::Scatter { sound, .. }) => todo.push(*sound),
                _ => {}
            }
        }
        for (old, new) in map.clone() {
            let mut it = self.insts.get(&old).cloned().ok_or_else(|| anyhow!("instrument {old} missing"))?;
            let ins = inst_mut(&mut it);
            for p in ins.props.iter_mut() {
                for c in p.curves.iter_mut() {
                    let nc = nid(c);
                    if let Some(cv) = self.curves.get(c).cloned() {
                        self.curves.insert(nc, Curve { id: nc, g2: nc, pts: cv.pts });
                    }
                    if let Some(gp) = self.curve_param.get(c).copied() {
                        self.curve_param.insert(nc, gp);
                    }
                    *c = nc;
                }
                // modulators are shared objects in the AC1 bank: copies get none
                p.mods.clear();
            }
            let it = match it {
                Instrument::Wave { audio, inst, .. } => Instrument::Wave { id: new, audio, inst },
                Instrument::Multi { mode, sounds, inst, .. } => Instrument::Multi { id: new, mode, sounds: sounds.iter().map(|(s, w)| (map[s], *w)).collect(), inst },
                Instrument::Scatter { poly, total, tmin, tmax, steal, rate, sound, inst, .. } => {
                    Instrument::Scatter { id: new, poly, total, tmin, tmax, steal, rate, sound: map[&sound], inst }
                }
            };
            self.insts.insert(new, it);
        }
        let n = map[&i];
        self.extra_insts.push(n);
        Ok(n)
    }

    /// Level offset on a bus. An automated volume ignores the bus's own value (Studio: the curves
    /// give the value, several curves add up), so the offset goes onto one of its curves.
    fn gain(&mut self, bus: Guid, db: f32) {
        let Some(b) = self.buses.get_mut(&bus) else { return };
        b.volume += db;
        let Some(c) = b.props.iter().find(|p| p.index == 0).and_then(|p| p.curves.first().copied()) else { return };
        if let Some(cv) = self.curves.get_mut(&c) {
            for p in cv.pts.iter_mut() {
                p.1 = ac1bank::db_fader(ac1bank::fader_db(p.1) + db);
            }
        }
    }

    /// A volume curve on a bus driven by `gp` (points in dB). An automated volume ignores the bus's
    /// own value (1.08 and 2.03 alike: AC1's runtime plays the M3 G80's automated engine_int master
    /// the same at -3.5 and -9.5 dB): on a bus without volume curves the value moves onto the gate's
    /// points (the R8's engine masters at -6 dB played at 0 behind the rpm gate).
    fn gate(&mut self, bus: Guid, gp: Guid, pts: &[(f32, f32)], car: &str) {
        self.gate_tag("gate", bus, gp, pts, car)
    }

    fn gate_tag(&mut self, tag: &str, bus: Guid, gp: Guid, pts: &[(f32, f32)], car: &str) {
        let cid = seeded(car, tag, &bus);
        let Some(b) = self.buses.get_mut(&bus) else { return };
        let base = if b.props.iter().any(|p| p.index == 0 && !p.curves.is_empty()) { 0.0 } else { std::mem::take(&mut b.volume) };
        let curve = Curve { id: cid, g2: cid, pts: pts.iter().map(|(x, db)| (x.to_bits(), ac1bank::db_fader((*db + base).max(-80.0)), 0.0, 0)).collect() };
        match b.props.iter_mut().find(|p| p.index == 0) {
            Some(p) => p.curves.push(cid),
            None => b.props.push(Prop { index: 0, a: 2, b: 1, map: g(MAP_BUS_VOLUME), curves: vec![cid], mods: vec![] }),
        }
        self.curves.insert(cid, curve);
        self.curve_param.insert(cid, gp);
    }
}

/// AC1 `engine.ini [ENGINE_DATA] LIMITER` (data.acd or data\).
pub fn limiter_rpm(car_dir: &Path) -> Option<f32> {
    let d = crate::ac1::acd::read_car_data(car_dir).ok()?;
    let e = crate::ac1::ini::parse(d.get("engine.ini")?);
    e.num("ENGINE_DATA", "LIMITER").map(|v| v as f32).filter(|v| *v > 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snd_chunk_size_is_not_trusted() {
        // nohesi_bmw_m8_f92: SND's size stops short of the FSB5, whose data must not read as chunks
        let mut b = Vec::new();
        b.extend_from_slice(b"SNDH\x04\x00\x00\x00abcd");
        b.extend_from_slice(b"SND \x04\x00\x00\x00\x00\x00\x00\x00FSB5\xff\xff\xff\x7fdata");
        let t = br::tree(&b).unwrap();
        assert_eq!(t.len(), 2);
        assert!(matches!(&t[1], br::Node::Chunk(i, _) if i == b"SND "));
    }

    #[test]
    fn events_named_by_their_group_bus() {
        let bus = |id: Guid, output: Guid| br::Bus { list: *b"IBSS", id, output, out_mode: 3, flags: 0, in_mode: 3, pre: vec![], post: vec![], volume: 0.0,
            pitch: 0.0, vcas: vec![], max_inst: 0, steal: 0, props: vec![] };
        let ev = |id: Guid, mixer_input: Guid| br::Event { id, snab: Guid::ZERO, timeline: Guid::ZERO, mixer_input, master_bus: Guid::ZERO, max_voices: 0,
            priority: 0, steal_flag: 0, sched: 0, pinst: vec![], user_props: vec![], doppler: 0.0, steal: 0, flags: 0, buses: vec![], min_dist: 0.0,
            max_dist: 0.0, props: vec![] };
        let gid = |n: u8| Guid([n; 16]);
        let ext = g(AC1_BUSES[0].1);
        let gear = g("{f09ce222-1e68-42a9-9e16-fcb45004fcb3}");
        let mut bk = Bank::default();
        // engine_ext alone on grp_engine_ext; two events on grp_gear_int (gear_int, gear_grind)
        for (e, i, out) in [(1, 11, ext), (2, 12, gear), (3, 13, gear)] {
            bk.buses.insert(gid(i), bus(gid(i), out));
            bk.events.insert(gid(e), ev(gid(e), gid(i)));
        }
        let txt = vec![(gear, "bus:/grp_gear_int".to_string())];
        assert_eq!(route_names(&bk, &txt, "car"), vec![("event:/cars/car/engine_ext".to_string(), gid(1))]);
    }

    #[test]
    fn levels_snap_to_a_grid() {
        // two renders a few thousandths of a dB apart (nohesi_ct5v's engine_int) give one level
        assert_eq!(quantize_level(-17.295122).to_bits(), quantize_level(-17.2894).to_bits());
        assert_eq!(quantize_level(-13.398968), -13.4);
        assert_eq!(quantize_level(-15.1), -15.1);
        assert_eq!(quantize_level(-9.06), -9.1);
    }

    #[test]
    fn backfire_ramp_decay() {
        // R8 / Lotus / SF15-T: -0.17 -> -42 (fader) over 88214 samples, shape 0.419
        let (h, d) = ramp_as_decay(-0.1739, -42.0, 0.419, 88214.0 / 48.0);
        assert!((450.0..650.0).contains(&h), "{h}");
        assert!((3000.0..4500.0).contains(&d), "{d}");
        // a flat ramp: no hold
        assert_eq!(ramp_as_decay(0.0, 0.0, 0.0, 100.0), (0.0, 100.0));
    }

    #[test]
    fn tremolo_plugin_becomes_builtin() {
        // the Hobson transmission's tremolo: 0.01 Hz is below 2.03's range and is held to 0.1
        let ps = [0.01f32, 0.4, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0].iter().map(|v| br::PVal::F(*v)).collect();
        let e = Effect::Plugin { id: Guid([7; 16]), ident: "FMOD Tremolo".into(), params: ps, props: Vec::new() };
        let mut notes = Vec::new();
        match writable(e, &mut notes, "transmission") {
            Some(Effect::Builtin { dsp: 22, params, .. }) => {
                assert!(matches!(params[0], br::PVal::F(v) if v == 0.1));
                assert!(matches!(params[1], br::PVal::F(v) if v == 0.4));
                assert_eq!(params.len(), 8);
            }
            x => panic!("{x:?}"),
        }
        assert_eq!(notes.len(), 1, "{notes:?}");
        // its rate automated by throttle (AC1 map: -6 = 0.01 Hz .. 4 = 20 Hz) is kept
        let ps = [0.01f32, 0.4, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0].iter().map(|v| br::PVal::F(*v)).collect();
        let pr = Prop { index: 1000, a: 3, b: 0, map: Guid([9; 16]), curves: vec![Guid([8; 16])], mods: Vec::new() };
        let e = Effect::Plugin { id: Guid([7; 16]), ident: "FMOD Tremolo".into(), params: ps, props: vec![pr] };
        let mut notes = Vec::new();
        match writable(e, &mut notes, "transmission") {
            Some(Effect::Builtin { dsp: 22, props, .. }) => assert_eq!(props.len(), 1, "{notes:?}"),
            x => panic!("{x:?}"),
        }
    }

    #[test]
    fn limiter_sound_filling_its_loop() {
        // (region, loop period, sound): the Ford NextGen repeats, Kunos' default and the 350Z restart each pass
        assert!(repeats(4.0, 4.0, 0.361));
        assert!(!repeats(0.187, 0.187, 0.187));
        assert!(!repeats(0.098, 0.102, 0.098));
        assert!(!repeats(4.0, 4.0, 0.0));
    }

    #[test]
    fn code_parameters_remapped() {
        let (a, b) = (Guid([1; 16]), Guid([2; 16]));
        let mut c = term(&a, 0x5020, 0.0, 1.0);
        c.extend_from_slice(&0x1002u32.to_le_bytes());
        c.extend(term(&a, 0x5220, 2.0, 3.0));
        c.extend_from_slice(&0x30u32.to_le_bytes());
        let r = ac1bank::remap_code(&c, &|g: &Guid| if *g == a { b } else { *g });
        assert_eq!(code_params(&r), vec![b, b]);
        assert_eq!(r.len(), c.len());
    }

    #[test]
    fn ac1_bus_offsets() {
        let g = |s: &str| Guid::parse(s).unwrap();
        // the Hobson's transmission straight onto the master: 11.5 dB over the transmission bus
        assert_eq!(ac1_bus_offset("transmission", g("08f6ba78-f576-4f9f-a232-47657d5fec19")), Some(11.5));
        assert_eq!(ac1_bus_offset("engine_ext", g("5206e42b-ae8f-49f6-b059-d613b2947b49")), Some(0.0));
        // a bus outside AC1's mixer, an event without a usual bus
        assert_eq!(ac1_bus_offset("turbo", Guid([7; 16])), None);
        assert_eq!(ac1_bus_offset("wind", g("08f6ba78-f576-4f9f-a232-47657d5fec19")), None);
    }

    #[test]
    fn drive_kmh_from_the_driven_wheels() {
        let dir = std::env::temp_dir().join(format!("aceconv_dkmh_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        let tyres = "[COMPOUND_DEFAULT]\nINDEX=1\n[FRONT]\nRADIUS=0.30\n[REAR]\nRADIUS=0.33\n[FRONT_1]\nRADIUS=0.31\n[REAR_1]\nRADIUS=0.35\n";
        std::fs::write(dir.join("data").join("tyres.ini"), tyres).unwrap();
        let kmh = |trac: &str| {
            std::fs::write(dir.join("data").join("drivetrain.ini"), format!("[TRACTION]\nTYPE={trac}\n")).unwrap();
            car_data(&dir).drive_kmh
        };
        assert!((kmh("RWD") - 3.6 * 0.35).abs() < 1e-5);
        assert!((kmh("FWD") - 3.6 * 0.31).abs() < 1e-5);
        assert!((kmh("AWD") - 3.6 * 0.33).abs() < 1e-5);
        let _ = std::fs::remove_dir_all(&dir);
        assert!((CarData::default().drive_kmh - 3.6 * WHEEL_RADIUS).abs() < 1e-6);
    }

    #[test]
    fn seeded_ids_depend_on_car_and_role() {
        let g = Guid([7; 16]);
        assert_ne!(seeded("a", "engine_ext", &g), seeded("b", "engine_ext", &g));
        assert_ne!(seeded("a", "engine_ext", &g), seeded("a", "engine_int", &g));
        assert_eq!(seeded("a", "horn", &g), seeded("a", "horn", &g));
    }
}
