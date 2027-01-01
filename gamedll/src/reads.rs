//! The bytes of files that the main thread stands still for.
//!
//! Like ahead.rs, for the plain "read this file": all reads go through one
//! queue to the drive, first come, first served, and in the middle of a track's
//! load one small file has thousands before it (0.7 seconds seen, and as much
//! again at the start). What the main thread read at the last start is read as
//! soon as the game is up, and handed over when it asks.
//!
//! Only files of the packages: what the game writes itself (saves, settings)
//! may be another by the time it is asked for. And the session that the game is
//! started into: that file was there before the game, which only reads it.

use crate::ahead::{let_go, Held};
use crate::code::{self, shape, Shape};
use crate::first::Text;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// read(loader, out, request): a future
const READ: &str = "48 89 5c 24 08 48 89 6c 24 10 48 89 74 24 18 57 48 83 ec 70 48 8b f2 48 8b d9 33 ed c5 f9 ef c0 c5 fa 7f 44 24 50 48 89 6c 24 60 33 d2 48 8d 4c 24 50 e8";
/// xor edx, edx; mov rcx, rbx; call [rax]; add rbx, 48; cmp rbx, rdi
const EACH: &str = "33 d2 48 8b cb ff 10 48 83 c3 48 48 3b df";
const EACH_AT: usize = 0xe9;
/// How one of its states is let go: its deleter is at +f0
const LET_GO: &str = "f0 0f c1 41 08 83 f8 01 75 23 4c 8b 81 f0 00 00 00 4d 85 c0 74 0d 49 8b 00 48 8b d1 49 8b c8 ff 10 eb 0a 48 8b 01 ba 01 00 00 00 ff 10";
const DELETER: usize = 0xf0;

pub fn shapes() -> [Shape; 2] {
    [READ, LET_GO].map(shape)
}

/// The function, and the jump that all calls of it go through.
pub fn places(text: &[u8], found: &[Vec<usize>]) -> Option<(usize, usize)> {
    let [read, go] = found else { return None };
    // (there is another like it; this one's requests are 48 bytes hex each)
    let mine = shape(EACH);
    let mut here = read.iter().filter(|f| mine.fits(text, **f + EACH_AT));
    let (&f, None) = (here.next()?, here.next()) else { return None };
    let goes = |o: &usize| text[*o] == 0xe9 && *o as i64 + 5 + i32::from_le_bytes(text[o + 1..o + 5].try_into().unwrap()) as i64 == f as i64;
    let mut j = (0..text.len().saturating_sub(5).min(4 << 20)).filter(goes);
    let at = j.next()?;
    (j.next().is_none() && !go.is_empty()).then_some((f, at))
}

/// As the game makes it: the file, from where, how much, ..
#[repr(C)]
pub struct Request {
    table: usize,
    path: Text,
    from: usize,
    size: isize,
    rest: [usize; 2],
}
type Read = unsafe extern "system-unwind" fn(*mut u8, *mut [usize; 2], *mut Request) -> *mut [usize; 2];
static REAL: AtomicUsize = AtomicUsize::new(0);

/// So many at most, and held so long.
const MOST: usize = 600;
const AT_MOST: Duration = Duration::from_secs(120);

type Path = Box<[u16]>;
#[derive(Default)]
struct Reads {
    began: Option<Instant>,
    list: Vec<Path>,
    /// (some are read twice)
    held: HashMap<Path, Vec<Held>>,
    noted: Vec<Path>,
    before: usize,
    saved: usize,
}
static ALL: Mutex<Option<Reads>> = Mutex::new(None);

fn file() -> Option<std::path::PathBuf> {
    Some(crate::hook::file()?.with_extension("reads"))
}

/// The session file that the game was started with (-startup_season=name).
fn started_into(args: impl Iterator<Item = String>) -> Option<String> {
    let name = args.filter_map(|a| a.trim_start_matches('-').strip_prefix("startup_season=").map(str::to_lowercase)).next()?;
    (!name.is_empty()).then(|| format!("\\{name}.seasondefinition"))
}

/// What ACECM gives to the running game anew when a track is added to it
/// (native/live/live.rs, TABLES). One of these held from the start would be the
/// table without the new track, and the track would be missing from the lists.
const RENEWED: [&str; 3] = ["system\\tracks.table", "system\\track_containers.table", "system\\freeroam_spawns.table"];

/// Of a package, and small: the sound banks are not. Or the start's session.
fn worth(path: &[u16]) -> bool {
    static SESSION: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let session = SESSION.get_or_init(|| started_into(std::env::args_os().map(|a| a.to_string_lossy().into_owned())));
    let p = String::from_utf16_lossy(path).to_lowercase().replace('/', "\\");
    if session.as_ref().is_some_and(|s| p.ends_with(s)) {
        return true;
    }
    !RENEWED.contains(&p.as_str()) && !p.contains(':') && !p.starts_with('\\') && !p.ends_with(".bank") && (!p.contains("tracks\\") || p.contains("tracks\\common_assets\\"))
}

extern "C" {
    fn malloc(n: usize) -> *mut u16;
}

/// A text for the game to keep: it takes it out of the request, and frees it
/// with this same library's free.
unsafe fn given(p: &[u16]) -> Text {
    if p.len() < 8 {
        return Text::of(p);
    }
    let m = malloc((p.len() + 1) * 2);
    assert!(!m.is_null());
    std::ptr::copy_nonoverlapping(p.as_ptr(), m, p.len());
    *m.add(p.len()) = 0;
    Text::of(std::slice::from_raw_parts(m, p.len()))
}

unsafe extern "system-unwind" fn read(loader: *mut u8, out: *mut [usize; 2], request: *mut Request) -> *mut [usize; 2] {
    let real: Read = std::mem::transmute(REAL.load(Relaxed));
    let r = &*request;
    let mine = crate::ahead::is_main() && r.from == 0 && r.size == -1 && worth(r.path.get());
    if !mine {
        return real(loader, out, request);
    }
    let path: Path = r.path.get().into();
    let first = with(|a| {
        if a.noted.len() < MOST {
            a.noted.push(path.clone());
        }
        a.began.replace(a.began.unwrap_or_else(Instant::now)).is_none().then(|| a.list.clone())
    });
    // (nothing is locked while the game's own code runs)
    for p in first.flatten().unwrap_or_default() {
        let mut ask = Request { table: r.table, path: given(&p), from: 0, size: -1, rest: [0, 0] };
        let mut o = [0usize; 2];
        real(loader, &mut o, &mut ask);
        if o[0] != 0 {
            with(|a| a.held.entry(p).or_default().push(Held { state: o[0], deleter: DELETER, used: None }));
        }
    }
    match with(|a| a.held.get_mut(&path)?.pop()).flatten() {
        // {state, true}: its future is the game's from here on
        Some(h) => {
            *out = [h.state, 1];
            out
        }
        None => real(loader, out, request),
    }
}

fn with<T>(f: impl FnOnce(&mut Reads) -> T) -> Option<T> {
    let mut a = ALL.lock().ok()?;
    Some(f(a.get_or_insert_with(|| Reads { list: file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default().lines().map(|l| l.encode_utf16().collect::<Path>()).filter(|p| !p.is_empty() && worth(p)).take(MOST).collect(), ..Default::default() })))
}

/// Now and then: writes the list for the next start, and lets go of what
/// nobody asked for.
pub fn tidy() {
    let Ok(mut all) = ALL.lock() else { return };
    let Some(a) = all.as_mut() else { return };
    let n = a.noted.len();
    let still = std::mem::replace(&mut a.before, n) == n;
    let text = (still && a.saved != n).then(|| {
        a.saved = n;
        (a.noted != a.list).then(|| a.noted.iter().filter_map(|p| String::from_utf16(p).ok()).collect::<Vec<_>>().join("\n"))
    });
    let old: Vec<Held> = if a.began.is_some_and(|b| b.elapsed() > AT_MOST) { a.held.drain().flat_map(|h| h.1).collect() } else { vec![] };
    drop(all);
    for h in &old {
        unsafe { let_go(h) };
    }
    if let (Some(Some(t)), Some(f)) = (text, file()) {
        let new = f.with_extension("reads_new");
        let _ = std::fs::write(&new, t).and_then(|_| std::fs::rename(&new, &f));
    }
}

/// # Safety
/// `f` and `jump` are those of `places` in the code of this program.
pub unsafe fn into(base: *mut u8, f: *mut u8, jump: *mut u8) -> Option<()> {
    let room = code::room(base, 64)?;
    let b = [&[0xff, 0x25, 0, 0, 0, 0][..], &(read as *const () as u64).to_le_bytes()].concat();
    std::ptr::copy_nonoverlapping(b.as_ptr(), room, b.len());
    code::seal(room, 64);
    REAL.store(f as usize, Relaxed);
    code::write(jump.add(1), &code::far(room, jump.add(5))?).then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_stays_as_it_is() {
        let w = |p: &str| worth(&p.encode_utf16().collect::<Vec<_>>());
        assert!(w("system\\SavedDrivers\\default.driverfinalstate") && w("uiresources/localization/en.loc") && w("content\\tracks\\common_assets\\x"));
        assert!(!w("C:\\Users\\me\\Saved Games\\ACE\\video.videosettings") && !w("\\\\pc\\x") && !w("content/sfx/gui.bank") && !w("content\\tracks\\imola\\x"));
    }

    #[test]
    fn not_what_a_new_track_changes() {
        for p in ["system\\tracks.table", "system/track_containers.table", "System\\freeroam_spawns.table"] {
            assert!(!worth(&p.encode_utf16().collect::<Vec<_>>()), "{p}");
        }
        // the names as the code in the game has them
        let live = include_str!("../../native/live/live.rs");
        assert_eq!(live.matches(".table\\0").count(), RENEWED.len());
        assert!(RENEWED.iter().all(|t| live.contains(&t.replace('\\', "\\\\"))));
        assert!(worth(&"system\\weather_presets.table".encode_utf16().collect::<Vec<_>>()));
    }

    #[test]
    fn the_session_of_the_start() {
        let s = |a: &[&str]| started_into(a.iter().map(|x| x.to_string()));
        assert_eq!(s(&["x.exe", "-no_intro", "-startup_season=acecm_Start"]).as_deref(), Some("\\acecm_start.seasondefinition"));
        assert_eq!(s(&["x.exe", "--startup_season=a"]).as_deref(), Some("\\a.seasondefinition"));
        assert!(s(&["x.exe", "-url=acecm"]).is_none() && s(&["-startup_season="]).is_none());
    }

    #[test]
    fn a_text_of_its_own() {
        extern "C" {
            fn free(p: *mut u16);
        }
        for p in ["short", "sevenxx", "eight xx", "content\\cars\\a"] {
            let v: Vec<u16> = p.encode_utf16().collect();
            unsafe {
                let t = given(&v);
                assert_eq!(t.get(), &v[..]);
                if v.len() > 7 {
                    let m = t.get().as_ptr() as *mut u16;
                    assert!(m as *const u16 != v.as_ptr() && *m.add(v.len()) == 0);
                    free(m);
                }
            }
        }
    }
}
