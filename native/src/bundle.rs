//! The files the exe carries inside itself (see build.rs): the web UI, the
//! catalogs and the car viewer. A release build unpacks them once per build
//! into the data folder and reads them from there; a debug build reads the
//! source tree, so UI edits show without rebuilding.

use std::path::{Path, PathBuf};

include!(concat!(env!("OUT_DIR"), "/bundle_files.rs"));

/// Release builds use the bundle; ACECM_BUNDLE=1 makes a debug build do so.
pub fn active() -> bool {
    std::env::var("ACECM_REPO").is_err()
        && (!cfg!(debug_assertions) || std::env::var("ACECM_BUNDLE").map(|v| v == "1").unwrap_or(false))
}

pub fn dir() -> PathBuf {
    crate::paths::data().join("bundle")
}

fn inflate(packed: &[u8], size: usize) -> Vec<u8> {
    use std::io::Read;
    let mut out = Vec::with_capacity(size);
    if let Ok(xz) = liblzma::stream::Stream::new_stream_decoder(64 << 20, 0) {
        let _ = liblzma::read::XzDecoder::new_stream(packed, xz).read_to_end(&mut out);
    }
    out
}

/// Unpack the embedded files if this build has not already. ⚠ Each file is
/// written to a temp name and renamed, so a crash mid-way never leaves a
/// half-written evoview.exe that later fails to start; the stamp is written
/// last, so an interrupted unpack simply happens again.
pub fn ensure() {
    if !active() {
        return;
    }
    let d = dir();
    let want = STAMP.to_string(); // unpacking is skipped while it matches
    let stamp_file = d.join("bundle.stamp");
    if std::fs::read_to_string(&stamp_file).map(|s| s.trim() == want).unwrap_or(false) {
        return;
    }
    // ⚠ The UI and catalogs now, the viewer exe in the background: writing a
    // fresh 8 MB exe is what antivirus scans, and it held the first window
    // after every update back by ~1.7 s. Nothing on the first page needs it.
    let is_exe = |rel: &str| rel.to_ascii_lowercase().ends_with(".exe");
    let failed_now = unpack(&d, FILES.iter().filter(|f| !is_exe(f.0)));
    EXES_COMING.store(true, std::sync::atomic::Ordering::SeqCst);
    std::thread::spawn(move || {
        let failed = failed_now + unpack(&d, FILES.iter().filter(|f| is_exe(f.0)));
        EXES_COMING.store(false, std::sync::atomic::Ordering::SeqCst);
        if failed == 0 {
            drop_old_scripts(&d);
            let _ = std::fs::write(&stamp_file, &want);
            crate::logs::info(format!("bundle: unpacked {} file(s) to {}", FILES.len(), d.display()));
        }
    });
}

/// The page scripts this version no longer has.
fn drop_old_scripts(d: &Path) {
    for e in std::fs::read_dir(d.join("web").join("js")).into_iter().flatten().flatten() {
        let rel = format!("web/js/{}", e.file_name().to_string_lossy());
        if rel.ends_with(".js") && !FILES.iter().any(|f| f.0 == rel) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

static EXES_COMING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Before one of the programs is started: right after an update the ones of the
/// version before are still there for a moment (and would then stay: a running
/// one cannot be replaced).
pub fn wait_exes() {
    let t = std::time::Instant::now();
    while EXES_COMING.load(std::sync::atomic::Ordering::SeqCst) && t.elapsed().as_secs() < 30 {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Write each file whose content differs; returns how many failed.
fn unpack<'a>(d: &Path, files: impl Iterator<Item = &'a (&'a str, &'a [u8], usize)>) -> usize {
    let mut failed = 0;
    for (rel, packed, size) in files {
        let data = &inflate(packed, *size);
        if data.len() != *size {
            crate::logs::warn(format!("bundle: {rel} did not unpack ({} of {size} bytes)", data.len()));
            failed += 1;
            continue;
        }
        let p = d.join(rel);
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::read(&p).map(|have| have == *data).unwrap_or(false) {
            continue;
        }
        let tmp = p.with_extension("partial");
        let ok = std::fs::write(&tmp, data).and_then(|_| std::fs::rename(&tmp, &p));
        if let Err(e) = ok {
            // a running evoview.exe is locked: keep the old copy, retry next start
            let _ = std::fs::remove_file(&tmp);
            crate::logs::warn(format!("bundle: could not write {}: {e}", p.display()));
            failed += 1;
        }
    }
    failed
}

/// Where the UI files are: the bundle, or the source tree.
pub fn web_dir() -> PathBuf {
    if active() { dir().join("web") } else { crate::paths::repo().join("acecm").join("web") }
}

/// Where the bundled tools data is (cars.json, events_*.json, evoview.exe).
pub fn tools_dir() -> PathBuf {
    if active() { dir().join("tools") } else { crate::paths::repo().join("tools") }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise the actual compressed resources shipped in the executable.
    #[test]
    fn ui_language_catalogues_match() {
        fn slots(s: &str) -> Vec<&str> {
            let mut found: Vec<_> = s.split('{').skip(1)
                .filter_map(|part| part.split_once('}').map(|(digits, _)| digits))
                .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
                .collect();
            found.sort_unstable();
            found
        }

        let mut reference = None;
        for &(path, packed, size) in FILES.iter().filter(|f| f.0.starts_with("web/locales/")) {
            let lang = path.trim_start_matches("web/locales/").trim_end_matches(".js");
            let script = String::from_utf8(inflate(packed, size)).unwrap();
            let prefix = format!("uiCatalogs['{lang}'] = ");
            let data = script.trim().strip_prefix(&prefix).unwrap().strip_suffix(';').unwrap();
            let strings: std::collections::BTreeMap<String, String> = serde_json::from_str(data).unwrap();
            let keys: Vec<_> = strings.keys().cloned().collect();
            assert!(!keys.is_empty());
            assert_eq!(&keys, reference.get_or_insert_with(|| keys.clone()), "{lang}");
            for (source, text) in strings {
                assert!(!text.trim().is_empty(), "{lang}: {source}");
                assert_eq!(slots(&source), slots(&text), "{lang}: {source}");
                assert_eq!(source.matches('\n').count(), text.matches('\n').count(), "{lang}: {source}");
                assert_eq!(source.matches("<br>").count(), text.matches("<br>").count(), "{lang}: {source}");
            }
        }
        assert!(reference.is_some());
    }

    /// ACECM_TEST_BUNDLE=<a COPY of the data folder of an earlier version>,
    /// with ACECM_DATA the same and ACECM_BUNDLE=1.
    #[test]
    #[cfg(windows)]
    fn over_an_earlier_one() {
        use std::os::windows::fs::OpenOptionsExt;
        let Ok(root) = std::env::var("ACECM_TEST_BUNDLE").map(PathBuf::from) else { return };
        assert!(crate::paths::data() == root && active(), "not the copy");
        let d = dir();
        let stamp = || std::fs::read_to_string(d.join("bundle.stamp")).unwrap_or_default();
        let right = |rel: &str| FILES.iter().find(|f| f.0 == rel).is_some_and(|f| std::fs::read(d.join(f.0)).ok() == Some(inflate(f.1, f.2)));
        let all = || FILES.iter().filter(|f| !right(f.0)).map(|f| f.0).collect::<Vec<_>>();
        println!("{} files, {} of them other or new; stamp before {:?}", FILES.len(), all().len(), stamp());
        for f in ["tools/evoview.exe", "tools/aceconv.exe", "web/index.html"] {
            assert!(FILES.iter().any(|x| x.0 == f), "{f} is not in this build");
        }
        let mut viewer = std::fs::read(d.join("tools/evoview.exe")).unwrap();
        viewer.push(0);
        std::fs::write(d.join("tools/evoview.exe"), viewer).unwrap();
        // the viewer is open: it stays, everything else is new, and no stamp
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(d.join("tools/evoview.exe")).unwrap();
        let t = std::time::Instant::now();
        ensure();
        println!("the pages are there after {:.1} s", t.elapsed().as_secs_f64());
        wait_exes();
        println!("the programs after {:.1} s", t.elapsed().as_secs_f64());
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(all() == ["tools/evoview.exe"] && stamp().trim() != STAMP, "{:?}", all());
        drop(held);
        // next start; with what a power cut left: half a file, half a program
        std::fs::write(d.join("tools/evoview.partial"), "half").unwrap();
        std::fs::write(d.join("tools/aceconv.exe"), "half").unwrap();
        std::fs::write(d.join("web/index.html"), "").unwrap();
        // a page script of an earlier version goes
        std::fs::write(d.join("web/js/99-old.js"), "").unwrap();
        ensure();
        wait_exes();
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(all().is_empty() && stamp().trim() == STAMP, "{:?} {}", all(), stamp());
        assert!(!d.join("tools/evoview.partial").exists() && !d.join("web/js/99-old.js").exists());
        // and then nothing at all
        let t = std::time::Instant::now();
        ensure();
        println!("the start after it: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    }
}
