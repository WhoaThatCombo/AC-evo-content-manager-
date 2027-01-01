//! Who was on your servers, who may not come back, and who may come at all.
//!
//! What the dedicated server does with it (read from the code of its exe,
//! December 2026):
//!   - `entry_list_path` names a JSON object: `steamid_blacklist` and
//!     `steamid_whitelist` are lists of ids as TEXT, `entrylist` holds weights
//!     per driver or car. `entry_list_server_url`, when set, is read instead
//!   - ⚠ it is read ONCE, at the start. A file it cannot read means no lists at
//!     all: everybody gets in
//!   - a joining game tells its player's Steam ID. On the blacklist:
//!     refused, whoever it is. A whitelist that is not empty: refused unless on
//!     it; spectators and who joins with the admin password come in all the
//!     same, and the driver password is not asked any more
//!   - ⚠ a game that joins by address (the game's own window for it, and the
//!     Drive page of ACECM) tells NO id. So it is never on the blacklist and
//!     never on the whitelist; an empty text on the blacklist refuses it
//!   - in the chat: "/admin <password>", then "/kick <car number>" or "/ban
//!     <car number>". Such a ban is kept in memory until the server stops.
//!     ⚠ The line is made small letters and cut at every space first, so an
//!     admin password with capitals or spaces does not work there
//!
//! ⚠ Other people's ids: they stay in this file on this PC, and are never
//! written to ACECM's own log.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use crate::results::clean;
use crate::{detect, paths, profiles, results, serverproc};

const MAX_SEEN: usize = 1000;
const MAX_LIST: usize = 5000;
/// On an allow list with nobody on it: for the server an empty list is no list.
const NOBODY: &str = "0";

fn sv(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn on(v: &Value, k: &str) -> bool {
    v.get(k) == Some(&Value::Bool(true))
}

fn no(e: impl Into<String>) -> Value {
    json!({"ok": false, "error": e.into()})
}

/// What the server compares: the text as it is.
fn valid(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id != NOBODY && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn steam(id: &str) -> bool {
    id.len() == 17 && id.starts_with("7656119") && id.bytes().all(|b| b.is_ascii_digit())
}

/// The Steam IDs in a text someone pasted: alone, in a list, in a link.
fn steam_ids(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for t in text.split(|c: char| !c.is_ascii_digit()).filter(|t| steam(t)) {
        if !out.iter().any(|o| o == t) {
            out.push(t.to_string());
        }
    }
    out
}

// --------------------------------------------------------------- the book --
#[derive(Clone, Debug, Default, PartialEq)]
struct Entry {
    id: String,
    name: String,
    note: String,
    /// a server's id, "" for every server
    server: String,
    at: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub id: String,
    pub name: String,
    pub server: String,
    pub at: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Book {
    seen: Vec<Seen>,
    bans: Vec<Entry>,
    allow: Vec<Entry>,
    /// who came before this was forgotten on request
    forgotten: i64,
}

static LOCK: Mutex<()> = Mutex::new(());

fn book_path() -> PathBuf {
    paths::data().join("drivers.json")
}

fn read_book(b: &[u8]) -> Option<Book> {
    let v: Value = serde_json::from_slice(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b)).ok()?;
    let v = v.as_object()?;
    let rows = |k: &str| v.get(k).and_then(|x| x.as_array()).map(|a| a.as_slice()).unwrap_or(&[]).iter().filter(|e| valid(&sv(e, "id")));
    let at = |e: &Value| e.get("at").and_then(|x| x.as_i64()).unwrap_or(0);
    let entries = |k: &str| rows(k).take(MAX_LIST).map(|e| Entry { id: sv(e, "id"), name: clean(&sv(e, "name"), 80), note: clean(&sv(e, "note"), 300),
                                                                   server: sv(e, "server"), at: at(e) }).collect();
    Some(Book {
        seen: rows("seen").take(MAX_SEEN).map(|e| Seen { id: sv(e, "id"), name: clean(&sv(e, "name"), 80), server: sv(e, "server"), at: at(e) }).collect(),
        bans: entries("bans"),
        allow: entries("allow"),
        forgotten: v.get("forgotten").and_then(|x| x.as_i64()).unwrap_or(0),
    })
}

const UNREADABLE: &str = "drivers.json could not be read - not saving over it (fix or move the file, then try again)";

fn load() -> Result<Book, String> {
    match std::fs::read(book_path()) {
        Ok(b) => read_book(&b).ok_or_else(|| UNREADABLE.into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Book::default()),
        Err(_) => Err(UNREADABLE.into()),
    }
}

fn entry_json(e: &Entry) -> Value {
    json!({"id": e.id, "name": e.name, "note": e.note, "server": e.server, "at": e.at})
}

fn save(b: &Book) -> Result<(), String> {
    let list = |l: &[Entry]| l.iter().map(entry_json).collect::<Vec<_>>();
    let v = json!({"seen": b.seen.iter().map(|s| json!({"id": s.id, "name": s.name, "server": s.server, "at": s.at})).collect::<Vec<_>>(),
                   "bans": list(&b.bans), "allow": list(&b.allow), "forgotten": b.forgotten});
    profiles::write_json_indent2(&book_path(), &v).map_err(|e| format!("could not save: {e}"))
}

// -------------------------------------------------------- the server's log --
/// What a server's log tells about its drivers, read on line by line.
#[derive(Default)]
pub struct Log {
    /// car -> (id, name, number): on the server now
    cars: HashMap<String, (String, String, i64)>,
    met: BTreeMap<String, Seen>,
    /// the lists this run was started with
    black: BTreeSet<String>,
    white: BTreeSet<String>,
    refused: BTreeMap<String, i64>,
    /// joins of this run without an id
    no_id: usize,
}

/// "[2026-11-09 21:10:34.032] ..." is in this PC's time.
fn line_time(l: &str) -> i64 {
    use chrono::TimeZone;
    l.get(1..20).and_then(|t| chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S").ok())
        .and_then(|t| chrono::Local.from_local_datetime(&t).earliest()).map_or(0, |t| t.timestamp())
}

impl Log {
    pub fn read(&mut self, text: &str) {
        for l in text.lines() {
            self.line(l);
        }
    }

    fn line(&mut self, l: &str) {
        // Car [guid] #64 for driver First Last [id]   ⚠ the name may hold anything
        if let Some((car, rest)) = l.split_once("] Car [").and_then(|(_, r)| r.split_once("] #")) {
            let Some((n, who)) = rest.split_once(" for driver ") else { return };
            let Some((name, id)) = who.trim_end().strip_suffix(']').and_then(|w| w.rsplit_once(" [")) else { return };
            if let (true, Ok(n)) = (valid(id), n.parse::<i64>()) {
                let name = clean(name, 80);
                self.cars.insert(car.to_string(), (id.to_string(), name.clone(), n));
                self.met.insert(id.to_string(), Seen { id: id.into(), name, server: String::new(), at: line_time(l) });
            }
        } else if let Some((_, r)) = l.split_once("Removing registered competitor ") {
            let who = r.split_whitespace().next().unwrap_or("");
            self.cars.retain(|car, _| !who.ends_with(car.as_str()));
        } else if l.contains("Alive connections: 0") {
            self.cars.clear();
        } else if let Some((_, r)) = l.split_once("[ConnectionRequest] Connection with user ") {
            let (id, how) = r.split_once(" was ").unwrap_or((r, ""));
            if how.starts_with("successful") && id.trim().is_empty() {
                self.no_id += 1;
            } else if how.starts_with("rejected") && how.contains("User not allowed") {
                self.refused.insert(id.trim().to_string(), line_time(l));
            }
        } else if let Some((_, id)) = l.split_once("] [blacklist entry]") {
            self.black.insert(id.trim().to_string());
        } else if let Some((_, id)) = l.split_once("] [whitelist entry]") {
            self.white.insert(id.trim().to_string());
        }
    }
}

/// The server writes its lists into its log: not for a log someone passes on.
pub fn private_line(l: &str) -> bool {
    l.contains("] [blacklist entry]") || l.contains("] [whitelist entry]")
}

/// Keep who came, newest first. True when something is new.
fn remember(b: &mut Book, met: impl Iterator<Item = Seen>) -> bool {
    let before = b.seen.clone();
    for m in met.filter(|m| m.at > b.forgotten) {
        match b.seen.iter_mut().find(|s| s.id == m.id) {
            Some(s) if s.at >= m.at => {}
            Some(s) => *s = m,
            None => b.seen.push(m),
        }
    }
    b.seen.sort_by_key(|s| std::cmp::Reverse(s.at));
    b.seen.truncate(MAX_SEEN);
    b.seen != before
}

/// Read the logs of every server. ⚠ Also before a start: that empties the log.
pub fn harvest() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    harvest_locked();
}

fn harvest_locked() {
    let Ok(mut b) = load() else { return };
    let mut met: Vec<Seen> = vec![];
    for p in profiles::load() {
        let id = sv(&p, "id");
        serverproc::read_log(&serverproc::profile_log(&p), |_, l| met.extend(l.met.values().map(|m| Seen { server: id.clone(), ..m.clone() })));
    }
    if remember(&mut b, met.into_iter()) {
        if let Err(e) = save(&b) {
            crate::logs::warn(format!("drivers: {e}"));
        }
    }
}

// ---------------------------------------------------------- for the server --
type Lists = (BTreeSet<String>, Option<BTreeSet<String>>);

/// The ids this server refuses, and the only ones it lets in. None: neither.
fn lists(p: &Value, b: &Book) -> Option<Lists> {
    let id = sv(p, "id");
    let ids = |l: &[Entry]| l.iter().filter(|e| e.server.is_empty() || e.server == id).map(|e| e.id.clone()).collect::<BTreeSet<_>>();
    let mut black = ids(&b.bans);
    if on(p, "refuse_no_id") {
        black.insert(String::new());
    }
    let mut white = on(p, "allow_only").then(|| ids(&b.allow));
    if let Some(w) = white.as_mut().filter(|w| w.is_empty()) {
        w.insert(NOBODY.into());
    }
    (!black.is_empty() || white.is_some()).then_some((black, white))
}

/// The entry list someone typed into the form, "" for none.
fn own_path(p: &Value) -> Option<PathBuf> {
    let t = sv(p, "entry_list_path");
    let t = t.trim().trim_matches('"').trim();
    (!t.is_empty()).then(|| Path::new(&detect::effective_server_dir()).join(t))
}

fn read_own(path: &Path) -> Option<Map<String, Value>> {
    let b = std::fs::read(path).ok()?;
    serde_json::from_slice::<Value>(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)).ok()?.as_object().cloned()
}

/// The file for the server: the host's own list, with ours added.
fn entry_list(own: Map<String, Value>, (black, white): &Lists) -> Value {
    let mut v = own;
    let mut add = |key: &str, ids: &BTreeSet<String>| {
        // ⚠ text only: one number in there and the server drops the whole list
        let mut all: BTreeSet<String> = v.get(key).and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|x| match x {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }).collect()).unwrap_or_default();
        all.extend(ids.iter().cloned());
        v.insert(key.into(), json!(all));
    };
    add("steamid_blacklist", black);
    if let Some(w) = white {
        add("steamid_whitelist", w);
    }
    Value::Object(v)
}

fn file_for(p: &Value) -> Option<PathBuf> {
    let id = results::safe(&sv(p, "id"));
    (!id.is_empty()).then(|| results::server_folder("entrylists").join(format!("{id}.json")))
}

fn from_web(p: &Value) -> bool {
    !sv(p, "entry_list_url").trim().is_empty()
}

/// The entry_list_path a server is started with: what its form says, unless
/// ACECM has something for it.
pub fn path_for_server(p: &Value) -> String {
    let ours = !from_web(p) && load().is_ok_and(|b| lists(p, &b).is_some());
    match file_for(p) {
        Some(f) if ours => f.to_string_lossy().into_owned(),
        _ => sv(p, "entry_list_path"),
    }
}

/// Write the list before a start. Ok holds what the host should know, Err is a
/// reason not to start: a closed server must not open by itself.
pub fn prepare(p: &Value) -> Result<String, String> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    harvest_locked();
    let b = match load() {
        Ok(b) => b,
        Err(e) if on(p, "allow_only") => return Err(format!("the allow list is not available: {e}")),
        Err(_) => return Ok("drivers.json could not be read, so nobody is banned".into()),
    };
    let (Some(l), Some(f)) = (lists(p, &b), file_for(p)) else { return Ok(String::new()) };
    if from_web(p) {
        if on(p, "allow_only") {
            return Err("this server reads its entry list from a web address, so the allow list would not count. Empty 'Entry list URL', or turn the allow list off".into());
        }
        return Ok("this server reads its entry list from a web address, so the bans of ACECM do not count".into());
    }
    let own = own_path(p);
    let read = own.as_deref().and_then(read_own);
    let warn = if own.is_some() && read.is_none() { "the entry list typed into the form could not be read: only the lists of ACECM count" } else { "" };
    let v = entry_list(read.unwrap_or_default(), &l);
    f.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| crate::safefs::write_atomic(&f, v.to_string().as_bytes()))
        .map_err(|e| format!("could not write the ban and allow list: {e}"))?;
    Ok(warn.into())
}

/// The password our own game joins this server with: with an allow list only
/// the admin password gets a game in that tells no id (the Drive page).
pub fn own_password(p: &Value) -> String {
    let admin = sv(p, "admin_password");
    if on(p, "allow_only") && !admin.is_empty() { admin } else { sv(p, "driver_password") }
}

// ---------------------------------------------------------------- the API --
/// "": no admin password. "chat": it works in the chat. "join": only as the
/// password when joining (see the top).
fn admin_use(p: &Value) -> &'static str {
    let a = sv(p, "admin_password");
    if a.is_empty() { "" } else if a.chars().any(|c| c.is_whitespace() || c.is_ascii_uppercase()) { "join" } else { "chat" }
}

/// The lists a start of this server would give it now. None: not ours to say.
fn lists_now(p: &Value, b: &Book) -> Option<Lists> {
    let own = own_path(p);
    match lists(p, b) {
        _ if from_web(p) => None,
        Some(w) => {
            let v = entry_list(own.as_deref().and_then(read_own).unwrap_or_default(), &w);
            let set = |k: &str| v[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            Some((set("steamid_blacklist"), Some(set("steamid_whitelist"))))
        }
        None if own.is_none() => Some((BTreeSet::new(), None)),
        None => None, // the host's own list, as it was
    }
}

/// What the log of a running server adds: who is on, and whether it runs with
/// the lists of now.
fn live_json(s: &mut Value, now: Option<Lists>, l: &Log) {
    let mut on: Vec<&(String, String, i64)> = l.cars.values().collect();
    on.sort_by_key(|c| c.2);
    s["online"] = json!(on.iter().map(|(id, name, n)| json!({"id": id, "name": name, "number": n})).collect::<Vec<_>>());
    s["no_id"] = json!(l.no_id);
    s["pending"] = json!(now.is_some_and(|(black, white)| black != l.black || white.unwrap_or_default() != l.white));
    s["refused"] = json!(l.refused);
}

fn server_json(p: &Value, b: &Book) -> Value {
    let running = serverproc::status(p)["running"] == true;
    let mut s = json!({"id": sv(p, "id"), "name": sv(p, "name"), "running": running, "allow_only": on(p, "allow_only"), "refuse_no_id": on(p, "refuse_no_id"),
                       "web": from_web(p), "own": own_path(p).is_some(), "admin": admin_use(p), "online": [], "no_id": 0, "pending": false});
    if running {
        serverproc::read_log(&serverproc::profile_log(p), |_, l| live_json(&mut s, lists_now(p, b), l));
    }
    s
}

/// GET /api/drivers
pub fn list() -> Value {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    harvest_locked();
    let b = match load() { Ok(b) => b, Err(e) => return no(e) };
    let profs = profiles::load();
    let servers: Vec<Value> = profs.iter().map(|p| server_json(p, &b)).collect();
    // who is in the results of the servers counts as known too
    let mut known = b.clone();
    let mut met = vec![];
    for s in results::list()["sessions"].as_array().map(|a| a.as_slice()).unwrap_or(&[]).iter().filter(|s| s["source"] == "server" && s["bad"].is_null()).take(100) {
        let Ok(v) = results::session(&sv(s, "id")) else { continue };
        let name = sv(s, "server");
        let server = profs.iter().find(|p| sv(p, "name") == name).map(|p| sv(p, "id")).unwrap_or_default();
        met.extend(v["drivers"].as_array().into_iter().flatten().filter(|d| steam(&sv(d, "player_id")))
            .map(|d| Seen { id: sv(d, "player_id"), name: sv(d, "name"), server: server.clone(), at: s["at"].as_i64().unwrap_or(0) }));
    }
    remember(&mut known, met.into_iter());
    json!({"ok": true, "servers": servers, "bans": b.bans.iter().map(entry_json).collect::<Vec<_>>(), "allow": b.allow.iter().map(entry_json).collect::<Vec<_>>(),
           "seen": known.seen.iter().map(|s| json!({"id": s.id, "name": s.name, "server": s.server, "at": s.at})).collect::<Vec<_>>()})
}

fn pick<'a>(b: &'a mut Book, which: &str) -> Option<&'a mut Vec<Entry>> {
    match which { "bans" => Some(&mut b.bans), "allow" => Some(&mut b.allow), _ => None }
}

/// Put people on a list. Who is on it for every server is not added again for
/// one; for every server takes the place of the single ones.
fn add_to(l: &mut Vec<Entry>, new: Vec<(String, String)>, server: &str, note: Option<&str>, at: i64) -> usize {
    let mut n = 0;
    for (id, name) in new {
        if let Some(e) = l.iter_mut().find(|e| e.id == id && (e.server == server || e.server.is_empty())) {
            if !name.is_empty() { e.name = name; }
            if let Some(t) = note { e.note = t.into(); }
            continue;
        }
        let old = l.iter().find(|e| server.is_empty() && e.id == id).cloned().unwrap_or_default();
        if server.is_empty() {
            l.retain(|e| e.id != id);
        }
        if l.len() >= MAX_LIST {
            break;
        }
        l.push(Entry { id, name: if name.is_empty() { old.name } else { name }, note: note.map(String::from).unwrap_or(old.note), server: server.into(), at });
        n += 1;
    }
    n
}

/// POST /api/drivers/add {list, server, note, ids: [{id, name}], text}
pub fn add(body: &Value) -> Value {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let server = sv(body, "server");
    if !server.is_empty() && !profiles::load().iter().any(|p| sv(p, "id") == server) {
        return no("no such server");
    }
    let mut new: Vec<(String, String)> = body["ids"].as_array().into_iter().flatten()
        .map(|e| (sv(e, "id").trim().to_string(), clean(&sv(e, "name"), 80))).filter(|e| valid(&e.0)).collect();
    new.extend(steam_ids(&sv(body, "text")).into_iter().map(|id| (id, String::new())));
    let mut had = HashSet::new();
    new.retain(|e| had.insert(e.0.clone()));
    if new.is_empty() {
        return no("no Steam ID found");
    }
    let mut b = match load() { Ok(b) => b, Err(e) => return no(e) };
    for e in new.iter_mut().filter(|e| e.1.is_empty()) {
        e.1 = b.seen.iter().find(|s| s.id == e.0).map(|s| s.name.clone()).unwrap_or_default();
    }
    let note = body.get("note").and_then(|n| n.as_str()).map(|n| clean(n, 300));
    let Some(l) = pick(&mut b, &sv(body, "list")) else { return no("no such list") };
    let n = add_to(l, new, &server, note.as_deref(), chrono::Utc::now().timestamp());
    match save(&b) { Ok(()) => json!({"ok": true, "added": n}), Err(e) => no(e) }
}

/// POST /api/drivers/remove {list, id, server}
pub fn remove(body: &Value) -> Value {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut b = match load() { Ok(b) => b, Err(e) => return no(e) };
    let (id, server) = (sv(body, "id"), sv(body, "server"));
    let Some(l) = pick(&mut b, &sv(body, "list")) else { return no("no such list") };
    let n = l.len();
    l.retain(|e| e.id != id || e.server != server);
    if l.len() == n {
        return no("not on the list");
    }
    match save(&b) { Ok(()) => json!({"ok": true}), Err(e) => no(e) }
}

/// POST /api/drivers/server {id, allow_only, refuse_no_id}
pub fn set_server(body: &Value) -> Value {
    let id = sv(body, "id");
    if id.is_empty() || !profiles::load().iter().any(|p| sv(p, "id") == id) {
        return no("no such server");
    }
    let mut p = json!({"id": id});
    for k in ["allow_only", "refuse_no_id"] {
        if let Some(Value::Bool(x)) = body.get(k) {
            p[k] = json!(x);
        }
    }
    let r = serverproc::upsert(&p);
    if r["ok"] == false { r } else { json!({"ok": true}) }
}

/// POST /api/drivers/forget: who was here goes, the two lists stay.
pub fn forget() -> Value {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut b = match load() { Ok(b) => b, Err(e) => return no(e) };
    b.seen.clear();
    b.forgotten = chrono::Utc::now().timestamp();
    match save(&b) { Ok(()) => json!({"ok": true}), Err(e) => no(e) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "76561190000000001";
    const B: &str = "76561190000000002";
    const C: &str = "76561190000000003";

    fn entry(id: &str, server: &str) -> Entry {
        Entry { id: id.into(), server: server.into(), ..Entry::default() }
    }

    fn set(l: &[&str]) -> BTreeSet<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_log_tells_who_came() {
        let mut l = Log::default();
        l.read(&format!("[2026-11-09 21:10:33.302] [server] [info] Alive connections: 1\n\
            [2026-11-09 21:10:33.320] [network] [info] [ConnectionRequest] Connection with user {A} was successful\n\
            [2026-11-09 21:10:34.031] [server] [info] assigning pit slot 0 competitor_id {A}48bc-815c car_number 64\n\
            [2026-11-09 21:10:34.032] [server] [info] Car [48bc-815c] #64 for driver Anna Berg [{A}]\r\n\
            [2026-11-09 21:11:00.000] [network] [info] [ConnectionRequest] Connection with user  was successful\n\
            [2026-11-09 21:11:01.000] [server] [info] Car [49d1-2e15] #0 for driver [TAG] ] #7 for driver x [{C}] [{B}]\n\
            [2026-11-09 21:12:01.000] [network] [info] [ConnectionRequest] Connection with user {C} was rejected (7). User not allowed : User is not whitelisted or is blacklisted.\n\
            [2026-11-09 21:12:02.000] [network] [info] [ConnectionRequest] Connection with user {B} was rejected (8). Wrong Password : x\n"));
        assert_eq!(l.cars["48bc-815c"], (A.to_string(), "Anna Berg".to_string(), 64));
        // a name made to look like a line of the log stays a name
        assert_eq!(l.cars["49d1-2e15"], (B.to_string(), format!("[TAG] ] #7 for driver x [{C}]"), 0));
        assert_eq!((l.no_id, l.refused.keys().map(String::as_str).collect::<Vec<_>>()), (1, vec![C]));
        assert!(l.met[A].at > 1_700_000_000 && !l.met.contains_key(C));
        l.read(&format!("[2026-11-09 21:26:41.824] [server] [info] Removing registered competitor {A}48bc-815c car_number 64\n"));
        assert!(!l.cars.contains_key("48bc-815c") && l.cars.len() == 1);
        l.read("[2026-11-09 21:26:42.000] [server] [info] Alive connections: 0\n");
        assert!(l.cars.is_empty() && l.met.len() == 2);
        // broken lines
        l.read("[x] Car [\n] Car [a] #\n] Car [a] # for driver  []\n] Car [a] #1 for driver\nConnection with user\n[ConnectionRequest] Connection with user \n\u{1F600}\n");
        assert!(l.cars.is_empty());
        l.read(&format!("[2026-11-09 21:07:39.1] [server] [info] [blacklist entry] {A}\n[2026-11-09 21:07:39.1] [server] [info] [blacklist entry] \n"));
        assert_eq!((l.black, l.white), (set(&[A, ""]), set(&[])));
        assert!(private_line(&format!("[t] [server] [info] [whitelist entry] {A}")) && !private_line("[t] Car [a] #1"));
    }

    #[test]
    fn numbers_out_of_any_text() {
        assert_eq!(steam_ids(&format!("{A}, https://steamcommunity.com/profiles/{B}/ and {A}\n1234 765611900000000011 x")), [A, B]);
        assert!(steam_ids("").is_empty() && steam_ids("STEAM_0:1:2345 nobody").is_empty());
        assert!(valid(A) && !valid("") && !valid("0") && !valid("a b") && !valid("\"") && !valid(&"1".repeat(41)) && !valid("é"));
    }

    #[test]
    fn lists_of_one_server() {
        let b = Book { bans: vec![entry(A, ""), entry(B, "srv1"), entry(C, "srv2")], allow: vec![entry(B, "")], ..Book::default() };
        let p = |x: Value| lists(&x, &b);
        assert_eq!(p(json!({"id": "srv1"})), Some((set(&[A, B]), None)));
        assert_eq!(p(json!({"id": "srv3", "refuse_no_id": true})), Some((set(&[A, ""]), None)));
        assert_eq!(p(json!({"id": "srv3", "allow_only": true})), Some((set(&[A]), Some(set(&[B])))));
        let b = Book::default();
        assert_eq!(lists(&json!({"id": "srv1", "allow_only": false}), &b), None);
        // ⚠ an empty list would let everybody in
        assert_eq!(lists(&json!({"id": "srv1", "allow_only": true}), &b), Some((set(&[]), Some(set(&[NOBODY])))));
    }

    #[test]
    fn the_hosts_own_list_stays_in() {
        let own = json!({"steamid_blacklist": [C, 76561190000000004u64, null], "entrylist": [{"steamid": A, "ballast": 20}], "steamid_whitelist": [A]});
        let v = entry_list(own.as_object().unwrap().clone(), &(set(&[B, ""]), None));
        assert_eq!(v, json!({"steamid_blacklist": ["", B, C, "76561190000000004"], "entrylist": [{"steamid": A, "ballast": 20}], "steamid_whitelist": [A]}));
        let v = entry_list(Map::new(), &(set(&[]), Some(set(&[A]))));
        assert_eq!(v, json!({"steamid_blacklist": [], "steamid_whitelist": [A]}));
    }

    #[test]
    fn a_running_server_and_its_old_lists() {
        let mut l = Log::default();
        l.read(&format!("[2026-11-09 21:07:39.417] [server] [info] [blacklist entry] {B}\n[2026-11-09 21:10:34.032] [server] [info] Car [b-1] #9 for driver Ben [{C}]\n\
            [2026-11-09 21:10:35.032] [server] [info] Car [a-1] #3 for driver Anna [{A}]\n"));
        let mut b = Book { bans: vec![entry(B, "")], ..Book::default() };
        let now = |p: Value, b: &Book| { let mut s = json!({}); live_json(&mut s, lists_now(&p, b), &l); s };
        let s = now(json!({"id": "srv1"}), &b);
        assert_eq!((&s["pending"], &s["online"]), (&json!(false), &json!([{"id": A, "name": "Anna", "number": 3}, {"id": C, "name": "Ben", "number": 9}])));
        assert_eq!(now(json!({"id": "srv1", "allow_only": true}), &b)["pending"], true);
        b.bans.push(entry(A, "srv2"));
        assert_eq!((now(json!({"id": "srv1"}), &b)["pending"].clone(), now(json!({"id": "srv2"}), &b)["pending"].clone()), (json!(false), json!(true)));
        // the last ban is gone, the server still has it; a list from the web is not ours
        assert_eq!(now(json!({"id": "srv1"}), &Book::default())["pending"], true);
        assert_eq!(now(json!({"id": "srv1", "entry_list_url": "http://x"}), &Book::default())["pending"], false);
    }

    #[test]
    fn adding_and_taking_off() {
        let p = |id: &str, n: &str| vec![(id.to_string(), n.to_string())];
        let mut l = vec![];
        assert_eq!(add_to(&mut l, p(A, "Anna"), "srv1", Some("rammed"), 5), 1);
        assert_eq!(add_to(&mut l, p(A, ""), "srv1", None, 6), 0);
        assert_eq!((l.len(), l[0].name.as_str(), l[0].note.as_str(), l[0].at), (1, "Anna", "rammed", 5));
        assert_eq!(add_to(&mut l, p(A, ""), "srv2", None, 7), 1);
        // for every server: one entry, with what was known
        assert_eq!(add_to(&mut l, p(A, ""), "", None, 8), 1);
        assert_eq!((l.len(), l[0].name.as_str(), l[0].note.as_str(), l[0].server.as_str()), (1, "Anna", "rammed", ""));
        assert_eq!(add_to(&mut l, p(A, "Anna B"), "srv1", Some(""), 9), 0);
        assert_eq!((l.len(), l[0].name.as_str(), l[0].note.as_str()), (1, "Anna B", ""));
        let mut full: Vec<Entry> = (0..MAX_LIST).map(|i| entry(&format!("x{i}"), "")).collect();
        assert_eq!(add_to(&mut full, p(A, ""), "", None, 1), 0);
    }

    #[test]
    fn a_damaged_file_is_not_an_empty_one() {
        for bad in ["", "{", "[]", "null", "\0\u{1}", "{\"bans\": ["] {
            assert!(read_book(bad.as_bytes()).is_none(), "{bad:?}");
        }
        let b = read_book(b"\xef\xbb\xbf{\"bans\": [{\"id\": \"76561190000000001\", \"name\": 5, \"at\": \"x\"}, {\"id\": \"a b\"}, 3, null, {}], \"allow\": 7, \"seen\": {}}").unwrap();
        assert_eq!(b, Book { bans: vec![entry(A, "")], ..Book::default() });
    }

    #[test]
    fn who_was_here() {
        let s = |id: &str, name: &str, at: i64| Seen { id: id.into(), name: name.into(), server: "srv1".into(), at };
        let mut b = Book { forgotten: 10, ..Book::default() };
        assert!(remember(&mut b, [s(A, "Anna", 20), s(B, "Ben", 30), s(C, "Old", 5)].into_iter()));
        assert_eq!(b.seen.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Ben", "Anna"]);
        assert!(!remember(&mut b, [s(A, "Anna", 20), s(A, "Older", 12)].into_iter()));
        assert!(remember(&mut b, [s(A, "Anna B", 40)].into_iter()));
        assert_eq!((b.seen.len(), b.seen[0].name.as_str()), (2, "Anna B"));
        assert!(remember(&mut b, (0..1500).map(|i| s(&format!("x{i}"), "x", 100 + i))));
        assert_eq!(b.seen.len(), MAX_SEEN);
    }

    #[test]
    fn the_admin_password_in_the_chat() {
        for (p, w) in [("", ""), ("geheim1", "chat"), ("Geheim", "join"), ("two words", "join")] {
            assert_eq!(admin_use(&json!({"admin_password": p})), w, "{p}");
        }
        let p = json!({"admin_password": "a", "driver_password": "d"});
        assert_eq!(own_password(&p), "d");
        assert_eq!(own_password(&json!({"admin_password": "a", "driver_password": "d", "allow_only": true})), "a");
        assert_eq!(own_password(&json!({"driver_password": "d", "allow_only": true})), "d");
    }
}
