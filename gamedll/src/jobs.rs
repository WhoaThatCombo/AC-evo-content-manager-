//! Which job is next.
//!
//! The game's queue is a ring that all threads take from and put back to, under
//! one lock. A job that has to wait goes to the end again: until a number is 0,
//! or simply to look again whether another job is done with the same file.
//! While a track loads, 4000 of them go round and round, and 18 of 24 cores do
//! nothing but wait for the lock. And a job that has something to do waits
//! until all these had their turn.
//!
//! Here, as soon as many are in the ring, they are kept apart:
//!   - what can go on, or is new: first come, first served, before all else
//!   - what waits for a number: the number is looked at, by one thread at a
//!     time and without the lock; the job is not woken for it
//!   - what only looks again: not before 0.1 ms have gone by
//!
//! And nearly all that "only look again" wait for one number too: the lock of a
//! file that another job is loading, or the "ready" of one being read. The code
//! that gives up its turn is known by its shape, and where that number is with
//! it (`gives_up`): it is made to wait for it, as the game's own jobs can.
//!
//! With few in the ring (the render and physics queues, and all of them while
//! driving) it is done exactly as the game does it.

use crate::code::{self, shape, Shape};
use std::cell::UnsafeCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};

/// From "lock, look for a job, unlock" to "is there one".
const TAKE: &str = "45 33 e4 48 8b d9 41 8b fc e8 ?? ?? ?? ?? 8b b3 40 01 00 00 85 f6 0f 84 e6 00 00 00 44 8b ce 66 90 48 8b 8b 20 01 00 00 33 d2 48 63 83 38 01 00 00 ff ce 4c 8b 83 28 01 00 00 4c 2b c1 49 c1 f8 03 48 8b 3c c1 8b 83 38 01 00 00 ff c0 48 98 49 f7 f0 41 8d 41 ff 89 93 38 01 00 00 89 83 40 01 00 00 48 8b 4f 50 48 85 c9 74 6d e8 ?? ?? ?? ?? 8b 08 90 85 c9 0f 84 87 00 00 00 48 8b 83 20 01 00 00 33 d2 48 63 8b 3c 01 00 00 48 89 3c c8 48 8b 8b 28 01 00 00 48 2b 8b 20 01 00 00 8b 83 3c 01 00 00 ff 83 40 01 00 00 ff c0 44 8b 8b 40 01 00 00 48 c1 f9 03 48 98 48 f7 f1 89 93 3c 01 00 00 85 f6 0f 85 58 ff ff ff 48 8b cb e8 ?? ?? ?? ?? 32 c0 e9 10 04 00 00 4c 39 67 58 75 24 48 8b 83 10 01 00 00 48 39 83 08 01 00 00 0f 84 19 04 00 00 48 8b 48 f8 48 89 4f 58 48 83 83 10 01 00 00 f8 48 8b cb e8 ?? ?? ?? ?? 48 85 ff 75 07 32 c0 e9 d2 03 00 00";
/// The call of the lock in it (the queue is in rcx), and "is there one" (in rdi)
const FROM: usize = 9;
const TO: usize = 266;

/// "Again later": switch(queue.fiber, -1)
const AGAIN_LATER: &str = "48 8b 49 08 48 c7 c2 ff ff ff ff e9 ?? ?? ?? ?? cc";

pub fn shapes() -> [Shape; 2] {
    [TAKE, AGAIN_LATER].map(shape)
}

/// The place in the first, and the second.
pub fn places(found: &[Vec<usize>]) -> Option<(usize, usize)> {
    let [take, later] = found else { return None };
    (take.len() == 1 && later.len() == 1).then(|| (take[0] + FROM, later[0]))
}

#[repr(C)]
pub struct Job {
    _queue: usize,
    _call: [usize; 8],
    _group: usize,
    /// waits until this is 0; or, with SET added to the address, is not
    until: usize,
    /// its fiber: it has begun
    fiber: usize,
}

#[repr(C)]
pub struct Ring {
    _a: [u8; 0x24],
    pub lock: AtomicU32,
    _b: [u8; 0x108 - 0x28],
    fibers: *mut usize,
    fibers_end: *mut usize,
    _c: [u8; 8],
    begin: *mut *mut Job,
    end: *mut *mut Job,
    _d: [u8; 8],
    take: i32,
    pub put: i32,
    count: i32,
}

const _: () = {
    use std::mem::offset_of as at;
    assert!(at!(Ring, fibers) == 0x108 && at!(Ring, begin) == 0x120 && at!(Ring, take) == 0x138 && at!(Ring, put) == 0x13c && at!(Ring, count) == 0x140);
    assert!(at!(Job, until) == 0x50 && at!(Job, fiber) == 0x58);
};

/// From so many on, they are kept apart.
const MANY: i32 = 64;
/// A job that looks again does so after this many microseconds; the more of
/// them there are, the later (that much more for each 32).
const AGAIN: u64 = 100;
/// The numbers are looked at once in so many microseconds at least, before
/// anybody looks again. ⚠ Else 200 jobs that look again keep every thread busy
/// for good, and 1500 whose number is there are not seen (Spa, 2.2.0).
const LOOK: u64 = 200;

/// Those of one queue that are not in its ring.
#[derive(Default)]
struct Apart {
    /// has begun, and can go on; or is new, and needs a fiber. Each after the
    /// turn it is: the lower one first
    go_on: VecDeque<(i64, *mut Job)>,
    new: VecDeque<(i64, *mut Job)>,
    turn: i64,
    /// new ones that wait for a number (the rest of them: `numbers`)
    waiting: Vec<*mut Job>,
    look_again: VecDeque<(u64, *mut Job)>,
}
impl Apart {
    fn ready(&mut self, j: *mut Job) {
        self.turn += 1;
        let to = if unsafe { (*j).fiber != 0 } { &mut self.go_on } else { &mut self.new };
        to.push_back((self.turn, j));
    }
    /// Before all others.
    fn ready_first(&mut self, j: *mut Job) {
        let to = if unsafe { (*j).fiber != 0 } { &mut self.go_on } else { &mut self.new };
        to.push_front((-1, j));
    }
    /// The next one. ⚠ While there is no fiber left for a new one, those that
    /// have begun go on all the same: only they give fibers back. (In one row
    /// with the new ones they stood behind them, and Spa never got loaded.)
    unsafe fn next(&mut self, r: &mut Ring) -> Option<*mut Job> {
        let first = self.new.front().copied().filter(|n| self.go_on.front().is_none_or(|g| n.0 < g.0));
        if let Some((_, j)) = first {
            if r.fiber(j) {
                self.new.pop_front();
                return Some(j);
            }
        }
        self.go_on.pop_front().map(|g| g.1)
    }
}
struct Place {
    queue: AtomicUsize,
    /// belongs to who has the queue's lock
    apart: UnsafeCell<Option<Apart>>,
    /// how many are apart, in all
    count: AtomicI32,
    /// belongs to who has set `looking`
    looking: AtomicBool,
    /// when they were looked at last
    looked: AtomicU64,
    numbers: UnsafeCell<Vec<*mut Job>>,
}
// (each cell says whose it is)
unsafe impl Sync for Place {}
static PLACES: [Place; 8] = [const { Place { queue: AtomicUsize::new(0), apart: UnsafeCell::new(None), count: AtomicI32::new(0), looking: AtomicBool::new(false), looked: AtomicU64::new(0), numbers: UnsafeCell::new(Vec::new()) } }; 8];

fn place(q: *mut Ring) -> Option<&'static Place> {
    PLACES.iter().find(|p| {
        let have = p.queue.load(Relaxed);
        have == q as usize || have == 0 && p.queue.compare_exchange(0, q as usize, Relaxed, Relaxed).map_or_else(|x| x == q as usize, |_| true)
    })
}

/// How many wait there, in the ring and apart.
///
/// # Safety
/// `q` is a queue of the game's.
pub unsafe fn waiting(q: *mut Ring) -> i32 {
    std::ptr::read_volatile(&raw const (*q).count) + place(q).map_or(0, |p| p.count.load(Relaxed))
}

fn micros() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64
}

pub fn lock(l: &AtomicU32) {
    let mut n = 8;
    while l.swap(1, Acquire) != 0 {
        while l.load(Relaxed) != 0 {
            (0..n).for_each(|_| std::hint::spin_loop());
            n = (n * 2).min(32);
        }
    }
}

impl Ring {
    fn size(&self) -> i32 {
        ((self.end as usize - self.begin as usize) / 8) as i32
    }
    unsafe fn pop(&mut self) -> *mut Job {
        let j = *self.begin.add(self.take as usize);
        self.take = (self.take + 1) % self.size();
        self.count -= 1;
        j
    }
    unsafe fn push(&mut self, j: *mut Job) {
        *self.begin.add(self.put as usize) = j;
        self.put = (self.put + 1) % self.size();
        self.count += 1;
    }
    /// A job that begins gets a fiber. False: there is none left.
    unsafe fn fiber(&mut self, j: *mut Job) -> bool {
        if (*j).fiber == 0 {
            if self.fibers == self.fibers_end {
                return false;
            }
            self.fibers_end = self.fibers_end.sub(1);
            (*j).fiber = *self.fibers_end;
        }
        true
    }
}

const SET: usize = 1;

unsafe fn must_wait(j: *mut Job) -> bool {
    let u = (*j).until;
    u != 0 && ((*((u & !SET) as *const AtomicI32)).load(Acquire) != 0) == (u & SET == 0)
}

/// What the code that gives up its turn waits for.
#[derive(Clone, Copy, PartialEq, Debug)]
enum What {
    Unknown,
    /// a lock: its address was used last (rax). 1 there is no address yet
    Lock,
    /// a future's state, "ready" so far in it: in rbx; at rsp + that; where rbx
    /// points to
    Rbx(u32),
    Stack(u32, u32),
    AtRbx(u32),
}

/// By the code around the return address `at` in `text`.
fn what(text: &[u8], at: usize) -> What {
    let Some(next) = text.get(at..at + 40) else { return What::Unknown };
    // while lock.swap(1) != 0 { again later }: from here the address of the lock
    // (8 bytes of code), a call that only returns it; mov ecx, ebx; xchg [rax],
    // ecx; test ecx, ecx; jne to 8 before here
    if next[4..9] == [0x48, 0x83, 0xc1, 0x10, 0xe8] && next[13..19] == [0x8b, 0xcb, 0x87, 0x08, 0x85, 0xc9] && next[19] == 0x75 && next[20] as i8 == -29 {
        let mut f = at + 13;
        for _ in 0..2 {
            f = (f as i64 + i32::from_le_bytes(text[f - 4..f].try_into().unwrap()) as i64) as usize;
            match text.get(f..f + 5) {
                Some([0x48, 0x8b, 0xc1, 0xc3, _]) => return What::Lock,
                Some([0xe9, ..]) => f += 5,
                _ => break,
            }
        }
        return What::Unknown;
    }
    // while state.wait_for(0) != ready { again later }: jmp back
    let start = (at + 2).wrapping_add_signed(next[1] as i8 as isize);
    let Some(c) = text.get(start..at).filter(|c| next[0] == 0xeb && next[1] >= 0x80 && c.len() > 40) else { return What::Unknown };
    let (n, from): (usize, fn(u32, u32) -> What) = match c {
        [0x48, 0x85, 0xdb, ..] => (3, |_, r| What::Rbx(r)),
        [0x48, 0x8b, 0x4c, 0x24, _, 0x48, 0x85, 0xc9, ..] => (8, What::Stack),
        [0x48, 0x8b, 0x0b, 0x48, 0x85, 0xc9, ..] => (6, |_, r| What::AtRbx(r)),
        _ => return What::Unknown,
    };
    // je (no state); then: cmp byte [state + taken], 0; "ready" is the int
    // after that. And at last: call wait_for; test eax, eax; je; mov rcx, ..;
    // call "again later"
    let taken = c[n..n + 24].windows(7).find(|w| w[0] == 0x80 && matches!(w[1], 0xbb | 0xb9) && w[4..] == [0, 0, 0] && w[2] % 8 == 0 && w[3] == 0);
    let asks = c[c.len() - 20..c.len() - 5].windows(8).any(|w| w[0] == 0xe8 && w[5..] == [0x85, 0xc0, 0x74]);
    match taken {
        Some(w) if asks && matches!(c[n], 0x0f | 0x74) => from(c[4] as u32, w[2] as u32 + 4),
        _ => What::Unknown,
    }
}

type Switch = unsafe extern "system" fn(usize, usize);
static SWITCH: AtomicUsize = AtomicUsize::new(0);
static TEXT: (AtomicUsize, AtomicUsize) = (AtomicUsize::new(0), AtomicUsize::new(0));

/// In the place of "again later". `sp`: where its return address is; `rax` and
/// `rbx` as they were.
unsafe extern "system" fn gives_up(queue: *const usize, sp: *const usize, rax: usize, rbx: usize) {
    use std::collections::HashMap;
    static KNOWN: std::sync::RwLock<Option<HashMap<usize, What>>> = std::sync::RwLock::new(None);
    let at = *sp;
    let known = KNOWN.read().ok().and_then(|k| k.as_ref()?.get(&at).copied());
    let w = known.unwrap_or_else(|| {
        let (text, n) = (TEXT.0.load(Relaxed), TEXT.1.load(Relaxed));
        let w = what(std::slice::from_raw_parts(text as *const u8, n), at.wrapping_sub(text));
        if let Ok(mut k) = KNOWN.write() {
            k.get_or_insert_with(HashMap::new).insert(at, w);
        }
        w
    });
    #[cfg(feature = "trace")]
    let w = {
        // (to find out which of them is at fault: 1 lock, 2 rbx, 4 stack, 8 at rbx)
        static ON: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        let on = *ON.get_or_init(|| std::env::var("ACECM_WAITS").ok().and_then(|v| v.parse().ok()).unwrap_or(15));
        let bit = match w { What::Unknown => 0, What::Lock => 1, What::Rbx(_) => 2, What::Stack(..) => 4, What::AtRbx(_) => 8 };
        if on & bit != 0 { w } else { What::Unknown }
    };
    let state = |s: usize, ready: u32| if s != 0 { (s + ready as usize) | SET } else { usize::MAX };
    let until = match w {
        What::Lock if rax > 0xffff && rax % 4 == 0 => rax,
        What::Lock | What::Unknown => usize::MAX,
        What::Rbx(r) => state(rbx, r),
        What::AtRbx(r) => state(*(rbx as *const usize), r),
        // (the stack before the call)
        What::Stack(o, r) => state(*((sp as usize + 8 + o as usize) as *const usize), r),
    };
    let switch: Switch = std::mem::transmute(SWITCH.load(Relaxed));
    switch(*queue.add(1), until);
}

/// As the game does it. (No fiber left: it throws then; here the job waits.)
unsafe fn plain(r: &mut Ring) -> *mut Job {
    for _ in 0..r.count {
        let j = r.pop();
        if !must_wait(j) && r.fiber(j) {
            // (what it waited for may be gone when it comes back)
            (*j).until = 0;
            return j;
        }
        r.push(j);
    }
    std::ptr::null_mut()
}

/// `take` is in the game: what is apart is taken from there.
static TAKEN: AtomicBool = AtomicBool::new(false);

/// The last one put in goes before all others. (The caller has put it in.)
///
/// # Safety
/// `q` is a queue of the game's.
pub unsafe fn last_first(q: *mut Ring) {
    let Some(p) = place(q).filter(|_| TAKEN.load(Relaxed)) else { return };
    let r = &mut *q;
    lock(&r.lock);
    if r.count > 0 {
        r.put = (r.put + r.size() - 1) % r.size();
        r.count -= 1;
        (*p.apart.get()).get_or_insert_default().ready_first(*r.begin.add(r.put as usize));
        p.count.fetch_add(1, Relaxed);
    }
    r.lock.store(0, Release);
}

/// The next job, with a fiber; or null.
unsafe extern "system" fn take(q: *mut Ring) -> *mut Job {
    let r = &mut *q;
    let (began, mut watch) = (micros(), None);
    loop {
        lock(&r.lock);
        let p = match place(q) {
            Some(p) if r.count >= MANY || p.count.load(Relaxed) > 0 => p,
            _ => {
                let j = plain(r);
                r.lock.store(0, Release);
                return j;
            }
        };
        let a = (*p.apart.get()).get_or_insert_default();
        let now = micros();
        p.count.fetch_add(r.count, Relaxed);
        while r.count > 0 {
            let j = r.pop();
            if must_wait(j) {
                a.waiting.push(j);
            } else if (*j).fiber != 0 && (*j).until == 0 {
                a.look_again.push_back((now + AGAIN * (1 + a.look_again.len() as u64 / 32), j));
            } else {
                // (and when it comes back, it is to look again)
                (*j).until = 0;
                a.ready(j);
            }
        }
        let mut got = a.next(r).unwrap_or(std::ptr::null_mut());
        if got.is_null() && a.look_again.front().is_some_and(|f| f.0 <= now) {
            let lately = now < p.looked.load(Relaxed) + LOOK;
            if !lately && watch.is_none() && !p.looking.swap(true, Acquire) {
                watch = Some(Watch(p));
            }
            if lately || watch.is_none() {
                got = a.look_again.pop_front().unwrap().1;
            }
        }
        // one thread keeps watch for a while, the others have nothing to do
        if !got.is_null() || watch.is_none() && p.looking.swap(true, Acquire) || p.count.load(Relaxed) == 0 {
            p.count.fetch_sub(!got.is_null() as i32, Relaxed);
            r.lock.store(0, Release);
            return got;
        }
        let watch = watch.get_or_insert_with(|| Watch(p));
        let numbers = &mut *p.numbers.get();
        numbers.append(&mut a.waiting);
        r.lock.store(0, Release);
        let mut done = Vec::new();
        numbers.retain(|j| {
            let w = must_wait(*j);
            if !w {
                done.push(*j);
            }
            w
        });
        p.looked.store(micros(), Relaxed);
        if !done.is_empty() {
            lock(&r.lock);
            let a = (*watch.0.apart.get()).get_or_insert_default();
            for j in done {
                (*j).until = 0;
                a.ready(j);
            }
            r.lock.store(0, Release);
        } else if now > began + WATCH {
            return got;
        } else {
            (0..100).for_each(|_| std::hint::spin_loop());
        }
    }
}

/// How long a thread keeps watch, in microseconds.
const WATCH: u64 = 300;
struct Watch(&'static Place);
impl Drop for Watch {
    fn drop(&mut self) {
        self.0.looking.store(false, Release);
    }
}

/// # Safety
/// `at` and `later` are those of `places` in `text`, the code of this program.
pub unsafe fn into(base: *mut u8, text: &'static [u8], at: *mut u8, later: *mut u8) -> Option<()> {
    let room = code::room(base, 64)?;
    // jmp [the address after it]
    let to = |f: *const ()| [&[0xff, 0x25, 0, 0, 0, 0][..], &(f as u64).to_le_bytes()].concat();
    // mov rdx, rsp; mov r8, rax; mov r9, rbx; and there
    let up = [&[0x48, 0x8b, 0xd4, 0x4c, 0x8b, 0xc0, 0x4c, 0x8b, 0xcb][..], &to(gives_up as *const ())].concat();
    for (o, b) in [(0, to(take as *const ())), (16, up)] {
        std::ptr::copy_nonoverlapping(b.as_ptr(), room.add(o), b.len());
    }
    // (it ends with a jmp to the switch)
    SWITCH.store((later as i64 + 16 + (later.add(12) as *const i32).read_unaligned() as i64) as usize, Relaxed);
    TEXT.0.store(text.as_ptr() as usize, Relaxed);
    TEXT.1.store(text.len(), Relaxed);
    code::seal(room, 64);
    // call take; mov rdi, rax; jmp "is there one"
    let over = (TO - FROM) as i32 - 13;
    let new = [&[0xe8][..], &code::far(room, at.add(5))?, &[0x48, 0x89, 0xc7, 0xe9], &over.to_le_bytes()].concat();
    if !code::write(at, &new) {
        return None;
    }
    TAKEN.store(true, Relaxed);
    // jmp gives_up: only now, as `take` knows what it says
    code::write(later, &[&[0xe9][..], &code::far(room.add(16), later.add(5))?].concat()).then_some(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// For first.rs: `n` jobs in a ring, one more, and all in their order.
    pub fn some(n: usize) -> *mut Ring {
        let q = ring(256, 256);
        (0..n).for_each(|i| unsafe { more(q, i) });
        TAKEN.store(true, Relaxed);
        q
    }
    pub unsafe fn more(q: *mut Ring, name: usize) {
        let j = job(std::ptr::null(), 0);
        (*j)._queue = name;
        (*q).push(j);
    }
    pub unsafe fn next(q: *mut Ring) -> Option<usize> {
        let j = take(q);
        (!j.is_null()).then(|| (*j)._queue)
    }

    fn job(until: *const AtomicI32, fiber: usize) -> *mut Job {
        Box::into_raw(Box::new(Job { _queue: 0, _call: [0; 8], _group: 0, until: until as usize, fiber }))
    }
    fn ring(size: usize, fibers: usize) -> *mut Ring {
        let b = Box::leak(vec![std::ptr::null_mut::<Job>(); size].into_boxed_slice()).as_mut_ptr();
        let f = Box::leak((1..=fibers).collect::<Vec<usize>>().into_boxed_slice()).as_mut_ptr();
        unsafe { Box::into_raw(Box::new(Ring { _a: [0; 0x24], lock: 0.into(), _b: [0; 0x108 - 0x28], fibers: f, fibers_end: f.add(fibers), _c: [0; 8], begin: b, end: b.add(size), _d: [0; 8], take: size as i32 - 1, put: size as i32 - 1, count: 0 })) }
    }

    #[test]
    fn few_are_taken_as_the_game_does() {
        unsafe {
            let q = ring(8, 2);
            let n = AtomicI32::new(1);
            let (a, b, c) = (job(&n, 9), job(std::ptr::null(), 0), job(std::ptr::null(), 7));
            for j in [a, b, c] {
                (*q).push(j);
            }
            // a waits and goes to the end; b gets a fiber
            assert_eq!((take(q), (*b).fiber, take(q), take(q)), (b, 2, c, std::ptr::null_mut()));
            n.store(0, SeqCst);
            assert_eq!((take(q), take(q), (*q).count, (*q).lock.load(SeqCst)), (a, std::ptr::null_mut(), 0, 0));
        }
    }

    #[test]
    fn many_are_kept_apart() {
        unsafe {
            let q = ring(256, 40);
            let n = AtomicI32::new(1);
            let waits: Vec<_> = (0..50).map(|_| job(&n, 9)).collect();
            let looks: Vec<_> = (0..50).map(|_| job(std::ptr::null(), 9)).collect();
            let new: Vec<_> = (0..50).map(|_| job(std::ptr::null(), 0)).collect();
            for i in 0..50 {
                for j in [waits[i], looks[i], new[i]] {
                    (*q).push(j);
                }
            }
            // the new ones first, as long as there are fibers (40); the others
            // look again in time
            for j in &new[..40] {
                assert_eq!(take(q), *j);
            }
            assert_eq!(waiting(q), 110);
            std::thread::sleep(std::time::Duration::from_millis(1));
            for j in &looks {
                assert_eq!(take(q), *j);
            }
            assert_eq!((take(q), waiting(q)), (std::ptr::null_mut(), 60));
            // a fiber is given back, and one job comes that somebody waits for
            (*q).fibers_end = (*q).fibers.add(2);
            let x = job(std::ptr::null(), 0);
            (*q).push(x);
            TAKEN.store(true, Relaxed);
            last_first(q);
            assert_eq!((take(q), take(q), take(q)), (x, new[40], std::ptr::null_mut()));
            // the number is 0: all that waited for it, and no more for it
            n.store(0, SeqCst);
            (*q).fibers_end = (*q).fibers.add(20);
            let got: Vec<_> = (0..59).map(|_| take(q)).collect();
            assert!(new[41..].iter().chain(&waits).all(|j| got.contains(j)) && waits.iter().all(|j| (**j).until == 0));
            assert_eq!((take(q), waiting(q), (*q).lock.load(SeqCst)), (std::ptr::null_mut(), 0, 0));
        }
    }

    /// No fiber is left, new ones stand in front, and what has begun can go on:
    /// it does, and gives its fiber back. (Spa hung there.)
    #[test]
    fn no_fiber_left() {
        unsafe {
            let q = ring(256, 1);
            let n = AtomicI32::new(1);
            let begun: Vec<_> = (0..30).map(|_| job(&n, 9)).collect();
            let new: Vec<_> = (0..60).map(|_| job(std::ptr::null(), 0)).collect();
            new.iter().chain(&begun).for_each(|j| (*q).push(*j));
            assert_eq!((take(q), take(q)), (new[0], std::ptr::null_mut()));
            n.store(0, SeqCst);
            for j in &begun {
                assert_eq!(take(q), *j);
            }
            assert_eq!((take(q), waiting(q)), (std::ptr::null_mut(), 59));
            (*q).fibers_end = (*q).fibers.add(1);
            assert_eq!((take(q), take(q)), (new[1], std::ptr::null_mut()));
        }
    }

    /// More jobs than fibers, and each new one is waited for by one that has
    /// begun: all get done.
    #[test]
    fn few_fibers_do_for_many() {
        unsafe {
            const N: usize = 600;
            let q = ring(2048, 40);
            let numbers: Vec<_> = (0..N).map(|_| AtomicI32::new(1)).collect();
            for i in 0..N {
                let j = job(std::ptr::null(), 0);
                (*j)._queue = i;
                (*q).push(j);
            }
            let (mut turns, mut done, end) = (vec![0; N], 0, std::time::Instant::now() + std::time::Duration::from_secs(10));
            while done < N && std::time::Instant::now() < end {
                let j = take(q);
                if j.is_null() {
                    continue;
                }
                let i = (*j)._queue;
                turns[i] += 1;
                if i % 2 == 1 && turns[i] == 1 {
                    (*j).until = &raw const numbers[i - 1] as usize;
                    (*q).push(j);
                } else {
                    numbers[i].store(0, SeqCst);
                    *(*q).fibers_end = (*j).fiber;
                    (*q).fibers_end = (*q).fibers_end.add(1);
                    done += 1;
                }
            }
            assert_eq!((done, waiting(q)), (N, 0));
        }
    }

    /// However many look again and again, those whose number is there get on.
    #[test]
    fn looking_again_does_not_keep_others_out() {
        unsafe {
            let q = ring(8192, 8);
            let n = AtomicI32::new(1);
            let waits: Vec<_> = (0..500).map(|_| job(&n, 9)).collect();
            (0..3000).for_each(|_| (*q).push(job(std::ptr::null(), 7)));
            waits.iter().for_each(|j| (*q).push(*j));
            let mut got = 0;
            for turn in 0..400_000 {
                if turn == 20_000 {
                    n.store(0, SeqCst);
                }
                let j = take(q);
                if !j.is_null() && (*j).fiber == 9 {
                    got += 1;
                } else if !j.is_null() {
                    (*q).push(j);
                }
                if got == waits.len() {
                    break;
                }
            }
            assert_eq!(got, waits.len());
        }
    }

    #[test]
    fn until_set() {
        let n = AtomicI32::new(0);
        let j = job(std::ptr::null(), 1);
        unsafe {
            (*j).until = (&raw const n as usize) | SET;
            assert!(must_wait(j));
            n.store(1, SeqCst);
            assert!(!must_wait(j));
        }
    }

    /// The game's loops (its exe in ACECM_GAME_EXE): most are known, in each of
    /// the four ways.
    #[test]
    fn what_the_game_waits_for() {
        let Some(b) = std::env::var_os("ACECM_GAME_EXE").and_then(|p| std::fs::read(p).ok()) else { return };
        let text = crate::hook::tests::text_of(&b);
        let [_, later] = code::find(text, &shapes());
        let goes = |o: usize| text.get(o + 1..o + 5).map(|b| (o as i64 + 5 + i32::from_le_bytes(b.try_into().unwrap()) as i64) as usize);
        let jump = (0..4 << 20).find(|o| text[*o] == 0xe9 && goes(*o) == Some(later[0])).unwrap();
        let mut n = std::collections::BTreeMap::new();
        for o in (0..text.len()).filter(|o| text[*o] == 0xe8 && goes(*o) == Some(jump)) {
            *n.entry(format!("{:?}", what(text, o + 5)).split('(').next().unwrap().to_string()).or_insert(0) += 1;
        }
        println!("{n:?}");
        assert!(n["Lock"] > 80 && n["Rbx"] > 70 && n["Stack"] > 40 && n["AtRbx"] > 4 && n.get("Unknown").is_none_or(|u| *u < 12));
    }

    /// Many threads, jobs that wait for numbers (0, or set) and look again: each
    /// is done, once, and never by two at a time.
    #[test]
    fn nothing_is_lost() {
        for _ in 0..3 {
            unsafe { all_done_once() }
        }
    }

    unsafe fn all_done_once() {
        const N: usize = 4000;
        let q = ring(8192, N);
        // each number is made ready by a job; half are waited for to be 0
        let numbers: &'static [AtomicI32] = Box::leak((0..N).map(|i| AtomicI32::new((i % 2) as i32)).collect::<Vec<_>>().into_boxed_slice());
        let turns: &'static [AtomicI32] = Box::leak((0..N).map(|_| AtomicI32::new(0)).collect::<Vec<_>>().into_boxed_slice());
        let inside: &'static [AtomicI32] = Box::leak((0..N).map(|_| AtomicI32::new(0)).collect::<Vec<_>>().into_boxed_slice());
        for i in 0..N {
            let j = job(std::ptr::null(), 0);
            (*j)._queue = i;
            (*q).push(j);
        }
        let (done, twice, q) = (AtomicI32::new(0), AtomicI32::new(0), q as usize);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    let q = q as *mut Ring;
                    while done.load(SeqCst) < N as i32 && twice.load(SeqCst) == 0 && std::time::Instant::now() < end {
                        let j = take(q);
                        if j.is_null() {
                            std::hint::spin_loop();
                            continue;
                        }
                        let i = (*j)._queue;
                        twice.fetch_add(inside[i].swap(1, SeqCst) + must_wait(j) as i32, SeqCst);
                        let t = turns[i].fetch_add(1, SeqCst);
                        (0..200).for_each(|_| std::hint::spin_loop());
                        // first all but some wait for the one before them; those
                        // look again, twice
                        let first = i % 40 == 0;
                        let back = !first && t == 0 || first && t < 2;
                        if back && !first {
                            (*j).until = &raw const numbers[i - 1] as usize | if i % 2 == 0 { 0 } else { SET };
                        }
                        inside[i].store(0, SeqCst);
                        if back {
                            lock(&(*q).lock);
                            (*q).push(j);
                            (*q).lock.store(0, SeqCst);
                        } else {
                            numbers[i].store(1 - (i % 2) as i32, SeqCst);
                            done.fetch_add(1, SeqCst);
                        }
                    }
                });
            }
        });
        assert_eq!((twice.load(SeqCst), done.load(SeqCst)), (0, N as i32));
        assert!(turns.iter().enumerate().all(|(i, t)| t.load(SeqCst) == if i % 40 == 0 { 3 } else { 2 }));
        assert_eq!(waiting(q as *mut Ring), 0);
    }
}
