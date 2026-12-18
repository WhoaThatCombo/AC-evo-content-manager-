//! Assetto Corsa (AC1) content in the share system: an evoview server
//! running AC1 mod cars or an AC1 mod track offers them to joiners, as a
//! game server offers its EVO mods (registry.rs serves, contentsync.rs
//! installs).
//!
//! ⚠ Only MODS. Kunos's own cars and tracks are never offered: every AC1
//! owner has them, and they are not ours to hand out. Stock cars are the
//! ones whose sounds live in the game's global sound bank (content/sfx/
//! GUIDs.txt names `event:/cars/<folder>/...`; a mod carries its own bank
//! and GUIDs in its folder); stock tracks are the fixed list AC1 shipped.
//! CSP-encrypted content is not offered either, even what the converter can
//! decrypt: its authors locked it, and evoview cannot read it.
//!
//! Manifest paths: `ac1/cars/<folder>/<file>` and `ac1/tracks/<folder>/
//! <file>`, landing under the joiner's AC1 install (Settings > Convert's
//! Assetto Corsa folder). Only the file types AC1 content is made of.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// AC1 shipped these (base game and DLCs); AC1 is finished, the list is too.
const STOCK_TRACKS: [&str; 21] = ["drift", "imola", "ks_barcelona", "ks_black_cat_county", "ks_brands_hatch", "ks_drag",
    "ks_highlands", "ks_laguna_seca", "ks_monza66", "ks_nordschleife", "ks_nurburgring", "ks_red_bull_ring",
    "ks_silverstone", "ks_silverstone1967", "ks_vallelunga", "ks_zandvoort", "magione", "monza", "mugello", "spa",
    "trento-bondone"];

/// What AC1 content is made of (no scripts, no executables).
const EXTS: [&str; 18] = ["kn5", "knh", "ksanim", "acd", "ini", "lut", "rto", "json", "txt", "png", "jpg", "jpeg", "dds",
    "bank", "ai", "csv", "vao-patch", "bin"];

pub fn root() -> Option<PathBuf> {
    let r = crate::convert::s(&crate::convert::settings(), "ac1_root");
    (!r.is_empty() && Path::new(&r).join("content").is_dir()).then(|| PathBuf::from(r))
}

fn stock_cars() -> &'static HashSet<String> {
    static S: OnceLock<HashSet<String>> = OnceLock::new();
    S.get_or_init(|| {
        let mut out = HashSet::new();
        let Some(r) = root() else { return out };
        let Ok(t) = std::fs::read_to_string(r.join("content").join("sfx").join("GUIDs.txt")) else { return out };
        for l in t.lines() {
            if let Some(i) = l.find("event:/cars/") {
                if let Some(f) = l[i + 12..].split('/').next() {
                    out.insert(f.to_lowercase());
                }
            }
        }
        out
    })
}

/// Kunos's own car (never shared). Unknown when the sound list cannot be
/// read: then nothing counts as a mod (safe side).
pub fn stock_car(folder: &str) -> bool {
    let s = stock_cars();
    s.is_empty() || s.contains(&folder.to_lowercase())
}

pub fn stock_track(folder: &str) -> bool {
    STOCK_TRACKS.contains(&folder.to_lowercase().as_str())
}

pub fn allowed(name: &str) -> bool {
    let n = name.to_lowercase();
    // "x.vao-patch" has its dot before "vao"
    EXTS.iter().any(|e| n.ends_with(&format!(".{e}")))
}

fn folder_ok(f: &str) -> bool {
    crate::convert::valid_folder(f) && crate::install::safe_base(f) == f
}

/// The car's folder, if it may be shared: in the AC1 install itself, a mod,
/// not locked.
fn car_dir(folder: &str) -> Option<PathBuf> {
    if !folder_ok(folder) || stock_car(folder) {
        return None;
    }
    let d = root()?.join("content").join("cars").join(folder);
    (d.is_dir() && !crate::convert::car_encrypted(&d)).then_some(d)
}

fn track_dir(folder: &str) -> Option<PathBuf> {
    if !folder_ok(folder) || stock_track(folder) {
        return None;
    }
    let d = root()?.join("content").join("tracks").join(folder);
    let locked = crate::converttrack::used_kn5s(&d).iter().any(|k| crate::convert::kn5_marked(k));
    (d.is_dir() && !locked).then_some(d)
}

/// Can this car / track be offered (for the host's needs list)?
pub fn shareable_car(folder: &str) -> bool {
    car_dir(folder).is_some()
}

pub fn shareable_track(folder: &str) -> bool {
    track_dir(folder).is_some()
}

fn walk(base: &Path, dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut items: Vec<_> = rd.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for e in items {
        let p = e.path();
        let ft = match e.file_type() { Ok(t) => t, Err(_) => continue };
        // ⚠ no links: a junction inside a mod folder would share whatever it points at
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            walk(base, &p, prefix, out);
        } else if allowed(&e.file_name().to_string_lossy()) {
            let rel = p.strip_prefix(base).unwrap_or(&p).to_string_lossy().replace('\\', "/");
            out.push((format!("{prefix}/{rel}"), p));
        }
    }
}

pub fn car_files(folder: &str) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    if let Some(d) = car_dir(folder) {
        walk(&d, &d, &format!("ac1/cars/{folder}"), &mut out);
    }
    out
}

pub fn track_files(folder: &str) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    if let Some(d) = track_dir(folder) {
        walk(&d, &d, &format!("ac1/tracks/{folder}"), &mut out);
    }
    out
}

/// Where `ac1/...` lands here (parts already split, parts[0] == "ac1").
pub fn destination(parts: &[&str]) -> Result<PathBuf, String> {
    if parts.len() < 4 || !matches!(parts[1], "cars" | "tracks") || !folder_ok(parts[2]) {
        return Err("bad Assetto Corsa content path".into());
    }
    if !allowed(parts[parts.len() - 1]) {
        return Err(format!("refusing '{}': not an Assetto Corsa content file", parts[parts.len() - 1]));
    }
    // ⚠ never into Kunos's own folders (a host could otherwise overwrite them)
    if (parts[1] == "cars" && stock_car(parts[2]) && !stock_cars().is_empty()) || (parts[1] == "tracks" && stock_track(parts[2])) {
        return Err(format!("refusing to write into Assetto Corsa's own {} '{}'", &parts[1][..parts[1].len() - 1], parts[2]));
    }
    let r = root().ok_or("set your Assetto Corsa folder (Convert > Settings) to get Assetto Corsa content")?;
    let base = r.join("content").join(parts[1]);
    crate::contentsync::under(&base.to_string_lossy(), &parts[2..])
}

#[cfg(test)]
mod tests {
    #[test]
    fn exts_and_lists() {
        assert!(super::allowed("a/b/car.kn5") && super::allowed("x.vao-patch") && super::allowed("UI.JSON"));
        assert!(!super::allowed("script.lua") && !super::allowed("evil.exe") && !super::allowed("noext"));
        assert!(super::stock_track("ks_nordschleife") && super::stock_track("Magione") && !super::stock_track("ek_akina"));
        assert!(super::destination(&["ac1", "cars", "..", "x.kn5"]).is_err());
        assert!(super::destination(&["ac1", "cars", "mod_car", "run.exe"]).is_err());
        assert!(super::destination(&["ac1", "tracks", "monza", "a.kn5"]).is_err());
        assert!(super::destination(&["ac1", "sounds", "x", "a.kn5"]).is_err());
    }
}
