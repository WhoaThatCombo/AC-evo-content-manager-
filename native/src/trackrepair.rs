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
    // (what cannot be mended here is not offered: only converting again helps)
    if !line.contains("is wrong, can be mended") {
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

/// In a folder of kept files while the repair is at it. Found at a later start,
/// the repair was cut off (ACECM ended, the PC went off).
const AT_WORK: &str = "unfinished";

/// Put back the files of repairs that were cut off: some of them mended does
/// not fit the others, and could then not be mended any more.
fn put_back(kept: &Path, tracks: &Path) {
    let dirs = |p: &Path| std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>();
    for keep in dirs(kept).iter().flat_map(|d| dirs(d)) {
        let mark = keep.join(AT_WORK);
        let since = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let (Some(t), Some(id)) = (since(&mark), keep.file_name()) else { continue };
        let dir = tracks.join(id);
        // (not when it was converted again or removed since)
        if since(&dir.join("ui").join("track_decl.json")).is_some_and(|d| d < t) {
            let files: Vec<_> = may_change(&keep).into_iter().filter_map(|f| { let to = dir.join(f.strip_prefix(&keep).ok()?); Some((f, to)) }).collect();
            if let Err(e) = copy_all(&files) {
                logs::warn(format!("track repair: a repair of {} was cut off, and its files could not be put back: {e}", dir.display()));
                continue;
            }
            logs::info(format!("track repair: a repair of {} was cut off; its files are as before", dir.display()));
        }
        let _ = std::fs::remove_file(&mark);
    }
}

fn kept_files() -> PathBuf {
    paths::data().join("track_repair_backup")
}

fn look() {
    {
        let _one = crate::converttrack::ONE.lock().unwrap_or_else(|e| e.into_inner());
        put_back(&kept_files(), &crate::converttrack::tracks_dir());
    }
    let dirs = trackimport::installed_tracks();
    let mut found = vec![];
    for id in dirs {
        // (tracks of other makers are none of our business)
        let Some(d) = converted_here(&id) else { continue };
        if let Ok((true, lines)) = run(&d, true) {
            let mut f: Vec<String> = lines.iter().filter_map(|l| in_words(l)).map(String::from).collect();
            f.dedup();
            if !f.is_empty() {
                found.push((id, f));
            }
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

/// Copy each file to where it is told; all or an error.
fn copy_all(files: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    files.iter().try_for_each(|(from, to)| {
        std::fs::create_dir_all(to.parent().unwrap()).and_then(|_| crate::safefs::copy_atomic(from, to)).map_err(|e| format!("{}: {e}", to.display()))
    })
}

/// Mend the track in `dir`, its files kept in `keep`. After an error they are
/// as they were: half of them mended does not fit the other half.
fn mend_one(dir: &Path, keep: &Path) -> Result<(), String> {
    let mut files = vec![];
    for f in may_change(dir) {
        let to = keep.join(f.strip_prefix(dir).map_err(|e| e.to_string())?);
        files.push((f, to));
    }
    if files.is_empty() {
        return Err("it was removed meanwhile".into());
    }
    let mark = keep.join(AT_WORK);
    if let Err(e) = copy_all(&files).and_then(|_| std::fs::write(&mark, "").map_err(|e| e.to_string())) {
        let _ = std::fs::remove_dir_all(keep);
        return Err(format!("nothing was changed, because its files could not be copied first ({e})"));
    }
    let r = match run(dir, false) {
        // (or mended as far as it goes)
        Ok((left, l)) if !left || l.iter().any(|l| l.contains("is right now")) => {
            let _ = std::fs::remove_file(&mark);
            return Ok(());
        }
        Ok(_) => "it cannot be repaired - convert or build it again".to_string(),
        Err(e) => e,
    };
    if !dir.is_dir() {
        let _ = std::fs::remove_file(&mark);
        return Err("it was removed meanwhile".into());
    }
    let back: Vec<_> = files.into_iter().filter(|(f, to)| std::fs::read(f).ok() != std::fs::read(to).ok()).map(|(f, to)| (to, f)).collect();
    match copy_all(&back) {
        Ok(()) => {
            let _ = std::fs::remove_file(&mark);
            Err(r)
        }
        Err(e) => Err(format!("{r} - and its files could not be put back ({e}): they are in {}", keep.display())),
    }
}

/// POST /api/convert/repair: mend all that were found.
pub fn mend() -> Value {
    static AT_IT: Mutex<()> = Mutex::new(());
    let Ok(_at_it) = AT_IT.try_lock() else { return json!({"ok": false, "mended": 0, "error": "the repair is running already"}) };
    let todo: Vec<String> = STATE.lock().unwrap().found.iter().map(|f| f.0.clone()).collect();
    if todo.is_empty() {
        return json!({"ok": true, "mended": 0});
    }
    let (mut mended, mut errors) = (0, vec![]);
    let keep = kept_files().join(chrono::Local::now().format("%Y%m%d_%H%M%S").to_string());
    for id in &todo {
        let one = || -> Result<(), String> {
            // (no conversion, installation or removal of a track meanwhile)
            let _one = crate::converttrack::ONE.lock().unwrap_or_else(|e| e.into_inner());
            let Some(dir) = converted_here(id) else {
                STATE.lock().unwrap().found.retain(|f| &f.0 != id);
                return Err("it is not there any more".into());
            };
            // (the game reads a track's files while it is driven)
            crate::roammap::leave_track(id)?;
            mend_one(&dir, &keep.join(id))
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
        assert!(in_words("pit zones: layout GP: is wrong and cannot be mended here, convert or build the track again (..)").is_none());
    }

    /// ACECM_TEST_REPAIR=<a folder with COPIES of tracks that have faults>:
    /// mended; and stopped half way in every way that can happen.
    #[test]
    #[cfg(windows)]
    fn a_repair_that_is_stopped() {
        use std::os::windows::fs::OpenOptionsExt;
        let Ok(root) = std::env::var("ACECM_TEST_REPAIR").map(PathBuf::from) else { return };
        let (work, keep) = (root.join("work"), root.join("keep"));
        for e in std::fs::read_dir(root.join("tracks")).unwrap().flatten() {
            let id = e.file_name().to_string_lossy().into_owned();
            let dir = work.join(&id);
            let fresh = || {
                let _ = (std::fs::remove_dir_all(&work), std::fs::remove_dir_all(&keep));
                let mut todo = vec![(e.path(), dir.clone())];
                while let Some((a, b)) = todo.pop() {
                    std::fs::create_dir_all(&b).unwrap();
                    for f in std::fs::read_dir(&a).unwrap().flatten() {
                        let to = b.join(f.file_name());
                        if f.path().is_dir() { todo.push((f.path(), to)) } else { std::fs::copy(f.path(), &to).unwrap(); }
                    }
                }
            };
            let all = || -> Vec<(PathBuf, Vec<u8>)> { may_change(&dir).into_iter().map(|p| { let b = std::fs::read(&p).unwrap(); (p, b) }).collect() };
            fresh();
            let before = all();
            assert!(run(&dir, true).unwrap().0, "{id} has no fault");
            assert!(all() == before, "looking changed something");
            mend_one(&dir, &keep).unwrap();
            let after = all();
            assert!(!run(&dir, true).unwrap().0, "{id} still has faults");
            let changed: Vec<usize> = (0..before.len()).filter(|i| before[*i] != after[*i]).collect();
            println!("{id}: {} files kept, {} changed", before.len(), changed.len());
            // one of them is held open: all as before
            for i in &changed {
                fresh();
                let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&before[*i].0).unwrap();
                let r = mend_one(&dir, &keep);
                drop(held);
                assert!(r.is_err() && all() == before, "{id}: {} held: {r:?}", before[*i].0.display());
            }
            // the PC goes off between two of its files: put back, then mended
            let kept = root.join("kept");
            for n in 1..changed.len() {
                fresh();
                let _ = std::fs::remove_dir_all(&kept);
                let k = kept.join("20261224_120000").join(&id);
                copy_all(&before.iter().map(|(p, _)| (p.clone(), k.join(p.strip_prefix(&dir).unwrap()))).collect::<Vec<_>>()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(20));
                std::fs::write(k.join(AT_WORK), "").unwrap();
                for i in changed.iter().take(n) {
                    std::fs::write(&after[*i].0, &after[*i].1).unwrap();
                }
                put_back(&kept, &work);
                assert!(all() == before && !k.join(AT_WORK).exists(), "{id}: not put back");
                mend_one(&dir, &keep).unwrap();
                assert!(all() == after && !keep.join(AT_WORK).exists());
                // (and never over a newer conversion)
                std::fs::write(k.join(AT_WORK), "").unwrap();
                std::thread::sleep(std::time::Duration::from_millis(20));
                let decl = dir.join("ui").join("track_decl.json");
                std::fs::write(&decl, std::fs::read(&decl).unwrap()).unwrap();
                put_back(&kept, &work);
                assert!(all() == after && !k.join(AT_WORK).exists());
            }
            let _ = std::fs::remove_dir_all(&kept);
            // gone before, and no place for the copies
            fresh();
            let _ = std::fs::write(&keep, "in the way");
            assert!(mend_one(&dir, &keep).unwrap_err().contains("nothing was changed") && all() == before);
            let _ = std::fs::remove_file(&keep);
            std::fs::remove_dir_all(&dir).unwrap();
            println!("  removed meanwhile: {:?}", mend_one(&dir, &keep));
            assert!(!dir.exists(), "it came back");
        }
        let _ = (std::fs::remove_dir_all(&work), std::fs::remove_dir_all(&keep));
    }

    #[test]
    fn what_may_change_is_kept() {
        let d = std::env::temp_dir().join(format!("acecm_rep_{}", std::process::id()));
        for f in ["some_track.scene", "some_track.track", "containers/pitlane_zones_gp.scene", "containers/layout_gp.scene", "layouts/layout_gp.pitlane.aisplinedata", "layouts/layout_gp.ideal_line.aisplinedata"] {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), "x").unwrap();
        }
        assert_eq!(may_change(&d).len(), 4);
        // no track of ours: the converter refuses it, and nothing has changed;
        // a file where the copies should go: it is not even asked
        let keep = d.with_extension("keep");
        if crate::convert::converter().is_some() {
            assert!(mend_one(&d, &keep).is_err());
            assert!(keep.join("containers/layout_gp.scene").is_file());
            let _ = std::fs::remove_dir_all(&keep);
        }
        // cut off: every file that may change is put back, the main scene too
        let (kept, tracks) = (d.with_extension("kept"), d.with_extension("tracks"));
        let (k, t) = (kept.join("20261224_120000").join("some_track"), tracks.join("some_track"));
        let into = |to: &Path| copy_all(&may_change(&d).into_iter().map(|f| { let r = f.strip_prefix(&d).unwrap().to_path_buf(); (f, to.join(r)) }).collect::<Vec<_>>()).unwrap();
        into(&t);
        std::fs::create_dir_all(t.join("ui")).unwrap();
        std::fs::write(t.join("ui/track_decl.json"), "{}").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        into(&k);
        std::fs::write(k.join(AT_WORK), "").unwrap();
        for f in may_change(&t) {
            std::fs::write(f, "half").unwrap();
        }
        put_back(&kept, &tracks);
        assert!(may_change(&t).len() == 4 && may_change(&t).iter().all(|f| std::fs::read(f).unwrap() == b"x"));
        assert!(std::fs::read(t.join("some_track.scene")).unwrap() == b"x" && !k.join(AT_WORK).exists());
        let _ = (std::fs::remove_dir_all(&kept), std::fs::remove_dir_all(&tracks));
        std::fs::write(&keep, "in the way").unwrap();
        assert!(mend_one(&d, &keep).unwrap_err().contains("nothing was changed"));
        assert_eq!(std::fs::read(d.join("containers/layout_gp.scene")).unwrap(), b"x");
        let _ = std::fs::remove_file(&keep);
        let _ = std::fs::remove_dir_all(&d);
    }
}
