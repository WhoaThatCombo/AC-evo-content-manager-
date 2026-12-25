//! The lock of the job queue, taken gently.
//!
//! While a track loads, the game has 28 threads at one queue, and its lock is
//! tried with a write by all that wait, all the time: that alone keeps the
//! memory line of the lock travelling between the cores, slows down the one who
//! has it, and took three quarters of all processor time (18 of 24 cores). Here
//! who waits only looks, with pauses that grow, and writes when it is free.

use crate::code::{self, shape, Shape};

/// lock(queue): the word at +24 is 1 while taken.
const LOCK: &str = "40 53 48 83 ec 20 48 83 c1 24 c7 44 24 30 01 00 00 00 e8 ?? ?? ?? ?? 48 8d 4c 24 30 48 8b d8 e8 ?? ?? ?? ?? 87 03 85 c0 74 14 48 8d 4c 24 30 e8 ?? ?? ?? ?? f3 90 8b c8 87 0b 85 c9 75 f6 48 83 c4 20 5b c3";

pub fn shapes() -> [Shape; 1] {
    [shape(LOCK)]
}

pub fn places(found: &[Vec<usize>]) -> Option<usize> {
    let [one] = found else { return None };
    (one.len() == 1).then(|| one[0])
}

/// The same function, in the same room.
#[rustfmt::skip]
const GENTLE: &[u8] = &[
    0xba, 8, 0, 0, 0,             //       mov edx, 8
    0xb8, 1, 0, 0, 0,             // try:  mov eax, 1
    0x87, 0x41, 0x24,             //       xchg [rcx+24], eax
    0x85, 0xc0,                   //       test eax, eax
    0x75, 0x01,                   //       jne wait
    0xc3,                         //       ret
    0x44, 0x8b, 0xc2,             // wait: mov r8d, edx
    0xf3, 0x90,                   // some: pause
    0x41, 0xff, 0xc8,             //       dec r8d
    0x75, 0xf9,                   //       jne some
    0x83, 0x79, 0x24, 0x00,       //       cmp dword [rcx+24], 0
    0x74, 0xe3,                   //       je try
    0x83, 0xfa, 0x20,             //       cmp edx, 32
    0x73, 0xeb,                   //       jae wait
    0x03, 0xd2,                   //       add edx, edx
    0xeb, 0xe7,                   //       jmp wait
];

/// # Safety
/// `at` is the function of `places`, and nobody is in it.
pub unsafe fn into(at: *mut u8) {
    code::write(at, GENTLE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_at_a_time() {
        assert!(GENTLE.len() <= shape(LOCK).len());
        unsafe {
            let room = code::room(code::GetModuleHandleW(std::ptr::null()), 4096).unwrap();
            std::ptr::copy_nonoverlapping(GENTLE.as_ptr(), room, GENTLE.len());
            code::seal(room, 4096);
            let lock: unsafe extern "system" fn(*mut u32) = std::mem::transmute(room);
            // the lock's word, and a number only its owner may touch
            let mut q = [0u32; 16];
            let p = q.as_mut_ptr() as usize;
            std::thread::scope(|s| {
                for _ in 0..6 {
                    s.spawn(move || {
                        let p = p as *mut u32;
                        for _ in 0..20_000 {
                            lock(p);
                            p.add(12).write_volatile(p.add(12).read_volatile() + 1);
                            (*(p.add(9) as *const std::sync::atomic::AtomicU32)).swap(0, std::sync::atomic::Ordering::SeqCst);
                        }
                    });
                }
            });
            assert_eq!((q[12], q[9]), (120_000, 0));
        }
    }
}
