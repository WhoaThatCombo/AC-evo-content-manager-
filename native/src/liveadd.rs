//! Adds a car to the running game: the asking side of the `live` mod
//! (startpatch.rs; live/live.rs is what answers, inside the game). Both share
//! 4 KB of memory that only this user can open. The game looks at it once a
//! second, reads the package on a thread of its own, and puts the car in
//! when it stands in the garage and loads nothing.
//!
//! One car at a time, on one thread; everybody else only leaves a name in the
//! list or reads how far it is.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::startpatch::{has, Mod};
use crate::{logs, mods, procs};

struct Car {
    name: String,
    /// not a car: the tables of tracks (livetracks.rs), new in them is `name`
    track: bool,
    /// wait, run, done, known (it was there already), failed
    state: &'static str,
    text: String,
}

/// (the cars, is the thread there)
static CARS: Mutex<(Vec<Car>, bool)> = Mutex::new((Vec::new(), false));

/// The game does not look for so long: it still starts, or hangs.
const SILENT: Duration = Duration::from_secs(180);

/// What the game's answer means: (state, text).
fn answer(r: i32) -> (&'static str, &'static str) {
    match r {
        1 => ("done", "is in the game now. Open the list again to see it"),
        -4 => ("known", "is in the game already. If you changed it, restart the game to get the new version"),
        -1 => ("failed", "is not in the mods folder the game uses. Check the folder in Settings"),
        -2 => ("failed", "could not be opened by the game. It will be there after a restart of the game"),
        -3 | -11 => ("failed", "is broken: the file is damaged. Install it again"),
        -6 => ("failed", "holds no car, or more than one. The game can only add one car at a time"),
        -8 => ("failed", "is in the list but not complete. Restart the game before you use it"),
        -12 | -13 => ("failed", "could not be put into the running game. Restart the game to get it; nothing else has changed"),
        -9 => ("done", "is in the game now, but it may have no sound until you restart the game"),
        -10 => ("failed", "is in the game now. Restart the game before you go online"),
        _ => ("failed", "could not be added. Restart the game to get it; nothing else has changed"),
    }
}

fn set(name: &str, state: &'static str, text: &str) {
    let mut g = CARS.lock().unwrap();
    if let Some(c) = g.0.iter_mut().find(|c| c.name == name) {
        if c.text != text || c.state != state {
            c.state = state;
            c.text = text.into();
            if !matches!(state, "wait" | "run") {
                logs::info(format!("live cars: {name} {text}"));
            }
        }
    }
}

/// GET /api/liveadd: {available, cars: [{name, state, text}]}
pub fn status() -> Value {
    json!({"ok": true, "available": has(Mod::Live), "cars": cars()})
}

/// The cars of this run of ACECM, for the live feed too: costs nothing.
pub fn cars() -> Value {
    CARS.lock().unwrap().0.iter().map(|c| json!({"name": c.name, "state": c.state, "text": c.text})).collect()
}

/// Is this car mod in the running game, or on its way into it?
pub fn in_or_coming(file: &str) -> bool {
    let n = file.strip_suffix(".kspkg").unwrap_or(file);
    CARS.lock().unwrap().0.iter().any(|c| c.name == n && c.state != "failed")
}

pub fn any() -> bool {
    CARS.lock().unwrap().0.iter().any(|c| c.state != "failed")
}

/// Cars still on their way.
pub fn pending() -> bool {
    CARS.lock().unwrap().0.iter().any(|c| matches!(c.state, "wait" | "run"))
}

/// POST /api/liveadd {name}: that car mod, from the game's mods folder.
pub fn add(name: &str) -> Value {
    let name = name.trim();
    let name = if name.to_ascii_lowercase().ends_with(".kspkg") { &name[..name.len() - 6] } else { name };
    let err = |e: &str| json!({"ok": false, "error": e});
    if name.is_empty() || name.contains(['/', '\\', ':']) || name.chars().any(|c| c < ' ') {
        return err("not the name of a car mod");
    }
    if !Path::new(&mods::client_mods_dir()).join(format!("{name}.kspkg")).is_file() {
        return err("that car is not in the game's mods folder");
    }
    if !procs::game_running() {
        return err("the game is not running. The car will be there when you start it");
    }
    if !has(Mod::Live) {
        return err("the running game cannot take a new car. Close it, then turn on \"Add new cars and tracks while the game runs\" in Settings");
    }
    let mut g = CARS.lock().unwrap();
    if !g.0.iter().any(|c| c.name == name && matches!(c.state, "wait" | "run")) {
        g.0.retain(|c| c.name != name);
        // (the page shows the last few)
        while g.0.len() >= 40 && !matches!(g.0[0].state, "wait" | "run") {
            g.0.remove(0);
        }
        push(&mut g.0, name, false);
    }
    start(&mut g);
    json!({"ok": true})
}

fn push(cars: &mut Vec<Car>, name: &str, track: bool) {
    cars.push(Car { name: name.into(), track, state: "wait", text: "waits for its turn".into() });
}

fn start(g: &mut (Vec<Car>, bool)) {
    if !g.1 {
        g.1 = std::thread::Builder::new().name("liveadd".into()).spawn(work).is_ok();
    }
}

/// The loose tables of tracks have something new for the running game, the
/// track `name`.
pub fn tracks(name: &str) {
    let mut g = CARS.lock().unwrap();
    // (one that is being asked for already may have read the old ones)
    g.0.retain(|c| !(c.track && c.name == name && c.state != "run"));
    push(&mut g.0, name, true);
    start(&mut g);
}

/// Is there a track the running game could not take? Only a new start helps.
pub fn track_failed() -> bool {
    CARS.lock().unwrap().0.iter().any(|c| c.track && c.state == "failed")
}

/// The game was closed: what it was asked for is its past.
pub fn forget_tracks() {
    CARS.lock().unwrap().0.retain(|c| !c.track || matches!(c.state, "wait" | "run"));
}

/// New cars were put into the game's mods folder: give them to the running
/// game, if there is one and it can take them. Returns at once.
pub fn offer(names: Vec<String>) {
    if names.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new().name("liveoffer".into()).spawn(move || {
        if procs::game_running() && has(Mod::Live) {
            for n in names {
                add(&n);
            }
        }
    });
}

fn work() {
    loop {
        let (next, track) = {
            let mut g = CARS.lock().unwrap();
            match g.0.iter_mut().find(|c| c.state == "wait") {
                Some(c) => {
                    c.state = "run";
                    (c.name.clone(), c.track)
                }
                None => {
                    g.1 = false;
                    return;
                }
            }
        };
        // (a panic must not leave the list waiting for ever)
        let r = std::panic::catch_unwind(|| {
            let path = if track { "*t".into() } else { path_of(&next, &mods::client_mods_dir()) };
            give(&next, &path, crate::livetracks::game)
        });
        let (state, text) = r.unwrap_or(("failed", "could not be added. Restart the game to get it".into()));
        set(&next, state, &text);
    }
}

fn path_of(car: &str, dir: &str) -> String {
    let p = Path::new(dir).join(format!("{car}.kspkg"));
    std::path::absolute(&p).unwrap_or(p).to_string_lossy().into_owned()
}

/// Who asks the game for something: one at a time.
static ASK: Mutex<()> = Mutex::new(());

/// The map of the next free roam (livetracks.rs), empty: Eifel.
pub fn roam(name: &str) -> Result<(), String> {
    const NO: &str = "Restart the game and try again";
    let t = Instant::now();
    let _one = loop {
        match ASK.try_lock() {
            Ok(g) => break g,
            Err(std::sync::TryLockError::Poisoned(g)) => break g.into_inner(),
            Err(_) if t.elapsed() > Duration::from_secs(20) => return Err("a new car or track is still on its way into the game. Try again in a minute".into()),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    let m = Shared::open().ok_or("the game could not be asked: no shared memory")?;
    if name.len() > 200 {
        return Err("the map's name is too long for the game".into());
    }
    let id = m.ask(&"*f".encode_utf16().chain(name.bytes().map(u16::from)).chain([0]).collect::<Vec<_>>());
    let t = Instant::now();
    while m.get(DONE) != id {
        if t.elapsed() > Duration::from_secs(60) || !crate::livetracks::game() {
            m.drop(id);
            return Err(format!("the game did not take the map. {NO}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let r = m.get(RESULT) as i32;
    logs::info(format!("live cars: free roam on {name:?}: {r} after {:.1} s ({} us)", t.elapsed().as_secs_f64(), m.get(TOOK)));
    match r {
        1 => Ok(()),
        -1 => Err(format!("the running game has the start parts of an earlier ACECM. {NO}")),
        -15 => Err(format!("the running game does not know this map. {NO}")),
        _ => Err(format!("the game could not read the map's start places. {NO}")),
    }
}

/// Ask for `path`: a package, or "*t", the loose tables of tracks.
fn give(name: &str, path: &str, game: fn() -> bool) -> (&'static str, String) {
    let _one = ASK.lock().unwrap_or_else(|e| e.into_inner());
    let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let Some(m) = Shared::open() else { return ("failed", "could not be offered to the game: no shared memory".into()) };
    if path.len() > 1000 {
        return ("failed", "lies in a folder with too long a name for the game".into());
    }
    let id = m.ask(&path);
    let (t, mut seen) = (Instant::now(), Instant::now());
    set(name, "run", "is waiting for the game");
    let mut told = None;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        // (before the game is looked for: it may have ended right after)
        if told.is_none() && m.get(DONE) == id {
            let r = m.get(RESULT) as i32;
            let (state, text) = answer(r);
            logs::info(format!("live cars: {name}: {r} after {:.1} s; the game stood still for {} ms (brands, cars, presets, ids, sounds, digests: {} us)",
                t.elapsed().as_secs_f64(), m.get(FREEZE) / 1000, (0..6).map(|i| m.get(TOOK + 4 * i).to_string()).collect::<Vec<_>>().join(", ")));
            if state != "done" {
                return (state, text.into());
            }
            told = Some(text);
            set(name, "run", "is in the game. Wait a moment before you go online");
        }
        let step = m.get(STEP);
        if let (Some(text), 5) = (told, step) {
            return ("done", text.into());
        }
        if told.is_none() {
            match step {
                1 => set(name, "run", "is being read by the game"),
                2 => set(name, "run", "will be added when you are in the garage"),
                _ => {}
            }
        }
        if seen.elapsed() > Duration::from_secs(2) {
            seen = Instant::now();
            if !game() {
                m.drop(id);
                return ("known", "will be there when you start the game again".into());
            }
            if step == 0 && t.elapsed() > SILENT {
                m.drop(id);
                return ("failed", "could not be added: the game does not answer. It will be there after a restart of the game".into());
            }
        }
    }
}

// ------------------------------------------------------- the shared memory --
// u32: magic, version, asked (a number), done (that number again), result,
// step, cars, files, freeze (us), took[7]; at 64 the path, UTF-16
const MAGIC: u32 = 0x4c45_4341;
const ASKED: usize = 8;
const DONE: usize = 12;
const RESULT: usize = 16;
const STEP: usize = 20;
const FREEZE: usize = 32;
const TOOK: usize = 36;
const PATH: usize = 64;
const SIZE: usize = 4096;

/// Stays open as long as ACECM runs, and in the game too.
#[derive(Clone, Copy)]
struct Shared(usize);

impl Shared {
    fn get(self, o: usize) -> u32 {
        unsafe { std::ptr::read_volatile((self.0 + o) as *const u32) }
    }
    fn put(self, o: usize, v: u32) {
        unsafe { std::ptr::write_volatile((self.0 + o) as *mut u32, v) }
    }
    fn ask(self, path: &[u16]) -> u32 {
        let id = self.get(ASKED).max(self.get(DONE)) + 1;
        self.put(0, MAGIC);
        self.put(4, 1);
        for (i, c) in path.iter().enumerate() {
            unsafe { std::ptr::write_volatile((self.0 + PATH + 2 * i) as *mut u16, *c) }
        }
        self.put(RESULT, 0);
        self.put(STEP, 0);
        // the number last: with it the game starts
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        self.put(ASKED, id);
        id
    }
    /// Nobody waits for it any more: the next start must not see it.
    fn drop(self, id: u32) {
        self.put(DONE, id);
    }

    /// Made for this user alone, in this session.
    #[cfg(windows)]
    fn open() -> Option<Shared> {
        use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW};
        use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER};
        use windows_sys::Win32::System::Memory::{CreateFileMappingW, MapViewOfFile, FILE_MAP_READ, FILE_MAP_WRITE, PAGE_READWRITE};
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        static MAP: std::sync::OnceLock<Option<Shared>> = std::sync::OnceLock::new();
        *MAP.get_or_init(|| unsafe {
            let mut token = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let (mut user, mut n) = ([0u64; 64], 0);
            let ok = GetTokenInformation(token, TokenUser, user.as_mut_ptr() as _, 512, &mut n);
            CloseHandle(token);
            let mut sid = std::ptr::null_mut();
            if ok == 0 || ConvertSidToStringSidW((*(user.as_ptr() as *const TOKEN_USER)).User.Sid, &mut sid) == 0 {
                return None;
            }
            let len = (0..).take_while(|i| *sid.add(*i) != 0).count();
            let rule = format!("D:P(A;;GA;;;{})", String::from_utf16_lossy(std::slice::from_raw_parts(sid, len)));
            LocalFree(sid as _);
            let rule: Vec<u16> = rule.encode_utf16().chain([0]).collect();
            let mut desc = std::ptr::null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(rule.as_ptr(), 1, &mut desc, std::ptr::null_mut()) == 0 {
                return None;
            }
            let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: desc, bInheritHandle: 0 };
            // (a test must not talk to a game that happens to run)
            let name: Vec<u16> = (if cfg!(test) { "Local\\ACECM_EVO_tst\0" } else { "Local\\ACECM_EVO_add\0" }).encode_utf16().collect();
            let h = CreateFileMappingW(INVALID_HANDLE_VALUE, &sa, PAGE_READWRITE, 0, SIZE as u32, name.as_ptr());
            LocalFree(desc);
            if h.is_null() {
                return None;
            }
            let v = MapViewOfFile(h, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, SIZE).Value;
            (!v.is_null()).then_some(Shared(v as usize))
        })
    }
    #[cfg(not(windows))]
    fn open() -> Option<Shared> {
        None
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// A stand-in for the game answers through the same memory.
    #[test]
    fn asked_and_answered() {
        let m = Shared::open().unwrap();
        assert!(Shared::open().unwrap().0 == m.0);
        let p: Vec<u16> = "C:\\mods\\ks_x.kspkg\0".encode_utf16().collect();
        let id = m.ask(&p);
        assert!(m.get(0) == MAGIC && m.get(ASKED) == id && m.get(DONE) != id && m.get(STEP) == 0);
        assert!(unsafe { std::slice::from_raw_parts((m.0 + PATH) as *const u16, p.len()) } == &p[..]);
        m.drop(id);
        assert!(m.ask(&p) == id + 1);
        m.drop(id + 1);
    }

    /// ACECM_TEST_LIVE=<folder>|<car>: given to whatever answers (the game's
    /// own code in a test process, evostart/live_test.rs), then once more.
    #[test]
    fn given_to_the_game() {
        let Ok(what) = std::env::var("ACECM_TEST_LIVE") else { return };
        let (dir, car) = what.split_once('|').unwrap();
        let r = give(car, &path_of(car, dir), || true);
        assert!(r.0 == "done", "{r:?}");
        let r = give(car, &path_of(car, dir), || true);
        assert!(r.0 == "known", "{r:?}");
        let r = give("ks_not_there", &path_of("ks_not_there", dir), || true);
        assert!(r.0 == "failed", "{r:?}");
    }

    #[test]
    fn names_that_are_none() {
        for n in ["", "..\\x", "a/b", "c:x", "ks_not_there_at_all"] {
            assert!(add(n)["ok"] == false, "{n}");
        }
        assert!(cars().as_array().unwrap().is_empty());
        assert!(answer(1).0 == "done" && answer(-4).0 == "known" && answer(-7).0 == "failed");
    }
}
