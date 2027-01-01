//! Convert an Assetto Corsa (AC1) track with the bundled converter and
//! install it.
//!
//! `aceconv track <ac1 dir> <work> --id <id>` writes <work>\<id>\
//! (static_mesh, textures, containers, ...) plus ui\track_decl.json: the
//! exact tracks.table / track_containers.table rows. The converter never
//! writes the game's files. Installing - only when the user asks for it -
//! copies the folder into the game's mods and swaps those rows into
//! content.kspkg (old rows for the same folder or name, and those of an
//! earlier conversion it replaces, go first), through the same backed-up,
//! verified, roll-back-able writer as track deploy.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::convert::{begin_install, check, converter, default_ids, game_content, history, history_id, is_stock, kn5_protected, last_of, now, record, run_converter, s, settings, valid_folder, valid_id, why_failed, Job, JobEnd, JOB};
use crate::{livetracks, logs, mods, procs};

pub(crate) fn has_layouts(dir: &Path) -> bool {
    !layouts(dir).is_empty()
}

pub(crate) fn layouts(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).map(|r| r.flatten().filter(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        n != "ui" && n != "skins" && crate::convert::is_dir_entry(e) && e.path().join("data").join("surfaces.ini").is_file()
    }).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

pub(crate) fn ui_track(dir: &Path, layout: Option<&str>) -> Map<String, Value> {
    let mut m = Map::new();
    let cands: Vec<PathBuf> = layout.map(|l| dir.join("ui").join(l).join("ui_track.json")).into_iter().chain([dir.join("ui").join("ui_track.json")]).collect();
    for p in cands {
        let Ok(b) = std::fs::read(&p) else { continue };
        let t: String = String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').chars().map(|c| if c == '\t' || c == '\r' || c == '\n' { ' ' } else { c }).collect();
        let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
        for k in ["name", "country", "city", "length", "pitboxes", "author", "description", "tags", "width", "run", "version", "url"] {
            if let Some(x) = v.get(k) {
                m.insert(k.into(), match x {
                    Value::String(st) => json!(st.trim()),
                    Value::Array(a) => json!(a.iter().filter_map(|t| t.as_str()).map(|t| t.trim()).collect::<Vec<_>>().join(", ")),
                    o => json!(o.to_string()),
                });
            }
        }
        break;
    }
    m
}

fn root() -> PathBuf {
    Path::new(&s(&settings(), "ac1_root")).join("content").join("tracks")
}

static TRACK_CACHE: crate::convert::ListCache = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// What the list says of one track folder (None: not a track).
fn track_entry(p: &Path) -> Option<Map<String, Value>> {
    let ls = layouts(p);
    if ls.is_empty() && !p.join("data").join("surfaces.ini").is_file() {
        return None;
    }
    let mut t = ui_track(p, ls.first().map(|x| x.as_str()));
    t.insert("layouts".into(), json!(ls));
    let used = used_kn5_stamps(p);
    t.insert("protected".into(), json!(used.iter().any(|(k, st)| crate::convert::kn5_protected_at(k, *st))));
    t.insert("encrypted".into(), json!(used.iter().any(|(k, st)| crate::convert::kn5_marked_at(k, *st))));
    Some(t)
}

/// GET /api/convert/tracks
pub fn tracks() -> Value {
    let root = root();
    let cands = crate::convert::source_items("tracks");
    if !root.is_dir() && cands.is_empty() {
        return json!({"ok": false, "error": format!("No Assetto Corsa tracks folder at {}", root.display()), "tracks": []});
    }
    let hist = history();
    let work = crate::convert::out_dir();
    let mut out = Vec::new();
    for (p, base) in crate::convert::entries_of(cands, &TRACK_CACHE, track_entry) {
        let folder = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut t = base;
        t.insert("folder".into(), json!(folder));
        if !p.starts_with(&root) {
            t.insert("from".into(), json!(p.parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default()));
        }
        let key = format!("track:{folder}");
        let mut last = last_of(&hist, &key, "tracks");
        if last.is_object() {
            // the converted folder is there, passed its check, and can be
            // installed without converting again
            let good = last.get("built").or(last.get("ok")) == Some(&json!(true));
            // converting it again keeps to the layouts it has
            if !last["older"].is_null() {
                last["layouts"] = json!(layouts_in(last["id"].as_str().unwrap_or("-")));
            }
            last["built"] = json!(good && work.join(last["id"].as_str().unwrap_or("-")).join("ui").join("track_decl.json").is_file());
        }
        t.insert("last".into(), last);
        out.push(t);
    }
    let folders: Vec<String> = out.iter().filter_map(|t| t.get("folder").and_then(|v| v.as_str()).map(String::from)).collect();
    let ids = default_ids("tracks", &folders);
    let mut out: Vec<Value> = out.into_iter().map(|mut t| {
        let f = t["folder"].as_str().unwrap_or("").to_string();
        let id = history_id(&hist, &format!("track:{f}"), "tracks").or_else(|| ids.get(&f).cloned()).unwrap_or_default();
        t.insert("id".into(), json!(id));
        Value::Object(t)
    }).collect();
    let key = |v: &Value| v["name"].as_str().or(v["folder"].as_str()).unwrap_or("").to_lowercase();
    out.sort_by_key(key);
    crate::convert::locks_flush();
    let lost = crate::convert::older_lost(&hist, "tracks", &folders.into_iter().collect());
    json!({"ok": true, "root": root.to_string_lossy(), "tracks": out, "lost": lost})
}

/// The AC1 layouts an installed conversion was made from (its own record).
fn layouts_in(id: &str) -> Vec<String> {
    let Some(d) = converted_here(id) else { return vec![] };
    let decl: Value = std::fs::read(d.join("ui").join("track_decl.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    decl["layouts"].as_array().into_iter().flatten().filter_map(|l| l["ac1_layout"].as_str()).filter(|l| !l.is_empty()).map(String::from).collect()
}

/// ui/<layout>/{preview,outline}.png (any layout when none is named), then
/// ui/{preview,outline}.png; the preview falls back to the outline.
pub fn image(folder: &str, layout: &str, outline: bool) -> Option<PathBuf> {
    if !valid_folder(folder) || (!layout.is_empty() && !valid_folder(layout)) {
        return None;
    }
    let dir = crate::convert::source_item("tracks", folder)?;
    let lays: Vec<String> = if layout.is_empty() { layouts(&dir) } else { vec![layout.to_string()] };
    let names: &[&str] = if outline { &["outline.png"] } else { &["preview.png", "outline.png"] };
    let mut c: Vec<PathBuf> = Vec::new();
    for n in names {
        c.extend(lays.iter().map(|l| dir.join("ui").join(l).join(n)));
        c.push(dir.join("ui").join(n));
    }
    c.into_iter().find(|p| p.is_file())
}

/// The kn5 files the layouts actually load (the FILE= lines of models*.ini,
/// else <folder>.kn5). Spare copies kept in sub-folders ("Enhanced Version")
/// don't count towards a track being locked.
pub(crate) fn used_kn5s(dir: &Path) -> Vec<PathBuf> {
    used_kn5_stamps(dir).into_iter().map(|k| k.0).collect()
}

/// ... with each one's stamp. Most are in the track's own folder, whose
/// listing has them (a big track names hundreds, and asking each opens it).
fn used_kn5_stamps(dir: &Path) -> Vec<(PathBuf, (u64, u64))> {
    use crate::convert::stamp_of;
    let own: std::collections::HashMap<String, (u64, u64)> = crate::convert::car_kn5_stamps(dir).into_iter()
        .filter_map(|(p, st)| Some((p.file_name()?.to_string_lossy().to_lowercase(), st))).collect();
    let mut seen = std::collections::HashSet::new();
    let mut v: Vec<(PathBuf, (u64, u64))> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if !(n.starts_with("models") && n.ends_with(".ini")) {
                continue;
            }
            let Ok(text) = std::fs::read(e.path()) else { continue };
            for line in String::from_utf8_lossy(&text).lines() {
                let Some((k, val)) = line.split_once('=') else { continue };
                if !k.trim().eq_ignore_ascii_case("file") {
                    continue;
                }
                let val = val.trim().replace('\\', "/");
                let p = dir.join(&val);
                if !seen.insert(p.clone()) {
                    continue;
                }
                let st = own.get(&val.to_lowercase()).copied().or_else(|| stamp_of(&p).filter(|_| p.is_file()));
                if let Some(st) = st {
                    v.push((p, st));
                }
            }
        }
    }
    if v.is_empty() {
        let own = dir.join(format!("{}.kn5", dir.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()));
        if let Some(st) = stamp_of(&own).filter(|_| own.is_file()) {
            v.push((own, st));
        } else {
            return track_kn5s(dir).into_iter().filter_map(|p| stamp_of(&p).map(|st| (p, st))).collect();
        }
    }
    v
}

/// Every .kn5 of a track (models_*.ini can point into sub-folders).
fn track_kn5s(dir: &Path) -> Vec<PathBuf> {
    fn walk(d: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if crate::convert::is_dir_entry(&e) {
                // skins / ui / extension / ai / data never hold models and can
                // hold hundreds of files (the panel waited on them)
                let n = e.file_name().to_string_lossy().to_lowercase();
                if depth < 3 && !matches!(n.as_str(), "skins" | "ui" | "extension" | "ai" | "data" | "sfx" | "texture" | "textures") {
                    walk(&p, depth + 1, out);
                }
            } else if p.extension().map(|x| x.eq_ignore_ascii_case("kn5")).unwrap_or(false) {
                out.push(p);
            }
        }
    }
    let mut v = Vec::new();
    walk(dir, 0, &mut v);
    v.sort();
    v
}

/// The folder to convert from: the AC1 track, or a replacement copy the user
/// points at (say an unencrypted copy its author sent).
fn source_dir(body: &Value, folder: &str) -> Result<PathBuf, String> {
    let src = body.get("source").and_then(|v| v.as_str()).unwrap_or("").trim().trim_matches('"').to_string();
    if src.is_empty() {
        return Ok(crate::convert::source_item("tracks", folder).unwrap_or_else(|| root().join(folder)));
    }
    let p = PathBuf::from(&src);
    if !p.is_absolute() || !p.is_dir() {
        return Err(format!("{src} is not a folder"));
    }
    if layouts(&p).is_empty() && !p.join("data").join("surfaces.ini").is_file() {
        return Err(format!("{src} doesn't look like an Assetto Corsa track folder (no data\\surfaces.ini)"));
    }
    Ok(p)
}

/// GET /api/convert/track_info?track=<folder>[&source=<dir>]: everything
/// worth seeing before a conversion.
pub fn info(folder: &str, source: &str) -> Value {
    if !valid_folder(folder) {
        return json!({"ok": false, "error": "pick a track"});
    }
    let dir = match source_dir(&json!({"source": source}), folder) {
        Ok(d) => d,
        Err(e) => return json!({"ok": false, "error": e}),
    };
    if !dir.is_dir() {
        return json!({"ok": false, "error": format!("{} not found", dir.display())});
    }
    let ls = layouts(&dir);
    let lays: Vec<Value> = if ls.is_empty() {
        vec![json!({"layout": "", "ui": ui_track(&dir, None), "outline": image(folder, "", true).is_some()})]
    } else {
        ls.iter().map(|l| json!({"layout": l, "ui": ui_track(&dir, Some(l)), "outline": image(folder, l, true).is_some()})).collect()
    };
    let mut total = 0u64;
    let used = used_kn5s(&dir);
    let files: Vec<Value> = track_kn5s(&dir).iter().map(|p| {
        let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        total += size;
        let in_use = used.contains(p);
        json!({"name": p.strip_prefix(&dir).unwrap_or(p).to_string_lossy(), "size": size, "protected": in_use && kn5_protected(p), "unused": !in_use})
    }).collect();
    let locked = files.iter().filter(|f| f["protected"].as_bool() == Some(true)).count();
    let ext = dir.join("extension").join("ext_config.ini").is_file();
    // track skins: skins\cm_skins\<name> (Content Manager) and skins\<name>
    let mut skins: Vec<String> = Vec::new();
    for base in [dir.join("skins").join("cm_skins"), dir.join("skins")] {
        if let Ok(rd) = std::fs::read_dir(&base) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if e.path().is_dir() && n != "cm_skins" && !skins.contains(&n) {
                    skins.push(n);
                }
            }
        }
    }
    skins.sort();
    // the converter fills placeholder textures from the first Content
    // Manager skin (by name), and reads the others not at all
    let mut cm: Vec<String> = std::fs::read_dir(dir.join("skins").join("cm_skins")).map(|r| r.flatten().filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    cm.sort();
    json!({"ok": true, "folder": folder, "dir": dir.to_string_lossy(), "source": !source.trim().is_empty(),
        "layouts": lays, "files": files, "kn5_bytes": total, "protected_files": locked, "csp_config": ext, "skins": skins,
        "skin_used": cm.first(), "earlier": crate::convert::earlier(Path::new(&mods::client_mods_dir()), "tracks", &dir)})
}

/// POST /api/convert/track_open {track, file?, source?}: show the track
/// folder (or select one of its files) in Explorer.
pub fn open(body: &Value) -> Value {
    let folder = body.get("track").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if !valid_folder(&folder) {
        return json!({"ok": false, "error": "pick a track"});
    }
    let dir = match source_dir(body, &folder) {
        Ok(d) => d,
        Err(e) => return json!({"ok": false, "error": e}),
    };
    let file = body.get("file").and_then(|v| v.as_str()).unwrap_or("");
    // only a file inside the track, no climbing out
    let target = if file.is_empty() {
        None
    } else if !crate::acemod::safe_rel(file) || !dir.join(file).is_file() {
        return json!({"ok": false, "error": "no such file"});
    } else {
        Some(dir.join(file))
    };
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let mut cmd = std::process::Command::new(Path::new(&windir).join("explorer.exe"));
    match &target {
        // explorer reads its command line itself: only the path is quoted
        #[cfg(windows)]
        Some(p) => { use std::os::windows::process::CommandExt; cmd.raw_arg(format!("/select,\"{}\"", p.display())) }
        #[cfg(not(windows))]
        Some(p) => cmd.arg(p),
        None => cmd.arg(&dir),
    };
    match cmd.spawn() {
        Ok(_) => json!({"ok": true}),
        Err(e) => json!({"ok": false, "error": e.to_string()}),
    }
}

pub(crate) fn unhex(st: &str) -> Option<Vec<u8>> {
    if st.len() % 2 != 0 {
        return None;
    }
    (0..st.len()).step_by(2).map(|i| u8::from_str_radix(&st[i..i + 2], 16).ok()).collect()
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<u64> {
    std::fs::create_dir_all(dst)?;
    let mut n = 0;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let (a, b) = (e.path(), dst.join(e.file_name()));
        if a.is_dir() {
            n += copy_dir(&a, &b)?;
        } else {
            std::fs::copy(&a, &b)?;
            n += 1;
        }
    }
    Ok(n)
}

/// The rows `drop` matches out, `add` in. ⚠ A track can have a row that names
/// none of its files (only common cameras): known by being the same row, or
/// each new build would add it once more.
fn with_containers(tc: &[u8], drop: &dyn Fn(&[u8]) -> bool, add: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    crate::tracktables::replace_rows_exact(tc, &|r| drop(r) || add.iter().any(|a| a == r), add)
}

/// Edit both tables in place: drop rows `drop_*` matches, add `add_*`.
fn write_tables(drop_track: &dyn Fn(&[u8]) -> bool, drop_cont: &dyn Fn(&[u8]) -> bool, add_track: &[Vec<u8>], add_cont: &[Vec<u8>]) -> Result<Value, String> {
    let pkg = PathBuf::from(crate::trackdeploy::client_kspkg().ok_or("client content.kspkg not found")?);
    let _lock = crate::archlock::lock()?;
    let (tk, tc) = match (crate::trackdeploy::read_entry(&pkg, r"system\tracks.table"), crate::trackdeploy::read_entry(&pkg, r"system\track_containers.table")) {
        (Some(a), Some(b)) => (a, b),
        _ => return Err("client archive has no system tables".into()),
    };
    let new_tk = crate::tracktables::replace_rows_exact(&tk, drop_track, add_track)?;
    let new_tc = with_containers(&tc, drop_cont, add_cont)?;
    let written = crate::kspkg_write::write_inplace(&pkg, &[(r"system\tracks.table".into(), new_tk), (r"system\track_containers.table".into(), new_tc)])?;
    let check = crate::kspkg_write::verify(&pkg);
    if !crate::trackdeploy::table_write_ok(&check) {
        let undone = crate::kspkg_write::undo_inplace(&pkg, &written);
        return Err(format!("content.kspkg failed verification after the table write (rolled back: {})", undone.is_ok()));
    }
    crate::trackdeploy::forget_track_map();
    Ok(json!({"backup": written.get("backup").cloned().unwrap_or(Value::Null)}))
}

/// Rows of the track ids `ids` (by folder) or named `name`.
pub(crate) fn matchers(ids: &[String], name: &str) -> (impl Fn(&[u8]) -> bool, impl Fn(&[u8]) -> bool) {
    let folders: Vec<String> = ids.iter().map(|id| format!("content\\tracks\\{id}").to_lowercase()).collect();
    let needles: Vec<String> = folders.iter().map(|f| format!("{f}\\")).collect();
    let low = name.to_lowercase();
    let low2 = low.clone();
    let t = move |r: &[u8]| {
        let (n, b) = crate::tracktables::track_row_name_base(r);
        b.map(|b| folders.contains(&b.to_lowercase())).unwrap_or(false) || (!low.is_empty() && n.map(|n| n.to_lowercase() == low).unwrap_or(false))
    };
    let c = move |r: &[u8]| {
        let (n, paths) = crate::tracktables::container_row_name_paths(r);
        paths.iter().any(|p| { let p = p.to_lowercase(); needles.iter().any(|x| p.contains(x)) }) || (!low2.is_empty() && n.map(|n| n.to_lowercase() == low2).unwrap_or(false))
    };
    (t, c)
}

/// The rows of the track in `dir` for the game's two tables: those of its
/// declaration, and one for free roam (freeroam.rs).
fn rows_of(decl: &Value, dir: &Path) -> Result<(Vec<u8>, Vec<Vec<u8>>), String> {
    let row = decl["tracks_table_row"].as_str().and_then(unhex).ok_or("declaration without a tracks.table row")?;
    let crs: Vec<Vec<u8>> = decl["container_rows"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().and_then(unhex)).collect()).unwrap_or_default();
    if crs.is_empty() {
        return Err("declaration without container rows".into());
    }
    Ok((row, crate::freeroam::client_rows(dir, decl["display_name"].as_str().unwrap_or(""), crs)))
}

/// Swap the declaration rows into the client content.kspkg; the rows of
/// `also` (earlier conversions this one replaces) go too.
fn declare(decl: &Value, id: &str, also: &[String]) -> Result<Value, String> {
    let (row, crs) = rows_of(decl, &tracks_dir().join(id))?;
    let mut ids = vec![id.to_string()];
    ids.extend(also.iter().cloned());
    // rows go by folder only: a name match could be another track's
    // (install_built refuses a clashing name first)
    let (t, c) = matchers(&ids, "");
    write_tables(&t, &c, &[row], &crs)
}

/// Rows that could not be written because the game ran: track ids, written
/// before its next start.
fn due_file() -> PathBuf {
    crate::paths::data().join("track_rows_due.json")
}

fn due() -> Vec<String> {
    std::fs::read(due_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub(crate) fn rows_due() -> bool {
    !due().is_empty()
}

/// The two tables as the running game has them (or will, in the garage).
fn tables_now() -> Result<(Vec<u8>, Vec<u8>), String> {
    if let Some(t) = livetracks::tables() {
        return Ok(t);
    }
    let pkg = PathBuf::from(crate::trackdeploy::client_kspkg().ok_or("client content.kspkg not found")?);
    match (crate::trackdeploy::read_entry(&pkg, r"system\tracks.table"), crate::trackdeploy::read_entry(&pkg, r"system\track_containers.table")) {
        (Some(a), Some(b)) => Ok((a, b)),
        _ => Err("client archive has no system tables".into()),
    }
}

/// The running game gets this track's rows, through tables of its own.
fn give_rows(decl: &Value, id: &str) -> Result<(), String> {
    let (row, crs) = rows_of(decl, &tracks_dir().join(id))?;
    let (tk, tc) = tables_now()?;
    let (t, c) = matchers(&[id.to_string()], "");
    let new = (crate::tracktables::replace_rows_exact(&tk, &t, &[row])?, with_containers(&tc, &c, &crs)?);
    livetracks::give((&new.0, &new.1), decl["display_name"].as_str().unwrap_or(id))
}

/// Before the game starts: the rows of maps that were built while it ran.
/// (and as soon as it is seen closed, startup.rs)
pub fn write_due_rows() {
    if !rows_due() || livetracks::game() {
        return;
    }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let ids = due();
    let left: Vec<String> = ids.into_iter().filter(|id| match decl_of(id) {
        None => false,
        Some(d) => declare(&d, id, &[]).map_err(|e| logs::warn(format!("the list entry of {id} was not brought up to date: {e}"))).is_err(),
    }).collect();
    if left.is_empty() {
        livetracks::clear();
    }
    crate::liveadd::forget_tracks();
    let _ = if left.is_empty() { std::fs::remove_file(due_file()) } else { crate::safefs::write_atomic(&due_file(), json!(left).to_string().as_bytes()) };
}

/// The running game's lists fit this map: the same containers are there. Its
/// row in the track list may differ (length, pit boxes), and the one for free
/// roam (earlier ACECMs did not write it); true: it does.
fn known_to_the_game(decl: &Value, id: &str, dir: &Path) -> Result<bool, String> {
    let (tk, tc) = tables_now()?;
    let (t, c) = matchers(&[id.to_string()], "");
    let pick = |blob: &[u8], m: &dyn Fn(&[u8]) -> bool| -> Result<Vec<Vec<u8>>, String> {
        let out = std::cell::RefCell::new(vec![]);
        crate::tracktables::replace_rows_exact(blob, &|r| { if m(r) { out.borrow_mut().push(r.to_vec()); } false }, &[])?;
        let mut v = out.into_inner();
        v.sort();
        Ok(v)
    };
    let (row, mut want) = rows_of(decl, dir)?;
    want.sort();
    let mut have = pick(&tc, &|r| c(r) || want.iter().any(|w| w == r))?;
    let same = have == want;
    for l in [&mut have, &mut want] {
        l.retain(|r| !crate::freeroam::is_roam_row(r));
    }
    if have != want {
        return Err("Close the game first: it does not know this map yet (or not all of its parts), and reads its list of maps only when it starts.".into());
    }
    Ok(!same || pick(&tk, &t)? != [row])
}

/// Free roam alone on the installed map `id`: can the game's lists do that?
/// Ok(false): only with the game closed and `roam_rows_now`.
pub fn roam_ready(id: &str) -> Result<bool, String> {
    let d = decl_of(id).ok_or("this map was not made with ACECM, so you cannot drive there alone")?;
    let dir = tracks_dir().join(id);
    if !rows_of(&d, &dir)?.1.iter().any(|r| crate::freeroam::is_roam_row(r)) {
        return Err("this map has no pit or grid places to start from".into());
    }
    Ok(matches!(known_to_the_game(&d, id, &dir), Ok(false)))
}

pub fn roam_rows_now(id: &str) -> Result<(), String> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    declare(&decl_of(id).ok_or("the map is gone")?, id, &[]).map(|_| ())
}

/// Another installed track (not one of `ours`) already called `name` in
/// tracks.table: its folder. Two tracks of one name break the game's lists.
fn name_clash(name: &str, ours: &[String]) -> Result<Option<String>, String> {
    let tk = tables_now()?.0;
    let mine: Vec<String> = ours.iter().map(|i| format!(r"content\tracks\{i}").to_lowercase()).collect();
    Ok(crate::tracktables::track_rows(&tk)?.into_iter()
        .find(|(n, b)| n.trim().eq_ignore_ascii_case(name.trim()) && !mine.contains(&b.to_lowercase()))
        .map(|(_, b)| b))
}

/// The declaration's `ui_files` as (source, destination): from = relative
/// to the track folder, to = relative to the mods folder (the track picture
/// and map under uiresources\images\...). Anything that would climb out of
/// either, or land outside uiresources, is skipped.
fn ui_files(decl: &Value, track_dir: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mods = PathBuf::from(mods::client_mods_dir());
    let safe = |r: &str| !r.is_empty() && !r.contains(':') && !r.starts_with(['\\', '/'])
        && r.split(['\\', '/']).all(|p| !p.is_empty() && p != "." && p != "..");
    let local = |r: &str| r.replace('/', "\\");
    decl["ui_files"].as_array().map(|a| a.iter().filter_map(|f| {
        let (from, to) = (f["from"].as_str()?, f["to"].as_str()?);
        (safe(from) && safe(to) && local(to).to_lowercase().starts_with(r"uiresources\"))
            .then(|| (track_dir.join(local(from)), mods.join(local(to))))
    }).collect()).unwrap_or_default()
}

/// Take a converted track's UI files out of the mods folder.
fn remove_ui_files(track_dir: &Path) -> usize {
    let Some(decl) = std::fs::read(track_dir.join("ui").join("track_decl.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { return 0 };
    ui_files(&decl, track_dir).iter().filter(|(_, to)| std::fs::remove_file(to).is_ok()).count()
}

/// Copy a track's UI files into the mods folder.
fn place_ui_files(decl: &Value, track_dir: &Path) -> Result<Vec<String>, String> {
    let mut ui = Vec::new();
    for (from, to) in ui_files(decl, track_dir) {
        if let Some(p) = to.parent() {
            std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        std::fs::copy(&from, &to).map_err(|e| format!("copy to {}: {e}", to.display()))?;
        ui.push(to.to_string_lossy().into_owned());
    }
    Ok(ui)
}

/// One track install or removal at a time (the Convert page, a dropped
/// .acemod and Remove may overlap).
pub(crate) static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Install a converted track folder `built` as `id`: name check, files into
/// the mods, its UI images, then the declaration rows (and those of the
/// earlier conversions in `replace`, which go). Ok = (what was done,
/// replaced folders). ⚠ On an error (disk full, content.kspkg locked) the
/// copy installed before is put back: its rows are still in the game's
/// tables, and a listed track without its files does not load.
pub fn install_built(built: &Path, id: &str, replace: &[String]) -> Result<(Value, Vec<String>), String> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let running = livetracks::game();
    let decl: Value = serde_json::from_slice(&std::fs::read(built.join("ui").join("track_decl.json")).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    if decl["track_id"].as_str() != Some(id) {
        return Err(format!("{} declares track {:?}, not {id}", built.display(), decl["track_id"].as_str().unwrap_or("")));
    }
    if is_stock("tracks", id) {
        return Err(format!("{id} is one of the game's own tracks - convert under another id"));
    }
    // the rows are written as they are: they must be this track's
    let row_ok = decl["tracks_table_row"].as_str().and_then(unhex).is_some_and(|r| {
        let (n, b) = crate::tracktables::track_row_name_base(&r);
        n.as_deref() == decl["display_name"].as_str() && b.is_some_and(|b| b.eq_ignore_ascii_case(&format!("content\\tracks\\{id}")))
    });
    if !row_ok {
        return Err(format!("the declaration of {id} is for another track - not installed"));
    }
    if let Some((from, _)) = ui_files(&decl, built).into_iter().find(|(f, _)| !f.is_file()) {
        return Err(format!("the declaration lists {} but it is not there", from.display()));
    }
    // the running game reads a map's files anew each time it loads it
    let mut later = false;
    if running {
        later = match known_to_the_game(&decl, id, built) {
            // (with the live mod a new track, or a changed entry, goes in too)
            Err(_) if livetracks::able() => true,
            r => r?,
        };
        crate::roammap::leave_track(id)?;
    }
    // only earlier conversions (they carry a declaration) are replaced
    let old: Vec<String> = replace.iter().filter(|o| !o.eq_ignore_ascii_case(id) && converted_here(o).is_some()).cloned().collect();
    let name = decl["display_name"].as_str().unwrap_or("").to_string();
    let mut ours = vec![id.to_string()];
    ours.extend(old.iter().cloned());
    if running && !old.is_empty() {
        return Err("Close the game first: another version of this track is to be replaced.".into());
    }
    if let Some(other) = name_clash(&name, &ours)? {
        return Err(format!("another installed track ({other}) is already called \"{name}\" - remove it (or tick Replace when it is an earlier conversion) and install again"));
    }
    let tracks = tracks_dir();
    let dst = tracks.join(id);
    if dst.exists() && converted_here(id).is_none() {
        return Err(format!("{} exists and was not made by the converter - not replacing it", dst.display()));
    }
    if let Some(e) = crate::install::room_for(&dst, crate::acemod::dir_bytes(built)) {
        return Err(e);
    }
    std::fs::create_dir_all(&tracks).map_err(|e| format!("{}: {e}", tracks.display()))?;
    // copied beside the tracks folder, then swapped in by renames
    let stage = crate::install::staging_dir(&tracks.to_string_lossy())?;
    let (fresh, before) = (stage.join("new"), stage.join("old"));
    let swapped = std::cell::Cell::new(false);
    let r = (|| -> Result<(Value, u64, Vec<String>), String> {
        let n = copy_dir(built, &fresh).map_err(|e| format!("copy to {}: {e}", fresh.display()))?;
        if dst.exists() {
            std::fs::rename(&dst, &before).map_err(|e| format!("{} is in use ({e}) - close what has it open", dst.display()))?;
            remove_ui_files(&before);
        }
        std::fs::rename(&fresh, &dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        swapped.set(true);
        let ui = place_ui_files(&decl, &dst)?;
        if running {
            if later {
                let mut ids = due();
                ids.retain(|i| i != id);
                ids.push(id.to_string());
                crate::safefs::write_atomic(&due_file(), json!(ids).to_string().as_bytes()).map_err(|e| e.to_string())?;
                if livetracks::able() {
                    give_rows(&decl, id)?;
                }
            }
            return Ok((json!({"while_running": true}), n, ui));
        }
        Ok((declare(&decl, id, &old)?, n, ui))
    })();
    if r.is_err() && swapped.get() {
        // the new copy out again
        remove_ui_files(&dst);
        let _ = std::fs::remove_dir_all(&dst);
    }
    if r.is_err() && before.exists() {
        if let Err(e) = std::fs::rename(&before, &dst) {
            // never delete the only copy
            return Err(format!("{} - and the earlier copy could not be put back ({e}): it is at {}", r.unwrap_err(), before.display()));
        }
        if let Some(d) = decl_of(id) {
            let _ = place_ui_files(&d, &dst);
        }
    }
    let _ = std::fs::remove_dir_all(&stage);
    let (mut d, n, ui) = r?;
    let mut replaced = Vec::new();
    for o in &old {
        if let Some(p) = converted_here(o) {
            remove_ui_files(&p);
            if std::fs::remove_dir_all(&p).is_ok() {
                replaced.push(p.to_string_lossy().into_owned());
            }
        }
    }
    d["files"] = json!(n);
    d["ui_files"] = json!(ui);
    d["to"] = json!(dst.to_string_lossy());
    logs::info(format!("convert: installed track {id} ({n} files, {} UI files, replaced {replaced:?})", ui.len()));
    crate::install::mods_changed(&[], &old.iter().filter(|o| converted_here(o).is_none()).cloned().collect::<Vec<_>>());
    Ok((d, replaced))
}

/// POST /api/convert/track_install {id, dir?, replace?}: install an already
/// converted track - <work>\<id>, or `dir` (a converted folder declaring it).
pub fn install_api(body: &Value) -> Value {
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if !valid_id("tracks", &id) {
        return json!({"ok": false, "error": "bad track id"});
    }
    let replace: Vec<String> = body.get("replace").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string())
        .filter(|x| !x.eq_ignore_ascii_case(&id) && valid_folder(x) && x.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')).collect()).unwrap_or_default();
    let dir = body.get("dir").and_then(|v| v.as_str()).map(|s| s.trim().trim_matches('"').to_string()).filter(|s| !s.is_empty());
    let built = match dir {
        Some(d) if Path::new(&d).is_absolute() => PathBuf::from(d),
        Some(_) => return json!({"ok": false, "error": "dir must be an absolute folder"}),
        None => PathBuf::from(s(&settings(), "out_dir")).join(&id),
    };
    if JOB.lock().unwrap().state == "running" {
        return json!({"ok": false, "error": "a conversion is running"});
    }
    match install_built(&built, &id, &replace) {
        Ok((d, rep)) => {
            crate::convert::built_placed(&id);
            json!({"ok": true, "installed": d, "replaced": rep})
        }
        Err(e) => json!({"ok": false, "error": e}),
    }
}

/// Remove what a stopped or failed run left at <work>\<id>: the converter
/// refuses to write over a folder without a declaration, so one Stop kept
/// that track from ever converting again. Only a folder it started itself
/// (containers\ and ui\ made, no declaration yet) goes.
fn clear_partial(out: &Path, id: &str) {
    let d = out.join(id);
    if out != tracks_dir() && d.join("containers").is_dir() && d.join("ui").is_dir() && !d.join("ui").join("track_decl.json").is_file() {
        let _ = std::fs::remove_dir_all(&d);
    }
}

pub(crate) fn tracks_dir() -> PathBuf {
    PathBuf::from(mods::client_mods_dir()).join("content").join("tracks")
}

/// A converted track's folder in the mods (it carries ui\track_decl.json).
pub(crate) fn converted_here(id: &str) -> Option<PathBuf> {
    let d = tracks_dir().join(id);
    d.join("ui").join("track_decl.json").is_file().then_some(d)
}

/// POST /api/convert/track_start {track, id, install, source?, replace: [old ids]}
pub fn start(body: &Value) -> Value {
    let track = body.get("track").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let install = body.get("install").and_then(|v| v.as_bool()).unwrap_or(true);
    let replace: Vec<String> = body.get("replace").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string())
        .filter(|x| !x.eq_ignore_ascii_case(&id) && valid_folder(x) && x.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')).collect()).unwrap_or_default();
    let layouts: Vec<String> = body.get("layouts").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty() && valid_folder(x)).collect()).unwrap_or_default();
    if !valid_folder(&track) {
        return json!({"ok": false, "error": "pick a track"});
    }
    if !valid_id("tracks", &id) {
        return json!({"ok": false, "error": "a track id is 3 to 16 characters of a-z, 0-9 and _, starting with a letter"});
    }
    if is_stock("tracks", &id) {
        return json!({"ok": false, "error": format!("{id} is one of the game's own tracks - pick another id")});
    }
    if let Some(r) = crate::convert::taken("tracks", &format!("track:{track}"), &id, body) {
        return r;
    }
    if install && procs::game_running() && !livetracks::able() {
        return json!({"ok": false, "error": "Close the game first: installing a track changes content.kspkg, which the game keeps open."});
    }
    let st = settings();
    // (only a copy the user pointed at; else it is looked up again)
    let source = body["source"].as_str().unwrap_or("").trim().to_string();
    let ac1 = match source_dir(body, &track) {
        Ok(d) => d,
        Err(e) => return json!({"ok": false, "error": e}),
    };
    let Some(conv) = converter() else {
        return json!({"ok": false, "error": "the converter is missing from this build"});
    };
    let out = PathBuf::from(s(&st, "out_dir"));
    if !ac1.is_dir() {
        return json!({"ok": false, "error": format!("AC1 track not found: {}", ac1.display())});
    }
    if !game_content().is_file() {
        return json!({"ok": false, "error": "Assetto Corsa EVO's content.kspkg was not found - set the game folder in Settings"});
    }
    if used_kn5s(&ac1).iter().any(|k| kn5_protected(k)) {
        return json!({"ok": false, "error": "This track is protected by its author (CSP encryption), so it can't be converted. If the author sent you an unencrypted copy, point \"Convert from\" at it."});
    }
    if let Err(e) = crate::convert::prepare_work(&out, 2 << 30) {
        return json!({"ok": false, "error": e});
    }
    {
        let mut j = JOB.lock().unwrap();
        if j.state == "running" {
            return json!({"ok": false, "busy": true, "error": format!("already converting {}", j.car)});
        }
        if crate::convertclean::CLEANING.load(std::sync::atomic::Ordering::SeqCst) {
            return json!({"ok": false, "busy": true, "error": "old files are being deleted - try again in a moment"});
        }
        *j = Job::running(format!("track:{track}"), id.clone());
    }
    let mut args = vec!["track".to_string(), ac1.to_string_lossy().into_owned(), out.to_string_lossy().into_owned(), "--id".into(), id.clone()];
    if !layouts.is_empty() {
        args.push("--layouts".into());
        args.push(layouts.join(","));
    }
    logs::info(format!("convert track: {track} -> {id}"));
    std::thread::spawn(move || {
        let _end = JobEnd;
        clear_partial(&out, &id);
        let Some((code, secs, mut cancelled)) = run_converter(&conv, &args, &out) else { return };
        clear_partial(&out, &id);
        let built = out.join(&id);
        let decl_path = built.join("ui").join("track_decl.json");
        let mut res = Map::new();
        let mut ok = code == 0 && decl_path.is_file() && !cancelled;
        // never install what the validator rejects
        if ok {
            let c = check(&conv, &["check-track".into(), built.to_string_lossy().into_owned(), game_content().to_string_lossy().into_owned()]);
            if c["ok"] != true {
                ok = false;
                res.insert("error".into(), json!("the converted track failed the pre-install check - not installed (see Details)"));
            }
            res.insert("check".into(), c);
            // Stop during the check
            if !begin_install() {
                (ok, cancelled) = (false, true);
                res.insert("error".into(), json!("cancelled"));
            }
        }
        // a good build whose install fails (a name clash, the game open)
        // can be installed later without converting again
        let good = ok;
        res.insert("built".into(), json!(good));
        res.insert("code".into(), json!(code));
        res.insert("secs".into(), json!((secs * 10.0).round() / 10.0));
        res.insert("folder".into(), json!(built.to_string_lossy()));
        let mut installed = Vec::new();
        let mut replaced = Vec::new();
        if ok && install {
            let r = install_built(&built, &id, &replace).map(|(d, rep)| { replaced.extend(rep); d });
            match r {
                Ok(v) => installed.push(v),
                Err(e) => {
                    ok = false;
                    res.insert("error".into(), json!(e));
                }
            }
        } else if !ok {
            res.entry("error").or_insert_with(|| json!(if cancelled { "cancelled".to_string() } else { why_failed(code, &JOB.lock().unwrap().lines) }));
        }
        res.insert("ok".into(), json!(ok));
        let placed = ok && !installed.is_empty();
        res.insert("installed".into(), json!(installed));
        res.insert("replaced".into(), json!(replaced));
        let result = Value::Object(res);
        logs::info(format!("convert track: {id}: ok={ok} {secs:.0} s"));
        // ⚠ the history before the state: the page re-reads the list the
        // moment it sees the job end
        if !cancelled {
            record("tracks", format!("track:{track}"), json!({"id": id, "scheme": 2, "at": now(), "ok": ok, "built": good, "secs": (secs * 10.0).round() / 10.0, "source": source,
                "check": result.get("check").map(|c| json!({"errors": c["errors"], "warnings": c["warnings"]}))}), placed);
        }
        let mut j = JOB.lock().unwrap();
        j.state = if ok { "done" } else if cancelled { "cancelled" } else { "error" };
        j.secs = secs;
        j.result = result;
    });
    json!({"ok": true, "started": true})
}

/// POST /api/convert/track_uninstall {id}: rows out of content.kspkg,
/// folder out of the mods.
pub fn uninstall(body: &Value) -> Value {
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if !valid_folder(&id) || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return json!({"ok": false, "error": "bad id"});
    }
    if livetracks::game() {
        return json!({"ok": false, "error": "Close the game first."});
    }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(dst) = converted_here(&id) else {
        return json!({"ok": false, "error": format!("{} is not a converted track", tracks_dir().join(&id).display())});
    };
    let (t, c) = matchers(&[id.clone()], "");
    // (also its row that names none of its files, see with_containers)
    let own: Vec<Vec<u8>> = decl_of(&id).and_then(|d| Some(d["container_rows"].as_array()?.iter().filter_map(|v| v.as_str().and_then(unhex)).collect())).unwrap_or_default();
    if let Err(e) = write_tables(&t, &|r| c(r) || own.iter().any(|o| o == r), &[], &[]) {
        return json!({"ok": false, "error": e});
    }
    crate::install::mods_changed(&[], &[id.clone()]);
    // moved aside whole, then deleted: a file in use leaves the folder as it
    // is (and Remove can be pressed again), never half of it
    let moved = crate::install::staging_dir(&tracks_dir().to_string_lossy()).and_then(|st| {
        std::fs::rename(&dst, st.join("old")).map(|_| st.clone()).map_err(|e| { let _ = std::fs::remove_dir_all(&st); e.to_string() })
    });
    let stage = match moved {
        Ok(s) => s,
        Err(e) => return json!({"ok": false, "error": format!("{id} is out of the game's track list, but {} could not be deleted ({e}) - close what has it open, then remove it again", dst.display())}),
    };
    let ui = remove_ui_files(&stage.join("old"));
    let _ = std::fs::remove_dir_all(&stage);
    logs::info(format!("convert: removed track {id}"));
    json!({"ok": true, "removed": dst.to_string_lossy(), "removed_ui_files": ui})
}

// ------------------------------------------------ sessions on converted tracks --

/// A converted track's declaration (<mods>\content\tracks\<folder>\ui\track_decl.json).
pub fn decl_of(folder: &str) -> Option<Value> {
    if !valid_folder(folder) {
        return None;
    }
    let p = tracks_dir().join(folder).join("ui").join("track_decl.json");
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// The sessions a converted track declares, one per layout: {track (the
/// tracks.table name), layout (its layout_name), event_names {race,
/// time_attack, practice, hotstint}, length_m}. These, never the AC1 folder
/// names, are what a game mode save must name.
pub fn decl_sessions(folder: &str) -> Option<Vec<Value>> {
    let d = decl_of(folder)?;
    let track = d["display_name"].as_str().unwrap_or("").to_string();
    let out: Vec<Value> = d["layouts"].as_array()?.iter().filter_map(|l| {
        let layout = l["layout_name"].as_str().or(l["name"].as_str())?.to_string();
        let ev = l.get("event_names").filter(|e| e.is_object())?.clone();
        Some(json!({"track": track, "layout": layout, "event_names": ev, "length_m": l.get("length_m").cloned().unwrap_or(Value::Null)}))
    }).collect();
    (!track.is_empty() && !out.is_empty()).then_some(out)
}

/// The event name of a session for a game mode (GameModeType_PRACTICE, ...).
pub fn event_for_mode(event_names: &Value, mode: &str) -> Option<String> {
    let m = mode.to_uppercase();
    let key = if m.contains("TIME_ATTACK") { "time_attack" } else if m.contains("HOT") { "hotstint" }
        else if m.contains("RACE") { "race" } else { "practice" };
    event_names.get(key).and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(String::from)
}

/// Does the client's track_containers.table hold an event of that name
/// (with that layout name, when the row carries one)? None = unreadable.
pub fn tables_have_event(event: &str, layout: &str) -> Option<bool> {
    let tc = tables_now().ok()?.1;
    let rows = crate::tracktables::container_rows_named(&tc).ok()?;
    Some(rows.iter().any(|(n, l)| n.eq_ignore_ascii_case(event) && (layout.is_empty() || l.is_empty() || l.eq_ignore_ascii_case(layout))))
}
