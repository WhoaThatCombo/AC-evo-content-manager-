//! What old conversions leave on the disk (GET /api/convert/leftovers) and
//! deleting it (POST /api/convert/cleanup {what: [keys]}). ⚠ Only things
//! ACECM put there itself: the work folder is the user's choice and may hold
//! other files, so nothing is deleted by pattern alone.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{json, Value};

use crate::acemod::dir_bytes;
use crate::convert::{history, imports_dir, in_game, out_dir, JOB};
use crate::{logs, mods};

/// Set while files are being deleted: no conversion starts meanwhile.
pub(crate) static CLEANING: AtomicBool = AtomicBool::new(false);

struct Group {
    key: &'static str,
    label: &'static str,
    note: &'static str,
    /// nothing is lost: ticked for the user
    safe: bool,
    paths: Vec<PathBuf>,
}

fn children(d: &Path, ours: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && ours(&e.file_name().to_string_lossy())).map(|e| e.path()).collect();
    v.sort();
    v
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}

fn groups() -> Vec<Group> {
    let out = out_dir();
    let (mut copies, mut only) = (Vec::new(), Vec::new());
    // ⚠ a work folder that IS a mods folder holds the installed files
    let live = [mods::client_mods_dir(), mods::mods_dir()].iter().any(|d| !d.is_empty() && same_dir(Path::new(d), &out))
        || same_dir(&crate::converttrack::tracks_dir(), &out);
    if out.is_absolute() && !live {
        let mut seen = std::collections::BTreeSet::new();
        for (key, e) in &history() {
            let kind = if key.starts_with("track:") { "tracks" } else { "cars" };
            let id = e["id"].as_str().unwrap_or("");
            if id.is_empty() || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') || !seen.insert((kind, id.to_lowercase())) {
                continue;
            }
            let found: Vec<PathBuf> = if kind == "cars" {
                ["kspkg", "json"].iter().map(|x| out.join(format!("{id}.{x}"))).filter(|p| p.is_file()).collect()
            } else {
                Some(out.join(id)).filter(|d| d.join("ui").join("track_decl.json").is_file()).into_iter().collect()
            };
            if in_game(kind, id).is_empty() { &mut only } else { &mut copies }.extend(found);
        }
    }
    vec![
        Group { key: "packages", label: "Work copies of mods that are in the game", safe: true, paths: copies,
            note: "The game and server have their own copies." },
        Group { key: "replaced", label: "Earlier versions you replaced", safe: true, paths: children(&out.join("_replaced"), digits),
            note: "Kept when a new conversion took their place." },
        Group { key: "backups", label: "Camera and mirror backups", safe: false,
            paths: children(&crate::paths::data().join("convert_backups"), |n| n.strip_suffix("_settings").is_some_and(digits)),
            note: "Your saved cameras from before a conversion reset them." },
        Group { key: "uninstalled", label: "Converted mods that are not in the game", safe: false, paths: only,
            note: "The only copy: you would have to convert them again." },
        Group { key: "sources", label: "Mods you dropped here", safe: false, paths: children(&imports_dir(), |_| true),
            note: "The unpacked originals: drop the archive again to convert them again." },
    ]
}

fn size(p: &Path) -> u64 {
    if p.is_dir() { dir_bytes(p) } else { std::fs::metadata(p).map(|m| m.len()).unwrap_or(0) }
}

pub fn leftovers() -> Value {
    json!({"ok": true, "groups": groups().iter().map(|g| json!({"key": g.key, "label": g.label, "note": g.note, "safe": g.safe,
        "count": g.paths.iter().filter(|p| p.extension().is_none_or(|x| x != "json")).count(),
        "bytes": g.paths.iter().map(|p| size(p)).sum::<u64>()})).collect::<Vec<_>>()})
}

pub fn cleanup(body: &Value) -> Value {
    let what: Vec<&str> = body["what"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
    if what.is_empty() {
        return json!({"ok": false, "error": "nothing picked"});
    }
    // (between two of them nothing runs, and a waiting one may need its source)
    if crate::convertqueue::active() {
        return json!({"ok": false, "error": "the convert queue is running - wait for it to finish"});
    }
    {
        // under the job's lock, which a starting conversion takes too
        let j = JOB.lock().unwrap_or_else(|e| e.into_inner());
        if j.state == "running" {
            return json!({"ok": false, "error": "a conversion is running - wait for it to finish"});
        }
        if CLEANING.swap(true, Ordering::SeqCst) {
            return json!({"ok": false, "error": "already deleting"});
        }
    }
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            CLEANING.store(false, Ordering::SeqCst);
        }
    }
    let _done = Done;
    let (mut freed, mut errors) = (0u64, Vec::new());
    for g in groups().iter().filter(|g| what.contains(&g.key)) {
        for p in &g.paths {
            let before = size(p);
            let r = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
            if let Err(e) = r {
                errors.push(format!("{}: {e}", p.display()));
            }
            freed += before.saturating_sub(size(p));
        }
        logs::info(format!("convert cleanup: {} ({} items)", g.key, g.paths.len()));
    }
    json!({"ok": errors.is_empty(), "freed": freed, "error": errors.join("; ")})
}
