//! Free roam on a custom map: what the dedicated server needs for it. (The
//! players need only the map: the server sends them the rest.)
//!
//! The stock server offers free roam on Eifel alone. For another track of its
//! archive it takes three things, put in place whenever such a server starts,
//! since both a game update and a new deploy take them out:
//!
//! * `track_containers.table`: a row "Freeroam", modelled on Eifel's (f3 = 1 is
//!   the mode, f9 the number of places, f16 = f17 = 1), listing the scenes of
//!   the track's layout;
//! * `freeroam_spawns.table`: groups of places to start from. ⚠ Without one the
//!   server uses Eifel's, and the cars fall through empty air. They are the
//!   track's own pit places and grid places, copied as they are;
//! * `events_freeroam.json` beside the server: the event, naming the groups.

use std::path::Path;

use md5::Digest;
use serde_json::{json, Value};

use crate::pb::Val;
use crate::tracktables::{self, emit_bytes, varint};
use crate::{kspkg_write, trackdeploy, trackimport};

const SPAWNS: &str = r"system\freeroam_spawns.table";
const CONTAINERS: &str = r"system\track_containers.table";
const LAYOUT: &str = "Freeroam";

fn int(field: u64, n: u64) -> Vec<u8> {
    let mut o = varint(field << 3);
    o.extend(varint(n));
    o
}

/// One group of places: its name and the places' transforms, as stored.
pub struct Group {
    pub name: String,
    pub places: Vec<Vec<u8>>,
    /// a ready row of the map's maker (its id is the one the map's scene
    /// uses), and whether one can start there: not at a petrol station
    row: Option<Vec<u8>>,
    pub start: bool,
}

impl Group {
    fn new(name: String, places: Vec<Vec<u8>>) -> Group {
        Group { name, places, row: None, start: true }
    }
}

/// A place the map builder wrote: {"name", "row": hex of a row of the spawn
/// table}. Taken as it is but for the name, which gets the map's in front.
fn from_row(display: &str, name: &str, hex: &str) -> Option<Group> {
    if hex.len() % 2 != 0 || hex.len() > 200_000 || !hex.is_ascii() {
        return None;
    }
    let row: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok()).collect::<Option<_>>()?;
    let top = crate::pb::walk(&row).ok()?;
    let body = top.iter().find(|f| f.num == 29 && f.wire == 2)?.val.bytes();
    let name = format!("{display} - {name}");
    let (mut out, mut places, mut start) = (vec![], vec![], false);
    for f in crate::pb::walk(body).ok()? {
        match (f.num, f.wire, &f.val) {
            (2, 2, _) => out.extend(emit_bytes(2, name.as_bytes())),
            (n, 2, Val::Bytes(b)) => {
                if n == 6 {
                    places.push(b.to_vec());
                }
                out.extend(emit_bytes(n, b));
            }
            (n, 0, Val::Int(v)) => {
                start |= n == 4 && *v == 1;
                out.extend(int(n, *v));
            }
            _ => return None,
        }
    }
    (!places.is_empty()).then(|| Group { name, places, row: Some(emit_bytes(29, &out)), start })
}

/// The transforms (f4) of the start places in a spawnpoints scene.
fn places(scene: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![];
    for e in crate::pb::walk(scene).unwrap_or_default() {
        if e.num != 2 || e.wire != 2 {
            continue;
        }
        for f in crate::pb::walk(e.val.bytes()).unwrap_or_default() {
            if let (4, 2, Val::Bytes(b)) = (f.num, f.wire, &f.val) {
                out.push(b.to_vec());
                break;
            }
        }
    }
    out
}

fn f32s(field: u64, v: f64) -> Vec<u8> {
    let mut o = varint((field << 3) | 5);
    o.extend((v as f32).to_le_bytes());
    o
}

/// A place's transform as a scene stores it, from [x, y, z, yaw].
fn transform(p: &[f64]) -> Vec<u8> {
    let v = |a: [f64; 3]| -> Vec<u8> { a.iter().enumerate().flat_map(|(i, x)| f32s(i as u64 + 1, *x)).collect() };
    let mut o = emit_bytes(1, &v([p[0], p[1], p[2]]));
    o.extend(emit_bytes(2, &v([0.0, p[3], 0.0])));
    o.extend(emit_bytes(3, &v([1.0, 1.0, 1.0])));
    o
}

/// The places the map's maker named (ui\freeroam.json, written by the map
/// builder): {"places": [{"name", "spots": [[x, y, z, yaw], ...]}]}
fn named(display: &str, dir: &Path) -> Vec<Group> {
    let read = |n: &str| std::fs::read(dir.join("ui").join(n)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let Some(v) = read("free_roam.json").or_else(|| read("freeroam.json")) else { return vec![] };
    let mut out: Vec<Group> = vec![];
    for p in v["places"].as_array().into_iter().flatten().take(100) {
        let name: String = p["name"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(60).collect::<String>().trim().to_string();
        let places: Vec<Vec<u8>> = p["spots"].as_array().into_iter().flatten().take(500)
            .filter_map(|s| s.as_array().map(|a| a.iter().filter_map(|x| x.as_f64()).collect::<Vec<_>>()))
            .filter(|s| s.len() == 4 && s.iter().all(|x| x.is_finite() && x.abs() < 1e6)).map(|s| transform(&s)).collect();
        if name.is_empty() || out.iter().any(|g| g.name == format!("{display} - {name}")) {
            continue;
        }
        if let Some(r) = p["row"].as_str() {
            out.extend(from_row(display, &name, r));
        } else if !places.is_empty() {
            out.push(Group::new(format!("{display} - {name}"), places));
        }
    }
    out
}

/// Where a map lets you start: the places its maker named, its pit places,
/// then its grid.
pub fn groups(display: &str, t: &trackdeploy::TrackFolder) -> Vec<Group> {
    groups_in(&Path::new(&trackimport::tracks_dir()).join(&t.own_folder), display, t)
}

fn groups_in(dir: &Path, display: &str, t: &trackdeploy::TrackFolder) -> Vec<Group> {
    let mut out = named(display, dir);
    for (what, prefix) in [("Pit lane", r"\containers\spawnpoints_pitlane"), ("Start grid", r"\containers\spawnpoints_grid")] {
        let found: Vec<_> = t.files.iter().filter(|(k, _)| k.to_lowercase().contains(prefix)).map(|(_, b)| places(b)).collect();
        // (several layouts: the one with the most places)
        if let Some(p) = found.into_iter().max_by_key(|p| p.len()).filter(|p| !p.is_empty()) {
            out.push(Group::new(format!("{display} - {what}"), p));
        }
    }
    out
}

fn group_row(g: &Group) -> Vec<u8> {
    if let Some(r) = &g.row {
        return r.clone();
    }
    let id = md5::Md5::digest(format!("acecm-freeroam:{}", g.name).as_bytes());
    let mut b = int(1, u64::from_le_bytes(id[..8].try_into().unwrap()));
    b.extend(emit_bytes(2, g.name.as_bytes()));
    b.extend(emit_bytes(3, b"ParkingLot"));
    // a place to start from, and open from the beginning
    b.extend(int(4, 1));
    b.extend(int(5, 1));
    for p in &g.places {
        b.extend(emit_bytes(6, p));
    }
    b.extend(emit_bytes(7, &g.places[0]));
    emit_bytes(29, &b)
}

fn group_name(row: &[u8]) -> String {
    let inner = |d: &[u8], n: u64| crate::pb::walk(d).unwrap_or_default().into_iter()
        .find(|f| f.num == n && f.wire == 2).map(|f| f.val.bytes().to_vec());
    inner(row, 29).and_then(|g| inner(&g, 2)).map(|n| String::from_utf8_lossy(&n).into_owned()).unwrap_or_default()
}

/// The spawn table with this map's groups, at the END: the others keep their
/// places in the list.
fn with_groups(table: &[u8], display: &str, gs: &[Group]) -> Result<Vec<u8>, String> {
    let ours = format!("{display} - ");
    let rows: Vec<Vec<u8>> = gs.iter().map(group_row).collect();
    tracktables::replace_rows_exact(table, &|r| {
        // (of an earlier set-up too, whatever the places were called then)
        group_name(r).starts_with(&ours)
    }, &rows)
}

/// Scenes of a session that free roam goes without.
fn left_out(path: &str) -> bool {
    let n = path.rsplit('\\').next().unwrap_or("").to_lowercase();
    path.contains("common_assets")
        || ["spawnpoints_", "timelines", "camera", "tv", "drs_", "pitlane_zones"].iter().any(|p| n.starts_with(p))
}

/// The start places' scenes that the track's own scene does not bring along:
/// the server wants some ("No starting position!") and quits without.
fn start_scenes(t: &trackdeploy::TrackFolder) -> Vec<String> {
    let main = format!("\\{}.scene", t.folder).to_lowercase();
    let scene = t.files.iter().find(|(k, _)| k.to_lowercase().ends_with(&main) && !k.to_lowercase().contains(r"\containers\")).map(|(_, b)| &b[..]).unwrap_or(b"");
    let mut out: Vec<String> = vec![];
    for what in ["spawnpoints_pitlane", "spawnpoints_grid"] {
        // (one layout's: the one with the most places)
        let best = t.files.iter().filter(|(k, _)| k.to_lowercase().contains(&format!(r"\containers\{what}"))).max_by_key(|(_, b)| places(b).len());
        if let Some((k, _)) = best {
            // named there with "f3 = 1" behind the path: only for sessions that list it
            let file = k.rsplit('\\').next().unwrap_or("");
            let always = memchr::memmem::find(scene, file.as_bytes()).is_some_and(|i| !scene[i + file.len()..].starts_with(&[0x18, 0x01]));
            if !file.is_empty() && !always {
                out.push(k.clone());
            }
        }
    }
    out
}

fn text(b: &[u8], num: u64) -> Vec<String> {
    crate::pb::walk(b).unwrap_or_default().into_iter().filter(|f| f.num == num && f.wire == 2)
        .map(|f| String::from_utf8_lossy(f.val.bytes()).into_owned()).collect()
}

/// A Freeroam row for a track that has other rows, `have` (their contents).
fn new_row(have: &[Vec<u8>], display: &str, folder: &str, layout_scene: &str, starts: &[String], n: usize) -> Vec<u8> {
    let mut scenes: Vec<String> = vec![format!("content\\tracks\\{folder}\\containers\\{layout_scene}.scene")];
    if let Some(b) = have.iter().find(|b| text(b, 1).first().map(String::as_str) != Some(LAYOUT)) {
        for s in text(b, 11) {
            if !left_out(&s) && !scenes.contains(&s) {
                scenes.push(s);
            }
        }
    }
    scenes.extend(starts.iter().cloned());
    let mut b = emit_bytes(1, LAYOUT.as_bytes());
    b.extend(int(3, 1));
    b.extend(int(9, n as u64));
    b.extend(emit_bytes(10, display.as_bytes()));
    for s in &scenes {
        b.extend(emit_bytes(11, s.as_bytes()));
    }
    b.extend(emit_bytes(14, LAYOUT.as_bytes()));
    b.extend(int(16, 1));
    b.extend(int(17, 1));
    emit_bytes(8, &b)
}

/// What a row of the containers table says (its field 8).
fn body(row: &[u8]) -> Vec<u8> {
    crate::pb::walk(row).unwrap_or_default().iter().find(|f| f.num == 8 && f.wire == 2).map(|f| f.val.bytes().to_vec()).unwrap_or_default()
}

pub fn is_roam_row(row: &[u8]) -> bool {
    text(&body(row), 1).first().map(String::as_str) == Some(LAYOUT)
}

/// The containers table with a Freeroam row for a track that has other rows.
fn with_row(table: &[u8], display: &str, folder: &str, layout_scene: &str, starts: &[String], n: usize) -> Result<Vec<u8>, String> {
    let have: Vec<Vec<u8>> = tracktables::container_rows(table, display)?.into_iter().map(|r| r.1).collect();
    let row = new_row(&have, display, folder, layout_scene, starts, n);
    tracktables::replace_rows_exact(table, &|r| is_roam_row(r) && text(&body(r), 10).first().map(String::as_str) == Some(display), &[row])
}

/// The rows a map brings along for the GAME's own list of scenes, and one for
/// free roam when it has places to start from: with it one can drive there
/// alone (`start_place`).
pub fn client_rows(dir: &Path, display: &str, mut rows: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    if rows.is_empty() || rows.iter().any(|r| is_roam_row(r)) {
        return rows;
    }
    let Ok(t) = trackdeploy::read_track_folder(dir, None) else { return rows };
    let most = groups_in(dir, display, &t).iter().filter(|g| g.start).map(|g| g.places.len()).max();
    if let (Some(n), Some((_, layout))) = (most, t.containers.iter().find(|(r, _)| r == "layout")) {
        let have: Vec<Vec<u8>> = rows.iter().map(|r| body(r)).collect();
        rows.push(new_row(&have, display, &t.folder, layout, &start_scenes(&t), n));
    }
    rows
}

/// Driving alone on a map of one's own: (the full name of the place `want`, or
/// of the first, and the game's table of places with this map's in it).
pub fn start_place(display: &str, want: &str) -> Result<(String, Vec<u8>), String> {
    let gs = groups(display, &installed(display)?);
    let starts = || gs.iter().filter(|g| g.start);
    let at = starts().find(|g| short(&g.name) == want || g.name == want).or_else(|| starts().next())
        .ok_or(format!("'{display}' has no place to start from"))?;
    let pkg = trackdeploy::client_kspkg().ok_or("client content.kspkg not found")?;
    let table = trackdeploy::read_entry(Path::new(&pkg), SPAWNS).ok_or("the game has no table of start places")?;
    Ok((at.name.clone(), with_groups(&table, display, &gs)?))
}

/// A place's name without its map's.
fn short(name: &str) -> &str {
    name.rsplit(" - ").next().unwrap_or("")
}

fn event(display: &str, gs: &[Group]) -> Value {
    let gs: Vec<&Group> = gs.iter().filter(|g| g.start).collect();
    json!({"track": display, "layout": LAYOUT, "event_name": LAYOUT, "track_length": 0,
           "max_pit_slot": gs.iter().map(|g| g.places.len()).max().unwrap_or(1),
           "spawns": gs.iter().map(|g| json!({"name": g.name, "max_pit_slot": g.places.len()})).collect::<Vec<_>>(),
           "is_rolling_start_allowed": false})
}

/// The server's free roam events with this one (in place of an older one).
fn with_event(list: &Value, ev: &Value) -> Value {
    let mut l = list.clone();
    if !l["events"].is_array() {
        l = json!({"events": []});
    }
    let a = l["events"].as_array_mut().unwrap();
    match a.iter_mut().find(|e| e["track"] == ev["track"]) {
        Some(e) => *e = ev.clone(),
        None => a.push(ev.clone()),
    }
    l
}

fn installed(display: &str) -> Result<trackdeploy::TrackFolder, String> {
    let folder = trackimport::track_map(false).get(display).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let dir = Path::new(&trackimport::tracks_dir()).join(&folder);
    if folder.is_empty() || !dir.is_dir() {
        return Err(format!("the map '{display}' is not installed here - only installed custom maps can host free roam"));
    }
    trackdeploy::read_track_folder(&dir, None)
}

/// What a map offers for free roam: {ok, spawns, traffic} for the server form.
pub fn map_info(display: &str) -> Value {
    if display.trim().is_empty() {
        return json!({"ok": true, "spawns": crate::serverproc::freeroam_spawns(), "traffic": true});
    }
    match installed(display) {
        Ok(t) => {
            let gs = groups(display, &t);
            let ok = !gs.is_empty();
            json!({"ok": ok, "spawns": gs.iter().filter(|g| g.start).map(|g| short(&g.name).to_string()).collect::<Vec<_>>(),
                   "traffic": has_traffic(display),
                   "error": if ok { Value::Null } else { json!("this map has no pit or grid places to start from") }})
        }
        Err(e) => json!({"ok": false, "spawns": [], "traffic": false, "error": e}),
    }
}

/// The maps of one's own that one can drive alone on: [{name, folder}]. (Only
/// a look whether they have pit or grid places: `map_info` reads them.)
pub fn own_maps() -> Value {
    let root = trackimport::tracks_dir();
    let mut out: Vec<Value> = trackimport::track_map(false).iter().filter_map(|(name, f)| {
        let folder = f.as_str().filter(|f| !f.is_empty())?;
        let dir = Path::new(&root).join(folder);
        let starts = || std::fs::read_dir(dir.join("containers")).into_iter().flatten().flatten().any(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.starts_with("spawnpoints_pitlane") || n.starts_with("spawnpoints_grid")
        });
        (dir.join("ui").join("track_decl.json").is_file() && starts()).then(|| json!({"name": name, "folder": folder}))
    }).collect();
    out.sort_by_key(|m| m["name"].as_str().unwrap_or("").to_lowercase());
    json!(out)
}

/// Does the map bring roads for the traffic? (Few do; without them it is off.)
pub fn has_traffic(display: &str) -> bool {
    let folder = trackimport::track_map(false).get(display).and_then(|v| v.as_str()).unwrap_or("").to_string();
    !folder.is_empty() && std::fs::read_dir(Path::new(&trackimport::tracks_dir()).join(folder)).into_iter().flatten().flatten()
        .any(|e| e.file_name().to_string_lossy().to_lowercase().ends_with(".roadcache"))
}

/// Make sure the server can run free roam on `display`, a track it already
/// has. {ok, changed}
pub fn ensure(display: &str) -> Value {
    let server = crate::detect::effective_server_dir();
    match installed(display) {
        Ok(t) => ensure_in(Path::new(&server), &trackdeploy::server_kspkg(), display, &t, true),
        Err(e) => json!({"ok": false, "error": e}),
    }
}

pub fn ensure_in(server: &Path, pkg: &Path, display: &str, t: &trackdeploy::TrackFolder, check_running: bool) -> Value {
    let fail = |e: String| json!({"ok": false, "error": e});
    let gs = groups(display, t);
    if gs.is_empty() {
        return fail(format!("'{display}' has no pit or grid places to start from, so it cannot host free roam"));
    }
    let Some(layout) = t.containers.iter().find(|(r, _)| r == "layout").map(|(_, s)| s.clone()) else {
        return fail(format!("'{display}' has no layout"));
    };
    let _lock = match crate::archlock::lock() { Ok(g) => g, Err(e) => return fail(e) };
    let (Some(tc), Some(ts)) = (trackdeploy::read_entry(pkg, CONTAINERS), trackdeploy::read_entry(pkg, SPAWNS)) else {
        return fail("this server has no free roam (its spawn table is missing) - update the dedicated server".into());
    };
    let most = gs.iter().map(|g| g.places.len()).max().unwrap_or(1);
    let (new_tc, new_ts) = match (with_row(&tc, display, &t.folder, &layout, &start_scenes(t), most), with_groups(&ts, display, &gs)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) => return fail(format!("table edit failed: {e}")),
    };
    let list_at = server.join("events_freeroam.json");
    let list: Value = match std::fs::read(&list_at).map(|b| serde_json::from_slice(&b)) {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return fail(format!("events_freeroam.json cannot be read: {e}")),
        Err(_) => return fail("this server has no events_freeroam.json - update the dedicated server".into()),
    };
    let new_list = with_event(&list, &event(display, &gs));
    let mut changes: Vec<(String, Vec<u8>)> = vec![];
    if new_tc != tc {
        changes.push((CONTAINERS.into(), new_tc));
    }
    if new_ts != ts {
        changes.push((SPAWNS.into(), new_ts));
    }
    // a map deployed before it had roads for the traffic, or with older ones
    if let Some((k, b)) = t.files.iter().find(|(k, _)| k.to_lowercase().ends_with(".roadcache")) {
        if trackdeploy::read_entry(pkg, k).as_ref() != Some(b) {
            changes.push((k.clone(), b.clone()));
        }
    }
    let changed = !changes.is_empty() || new_list != list;
    if !changes.is_empty() {
        if check_running && trackdeploy::server_running() {
            return fail(format!("'{display}' has to be set up for free roam first, and a running server holds the files - stop your other servers once, then start this one"));
        }
        let written = match kspkg_write::write_inplace(pkg, &changes) { Ok(w) => w, Err(e) => return fail(e) };
        let check = kspkg_write::verify(pkg);
        if !trackdeploy::table_write_ok(&check) {
            let undone = kspkg_write::undo_inplace(pkg, &written);
            return json!({"ok": false, "error": "the server archive failed verification after the write", "detail": check, "rolled_back": undone.is_ok()});
        }
    }
    if new_list != list {
        let b = serde_json::to_vec_pretty(&new_list).unwrap_or_default();
        if let Err(e) = crate::safefs::write_atomic(&list_at, &b) {
            return fail(format!("could not write {}: {e}", list_at.display()));
        }
    }
    json!({"ok": true, "changed": changed, "spawns": gs.iter().map(|g| format!("{} ({})", g.name, g.places.len())).collect::<Vec<_>>()})
}

/// The number the server knows a start place by (`freeroam_spawn_park`): its
/// position among ALL the places to start from in the spawn table, Eifel's
/// towns first. ⚠ Not its position in the event's own list: with that the car
/// starts at Eifel's coordinates, in empty air.
fn number_in(table: &[u8], name: &str) -> Option<usize> {
    let top = crate::pb::walk(table).ok()?;
    let rows = crate::pb::walk(top.first()?.val.bytes()).ok()?;
    rows.iter().filter(|r| r.num == 3 && r.wire == 2).filter(|r| {
        crate::pb::walk(r.val.bytes()).unwrap_or_default().iter().filter(|g| g.num == 29 && g.wire == 2).any(|g| {
            crate::pb::walk(g.val.bytes()).unwrap_or_default().iter().any(|f| f.num == 4 && matches!(f.val, Val::Int(1)))
        })
    }).position(|r| group_name(r.val.bytes()) == name)
}

/// ... of the event's `n`th place.
pub fn place_number(ev: &Value, n: usize) -> Option<usize> {
    let name = ev["spawns"][n]["name"].as_str()?;
    number_in(&trackdeploy::read_entry(&trackdeploy::server_kspkg(), SPAWNS)?, name)
}

/// The event of `display` in the server's list.
pub fn find_event(events: &[Value], display: &str) -> Option<Value> {
    events.iter().find(|e| e["track"] == display).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(n: usize) -> Vec<u8> {
        (0..n).flat_map(|i| {
            let mut e = emit_bytes(1, format!("pit_spawn_{i}").as_bytes());
            e.extend(int(2, 1));
            e.extend(emit_bytes(4, &emit_bytes(1, &[i as u8; 3])));
            emit_bytes(2, &e)
        }).collect()
    }

    fn track() -> trackdeploy::TrackFolder {
        trackdeploy::TrackFolder {
            folder: "my_map".into(), own_folder: "my_map".into(), layout: "x".into(),
            files: vec![(r"content\tracks\my_map\containers\spawnpoints_pitlane.scene".into(), scene(3)),
                        (r"content\tracks\my_map\containers\spawnpoints_grid.scene".into(), scene(2))],
            containers: vec![("layout".into(), "layout_x".into())],
        }
    }

    /// ACECM_TEST_SERVER=<a COPY of the server folder>, ACECM_TEST_TRACK=<a
    /// track folder>, ACECM_TEST_NAME=<its name>: deploys it there, sets it up
    /// for free roam and prints the start options.
    #[test]
    fn a_real_server_folder() {
        let (Ok(s), Ok(t), Ok(name)) = (std::env::var("ACECM_TEST_SERVER"), std::env::var("ACECM_TEST_TRACK"), std::env::var("ACECM_TEST_NAME")) else { return };
        let (s, t) = (std::path::PathBuf::from(s), std::path::PathBuf::from(t));
        let pkg = s.join("content.kspkg");
        let r = trackdeploy::deploy_native_into(&pkg, &t, false, None, Some(&name), false);
        assert_eq!(r["ok"], true, "{r}");
        let f = trackdeploy::read_track_folder(&t, None).unwrap();
        let r = ensure_in(&s, &pkg, &name, &f, false);
        println!("first: {r}");
        assert_eq!((&r["ok"], &r["changed"]), (&json!(true), &json!(true)));
        let r = ensure_in(&s, &pkg, &name, &f, false);
        assert_eq!((&r["ok"], &r["changed"]), (&json!(true), &json!(false)), "{r}");
        let mut p = Value::Object(crate::serverproc::template());
        for (k, v) in [("game_mode", json!("FREEROAM")), ("fr_map", json!(name)), ("tcp_port", json!(9740)), ("http_port", json!(8099)),
                       ("damage_pct", json!(std::env::var("ACECM_TEST_DAMAGE").ok().and_then(|v| v.parse::<i64>().ok()).unwrap_or(100)))] {
            p[k] = v;
        }
        let (cfg, season) = crate::serverproc::build_blobs(&p).unwrap();
        assert_eq!((season["event"]["track"].as_str(), season["event"]["layout"].as_str()), (Some(name.as_str()), Some(LAYOUT)));
        if let Ok(o) = std::env::var("ACECM_TEST_OUT") {
            std::fs::write(o, json!([cfg, season]).to_string()).unwrap();
        }
    }

    #[test]
    fn places_come_from_the_track() {
        let gs = groups("My Map", &track());
        assert_eq!(gs.iter().map(|g| (g.name.as_str(), g.places.len())).collect::<Vec<_>>(),
                   [("My Map - Pit lane", 3), ("My Map - Start grid", 2)]);
        // twice is the same as once, and another map's stay
        let empty = emit_bytes(2, &emit_bytes(1, b""));
        let other = with_groups(&empty, "Other", &gs[..1]).unwrap();
        let once = with_groups(&other, "My Map", &gs).unwrap();
        assert_eq!(once, with_groups(&once, "My Map", &gs).unwrap());
        assert_eq!(number_in(&once, "My Map - Start grid"), Some(1));
        assert_eq!(number_in(&once, "Nowhere"), None);
        assert!(once.len() > other.len());
    }

    #[test]
    fn a_maker_names_places() {
        let d = std::env::temp_dir().join(format!("acecm_fr_{}", std::process::id()));
        std::fs::create_dir_all(d.join("ui")).unwrap();
        std::fs::write(d.join("ui").join("freeroam.json"),
            r#"{"places": [{"name": "Harbour", "spots": [[1, 2, 3, 90], [4, 5, 6]]}, {"name": "", "spots": [[1, 2, 3, 4]]}, {"name": "Empty", "spots": []},
                {"name": "Petrol", "row": "ea010d08071203506574320212003a00"}, {"name": "Broken", "row": "ea01zz"}]}"#).unwrap();
        let g = named("My Map", &d);
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(g.iter().map(|g| (g.name.as_str(), g.places.len(), g.start)).collect::<Vec<_>>(),
                   [("My Map - Harbour", 1, true), ("My Map - Petrol", 1, false)]);
        assert_eq!(group_name(&group_row(&g[1])), "My Map - Petrol");
        // the same bytes a scene holds: position, then rotation about y
        let t = crate::pb::walk(&g[0].places[0]).unwrap();
        assert_eq!(t.iter().map(|f| f.num).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(crate::pb::walk(t[1].val.bytes()).unwrap()[1].val.bytes(), 90f32.to_le_bytes());
    }

    #[test]
    fn the_row_lists_the_layout_only() {
        let mut b = emit_bytes(1, b"x Practice");
        b.extend(emit_bytes(10, b"My Map"));
        for s in ["layout_x", "race_scenery", "timelines", "spawnpoints_grid", "pitlane_zones"] {
            b.extend(emit_bytes(11, format!("content\\tracks\\my_map\\containers\\{s}.scene").as_bytes()));
        }
        let table = emit_bytes(2, &emit_bytes(3, &emit_bytes(8, &b)));
        let once = with_row(&table, "My Map", "my_map", "layout_x", &[], 3).unwrap();
        assert_eq!(once, with_row(&once, "My Map", "my_map", "layout_x", &[], 3).unwrap());
        let rows = tracktables::container_rows(&once, "My Map").unwrap();
        assert_eq!(rows.len(), 2);
        let t = String::from_utf8_lossy(&rows[1].1).into_owned();
        assert!(t.contains("layout_x.scene") && t.contains("race_scenery") && !t.contains("timelines") && !t.contains("spawnpoints"));
        // start places the main scene does not load are listed; those it does, not
        let mut t = track();
        assert_eq!(start_scenes(&t).len(), 2);
        t.files.push((r"content\tracks\my_map\my_map.scene".into(), b"..\\containers\\spawnpoints_grid.scene..".to_vec()));
        assert_eq!(start_scenes(&t), [r"content\tracks\my_map\containers\spawnpoints_pitlane.scene"]);
        t.files.last_mut().unwrap().1 = b"..\\containers\\spawnpoints_grid.scene\x18\x01.".to_vec();
        assert_eq!(start_scenes(&t).len(), 2);
    }

    #[test]
    fn events_are_replaced_not_repeated() {
        let gs = groups("My Map", &track());
        let l = with_event(&json!({"events": [{"track": "Eifel"}]}), &event("My Map", &gs));
        let l = with_event(&l, &event("My Map", &gs));
        assert_eq!(l["events"].as_array().unwrap().len(), 2);
        assert_eq!(l["events"][0]["track"], "Eifel");
    }
}
