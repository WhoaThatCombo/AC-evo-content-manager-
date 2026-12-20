//! The same input converts to the same bytes.
//!
//! Two causes made converted meshes differ from run to run (vertex counts off
//! by 1 to 35 in colliders and body meshes, identical index counts):
//! - `geometry::Vert` had two bytes of padding, and meshopt welds vertices by
//!   comparing raw bytes, so uninitialised padding decided which vertices
//!   merged. `Vert` now has no padding (a compile-time size check guards it).
//! - std's `HashMap` / `HashSet` seed their hasher per process, so walking a
//!   map gave a different order every run. The library uses `crate::det`'s
//!   fixed-hasher aliases instead; the first test keeps it that way.

use std::path::{Path, PathBuf};

fn rs_files(d: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(d).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn library_uses_no_per_process_hashers() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rs_files(&src, &mut files);
    let use_list = regex::Regex::new(r"std::collections::(\{[^}]*\bHash(Map|Set)\b|Hash(Map|Set)\b)|RandomState").unwrap();
    let mut bad = Vec::new();
    for f in files {
        let rel = f.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
        // the command-line tools only look things up; det.rs defines the aliases
        if rel.starts_with("bin/") || rel == "det.rs" {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        for (i, line) in text.lines().enumerate() {
            if use_list.is_match(line) {
                bad.push(format!("src/{rel}:{}: {}", i + 1, line.trim()));
            }
        }
    }
    assert!(bad.is_empty(), "use crate::det::{{HashMap, HashSet}} (fixed hasher) instead of std's:\n{}", bad.join("\n"));
}

/// Convert a real car twice and compare the packages (skipped when the AC1
/// install or the donor is not on this machine).
#[test]
fn car_converts_to_the_same_bytes_twice() {
    let cars = std::env::var_os("AC1_CARS").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\assettocorsa\content\cars"));
    // its collider and exterior differed between runs before the fix
    let src = cars.join("ks_alfa_romeo_gta");
    if !src.is_dir() || aceconv::batch::donor_paths().is_err() {
        return;
    }
    if std::env::var_os("ACECONV_TEXMAX").is_none() {
        std::env::set_var("ACECONV_TEXMAX", "256");
    }
    let _ = rayon::ThreadPoolBuilder::new().num_threads(2).build_global();
    let root = std::env::temp_dir().join(format!("aceconv_determinism_{}", std::process::id()));
    let run = |name: &str| {
        let out = root.join(name);
        let r = aceconv::car::convert(&aceconv::car::default_opts(&src, &out)).unwrap();
        std::fs::read(&r.package).unwrap()
    };
    let (a, b) = (run("a"), run("b"));
    let _ = std::fs::remove_dir_all(&root);
    assert!(a == b, "two conversions of ks_alfa_romeo_gta differ ({} vs {} bytes)", a.len(), b.len());
}

/// The car sound stage twice: the bank carries gains set from renders through the game's
/// fmodstudio.dll, which used to run on FMOD's own threads and now and then came out a few
/// thousandths of a dB apart (skipped without the AC1 car or the game).
#[test]
fn sound_bank_builds_to_the_same_bytes_twice() {
    let cars = std::env::var_os("AC1_CARS").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\assettocorsa\content\cars"));
    let src = cars.join("ks_porsche_991_turbo_s");
    let content = aceconv::io::gamedir::evo_content();
    let game = content.parent().map(Path::to_path_buf).unwrap_or_default();
    if !src.is_dir() || !content.is_file() || !game.join("fmodstudio.dll").is_file() {
        return;
    }
    let root = std::env::temp_dir().join(format!("aceconv_sound_determinism_{}", std::process::id()));
    let run = |name: &str| {
        let o = aceconv::sound::map::Opts { car_id: "ks_porsche_991_turbo_s_det".into(), content: content.clone(),
            limiter: aceconv::sound::map::limiter_rpm(&src), work: root.join(name), vorbis: None };
        aceconv::sound::map::build(&src, &o).unwrap()
    };
    let (a, b) = (run("a"), run("b"));
    let _ = std::fs::remove_dir_all(&root);
    // the level was measured (not the fixed fallback gains)
    assert!(a.notes.iter().any(|n| n.contains("level: engine ext")), "{:?}", a.notes);
    assert!(a.bank == b.bank, "two builds of the ks_porsche_991_turbo_s bank differ ({} vs {} bytes)", a.bank.len(), b.bank.len());
    assert!(a.strings == b.strings, "the strings banks differ");
}
