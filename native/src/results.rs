//! Race results: reading what the dedicated server and the game write.
//!
//! What EVO writes (read from the server exe of 2026-12-17, its schemas and
//! the code around them):
//!   - at the end of a session the server writes one `ChampionshipResult_Session`
//!     as JSON (protobuf field names, every field, enums by name) to
//!     `<results_path>results_<YYYYMMDD_HHMMSS>_<type>.json`, the time in UTC,
//!     the type one of practice, qualify, warmup, race
//!   - ⚠ it puts NO separator after results_path, so the path must end in one
//!   - ⚠ only when the listing type is RANKED: for every other type it turns
//!     the season's leaderboard off and ends the session without a result
//!   - the switch -write_server_results alone writes nothing: it only makes a
//!     copy beside a POST, and with a path AND a POST URL the POST is empty
//!   - car_standings, driver_standings and time_standings run side by side, in
//!     finishing order; the time is the total of a race, else the best lap
//!   - a lap counts for the best lap when bit 2 of its flags is set
//! The game itself keeps the sessions you drove in <ACE>/Results: a
//! `SessionResults` message, JSON until the middle of 2026, then protobuf.
//!
//! ⚠ These files hold what strangers typed and may be cut short, huge or not
//! results at all. A release build aborts on a panic: nothing here indexes,
//! unwraps or trusts a length. A value that is not in the file is null.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde_json::{json, Map, Value};

use crate::{detect, gamesettings, paths, pb, profiles};

const MAX_FILE: u64 = 64 << 20;
const MAX_LIST: usize = 3000;
const MAX_DRIVERS: usize = 500;

fn no(e: impl Into<String>) -> Value {
    json!({"ok": false, "error": e.into()})
}

fn sv(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string()
}

fn truthy(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Bool(true))) || v.and_then(|x| x.as_f64()).is_some_and(|n| n != 0.0)
}

// -------------------------------------------------------- where they are --
pub fn safe(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').take(80).collect()
}

fn root() -> PathBuf {
    server_folder("results")
}

/// A folder of ACECM that its servers read or write. ⚠ The server opens the path
/// in the PC's own code page, so a user name with other letters needs another
/// place.
pub fn server_folder(name: &str) -> PathBuf {
    let d = paths::data().join(name);
    if d.to_string_lossy().is_ascii() {
        return d;
    }
    PathBuf::from(std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into())).join(crate::edition::ROOT).join(name)
}

/// The results_path a server is started with ("" = none): the folder typed in
/// its form, else ACECM's own when saving is on. Always ends in a separator.
pub fn path_for_server(profile: &Value) -> String {
    let own = sv(profile, "results_path").trim_matches('"').trim().to_string();
    let p = if !own.is_empty() {
        own
    } else if truthy(profile.get("write_results")) && sv(profile, "results_post_url").is_empty() && !safe(&sv(profile, "id")).is_empty() {
        root().join(safe(&sv(profile, "id"))).to_string_lossy().into_owned()
    } else {
        return String::new();
    };
    if p.ends_with(['\\', '/']) { p } else { p + "\\" }
}

struct Folder {
    key: String,
    dir: PathBuf,
    /// a folder of the game itself: read, never changed
    game: bool,
    server: String,
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

fn folders() -> Vec<Folder> {
    let mut out = vec![Folder { key: "game".into(), dir: Path::new(&gamesettings::settings_dir()).join("Results"), game: true, server: String::new() }];
    let profs = profiles::load();
    let mut roots = vec![root()];
    if roots[0] != paths::data().join("results") {
        roots.push(paths::data().join("results"));
    }
    for (i, r) in roots.iter().enumerate() {
        for e in std::fs::read_dir(r).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n != safe(&n) || !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let server = profs.iter().find(|p| safe(&sv(p, "id")) == n).map(|p| sv(p, "name")).unwrap_or_default();
            out.push(Folder { key: format!("s{i}-{n}"), dir: e.path(), game: false, server });
        }
    }
    for p in &profs {
        let own = sv(p, "results_path");
        let d = path_for_server(p);
        // a network folder that does not answer would hold up the page
        if own.is_empty() || crate::api::is_unc(&d) {
            continue;
        }
        let dir = if Path::new(&d).is_absolute() { PathBuf::from(&d) } else { Path::new(&detect::effective_server_dir()).join(&d) };
        let key = format!("p-{:016x}", fnv(&dir.to_string_lossy().to_lowercase()));
        if !out.iter().any(|f| f.key == key || f.dir == dir) {
            out.push(Folder { key, dir, game: false, server: sv(p, "name") });
        }
    }
    out
}

fn is_result(name: &str, game: bool) -> bool {
    let n = name.to_lowercase();
    if game { n.ends_with(".sessionresults") || n.ends_with(".sessionresults.json") } else { n.starts_with("results_") && n.ends_with(".json") }
}

/// "<folder key>/<file name>" -> the folder and the file in it. ⚠ The id comes
/// from the page: only a bare name of a results file, in a folder we list.
fn locate(id: &str) -> Option<(Folder, PathBuf)> {
    let (key, name) = id.split_once('/')?;
    if name.is_empty() || name.len() > 200 || name.contains(['/', '\\', ':', '\0']) || name.contains("..") {
        return None;
    }
    let f = folders().into_iter().find(|f| f.key == key)?;
    if !is_result(name, f.game) {
        return None;
    }
    let p = f.dir.join(name);
    std::fs::symlink_metadata(&p).ok().filter(|m| m.is_file())?;
    Some((f, p))
}

// ------------------------------------------------------------ the reader --
/// A name as it can be shown: no control, direction or icon characters.
pub fn clean(s: &str, max: usize) -> String {
    let t: String = s.chars().filter(|c| {
        let u = *c as u32;
        !(c.is_control() || (0xe000..0xf900).contains(&u) || (0x200b..=0x200f).contains(&u) || (0x202a..=0x202e).contains(&u)
            || (0x2060..=0x206f).contains(&u) || u == 0xfeff || u == 0xfffd)
    }).take(max).collect();
    t.trim().to_string()
}

/// A field by its protobuf name, or the way other JSON writers spell it.
fn g<'a>(v: &'a Value, k: &str) -> &'a Value {
    if let Some(x) = v.get(k) {
        return x;
    }
    let mut up = false;
    let camel: String = k.chars().filter_map(|c| if c == '_' { up = true; None } else if up { up = false; Some(c.to_ascii_uppercase()) } else { Some(c) }).collect();
    v.get(&camel).unwrap_or(&Value::Null)
}

fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    g(v, k).as_array().map(|a| a.as_slice()).unwrap_or(&[])
}

fn int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// A time in ms; 0 and the "no time yet" value are none.
fn ms(v: &Value) -> Option<i64> {
    int(v).filter(|t| *t > 0 && *t < i32::MAX as i64)
}

/// {"a": "123", "b": "456"} -> "7b-1c8"; "" when there is none.
fn guid(v: &Value) -> String {
    let p = |k: &str| match g(v, k) {
        Value::String(s) => s.trim().parse::<u64>().unwrap_or(0),
        Value::Number(n) => n.as_u64().unwrap_or(0),
        _ => 0,
    };
    let (a, b) = (p("a"), p("b"));
    if a == 0 && b == 0 { String::new() } else { format!("{a:x}-{b:x}") }
}

/// "01:23.466", "01:02:03.400" -> ms
fn clock(s: &str) -> Option<i64> {
    let mut t = 0f64;
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    for p in parts {
        let x: f64 = p.parse().ok().filter(|x: &f64| x.is_finite() && *x >= 0.0)?;
        t = t * 60.0 + x;
    }
    let m = (t * 1000.0).round();
    (m > 0.0 && m < 1e10).then_some(m as i64)
}

fn kind_of(s: &str) -> &'static str {
    let s = s.to_lowercase();
    // ("Race Weekend" is an event, its sessions are named one by one)
    if s.contains("quali") { "qualifying" } else if s.contains("warm") { "warmup" } else if s.contains("race") { "race" }
        else if s.contains("practice") { "practice" } else { "other" }
}

/// Positions, gaps and the fastest lap, from rows already in finishing order.
fn finish(mut rows: Vec<Map<String, Value>>, race: bool) -> Vec<Value> {
    let n = |r: &Map<String, Value>, k: &str| r.get(k).and_then(|v| v.as_i64());
    let fastest = rows.iter().filter_map(|r| n(r, "best")).min();
    let lead = rows.first().map(|r| (n(r, "laps"), n(r, if race { "total" } else { "best" })));
    for (i, r) in rows.iter_mut().enumerate() {
        r.insert("pos".into(), json!(i + 1));
        r.insert("fastest".into(), json!(fastest.is_some() && n(r, "best") == fastest));
        let (mut gap, mut behind) = (None, None);
        if let Some((laps, time)) = lead.filter(|_| i > 0) {
            behind = laps.zip(n(r, "laps")).map(|(a, b)| a - b).filter(|d| race && *d > 0);
            if behind.is_none() {
                gap = time.zip(n(r, if race { "total" } else { "best" })).map(|(a, b)| b - a).filter(|d| *d >= 0);
            }
        }
        r.insert("gap".into(), json!(gap));
        r.insert("laps_behind".into(), json!(behind));
    }
    rows.into_iter().map(Value::Object).collect()
}

fn full_name(first: &str, last: &str, nick: &str) -> String {
    let n = clean(&format!("{} {}", clean(first, 60), clean(last, 60)), 80);
    if n.is_empty() { clean(nick, 80) } else { n }
}

/// What a penalty is, in the words the page knows.
fn penalty_word(t: &str) -> &'static str {
    match t.trim_start_matches("PenaltyType_") {
        "Warning" => "warning",
        "Time_Penalty_Seconds" => "time",
        "Drive_Through" => "drive_through",
        "Stop_And_Go" => "stop_go",
        "Disqualification" => "dsq",
        "Remove_Best_Laptime" | "InvalidNextLap" | "InvalidLap" => "lap_lost",
        _ => "other",
    }
}

/// The server's file: one ChampionshipResult_Session.
fn from_server(v: &Value) -> Result<Value, String> {
    // (the same session inside the message that carries it)
    let v = if g(v, "session").is_object() { g(v, "session") } else { arr(v, "sessions").first().unwrap_or(v) };
    if !["car_standings", "drivers", "laps", "session_type"].iter().any(|k| !g(v, k).is_null()) {
        return Err("this is not a results file".into());
    }
    let kind = match g(v, "session_type") {
        Value::String(s) => kind_of(s),
        Value::Number(n) => match n.as_i64() { Some(0) => "practice", Some(1) => "qualifying", Some(2) => "warmup", Some(3) => "race", _ => "other" },
        _ => kind_of(g(v, "session_name").as_str().unwrap_or("")),
    };
    let race = kind == "race";
    let drivers: HashMap<String, &Value> = arr(v, "drivers").iter().map(|d| (guid(g(d, "guid")), d)).collect();
    let cars: HashMap<String, &Value> = arr(v, "cars").iter().map(|c| (guid(g(c, "car_id")), c)).collect();
    let mut laps: HashMap<String, Vec<&Value>> = HashMap::new();
    for l in arr(v, "laps") {
        laps.entry(guid(g(l, "car_key"))).or_default().push(l);
    }
    let mut pens: HashMap<String, Vec<Value>> = HashMap::new();
    for l in arr(g(v, "penalty_collection"), "session_penalties") {
        for (key, served) in [("pending_penalties", false), ("cleared_penalties", true)] {
            for p in arr(l, key).iter().take(200) {
                let d = g(p, "penalty_data");
                let what = match g(d, "type") {
                    Value::String(s) => penalty_word(s),
                    Value::Number(n) => match n.as_i64() {
                        Some(0) => "warning", Some(6) => "time", Some(9) => "drive_through", Some(10) => "stop_go",
                        Some(250) => "dsq", Some(3 | 11 | 12) => "lap_lost", _ => "other" },
                    _ => "other",
                };
                pens.entry(guid(g(l, "car_id"))).or_default().push(json!({"what": what, "ms": ms(g(d, "penalty_time_ms")), "served": served}));
            }
        }
    }
    let (who, times) = (arr(v, "driver_standings"), arr(v, "time_standings"));
    let mut rows = vec![];
    for (i, s) in arr(v, "car_standings").iter().take(MAX_DRIVERS).enumerate() {
        let car = guid(g(s, "car_id"));
        let mine = laps.get(&car).map(|l| l.as_slice()).unwrap_or(&[]);
        let mut id = who.get(i).map(guid).unwrap_or_default();
        if id.is_empty() {
            id = mine.last().map(|l| guid(g(l, "driver_key"))).unwrap_or_default();
        }
        let d = drivers.get(&id).copied().unwrap_or(&Value::Null);
        let c = cars.get(&car).copied().unwrap_or(&Value::Null);
        let time = times.get(i).and_then(ms);
        let best = mine.iter().filter(|l| int(g(l, "flags")).unwrap_or(0) & 2 != 0).filter_map(|l| ms(g(l, "time"))).min();
        let pen = pens.remove(&car).unwrap_or_default();
        let mut r = Map::new();
        r.insert("id".into(), json!(id));
        r.insert("name".into(), json!(full_name(&sv(d, "first_name"), &sv(d, "last_name"), &sv(d, "nickname"))));
        r.insert("player_id".into(), json!(clean(&sv(d, "player_id"), 80)));
        r.insert("team".into(), json!(""));
        r.insert("car".into(), json!(clean(g(c, "model_displayname").as_str().unwrap_or(""), 80)));
        r.insert("number".into(), json!(int(g(c, "race_number")).filter(|n| *n > 0)));
        r.insert("laps".into(), json!(g(v, "laps").is_array().then_some(mine.len())));
        r.insert("best".into(), json!(if race { best } else { best.or(time) }));
        r.insert("total".into(), json!(time.filter(|_| race)));
        r.insert("dsq".into(), json!(pen.iter().any(|p| p["what"] == "dsq")));
        r.insert("penalties".into(), Value::Array(pen));
        rows.push(r);
    }
    Ok(json!({
        "track": clean(g(v, "track_name").as_str().unwrap_or(""), 80), "layout": clean(g(v, "track_layout_name").as_str().unwrap_or(""), 80),
        "type": kind, "session": clean(g(v, "session_name").as_str().unwrap_or(""), 60),
        "server": clean(g(v, "server_name").as_str().unwrap_or(""), 120),
        "completed": g(v, "is_completed").as_bool(), "drivers": finish(rows, race),
    }))
}

/// A SessionResults message under the names its JSON form has.
fn session_results(b: &[u8]) -> Result<Value, String> {
    let bad = || "this file is damaged or not complete".to_string();
    let text = |f: &pb::Field| Value::String(String::from_utf8_lossy(f.val.bytes()).into_owned());
    let num = |f: &pb::Field| match f.val { pb::Val::Int(n) => n, _ => 0 };
    let mut out = Map::new();
    let mut drivers = vec![];
    for f in pb::walk(b).map_err(|_| bad())? {
        let k = match f.num { 1 => "season", 2 => "event", 3 => "session", 4 => "track", 5 => "layout", 10 => "drivers", _ => continue };
        if f.wire != 2 {
            return Err(bad());
        }
        if k != "drivers" {
            out.insert(k.into(), text(&f));
            continue;
        }
        let mut d = Map::new();
        for x in pb::walk(f.val.bytes()).map_err(|_| bad())? {
            match (x.num, x.wire) {
                (1, 2) => {
                    let mut id = json!({"a": 0u64, "b": 0u64});
                    for y in pb::walk(x.val.bytes()).map_err(|_| bad())? {
                        match y.num { 1 => id["a"] = json!(num(&y)), 2 => id["b"] = json!(num(&y)), _ => {} }
                    }
                    d.insert("driver_id".into(), id);
                }
                (11, 2) => { d.insert("driver_name".into(), text(&x)); }
                (12, 2) => { d.insert("driver_surname".into(), text(&x)); }
                (14, 2) => { d.insert("team".into(), text(&x)); }
                (16, 2) => { d.insert("car_name".into(), text(&x)); }
                (17, 0) => { d.insert("car_number".into(), json!(num(&x) as i32)); }
                (100, 0) => { d.insert("laps".into(), json!(num(&x) as i32)); }
                (102, 2) => { d.insert("best_lap".into(), text(&x)); }
                (103, 2) => { d.insert("total_time".into(), text(&x)); }
                (111, 2) => { d.insert("high_penalty".into(), text(&x)); }
                _ => {}
            }
        }
        // (protobuf leaves a 0 out)
        d.entry("laps").or_insert(json!(0));
        drivers.push(Value::Object(d));
    }
    if drivers.is_empty() && out.is_empty() {
        return Err(bad());
    }
    out.insert("drivers".into(), Value::Array(drivers));
    Ok(Value::Object(out))
}

/// The game's own file: a SessionResults.
fn from_game(v: &Value, file: &str) -> Result<Value, String> {
    if !g(v, "drivers").is_array() && g(v, "session").is_null() {
        return Err("this is not a results file".into());
    }
    let kind = match kind_of(&sv(v, "session")) { "other" => kind_of(file), k => k };
    let race = kind == "race";
    let mut rows = vec![];
    for d in arr(v, "drivers").iter().take(MAX_DRIVERS) {
        let hp = sv(d, "high_penalty");
        let secs = hp.strip_prefix('+').and_then(|s| s.strip_suffix('s')).and_then(|s| s.trim().parse::<f64>().ok()).filter(|s| *s > 0.0 && *s < 1e6);
        let pen = match hp.as_str() {
            "" => vec![],
            "DSQ" => vec![json!({"what": "dsq", "ms": null, "served": null})],
            "DT" => vec![json!({"what": "drive_through", "ms": null, "served": null})],
            _ => vec![json!({"what": if secs.is_some() { "time" } else { "other" }, "ms": secs.map(|s| (s * 1000.0) as i64), "served": null})],
        };
        let mut r = Map::new();
        r.insert("id".into(), json!(guid(g(d, "driver_id"))));
        r.insert("name".into(), json!(full_name(&sv(d, "driver_name"), &sv(d, "driver_surname"), "")));
        r.insert("player_id".into(), json!(""));
        r.insert("team".into(), json!(clean(&sv(d, "team"), 60)));
        r.insert("car".into(), json!(clean(&sv(d, "car_name"), 80)));
        r.insert("number".into(), json!(int(g(d, "car_number")).filter(|n| *n > 0)));
        r.insert("laps".into(), json!(int(g(d, "laps")).filter(|n| *n >= 0)));
        r.insert("best".into(), json!(clock(&sv(d, "best_lap"))));
        r.insert("total".into(), json!(clock(&sv(d, "total_time")).filter(|_| race)));
        r.insert("dsq".into(), json!(hp == "DSQ"));
        r.insert("penalties".into(), Value::Array(pen));
        rows.push(r);
    }
    let mp = file.to_uppercase().contains("_MP");
    Ok(json!({
        "track": clean(&sv(v, "track"), 80), "layout": clean(&sv(v, "layout"), 80), "type": kind, "session": clean(&sv(v, "session"), 60),
        "server": if mp { clean(&sv(v, "season"), 120) } else { String::new() }, "single": !mp,
        "completed": null, "drivers": finish(rows, race),
    }))
}

/// When the session ended, in seconds since 1970. The server names its files
/// in UTC, the game in this PC's time.
fn when(file: &str, game: bool, m: Option<SystemTime>) -> Option<i64> {
    use chrono::{NaiveDate, TimeZone};
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let named = (|| {
        let mut it = file.trim_start_matches(|c: char| !c.is_ascii_digit()).split(['_', '-', '.']);
        let (d, t) = (it.next()?, it.next()?);
        if !digits(d) || !digits(t) || t.len() < 4 || (d.len() != 8 && d.len() != 6) {
            return None;
        }
        let two = |s: &str, i: usize| s.get(i..i + 2).and_then(|x| x.parse::<u32>().ok());
        let (y, d) = if d.len() == 8 { (d.get(..4)?.parse::<i32>().ok()?, d.get(4..)?) } else { (2000 + two(d, 0)? as i32, d.get(2..)?) };
        let t = NaiveDate::from_ymd_opt(y, two(d, 0)?, two(d, 2)?)?.and_hms_opt(two(t, 0)?, two(t, 2)?, two(t, 4).unwrap_or(0))?;
        if game { chrono::Local.from_local_datetime(&t).earliest().map(|x| x.timestamp()) } else { Some(t.and_utc().timestamp()) }
    })();
    named.or_else(|| m?.duration_since(SystemTime::UNIX_EPOCH).ok().map(|d| d.as_secs() as i64))
}

fn parse(b: &[u8], file: &str, game: bool) -> Result<Value, String> {
    if game && !file.to_lowercase().ends_with(".json") {
        return from_game(&session_results(b)?, file);
    }
    let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b);
    // (names are UTF-8; one broken letter must not cost the whole file)
    let v: Value = serde_json::from_str(&String::from_utf8_lossy(b)).map_err(|_| "this file is damaged or not complete".to_string())?;
    if game { from_game(&v, file) } else { from_server(&v) }
}

type Key = (u64, Option<SystemTime>);
static CACHE: Mutex<Option<HashMap<PathBuf, (Key, Result<Value, String>)>>> = Mutex::new(None);

/// One file, read once while it is unchanged.
fn load(p: &Path, game: bool) -> Result<Value, String> {
    let m = std::fs::metadata(p).map_err(|_| "the file is gone".to_string())?;
    let key: Key = (m.len(), m.modified().ok());
    if let Ok(c) = CACHE.lock() {
        if let Some((k, v)) = c.as_ref().and_then(|c| c.get(p)) {
            if *k == key {
                return v.clone();
            }
        }
    }
    let file = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let v = if m.len() > MAX_FILE {
        Err("this is not a results file".into())
    } else {
        std::fs::read(p).map_err(|e| e.to_string()).and_then(|b| parse(&b, &file, game)).map(|mut v| {
            v["at"] = json!(when(&file, game, key.1));
            v
        })
    };
    if let Ok(mut c) = CACHE.lock() {
        c.get_or_insert_with(HashMap::new).insert(p.to_path_buf(), (key, v.clone()));
    }
    v
}

/// A session by its id, as the championships keep it.
pub fn session(id: &str) -> Result<Value, String> {
    let (f, p) = locate(id).ok_or("these results are gone")?;
    let mut v = load(&p, f.game)?;
    v["id"] = json!(id);
    v["source"] = json!(if f.game { "game" } else { "server" });
    v["file"] = json!(p.to_string_lossy());
    if sv(&v, "server").is_empty() && !f.game {
        v["server"] = json!(f.server);
    }
    Ok(v)
}

pub fn exists(id: &str) -> bool {
    locate(id).is_some()
}

// --------------------------------------------------------------- the API --
/// GET /api/results
pub fn list() -> Value {
    let mut files: Vec<(String, PathBuf, bool, String, SystemTime)> = vec![];
    for f in folders() {
        for e in std::fs::read_dir(&f.dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let Some(m) = e.metadata().ok().filter(|m| m.is_file() && is_result(&n, f.game)) else { continue };
            files.push((format!("{}/{n}", f.key), e.path(), f.game, f.server.clone(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
        }
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.4));
    let left_out = files.len().saturating_sub(MAX_LIST);
    files.truncate(MAX_LIST);
    if let Ok(mut c) = CACHE.lock() {
        let keep: std::collections::HashSet<&PathBuf> = files.iter().map(|f| &f.1).collect();
        if let Some(c) = c.as_mut() {
            c.retain(|k, _| keep.contains(k));
        }
    }
    let mut out: Vec<Value> = files.iter().filter_map(|(id, p, game, server, changed)| {
        let file = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let source = if *game { "game" } else { "server" };
        match load(p, *game) {
            Ok(v) => {
                let d = v["drivers"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
                let first = d.first().filter(|r| !r["total"].is_null() || !r["best"].is_null());
                Some(json!({"id": id, "source": source, "file": file, "at": v["at"], "track": v["track"], "layout": v["layout"], "type": v["type"],
                    "session": v["session"], "server": if sv(&v, "server").is_empty() { json!(server) } else { v["server"].clone() }, "single": v["single"] == true,
                    "count": d.len(), "first": first.map(|r| r["name"].clone())}))
            }
            // the server may be writing it this moment
            Err(_) if changed.elapsed().is_ok_and(|a| a.as_secs() < 10) => None,
            Err(e) => Some(json!({"id": id, "source": source, "file": file, "at": when(&file, *game, Some(*changed)), "server": server, "bad": e})),
        }
    }).collect();
    out.sort_by_key(|v| std::cmp::Reverse(v["at"].as_i64().unwrap_or(0)));
    let servers: Vec<Value> = profiles::load().iter().map(|p| {
        let dir = path_for_server(p);
        json!({"id": p["id"], "name": sv(p, "name"), "on": truthy(p.get("write_results")) || !dir.is_empty(), "ranked": sv(p, "session_type") == "RANKED",
               "post": !sv(p, "results_post_url").is_empty(), "network": crate::api::is_unc(&dir), "dir": dir})
    }).collect();
    json!({"ok": true, "sessions": out, "left_out": left_out, "servers": servers})
}

/// GET /api/results/session
pub fn one(id: &str) -> Value {
    match session(id) {
        Ok(mut v) => {
            for d in v["drivers"].as_array_mut().into_iter().flatten().filter_map(|d| d.as_object_mut()) {
                d.shift_remove("player_id");
            }
            json!({"ok": true, "session": v})
        }
        Err(e) => no(e),
    }
}

/// POST /api/results/delete {id}: only what a server wrote.
pub fn delete(id: &str) -> Value {
    let Some((f, p)) = locate(id) else { return no("these results are gone") };
    if f.game {
        return no("this file belongs to the game");
    }
    match std::fs::remove_file(&p) {
        Ok(()) => {
            crate::logs::info(format!("results: deleted {}", p.display()));
            json!({"ok": true})
        }
        Err(e) => no(e.to_string()),
    }
}

/// POST /api/results/server {id, on}: a server's switch. ⚠ On also lists it as
/// Ranked, EVO writes no results otherwise (see above).
pub fn set_server(id: &str, on: bool) -> Value {
    if id.is_empty() || !profiles::load().iter().any(|p| sv(p, "id") == id) {
        return no("no such server");
    }
    let mut p = json!({"id": id, "write_results": on});
    if on {
        p["session_type"] = json!("RANKED");
    } else {
        // a folder in the form would keep it on
        p["results_path"] = json!("");
    }
    let r = crate::serverproc::upsert(&p);
    if r["ok"] == false { r } else { json!({"ok": true}) }
}

// -------------------------------------------------------- tables to take --
pub struct Csv {
    sep: char,
    out: String,
}

impl Csv {
    /// "sep": ";" for the languages whose spreadsheets want it.
    pub fn new(body: &Value) -> Csv {
        // (the mark tells Excel that it is UTF-8)
        Csv { sep: if body["sep"] == ";" { ';' } else { ',' }, out: "\u{feff}".into() }
    }

    /// ⚠ A name that starts like a formula would be run by a spreadsheet.
    pub fn cell(sep: char, s: &str) -> String {
        let number = s.replace(',', ".").parse::<f64>().is_ok();
        let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) && !number { format!("'{s}") } else { s.to_string() };
        if s.contains(['"', '\n', '\r', ',', ';']) || s.contains(sep) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
    }

    pub fn row<S: AsRef<str>>(&mut self, cells: &[S]) {
        let line: Vec<String> = cells.iter().map(|c| Self::cell(self.sep, c.as_ref())).collect();
        self.out += &line.join(&self.sep.to_string());
        self.out += "\r\n";
    }

    pub fn number(&self, n: f64) -> String {
        let s = points(n);
        if self.sep == ';' { s.replace('.', ",") } else { s }
    }

    pub fn done(self) -> String {
        self.out
    }
}

/// 25, 12.5
pub fn points(n: f64) -> String {
    let n = (n * 100.0).round() / 100.0;
    if n == 0.0 { "0".into() } else { n.to_string() }
}

pub fn lap_time(ms: i64) -> String {
    let (h, m, s) = (ms / 3_600_000, ms / 60_000 % 60, ms % 60_000);
    let tail = format!("{:02}.{:03}", s / 1000, s % 1000);
    if h > 0 { format!("{h}:{m:02}:{tail}") } else { format!("{m}:{tail}") }
}

/// A column title in the language of the page.
pub fn label(body: &Value, k: &str, english: &str) -> String {
    body["labels"][k].as_str().filter(|s| !s.is_empty()).unwrap_or(english).chars().take(60).collect()
}

pub fn file_name(parts: &[&str], ext: &str) -> String {
    let s: String = parts.iter().filter(|p| !p.is_empty()).map(|p| p.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).take(50).collect::<String>())
        .collect::<Vec<_>>().join("_");
    format!("{}.{ext}", if s.is_empty() { "results" } else { &s })
}

fn day(at: &Value) -> String {
    use chrono::TimeZone;
    at.as_i64().and_then(|t| chrono::Local.timestamp_opt(t, 0).earliest()).map(|t| t.format("%Y-%m-%d_%H-%M").to_string()).unwrap_or_default()
}

/// POST /api/results/export {id, kind: csv | json, ids, labels, sep}
pub fn export(body: &Value) -> Value {
    let mut v = match session(&sv(body, "id")) { Ok(v) => v, Err(e) => return no(e) };
    let ids = body["ids"] == true;
    let name = |ext: &str| file_name(&[&day(&v["at"]), &sv(&v, "track"), &sv(&v, "type")], ext);
    if body["kind"] == "json" {
        let file = name("json");
        if let Some(o) = v.as_object_mut() {
            // (where it lies on this PC is nobody's business)
            o.shift_remove("file");
            o.shift_remove("id");
        }
        for d in v["drivers"].as_array_mut().into_iter().flatten().filter_map(|d| d.as_object_mut()).filter(|_| !ids) {
            d.shift_remove("id");
            d.shift_remove("player_id");
        }
        return json!({"ok": true, "name": file, "text": serde_json::to_string_pretty(&v).unwrap_or_default()});
    }
    let mut c = Csv::new(body);
    let mut head = vec![label(body, "pos", "Position"), label(body, "driver", "Driver"), label(body, "car", "Car"), label(body, "laps", "Laps"),
        label(body, "best", "Best lap"), label(body, "total", "Total time"), label(body, "gap", "Gap"), label(body, "penalties", "Penalties")];
    if ids {
        head.push("id".into());
        head.push("player_id".into());
    }
    c.row(&head);
    for d in v["drivers"].as_array().into_iter().flatten() {
        let n = |k: &str| d[k].as_i64();
        let t = |k: &str| n(k).map(lap_time).unwrap_or_default();
        let gap = match (n("laps_behind"), n("gap")) {
            (Some(1), _) => label(body, "lap1", "1 lap"),
            (Some(l), _) => label(body, "lapn", "{0} laps").replace("{0}", &l.to_string()),
            (_, Some(_)) => t("gap"),
            _ => String::new(),
        };
        let pen: Vec<String> = d["penalties"].as_array().into_iter().flatten().map(|p| {
            let w = p["what"].as_str().unwrap_or("other");
            match p["ms"].as_i64().filter(|_| w == "time") { Some(ms) => format!("{} s", points(ms as f64 / 1000.0)), None => label(body, w, w) }
        }).collect();
        let mut r = vec![n("pos").unwrap_or(0).to_string(), sv(d, "name"), sv(d, "car"), n("laps").map(|l| l.to_string()).unwrap_or_default(),
            t("best"), t("total"), gap, pen.join(" + ")];
        if ids {
            r.push(sv(d, "id"));
            r.push(sv(d, "player_id"));
        }
        c.row(&r);
    }
    json!({"ok": true, "name": name("csv"), "text": c.done()})
}

#[cfg(test)]
mod tests {
    use super::*;

    // made-up names and ids, printed by protobuf with the server's options
    const SERVER: &[u8] = include_bytes!("../tests/results_server.json");
    const GAME: &[u8] = include_bytes!("../tests/results_game.sessionresults");
    const GAME_JSON: &[u8] = include_bytes!("../tests/results_game.sessionresults.json");

    #[test]
    fn the_servers_file() {
        let v = parse(SERVER, "results_20270101_203000_race.json", false).unwrap();
        assert_eq!((sv(&v, "track").as_str(), sv(&v, "type").as_str(), sv(&v, "server").as_str()), ("Laguna Seca", "race", "Test league"));
        let d = v["drivers"].as_array().unwrap();
        assert_eq!(d.len(), 4);
        assert_eq!((d[0]["name"].as_str(), d[0]["pos"].as_i64(), d[0]["laps"].as_i64()), (Some("Anna Berg"), Some(1), Some(4)));
        // a race: the standing's time is the total, the best lap comes from the laps
        let raw: Value = serde_json::from_slice(SERVER).unwrap();
        assert_eq!(d[0]["total"], raw["time_standings"][0]);
        let car = &raw["car_standings"][0]["car_id"]["a"];
        let mine: Vec<(i64, i64)> = raw["laps"].as_array().unwrap().iter().filter(|l| &l["car_key"]["a"] == car).map(|l| (l["flags"].as_i64().unwrap(), l["time"].as_i64().unwrap())).collect();
        assert!(mine.iter().any(|l| l.0 == 1), "one lap does not count");
        assert_eq!(d[0]["best"].as_i64(), mine.iter().filter(|l| l.0 & 2 != 0).map(|l| l.1).min());
        let ben = d.iter().find(|x| x["name"] == "Ben Okafor").unwrap();
        assert_eq!(ben["penalties"], json!([{"what": "time", "ms": 5000, "served": false}]));
        assert_eq!(ben["gap"].as_i64(), Some(ben["total"].as_i64().unwrap() - d[0]["total"].as_i64().unwrap()));
        assert_eq!((d[3]["laps_behind"].as_i64(), d[3]["gap"].as_i64()), (Some(2), None));
        assert_eq!(d.iter().filter(|x| x["fastest"] == true).count(), 1);
        // camelCase and the message around it are read too
        let camel = json!({"session": {"sessionType": "Qualify", "trackName": "Spa", "carStandings": [{"carId": {"a": "1", "b": "2"}}], "timeStandings": [61000], "driverStandings": [{"a": 5, "b": 6}]}});
        let q = from_server(&camel).unwrap();
        assert_eq!((q["type"].as_str(), q["drivers"][0]["best"].as_i64(), q["drivers"][0]["total"].as_i64(), q["drivers"][0]["id"].as_str()), (Some("qualifying"), Some(61000), None, Some("5-6")));
        // what is not in the file is not made up
        assert!(q["drivers"][0]["laps"].is_null() && q["drivers"][0]["name"] == "" && q["completed"].is_null());
    }

    #[test]
    fn the_games_file_old_and_new() {
        let a = parse(GAME, "270101-2030_MP_Race.sessionresults", true).unwrap();
        let b = parse(GAME_JSON, "270101-2030_MP_Race.sessionresults.json", true).unwrap();
        assert_eq!(a, b);
        let d = a["drivers"].as_array().unwrap();
        assert_eq!((d[1]["best"].as_i64(), d[1]["total"].as_i64(), d[1]["gap"].as_i64(), d[1]["fastest"].as_bool()), (Some(90250), Some(393500), Some(1500), Some(true)));
        assert_eq!(d[1]["penalties"][0]["ms"], 5000);
        assert_eq!((d[2]["dsq"].as_bool(), d[2]["laps_behind"].as_i64()), (Some(true), Some(1)));
        assert_eq!((d[3]["name"].as_str(), d[3]["id"].as_str(), d[3]["best"].is_null()), (Some("Di. Robot"), Some(""), true));
        assert_eq!(a["server"], "Test league");
        assert_eq!(parse(GAME, "270101-2030_SP_Race.sessionresults", true).unwrap()["single"], true);
    }

    #[test]
    fn broken_and_hostile_files_are_only_refused() {
        for n in (0..SERVER.len()).step_by(37) {
            let _ = parse(&SERVER[..n], "results_x.json", false);
        }
        for n in 0..GAME.len() {
            let _ = parse(&GAME[..n], "x.sessionresults", true);
            let mut b = GAME.to_vec();
            b[n] ^= 0xff;
            let _ = parse(&b, "x.sessionresults", true);
        }
        let deep = "[".repeat(200_000);
        for s in ["", "null", "[]", "{}", "7", "\"x\"", deep.as_str(), r#"{"car_standings":7}"#, r#"{"car_standings":[7,null,{"car_id":[]}],"laps":[1],"time_standings":["x",-5,1e99],"drivers":[[]],"cars":{},"penalty_collection":[]}"#] {
            let _ = parse(s.as_bytes(), "results_x.json", false);
            let _ = parse(s.as_bytes(), "x.sessionresults.json", true);
        }
        assert!(parse(b"{\"hello\": 1}", "results_x.json", false).is_err());
        let many = json!({"session_type": "Race", "car_standings": vec![json!({}); 5000]});
        assert_eq!(from_server(&many).unwrap()["drivers"].as_array().unwrap().len(), MAX_DRIVERS);
        assert_eq!(clean("\u{202e}ab\u{0}c\u{200b}\n ", 80), "abc");
        assert_eq!(clean(&"x".repeat(500), 80).len(), 80);
    }

    #[test]
    fn only_results_in_known_folders() {
        for id in ["", "game", "game/", "game/../config.json", "game/..\\x.sessionresults", "game/C:x.sessionresults", "s0-x/../../results_a.json", "nowhere/results_a.json"] {
            assert!(locate(id).is_none(), "{id}");
        }
        assert!(is_result("results_20270101_203000_race.json", false) && !is_result("config.json", false) && !is_result("results_x.exe", false));
        assert!(is_result("270101-2030_MP_Race.sessionresults", true) && !is_result("x.json", true));
    }

    #[test]
    fn times_and_dates() {
        assert_eq!((clock("01:23.466"), clock("1:02:03.400"), clock(""), clock("x"), clock("-1:2"), clock("nan")), (Some(83466), Some(3723400), None, None, None, None));
        assert_eq!((lap_time(83466), lap_time(3723400), lap_time(446)), ("1:23.466".into(), "1:02:03.400".into(), "0:00.446".into()));
        assert_eq!(when("results_20270101_203000_race.json", false, None), Some(1798835400));
        assert_eq!(when("results_20271399_203000_race.json", false, None), None);
        assert!(when("270101-2030_MP_Race.sessionresults", true, None).is_some() && when("270101-203005_MP.sessionresults.json", true, None).is_some());
        for odd in ["", "é", "results_é.json", "270101", "2701ü1-2030_x"] {
            assert_eq!(when(odd, true, None), None, "{odd}");
        }
    }

    #[test]
    fn a_server_gets_a_folder_that_ends() {
        let p = |v: Value| path_for_server(&v);
        assert_eq!(p(json!({"id": "srv1"})), "");
        assert!(p(json!({"id": "srv1", "write_results": true})).ends_with("results\\srv1\\"));
        assert_eq!(p(json!({"id": "srv1", "results_path": " \"D:\\league\" "})), "D:\\league\\");
        assert_eq!(p(json!({"id": "srv1", "results_path": "D:/league/"})), "D:/league/");
        // with a path as well the POST would be empty
        assert_eq!(p(json!({"id": "srv1", "write_results": true, "results_post_url": "http://x/results"})), "");
        assert!(!p(json!({"id": "..\\..\\x", "write_results": true})).contains(".."));
    }

    #[test]
    fn csv_cells() {
        let c = |s: &str| Csv::cell(',', s);
        assert_eq!((c("Anna"), c("a,b"), c("a\"b"), c("a\nb")), ("Anna".into(), "\"a,b\"".into(), "\"a\"\"b\"".into(), "\"a\nb\"".into()));
        // a name is never a formula, a number stays one
        assert_eq!((c("=cmd|calc"), c("@x"), c("+1 name"), c("-5"), c("-5.5")), ("'=cmd|calc".into(), "'@x".into(), "'+1 name".into(), "-5".into(), "-5.5".into()));
        assert_eq!(c("=1,2"), "\"'=1,2\"");
        let mut t = Csv::new(&json!({"sep": ";"}));
        let half = t.number(12.5);
        t.row(&["a;b".to_string(), half]);
        assert_eq!(t.done(), "\u{feff}\"a;b\";\"12,5\"\r\n");
        assert_eq!((points(25.0), points(12.5), points(-0.0)), ("25".into(), "12.5".into(), "0".into()));
        assert_eq!(file_name(&["a/b:c", "", "x"], "csv"), "a_b_c_x.csv");
    }
}
