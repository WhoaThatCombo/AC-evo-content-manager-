//! Adds one car package to the running game. This file is compiled twice: into the code that goes into the exe (blob.rs) and into the
//! offline test (live_test.rs), where the game's own functions run on the real packages without the game.
//!
//! The package lists. The game looks files up in lists of its file system object, from many threads, without a lock. So they are never
//! changed: a copy of the object with longer lists is made aside (`build`, on a thread of its own), and one pointer (`State::cur`) makes
//! the readers use the copy from their next call on. A reader that is in the middle of a list keeps the old one; nothing is freed.
//! Then, on the game's main thread, in the garage, with the loading threads idle, the game's own functions run again that make its
//! tables of cars at the start (`tables`).
use core::ptr::{copy_nonoverlapping as copy, null_mut, read_volatile, write_volatile};

/// Where things are in the exe (addresses with its preferred base; `slide` is added), found and filled in by startpatch.rs. The last
/// seven are places in the client: its content, its sound, "the start's steps are not done", the world, the coming world, "the loading
/// boost is on", the name of the scene.
#[repr(C)]
pub struct At {
    pub reader: usize,
    pub sort: usize,
    pub new_brands: usize,
    pub new_cars: usize,
    pub registry: usize,
    pub save_guids: usize,
    pub digests: usize,
    pub digests_get: usize,
    pub load_bank: usize,
    pub n_cars: usize,
    pub n_registry: usize,
    pub begin_thread: usize,
    pub get_module: usize,
    pub get_proc: usize,
    pub alloc: usize,
    pub new_tracks: usize,
    pub new_containers: usize,
    pub tracks: usize,
    pub containers: usize,
    /// free roam: the loader of its places, their two lists (vectors, one behind the other), the name of its map ("Eifel", a std::string)
    pub new_places: usize,
    pub places: usize,
    pub roam_map: usize,
    /// the page for a session of one's own (single player, free roam, ..): what makes its list of tracks for one mode, its class, and
    /// the way to it: client +core, +ui, +page
    pub track_list: usize,
    pub page_class: usize,
    pub core: usize,
    pub ui: usize,
    pub page: usize,
    pub content: usize,
    pub audio: usize,
    pub starting: usize,
    pub world: usize,
    pub coming: usize,
    pub boost: usize,
    pub scene: usize,
}

/// The file system object: +710 roots, +728 packages (paths), +740 files by hash (32 bytes), +758 files and +770 folders by parent folder (two paths, 64 bytes).
pub const FS: usize = 0x798;
type Fs = *mut usize;
const PACKS: usize = 0x728 / 8;
const HASH: usize = 0x740 / 8;
const FILES: usize = 0x758 / 8;
const DIRS: usize = 0x770 / 8;
const KEY: u64 = 0x9f9721a97d1135c1;
const TABLE: i64 = 64 << 20;

/// What ACECM and the game share, "Local\ACECM_EVO_add". The game writes from `done` on; took = microseconds of brands, cars, presets, ids, sound, digests.
#[repr(C)]
pub struct Shared {
    pub magic: u32,
    pub version: u32,
    pub asked: u32,
    pub done: u32,
    pub result: i32,
    pub step: i32,
    pub cars: u32,
    pub files: u32,
    pub freeze_us: u32,
    pub took: [u32; 7],
    pub path: [u16; 1024],
}
pub const MAGIC: u32 = 0x4c454341;

#[repr(C)]
pub struct State {
    pub cur: usize,
    pub stage: i32,
    pub quiet: u32,
    pub next: u64,
    pub shared: *mut Shared,
    pub work: *mut Work,
    pub slide: usize,
    pub ids: u32,
    pub fail: i32,
    pub at: *const At,
}
#[repr(C)]
pub struct Work {
    pub k: [usize; 16],
    pub fs: Fs,
    pub new: Fs,
    pub path: [u16; 1024],
    pub len: usize,
    pub car: [u16; 256],
    pub n: usize,
    pub state: *mut State,
    /// what is asked for: 0 a car, 'g' only the quiet moment in the garage, 't' the tables of tracks, 'f' the map of free roam
    pub kind: u16,
    pub docs: *const usize,
    pub roam: Roam,
}
/// The next free roam goes to another map than Eifel: what was there before (the lists of places, the name), and when to look whether
/// it is over. `room` = 256 bytes of the game's own memory for the name.
#[repr(C)]
pub struct Roam {
    pub on: bool,
    pub places: [usize; 6],
    pub name: [usize; 4],
    pub room: usize,
    pub until: u64,
    /// the lists that only the loader needed, last time
    pub fs: Fs,
}
#[repr(C)]
pub struct Wide {
    pub b: [usize; 2],
    pub n: usize,
    pub cap: usize,
}

macro_rules! call { ($a:expr $(,$v:expr)*) => { core::mem::transmute::<usize, extern "C" fn($(call!(@t $v)),*) -> usize>($a)($($v as usize),*) }; (@t $v:expr) => { usize }; }
extern "C" {
    pub fn try_call(f: usize, a: usize, b: usize, c: usize, d: usize, out: *mut usize) -> u32;
}

const NAMES: [&[u8]; 14] = [
    b"CreateFileW\0",
    b"ReadFile\0",
    b"SetFilePointerEx\0",
    b"GetFileSizeEx\0",
    b"CloseHandle\0",
    b"VirtualAlloc\0",
    b"OpenFileMappingW\0",
    b"MapViewOfFile\0",
    b"QueryPerformanceCounter\0",
    b"QueryPerformanceFrequency\0",
    b"VirtualFree\0",
    b"SetThreadPriority\0",
    b"GetCurrentThread\0",
    b"RtlUnwindEx\0",
];
#[derive(Clone, Copy)]
#[repr(usize)]
enum K {
    Create,
    Read,
    Seek,
    Size,
    Close,
    Alloc,
    OpenMap,
    View,
    Counter,
    Freq,
    Free,
    Prio,
    Me,
}
unsafe fn kernel(at: &At, s: usize, out: *mut usize) -> bool {
    let name: [u16; 13] = [107, 101, 114, 110, 101, 108, 51, 50, 46, 100, 108, 108, 0];
    let h = call!(*((at.get_module + s) as *const usize), name.as_ptr());
    let mut i = 0;
    while i < NAMES.len() {
        let p = call!(*((at.get_proc + s) as *const usize), h, NAMES.get_unchecked(i).as_ptr());
        if p == 0 {
            return false;
        }
        *out.add(i) = p;
        i += 1;
    }
    true
}
unsafe fn low(c: u16) -> u16 {
    if c == b'/' as u16 {
        b'\\' as u16
    } else if c >= 65 && c <= 90 {
        c + 32
    } else {
        c
    }
}
unsafe fn wide(p: *const usize) -> (*const u16, usize) {
    (if *p.add(3) > 7 { *p as *const u16 } else { p as *const u16 }, *p.add(2))
}
unsafe fn room(w: *mut Work, n: usize) -> usize {
    call!((*w).k[K::Alloc as usize], 0usize, n, 0x3000usize, 4usize)
}

/// A path is taken only when it is a .kspkg right inside the game's own mods folder (which is read whole at the next start anyway).
pub unsafe fn path_ok(p: *const u16, docs: *const usize) -> usize {
    let mut n = 0;
    while n < 1000 && *p.add(n) != 0 {
        n += 1;
    }
    let (d, dn) = wide(docs);
    let tail: [u8; 6] = *b"\\mods\\";
    if n < dn + 6 + 7 || n >= 1000 {
        return 0;
    }
    let mut i = 0;
    while i < dn + 6 {
        let want = if i < dn { low(*d.add(i)) } else { *tail.get_unchecked(i - dn) as u16 };
        if low(*p.add(i)) != want {
            return 0;
        }
        i += 1;
    }
    while i < n {
        let c = low(*p.add(i));
        if c == b'\\' as u16 || c == b':' as u16 || c < 32 {
            return 0;
        }
        i += 1;
    }
    let end: [u8; 6] = *b".kspkg";
    let mut j = 0;
    while j < 6 {
        if low(*p.add(n - 6 + j)) != *end.get_unchecked(j) as u16 {
            return 0;
        }
        j += 1;
    }
    n
}
/// The first entry with this hash, as the game finds it.
pub unsafe fn find(fs: Fs, h: u64) -> *const u64 {
    let (mut a, e) = (*fs.add(HASH) as *const u64, *fs.add(HASH + 1) as *const u64);
    let mut n = (e as usize - a as usize) >> 5;
    while n > 0 {
        let m = n >> 1;
        if *a.add(m * 4) < h {
            a = a.add(m * 4 + 4);
            n -= m + 1;
        } else {
            n = m;
        }
    }
    if a != e && *a == h {
        a
    } else {
        null_mut()
    }
}

/// Reads the package's table before the game does: 256-byte entries, name (at most 224), +e4 folder, +e6 length of the name, +e8 hash,
/// +f0 size, +f8 where. 0, or which check failed. The car: "content\cars\<id>".
pub unsafe fn check(w: *mut Work) -> i32 {
    let k = &(*w).k;
    let h = call!(k[K::Create as usize], (*w).path.as_ptr(), 0x80000000usize, 1usize, 0usize, 3usize, 0x80usize, 0usize);
    if h == usize::MAX {
        return -2;
    }
    let buf = room(w, 1 << 20) as *mut u64;
    let mut size = 0i64;
    let mut r = -3;
    (*w).n = 0;
    let mut cars = 0;
    let mut data = false;
    let (mut at, mut size_of) = (0u64, 0u64);
    if buf as usize != 0
        && call!(k[K::Size as usize], h, &mut size as *mut i64) as u32 != 0
        && size > TABLE
        && call!(k[K::Seek as usize], h, (size - TABLE) as usize, 0usize, 0usize) as u32 != 0
    {
        'read: loop {
            let mut got = 0u32;
            if call!(k[K::Read as usize], h, buf, 1usize << 20, &mut got as *mut u32, 0usize) as u32 == 0 || got != 1 << 20 {
                break;
            }
            let mut i = 0;
            while i < 1 << 17 {
                *buf.add(i) ^= KEY;
                i += 1;
            }
            let mut e = 0;
            while e < 4096 {
                let p = buf.add(e * 32);
                let b = p as *const u8;
                if *p.add(29) == 0 {
                    if cars == 1 && data {
                        r = 0;
                    } else {
                        r = -6;
                    }
                    break 'read;
                }
                let len = *b.add(0xe6) as usize;
                if len == 0
                    || len > 224
                    || (*b.add(0xe4) == 0
                        && (*p.add(30) > size as u64
                            || *p.add(31) > (size - TABLE) as u64
                            || *p.add(30) + *p.add(31) > (size - TABLE) as u64))
                {
                    break 'read;
                }
                let pre: [u8; 13] = *b"content\\cars\\";
                let mut i = 0;
                while i < 13 && i < len && low(*b.add(i) as u16) == *pre.get_unchecked(i) as u16 {
                    i += 1;
                }
                if i == 13 {
                    let mut depth = 0;
                    while i < len {
                        if low(*b.add(i) as u16) == b'\\' as u16 {
                            depth += 1;
                        }
                        i += 1;
                    }
                    if depth == 0 && *b.add(0xe4) != 0 {
                        cars += 1;
                        if !find((*w).fs, *p.add(29)).is_null() {
                            r = -4;
                            break 'read;
                        }
                        let mut i = 0;
                        while i < len {
                            *(*w).car.get_unchecked_mut(i) = *b.add(i) as u16;
                            i += 1;
                        }
                        *(*w).car.get_unchecked_mut(len) = 0;
                    }
                    let car: [u8; 12] = *b"\\cardata.car";
                    if len > 12 {
                        let mut j = 0;
                        while j < 12 && low(*b.add(len - 12 + j) as u16) == *car.get_unchecked(j) as u16 {
                            j += 1;
                        }
                        if j == 12 {
                            data = true;
                            at = *p.add(31);
                            size_of = *p.add(30);
                        }
                    }
                }
                (*w).n += 1;
                if (*w).n >= 0x40000 {
                    break 'read;
                }
                e += 1;
            }
        }
    }
    if r == 0 {
        let mut got = 0u32;
        if size_of == 0
            || size_of > 1 << 20
            || call!(k[K::Seek as usize], h, at as usize, 0usize, 0usize) as u32 == 0
            || call!(k[K::Read as usize], h, buf, size_of as usize, &mut got as *mut u32, 0usize) as u32 == 0
            || got as u64 != size_of
        {
            r = -3;
        } else {
            let mut i = 0;
            while i < (size_of as usize + 7) / 8 {
                *buf.add(i) ^= KEY;
                i += 1;
            }
            if !message(buf as *const u8, size_of as usize) {
                r = -11;
            }
        }
    }
    if buf as usize != 0 {
        call!(k[K::Free as usize], buf, 0usize, 0x8000usize);
    }
    call!(k[K::Close as usize], h);
    r
}
/// Could this be the car's data (a protobuf message)? Its outer fields must fill it exactly.
unsafe fn message(b: *const u8, n: usize) -> bool {
    let mut i = 0;
    let num = |i: &mut usize| -> u64 {
        let (mut v, mut s) = (0u64, 0);
        while *i < n && s < 64 {
            let c = *b.add(*i);
            *i += 1;
            v |= ((c & 127) as u64) << s;
            if c < 128 {
                return v;
            }
            s += 7;
        }
        *i = usize::MAX;
        0
    };
    while i < n {
        let key = num(&mut i);
        if i == usize::MAX || key >> 3 == 0 || key >> 3 > 1 << 29 {
            return false;
        }
        let skip = match key & 7 {
            0 => {
                num(&mut i);
                0
            }
            1 => 8,
            2 => num(&mut i),
            5 => 4,
            _ => return false,
        };
        if i == usize::MAX || skip > (n - i.min(n)) as u64 || i > n {
            return false;
        }
        i += skip as usize;
    }
    true
}
/// A list with room for `more`, the same members.
unsafe fn longer(w: *mut Work, v: Fs, to: Fs, more: usize) -> bool {
    let n = *v.add(1) - *v;
    let p = room(w, n + more);
    if p == 0 {
        return false;
    }
    copy(*v as *const u8, p as *mut u8, n);
    *to = p;
    *to.add(1) = p + n;
    *to.add(2) = p + n + more;
    true
}

/// The copy of the file system object with the package in it, in the order the start of the game gives: the hash list sorted by the
/// game's reader after appending, the two path lists by the game's sort at the end.
pub unsafe fn build(w: *mut Work) -> i32 {
    let (s, at) = ((*(*w).state).slide, &*(*(*w).state).at);
    let r = check(w);
    if r != 0 {
        return r;
    }
    let old = (*w).fs;
    let new = room(w, FS) as Fs;
    if new.is_null() {
        return -5;
    }
    copy(old as *const u8, new as *mut u8, FS);
    let n = (*w).n;
    if !longer(w, old.add(PACKS), new.add(PACKS), 32)
        || !longer(w, old.add(HASH), new.add(HASH), n * 32)
        || !longer(w, old.add(FILES), new.add(FILES), n * 64)
        || !longer(w, old.add(DIRS), new.add(DIRS), n * 64)
    {
        return -5;
    }
    let path = Wide { b: [(*w).path.as_ptr() as usize, 0], n: (*w).len, cap: 1023 };
    let mut out = 0;
    if try_call(at.reader + s, new as usize, &path as *const Wide as usize, 0, 0, &mut out) == 0 {
        return -5;
    }
    let len = |f: Fs, l: usize| *f.add(l + 1) - *f.add(l);
    if len(new, HASH) != len(old, HASH) + n * 32
        || len(new, PACKS) != len(old, PACKS) + 32
        || len(new, FILES) + len(new, DIRS) != len(old, FILES) + len(old, DIRS) + n * 64
    {
        return -5;
    }
    let mut l = FILES;
    while l <= DIRS {
        let (a, e) = (*new.add(l), *new.add(l + 1));
        if try_call(at.sort + s, a, e, (e - a) >> 6, 0, &mut out) == 0 {
            return -5;
        }
        l += DIRS - FILES;
    }
    (*w).new = new;
    0
}

/// Runs one step and notes its time.
unsafe fn step(st: *mut State, i: usize, f: usize, a: usize, b: usize, c: usize, d: usize, out: *mut usize) -> bool {
    let k = &(*(*st).work).k;
    let (mut x, mut y, mut hz) = (0u64, 0u64, 1u64);
    call!(k[K::Counter as usize], &mut x as *mut u64);
    let ok = try_call(f + (*st).slide, a, b, c, d, out) != 0;
    call!(k[K::Counter as usize], &mut y as *mut u64);
    call!(k[K::Freq as usize], &mut hz as *mut u64);
    if hz == 0 {
        hz = 1;
    }
    let us = ((y - x) * 1000000 / hz) as u32;
    *(*(*st).shared).took.get_unchecked_mut(i) += us;
    ok
}
/// On the main thread, one frame: the readers get the new lists, then the game's own steps of its start make the car, its brand and its
/// presets. Together: the menu must not see one without the other. content = { files, documents path }.
pub unsafe fn tables(w: *mut Work, content: usize) -> i32 {
    let st = (*w).state;
    let (s, at) = ((*st).slide, &*(*st).at);
    let mut out = 0;
    let n_cars = (at.n_cars + s) as *const usize;
    let cars = *n_cars;
    let old = (*st).cur;
    write_volatile(&mut (*st).cur, (*w).new as usize);
    let ok = step(st, 0, at.new_brands, content, 0, 0, 0, &mut out) && step(st, 1, at.new_cars, content, 0, 0, 0, &mut out);
    if read_volatile(n_cars) <= cars {
        // as it was; only the package keeps its number, which open files are remembered by
        let back = room(w, FS) as Fs;
        if !back.is_null() {
            copy(if old != 0 { old as *const u8 } else { (*w).fs as *const u8 }, back as *mut u8, FS);
            let mut i = 0;
            while i < 3 {
                *back.add(PACKS + i) = *(*w).new.add(PACKS + i);
                i += 1;
            }
            write_volatile(&mut (*st).cur, back as usize);
        }
        return if ok { -6 } else { -7 };
    }
    // the table of presets is made only while it is empty: let it look so, and count on
    let n = (at.n_registry + s) as *mut usize;
    let had = *n;
    *n = 0;
    let ok2 = step(st, 2, at.registry, content, 0, 0, 0, &mut out);
    *n += had;
    if ok2 && out & 0xff != 0 {
        step(st, 3, at.save_guids, content, 0, 0, 0, &mut out);
    }
    if ok && ok2 {
        1
    } else {
        -8
    }
}
/// The next frame: the names of the car's sounds.
pub unsafe fn sound(w: *mut Work, audio: usize) -> bool {
    if audio == 0 {
        return true;
    }
    let mut p = [0u16; 320];
    let mut i = 0;
    while i < 255 && (*w).car[i] != 0 {
        *p.get_unchecked_mut(i) = (*w).car[i];
        i += 1;
    }
    let tail: [u8; 29] = *b"\\sfx\\master_bank.strings.bank";
    let mut j = 0;
    while j < 29 {
        *p.get_unchecked_mut(i + j) = *tail.get_unchecked(j) as u16;
        j += 1;
    }
    if !has((*w).new, p.as_ptr(), i + j) {
        return true;
    }
    let path = Wide { b: [p.as_ptr() as usize, 0], n: i + j, cap: 319 };
    let id = [0u64; 2];
    let mut out = 0;
    let st = (*w).state;
    step(st, 4, (*(*st).at).load_bank, audio, &path as *const Wide as usize, 0, id.as_ptr() as usize, &mut out)
}
/// And the next: the digests for the online check, all of them, on a loading thread. The last ones have to be taken before it starts anew.
/// (`content`'s own object: its loading threads do the work, the copies only have lists)
pub unsafe fn digests(st: *mut State, content: usize) -> bool {
    let at = &*(*st).at;
    let mut out = 0;
    try_call(at.digests_get + (*st).slide, 0, 0, 0, 0, &mut out);
    step(st, 5, at.digests, *(content as *const usize), 0, 0, 0, &mut out)
}
/// The page for a session of one's own makes its lists of tracks once, when the game starts: +1c0, a std::map from the mode (0 to 13)
/// to a list of 0x50 bytes each. Here they are made again, by the same function, and all put in at once. The old ones stay.
unsafe fn track_lists(st: *mut State, client: usize) -> bool {
    let (s, at) = ((*st).slide, &*(*st).at);
    let core = *((client + at.core) as *const usize);
    if core == 0 {
        return true;
    }
    let ui = *((core + at.ui) as *const usize);
    if ui == 0 {
        return true;
    }
    let page = *((ui + at.page) as *const usize);
    if page == 0 {
        return true;
    }
    if *(page as *const usize) != at.page_class + s || *((page + 0x1c8) as *const usize) != MODES {
        return false;
    }
    let content = **((*((page + 0x10) as *const usize) + 0x30) as *const *const usize);
    let mut new = [[0usize; 3]; MODES];
    let mut to = [core::ptr::null_mut::<usize>(); MODES];
    let mut out = 0;
    let mut i = 0;
    while i < MODES {
        // (a node: +0 left, +8 parent, +10 right, +19 none, +20 the mode, +28 the list)
        let mut n = *((*((page + 0x1c0) as *const usize) + 8) as *const usize);
        while *((n + 0x19) as *const u8) == 0 && *((n + 0x20) as *const i32) != i as i32 {
            n = *((n + if *((n + 0x20) as *const i32) < i as i32 { 0x10 } else { 0 }) as *const usize);
        }
        if *((n + 0x19) as *const u8) != 0 {
            return false;
        }
        *to.get_unchecked_mut(i) = (n + 0x28) as *mut usize;
        if !step(st, 2, at.track_list, content, i, new.get_unchecked_mut(i).as_mut_ptr() as usize, 0, &mut out) {
            return false;
        }
        i += 1;
    }
    i = 0;
    while i < MODES {
        copy(new.get_unchecked(i).as_ptr(), *to.get_unchecked(i), 3);
        i += 1;
    }
    true
}
const MODES: usize = 14;

/// Is this file in the lists? (the game's hash of a path: FNV-1a over its UTF-16)
pub unsafe fn has(fs: Fs, p: *const u16, n: usize) -> bool {
    !find(fs, hash(p, n)).is_null()
}
unsafe fn hash(p: *const u16, n: usize) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    let mut i = 0;
    while i < n {
        let c = low(*p.add(i));
        h = (h ^ (c & 0xff) as u64).wrapping_mul(0x100000001b3);
        h = (h ^ (c >> 8) as u64).wrapping_mul(0x100000001b3);
        i += 1;
    }
    h
}

const TABLES: [[u8; 30]; 3] =
    [*b"system\\tracks.table\0\0\0\0\0\0\0\0\0\0\0", *b"system\\track_containers.table\0", *b"system\\freeroam_spawns.table\0\0"];
/// Tables (`t` to `end`) as loose files, "<mods>\system\..", which ACECM has written: are they whole? Then a copy of the file
/// system object whose list no longer has the packages' ones: what is in no list, the game takes from the mods folder.
unsafe fn build_tables(w: *mut Work, mut t: usize, end: usize) -> i32 {
    let k = &(*w).k;
    let buf = room(w, 1 << 21) as *mut u8;
    if buf.is_null() {
        return -5;
    }
    let (d, dn) = wide((*w).docs);
    let mut hashes = [0u64; 3];
    let mut ok = dn < 900;
    while ok && t < end {
        let name = TABLES.get_unchecked(t);
        let mods: [u8; 6] = *b"\\mods\\";
        let p = (*w).path.as_mut_ptr();
        copy(d, p, dn);
        let mut i = 0;
        while i < 6 {
            *p.add(dn + i) = *mods.get_unchecked(i) as u16;
            i += 1;
        }
        i = 0;
        while *name.get_unchecked(i) != 0 {
            *p.add(dn + 6 + i) = *name.get_unchecked(i) as u16;
            i += 1;
        }
        *p.add(dn + 6 + i) = 0;
        *hashes.get_unchecked_mut(t) = hash(p.add(dn + 6), i);
        let h = call!(k[K::Create as usize], p, 0x80000000usize, 1usize, 0usize, 3usize, 0x80usize, 0usize);
        if h == usize::MAX {
            ok = false;
            break;
        }
        let (mut size, mut got) = (0i64, 0u32);
        ok = call!(k[K::Size as usize], h, &mut size as *mut i64) as u32 != 0
            && size > 0
            && size <= 1 << 21
            && call!(k[K::Read as usize], h, buf, size as usize, &mut got as *mut u32, 0usize) as u32 != 0
            && got as i64 == size
            && *buf == 0x12
            && message(buf, size as usize);
        call!(k[K::Close as usize], h);
        t += 1;
    }
    call!(k[K::Free as usize], buf, 0usize, 0x8000usize);
    if !ok {
        return -12;
    }
    let old = (*w).fs;
    let new = room(w, FS) as Fs;
    if new.is_null() {
        return -5;
    }
    copy(old as *const u8, new as *mut u8, FS);
    if !longer(w, old.add(HASH), new.add(HASH), 0) {
        return -5;
    }
    let (mut from, mut to, e) = (*new.add(HASH) as *const [u64; 4], *new.add(HASH) as *mut [u64; 4], *new.add(HASH + 1) as *const [u64; 4]);
    while from != e {
        let h = *(from as *const u64);
        if h != hashes[0] && h != hashes[1] && h != hashes[2] {
            if from != to as *const [u64; 4] {
                copy(from, to, 1);
            }
            to = to.add(1);
        }
        from = from.add(1);
    }
    *new.add(HASH + 1) = to as usize;
    (*w).new = new;
    0
}
/// On the main thread, one frame: the game's own loaders of its start fill both tables again. They would empty them first; so they get
/// new, empty ones, and the old ones stay as they are, for whoever still points into them.
unsafe fn tracks(w: *mut Work, content: usize, client: usize) -> i32 {
    let st = (*w).state;
    let (s, at) = ((*st).slide, &*(*st).at);
    let maps = [(at.tracks + s) as *mut usize, (at.containers + s) as *mut usize]; // (std::map: head, size)
    let (nodes, load) = ([0x98usize, 0x128], [at.new_tracks, at.new_containers]);
    let mut out = 0;
    let mut heads = [0usize; 2];
    let mut i = 0;
    while i < 2 {
        if try_call(at.alloc + s, *nodes.get_unchecked(i), 0, 0, 0, &mut out) == 0 || out == 0 {
            return -13;
        }
        let h = out as *mut usize;
        *h = out;
        *h.add(1) = out;
        *h.add(2) = out;
        *(h.add(3) as *mut u16) = 0x101; // (black, nobody's)
        *heads.get_unchecked_mut(i) = out;
        i += 1;
    }
    write_volatile(&mut (*st).cur, (*w).new as usize);
    let was = [*maps[0], *maps[0].add(1), *maps[1], *maps[1].add(1)];
    let mut ok = true;
    i = 0;
    while i < 2 {
        let m = *maps.get_unchecked(i);
        write_volatile(m.add(1), 0);
        write_volatile(m, *heads.get_unchecked(i));
        ok = ok && step(st, i, *load.get_unchecked(i), content, 0, 0, 0, &mut out) && read_volatile(m.add(1)) != 0;
        i += 1;
    }
    (*w).n = *maps[1].add(1);
    if ok && track_lists(st, client) {
        return 1;
    }
    write_volatile(maps[0], was[0]);
    write_volatile(maps[0].add(1), was[1]);
    write_volatile(maps[1], was[2]);
    write_volatile(maps[1].add(1), was[3]);
    -13
}

/// The next free roam goes to the map whose name is in `car` (UTF-8, `len` bytes; 0: to Eifel, as ever): the game's loader fills the lists
/// of places from ACECM's table, and the name takes the place of "Eifel". Until the garage is back: `eifel`.
unsafe fn roam(w: *mut Work, content: usize, now: u64) -> i32 {
    eifel(w);
    let r = &mut (*w).roam;
    let st = (*w).state;
    let (s, at) = ((*st).slide, &*(*st).at);
    if (*w).len == 0 {
        return 1;
    }
    // a map that is not in its lists would be the end of the game
    if !listed(w, at.tracks + s, 0x50, 0) || !listed(w, at.containers + s, 0xe8, 0xe0) {
        return -15;
    }
    let mut out = 0;
    if r.room == 0 {
        if try_call(at.alloc + s, 256, 0, 0, 0, &mut out) == 0 || out == 0 {
            return -14;
        }
        r.room = out;
    }
    let (list, name) = ((at.places + s) as *mut usize, (at.roam_map + s) as *mut usize);
    copy(list, r.places.as_mut_ptr(), 6);
    copy(name, r.name.as_mut_ptr(), 4);
    let mut i = 0;
    while i < 6 {
        write_volatile(list.add(i), 0);
        i += 1;
    }
    let cur = (*st).cur;
    write_volatile(&mut (*st).cur, (*w).new as usize);
    let ok = step(st, 0, at.new_places, content, 0, 0, 0, &mut out);
    write_volatile(&mut (*st).cur, cur);
    r.fs = (*w).new;
    r.on = true;
    if !ok || read_volatile(list.add(1)) == read_volatile(list) {
        eifel(w);
        return -14;
    }
    let to = r.room as *mut u8;
    i = 0;
    while i < (*w).len {
        write_volatile(to.add(i), *(*w).car.get_unchecked(i) as u8);
        i += 1;
    }
    write_volatile(to.add(i), 0);
    write_volatile(name.add(3), 255);
    write_volatile(name.add(2), i);
    write_volatile(name, r.room);
    r.until = now + 60000;
    1
}
/// Is the map in `car` in this table (a std::map: +0 left, +8 parent, +10 right, +19 none)? Its name is the text that the pointer at
/// `name` leads to; `event` != 0: only an entry with "Freeroam" there.
unsafe fn listed(w: *const Work, map: usize, name: usize, event: usize) -> bool {
    let at = |n: usize, o: usize| *((n + o) as *const usize);
    let none = |n: usize| *((n + 0x19) as *const u8) != 0;
    let text = |n: usize| (if at(n, 24) > 15 { at(n, 0) } else { n } as *const u8, at(n, 16));
    let roam: [u8; 8] = *b"Freeroam";
    let mut n = at(at(map, 0), 0);
    while !none(n) {
        let (p, len) = text(at(n, name));
        let mut i = 0;
        while i < len && i < (*w).len && *p.add(i) as u16 == *(*w).car.get_unchecked(i) {
            i += 1;
        }
        if i == len && i == (*w).len {
            if event == 0 {
                return true;
            }
            let (p, len) = text(at(n, event));
            i = 0;
            while len == 8 && i < 8 && *p.add(i) == *roam.get_unchecked(i) {
                i += 1;
            }
            if i == 8 {
                return true;
            }
        }
        // the next one
        if !none(at(n, 0x10)) {
            n = at(n, 0x10);
            while !none(at(n, 0)) {
                n = at(n, 0);
            }
        } else {
            let mut up = at(n, 8);
            while !none(up) && n == at(up, 0x10) {
                n = up;
                up = at(up, 8);
            }
            n = up;
        }
    }
    false
}
unsafe fn eifel(w: *mut Work) {
    let r = &mut (*w).roam;
    let (s, at) = ((*(*w).state).slide, &*(*(*w).state).at);
    if r.on {
        r.on = false;
        copy(r.places.as_ptr(), (at.places + s) as *mut usize, 6);
        copy(r.name.as_ptr(), (at.roam_map + s) as *mut usize, 4);
    }
}

extern "C" fn thread(w: *mut Work) -> u32 {
    unsafe {
        call!((*w).k[K::Prio as usize], call!((*w).k[K::Me as usize]), usize::MAX);
        let r = if (*w).kind == 0 {
            build(w)
        } else if (*w).kind == b't' as u16 {
            build_tables(w, 0, 2)
        } else if (*w).kind == b'f' as u16 && (*w).len != 0 {
            let old = (*w).roam.fs;
            if !old.is_null() {
                (*w).roam.fs = null_mut();
                call!((*w).k[K::Free as usize], *old.add(HASH), 0usize, 0x8000usize);
                call!((*w).k[K::Free as usize], old, 0usize, 0x8000usize);
            }
            build_tables(w, 2, 3)
        } else {
            0
        };
        let st = (*w).state;
        (*st).fail = r;
        write_volatile(&mut (*st).stage, 2);
    }
    0
}

/// Every frame, first thing: rcx = the game's client.
pub unsafe fn tick(client: usize, st: *mut State) {
    let now = read_volatile(0x7ffe0320 as *const u64) * read_volatile(0x7ffe0004 as *const u32) as u64 >> 24; // ms since the PC was started
    let at = &*(*st).at;
    let of = |o: usize| *((client + o) as *const usize);
    match read_volatile(&(*st).stage) {
        0 => {
            if now < (*st).next {
                return;
            }
            (*st).next = now + 1000;
            let s = (*st).slide;
            if (*st).work.is_null() {
                let mut k = [0usize; 16];
                if !kernel(at, s, k.as_mut_ptr()) {
                    (*st).next = u64::MAX;
                    return;
                }
                let w = call!(k[K::Alloc as usize], 0usize, core::mem::size_of::<Work>(), 0x3000usize, 4usize) as *mut Work;
                if w.is_null() {
                    return;
                }
                (*w).k = k;
                (*w).state = st;
                (*st).work = w;
            }
            let w = (*st).work;
            if (*w).roam.on && now > (*w).roam.until && idle(client, at) {
                eifel(w);
            }
            if (*st).shared.is_null() {
                let name: [u8; 20] = *b"Local\\ACECM_EVO_add\0";
                let mut n = [0u16; 20];
                let mut i = 0;
                while i < 20 {
                    n[i] = name[i] as u16;
                    i += 1;
                }
                let h = call!((*w).k[K::OpenMap as usize], 6usize, 0usize, n.as_ptr());
                if h == 0 {
                    return;
                }
                let v = call!((*w).k[K::View as usize], h, 6usize, 0usize, 0usize, core::mem::size_of::<Shared>()) as *mut Shared;
                if v.is_null() {
                    call!((*w).k[K::Close as usize], h);
                    return;
                }
                (*st).shared = v;
            }
            let sh = (*st).shared;
            let id = read_volatile(&(*sh).asked);
            if (*sh).magic != MAGIC || (*sh).version != 1 || id == 0 || id == (*st).ids || id == read_volatile(&(*sh).done) {
                return;
            }
            let content = of(at.content);
            if content == 0 {
                return;
            }
            let kind = if (*sh).path[0] == b'*' as u16 { (*sh).path[1] } else { 0 };
            // the start of the game has not read the places of free roam yet
            if kind == b'f' as u16 && *((at.places + s + 8) as *const usize) == *((at.places + s) as *const usize) {
                return;
            }
            (*st).ids = id;
            copy((*sh).path.as_ptr(), (*w).path.as_mut_ptr(), 1000);
            (*w).path[1000] = 0;
            let mut i = 0;
            while i < 7 {
                *(*sh).took.get_unchecked_mut(i) = 0;
                i += 1;
            }
            (*w).docs = (content + 8) as *const usize;
            (*w).kind = kind;
            (*w).n = 0;
            (*st).quiet = 0;
            if (*w).kind == 0 {
                (*w).len = path_ok((*w).path.as_ptr(), (*w).docs);
                if (*w).len == 0 {
                    return end(st, -1);
                }
            } else if kind == b'f' as u16 {
                let mut n = 0;
                while n < 200 && *(*w).path.get_unchecked(2 + n) != 0 {
                    *(*w).car.get_unchecked_mut(n) = *(*w).path.get_unchecked(2 + n);
                    n += 1;
                }
                (*w).len = n;
            } else if kind != b'g' as u16 && kind != b't' as u16 {
                return end(st, -1);
            }
            (*w).fs = if (*st).cur != 0 { (*st).cur as Fs } else { *(content as *const usize) as Fs };
            (*st).fail = 0;
            (*sh).step = 1;
            (*st).stage = 1;
            let t = call!(*((at.begin_thread + s) as *const usize), 0usize, 0usize, thread as usize, w, 0usize, 0usize);
            if t == 0 {
                end(st, -5);
            } else {
                call!((*w).k[K::Close as usize], t);
            }
        }
        2 => {
            if (*st).fail != 0 {
                return end(st, (*st).fail);
            }
            let sh = (*st).shared;
            // nobody waits for it any more
            if read_volatile(&(*sh).done) == (*st).ids || read_volatile(&(*sh).asked) != (*st).ids {
                (*st).stage = 0;
                return;
            }
            (*sh).step = 2;
            // (only the start of the next free roam looks at it: at any time, the loading page too)
            if (*(*st).work).kind == b'f' as u16 {
                return end(st, roam((*st).work, of(at.content), now));
            }
            if !idle(client, at) {
                (*st).quiet = 0;
                return;
            }
            (*st).quiet += 1;
            if (*st).quiet < 60 {
                return;
            }
            (*sh).step = 3;
            if (*(*st).work).kind != 0 {
                return end(st, if (*(*st).work).kind == b't' as u16 { tracks((*st).work, of(at.content), client) } else { 1 });
            }
            let r = tables((*st).work, of(at.content));
            if r < 0 && r != -8 {
                return end(st, r);
            }
            (*st).fail = r;
            (*st).stage = 3;
        }
        3 => {
            if !sound((*st).work, of(at.audio)) && (*st).fail == 1 {
                (*st).fail = -9;
            }
            (*st).stage = 4;
        }
        4 => {
            let ok = digests(st, of(at.content));
            end(st, if ok { (*st).fail } else { -10 });
        }
        // the digests are being computed on a loading thread: say when they are finished
        5 => {
            if !idle(client, at) {
                (*st).quiet = 0;
                return;
            }
            (*st).quiet += 1;
            if (*st).quiet >= 30 {
                (*(*st).shared).step = 5;
                (*st).stage = 0;
            }
        }
        _ => {}
    }
}
/// The answer.
unsafe fn end(st: *mut State, r: i32) {
    let (w, sh, at) = ((*st).work, (*st).shared, &*(*st).at);
    let t = &(*sh).took;
    let first = t[0] + t[1] + t[2] + t[3];
    let mut most = first;
    let mut i = 4;
    while i < 6 {
        if *t.get_unchecked(i) > most {
            most = *t.get_unchecked(i);
        }
        i += 1;
    }
    (*sh).freeze_us = most;
    (*sh).files = (*w).n as u32;
    (*sh).cars = *((at.n_cars + (*st).slide) as *const usize) as u32;
    (*sh).result = r;
    if (*w).kind != 0 {
        (*sh).cars = *((at.tracks + (*st).slide + 8) as *const usize) as u32;
    }
    // what was refused, and what was not a car, leaves nothing to wait for
    let refused = r < 0 && r > -8 || r <= -11 || (*w).kind != 0;
    (*sh).step = if refused { 5 } else { 4 };
    write_volatile(&mut (*sh).done, (*st).ids);
    (*st).stage = if refused { 0 } else { 5 };
    (*st).quiet = 0;
}
/// In the garage, nothing loading: the start's own steps are done, a world is there, none is coming, the loading boost is off, the scene
/// is the garage, and the file system's pool has no job (+170 not finished, +150 waiting).
pub unsafe fn idle(c: usize, at: &At) -> bool {
    let q = |o: usize| *((c + o) as *const usize);
    let content = q(at.content);
    if q(at.starting) != 0 || q(at.world) == 0 || q(at.coming) != 0 || *((c + at.boost) as *const u8) != 0 || content == 0 {
        return false;
    }
    let fs = *(content as *const usize);
    if *((fs + 0x170) as *const i32) != 0 || *((fs + 0x10 + 0x140) as *const i32) != 0 {
        return false;
    }
    let p = c + at.scene;
    let n = *((p + 16) as *const usize);
    let b = if *((p + 24) as *const usize) > 15 { *(p as *const usize) } else { p } as *const u8;
    let t: [u8; 18] = *b"track_garage.scene";
    if n < 18 || n > 400 {
        return false;
    }
    let mut i = 0;
    while i < 18 {
        if *b.add(n - 18 + i) != *t.get_unchecked(i) {
            return false;
        }
        i += 1;
    }
    true
}
