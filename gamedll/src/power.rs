//! t² and t³ of the racing lines.
//!
//! The length of a line is added up in 1000 steps for each of its thousands of
//! pieces, and for each step the game calls pow(t, 2) and pow(t, 3): 1.4 seconds
//! of a track's load, with the same 1000 values of t for every piece. Here each
//! is asked for once and kept: the game's own results, to the last bit.

use crate::code::{self, shape, Shape};
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Its pow(double, int): xmm1 = the int as a double; jmp pow. And the start of
/// the next function, as this one is short.
const POW: &str = "c5 f0 57 c9 c5 f3 2a ca e9 ?? ?? ?? ?? cc cc cc 4c 8b c2 45 33 c9 4c 2b c1 49 c1 f8 03";

pub fn shapes() -> [Shape; 1] {
    [shape(POW)]
}

pub fn places(found: &[Vec<usize>]) -> Option<usize> {
    let [one] = found else { return None };
    (one.len() == 1).then(|| one[0])
}

type Pow = unsafe extern "system" fn(f64, f64) -> f64;
static REAL: AtomicUsize = AtomicUsize::new(0);

const KEPT: usize = 2048;
thread_local! {
    /// for 2 and for 3: x and what came of it
    static SEEN: UnsafeCell<[[(f64, f64); KEPT]; 2]> = const { UnsafeCell::new([[(0.0, 0.0); KEPT]; 2]) };
}

unsafe extern "system" fn pow(x: f64, n: i32) -> f64 {
    let real: Pow = std::mem::transmute(REAL.load(Relaxed));
    if !(n == 2 || n == 3) || !(x > 0.0 && x < 1e6) {
        return real(x, n as f64);
    }
    SEEN.with(|s| {
        let e = &mut (*s.get())[n as usize - 2][(x * 1000.0 + 0.5) as usize % KEPT];
        if e.0 != x {
            *e = (x, real(x, n as f64));
        }
        e.1
    })
}

/// # Safety
/// `at` is the one of `places` in the code of this program.
pub unsafe fn into(base: *mut u8, at: *mut u8) -> Option<()> {
    let room = code::room(base, 64)?;
    let b = [&[0xff, 0x25, 0, 0, 0, 0][..], &(pow as *const () as u64).to_le_bytes()].concat();
    std::ptr::copy_nonoverlapping(b.as_ptr(), room, b.len());
    code::seal(room, 64);
    REAL.store((at as i64 + 13 + (at.add(9) as *const i32).read_unaligned() as i64) as usize, Relaxed);
    code::write(at, &[&[0xe9][..], &code::far(room, at.add(5))?].concat()).then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    static CALLS: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "system" fn real(x: f64, n: f64) -> f64 {
        CALLS.fetch_add(1, Relaxed);
        x.powf(n)
    }

    #[test]
    fn the_same_and_once() {
        REAL.store(real as *const () as usize, Relaxed);
        let all = |step: f64| {
            let mut t = 0.0;
            while t <= 1.0 {
                for n in [2, 3] {
                    // (black_box: pow itself, as the compiler makes t * t of it,
                    // and that differs in the last bit)
                    assert_eq!(unsafe { pow(t, n) }.to_bits(), t.powf(std::hint::black_box(n as f64)).to_bits());
                }
                t += step;
            }
        };
        (0..20).for_each(|_| all(0.0010000000474974513));
        // (0 itself is not kept: 40 of them)
        assert!(CALLS.load(Relaxed) <= 2002 + 40, "{}", CALLS.load(Relaxed));
        // others in between, negative ones, other powers, no number
        all(0.00037);
        for (x, n) in [(-2.0, 3), (3.0, 7), (1e9, 2), (f64::INFINITY, 2), (0.0, 0)] {
            assert_eq!(unsafe { pow(x, n) }, x.powf(std::hint::black_box(n as f64)));
        }
        assert!(unsafe { pow(f64::NAN, 2) }.is_nan());
    }
}
