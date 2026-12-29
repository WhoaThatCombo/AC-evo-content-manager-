//! Files somebody will wait for are asked for beforehand.
//!
//! At its start the game goes through all cars and waits for each of some 1500
//! small files on its own, 2.2 seconds, with the loading threads idle in
//! between. And in the middle of a track's load it waits 2.4 seconds for eight
//! curves, as a file gives up its turn while it is read, with 4000 others in
//! the queue by then. Which files these are is the same at each start. So they
//! are written down, and the next time all are asked for at the first one, the
//! same way as the game does it; when the game asks, they are there.
//!
//! The game keeps nothing that nobody holds, so what came is held here until
//! some seconds after the game asked for it. A file that is gone or new since
//! then costs or saves nothing: the game asks for what it wants as ever.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void as V;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering::*};
use std::sync::Mutex;
use std::thread::ThreadId;
use std::time::{Duration, Instant};

/// Held so long after its use, and at most.
const AFTER: Duration = Duration::from_secs(5);
const AT_MOST: Duration = Duration::from_secs(120);
/// Written down in this time, and so many. Those that the game does not wait
/// for at once only at the very start, while it goes through its cars: what a
/// track or a car is made of would be too much to hold.
const NOTED: Duration = Duration::from_secs(90);
const CARS: Duration = Duration::from_secs(8);
/// Written at least so often while more come. And a start that lasted so long
/// has seen all: what it did not ask for is taken off the list.
const OFTEN: Duration = Duration::from_secs(4);
const ALL_SEEN: Duration = Duration::from_secs(60);
const MOST: usize = 6000;

/// A kind of file (which of the game's functions) and its path.
type File = (u8, Box<[u16]>);

/// A future of the game's: its state, counted, with what came in it.
pub struct Held {
    pub state: usize,
    pub deleter: usize,
    pub used: Option<Instant>,
}

pub struct Ahead {
    began: Option<(Instant, ThreadId)>,
    list: Vec<File>,
    next: usize,
    held: HashMap<File, Held>,
    noted: Vec<File>,
    known: HashSet<File>,
    /// how many were noted at the last look, and are in the file
    before: usize,
    saved: usize,
    when: Option<Instant>,
    /// the list has been looked through after ALL_SEEN
    seen: bool,
}

static ALL: Mutex<Option<Ahead>> = Mutex::new(None);

fn file() -> Option<PathBuf> {
    Some(crate::hook::file()?.with_extension("files"))
}

/// Each line: the kind, a space, the path.
fn read(text: &str, kinds: usize) -> Vec<File> {
    text.lines().filter_map(|l| l.split_once(' ')).filter_map(|(k, p)| Some((k.parse().ok()?, p.encode_utf16().collect()))).filter(|f: &File| (f.0 as usize) < kinds && !f.1.is_empty()).take(MOST).collect()
}

/// Files of one track or another are not for the next start.
fn worth(path: &[u16]) -> bool {
    let p = String::from_utf16_lossy(path).to_lowercase().replace('/', "\\");
    !p.contains("tracks\\") || p.contains("tracks\\common_assets\\")
}

/// What lets go of a state: as the game does it after waiting.
pub unsafe fn let_go(h: &Held) {
    let s = h.state as *mut u8;
    if (*(s.add(8) as *const AtomicU32)).fetch_sub(1, SeqCst) == 1 {
        let own = *(s.add(h.deleter) as *const *mut V);
        if own.is_null() {
            let f: unsafe extern "system-unwind" fn(*mut u8, u32) = std::mem::transmute(**(s as *const *const usize));
            f(s, 1);
        } else {
            let f: unsafe extern "system-unwind" fn(*mut V, *mut u8) = std::mem::transmute(**(own as *const *const usize));
            f(own, s);
        }
    }
}

impl Ahead {
    fn new(list: Vec<File>) -> Ahead {
        Ahead { began: None, list, next: 0, held: HashMap::new(), noted: Vec::new(), known: HashSet::new(), before: 0, saved: 0, when: None, seen: false }
    }

    /// The game asks for this one (and waits). True: it is the thread that all
    /// wait for.
    fn asked(&mut self, f: &File, waits: bool, now: Instant) -> bool {
        let me = std::thread::current().id();
        let (began, main) = *self.began.get_or_insert((now, me));
        if let Some(h) = self.held.get_mut(f) {
            h.used.get_or_insert(now);
        }
        if me != main {
            return false;
        }
        if now - began < if waits { NOTED } else { CARS } && self.noted.len() < MOST && !self.known.contains(f) && worth(&f.1) {
            self.known.insert(f.clone());
            self.noted.push(f.clone());
        }
        true
    }

    /// The next to ask for.
    fn turn(&mut self) -> Option<File> {
        while self.next < self.list.len() {
            let f = &self.list[self.next];
            self.next += 1;
            // (what the game has had already is no use)
            if !self.known.contains(f) && !self.held.contains_key(f) {
                return Some(f.clone());
            }
        }
        None
    }

    fn old(&mut self, now: Instant) -> Vec<Held> {
        let late = self.began.is_some_and(|b| now - b.0 > AT_MOST);
        let keys: Vec<File> = self.held.iter().filter(|(_, h)| late || h.used.is_some_and(|u| now - u > AFTER)).map(|(k, _)| k.clone()).collect();
        keys.iter().filter_map(|k| self.held.remove(k)).collect()
    }

    /// When no more came since the last look, or more are coming for long. And
    /// once after ALL_SEEN, new ones or not: a start is over long before that,
    /// and the files of cars that were taken away stayed on the list for good
    /// (each start asked for them, and the game wrote an error for each).
    fn list_to_write(&mut self, now: Instant) -> Option<String> {
        let (n, began) = (self.noted.len(), self.began?.0);
        let still = std::mem::replace(&mut self.before, n) == n;
        let early = now - began < ALL_SEEN;
        let last = !early && !std::mem::replace(&mut self.seen, !early);
        if !last && (self.saved == n || !(still || now - *self.when.get_or_insert(began) > OFTEN)) {
            return None;
        }
        (self.saved, self.when) = (n, Some(now));
        let all: Vec<&File> = self.noted.iter().chain(self.list.iter().filter(|f| early && !self.known.contains(*f))).take(MOST).collect();
        (!all.iter().copied().eq(self.list.iter())).then(|| all.iter().filter_map(|(k, p)| Some(format!("{k} {}\n", String::from_utf16(p).ok()?))).collect())
    }
}

/// What asks the game for a file: kind and path; its answer: the state, and
/// where in it the deleter is.
pub type Ask<'a> = &'a mut dyn FnMut(&File) -> Option<(usize, usize)>;

fn with<T>(kinds: usize, f: impl FnOnce(&mut Ahead) -> T) -> Option<T> {
    let mut a = ALL.lock().ok()?;
    let a = a.get_or_insert_with(|| {
        let text = file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        Ahead::new(read(&text, kinds))
    });
    Some(f(a))
}

/// Before the game gets its file: asks for more, as long as there is `room` in
/// the queue. (Nothing is locked while the game's own code runs.)
pub fn before(kinds: usize, kind: u8, path: &[u16], waits: bool, room: &dyn Fn() -> bool, ask: Ask) {
    let (f, now) = ((kind, path.into()), Instant::now());
    if with(kinds, |a| a.asked(&f, waits, now)) != Some(true) {
        return;
    }
    while room() {
        let Some(Some(n)) = with(kinds, |a| a.turn()) else { return };
        if let Some((state, deleter)) = ask(&n) {
            with(kinds, |a| a.held.insert(n, Held { state, deleter, used: None }));
        }
    }
}

/// Is this the thread that all wait for?
pub fn is_main() -> bool {
    ALL.lock().is_ok_and(|a| a.as_ref().is_some_and(|a| a.began.is_some_and(|b| b.1 == std::thread::current().id())))
}

/// Now and then: lets go of what was used, and writes the list for the next
/// start.
pub fn tidy() {
    let now = Instant::now();
    let Ok(mut all) = ALL.lock() else { return };
    let Some(a) = all.as_mut() else { return };
    let old = a.old(now);
    let text = a.list_to_write(now);
    drop(all);
    for h in &old {
        unsafe { let_go(h) };
    }
    if let (Some(t), Some(f)) = (text, file()) {
        let new = f.with_extension("files_new");
        let _ = f.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(&new, t).and_then(|_| std::fs::rename(&new, &f));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(k: u8, p: &str) -> File {
        (k, p.encode_utf16().collect())
    }

    #[test]
    fn the_list() {
        let l = read("3 content\\cars\\a b\\x.p\n\n9 gone\n0 y\nnonsense\n2 \n", 5);
        assert_eq!(l, [f(3, "content\\cars\\a b\\x.p"), f(0, "y")]);
        let w = |p: &str| worth(&f(0, p).1);
        assert!(w("content\\cars\\a") && w("content\\tracks\\common_assets\\curves\\a") && !w("content\\tracks\\imola\\a") && !w("Content/Tracks/imola/a"));
    }

    #[test]
    fn asked_for_and_let_go_and_noted() {
        let list: Vec<File> = (0..100).map(|i| f(1, &i.to_string())).collect();
        let mut a = Ahead::new(list.clone());
        let now = Instant::now();
        assert!(a.asked(&list[0], true, now) && a.asked(&list[7], true, now));
        let mut got = Vec::new();
        while let Some(x) = a.turn() {
            a.held.insert(x.clone(), Held { state: 0, deleter: 0, used: None });
            got.push(x);
        }
        // (all but those that the game had asked for by then)
        assert_eq!(got, list.iter().enumerate().filter(|(i, _)| ![0, 7].contains(i)).map(|x| x.1.clone()).collect::<Vec<_>>());
        assert!(a.asked(&f(1, "new"), true, now) && a.asked(&list[5], true, now) && a.asked(&list[5], true, now));
        // let go some seconds after its use, and all in the end
        assert!(a.old(now).is_empty());
        assert_eq!(a.old(now + AFTER * 2).len(), 1);
        assert_eq!(a.old(now + AT_MOST * 2).len(), 97);
        // another thread's files are not the ones waited for
        std::thread::scope(|s| s.spawn(|| assert!(!a.asked(&f(1, "x"), true, now))).join().unwrap());
        // not waited for: only at the very start
        assert!(a.asked(&f(1, "y"), false, now) && a.asked(&f(1, "z"), false, now + CARS));
        assert_eq!(a.noted, [f(1, "0"), f(1, "7"), f(1, "new"), f(1, "5"), f(1, "y")]);
        // written when it is still, or after some time; early, with the old ones
        assert_eq!(a.list_to_write(now), None);
        let t = a.list_to_write(now).unwrap();
        assert_eq!((t.lines().count(), t.starts_with("1 0\n1 7\n1 new\n1 5\n1 y\n1 1\n1 2\n")), (102, true));
        assert_eq!(a.list_to_write(now), None);
        assert!(a.asked(&f(1, "late"), true, now));
        assert!(a.list_to_write(now + OFTEN * 2).is_some());
        // a whole start: only what it asked for. The same again: nothing to do
        assert!(a.asked(&f(1, "end"), true, now));
        let t = a.list_to_write(now + ALL_SEEN).unwrap();
        assert_eq!(t, "1 0\n1 7\n1 new\n1 5\n1 y\n1 late\n1 end\n");
        let mut b = Ahead::new(read(&t, 9));
        for x in b.list.clone() {
            b.asked(&x, true, now);
        }
        assert_eq!((b.list_to_write(now), b.list_to_write(now)), (None, None));
    }

    #[test]
    fn what_is_gone_leaves_the_list() {
        let mut a = Ahead::new((0..3).map(|i| f(1, &i.to_string())).collect());
        let now = Instant::now();
        assert!(a.asked(&f(1, "0"), true, now) && a.asked(&f(1, "1"), true, now));
        // early, 2 may still be asked for
        assert_eq!((a.list_to_write(now), a.list_to_write(now), a.list_to_write(now + OFTEN * 2)), (None, None, None));
        // nothing new came, and 2 never: off the list, written once
        assert_eq!(a.list_to_write(now + ALL_SEEN).as_deref(), Some("1 0\n1 1\n"));
        assert_eq!(a.list_to_write(now + ALL_SEEN * 2), None);
    }

    #[test]
    fn let_go_as_the_game_does() {
        static GONE: AtomicU32 = AtomicU32::new(0);
        unsafe extern "system-unwind" fn delete(_: *mut u8, x: u32) {
            GONE.fetch_add(x, SeqCst);
        }
        unsafe extern "system-unwind" fn own(_: *mut V, s: *mut u8) {
            GONE.fetch_add(if s.is_null() { 1000 } else { 10 }, SeqCst);
        }
        let (t1, t2) = ([delete as *const () as usize], [own as *const () as usize]);
        let deleter = t2.as_ptr() as usize;
        let mut state = [t1.as_ptr() as usize, 2, 0];
        let h = Held { state: state.as_mut_ptr() as usize, deleter: 16, used: None };
        unsafe {
            let_go(&h);
            assert_eq!(GONE.load(SeqCst), 0);
            let_go(&h);
            assert_eq!(GONE.load(SeqCst), 1);
            let mut state = std::hint::black_box([state[0], 1, &raw const deleter as usize]);
            let_go(&Held { state: state.as_mut_ptr() as usize, ..h });
        }
        assert_eq!(GONE.load(SeqCst), 11);
    }
}
