//! dev: run the converter's upscaler (`car::sr`) over a folder of PNGs.
//!
//! cargo run --release --example dev -- srrun <graphic|photo|normal|mask> <2|4> <in dir> <out dir>
//!
//! Grey PNGs (masks) come back grey. Prints the time per image and the
//! device that ran them (ACECONV_SR_DEVICE=auto|cpu|gpu).

use aceconv::car::sr::{upscale, Kind};

pub fn main() -> anyhow::Result<()> {
    let a: Vec<String> = crate::args().skip(1).collect();
    let kind = match a[0].as_str() {
        "graphic" => Kind::Graphic,
        "photo" => Kind::Photo,
        "normal" => Kind::Normal,
        "mask" => Kind::Mask,
        k => anyhow::bail!("kind {k}"),
    };
    let s: u32 = a[1].parse()?;
    let (inp, out) = (std::path::PathBuf::from(&a[2]), std::path::PathBuf::from(&a[3]));
    std::fs::create_dir_all(&out)?;
    let mut names: Vec<_> = std::fs::read_dir(&inp)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    names.sort();
    let t0 = std::time::Instant::now();
    for p in names {
        let d = image::open(&p)?;
        let grey = matches!(d.color(), image::ColorType::L8 | image::ColorType::L16);
        let r = d.to_rgba8();
        let img = aceconv::io::texture::Image { w: r.width(), h: r.height(), px: r.into_raw() };
        let t = std::time::Instant::now();
        let up = upscale(&img, kind, s).ok_or_else(|| anyhow::anyhow!("no network for {} x{s}", kind.name()))?;
        let dt = t.elapsed().as_secs_f64();
        let o = out.join(p.file_name().unwrap());
        if grey {
            image::DynamicImage::ImageRgb8(up).to_luma8().save(&o)?;
        } else {
            up.save(&o)?;
        }
        println!("{}\t{}x{}\t{:.3}", p.file_name().unwrap().to_string_lossy(), img.w, img.h, dt);
    }
    eprintln!("total {:.1} s; {}", t0.elapsed().as_secs_f64(), aceconv::car::sr::take_note().unwrap_or_default());
    Ok(())
}
