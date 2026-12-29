//! The Convert page's queue: cars and tracks converted one after another.
//!
//! One converter runs at a time (convert.rs's JOB), so the queue only hands
//! the next item to convert::start / converttrack::start when nothing runs,
//! with the body the page would have sent. It lives here and not in the page,
//! so it goes on whatever page is open. An item that fails does not hold the
//! ones after it.

use std::path::Path;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::convert::{earlier, is_stock, source_item, taken, valid_folder, valid_id, Job, JOB};
use crate::{converttrack, logs, mods};

struct Item {
    n: u64,
    track: bool,
    /// what convert::start / converttrack::start gets
    body: Value,
    /// waiting, running, done, error, cancelled
    state: &'static str,
    error: String,
    warnings: Value,
    secs: f64,
    /// Stop came before its job was there to stop
    halt: bool,
}

impl Item {
    fn folder(&self) -> &str {
        self.body[if self.track { "track" } else { "car" }].as_str().unwrap_or("")
    }
    fn id(&self) -> &str {
        self.body["id"].as_str().unwrap_or("")
    }
    /// what the page calls it (the other tab's list does not know it)
    fn name(&self) -> &str {
        self.body["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(self.folder())
    }
    /// The job's name for it (Job::car)
    fn key(&self) -> String {
        if self.track { format!("track:{}", self.folder()) } else { self.folder().to_string() }
    }
    fn open(&self) -> bool {
        self.state == "waiting" || self.state == "running"
    }
}

struct Queue {
    items: Vec<Item>,
    next: u64,
    worker: bool,
}

/// ⚠ taken while JOB is held (ended): never take JOB with this held.
static QUEUE: Mutex<Queue> = Mutex::new(Queue { items: Vec::new(), next: 1, worker: false });
static CHANGED: Condvar = Condvar::new();

fn queue() -> std::sync::MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Is anything waiting or being converted from the queue?
pub fn active() -> bool {
    queue().items.iter().any(Item::open)
}

/// The queue for GET /api/convert/status.
pub fn list() -> Value {
    json!(queue().items.iter().map(|i| json!({"n": i.n, "kind": if i.track { "track" } else { "car" }, "folder": i.folder(), "name": i.name(), "id": i.id(),
        "state": i.state, "error": i.error, "warnings": i.warnings, "secs": i.secs})).collect::<Vec<_>>())
}

/// For the other pages (events.rs): what is being converted, how many wait,
/// and how the queue went.
pub fn brief() -> Value {
    let job = {
        let j = JOB.lock().unwrap_or_else(|e| e.into_inner());
        (j.state == "running").then(|| j.car.clone())
    };
    let q = queue();
    let count = |s: &str| q.items.iter().filter(|i| i.state == s).count();
    let name = job.as_ref().map(|k| q.items.iter().find(|i| i.state == "running" && i.key() == *k).map_or_else(|| k.trim_start_matches("track:").to_string(), |i| i.name().to_string()));
    json!({"running": job.is_some(), "name": name, "open": q.items.iter().any(Item::open), "waiting": count("waiting"), "done": count("done"), "failed": count("error")})
}

/// Every job's end comes through here (convert::JobEnd), with the job still
/// locked, so the next one cannot take the result's place first.
pub(crate) fn ended(j: &Job) {
    let mut q = queue();
    let Some(i) = q.items.iter_mut().find(|i| i.state == "running" && i.key() == j.car && i.id() == j.id) else { return };
    i.state = j.state;
    i.secs = j.secs;
    i.warnings = j.result["warnings"].clone();
    i.error = if j.state == "error" { j.result["error"].as_str().unwrap_or("").to_string() } else { String::new() };
    CHANGED.notify_all();
}

/// Why this item cannot be queued, as convert::start would answer.
/// ⚠ reads the disk: not with the queue locked, the page asks for it all the time.
fn refused(track: bool, folder: &str, id: &str, body: &Value) -> Option<Value> {
    let (kind, what) = if track { ("tracks", "track") } else { ("cars", "car") };
    let no = |e: String| Some(json!({"ok": false, "error": e}));
    if !valid_folder(folder) {
        return no(format!("pick a {what}"));
    }
    if !valid_id(kind, id) {
        return no(format!("{id:?} is not a valid {what} id"));
    }
    if is_stock(kind, id) {
        return no(format!("{id} is one of the game's own {kind} - pick another id"));
    }
    taken(kind, &if track { format!("track:{folder}") } else { folder.to_string() }, id, body)
}

/// Why it cannot stand beside what is queued already.
fn twice(q: &Queue, track: bool, folder: &str, id: &str) -> Option<String> {
    let mut open = q.items.iter().filter(|i| i.open() && i.track == track);
    if open.clone().any(|i| i.folder().eq_ignore_ascii_case(folder)) {
        return Some("already in the queue".into());
    }
    open.find(|i| i.id().eq_ignore_ascii_case(id)).map(|i| format!("the id {id} is already in the queue, for {}", i.folder()))
}

/// {op: "add", items: [{car | track, id, ...}]}: the items as for
/// /api/convert/start and /track_start. Without `replace`, earlier
/// conversions of the same source folder are replaced, as the page ticks
/// them by itself.
fn add(items: &[Value]) -> Value {
    let (mut added, mut left) = (0, Vec::new());
    for b in items {
        let track = b["track"].is_string();
        let folder = b[if track { "track" } else { "car" }].as_str().unwrap_or("").trim().to_string();
        let id = b["id"].as_str().unwrap_or("").trim().to_string();
        if let Some(mut r) = refused(track, &folder, &id, b) {
            r["folder"] = json!(folder);
            left.push(r);
            continue;
        }
        let mut body = b.clone();
        body[if track { "track" } else { "car" }] = json!(folder);
        body["id"] = json!(id);
        let mut q = queue();
        if let Some(e) = twice(&q, track, &folder, &id) {
            left.push(json!({"ok": false, "folder": folder, "error": e}));
            continue;
        }
        // what an earlier try of it said is old news
        q.items.retain(|i| i.open() || i.track != track || i.folder() != folder);
        let n = q.next;
        q.next += 1;
        q.items.push(Item { n, track, body, state: "waiting", error: String::new(), warnings: Value::Null, secs: 0.0, halt: false });
        added += 1;
    }
    wake(&mut queue());
    json!({"ok": added > 0 || left.is_empty(), "added": added, "refused": left})
}

fn wake(q: &mut Queue) {
    if !q.worker && q.items.iter().any(|i| i.state == "waiting") {
        q.worker = true;
        std::thread::spawn(work);
    }
}

fn work() {
    /// A panic in here does not leave the queue without its worker.
    struct End;
    impl Drop for End {
        fn drop(&mut self) {
            if std::thread::panicking() {
                let mut q = queue();
                q.worker = false;
                q.items.iter_mut().filter(|i| i.state == "running").for_each(|i| {
                    i.state = "error";
                    i.error = "the queue stopped unexpectedly - see ACECM's log".into();
                });
            }
        }
    }
    let _end = End;
    loop {
        // something else is being converted (or old files deleted): after it
        let busy = JOB.lock().unwrap_or_else(|e| e.into_inner()).state == "running";
        let (n, track, mut body) = {
            let mut q = queue();
            let Some(i) = q.items.iter_mut().find(|i| i.state == "waiting") else {
                q.worker = false;
                return;
            };
            if busy {
                drop(CHANGED.wait_timeout(q, Duration::from_millis(400)));
                continue;
            }
            i.state = "running";
            (i.n, i.track, i.body.clone())
        };
        if !body["replace"].is_array() {
            body["replace"] = json!(replaces(track, &body));
        }
        let r = if track { converttrack::start(&body) } else { crate::convert::start(&body) };
        let mut q = queue();
        if r["ok"] == true {
            if q.items.iter().any(|i| i.n == n && i.halt) {
                drop(q);
                crate::convert::cancel();
                q = queue();
            }
            while q.items.iter().any(|i| i.n == n && i.state == "running") {
                q = CHANGED.wait(q).unwrap_or_else(|e| e.into_inner());
            }
            continue;
        }
        let Some(i) = q.items.iter_mut().find(|i| i.n == n) else { continue };
        if r["busy"] == true {
            i.state = if i.halt { "cancelled" } else { "waiting" };
            drop(CHANGED.wait_timeout(q, Duration::from_millis(400)));
            continue;
        }
        i.state = "error";
        i.error = r["error"].as_str().unwrap_or("could not start").to_string();
        logs::info(format!("convert queue: {}: {}", i.key(), i.error));
    }
}

/// The ids of earlier conversions of the very same source folder.
fn replaces(track: bool, body: &Value) -> Vec<String> {
    let kind = if track { "tracks" } else { "cars" };
    let src = body["source"].as_str().filter(|s| !s.is_empty()).map(|s| Path::new(s).to_path_buf())
        .or_else(|| source_item(kind, body[if track { "track" } else { "car" }].as_str().unwrap_or("")));
    src.map(|p| earlier(Path::new(&mods::client_mods_dir()), kind, &p)).unwrap_or_default().iter()
        .filter(|e| e["strength"].as_u64().unwrap_or(0) >= 2).filter_map(|e| e["id"].as_str().map(String::from)).collect()
}

/// POST /api/convert/queue {op, ...}: add {items}, remove {n} (a waiting or a
/// finished one), retry {n}, clear (the finished ones), stop (nothing more
/// starts, and the running one is stopped).
pub fn edit(body: &Value) -> Value {
    let n = body["n"].as_u64().unwrap_or(0);
    match body["op"].as_str().unwrap_or("") {
        "add" => match body["items"].as_array() {
            Some(l) if !l.is_empty() => add(l),
            _ => json!({"ok": false, "error": "nothing picked"}),
        },
        "remove" => {
            queue().items.retain(|i| i.n != n || i.state == "running");
            json!({"ok": true})
        }
        "retry" => {
            let mut q = queue();
            // its place may have been taken since: the same source or the same id
            if let Some(e) = q.items.iter().find(|i| i.n == n && !i.open()).and_then(|i| twice(&q, i.track, i.folder(), i.id())) {
                return json!({"ok": false, "error": e});
            }
            if let Some(i) = q.items.iter_mut().find(|i| i.n == n && (i.state == "error" || i.state == "cancelled")) {
                i.state = "waiting";
                i.error.clear();
                i.halt = false;
            }
            wake(&mut q);
            json!({"ok": true})
        }
        "clear" => {
            queue().items.retain(Item::open);
            json!({"ok": true})
        }
        "stop" => {
            let running = {
                let mut q = queue();
                q.items.retain(|i| i.state != "waiting");
                q.items.iter_mut().find(|i| i.state == "running").map(|i| {
                    i.halt = true;
                    i.key()
                })
            };
            // only the queue's own job, not one started beside it
            match running {
                Some(k) if { let j = JOB.lock().unwrap_or_else(|e| e.into_inner()); j.state == "running" && j.car == k } => crate::convert::cancel(),
                _ => json!({"ok": true}),
            }
        }
        _ => json!({"ok": false, "error": "bad request"}),
    }
}
