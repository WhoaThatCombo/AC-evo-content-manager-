//! Free roam walls: the invisible walls that box you into Eifel free roam.
//!
//! They are plain meshes under `content\tracks\eifel\objects\invisible_walls\`:
//! `perimeter_wall.mesh` is the map edge (13.6 x 8.6 km), `perimeter_wall_gp`
//! rings the GP area, and the rest close off single roads plus the Nordschleife
//! (`wall_nords_ext_*`). Collision is built from the mesh, and wall collision
//! is the client's own physics, so this touches the CLIENT archive only.
//!
//! "Off" moves every wall vertex 10 km down. Only float values change, so each
//! entry keeps its size and layout; the untouched originals are kept in the
//! ACECM data folder and "on" writes them back. A game update replaces the
//! archive and brings the walls back on its own.
//!
//! ⚠ Loose files cannot override an archive entry (the hash lookup wins), so
//! this has to go through kspkg_write like the penalties patch.

use crate::{kspkg, kspkg_write};
use serde_json::{json, Value};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const PREFIX: &str = r"content\tracks\eifel\objects\invisible_walls\";
const SINK: f32 = 10_000.0;

fn backup_dir() -> PathBuf {
    crate::paths::data().join("freeroam_walls")
}

fn backup_path(entry: &str) -> PathBuf {
    backup_dir().join(entry.to_ascii_lowercase().replace('\\', "__"))
}

fn client() -> Option<PathBuf> {
    crate::trackdeploy::client_kspkg().map(PathBuf::from).filter(|p| p.is_file())
}

fn walls(pkg: &Path) -> Result<Vec<kspkg::Entry>, String> {
    let mut v: Vec<_> = kspkg::entries_under(pkg, PREFIX)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|e| {
            let p = e.path.to_ascii_lowercase();
            p.starts_with(PREFIX) && p.ends_with(".mesh")
        })
        .collect();
    v.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(v)
}

// ---------------------------------------------------------- mesh floats --
fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for s in 0..10 {
        let c = *b.get(*i)?;
        *i += 1;
        v |= ((c & 0x7f) as u64) << (7 * s);
        if c & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// (field, wire, payload start, payload end) for every field of one message.
fn fields(b: &[u8]) -> Option<Vec<(u64, u64, usize, usize)>> {
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let tag = varint(b, &mut i)?;
        let (f, w) = (tag >> 3, tag & 7);
        let s = i;
        match w {
            0 => { varint(b, &mut i)?; }
            1 => i += 8,
            2 => { let n = varint(b, &mut i)? as usize; i += n; return_if(i > b.len())?; out.push((f, w, i - n, i)); continue; }
            5 => i += 4,
            _ => return None,
        }
        return_if(i > b.len())?;
        out.push((f, w, s, i));
    }
    Some(out)
}

fn return_if(bad: bool) -> Option<()> {
    (!bad).then_some(())
}

/// Byte offsets of the y float of a Vector3Data (field 2, fixed32) at b[s..e].
fn vec3_y(b: &[u8], s: usize, e: usize, out: &mut Vec<usize>) -> Option<()> {
    for (f, w, ps, _) in fields(&b[s..e])? {
        if f == 2 && w == 5 {
            out.push(s + ps);
        }
    }
    Some(())
}

/// Every height float in a MeshData: each LOD's positions (f5 in MeshLodData,
/// packed xyz) and the bounds (MeshData f6/f7, MeshLodData f17/f18).
fn y_slots(b: &[u8]) -> Option<(Vec<usize>, Option<usize>)> {
    let mut out = vec![];
    let mut first_vertex = None;
    for (f, w, s, e) in fields(b)? {
        match (f, w) {
            (5, 2) => {
                for (lf, lw, ls, le) in fields(&b[s..e])? {
                    match (lf, lw) {
                        (5, 2) => {
                            let (ps, pe) = (s + ls, s + le);
                            return_if((pe - ps) % 12 != 0)?;
                            let mut at = ps + 4;
                            first_vertex = first_vertex.or((pe > ps).then_some(at));
                            while at < pe {
                                out.push(at);
                                at += 12;
                            }
                        }
                        (17 | 18, 2) => vec3_y(b, s + ls, s + le, &mut out)?,
                        _ => {}
                    }
                }
            }
            (6 | 7, 2) => vec3_y(b, s, e, &mut out)?,
            _ => {}
        }
    }
    Some((out, first_vertex))
}

fn f32_at(b: &[u8], i: usize) -> f32 {
    f32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}

/// Is this wall already moved down? None when the mesh does not parse.
fn is_sunk(b: &[u8]) -> Option<bool> {
    let (_, first) = y_slots(b)?;
    Some(first.map(|i| f32_at(b, i) < -SINK / 2.0).unwrap_or(false))
}

fn sunk(b: &[u8]) -> Option<Vec<u8>> {
    let (slots, _) = y_slots(b)?;
    let mut out = b.to_vec();
    for i in slots {
        let y = f32_at(&out, i) - SINK;
        out[i..i + 4].copy_from_slice(&y.to_le_bytes());
    }
    Some(out)
}

// -------------------------------------------------------------- the API --
fn read_all(pkg: &Path, ws: &[kspkg::Entry]) -> Result<Vec<Vec<u8>>, String> {
    let mut f = File::open(pkg).map_err(|e| e.to_string())?;
    ws.iter().map(|e| kspkg::read_entry(&mut f, e).map_err(|e| e.to_string())).collect()
}

fn stat_key(p: &Path) -> String {
    std::fs::metadata(p).map(|m| format!("{}:{:?}", m.len(), m.modified().ok())).unwrap_or_default()
}

static CACHE: Mutex<Option<(String, Value)>> = Mutex::new(None);

/// {"ok", "state": "on"|"off"|"mixed"|"missing", "walls", "removed"}.
pub fn status() -> Value {
    let Some(pkg) = client() else { return json!({"ok": false, "error": "game content.kspkg not found"}) };
    let key = stat_key(&pkg);
    if let Some((k, v)) = CACHE.lock().unwrap().as_ref() {
        if *k == key {
            return v.clone();
        }
    }
    let r = (|| -> Result<Value, String> {
        let ws = walls(&pkg)?;
        if ws.is_empty() {
            return Ok(json!({"ok": true, "state": "missing", "walls": 0, "removed": 0}));
        }
        let data = read_all(&pkg, &ws)?;
        let removed = data.iter().filter(|d| is_sunk(d) == Some(true)).count();
        let state = if removed == 0 { "on" } else if removed == ws.len() { "off" } else { "mixed" };
        Ok(json!({"ok": true, "state": state, "walls": ws.len(), "removed": removed,
                  "path": pkg.to_string_lossy()}))
    })();
    let v = r.unwrap_or_else(|e| json!({"ok": false, "error": e}));
    if v["ok"] == true {
        *CACHE.lock().unwrap() = Some((key, v.clone()));
    }
    v
}

/// on = the game's walls, off = walls moved out of reach.
pub fn set(on: bool) -> Value {
    let Some(pkg) = client() else { return json!({"ok": false, "error": "game content.kspkg not found"}) };
    if crate::procs::game_running() {
        return json!({"ok": false, "error": "close the game first - it holds content.kspkg open"});
    }
    let r = set_in(&pkg, on);
    *CACHE.lock().unwrap() = None;
    match r {
        Ok(notes) => {
            let mut s = status();
            s["notes"] = json!(notes);
            s
        }
        Err(e) => json!({"ok": false, "error": e}),
    }
}

/// The work of set() on any archive (the dev bin runs it on a test copy).
pub fn set_in(pkg: &Path, on: bool) -> Result<Vec<String>, String> {
    let pkg = pkg.to_path_buf();
    (|| -> Result<Vec<String>, String> {
        let ws = walls(&pkg)?;
        if ws.is_empty() {
            return Err("no free roam walls in this game version".into());
        }
        let data = read_all(&pkg, &ws)?;
        let mut changes: Vec<(String, Vec<u8>)> = vec![];
        let mut notes = vec![];
        std::fs::create_dir_all(backup_dir()).map_err(|e| e.to_string())?;
        for (e, d) in ws.iter().zip(&data) {
            let is = is_sunk(d).ok_or_else(|| format!("{} does not parse; refusing to write", e.path))?;
            if !on && !is {
                // the archive copy is the factory one: keep it (refreshed after updates)
                crate::safefs::write_atomic(&backup_path(&e.path), d).map_err(|e| e.to_string())?;
                changes.push((e.path.clone(), sunk(d).ok_or("mesh edit failed")?));
            } else if on && is {
                match std::fs::read(backup_path(&e.path)) {
                    Ok(orig) if orig.len() == d.len() && is_sunk(&orig) == Some(false) => changes.push((e.path.clone(), orig)),
                    _ => notes.push(format!("no backup for {} - verify game files in Steam to restore it", e.path)),
                }
            }
        }
        if changes.is_empty() {
            return Ok(notes);
        }
        let written = kspkg_write::write_inplace(&pkg, &changes)?;
        let ver = kspkg_write::verify(&pkg);
        if ver["ok"] != true {
            let undone = kspkg_write::undo_inplace(&pkg, &written);
            return Err(format!("archive failed verification ({ver}); rolled back: {}", undone.is_ok()));
        }
        let mut f = File::open(&pkg).map_err(|e| e.to_string())?;
        for (path, blob) in &changes {
            let back = kspkg::find_entry(&pkg, path).ok().flatten().and_then(|e| kspkg::read_entry(&mut f, &e).ok());
            if back.as_deref() != Some(blob.as_slice()) {
                drop(f);
                let undone = kspkg_write::undo_inplace(&pkg, &written);
                return Err(format!("readback of {path} does not match; rolled back: {}", undone.is_ok()));
            }
        }
        notes.insert(0, format!("{} walls {}", changes.len(), if on { "restored" } else { "removed" }));
        Ok(notes)
    })()
}

/// (walls, removed) in any archive.
pub fn count_in(pkg: &Path) -> Result<(usize, usize), String> {
    let ws = walls(pkg)?;
    let data = read_all(pkg, &ws)?;
    Ok((ws.len(), data.iter().filter(|d| is_sunk(d) == Some(true)).count()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec3(y: f32) -> Vec<u8> {
        let mut v = vec![0x15];
        v.extend(y.to_le_bytes());
        v
    }

    #[test]
    fn sinks_positions_and_bounds_and_detects_it() {
        // lod: positions f5 (2 vertices), boundsMin f17
        let mut pos = vec![];
        for p in [1.0f32, 600.0, 3.0, 4.0, 650.0, 6.0] {
            pos.extend(p.to_le_bytes());
        }
        let mut lod = vec![0x2a, pos.len() as u8];
        lod.extend(&pos);
        let b = vec3(600.0);
        lod.extend([0x8a, 0x01, b.len() as u8]);
        lod.extend(&b);
        let mut mesh = vec![0x2a, lod.len() as u8];
        mesh.extend(&lod);
        mesh.extend([0x32, b.len() as u8]);
        mesh.extend(&b);
        assert_eq!(is_sunk(&mesh), Some(false));
        let s = sunk(&mesh).unwrap();
        assert_eq!(s.len(), mesh.len());
        assert_eq!(is_sunk(&s), Some(true));
        let (slots, _) = y_slots(&s).unwrap();
        assert_eq!(slots.len(), 4);
        assert_eq!(f32_at(&s, slots[0]), 600.0 - SINK);
        assert_eq!(f32_at(&s, 0x2 + 0x2 + 0x0), 1.0); // x untouched
    }
}
