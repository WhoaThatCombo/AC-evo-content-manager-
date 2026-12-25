//! Files somebody waits for come first.
//!
//! The game has a function "load this and wait" for each kind of file. It
//! puts the file at the end of the queue of the loading threads, behind the
//! hundreds of large ones of a track, and the main thread stands still until
//! it is its turn: 2.4 seconds alone for the curves of the picture settings.
//! Here such a file goes to the front of the queue (and see ahead.rs). That is all: the same
//! threads load it the same way.

use crate::jobs::{self, Ring};
use crate::ahead;
use crate::code::{self, shape, Shape};
use std::sync::OnceLock;

/// The start of each "load this and wait"; 1a: the call that queues it.
const WAIT: &str = "48 89 5c 24 08 48 89 74 24 10 57 48 83 ec 50 48 8b f2 33 ff 48 8d 54 24 38 e8 ?? ?? ?? ?? 90 48 8b 18 48 89 38 48 89 5c 24 28 c6 44 24 30 01 48 85 db 0f 84";
const CALL: usize = 0x19;
/// The queue's code, for what is where in it: a ring of pointers (120, end
/// 128), the next to take (138), where to put (13c), how many (140), and a
/// lock (24: 1 taken).
const PUT: &str = "48 8b 83 20 01 00 00 48 63 8b 3c 01 00 00 48 89 3c c8 48 8b 8b 28 01 00 00 48 2b 8b 20 01 00 00 8b 83 3c 01 00 00 ff 83 40 01 00 00 ff c0 48 c1 f9 03 48 98 48 f7 f1 48 8b cb 89 93 3c 01 00 00";
const TAKE: &str = "48 8b 8b 20 01 00 00 33 d2 48 63 83 38 01 00 00 ff ce 4c 8b 83 28 01 00 00 4c 2b c1 49 c1 f8 03 48 8b 3c c1 8b 83 38 01 00 00 ff c0 48 98 49 f7 f0 41 8d 41 ff 89 93 38 01 00 00 89 83 40 01 00 00";
const LOCK: &str = "40 53 48 83 ec 20 48 83 c1 24 c7 44 24 30 01 00 00 00 ?? ?? ?? ?? ?? 48 8d 4c 24 30 48 8b d8 e8 ?? ?? ?? ?? 87 03 85 c0 74 14";
const UNLOCK: &str = "48 89 5c 24 10 57 48 83 ec 20 48 8b f9 c7 44 24 30 00 00 00 00 48 8d 4c 24 30 e8 ?? ?? ?? ?? 48 8d 4f 24 8b d8 e8 ?? ?? ?? ?? 87 18";
/// Where the loader keeps its queue: lea rcx, [rsi+10]; call
const LOAD: &str = "48 81 c2 70 01 00 00 4c 8d 85 ?? ?? ?? ?? 48 8d 4e 10 e8";

pub fn shapes() -> [Shape; 6] {
    [WAIT, PUT, TAKE, LOCK, UNLOCK, LOAD].map(shape)
}

/// The calls to change, if all is as known here.
pub fn places(found: &[Vec<usize>]) -> Option<Vec<usize>> {
    let [wait, put, take, lock, unlock, load] = found else { return None };
    let once = [put, take, lock, unlock].iter().all(|v| v.len() == 1);
    (once && (8..=400).contains(&wait.len()) && load.len() >= wait.len()).then(|| wait.iter().map(|w| w + CALL).collect())
}

type Queue = unsafe extern "system-unwind" fn(*mut u8, *mut u8, *const Text, u8) -> *mut u8;

/// Where each step went before, and where in a state its deleter is.
static KINDS: OnceLock<Vec<(Queue, usize)>> = OnceLock::new();

/// A std::wstring of the game's: pointer or 8 letters, length, room.
#[repr(C)]
pub struct Text(*const u16, usize, usize, usize);

impl Text {
    /// Good as long as `p` is.
    pub fn of(p: &[u16]) -> Text {
        let mut t = Text(p.as_ptr(), 0, p.len(), p.len().max(7));
        if p.len() < 8 {
            let mut w = [0u16; 8];
            w[..p.len()].copy_from_slice(p);
            (t.0, t.1) = unsafe { std::mem::transmute::<[u16; 8], (*const u16, usize)>(w) };
        }
        t
    }
    pub unsafe fn get(&self) -> &[u16] {
        std::slice::from_raw_parts(if self.3 > 7 { self.0 } else { self as *const Text as *const u16 }, self.2)
    }
}

/// Asked for ahead while there are fewer in the queue. (4000 have been seen in
/// it. It has an end, but where is not known.)
const ROOM: i32 = 1000;

/// Added to a step's number: the game only asks, and waits later or not.
const ASKS: usize = 1 << 8;

/// In the place of what queues a file: the call in "load and wait", and all
/// other calls of it.
unsafe extern "system-unwind" fn queued(loader: *mut u8, out: *mut u8, path: *const Text, again: u8, kind: usize) -> *mut u8 {
    let (waits, kind) = (kind < ASKS, kind % ASKS);
    let kinds = KINDS.get().unwrap();
    let q = loader.add(0x10) as *mut Ring;
    if again == 0 {
        let room = || jobs::waiting(q) < ROOM;
        ahead::before(kinds.len(), kind as u8, (*path).get(), waits, &room, &mut |f| {
            let (real, deleter) = kinds[f.0 as usize];
            // {state, true}: ours from here on
            let mut out = [0usize; 4];
            // (a text of the game's ends with a zero)
            let path: Vec<u16> = f.1.iter().copied().chain([0]).collect();
            real(loader, out.as_mut_ptr() as *mut u8, &Text::of(&path[..f.1.len()]), 0);
            (out[0] != 0).then_some((out[0], deleter))
        });
    }
    let put = || std::ptr::read_volatile(&raw const (*q).put);
    let before = put();
    #[cfg(feature = "trace")]
    let waiting = jobs::waiting(q);
    let r = kinds[kind].0(loader, out, path, again);
    #[cfg(feature = "trace")]
    trace((*path).get(), waiting, put() != before);
    // (not queued: it is loaded already)
    if waits && put() != before {
        jobs::last_first(q);
    }
    r
}

#[cfg(feature = "trace")]
unsafe fn trace(path: &[u16], waiting: i32, queued: bool) {
    note(&format!("{waiting} {queued} {}", String::from_utf16_lossy(path)));
}

#[cfg(feature = "trace")]
pub fn note(what: &str) {
    use std::io::Write;
    static START: std::sync::OnceLock<(std::time::Instant, std::sync::Mutex<std::io::BufWriter<std::fs::File>>)> = std::sync::OnceLock::new();
    let (t, f) = START.get_or_init(|| {
        let at = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("ACECM/pipelines/trace.txt");
        (std::time::Instant::now(), std::sync::Mutex::new(std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(at).unwrap())))
    });
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() % 86_400_000;
    let (mut f, t) = (f.lock().unwrap(), t.elapsed().as_secs_f64() * 1000.0);
    let _ = writeln!(f, "{t:.1} {now} {:?} {what}", std::thread::current().id());
    if t > 2500.0 {
        let _ = f.flush();
    }
}

/// After the wait the state is let go: when it was the last to hold it, what is
/// at +d8 (another place for each kind) deletes it, or else it itself.
const DELETER: &str = "48 8b 8b ?? ?? 00 00 48 85 c9 74 0a 48 8b 01 48 8b d3 ff 10 eb 0e 48 8b 03 ba 01 00 00 00 48 8b cb ff 10";
const DELETER_AT: usize = 0x7d;

/// Each call gets a step of its own, that adds which one it is.
const STEP: usize = 48;

/// # Safety
/// `at` are the calls of `places` in the code of this program.
pub unsafe fn into(base: *mut u8, at: &[*mut u8]) -> Option<()> {
    let n = at.len() * 2 * STEP + 16;
    let room = code::room(base, n)?;
    // how to unwind: the prologue is 4 bytes, sub rsp, 38
    let info = [1u8, 4, 1, 0, 4, 0x62, 0, 0];
    std::ptr::copy_nonoverlapping(info.as_ptr(), room, 8);
    let (mut table, mut calls, mut kinds) = (Vec::new(), Vec::new(), Vec::new());
    let known = shape(DELETER);
    if at.len() > 250 {
        return None;
    }
    let goes = |j: *mut u8| (j.add(1) as *const i32).read_unaligned() as i64 + j as i64 + 5;
    for (i, call) in at.iter().enumerate() {
        // the call goes to a jump, as all calls of that function do
        let jump = goes(*call) as *mut u8;
        if *jump != 0xe9 {
            return None;
        }
        let to = goes(jump);
        let after = std::slice::from_raw_parts(call.add(DELETER_AT - CALL), known.len());
        if !known.fits(after, 0) {
            return None;
        }
        kinds.push((std::mem::transmute::<usize, Queue>(to as usize), u32::from_le_bytes([after[3], after[4], after[5], after[6]]) as usize));
        // sub rsp, 38; mov rax, <which>; mov [rsp+20], rax;
        // mov rax, queued; call rax; add rsp, 38; ret
        for (from, which) in [(*call, i), (jump, i + ASKS)] {
            let o = 16 + calls.len() * STEP;
            let mut b = vec![0x48u8, 0x83, 0xec, 0x38, 0x48, 0xb8];
            b.extend((which as u64).to_le_bytes());
            b.extend([0x48, 0x89, 0x44, 0x24, 0x20, 0x48, 0xb8]);
            b.extend((queued as *const () as u64).to_le_bytes());
            b.extend([0xff, 0xd0, 0x48, 0x83, 0xc4, 0x38, 0xc3]);
            std::ptr::copy_nonoverlapping(b.as_ptr(), room.add(o), b.len());
            table.push([o as u32, (o + b.len()) as u32, 0]);
            calls.push((from, code::far(room.add(o), from.add(5))?));
        }
    }
    KINDS.set(kinds).ok()?;
    code::seal(room, n);
    code::unwinds(table, room);
    for (call, to) in calls {
        code::write(call.add(1), &to);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "system-unwind" fn puts(loader: *mut u8, out: *mut u8, path: *const Text, again: u8) -> *mut u8 {
        let q = &mut *(loader.add(0x10) as *mut Ring);
        if again == 7 {
            panic!("as the game may throw");
        }
        if again == 2 {
            jobs::tests::more(q, (*path).get()[0] as usize);
        }
        out
    }

    /// The steps as they are in the game, called for real.
    #[test]
    fn through_a_step() {
        unsafe {
            let base = code::GetModuleHandleW(std::ptr::null());
            // as in the game: a caller; a jump, to which its call goes; and
            // what that goes to (here: mov rax, puts; jmp rax)
            let near = code::room(base, 4096).unwrap();
            let mut b = vec![0xe9u8, 0x3b, 1, 0, 0];
            b.resize(16, 0xcc);
            // sub rsp, 28; call; add rsp, 28; ret
            b.extend([0x48, 0x83, 0xec, 0x28, 0xe8]);
            b.extend((-(16i32 + 9)).to_le_bytes());
            b.extend([0x48, 0x83, 0xc4, 0x28, 0xc3]);
            // and what the game has some way after the call
            b.resize(20 + DELETER_AT - CALL, 0xcc);
            b.extend(DELETER.split(' ').map(|w| u8::from_str_radix(w, 16).unwrap_or(1)));
            b.resize(b.len().next_multiple_of(4), 0xcc);
            b.resize(0x140, 0xcc);
            b.extend([0x48, 0xb8]);
            b.extend((puts as *const () as u64).to_le_bytes());
            b.extend([0xff, 0xe0, 0xcc, 0xcc]);
            // unwind info of it: sub rsp, 28
            let u = b.len();
            b.extend([1, 4, 1, 0, 4, 0x42, 0, 0]);
            std::ptr::copy_nonoverlapping(b.as_ptr(), near, b.len());
            code::seal(near, 4096);
            code::unwinds(vec![[16, 30, u as u32]], near);
            into(base, &[near.add(20)]).unwrap();
            let call: Queue = std::mem::transmute(near.add(16));
            #[repr(C)]
            struct Loader(u64, u64, Ring);
            // (the loader is what lies 16 bytes before its queue)
            let l = Box::into_raw(Box::new(Loader(0, 0, std::ptr::read(jobs::tests::some(3)))));
            let (p, q) = (l as *mut u8, &raw mut (*l).2);
            let mut out = 0u8;
            let path = |p: &[u16]| Text::of(p);
            assert_eq!(call(p, &mut out, &path(&[99, 5]), 2), &raw mut out);
            assert_eq!(KINDS.get().unwrap()[0].1, 0x101);
            assert_eq!(jobs::waiting(q), 4);
            // asked for by another way, with no waiting: last, as ever
            let ask: Queue = std::mem::transmute(near);
            ask(p, &mut out, &path(&[97]), 2);
            assert_eq!(jobs::waiting(q), 5);
            // there already: nothing moves
            assert_eq!(call(p, &mut out, &path(&[98; 20]), 1), &raw mut out);
            assert_eq!([(); 6].map(|_| jobs::tests::next(q)), [Some(99), Some(0), Some(1), Some(2), Some(97), None]);
            // thrown through all of it, and caught here
            assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| call(p, &raw mut out, &path(&[1]), 7))).is_err());
        }
    }
}
