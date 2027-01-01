//! Running dedicated servers - ported from servers.py (profiles CRUD,
//! status, start, stop, log tail) and tools/start_vai_server.py (the
//! launch itself, now done directly from here: no launcher process).
//!
//! ⚠ REFUSE to start on a port already in use. A second server on an
//! occupied port spins retrying its sockets and reserved ~120 GB of virtual
//! memory on 2026-08-11, hanging the whole PC. A server needs ~30 s to bind,
//! so a launch claims its ports for a grace period before anything listens.
//! ⚠ ONE start at a time for every profile (two concurrent starts once
//! deployed into the same archive and launched two servers on one port).
//! ⚠ The exe is console-subsystem: CREATE_NO_WINDOW or a discarded stdout
//! makes it print "Start Server" then abort with 0xC0000409. It gets a NEW,
//! HIDDEN console and a real log file.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use serde_json::{json, Map, Value};

use crate::{autoshare, content, damage, detect, drivers, lobby, logs, paths, procs, profiles, servers,
            splines, trackdeploy, trackimport, tracktables};

pub fn template() -> Map<String, Value> {
    match serde_json::from_str::<Value>(r#"{"name": "New server", "track_index": 18, "game_mode": "PRACTICE", "session_type": "UNRANKED", "ai": 0, "skill_min": 70, "skill_max": 95, "max_players": 90, "tcp_port": 9700, "http_port": 8080, "tod_hour": 13, "tod_minute": 0, "time_mult": 0, "weather": "CLEAR", "weather_behaviour": "STATIC", "grip": "OPTIMUM", "tuning": "TuningAllowed", "pi_min": 0.0, "pi_max": 0.0, "practice_duration": 9999, "cycle": false, "driver_password": "", "spectator_password": "", "admin_password": "", "cars": [], "allow_kunos": true, "mods": "", "entry_list_path": "", "results_path": "", "entry_list_url": "", "results_post_url": "", "tcp_internal_port": 0, "udp_internal_port": 0, "overtime_wait": 10, "max_wait_to_box": 10, "track_label": "", "custom_track": "", "fr_map": "", "penalties": false, "damage_pct": 100, "car_cut_tyres_out": 4, "warning_trigger_countdown": 3, "time_penalty_ms": 5000, "tod_year": 2024, "tod_month": 8, "tod_day": 15, "tod_second": 0, "no_lobby": false, "write_results": false, "export_json": false, "car_handicaps": "", "telemetry": true, "log": "vai_server.log", "allow_only": false, "refuse_no_id": false, "qualify_duration": 600, "warmup_duration": 300, "race_by": "TIME", "race_duration": 1200, "race_laps": 10, "pit_stop": false, "pit_window": 600, "pit_tyres": true, "pit_refuel": true}"#) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

pub fn options() -> Value {
    json!({"game_mode": ["PRACTICE", "RACE_WEEKEND", "INSTANT_RACE", "HOTLAP", "HOTSTINT", "DRIFT", "FREEROAM", "RALLY", "SUPERPOLE", "TEST_DRIVE", "A_TO_B", "SRO_RACE"],
           "session_type": ["UNRANKED", "RANKED", "BOTH"],
           "weather": ["CLEAR", "SCATTERED_CLOUDS", "BROKEN_CLOUDS", "OVERCAST", "DAMP", "DRIZZLE", "RAIN", "HEAVY_RAIN", "CUSTOM"],
           "weather_behaviour": ["STATIC", "DYNAMIC"], "grip": ["OPTIMUM", "FAST", "GREEN"],
           "tuning": ["TuningAllowed", "TuningDenied"],
           "fr_spawn": freeroam_spawns(),
           "fr_traffic": ["Off", "Low", "Medium", "High"], "fr_traffic_mode": ["Standard", "Realistic"],
           "fr_experience": ["Realistic", "Easy"]})
}

// ------------------------------------------------------------- helpers --
fn sv(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

/// profile.get(k, default) as an int, the way the backend reads it
fn iv(v: &Value, k: &str, d: i64) -> i64 {
    match v.get(k) {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(d),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(d),
        Some(Value::Bool(b)) => *b as i64,
        _ => d,
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        _ => false,
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn sane(v: Option<&Value>, d: i64, lo: i64, hi: i64) -> i64 {
    let x = match v {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    };
    match x { Some(y) if (lo..=hi).contains(&y) => y, _ => d }
}

const LEGACY_LOG: &str = "vai_server.log";

/// A plain file name: no folder, drive or stream part, nothing like "..".
fn bare_log_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 120 && !n.contains(['/', '\\', ':']) && !n.chars().any(|c| c.is_control())
        && !n.trim_matches('.').is_empty() && Path::new(n).file_name().map(|f| f == n).unwrap_or(false)
}

fn default_log(id: &str) -> String {
    let safe: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(48).collect();
    if safe.is_empty() { LEGACY_LOG.into() } else { format!("server_{safe}.log") }
}

/// The log file NAME a profile's server writes. ⚠ Every profile used to
/// default to one shared name, and a second server truncated the first
/// one's log; a profile still carrying that default gets its own.
pub fn log_name(profile: &Value) -> String {
    let n = sv(profile, "log");
    if bare_log_name(&n) && n != LEGACY_LOG { n } else { default_log(&sv(profile, "id")) }
}

/// <server>/serverConfig/<name>; anything but a bare file name falls back
/// to the shared legacy name (the "log" field must not point elsewhere).
pub fn server_log(name: &str) -> PathBuf {
    Path::new(&detect::effective_server_dir()).join("serverConfig").join(if bare_log_name(name) { name } else { LEGACY_LOG })
}

pub fn profile_log(profile: &Value) -> PathBuf {
    server_log(&log_name(profile))
}

/// profiles.json exists but does not read as a list: saving "the list"
/// now would replace every profile with the one being saved.
fn profiles_unreadable() -> bool {
    let p = profiles::path();
    p.exists() && !std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).map(|v| v.is_array()).unwrap_or(false)
}

const UNREADABLE: &str = "profiles.json could not be read - not saving over it (fix or move the file, then try again)";

// -------------------------------------------------------------- profiles --
/// Merge over the EXISTING profile (a partial save must not reset the rest),
/// sanitise the date (some years crash this exe), give new ones an id.
pub fn upsert(profile: &Value) -> Value {
    if profiles_unreadable() {
        return json!({"ok": false, "error": UNREADABLE});
    }
    let mut items = profiles::load();
    let id = sv(profile, "id");
    let current = items.iter().find(|p| !id.is_empty() && sv(p, "id") == id).cloned().unwrap_or(json!({}));
    let mut m = template();
    for src in [&current, profile] {
        if let Value::Object(o) = src {
            for (k, v) in o {
                m.insert(k.clone(), v.clone());
            }
        }
    }
    m.insert("tod_year".into(), json!(sane(m.get("tod_year"), 2024, 2020, 2035)));
    m.insert("tod_month".into(), json!(sane(m.get("tod_month"), 8, 1, 12)));
    m.insert("tod_day".into(), json!(sane(m.get("tod_day"), 15, 1, 31)));
    let mut p = Value::Object(m);
    let new = !truthy(p.get("id"));
    if new {
        p["id"] = json!(profiles::new_id());
    }
    // its own log: a path, or a name another profile already writes, is replaced
    let mine = log_name(&p);
    if !bare_log_name(&sv(&p, "log")) || items.iter().any(|o| o.get("id") != p.get("id") && log_name(o) == mine) {
        p["log"] = json!(default_log(&sv(&p, "id")));
    }
    if new {
        items.push(p.clone());
    } else {
        let mut found = false;
        for x in items.iter_mut() {
            if x.get("id") == p.get("id") {
                *x = p.clone();
                found = true;
            }
        }
        if !found {
            items.push(p.clone());
        }
    }
    let _ = profiles::save_all(&items);
    autoshare::publish(&p); // sharing follows the configuration
    p
}

pub fn delete(id: &str) {
    if profiles_unreadable() {
        return;
    }
    let items: Vec<Value> = profiles::load().into_iter().filter(|p| sv(p, "id") != id).collect();
    let _ = profiles::save_all(&items);
    autoshare::prune(&profiles::load());
}

// --------------------------------------------------------------- runtime --
fn runtime_path() -> PathBuf {
    paths::data().join("runtime.json")
}

pub fn runtime() -> Map<String, Value> {
    std::fs::read(runtime_path()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// ⚠ runtime.json is read-modify-written from the events thread (status)
/// and from starts/stops: one lock, or a freshly bound pid is lost.
static RT_LOCK: Mutex<()> = Mutex::new(());

fn rt_lock() -> std::sync::MutexGuard<'static, ()> {
    RT_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn save_runtime(r: &Map<String, Value>) {
    let _ = profiles::write_json_indent2(&runtime_path(), &Value::Object(r.clone()));
}

pub fn bind_pid(id: &str, rec: Value) {
    let _g = rt_lock();
    let mut r = runtime();
    r.insert(id.to_string(), rec);
    save_runtime(&r);
}

/// Drop a profile's record - only while it still names `pid` (when given),
/// so a record a new start just wrote survives.
fn forget_pid(id: &str, pid: Option<u32>) {
    let _g = rt_lock();
    let mut r = runtime();
    let cur = r.get(id).and_then(|v| v.get("pid")).and_then(|v| v.as_u64()).map(|v| v as u32);
    if cur.is_some() && (pid.is_none() || cur == pid) {
        r.remove(id);
        save_runtime(&r);
    }
}

pub fn server_pids() -> HashSet<u32> {
    procs::pids_named(&["AssettoCorsaEVOServer", "AssettoCorsaEVOServer.stock"]).into_iter().collect()
}

fn port_shared(profile: &Value) -> bool {
    let mine = iv(profile, "http_port", 8080);
    profiles::load().iter().any(|o| o.get("id") != profile.get("id") && iv(o, "http_port", 8080) == mine)
}

pub fn port_busy(port: i64) -> bool {
    std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port as u16)),
                                         Duration::from_millis(400)).is_ok()
}

/// Live state for one profile, tied to ITS process where possible.
/// Players on a server by its log. None: no log.
fn players_in_log(log: &Path) -> Option<usize> {
    read_log(log, |n, _| n)
}

#[derive(Default)]
struct LogRead { at: u64, rest: Vec<u8>, on: HashSet<String>, who: drivers::Log }
static SEEN: Mutex<Option<HashMap<PathBuf, LogRead>>> = Mutex::new(None);

/// How many players a server's log has on, and who they are. It is read on from
/// where the last call stopped.
pub fn read_log<T>(log: &Path, f_: impl FnOnce(usize, &drivers::Log) -> T) -> Option<T> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(log).ok()?;
    let len = f.metadata().ok()?.len();
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.get_or_insert_with(HashMap::new).entry(log.to_path_buf()).or_default();
    if len < s.at {
        *s = LogRead::default(); // started again
    }
    f.seek(SeekFrom::Start(s.at)).ok()?;
    let mut b = std::mem::take(&mut s.rest);
    s.at += (&mut f).take(len - s.at).read_to_end(&mut b).ok()? as u64;
    let end = b.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
    s.rest = b.split_off(end);
    let text = String::from_utf8_lossy(&b);
    note_players(&text, &mut s.on);
    s.who.read(&text);
    Some(f_(s.on.len(), &s.who))
}

/// "assigning pit slot 0 competitor_id X car_number 1" came,
/// "Removing registered competitor X car_number 1" went.
fn note_players(log: &str, on: &mut HashSet<String>) {
    for l in log.lines() {
        if let Some((_, r)) = l.split_once(" competitor_id ").filter(|_| l.contains("assigning pit slot")) {
            on.extend(r.split_whitespace().next().map(String::from));
        } else if let Some((_, r)) = l.split_once("Removing registered competitor ") {
            on.remove(r.split_whitespace().next().unwrap_or(""));
        } else if l.contains("Alive connections: 0") {
            on.clear();
        }
    }
}

/// Players on our running server at this TCP port. None: no such server of ours.
pub fn players_on(tcp_port: i64) -> Option<usize> {
    profiles::load().iter().filter(|p| tcp_port != 0 && iv(p, "tcp_port", 0) == tcp_port)
        .map(status).find(|s| s["running"] == true)
        .and_then(|s| s["clients"].as_u64()).map(|n| n as usize)
}

pub fn status(profile: &Value) -> Value {
    let mut st = json!({"running": false, "pid": null, "clients": null, "log_age": null});
    let id = sv(profile, "id");
    let rec = runtime().get(&id).cloned().unwrap_or(json!({}));
    let pid = rec.get("pid").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let http = { let h = iv(profile, "http_port", 8080); if h == 0 { 8080 } else { h } };
    let live = server_pids();
    // ⚠ a leftover pid is not enough - Windows reuses them
    if pid != 0 && live.contains(&pid) {
        st["running"] = json!(true);
        st["pid"] = json!(pid);
        watch(pid); // a server started by an earlier ACECM gets its watcher back
    } else if pid != 0 {
        // dead, or the pid now belongs to something else: not our server
        forget_pid(&id, Some(pid));
    } else if !port_shared(profile) {
        // ⚠ only when the listener IS a dedicated server (NVIDIA Broadcast
        // sits on 8080 and made a stopped server look running)
        let owners: HashSet<u32> = procs::tcp_listen_pids(http as u16).into_iter().collect();
        if let Some(hit) = owners.intersection(&live).next() {
            st["running"] = json!(true);
            st["pid"] = json!(hit);
        }
    } else {
        st["ambiguous"] = json!(true);
    }
    if st["running"] == true {
        let c = reqwest::blocking::Client::builder().no_proxy().timeout(Duration::from_millis(350)).build().ok()
            .and_then(|c| c.get(format!("http://127.0.0.1:{http}/")).send().ok())
            .and_then(|r| r.text().ok()).and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("clients").cloned());
        // (the server's own page is gone since the December 2026 builds: its log
        // tells who came and went)
        st["clients"] = c.or_else(|| players_in_log(&profile_log(profile)).map(|n| json!(n))).unwrap_or(Value::Null);
    }
    let log = profile_log(profile);
    if let Ok(m) = std::fs::metadata(&log) {
        let age = m.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok())
            .map(|d| (d.as_secs_f64() * 10.0).round() / 10.0).unwrap_or(0.0);
        st["log_age"] = json!(age);
        st["log"] = json!(log.to_string_lossy());
    }
    st
}

pub fn port_clashes() -> Value {
    let mut out = Map::new();
    for key in ["tcp_port", "http_port"] {
        let mut seen: Vec<(i64, Vec<String>)> = vec![];
        for p in profiles::load() {
            let port = iv(&p, key, 0);
            let name = { let n = sv(&p, "name"); if n.is_empty() { "?".into() } else { n } };
            match seen.iter_mut().find(|(x, _)| *x == port) {
                Some(e) => e.1.push(name),
                None => seen.push((port, vec![name])),
            }
        }
        for (port, names) in seen {
            if port != 0 && names.len() > 1 {
                let e = out.entry(port.to_string()).or_insert(json!([]));
                for n in names {
                    if !e.as_array().unwrap().contains(&json!(n)) {
                        e.as_array_mut().unwrap().push(json!(n));
                    }
                }
            }
        }
    }
    Value::Object(out)
}

// ----------------------------------------------------------------- start --
static START_LOCK: Mutex<()> = Mutex::new(());
pub static STARTING: Mutex<Option<HashMap<String, Value>>> = Mutex::new(None);
pub static LAST_START: Mutex<Option<HashMap<String, Value>>> = Mutex::new(None);
/// port -> (claimed at, pid once launched)
static LAUNCHING: Mutex<Option<HashMap<i64, (Instant, u32)>>> = Mutex::new(None);
const STARTUP_GRACE: u64 = 45;

pub fn start_state() -> Value {
    let s = STARTING.lock().unwrap().clone().unwrap_or_default();
    let l = LAST_START.lock().unwrap().clone().unwrap_or_default();
    json!({"starting": s, "last_start": l})
}

/// One start at a time; see START_LOCK.
pub fn start(profile: &Value) -> Value {
    let id = sv(profile, "id");
    // ⚠ a panic in an earlier start poisons the lock: that is not "busy"
    let _g = match START_LOCK.try_lock() {
        Ok(g) => g,
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            let who = STARTING.lock().unwrap().as_ref().and_then(|m| m.values().next().cloned())
                .map(|v| sv(&v, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| "another server".into());
            return json!({"ok": false, "busy": true, "error": format!("{who} is already starting - wait for it to finish")});
        }
    };
    STARTING.lock().unwrap().get_or_insert_with(HashMap::new)
        .insert(id.clone(), json!({"at": now_secs(), "name": sv(profile, "name")}));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| start_inner(profile.clone())))
        .unwrap_or_else(|p| {
            let msg = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "panic".into());
            json!({"ok": false, "error": format!("the start failed unexpectedly: {msg}")})
        });
    STARTING.lock().unwrap().get_or_insert_with(HashMap::new).remove(&id);
    LAST_START.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, json!({
        "at": now_secs(), "ok": r.get("ok").and_then(|v| v.as_bool()).unwrap_or(false),
        "error": sv(&r, "error")}));
    r
}

/// Track names the SERVER's own archive can resolve.
fn server_track_names() -> Vec<String> {
    let pkg = trackdeploy::server_kspkg();
    let Some(e) = crate::kspkg::find_entry(&pkg, r"system\tracks.table").ok().flatten() else { return vec![] };
    let Ok(mut f) = std::fs::File::open(&pkg) else { return vec![] };
    let Ok(blob) = crate::kspkg::read_entry(&mut f, &e) else { return vec![] };
    tracktables::registered_names(&blob).map(|s| s.into_iter().collect()).unwrap_or_default()
}

fn is_freeroam(profile: &Value) -> bool {
    sv(profile, "game_mode").to_uppercase().ends_with("FREEROAM")
}

/// The profile with the track it really runs: free roam has its own map choice
/// ("" is Eifel) and leaves the race track alone.
fn with_real_track(mut profile: Value) -> Value {
    if is_freeroam(&profile) {
        let map = sv(&profile, "fr_map").trim().to_string();
        profile["custom_track"] = json!(map);
    }
    profile
}

/// Why this profile's custom track would fail, or "" if fine. ⚠ A name the
/// server cannot resolve is a crash ("Trying to load a message with an
/// empty path"), not an error - check first and say what is wrong.
fn custom_track_problem(profile: &Value) -> String {
    let name = sv(profile, "custom_track").trim().to_string();
    if name.is_empty() {
        return String::new();
    }
    let known = server_track_names();
    if known.is_empty() || known.contains(&name) {
        return String::new();
    }
    let first = name.split_whitespace().next().unwrap_or("").to_lowercase();
    let close = known.iter().find(|k| k.to_lowercase().contains(&first));
    format!("the server does not have a track called '{name}' - it would start and then die loading an empty path. Deploy it from Content first{}",
            close.map(|c| format!(" (its archive calls it '{c}')")).unwrap_or_default())
}

/// The event JSON for a deployed track, or "" for the stock index.
/// ⚠ driven by custom_track, never by the cosmetic track_label.
fn custom_event(profile: &Value) -> Option<Value> {
    let name = sv(profile, "custom_track").trim().to_string();
    if name.is_empty() {
        return None;
    }
    let folder = trackimport::track_map(false).get(&name).and_then(|v| v.as_str()).unwrap_or("").to_string();
    // a converted or built track names its own sessions
    if let Some(s) = crate::converttrack::decl_sessions(&folder).and_then(|l| l.into_iter().next()) {
        let mode = sv(profile, "game_mode");
        if let Some(ev) = crate::converttrack::event_for_mode(&s["event_names"], if mode.is_empty() { "PRACTICE" } else { &mode }) {
            return Some(json!({"track": name, "layout": s["layout"], "event_name": ev}));
        }
    }
    let layout = if folder.is_empty() { String::new() } else {
        trackdeploy::read_track_folder(&Path::new(&trackimport::tracks_dir()).join(&folder), None)
            .map(|t| t.layout).unwrap_or_default()
    };
    // ⚠ refuse rather than guess: a wrong layout resolves no containers
    if layout.is_empty() {
        return None;
    }
    Some(json!({"track": name, "layout": layout, "event_name": format!("{layout} Race")}))
}

fn enum_(prefix: &str, v: &str) -> String {
    let v = v.trim();
    if v.starts_with(prefix) { v.to_string() } else { format!("{prefix}{}", v.to_uppercase()) }
}

pub fn encode_blob(v: &Value) -> String {
    use std::io::Write;
    let j = profiles::py_dumps(v);
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = z.write_all(j.as_bytes());
    let comp = z.finish().unwrap_or_default();
    let mut raw = (j.len() as u32).to_be_bytes().to_vec();
    raw.extend(comp);
    base64::engine::general_purpose::STANDARD.encode(raw)
}

/// "weekend" or "race" for the modes that have a race, once the profile has a
/// length for it. ⚠ A profile without one is left as it was; the server
/// refuses it ("selected but required data is missing").
fn race_mode(profile: &Value) -> Option<&'static str> {
    if profile.get("race_duration").is_none_or(Value::is_null) {
        return None;
    }
    match sv(profile, "game_mode").to_uppercase().trim_start_matches("GAMEMODETYPE_") {
        "RACE_WEEKEND" => Some("weekend"),
        "INSTANT_RACE" => Some("race"),
        _ => None,
    }
}

/// Lengths and pit stop of a race, as the server's SimpleGameConfig has them.
/// Read from the server's code (December 2026):
///   - every length is in SECONDS; race_duration is laps with ..._LAPS
///   - ⚠ the pit stop is ONE window of pit_window seconds in the MIDDLE of the
///     race, worked out from race_duration as seconds: with laps it is nonsense.
///     A stop counts inside it, with fuel taken and all four tyres changed if
///     asked for. Whoever has none at the finish is DISQUALIFIED
///   - Kunos's launcher offers it from 20 minutes on; so does ACECM
fn race_config(p: &Value, mode: &str, when: &Value) -> Map<String, Value> {
    let secs = |k: &str, d: i64| iv(p, k, d).clamp(60, 86400);
    let mut c = Map::new();
    let mut session = |name: &str, secs: i64| {
        c.insert(format!("{name}_duration"), json!(secs));
        c.insert(format!("{name}_time_of_day"), when.clone());
        c.insert(format!("{name}_overtime_waiting_next_session"), json!(iv(p, "overtime_wait", 10)));
        c.insert(format!("{name}_max_wait_to_box"), json!(iv(p, "max_wait_to_box", 10)));
    };
    if mode == "weekend" {
        session("qualify", secs("qualify_duration", 600));
        session("warmup", secs("warmup_duration", 300));
    }
    let (laps, len) = (sv(p, "race_by") == "LAPS", secs("race_duration", 1200));
    session("race", if laps { iv(p, "race_laps", 10).clamp(1, 999) } else { len });
    c.insert("race_duration_type".into(), json!(if laps { "GameModeSelectionDuration_LAPS" } else { "GameModeSelectionDuration_TIME" }));
    if truthy(p.get("pit_stop")) && !laps && len >= 1200 {
        let yes = |k: &str| p.get(k).is_none_or(|v| truthy(Some(v)));
        c.insert("mandatory_pit_stop".into(), json!(true));
        c.insert("requires_tyre_change".into(), json!(yes("pit_tyres")));
        c.insert("requires_refuelling".into(), json!(yes("pit_refuel")));
        c.insert("pit_window".into(), json!(iv(p, "pit_window", 600).clamp(60, len)));
    }
    c
}

/// The race on the track that was picked. ⚠ track_index counts through the
/// practice list; the race list misses a track, so the same number is another
/// one there.
fn race_event(practice: &[Value], races: &[Value], idx: usize) -> Result<Value, String> {
    let Some(want) = practice.get(idx).or_else(|| practice.first()) else { return Err("events_practice.json lists no events".into()) };
    races.iter().find(|e| e["track"] == want["track"] && e["layout"] == want["layout"]).cloned()
        .ok_or_else(|| format!("{} {} has no race in EVO - pick another track", sv(want, "track"), sv(want, "layout")))
}

/// The two blobs the exe is launched with (start_vai_server.main).
pub fn build_blobs(profile: &Value) -> Result<(Value, Value), String> {
    let profile = &with_real_track(profile.clone());
    let game_mode = { let g = sv(profile, "game_mode"); if g.is_empty() { "PRACTICE".into() } else { g } };
    let freeroam = game_mode.to_uppercase().trim_start_matches("GAMEMODETYPE_") == "FREEROAM";
    let events_file = if freeroam { "events_freeroam.json" }
        else if game_mode.to_uppercase().contains("RACE") { "events_race_weekend.json" } else { "events_practice.json" };
    let evs = std::fs::read(content::catalog_path(events_file)).ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.get("events").and_then(|e| e.as_array()).cloned())
        .ok_or_else(|| format!("missing {events_file}"))?;
    // free roam has one event (the map); track_index points into the practice list
    let mut idx = if freeroam { 0 } else { iv(profile, "track_index", 0) };
    if idx < 0 || idx as usize >= evs.len() {
        idx = 0; // a stale index falls back visibly, it must not stop the server
    }
    if evs.is_empty() {
        return Err(format!("{events_file} lists no events"));
    }
    let map = if freeroam { sv(profile, "custom_track") } else { String::new() };
    let mut ev = if map.is_empty() { evs[idx as usize].clone() } else {
        crate::freeroam::find_event(&evs, &map).ok_or_else(|| format!("'{map}' is not set up for free roam on this server"))?
    };
    let race = race_mode(profile);
    if race.is_some() && sv(profile, "custom_track").trim().is_empty() {
        let practice = std::fs::read(content::catalog_path("events_practice.json")).ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.get("events").and_then(|e| e.as_array()).cloned()).ok_or("missing events_practice.json")?;
        ev = race_event(&practice, &evs, usize::try_from(iv(profile, "track_index", 0)).unwrap_or(0))?;
    }
    if let Some(c) = (!freeroam).then(|| custom_event(profile)).flatten() {
        if let (Some(e), Value::Object(w)) = (ev.as_object_mut(), c) {
            e.extend(w);
        }
    }
    let port = iv(profile, "tcp_port", 9700);
    let http = iv(profile, "http_port", 8080);
    let mut cars = servers::allowed_car_ids(profile);
    if cars.is_empty() {
        cars = std::fs::read(content::catalog_path("cars.json")).ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.get("cars").and_then(|c| c.as_array()).cloned()).unwrap_or_default()
            .iter().filter_map(|c| c.get("name").and_then(|v| v.as_str()).map(String::from))
            .filter(|n| n.contains("_mech_")).collect();
    }
    let mut handicap: HashMap<String, (i64, i64)> = HashMap::new();
    for item in sv(profile, "car_handicaps").split(',').filter(|s| !s.is_empty()) {
        let bits: Vec<&str> = item.split(':').collect();
        if let Some(c) = bits.first().map(|c| c.trim()).filter(|c| !c.is_empty()) {
            let g = |i: usize| bits.get(i).filter(|b| !b.is_empty()).and_then(|b| b.parse().ok()).unwrap_or(0);
            handicap.insert(c.to_string(), (g(1), g(2)));
        }
    }
    let f = |k: &str, d: f64| profile.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
    let cfg = json!({
        "server_tcp_listener_port": port, "server_udp_listener_port": port,
        "server_tcp_internal_port": ({ let x = iv(profile, "tcp_internal_port", 0); if x == 0 { port } else { x } }),
        "server_udp_internal_port": ({ let x = iv(profile, "udp_internal_port", 0); if x == 0 { port } else { x } }),
        "server_http_port": http,
        "server_name": ({ let n = sv(profile, "name"); if n.is_empty() { "ACECM server".into() } else { n } }),
        "max_players": iv(profile, "max_players", 90),
        "cycle": truthy(profile.get("cycle")),
        "allowed_cars_list_full": cars.iter().map(|c| { let h = handicap.get(c).copied().unwrap_or((0, 0));
            json!({"car_name": c, "ballast": h.0, "restrictor": h.1}) }).collect::<Vec<_>>(),
        "driver_password": sv(profile, "driver_password"),
        "spectator_password": sv(profile, "spectator_password"),
        "admin_password": sv(profile, "admin_password"),
        "type": enum_("MultiplayerServerListSessionType_", &{ let s = sv(profile, "session_type"); if s.is_empty() { "UNRANKED".into() } else { s } }),
        "tuning_type": ({ let t = sv(profile, "tuning"); if t.is_empty() { "TuningAllowed".into() } else { t } }),
        "pi_min": f("pi_min", 0.0), "pi_max": f("pi_max", 0.0),
        "entry_list_path": drivers::path_for_server(profile), "results_path": crate::results::path_for_server(profile),
        "entry_list_server_url": sv(profile, "entry_list_url"), "results_post_url": sv(profile, "results_post_url"),
    });
    let tl = match ev.get("track_length") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) if n.is_f64() => { let x = n.as_f64().unwrap(); if x.fract() == 0.0 { format!("{x:.1}") } else { n.to_string() } }
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Null) | None => "None".into(),
        Some(o) => o.to_string(),
    };
    let tod = |k: &str, d: i64| iv(profile, k, d);
    let season = json!({
        "game_type": enum_("GameModeType_", &game_mode),
        "event": {"track": ev.get("track").cloned().unwrap_or(json!("")), "layout": ev.get("layout").cloned().unwrap_or(json!("")),
                  "event_name": ev.get("event_name").cloned().unwrap_or(json!("")), "track_length": tl},
        "export_json": truthy(profile.get("export_json")),
        "game_config": {
            "practice_duration": tod("practice_duration", 9999),
            "practice_time_of_day": {"year": sane(profile.get("tod_year"), 2024, 2020, 2035),
                                     "month": sane(profile.get("tod_month"), 8, 1, 12),
                                     "day": sane(profile.get("tod_day"), 15, 1, 31),
                                     "hour": tod("tod_hour", 13), "minute": tod("tod_minute", 0),
                                     "second": tod("tod_second", 0), "time_multiplier": tod("time_mult", 0)},
            "practice_overtime_waiting_next_session": tod("overtime_wait", 10),
            "practice_max_wait_to_box": tod("max_wait_to_box", 10),
            // spelling is the exe's
            "enable_custom_penalities": truthy(profile.get("penalties")),
            "car_cut_tyres_out": tod("car_cut_tyres_out", 4),
            "warning_trigger_countdown": tod("warning_trigger_countdown", 3),
            "time_penalty_ms": tod("time_penalty_ms", 5000),
        },
        "weather_type": enum_("GameModeSelectionWeatherType_", &{ let w = sv(profile, "weather"); if w.is_empty() { "CLEAR".into() } else { w } }),
        "weather_behaviour": enum_("GameModeSelectionWeatherBehaviour_", &{ let w = sv(profile, "weather_behaviour"); if w.is_empty() { "STATIC".into() } else { w } }),
        "initial_grip": enum_("InitialGrip_", &{ let g = sv(profile, "grip"); if g.is_empty() { "OPTIMUM".into() } else { g } }),
    });
    let mut season = season;
    if let (Some(mode), Some(gc)) = (race, season.get_mut("game_config").and_then(|g| g.as_object_mut())) {
        let when = gc.get("practice_time_of_day").cloned().unwrap_or(json!({}));
        gc.extend(race_config(profile, mode, &when));
    }
    if freeroam {
        let spawns = ev.get("spawns").and_then(|x| x.as_array()).map_or(0, |a| a.len()) as i64;
        let pick = |k: &str, all: &[&str], d: &str| -> String {
            let v = sv(profile, k);
            all.iter().find(|a| a.eq_ignore_ascii_case(v.trim())).copied().unwrap_or(d).to_string()
        };
        if let Some(gc) = season.get_mut("game_config").and_then(|g| g.as_object_mut()) {
            let t = gc.get("practice_time_of_day").cloned().unwrap_or(json!({}));
            gc.insert("freeroam_time_of_day".into(), t);
            let place = iv(profile, "fr_spawn", 0).clamp(0, (spawns - 1).max(0)) as usize;
            let place = if map.is_empty() { place } else {
                crate::freeroam::place_number(&ev, place).ok_or_else(|| format!("the server has no start place for '{map}'"))?
            };
            gc.insert("freeroam_spawn_park".into(), json!(place));
            gc.insert("freeroam_experience".into(),
                json!(format!("FreeRoamExperience_{}", pick("fr_experience", &["Easy", "Realistic"], "Realistic"))));
            gc.insert("freeroam_traffic_quantity".into(),
                json!(format!("FreeRoamTrafficQuantity_{}", if !map.is_empty() && !crate::freeroam::has_traffic(&map) { "Off".into() }
                    else { pick("fr_traffic", &["Off", "Low", "Medium", "High"], "Medium") })));
            gc.insert("freeroam_traffic_mode".into(),
                json!(format!("FreeRoamTrafficMode_{}", pick("fr_traffic_mode", &["Standard", "Realistic"], "Standard"))));
            gc.insert("freeroam_enable_traffic_collisions".into(),
                json!(profile.get("fr_collisions").map_or(true, |v| truthy(Some(v)))));
        }
    }
    if let Some(p) = assist_preset(profile) {
        season["asssist_preset"] = p;
    }
    Ok((cfg, season))
}

/// The server's imposed assists (BuildSeasonDefinitionRequest f7, the exe's
/// own spelling), carrying only the damage rate: every on/off assist FREE and
/// stability control open, so drivers keep their own settings. None at 100 %
/// (no preset = the game's normal damage).
/// ⚠ Works from the Dec 2026 build on: older clients forced damage back to
/// 100 % in every multiplayer season (season_type == MultiPlayer), which is
/// why the earlier template patch never took effect online.
/// ⚠ damage_rate is OFFSET: shown % = (rate + 1) x 100, so 0 % = -1.0.
pub fn assist_preset(profile: &Value) -> Option<Value> {
    let pct = profile.get("damage_pct").and_then(|v| v.as_f64()).unwrap_or(100.0).round().clamp(0.0, 100.0);
    if pct >= 100.0 {
        return None;
    }
    let mut p = serde_json::Map::new();
    p.insert("type".into(), json!("AssistPresetListType_CUSTOM"));
    for f in ["automatic_gearbox", "automatic_clutch", "manual_ignition", "automatic_clutch_on_start",
              "automatic_pit_limiter", "automatic_drs", "automatic_blip", "automatic_lights",
              "automatic_wipers", "ideal_line", "standing_start_assist"] {
        p.insert(f.into(), json!("RacingSetting_FREE"));
    }
    p.insert("stability_control_min".into(), json!(0.0));
    p.insert("stability_control_max".into(), json!(1.0));
    p.insert("damage_rate".into(), json!(pct / 100.0 - 1.0));
    Some(Value::Object(p))
}

/// The free roam map's spawn towns, in the order freeroam_spawn_park indexes.
pub fn freeroam_spawns() -> Vec<String> {
    std::fs::read(content::catalog_path("events_freeroam.json")).ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.pointer("/events/0/spawns").and_then(|s| s.as_array()).cloned())
        .map(|a| a.iter().filter_map(|s| s.get("name").and_then(|n| n.as_str()).map(String::from)).collect())
        .unwrap_or_default()
}

/// Seconds since a launch claimed `port`, while the claim holds: for the
/// grace period, and after it for as long as that launch's server lives
/// (a slow server can take longer than the grace period to bind).
fn claimed(port: i64) -> Option<u64> {
    let (at, pid) = LAUNCHING.lock().unwrap().as_ref().and_then(|m| m.get(&port)).copied()?;
    let s = at.elapsed().as_secs();
    (s < STARTUP_GRACE || (pid != 0 && server_pids().contains(&pid))).then_some(s)
}

fn release(ports: &[i64]) {
    if let Some(m) = LAUNCHING.lock().unwrap().as_mut() {
        for p in ports {
            m.remove(p);
        }
    }
}

fn start_inner(profile: Value) -> Value {
    let mut profile = with_real_track(profile);
    let id = sv(&profile, "id");
    let mut bad = custom_track_problem(&profile);
    if !bad.is_empty() {
        // never hosted, or a game update wiped its rows: deploy THIS track
        // under the profile's name. (⚠ Not every installed one: 45 tracks
        // meant 45 rewrites of a server archive that grew to 1.4 GB.)
        let want = sv(&profile, "custom_track").trim().to_string();
        let named = trackimport::importable().into_iter().find(|t| t.get("ok") == Some(&json!(true))
            && sv(t, "display_name").trim().eq_ignore_ascii_case(&want)).map(|m| (sv(&m, "path"), sv(&m, "folder")));
        // (or by the name the player's own game has for the folder)
        let from = named.or_else(|| {
            let f = trackimport::track_map(false).get(&want).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let p = Path::new(&trackimport::tracks_dir()).join(&f);
            (!f.is_empty() && p.is_dir()).then(|| (p.to_string_lossy().into_owned(), f))
        });
        let mut why = Value::Null;
        if let Some((path, folder)) = from {
            why = trackdeploy::deploy_native(Path::new(&path), false, Some(&folder), Some(&want))["error"].clone();
        }
        bad = custom_track_problem(&profile);
        if !bad.is_empty() {
            return json!({"ok": false, "error": why.as_str().map(String::from).unwrap_or(bad)});
        }
    }
    let map = sv(&profile, "custom_track");
    let folder = trackimport::track_map(false).get(&map).and_then(|v| v.as_str()).unwrap_or("").to_string();
    if !map.is_empty() && trackdeploy::stale_on_server(&folder) {
        let r = trackdeploy::deploy_native(&Path::new(&trackimport::tracks_dir()).join(&folder), false, None, Some(&map));
        if r["ok"] != true {
            return json!({"ok": false, "error": format!("'{map}' has to be put on the server again: {}", sv(&r, "error"))});
        }
        logs::info(format!("'{map}' put on the server again, with its own session rows"));
    }
    if is_freeroam(&profile) && !map.is_empty() {
        let r = crate::freeroam::ensure(&map);
        if r["ok"] != true {
            return json!({"ok": false, "error": sv(&r, "error")});
        }
        if r["changed"] == true {
            logs::info(format!("'{map}' set up for free roam on the server: {}", r["spawns"]));
        }
    }
    let _ = autoshare::sync(&profile, true);
    let _ = splines::ship_for_profile(&profile);

    let tcp = iv(&profile, "tcp_port", 9700);
    let mut http = iv(&profile, "http_port", 8080);
    for port in [tcp, http] {
        if let Some(ago) = claimed(port) {
            return json!({"ok": false, "error": if ago < STARTUP_GRACE {
                format!("a server is already starting on port {port} ({ago}s ago) - wait for it to come up")
            } else {
                format!("a server ACECM started is still running on port {port} - stop it first")
            }});
        }
    }
    let rt = runtime();
    let live = server_pids();
    // ⚠ this profile's own server first: a slow one has not bound its ports yet
    let own = rt.get(&id).and_then(|r| r.get("pid")).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    if recorded_pid_usable(own, &live) {
        return json!({"ok": false, "error": format!("this server is already running (pid {own}) - stop it first")});
    }
    for other in profiles::load() {
        if sv(&other, "id") == id {
            continue;
        }
        let pid = rt.get(&sv(&other, "id")).and_then(|r| r.get("pid")).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        if pid != 0 && live.contains(&pid) && (iv(&other, "tcp_port", 0) == tcp || iv(&other, "http_port", 0) == http) {
            return json!({"ok": false, "error": format!("'{}' is already running on those ports (pid {pid}) - stop it first", sv(&other, "name"))});
        }
    }
    // the HTTP port is only the status page: when a NON-server owns it, move
    if port_busy(http) {
        let owners: HashSet<u32> = procs::tcp_listen_pids(http as u16).into_iter().collect();
        if !owners.is_empty() && owners.is_disjoint(&live) {
            let taken: HashSet<i64> = profiles::load().iter().map(|o| iv(o, "http_port", 0)).collect();
            if let Some(c) = (http + 1..http + 60).find(|c| !taken.contains(c) && *c != tcp && !port_busy(*c)) {
                profile["http_port"] = json!(c);
                http = c;
                let saved = upsert(&profile);
                if saved.get("id").is_some() {
                    profile = saved;
                }
            }
        }
    }
    for (label, port) in [("game", tcp), ("HTTP", http)] {
        if port_busy(port) {
            return json!({"ok": false, "error": format!("{label} port {port} is already in use - stop whatever is on it first (a server left running on these ports will spin and eat all memory)")});
        }
    }
    // Damage now travels in this server's own season blob (assist_preset).
    // The old route patched the shared practice/race templates in the server
    // archive; put them back to factory so no server inherits a leftover.
    let mut warning = String::new();
    if live.is_empty() && damage::status()["damage"].as_i64() != Some(100) {
        let r = damage::set_damage(100.0);
        if r["ok"] != true {
            warning = format!("could not restore the factory session templates: {}", r["error"].as_str().unwrap_or("unknown error"));
        }
    }
    if !warning.is_empty() {
        crate::logs::warn(format!("server start: {warning}"));
    }
    let exe = detect::find("server_exe", false);
    if exe.is_empty() || !Path::new(&exe).is_file() {
        return json!({"ok": false, "error": "dedicated server executable not found - set server_dir in Settings to the folder that holds AssettoCorsaEVOServer.exe"});
    }
    let (cfg, season) = match build_blobs(&profile) {
        Ok(b) => b,
        Err(e) => return json!({"ok": false, "error": e}),
    };
    // (this also keeps who was on: the start empties the log)
    match drivers::prepare(&profile) {
        Ok(w) if w.is_empty() => {}
        Ok(w) => {
            crate::logs::warn(format!("server start: {w}"));
            warning = [warning, w].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("; ");
        }
        Err(e) => return json!({"ok": false, "error": e}),
    }
    // claim the ports BEFORE launching: nothing listens for ~30 s
    LAUNCHING.lock().unwrap().get_or_insert_with(HashMap::new).extend([(tcp, (Instant::now(), 0)), (http, (Instant::now(), 0))]);
    let mut args = vec![format!("-serverconfig={}", encode_blob(&cfg)), format!("-seasondefinition={}", encode_blob(&season))];
    if truthy(profile.get("no_lobby")) {
        args.push("-no_lobby=true".into());
    }
    if truthy(profile.get("write_results")) {
        args.push("-write_server_results=true".into());
    }
    let srv = detect::effective_server_dir();
    let log = profile_log(&profile);
    if let Some(d) = log.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let pid = match launch_hidden_console(Path::new(&exe), &args, Path::new(&srv), &log) {
        Ok(p) => p,
        Err(e) => {
            release(&[tcp, http]);
            return json!({"ok": false, "error": format!("could not start the server: {e}")});
        }
    };
    if let Some(m) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        m.remove(&log); // a new log from here on
    }
    if let Some(m) = LAUNCHING.lock().unwrap().as_mut() {
        for p in [tcp, http] {
            if let Some(e) = m.get_mut(&p) {
                e.1 = pid;
            }
        }
    }
    // a CRT abort (0xC0000409) shows up within ~3 s - wait long enough to see it
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(6) {
        if !procs::alive(pid) {
            release(&[tcp, http]);
            let detail = std::fs::read(&log).map(|b| String::from_utf8_lossy(&b).trim().to_string()).unwrap_or_default();
            let tail: String = detail.chars().rev().take(800).collect::<Vec<_>>().into_iter().rev().collect();
            return json!({"ok": false, "error": "the dedicated server died right after start", "detail": tail});
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    bind_pid(&id, json!({"pid": pid, "started": now_secs(), "http_port": http}));
    lobby::write(&profile);
    watch(pid);
    let mut out = json!({"ok": true, "pid": pid});
    if !warning.is_empty() {
        out["warning"] = json!(warning);
    }
    // the router opens the ports itself when it can (no manual forwarding)
    if crate::upnp::enabled() {
        let r = crate::upnp::open_all(&upnp_ports(&profile), &format!("ACECM {}", sv(&profile, "name")));
        if r["ok"] != json!(true) {
            logs::warn(format!("upnp for {}: {}", sv(&profile, "name"), sv(&r, "error")));
        }
        out["upnp"] = r;
    }
    out
}

/// What a dedicated server needs reachable: the game port (TCP and UDP)
/// and the HTTP port the lobby checks.
fn upnp_ports(profile: &Value) -> Vec<(u16, &'static str)> {
    let tcp = iv(profile, "tcp_port", 9700) as u16;
    let http = iv(profile, "http_port", 8080) as u16;
    vec![(tcp, "TCP"), (tcp, "UDP"), (http, "TCP")]
}

static WATCHED: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

/// One memory watcher per live server pid.
fn watch(pid: u32) {
    if !WATCHED.lock().unwrap().get_or_insert_with(HashSet::new).insert(pid) {
        return;
    }
    // ⚠ a server we may not open (started elevated) stays in the set, or
    // every status poll would spawn a thread that exits at once
    if procs::Held::open(pid).is_none() {
        return;
    }
    std::thread::spawn(move || {
        watch_memory(pid);
        if let Some(s) = WATCHED.lock().unwrap().as_mut() {
            s.remove(&pid);
        }
    });
}

/// Commit limit in bytes: ACECM_SERVER_MEM_LIMIT_GB, else 12 GB, but at
/// most 3/4 of the RAM (never under 6 GB) - past that the PC is paging.
fn mem_limit(ram: Option<u64>, env: Option<f64>) -> u64 {
    const GB: u64 = 1 << 30;
    if let Some(g) = env.filter(|g| *g > 0.0) {
        return (g * GB as f64) as u64;
    }
    let cap = ram.map(|r| (r / 4 * 3).max(6 * GB)).unwrap_or(12 * GB);
    (12 * GB).min(cap)
}

/// ⚠ The backstop for every runaway cause we have not thought of: a healthy
/// server sits at 1-2 GB. Measured as COMMIT, not working set (the runaway
/// reserved ~120 GB; a working set is capped by RAM and stops growing), on
/// a held handle so the pid cannot be reused under us.
fn watch_memory(pid: u32) {
    let Some(h) = procs::Held::open(pid) else { return };
    let env = std::env::var("ACECM_SERVER_MEM_LIMIT_GB").ok().and_then(|v| v.parse::<f64>().ok());
    let limit = mem_limit(procs::physical_ram(), env);
    loop {
        std::thread::sleep(Duration::from_secs(5));
        if !h.alive() {
            return;
        }
        let Some(c) = h.commit() else { return };
        if c > limit {
            procs::kill(pid);
            let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
            crate::logs::warn(format!("KILLED runaway server pid {pid}: {:.1} GB committed, over the {:.1} GB limit", gb(c), gb(limit)));
            return;
        }
    }
}

/// CreateProcessW with a NEW HIDDEN console and stdout/stderr on `log`.
#[cfg(windows)]
pub fn launch_hidden_console(exe: &Path, args: &[String], cwd: &Path, log: &Path) -> Result<u32, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL,
                                                   FILE_SHARE_READ, FILE_SHARE_WRITE};
    use windows_sys::Win32::System::Threading::{CreateProcessW, CREATE_NEW_CONSOLE, CREATE_UNICODE_ENVIRONMENT,
                                                PROCESS_INFORMATION, STARTF_USESHOWWINDOW, STARTF_USESTDHANDLES, STARTUPINFOW};
    let w = |s: &std::ffi::OsStr| -> Vec<u16> { s.encode_wide().chain(Some(0)).collect() };
    unsafe {
        let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                                       lpSecurityDescriptor: std::ptr::null_mut(), bInheritHandle: 1 };
        let lp = w(log.as_os_str());
        let h = CreateFileW(lp.as_ptr(), GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa,
                            CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, std::ptr::null_mut());
        if h == INVALID_HANDLE_VALUE {
            return Err(format!("cannot open the server log {}", log.display()));
        }
        let mut cmd = format!("\"{}\"", exe.display());
        for a in args {
            cmd.push(' ');
            cmd.push_str(a); // base64 and -flag=value: no spaces or quotes
        }
        let mut cmdw: Vec<u16> = cmd.encode_utf16().chain(Some(0)).collect();
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        si.dwFlags = STARTF_USESHOWWINDOW | STARTF_USESTDHANDLES;
        si.wShowWindow = 0; // SW_HIDE
        si.hStdOutput = h;
        si.hStdError = h;
        si.hStdInput = std::ptr::null_mut();
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let cw = w(cwd.as_os_str());
        let exew = w(exe.as_os_str());
        let ok = CreateProcessW(exew.as_ptr(), cmdw.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 1,
                                CREATE_NEW_CONSOLE | CREATE_UNICODE_ENVIRONMENT, std::ptr::null(),
                                cw.as_ptr(), &si, &mut pi);
        CloseHandle(h);
        if ok == 0 {
            return Err(format!("CreateProcessW failed ({})", std::io::Error::last_os_error()));
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        procs::invalidate_snapshot();
        Ok(pi.dwProcessId)
    }
}

// ------------------------------------------------------------------ stop --
fn denied_msg(pids: &[u32]) -> String {
    let ids = pids.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ");
    format!("could not stop the server (PID {ids}). It was most likely started by an ACECM running as administrator, so this one has no rights over it. Restart ACECM as administrator and stop it again, or end AssettoCorsaEVOServer.exe in Task Manager (also as administrator).")
}

fn recorded_pid_usable(pid: u32, live: &HashSet<u32>) -> bool {
    pid != 0 && live.contains(&pid)
}

fn pid_on_port(port: i64) -> Option<u32> {
    let live = server_pids();
    procs::tcp_listen_pids(port as u16).into_iter().find(|p| live.contains(p))
}

/// Stop ONE profile's server, or every server when no id is given.
/// ⚠ Identify the process first: a per-server Stop used to kill them all.
pub fn stop(profile_id: &str) -> Value {
    if profile_id.is_empty() {
        let pids: Vec<u32> = server_pids().into_iter().collect();
        let stopped: Vec<u32> = pids.iter().copied().filter(|p| procs::kill(*p)).collect();
        let stuck: Vec<u32> = pids.iter().copied().filter(|p| !stopped.contains(p)).collect();
        if let Some(m) = LAUNCHING.lock().unwrap().as_mut() { m.clear(); }
        for p in profiles::load() {
            crate::upnp::close_all(&upnp_ports(&p));
        }
        if !stuck.is_empty() {
            return json!({"ok": false, "stopped": stopped, "scope": "all", "error": denied_msg(&stuck)});
        }
        return json!({"ok": true, "stopped": stopped, "scope": "all"});
    }
    let Some(prof) = profiles::load().into_iter().find(|p| sv(p, "id") == profile_id) else {
        return json!({"ok": false, "error": "no such profile"});
    };
    let rec = runtime().get(profile_id).cloned().unwrap_or(json!({}));
    let mut pid = rec.get("pid").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    // ⚠ the recorded pid only while it IS a server: Windows reuses pids
    if !recorded_pid_usable(pid, &server_pids()) {
        pid = pid_on_port(iv(&prof, "http_port", 8080)).unwrap_or(0);
    }
    if pid == 0 {
        return json!({"ok": false, "error": "could not tell which process is this server - it may have been started outside ACECM. Use Stop all, or close it from Task Manager"});
    }
    if !procs::kill(pid) {
        return json!({"ok": false, "stopped": [], "scope": prof.get("name").cloned().unwrap_or(Value::Null), "error": denied_msg(&[pid])});
    }
    forget_pid(profile_id, None);
    release(&[iv(&prof, "tcp_port", 9700), iv(&prof, "http_port", 8080)]);
    crate::upnp::close_all(&upnp_ports(&prof));
    json!({"ok": true, "stopped": [pid], "scope": prof.get("name").cloned().unwrap_or(Value::Null)})
}

// ------------------------------------------------------------------- log --
/// The end of a server's log, or only what is new since `since` bytes. A
/// log that got SMALLER was rotated or restarted: say so (reset) and send
/// the tail rather than splicing one run onto another.
pub fn log_tail(profile: &Value, lines: usize, since: u64) -> Value {
    use std::io::{Read, Seek, SeekFrom};
    let path = profile_log(profile);
    let Ok(mut f) = std::fs::File::open(&path) else {
        return json!({"lines": [], "error": "no log yet", "size": 0});
    };
    let size = f.seek(SeekFrom::End(0)).unwrap_or(0);
    let reset = since > size;
    let mut raw = vec![];
    if since > 0 && !reset {
        if since == size {
            return json!({"lines": [], "size": size, "reset": false});
        }
        let _ = f.seek(SeekFrom::Start(since));
    } else {
        let _ = f.seek(SeekFrom::Start(size.saturating_sub(200_000)));
    }
    let _ = f.read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw);
    // python str.splitlines (\n, \r\n, \r), dropping the vAI time spam
    let mut keep: Vec<String> = text.split_inclusive(['\n', '\r']).collect::<Vec<_>>()
        .join("").replace("\r\n", "\n").replace('\r', "\n").lines()
        .filter(|l| !l.contains("ServerWorldTime") && !drivers::private_line(l)).map(String::from).collect();
    if since == 0 || reset {
        let n = keep.len().saturating_sub(lines);
        keep = keep.split_off(n);
    }
    json!({"lines": keep, "size": size, "reset": reset || since == 0})
}

#[cfg(test)]
mod fix_tests {
    use super::*;

    fn decoded(blob: &str) -> Value {
        use std::io::Read;
        let raw = base64::engine::general_purpose::STANDARD.decode(blob).unwrap();
        let mut j = String::new();
        flate2::read::ZlibDecoder::new(&raw[4..]).read_to_string(&mut j).unwrap();
        assert_eq!(u32::from_be_bytes(raw[..4].try_into().unwrap()) as usize, j.len());
        serde_json::from_str(&j).unwrap()
    }

    #[test]
    fn a_race_and_its_pit_stop() {
        let when = json!({"hour": 13});
        let c = |p: Value, mode: &str| decoded(&encode_blob(&Value::Object(race_config(&p, mode, &when))));
        let r = c(json!({"race_duration": 3600, "pit_stop": true, "pit_window": 900, "pit_refuel": false, "qualify_duration": 720, "overtime_wait": 30}), "weekend");
        assert_eq!(r, json!({
            "qualify_duration": 720, "qualify_time_of_day": {"hour": 13}, "qualify_overtime_waiting_next_session": 30, "qualify_max_wait_to_box": 10,
            "warmup_duration": 300, "warmup_time_of_day": {"hour": 13}, "warmup_overtime_waiting_next_session": 30, "warmup_max_wait_to_box": 10,
            "race_duration": 3600, "race_time_of_day": {"hour": 13}, "race_overtime_waiting_next_session": 30, "race_max_wait_to_box": 10,
            "race_duration_type": "GameModeSelectionDuration_TIME",
            "mandatory_pit_stop": true, "requires_tyre_change": true, "requires_refuelling": false, "pit_window": 900}));
        // off, over laps, too short: no word of it
        for p in [json!({"race_duration": 3600, "pit_stop": false}), json!({"race_duration": 3600, "race_by": "LAPS", "pit_stop": true}), json!({"race_duration": 1199, "pit_stop": true})] {
            let r = c(p.clone(), "race");
            assert!(!r.as_object().unwrap().keys().any(|k| k.contains("pit_") || k.contains("requires") || k.contains("qualify") || k.contains("warmup")), "{p}: {r}");
        }
        assert_eq!(c(json!({"race_by": "LAPS", "race_laps": 0}), "race")["race_duration"], 1);
        // odd values stay inside the race
        assert_eq!(c(json!({"race_duration": "1500", "pit_stop": true, "pit_window": 99999}), "race")["pit_window"], 1500);
        assert_eq!(c(json!({"race_duration": -5, "pit_stop": true}), "race")["race_duration"], 60);
    }

    #[test]
    fn only_race_modes_with_a_length() {
        let m = |p: Value| race_mode(&p);
        assert_eq!(m(json!({"game_mode": "RACE_WEEKEND", "race_duration": 20})), Some("weekend"));
        assert_eq!(m(json!({"game_mode": "GameModeType_INSTANT_RACE", "race_duration": 20})), Some("race"));
        for p in [json!({"game_mode": "RACE_WEEKEND"}), json!({"game_mode": "RACE_WEEKEND", "race_duration": null}), json!({"game_mode": "PRACTICE", "race_duration": 20}), json!({"race_duration": 20})] {
            assert_eq!(m(p), None);
        }
    }

    #[test]
    fn the_race_is_on_the_track_that_was_picked() {
        let e = |t: &str, l: &str, n: &str| json!({"track": t, "layout": l, "event_name": n});
        let practice = [e("A", "GP", "GP Time Attack"), e("N", "Tour", "x"), e("O", "Int", "y")];
        let races = [e("A", "GP", "GP Race"), e("O", "Int", "Int Race")];
        assert_eq!(race_event(&practice, &races, 2).unwrap()["event_name"], "Int Race");
        assert_eq!(race_event(&practice, &races, 99).unwrap()["event_name"], "GP Race");
        assert!(race_event(&practice, &races, 1).unwrap_err().contains("N Tour"));
        assert!(race_event(&[], &races, 0).is_err());
    }

    /// ACECM_TEST_PROFILES=<a list of profiles>, ACECM_TEST_OUT=<file>: the
    /// start options of each, to compare two versions of ACECM.
    #[test]
    fn blobs_of_these_profiles() {
        let (Ok(p), Ok(o)) = (std::env::var("ACECM_TEST_PROFILES"), std::env::var("ACECM_TEST_OUT")) else { return };
        let l: Vec<Value> = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
        let out: Vec<String> = l.iter().map(|p| match build_blobs(p) {
            Ok((c, s)) => format!("{} {}", encode_blob(&c), encode_blob(&s)),
            Err(e) => format!("error: {e}"),
        }).collect();
        std::fs::write(o, out.join("\n")).unwrap();
    }

    #[test]
    fn players_are_counted_in_the_log() {
        let mut on = HashSet::new();
        note_players("[t] [server] [info] assigning pit slot 0 competitor_id 76a-1 car_number 1\n[t] assigning pit slot 1 competitor_id 76b-2 car_number 2\n", &mut on);
        assert_eq!(on.len(), 2);
        // back in the pits: the same one again
        note_players("[t] [server] [info] assigning pit slot 0 competitor_id 76a-1 car_number 1\n[t] Removing registered competitor 76b-2 car_number 2\n", &mut on);
        assert_eq!(on.len(), 1);
        note_players("[t] [server] [info] Alive connections: 0\n", &mut on);
        assert!(on.is_empty());
    }

    #[test]
    fn log_field_is_a_bare_file_name() {
        for ok in ["server_a.log", "my server.log", "x"] {
            assert!(bare_log_name(ok), "{ok}");
        }
        for bad in ["", "..", ".", "../x.log", r"..\x.log", r"C:\Windows\x.log", "C:x.log", "a/b.log", "x.log:ads", "a\u{1}b"] {
            assert!(!bare_log_name(bad), "{bad}");
        }
    }

    #[test]
    fn each_profile_gets_its_own_log() {
        let a = json!({"id": "srv1a", "log": "vai_server.log"});
        let b = json!({"id": "srv2b"});
        assert_eq!(log_name(&a), "server_srv1a.log");
        assert_eq!(log_name(&b), "server_srv2b.log");
        assert_eq!(log_name(&json!({"id": "x", "log": "mine.log"})), "mine.log");
        assert_eq!(log_name(&json!({"id": "x", "log": r"C:\x.log"})), "server_x.log");
        assert_eq!(default_log(r"..\a"), "server_a.log");
    }

    #[test]
    fn a_reused_pid_is_not_a_server() {
        let live: HashSet<u32> = [100, 200].into_iter().collect();
        assert!(recorded_pid_usable(100, &live));
        // alive or not, a pid that is not a dedicated server is never killed by Stop
        assert!(!recorded_pid_usable(std::process::id(), &live));
        assert!(!recorded_pid_usable(0, &live));
    }

    #[test]
    fn memory_limit_follows_ram() {
        const GB: u64 = 1 << 30;
        assert_eq!(mem_limit(Some(64 * GB), None), 12 * GB);
        assert_eq!(mem_limit(Some(16 * GB), None), 12 * GB);
        assert_eq!(mem_limit(Some(8 * GB), None), 6 * GB);
        assert_eq!(mem_limit(None, None), 12 * GB);
        assert_eq!(mem_limit(Some(8 * GB), Some(20.0)), 20 * GB);
    }
}
