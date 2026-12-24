//! A new track into the running game (needs the `live` mod, startpatch.rs).
//!
//! Its files are loose in the mods folder, where the game looks on disk each
//! time. The rows that make it a track of the game stand in two tables inside
//! content.kspkg, which cannot be changed while the game has it open. They go
//! into loose copies of the two, <mods>/system/*.table, and the game is asked
//! to read those (live.rs), in the garage. What is only there is on the list
//! of converttrack::write_due_rows, which brings it into content.kspkg before
//! the next start and takes the loose ones away. (A start of the game does not
//! look at them: a packed file wins.)

use std::path::PathBuf;

use crate::startpatch::{has, Mod};
use crate::{mods, safefs};

/// Does the game run? (a test says so itself: ACECM_TEST_GAME)
pub fn game() -> bool {
    match std::env::var("ACECM_TEST_GAME") {
        Ok(v) if cfg!(test) => v == "1",
        _ => crate::procs::game_running(),
    }
}

/// Can the running game take a new track?
pub fn able() -> bool {
    has(Mod::Live) || cfg!(test) && std::env::var_os("ACECM_TEST_GAME").is_some()
}

fn loose() -> [PathBuf; 2] {
    ["tracks.table", "track_containers.table"].map(|n| PathBuf::from(mods::client_mods_dir()).join("system").join(n))
}

/// (tracks.table, track_containers.table) with what content.kspkg does not
/// have yet; None: it has all.
pub fn tables() -> Option<(Vec<u8>, Vec<u8>)> {
    let [a, b] = loose();
    if !a.is_file() || !crate::converttrack::rows_due() {
        return None;
    }
    Some((std::fs::read(a).ok()?, std::fs::read(b).ok()?))
}

/// Give the running game these tables, for the track `name`: it takes them
/// when it is in the garage. Returns at once.
pub fn give(tables: (&[u8], &[u8]), name: &str) -> Result<(), String> {
    let [a, b] = loose();
    for (f, bytes) in [(b, tables.1), (a, tables.0)] {
        std::fs::create_dir_all(f.parent().unwrap()).and_then(|_| safefs::write_atomic(&f, bytes)).map_err(|e| format!("{}: {e}", f.display()))?;
    }
    crate::trackdeploy::forget_track_map();
    crate::liveadd::tracks(name);
    Ok(())
}

/// The next free roam alone goes to the map `name` (empty: to Eifel, as the
/// game has it), with `places`, its table of places to start from; until the
/// player is back in the garage. Waits for the game's answer.
pub fn roam(name: &str, places: &[u8]) -> Result<(), String> {
    if name.is_empty() {
        return crate::liveadd::roam("");
    }
    let f = loose()[0].with_file_name("freeroam_spawns.table");
    std::fs::create_dir_all(f.parent().unwrap()).and_then(|_| safefs::write_atomic(&f, places)).map_err(|e| format!("{}: {e}", f.display()))?;
    let r = crate::liveadd::roam(name);
    // (read; and the next start takes the one of content.kspkg anyway)
    let _ = std::fs::remove_file(&f);
    let _ = std::fs::remove_dir(f.parent().unwrap());
    r
}

/// content.kspkg has everything now.
pub fn clear() {
    for f in loose() {
        let _ = std::fs::remove_file(&f);
    }
    // (only if it is empty)
    let _ = std::fs::remove_dir(PathBuf::from(mods::client_mods_dir()).join("system"));
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use serde_json::Value;

    /// ACECM_TEST_TRACK=<a built map>, ACECM_DATA with a config.json whose
    /// client_mods_dir is a folder for tests, ACECM_CLIENT_KSPKG=<an archive
    /// made for it>, and the game's own code waiting in another process.
    #[test]
    fn into_the_running_game_and_the_archive_later() {
        let Ok(built) = std::env::var("ACECM_TEST_TRACK").map(PathBuf::from) else { return };
        // ⚠ this installs a track: never into the real mods folder. Only with
        // a config of its own that names a folder for tests
        let data = PathBuf::from(std::env::var("ACECM_DATA").expect("ACECM_DATA is not set"));
        let cfg: Value = serde_json::from_slice(&std::fs::read(data.join("config.json")).expect("no config.json in ACECM_DATA")).unwrap();
        let own = PathBuf::from(cfg["client_mods_dir"].as_str().expect("no client_mods_dir in it"));
        let plain = own.components().all(|c| c != std::path::Component::ParentDir);
        assert!(plain && (own.starts_with(std::env::temp_dir()) || std::env::var("ACECM_TEST_ROOT").is_ok_and(|r| r.len() > 3 && own.starts_with(r))), "{} is not a folder for tests", own.display());
        assert!(PathBuf::from(mods::client_mods_dir()) == own && PathBuf::from(crate::trackimport::tracks_dir()).starts_with(&own), "ACECM uses another folder");
        assert!(crate::trackdeploy::client_kspkg() == std::env::var("ACECM_CLIENT_KSPKG").ok(), "not the test's archive");

        let id = built.file_name().unwrap().to_string_lossy().into_owned();
        let row = |b: &[u8]| memchr::memmem::find(b, format!("{id}.scene").as_bytes()).is_some();
        let entry = |n: &str| crate::trackdeploy::read_entry(&PathBuf::from(crate::trackdeploy::client_kspkg().unwrap()), n).unwrap();
        let packed = || entry(r"system\tracks.table");
        let at_first = (packed(), entry(r"system\track_containers.table"));
        let install = || crate::converttrack::install_built(&built, &id, &[]).unwrap().0;
        let wait = || {
            let t = std::time::Instant::now();
            while crate::liveadd::pending() {
                assert!(t.elapsed().as_secs() < 60, "no answer");
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        };
        assert!(!row(&packed()));
        std::env::set_var("ACECM_TEST_GAME", "1");
        // new: files, tables, asked
        assert!(install()["while_running"] == true);
        wait();
        assert!(crate::liveadd::cars()[0]["state"] == "done", "{}", crate::liveadd::cars());
        let first = tables().unwrap();
        assert!(row(&first.0) && !row(&packed()));
        assert!(crate::trackimport::track_map(true).values().any(|v| v == &Value::from(id.clone())));
        // free roam alone there: the row is in, and the game takes the map
        let name = crate::converttrack::decl_of(&id).unwrap()["display_name"].as_str().unwrap().to_string();
        let roam_rows = |b: &[u8]| crate::tracktables::container_rows(b, &name).unwrap().iter().filter(|r| crate::freeroam::is_roam_row(&crate::tracktables::emit_bytes(8, &r.1))).count();
        let own = crate::freeroam::own_maps().to_string().contains(&id);
        assert!(own && roam_rows(&first.1) == 1, "{own} {}", roam_rows(&first.1));
        assert!(crate::converttrack::roam_ready(&id) == Ok(true));
        let (place, places) = crate::freeroam::start_place(&name, "").unwrap();
        println!("starts at {place}");
        roam(&name, &places).unwrap();
        roam("", &[]).unwrap();
        assert!(roam(&name, b"broken").is_err());
        assert!(roam("Not There", &places).unwrap_err().contains("does not know"));
        assert!(!loose()[0].with_file_name("freeroam_spawns.table").exists());
        // built again: only the files, the game knows it
        std::fs::write(built.join("again.txt"), "2").unwrap();
        install();
        assert!(!crate::liveadd::pending() && tables().unwrap() == first);
        assert!(PathBuf::from(crate::trackimport::tracks_dir()).join(&id).join("again.txt").is_file());
        crate::converttrack::write_due_rows();
        assert!(!row(&packed()), "written while the game runs");
        // the game is closed
        std::env::set_var("ACECM_TEST_GAME", "0");
        crate::converttrack::write_due_rows();
        assert!(row(&packed()) && tables().is_none() && loose().iter().all(|f| !f.exists()));
        // as an earlier ACECM installed it: then the row comes with the game closed
        assert!(crate::converttrack::roam_ready(&id) == Ok(true));
        let tc = entry(r"system\track_containers.table");
        let old = crate::tracktables::replace_rows_exact(&tc, &|r| crate::freeroam::is_roam_row(r) && memchr::memmem::find(r, id.as_bytes()).is_some(), &[]).unwrap();
        crate::kspkg_write::write_inplace(&PathBuf::from(crate::trackdeploy::client_kspkg().unwrap()), &[(r"system\track_containers.table".into(), old)]).unwrap();
        assert!(roam_rows(&entry(r"system\track_containers.table")) == 0 && crate::converttrack::roam_ready(&id) == Ok(false));
        crate::converttrack::roam_rows_now(&id).unwrap();
        assert!(entry(r"system\track_containers.table") == tc && crate::converttrack::roam_ready(&id) == Ok(true));
        // taken out again: no row of it is left
        let r = crate::converttrack::uninstall(&serde_json::json!({"id": id}));
        assert!(r["ok"] == true, "{r}");
        assert!((packed(), entry(r"system\track_containers.table")) == at_first);
        std::env::remove_var("ACECM_TEST_GAME");
    }
}
