//! Finding places in the game's code by their shape, and changing them.

use std::ffi::c_void as V;

#[link(name = "kernel32")]
extern "system" {
    pub fn GetModuleHandleW(name: *const u16) -> *mut u8;
    fn VirtualProtect(at: *mut u8, n: usize, how: u32, was: *mut u32) -> i32;
    fn VirtualAlloc(at: *mut u8, n: usize, kind: u32, how: u32) -> *mut u8;
    fn FlushInstructionCache(process: isize, at: *const u8, n: usize) -> i32;
    fn RtlAddFunctionTable(table: *const V, n: u32, base: u64) -> u8;
}

/// A piece of code as hex, ?? for any byte.
pub struct Shape(Vec<Option<u8>>, usize);

pub fn shape(s: &str) -> Shape {
    let b: Vec<Option<u8>> = s.split(' ').map(|w| u8::from_str_radix(w, 16).ok()).collect();
    // four known bytes to look for: the last ones, as code begins alike
    let anchor = (0..b.len() - 3).rev().find(|i| b[*i..*i + 4].iter().all(|x| x.is_some())).expect("four known bytes");
    Shape(b, anchor)
}

impl Shape {
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Is it there at `at`?
    pub fn fits(&self, text: &[u8], at: usize) -> bool {
        text.get(at..at + self.0.len()).is_some_and(|w| w.iter().zip(&self.0).all(|(b, s)| s.map_or(true, |s| s == *b)))
    }
}

/// Where each of the shapes is, in one pass.
pub fn find<const N: usize>(text: &[u8], shapes: &[Shape; N]) -> [Vec<usize>; N] {
    let anchors: [u32; N] = std::array::from_fn(|k| u32::from_le_bytes(std::array::from_fn(|i| shapes[k].0[shapes[k].1 + i].unwrap())));
    let mut out: [Vec<usize>; N] = std::array::from_fn(|_| Vec::new());
    for i in 0..text.len().saturating_sub(3) {
        let w = u32::from_le_bytes([text[i], text[i + 1], text[i + 2], text[i + 3]]);
        // (no early way out: that is one the compiler makes wide)
        if anchors.iter().fold(false, |a, x| a | (*x == w)) {
            for k in 0..N {
                if anchors[k] == w && i >= shapes[k].1 && shapes[k].fits(text, i - shapes[k].1) {
                    out[k].push(i - shapes[k].1);
                }
            }
        }
    }
    out
}

/// .text of the running program.
///
/// # Safety
/// `base` is a loaded PE image.
pub unsafe fn text(base: *mut u8) -> (*mut u8, usize) {
    let r32 = |o: usize| (base.add(o) as *const u32).read_unaligned() as usize;
    let pe = r32(0x3c);
    let section = pe + 24 + (base.add(pe + 20) as *const u16).read_unaligned() as usize;
    (base.add(r32(section + 12)), r32(section + 8))
}

/// Room for code within reach of the game's own.
///
/// # Safety
/// `base` is a loaded PE image.
pub unsafe fn room(base: *mut u8, n: usize) -> Option<*mut u8> {
    let mut a = (base as usize & !0xffff).checked_sub(0x10_0000)?;
    let floor = (base as usize).saturating_sub(0x7000_0000);
    while a > floor {
        let p = VirtualAlloc(a as *mut u8, n, 0x3000, 0x04);
        if !p.is_null() {
            return Some(p);
        }
        a -= 0x1_0000;
    }
    None
}

/// Done writing there: from now on it is code.
///
/// # Safety
/// `at` came from `room` with this size.
pub unsafe fn seal(at: *mut u8, n: usize) {
    let mut was = 0;
    VirtualProtect(at, n, 0x20, &mut was);
    FlushInstructionCache(-1, at, n);
}

/// What `from` (the end of an instruction) must hold to mean `to`.
pub fn far(to: *const u8, from: *const u8) -> Option<[u8; 4]> {
    i32::try_from(to as i64 - from as i64).ok().map(i32::to_le_bytes)
}

/// # Safety
/// `to` is code of this program, and no thread is in the middle of it.
pub unsafe fn write(to: *mut u8, new: &[u8]) -> bool {
    let mut was = 0;
    if VirtualProtect(to, new.len(), 0x40, &mut was) == 0 {
        return false;
    }
    std::ptr::copy_nonoverlapping(new.as_ptr(), to, new.len());
    VirtualProtect(to, new.len(), was, &mut was);
    FlushInstructionCache(-1, to, new.len());
    true
}

/// Tell Windows how to unwind through our code (for the game's exceptions).
/// `table`: begin, end, unwind info, each from `base`; it stays for good.
///
/// # Safety
/// As RtlAddFunctionTable.
pub unsafe fn unwinds(table: Vec<[u32; 3]>, base: *const u8) {
    let t = table.leak();
    RtlAddFunctionTable(t.as_ptr() as *const V, t.len() as u32, base as u64);
}
