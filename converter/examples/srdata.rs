//! dev: training / evaluation pairs for the texture upscaler (`car::sr`),
//! cut from AC1 cars' high-resolution maps, decoded the converter's way.
//!
//! cargo run --release --example srdata -- <out dir> <cars dir> <list>
//!
//! `list`: one car folder per line, `train <folder>` or `eval <folder>`.
//! Each map a car draws (diffuse: graphic or photo by its role, as
//! `upscale::target` sorts it; txNormal: normal; txMaps: mask, one channel
//! per crop), from the kn5 and from every skin that replaces it, at 1024 px
//! or more on its long side, is brought down x2 and x4 (box / triangle / Catmull-Rom /
//! Lanczos, chosen per map) and block-compressed (none / BC1 / BC3 / BC7) as
//! a real low-resolution source would be. Train: random aligned 192 px crops
//! appended to `<kind>_x<s>_hr.u8` / `_lr.u8` (raw u8, H x W x C). Eval:
//! 384 px windows (busiest + one random) as PNG, the LR with a 16 px margin,
//! box + BC1 for every map.

use aceconv::car::materials::{kind_of, Hints};
use aceconv::car::upscale::{target, Look};
use aceconv::io::texture::{decode_any, Image};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

const P: u32 = 192;
const EVAL: u32 = 384;
const MARGIN: u32 = 16;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Class {
    Graphic,
    Photo,
    Normal,
    Mask,
}

impl Class {
    fn name(self) -> &'static str {
        match self { Class::Graphic => "graphic", Class::Photo => "photo", Class::Normal => "normal", Class::Mask => "mask" }
    }
    fn chans(self) -> usize {
        if self == Class::Mask { 1 } else { 3 }
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn f(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The maps a car draws, by lower-case name: (class, display name).
fn maps(dir: &Path) -> anyhow::Result<Vec<(Class, String, Vec<(String, Vec<u8>)>)>> {
    let car = aceconv::ac1::car::Car::open(dir)?;
    let mut k = car.kn5()?;
    aceconv::car::csp::apply(&car.dir, &car.folder, &mut k);
    let mut notes = Vec::new();
    let insts = aceconv::car::geometry::flatten(&k, &mut notes);
    let mut st = aceconv::det::HashSet::default();
    for s in &car.skins {
        for e in std::fs::read_dir(car.skin_dir(s)).into_iter().flatten().flatten() {
            st.insert(e.file_name().to_string_lossy().to_lowercase());
        }
    }
    let mut hints = Hints::from_data(car.ini("lights.ini"), car.ini("mirrors.ini"), st);
    hints.paint = aceconv::car::materials::paint_fallback(&k.materials, &hints);
    hints.damage_not_paint = aceconv::car::materials::damage_not_paint(&k.materials, &hints);
    let mut class: BTreeMap<String, (Class, String)> = BTreeMap::new();
    let mut put = |name: &str, c: Class| {
        if name.is_empty() || name.eq_ignore_ascii_case("null.dds") {
            return;
        }
        let e = class.entry(name.to_lowercase()).or_insert((c, name.to_string()));
        if c < e.0 {
            e.0 = c;
        }
    };
    for i in &insts {
        let Some(m) = k.materials.get(i.material) else { continue };
        let wheel = matches!(i.under, aceconv::car::geometry::Under::Wheel | aceconv::car::geometry::Under::Susp);
        let kind = kind_of(m, &i.node, wheel, i.blur, i.cockpit, &hints);
        if let Some(t) = m.texture("txDiffuse") {
            if let Some((_, look, _)) = target(kind, i.cockpit, &m.name, t) {
                put(t, if look == Look::Graphic { Class::Graphic } else { Class::Photo });
            }
        }
        if let Some(t) = m.texture("txNormal") {
            put(t, Class::Normal);
        }
        if let Some(t) = m.texture("txMaps") {
            put(t, Class::Mask);
        }
    }
    let mut out = Vec::new();
    for (_, (c, name)) in class {
        let mut srcs = Vec::new();
        if let Some(t) = k.textures.iter().find(|t| t.name.eq_ignore_ascii_case(&name)) {
            srcs.push(("kn5".to_string(), t.data.to_vec()));
        }
        for s in &car.skins {
            if let Some(p) = aceconv::ac1::car::find_ci(&car.skin_dir(s), &name) {
                if let Ok(b) = std::fs::read(p) {
                    srcs.push((s.clone(), b));
                }
            }
        }
        out.push((c, name, srcs));
    }
    Ok(out)
}

fn flat_normal(img: &Image) -> bool {
    let step = ((img.w * img.h) as usize / 65536).max(1);
    let (mut dev, mut n) = (0f64, 0f64);
    for p in img.px.chunks_exact(4).step_by(step) {
        dev += ((p[0] as f64 - 128.0).abs() + (p[1] as f64 - 128.0).abs()) / 255.0;
        n += 1.0;
    }
    dev / n.max(1.0) < 0.01
}

/// Standard deviation (0..255) of channel `c` (3 = luma) over a window.
fn wstd(img: &Image, c: usize, x0: u32, y0: u32, w: u32, h: u32) -> f64 {
    let (mut s, mut s2, mut n) = (0f64, 0f64, 0f64);
    for y in (y0..y0 + h).step_by(2) {
        for x in (x0..x0 + w).step_by(2) {
            let i = ((y * img.w + x) * 4) as usize;
            let v = if c == 3 { (img.px[i] as f64 + 2.0 * img.px[i + 1] as f64 + img.px[i + 2] as f64) / 4.0 } else { img.px[i + c] as f64 };
            s += v;
            s2 += v * v;
            n += 1.0;
        }
    }
    let m = s / n;
    (s2 / n - m * m).max(0.0).sqrt()
}

#[derive(Clone, Copy, Debug)]
enum Down {
    Box,
    Triangle,
    Cubic,
    Lanczos,
}

#[derive(Clone, Copy, Debug)]
enum Codec {
    None,
    Bc1,
    Bc3,
    Bc7,
}

fn down(img: &Image, s: u32, how: Down) -> Image {
    let (w, h) = (img.w / s, img.h / s);
    match how {
        Down::Box => {
            let mut px = vec![0u8; (w * h * 4) as usize];
            let n = (s * s) as u32;
            for y in 0..h {
                for x in 0..w {
                    for c in 0..4 {
                        let mut a = 0u32;
                        for yy in 0..s {
                            for xx in 0..s {
                                a += img.px[(((y * s + yy) * img.w + x * s + xx) * 4 + c) as usize] as u32;
                            }
                        }
                        px[((y * w + x) * 4 + c) as usize] = ((a + n / 2) / n) as u8;
                    }
                }
            }
            Image { w, h, px }
        }
        _ => {
            use image::imageops::FilterType as F;
            let f = match how { Down::Triangle => F::Triangle, Down::Cubic => F::CatmullRom, _ => F::Lanczos3 };
            let src = image::RgbaImage::from_raw(img.w, img.h, img.px.clone()).unwrap();
            let r = image::imageops::resize(&src, w, h, f);
            Image { w, h, px: r.into_raw() }
        }
    }
}

fn codec(img: &Image, c: Codec) -> Image {
    use intel_tex_2::{bc1, bc3, bc7, RgbaSurface};
    let mut px = img.px.clone();
    for p in px.chunks_exact_mut(4) {
        p[3] = 255;
    }
    let s = RgbaSurface { data: &px, width: img.w, height: img.h, stride: img.w * 4 };
    let (w, h) = (img.w as usize, img.h as usize);
    let mut words = vec![0u32; w * h];
    match c {
        Codec::None => return Image { w: img.w, h: img.h, px },
        Codec::Bc1 => texture2ddecoder::decode_bc1(&bc1::compress_blocks(&s), w, h, &mut words).unwrap(),
        Codec::Bc3 => texture2ddecoder::decode_bc3(&bc3::compress_blocks(&s), w, h, &mut words).unwrap(),
        Codec::Bc7 => texture2ddecoder::decode_bc7(&bc7::compress_blocks(&bc7::opaque_fast_settings(), &s), w, h, &mut words).unwrap(),
    }
    let mut out = Vec::with_capacity(w * h * 4);
    for wd in words {
        out.extend_from_slice(&[(wd >> 16) as u8, (wd >> 8) as u8, wd as u8, 255]);
    }
    Image { w: img.w, h: img.h, px: out }
}

fn crop(img: &Image, x0: u32, y0: u32, w: u32, h: u32, ch: &[usize]) -> Vec<u8> {
    let mut o = Vec::with_capacity((w * h) as usize * ch.len());
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let i = ((y * img.w + x) * 4) as usize;
            for &c in ch {
                o.push(img.px[i + c]);
            }
        }
    }
    o
}

fn save(p: &Path, w: u32, h: u32, data: Vec<u8>, chans: usize) {
    let r = if chans == 1 {
        image::GrayImage::from_raw(w, h, data).unwrap().save(p)
    } else {
        image::RgbImage::from_raw(w, h, data).unwrap().save(p)
    };
    r.unwrap();
}

/// Train crops of one map: (scale, hr bytes, lr bytes) per crop.
fn train_crops(img: &Image, c: Class, seed: u64) -> Vec<(u32, Vec<u8>, Vec<u8>)> {
    let mut out = Vec::new();
    for s in [2u32, 4] {
        let mut r = Rng(seed ^ s as u64 * 0x51ed);
        let a = 4 * s;
        let hr = if img.w % a == 0 && img.h % a == 0 { img.clone() } else {
            let (w, h) = (img.w / a * a, img.h / a * a);
            Image { w, h, px: crop(img, 0, 0, w, h, &[0, 1, 2, 3]) }
        };
        let how = [Down::Box, Down::Box, Down::Triangle, Down::Cubic, Down::Lanczos][r.below(5) as usize];
        let cd = match r.below(20) { 0..=2 => Codec::None, 3..=13 => Codec::Bc1, 14..=16 => Codec::Bc3, _ => Codec::Bc7 };
        let lr = codec(&down(&hr, s, how), cd);
        let n = ((hr.w as u64 * hr.h as u64) / (P as u64 * P as u64) / 6).clamp(2, 16);
        let live: Vec<usize> = if c == Class::Mask {
            (0..3).filter(|&k| wstd(&hr, k, 0, 0, hr.w, hr.h) > 2.0).collect()
        } else {
            vec![0, 1, 2]
        };
        if live.is_empty() || hr.w < P || hr.h < P {
            continue;
        }
        let mut tries = 0;
        let mut got = 0;
        while got < n && tries < n * 6 {
            tries += 1;
            let x = r.below(((hr.w - P) / a + 1) as u64) as u32 * a;
            let y = r.below(((hr.h - P) / a + 1) as u64) as u32 * a;
            let ch: Vec<usize> = if c == Class::Mask { vec![live[r.below(live.len() as u64) as usize]] } else { vec![0, 1, 2] };
            let sd = wstd(&hr, if c == Class::Mask { ch[0] } else { 3 }, x, y, P, P);
            if sd < 3.0 && r.f() > 0.1 {
                continue;
            }
            out.push((s, crop(&hr, x, y, P, P, &ch), crop(&lr, x / s, y / s, P / s, P / s, &ch)));
            got += 1;
        }
    }
    out
}

/// Eval windows of one map into `dir`: `<id>_w<k>_hr.png`, `_x2_lr.png`, `_x4_lr.png`.
fn eval_windows(img: &Image, c: Class, id: &str, dir: &Path, seed: u64) -> usize {
    let m4 = MARGIN * 4;
    if img.w < EVAL + 2 * m4 || img.h < EVAL + 2 * m4 {
        return 0;
    }
    let a = 16;
    let (w, h) = (img.w / a * a, img.h / a * a);
    let hr = Image { w, h, px: crop(img, 0, 0, w, h, &[0, 1, 2, 3]) };
    let live: Vec<usize> = if c == Class::Mask { (0..3).filter(|&k| wstd(&hr, k, 0, 0, w, h) > 2.0).collect() } else { vec![0, 1, 2] };
    if live.is_empty() {
        return 0;
    }
    let ch: Vec<usize> = if c == Class::Mask {
        // the busiest channel
        vec![*live.iter().max_by(|x, y| wstd(&hr, **x, 0, 0, w, h).total_cmp(&wstd(&hr, **y, 0, 0, w, h))).unwrap()]
    } else {
        vec![0, 1, 2]
    };
    let lum = if c == Class::Mask { ch[0] } else { 3 };
    // candidate windows on a 64-px grid inside the margins
    let mut cands = Vec::new();
    let mut y = m4;
    while y + EVAL + m4 <= h {
        let mut x = m4;
        while x + EVAL + m4 <= w {
            cands.push((wstd(&hr, lum, x, y, EVAL, EVAL), x, y));
            x += 64;
        }
        y += 64;
    }
    cands.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut pick = vec![cands[0]];
    let mut r = Rng(seed);
    let rest: Vec<_> = cands.iter().filter(|c| c.0 > 4.0 && ((c.1 as i64 - pick[0].1 as i64).abs() >= EVAL as i64 || (c.2 as i64 - pick[0].2 as i64).abs() >= EVAL as i64)).collect();
    if !rest.is_empty() {
        pick.push(*rest[r.below(rest.len() as u64) as usize]);
    }
    if pick[0].0 < 4.0 {
        return 0;
    }
    let lrs: Vec<(u32, Image)> = [2u32, 4].iter().map(|&s| (s, codec(&down(&hr, s, Down::Box), Codec::Bc1))).collect();
    for (k, (_, x, y)) in pick.iter().enumerate() {
        save(&dir.join(format!("{id}_w{k}_hr.png")), EVAL, EVAL, crop(&hr, *x, *y, EVAL, EVAL, &ch), ch.len());
        for (s, lr) in &lrs {
            let (lx, ly, ls) = (x / s - MARGIN, y / s - MARGIN, EVAL / s + 2 * MARGIN);
            save(&dir.join(format!("{id}_w{k}_x{s}_lr.png")), ls, ls, crop(lr, lx, ly, ls, ls, &ch), ch.len());
        }
    }
    pick.len()
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (out, cars, list) = (PathBuf::from(&a[0]), PathBuf::from(&a[1]), std::fs::read_to_string(&a[2])?);
    let max_eval: usize = std::env::var("SR_EVAL_WINDOWS").ok().and_then(|v| v.parse().ok()).unwrap_or(120);
    std::fs::create_dir_all(out.join("train"))?;
    let eval_only = std::env::var_os("SR_EVAL_ONLY").is_some();
    let mut manifest = std::fs::File::create(out.join(if eval_only { "manifest_eval.tsv" } else { "manifest.tsv" }))?;
    let mut seen: aceconv::det::HashSet<u64> = Default::default();
    let mut files: BTreeMap<String, std::fs::File> = BTreeMap::new();
    let mut eval_count: BTreeMap<Class, usize> = BTreeMap::new();
    let entries: Vec<(String, String)> = list.lines().filter_map(|l| {
        let (s, c) = l.trim().split_once(char::is_whitespace)?;
        Some((s.to_string(), c.trim().to_string()))
    }).collect();
    // eval cars first, so their maps never reach the training set
    let mut order: Vec<&(String, String)> = entries.iter().filter(|e| e.0 == "eval").collect();
    order.extend(entries.iter().filter(|e| e.0 != "eval"));
    for (split, folder) in order {
        if eval_only && split != "eval" {
            continue;
        }
        let t0 = std::time::Instant::now();
        let ms = match maps(&cars.join(folder)) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("{folder}: {e}");
                continue;
            }
        };
        // decode + dedupe, then the crops in parallel (a few threads)
        let mut work: Vec<(Class, String, String, Image, u64)> = Vec::new();
        for (c, name, srcs) in ms {
            for (from, b) in srcs {
                let hsh = aceconv::car::materials::h64(&b);
                if !seen.insert(hsh) {
                    continue;
                }
                let Ok(img) = decode_any(&b) else { continue };
                if std::env::var_os("SR_DEBUG").is_some() {
                    eprintln!("  {:?} {name} {from} {}x{}", c, img.w, img.h);
                }
                if img.w.max(img.h) < 1024 || img.w.min(img.h) < 256 {
                    continue;
                }
                if c == Class::Normal && flat_normal(&img) {
                    continue;
                }
                if c != Class::Mask && wstd(&img, 3, 0, 0, img.w, img.h) < 2.0 {
                    continue;
                }
                writeln!(manifest, "{split}\t{folder}\t{from}\t{name}\t{}\t{}x{}\t{hsh:016x}", c.name(), img.w, img.h)?;
                work.push((c, name.clone(), from, img, hsh));
            }
        }
        if split == "eval" {
            // at most 6 windows per car and kind (so one car's many skins
            // do not fill the set), `max_eval` per kind
            let mut per_car: BTreeMap<Class, usize> = BTreeMap::new();
            for (c, name, from, img, hsh) in &work {
                let n = eval_count.entry(*c).or_default();
                let pc = per_car.entry(*c).or_default();
                if *n >= max_eval || *pc >= 6 {
                    continue;
                }
                let dir = out.join("eval").join(c.name());
                std::fs::create_dir_all(&dir)?;
                let id = format!("{}__{}__{}", folder, aceconv::car::materials::slug(from), aceconv::car::materials::slug(name));
                let got = eval_windows(img, *c, &id, &dir, *hsh);
                *n += got;
                *pc += got;
            }
        } else {
            use rayon::prelude::*;
            let crops: Vec<(Class, Vec<(u32, Vec<u8>, Vec<u8>)>)> = work.par_iter().map(|(c, _, _, img, hsh)| (*c, train_crops(img, *c, *hsh))).collect();
            for (c, cs) in crops {
                for (s, hr, lr) in cs {
                    for (part, b) in [("hr", hr), ("lr", lr)] {
                        let key = format!("{}_x{s}_{part}.u8", c.name());
                        let f = match files.get_mut(&key) {
                            Some(f) => f,
                            None => {
                                files.insert(key.clone(), std::fs::File::create(out.join("train").join(&key))?);
                                files.get_mut(&key).unwrap()
                            }
                        };
                        f.write_all(&b)?;
                    }
                }
            }
        }
        eprintln!("{split} {folder}: {} maps in {:.1} s", work.len(), t0.elapsed().as_secs_f64());
    }
    Ok(())
}
