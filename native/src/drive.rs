//! Quick Drive - ported from acecm/drive.py (the job: start, join, capture).
//!
//! EVO will not take -car/-track and spawn. We write the GameModeSave
//! (track, time, mode), launch into that session and press the same buttons
//! a player would through the game's UI inspector (gameui.rs).
//!
//! Still answered by the backend for now: the Drive page's options and
//! public list (they merge the third-party directory) and the pasted-address
//! lookup. Everything that RUNS - the job and its state - is here.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use prost_reflect::{DynamicMessage, ReflectMessage, Value as PV};
use serde_json::{json, Map, Value};

use crate::{backend, carsmap, config, content, directstart, gamesettings, gameui, launch, lobby, logs, paths, procs, profiles, protos, serverproc, servers, startpatch};

pub const DRIVE_ID: &str = "acecm-drive";

// ⚠ SP_MODES is what is ACCEPTED, OFFERED_MODES what the picker lists: a
// profile that saved a no-longer-offered mode must keep working.
pub const SP_MODES: [&str; 6] = ["PRACTICE", "INSTANT_RACE", "HOTLAP", "HOTSTINT", "RACE_WEEKEND", "TEST_DRIVE"];
pub const OFFERED_MODES: [&str; 3] = ["PRACTICE", "INSTANT_RACE", "RACE_WEEKEND"];
pub const AI_MODES: [&str; 2] = ["INSTANT_RACE", "RACE_WEEKEND"];
// exactly what the game's own slider offers
pub const AGGRO: [&str; 2] = ["Safe", "Preview"];
// straight out of the game's UI bundle; the sliders accept nothing else
const TIME_MULTIPLIERS: [i64; 7] = [1, 2, 4, 6, 12, 24, 48];
const MAX_OPPONENTS: i64 = 32;
const SKILL_MIN: i64 = 80;
const SKILL_MAX: i64 = 100;
const START_TIME_STEP_MIN: i64 = 5;

const TERMINAL: [&str; 4] = ["idle", "launched", "failed", "cancelled"];

fn defaults() -> Map<String, Value> {
    let v = json!({
        "via": "sp", "server_id": "", "local_id": "", "server_ip": "", "server_tcp_port": 0, "server_udp_port": 0,
        "password": "", "car": "", "track_index": 18, "custom_track": "", "game_mode": "PRACTICE",
        "weather": "CLEAR", "grip": "OPTIMUM", "tod_hour": 13, "tod_minute": 0, "num_opponents": 10,
        "skill_min": 80, "skill_max": 95, "aggressiveness": "Safe", "single_make": true,
        "grid_mode": "", "grid": [], "grid_shuffle": false,
        "duration_min": 90, "practice_min": 10, "quali_min": 15, "warmup_min": 10, "race_laps": 10,
        "race_type": "LAPS", "race_minutes": 20, "time_mult": 1, "starting_position": 0,
        // (⚠ what is not here is forgotten when it is read again)
        "fr_map": "", "fr_place": "", "fr_traffic": "Medium", "fr_traffic_mode": "Standard", "fr_experience": "Realistic",
        "fr_collisions": true,
    });
    match v { Value::Object(m) => m, _ => unreachable!() }
}

fn state_path() -> PathBuf {
    paths::data().join("drive.json")
}

fn now_f() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn now_i() -> i64 {
    now_f() as i64
}

// ------------------------------------------------------- python-ish bits --
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn s_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(Value::Bool(b)) => if *b { "True".into() } else { "False".into() },
        Some(v) => v.to_string(),
    }
}

/// `x or ""` then str
fn s_or(v: Option<&Value>) -> String {
    if truthy(v) { s_of(v) } else { String::new() }
}

/// Python int(): numbers truncate, numeric strings parse, bools are 0/1
fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(*b as i64),
        _ => None,
    }
}

/// `int(x or 0)`
fn int0(v: Option<&Value>) -> i64 {
    if truthy(v) { v.and_then(py_int).unwrap_or(0) } else { 0 }
}

fn get<'a>(m: &'a Map<String, Value>, k: &str) -> Option<&'a Value> {
    m.get(k)
}

// --------------------------------------------------------------- the pick --
pub fn load_pick() -> Map<String, Value> {
    let got: Map<String, Value> = std::fs::read(state_path()).ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| if let Value::Object(m) = v { Some(m) } else { None })
        .unwrap_or_default();
    let mut out = defaults();
    for (k, v) in out.iter_mut() {
        if let Some(g) = got.get(k) {
            *v = g.clone();
        }
    }
    out
}

fn save_pick(pick: Map<String, Value>) -> Map<String, Value> {
    let _ = std::fs::create_dir_all(paths::data());
    let mut blob = load_pick();
    for (k, v) in pick {
        blob.insert(k, v);
    }
    let _ = profiles::write_json_indent2(&state_path(), &Value::Object(blob.clone()));
    blob
}

// ---------------------------------------------------------------- the job --
static JOB: Mutex<Option<Map<String, Value>>> = Mutex::new(None);
static CANCEL: AtomicBool = AtomicBool::new(false);
static JOB_THREAD: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);
/// A Drive's thread is there (it may tidy up after its phase says it is over).
static AT_WORK: AtomicBool = AtomicBool::new(false);

fn with_job<T>(f: impl FnOnce(&mut Map<String, Value>) -> T) -> T {
    let mut g = JOB.lock().unwrap();
    let job = g.get_or_insert_with(|| match json!({"phase": "idle", "hint": "", "fault": "", "started": 0,
        "join": null, "launch": null, "wrote": null}) { Value::Object(m) => m, _ => unreachable!() });
    f(job)
}

fn job_get(k: &str) -> Value {
    with_job(|j| j.get(k).cloned().unwrap_or(Value::Null))
}

fn job_put(k: &str, v: Value) {
    with_job(|j| { j.insert(k.into(), v); });
}

/// Between the press of Drive and the game's start.
pub fn on_its_way() -> bool {
    starts(&phase())
}

fn starts(phase: &str) -> bool {
    !matches!(phase, "" | "idle" | "launched" | "failed" | "cancelled")
}

fn phase() -> String {
    let p = s_or(Some(&job_get("phase")));
    if p.is_empty() { "idle".into() } else { p }
}

/// Update the job and keep a step history for the UI's checklist: a phase
/// change is a new step, a new hint for the SAME phase updates that step.
fn set(kw: Value) {
    let Value::Object(mut kw) = kw else { return };
    // the start of the game itself, not a session that went wrong later
    if let Some(f) = kw.get("fault").and_then(|v| v.as_str()).filter(|f| f.starts_with("the game closed before")) {
        if let Some(advice) = launch::optiscaler_advice() {
            let f = format!("{f}. {advice}");
            kw.insert("fault".into(), json!(f));
        }
    }
    with_job(|job| {
        if kw.contains_key("started") {
            job.insert("steps".into(), json!([]));
            for k in ["kept", "cold", "answered"] {
                job.remove(k);
            }
            CANCEL.store(false, Ordering::SeqCst);
        }
        let ph = kw.get("phase").and_then(|v| v.as_str()).map(String::from);
        let hint = kw.get("hint").and_then(|v| v.as_str()).filter(|h| !h.is_empty()).map(String::from);
        if !job.get("steps").map(|s| s.is_array()).unwrap_or(false) {
            job.insert("steps".into(), json!([]));
        }
        let steps = job.get_mut("steps").and_then(|s| s.as_array_mut()).unwrap();
        if let Some(ph) = ph.as_deref().filter(|p| !p.is_empty()) {
            let same = steps.last().and_then(|s| s.get("phase")).and_then(|p| p.as_str()) == Some(ph);
            if !same {
                steps.push(json!({"phase": ph, "hint": hint.clone().unwrap_or_default(), "at": now_f()}));
                let n = steps.len();
                if n > 40 {
                    steps.drain(..n - 40);
                }
            } else if let Some(h) = &hint {
                steps.last_mut().unwrap()["hint"] = json!(h);
            }
        } else if let (Some(h), Some(last)) = (&hint, steps.last_mut()) {
            last["hint"] = json!(h);
        }
        if ph.as_deref().map(|p| TERMINAL.contains(&p)).unwrap_or(false) {
            CANCEL.store(false, Ordering::SeqCst);
        }
        for (k, v) in kw {
            job.insert(k, v);
        }
    });
}

struct Cancelled;

/// sleep for the job thread - the point where Stop takes effect
fn sleep(seconds: f64) -> Result<(), Cancelled> {
    let mine = *JOB_THREAD.lock().unwrap() == Some(std::thread::current().id());
    if mine && CANCEL.load(Ordering::SeqCst) {
        return Err(Cancelled);
    }
    std::thread::sleep(Duration::from_secs_f64(seconds));
    if mine && CANCEL.load(Ordering::SeqCst) {
        return Err(Cancelled);
    }
    Ok(())
}

pub fn cancel() -> Value {
    if TERMINAL.contains(&phase().as_str()) {
        return json!({"ok": false, "error": "nothing is running"});
    }
    CANCEL.store(true, Ordering::SeqCst);
    logs::info(format!("drive: stop requested during {}", phase()));
    json!({"ok": true})
}

fn game_running() -> bool {
    procs::game_running()
}

// --------------------------------------------------------------- the save --
fn mode_name(pick: &Map<String, Value>) -> String {
    let mut raw = { let g = s_or(get(pick, "game_mode")); if g.is_empty() { "PRACTICE".into() } else { g } }
        .trim().to_uppercase().replace("GAMEMODETYPE_", "");
    if !SP_MODES.contains(&raw.as_str()) {
        raw = "PRACTICE".into();
    }
    format!("GameModeType_{raw}")
}

fn mode_short(pick: &Map<String, Value>) -> String {
    mode_name(pick).replace("GameModeType_", "")
}

fn pint(pick: &Map<String, Value>, key: &str, lo: i64, hi: i64, fallback: i64) -> i64 {
    let n = match pick.get(key) {
        None | Some(Value::Null) => fallback,
        Some(v) => py_int(v).unwrap_or(fallback),
    };
    n.clamp(lo, hi)
}

fn aggro(pick: &Map<String, Value>) -> &'static str {
    let raw = { let a = s_or(get(pick, "aggressiveness")); if a.is_empty() { "Safe".into() } else { a } };
    AGGRO.iter().find(|n| raw.trim().eq_ignore_ascii_case(n)).copied().unwrap_or("Safe")
}

fn time_mult(pick: &Map<String, Value>) -> i64 {
    let want = match pick.get("time_mult") {
        None => 1.0,
        Some(v) if !truthy(Some(v)) => 1.0,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(1.0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(1.0),
        Some(Value::Bool(b)) => *b as i64 as f64,
        _ => 1.0,
    };
    *TIME_MULTIPLIERS.iter().min_by(|a, b| {
        let (da, db) = (((**a) as f64 - want).abs(), ((**b) as f64 - want).abs());
        da.partial_cmp(&db).unwrap().then(a.cmp(b))
    }).unwrap()
}

fn race_type(pick: &Map<String, Value>) -> &'static str {
    let r = { let r = s_or(get(pick, "race_type")); if r.is_empty() { "LAPS".into() } else { r } };
    if r.to_uppercase() == "TIME" { "TIME" } else { "LAPS" }
}

fn race_duration(pick: &Map<String, Value>) -> i64 {
    if race_type(pick) == "TIME" {
        pint(pick, "race_minutes", 1, 600, 20) * 60
    } else {
        pint(pick, "race_laps", 1, 200, 10)
    }
}

fn set_enum(msg: &mut DynamicMessage, field: &str, name: &str) -> Result<(), String> {
    let fd = msg.descriptor().get_field_by_name(field).ok_or_else(|| format!("no field {field}"))?;
    let en = fd.kind().as_enum().cloned().ok_or_else(|| format!("{field} is not an enum"))?;
    let v = en.get_value_by_name(name).ok_or_else(|| format!("unknown {field} value {name}"))?;
    msg.set_field(&fd, PV::EnumNumber(v.number()));
    Ok(())
}

fn str_field(msg: &DynamicMessage, f: &str) -> String {
    msg.get_field_by_name(f).and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
}

fn i32_field(msg: &DynamicMessage, f: &str) -> i32 {
    msg.get_field_by_name(f).and_then(|v| v.as_i32()).unwrap_or(0)
}

fn set_i32(msg: &mut DynamicMessage, f: &str, v: i64) {
    msg.set_field_by_name(f, PV::I32(v as i32));
}

fn sessions_mut(obj: &mut DynamicMessage) -> &mut Vec<PV> {
    match obj.get_field_by_name_mut("sessions").unwrap() {
        PV::List(l) => l,
        _ => unreachable!(),
    }
}

fn new_session(obj: &DynamicMessage) -> PV {
    let fd = obj.descriptor().get_field_by_name("sessions").unwrap();
    PV::Message(DynamicMessage::new(fd.kind().as_message().unwrap().clone()))
}

fn sub_mut<'a>(m: &'a mut DynamicMessage, f: &str) -> &'a mut DynamicMessage {
    // ⚠ touching a singular message field sets its presence, like python's
    // `s.time_of_day.hour = ...`
    match m.get_field_by_name_mut(f).unwrap() {
        PV::Message(x) => x,
        _ => unreachable!(),
    }
}

fn set_race_duration(sess: &mut DynamicMessage, pick: &Map<String, Value>) {
    set_i32(sess, "duration", race_duration(pick));
    let _ = set_enum(sess, "duration_type", &format!("GameModeSelectionDuration_{}", race_type(pick)));
}

/// Who the opponents are: "same" car as the player's, "auto" (the game mixes
/// them) or "custom" (the cars of `grid`). Older picks only have single_make.
fn grid_mode(pick: &Map<String, Value>) -> &'static str {
    match s_or(pick.get("grid_mode")).as_str() {
        "same" => "same",
        "auto" => "auto",
        "custom" => "custom",
        _ => match pick.get("single_make") { None => "same", v => if truthy(v) { "same" } else { "auto" } },
    }
}

/// The cars of an own grid as [{model, n}]: only names a car can have, and no
/// more places than the game takes.
fn clean_grid(v: Option<&Value>) -> Vec<(String, i64)> {
    let mut left = MAX_OPPONENTS;
    let mut out: Vec<(String, i64)> = vec![];
    for g in v.and_then(|v| v.as_array()).into_iter().flatten() {
        let model = s_or(g.get("model")).trim().to_string();
        let ok = !model.is_empty() && model.len() <= 120 && model.chars().all(|c| c.is_alphanumeric() || "_-. ".contains(c));
        let n = int0(g.get("n")).clamp(0, left);
        if !ok || n == 0 {
            continue;
        }
        left -= n;
        match out.iter_mut().find(|o| o.0 == model) {
            Some(o) => o.1 += n,
            None => out.push((model, n)),
        }
    }
    out
}

/// One name per place: each car once, then again those with places left, so
/// that the same cars do not start in a block.
fn grid_places(grid: &[(String, i64)]) -> Vec<String> {
    let most = grid.iter().map(|g| g.1).max().unwrap_or(0);
    (0..most).flat_map(|round| grid.iter().filter(move |g| g.1 > round).map(|g| g.0.clone())).collect()
}

/// An own grid is wanted, for a mode with opponents.
fn own_grid(pick: &Map<String, Value>) -> Option<Vec<String>> {
    (grid_mode(pick) == "custom" && AI_MODES.contains(&mode_short(pick).as_str())).then(|| grid_places(&clean_grid(pick.get("grid"))))
}

enum GridWant {
    Cars(Vec<String>),
    /// this many cars about as fast as the player's
    Similar(i64),
}

/// The opponents ACECM chooses for the game. ⚠ Cars of a similar level always
/// before the start: left to the game, a race closes it when it finds none of
/// the player's class and level (a division by zero, 0.10.2). The player's own
/// car for all of them it does itself (single_make), and that start does not
/// depend on the list of opponents.
fn grid_wanted(pick: &Map<String, Value>) -> Option<GridWant> {
    if !AI_MODES.contains(&mode_short(pick).as_str()) {
        return None;
    }
    match grid_mode(pick) {
        "custom" => own_grid(pick).map(GridWant::Cars),
        "same" => None,
        _ => Some(GridWant::Similar(pint(pick, "num_opponents", 1, MAX_OPPONENTS, 10))),
    }
}

/// num_opponents / skill live on session 0; a race weekend keeps practice /
/// quali / warmup / race as sessions 0-3.
fn apply_mode_fields(obj: &mut DynamicMessage, pick: &Map<String, Value>, mode: &str) {
    let short = mode.replace("GameModeType_", "");
    if short == "RACE_WEEKEND" {
        let want = [
            ("Race Weekend", "TIME", pint(pick, "practice_min", 1, 240, 10) * 60),
            ("Qualifying", "TIME", pint(pick, "quali_min", 1, 120, 15) * 60),
            ("Warmup", "TIME", pint(pick, "warmup_min", 0, 60, 10) * 60),
            ("Race", race_type(pick), race_duration(pick)),
        ];
        while sessions_mut(obj).len() < 4 {
            let s = new_session(obj);
            sessions_mut(obj).push(s);
        }
        for (i, (name, dur_t, dur)) in want.iter().enumerate() {
            let PV::Message(s) = &mut sessions_mut(obj)[i] else { continue };
            if str_field(s, "name").is_empty() {
                s.set_field_by_name("name", PV::String(name.to_string()));
            }
            set_i32(s, "duration", *dur);
            let _ = set_enum(s, "duration_type", &format!("GameModeSelectionDuration_{dur_t}"));
            // ⚠ only session 0 carries the AI settings (the game's own
            // convention); stray values write skill 0, off the slider
            if i > 0 {
                set_i32(s, "num_opponents", 0);
                set_i32(s, "min_strength", 0);
                set_i32(s, "max_strength", 0);
                s.set_field_by_name("single_make", PV::Bool(false));
            }
        }
    } else if sessions_mut(obj).is_empty() {
        let s = new_session(obj);
        sessions_mut(obj).push(s);
    }
    let PV::Message(sess) = &mut sessions_mut(obj)[0] else { return };
    if ["PRACTICE", "HOTLAP", "HOTSTINT", "TEST_DRIVE"].contains(&short.as_str()) {
        set_i32(sess, "duration", pint(pick, "duration_min", 1, 600, 90) * 60);
        let _ = set_enum(sess, "duration_type", "GameModeSelectionDuration_TIME");
    } else if short == "INSTANT_RACE" {
        // the RACE TYPE toggle: laps, or SECONDS when timed
        set_race_duration(sess, pick);
        let pos = pint(pick, "starting_position", 0, 40, 0);
        if pos != 0 {
            set_i32(sess, "starting_position", pos);
        }
    }
    if AI_MODES.contains(&short.as_str()) {
        set_i32(sess, "num_opponents", pint(pick, "num_opponents", 1, MAX_OPPONENTS, 10));
        let mut lo = pint(pick, "skill_min", SKILL_MIN, SKILL_MAX, 80);
        let mut hi = pint(pick, "skill_max", SKILL_MIN, SKILL_MAX, 95);
        if hi < lo {
            std::mem::swap(&mut lo, &mut hi);
        }
        set_i32(sess, "min_strength", lo);
        set_i32(sess, "max_strength", hi);
        sess.set_field_by_name("single_make", PV::Bool(grid_mode(pick) == "same"));
        // (the cars of an own grid come from the running game, see place_grid)
        let _ = set_enum(sess, "grid_type", "GameModeSelectionGridType_AUTO");
        let _ = set_enum(sess, "aggressivness", aggro(pick));
    }
}

/// A converted track's entry with the event name of this game mode (its
/// declaration names one per mode); other entries unchanged.
fn session_for_mode(ev: &Value, mode: &str) -> Value {
    let mut ev = ev.clone();
    if let Some(n) = ev.get("event_names").and_then(|e| crate::converttrack::event_for_mode(e, mode)) {
        ev["name"] = json!(n);
    }
    ev
}

/// A converted track's (track, layout, event) must exist in the game's
/// tables before a save names it: a stale or AC1-named selection has no
/// starting position and the game crashes loading it.
fn check_session(ev: &Value, mode: &str) -> Result<(), String> {
    if ev.get("converted") != Some(&json!(true)) {
        return Ok(());
    }
    let s = session_for_mode(ev, mode);
    let (event, layout) = (s_or(s.get("name")), s_or(s.get("layout")));
    if event.is_empty() || layout.is_empty() {
        return Err(format!("{} has no {mode} session in its declaration - convert and install it again", s_or(s.get("track"))));
    }
    match crate::converttrack::tables_have_event(&event, &layout) {
        Some(false) => Err(format!("\"{event}\" ({layout}) is not in the game's track list - install the track again from Convert")),
        _ => Ok(()),
    }
}

/// Ask the page again while it is still loading: what it was told then was
/// lost, and the session started with the last track.
fn when_ready(ask: impl Fn() -> Result<Value, String>) -> Result<Result<Value, String>, Cancelled> {
    let t = Instant::now();
    loop {
        let r = ask();
        let loading = r.as_ref().map_or(true, |v| ["no-GAMEMODESELECTION", "no-VEHICLES"].iter().any(|n| val_str(v).starts_with(n)));
        if !loading || t.elapsed() > Duration::from_secs(12) || !game_running() {
            return Ok(r);
        }
        sleep(0.4)?;
    }
}

/// The car that was picked is the game's current one, or the reason why not.
/// ⚠ Whatever the game answered was taken for a yes: asked while the menu
/// still loaded its cars (3 of 10 changes of car in a running game), the
/// session started with the car before. A trim of the same model was never
/// asked for, and of another the first one came.
fn choose_car(car: &str) -> Result<Result<(), String>, Cancelled> {
    let model = car_model(car);
    if model.is_empty() {
        return Ok(Ok(()));
    }
    let (have, trim) = gameui::current_car();
    if have == model && (trim == car || car == model) {
        logs::info(format!("drive car already {have} ({trim})"));
        return Ok(Ok(()));
    }
    set(json!({"phase": "selecting_car", "hint": format!("setting {model}")}));
    let r = when_ready(|| gameui::select_car(&model, car))?;
    logs::info(format!("drive set car: {}", r.as_ref().map_or_else(|e| e.clone(), py_repr)));
    Ok(car_taken(r.map(|v| val_str(&v))))
}

fn car_taken(said: Result<String, String>) -> Result<(), String> {
    match said {
        Ok(s) if s.starts_with("set:") => Ok(()),
        Ok(s) if s.starts_with("not-found") => Err("the game does not have this car in its list. Close the game once, then press Drive again.".into()),
        Ok(s) if s.starts_with("no-") => Err("the game's menu did not load its cars. Press Drive again.".into()),
        Ok(s) => Err(format!("could not set car: {s}")),
        Err(e) => Err(format!("could not set car: {e}")),
    }
}

/// `now` is "Name/Layout" of the game's page.
fn same_track(want: &str, now: &str) -> bool {
    let name = now.rsplit_once('/').map_or(now, |x| x.0);
    name.trim().to_lowercase() == want.trim().to_lowercase()
}

fn no_such_track(pick: &Map<String, Value>) -> String {
    match s_or(get(pick, "custom_track")).trim() {
        "" => "that track is not in the list - pick one again".into(),
        n => format!("{n} is not in the game (yet) - is it still being built, or was it removed?"),
    }
}

fn event(pick: &Map<String, Value>) -> Option<Value> {
    let tracks = content::tracks().get("tracks").and_then(|t| t.as_array()).cloned().unwrap_or_default();
    let name = s_or(get(pick, "custom_track")).trim().to_string();
    if !name.is_empty() {
        if let Some(hit) = tracks.iter().find(|t| {
            let c = s_or(t.get("custom_track"));
            (if c.is_empty() { s_or(t.get("track")) } else { c }) == name
        }) {
            return Some(hit.clone());
        }
        // (a map with several layouts, named without one: its first)
        if let Some(hit) = tracks.iter().find(|t| t.get("mod").map_or(false, |m| truthy(Some(m))) && s_or(t.get("track")) == name) {
            return Some(hit.clone());
        }
        // ⚠ never another track instead: a map that is not built yet started
        // the last one
        return None;
    }
    let idx = int0(get(pick, "track_index"));
    tracks.into_iter().find(|t| t.get("index").and_then(py_int) == Some(idx) && t.get("index").map(|v| v.is_number()).unwrap_or(false))
}

/// Set initial_grip on the weather preset this session uses (matched on
/// the enum SUFFIX: two grip enums exist).
fn set_grip(last: &mut DynamicMessage, wname: &str, grip: &str) -> bool {
    let want = { let g = grip.trim().to_uppercase(); if g.is_empty() { "OPTIMUM".into() } else { g } };
    let PV::List(list) = last.get_field_by_name_mut("weather_data").unwrap() else { return false };
    let Some(PV::Message(first)) = list.first() else { return false };
    let d = first.descriptor();
    let Some(gf) = d.get_field_by_name("initial_grip") else { return false };
    let Some(genum) = gf.kind().as_enum().cloned() else { return false };
    let Some(val) = genum.values().find(|v| v.name().rsplit('_').next().unwrap_or("").to_uppercase() == want) else {
        let names: Vec<String> = genum.values().map(|v| v.name().to_string()).collect();
        logs::warn(format!("drive unknown grip {grip} (have {})", names.join(", ")));
        return false;
    };
    let target = d.get_field_by_name("type").and_then(|t| t.kind().as_enum().cloned()).and_then(|e| e.get_value_by_name(wname)).map(|v| v.number());
    let mut hit = false;
    let any = !list.is_empty();
    for w in list.iter_mut() {
        let PV::Message(w) = w else { continue };
        if let Some(t) = target {
            if w.get_field_by_name("type").and_then(|v| v.as_enum_number()) != Some(t) {
                continue;
            }
        }
        w.set_field_by_name("initial_grip", PV::EnumNumber(val.number()));
        hit = true;
    }
    if !hit && any {
        logs::warn(format!("drive: no weather_data entry for {wname}; grip not applied"));
    }
    hit
}

fn car_model(preset_id: &str) -> String {
    if preset_id.is_empty() {
        return String::new();
    }
    let cars = content::cars().get("cars").and_then(|c| c.as_array()).cloned().unwrap_or_default();
    if let Some(m) = cars.iter().find(|c| c.get("id").and_then(|v| v.as_str()) == Some(preset_id)).map(|c| s_or(c.get("model"))).filter(|m| !m.is_empty()) {
        return m;
    }
    let t = carsmap::table(false);
    let presets = t.get("presets");
    let m = presets.and_then(|p| p.get(preset_id)).map(|v| s_or(Some(v))).filter(|s| !s.is_empty())
        .or_else(|| presets.and_then(|p| p.get(preset_id.to_lowercase())).map(|v| s_or(Some(v))).filter(|s| !s.is_empty()));
    m.unwrap_or_else(|| preset_id.to_string())
}

/// The first original once (.bak_acecm) plus a history copy, both atomic.
/// ⚠ The caller stops on Err: no save is rewritten without its backup.
fn backup(path: &Path) -> std::io::Result<()> {
    if !path.is_file() {
        return Ok(());
    }
    let bak = PathBuf::from(format!("{}.bak_acecm", path.display()));
    crate::safefs::backup_once(path, &bak)?;
    crate::safefs::copy_atomic(path, &gamesettings::history_path(path))
}

/// Atomic and flushed: the game we launch next reads it at once.
fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    crate::safefs::write_atomic(path, bytes)
}

/// Stamp GameModeSave + lastgamemode under `root` so the game has
/// something to load. (`root` is the game's settings folder.)
pub fn write_gamemode_into(root: &Path, pick: &Map<String, Value>, check_game: bool) -> Value {
    if check_game && game_running() {
        return json!({"ok": false, "error": "close the game first — it reads these saves at boot and overwrites them on exit"});
    }
    let Some(ev) = event(pick) else {
        return json!({"ok": false, "error": no_such_track(pick)});
    };
    let mode = mode_name(pick);
    if let Err(e) = check_session(&ev, &mode) {
        return json!({"ok": false, "error": e});
    }
    let ev = session_for_mode(&ev, &mode);
    let gmdir = root.join("GameModes");
    let _ = std::fs::create_dir_all(&gmdir);
    let save_path = gmdir.join(format!("{mode}.gamemodesave"));
    let last_path = gmdir.join("gamemode.lastgamemode");
    let Some(desc) = protos::find("GameModeSave") else {
        return json!({"ok": false, "error": protos::missing("GameModeSave")});
    };
    let mut obj = match std::fs::read(&save_path) {
        Ok(b) => match DynamicMessage::decode(desc.clone(), b.as_slice()) {
            Ok(m) => m,
            Err(e) => return json!({"ok": false, "error": format!("DecodeError: {e}")}),
        },
        Err(_) => DynamicMessage::new(desc),
    };
    if let Err(e) = set_enum(&mut obj, "type", &mode) {
        return json!({"ok": false, "error": e});
    }
    apply_mode_fields(&mut obj, pick, &mode);
    let hour = pint(pick, "tod_hour", 0, 23, 13);
    // the start-time slider steps in 5 minutes
    let minute = (pint(pick, "tod_minute", 0, 59, 0) / START_TIME_STEP_MIN * START_TIME_STEP_MIN).min(55);
    let tm = time_mult(pick) as f32;
    {
        let PV::Message(sess) = &mut sessions_mut(&mut obj)[0] else { unreachable!() };
        if str_field(sess, "name").is_empty() {
            let g = { let g = s_or(get(pick, "game_mode")); if g.is_empty() { "PRACTICE".into() } else { g } };
            sess.set_field_by_name("name", PV::String(py_title(&g.replace('_', " "))));
        }
    }
    for s in sessions_mut(&mut obj).iter_mut() {
        let PV::Message(s) = s else { continue };
        {
            let tod = sub_mut(s, "time_of_day");
            if i32_field(tod, "year") == 0 {
                set_i32(tod, "year", 2014);
                set_i32(tod, "month", 8);
                set_i32(tod, "day", 15);
            }
            set_i32(tod, "hour", hour);
            set_i32(tod, "minute", minute);
            // the TIME MULTIPLIER slider
            tod.set_field_by_name("time_multiplier", PV::F32(tm));
        }
        let ti = sub_mut(s, "track_item");
        let pick_s = |k: &str| s_or(ev.get(k));
        let name = { let n = pick_s("track"); if n.is_empty() { str_field(ti, "name") } else { n } };
        ti.set_field_by_name("name", PV::String(name));
        let layout = { let n = pick_s("layout"); if n.is_empty() { str_field(ti, "layout") } else { n } };
        ti.set_field_by_name("layout", PV::String(layout));
        let evn = { let n = pick_s("name"); let n = if n.is_empty() { pick_s("event_name") } else { n }; if n.is_empty() { str_field(ti, "event_name") } else { n } };
        ti.set_field_by_name("event_name", PV::String(evn));
        if truthy(ev.get("length_m")) {
            set_i32(ti, "track_length", int0(ev.get("length_m")));
        }
        ti.set_field_by_name("nation", PV::String(String::new()));
        ti.set_field_by_name("continent", PV::String(String::new()));
        ti.set_field_by_name("is_enabled", PV::Bool(true));
    }
    let car = s_or(get(pick, "car"));
    let model = car_model(&car);
    if !model.is_empty() && !AI_MODES.contains(&mode_short(pick).as_str()) {
        let cars = content::cars().get("cars").and_then(|c| c.as_array()).cloned().unwrap_or_default();
        let label = cars.iter().find(|c| c.get("id").and_then(|v| v.as_str()) == Some(car.as_str()))
            .map(|c| s_or(c.get("label"))).filter(|l| !l.is_empty()).unwrap_or_else(|| model.clone());
        let PV::Message(sess) = &mut sessions_mut(&mut obj)[0] else { unreachable!() };
        let mfd = sess.descriptor().get_field_by_name("models").unwrap();
        let mut m = DynamicMessage::new(mfd.kind().as_message().unwrap().clone());
        m.set_field_by_name("name", PV::String(model.clone()));
        m.set_field_by_name("display_name", PV::String(label));
        m.set_field_by_name("is_enabled", PV::Bool(true));
        sess.set_field(&mfd, PV::List(vec![PV::Message(m)]));
    }
    if let Err(e) = backup(&save_path) {
        return json!({"ok": false, "error": format!("could not back up {}: {e}", save_path.display())});
    }
    // ⚠ explicit flush + fsync: the game we launch next reads it at once
    use prost::Message;
    if let Err(e) = write_synced(&save_path, &obj.encode_to_vec()) {
        return json!({"ok": false, "error": format!("{e}")});
    }
    let weather = { let w = s_or(get(pick, "weather")); if w.is_empty() { "CLEAR".into() } else { w } };
    let wname = format!("GameModeSelectionWeatherType_{}", weather.trim().to_uppercase());
    if let (Some(ld), true) = (protos::find("LastGameMode"), last_path.is_file()) {
        if let Ok(b) = std::fs::read(&last_path) {
            if let Ok(mut last) = DynamicMessage::decode(ld, b.as_slice()) {
                let _ = set_enum(&mut last, "type", &mode);
                // weather_type is the selected preset; weather_data[] is the library
                if set_enum(&mut last, "weather_type", &wname).is_err() {
                    logs::warn(format!("drive unknown weather {wname}"));
                }
                if let PV::List(list) = last.get_field_by_name_mut("weather_data").unwrap() {
                    if let Some(PV::Message(first)) = list.first_mut() {
                        let clear = first.descriptor().get_field_by_name("type").and_then(|t| t.kind().as_enum().cloned())
                            .and_then(|e| e.get_value_by_name("GameModeSelectionWeatherType_CLEAR")).map(|v| v.number());
                        if let Some(c) = clear {
                            if first.get_field_by_name("type").and_then(|v| v.as_enum_number()) != Some(c) {
                                first.set_field_by_name("type", PV::EnumNumber(c));
                            }
                        }
                    }
                }
                // grip is PER WEATHER PRESET: only the one this session uses
                let grip = { let g = s_or(get(pick, "grip")); if g.is_empty() { "OPTIMUM".into() } else { g } };
                set_grip(&mut last, &wname, &grip);
                match backup(&last_path) {
                    Ok(()) => { let _ = write_synced(&last_path, &last.encode_to_vec()); }
                    Err(e) => logs::warn(format!("drive: {} not updated, backup failed: {e}", last_path.display())),
                }
            }
        }
    }
    let PV::Message(sess) = &sessions_mut(&mut obj)[0] else { unreachable!() };
    let sess = sess.clone();
    let ti = match sess.get_field_by_name("track_item").map(|c| c.into_owned()) { Some(PV::Message(m)) => m, _ => unreachable!() };
    let ai = AI_MODES.contains(&mode_short(pick).as_str());
    logs::info(format!("drive wrote {mode} track={}/{} car={model} weather={wname} tod={hour:02}:{minute:02} ai={} skill={}-{}",
        str_field(&ti, "name"), str_field(&ti, "layout"),
        if ai { i32_field(&sess, "num_opponents") } else { 0 },
        i32_field(&sess, "min_strength"), i32_field(&sess, "max_strength")));
    json!({"ok": true, "mode": mode, "save": save_path.to_string_lossy(),
           "track": str_field(&ti, "name"), "layout": str_field(&ti, "layout"), "car_model": model,
           "weather": wname, "tod_hour": hour, "tod_minute": minute,
           "num_opponents": i32_field(&sess, "num_opponents")})
}

/// str.title()
fn py_title(s: &str) -> String {
    let mut out = String::new();
    let mut prev_alpha = false;
    for c in s.chars() {
        if c.is_alphabetic() {
            if prev_alpha { out.extend(c.to_lowercase()) } else { out.extend(c.to_uppercase()) }
            prev_alpha = true;
        } else {
            out.push(c);
            prev_alpha = false;
        }
    }
    out
}

fn write_gamemode(pick: &Map<String, Value>) -> Value {
    write_gamemode_into(Path::new(&gamesettings::settings_dir()), pick, true)
}

// ------------------------------------------------------------ the proxy --
fn norm(p: &str) -> String {
    let a = std::path::absolute(p).unwrap_or_else(|_| PathBuf::from(p));
    let s = a.to_string_lossy().replace('/', "\\");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

/// The client is rewritten to localhost:448; without the proxy the garage
/// cannot list/set cars. Replaces a proxy serving another data folder.
pub fn ensure_backend() -> Value {
    let st = backend::state();
    if truthy(st.get("listening")) {
        let theirs = s_or(backend::join_state().get("lobby"));
        let mine = lobby::path().to_string_lossy().into_owned();
        if !theirs.is_empty() && norm(&theirs) == norm(&mine) {
            return json!({"ok": true, "already": true});
        }
        logs::info(format!("backend on the port serves {}, not {mine:?}; replacing it",
            if theirs.is_empty() { "'(unknown)'".to_string() } else { format!("{theirs:?}") }));
        backend::stop();
        // ⚠ only OUR proxy/backend, by its command line: anything else on
        // these ports belongs to another program and is not ours to kill
        let port = config::load().get("backend_port").and_then(|v| v.as_i64()).unwrap_or(448);
        for p in [port as u16, 8093] {
            for pid in backend::ours_on_port(p) {
                procs::kill(pid);
            }
        }
        let _ = sleep(1.0);
        for p in [port as u16, 8093] {
            let me = std::process::id();
            if let Some(pid) = procs::tcp_listen_pids(p).into_iter().find(|x| *x != me) {
                let exe = procs::exe_path(pid);
                let name = Path::new(&exe).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| format!("pid {pid}"));
                return json!({"ok": false, "error": format!("port {p} is held by {name} - close it (or change backend_port in Settings) and try again")});
            }
        }
    }
    backend::start("proxy")
}

fn stop_leftover_server() {
    if let Some(prof) = profiles::load().into_iter().find(|p| p.get("id").and_then(|v| v.as_str()) == Some(DRIVE_ID)) {
        if truthy(serverproc::status(&prof).get("running")) {
            serverproc::stop(DRIVE_ID);
            logs::info("drive stopped leftover Quick Drive dedicated server");
        }
    }
}

fn car_ids_of(sv: &Value) -> Vec<String> {
    let mut raw = Vec::new();
    let list = |k: &str| sv.get(k).and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut all = list("allowed_cars_list");
    let full = list("allowed_cars_list_full");
    all.extend(if !full.is_empty() { full } else { list("cars") });
    for x in all {
        if x.is_object() {
            let a = s_or(x.get("car_name"));
            let a = if a.is_empty() { s_or(x.get("name")) } else { a };
            raw.push(if a.is_empty() { s_or(x.get("id")) } else { a });
        } else {
            raw.push(s_or(Some(&x)));
        }
    }
    raw.into_iter().filter(|c| !c.is_empty()).collect()
}

fn car_allowed(sv: &Value, car_id: &str) -> bool {
    let allow = car_ids_of(sv);
    if allow.is_empty() || allow.iter().any(|a| a == car_id) {
        return true;
    }
    let blob = format!("{car_id} {}", car_model(car_id));
    allow.iter().any(|a| blob.contains(a.as_str()))
}

fn find_local(pick: &Map<String, Value>) -> Option<Value> {
    let lid = { let l = s_or(get(pick, "local_id")); if l.is_empty() { s_or(get(pick, "server_id")) } else { l } }.trim().to_string();
    if lid.is_empty() {
        return None;
    }
    profiles::load().into_iter().find(|p| p.get("id").and_then(|v| v.as_str()) == Some(lid.as_str()))
}

/// Make this profile list in the in-game browser with truthful ads.
pub fn publish_local(profile_id: &str) -> Value {
    let Some(mut prof) = profiles::load().into_iter().find(|p| p.get("id").and_then(|v| v.as_str()) == Some(profile_id)) else {
        return json!({"ok": false, "error": "no such server profile"});
    };
    let mut changed = false;
    if truthy(prof.get("no_lobby")) {
        prof["no_lobby"] = json!(false);
        serverproc::upsert(&prof);
        changed = true;
    }
    let ad = lobby::write(&prof);
    let be = ensure_backend();
    let st = backend::state();
    json!({
        "ok": truthy(st.get("listening")) || truthy(be.get("ok")),
        "listed": true,
        "cleared_private": changed,
        "ad": {"name": ad.get("server_name"), "track": ad.get("track"), "layout": ad.get("layout"),
               "tcp_port": ad.get("tcp_port"), "cars": ad.get("cars").filter(|c| truthy(Some(c))).cloned().unwrap_or(json!([])),
               "lan_ip": ad.get("lan_ip")},
        "backend": truthy(st.get("listening")),
        "hint": "Open Multiplayer in-game — the row is tagged [ACECM]. Friends on the LAN see the same name at your LAN IP.",
    })
}

fn port_open(port: i64) -> bool {
    if !(1..=65535).contains(&port) {
        return false;
    }
    std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port as u16)), Duration::from_millis(400)).is_ok()
}

fn tcp_of(prof: &Value) -> i64 {
    let t = int0(prof.get("tcp_port"));
    if t == 0 { 9700 } else { t }
}

/// HTTP answering is not enough - join uses the TCP port.
fn wait_server(prof: &Value, seconds: f64) -> Result<Value, Cancelled> {
    let tcp = tcp_of(prof);
    let until = Instant::now() + Duration::from_secs_f64(seconds);
    let mut last = json!({});
    while Instant::now() < until {
        last = serverproc::status(prof);
        last["tcp_open"] = json!(port_open(tcp));
        if truthy(last.get("tcp_open")) {
            return Ok(last);
        }
        sleep(0.3)?;
    }
    last["tcp_open"] = json!(port_open(tcp));
    Ok(last)
}

fn clients(prof: &Value) -> i64 {
    int0(serverproc::status(prof).get("clients"))
}

fn launch_summary(launched: &Value) -> Value {
    let mut m = Map::new();
    for k in ["ok", "error", "via", "backend", "inspector_patched", "needs_admin"] {
        if let Some(v) = launched.get(k) {
            m.insert(k.into(), v.clone());
        }
    }
    Value::Object(m)
}

fn pick_keys(v: &Value, keys: &[&str]) -> Value {
    let mut m = Map::new();
    for k in keys {
        if let Some(x) = v.get(*k) {
            m.insert((*k).into(), x.clone());
        }
    }
    Value::Object(m)
}

fn err_of(v: &Value, fallback: &str) -> String {
    let e = s_or(v.get("error"));
    if e.is_empty() { fallback.to_string() } else { e }
}

/// launch with -no_intro; Err(fault) when it did not take
/// Close a running game before a Drive join/start. ⚠ Steering an already
/// open game was never reliable (idle/attract screen, half-loaded pages, a
/// backend link from an older proxy), so every Drive starts from a cold
/// launch. Quits through the menu first so the game saves its settings;
/// force-closes only if it is still up after 20 s.
fn close_running_game() -> Result<(), Cancelled> {
    if !game_running() {
        return Ok(());
    }
    set(json!({"phase": "quitting_game", "hint": "closing the running game for a clean start"}));
    let q = gameui::quit_game();
    logs::info(format!("drive: closing the running game first: {q}"));
    let t0 = Instant::now();
    // (the processes themselves, not the 1.5 s old list of them)
    let pids = procs::pids_named(&["AssettoCorsaEVO"]);
    while pids.iter().any(|p| procs::alive(*p)) && t0.elapsed() < Duration::from_secs(20) {
        sleep(0.2)?;
    }
    let gone = !pids.iter().any(|p| procs::alive(*p));
    let t1 = Instant::now();
    loop {
        procs::invalidate_snapshot();
        // (ended, but still listed for a moment)
        if !gone || !game_running() || t1.elapsed() > Duration::from_secs(3) {
            break;
        }
        sleep(0.2)?;
    }
    if game_running() {
        for pid in procs::pids_named(&["AssettoCorsaEVO"]) {
            procs::kill(pid);
        }
        logs::info("drive: game did not quit in 20 s; force-closed it");
    }
    let t1 = Instant::now();
    while game_running() && t1.elapsed() < Duration::from_secs(10) {
        sleep(0.2)?;
        procs::invalidate_snapshot();
    }
    // Steam needs a moment to see the old instance gone before IT launches
    // again; our own start only needs the game's files let go of
    sleep(if launch::goes_direct() { 1.0 } else { 3.0 })?;
    Ok(())
}

/// Anything put into the mods folder since `start` (epoch seconds)? The game
/// reads its packages once, as it starts.
fn mods_changed_since(start: i64) -> bool {
    // (a copied file keeps the time of its original, but is made now)
    let since = |p: &Path, t0: i64| std::fs::metadata(p).map_or(false, |m| [m.modified(), m.created()].into_iter().flatten()
        .any(|t| t.duration_since(UNIX_EPOCH).map_or(false, |d| d.as_secs() as i64 > t0)));
    let mods = PathBuf::from(crate::mods::client_mods_dir());
    // (tracks are read from the disk each time one is loaded; only the lists of
    // them, in the game's own package, are read once)
    let lists = crate::trackdeploy::client_kspkg().map(PathBuf::from);
    let has_new = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        // (cars given to the running game are no reason for a new start)
        since(&e.path(), start - 2) && n.to_lowercase().ends_with(".kspkg") && !crate::liveadd::in_or_coming(&n)
    });
    // (not the date of the folder: maps are swapped in through it. A package
    // moved here with its old dates is missed: then the game does not find the
    // car, and is started anew for that)
    // (the lists cannot change while the game runs, but do right before it starts)
    has_new(&mods) || crate::liveadd::track_failed() || lists.is_some_and(|l| since(&l, start))
}

/// The running game's log and when that game started.
fn running_log() -> Option<(PathBuf, i64)> {
    let dir = Path::new(&gamesettings::settings_dir()).join("Logs");
    let path = std::fs::read_dir(dir).ok()?.flatten().filter(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        n.starts_with("log-") && n.ends_with(".txt")
    }).filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).max_by_key(|x| x.0)?.1;
    let mut head = vec![];
    std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(&path).ok()?, 4000), &mut head).ok()?;
    let t = first_log_stamp(&String::from_utf8_lossy(&head))?;
    Some((path, t))
}

/// Is the game on its way into a session? It says where each loading page
/// leads (the garage: "paintshop"), and when the loading is done. For seconds
/// after a server took us in, its page still looks like the garage's.
fn loading_session(log: &[u8]) -> bool {
    let key = b"\"goto_loadingpage\" parameters: \"";
    memchr::memmem::rfind(log, key).is_some_and(|i| {
        let rest = &log[i + key.len()..];
        !rest.starts_with(b"paintshop") && memchr::memmem::find(rest, b"===== Loading complete").is_none()
    })
}

/// Is the garage built after a session, and the menu's own page in its place?
/// The game opens its loading page ("paintshop"), builds the garage, sends the
/// menu back to where the session came from ("goto_origin") and that page
/// reports ("Arming"). ⚠ A menu page opened by us before that looks the same,
/// but it goes away under us: a car set just then crashed the game (2 of 33
/// changes of session), or was not taken.
fn garage_settled(log: &[u8]) -> bool {
    let find = memchr::memmem::find;
    let key = b"\"goto_loadingpage\" parameters: \"";
    let Some(i) = memchr::memmem::rfind(log, key) else { return true };
    let rest = &log[i + key.len()..];
    if !rest.starts_with(b"paintshop") {
        return true;
    }
    let there = [&b"command: \"goto_origin\""[..], b"command: \"goto\" parameters: \"menu.html\""];
    there.iter().filter_map(|k| find(rest, k)).min().is_some_and(|j| find(&rest[j..], b"Arming UIGameModeEvent").is_some())
}

/// Take the running game back to its garage, to go on from there without a new
/// start. Err(why not): it has to be started anew.
fn garage_of_running_game() -> Result<Result<(), String>, Cancelled> {
    let no = |s: &str| Ok(Err(s.to_string()));
    if !config::load().get("keep_game").and_then(|v| v.as_bool()).unwrap_or(true) {
        return no("switched off in Settings");
    }
    if job_get("cold") == json!(true) {
        return no("it did not work with the running game");
    }
    // another Drive was at it a moment ago: it may have just started the game
    let fresh = job_get("replaced") == json!(true);
    let t = Instant::now();
    while fresh && game_running() && gameui::page_clock().is_none() && t.elapsed() < Duration::from_secs(120) {
        set(json!({"phase": "waiting_for_menu", "hint": "waiting for the game"}));
        sleep(0.5)?;
    }
    if !gameui::listening() {
        return no("its menu cannot be reached");
    }
    let Some((log, start)) = running_log() else { return no("no log of it") };
    if mods_changed_since(start) {
        return no("the mods have changed since it started");
    }
    let Some(t0) = gameui::page_clock() else { return no("its menu does not answer") };
    sleep(0.3)?;
    if gameui::page_clock().map_or(true, |t| t <= t0) {
        gameui::wake();
        sleep(0.7)?;
        if gameui::page_clock().map_or(true, |t| t <= t0) {
            return no("its menu is stuck");
        }
    }
    set(json!({"phase": "leaving_session", "hint": "back to the garage"}));
    // (a session that is still loading takes the wish to leave only at its end)
    let mut until = Instant::now() + Duration::from_secs(120);
    let (mut left, mut home, mut flushed) = (None::<Instant>, None::<Instant>, None::<Instant>);
    let mut unsettled = None::<Instant>;
    let every = |t: &mut Option<Instant>, s: u64| {
        let go = t.map_or(true, |t| t.elapsed() >= Duration::from_secs(s));
        if go { *t = Some(Instant::now()); }
        go
    };
    while Instant::now() < until && game_running() {
        let boot = gameui::boot_state();
        let page = gameui::boot_page(&boot);
        // on its way into a session: the page is still the garage's
        if boot.contains("|Session|") {
            set(json!({"phase": "leaving_session", "hint": "waiting for the last session to load"}));
            sleep(0.4)?;
            continue;
        }
        // (on the loading page, where that Drive would have gone on from)
        let there = gameui::home_ready(&boot) || fresh && page == "intro" && gameui::loading_ready(&boot);
        if there && boot.contains("|car|") {
            // (the end of the loading may wait in the log's memory)
            if every(&mut flushed, 4) {
                gameui::flush_log();
                sleep(0.3)?;
            }
            if std::fs::read(&log).is_ok_and(|b| loading_session(&b)) {
                set(json!({"phase": "leaving_session", "hint": "waiting for the last session to load"}));
                sleep(0.5)?;
                continue;
            }
            if page != "intro" {
                gameui::flush_log();
                sleep(0.15)?;
                let since = *unsettled.get_or_insert_with(Instant::now);
                if since.elapsed() < Duration::from_secs(15) {
                    if !std::fs::read(&log).is_ok_and(|b| garage_settled(&b)) {
                        set(json!({"phase": "leaving_session", "hint": "waiting for the garage"}));
                        sleep(0.15)?;
                        continue;
                    }
                    // (the page that was asked above may have been the one before)
                    if !gameui::boot_state().contains("|car|") {
                        sleep(0.3)?;
                        continue;
                    }
                } else {
                    logs::warn("drive: the log did not say that the garage is ready, going on");
                }
            }
            // what the last session left in the log's memory belongs to it
            // new cars go in here, in the garage
            let t = Instant::now();
            while crate::liveadd::pending() && t.elapsed() < Duration::from_secs(25) {
                set(json!({"phase": "leaving_session", "hint": "putting what is new into the game"}));
                sleep(0.3)?;
            }
            gameui::forget_joins();
            gameui::flush_log();
            sleep(0.5)?;
            let at = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0);
            job_put("kept", json!({"log": log.to_string_lossy(), "at": at}));
            // on the loading page, where a Drive that was replaced left the
            // game: its menu is still to be opened (it waited there for good)
            if page == "intro" {
                job_put("early", json!(true));
                job_put("garage", json!(true));
            }
            logs::info(format!("drive: going on with the running game ({page})"));
            return Ok(Ok(()));
        }
        // (the pit menu knows a car, the track itself does not)
        if boot.contains("|nocar|") || page.contains("ingame") || gameui::in_pits(Some(&boot)) {
            if !tell_car() && t.elapsed() < Duration::from_secs(20) {
                sleep(0.5)?;
                continue;
            }
            if every(&mut left, 12) {
                let r = gameui::leave_session();
                logs::info(format!("drive: leaving the session ({boot}): {r}"));
                if r.get("value") == Some(&json!("exit")) {
                    until = until.min(Instant::now() + Duration::from_secs(30));
                } else {
                    left = None;
                }
            }
        // (out of a session just now, the game opens its menu itself)
        } else if boot.contains("|car|") && page != "intro" && left.map_or(true, |l| l.elapsed() > Duration::from_secs(10)) && every(&mut home, 4) {
            logs::info(format!("drive: on {page:?}, sending the menu home: {}", py_repr(&gameui::go_home())));
        }
        sleep(0.4)?;
    }
    no("it did not get back to its garage")
}

fn kept() -> bool {
    job_get("kept").is_object()
}

/// The car (preset) of a game that was started straight into a session.
/// ⚠ It stays the car the game names itself with to every server from then on,
/// its own one too, whatever is chosen in the garage: seen as an M4 on the
/// track after a start with the M4 and a session with the R8.
fn started_with() -> Option<String> {
    started_with_in(&std::fs::read(running_log()?.0).ok()?)
}

fn started_with_in(log: &[u8]) -> Option<String> {
    memchr::memmem::find(&log[..log.len().min(65536)], b"-startup_season=")?;
    let key = b"DebugCar:[pys lock] ";
    let i = memchr::memmem::find(log, key)? + key.len();
    let line = log[i..].split(|c| *c == b'\n').next()?;
    // <the car's id>/<preset>/ (..)
    String::from_utf8_lossy(line).split('/').nth(1).filter(|p| p.starts_with("preset_")).map(String::from)
}

/// Go on with the running game (true), or close it for a new start.
/// `there`: the car to come to a server with.
fn keep_or_close(there: Option<&str>) -> Result<bool, Cancelled> {
    if !game_running() {
        return Ok(false);
    }
    if let Some((car, was)) = there.filter(|c| !c.is_empty()).and_then(|c| Some((c, started_with()?))).filter(|(c, was)| c != was) {
        logs::info(format!("drive: a new start of the game: it was started with {was} and would come to the server with it, not with {car}"));
        close_running_game()?;
        return Ok(false);
    }
    match garage_of_running_game()? {
        Ok(()) => Ok(true),
        Err(why) => {
            logs::info(format!("drive: a new start of the game: {why}"));
            close_running_game()?;
            Ok(false)
        }
    }
}

/// Did the dedicated server's own log end with the lobby's UDP shutdown?
fn server_log_says_unreachable() -> bool {
    let Some(home) = std::env::var_os("USERPROFILE") else { return false };
    let f = Path::new(&home).join("Saved Games").join("ACE-Server").join("Assetto Corsa EVO Server.txt");
    let Ok(b) = std::fs::read(&f) else { return false };
    let tail = String::from_utf8_lossy(&b[b.len().saturating_sub(16384)..]).into_owned();
    tail.contains("can't be reached by UDP")
}

/// Start the game, without its menu when Settings says so (startpatch.rs):
/// it then stays on its loading page, where a session can be started or a
/// server joined just as well. `early()` tells which it was.
fn launch_game() -> Result<(), String> {
    launch_game_with(None)
}

/// `direct`: the option that takes it straight into a session (directstart.rs).
fn launch_game_with(direct: Option<&str>) -> Result<(), String> {
    let mut args = vec!["-no_intro".to_string()];
    let skip = direct.is_none() && startpatch::skip_menu();
    if skip {
        args.push(startpatch::SKIP_FLAG.into());
    }
    args.extend(direct.map(String::from));
    job_put("early", json!(false));
    *UNTOLD.lock().unwrap() = None;
    let launched = launch::launch_game(&args);
    job_put("launch", launch_summary(&launched));
    if !truthy(launched.get("ok")) {
        return Err(err_of(&launched, "could not launch"));
    }
    // (through Steam no option reaches the game: it opens its menu)
    job_put("early", json!(skip && truthy(launched.get("flags_delivered"))));
    Ok(())
}

fn early() -> bool {
    job_get("early") == json!(true)
}

/// The garage scene is loaded: the game has asked for the page the mod puts in
/// the menu's place. (⚠ A menu opened before that is covered by it.)
fn garage_loaded() -> bool {
    job_get("garage") == json!(true) || this_boot_log().contains("goto_loadingpage\" parameters: \"paintshop\" parameters: \"main/main\"")
}

/// Never leave the player on the loading page: open the menu if nothing has
/// been started from there. The game may still be on its way to that page
/// (Drive cancelled early), so this waits for it, in the background.
fn open_menu_if_waiting(why: &str) {
    if !early() || !game_running() {
        return;
    }
    job_put("early", json!(false));
    let (why, drive) = (why.to_string(), job_get("started"));
    let step = move |since: &mut Option<Instant>| -> bool {
        if !game_running() || session_live() || job_get("started") != drive {
            return true;
        }
        let boot = gameui::boot_state();
        let page = gameui::boot_page(&boot);
        if page.is_empty() || (page == "intro" && !gameui::loading_ready(&boot)) {
            return false;
        }
        if page != "intro" {
            return true;
        }
        if !garage_loaded() && since.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(25) {
            return false;
        }
        logs::info(format!("drive: opening the menu ({why}): {}", py_repr(&gameui::go_home())));
        true
    };
    let mut since = None;
    if step(&mut since) {
        return;
    }
    std::thread::spawn(move || {
        let until = Instant::now() + Duration::from_secs(180);
        while Instant::now() < until && !step(&mut since) {
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

fn launch_for_join() -> Result<(), String> {
    if kept() {
        return Ok(());
    }
    set(json!({"phase": "launching_game", "hint": "launching the game"}));
    launch_game()
}

fn run_local(pick: &Map<String, Value>) -> Result<(), Cancelled> {
    let Some(mut prof) = find_local(pick) else {
        set(json!({"phase": "failed", "fault": "pick one of your ACECM servers first"}));
        return Ok(());
    };
    let car = s_or(get(pick, "car"));
    if !car_allowed(&json!({"cars": servers::allowed_car_ids(&prof)}), &car) {
        set(json!({"phase": "failed", "fault": "that car is not on this server's allowed list"}));
        return Ok(());
    }
    if truthy(prof.get("no_lobby")) {
        prof["no_lobby"] = json!(false);
        serverproc::upsert(&prof);
    }
    set(json!({"phase": "starting_backend", "hint": "starting the lobby so it lists"}));
    ensure_backend();
    lobby::write(&prof);
    let tcp = tcp_of(&prof);
    let pname = { let n = s_or(prof.get("name")); n };
    let mut st = serverproc::status(&prof);
    if truthy(st.get("running")) && !truthy(wait_server(&prof, 6.0)?.get("tcp_open")) {
        // ⚠ stale "running": the record outlived the socket - restart it
        logs::info("drive: server marked running but TCP closed; restarting");
        serverproc::stop(&s_or(prof.get("id")));
        sleep(1.5)?;
        st = serverproc::status(&prof);
    }
    if !truthy(st.get("running")) {
        set(json!({"phase": "starting_server", "hint": format!("starting {}", if pname.is_empty() { "the server" } else { &pname })}));
        let started = serverproc::start(&prof);
        if !truthy(started.get("ok")) {
            set(json!({"phase": "failed", "fault": err_of(&started, "could not start the server")}));
            return Ok(());
        }
        set(json!({"phase": "starting_server", "hint": "waiting for the dedicated server"}));
        st = wait_server(&prof, 50.0)?;
        if !truthy(st.get("tcp_open")) {
            set(json!({"phase": "failed", "fault": format!("the dedicated server process started but never opened TCP {tcp} — Join would fail with 'socket did not respond'. Stop the server and start it again from Servers; check Logs if it dies on season/track load")}));
            return Ok(());
        }
    } else {
        st = wait_server(&prof, 12.0)?;
        if !truthy(st.get("tcp_open")) {
            set(json!({"phase": "failed", "fault": format!("ACECM thinks that server is running, but nothing is listening on 127.0.0.1:{tcp} — Stop it and Start & Join again")}));
            return Ok(());
        }
    }
    let _ = st;
    lobby::write(&prof);
    // ⚠ name the server we are advertising, or refresh() corrects the blob
    // from whichever server is running
    lobby::refresh(int0(prof.get("tcp_port")));
    let sv = json!({
        "server_id": s_or(prof.get("id")),
        "server_name": ({ let n = s_or(prof.get("name")); if n.is_empty() { "ACECM".to_string() } else { n } }),
        "server_ip": "127.0.0.1",
        "server_tcp_port": tcp,
        "server_udp_port": tcp,
        "cars": servers::allowed_car_ids(&prof),
    });
    keep_or_close(Some(&s_or(get(pick, "car"))))?;
    if let Err(f) = launch_for_join() {
        set(json!({"phase": "failed", "fault": f}));
        return Ok(());
    }
    // ⚠ Kunos's lobby UDP-probes a listed server and shuts it down when the
    // port is not reachable from outside (seconds after it starts) - the
    // join would then fail later with a misleading "wrong car" message
    if !truthy(serverproc::status(&prof).get("running")) {
        let why = if server_log_says_unreachable() {
            format!("Kunos's lobby shut your server down: port {tcp} (UDP and TCP) is not reachable from the internet. Forward it on your router (and allow it in Windows Firewall), or use a port you already forward")
        } else {
            "your server stopped while the game was starting — check Logs".to_string()
        };
        set(json!({"phase": "failed", "fault": why}));
        return Ok(());
    }
    // ⚠ never join a local server with the public pick's password/id
    let mut local_pick = pick.clone();
    local_pick.insert("password".into(), json!(crate::drivers::own_password(&prof)));
    local_pick.insert("server_id".into(), sv["server_id"].clone());
    let before = clients(&prof);
    let p2 = prof.clone();
    let joined = move || clients(&p2) > before;
    let poked = enter_and_join(&local_pick, &sv, Some(&joined))?;
    job_put("join", pick_keys(&poked, &["ok", "error", "note", "connected"]));
    if !truthy(poked.get("ok")) {
        set(json!({"phase": "failed", "fault": err_of(&poked, "could not join the local server")}));
        return Ok(());
    }
    let hint = if truthy(poked.get("connected")) { "connected — the server sees you, pit menu next".to_string() }
        else { let n = s_or(poked.get("note")); if n.is_empty() { "joining your server — pit menu next".into() } else { n } };
    set(json!({"phase": "launched", "hint": hint}));
    Ok(())
}

fn find_public(pick: &Map<String, Value>) -> Option<Value> {
    let sid = s_or(get(pick, "server_id")).trim().to_string();
    let ip = s_or(get(pick, "server_ip")).trim().to_string();
    let tcp = int0(get(pick, "server_tcp_port"));
    let list = backend::server_list();
    for s in list.get("servers").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
        if !sid.is_empty() && s_or(s.get("server_id")) == sid {
            return Some(s);
        }
        if !ip.is_empty() && int0(s.get("server_tcp_port")) == tcp && s_or(s.get("server_ip")) == ip {
            return Some(s);
        }
    }
    if !ip.is_empty() && tcp != 0 {
        let udp = get(pick, "server_udp_port").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!(tcp));
        let cars = get(pick, "allowed_cars").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!([]));
        return Some(json!({"server_name": ip, "server_ip": ip, "server_tcp_port": tcp, "server_udp_port": udp, "cars": cars}));
    }
    None
}

/// Wait until boot_state is this page (sp / mp / home). No extra goTo.
fn wait_page(want: &str, seconds: f64) -> Result<String, Cancelled> {
    let until = Instant::now() + Duration::from_secs_f64(seconds);
    let mut last = String::new();
    while Instant::now() < until {
        if !game_running() {
            return Ok(String::new());
        }
        let boot = gameui::boot_state();
        if !boot.is_empty() && boot != last {
            logs::info(format!("drive boot {boot}"));
            last = boot.clone();
        }
        if gameui::boot_page(&boot) == want && !gameui::paintshop_up(&boot) {
            return Ok(boot);
        }
        if gameui::session_loading(&boot) || gameui::in_pits(Some(&boot)) {
            return Ok(boot);
        }
        sleep(0.3)?;
    }
    Ok(last)
}

fn val_str(r: &Value) -> String {
    s_or(r.get("value"))
}

fn py_repr(v: &Value) -> String {
    // close enough to python's repr of a js_value dict for the log
    v.to_string()
}

/// Free roam alone on the game's own map.
/// The game was told to go to a map of ours at the next free roam. (It forgets
/// that by itself, back in the garage.)
static OWN_MAP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What driving alone on the user's own map `name` needs: its folder, the full
/// name of the start place, the table of places for the game, are its lists of
/// maps ready for it.
fn own_map(name: &str, place: &str) -> Result<(String, String, Vec<u8>, bool), String> {
    if !startpatch::has(startpatch::Mod::Live) {
        return Err(OWN_MAP_NEEDS.into());
    }
    let id = crate::trackimport::track_map(false).get(name).and_then(|v| v.as_str()).unwrap_or("").to_string();
    if id.is_empty() {
        return Err(format!("the map '{name}' is not installed any more. Pick another one"));
    }
    let (place, table) = crate::freeroam::start_place(name, place)?;
    let ready = crate::converttrack::roam_ready(&id)?;
    Ok((id, place, table, ready))
}
pub const OWN_MAP_NEEDS: &str = "Driving alone on your own maps needs \"Add new cars and tracks while the game runs\". Turn it on in Settings, with the game closed.";

fn run_roam(pick: &Map<String, Value>) -> Result<(), Cancelled> {
    use std::sync::atomic::Ordering::SeqCst;
    let map = s_or(get(pick, "fr_map"));
    let own = match map.as_str() {
        "" => None,
        m => match own_map(m, &s_or(get(pick, "fr_place"))) {
            Ok(o) => Some(o),
            Err(e) => { set(json!({"phase": "failed", "fault": e})); return Ok(()) }
        },
    };
    stop_leftover_server();
    let kept = match &own {
        // (a map installed by an earlier ACECM: once, with the game closed)
        Some((id, _, _, false)) => {
            if game_running() {
                close_running_game()?;
            }
            if let Err(e) = crate::converttrack::roam_rows_now(id) {
                set(json!({"phase": "failed", "fault": format!("the map could not be put into the game's list of maps: {e}")}));
                return Ok(());
            }
            false
        }
        _ => keep_or_close(Some(&s_or(get(pick, "car"))))?,
    };
    std::thread::spawn(|| { ensure_backend(); });
    if !kept {
        set(json!({"phase": "launching_game", "hint": "launching free roam", "fault": ""}));
    }
    job_put("t_launch", json!(now_f()));
    if let Err(f) = if kept { Ok(()) } else { launch_game() } {
        set(json!({"phase": "failed", "fault": f}));
        return Ok(());
    }
    set(json!({"phase": "waiting_for_menu", "hint": if early() { "waiting for the game" } else { "waiting for the menu" }}));
    let fail = |e: String| {
        open_menu_if_waiting(&e);
        set(json!({"phase": "failed", "fault": e}));
    };
    match wait_ready(Instant::now() + Duration::from_secs(180), false)?.as_str() {
        "gone" => { fail("the game closed before the start".into()); return Ok(()) }
        "live" => { set(json!({"phase": "launched", "hint": "already in a session"})); return Ok(()) }
        "ready" | "loading" => {}
        _ => { fail(menu_not_ready_error("Start")); return Ok(()) }
    }
    if let Err(e) = choose_car(&s_or(get(pick, "car")))? {
        fail(e);
        return Ok(());
    }
    let one_of = |k: &str, all: &[&str], d: &str| { let v = s_or(get(pick, k)); if all.contains(&v.as_str()) { v } else { d.to_string() } };
    let weather = { let w = s_or(get(pick, "weather")).to_uppercase(); if w.is_empty() { "CLEAR".into() } else { w } };
    set(json!({"phase": "starting_session", "hint": "starting free roam"}));
    match &own {
        Some((_, _, table, _)) => {
            OWN_MAP.store(true, SeqCst);
            if let Err(e) = crate::livetracks::roam(&map, table) { fail(e); return Ok(()) }
        }
        None if OWN_MAP.swap(false, SeqCst) => {
            if let Err(e) = crate::livetracks::roam("", &[]) { logs::warn(format!("drive: free roam back to Eifel: {e}")); }
        }
        None => {}
    }
    // (a map without roads has no traffic)
    let roads = own.is_none() || crate::freeroam::has_traffic(&map);
    let want = json!({
        "own": own.is_some(), "place": own.as_ref().map_or_else(|| s_or(get(pick, "fr_place")), |o| o.1.clone()),
        "hour": pint(pick, "tod_hour", 0, 23, 13), "minute": pint(pick, "tod_minute", 0, 59, 0),
        "time_mult": time_mult(pick), "weather": weather,
        "traffic": if roads { one_of("fr_traffic", &["Off", "Low", "Medium", "High"], "Medium") } else { "Off".into() },
        "traffic_mode": one_of("fr_traffic_mode", &["Standard", "Realistic"], "Standard"),
        "experience": one_of("fr_experience", &["Easy", "Realistic"], "Realistic"),
        "collisions": pick.get("fr_collisions").map_or(true, |v| truthy(Some(v))),
    });
    // (asked again only by a page that is not there yet, not after an error:
    // the start may have closed the page. Never two starts)
    let said = when_ready(|| Ok(gameui::open_world(&want).unwrap_or_else(|e| json!({"value": format!("fail:{e}")}))))?.map(|r| val_str(&r)).unwrap_or_default();
    logs::info(format!("drive free roam{}: {said}", if map.is_empty() { String::new() } else { format!(" on {map}") }));
    if !said.starts_with("started") {
        if own.is_some() {
            let _ = crate::livetracks::roam("", &[]);
        }
        fail(format!("free roam did not start: {}", said.trim_start_matches("fail:")));
        return Ok(());
    }
    boot_took("session started");
    gameui::focus_game();
    set(json!({"phase": "launched", "hint": "loading the map"}));
    Ok(())
}

/// Home screen, set an allowed car, then Connect once on the list.
fn enter_and_join(pick: &Map<String, Value>, sv: &Value, joined: Option<&dyn Fn() -> bool>) -> Result<Value, Cancelled> {
    // ⚠ the first boot after a game update took 98 s to reach the menu
    let deadline = Instant::now() + Duration::from_secs(180);
    set(json!({"phase": "waiting_for_menu", "hint": if early() { "waiting for the game" } else { "waiting for the menu" }}));
    let state = wait_ready(deadline, true)?;
    match state.as_str() {
        "gone" => return Ok(json!({"ok": false, "error": "the game closed before join"})),
        "live" => return Ok(json!({"ok": true, "started": "already"})),
        "ready" | "loading" => {}
        _ => return Ok(json!({"ok": false, "error": menu_not_ready_error("join")})),
    }
    let car = s_or(get(pick, "car"));
    let model = car_model(&car);
    if let Err(e) = choose_car(&car)? {
        return Ok(json!({"ok": false, "error": e}));
    }
    let host = s_or(sv.get("server_ip")).trim().to_string();
    let tcp = int0(sv.get("server_tcp_port"));
    // the proxy trims the game's list; pin the server we are joining
    let _ = std::fs::write(paths::data().join("join_pin.json"), json!({"ip": host, "tcp": tcp, "at": now_f()}).to_string());
    let pw = s_or(get(pick, "password"));
    let sid = { let s = s_or(sv.get("server_id")); if s.is_empty() { s_or(get(pick, "server_id")) } else { s } };
    if host.is_empty() || tcp == 0 {
        return Ok(json!({"ok": false, "error": "that server has no address"}));
    }
    if state == "loading" || kept() {
        let udp = match int0(sv.get("server_udp_port")) { 0 => tcp, u => u };
        let who = if model.is_empty() { gameui::current_car().0 } else { model.clone() };
        match join_from_loading(&host, tcp as u32, udp as u32, &pw, &who)? {
            Ok(()) => return await_connected(json!({"ok": true, "value": "direct"}), joined),
            Err(Some(e)) => {
                job_put("answered", json!(true));
                open_menu_if_waiting(&e);
                return Ok(json!({"ok": false, "error": e}));
            }
            Err(None) => {
                // no clear answer: the usual way, over the menu's list
                open_menu_if_waiting("no answer to the direct join");
                let r = wait_ready(Instant::now() + Duration::from_secs(60), false)?;
                if r != "ready" {
                    return Ok(json!({"ok": false, "error": menu_not_ready_error("join")}));
                }
            }
        }
    }
    ensure_backend();
    let sname = { let n = s_or(sv.get("server_name")); if n.is_empty() { host.clone() } else { n } };
    set(json!({"phase": "joining", "hint": format!("opening Multiplayer for {sname}")}));
    gameui::focus_game();
    // ⚠ never deep-link (multiplayer/serverlist/<ip>:<port>). Since the
    // Dec 2026 build the page looks the target up in its FILTERED list, so
    // a free roam server (hidden from the normal list) pops "Could not find
    // the server copied to the clipboard" over the menu. JOIN_PUBLIC finds
    // and selects the row in the full ServerList itself.
    let deep = false;
    match gameui::enter_multiplayer(&host, tcp as u32, &pw, deep) {
        Ok(went) => logs::info(format!("drive ui multiplayer: {} (deep={})", py_repr(&went), if deep { "True" } else { "False" })),
        Err(e) => logs::warn(format!("drive multiplayer goto lost: {e}")),
    }
    // ⚠ ask again until the page is actually open: a busy UI drops gotos
    let mut on = wait_page("mp", 20.0)?;
    if gameui::boot_page(&on) != "mp" && !gameui::session_loading(&on) {
        let retry_until = Instant::now() + Duration::from_secs(40);
        let mut opened = false;
        while Instant::now() < retry_until {
            if !game_running() {
                return Ok(json!({"ok": false, "error": "the game closed before joining"}));
            }
            if gameui::server_list_page() {
                opened = true;
                break;
            }
            set(json!({"phase": "joining", "hint": "waiting for Multiplayer to open"}));
            match gameui::enter_multiplayer(&host, tcp as u32, &pw, deep) {
                Ok(r) => logs::info(format!("drive ui multiplayer retry: {}", py_repr(&r))),
                Err(e) => logs::warn(format!("drive multiplayer retry lost: {e}")),
            }
            sleep(2.0)?;
        }
        if !opened {
            on = wait_page("mp", 5.0)?;
            if gameui::boot_page(&on) != "mp" && !gameui::session_loading(&on) {
                return Ok(json!({"ok": false, "error": format!("Multiplayer never opened - the game stopped responding to ACECM (last {})", if on.is_empty() { "-" } else { &on })}));
            }
        }
    }
    // let the page fetch the list once; overlapping ServerList replies while
    // connecting crash the physics thread
    sleep(2.5)?;
    let mut picked = Value::Null;
    let mut sent = false;
    let mut first_ineligible: Option<Instant> = None;
    let mut first_missing: Option<Instant> = None;
    let until = Instant::now() + Duration::from_secs(50);
    while Instant::now() < until {
        if !game_running() {
            return Ok(json!({"ok": false, "error": "the game closed before join"}));
        }
        match gameui::join_public(&host, tcp as u32, &pw, &sid) {
            Ok(p) => picked = p,
            Err(e) => {
                logs::warn(format!("drive join_public lost: {e}"));
                sleep(0.8)?;
                continue;
            }
        }
        logs::info(format!("drive ui pick: {}", py_repr(&picked)));
        let val = val_str(&picked);
        if val.starts_with("connect:") || val == "already-sent" {
            sent = true;
            break;
        }
        if val.starts_with("not-in-list:") {
            // ⚠ the game's page can leave the server out (its own filters,
            // or a list trimmed before the pin matched): after a few seconds
            // join it directly - the proxy pushes go_to_server from the
            // full list, no row needed
            let t0 = *first_missing.get_or_insert_with(Instant::now);
            if t0.elapsed() >= Duration::from_secs(6) && !sid.is_empty() {
                let r = crate::backend::join(&json!(sid), "bare", json!(tcp), Value::Null, &pw);
                logs::info(format!("drive join: not on the game's page ({val}) - direct join: {}", py_repr(&r)));
                if r.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                    picked = json!({"ok": true, "value": "direct"});
                    sent = true;
                    break;
                }
            }
            set(json!({"phase": "joining", "hint": "list is up — that server is not on this page yet"}));
        } else if matches!(val.as_str(), "waiting-list" | "loading" | "no-page") {
            set(json!({"phase": "joining", "hint": "waiting for the in-game server list"}));
        } else if val == "checking-car" {
            set(json!({"phase": "joining", "hint": "checking your car against the server"}));
        } else if val == "no-car" {
            set(json!({"phase": "joining", "hint": "waiting for the current car"}));
        } else if let Some(rest) = val.strip_prefix("car-not-eligible:") {
            // ⚠ partly timing: #btnJoin stays disabled until the server's
            // details arrive. Give it 10 s, then believe it.
            let t0 = *first_ineligible.get_or_insert_with(Instant::now);
            if t0.elapsed() < Duration::from_secs(10) {
                set(json!({"phase": "joining", "hint": "waiting for the server's car list"}));
                sleep(1.0)?;
                continue;
            }
            // "<car>[:<reason>]" - the reason is the game's own JoinErrorMessage
            let (car, why) = rest.split_once(':').unwrap_or((rest, ""));
            let car = if car.is_empty() { "your current car" } else { car };
            if !why.is_empty() {
                logs::info(format!("drive join: game refused {car}: {why}"));
            }
            gameui::focus_game();
            return Ok(json!({"ok": false, "error": format!("this server does not allow {car} - pick a car it permits and try again")}));
        } else if val.starts_with("select-mismatch:") {
            set(json!({"phase": "joining", "hint": "the list selected a different server — retrying"}));
            logs::info(format!("drive join: {val}"));
        }
        sleep(1.0)?;
    }
    if !sent {
        gameui::focus_game();
        let v = picked.get("value").map(|v| if v.is_string() { v.as_str().unwrap().to_string() } else if v.is_null() { "None".into() } else { v.to_string() }).unwrap_or_else(|| "None".into());
        return Ok(json!({"ok": false, "error": format!("the in-game list never selected that server ({v})")}));
    }
    await_connected(picked, joined)
}

/// What the game says to a refused join (its JoinErrorMessage), for people;
/// None: nothing definite, another way may work.
fn join_refusal(answer: &str, car: &str) -> Option<String> {
    let car = if car.is_empty() { "your current car" } else { car };
    Some(match answer.strip_prefix("JoinErrorMessage_")? {
        "WRONG_CAR" | "WRONG_CAR_CATEGORY" | "WRONG_CAR_PERFORMANCE_INDICATOR" =>
            format!("this server does not allow {car} - pick a car it permits and try again"),
        "SERVER_FULL" => "this server is full".into(),
        "WRONG_PASSWORD" => "the password for this server is wrong or missing".into(),
        "CLIENT_OUTDATED" => "this server runs a newer version of the game than yours".into(),
        "SERVER_OUTDATED" => "this server runs an older version of the game than yours".into(),
        "REQUIREMENTS_NOT_MET" => "you do not meet this server's requirements".into(),
        "CONTENT_UNAVAILABLE" => "this server uses a car or track that you do not have".into(),
        _ => return None,
    })
}

/// Join by address from the loading page. Err(Some): refused, and why.
#[allow(clippy::type_complexity)]
fn join_from_loading(host: &str, tcp: u32, udp: u32, pw: &str, car: &str) -> Result<Result<(), Option<String>>, Cancelled> {
    set(json!({"phase": "joining", "hint": "joining the server"}));
    let until = Instant::now() + Duration::from_secs(30);
    let mut lost = String::new();
    while Instant::now() < until && game_running() {
        match gameui::join_direct(host, tcp, udp, pw) {
            Ok(a) if a.is_empty() => {}
            Ok(a) => {
                logs::info(format!("drive direct join {host}:{tcp}: {a}"));
                return Ok(if a == "JoinErrorMessage_OK" { Ok(()) } else { Err(join_refusal(&a, car)) });
            }
            Err(e) if e != lost => {
                logs::warn(format!("drive direct join lost: {e}"));
                lost = e;
            }
            Err(_) => {}
        }
        sleep(0.3)?;
    }
    Ok(Err(None))
}

/// Connected to a real server? (The garage behind the menu is one to the game
/// too, "server :0", in every log.)
fn log_says_connected(log: &str) -> bool {
    log.lines().filter_map(|l| l.split_once("Established connection to server ")).any(|(_, to)| !to.starts_with(":0"))
}

const NOT_LET_IN: &str = "this server does not let you in: you are banned there, or it only takes the drivers on its list";

/// Why the server turned us away, from the game's log.
fn log_says_refused(log: &str) -> Option<String> {
    let l = log.lines().rev().find(|l| l.contains("Couldn't connect to server "))?;
    let why = l.rsplit_once("(reason: ")?.1.trim_end().trim_end_matches(')');
    let w = why.to_lowercase();
    Some(if w.contains("user not allowed") || w.contains("blacklist") {
        // (drivers.rs: a join by address sends no Steam ID)
        format!("{NOT_LET_IN}. ACECM joins by address, which tells the server no Steam ID - try the server list in the game")
    } else if w.contains("car") {
        "the server has another version of this car, or does not have it - both sides need the same file".into()
    } else if w.contains("track") || w.contains("content") {
        "the server has another version of its track or cars than you - both sides need the same files".into()
    } else if w.contains("password") {
        "the password for this server is wrong or missing".into()
    } else if w.contains("full") {
        "this server is full".into()
    } else if w.contains("timeout") || w.contains("timed out") || w.contains("not respond") {
        "the server did not answer - it may be offline or restarting".into()
    } else {
        format!("the server refused: {why}")
    })
}

/// The join was sent: wait until the game (or our own server) says it is in.
fn await_connected(picked: Value, joined: Option<&dyn Fn() -> bool>) -> Result<Value, Cancelled> {
    set(json!({"phase": "joining", "hint": "Connect sent — waiting for the session"}));
    gameui::focus_game();
    // no more inspector traffic: a second Connect while physics loads
    // access-violates the physics thread. For our own server `joined` asks
    // the server itself (its client count) - a real answer.
    let direct = early() || kept();
    let until = Instant::now() + Duration::from_secs(if joined.is_some() { 90 } else if direct { 30 } else { 40 });
    let mut before = String::new();
    while Instant::now() < until {
        if !game_running() {
            return Ok(json!({"ok": false, "error": "the game closed while joining (likely a crash — try Join again)"}));
        }
        if let Some(j) = joined {
            if j() {
                return Ok(json!({"ok": true, "join": picked, "connected": true}));
            }
        }
        let txt = this_boot_log();
        if log_says_connected(&txt) || txt.contains("Game Started!") {
            return Ok(json!({"ok": true, "join": picked, "connected": true}));
        }
        if let Some(why) = log_says_refused(&txt) {
            job_put("answered", json!(true));
            if direct {
                open_menu_if_waiting(&why);
            }
            // (from the game's own list the server was told who it is)
            let why = if !direct && why.starts_with(NOT_LET_IN) { NOT_LET_IN.to_string() } else { why };
            return Ok(json!({"ok": false, "error": why}));
        }
        // nothing new in the log: either nobody answers, or the answer waits in it
        if txt == before {
            gameui::flush_log();
        }
        before = txt;
        sleep(0.8)?;
    }
    // ⚠ the game answers a direct join with OK before it has tried, and says
    // nothing when nobody is there
    if direct {
        job_put("answered", json!(true));
        open_menu_if_waiting("the server did not answer");
        return Ok(json!({"ok": false, "error": "the server did not answer - it may be offline or restarting"}));
    }
    Ok(json!({"ok": true, "join": picked,
              "note": "Join was pressed once — if you are still on the list, the server refused (full, wrong car, password)"}))
}

fn run_server(pick: &Map<String, Value>) -> Result<(), Cancelled> {
    let Some(sv) = find_public(pick) else {
        set(json!({"phase": "failed", "fault": "that public server is not in the captured list — open Multiplayer in-game once to refresh it"}));
        return Ok(());
    };
    if !car_allowed(&sv, &s_or(get(pick, "car"))) {
        set(json!({"phase": "failed", "fault": "that car is not on this server's allowed list"}));
        return Ok(());
    }
    let here = game_running() && in_session();
    set(json!({"hint": "asking the server"}));
    if !answers(&sv) {
        job_put("answered", json!(true));
        set(json!({"phase": "failed", "fault": format!("the server does not answer - it may be offline or restarting{}", if here { ". You are still in your session" } else { "" })}));
        return Ok(());
    }
    ensure_backend();
    keep_or_close(Some(&s_or(get(pick, "car"))))?;
    if let Err(f) = launch_for_join() {
        set(json!({"phase": "failed", "fault": f}));
        return Ok(());
    }
    let poked = enter_and_join(pick, &sv, None)?;
    job_put("join", pick_keys(&poked, &["ok", "error", "note", "connected"]));
    if !truthy(poked.get("ok")) {
        set(json!({"phase": "failed", "fault": err_of(&poked, "could not join the server")}));
        return Ok(());
    }
    let n = s_or(poked.get("note"));
    set(json!({"phase": "launched", "hint": if n.is_empty() { "joining the server — pit menu next".to_string() } else { n }}));
    Ok(())
}

/// All of a pick that makes its session, for directstart.rs. None: nothing to
/// go by (a track that is not in the list, weather by chance).
fn direct_want(pick: &Map<String, Value>) -> Option<directstart::Want> {
    let mode = mode_name(pick);
    let ev = session_for_mode(&event(pick)?, &mode);
    let (track, car) = (s_or(ev.get("track")), s_or(get(pick, "car")));
    let (short, weather) = (mode_short(pick), s_or(get(pick, "weather")).to_uppercase());
    if track.is_empty() || car.is_empty() || weather.contains("RANDOM") {
        return None;
    }
    if own_grid(pick).is_some() && truthy(pick.get("grid_shuffle")) {
        return None; // another order every time
    }
    let grid = AI_MODES.contains(&short.as_str());
    let name = { let n = s_or(ev.get("name")); if n.is_empty() { s_or(ev.get("event_name")) } else { n } };
    let mut s = vec![short.clone(), track.clone(), s_or(ev.get("layout")), name, weather, s_or(get(pick, "grip")).to_uppercase(),
        int0(get(pick, "tod_hour")).to_string(), int0(get(pick, "tod_minute")).to_string(), time_mult(pick).to_string()];
    let race = format!("{}{}", race_type(pick), race_duration(pick));
    match short.as_str() {
        "RACE_WEEKEND" => s.push(format!("{} {} {} {race}", pint(pick, "practice_min", 1, 240, 10), pint(pick, "quali_min", 1, 120, 15), pint(pick, "warmup_min", 0, 60, 10))),
        "INSTANT_RACE" => s.push(format!("{race} {}", pint(pick, "starting_position", 0, 40, 0))),
        _ => s.push(pint(pick, "duration_min", 1, 600, 90).to_string()),
    }
    if grid {
        let single = grid_mode(pick) == "same";
        s.push(format!("{} {} {} {single} {}", pint(pick, "num_opponents", 1, MAX_OPPONENTS, 10), pint(pick, "skill_min", SKILL_MIN, SKILL_MAX, 80), pint(pick, "skill_max", SKILL_MIN, SKILL_MAX, 95), aggro(pick)));
        if let Some(places) = own_grid(pick) {
            s.push(places.join(","));
        }
    }
    Some(directstart::Want { session: s.join("|"), car, grid, track })
}

/// The car of a direct start the game does not know as its current one yet.
static UNTOLD: Mutex<Option<(String, Instant)>> = Mutex::new(None);

/// The game sets its current car in its garage, which a direct start does not
/// see. ⚠ Without one the menu after the session asks for a car file with no
/// name, and the game closes with an error. ⚠ Told while the track loads, it
/// crashed; on the track it would take the car away and put it in its box. So:
/// in the pits, once all is loaded. (The box, the number and the place on the
/// grid stay.) True: nothing (more) to tell.
fn tell_car() -> bool {
    let mut u = UNTOLD.lock().unwrap();
    let Some((car, since)) = u.as_ref() else { return true };
    if since.elapsed() < Duration::from_millis(2500) || !gameui::in_pits(None) {
        return false;
    }
    match gameui::select_car(&car_model(car), car) {
        Ok(v) if val_str(&v).starts_with("set:") => {
            logs::info(format!("drive: the game knows its car now ({car})"));
            *u = None;
            true
        }
        r => {
            logs::warn(format!("drive: the car was not taken: {}", r.as_ref().map_or_else(|e| e.clone(), val_str)));
            false
        }
    }
}

/// From now on, once it is there. (Nothing is asked for: the job is done.)
fn tell_car_in_the_pits(car: String) {
    std::thread::spawn(move || {
        let t = Instant::now();
        while game_running() && !gameui::in_pits(None) && t.elapsed() < Duration::from_secs(240) {
            std::thread::sleep(Duration::from_millis(500));
        }
        *UNTOLD.lock().unwrap() = Some((car, Instant::now()));
        while game_running() && !tell_car() {
            std::thread::sleep(Duration::from_millis(700));
        }
    });
}

/// The game was started into a session: "live" when it is there, "menu" when
/// the option did not reach it, "gone" or "stuck".
fn await_direct() -> Result<&'static str, Cancelled> {
    set(json!({"phase": "starting_session", "hint": "straight onto the track"}));
    let (t, mut saw) = (Instant::now(), false);
    while t.elapsed() < Duration::from_secs(300) {
        let boot = gameui::boot_state();
        let live = gameui::in_pits(Some(&boot)) || gameui::boot_page(&boot).contains("ingame") || session_live();
        if live {
            return Ok("live");
        }
        if gameui::home_ready(&boot) && boot.contains("|car|") {
            return Ok("menu");
        }
        if game_running() {
            saw = true;
        } else if saw {
            return Ok("gone");
        }
        sleep(0.3)?;
    }
    Ok("stuck")
}

fn run_sp(pick: &Map<String, Value>) -> Result<(), Cancelled> {
    // (before a running game is touched)
    let no = match event(pick) {
        None => Some(no_such_track(pick)),
        Some(ev) => check_session(&ev, &mode_name(pick)).err(),
    };
    if let Some(e) = no {
        set(json!({"phase": "failed", "fault": e}));
        return Ok(());
    }
    stop_leftover_server();
    let kept = keep_or_close(None)?;
    set(json!({"phase": "writing", "hint": "writing the single-player session", "fault": "", "join": null, "wrote": null, "grid": null}));
    let wrote = if kept {
        // the saves are for the next start: the page is told instead
        let mode = mode_name(pick);
        match event(pick).map(|ev| check_session(&ev, &mode).map(|_| session_for_mode(&ev, &mode))) {
            None => json!({"ok": false, "error": no_such_track(pick)}),
            Some(Err(e)) => json!({"ok": false, "error": e}),
            Some(Ok(ev)) => json!({"ok": true, "mode": mode, "track": ev["track"], "layout": ev["layout"], "car_model": car_model(&s_or(get(pick, "car")))}),
        }
    } else {
        write_gamemode(pick)
    };
    let mut w = Map::new();
    for k in ["ok", "mode", "track", "layout", "car_model", "error"] {
        w.insert(k.into(), wrote.get(k).cloned().unwrap_or(Value::Null));
    }
    job_put("wrote", Value::Object(w));
    if !truthy(wrote.get("ok")) {
        set(json!({"phase": "failed", "fault": err_of(&wrote, "could not write save")}));
        return Ok(());
    }
    let mode = s_of(wrote.get("mode"));
    std::thread::spawn(|| { ensure_backend(); });
    if !kept {
        set(json!({"phase": "launching_game", "hint": format!("launching {mode} at {}", s_of(wrote.get("track")))}));
    }
    job_put("t_launch", json!(now_f()));
    let want = direct_want(pick);
    let direct = want.as_ref().filter(|_| !kept && launch::goes_direct()).and_then(directstart::ready);
    let started = std::time::SystemTime::now();
    if let Err(f) = if kept { Ok(()) } else { launch_game_with(direct.as_ref().map(|d| d.0.as_str())) } {
        set(json!({"phase": "failed", "fault": f}));
        return Ok(());
    }
    if let Some((_, from)) = &direct {
        let end = await_direct()?;
        logs::info(format!("drive: straight onto the track: {end}"));
        match end {
            "live" => {
                boot_took("on the track");
                tell_car_in_the_pits(s_or(get(pick, "car")));
                gameui::focus_game();
                set(json!({"phase": "launched", "hint": "in the pit menu — change setup, then Drive in-game"}));
                return Ok(());
            }
            "menu" => {}
            _ => {
                // (the next Drive goes through the garage again)
                directstart::forget(from);
                let why = if end == "gone" { "the game closed while it was loading the track" } else { "the game did not get onto the track" };
                set(json!({"phase": "failed", "fault": format!("{why}. Press Drive again: it then starts the longer way")}));
                return Ok(());
            }
        }
    }
    let poked = enter_and_start(pick)?;
    if !truthy(poked.get("ok")) {
        open_menu_if_waiting(&err_of(&poked, "Start failed"));
        if !truthy(poked.get("no_start")) && ui_failed(&poked, "single player") {
            return Ok(());
        }
        set(json!({"phase": "failed", "fault": err_of(&poked, "could not press Start in the UI")}));
        return Ok(());
    }
    if let Some(w) = want.filter(|_| poked.get("started") != Some(&json!("already"))) {
        directstart::remember(w, started);
    }
    let car = s_or(get(pick, "car"));
    if kept && started_with().is_some_and(|was| was != car) {
        tell_car_in_the_pits(car);
    }
    set(json!({"phase": "launched", "hint": "in the pit menu — change setup, then Drive in-game"}));
    Ok(())
}

fn run(pick: Map<String, Value>) {
    run_job(pick.clone());
    // the running game would not do it, for a reason of its own: a new start
    if kept() && phase() == "failed" && job_get("answered") != json!(true) {
        logs::info(format!("drive: once more, with a new start of the game ({})", s_or(Some(&job_get("fault")))));
        with_job(|j| { j.remove("kept"); });
        job_put("cold", json!(true));
        run_job(pick);
    }
    if phase() != "launched" {
        open_menu_if_waiting(&phase());
    }
}

fn run_job(pick: Map<String, Value>) {
    *JOB_THREAD.lock().unwrap() = Some(std::thread::current().id());
    let via = s_or(get(&pick, "via"));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match via.as_str() {
        "server" => run_server(&pick),
        "local" => run_local(&pick),
        "roam" => run_roam(&pick),
        _ => run_sp(&pick),
    }));
    match r {
        Ok(Ok(())) => {}
        Ok(Err(Cancelled)) => set(json!({"phase": "cancelled", "hint": "stopped", "fault": ""})),
        Err(p) => {
            let msg = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "panic".into());
            logs::warn(format!("drive: {msg}"));
            set(json!({"phase": "failed", "fault": format!("RuntimeError: {msg}")}));
        }
    }
}

// --------------------------------------------------------- the game log --
/// Newest log for THIS Drive. Steam may write a tiny stub then a real one.
fn this_boot_log() -> String {
    let since = int0(Some(&job_get("started")));
    let k = job_get("kept");
    if let Some(p) = k.get("log").and_then(|v| v.as_str()) {
        // the running game's log, from where this Drive took it over
        let Ok(b) = std::fs::read(p) else { return String::new() };
        let at = (k["at"].as_u64().unwrap_or(0) as usize).max(b.len().saturating_sub(250_000)).min(b.len());
        return String::from_utf8_lossy(&b[at..]).into_owned();
    }
    let folder = Path::new(&gamesettings::settings_dir()).join("Logs");
    let Ok(rd) = std::fs::read_dir(&folder) else { return String::new() };
    let mut cands: Vec<(u64, PathBuf)> = Vec::new();
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        if !(n.starts_with("log-") && n.ends_with(".txt")) {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        let mt = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        if since != 0 && mt < (since - 5) as f64 {
            continue;
        }
        cands.push((md.len(), e.path()));
    }
    cands.sort_by(|a, b| b.cmp(a));
    for (size, path) in cands.into_iter().take(4) {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let start = if size > 250_000 { (size - 250_000) as usize } else { 0 };
        let txt = String::from_utf8_lossy(&bytes[start.min(bytes.len())..]).into_owned();
        // ⚠ whatever its size: Drive closes a running game after `started`, so
        // that game's log is recent too, and was taken for this one's
        if since != 0 {
            let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4000)]);
            if let Some(t0) = first_log_stamp(&head) {
                if t0 + 3 < since {
                    continue;
                }
            }
        }
        return txt;
    }
    String::new()
}

/// `[YYYY-MM-DD HH:MM:SS` as local epoch seconds
fn first_log_stamp(txt: &str) -> Option<i64> {
    let mut i = 0;
    while let Some(off) = txt[i..].find('[') {
        let s = i + off + 1;
        if let Some(cand) = txt.get(s..s + 19) {
            if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(cand, "%Y-%m-%d %H:%M:%S") {
                use chrono::TimeZone;
                return chrono::Local.from_local_datetime(&dt).earliest().map(|d| d.timestamp());
            }
        }
        i = s;
    }
    None
}

fn session_live() -> bool {
    this_boot_log().contains("Game Started!")
}

fn menu_not_ready_error(action: &str) -> String {
    if !gameui::listening() {
        let port = std::env::var("INSPECTOR_PORT").unwrap_or_else(|_| "9444".into());
        return format!("the game launched but its menu inspector never came up on :{port}. Drive cannot press {action} without it. Close EVO, then Drive again — ACECM will enable the inspector. If that write is refused, run ACECM as administrator once");
    }
    format!("the menu never became ready — open the game and press {action} once")
}

/// Last live gate: menu.html + CurrentCar (or already on SP / pits).
/// "loading": started without the menu, and the loading page is as far as it
/// goes by itself. `lobby`: only once the game is connected to the lobby too
/// (⚠ a join sent before that, or before there is a car, crashed the game).
fn wait_ready(deadline: Instant, lobby: bool) -> Result<String, Cancelled> {
    let mut on_loading: Option<Instant> = None;
    let mut saw_game = false;
    let mut last_beat: Option<Instant> = None;
    let mut last_boot = String::new();
    let mut last_home: Option<Instant> = None;
    while Instant::now() < deadline {
        let running = game_running();
        if running {
            saw_game = true;
        } else if saw_game {
            logs::info("drive: game closed while waiting for the menu");
            return Ok("gone".into());
        }
        if session_live() {
            return Ok("live".into());
        }
        let boot = gameui::boot_state();
        if !boot.is_empty() && boot != last_boot {
            logs::info(format!("drive boot {boot}"));
            last_boot = boot.clone();
        }
        if gameui::session_loading(&boot) || gameui::in_pits(Some(&boot)) {
            return Ok("live".into());
        }
        if gameui::home_ready(&boot) {
            return Ok("ready".into());
        }
        // (the garage scene is loaded once the game has asked for the page
        // the mod puts in the menu's place)
        if early() && gameui::loading_ready(&boot) {
            let t = on_loading.get_or_insert_with(Instant::now).elapsed();
            if t >= Duration::from_millis(500)
                && garage_loaded()
                && (!lobby || truthy(backend::join_state().get("client_connected"))) {
                return Ok("loading".into());
            }
            if t >= Duration::from_secs(25) {
                open_menu_if_waiting("the game or the lobby is not ready");
            }
        }
        // ⚠ parked on Multiplayer: home never comes back on its own
        let page = gameui::boot_page(&boot);
        if !page.is_empty() && !["home", "sp", "intro", "menu-nocar"].contains(&page.as_str())
            && boot.contains("|car|") && last_home.map(|t| t.elapsed() >= Duration::from_secs(4)).unwrap_or(true) {
            logs::info(format!("drive: on {page:?}, sending the menu home: {}", py_repr(&gameui::go_home())));
            last_home = Some(Instant::now());
        }
        if last_beat.map(|t| t.elapsed() >= Duration::from_secs(5)).unwrap_or(true) {
            logs::info(format!("drive waiting for home (game={} inspector={} boot={})",
                if running { "True" } else { "False" }, if gameui::listening() { "True" } else { "False" },
                if boot.is_empty() { "-" } else { &boot }));
            last_beat = Some(Instant::now());
        }
        sleep(0.3)?;
    }
    Ok(String::new())
}

/// A failed UI step is not a failed launch, as long as the game is up: the
/// session is already decided, so say what could not be pressed and hand
/// over.
fn ui_failed(poked: &Value, where_: &str) -> bool {
    if game_running() && !kept() {
        let why = err_of(poked, "the menu did not respond");
        set(json!({"phase": "launched",
            "hint": format!("the game is up and your session is set — press Start in the menu to go (ACECM could not: {why})"),
            "fault": ""}));
        logs::info(format!("drive: handing over to the player at {where_}: {why}"));
        return true;
    }
    false
}

fn boot_took(what: &str) {
    let t0 = job_get("t_launch").as_f64().unwrap_or(0.0);
    if t0 == 0.0 {
        return;
    }
    let took = now_f() - t0;
    let flags = if early() { "no menu" } else { "menu" };
    logs::info(format!("drive TIMING: {what} after {took:.1}s ({flags})"));
    with_job(|j| {
        if !j.get("timing").map(|t| t.is_object()).unwrap_or(false) {
            j.insert("timing".into(), json!({}));
        }
        j["timing"][what] = json!((took * 10.0).round_ties_even() / 10.0);
    });
}

/// Tell the game who starts where. ⚠ An answer of the page that says no is not
/// passed over: the race would start with other cars than the ones chosen.
fn place_grid(pick: &Map<String, Value>, want: GridWant) -> Result<Result<(), String>, Cancelled> {
    let (mut places, mut similar) = (vec![], 0);
    match want {
        GridWant::Cars(p) if p.is_empty() => return Ok(Err("your grid has no cars".into())),
        GridWant::Cars(p) => places = p,
        GridWant::Similar(n) => similar = n,
    }
    if grid_mode(pick) == "custom" && truthy(pick.get("grid_shuffle")) {
        use rand::seq::SliceRandom;
        places.shuffle(&mut rand::thread_rng());
    }
    let want = json!({"places": places, "similar": similar, "avoid": crate::viewer::no_opponents(), "min_strength": pint(pick, "skill_min", SKILL_MIN, SKILL_MAX, 80),
        "max_strength": pint(pick, "skill_max", SKILL_MIN, SKILL_MAX, 95), "aggressiveness": aggro(pick)});
    let got = match when_ready(|| gameui::set_grid(&want))? {
        Ok(v) => serde_json::from_str::<Value>(&val_str(&v)).unwrap_or_else(|_| json!({"error": val_str(&v)})),
        Err(e) => json!({"error": e}),
    };
    logs::info(format!("drive grid: {got}"));
    if !truthy(got.get("ok")) {
        // (what the system says of a dead connection helps no one)
        let why = err_of(&got, "no answer");
        let why = if why.contains("os error") { "no answer".to_string() } else { why };
        return Ok(Err(format!("the game did not take your grid: {why}. ⚠ Do not press Start in the game, it would close: press Drive again")));
    }
    job_put("grid", got);
    Ok(Ok(()))
}

/// Set car / conditions once, open SP once, press Start once.
fn enter_and_start(pick: &Map<String, Value>) -> Result<Value, Cancelled> {
    let deadline = Instant::now() + Duration::from_secs(180);
    set(json!({"phase": "waiting_for_menu", "hint": if early() { "waiting for the game" } else { "waiting for the menu" }}));
    let state = wait_ready(deadline, false)?;
    match state.as_str() {
        "gone" => return Ok(json!({"ok": false, "error": "the game closed before Start"})),
        "live" => {
            logs::info("drive session already live for this boot");
            gameui::focus_game();
            return Ok(json!({"ok": true, "started": "already"}));
        }
        "ready" | "loading" => {}
        _ => return Ok(json!({"ok": false, "error": menu_not_ready_error("Start")})),
    }
    boot_took("menu ready");
    if !game_running() {
        return Ok(json!({"ok": false, "error": "the game closed before Start"}));
    }
    if session_live() {
        gameui::focus_game();
        return Ok(json!({"ok": true, "started": "already"}));
    }
    gameui::focus_game();
    if let Err(e) = choose_car(&s_or(get(pick, "car")))? {
        return Ok(json!({"ok": false, "error": e}));
    }
    set(json!({"phase": "setting_conditions", "hint": "setting weather, time and mode"}));
    // (a new start reads grip, time multiplier and a timed race from the save;
    // the running game has to be told)
    let mut told = pick.clone();
    told.insert("time_mult".into(), json!(time_mult(pick)));
    told.insert("race_seconds".into(), json!(if race_type(pick) == "TIME" { race_duration(pick) } else { 0 }));
    let told = Value::Object(told);
    match when_ready(|| gameui::apply_conditions(&told, "CLEAR", 13, 0))? {
        Ok(c) => logs::info(format!("drive conditions: {}", py_repr(&c))),
        Err(e) => return Ok(json!({"ok": false, "error": format!("could not set conditions: {e}")})),
    }
    // (the loading page starts a session as it is)
    let on = if state == "loading" {
        gameui::boot_state()
    } else {
        set(json!({"phase": "opening_sp", "hint": "opening Single Player"}));
        match gameui::enter_singleplayer() {
            Ok(w) => logs::info(format!("drive ui goto: {}", py_repr(&w))),
            Err(e) => return Ok(json!({"ok": false, "error": format!("could not open Single Player: {e}")})),
        }
        let on = wait_page("sp", 20.0)?;
        if gameui::boot_page(&on) != "sp" {
            return Ok(json!({"ok": false, "error": format!("Single Player never stayed open — the game kept returning to the home menu (last {})", if on.is_empty() { "-" } else { &on })}));
        }
        on
    };
    // ⚠ set the track HERE, like the car: the game takes no option for it
    if let Some(ev) = event(pick) {
        let mode = mode_name(pick);
        if let Err(e) = check_session(&ev, &mode) {
            return Ok(json!({"ok": false, "error": e}));
        }
        let ev = session_for_mode(&ev, &mode);
        let tname ={ let t = s_or(ev.get("track")); if t.is_empty() { "the track".into() } else { t } };
        set(json!({"phase": "selecting_track", "hint": format!("setting {tname}")}));
        let evn = { let n = s_or(ev.get("name")); if n.is_empty() { s_or(ev.get("event_name")) } else { n } };
        let (name, layout, len) = (s_or(ev.get("track")), s_or(ev.get("layout")), int0(ev.get("length_m")));
        // ⚠ asked while the page still opened on a busy PC, the request was
        // lost (its answer null) and nothing was selected: ask again
        let t = Instant::now();
        loop {
            match when_ready(|| gameui::select_track(&name, &layout, &evn, len))? {
                Ok(p) => logs::info(format!("drive set track: {}", py_repr(&p))),
                Err(e) => logs::warn(format!("drive set track failed: {e}")),
            }
            if !gameui::selected_track(10.0).is_empty() || t.elapsed() > Duration::from_secs(25) || !game_running() {
                break;
            }
            sleep(1.0)?;
        }
    }
    // ⚠ never press Start with nothing selected: no spawn points, opponents
    // -1, a crash in a render worker
    let track_now = gameui::selected_track(10.0);
    if track_now.is_empty() {
        return Ok(json!({"ok": false, "error": "Single Player still has no track selected after asking the game to set it, so Start was not pressed (it would crash the game). Pick the track in-game and press Drive again."}));
    }
    // (another one than asked for: the game does not know this track)
    if let Some(want) = event(pick).map(|e| s_or(e.get("track"))).filter(|w| !w.is_empty()) {
        if !same_track(&want, &track_now) {
            return Ok(json!({"ok": false, "error": format!("the game does not have {want} in its list (it chose {track_now} instead), so Start was not pressed. Close the game once, then press Drive again.")}));
        }
    }
    logs::info(format!("drive track confirmed: {track_now}"));
    // (the game cuts the opponents down to what the track takes that was
    // chosen when they were set, 0 with none: once more, for this one)
    if s_or(pick.get("game_mode")).contains("RACE") {
        match when_ready(|| gameui::apply_conditions(&told, "CLEAR", 13, 0))? {
            Ok(c) => logs::info(format!("drive opponents: {}", py_repr(&c))),
            Err(e) => logs::warn(format!("drive: the opponents could not be set again: {e}")),
        }
        let still = gameui::selected_track(10.0);
        if still != track_now {
            return Ok(json!({"ok": false, "error": format!("the game lost the track ({track_now}, now {still:?}), so Start was not pressed. Press Drive again.")}));
        }
    }
    if let Some(want) = grid_wanted(pick) {
        set(json!({"phase": "setting_conditions", "hint": if grid_mode(pick) == "custom" { "setting your grid" } else { "choosing the opponents" }}));
        if let Err(e) = place_grid(pick, want)? {
            // ⚠ never left to the game, whatever its filters: it narrows them
            // again at the start
            logs::warn(format!("drive: {e}; left without opponents: {}", gameui::drop_grid()));
            return Ok(json!({"ok": false, "error": e, "no_start": true}));
        }
    }
    set(json!({"phase": "starting_session", "hint": "starting the session"}));
    let mut tries = 0;
    let started = loop {
        let s = match gameui::press_start() {
            Ok(s) => s,
            Err(e) => return Ok(json!({"ok": false, "error": format!("Start failed: {e}")})),
        };
        logs::info(format!("drive ui start: {}", py_repr(&s)));
        tries += 1;
        // out of a session just now, the game may turn its page back to the
        // garage under us. (Nothing was pressed then: there and once more)
        if val_str(&s) != "not-on-sp" || tries > 3 {
            break s;
        }
        sleep(1.0)?;
        let _ = gameui::enter_singleplayer();
        wait_page("sp", 20.0)?;
        let still = gameui::selected_track(10.0);
        if still != track_now {
            return Ok(json!({"ok": false, "error": format!("the game lost the track ({track_now}, now {still:?}), so Start was not pressed. Press Drive again.")}));
        }
    };
    boot_took("session started");
    gameui::focus_game();
    let val = val_str(&started);
    if !truthy(started.get("ok")) {
        let e = s_or(started.get("error"));
        return Ok(json!({"ok": false, "error": format!("Start failed: {}", if e.is_empty() { "no reply".into() } else { e })}));
    }
    if val.starts_with("fail:") || val.starts_with("no-") || val == "not-on-sp" || val == "paintshop" {
        return Ok(json!({"ok": false, "error": format!("Start failed: {val}")}));
    }
    let until = Instant::now() + Duration::from_secs(25);
    let mut last_boot = on;
    while Instant::now() < until {
        if !game_running() {
            return Ok(json!({"ok": false, "error": "the game closed after Start"}));
        }
        let boot = gameui::boot_state();
        if !boot.is_empty() && boot != last_boot {
            logs::info(format!("drive boot {boot}"));
            last_boot = boot.clone();
        }
        if gameui::session_loading(&boot) || gameui::in_pits(Some(&boot)) || session_live() {
            logs::info(format!("drive session loading ({boot})"));
            gameui::focus_game();
            return Ok(json!({"ok": true, "start": started}));
        }
        sleep(0.4)?;
    }
    Ok(json!({"ok": false, "error": format!("Start was pressed once but the session never loaded (still {})", if last_boot.is_empty() { "on the menu" } else { &last_boot })}))
}

// -------------------------------------------------------------- start() --
fn body_int(body: &Map<String, Value>, k: &str, fallback: i64) -> i64 {
    match body.get(k) {
        Some(v) if !v.is_null() => py_int(v).unwrap_or(fallback),
        _ => fallback,
    }
}

fn prev_int(prev: &Map<String, Value>, k: &str, d: i64) -> i64 {
    prev.get(k).and_then(py_int).unwrap_or(d)
}

fn strip_or(body: &Map<String, Value>, prev: &Map<String, Value>, k: &str) -> String {
    let b = s_or(body.get(k));
    if !b.is_empty() { b.trim().to_string() } else { s_or(prev.get(k)).trim().to_string() }
}

/// What a pick is told apart by (its password is not among them).
const WHERE_TO: [&str; 11] = ["via", "server_id", "server_ip", "server_tcp_port", "local_id", "car", "track_index", "custom_track", "game_mode", "fr_map", "fr_place"];

/// Number and name of the track asked for. One given without the other is a
/// track of its own, not mixed with the one driven last.
fn track_of(body: &Map<String, Value>, prev: &Map<String, Value>) -> (i64, String) {
    let name = if body.contains_key("custom_track") { s_of(body.get("custom_track")) }
        else if body.contains_key("track_index") { String::new() }
        else { s_or(prev.get("custom_track")) };
    (body_int(body, "track_index", prev_int(prev, "track_index", 18)), name.trim().to_string())
}

/// Do two picks go to the same place, in the same car?
fn same_pick(a: &Map<String, Value>, b: &Map<String, Value>) -> bool {
    WHERE_TO.iter().all(|k| s_of(a.get(*k)) == s_of(b.get(*k)))
}

/// Somebody wants to go elsewhere: the Drive at work stops at its next step.
/// False: it did not within 25 s.
fn make_way() -> bool {
    logs::info(format!("drive: another one is wanted, stopping during {}", phase()));
    let t = Instant::now();
    while AT_WORK.load(Ordering::SeqCst) {
        if !TERMINAL.contains(&phase().as_str()) {
            CANCEL.store(true, Ordering::SeqCst);
        }
        if t.elapsed() > Duration::from_secs(25) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    CANCEL.store(false, Ordering::SeqCst);
    true
}

/// Is the running game on a track? (The garage knows a car, the track does not.)
fn in_session() -> bool {
    let b = gameui::boot_state();
    b.contains("|nocar|") || gameui::boot_page(&b).contains("ingame")
}

/// Does anybody answer at this server's address? Asked before a running
/// session is left, or the game started, for nothing. (No address: yes.)
fn answers(sv: &Value) -> bool {
    use std::net::ToSocketAddrs;
    let (host, tcp) = (s_or(sv.get("server_ip")).trim().to_string(), int0(sv.get("server_tcp_port")));
    if host.is_empty() || !(1..65536).contains(&tcp) {
        return true;
    }
    // (a name that cannot be looked up now is the game's to try)
    let Ok(all) = (host.as_str(), tcp as u16).to_socket_addrs() else { return true };
    let all: Vec<_> = all.collect();
    all.is_empty() || all.iter().any(|a| std::net::TcpStream::connect_timeout(a, Duration::from_secs(4)).is_ok())
}

/// Write the SP save and launch. Returns once the job is queued.
pub fn start(body: &Value) -> Value {
    let empty = Map::new();
    let body = body.as_object().unwrap_or(&empty);
    let prev = load_pick();
    let mut via = { let v = s_or(body.get("via")); let v = if v.is_empty() { s_or(prev.get("via")) } else { v }; if v.is_empty() { "sp".into() } else { v } }.trim().to_lowercase();
    if !["sp", "server", "local", "roam"].contains(&via.as_str()) {
        via = "sp".into();
    }
    let up = |k: &str, d: &str| { let v = s_or(body.get(k)); (if v.is_empty() { d.to_string() } else { v }).trim().to_uppercase() };
    let mut m = Map::new();
    m.insert("via".into(), json!(via));
    m.insert("local_id".into(), json!(strip_or(body, &prev, "local_id")));
    m.insert("server_id".into(), json!(strip_or(body, &prev, "server_id")));
    m.insert("server_ip".into(), json!(strip_or(body, &prev, "server_ip")));
    m.insert("server_tcp_port".into(), json!(body_int(body, "server_tcp_port", int0(prev.get("server_tcp_port")))));
    m.insert("server_udp_port".into(), json!(body_int(body, "server_udp_port", int0(prev.get("server_udp_port")))));
    m.insert("password".into(), if body.contains_key("password") { body["password"].clone() } else { json!(s_or(prev.get("password"))) });
    // (left out: the one driven last)
    m.insert("car".into(), json!(if body.contains_key("car") { s_or(body.get("car")).trim().to_string() } else { s_or(prev.get("car")) }));
    let (index, name) = track_of(body, &prev);
    m.insert("track_index".into(), json!(index));
    m.insert("custom_track".into(), json!(name));
    // ⚠ number and name of the same track: a map started by its name alone
    // left the number of the track before it, and the page showed that one
    if !name.is_empty() {
        if let Some(i) = event(&m).and_then(|e| e.get("index").and_then(py_int)) {
            m.insert("track_index".into(), json!(i));
        }
    }
    m.insert("game_mode".into(), json!(up("game_mode", "PRACTICE")));
    m.insert("weather".into(), json!(up("weather", "CLEAR")));
    m.insert("grip".into(), json!(up("grip", "OPTIMUM")));
    m.insert("race_type".into(), json!(up("race_type", "LAPS")));
    m.insert("race_minutes".into(), json!(body_int(body, "race_minutes", 20)));
    m.insert("time_mult".into(), json!(body_int(body, "time_mult", 1)));
    m.insert("tod_hour".into(), json!(body_int(body, "tod_hour", 13)));
    m.insert("tod_minute".into(), json!(body_int(body, "tod_minute", 0)));
    for (k, d) in [("num_opponents", 10), ("skill_min", 80), ("skill_max", 95)] {
        m.insert(k.into(), json!(body_int(body, k, prev_int(&prev, k, d))));
    }
    let ag = { let a = s_or(body.get("aggressiveness")); let a = if a.is_empty() { s_or(prev.get("aggressiveness")) } else { a }; if a.is_empty() { "Safe".into() } else { a } };
    m.insert("aggressiveness".into(), json!(ag));
    for (k, d) in [("fr_place", ""), ("fr_traffic", "Medium"), ("fr_traffic_mode", "Standard"), ("fr_experience", "Realistic")] {
        let v = strip_or(body, &prev, k);
        m.insert(k.into(), json!(if v.is_empty() { d.to_string() } else { v }));
    }
    // ("" is a choice too: Eifel)
    m.insert("fr_map".into(), json!((if body.contains_key("fr_map") { s_of(body.get("fr_map")) } else { s_or(prev.get("fr_map")) }).trim()));
    m.insert("fr_collisions".into(), json!(match body.get("fr_collisions").or_else(|| prev.get("fr_collisions")) { None => true, v => truthy(v) }));
    let sm = if body.contains_key("single_make") { truthy(body.get("single_make")) } else { match prev.get("single_make") { None => true, v => truthy(v) } };
    m.insert("single_make".into(), json!(sm));
    // (a pick with single_make alone, as older pages send it, is one of the
    // first two)
    let gm = if body.contains_key("grid_mode") { s_or(body.get("grid_mode")) }
        else if body.contains_key("single_make") { String::new() }
        else { s_or(prev.get("grid_mode")) };
    m.insert("grid_mode".into(), json!(gm));
    let gm = grid_mode(&m);
    m.insert("grid_mode".into(), json!(gm));
    m.insert("single_make".into(), json!(gm == "same"));
    let grid = clean_grid(body.get("grid").or_else(|| prev.get("grid")));
    m.insert("grid".into(), json!(grid.iter().map(|(model, n)| json!({"model": model, "n": n})).collect::<Vec<_>>()));
    m.insert("grid_shuffle".into(), json!(truthy(body.get("grid_shuffle").or_else(|| prev.get("grid_shuffle")))));
    for (k, d) in [("duration_min", 90), ("practice_min", 10), ("quali_min", 15), ("warmup_min", 10), ("race_laps", 10), ("starting_position", 0)] {
        m.insert(k.into(), json!(body_int(body, k, prev_int(&prev, k, d))));
    }
    if gm == "custom" && m["via"] == "sp" && AI_MODES.contains(&mode_short(&m).as_str()) {
        if grid.is_empty() {
            return json!({"ok": false, "error": "your grid has no cars: add one, or let the game choose the opponents"});
        }
        m.insert("num_opponents".into(), json!(grid.iter().map(|g| g.1).sum::<i64>()));
    }
    let pick = save_pick(m);
    if s_or(pick.get("car")).is_empty() {
        return json!({"ok": false, "error": "pick a car first"});
    }
    let car = s_or(pick.get("car"));
    match s_or(pick.get("via")).as_str() {
        "server" => {
            let Some(sv) = find_public(&pick) else { return json!({"ok": false, "error": "pick a public server first"}) };
            if !car_allowed(&sv, &car) {
                return json!({"ok": false, "error": "that car is not allowed on this server"});
            }
        }
        "local" => {
            let Some(prof) = find_local(&pick) else { return json!({"ok": false, "error": "pick one of your ACECM servers"}) };
            if !car_allowed(&json!({"cars": servers::allowed_car_ids(&prof)}), &car) {
                return json!({"ok": false, "error": "that car is not allowed on this server"});
            }
        }
        "roam" => {
            let map = s_or(pick.get("fr_map"));
            if !map.is_empty() {
                if let Err(e) = own_map(&map, "") {
                    return json!({"ok": false, "error": e});
                }
            }
        }
        _ => {
            let gm = s_of(pick.get("game_mode"));
            if !SP_MODES.contains(&gm.as_str()) {
                return json!({"ok": false, "error": format!("{gm} is not a single-player mode")});
            }
        }
    }
    // ⚠ "not finished", not a list of busy phases
    let ph = phase();
    let mut replaced = false;
    if !TERMINAL.contains(&ph.as_str()) {
        if ph == "waiting_for_menu" && !game_running() {
            set(json!({"phase": "failed", "fault": "the game closed before Start"}));
        } else if job_get("kind") == json!("capture") || same_pick(&prev, &pick) || !make_way() {
            return json!({"ok": false, "error": "Drive is already running — wait for it"});
        } else {
            replaced = true;
        }
    }
    if !truthy(content::tracks().get("tracks")) {
        return json!({"ok": false, "error": "no track list — set the dedicated server folder in Settings"});
    }
    job_put("replaced", json!(replaced));
    let running = game_running();
    // (the one before may just have started the game: this one waits for it)
    if running && !replaced && !gameui::listening() {
        return json!({"ok": false, "error": menu_not_ready_error("Start")});
    }
    let via = s_or(pick.get("via"));
    if via == "server" || via == "local" {
        // the FIRST real step, since the checklist shows it
        let first = if running { "entering" } else if via == "local" { "starting_backend" } else { "launching_game" };
        let hint = if running { "joining…" } else if first == "starting_backend" { "starting the lobby" } else { "launching the game…" };
        set(json!({"phase": first, "hint": hint, "fault": "", "started": now_i(), "kind": via,
                   "join": null, "launch": null, "wrote": null}));
    } else {
        set(json!({"phase": if running { "entering" } else { "writing" }, "hint": if running { "pressing Start…" } else { "writing session…" },
                   "fault": "", "started": now_i(), "kind": "sp", "join": null, "launch": null, "wrote": null}));
    }
    let p2 = pick.clone();
    AT_WORK.store(true, Ordering::SeqCst);
    std::thread::spawn(move || {
        run(p2);
        AT_WORK.store(false, Ordering::SeqCst);
    });
    json!({"ok": true, "phase": phase(), "pick": pick, "hint": "writing the session, launching, then pressing Start"})
}

// -------------------------------------------------------------- capture --
fn game_still_up() -> bool {
    game_running() || gameui::window_open()
}

const GAME_EXE: &str = "AssettoCorsaEVO";

/// Ask the menu to quit, close the window, then force-kill the tree.
fn close_game() -> bool {
    logs::info(format!("drive quit: {}", py_repr(&gameui::quit_game())));
    if gameui::close_window() {
        logs::info("drive quit: posted WM_CLOSE");
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if !game_still_up() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    // ⚠ the game exe by its EXACT name: a prefix match also hit
    // AssettoCorsaEVOServer.exe and killed every hosted server
    for pid in procs::pids_named(&[GAME_EXE]) {
        procs::kill(pid);
        logs::info(format!("drive killed leftover EVO pid {pid}"));
    }
    std::thread::sleep(Duration::from_millis(500));
    let up = game_still_up();
    if up {
        logs::warn("drive quit: game still running after force-kill");
    }
    !up
}

fn fresh_list(since: i64) -> (usize, i64, bool) {
    let lst = backend::server_list();
    let n = lst.get("servers").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
    let at = int0(lst.get("captured_at"));
    (n, at, n > 0 && at >= since - 3)
}

fn run_capture_inner(launched_us: &mut bool) -> Result<(), Cancelled> {
    let since = { let s = int0(Some(&job_get("started"))); if s == 0 { now_i() } else { s } };
    // fast path: ask the lobby ourselves (~2.5 s, no game)
    if !game_running() {
        set(json!({"phase": "capturing_list", "hint": "asking the lobby directly"}));
        let r = backend::lobby_fetch(true, 30);
        if truthy(r.get("ok")) && !truthy(r.get("busy")) {
            let n = int0(r.get("count"));
            job_put("captured", json!(n));
            let ms = { let s = r.get("spawn_ms").and_then(|v| v.as_f64()).filter(|x| *x != 0.0); s.or_else(|| r.get("ms").and_then(|v| v.as_f64())).unwrap_or(0.0) };
            set(json!({"phase": "launched", "hint": format!("got {n} public servers in {:.1} s", ms / 1000.0)}));
            return Ok(());
        }
        logs::info(format!("direct list fetch failed, launching the game: {}", s_of(r.get("error"))));
    } else if gameui::listening() {
        // the open game asks, from the track as well
        set(json!({"phase": "capturing_list", "hint": "asking the lobby through the open game"}));
        let asked = gameui::ask_server_list();
        let t = Instant::now();
        while asked.is_ok() && t.elapsed() < Duration::from_secs(10) {
            sleep(0.3)?;
            let (n, _, fresh) = fresh_list(since);
            if fresh && n >= 10 {
                job_put("captured", json!(n));
                set(json!({"phase": "launched", "hint": format!("got {n} public servers")}));
                return Ok(());
            }
        }
        logs::info(format!("drive: no list from the open game: {asked:?}"));
        if in_session() {
            set(json!({"phase": "failed", "fault": "the open game brought no new list (it has to be started from ACECM for that). The one shown is the last one"}));
            return Ok(());
        }
    }
    ensure_backend();
    if !truthy(backend::state().get("listening")) {
        set(json!({"phase": "capturing_list", "hint": "starting the lobby proxy"}));
        let r = backend::start("proxy");
        if !truthy(r.get("ok")) {
            set(json!({"phase": "failed", "fault": err_of(&r, "could not start the proxy")}));
            return Ok(());
        }
    }
    if game_running() && !gameui::listening() {
        set(json!({"phase": "failed", "fault": menu_not_ready_error("capture")}));
        return Ok(());
    }
    if !game_running() {
        set(json!({"phase": "launching_game", "hint": "launching the game to pull the public list"}));
        job_put("early", json!(false));
        let launched = launch::launch_game(&["-no_intro".to_string()]);
        job_put("launch", launch_summary(&launched));
        if !truthy(launched.get("ok")) {
            set(json!({"phase": "failed", "fault": err_of(&launched, "could not launch")}));
            return Ok(());
        }
        *launched_us = true;
    }
    set(json!({"phase": "waiting_for_menu", "hint": "waiting for the home screen"}));
    let state = wait_ready(Instant::now() + Duration::from_secs(180), false)?;
    if state == "gone" {
        set(json!({"phase": "failed", "fault": "the game closed before the list arrived"}));
        return Ok(());
    }
    if state != "ready" && state != "live" {
        if *launched_us {
            close_game();
        }
        set(json!({"phase": "failed", "fault": menu_not_ready_error("capture")}));
        return Ok(());
    }
    set(json!({"phase": "capturing_list", "hint": "opening the in-game server list"}));
    gameui::focus_game();
    // ⚠ ask repeatedly and CHECK the page changed: a busy UI drops gotos
    let goto_deadline = Instant::now() + Duration::from_secs(45);
    let mut landed = false;
    while Instant::now() < goto_deadline {
        if !game_running() {
            set(json!({"phase": "failed", "fault": "the game closed before the list arrived"}));
            return Ok(());
        }
        match gameui::enter_multiplayer("", 0, "", true) {
            Ok(r) => logs::info(format!("drive capture goto: {}", py_repr(&r))),
            Err(e) => logs::warn(format!("drive capture goto: {e}")),
        }
        sleep(1.5)?;
        if gameui::server_list_page() {
            landed = true;
            break;
        }
        set(json!({"phase": "capturing_list", "hint": "waiting for the in-game server list to open"}));
    }
    if !landed {
        logs::warn("drive capture: multiplayer never opened");
    }
    match gameui::refresh_server_list() {
        Ok(r) => logs::info(format!("drive capture refresh: {}", py_repr(&r))),
        Err(e) => logs::warn(format!("drive capture refresh: {e}")),
    }
    let deadline = Instant::now() + Duration::from_secs(75);
    let mut last_n = 0;
    let mut done = false;
    while Instant::now() < deadline {
        if !game_running() {
            set(json!({"phase": "failed", "fault": "the game closed before the list arrived"}));
            return Ok(());
        }
        let (n, _at, fresh) = fresh_list(since);
        last_n = n;
        if fresh && n >= 10 {
            done = true;
            break;
        }
        set(json!({"phase": "capturing_list", "hint": format!("waiting for the public list… {n} so far")}));
        if deadline.saturating_duration_since(Instant::now()) < Duration::from_secs(12) {
            let _ = gameui::refresh_server_list();
        }
        sleep(0.6)?;
    }
    if !done {
        let (n, _at, fresh) = fresh_list(since);
        last_n = n;
        if !(fresh && n >= 1) {
            if *launched_us {
                close_game();
            }
            set(json!({"phase": "failed", "fault": "the public list did not come through — is the lobby URL rewritten? Open Multiplayer once and watch the Backend tab."}));
            return Ok(());
        }
    }
    // ⚠ only a game WE started is closed: the user's own session stays up
    if *launched_us {
        set(json!({"phase": "quitting_game", "hint": format!("got {last_n} servers — closing the game")}));
        close_game();
    }
    job_put("captured", json!(last_n));
    let closed = if *launched_us { "game closed, " } else { "" };
    set(json!({"phase": "launched", "hint": format!("captured {last_n} public servers — {closed}Drive is ready")}));
    Ok(())
}

fn run_capture() {
    *JOB_THREAD.lock().unwrap() = Some(std::thread::current().id());
    let mut launched_us = false;
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_capture_inner(&mut launched_us)));
    match r {
        Ok(Ok(())) => {}
        Ok(Err(Cancelled)) => {
            if launched_us {
                close_game();
            }
            set(json!({"phase": "cancelled", "hint": "stopped", "fault": ""}));
        }
        Err(p) => {
            let msg = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "panic".into());
            logs::warn(format!("drive capture: {msg}"));
            if launched_us {
                close_game();
            }
            set(json!({"phase": "failed", "fault": format!("RuntimeError: {msg}")}));
        }
    }
}

/// Refresh server_list.json: straight from the lobby, else via the game.
pub fn capture_list() -> Value {
    if !TERMINAL.contains(&phase().as_str()) {
        return json!({"ok": false, "error": "Drive is already running — wait for it"});
    }
    if game_running() && !gameui::listening() {
        return json!({"ok": false, "error": menu_not_ready_error("capture")});
    }
    set(json!({"phase": "capturing_list", "hint": "preparing to pull the public list", "fault": "",
               "started": now_i(), "kind": "capture", "join": null, "launch": null, "wrote": null, "captured": 0}));
    std::thread::spawn(run_capture);
    json!({"ok": true, "phase": phase(), "hint": "asking the lobby for the public list"})
}

pub fn status() -> Value {
    let pick = load_pick();
    let exe = backend::game_exe();
    let job = with_job(|j| j.clone());
    let g = |k: &str| job.get(k).cloned().unwrap_or(Value::Null);
    let ph = phase();
    json!({
        "ok": true,
        "to": pick_keys(&Value::Object(pick.clone()), &WHERE_TO),
        "pick": pick,
        "phase": ph,
        "hint": s_or(job.get("hint")),
        "fault": s_or(job.get("fault")),
        "started": if truthy(job.get("started")) { g("started") } else { json!(0) },
        "wrote": g("wrote"),
        "grid": g("grid"),
        "launch": g("launch"),
        "game_running": !exe.is_empty() && game_running(),
        "single_player": true,
        "captured": if truthy(job.get("captured")) { g("captured") } else { json!(0) },
        "kind": s_or(job.get("kind")),
        "steps": job.get("steps").filter(|s| s.is_array()).cloned().unwrap_or(json!([])),
        "stopping": CANCEL.load(Ordering::SeqCst) && !TERMINAL.contains(&ph.as_str()),
        "now": now_f(),
    })
}

// ------------------------------------------------------------ favourites --
fn save_favourites(items: &[Value]) {
    if let Err(e) = profiles::write_json_indent2(&paths::data().join("favourites.json"), &Value::Array(items.to_vec())) {
        logs::warn(format!("could not write favourites: {e}"));
    }
}

/// Pin an address. ⚠ ip+port is the identity, not the name (names change).
pub fn favourite_add(target: &str, name: &str) -> Value {
    let info = direct_lookup(target);
    if info.get("ok") != Some(&json!(true)) {
        return info;
    }
    let ip = s_of(info.get("ip"));
    let tcp = int0(info.get("tcp"));
    let mut items: Vec<Value> = crate::misc::favourites()["favourites"].as_array().cloned().unwrap_or_default()
        .into_iter().filter(|f| !(s_of(f.get("ip")) == ip && int0(f.get("tcp")) == tcp)).collect();
    let nm = [name.to_string(), s_or(info.get("name")), format!("{ip}:{tcp}")].into_iter().find(|s| !s.is_empty()).unwrap_or_default();
    let udp = if truthy(info.get("udp")) { info["udp"].clone() } else { json!(tcp) };
    items.insert(0, json!({"id": format!("{ip}:{tcp}"), "name": nm.trim(), "ip": ip, "tcp": tcp, "udp": udp, "added": now_i()}));
    save_favourites(&items);
    json!({"ok": true, "favourites": items, "added": format!("{ip}:{tcp}")})
}

pub fn favourite_remove(fid: &str) -> Value {
    let items: Vec<Value> = crate::misc::favourites()["favourites"].as_array().cloned().unwrap_or_default()
        .into_iter().filter(|f| s_of(f.get("id")) != fid).collect();
    save_favourites(&items);
    json!({"ok": true, "favourites": items})
}

/// What is at a pasted address: the captured list's entry, else the host's
/// own ACECM registry, else honestly unknown (still joinable).
/// ⚠ The pasted port is the GAME's; ACECM is probed on its own two ports.
pub fn direct_lookup(raw: &str) -> Value {
    let (host, port, _base) = crate::contentsync::parse_target(raw);
    if host.is_empty() {
        return json!({"ok": false, "error": "type an address, like 1.2.3.4:9700"});
    }
    let tcp = port.map(|p| p as i64).unwrap_or(9700);
    for s in backend::server_list().get("servers").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
        if s_of(s.get("server_ip")) == host && int0(s.get("server_tcp_port")) == tcp {
            let udp = { let u = int0(s.get("server_udp_port")); if u == 0 { tcp } else { u } };
            let name = { let n = s_or(s.get("server_name")); if n.is_empty() { host.clone() } else { n } };
            return json!({"ok": true, "source": "list", "ip": host, "tcp": tcp, "udp": udp, "name": name,
                "track": s_or(s.get("track")), "layout": s_or(s.get("layout")),
                "players": if truthy(s.get("players")) { s["players"].clone() } else { json!(0) },
                "max_players": if truthy(s.get("max_players")) { s["max_players"].clone() } else { json!(0) },
                "locked": truthy(s.get("driver_password")), "cars": car_ids_of(&s)});
        }
    }
    let got = crate::contentsync::discover(&host, None, &[8092, 8093], 2.0);
    if got.get("ok") == Some(&json!(true)) {
        let entries = got.get("servers").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        // ⚠ a port match only when UNAMBIGUOUS: entries default to 9700
        let onport: Vec<&Value> = entries.iter().filter(|e| int0(e.get("port")) == tcp).collect();
        let hit = if onport.len() == 1 { Some(onport[0]) } else if entries.len() == 1 { Some(&entries[0]) } else { None };
        let base = s_or(got.get("base"));
        if let Some(hit) = hit {
            let rt = hit.get("required_tracks").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            let tracks: Vec<String> = rt.iter().map(|t| s_of(Some(t))).collect();
            let hp = int0(hit.get("port"));
            return json!({"ok": true, "source": "acecm", "ip": host, "tcp": if hp != 0 { hp } else { tcp }, "udp": tcp,
                "name": ({ let n = s_or(hit.get("name")); if n.is_empty() { host.clone() } else { n } }),
                "description": s_or(hit.get("description")), "track": tracks.join(", "),
                "needs_mods": hit.get("required_mods").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!([])),
                "needs_tracks": if rt.is_empty() { json!([]) } else { json!(rt) },
                "content_bytes": if truthy(hit.get("content_bytes")) { hit["content_bytes"].clone() } else { json!(0) },
                "base": base, "sid": s_or(hit.get("id")), "cars": []});
        }
        let ambiguous = onport.len() > 1;
        let note = if ambiguous {
            format!("{} of this host's {} servers claim port {tcp}, so which one you mean is not clear - Get content will fetch what they all need", onport.len(), entries.len())
        } else {
            format!("{} servers shared here and none lists port {tcp} - Get content will fetch what they all need", entries.len())
        };
        let sids: Vec<Value> = entries.iter().filter(|e| truthy(e.get("id"))).map(|e| e["id"].clone()).collect();
        let names: Vec<Value> = entries.iter().map(|e| if truthy(e.get("name")) { e["name"].clone() } else { e.get("id").cloned().unwrap_or(Value::Null) }).collect();
        return json!({"ok": true, "source": "acecm", "ip": host, "tcp": tcp, "udp": tcp, "name": host, "base": base,
            "sids": sids, "names": names, "note": note, "cars": []});
    }
    json!({"ok": true, "source": "unknown", "ip": host, "tcp": tcp, "udp": tcp, "name": format!("{host}:{tcp}"), "cars": [],
        "note": "not in your captured list and the host is not sharing through ACECM, so its track and cars are unknown - joining will still work if the address is right"})
}

// --------------------------------------------------------- the Drive page --
/// ACECM profiles as Drive can start / join them.
fn local_briefs() -> Vec<Value> {
    let mut out = Vec::new();
    for p in profiles::load() {
        let st = serverproc::status(&p);
        let ev = lobby::event(&p);
        let evs = |k: &str| ev.get(k).map(|v| s_or(Some(v))).unwrap_or_default();
        let tcp = { let t = int0(p.get("tcp_port")); if t == 0 { 9700 } else { t } };
        let http = { let t = int0(p.get("http_port")); if t == 0 { 8080 } else { t } };
        let maxp = { let t = int0(p.get("max_players")); if t == 0 { 90 } else { t } };
        let custom = s_or(p.get("custom_track")).trim().to_string();
        let track = { let t = evs("track"); if t.is_empty() { s_or(p.get("custom_track")) } else { t } };
        out.push(json!({
            "id": p.get("id"),
            "name": ({ let n = s_or(p.get("name")); if n.is_empty() { "(unnamed)".to_string() } else { n } }),
            "running": truthy(st.get("running")),
            "clients": st.get("clients").cloned().unwrap_or(Value::Null),
            "track": track, "layout": evs("layout"), "custom_track": custom,
            "tcp_port": tcp, "udp_port": tcp, "http_port": http, "max_players": maxp,
            "cars": servers::allowed_car_ids(&p),
            "no_lobby": truthy(p.get("no_lobby")), "listed": !truthy(p.get("no_lobby")),
            "locked": truthy(p.get("driver_password")),
            "game_mode": ({ let g = s_or(p.get("game_mode")); if g.is_empty() { "PRACTICE".to_string() } else { g } }),
        }));
    }
    out
}

/// GET /api/drive: everything the page needs to draw - but NOT the public
/// list, which is the slow half and arrives separately.
pub fn options() -> Value {
    let tracks = content::tracks();
    let cars = content::cars();
    let be = backend::state();
    let pick = load_pick();
    let mut modes: Vec<String> = OFFERED_MODES.iter().map(|s| s.to_string()).collect();
    let cur = s_or(pick.get("game_mode")).to_uppercase();
    // ⚠ plus whatever is selected, even when no longer offered
    if !cur.is_empty() && SP_MODES.contains(&cur.as_str()) && !OFFERED_MODES.contains(&cur.as_str()) {
        modes.push(cur);
    }
    json!({
        "ok": true, "pick": pick, "game_modes": modes,
        "weather": serverproc::options().get("weather").cloned().unwrap_or(json!([])),
        "aggressiveness": AGGRO, "ai_modes": AI_MODES,
        "tracks": tracks.get("tracks").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!([])),
        "tracks_error": tracks.get("error").cloned().unwrap_or(Value::Null),
        "cars": cars.get("cars").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!([])),
        "cars_error": cars.get("error").cloned().unwrap_or(Value::Null),
        "servers": [], "car_pool": [], "servers_pending": true, "servers_meta": {},
        "fr_places": serverproc::freeroam_spawns(),
        // maps of one's own to drive alone on, and what that needs still
        "fr_maps": crate::freeroam::own_maps(),
        "fr_maps_need": if startpatch::has(startpatch::Mod::Live) { Value::Null } else { json!(OWN_MAP_NEEDS) },
        "local_servers": local_briefs(),
        "backend": {"listening": truthy(be.get("listening")), "client_patched": truthy(be.get("client_patched"))},
    })
}

/// The public list for the page: the lobby's, ENRICHED from the directory
/// (address match copies source/share_url/track_origin; unseen ones are
/// appended), with car ids interned into a pool.
pub fn public_servers() -> Value {
    backend::lobby_prefetch_default();
    let mut lst = backend::server_list();
    // (taken, not copied: 1300 servers with their car lists are 3 MB)
    let mut raw: Vec<Value> = match lst.get_mut("servers").map(Value::take) { Some(Value::Array(a)) => a, _ => vec![] };
    let mut by_addr: std::collections::HashMap<(String, i64), usize> = Default::default();
    for (i, s) in raw.iter().enumerate() {
        by_addr.insert((s_or(s.get("server_ip")), int0(s.get("server_tcp_port"))), i);
    }
    // ⚠ block=false: a third-party host being slow must cost a stale row,
    // never the whole list
    for s in crate::evoreg::fetch(false, false).get("servers").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
        let key = (s_of(s.get("server_ip")), int0(s.get("server_tcp_port")));
        match by_addr.get(&key) {
            None => raw.push(s),
            Some(&i) => {
                for f in ["source", "share_url", "track_origin"] {
                    if truthy(s.get(f)) {
                        raw[i][f] = s[f].clone();
                    }
                }
            }
        }
    }
    let mut pool: Vec<String> = Vec::new();
    let mut seen: std::collections::HashMap<String, usize> = Default::default();
    let mut out = Vec::new();
    for s in &raw {
        let idx: Vec<usize> = car_ids_of(s).into_iter().map(|cid| {
            *seen.entry(cid.clone()).or_insert_with(|| { pool.push(cid); pool.len() - 1 })
        }).collect();
        let or0 = |k: &str| if truthy(s.get(k)) { s[k].clone() } else { json!(0) };
        let gm = [s.get("game_mode_type"), s.get("current_session")].into_iter().flatten().find(|v| truthy(Some(v))).cloned().unwrap_or(json!(""));
        out.push(json!({
            "id": s_or(s.get("server_id")),
            "name": ({ let n = s_or(s.get("server_name")); if n.is_empty() { "(unnamed)".to_string() } else { n } }),
            "server_ip": s_or(s.get("server_ip")), "server_tcp_port": or0("server_tcp_port"), "server_udp_port": or0("server_udp_port"),
            "track": s_or(s.get("track")), "layout": s_or(s.get("layout")), "game_mode": gm,
            "players": or0("players"), "max_players": or0("max_players"), "ping": or0("ping"),
            "cars": idx, "locked": truthy(s.get("driver_password")),
            // free roam (GameModeType 5): the join can start from a saved spot
            "free_roam": int0(s.get("game_mode_type")) == 5,
            "time_of_day": s_or(s.get("time_of_day")),
            "source": ({ let v = s_or(s.get("source")); if v.is_empty() { "lobby".to_string() } else { v } }),
            "share_url": s_or(s.get("share_url")), "track_origin": s_or(s.get("track_origin")),
        }));
    }
    let count = if truthy(lst.get("count")) { lst["count"].clone() } else { json!(out.len()) };
    json!({"ok": true, "servers": out, "car_pool": pool,
           "servers_meta": {"count": count, "captured_at": lst.get("captured_at").cloned().unwrap_or(Value::Null),
                            "cached": truthy(lst.get("cached")), "error": lst.get("error").cloned().unwrap_or(Value::Null),
                            "hint": lst.get("hint").cloned().unwrap_or(Value::Null)}})
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_car_that_was_set_is_taken() {
        let is = |s: &str| car_taken(Ok(s.into()));
        assert!(is("set:ks_ford_gt40/preset_gt40_mech_1/- now:ks_ford_gt40").is_ok());
        for s in ["no-VEHICLES", "not-found:343:ks_abarth_695_biposto", "set-fail:x", ""] {
            assert!(is(s).is_err(), "{s}");
        }
        assert!(car_taken(Err("the page is gone".into())).is_err());
    }

    #[test]
    fn a_track_is_not_mixed_with_the_last_one() {
        let of = |v: Value| if let Value::Object(m) = v { m } else { Map::new() };
        let prev = of(json!({"track_index": 10320, "custom_track": "Barcelona - GP"}));
        let is = |b: Value| track_of(&of(b), &prev);
        assert_eq!(is(json!({"custom_track": "my map"})).1, "my map");
        assert_eq!(is(json!({"track_index": 5})), (5, String::new()));
        assert_eq!(is(json!({"track_index": 5, "custom_track": ""})), (5, String::new()));
        assert_eq!(is(json!({})), (10320, "Barcelona - GP".into()));
    }

    #[test]
    fn the_places_of_an_own_grid() {
        let grid = clean_grid(Some(&json!([{"model": "a", "n": 3}, {"model": "b", "n": 1}, {"model": "x\"y", "n": 2}, {"model": "c", "n": 0},
            {"n": 4}, 7, {"model": "a", "n": 1}, {"model": "d", "n": 500}])));
        assert_eq!(grid, [("a".to_string(), 4), ("b".into(), 1), ("d".into(), MAX_OPPONENTS - 5)]);
        assert_eq!(grid_places(&grid[..2]), ["a", "b", "a", "a", "a"]);
        assert!(clean_grid(None).is_empty() && clean_grid(Some(&json!("a"))).is_empty());
    }

    #[test]
    fn who_the_opponents_are() {
        let of = |v: Value| if let Value::Object(m) = v { m } else { Map::new() };
        for (pick, want) in [(json!({}), "same"), (json!({"single_make": false}), "auto"), (json!({"single_make": true}), "same"),
            (json!({"grid_mode": "custom", "single_make": true}), "custom"), (json!({"grid_mode": "?", "single_make": false}), "auto")] {
            assert_eq!(grid_mode(&of(pick)), want);
        }
        let own = |mode: &str| own_grid(&of(json!({"grid_mode": "custom", "game_mode": mode, "grid": [{"model": "a", "n": 2}]})));
        assert_eq!(own("INSTANT_RACE").unwrap(), ["a", "a"]);
        assert!(own("PRACTICE").is_none());
        // the player's own car for everyone is the game's to do
        assert!(grid_wanted(&of(json!({"grid_mode": "same", "game_mode": "INSTANT_RACE"}))).is_none());
        assert!(matches!(grid_wanted(&of(json!({"grid_mode": "auto", "game_mode": "INSTANT_RACE", "num_opponents": 7}))), Some(GridWant::Similar(7))));
    }

    #[test]
    fn when_a_drive_is_on_its_way() {
        assert!(super::starts("launching_game") && super::starts("writing"));
        assert!(!["", "idle", "launched", "failed", "cancelled"].iter().any(|p| super::starts(p)));
    }

    #[test]
    fn the_car_of_a_direct_start() {
        let log = |option: &str| format!("[2026-12-24 23:50:41.1] [others] [info]\n\t0: x.exe\n\t2: {option}\n[..] ***DebugCar:[pys lock] 40c0cd79-bc23-728f/preset_m4gt3_mech_1/ (0, 0, 0)\n[..] ***DebugCar:[pys lock] 4d38/preset_r8gt3_mech_1/ (0, 0, 0)\n").into_bytes();
        assert_eq!(super::started_with_in(&log("-startup_season=acecm_start")).as_deref(), Some("preset_m4gt3_mech_1"));
        assert_eq!(super::started_with_in(&log("-url=acecm")), None);
        assert_eq!(super::started_with_in(b"-startup_season=x and no car yet"), None);
    }

    #[test]
    fn a_session_that_loads_is_no_garage() {
        let to = |p: &str| format!("[2026-12-24 14:57:41.197] [ui] [info] [UIGameModeEvent]: 'command: \"goto_loadingpage\" parameters: \"{p}\"'\n");
        let done = |w: &str| format!("[2026-12-24 14:57:47.817] [dataUtils] [info] [LoadingProfiler] ===== Loading complete: {w} - total 6.79 s =====\n");
        let is = |l: &[String]| loading_session(l.concat().as_bytes());
        let (garage, inside) = ([to("paintshop"), to("paintshop"), done("track_garage.scene")], [to("cruise"), done("127.0.0.1")]);
        assert!(!is(&[]) && !is(&garage) && !is(&inside) && !is(&[to("paintshop")]));
        assert!(is(&[to("cruise")]) && is(&[garage.concat(), to("cruise")]));
        // back in the garage from one that never finished
        assert!(!is(&[to("cruise"), to("paintshop")]));
    }

    #[test]
    fn the_garage_is_settled_once_its_own_page_reports() {
        let ev = |s: &str| format!("[2026-12-28 21:39:26.131] [ui] [info] [UIGameModeEvent]: 'command: {s}'\n");
        let garage = ev("\"goto_loadingpage\" parameters: \"paintshop\"");
        let origin = ev("\"goto_origin\" parameters: \"menu.html\" parameters: \"main/main\"");
        let page = "[2026-12-28 21:39:27.500] [gameface] [info] Arming UIGameModeEvent \n";
        let is = |l: &[&str]| garage_settled(l.concat().as_bytes());
        assert!(is(&[]));
        assert!(!is(&[&garage]));
        // the page we opened ourselves, before the game's own
        assert!(!is(&[&garage, page]));
        assert!(!is(&[&garage, page, &origin]));
        assert!(is(&[&garage, page, &origin, page]));
        // a start of the game ends with "goto", a session leaves nothing to wait for
        assert!(is(&[&garage, &ev("\"goto\" parameters: \"menu.html\" parameters: \"main/main\" override: true"), page]));
        assert!(is(&[&garage, &ev("\"goto_loadingpage\" parameters: \"race\"")]));
        assert!(!is(&[&garage, &origin, page, &garage]));
    }

    #[test]
    fn a_connection_is_told_from_the_garage() {
        let garage = "[2026-12-23 23:48:16.599] [server] [error] Established connection to server :0 (yay, this is good)\n";
        let real = "[2026-12-23 23:48:24.015] [server] [error] Established connection to server 192.168.1.2:9700 (yay, this is good)\n";
        assert!(!log_says_connected(garage));
        assert!(log_says_connected(&format!("{garage}{real}{garage}")));
        assert!(!log_says_connected(""));
    }

    #[test]
    fn another_track_is_not_the_one_asked_for() {
        assert!(same_track("Imola", "Imola/GP"));
        assert!(same_track("Circuit de Spa Francorchamps", "circuit de spa francorchamps/GP"));
        assert!(!same_track("Night Lot", "EK Usui Circuit IDAS Downhill/Full"));
    }

    #[test]
    fn the_log_tells_why_a_server_refused() {
        let l = "[t] [server] [error] Couldn't connect to server 127.0.0.1:9740 (reason: Invalid cars)\n[t] more\n";
        assert!(log_says_refused(l).unwrap().contains("this car"));
        assert_eq!(log_says_refused("[t] Couldn't connect to server 1.2.3.4:9 (reason: Something new)").unwrap(), "the server refused: Something new");
        assert!(log_says_refused("Established connection to server 1.2.3.4:9700").is_none());
        for r in ["User not allowed", "User is not whitelisted or is blacklisted."] {
            assert!(log_says_refused(&format!("[t] Couldn't connect to server 1.2.3.4:9 (reason: {r})")).unwrap().contains("banned"));
        }
    }

    #[test]
    fn refusals_have_reasons() {
        assert!(join_refusal("JoinErrorMessage_SERVER_FULL", "").unwrap().contains("full"));
        assert!(join_refusal("JoinErrorMessage_WRONG_CAR", "ks_x").unwrap().contains("ks_x"));
        assert!(join_refusal("JoinErrorMessage_WRONG_PASSWORD", "").unwrap().contains("password"));
        // nothing definite: Drive tries the menu's list
        assert_eq!(join_refusal("JoinErrorMessage_SERVER_CLOSED", ""), None);
        assert_eq!(join_refusal("none", ""), None);
    }

    #[test]
    fn the_first_stamp_of_a_log() {
        assert!(first_log_stamp("[x] [2026-12-23 23:48:16.599] [server]").is_some());
        // (cut in the middle of a character)
        assert_eq!(first_log_stamp("[abcdefghijklmnopq\u{fffd}\u{fffd}"), None);
        assert_eq!(first_log_stamp("[short"), None);
    }
}
