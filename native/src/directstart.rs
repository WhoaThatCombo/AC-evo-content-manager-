//! Single player straight onto the track, past the garage.
//!
//! The game writes every session it starts into last_season.seasondefinition,
//! and started with `-startup_season=<name>` it goes right into the session
//! of that file: no garage to load first (13 s of 48 on the PC this was
//! measured on). So the file of each session Drive starts is kept, and the
//! same pick starts from it the next time.
//!
//! Without opponents a car seen on one track and a track driven with another
//! car can be put together: the session's part and the driver's part are
//! fields of their own (25 the cars and drivers, 101 who is in it).
//!
//! What a file names must still be what it was: the game's build, and the
//! mods it uses, are in its stamp.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sha2::Digest;

use crate::{gamesettings, logs, mods, paths, safefs};

/// The option for the game, and the name of its file.
const NAME: &str = "acecm_start";
/// So many are kept, a few KB each.
const MOST: usize = 300;

/// What Drive wants: `session` all but the car, `car` the preset.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub session: String,
    pub car: String,
    /// with opponents: only as it was
    pub grid: bool,
    /// the names that must be in the file
    pub track: String,
}

fn dir() -> PathBuf {
    paths::data().join("starts")
}

fn file(w: &Want) -> PathBuf {
    dir().join(format!("{}.json", sha2::Sha256::digest(format!("{}\n{}", w.session, w.car)).iter().take(12).map(|x| format!("{x:02x}")).collect::<String>()))
}

// ------------------------------------------------------------- the format --
fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let (mut v, mut s) = (0u64, 0);
    loop {
        let c = *b.get(*i)?;
        *i += 1;
        v |= ((c & 127) as u64).checked_shl(s)?;
        if c < 128 {
            return Some(v);
        }
        s += 7;
        if s > 63 {
            return None;
        }
    }
}

/// The fields of a message: number and the whole bytes of each.
fn fields(b: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    let (mut i, mut out) = (0, Vec::new());
    while i < b.len() {
        let from = i;
        let tag = varint(b, &mut i)?;
        match tag & 7 {
            0 => { varint(b, &mut i)?; }
            1 => i += 8,
            2 => { let n = varint(b, &mut i)? as usize; i = i.checked_add(n)?; }
            5 => i += 4,
            _ => return None,
        }
        out.push((tag >> 3, b.get(from..i)?));
    }
    Some(out)
}

const DRIVERS: u64 = 25;
const ENTRIES: u64 = 101;

fn sound(b: &[u8]) -> bool {
    fields(b).is_some_and(|f| [10, DRIVERS, ENTRIES].iter().all(|n| f.iter().any(|x| x.0 == *n)))
}

/// `session` with the driver and car of `car`.
fn joined(session: &[u8], car: &[u8]) -> Option<Vec<u8>> {
    let (s, c) = (fields(session)?, fields(car)?);
    let mut out = Vec::new();
    let mut done = [false; 2];
    for (n, raw) in &s {
        match [DRIVERS, ENTRIES].iter().position(|x| x == n) {
            None => out.extend_from_slice(raw),
            Some(k) if !done[k] => {
                done[k] = true;
                c.iter().filter(|x| x.0 == *n).for_each(|x| out.extend_from_slice(x.1));
            }
            Some(_) => {}
        }
    }
    (done == [true; 2]).then_some(out)
}

// -------------------------------------------------------------- the stamp --
/// The build of the game: its exe's link time (our own changes leave it).
fn build(exe: &Path) -> Option<u32> {
    let mut h = [0u8; 4096];
    let n = std::io::Read::read(&mut std::fs::File::open(exe).ok()?, &mut h).ok()?;
    let u = |o: usize| h.get(o..o + 4).filter(|_| o + 4 <= n).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    u(u(0x3c)? as usize + 8)
}

/// Every car and track the file names: `content\cars\<id>\`.
fn named(b: &[u8]) -> Vec<(&'static str, String)> {
    let mut out: Vec<(&str, String)> = Vec::new();
    for kind in ["cars", "tracks"] {
        let key = format!("content\\{kind}\\");
        for i in memchr::memmem::find_iter(b, key.as_bytes()) {
            let id: String = b[i + key.len()..].iter().take(80).take_while(|c| c.is_ascii_alphanumeric() || b"_-.".contains(c)).map(|c| *c as char).collect();
            if !id.is_empty() && id != "common_assets" && !out.iter().any(|x| x.0 == kind && x.1 == id) {
                out.push((kind, id));
            }
        }
    }
    out.sort();
    out
}

fn stamp(b: &[u8], exe: &Path, mods: &Path) -> Option<String> {
    let mut s = format!("{:x}", build(exe)?);
    for (kind, id) in named(b) {
        let loose = mods.join("content").join(kind).join(&id);
        for f in [mods.join(format!("{id}.kspkg")), loose.join(format!("{id}.scene")), loose.join(format!("{id}.track")), loose.join("data").join(format!("{id}.car"))] {
            if let Ok(m) = std::fs::metadata(&f) {
                let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                s += &format!(" {id}:{}:{t}", m.len());
            }
        }
    }
    Some(s)
}

fn stamp_now(b: &[u8]) -> Option<String> {
    stamp(b, Path::new(&crate::backend::game_exe()), Path::new(&mods::client_mods_dir()))
}

// ----------------------------------------------------------- keep and find --
struct Kept {
    at: PathBuf,
    want: Want,
    stamp: String,
    bytes: Vec<u8>,
}

fn read(p: &Path) -> Option<Kept> {
    let v: Value = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(String::from);
    let hex = s("season")?;
    let bytes: Option<Vec<u8>> = (0..hex.len() / 2).map(|i| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    Some(Kept { at: p.into(), want: Want { session: s("session")?, car: s("car")?, grid: v.get("grid")?.as_bool()?, track: s("track")? }, stamp: s("stamp")?, bytes: bytes? })
}

fn all() -> Vec<Kept> {
    let mut f: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir()).into_iter().flatten().flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json")).filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    f.sort_by(|a, b| b.0.cmp(&a.0));
    // (our own files, the oldest ones)
    f.iter().skip(MOST).for_each(|x| { let _ = std::fs::remove_file(&x.1); });
    f.iter().take(MOST).filter_map(|x| read(&x.1)).collect()
}

/// Is this the session of that pick?
fn fits(b: &[u8], w: &Want) -> bool {
    let has = |s: &str| !s.is_empty() && memchr::memmem::find(b, s.as_bytes()).is_some();
    sound(b) && has(&format!("\\{}.mechanicalcarpreset", w.car)) && has(&w.track)
}

fn keep(w: &Want, b: &[u8]) -> Result<(), String> {
    let stamp = stamp_now(b).ok_or("the game's build is not known")?;
    let hex: String = b.iter().map(|c| format!("{c:02x}")).collect();
    let v = json!({"session": w.session, "car": w.car, "grid": w.grid, "track": w.track, "stamp": stamp, "season": hex});
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    safefs::write_atomic(&file(w), v.to_string().as_bytes()).map_err(|e| e.to_string())
}

/// The file for this pick and those it was made of.
fn find(w: &Want, have: Vec<Kept>, now: &dyn Fn(&[u8]) -> Option<String>) -> Option<(Vec<u8>, Vec<PathBuf>)> {
    let good = |k: &Kept| sound(&k.bytes) && now(&k.bytes).is_some_and(|s| s == k.stamp);
    if let Some(k) = have.iter().find(|k| k.want == *w && good(k)) {
        return Some((k.bytes.clone(), vec![k.at.clone()]));
    }
    if w.grid {
        return None;
    }
    let s = have.iter().find(|k| k.want.session == w.session && !k.want.grid && good(k))?;
    let c = have.iter().find(|k| k.want.car == w.car && !k.want.grid && good(k))?;
    let b = joined(&s.bytes, &c.bytes)?;
    fits(&b, w).then(|| (b, vec![s.at.clone(), c.at.clone()]))
}

/// Lay the file of this pick out for the game. The option to start it with,
/// and what to forget should it not work.
pub fn ready(w: &Want) -> Option<(String, Vec<PathBuf>)> {
    if !crate::config::load().get("direct_start").and_then(|v| v.as_bool()).unwrap_or(true) {
        return None;
    }
    let (b, from) = find(w, all(), &stamp_now)?;
    let at = Path::new(&gamesettings::settings_dir()).join(format!("{NAME}.seasondefinition"));
    if let Err(e) = safefs::write_atomic(&at, &b) {
        logs::warn(format!("direct start: {}: {e}", at.display()));
        return None;
    }
    Some((format!("-startup_season={NAME}"), from))
}

pub fn forget(from: &[PathBuf]) {
    from.iter().for_each(|f| { let _ = std::fs::remove_file(f); });
}

/// Keep the session the game is starting now: it writes the file while it
/// loads. In the background.
pub fn remember(w: Want, since: std::time::SystemTime) {
    std::thread::spawn(move || {
        let at = Path::new(&gamesettings::settings_dir()).join("last_season.seasondefinition");
        let t = std::time::Instant::now();
        while t.elapsed().as_secs() < 60 {
            std::thread::sleep(std::time::Duration::from_millis(1000));
            if !std::fs::metadata(&at).and_then(|m| m.modified()).is_ok_and(|m| m >= since) {
                continue;
            }
            // (written at once, but not in one piece perhaps)
            std::thread::sleep(std::time::Duration::from_millis(500));
            match std::fs::read(&at) {
                Ok(b) if fits(&b, &w) => match keep(&w, &b) {
                    Ok(()) => return logs::info(format!("direct start: kept {} with {}", w.track, w.car)),
                    Err(e) => return logs::warn(format!("direct start: not kept: {e}")),
                },
                Ok(_) => return logs::info(format!("direct start: the game's file is of another session than {} with {}", w.track, w.car)),
                Err(_) => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(parts: &[(u64, &[u8])]) -> Vec<u8> {
        let mut o = Vec::new();
        for (n, b) in parts {
            let mut t = n << 3 | 2;
            while t > 127 {
                o.push(t as u8 | 128);
                t >>= 7;
            }
            o.push(t as u8);
            o.push(b.len() as u8);
            o.extend_from_slice(b);
        }
        o
    }

    fn season(track: &str, car: &str) -> Vec<u8> {
        msg(&[(2, b"Practice"), (10, format!("{track} content\\tracks\\{track}\\x").as_bytes()), (12, b""),
            (25, format!("content\\cars\\{car}\\presets\\preset_{car}.mechanicalcarpreset").as_bytes()), (101, car.as_bytes()), (666, b"x")])
    }

    fn want(track: &str, car: &str, grid: bool) -> Want {
        Want { session: format!("PRACTICE {track}"), car: format!("preset_{car}"), grid, track: track.into() }
    }

    fn kept(track: &str, car: &str, grid: bool) -> Kept {
        Kept { at: format!("{track}_{car}").into(), want: want(track, car, grid), stamp: "s".into(), bytes: season(track, car) }
    }

    #[test]
    fn the_same_pick_and_two_put_together() {
        let have = || vec![kept("Imola", "a", false), kept("Monza", "b", false), kept("Spa", "a", true)];
        let same = |_: &[u8]| Some("s".to_string());
        assert_eq!(find(&want("Imola", "a", false), have(), &same).unwrap().0, season("Imola", "a"));
        // Imola with b: its session, b's driver and car
        let (b, from) = find(&want("Imola", "b", false), have(), &same).unwrap();
        assert!(fits(&b, &want("Imola", "b", false)) && !fits(&b, &want("Imola", "a", false)) && from.len() == 2);
        assert_eq!(fields(&b).unwrap().iter().map(|f| f.0).collect::<Vec<_>>(), [2, 10, 12, 25, 101, 666]);
        // a race only as it was; a track or a car not seen yet: not at all
        assert!(find(&want("Spa", "a", true), have(), &same).is_some());
        assert!(find(&want("Spa", "b", true), have(), &same).is_none());
        assert!(find(&want("Suzuka", "a", false), have(), &same).is_none() && find(&want("Imola", "c", false), have(), &same).is_none());
        // the game or a mod has changed
        assert!(find(&want("Imola", "a", false), have(), &|_| Some("t".into())).is_none());
    }

    #[test]
    fn the_stamp_follows_the_mods() {
        let d = std::env::temp_dir().join(format!("acecm_directstart_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("game.exe");
        let mut e = vec![0u8; 512];
        e[0x3c] = 0x80;
        e[0x88..0x8c].copy_from_slice(&0x6b22c5e3u32.to_le_bytes());
        std::fs::write(&exe, &e).unwrap();
        let b = season("own", "mycar");
        assert_eq!(named(&b), [("cars", "mycar".to_string()), ("tracks", "own".to_string())]);
        let first = stamp(&b, &exe, &d).unwrap();
        assert_eq!(first, "6b22c5e3");
        std::fs::write(d.join("mycar.kspkg"), b"12345").unwrap();
        let second = stamp(&b, &exe, &d).unwrap();
        assert!(second.starts_with("6b22c5e3 mycar:5:"), "{second}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn nonsense_is_no_session() {
        assert!(!sound(b"") && !sound(b"\xff\xff\xff") && !sound(&msg(&[(10, b"x")])) && !fits(&season("Imola", "a"), &want("Monza", "a", false)));
        assert!(fields(&[0x52, 0xff, 0xff, 0xff, 0xff, 0x0f]).is_none());
    }
}
