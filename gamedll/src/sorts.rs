//! The listing of folders is made from pairs of texts (folder, name), which the
//! game sorts: a second for the 130 000 files of its own package. Here the same
//! order in a tenth.
//!
//! (The sort by the files' numbers stays the game's: with mods the same number
//! is there twice, and which comes first is what its sort makes of it.)

use crate::code::{self, shape, Shape};
use std::collections::HashMap;

/// The start of the sort (first, last, count, 0); 64 bytes each: two texts,
/// each {pointer or 8 letters, length, room}.
const PAIRS: &str = "48 89 5c 24 08 48 89 6c 24 10 48 89 74 24 18 57 41 56 41 57 48 83 ec 30 48 8b c2 41 0f b6 d9 48 2b c1 49 8b f8 48 83 e0 c0 48 8b f2 48 8b e9 48 3d 00 08 00 00";

pub fn shapes() -> [Shape; 1] {
    [shape(PAIRS)]
}

/// Every call of it goes through a table of jumps at the start of the code: the
/// jump there.
pub fn places(text: &[u8], found: &[Vec<usize>]) -> Option<usize> {
    let [one] = found else { return None };
    let &[f] = &one[..] else { return None };
    let goes = |o: &usize| text[*o] == 0xe9 && *o as i64 + 5 + i32::from_le_bytes(text[o + 1..o + 5].try_into().unwrap()) as i64 == f as i64;
    let mut j = (0..text.len().saturating_sub(5).min(4 << 20)).filter(goes);
    let at = j.next()?;
    j.next().is_none().then_some(at)
}

/// A text of the game's (MSVC's std::wstring). It may be moved as it is: it has
/// no pointer into itself.
#[repr(C)]
#[derive(Clone, Copy)]
struct Text {
    at: [u16; 8],
    len: usize,
    room: usize,
}
impl Text {
    unsafe fn get(&self) -> &[u16] {
        let p = if self.room > 7 { *(self.at.as_ptr() as *const *const u16) } else { self.at.as_ptr() };
        std::slice::from_raw_parts(p, self.len)
    }
}

unsafe extern "system-unwind" fn pairs(first: *mut u8, last: *mut u8, _count: isize, _: u8) {
    let n = (last as usize - first as usize) / 64;
    if n < 2 {
        return;
    }
    let all = std::slice::from_raw_parts_mut(first as *mut [Text; 2], n);
    // few folders, many names: the folders first, once each
    let mut folders: HashMap<&[u16], u32> = HashMap::new();
    for e in all.iter() {
        folders.entry(e[0].get()).or_insert(0);
    }
    let mut names: Vec<&[u16]> = folders.keys().copied().collect();
    names.sort_unstable();
    for (i, f) in names.iter().enumerate() {
        *folders.get_mut(f).unwrap() = i as u32;
    }
    let start = |t: &[u16]| (0..4).fold(0u64, |a, i| a << 16 | t.get(i).copied().unwrap_or(0) as u64);
    let mut order: Vec<(u32, u32, u64)> = all.iter().enumerate().map(|(i, e)| (folders[e[0].get()], i as u32, start(e[1].get()))).collect();
    order.sort_unstable_by(|a, b| (a.0, a.2).cmp(&(b.0, b.2)).then_with(|| all[a.1 as usize][1].get().cmp(all[b.1 as usize][1].get())));
    let v: Vec<[Text; 2]> = order.iter().map(|o| all[o.1 as usize]).collect();
    all.copy_from_slice(&v);
}

/// # Safety
/// `jump` is the one of `places` in the code of this program.
pub unsafe fn into(base: *mut u8, jump: *mut u8) -> Option<()> {
    let room = code::room(base, 64)?;
    // jmp [the address after it]
    let b = [&[0xff, 0x25, 0, 0, 0, 0][..], &(pairs as *const () as u64).to_le_bytes()].concat();
    std::ptr::copy_nonoverlapping(b.as_ptr(), room, b.len());
    code::seal(room, 64);
    code::write(jump.add(1), &code::far(room, jump.add(5))?).then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn random(s: &mut u64) -> u64 {
        *s = s.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
        *s >> 29
    }

    #[test]
    fn the_same_order() {
        let mut s = 7;
        for n in [0usize, 1, 2, 3, 40, 5000] {
            // the texts as the game has them: short ones inside, long ones elsewhere
            let words: Vec<[Vec<u16>; 2]> = (0..n)
                .map(|_| {
                    let mut w = |m: u64| (0..random(&mut s) % m).map(|_| [0x61, 0x62, 0x5c, 0xe9, 0x4e00, 0xffff][random(&mut s) as usize % 6]).collect::<Vec<u16>>();
                    [w(3), if n % 2 == 0 { w(12) } else { w(5) }]
                })
                .collect();
            let text = |v: &Vec<u16>| {
                let mut t = Text { at: [0; 8], len: v.len(), room: if v.len() > 7 { v.len() } else { 7 } };
                if v.len() > 7 { unsafe { *(t.at.as_mut_ptr() as *mut *const u16) = v.as_ptr() } } else { t.at[..v.len()].copy_from_slice(v) }
                t
            };
            let mut have: Vec<[Text; 2]> = words.iter().map(|w| [text(&w[0]), text(&w[1])]).collect();
            let r = have.as_mut_ptr_range();
            unsafe { pairs(r.start as *mut u8, r.end as *mut u8, n as isize, 0) };
            let mut want = words.clone();
            want.sort();
            for (h, w) in have.iter().zip(&want) {
                assert_eq!(unsafe { [h[0].get(), h[1].get()] }, [&w[0][..], &w[1][..]]);
            }
        }
    }
}
