//! Tracks that were converted by an older ACECM and have a fault that can be
//! mended in their own folder, without converting again (`aceconv track
//! repair`): so far the pit lane. The Convert page shows them, one press mends
//! all. Every file that may change is copied first.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::convert::{command, converter, output};
use crate::converttrack::{converted_here, decl_of};
use crate::{logs, paths, trackimport};

struct State {
    /// not asked yet, at it, done
    step: u8,
    /// (folder, its faults in words)
    found: Vec<(String, Vec<String>)>,
}
static STATE: Mutex<State> = Mutex::new(State { step: 0, found: vec![] });

/// What one line of the converter's check means for somebody who drives.
fn in_words(line: &str) -> Option<&'static str> {
    if !line.contains("is wrong") {
        return None;
    }
    Some(match line.split(':').next()? {
        "solid plants" => "grass beside the track is as solid as a wall",
        "pit lane" => "the pit lane runs on round the whole track",
        "pit zones" => "the game's AI drives into the pits after a lap",
        "pit limiter" => "the pit limiter counts on the whole pit lane",
        _ => "an old fault of the conversion",
    })
}

/// (is something wrong, the converter's lines)
fn run(dir: &Path, check: bool) -> Result<(bool, Vec<String>), String> {
    let conv = converter().ok_or("the converter is missing from this build")?;
    let mut args = vec!["track".to_string(), "repair".into(), dir.to_string_lossy().into_owned()];
    if check {
        args.push("--check".into());
    }
    let o = output(&mut command(&conv, &args)).map_err(|e| format!("could not run the converter: {e}"))?;
    let lines = |b: &[u8]| String::from_utf8_lossy(b).lines().map(|l| l.trim_end().to_string()).filter(|l| !l.is_empty()).collect::<Vec<_>>();
    match o.status.code() {
        Some(0) => Ok((false, lines(&o.stdout))),
        Some(2) => Ok((true, lines(&o.stdout))),
        _ => Err(lines(&o.stderr).pop().unwrap_or_else(|| "the converter failed".into())),
    }
}

fn look() {
    let dirs = trackimport::installed_tracks();
    let mut found = vec![];
    for id in dirs {
        // (tracks of other makers are none of our business)
        let Some(d) = converted_here(&id) else { continue };
        if let Ok((true, lines)) = run(&d, true) {
            let mut f: Vec<String> = lines.iter().filter_map(|l| in_words(l)).map(String::from).collect();
            f.dedup();
            found.push((id, f));
        }
    }
    let mut g = STATE.lock().unwrap();
    g.found = found;
    g.step = 2;
}

/// GET /api/convert/repair: {done, tracks: [{folder, name, faults}]}. The
/// first call looks at all converted tracks, on a thread of its own.
pub fn state() -> Value {
    let mut g = STATE.lock().unwrap();
    if g.step == 0 {
        g.step = 1;
        if std::thread::Builder::new().name("trackrepair".into()).spawn(look).is_err() {
            g.step = 0;
        }
    }
    let name = |id: &str| decl_of(id).and_then(|d| d["display_name"].as_str().map(String::from)).unwrap_or_else(|| id.to_string());
    json!({"ok": true, "done": g.step == 2,
           "tracks": g.found.iter().map(|(id, f)| json!({"folder": id, "name": name(id), "faults": f})).collect::<Vec<_>>()})
}

/// The files the repair may change.
fn may_change(dir: &Path) -> Vec<PathBuf> {
    let list = |sub: &str, ok: &dyn Fn(&str) -> bool| -> Vec<PathBuf> {
        std::fs::read_dir(dir.join(sub)).into_iter().flatten().flatten().map(|e| e.path())
            .filter(|p| p.file_name().is_some_and(|n| ok(&n.to_string_lossy().to_lowercase()))).collect()
    };
    // (the pit zones and the layouts themselves; what a layout is called is up
    // to the track)
    let mut v = list("containers", &|n| n.ends_with(".scene"));
    v.extend(list("layouts", &|n| n.ends_with(".pitlane.aisplinedata")));
    // the main scene, in the folder itself
    v.extend(list("", &|n| n.ends_with(".scene")));
    v
}

/// POST /api/convert/repair: mend all that were found.
pub fn mend() -> Value {
    let todo: Vec<String> = STATE.lock().unwrap().found.iter().map(|f| f.0.clone()).collect();
    if todo.is_empty() {
        return json!({"ok": true, "mended": 0});
    }
    let (mut mended, mut errors) = (0, vec![]);
    let keep = paths::data().join("track_repair_backup").join(chrono::Local::now().format("%Y%m%d_%H%M%S").to_string());
    for id in &todo {
        let one = || -> Result<(), String> {
            let dir = converted_here(id).ok_or("it is not there any more")?;
            // (the game reads a track's files while it is driven)
            crate::roammap::leave_track(id)?;
            for f in may_change(&dir) {
                let to = keep.join(id).join(f.strip_prefix(&dir).map_err(|e| e.to_string())?);
                std::fs::create_dir_all(to.parent().unwrap()).and_then(|_| std::fs::copy(&f, &to)).map_err(|e| format!("could not keep a copy: {e}"))?;
            }
            match run(&dir, false)? {
                (false, _) => Ok(()),
                (true, l) => Err(l.into_iter().find(|l| l.contains("wrong")).unwrap_or_else(|| "it could not be mended".into())),
            }
        };
        match one() {
            Ok(()) => {
                logs::info(format!("track repair: {id} mended (the files before: {})", keep.join(id).display()));
                mended += 1;
                STATE.lock().unwrap().found.retain(|f| &f.0 != id);
            }
            Err(e) => {
                logs::warn(format!("track repair: {id}: {e}"));
                errors.push(format!("{id}: {e}"));
            }
        }
    }
    json!({"ok": errors.is_empty(), "mended": mended, "error": if errors.is_empty() { Value::Null } else { json!(errors.join("; ")) }})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faults_are_told_in_words() {
        assert!(in_words("pit zones: layout GP: nothing to do").is_none());
        assert!(in_words("pit lane: layout Full: is wrong, can be mended (the pit lane was 5186 m long and ran on)").unwrap().contains("round the whole"));
        assert!(in_words("pit zones: layout Indy: is wrong, can be mended (the racing line ...)").unwrap().contains("AI"));
        assert!(in_words("something new: layout X: is wrong, can be mended").is_some());
    }

    #[test]
    fn what_may_change_is_kept() {
        let d = std::env::temp_dir().join(format!("acecm_rep_{}", std::process::id()));
        for f in ["some_track.scene", "some_track.track", "containers/pitlane_zones_gp.scene", "containers/layout_gp.scene", "layouts/layout_gp.pitlane.aisplinedata", "layouts/layout_gp.ideal_line.aisplinedata"] {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), "x").unwrap();
        }
        assert_eq!(may_change(&d).len(), 4);
        let _ = std::fs::remove_dir_all(&d);
    }
}
