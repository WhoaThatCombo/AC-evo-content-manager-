//! AC1 dash fonts -> TrueType.
//!
//! An AC1 font is `content\fonts\<name>.png`, a strip of white glyphs on
//! opaque black (the coverage is the brightness; 4096 x 64 or 2048 x 32),
//! and `<name>.txt`, the strip's u where each glyph of ASCII 32..126 starts
//! (one per line). A digital item's SIZE is the strip's height in metres,
//! each glyph as wide as its strip slice (in the same scale), glyphs laid
//! side by side.
//!
//! Ours: every glyph traced into a TrueType outline (`io::ttf`), the em =
//! the strip height, so a page shows the text with `font-size` = SIZE in
//! page pixels, in any CSS colour, at the AC1 widths.

use std::path::{Path, PathBuf};

pub struct BitmapFont {
    pub w: u32,
    pub h: u32,
    /// coverage 0..255, row-major
    pub cov: Vec<u8>,
    /// per ASCII 32.., (u0, u1) in 0..1
    pub u: Vec<(f32, f32)>,
}

/// The AC1 install's (or the mod's) `content\fonts` beside the car folder.
pub fn fonts_dir(car_dir: &Path) -> Option<PathBuf> {
    let d = car_dir.parent()?.parent()?.join("fonts");
    d.is_dir().then_some(d)
}

fn find_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    let want = name.to_lowercase();
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|f| f.to_string_lossy().to_lowercase() == want))
}

pub fn load(car_dir: &Path, name: &str) -> Option<BitmapFont> {
    // (else the car's own `fonts` folder: gp_2026_cad26 ships its
    // arial_hd there for the user to copy into content\fonts)
    let has = |d: &PathBuf| find_ci(d, &format!("{name}.txt")).is_some();
    let dir = fonts_dir(car_dir).filter(has).or_else(|| Some(car_dir.join("fonts")).filter(|d| d.is_dir() && has(d)))?;
    let txt = std::fs::read_to_string(find_ci(&dir, &format!("{name}.txt"))?).ok()?;
    let img = image::open(find_ci(&dir, &format!("{name}.png"))?).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let cov: Vec<u8> = img.pixels().map(|p| (p[0].max(p[1]).max(p[2]) as u32 * p[3] as u32 / 255) as u8).collect();
    let starts: Vec<f32> = txt.lines().filter_map(|l| l.trim().parse::<f32>().ok()).collect();
    if starts.len() < 2 || w == 0 || h == 0 {
        return None;
    }
    // the last glyph ends where its ink does
    let x0 = (starts[starts.len() - 1] * w as f32) as u32;
    let mut x1 = x0 + 1;
    for x in x0..w {
        if (0..h).any(|y| cov[(y * w + x) as usize] > 8) {
            x1 = x + 1;
        }
    }
    let last = x1 as f32 / w as f32;
    let u = (0..starts.len()).map(|i| {
        let b = starts.get(i + 1).copied().unwrap_or(last);
        (starts[i], b.max(starts[i]))
    }).collect();
    Some(BitmapFont { w, h, cov, u })
}

impl BitmapFont {
    /// Width of a string in cell heights.
    pub fn width(&self, s: &str) -> f64 {
        s.chars().map(|c| self.advance(c)).sum()
    }

    /// One character's advance in cell heights.
    pub fn advance(&self, c: char) -> f64 {
        let i = (c as u32).wrapping_sub(32) as usize;
        self.u.get(i).map(|(a, b)| ((b - a) * self.w as f32 / self.h as f32) as f64).unwrap_or(0.5)
    }

    /// The font as TrueType.
    pub fn ttf(&self, family: &str) -> Vec<u8> {
        const UPM: u16 = 2048;
        const UP: usize = 4;
        let s = UPM as f32 / self.h as f32;
        let (w, h) = (self.w as usize, self.h as usize);
        let glyphs: Vec<crate::io::ttf::Glyph> = (0..95usize).map(|i| {
            let Some(&(u0, u1)) = self.u.get(i) else { return crate::io::ttf::Glyph { contours: vec![], advance: UPM / 2 } };
            let adv = ((u1 - u0) * self.w as f32 * s).round().clamp(0.0, 32767.0) as u16;
            let (a, b) = (((u0 * w as f32).floor() as usize).min(w), ((u1 * w as f32).ceil() as usize).min(w));
            if b <= a || i == 0 {
                return crate::io::ttf::Glyph { contours: vec![], advance: adv };
            }
            let gw = b - a;
            let mut cov = vec![0u8; gw * h];
            for y in 0..h {
                cov[y * gw..(y + 1) * gw].copy_from_slice(&self.cov[y * w + a..y * w + b]);
            }
            let off = (a as f32 - u0 * w as f32) * s;
            let contours = crate::io::ttf::trace(&cov, gw, h, UP, 0.7).into_iter().map(|c| {
                c.into_iter().map(|(x, y)| {
                    let fx = (x / UP as f32) * s + off;
                    let fy = UPM as f32 - (y / UP as f32) * s;
                    (fx.round().clamp(-32768.0, 32767.0) as i16, fy.round().clamp(-32768.0, 32767.0) as i16)
                }).collect()
            }).collect();
            crate::io::ttf::Glyph { contours, advance: adv }
        }).collect();
        crate::io::ttf::build(family, UPM, &glyphs)
    }
}

#[cfg(test)]
mod tests {
    /// ACECONV_FONT_TEST=<AC1 car folder>;<font>;<out.ttf>: writes the font
    /// for a look in a font viewer (skipped without it).
    #[test]
    fn font_to_ttf() {
        let Ok(v) = std::env::var("ACECONV_FONT_TEST") else { return };
        let p: Vec<&str> = v.split(';').collect();
        let f = super::load(std::path::Path::new(p[0]), p[1]).expect("font");
        std::fs::write(p[2], f.ttf(p[1])).unwrap();
    }
}
