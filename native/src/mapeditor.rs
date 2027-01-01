//! The Track editor page: the player's map projects, the editor (evoview
//! --edit), building a map with the converter and installing it.
//!
//! A project is a folder with a map.json (format "acecm-map", evoview
//! docs/TRACK_EDITOR.md) in Documents\ACECM maps. ACECM reads only its head
//! and never changes a project it did not just make. A built map is a track
//! folder with a declaration, as the converter writes one, and goes in and out
//! of the game the same way.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::convert::{begin_install, check, converter, game_content, prepare_work, run_converter, valid_id, why_failed, Job, JobEnd, JOB};
use crate::converttrack::{converted_here, install_built};
use crate::{logs, procs, trackimport, viewer};

/// Documents\ACECM maps (the Documents folder may be moved, e.g. to OneDrive).
pub fn root() -> PathBuf {
    if let Ok(d) = std::env::var("ACECM_MAPS") {
        return PathBuf::from(d);
    }
    documents().join("ACECM maps")
}

#[cfg(windows)]
fn documents() -> PathBuf {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders")
        .and_then(|k| k.get_value::<String, _>("Personal")).ok()
        .map(|p| PathBuf::from(p.replace("%USERPROFILE%", &home)))
        .filter(|p| p.is_dir()).unwrap_or_else(|| Path::new(&home).join("Documents"))
}

#[cfg(not(windows))]
fn documents() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Documents")
}

fn out_dir() -> PathBuf {
    crate::paths::data().join("maps_built")
}

fn head(dir: &Path) -> Option<Value> {
    let v: Value = serde_json::from_slice(&std::fs::read(dir.join("map.json")).ok()?).ok()?;
    (v["format"] == "acecm-map").then_some(v)
}

fn folder_ok(f: &str) -> bool {
    !f.is_empty() && f.len() <= 80 && !f.starts_with('.') && f.trim() == f
        && !f.chars().any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c))
}

/// The project folder called `f`, if there is one.
fn project(f: &str) -> Result<(PathBuf, Value), String> {
    if !folder_ok(f) {
        return Err("no such map".into());
    }
    let d = root().join(f);
    let h = head(&d).ok_or_else(|| format!("{} is not a map project", d.display()))?;
    Ok((d, h))
}

fn secs(p: &Path) -> u64 {
    p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
}

/// Can this evoview edit, and this converter build maps?
fn able() -> (bool, bool) {
    let ed = viewer::viewer_exe().is_some_and(|e| crate::evodrive::exe_has(Path::new(&e), "--edit"));
    let bu = converter().is_some_and(|c| crate::evodrive::exe_has(&c, "acecm-map"));
    (ed, bu)
}

/// GET /api/maps
pub fn list() -> Value {
    let mut maps: Vec<Value> = std::fs::read_dir(root()).into_iter().flatten().flatten().filter_map(|e| {
        let d = e.path();
        let h = head(&d)?;
        let id = h["id"].as_str().unwrap_or("").to_string();
        let n = |k: &str| h[k].as_array().map_or(0, |a| a.len());
        let built = out_dir().join(&id).join("ui").join("track_decl.json");
        let edited = secs(&d.join("map.json"));
        Some(json!({"folder": e.file_name().to_string_lossy(), "id": id, "name": h["name"], "author": h["author"],
                    "base": if h["base"]["kind"] == "track" { h["base"]["folder"].clone() } else { json!("") },
                    "roads": n("roads"), "objects": n("objects"), "edited": edited,
                    "built": built.is_file(), "stale": built.is_file() && secs(&built) < edited,
                    "installed": !id.is_empty() && converted_here(&id).is_some(), "roam": !id.is_empty() && roams(&id),
                    "preview": d.join("preview.png").is_file()}))
    }).collect();
    maps.sort_by_key(|m| std::cmp::Reverse(m["edited"].as_u64()));
    let (editor, builder) = able();
    // maps to start from: the installed ones that are not the game's own
    let bases: Vec<Value> = trackimport::track_map(false).iter()
        .filter(|(_, f)| f.as_str().is_some_and(|f| Path::new(&trackimport::tracks_dir()).join(f).join(format!("{f}.scene")).is_file()))
        .map(|(n, f)| json!({"name": n, "folder": f})).collect();
    json!({"ok": true, "game": procs::game_running(), "root": root().to_string_lossy(), "maps": maps, "bases": bases, "stock": stock(), "editor": editor, "builder": builder, "places": editor && crate::realplace::able(),
           "templates": [["empty", "Empty land"], ["small_circuit", "Small circuit"], ["touge", "Mountain road"], ["drift_lot", "Drift lot"],
                         ["city_block", "City block"], ["island", "Island to drive around"]]})
}

/// The game's own tracks, each layout by itself: a map can start from one and
/// becomes a track of its own; the game's stays as it is.
fn stock() -> Vec<Value> {
    if !converter().is_some_and(|c| crate::evodrive::exe_has(&c, "one of the game's own tracks")) {
        return vec![];
    }
    crate::evodrive::tracks(&game_content()).iter().filter(|t| t["folder"].as_str().is_some_and(|f| crate::convert::is_stock("tracks", f))).flat_map(|t| {
        let mut l = t["layouts"].as_array().cloned().unwrap_or_default();
        // (no session of the game uses this one: no rows to make a track of)
        l.retain(|l| l["id"] != "nordschleife_btg");
        // (Mount Panorama names its one layout like no other track; Eifel is
        // the free roam map: it has none)
        if l.is_empty() && t["folder"] != "eifel" {
            l.push(json!({"id": "", "label": ""}));
        }
        let one = l.len() == 1;
        l.into_iter().map(move |l| {
            let name = t["name"].as_str().unwrap_or("");
            json!({"folder": t["folder"], "layout": l["id"], "name": if one { name.to_string() } else { format!("{name}, {}", l["label"].as_str().unwrap_or("")) }})
        })
    }).collect()
}

/// map.json of a map without anything on it yet.
fn bare(id: &str, name: &str, base: &str, layout: &str, template: &str) -> Value {
    let mut v = json!({"format": "acecm-map", "version": 1, "id": id, "name": name, "author": "",
                       "base": if base.is_empty() { json!({"kind": "new"}) } else { json!({"kind": "track", "folder": base}) },
                       "template": template, "roads": [], "junctions": [], "objects": [], "removed": []});
    if !layout.is_empty() {
        v["layout"] = json!({"id": layout, "closed": true});
    }
    v
}

/// "My Map!" -> "my_map", free among the projects, the built and the
/// installed tracks.
fn new_id(name: &str) -> String {
    let mut s = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() { s.push(c) } else if !s.ends_with('_') && !s.is_empty() { s.push('_') }
    }
    let s = s.trim_matches('_').trim_start_matches(|c: char| c.is_ascii_digit() || c == '_').to_string();
    let s = if s.len() < 3 { format!("map_{s}").trim_end_matches('_').to_string() } else { s };
    let base: String = s.chars().take(13).collect::<String>().trim_end_matches('_').to_string();
    let used: Vec<String> = list()["maps"].as_array().map(|a| a.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect()).unwrap_or_default();
    let free = |i: &str| !used.iter().any(|u| u == i) && !Path::new(&trackimport::tracks_dir()).join(i).exists()
        && !crate::convert::is_stock("tracks", i);
    if free(&base) {
        return base;
    }
    (2..1000).map(|n| format!("{base}_{n}")).find(|i| free(i)).unwrap_or(base)
}

/// POST /api/maps/new {name, template? | base?, layout?}
pub fn create(body: &Value) -> Value {
    let fail = |e: String| json!({"ok": false, "error": e});
    // (the game's own tables hold the name; a "|" in a car's crashed it)
    let name: String = body["name"].as_str().unwrap_or("").chars().filter(|c| !c.is_control() && !r#"\/|<>":*?"#.contains(*c)).collect();
    let name = name.trim_matches(['.', ' ']).to_string();
    if name.is_empty() || name.chars().count() > 40 {
        return fail("give the map a name (up to 40 letters)".into());
    }
    let folder = name.clone();
    if !folder_ok(&folder) {
        return fail("that name cannot be used as a folder name".into());
    }
    let dir = root().join(&folder);
    if dir.exists() {
        return fail(format!("there is a map called \"{folder}\" already"));
    }
    let id = new_id(&name);
    let base = body["base"].as_str().unwrap_or("");
    let own = !base.is_empty() && folder_ok(base) && crate::convert::is_stock("tracks", base);
    let layout = body["layout"].as_str().filter(|l| own && l.len() < 60 && l.chars().all(|c| c.is_ascii_alphanumeric() || "_- ".contains(c))).unwrap_or("");
    if !base.is_empty() && !own && !(folder_ok(base) && Path::new(&trackimport::tracks_dir()).join(base).join(format!("{base}.scene")).is_file()) {
        return fail(format!("the map to start from ({base}) is not installed"));
    }
    let template = body["template"].as_str().filter(|t| t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).unwrap_or("empty");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return fail(format!("{}: {e}", dir.display()));
    }
    // the builder knows the templates and the installed maps' own places;
    // without it the editor opens a bare map
    let mut from_builder = false;
    if able().1 && !own {
        let from = Path::new(&trackimport::tracks_dir()).join(base).to_string_lossy().into_owned();
        let (how, what) = if base.is_empty() { ("--template", template) } else { ("--from", from.as_str()) };
        let args = ["map", "new", &dir.to_string_lossy(), "--name", &name, how, what].map(String::from);
        match crate::convert::query(&args) {
            // (our id: free among everything here, which the builder cannot know)
            Ok(_) => if let Some(mut h) = head(&dir) {
                h["id"] = json!(id);
                from_builder = crate::safefs::write_atomic(&dir.join("map.json"), serde_json::to_string_pretty(&h).unwrap_or_default().as_bytes()).is_ok();
            },
            Err(e) => logs::warn(format!("map editor: new map from {what}: {e}")),
        }
    }
    if !from_builder {
        let v = bare(&id, &name, base, layout, template);
        if let Err(e) = crate::safefs::write_atomic(&dir.join("map.json"), serde_json::to_string_pretty(&v).unwrap_or_default().as_bytes()) {
            return fail(e.to_string());
        }
    }
    logs::info(format!("map editor: new map {id} in {}", dir.display()));
    json!({"ok": true, "folder": folder, "id": id})
}

/// POST /api/maps/open {folder, replace?}: the editor.
pub fn open(body: &Value) -> Value {
    let (dir, h) = match project(body["folder"].as_str().unwrap_or("")) { Ok(x) => x, Err(e) => return json!({"ok": false, "error": e}) };
    edit(&dir, h["name"].as_str().unwrap_or(""), body["replace"] == true)
}

/// A map somebody shared (`.acemap`): the editor shows what it is and makes
/// a project of it. `file` may go away afterwards.
pub fn open_shared(file: &Path) -> Value {
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let d = crate::paths::data().join("maps_received");
    let mine = d.join(&name);
    // (the ones before have become projects by now)
    for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
        if e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("acemap")) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    if let Err(e) = std::fs::create_dir_all(&d).and_then(|_| std::fs::copy(file, &mine)) {
        return json!({"ok": false, "error": format!("{}: {e}", mine.display())});
    }
    let mut r = edit(&mine, name.trim_end_matches(".acemap"), false);
    r["kind"] = json!("map");
    r
}

/// The track editor with `what`: a project's folder or a shared map.
fn edit(what: &Path, name: &str, replace: bool) -> Value {
    let Some(exe) = viewer::viewer_exe() else { return json!({"ok": false, "error": "evoview is not here - it comes with ACECM" }) };
    if !able().0 {
        return json!({"ok": false, "error": "this evoview cannot edit maps yet - update ACECM"});
    }
    let pkg = game_content();
    if !pkg.is_file() {
        return json!({"ok": false, "error": "Assetto Corsa EVO's content.kspkg was not found - set the game folder in Settings"});
    }
    let mut env = vec![];
    if let Some(c) = converter().filter(|_| able().1) {
        env.push(("EVOVIEW_MAP_BUILDER".to_string(), c.to_string_lossy().into_owned()));
    }
    env.push(("EVOVIEW_MAP_OUT".to_string(), out_dir().to_string_lossy().into_owned()));
    env.push(("EVOVIEW_MAP_PROJECTS".to_string(), root().to_string_lossy().into_owned()));
    env.push(("EVOVIEW_MAP_TRACKS".to_string(), trackimport::tracks_dir()));
    // (AC1 cars can be test driven: from the install the Convert page uses)
    let ac1 = crate::convert::s(&crate::convert::settings(), "ac1_root");
    if !ac1.is_empty() && Path::new(&ac1).is_dir() {
        env.push(("EVOVIEW_AC1_ROOT".to_string(), ac1));
    }
    env.push(("EVOVIEW_ACECM".to_string(), format!("http://127.0.0.1:{}/api/maps/editor/{}", crate::paths::listen().port, key())));
    crate::evodrive::spawn(&exe, vec![pkg.to_string_lossy().into_owned(), "--edit".into(), what.to_string_lossy().into_owned()], env,
                           format!("track editor: {name}"), vec![], replace)
}

/// What an editor started by this ACECM shows to be let in.
fn key() -> &'static str {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        let mut b = [0u8; 16];
        let _ = getrandom::fill(&mut b);
        b.iter().map(|x| format!("{x:02x}")).collect()
    })
}

/// The editor asks (evoview docs/TRACK_EDITOR.md): `what` is "<key>/built" or
/// "<key>/drive". The answer has `ok` and `message`, words for the map maker.
pub fn from_editor(what: &str, body: &Value) -> Value {
    let no = |e: String| json!({"ok": false, "message": e, "error": e});
    let Some((k, what)) = what.split_once('/') else { return no("not a request of the editor".into()) };
    if k != key() {
        return no("ACECM has been started again since: open the map from ACECM once more".into());
    }
    if what == "cars" {
        let l: Vec<Value> = crate::evodrive::catalog()["cars"].as_array().into_iter().flatten()
            .map(|c| json!({"id": c["id"], "name": c["label"], "mod": c["mod"] == true || c["mod"].as_str().is_some_and(|m| !m.is_empty()), "ac1": c["ac1"] == true})).collect();
        return json!({"ok": !l.is_empty(), "message": if l.is_empty() { "no cars were found" } else { "" }, "cars": l});
    }
    let id = body["id"].as_str().unwrap_or("").to_string();
    if !valid_id("tracks", &id) || crate::convert::is_stock("tracks", &id) {
        return no(format!("the map's id \"{id}\" cannot be used"));
    }
    match what {
        "built" => {
            let dir = PathBuf::from(body["dir"].as_str().unwrap_or(""));
            let Some(conv) = converter() else { return no("this version of ACECM cannot build maps yet".into()) };
            if JOB.lock().unwrap().state == "running" {
                return no("ACECM is busy with another build - try again when it is done".into());
            }
            let c = check(&conv, &["check-track".into(), dir.to_string_lossy().into_owned(), game_content().to_string_lossy().into_owned()]);
            if c["ok"] != true {
                logs::warn(format!("map editor: {id} failed the check: {c}"));
                return no("the built map failed ACECM's check and was not put in the game (see Diagnostics)".into());
            }
            let open = procs::game_running();
            match install_built(&dir, &id, &[]) {
                Err(e) => no(e),
                Ok(_) => {
                    logs::info(format!("map editor: {id} is in the game (built in the editor)"));
                    let m = if !open { "it is in the game's list of tracks" }
                        else if crate::liveadd::pending() { "the game is open: it gets the map when you are in the garage" }
                        else { "the game is open: it reads the new version the next time you load the map" };
                    json!({"ok": true, "message": m, "game": open})
                }
            }
        }
        "share" => {
            // only what was built for this ACECM, never any other folder
            let dir = PathBuf::from(body["dir"].as_str().unwrap_or(""));
            let ours = matches!((std::fs::canonicalize(&dir), std::fs::canonicalize(out_dir())), (Ok(a), Ok(b)) if a.parent() == Some(&b))
                && dir.file_name().is_some_and(|n| n == id.as_str()) && dir.join("ui").join("track_decl.json").is_file();
            if !ours {
                return no("the map is not built yet - build it first".into());
            }
            let from = std::fs::read(dir.join("ui").join("track_decl.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|d| d["based_on"].as_str().map(String::from)).unwrap_or_default();
            if !from.is_empty() && crate::convert::is_stock("tracks", &from) {
                return no("this map is made from one of the game's own tracks: share the project instead, it holds only your changes".into());
            }
            match crate::install::export_built(&id, &dir) {
                Ok((file, size)) => json!({"ok": true, "message": format!("{} MB, in your Downloads folder", (size >> 20).max(1)), "file": file}),
                Err(e) => no(e),
            }
        }
        "drive" => {
            let open = procs::game_running();
            let r = drive(&id);
            if r["ok"] != true {
                let e = r["error"].as_str().unwrap_or("could not start");
                return no(if e == "pick a car first" { "choose a car in ACECM first (Play)".into() } else { e.into() });
            }
            json!({"ok": true, "message": if open { "the game goes there now" } else { "the game is starting, about half a minute" }, "game": open})
        }
        _ => no("this ACECM does not know that request".into()),
    }
}

/// Is the built map one to roam, streets with traffic and no race track
/// (the builder says so), and can the game take it as that?
fn to_roam(decl: &Value, can: bool) -> bool {
    can && decl["freeroam"] == true
}
pub fn roams(id: &str) -> bool {
    crate::converttrack::decl_of(id).is_some_and(|d| to_roam(&d, crate::startpatch::has(crate::startpatch::Mod::Live)))
}

/// Drive a built map: free roam with traffic on one with streets, which in a
/// practice session would have a lap timer and a wrong direction.
pub fn drive(id: &str) -> Value {
    let Some(name) = crate::converttrack::decl_of(id).and_then(|d| d["display_name"].as_str().map(String::from)) else {
        return json!({"ok": false, "error": "the map is not in the game yet - build it first"});
    };
    crate::drive::start(&if roams(id) { json!({"via": "roam", "fr_map": name, "fr_place": ""}) } else { json!({"via": "sp", "custom_track": name, "game_mode": "PRACTICE"}) })
}

/// POST /api/maps/build {folder, install}: a job of the converter's kind
/// (GET /api/convert/status shows it).
pub fn build(body: &Value) -> Value {
    let fail = |e: String| json!({"ok": false, "error": e});
    let (dir, h) = match project(body["folder"].as_str().unwrap_or("")) { Ok(x) => x, Err(e) => return fail(e) };
    let install = body["install"] != false;
    let id = h["id"].as_str().unwrap_or("").to_string();
    if !valid_id("tracks", &id) || crate::convert::is_stock("tracks", &id) {
        return fail(format!("the map's id \"{id}\" cannot be used: 3 to 16 characters of a-z, 0-9 and _, starting with a letter"));
    }
    let Some(conv) = converter().filter(|_| able().1) else { return fail("this version of ACECM cannot build maps yet".into()) };
    // (a map the running game knows can be built again: install_built)
    if install && procs::game_running() && converted_here(&id).is_none() && !crate::livetracks::able() {
        return fail("Close the game first: this map is new to it, and it reads its list of maps only when it starts.".into());
    }
    if !game_content().is_file() {
        return fail("Assetto Corsa EVO's content.kspkg was not found - set the game folder in Settings".into());
    }
    let out = out_dir();
    if let Err(e) = prepare_work(&out, 2 << 30) {
        return fail(e);
    }
    {
        let mut j = JOB.lock().unwrap();
        if j.state == "running" {
            return fail(format!("already working on {}", j.car));
        }
        if crate::convertclean::CLEANING.load(std::sync::atomic::Ordering::SeqCst) {
            return fail("old files are being deleted - try again in a moment".into());
        }
        *j = Job::running(format!("map:{id}"), id.clone());
    }
    let args: Vec<String> = ["map", "build", &dir.to_string_lossy(), &out.to_string_lossy(), "--content", &game_content().to_string_lossy(),
                             "--tracks", &trackimport::tracks_dir()].map(String::from).to_vec();
    logs::info(format!("map editor: building {id}"));
    std::thread::spawn(move || {
        let _end = JobEnd;
        let Some((code, secs, mut cancelled)) = run_converter(&conv, &args, &out) else { return };
        let built = out.join(&id);
        let mut res = Map::new();
        let mut ok = code == 0 && built.join("ui").join("track_decl.json").is_file() && !cancelled;
        if ok {
            let c = check(&conv, &["check-track".into(), built.to_string_lossy().into_owned(), game_content().to_string_lossy().into_owned()]);
            if c["ok"] != true {
                ok = false;
                res.insert("error".into(), json!("the built map failed the check - not installed (see Details)"));
            }
            res.insert("check".into(), c);
            if !begin_install() {
                (ok, cancelled) = (false, true);
            }
        }
        res.insert("built".into(), json!(ok));
        if ok && install {
            match install_built(&built, &id, &[]) {
                Ok((v, _)) => { res.insert("installed".into(), json!([v])); }
                Err(e) => { ok = false; res.insert("error".into(), json!(e)); }
            }
        } else if !ok {
            let e = if cancelled { "cancelled".to_string() } else { why_failed(code, &JOB.lock().unwrap().lines) };
            res.entry("error").or_insert_with(|| json!(e));
        }
        res.insert("ok".into(), json!(ok));
        res.insert("secs".into(), json!((secs * 10.0).round() / 10.0));
        logs::info(format!("map editor: {id}: ok={ok} {secs:.0} s"));
        let mut j = JOB.lock().unwrap();
        j.state = if ok { "done" } else if cancelled { "cancelled" } else { "error" };
        j.secs = secs;
        j.result = Value::Object(res);
    });
    json!({"ok": true, "started": true, "id": h["id"]})
}

/// POST /api/maps/remove {folder}: the project goes to `_removed` beside the
/// others, never away for good.
pub fn remove(body: &Value) -> Value {
    let (dir, _) = match project(body["folder"].as_str().unwrap_or("")) { Ok(x) => x, Err(e) => return json!({"ok": false, "error": e}) };
    let bin = root().join("_removed");
    let to = bin.join(format!("{} {}", dir.file_name().unwrap_or_default().to_string_lossy(), crate::convert::now()));
    match std::fs::create_dir_all(&bin).and_then(|_| std::fs::rename(&dir, &to)) {
        Ok(_) => json!({"ok": true, "kept": to.to_string_lossy()}),
        Err(e) => json!({"ok": false, "error": format!("could not move the map: {e} (is it open in the editor?)")}),
    }
}

/// GET /api/maps/preview?folder=
pub fn preview(folder: &str) -> Option<PathBuf> {
    project(folder).ok().map(|(d, _)| d.join("preview.png")).filter(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_make_ids() {
        for (n, id) in [("My Map!", "my_map"), ("24h", "map_h"), ("Übungsplatz Süd", "bungsplatz_s"), ("--", "map")] {
            let i = new_id(n);
            assert!(i == id || i.starts_with(id), "{n}: {i}");
            assert!(valid_id("tracks", &i), "{n}: {i}");
        }
        assert!(new_id("a very long name for a map").len() <= 16);
    }

    #[test]
    fn only_our_editor_is_heard() {
        let b = json!({"id": "my_map", "dir": "C:\\nowhere"});
        assert!(from_editor("built", &b)["ok"] == false);
        assert!(from_editor("0123/built", &b)["message"].as_str().unwrap().contains("open the map from ACECM"));
        let k = key();
        assert!(k.len() == 32 && k == key());
        assert!(from_editor(&format!("{k}/drive"), &json!({"id": "imola"}))["ok"] == false);
        assert!(from_editor(&format!("{k}/other"), &b)["ok"] == false);
    }

    /// Only a folder that a build made may be packed, whatever is asked.
    #[test]
    fn only_built_maps_are_shared() {
        let d = std::env::temp_dir().join(format!("acecm_share_{}", std::process::id())).join("some_map");
        std::fs::create_dir_all(d.join("ui")).unwrap();
        std::fs::write(d.join("ui").join("track_decl.json"), "{}").unwrap();
        let ask = |dir: &str| from_editor(&format!("{}/share", key()), &json!({"id": "some_map", "name": "Some map", "dir": dir}));
        for dir in [d.to_string_lossy().as_ref(), "", "..", "C:\\"] {
            let r = ask(dir);
            assert!(r["ok"] == false && r["message"].as_str().unwrap().contains("not built"), "{dir}: {r}");
        }
        std::fs::remove_dir_all(d.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_map_from_one_of_the_games_tracks_names_its_layout() {
        let v = bare("my_imola", "My Imola", "imola", "imola", "empty");
        assert_eq!((v["base"]["kind"].as_str(), v["base"]["folder"].as_str(), v["layout"]["id"].as_str()), (Some("track"), Some("imola"), Some("imola")));
        let v = bare("m", "M", "", "", "touge");
        assert!(v["base"]["kind"] == "new" && v.get("layout").is_none() && v["template"] == "touge");
    }

    /// Streets with traffic are driven in free roam, a race track and a map
    /// that the builder says nothing about in a practice session.
    #[test]
    fn maps_with_streets_are_for_roaming() {
        assert!(to_roam(&json!({"freeroam": true}), true));
        assert!(!to_roam(&json!({"freeroam": true}), false));
        assert!(!to_roam(&json!({"freeroam": false}), true) && !to_roam(&json!({}), true));
        assert!(drive("no_such_map")["error"].as_str().unwrap().contains("build it first"));
    }

    #[test]
    fn projects_are_kept_inside_their_folder() {
        for bad in ["", "..", "a/b", r"a\b", "x:", " x", ".git"] {
            assert!(!folder_ok(bad), "{bad:?}");
        }
        assert!(folder_ok("My Map (2)"));
    }
}
