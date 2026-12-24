//! Two small mods of the game's exe, both found by the shape of the code (the
//! addresses move with every update) and refused when anything differs:
//!
//! * `fast`: at boot the game reads the file table of content.kspkg and of
//!   every mod package, and after EACH one sorts its two path lists, 180,000
//!   entries, again: 44 s with 47 car mods. Sorted once after the last
//!   instead: 9 s, the same lists. (The hash list is still sorted every time,
//!   0.3 s in all: which of two packages with the same file wins hangs on it.)
//!   The table itself is 64 MB at the end of each package, nearly all of it
//!   empty in a mod; it is read up to its first empty entry, where the game
//!   stops looking anyway: 5 to 7 s less with 47 car mods.
//! * `skip`: started with `-url=<anything>`, the game shows its loading screen
//!   where it would open the menu, once. Drive then joins a server from there
//!   and the menu is never seen. (`-url` does nothing else but skip the intro;
//!   it is one of the few options a release build lets through.) Without the
//!   option nothing changes.
//!
//! ⚠ The new code goes into a run of int3 padding of .text; it calls nothing
//! that throws.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::{backend, procs};

/// What a start with the menu skipped passes to the game.
pub const SKIP_FLAG: &str = "-url=acecm";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mod {
    Fast,
    Skip,
}

impl Mod {
    pub fn parse(s: &str) -> Option<Mod> {
        match s {
            "fast" => Some(Mod::Fast),
            "skip" => Some(Mod::Skip),
            _ => None,
        }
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
        (raw + len <= d.len()).then_some(Image { base, va, raw, len, sections, count })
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

/// The one place in .text with this shape; none or several is an error.
fn only(d: &[u8], im: &Image, s: &str, what: &str) -> Result<usize, String> {
    let p = shape(s);
    let head: Vec<u8> = p.iter().map_while(|b| *b).collect();
    let t = &d[im.raw..im.raw + im.len];
    let mut hit = None;
    let mut from = 0;
    while let Some(i) = memchr::memmem::find(&t[from..], &head).map(|i| i + from) {
        from = i + 1;
        if i + p.len() <= t.len() && p.iter().zip(&t[i..]).all(|(w, b)| w.map_or(true, |w| w == *b)) {
            if hit.is_some() {
                return Err(format!("{what}: found more than once"));
            }
            hit = Some(i);
        }
    }
    hit.map(|i| im.raw + i).ok_or_else(|| format!("{what}: not found"))
}

/// Code being put together for a fixed address.
struct Code {
    at: u64,
    b: Vec<u8>,
}

impl Code {
    fn new(at: u64) -> Code {
        Code { at, b: Vec::new() }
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

/// Free padding for `n` bytes, 16-aligned, or where the site at `off` jumps
/// already (`off` patched before).
fn cave(d: &[u8], im: &Image, off: usize, n: usize) -> Result<u64, String> {
    if d[off] == 0xe9 {
        return Ok(im.rel(d, off + 1));
    }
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

type Part = fn(&[u8], &Image) -> Result<Vec<Site>, String>;

/// What a mod is made of. A part that this version of the game cannot take is
/// left out; the others still help.
fn parts(m: Mod) -> &'static [Part] {
    match m {
        Mod::Fast => &[fast, tables],
        Mod::Skip => &[skip],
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

/// The exe with the mod put in or taken out; None: it already is so.
fn change(d: &[u8], m: Mod, on: bool) -> Result<Option<Vec<u8>>, String> {
    let im = Image::read(d).ok_or("not a 64-bit exe")?;
    let mut out = d.to_vec();
    let (mut works, mut why) = (0, String::new());
    for p in parts(m) {
        // (found in what the parts before it left: each takes its own room)
        let s = match p(&out, &im).and_then(|s| applied(&out, &s).map(|a| (s, a))) {
            Ok((s, a)) => { works += 1; if a == on { continue } s }
            Err(e) => { why = e; continue }
        };
        for x in &s {
            let b = if on { &x.new } else { &x.old };
            out[x.off..x.off + b.len()].copy_from_slice(b);
        }
    }
    if works == 0 {
        return Err(why);
    }
    Ok((out != d).then_some(out))
}

/// Applied: every part that this version can take is in.
fn state_of(d: &[u8], m: Mod) -> Value {
    let Some(im) = Image::read(d) else { return json!({"applied": false, "available": false, "error": "not a 64-bit exe"}) };
    let all: Vec<_> = parts(m).iter().map(|p| p(d, &im).and_then(|s| applied(d, &s))).collect();
    let on: Vec<bool> = all.iter().filter_map(|r| r.as_ref().ok().copied()).collect();
    if on.is_empty() {
        let e = all.into_iter().find_map(|r| r.err()).unwrap_or_default();
        return json!({"applied": false, "available": false, "error": e});
    }
    json!({"applied": on.iter().all(|a| *a), "available": true})
}

static STATE: std::sync::Mutex<Option<(String, Value)>> = std::sync::Mutex::new(None);

/// {fast: {applied, available, error?}, skip: ...} of the installed game.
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
    let seen = backend::exe_facts("startmods", &exe, |d| json!({"fast": state_of(d, Mod::Fast), "skip": state_of(d, Mod::Skip)}));
    let Ok(v) = seen else { return json!({"error": "cannot read the game exe"}) };
    if let Some(k) = key {
        *STATE.lock().unwrap() = Some((k, v.clone()));
    }
    v
}

pub fn has(m: Mod) -> bool {
    state()[if m == Mod::Fast { "fast" } else { "skip" }]["applied"] == true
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
    let new = match change(&d, m, on) {
        Ok(None) => return json!({"ok": true, "already": true}),
        Ok(Some(n)) => n,
        Err(e) => return json!({"ok": false, "error": format!("this version of the game can't take it ({e}) — nothing was changed")}),
    };
    if on {
        let bak = PathBuf::from(format!("{exe}.bak_prestart"));
        if let Err(e) = backend::refresh_backup(Path::new(&exe), &bak, d.len() as u64) {
            return json!({"ok": false, "error": e});
        }
    }
    match crate::safefs::write_atomic(Path::new(&exe), &new) {
        Ok(_) => json!({"ok": true}),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied =>
            json!({"ok": false, "needs_admin": true, "error": format!("no permission to modify {exe}. Run ACECM as administrator once")}),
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
        let key = if m == Mod::Fast { "fast_start" } else { "skip_menu" };
        let s = crate::config::save(&json!({key: on}));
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
    for (m, key) in [(Mod::Fast, "fast_start"), (Mod::Skip, "skip_menu")] {
        if c.get(key).and_then(|v| v.as_bool()).unwrap_or(false) && !has(m) {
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
    /// same bytes again. ACECM_TEST_EXE_DONE=<that exe with both mods>: seen
    /// as applied.
    #[test]
    fn mods_go_in_and_out() {
        if let Ok(p) = std::env::var("ACECM_TEST_EXE") {
            let d = std::fs::read(p).unwrap();
            let mut now = d.clone();
            for m in [Mod::Fast, Mod::Skip] {
                assert!(change(&now, m, false).unwrap().is_none(), "{m:?} is in already");
                now = change(&now, m, true).unwrap().unwrap();
                assert!(change(&now, m, true).unwrap().is_none(), "{m:?} not seen as in");
            }
            for m in [Mod::Fast, Mod::Skip] {
                now = change(&now, m, false).unwrap().unwrap();
            }
            assert!(now == d, "not the original again");
        }
        if let Ok(p) = std::env::var("ACECM_TEST_EXE_DONE") {
            let d = std::fs::read(p).unwrap();
            assert!(change(&d, Mod::Skip, true).unwrap().is_none(), "Skip not seen as in");
            // made before there was a second part: that one goes in, the first is seen
            let more = change(&d, Mod::Fast, true).unwrap().unwrap();
            assert!(state_of(&more, Mod::Fast)["applied"] == true && state_of(&d, Mod::Fast)["applied"] == false);
            // ACECM_TEST_OUT=<where to write it>, to try it in the game
            if let Ok(p) = std::env::var("ACECM_TEST_OUT") {
                std::fs::write(p, &more).unwrap();
            }
            let off = change(&change(&d, Mod::Skip, false).unwrap().unwrap(), Mod::Fast, false).unwrap().unwrap();
            if let Ok(p) = std::env::var("ACECM_TEST_EXE") {
                assert!(off == std::fs::read(p).unwrap());
            }
        }
        assert!(change(b"MZ not an exe", Mod::Fast, true).is_err());
    }
}
