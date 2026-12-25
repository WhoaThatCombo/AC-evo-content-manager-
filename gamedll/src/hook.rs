//! Into the game: the one place where it calls CreatePipelineState goes
//! through `create` here, and the one of CreateRootSignature through `root`,
//! as a pipeline names its root signature by pointer only.
//!
//! Nothing is ever offered that Direct3D would refuse, if it can be helped: it
//! throws inside for that, and the game's crash handler writes each one down
//! with its stack (seen: a second of the start, and alarming to read).

use std::ffi::c_void as V;
use std::path::PathBuf;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

use crate::code::{self, shape, GetModuleHandleW};
use crate::{ahead, first, jobs, lock, power, reads, sorts, store::Store, stream};

#[link(name = "kernel32")]
extern "system" {
    fn DisableThreadLibraryCalls(module: isize) -> i32;
}
#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(root: isize, key: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut u8, size: *mut u32) -> i32;
}

/// mov rbx, [rdx+18]; mov rcx, rdi; call ..; mov r9, rax; mov rax, [rbx];
/// lea r8, [the interface's id]; lea rdx, [rsp+20]; mov rcx, rbx; and then
/// call [rax+178]: slot 47, CreatePipelineState
const PLACE: &str = "48 8b 5a 18 48 8b cf e8 ?? ?? ?? ?? 4c 8b c8 48 8b 03 4c 8d 05 ?? ?? ?? ?? 48 8d 54 24 20 48 8b cb ff 90 78 01 00 00";
const CALL: usize = 6;
const SLOT: usize = 47;
/// mov r14, [r14+18]; mov rax, [r14]; and then mov rsi, [rax+80]: slot 16,
/// CreateRootSignature, called through rsi a little later. In between the
/// blob is asked for its size and its bytes.
const ROOT_PLACE: &str = "4d 8b 76 18 49 8b 06 48 8b b0 80 00 00 00 48 8b 4c 24 48 48 8b 01 ff 50 20 48 8b f8 48 8b 4c 24 48 48 8b 01 ff 50 18 48 8b d8";
const ROOT_AT: usize = 7;
const ROOT_LEN: usize = 7;
const ROOT_SLOT: usize = 16;
/// ID3D12PipelineState
const STATE: [u8; 16] = [0xf3, 0x30, 0x5a, 0x76, 0x24, 0xf6, 0x6f, 0x4c, 0xa8, 0x28, 0xac, 0xe9, 0x48, 0x62, 0x24, 0x45];
/// So many refused, and the rest is not even tried.
const ENOUGH: usize = 3;

/// The call that makes a pipeline, and the load of the function that makes a
/// root signature: each is there once.
fn places(found: &[Vec<usize>]) -> Option<(usize, usize)> {
    let [make, root] = found else { return None };
    (make.len() == 1 && root.len() == 1).then(|| (make[0] + PLACE.split(' ').count() - CALL, root[0] + ROOT_AT))
}

/// Before its first frame the game takes the frame limit of the settings (490 a
/// second, say) for the milliseconds that a frame lasts, and sleeps that long
/// once. (For every other frame it is 1000 by that number.) With vsync it takes 0,
/// no limit, and here it always does: the jump past that goes.
const FRAME: &str = "c5 fb 2a 40 10 c4 c1 7b 11 86 e0 13 00 00 49 8b 8e ?? ?? ?? ?? e8 ?? ?? ?? ?? 48 8b 48 10 48 8b c3 48 85 c9 48 0f 45 c1 83 78 58 01 74 07 4d 89 a6 e0 13 00 00";
const FRAME_AT: usize = 44;

struct Found {
    /// the two above
    pipelines: Option<(usize, usize)>,
    waits: Option<Vec<usize>>,
    sorts: Option<usize>,
    frame: Option<usize>,
    lock: Option<usize>,
    jobs: Option<(usize, usize)>,
    power: Option<usize>,
    reads: Option<(usize, usize)>,
}

/// All that this library looks for in the game.
fn look(text: &[u8]) -> Found {
    let ([a, b, c, d, e, f], [g], [h], [i, j], [k], [l, m]) = (first::shapes(), sorts::shapes(), lock::shapes(), jobs::shapes(), power::shapes(), reads::shapes());
    let found = code::find(text, &[shape(PLACE), shape(ROOT_PLACE), a, b, c, d, e, f, g, shape(FRAME), h, i, j, k, l, m]);
    Found { pipelines: places(&found[..2]), waits: first::places(&found[2..8]), sorts: sorts::places(text, &found[8..9]), frame: (found[9].len() == 1).then(|| found[9][0] + FRAME_AT), lock: lock::places(&found[10..11]), jobs: jobs::places(&found[11..13]), power: power::places(&found[13..14]), reads: reads::places(text, &found[14..]) }
}

static STORE: OnceLock<Store> = OnceLock::new();
/// What each root signature was made of.
static ROOTS: RwLock<Option<HashMap<usize, [u8; 16]>>> = RwLock::new(None);
/// from the file, made anew, refused by Direct3D
static COUNT: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

pub fn file() -> Option<PathBuf> {
    // one for each build of the game: its link time
    let time = unsafe {
        let base = GetModuleHandleW(std::ptr::null());
        if base.is_null() {
            return None;
        }
        let pe = base.add((base.add(0x3c) as *const u32).read_unaligned() as usize);
        (pe.add(8) as *const u32).read_unaligned()
    };
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("ACECM").join("pipelines").join(format!("evo_{time:08x}.bin")))
}

/// The versions of the graphics drivers on this PC, as one number.
fn drivers() -> u64 {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let mut all = Vec::new();
    for i in 0..16 {
        let key = wide(&format!("SYSTEM\\CurrentControlSet\\Control\\Class\\{{4d36e968-e325-11ce-bfc1-08002be10318}}\\{i:04}"));
        for value in ["DriverVersion", "MatchingDeviceId"] {
            let (mut b, mut n) = ([0u8; 512], 512u32);
            // HKEY_LOCAL_MACHINE, texts only
            let r = unsafe { RegGetValueW(0x8000_0002u32 as i32 as isize, key.as_ptr(), wide(value).as_ptr(), 2, std::ptr::null_mut(), b.as_mut_ptr(), &mut n) };
            if r == 0 {
                all.extend_from_slice(&b[..n as usize]);
            }
        }
    }
    let d = stream::digest(&all);
    u64::from_le_bytes(d[..8].try_into().unwrap())
}

fn store() -> Option<&'static Store> {
    if STORE.get().is_none() {
        let f = file()?;
        let _ = STORE.get_or_init(|| Store::open(&f, drivers()));
    }
    STORE.get()
}

#[repr(C)]
pub struct Desc {
    size: usize,
    stream: *const u8,
}
type Create = unsafe extern "system" fn(*mut V, *const Desc, *const [u8; 16], *mut *mut V) -> i32;

/// The bytes of a finished pipeline (GetCachedBlob, slot 8 of its interface).
unsafe fn blob_of(state: *mut V) -> Option<Vec<u8>> {
    type Get = unsafe extern "system" fn(*mut V, *mut *mut V) -> i32;
    type Ask = unsafe extern "system" fn(*mut V) -> usize;
    let slot = |o: *mut V, n: usize| *(*(o as *const *const usize)).add(n);
    let mut b: *mut V = std::ptr::null_mut();
    let get: Get = std::mem::transmute(slot(state, 8));
    if get(state, &mut b) < 0 || b.is_null() {
        return None;
    }
    let (data, size, release): (Ask, Ask, Ask) = (std::mem::transmute(slot(b, 3)), std::mem::transmute(slot(b, 4)), std::mem::transmute(slot(b, 2)));
    let (p, n) = (data(b), size(b));
    let v = (p != 0 && n > 0 && n < 64 << 20).then(|| std::slice::from_raw_parts(p as *const u8, n).to_vec());
    release(b);
    v
}

type Root = unsafe extern "system" fn(*mut V, u32, *const u8, usize, *const [u8; 16], *mut *mut V) -> i32;

/// In the place of the game's CreateRootSignature.
unsafe extern "system" fn root(device: *mut V, node: u32, blob: *const u8, n: usize, id: *const [u8; 16], out: *mut *mut V) -> i32 {
    let real: Root = std::mem::transmute(*(*(device as *const *const usize)).add(ROOT_SLOT));
    let r = real(device, node, blob, n, id, out);
    if r >= 0 && !out.is_null() && !blob.is_null() {
        let (made, b) = (*out as usize, std::slice::from_raw_parts(blob, n));
        let _ = std::panic::catch_unwind(|| {
            if let Ok(mut m) = ROOTS.write() {
                m.get_or_insert_with(HashMap::new).insert(made, stream::digest(b));
            }
        });
    }
    r
}

fn root_of(p: usize) -> Option<[u8; 16]> {
    ROOTS.read().ok()?.as_ref()?.get(&p).copied()
}

/// In the place of the game's CreatePipelineState.
unsafe extern "system" fn create(device: *mut V, desc: *const Desc, id: *const [u8; 16], out: *mut *mut V) -> i32 {
    let real: Create = std::mem::transmute(*(*(device as *const *const usize)).add(SLOT));
    let s = std::slice::from_raw_parts((*desc).stream, (*desc).size);
    let known = std::panic::catch_unwind(|| (*id == STATE).then(|| stream::key(s, root_of)).flatten().zip(store())).ok().flatten();
    let Some((key, store)) = known else { return real(device, desc, id, out) };
    if let Some(blob) = store.get(&key).filter(|_| COUNT[2].load(Relaxed) < ENOUGH) {
        let v = stream::with_blob(s, blob);
        let r = real(device, &Desc { size: v.len() * 8, stream: v.as_ptr() as *const u8 }, id, out);
        if r >= 0 {
            COUNT[0].fetch_add(1, Relaxed);
            return r;
        }
        if COUNT[2].fetch_add(1, Relaxed) + 1 == ENOUGH {
            store.stale();
        }
    }
    let r = real(device, desc, id, out);
    if r >= 0 && !(*out).is_null() {
        COUNT[1].fetch_add(1, Relaxed);
        let _ = std::panic::catch_unwind(|| {
            if let Some(b) = blob_of(*out) {
                store.add(key, b);
            }
        });
    }
    r
}

/// Writes down what is new when no more came for a while, and how it went.
fn keeper(pipelines: bool) {
    let mut last = (0, 0);
    loop {
        std::thread::sleep(Duration::from_millis(1500));
        ahead::tidy();
        reads::tidy();
        let Some(s) = pipelines.then(store).flatten() else { continue };
        let now = s.waiting();
        if now > 0 && now == last.0 {
            let _ = s.save();
        }
        last.0 = s.waiting();
        let c = [0, 1, 2].map(|i| COUNT[i].load(Relaxed));
        if c.iter().sum::<usize>() != last.1 {
            last.1 = c.iter().sum();
            if let Some(f) = file() {
                let _ = std::fs::write(f.with_extension("txt"), format!("{} pipelines kept at the start; {} taken from there, {} made, {} refused\n", s.len(), c[0], c[1], c[2]));
            }
        }
    }
}

/// Each part only if the game is as it knows it. True: the pipelines
/// are kept.
unsafe fn into_the_game() -> bool {
    let base = GetModuleHandleW(std::ptr::null());
    let (text, size) = code::text(base);
    let Found { pipelines, waits, sorts, frame, lock, jobs, power, reads } = look(std::slice::from_raw_parts(text, size));
    if let Some((f, jump)) = reads {
        reads::into(base, text.add(f), text.add(jump));
    }
    if let Some(p) = power {
        power::into(base, text.add(p));
    }
    if let Some((take, later)) = jobs {
        jobs::into(base, std::slice::from_raw_parts(text, size), text.add(take), text.add(later));
    }
    if let Some(l) = lock {
        lock::into(text.add(l));
    }
    if let Some(f) = frame {
        code::write(text.add(f), &[0x90, 0x90]);
    }
    if let Some(s) = sorts {
        sorts::into(base, text.add(s));
    }
    if let Some(w) = waits {
        first::into(base, &w.iter().map(|o| text.add(*o)).collect::<Vec<_>>());
    }
    pipelines.and_then(|(c, l)| keep(base, text.add(c), text.add(l))).is_some()
}

unsafe fn keep(base: *mut u8, call: *mut u8, load: *mut u8) -> Option<()> {
    // stepping stones within reach of the game's code: mov rax, create; jmp rax
    // (rax held the device's table, which `create` reads for itself)
    let near = code::room(base, 4096)?;
    for (o, f) in [(0, create as Create as usize), (16, root as Root as usize)] {
        let mut stone = vec![0x48u8, 0xb8];
        stone.extend((f as u64).to_le_bytes());
        stone.extend([0xff, 0xe0]);
        std::ptr::copy_nonoverlapping(stone.as_ptr(), near.add(o), stone.len());
    }
    code::seal(near, 4096);
    // call create; nop
    let c = [&[0xe8][..], &code::far(near, call.add(5))?, &[0x90]].concat();
    // lea rsi, [root]
    let l = [&[0x48, 0x8d, 0x35][..], &code::far(near.add(16), load.add(ROOT_LEN))?].concat();
    // (the root signatures first: pipelines without them are left alone)
    (code::write(load, &l) && code::write(call, &c)).then_some(())
}

#[no_mangle]
extern "system" fn DllMain(module: isize, why: u32, _: *mut V) -> i32 {
    // (only in the game: a test loads this too)
    if why == 1 && std::env::current_exe().ok().and_then(|p| Some(p.file_name()?.to_ascii_lowercase())).is_some_and(|n| n == "assettocorsaevo.exe") {
        unsafe {
            DisableThreadLibraryCalls(module);
            let kept = into_the_game();
            std::thread::spawn(move || keeper(kept));
        }
    }
    1
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// .text of an exe as it is in the file.
    pub fn text_of(b: &[u8]) -> &[u8] {
        let r32 = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
        let h = r32(0x3c) + 24 + u16::from_le_bytes([b[r32(0x3c) + 20], b[r32(0x3c) + 21]]) as usize;
        &b[r32(h + 20)..r32(h + 20) + r32(h + 8)]
    }

    #[test]
    fn found_once_or_not_at_all() {
        let bytes = |s: &str| -> Vec<u8> { s.split(' ').map(|w| u8::from_str_radix(w, 16).unwrap_or(0x11)).collect() };
        let (a, b) = (bytes(PLACE), bytes(ROOT_PLACE));
        let t = [&[0x90; 7][..], &a, &[0xcc; 20], &b, &[0xcc; 5]].concat();
        let (call, load) = look(&t).pipelines.unwrap();
        assert_eq!((&t[call..call + CALL], &t[load..load + ROOT_LEN]), (&[0xff, 0x90, 0x78, 1, 0, 0][..], &[0x48, 0x8b, 0xb0, 0x80, 0, 0, 0][..]));
        assert_eq!(look(&t[..call + CALL]).pipelines, None);
        assert_eq!(look(&[&t[..], &a].concat()).pipelines, None);
        assert_eq!(look(&[&t[..], &b].concat()).pipelines, None);
        assert!(look(&t).waits.is_none() && look(&t).sorts.is_none());
    }

    /// The installed game has them (its exe in ACECM_GAME_EXE).
    #[test]
    fn the_game_has_the_places() {
        let Some(b) = std::env::var_os("ACECM_GAME_EXE").and_then(|p| std::fs::read(p).ok()) else { return };
        let b = text_of(&b);
        let t = std::time::Instant::now();
        let Found { pipelines, waits, sorts, frame, lock, jobs, power, reads } = look(b);
        assert!(lock.is_some() && jobs.is_some() && power.is_some() && reads.is_some());
        assert!(frame.is_some_and(|f| b[f..f + 2] == [0x74, 7]));
        println!("{:?}, {:?}, {:?} waits, {:?} for {} MB", pipelines, sorts, waits.as_ref().map(|w| w.len()), t.elapsed(), b.len() >> 20);
        assert!(pipelines.is_some() && sorts.is_some() && waits.is_some_and(|w| w.iter().all(|o| b[*o] == 0xe8)));
    }

    #[test]
    fn the_drivers_are_known() {
        assert!(drivers() == drivers() && drivers() != u64::from_le_bytes(stream::digest(&[])[..8].try_into().unwrap()));
    }
}
