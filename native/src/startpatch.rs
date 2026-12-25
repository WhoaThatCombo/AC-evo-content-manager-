//! Three small mods of the game's exe, both found by the shape of the code (the
//! addresses move with every update) and refused when anything differs:
//!
//! * `fast`: a start waits a lot for nothing. Seven parts, each on its own:
//!   - the package sort: at boot the game reads the file table of
//!     content.kspkg and of every mod package, and after EACH one sorts its
//!     two path lists, 180,000 entries, again: 44 s with 47 car mods. Sorted
//!     once after the last instead: 9 s, the same lists. (The hash list is
//!     still sorted every time, 0.3 s in all: which of two packages with the
//!     same file wins hangs on it.)
//!   - the tables: 64 MB at the end of each package, nearly all of it empty in
//!     a mod; read up to the first empty entry, where the game stops looking
//!     anyway: 5 to 7 s less with 47 car mods.
//!   - the pipelines (shaders) of the last session, about 700, are built by the
//!     loading threads while the start stands still, 14 s on most starts. They
//!     get threads of their own, of lower priority, and the start goes on.
//!   - where the game gives a load more threads, it no longer ends the ones
//!     that are there first: that waited 2 s for one long job.
//!   - Streamline (DLSS), 2 s of checking its files, starts on a thread beside
//!     the reading of the packages. Should that fail, it starts as before.
//!   - the names of the mod cars' sounds: FMOD makes the game wait 21 ms for
//!     each car; now once for all.
//!   - the files of all cars are looked for on a thread, 1 to 4 s, while the
//!     sound starts.
//! * `skip`: started with `-url=<anything>`, the game shows its loading screen
//!   where it would open the menu, once. Drive then joins a server from there
//!   and the menu is never seen. (`-url` does nothing else but skip the intro;
//!   it is one of the few options a release build lets through.) Without the
//!   option nothing changes. And the page of the game stays when nobody
//!   touches it for 40 s, see `stay`.
//!
//! * `live`: a car can be added while the game runs (liveadd.rs, live/).
//!
//! ⚠ The new code goes into runs of int3 padding of .text; nothing it calls
//! throws through it (but `live`'s, which has unwind entries of its own). Every part finds its places patched or not, so that it
//! can be taken out again; it must not need bytes that another part changes.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::{backend, procs};

/// What a start with the menu skipped passes to the game.
pub const SKIP_FLAG: &str = "-url=acecm";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mod {
    Fast,
    Skip,
    Live,
}

/// Each with its name in the API and its wish in the settings.
pub const MODS: [(Mod, &str, &str); 3] = [(Mod::Fast, "fast", "fast_start"), (Mod::Skip, "skip", "skip_menu"), (Mod::Live, "live", "live_cars")];

impl Mod {
    pub fn parse(s: &str) -> Option<Mod> {
        MODS.iter().find(|m| m.1 == s).map(|m| m.0)
    }
    fn names(self) -> (&'static str, &'static str) {
        MODS.iter().find(|m| m.0 == self).map(|m| (m.1, m.2)).expect("a mod")
    }
}

/// .text of a PE64: file offset, length and address.
#[derive(Clone, Copy)]
struct Image {
    base: u64,
    va: u64,
    raw: usize,
    len: usize,
    sections: [(u64, u64, usize, usize); 24],
    count: usize,
    /// the zeroes from .data's end to the end of its last page: writable, and
    /// nobody's
    spare: (u64, u64),
}

impl Image {
    fn read(d: &[u8]) -> Option<Image> {
        let u32_ = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
        let u16_ = |o: usize| d.get(o..o + 2).map(|b| u16::from_le_bytes(b.try_into().unwrap()));
        let pe = u32_(0x3c)? as usize;
        if d.get(pe..pe + 4)? != b"PE\0\0" || u16_(pe + 24)? != 0x20b {
            return None;
        }
        let base = u64::from_le_bytes(d.get(pe + 48..pe + 56)?.try_into().ok()?);
        let first = pe + 24 + u16_(pe + 20)? as usize;
        let count = (u16_(pe + 6)? as usize).min(24);
        let mut sections = [(0, 0, 0, 0); 24];
        for (i, s) in sections.iter_mut().enumerate().take(count) {
            let q = first + 40 * i;
            *s = (u32_(q + 12)? as u64, u32_(q + 8)? as u64, u32_(q + 20)? as usize, u32_(q + 16)? as usize);
        }
        let t = (0..count).find(|i| d.get(first + 40 * i..first + 40 * i + 6) == Some(b".text\0"))?;
        let (va, _, raw, len) = sections[t];
        let spare = (0..count).find(|i| d.get(first + 40 * i..first + 40 * i + 6) == Some(b".data\0"))
            .map(|i| sections[i])
            .filter(|s| s.1 >= s.3 as u64) // (the file holds only its beginning)
            .map_or((0, 0), |s| (base + ((s.0 + s.1 + 15) & !15), base + ((s.0 + s.1 + 0xfff) & !0xfff)));
        (raw + len <= d.len()).then_some(Image { base, va, raw, len, sections, count, spare })
    }
    /// file offset -> address, for .text
    fn at(&self, off: usize) -> u64 {
        self.base + self.va + (off - self.raw) as u64
    }
    fn off(&self, va: u64) -> Option<usize> {
        let r = va.checked_sub(self.base)?;
        self.sections[..self.count].iter().find(|s| r >= s.0 && r < s.0 + s.3 as u64).map(|s| s.2 + (r - s.0) as usize)
    }
    /// The address the rel32 at `off` points at.
    fn rel(&self, d: &[u8], off: usize) -> u64 {
        let r = i32::from_le_bytes(d[off..off + 4].try_into().unwrap());
        (self.at(off + 4) as i64 + r as i64) as u64
    }
    /// ... through the linker's `jmp` thunk, if it is one.
    fn call(&self, d: &[u8], off: usize) -> u64 {
        let t = self.rel(d, off);
        match self.off(t) {
            Some(o) if d.get(o) == Some(&0xe9) && o + 5 <= d.len() => self.rel(d, o + 1),
            _ => t,
        }
    }
    /// Where the game's pointer to a function of Windows stands.
    fn import(&self, d: &[u8], name: &str) -> Result<u64, String> {
        let bad = || format!("the game does not use {name}");
        let u32_ = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as u64);
        let at = |rva: u64| self.off(self.base + rva);
        let pe = u32_(0x3c).ok_or_else(bad)? as usize;
        let mut dll = at(u32_(pe + 24 + 112 + 8).ok_or_else(bad)?).ok_or_else(bad)?;
        // each dll: names, .., .., its own name, pointers
        while let (Some(names), Some(1..), Some(slots)) = (u32_(dll), u32_(dll + 12), u32_(dll + 16)) {
            let names = at(names).ok_or_else(bad)?;
            for k in 0.. {
                let e = d.get(names + 8 * k..names + 8 * k + 8).ok_or_else(bad)?;
                let e = u64::from_le_bytes(e.try_into().unwrap());
                if e == 0 {
                    break;
                }
                if e >> 63 == 0 && at(e + 2).and_then(|o| d.get(o..o + name.len() + 1)).is_some_and(|b| b.starts_with(name.as_bytes()) && b[name.len()] == 0) {
                    return Ok(self.base + slots + 8 * k as u64);
                }
            }
            dll += 20;
        }
        Err(bad())
    }
    /// Does the code there begin like this?
    fn starts(&self, d: &[u8], va: u64, s: &str) -> bool {
        let p = shape(s);
        self.off(va).and_then(|o| d.get(o..o + p.len())).is_some_and(|b| fits(&p, b))
    }
    fn text<'a>(&self, d: &'a [u8], va: u64) -> &'a [u8] {
        let Some(o) = self.off(va) else { return b"" };
        let t = &d[o..(o + 40).min(d.len())];
        &t[..t.iter().position(|b| *b == 0).unwrap_or(t.len())]
    }
}

/// "48 8b ?? 05" -> bytes and wildcards.
fn shape(s: &str) -> Vec<Option<u8>> {
    s.split_whitespace().flat_map(|w| match w {
        "??" => vec![None],
        "?4" => vec![None; 4],
        h => vec![Some(u8::from_str_radix(h, 16).unwrap())],
    }).collect()
}

fn fits(p: &[Option<u8>], b: &[u8]) -> bool {
    b.len() >= p.len() && p.iter().zip(b).all(|(w, b)| w.map_or(true, |w| w == *b))
}

/// Every place in .text with this shape.
fn every(d: &[u8], im: &Image, s: &str) -> Vec<usize> {
    let p = shape(s);
    let head: Vec<u8> = p.iter().map_while(|b| *b).collect();
    let t = &d[im.raw..im.raw + im.len];
    let (mut hits, mut from) = (Vec::new(), 0);
    while let Some(i) = memchr::memmem::find(&t[from..], &head).map(|i| i + from) {
        from = i + 1;
        if fits(&p, &t[i..]) {
            hits.push(im.raw + i);
        }
    }
    hits
}

/// The one place in .text with this shape; none or several is an error.
fn only(d: &[u8], im: &Image, s: &str, what: &str) -> Result<usize, String> {
    match every(d, im, s)[..] {
        [one] => Ok(one),
        [] => Err(format!("{what}: not found")),
        _ => Err(format!("{what}: found more than once")),
    }
}

/// Code being put together for a fixed address.
struct Code {
    at: u64,
    b: Vec<u8>,
    labels: Vec<(&'static str, usize)>,
    /// rel32s that wait for their label
    open: Vec<(&'static str, usize)>,
}

impl Code {
    fn new(at: u64) -> Code {
        Code { at, b: Vec::new(), labels: Vec::new(), open: Vec::new() }
    }
    fn put(&mut self, b: &[u8]) -> &mut Self {
        self.b.extend_from_slice(b);
        self
    }
    /// `op` and a rel32 to `to`.
    fn rel(&mut self, op: &[u8], to: u64) -> &mut Self {
        self.put(op);
        let r = to as i64 - (self.at + self.b.len() as u64 + 4) as i64;
        self.put(&(r as i32).to_le_bytes())
    }
    /// Instructions as hex: "48 8b d9".
    fn hex(&mut self, s: &str) -> &mut Self {
        self.b.extend(shape(s).into_iter().flatten());
        self
    }
    /// `op` and a rel32 to an address.
    fn go(&mut self, op: &str, to: u64) -> &mut Self {
        self.hex(op).rel(&[], to)
    }
    /// `op` and a rel32 to a label of this code.
    fn to(&mut self, op: &str, label: &'static str) -> &mut Self {
        self.hex(op);
        self.open.push((label, self.b.len()));
        self.put(&[0; 4])
    }
    fn label(&mut self, name: &'static str) -> &mut Self {
        self.labels.push((name, self.b.len()));
        self
    }
    fn addr(&self, label: &str) -> u64 {
        self.at + self.labels.iter().find(|l| l.0 == label).expect("a label").1 as u64
    }
    fn finish(mut self) -> Code {
        for (l, o) in std::mem::take(&mut self.open) {
            let r = self.addr(l) as i64 - (self.at + o as u64 + 4) as i64;
            self.b[o..o + 4].copy_from_slice(&(r as i32).to_le_bytes());
        }
        self
    }
    /// ... and its place in the padding.
    fn site(&self, im: &Image) -> Result<Site, String> {
        Ok(Site { off: im.off(self.at).ok_or("bad cave")?, old: vec![0xcc; self.b.len()], new: self.b.clone() })
    }
}

/// One change: where, what stands there, what goes there.
#[derive(Debug)]
struct Site {
    off: usize,
    old: Vec<u8>,
    new: Vec<u8>,
}

fn jump(im: &Image, off: usize, to: u64, len: usize) -> Vec<u8> {
    let mut c = Code::new(im.at(off));
    c.rel(&[0xe9], to);
    c.b.resize(len, 0x90);
    c.b
}

/// `call to` at `off`.
fn call(im: &Image, off: usize, to: u64) -> Vec<u8> {
    let mut c = Code::new(im.at(off));
    c.rel(&[0xe8], to);
    c.b
}

/// The new code of a part: where it is already (`have`), or in free padding.
fn place(d: &[u8], im: &Image, have: Option<u64>, write: impl Fn(&mut Code)) -> Result<Code, String> {
    let made = |at| {
        let mut c = Code::new(at);
        write(&mut c);
        c.finish()
    };
    let at = match have {
        Some(c) => c,
        None => padding(d, im, made(im.base).b.len())?,
    };
    Ok(made(at))
}

/// Free padding for `n` bytes, 16-aligned, or where the site at `off` jumps
/// already (`off` patched before).
fn cave(d: &[u8], im: &Image, off: usize, n: usize) -> Result<u64, String> {
    jumps(d, im, off).map_or_else(|| padding(d, im, n), Ok)
}

fn jumps(d: &[u8], im: &Image, off: usize) -> Option<u64> {
    (d[off] == 0xe9).then(|| im.rel(d, off + 1))
}

fn padding(d: &[u8], im: &Image, n: usize) -> Result<u64, String> {
    let t = &d[im.raw..im.raw + im.len];
    let mut i = 0;
    while let Some(j) = memchr::memmem::find(&t[i..], &[0xcc; 64]).map(|j| i + j) {
        let end = j + t[j..].iter().take_while(|b| **b == 0xcc).count();
        // (not from its first bytes: they end the function before it)
        let start = (j + 32 + 15) & !15;
        if start + n + 32 <= end {
            return Ok(im.at(im.raw + start));
        }
        i = end;
    }
    Err("no free space for the code".into())
}

fn fast(d: &[u8], im: &Image) -> Result<Vec<Site>, String> {
    // the end of the table reader: three sorts, of which the last two (paths)
    // are jumped over
    let tail = "48 8b 0f 4c 8b c2 4c 2b c1 49 c1 f8 06 45 33 c9 e8 ?4 49 8b 97 78 07 00 00 49 8b 8f 70 07 00 00 4c 8b c2 4c 2b c1 49 c1 f8 06 45 33 c9 e8 ?4 90";
    let t = only(d, im, tail, "the package sort")?;
    let s = t - 7;
    let sort = im.rel(d, t + 17);
    if im.call(d, t + 17) != im.call(d, t + 49) {
        return Err("the package sort: two different sorts".into());
    }
    let orig = [0x49, 0x8b, 0x97, 0x60, 0x07, 0, 0];
    let skip = [0xeb, 7 + 53 - 2, 0x90, 0x90, 0x90, 0x90, 0x90];
    // the loop over the mod packages and what follows it
    let l = only(d, im, "48 8b d3 48 8d 8d ?4 e8 ?4 48 83 c3 20 48 3b df 75 e8 48 8b 7c 24 ?? 48 8b 5c 24 ?? ?? ?? ?? ?? ?? 48 3b df 74 1a", "the package loop")?;
    let obj = i32::from_le_bytes(d[l + 6..l + 10].try_into().unwrap());
    let reader = im.call(d, l + 11);
    if !(reader..reader + 0x1000).contains(&im.at(s)) {
        return Err("the package loop does not call the package sort".into());
    }
    let h = l + 34;
    let test = [0x48, 0x85, 0xdb, 0x74, 0x6a];
    let c = cave(d, im, h, 0x60)?;
    let mut k = Code::new(c);
    for first in [0x758, 0x770] {
        k.put(&[0x48, 0x8b, 0x95]).put(&(obj + first + 8).to_le_bytes());
        k.put(&[0x48, 0x8b, 0x8d]).put(&(obj + first).to_le_bytes());
        k.put(&[0x4c, 0x8b, 0xc2, 0x4c, 0x2b, 0xc1, 0x49, 0xc1, 0xf8, 0x06, 0x45, 0x33, 0xc9]);
        k.rel(&[0xe8], sort);
    }
    k.put(&[0x48, 0x85, 0xdb]).rel(&[0x0f, 0x84], im.at(h) + 5 + 0x6a).rel(&[0xe9], im.at(h) + 5);
    let co = im.off(c).ok_or("bad cave")?;
    Ok(vec![
        Site { off: s, old: orig.to_vec(), new: skip.to_vec() },
        Site { off: h, old: test.to_vec(), new: jump(im, h, c, 5) },
        Site { off: co, old: vec![0xcc; k.b.len()], new: k.b },
    ])
}

/// The game's reference to a string option (the pointer right after the one
/// to its default, which the option's registration loads), by its help text.
fn option_ref(d: &[u8], im: &Image, help: &[u8]) -> Result<u64, String> {
    let bad = || format!("the option \"{}\": not found", String::from_utf8_lossy(help));
    let mut z = vec![0u8];
    z.extend_from_slice(help);
    z.push(0);
    let text = memchr::memmem::find(d, &z).ok_or_else(bad)? + 1;
    let t = &d[im.raw..im.raw + im.len];
    let mut from = 0;
    while let Some(i) = memchr::memmem::find(&t[from..], &[0x4c, 0x8d, 0x05]).map(|i| i + from) {
        from = i + 1;
        let o = im.raw + i;
        if o + 7 < d.len() && im.off(im.rel(d, o + 3)) == Some(text) {
            // mov rax,[default] stands right before the lea
            if d[o - 7..o - 4] == [0x48, 0x8b, 0x05] {
                return Ok(im.rel(d, o - 4) + 8);
            }
        }
    }
    Err(bad())
}

fn skip(d: &[u8], im: &Image) -> Result<Vec<Site>, String> {
    let url = option_ref(d, im, b"Open URL with Evo protocol")?;
    let season = option_ref(d, im, b"Startup season")?;
    // the client's first screen: `if (startup_season is set) leave`, then the
    // menu. ... or -url
    let a = only(d, im, "0f 85 ?4 48 8d 4d 80 e8 ?4 90 c7 45 a0 04 00 00 00", "the first screen")? - 12;
    let ca = cave(d, im, a, 0x90)?;
    let mut first = Code::new(im.at(a));
    first.rel(&[0x48, 0x8b, 0x05], season).put(&[0x48, 0x83, 0x78, 0x10, 0x00]);
    let mut ka = Code::new(ca);
    ka.rel(&[0x48, 0x8b, 0x05], season).put(&[0x48, 0x83, 0x78, 0x10, 0x00, 0x75, 12]);
    ka.rel(&[0x48, 0x8b, 0x05], url).put(&[0x48, 0x83, 0x78, 0x10, 0x00]);
    ka.rel(&[0xe9], im.at(a) + 12);
    // the garage behind the menu, once it is loaded: "goto_origin", "menu.html"
    let g = only(d, im, "48 8d 1d ?4 bf 0e 00 00 00 48 8d 15 ?4 eb 13 ?? ?? ?? ?? ?? ?? ?? bf 09 00 00 00 48 8d 15 ?4 49 8b c9 e8 ?4", "the menu call")?;
    let paint = im.rel(d, g + 3);
    let b = g + 21;
    let origin = im.rel(d, b + 15);
    if im.text(d, paint) != b"paintshop.html" || im.text(d, origin) != b"goto_origin" {
        return Err("the menu call: other names than expected".into());
    }
    let find = |s: &[u8]| memchr::memmem::find(d, s).map(|o| o + 1)
        .and_then(|o| im.sections[..im.count].iter().find(|x| o >= x.2 && o < x.2 + x.3).map(|x| im.base + x.0 + (o - x.2) as u64))
        .ok_or("the loading call: not found");
    let load = find(b"\0goto_loadingpage\0")?;
    // (once patched, the menu's name is where the new code takes it from)
    let cb = ca + 0x30;
    let menu = if d[b] == 0xe9 {
        let o = im.off(cb).ok_or("bad cave")?;
        im.rel(d, o + 0x2e + 3)
    } else {
        im.rel(d, b + 3)
    };
    if im.text(d, menu) != b"menu.html" {
        return Err("the menu call: not the menu".into());
    }
    let mut second = Code::new(im.at(b));
    second.rel(&[0x48, 0x8d, 0x1d], menu);
    let mut kb = Code::new(cb);
    kb.rel(&[0x48, 0x8b, 0x05], url).put(&[0x48, 0x83, 0x78, 0x10, 0x00, 0x74, 32]);
    // its length to 0: only this once, the way out of a session opens the menu
    kb.put(&[0x48, 0xc7, 0x40, 0x10, 0, 0, 0, 0]);
    kb.rel(&[0x48, 0x8d, 0x1d], paint).put(&[0xbf, 9, 0, 0, 0]).rel(&[0x48, 0x8d, 0x15], load);
    kb.rel(&[0xe9], im.at(b) + 19);
    kb.rel(&[0x48, 0x8d, 0x1d], menu).rel(&[0xe9], im.at(b) + 7);
    let (oa, ob) = (im.off(ca).ok_or("bad cave")?, im.off(cb).ok_or("bad cave")?);
    Ok(vec![
        Site { off: a, old: first.b, new: jump(im, a, ca, 12) },
        Site { off: oa, old: vec![0xcc; ka.b.len()], new: ka.b },
        Site { off: b, old: second.b, new: jump(im, b, cb, 7) },
        Site { off: ob, old: vec![0xcc; kb.b.len()], new: kb.b },
    ])
}

/// After 40 s without mouse, keyboard or wheel the garage and the pits hide
/// the game's page ("shown" = 0) and show the car from all sides, until the
/// next input. Who hides it is the scene: when the next one is loaded in the
/// meantime, nobody shows the page again, and menu or HUD are gone for good
/// (a hidden page also stands still, so Drive takes the menu for stuck).
/// ACECM changes scenes without anybody at the game's own mouse, so: the page
/// stays. The cameras still go round.
fn stay(d: &[u8], im: &Image) -> Result<Vec<Site>, String> {
    // hidden = 1; ui->show(page 0, shown, 0)
    let s = only(d, im, "c6 83 ?4 01 4c 89 74 24 20 4c 89 74 24 28 48 8b 8b ?4 48 8b 01 45 33 c9 ?? ?? ?? 48 8d 54 24 20 ff 50 58 e9", "hiding the page")?;
    // xor r8d, r8d -> mov r8b, 1
    Ok(vec![Site { off: s + 30, old: vec![0x45, 0x33, 0xc0], new: vec![0x41, 0xb0, 0x01] }])
}

/// The table of a package, 256 KB at a time until an empty entry. (Entry:
/// 256 bytes, its hash at +e8; the used ones come first.)
fn tables(d: &[u8], im: &Image) -> Result<Vec<Site>, String> {
    let rest = "48 8b d3 48 8d 4c 24 60 ff 15 ?4 48 8b 44 24 60 48 63 48 04 48 8d 44 24 60 48 03 c8 ff 15 ?4 84 c0 0f 85 ?4 41 b8 00 00 00 04 48 8b d3 49 8b cf e8 ?4 33 ff 44 8b e7 4c 8b f3";
    let v = only(d, im, rest, "the table read")? - 6;
    let (read, fail, bad, dec, end) = (im.rel(d, v + 16), im.rel(d, v + 39), im.rel(d, v + 47), im.rel(d, v + 64), im.at(v + 68));
    let l = im.at(only(d, im, "41 81 fc 00 00 04 00 0f 83 ?4 49 8b 86 e8 00 00 00 48 85 c0 0f 84 ?4", "the table loop")?);
    if !(end + 1..end + 0x40).contains(&l) {
        return Err("the table loop: elsewhere".into());
    }
    let c = cave(d, im, v, 0x70)?;
    let mut k = Code::new(c);
    k.put(&[0x4c, 0x8b, 0xf3]);
    let again = c + k.b.len() as u64;
    // read(stream, r14, 256 KB); failed? -> as before; decode(r15, r14, 256 KB)
    k.put(&[0x41, 0xb8, 0, 0, 4, 0, 0x49, 0x8b, 0xd6, 0x48, 0x8d, 0x4c, 0x24, 0x60]).rel(&[0xff, 0x15], read);
    k.put(&[0x48, 0x8b, 0x44, 0x24, 0x60, 0x48, 0x63, 0x48, 0x04, 0x48, 0x8d, 0x44, 0x24, 0x60, 0x48, 0x03, 0xc8]).rel(&[0xff, 0x15], fail);
    k.put(&[0x84, 0xc0]).rel(&[0x0f, 0x85], bad);
    k.put(&[0x41, 0xb8, 0, 0, 4, 0, 0x49, 0x8b, 0xd6, 0x49, 0x8b, 0xcf]).rel(&[0xe8], dec);
    // r14 += 256 KB; the last entry read is empty, or the table is full: done
    k.put(&[0x49, 0x81, 0xc6, 0, 0, 4, 0, 0x49, 0x83, 0x7e, 0xe8, 0x00]).rel(&[0x0f, 0x84], end);
    k.put(&[0x48, 0x8d, 0x83, 0, 0, 0, 4, 0x4c, 0x3b, 0xf0]).rel(&[0x0f, 0x82], again).rel(&[0xe9], end);
    let co = im.off(c).ok_or("bad cave")?;
    Ok(vec![
        Site { off: v, old: vec![0x41, 0xb8, 0, 0, 0, 4], new: jump(im, v, c, 6) },
        Site { off: co, old: vec![0xcc; k.b.len()], new: k.b },
    ])
}

/// The pipelines (shaders) of the last session: their list goes to threads of
/// their own instead of the loading threads' queue, which the start waits for.
fn pipelines(d: &[u8], im: &Image) -> Result<Vec<Site>, String> {
    // the loop over the list, r14..r13; r15 = the renderer, +218c: how many are
    // still to do. It is entered with rax = that count.
    let s = only(d, im, "49 8d 8f 8c 21 00 00 e8 ?4 ?? ?? ?? ?? ?? ?? ?? 48 8d 4d ?? e8 ?4 88 44 24 30 48 8d 4c 24 50 48 89 4d e8 4c 8d 0d ?4 4c 8d 05 ?4 49 8b 16 f0 ff 03", "the pipeline loop")?;
    let (enter, job) = (s + 12, im.call(d, s + 44));
    let e = only(d, im, "49 83 c6 08 4d 3b f5 74 ?? 48 8b 5d a0 0f b6 44 24 30 33 ff e9 ?4", "the end of the pipeline loop")?;
    let after = (im.at(e + 9) as i64 + d[e + 8] as i8 as i64) as u64;
    if !(s..s + 0x400).contains(&e) || !im.starts(d, after, "4c 8b 74 24 70") {
        return Err("the pipeline loop: another end".into());
    }
    if d[s - 0x69..s - 0x66] != [0x48, 0x8d, 0x05] || im.text(d, im.rel(d, s - 0x66)) != b"PSO Cache: preloading {} pipelines ({})" {
        return Err("the pipeline loop: another message".into());
    }
    if !im.starts(d, job, "48") && !im.starts(d, job, "40") {
        return Err("the pipeline loop: its job is not a function".into());
    }
    let n = only(d, im, "48 89 7c 24 60 b9 40 00 00 00 e8 ?4 48 8b d8 48 89 44 24 50 48 89 44 24 58 48 8d 78 40", "the pipeline loop's memory")?;
    if !(s..e).contains(&n) {
        return Err("the pipeline loop's memory: elsewhere".into());
    }
    let new = im.call(d, n + 11);
    let (thread, prio, me) = (im.import(d, "_beginthreadex")?, im.import(d, "SetThreadPriority")?, im.import(d, "GetCurrentThread")?);
    let k = place(d, im, jumps(d, im, enter), |k| {
        k.hex("49 8b f5 49 2b f6 48 c1 ee 03"); // rsi = how many
        k.hex("f0 01 30"); // lock add [rax], esi: so many to do
        // rbx = new { renderer, u32 how many, u32 next, the list }
        k.hex("48 8d 0c f5 10 00 00 00").go("e8", new);
        k.hex("48 8b d8 4c 89 38 89 70 08 c7 40 0c 00 00 00 00 33 c9");
        k.label("copy").hex("49 8b 14 ce 48 89 54 cb 10 48 ff c1 48 3b ce").to("0f 82", "copy");
        // esi = half the processors (PEB+b8), 2 to 16
        k.hex("65 48 8b 04 25 60 00 00 00 8b b0 b8 00 00 00 d1 ee");
        k.hex("83 fe 02 7d 05 be 02 00 00 00 83 fe 10 7e 05 be 10 00 00 00");
        // so many times _beginthreadex(0, 0, thread, rbx, 0, 0); edi = started
        k.hex("33 ff 48 83 ec 30");
        k.label("start").hex("33 c9 33 d2").to("4c 8d 05", "thread").hex("4c 8b cb 48 89 54 24 20 48 89 54 24 28");
        k.go("ff 15", thread).hex("48 85 c0 74 02 ff c7 ff ce").to("0f 85", "start").hex("48 83 c4 30");
        // not even one: build them here
        k.hex("85 ff").go("0f 85", after).hex("48 8b cb").to("e8", "thread").go("e9", after);

        // rcx = the block. SetThreadPriority(GetCurrentThread(), below normal)
        k.label("thread").hex("53 48 83 ec 20 48 8b d9").go("ff 15", me);
        k.hex("48 8b c8 ba ff ff ff ff").go("ff 15", prio);
        // eax = next++; past the last: done; job(renderer, list[eax])
        k.label("more").hex("b8 01 00 00 00 f0 0f c1 43 0c 3b 43 08").to("0f 83", "done");
        k.hex("48 8b 54 c3 10 48 8b 0b").go("e8", job).to("e9", "more");
        k.label("done").hex("33 c0 48 83 c4 20 5b c3");
    })?;
    Ok(vec![
        // mov rbx, rax; mov [rbp-60], rax
        Site { off: enter, old: vec![0x48, 0x8b, 0xd8, 0x48, 0x89, 0x45, 0xa0], new: jump(im, enter, k.at, 7) },
        k.site(im)?,
    ])
}

/// The boot: (r14 = rdx, rsi = the app), the crash guard, then the file system,
/// made with the app's list of cores for loading; then content.kspkg.
fn boot(d: &[u8], im: &Image) -> Result<usize, String> {
    let f = only(d, im, "4c 8b f2 48 8b f1 48 8b d1 48 8d 4d 80 e8 ?4 90 ?? ?? ?? ?? ?? ?? ?? ?? ?? ?? ?? e8 ?4 90 45 33 c0 48 8d 15 ?4", "the boot")?;
    if im.text(d, im.rel(d, f + 42)) != b"content.kspkg" {
        return Err("the boot: another package".into());
    }
    Ok(f)
}

/// "Set the threads" of a pool: end them all, start others. Ending them waits
/// for what they are doing: two seconds at the first load, where the digests
/// for the online check are being computed. So: as many threads as there are
/// already? Nothing to do. More? Only the new ones are started.
fn threads(d: &[u8], im: &Image) -> Result<Vec<Site>, String> {
    let mine = "48 8b 81 50 01 00 00 48 2b 81 48 01 00 00 48 8b 13 4c 8b 43 08 48 d1 e8 0f 84";
    let mut sets = Vec::new();
    for v in every(d, im, "48 89 5c 24 08 57 48 83 ec 20 48 8b da 48 8b f9 e8 ?4 48 8b d3 48 8b cf 48 8b 5c 24 30 48 83 c4 20 5f e9") {
        let mut end = im.rel(d, v + 17);
        let have = im.starts(d, end, mine).then_some(end);
        if have.is_some() {
            end = im.rel(d, im.off(end).ok_or("bad cave")? + 26);
        }
        if ends_threads(d, im, end) {
            sets.push((v + 16, end, im.rel(d, v + 38), have));
        }
    }
    let [(set, end, start, have)] = sets[..] else { return Err(format!("the pool's threads: found {} times", sets.len())) };
    let k = place(d, im, have, |k| {
        // rcx = the pool, its threads (16 bytes each) from +148 to +150; rbx =
        // the new list of cores (8 bytes each). rax = 8 for each thread
        k.hex(mine.trim_end_matches(" 0f 84")).go("0f 84", end);
        // rdx = the first core without a thread, r8 = the end of the list
        k.hex("48 03 d0 49 3b d0").go("0f 87", end).to("0f 84", "leave");
        // start { rdx, r8, r8 }
        k.hex("48 83 ec 38 48 89 54 24 20 4c 89 44 24 28 4c 89 44 24 30 48 8d 54 24 20").go("e8", start).hex("48 83 c4 38");
        // out of the caller too, which would start them all
        k.label("leave").hex("48 83 c4 08 48 8b 5c 24 30 48 83 c4 20 5f c3");
    })?;
    Ok(vec![Site { off: set, old: call(im, set, end), new: call(im, set, k.at) }, k.site(im)?])
}

/// Is this (behind its thunk) the function that ends a pool's threads? It goes
/// through the list of them, +148..+150.
fn ends_threads(d: &[u8], im: &Image, f: u64) -> bool {
    let Some(o) = im.off(f) else { return false };
    let at = if d[o] == 0xe9 { im.off(im.rel(d, o + 1)) } else { Some(o) };
    at.and_then(|o| d.get(o..o + 0x100)).is_some_and(|b| memchr::memmem::find(b, b"\x48\x8b\x9f\x48\x01\0\0\x48\x8b\xb7\x50\x01\0\0").is_some())
}

/// `threads` as ACECM had it first, only to take it out: it also gave the
/// loading threads the cores of the render threads from the beginning. With
/// `pipelines` beside them that made the start longer: loading threads without
/// work ask for some all the time, and the many of them got in the way of the
/// few that had some (the cars' data took 4 to 10 s, not 3).
fn old_threads(d: &[u8], im: &Image) -> Result<Vec<Site>, String> {
    let f = boot(d, im)?;
    let (enter, make) = (f + 19, im.rel(d, f + 31));
    // where the file system goes, [rbp+x]: the reading of content.kspkg next
    // to it names it too
    let l = only(d, im, "48 8d 55 28 48 8d 8d ?4 e8 ?4 90 48 8d 4d 28 e8 ?4 48 8d 45 28", "the first package")?;
    if !(f..f + 0xc0).contains(&l) {
        return Err("the first package: elsewhere".into());
    }
    let fs = &d[l + 7..l + 11];
    // "set the threads" of a pool: end them all, start others
    let old = "48 8b 81 50 01 00 00 48 2b 81 48 01 00 00 48 8b 53 08 48 2b 13 48 03 d2 48 3b c2 0f 85";
    let mut sets = Vec::new();
    for v in every(d, im, "48 89 5c 24 08 57 48 83 ec 20 48 8b da 48 8b f9 e8 ?4 48 8b d3 48 8b cf 48 8b 5c 24 30 48 83 c4 20 5f e9") {
        let mut end = im.rel(d, v + 17);
        if im.starts(d, end, old) {
            end = im.rel(d, im.off(end).ok_or("bad cave")? + 29);
        }
        if ends_threads(d, im, end) {
            sets.push((v + 16, end));
        }
    }
    let [(set, end)] = sets[..] else { return Err(format!("the pool's threads: found {} times", sets.len())) };
    let k = place(d, im, jumps(d, im, enter), |k| {
        // a list of cores (8 bytes each, at most 60) on the stack, r8..r9
        k.hex("48 81 ec 40 02 00 00 4c 8d 44 24 40 4d 8b c8");
        // the loading ones, app+78..+80
        k.hex("48 8b 46 78 4c 8b 96 80 00 00 00");
        k.label("loading").hex("49 3b c2").to("0f 83", "render");
        k.hex("4c 8b 18 4d 89 19 48 83 c0 08 49 83 c1 08");
        k.hex("48 8d 94 24 00 02 00 00 4c 3b ca").to("0f 82", "loading");
        // the render ones but the first, app+48..+50
        k.label("render").hex("48 8b 46 48 4c 8b 56 50 48 83 c0 08");
        k.label("next").hex("49 3b c2").to("0f 83", "all").hex("48 8d 94 24 20 02 00 00 4c 3b ca").to("0f 83", "all");
        k.hex("4c 8b 18 4d 89 19 48 83 c0 08 49 83 c1 08").to("e9", "next");
        // make the file system with { begin, end, end }
        k.label("all").hex("4c 89 44 24 20 4c 89 4c 24 28 4c 89 4c 24 30 48 8d 54 24 20 48 8d 8d").put(fs);
        k.go("e8", make).hex("48 81 c4 40 02 00 00").go("e9", im.at(f + 35));

        // rcx = the pool, rbx = the new list. As many threads (16 bytes each)
        // as cores (8)? Then leave the caller too: nothing to do.
        k.label("set").hex(old.trim_end_matches(" 0f 85")).go("0f 85", end);
        k.hex("48 83 c4 08 48 8b 5c 24 30 48 83 c4 20 5f c3");
    })?;
    // lea rdx, [rsi+78]; lea rcx, [rbp+x]
    let was = [&[0x48, 0x8d, 0x56, 0x78, 0x48, 0x8d, 0x8d], fs].concat();
    Ok(vec![
        Site { off: enter, old: was, new: jump(im, enter, k.at, 11) },
        Site { off: set, old: call(im, set, end), new: call(im, set, k.addr("set")) },
        k.site(im)?,
    ])
}

/// Streamline's start beside the reading of the packages.
fn early(d: &[u8], im: &Image) -> Result<Vec<Site>, String> {
    // inside its start: the flags, the features (DLSS, Reflex, PCL, ..), the id
    let a = only(d, im, "48 c7 45 c8 85 00 00 00 48 8d 05 ?4 48 89 45 d0 c7 45 d8 ?? 00 00 00 48 c7 45 dc 99 db 26 06", "the Streamline start")?;
    // the boot calls the crash guard; the window, being made, starts Streamline
    let guard = boot(d, im)? + 13;
    let window = only(d, im, "48 89 35 ?4 b2 01 48 8b ce e8 ?4 33 c9 ff 15 ?4", "the call of the Streamline start")? + 12;
    let (mut crash, mut start, mut have) = (im.rel(d, guard + 1), im.rel(d, window + 1), None);
    let mine = "48 83 ec 38 e8 ?4 48 89 44 24 30 33 c0 33 c9 33 d2 4c 8d 05";
    if im.starts(d, crash, mine) {
        let o = im.off(crash).ok_or("bad cave")?;
        let t = im.off(im.rel(d, o + shape(mine).len())).filter(|t| t + 26 <= d.len()).ok_or("bad cave")?;
        have = Some(crash);
        (crash, start) = (im.rel(d, o + 5), im.rel(d, t + 22));
    }
    let real = im.off(start).map(|o| if d[o] == 0xe9 { im.rel(d, o + 1) } else { start }).unwrap_or(0);
    if !(real..real + 0x1800).contains(&im.at(a)) {
        return Err("the Streamline start: not that one".into());
    }
    let (thread, wait, close) = (im.import(d, "_beginthreadex")?, im.import(d, "WaitForSingleObject")?, im.import(d, "CloseHandle")?);
    // a stand-in for the window, of which the start uses [0] = started, +10 =
    // the error (a string), +90 = the dll; and the thread
    let (stand, handle) = (im.spare.0, im.spare.0 + 0x100);
    if handle + 8 > im.spare.1 {
        return Err("no room for data".into());
    }
    let k = place(d, im, have, |k| {
        // instead of the crash guard: that, then _beginthreadex(0, 0, thread, 0, 0, 0)
        k.hex("48 83 ec 38").go("e8", crash).hex("48 89 44 24 30 33 c0 33 c9 33 d2").to("4c 8d 05", "thread");
        k.hex("45 33 c9 48 89 44 24 20 48 89 44 24 28").go("ff 15", thread).go("48 89 05", handle);
        k.hex("48 8b 44 24 30 48 83 c4 38 c3");

        // start(stand-in, 1); an empty string has room for 15
        k.label("thread").hex("48 83 ec 28").go("48 8d 0d", stand).hex("48 c7 41 28 0f 00 00 00 b2 01").go("e8", start);
        k.hex("33 c0 48 83 c4 28 c3");

        // instead of start(window, 1): wait for the thread, once
        k.label("take").hex("53 48 83 ec 20 48 8b d9").go("48 8b 0d", handle).hex("48 85 c9").to("0f 84", "self");
        k.hex("ba ff ff ff ff").go("ff 15", wait).go("48 8b 0d", handle).go("ff 15", close).hex("33 c0").go("48 89 05", handle);
        // started: into the window with it. Not: start it here, as ever
        k.go("48 8d 05", stand).hex("80 38 00").to("0f 84", "self");
        k.hex("c6 03 01 48 8b 80 90 00 00 00 48 89 83 90 00 00 00 33 c0 b0 01 48 83 c4 20 5b c3");
        k.label("self").hex("b2 01 48 8b cb").go("e8", start).hex("48 83 c4 20 5b c3");
    })?;
    Ok(vec![
        Site { off: guard, old: call(im, guard, crash), new: call(im, guard, k.at) },
        Site { off: window, old: call(im, window, start), new: call(im, window, k.addr("take")) },
        k.site(im)?,
    ])
}

/// The cache for the game's pipelines (gamedll/): the boot loads our library
/// from beside the exe, and that does the rest by itself. Is it not there, the
/// game starts as ever.
fn kept(d: &[u8], im: &Image) -> Result<Vec<Site>, String> {
    // the second call of the boot, with two arguments
    let at = boot(d, im)? + 30;
    if d.get(at) != Some(&0xe8) {
        return Err("the boot: other calls".into());
    }
    let load = im.import(d, "LoadLibraryA")?;
    let (mut real, mut have) = (im.rel(d, at + 1), None);
    let mine = "48 83 ec 38 48 89 4c 24 20 48 89 54 24 28 48 8d 0d ?4 ff 15 ?4 48 8b 4c 24 20 48 8b 54 24 28 48 83 c4 38 e9";
    if im.starts(d, real, mine) {
        let o = im.off(real).ok_or("bad cave")?;
        have = Some(real);
        real = im.rel(d, o + shape(mine).len());
    }
    let k = place(d, im, have, |k| {
        k.hex("48 83 ec 38 48 89 4c 24 20 48 89 54 24 28").to("48 8d 0d", "name").go("ff 15", load);
        k.hex("48 8b 4c 24 20 48 8b 54 24 28 48 83 c4 38").go("e9", real);
        k.label("name").put(HELPER.as_bytes()).put(&[0]);
    })?;
    Ok(vec![Site { off: at, old: call(im, at, real), new: call(im, at, k.at) }, k.site(im)?])
}

/// The library of `kept`, and its name in the game's folder.
const HELPER: &str = "acecm_start.dll";
const HELPER_BYTES: &[u8] = include_bytes!("../../tools/acecm_start.dll");

/// Lay it beside the game's exe, or take it away. The game does without it.
fn helper(exe: &str, on: bool) {
    let Some(at) = Path::new(exe).parent().map(|d| d.join(HELPER)) else { return };
    let r = match (on, std::fs::read(&at)) {
        (true, Ok(b)) if b == HELPER_BYTES => return,
        (true, _) => crate::safefs::write_atomic(&at, HELPER_BYTES),
        (false, Err(_)) => return,
        (false, Ok(_)) => std::fs::remove_file(&at),
    };
    if let Err(e) = r {
        crate::logs::warn(format!("{}: {e}", at.display()));
    }
}

/// Where the parts keep what they must remember, in the spare zeroes: `early`
/// has 0 to 108, `live` 200 to 280.
const SOUNDS_FLAG: u64 = 0x110;
const CARS_DATA: u64 = 0x120;

/// The names of the mod cars' sounds: FMOD lets the game wait 21 ms for every
/// car's list, one after the other. Now it is told not to wait, and after the
/// last car the game waits for all of them at once; then each gets its id and
/// its names from the game's own functions, in the same order.
fn sounds(d: &[u8], im: &Image) -> Result<Vec<Site>, String> {
    // the loader of a bank (audio, &path, ..) calls loadBankMemory(system,
    // bytes, length, copy them, flags = 0, &entry.bank), and at its end has the
    // names of the bank read (audio, bank)
    let fmod = only(d, im, "48 8d 7e 30 48 89 7c 24 28 c7 44 24 20 00 00 00 00 45 33 c9 45 8b c5 48 8b d3 49 8b 4f 78 e8 ?4 48 8d 5e 38 85 c0", "the bank loader")? + 30;
    let names = only(d, im, "48 8b 17 49 8b cf e8 ?4 8b 03 e9 ?4", "the bank's names")? + 6;
    if !(fmod..fmod + 0x300).contains(&names) {
        return Err("the bank's names: elsewhere".into());
    }
    let names = im.rel(d, names + 1);
    // the loop over the cars' sfx/master_bank.strings.bank, and the bank after it
    let each = only(d, im, "48 8d 4c 24 70 e8 ?4 c5 f8 10 00 c5 f8 11 85 ?4 4c 8d 8d ?4 45 33 c0 48 8d 95 ?4 49 8b cf e8 ?4 90 48 8d 8d ?4 e8 ?4 90 48 8d 8d ?4 e8 ?4 90 48 8d 8d ?4 e8 ?4 48 83 c3 20 48 3b df", "the loop over the sounds")? + 42;
    let next = memchr::memmem::find(&d[each..each + 0x140], b"\x45\x33\xc0\x48\x8d\x15").map(|i| each + i).filter(|o| im.text(d, im.rel(d, o + 6)) == b"content/sfx/master_bank.bank")
        .ok_or("the bank after the cars' ones: another")?;
    let last = memchr::memmem::find(&d[next..next + 0x40], b"\x49\x8b\xcf\xe8").map(|i| next + i + 3).ok_or("the bank after the cars' ones: other code")?;
    let (mut load, mut real) = (im.rel(d, each + 1), im.rel(d, fmod + 1));
    let mine = "48 8d 05 ?4 c6 00 01 e9";
    let have = im.starts(d, load, mine).then_some(load);
    if let Some(o) = have.and_then(|h| im.off(h)) {
        load = im.rel(d, o + 11);
        real = im.rel(d, o + 36);
    } else if im.rel(d, last + 1) != load {
        return Err("the bank after the cars' ones: another loader".into());
    }
    if !im.off(im.call(d, each + 1)).is_some_and(|o| have.is_some() || (o..o + 0x1000).contains(&fmod)) {
        return Err("the loop over the sounds: another loader".into());
    }
    let flag = im.spare.0 + SOUNDS_FLAG;
    if flag + 1 > im.spare.1 {
        return Err("no room for data".into());
    }
    let (flush, state, id) = (im.import(d, "?flushCommands@System@Studio@FMOD@@QEAA?AW4FMOD_RESULT@@XZ")?,
        im.import(d, "?getLoadingState@Bank@Studio@FMOD@@QEBA?AW4FMOD_RESULT@@PEAW4FMOD_STUDIO_LOADING_STATE@@@Z")?,
        im.import(d, "?getID@Bank@Studio@FMOD@@QEBA?AW4FMOD_RESULT@@PEAUFMOD_GUID@@@Z")?);
    let (samples, unload, sleep) = (im.import(d, "?loadSampleData@Bank@Studio@FMOD@@QEAA?AW4FMOD_RESULT@@XZ")?,
        im.import(d, "?unload@Bank@Studio@FMOD@@QEAA?AW4FMOD_RESULT@@XZ")?, im.import(d, "Sleep")?);
    let k = place(d, im, have, |k| {
        // a car's bank: note it, and on to the loader. (No frame of its own
        // here, so that an error of the game's finds its way)
        k.go("48 8d 05", flag).hex("c6 00 01").go("e9", load);
        // ... which says so to FMOD: flags = 1, do not wait
        k.label("fmod").go("48 8d 05", flag).hex("80 38 00 74 08 c7 44 24 28 01 00 00 00").go("e9", real);

        // the bank after them (rcx = audio, rdx, r8, r9): first wait until FMOD
        // has done all it was told
        k.label("all").hex("48 83 ec 78 48 89 4c 24 38 48 89 54 24 40 4c 89 44 24 48 4c 89 4c 24 50 48 89 5c 24 58 48 89 74 24 60");
        k.go("48 8d 05", flag).hex("c6 00 00 48 8b 49 78").go("ff 15", flush);
        // the list of banks, audio+130: next, .., +30 id, +40 bank, +48 state
        k.hex("48 8b 44 24 38 48 8b b0 30 01 00 00 48 8b 1e");
        k.label("bank").hex("48 3b de").to("0f 84", "end");
        // "loaded", but without its id: one of ours
        k.hex("83 7b 48 02").to("0f 85", "next").hex("48 8b 43 30 48 0b 43 38").to("0f 85", "next");
        k.label("wait").hex("c7 44 24 30 02 00 00 00 48 8d 54 24 30 48 8b 4b 40").go("ff 15", state).hex("85 c0").to("0f 85", "broken");
        k.hex("83 7c 24 30 02").to("0f 85", "ready").hex("b9 01 00 00 00").go("ff 15", sleep).to("e9", "wait");
        // its id, its samples (a list of names has none), its names, as the loader does it
        k.label("ready").hex("83 7c 24 30 03").to("0f 85", "broken");
        k.hex("48 8d 53 30 48 8b 4b 40").go("ff 15", id).hex("48 8b 4b 40").go("ff 15", samples);
        k.hex("48 8b 4c 24 38 48 8b 53 40").go("e8", names).to("e9", "next");
        // broken: FMOD forgets it, and state 4, as the loader says it
        k.label("broken").hex("48 8b 4b 40").go("ff 15", unload).hex("c7 43 48 04 00 00 00 48 c7 43 40 00 00 00 00");
        k.label("next").hex("48 8b 1b").to("e9", "bank");
        k.label("end").hex("48 8b 4c 24 38 48 8b 54 24 40 4c 8b 44 24 48 4c 8b 4c 24 50 48 8b 5c 24 58 48 8b 74 24 60 48 83 c4 78").go("e9", load);
    })?;
    Ok(vec![
        Site { off: each, old: call(im, each, load), new: call(im, each, k.at) },
        Site { off: fmod, old: call(im, fmod, real), new: call(im, fmod, k.addr("fmod")) },
        Site { off: last, old: call(im, last, load), new: call(im, last, k.addr("all")) },
        k.site(im)?,
    ])
}

/// The cars' data: the game looks for all files of all cars and gives them to
/// the loading threads; only the looking stands in the way of the start. It
/// goes to a thread of its own, and the start goes on with the sound. It waits
/// for that thread before the first frame: what comes there asks whether the
/// loading threads are done with the list, and must see all of it. (Reading a
/// file is the loading threads' work, as before: an error there is kept in the
/// list. An error in the looking itself ends the start, as it always did.)
fn cars(d: &[u8], im: &Image) -> Result<Vec<Site>, String> {
    // look(list, files, &folder); the folder "content\cars" was made before it
    let look = only(d, im, "48 8d 15 ?4 48 8d 8d ?4 e8 ?4 90 48 8b 96 b8 12 00 00 4c 8d 85 ?4 48 8b 12 48 8b cb e8 ?4 90 48 8d 8d ?4 e8 ?4", "the cars' data")?;
    if im.text(d, im.rel(d, look + 3)) != b"content\\cars" {
        return Err("the cars' data: another folder".into());
    }
    let look = look + 40;
    // the game's client: made by the function with that call, then run
    let made = only(d, im, "48 8d 8d ?4 e8 ?4 ?? ?? ?? ?? ?? ?? ?? ?? 48 89 44 24 50 c6 44 24 60 00 44 89 7c 24 64 48 8d 05 ?4 48 89 44 24 58", "the end of the boot")?;
    let boot = im.call(d, made + 8);
    if !(boot..boot + 0x2000).contains(&im.at(look)) {
        return Err("the end of the boot: another one".into());
    }
    let done = made + 12;
    let mine = "48 83 ec 38 4c 8d 15 ?4 49 89 0a";
    let mut real = im.rel(d, look + 1);
    let have = im.starts(d, real, mine).then_some(real);
    let (thread, wait, close) = (im.import(d, "_beginthreadex")?, im.import(d, "WaitForSingleObject")?, im.import(d, "CloseHandle")?);
    if let Some(o) = have.and_then(|h| im.off(h)) {
        // (its last bytes: call look; xor eax, eax; add rsp, 28; ret)
        let t = o + CARS_CALL;
        real = im.rel(d, t);
    }
    let (block, handle) = (im.spare.0 + CARS_DATA, im.spare.0 + CARS_DATA + 0x30);
    if handle + 8 > im.spare.1 {
        return Err("no room for data".into());
    }
    let lea = [&[0x90, 0x48, 0x8d, 0x85], &d[made + 3..made + 7]].concat();
    let k = place(d, im, have, |k| {
        // the block: list, files, the folder (a string of 32 bytes: 16, its
        // length, its room)
        k.hex("48 83 ec 38").go("4c 8d 15", block).hex("49 89 0a 49 89 52 08 48 89 4c 24 40 48 89 54 24 48 4c 89 44 24 50");
        k.hex("c4 c1 78 10 00 c4 c1 78 10 48 10 c4 c1 78 11 42 10 c4 c1 78 11 4a 20");
        // _beginthreadex(0, 0, thread, 0, 0, 0)
        k.hex("33 c9 33 d2").to("4c 8d 05", "thread").hex("45 33 c9 48 89 4c 24 20 48 89 4c 24 28").go("ff 15", thread).go("48 89 05", handle);
        k.hex("48 8b 4c 24 40 48 8b 54 24 48 4c 8b 44 24 50 48 83 c4 38 48 85 c0").to("0f 84", "here");
        // the folder belongs to the thread: the caller's is empty now
        k.hex("33 c0 66 41 89 00 49 89 40 10 49 c7 40 18 07 00 00 00 c3");
        k.label("here").go("e9", real);

        // after the boot, in its caller: wait, once
        k.label("done").go("48 8b 0d", handle).hex("48 85 c9").to("0f 84", "go");
        k.hex("ba ff ff ff ff").go("ff 15", wait).go("48 8b 0d", handle).go("ff 15", close).hex("33 c0").go("48 89 05", handle);
        k.label("go").put(&lea).go("e9", im.at(done + 8));

        k.label("thread").hex("48 83 ec 28").go("48 8d 05", block).hex("48 8b 08 48 8b 50 08 4c 8d 40 10");
        k.go("e8", real).hex("33 c0 48 83 c4 28 c3");
    })?;
    if k.b.len() != CARS_CALL + 4 + 7 {
        return Err("the cars' data: a mistake in the new code".into());
    }
    Ok(vec![
        Site { off: look, old: call(im, look, real), new: call(im, look, k.at) },
        Site { off: done, old: lea.clone(), new: jump(im, done, k.addr("done"), 8) },
        k.site(im)?,
    ])
}
/// Where in that code the address of the game's function stands.
const CARS_CALL: usize = 230;

/// The code of `live` as live/make.py built it: five u32 (its length, its entry,
/// its data block, how many unwind entries, how many fixes), those, the code.
const LIVE: &[u8] = include_bytes!("../live/live.bin");
/// Before it, in the exe: this, a version, the length of it all, how many
/// unwind entries. An ACECM with other code takes this one out by it. ⚠ The
/// places of the jumps (JUMPS) must stay where they are for that.
const LIVE_HEAD: &[u8] = b"ACECMcar";
const LIVE_VERSION: u32 = 5; // ⚠ one more with every new live.bin
const LIVE_CODE: u64 = 0x120;
/// "every frame", then the four readers; each: where, and its jump at the end.
const JUMPS: [(u64, u64); 5] = [(0x20, 53), (0x60, 14), (0x80, 14), (0xa0, 14), (0xc0, 14)];
const SYNC: u64 = 0xe0;
const CLOSE: u64 = 0x100;

/// What stands at `off`, as u32.
fn num(d: &[u8], off: usize) -> u32 {
    d.get(off..off + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()))
}

/// The code of `live` that is in the exe: where, its version, its length and
/// how many unwind entries it has.
fn live_in(d: &[u8], im: &Image) -> Option<(u64, u32, usize, usize)> {
    let f = only(d, im, FRAME, "").ok()?;
    let base = im.call(d, f + 13).checked_sub(JUMPS[0].0)?;
    let o = im.off(base)?;
    let (len, n) = (num(d, o + 12) as usize, num(d, o + 16) as usize);
    (d.get(o..o + 8)? == LIVE_HEAD && (LIVE_CODE as usize..0x20000).contains(&len) && n < 256 && o + len <= d.len())
        .then(|| (base, num(d, o + 8), len, n))
}

const FRAME: &str = "4c 8d 45 b0 48 8d 54 24 58 49 8b ce e8 ?4 49 8b 86 ?4 48 85 c0 74 24 48 83 b8 ?4 00 74 1a";

/// A car can be added while the game runs: liveadd.rs asks through a block of
/// shared memory, the code in live/ does it. Every frame goes through that
/// code first (it looks once a second whether the block is there), and the
/// five places that read the lists of packages and files take the newest
/// lists, once there are any.
///
/// And one slip of the game's is put right, which only shows with it: at the
/// end DirectStorage lets go of its open packages, one place for each package
/// there is, without looking whether it was ever opened. At a start each one
/// is; one that was added and not used (or refused by the game itself, which
/// keeps its number) is not: the game crashed when it was closed.
fn live(d: &[u8], im: &Image) -> Result<Vec<Site>, String> {
    let have = live_in(d, im);
    if have.is_some_and(|h| h.1 != LIVE_VERSION) {
        return Err("adding cars: it is there as another ACECM made it".into());
    }
    live_sites(d, im, have, false)
}

/// `as_is`: with the code that is in the exe, whatever made it.
fn live_sites(d: &[u8], im: &Image, have: Option<(u64, u32, usize, usize)>, as_is: bool) -> Result<Vec<Site>, String> {
    let find = |s: &str, what: &str| only(d, im, s, what);
    let near = |a: u64, f: u64, n: u64| (f..f + n).contains(&a);
    // ---- the start's own steps, in the big function of the game's client
    let a = find("49 8b 8e ?4 e8 ?4 0f b6 d8 c5 f9 ef c0 c5 fa 7f 45 80 b9 68 00 00 00", "the table of presets")?;
    let b = find("84 db 75 05 40 84 ff 74 0c 49 8b 8e ?4 e8 ?4 49 8b 8e ?4 48 8b 09 e8 ?4 49 8b 96 ?4 4d 89 a6 ?4 48 85 d2 74 0d", "the start's last steps")?;
    let f = find(FRAME, "the frame")?;
    if !(a..a + 0x100).contains(&b) || !(b..b + 0x1000).contains(&f) {
        return Err("the start's last steps: elsewhere".into());
    }
    let (content, registry, ids, digests) = (num(d, a + 3), im.call(d, a + 8), im.call(d, b + 17), im.call(d, b + 32));
    let (starting, world, frame_thunk) = (num(d, b + 39), num(d, f + 20), im.rel(d, f + 13));
    if [num(d, b + 12), num(d, b + 24)] != [content; 2] || num(d, b + 46) != starting {
        return Err("the start's last steps: another content".into());
    }
    // ---- places in the client
    let c = find("48 89 4c 24 70 33 ff 48 8b 81 ?4 48 85 c0 0f 84 ?4 c5 f9 57 c0", "the frame's function")?;
    let coming = num(d, c + 10);
    let b = find("44 38 b9 ?4 0f 84 ?4 44 88 b9 ?4 48 8b 89 ?4 48 8b 89", "the loading boost")?;
    let boost = num(d, b + 3);
    let s = find("4d 8d b7 ?4 48 8b cb 48 85 c0 48 0f 45 c8 49 8b d6 48 8b 49 20 e8", "the scene's name")?;
    let scene = num(d, s + 3);
    let q = find("49 8b 8f ?4 e8 ?4 49 8b 8f ?4 e8 ?4 49 8b 8f ?4 e8 ?4 48 8b 47 38 48 85 c0", "the sound")?;
    let audio = num(d, q + 3);
    if num(d, b + 16) != boost || [num(d, q + 15), num(d, q + 27)] != [audio; 2] || !(s..s + 0x400).contains(&q)
        || coming != world + 8 || audio + 16 != content || [content, starting, boost, scene, world].iter().any(|o| !(0x800..0x8000).contains(o)) {
        return Err("the game's client: laid out otherwise".into());
    }
    // ---- what makes the tables
    let twice = |s: &str, what: &str, first: usize, second: usize| {
        let o = find(s, what)?;
        let f = im.rel(d, o + first);
        if f == im.rel(d, o + second) { Ok(f) } else { Err(format!("{what}: two functions")) }
    };
    let brands = twice("49 8b ce 84 c0 75 0a 33 d2 e8 ?4 49 8b ce b2 01 e8 ?4 90", "the brands", 10, 20)?;
    let cars = twice("48 8b cf 84 c0 75 0a 33 d2 e8 ?4 48 8b cf b2 01 e8 ?4", "the cars", 10, 20)?;
    let inside = |s: &str, what: &str, f: u64, n: u64| {
        let o = find(s, what)?;
        if near(im.at(o), f, n) { Ok(o) } else { Err(format!("{what}: elsewhere")) }
    };
    inside("44 0f b6 fa 88 54 24 31 48 8b f9 48 89 4d b0 45 33 f6 45 8b e6 44 89 74 24 34", "the brands' function", brands, 0x80)?;
    inside("88 54 24 31 48 8b f9 48 89 4c 24 70 33 f6 44 8b e6 89 74 24 40", "the cars' function", cars, 0x80)?;
    let n = every(d, im, "48 b8 84 f6 12 da 4b 68 2f 01 48 39 05 ?4 0f 84 ?4 48 8d 05 ?4").into_iter().find(|o| near(im.at(*o), cars, 0x2000)).ok_or("the number of cars: not found")?;
    let n_cars = im.rel(d, n + 13);
    if im.rel(d, n + 26) != n_cars - 8 {
        return Err("the number of cars: not that of the table".into());
    }
    let n_presets = im.rel(d, inside("33 f6 44 8b e6 89 74 24 50 48 39 35 ?4 74 07 32 c0 e9", "the table of presets' function", registry, 0x80)? + 12);
    let get = find("40 53 48 83 ec 30 48 8b 1d ?4 48 85 db 74 64 80 3d ?4 00 74 09 80 bb b8 00 00 00 00 75 52 48 c7 05 ?4 00 00 00 00", "the digests")?;
    let g = inside("48 8b d9 48 8b 05 ?4 48 85 c0 74 19 80 3d ?4 00 74 09 80 b8 b8 00 00 00 00 75 07 32 c0 e9", "the digests' function", digests, 0x40)?;
    if im.rel(d, g + 6) != im.rel(d, get + 9) {
        return Err("the digests: not the same ones".into());
    }
    let bank = every(d, im, "45 33 c0 48 8d 15 ?4 48 8d 8d ?4 e8 ?4 90 c5 f8 11 b5 ?4 4c 8d 8d ?4 45 33 c0 48 8d 95 ?4 49 8b cf e8 ?4 90").into_iter()
        .find(|o| im.text(d, im.rel(d, o + 6)) == b"content/sfx/master_bank.strings.bank").ok_or("the names of the sounds: not found")?;
    let bank = im.call(d, bank + 52);
    // ---- the tables of tracks: the content's start calls their loaders
    let alloc = im.call(d, a + 30);
    let t = find("84 c0 75 38 48 8b cb e8 ?4 48 8b cb e8 ?4 48 8b cb e8 ?4 48 8b cb e8 ?4 48 8b cb e8 ?4 48 8b cb e8 ?4 48 8b cb e8 ?4 48 8b cb e8 ?4 48 8b cb e8 ?4 48 8b cb e8 ?4", "the content's start")?;
    let (new_tracks, new_containers) = (im.rel(d, t + 8), im.rel(d, t + 24));
    let o = every(d, im, "48 8b 1d ?4 4c 8b 43 08 48 8d 05 ?4 48 8b d0 48 8b c8 e8 ?4 48 89 5b 08 48 89 1b 48 89 5b 10 45 33 f6 4c 89 35 ?4").into_iter()
        .find(|o| near(im.at(*o), new_tracks, 0x60)).ok_or("the loader of the tracks: other code")?;
    let tracks = im.rel(d, o + 3);
    let containers = every(d, im, "48 8b 1d ?4 4c 8b 43 08 48 8d 15 ?4 48 8d 0d ?4 e8 ?4 48 89 5b 08 48 89 1b 48 89 5b 10 45 33 ed 4c 89 2d ?4").into_iter()
        .find(|o| near(im.at(*o), new_containers, 0x80)).map(|o| im.rel(d, o + 3)).ok_or("the loader of the containers: other code")?;
    let makes = |f: u64, node: u8, more: u8| {
        let b = &[0xb9, node, more, 0, 0, 0xe8];
        im.off(f).and_then(|o| d.get(o..o + 0x1000)).is_some_and(|d| memchr::memmem::find(d, b).is_some())
    };
    if im.rel(d, o + 14) != tracks || im.rel(d, o + 46) != tracks + 8 || !makes(new_tracks, 0x98, 0) || !makes(new_containers, 0x28, 1) {
        return Err("the tables of tracks: laid out otherwise".into());
    }
    // ---- free roam: its places to start from (read by the content's start,
    // tenth), and the name of its map, which the start of one writes into the
    // season it loads
    let new_places = im.rel(d, t + 80);
    let o = every(d, im, "48 8b 3d ?4 48 8b 1d ?4 48 3b df 74 26").into_iter()
        .find(|o| near(im.at(*o), new_places, 0x80)).ok_or("the places of free roam: other code")?;
    let p = inside("48 8b 15 ?4 48 3b 15 ?4 74 36 48 8b 45 10 48 89 02", "all the places of free roam", new_places, 0x400)?;
    let places = im.rel(d, o + 10);
    let o1 = find("48 8d 15 ?4 48 8d 48 10 e8 ?4 eb 2b 48 8d 05 ?4 48 3b c8 74 1f 48 8b d0 48 83 3d ?4 0f 48 0f 47 15 ?4 4c 8b 05 ?4", "the map of free roam")?;
    let roam_map = im.rel(d, o1 + 3);
    let text = im.off(roam_map).ok_or("the map of free roam: elsewhere")?;
    if [im.rel(d, o + 3), im.rel(d, p + 3), im.rel(d, p + 10)] != [places + 8, places + 32, places + 40]
        || [im.rel(d, o1 + 21), im.rel(d, o1 + 36) + 1, im.rel(d, o1 + 45), im.rel(d, o1 + 52)] != [roam_map, roam_map + 24, roam_map, roam_map + 16]
        || [num(d, text + 16), num(d, text + 24)] != ["Eifel".len() as u32, 15] {
        return Err("free roam: laid out otherwise".into());
    }
    // ---- the page for a session of one's own keeps lists of the tracks: made
    // in a loop over 14 modes, when the page's object is
    let o = find("49 83 c0 28 49 8b 46 10 48 8b 48 30 8b d3 48 8b 09 e8 ?4 ff c3 83 fb 0d 0f 8e ?4", "the page's lists of tracks")?;
    let track_list = im.call(d, o + 18);
    find("41 8b 46 50 89 44 24 60 49 8d 8e c0 01 00 00 48 8d 54 24 60 e8 ?4 48 8b 70 08 48 8b 18", "the page's answer with its tracks")?;
    let class = find("48 8d 05 ?4 49 89 06 41 c6 46 20 00 49 8d 4e 28 e8 ?4 90 49 8d 4e 60 e8", "the page's object")?;
    let page_class = im.rel(d, class + 3);
    let p = find("e8 ?4 90 49 8b 9e ?4 49 89 86 ?4 48 85 db 74 15 48 8b cb e8 ?4 ba e0 01 00 00 48 8b cb e8 ?4", "the page's place")?;
    let made = im.call(d, p + 1);
    let u = every(d, im, "e8 ?4 eb 03 49 8b c7 49 8b 9e ?4 49 89 86 ?4 48 85 db 74 15 48 8b cb e8 ?4 ba ?4 48 8b cb e8 ?4").into_iter()
        .find(|u| near(im.at(p), im.call(d, u + 1), 0x3000)).ok_or("the UI's place: not found")?;
    let k = find("4c 89 be ?4 4c 8b c3 48 8b d7 48 8d 8e b0 00 00 00 e8 ?4 90", "the UI's owner")?;
    let (page, ui, core) = (num(d, p + 9), num(d, u + 13), num(d, k + 3));
    if num(d, p + 16) != page || num(d, u + 20) != ui || !near(im.at(class), made, 0x100) || !near(im.at(o), made, 0x1000) || [page, ui, core].iter().any(|v| *v >= 0x2000) {
        return Err("the page's lists of tracks: laid out otherwise".into());
    }
    // ---- the packages: who reads one, and the object with the lists
    let tail = find("48 8b 0f 4c 8b c2 4c 2b c1 49 c1 f8 06 45 33 c9 e8 ?4 49 8b 97 78 07 00 00 49 8b 8f 70 07 00 00 4c 8b c2 4c 2b c1 49 c1 f8 06 45 33 c9 e8 ?4 90", "the package sort")?;
    let sort = im.call(d, tail + 17);
    let l = find("48 8b d3 48 8d 8d ?4 e8 ?4 48 83 c3 20 48 3b df 75 e8 48 8b 7c 24 ?? 48 8b 5c 24 ?? ?? ?? ?? ?? ?? 48 3b df 74 1a", "the package loop")?;
    let reader = im.call(d, l + 11);
    inside("49 8d 9f 28 07 00 00 48 8b 43 08 48 3b 43 10 74 12", "the package reader", reader, 0x100)?;
    let p = find("4c 89 be 70 01 00 00 4c 89 be 78 01 00 00 4c 89 be 80 01 00 00 48 8d be 88 01 00 00", "the loading threads' counters")?;
    // (its last member, the key of the tables, is the end of the object)
    let e = find("4c 89 be 80 07 00 00 48 8d 87 00 04 00 00 48 3b f8 74 0c c6 07 00 48 83 ef 80 48 3b f8 75 f4 48 b8 c1 35 11 7d a9 21 97 9f 48 89 86 90 07 00 00", "the file system")?;
    if !(p..p + 0x400).contains(&e) {
        return Err("the file system: laid out otherwise".into());
    }
    // ---- who reads the lists: each through one `jmp` of the linker's
    let sync = find("49 8b 8c 24 a8 00 00 00 e8 ?4 90 80 bc 24 ?4 00 0f 84 ?4 0f b6 84 24 ?4 3c 01 0f 85 ?4 ?4 ?4 48 63 94 24 ?4 48 8b 88 28 07 00 00 48 8b 80 30 07 00 00 48 2b c1 48 c1 f8 05 48 3b c2", "the reader without DirectStorage")?;
    let folders = inside("48 8b 1f 48 8d 8d ?4 e8 ?4 90 4c 8b c0 48 8d 95 ?4 48 8b cb e8 ?4", "the folders", cars, 0x100)?;
    let files = inside("4c 8d 8d ?4 4d 8b c5 48 8d 95 ?4 48 8b ce e8 ?4 48 8d 4c 24 58", "the files", cars, 0x1000)?;
    let open = find("44 8b 44 24 ?? 49 8b 97 a8 00 00 00 49 8b 0e e8 ?4 48 89 44 24 ??", "the opening of a package")?;
    // the end of DirectStorage: for each open package, rbx..rsi: ->Release()
    let close = find("48 8b 71 38 48 8b 59 30 48 3b de 74 12 ?? ?? ?? ?? ?? ?? ff 50 18 48 83 c3 08 48 3b de 75 ee 48 8b 45 30 48 3b 45 38 74 04", "the closing of the packages")? + 13;
    let mut to = Vec::new(); // (the thunk, the function)
    for (i, t) in [frame_thunk, im.rel(d, sync + 9), im.rel(d, files + 21), im.rel(d, folders + 30), im.rel(d, open + 16)].into_iter().enumerate() {
        let o = im.off(t).filter(|o| d.get(*o) == Some(&0xe9)).ok_or("the readers: not through a jump")?;
        let f = match have {
            Some((base, ..)) => im.off(base + JUMPS[i].0 + JUMPS[i].1).filter(|o| d.get(*o) == Some(&0xe9)).map(|o| im.rel(d, o + 1)).ok_or("the readers: no way back")?,
            None => im.rel(d, o + 1),
        };
        to.push((o, f));
    }
    for (f, uses) in [(to[1].1, 0x740u32), (to[2].1, 0x758), (to[3].1, 0x770)] {
        if !im.off(f).and_then(|o| d.get(o..o + 0x1000)).is_some_and(|b| memchr::memmem::find(b, &uses.to_le_bytes()).is_some()) {
            return Err("the readers: not of these lists".into());
        }
    }
    if !near(im.at(c), to[0].1, 0x80) {
        return Err("the frame's function: another one".into());
    }
    inside("48 8b 9a 30 07 00 00 48 2b 9a 28 07 00 00 48 c1 fb 05 48 8b 41 30 4c 8b 41 38", "the opening's function", to[4].1, 0x80)?;
    // nobody may call one of them past its jump
    let mut calls = [0; 5];
    for i in memchr::memchr2_iter(0xe8, 0xe9, &d[im.raw..im.raw + im.len - 5]) {
        let t = im.rel(d, im.raw + i + 1);
        if let Some(k) = to.iter().position(|x| x.1 == t) {
            calls[k] += 1;
        }
    }
    if calls != [1; 5] {
        return Err("the readers: called from elsewhere too".into());
    }

    // ---- the code
    let [size, entry, home, n, fixes] = std::array::from_fn(|i| num(LIVE, 4 * i) as usize);
    let code = &LIVE[20 + 12 * n + 4 * fixes..];
    let len = if as_is { have.map_or(0, |h| h.2) } else { LIVE_CODE as usize + size };
    let n = if as_is { have.map_or(0, |h| h.3) } else { n };
    let base = match have {
        Some(h) => h.0,
        None => padding(d, im, len)?,
    };
    let state = im.spare.0 + 0x200;
    if state + 0x80 > im.spare.1 {
        return Err("no room for data".into());
    }
    let at = base + LIVE_CODE;
    let mut k = Code::new(base);
    k.put(LIVE_HEAD).put(&LIVE_VERSION.to_le_bytes()).put(&(len as u32).to_le_bytes()).put(&(n as u32).to_le_bytes());
    let pad = |k: &mut Code, to: u64| k.b.resize(to as usize, 0xcc);
    // every frame: keep rcx, rdx, r8, r9
    pad(&mut k, JUMPS[0].0);
    k.hex("48 89 4c 24 08 48 89 54 24 10 4c 89 44 24 18 4c 89 4c 24 20 48 83 ec 28").go("e8", at + entry as u64);
    k.hex("48 83 c4 28 48 8b 4c 24 08 48 8b 54 24 10 4c 8b 44 24 18 4c 8b 4c 24 20").go("e9", to[0].1);
    for i in 1..5 {
        // r10 = the newest lists; there are some? Then those (rcx, rdx)
        pad(&mut k, JUMPS[i].0);
        k.go("4c 8b 15", state).hex(if i < 4 { "4d 85 d2 49 0f 45 ca" } else { "4d 85 d2 49 0f 45 d2" }).go("e9", to[i].1);
    }
    // mov rax, [r12+a8], then the newest lists; back
    pad(&mut k, SYNC);
    k.hex("49 8b 84 24 a8 00 00 00").go("48 8b 0d", state).hex("48 85 c9 48 0f 45 c1").go("e9", im.at(sync + 52));
    // mov rcx, [rbx]; none? the next. mov rax, [rcx]; back
    pad(&mut k, CLOSE);
    k.hex("48 8b 0b 48 85 c9 74 08 48 8b 01").go("e9", im.at(close + 6)).go("e9", im.at(close + 9));
    pad(&mut k, LIVE_CODE);
    k.put(code);
    let rva = (at - im.base) as u32;
    for i in 0..fixes {
        let o = LIVE_CODE as usize + num(LIVE, 20 + 12 * num(LIVE, 12) as usize + 4 * i) as usize;
        let v = num(&k.b, o) + rva;
        k.b[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    let imports = [im.import(d, "_beginthreadex")?, im.import(d, "GetModuleHandleW")?, im.import(d, "GetProcAddress")?];
    let block = [at + home as u64, state, reader, sort, brands, cars, registry, ids, digests, im.at(get), bank, n_cars, n_presets].into_iter()
        .chain(imports).chain([alloc, new_tracks, new_containers, tracks, containers, new_places, places, roam_map, track_list, page_class, core as u64, ui as u64, page as u64]).chain([content, audio, starting, world, coming, boost, scene].map(u64::from));
    for (i, v) in block.enumerate() {
        let o = LIVE_CODE as usize + home + 8 * i;
        k.b[o..o + 8].copy_from_slice(&v.to_le_bytes());
    }
    let here = im.off(base).ok_or("bad cave")?;
    if as_is {
        k.b = d[here..here + len].to_vec();
    }

    // ---- its unwind entries, into the exe's table, which is sorted
    let dir = num(d, 0x3c) as usize + 24 + 112 + 24;
    let (table, bytes) = (im.off(im.base + num(d, dir) as u64).ok_or("the unwind table: not found")?, num(d, dir + 4) as usize);
    let s = im.sections[..im.count].iter().find(|s| s.0 == num(d, dir) as u64).ok_or("the unwind table: elsewhere")?;
    let room = (s.1 as usize).min(s.3);
    let more = 12 * n;
    let (first, end) = ((base - im.base) as u32, (base - im.base) as u32 + len as u32);
    // (sorted by its first number)
    let (mut lo, mut hi) = (0, bytes / 12);
    while lo < hi {
        let m = (lo + hi) / 2;
        if num(d, table + 12 * m) < first { lo = m + 1 } else { hi = m }
    }
    let k0 = table + 12 * lo;
    let was = if have.is_some() { bytes.checked_sub(more).ok_or("the unwind table: too short")? } else { bytes };
    if was + more > room || bytes % 12 != 0 || was < 12 * lo {
        return Err("the unwind table: no room".into());
    }
    let rest = if have.is_some() { &d[k0 + more..table + bytes] } else { &d[k0..table + bytes] };
    let mine: Vec<u8> = if as_is {
        d[k0..k0 + more].to_vec()
    } else {
        (0..3 * n).flat_map(|i| (num(LIVE, 20 + 4 * i) + rva).to_le_bytes()).collect()
    };
    if (0..n).any(|i| { let b = u32::from_le_bytes(mine[12 * i..12 * i + 4].try_into().unwrap()); !(first..end).contains(&b) })
        || rest.len() >= 12 && (first..end).contains(&num(rest, 0)) {
        return Err("the unwind table: other entries than expected".into());
    }

    let mut out = vec![
        Site { off: here, old: vec![0xcc; k.b.len()], new: k.b },
        Site { off: k0, old: [rest, &vec![0; more][..]].concat(), new: [&mine[..], rest].concat() },
        Site { off: dir + 4, old: (was as u32).to_le_bytes().to_vec(), new: ((was + more) as u32).to_le_bytes().to_vec() },
        Site { off: sync + 44, old: shape("49 8b 84 24 a8 00 00 00").into_iter().flatten().collect(), new: jump(im, sync + 44, base + SYNC, 8) },
        Site { off: close, old: vec![0x48, 0x8b, 0x0b, 0x48, 0x8b, 0x01], new: jump(im, close, base + CLOSE, 6) },
    ];
    for (i, (o, f)) in to.iter().enumerate() {
        out.push(Site { off: *o, old: jump(im, *o, *f, 5), new: jump(im, *o, base + JUMPS[i].0, 5) });
    }
    Ok(out)
}

/// The exe without what an earlier ACECM has put in and this one makes
/// otherwise; None: there is nothing of it.
fn without_old(d: &[u8], im: &Image, m: Mod) -> Option<Vec<u8>> {
    match m {
        Mod::Live => without_old_live(d, im),
        Mod::Fast => {
            let s = old_threads(d, im).ok().filter(|s| applied(d, s) == Ok(true))?;
            let mut out = d.to_vec();
            write(&mut out, &s, false);
            Some(out)
        }
        Mod::Skip => None,
    }
}

/// ... the code of `live` with another version.
fn without_old_live(d: &[u8], im: &Image) -> Option<Vec<u8>> {
    let have = live_in(d, im).filter(|h| h.1 != LIVE_VERSION)?;
    let s = live_sites(d, im, Some(have), true).ok().filter(|s| applied(d, s) == Ok(true))?;
    let mut out = d.to_vec();
    write(&mut out, &s, false);
    Some(out)
}

type Part = fn(&[u8], &Image) -> Result<Vec<Site>, String>;

/// What a mod is made of. A part that this version of the game cannot take is
/// left out; the others still help.
fn parts(m: Mod) -> &'static [Part] {
    match m {
        Mod::Fast => &[fast, tables, pipelines, threads, early, sounds, cars, kept],
        Mod::Skip => &[skip, stay],
        Mod::Live => &[live],
    }
}

/// Some(true) applied, Some(false) not; an error when neither.
fn applied(d: &[u8], s: &[Site]) -> Result<bool, String> {
    let is = |f: fn(&Site) -> &Vec<u8>| s.iter().all(|x| d.get(x.off..x.off + f(x).len()) == Some(&f(x)[..]));
    if is(|x| &x.new) {
        Ok(true)
    } else if is(|x| &x.old) {
        Ok(false)
    } else {
        Err("the code there is not what this mod was made for".into())
    }
}

fn write(d: &mut [u8], s: &[Site], on: bool) {
    for x in s {
        let b = if on { &x.new } else { &x.old };
        d[x.off..x.off + b.len()].copy_from_slice(b);
    }
}

/// The exe with the mod put in or taken out; None: it already is so.
fn change(d: &[u8], m: Mod, on: bool) -> Result<Option<Vec<u8>>, String> {
    let im = Image::read(d).ok_or("not a 64-bit exe")?;
    let mut out = without_old(d, &im, m).unwrap_or_else(|| d.to_vec());
    let (mut works, mut why) = (0, String::new());
    for p in parts(m) {
        // (found in what the parts before it left: each takes its own room)
        let s = match p(&out, &im).and_then(|s| applied(&out, &s).map(|a| (s, a))) {
            Ok((s, a)) => { works += 1; if a == on { continue } s }
            Err(e) => { why = e; continue }
        };
        write(&mut out, &s, on);
    }
    if works == 0 {
        return Err(why);
    }
    Ok((out != d).then_some(out))
}

/// Applied: every part that this version can take is in.
fn state_of(d: &[u8], m: Mod) -> Value {
    let Some(im) = Image::read(d) else { return json!({"applied": false, "available": false, "error": "not a 64-bit exe"}) };
    let old = without_old(d, &im, m);
    let d = old.as_deref().unwrap_or(d);
    let all: Vec<_> = parts(m).iter().map(|p| p(d, &im).and_then(|s| applied(d, &s))).collect();
    let on: Vec<bool> = all.iter().filter_map(|r| r.as_ref().ok().copied()).collect();
    if on.is_empty() {
        let e = all.into_iter().find_map(|r| r.err()).unwrap_or_default();
        return json!({"applied": false, "available": false, "error": e});
    }
    json!({"applied": on.iter().all(|a| *a), "available": true})
}

static STATE: std::sync::Mutex<Option<(String, Value)>> = std::sync::Mutex::new(None);

/// {fast: {applied, available, error?}, skip: ..., live: ...} of the installed game.
pub fn state() -> Value {
    let exe = backend::game_exe();
    if exe.is_empty() {
        return json!({"error": "game exe not found"});
    }
    let key = backend::exe_key(&exe);
    if let (Some(k), Some((have, v))) = (&key, STATE.lock().unwrap().as_ref()) {
        if k == have {
            return v.clone();
        }
    }
    // (what an ACECM with fewer parts saw does not count)
    let what = format!("startmods {} {LIVE_VERSION} 2", MODS.iter().map(|m| parts(m.0).len()).sum::<usize>());
    let seen = backend::exe_facts(&what, &exe, |d| Value::Object(MODS.iter().map(|m| (m.1.to_string(), state_of(d, m.0))).collect()));
    let Ok(v) = seen else { return json!({"error": "cannot read the game exe"}) };
    if let Some(k) = key {
        *STATE.lock().unwrap() = Some((k, v.clone()));
    }
    v
}

pub fn has(m: Mod) -> bool {
    state()[m.names().0]["applied"] == true
}

pub fn set(m: Mod, on: bool) -> Value {
    let exe = backend::game_exe();
    if exe.is_empty() {
        return json!({"ok": false, "error": "game exe not found"});
    }
    if procs::game_running() {
        return json!({"ok": false, "error": "the game is running — close it first"});
    }
    let Ok(d) = std::fs::read(&exe) else { return json!({"ok": false, "error": "could not read the game exe"}) };
    // (the library follows the exe: only when that is done)
    let with = || if m == Mod::Fast { helper(&exe, on) };
    let new = match change(&d, m, on) {
        Ok(None) => {
            with();
            return json!({"ok": true, "already": true});
        }
        Ok(Some(n)) => n,
        Err(e) => return json!({"ok": false, "error": format!("this version of the game can't take it ({e}) — nothing was changed")}),
    };
    crate::safefs::drop_parts(Path::new(&exe));
    if on {
        let bak = PathBuf::from(format!("{exe}.bak_prestart"));
        if let Err(e) = backend::refresh_backup(Path::new(&exe), &bak) {
            return json!({"ok": false, "error": e});
        }
    }
    match backend::write_exe(Path::new(&exe), &new) {
        Ok(_) => {
            with();
            json!({"ok": true})
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied =>
            json!({"ok": false, "needs_admin": true, "error": format!("could not change {exe}: a program still has it open, or ACECM has no permission. Close the game and try again; if that does not help, run ACECM as administrator once")}),
        Err(e) => json!({"ok": false, "error": format!("could not write the game exe: {e}")}),
    }
}

/// Is the menu to be skipped, and can it be?
pub fn skip_menu() -> bool {
    if !crate::config::load().get("skip_menu").and_then(|v| v.as_bool()).unwrap_or(false) {
        return false;
    }
    if !procs::game_running() {
        ensure();
    }
    has(Mod::Skip)
}

/// The Settings switch: the mod now, and the wish for after an update.
pub fn choose(which: &str, on: bool) -> Value {
    let Some(m) = Mod::parse(which) else { return json!({"ok": false, "error": "no such mod"}) };
    let r = set(m, on);
    if r["ok"] == true {
        let s = crate::config::save(&json!({m.names().1: on}));
        if let Err(e) = s {
            return json!({"ok": false, "error": e.to_string()});
        }
    }
    r
}

/// Put back what Settings asks for and a game update has taken out; called
/// before each launch. Never stops a launch.
pub fn ensure() {
    let c = crate::config::load();
    if c.get("fast_start").and_then(|v| v.as_bool()).unwrap_or(false) && has(Mod::Fast) && !procs::game_running() {
        // (a newer ACECM brings a newer one)
        helper(&backend::game_exe(), true);
    }
    for (m, id, key) in MODS {
        if c.get(key).and_then(|v| v.as_bool()).unwrap_or(false) && !has(m) {
            // (a new version of the game that cannot take it: known, no need to
            // read the exe again at every start)
            let now = state();
            if now[id]["available"] == false {
                crate::logs::warn(format!("{key}: not possible with this version of the game: {}", now[id]["error"].as_str().unwrap_or("?")));
                continue;
            }
            let r = set(m, true);
            if r["ok"] != true {
                crate::logs::warn(format!("{key}: {}", r["error"].as_str().unwrap_or("?")));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ACECM_TEST_EXE=<an unmodified AssettoCorsaEVO.exe>: in, out, and the
    /// same bytes again. ACECM_TEST_OUT=<where to write it with everything
    /// in>, to try it in the game. ACECM_TEST_EXE_DONE=<that exe with the sort
    /// and the skip as they were at first>: seen, and the rest goes in.
    #[test]
    fn mods_go_in_and_out() {
        if let Ok(p) = std::env::var("ACECM_TEST_EXE") {
            let d = std::fs::read(p).unwrap();
            let mut now = d.clone();
            for (m, ..) in MODS {
                assert!(change(&now, m, false).unwrap().is_none(), "{m:?} is in already");
                now = change(&now, m, true).unwrap().unwrap();
                assert!(change(&now, m, true).unwrap().is_none(), "{m:?} not seen as in");
                let im = Image::read(&now).unwrap();
                for (i, p) in parts(m).iter().enumerate() {
                    assert_eq!(p(&now, &im).and_then(|s| applied(&now, &s)), Ok(true), "{m:?}, part {i}");
                }
            }
            if let Ok(p) = std::env::var("ACECM_TEST_OUT") {
                std::fs::write(p, &now).unwrap();
            }
            for (m, ..) in MODS {
                now = change(&now, m, false).unwrap().unwrap();
            }
            assert!(now == d, "not the original again");
            // each choice of the three switches, in and out in two orders
            for some in 0..8 {
                let (mut now, on): (_, Vec<Mod>) = (d.clone(), MODS.iter().enumerate().filter(|(i, _)| some >> i & 1 == 1).map(|(_, m)| m.0).collect());
                for m in &on {
                    now = change(&now, *m, true).unwrap().unwrap();
                }
                for m in &on {
                    assert!(state_of(&now, *m)["applied"] == true);
                    now = change(&now, *m, false).unwrap().unwrap();
                }
                assert!(now == d, "{on:?}: not the original again");
            }
            // the code of another ACECM is taken out, and ours goes in
            let im = Image::read(&d).unwrap();
            let mut old = change(&d, Mod::Live, true).unwrap().unwrap();
            let ours = old.clone();
            let o = im.off(live_in(&old, &im).unwrap().0).unwrap();
            old[o + 8] = 0;
            old[o + 0x900] ^= 1;
            assert!(state_of(&old, Mod::Live) == json!({"applied": false, "available": true}), "{}", state_of(&old, Mod::Live));
            assert!(change(&old, Mod::Live, true).unwrap().unwrap() == ours);
            assert!(change(&old, Mod::Live, false).unwrap().unwrap() == d);
        }
        if let Ok(p) = std::env::var("ACECM_TEST_EXE_DONE") {
            let d = std::fs::read(p).unwrap();
            let im = Image::read(&d).unwrap();
            assert!(applied(&d, &skip(&d, &im).unwrap()) == Ok(true), "Skip not seen as in");
            // made before there was a second part: that one goes in, the first is seen
            let more = change(&d, Mod::Fast, true).unwrap().unwrap();
            assert!(state_of(&more, Mod::Fast)["applied"] == true && state_of(&d, Mod::Fast)["applied"] == false);
            let off = change(&change(&d, Mod::Skip, false).unwrap().unwrap(), Mod::Fast, false).unwrap().unwrap();
            if let Ok(p) = std::env::var("ACECM_TEST_EXE") {
                assert!(off == std::fs::read(p).unwrap());
            }
        }
        // ACECM_TEST_EXE_LIVE=<ACECM_TEST_EXE with the mods of an ACECM whose
        // live.bin was an earlier one>: ours goes in, and all comes out
        if let Ok(p) = std::env::var("ACECM_TEST_EXE_LIVE") {
            let old = std::fs::read(p).unwrap();
            assert!(state_of(&old, Mod::Live) == json!({"applied": false, "available": true}));
            // (and `threads` as it was at first)
            assert!(state_of(&old, Mod::Fast) == json!({"applied": false, "available": true}));
            let mut now = change(&change(&old, Mod::Live, true).unwrap().unwrap(), Mod::Fast, true).unwrap().unwrap();
            assert!(state_of(&now, Mod::Fast)["applied"] == true);
            assert!(state_of(&now, Mod::Live)["applied"] == true);
            for (m, ..) in MODS {
                now = change(&now, m, false).unwrap().unwrap();
            }
            assert!(now == std::fs::read(std::env::var("ACECM_TEST_EXE").unwrap()).unwrap(), "not the original again");
        }
        assert!(change(b"MZ not an exe", Mod::Fast, true).is_err());
    }

    /// The switches as a user has them, on COPIES. ACECM_TEST_UPD=<a folder
    /// for tests; ACECM_DATA lies in it, its config.json names
    /// game\AssettoCorsaEVO.exe there>, ACECM_TEST_STATES=name=exe;name=exe..
    /// (the first one: unmodified), ACECM_TEST_OTHER=<some other program>.
    #[test]
    fn the_exe_of_a_user() {
        let Ok(root) = std::env::var("ACECM_TEST_UPD").map(PathBuf::from) else { return };
        let exe = root.join("game").join("AssettoCorsaEVO.exe");
        assert!(Path::new(&backend::game_exe()) == exe && crate::paths::data().starts_with(&root), "not the test's files");
        assert!(!procs::game_running(), "the game runs");
        let states = std::env::var("ACECM_TEST_STATES").unwrap();
        let states: Vec<(String, Vec<u8>)> = states.split(';').map(|s| s.split_once('=').unwrap()).map(|(n, p)| (n.to_string(), std::fs::read(p).unwrap())).collect();
        let stock = &states[0].1;
        let (now, bak) = (|| std::fs::read(&exe).unwrap(), PathBuf::from(format!("{}.bak_prestart", exe.display())));
        let files = || { let mut v: Vec<String> = std::fs::read_dir(exe.parent().unwrap()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(); v.sort(); v };
        let put = |b: &[u8]| {
            for f in files() {
                std::fs::remove_file(exe.with_file_name(f)).unwrap();
            }
            std::fs::write(&exe, b).unwrap();
        };
        let wish = |on: bool| { crate::config::save(&json!({"fast_start": on, "skip_menu": on, "live_cars": on})).unwrap(); };
        let all = |v: bool| MODS.iter().all(|m| state()[m.1]["applied"] == v);
        for (n, b) in &states {
            put(b);
            println!("{n}: at first {}", state());
            // what other mods of ACECM have changed stays; ours go
            let mut bare = b.clone();
            for m in MODS {
                if let Ok(Some(x)) = change(&bare, m.0, false) { bare = x }
            }
            for m in MODS {
                let r = choose(m.1, true);
                assert!(r["ok"] == true, "{n}: {}: {r}", m.1);
            }
            assert!(all(true), "{n}: {}", state());
            assert!(crate::config::load()["fast_start"] == true && crate::config::load()["live_cars"] == true);
            assert!(files() == ["AssettoCorsaEVO.exe", "AssettoCorsaEVO.exe.bak_prestart", HELPER], "{n}: {:?}", files());
            assert!(std::fs::read(&bak).unwrap() == *b, "{n}: the backup is something else");
            for m in MODS {
                assert!(choose(m.1, false)["ok"] == true);
            }
            assert!(all(false) && now() == bare, "{n}: not as before");
            assert!(files().len() == 2, "{n}: {:?}", files());
            println!("  in and out: as before {}, the bytes of {:?}", bare == *b, states.iter().find(|s| s.1 == bare).map(|s| &s.0));
        }
        // Steam puts the original back, the wishes stay: all in again at the
        // next launch; and the old backup is of this build
        wish(true);
        put(stock);
        ensure();
        assert!(all(true) && std::fs::read(&bak).unwrap() == *stock);
        // an older library is replaced at a launch
        std::fs::write(exe.with_file_name(HELPER), b"older").unwrap();
        ensure();
        assert!(std::fs::read(exe.with_file_name(HELPER)).unwrap() == HELPER_BYTES);
        // another build of the same size: a new backup, the old one aside
        let mut other = stock.clone();
        let pe = u32::from_le_bytes(other[0x3c..0x40].try_into().unwrap()) as usize;
        other[pe + 8] ^= 1;
        std::fs::write(&exe, &other).unwrap();
        ensure();
        assert!(all(true) && std::fs::read(&bak).unwrap() == other, "the backup is of another build");
        // read only
        put(stock);
        let ro = |on: bool| { let mut p = std::fs::metadata(&exe).unwrap().permissions(); p.set_readonly(on); std::fs::set_permissions(&exe, p).unwrap(); };
        ro(true);
        let r = choose("fast", true);
        assert!(r["ok"] == true && now() != *stock && std::fs::metadata(&exe).unwrap().permissions().readonly(), "{r}");
        assert!(choose("fast", false)["ok"] == true && now() == *stock);
        ro(false);
        // held open as a running program holds it (no writing, no deleting)
        put(stock);
        {
            use std::os::windows::fs::OpenOptionsExt;
            let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&exe).unwrap();
            let r = choose("fast", true);
            println!("held open: {r}");
            assert!(r["ok"] == false);
            drop(held);
        }
        assert!(now() == *stock && files().len() == 2, "{:?}", files());
        // a version nobody knows: refused, not a byte changed, no wish lost
        for (n, b) in [("another program", std::fs::read(std::env::var("ACECM_TEST_OTHER").unwrap()).unwrap()), ("zeroes", vec![0; 5 << 20]), ("cut off", stock[..stock.len() / 3].to_vec()), ("empty", vec![])] {
            put(&b);
            let t = std::time::Instant::now();
            let s = state();
            println!("{n}: {:.1} s: {s}", t.elapsed().as_secs_f64());
            assert!(MODS.iter().all(|m| s[m.1]["applied"] == false));
            let t = std::time::Instant::now();
            wish(true);
            ensure();
            println!("  at a launch: {:.2} s", t.elapsed().as_secs_f64());
            for m in MODS {
                let r = choose(m.1, true);
                assert!(r["ok"] == false && r["error"].as_str().unwrap().contains("nothing was changed"), "{r}");
            }
            assert!(now() == b && files() == ["AssettoCorsaEVO.exe"], "{n}: {:?}", files());
        }
        wish(false);
    }

    /// Every part alone, in many orders, from the exes that are out there.
    /// (ACECM_TEST_EXE as above, more than one with ; between.)
    #[test]
    fn parts_go_in_and_out_in_any_order() {
        const ALL: [(&str, Part); 11] = [("fast", fast), ("tables", tables), ("pipelines", pipelines), ("threads", threads), ("early", early), ("skip", skip), ("live", live), ("stay", stay), ("sounds", sounds), ("cars", cars), ("kept", kept)];
        const FAST: [usize; 8] = [0, 1, 2, 3, 4, 8, 9, 10];
        for p in std::env::var("ACECM_TEST_EXE").unwrap_or_default().split(';').filter(|p| !p.is_empty()) {
            let d = std::fs::read(p).unwrap();
            let im = Image::read(&d).unwrap();
            let mut now = d.clone();
            let flip = |now: &mut Vec<u8>, i: usize, on: bool, from: &str| {
                let s = ALL[i].1(now, &im).unwrap_or_else(|e| panic!("{from}: {}: {e}", ALL[i].0));
                assert_eq!(applied(now, &s), Ok(!on), "{from}: {}", ALL[i].0);
                write(now, &s, on);
                let s = ALL[i].1(now, &im).unwrap_or_else(|e| panic!("{from}: {} after: {e}", ALL[i].0));
                assert_eq!(applied(now, &s), Ok(on), "{from}: {} after", ALL[i].0);
            };
            // no two parts change the same bytes, all in at once
            for i in 0..11 {
                flip(&mut now, i, true, "all");
            }
            let mut took: Vec<(usize, usize)> = ALL.iter().flat_map(|(_, p)| p(&now, &im).unwrap()).map(|s| (s.off, s.off + s.new.len())).collect();
            took.sort();
            assert!(took.windows(2).all(|w| w[0].1 <= w[1].0), "two parts at the same place");
            now = d.clone();
            // in one order, out in another
            let orders = [[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10], [10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0], [3, 0, 8, 10, 6, 4, 9, 7, 5, 2, 1], [9, 4, 3, 5, 1, 6, 8, 0, 2, 10, 7], [2, 7, 5, 1, 4, 10, 9, 3, 0, 6, 8], [8, 1, 6, 4, 0, 2, 9, 5, 10, 3, 7]];
            for (n, o) in orders.iter().enumerate() {
                for i in *o {
                    flip(&mut now, i, true, "in");
                }
                for i in orders[(n * 5 + 2) % 6] {
                    flip(&mut now, i, false, "out");
                }
                assert!(now == d, "order {n}: not the original again");
            }
            // some in, one of them out and in again, in between the others
            for i in [0, 3, 4] {
                flip(&mut now, i, true, "mixed");
            }
            for (i, on) in [(3, false), (5, true), (9, true), (3, true), (6, true), (0, false), (8, true), (2, true), (0, true), (6, false), (4, false), (9, false), (1, true), (4, true), (6, true)] {
                flip(&mut now, i, on, "mixed");
            }
            for i in [0, 1, 2, 3, 4, 5, 6, 8] {
                flip(&mut now, i, false, "mixed out");
            }
            assert!(now == d, "mixed: not the original again");
            // what older ACECMs made: the switch puts in what is missing
            for have in [&[0][..], &[0, 1], &[0, 5], &[5, 0], &[3], &[0, 1, 2, 3, 4], &[9, 5]] {
                for i in have {
                    flip(&mut now, *i, true, "older");
                }
                now = change(&now, Mod::Fast, true).unwrap().unwrap();
                assert!(FAST.iter().all(|i| applied(&now, &ALL[*i].1(&now, &im).unwrap()) == Ok(true)));
                now = change(&now, Mod::Fast, false).unwrap().unwrap();
                if have.contains(&5) {
                    flip(&mut now, 5, false, "older");
                }
                assert!(now == d, "from {have:?}: not the original again");
            }
            // `threads` as it was at first
            let s = old_threads(&now, &im).unwrap();
            write(&mut now, &s, true);
            assert!(state_of(&now, Mod::Fast)["applied"] == false && threads(&now, &im).is_err());
            now = change(&now, Mod::Fast, true).unwrap().unwrap();
            assert!(old_threads(&now, &im).is_err() && state_of(&now, Mod::Fast)["applied"] == true);
            now = change(&now, Mod::Fast, false).unwrap().unwrap();
            assert!(now == d, "from the first `threads`: not the original again");
            // a part that does not fit stays out, and is not half in
            let s = pipelines(&d, &im).unwrap();
            now[s[0].off] = 0x49;
            let bad = now.clone();
            now = change(&now, Mod::Fast, true).unwrap().unwrap();
            assert!(pipelines(&now, &im).and_then(|s| applied(&now, &s)).is_err());
            assert!(change(&now, Mod::Fast, false).unwrap().unwrap() == bad);
        }
    }
}
