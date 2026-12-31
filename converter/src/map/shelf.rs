//! What every build makes alike, kept between builds: the builder's own
//! pictures as written, the list of the game's files and its grass. A map
//! maker builds the same map again and again; only what changed should cost.
//!
//! The folder is `%LOCALAPPDATA%\\aceconv\\map` (`ACECONV_MAP_SHELF` = another
//! one, or `0` = none). Everything in it is under a key made of this
//! program's and the game archive's size and time, so that a new version of
//! either starts afresh; folders not used for a week go, and all but the
//! four used last (~120 MB each).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::matout::Pic;
use crate::io::kspkg::Pkg;
use crate::track::vegcat::{self, Catalogue};

/// Bump when what is kept changes its form.
const FORM: u64 = 1;

fn stamp(p: &Path) -> u64 {
    let Ok(m) = std::fs::metadata(p) else { return 0 };
    let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
    crate::ids::fnv1a64(&format!("{} {t} {}", m.len(), p.display()))
}

/// Old versions' folders go: a version has two, so this one's and the last
/// one's stay.
fn tidy(root: &Path) {
    let mut l: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(root).into_iter().flatten().flatten()
        .filter(|e| { let n = e.file_name(); let n = n.to_string_lossy(); n.len() == 16 && n.bytes().all(|c| c.is_ascii_hexdigit()) })
        // (writing `used` again leaves the folder's own time as it was)
        .filter_map(|e| Some((std::fs::metadata(e.path().join("used")).or_else(|_| e.metadata()).ok()?.modified().ok()?, e.path())))
        .collect();
    l.sort_by(|a, b| b.cmp(a));
    for (i, (t, p)) in l.iter().enumerate() {
        if i >= 4 || t.elapsed().map_or(false, |a| a.as_secs() > 7 * 86400) {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

/// A folder for things that depend on `also` (0: only on this program).
fn dir(also: u64) -> Option<PathBuf> {
    static ROOT: OnceLock<Option<(PathBuf, u64)>> = OnceLock::new();
    let (root, exe) = ROOT.get_or_init(|| {
        let set = std::env::var_os("ACECONV_MAP_SHELF");
        if set.as_deref().map_or(false, |v| v == "0") {
            return None;
        }
        // (the tests have one of their own, empty at the start of each run)
        let set = if cfg!(test) {
            let d = std::env::temp_dir().join("aceconv_test_shelf");
            let _ = std::fs::remove_dir_all(&d);
            Some(d.into_os_string())
        } else {
            set
        };
        let root = set.map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("aceconv").join("map")))?;
        let exe = stamp(&std::env::current_exe().ok()?) ^ FORM;
        tidy(&root);
        Some((root, exe))
    }).as_ref()?;
    let d = root.join(format!("{:016x}", (exe ^ also.rotate_left(17)).wrapping_mul(0x9e37_79b9_7f4a_7c15)));
    std::fs::create_dir_all(&d).ok()?;
    // (used today)
    let _ = std::fs::write(d.join("used"), b"");
    Some(d)
}

fn save(p: &Path, b: &[u8]) {
    let t = p.with_extension(format!("tmp{}", std::process::id()));
    if std::fs::write(&t, b).is_err() || std::fs::rename(&t, p).is_err() {
        let _ = std::fs::remove_file(&t);
    }
}

/// Byte strings one after the other, each after its length.
fn pack(l: &[&[u8]]) -> Vec<u8> {
    let mut o = Vec::with_capacity(l.iter().map(|x| x.len() + 8).sum());
    for x in l {
        o.extend((x.len() as u64).to_le_bytes());
        o.extend(*x);
    }
    o
}

fn unpack(mut b: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut o = Vec::new();
    while !b.is_empty() {
        let n = u64::from_le_bytes(b.get(..8)?.try_into().ok()?) as usize;
        o.push(b.get(8..8usize.checked_add(n)?)?.to_vec());
        b = &b[8 + n..];
    }
    Some(o)
}

/// A finished picture: its files (stem, header, mips) and what materials
/// need to know of it (paths without the map's name).
pub struct Kept {
    pub pic: Pic,
    pub files: Vec<(String, Vec<u8>, Vec<u8>)>,
}

pub fn picture(name: &str) -> Option<Kept> {
    let l = unpack(&std::fs::read(dir(0)?.join(format!("{name}.pic"))).ok()?)?;
    let j: serde_json::Value = serde_json::from_slice(l.first()?).ok()?;
    let f = |k: &str| -> Option<Vec<f32>> { Some(j[k].as_array()?.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect()) };
    let s = |k: &str| j[k].as_str().unwrap_or("").to_string();
    let n = f("n")?;
    if n.len() != 6 || l.len() % 3 != 1 {
        return None;
    }
    let pic = Pic { albedo: s("a"), normal: s("m"), rough: s("r"), mean: [n[0], n[1], n[2]], mean_rough: n[3], size: [n[4], n[5]] };
    let files = l[1..].chunks_exact(3).map(|c| Some((String::from_utf8(c[0].clone()).ok()?, c[1].clone(), c[2].clone()))).collect::<Option<Vec<_>>>()?;
    Some(Kept { pic, files })
}

pub fn keep_picture(name: &str, k: &Kept) {
    let Some(d) = dir(0) else { return };
    let p = &k.pic;
    let j = serde_json::json!({"a": p.albedo, "m": p.normal, "r": p.rough, "n": [p.mean[0], p.mean[1], p.mean[2], p.mean_rough, p.size[0], p.size[1]]}).to_string();
    let mut l: Vec<&[u8]> = vec![j.as_bytes()];
    for (n, h, m) in &k.files {
        l.extend([n.as_bytes(), h, m]);
    }
    save(&d.join(format!("{name}.pic")), &pack(&l));
}

/// The game's archive, its list of files from the shelf.
pub fn archive(content: &Path) -> Option<Pkg> {
    let Some(d) = dir(stamp(content)) else { return Pkg::open(content).ok() };
    let f = d.join("files.idx");
    if let Some(p) = std::fs::read(&f).ok().and_then(|b| Pkg::open_listed(content, &b).ok()) {
        return Some(p);
    }
    let p = Pkg::open(content).ok()?;
    save(&f, &p.listing());
    Some(p)
}

/// How far the game's meshes reach (from the corner to the corner), as far as
/// they have been looked at: reading thousands to find the few at a place
/// took seconds each time.
pub fn corners(content: &Path) -> crate::det::HashMap<String, [f32; 6]> {
    dir(stamp(content)).and_then(|d| std::fs::read(d.join("corners.json")).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn keep_corners(content: &Path, c: &crate::det::HashMap<String, [f32; 6]>) {
    let l: std::collections::BTreeMap<_, _> = c.iter().collect();
    if let (Some(d), Ok(b)) = (dir(stamp(content)), serde_json::to_vec(&l)) {
        save(&d.join("corners.json"), &b);
    }
}

/// The game's plants.
pub fn plants(content: &Path, pkg: &Pkg) -> Catalogue {
    let f = dir(stamp(content)).map(|d| d.join("plants.json"));
    if let Some(c) = f.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()) {
        return c;
    }
    let c = vegcat::load(pkg);
    if let (Some(f), Ok(b)) = (f, serde_json::to_vec(&c)) {
        save(&f, &b);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_used_last_stay() {
        let root = std::env::temp_dir().join(format!("aceconv_tidy_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let make = |n: &str, hours: u64| {
            std::fs::create_dir_all(root.join(n)).unwrap();
            let f = std::fs::File::create(root.join(n).join("used")).unwrap();
            f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(hours * 3600)).unwrap();
        };
        for k in 1..=6 {
            make(&format!("{k:016x}"), k);
        }
        std::fs::create_dir_all(root.join("something of mine")).unwrap();
        tidy(&root);
        let left = |k: u64| root.join(format!("{k:016x}")).is_dir();
        assert!((1..=4).all(left) && !left(5) && !left(6) && root.join("something of mine").is_dir());
        make(&format!("{:016x}", 4), 200);
        tidy(&root);
        assert!((1..=3).all(left) && !left(4));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn packs_come_back() {
        let l: Vec<&[u8]> = vec![b"abc", b"", b"0123456789"];
        assert_eq!(unpack(&pack(&l)).unwrap(), l.iter().map(|x| x.to_vec()).collect::<Vec<_>>());
        assert!(unpack(&pack(&l)[..20]).is_none());
    }
}
