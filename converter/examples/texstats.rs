//! Per material of an AC1 kn5: shader, alpha-test / blend flags and the
//! diffuse texture's mean RGBA and share of texels under alpha 0.5, decoded
//! the way the converter decodes it (for the fidelity sweep's cut-out check).
//!
//! cargo run --release --example texstats -- <file.kn5> [material...]

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let b = std::fs::read(&args[0])?;
    let k = aceconv::ac1::kn5::parse(&b)?;
    let only: Vec<String> = args[1..].iter().map(|s| s.to_lowercase()).collect();
    for m in &k.materials {
        if !only.is_empty() && !only.contains(&m.name.to_lowercase()) {
            continue;
        }
        let all: Vec<String> = m.textures.iter().map(|(slot, d)| format!("{slot}={d} [{}]", stats(&k, d))).collect();
        let p: Vec<String> = m.props.iter().filter(|(n, _)| ["ksAlphaRef", "detailUVMultiplier", "useDetail"].contains(&n.as_str())).map(|(n, v)| format!("{n}={}", v.value)).collect();
        println!("{}\t{}\ttest={} blend={}\t{}\t{}", m.name, m.shader, m.alpha_tested as u8, m.blend_mode, p.join(" "), all.join("  "));
    }
    Ok(())
}

fn stats(k: &aceconv::ac1::kn5::Kn5, d: &str) -> String {
        k.textures.iter().find(|t| t.name.eq_ignore_ascii_case(d))
            .and_then(|t| aceconv::io::texture::decode_any(t.data).ok())
            .map(|img| {
                let n = (img.w * img.h) as usize;
                let mut s = [0f64; 4];
                let mut under = 0usize;
                for p in img.px.chunks_exact(4) {
                    for c in 0..4 {
                        s[c] += p[c] as f64;
                    }
                    if p[3] < 128 {
                        under += 1;
                    }
                }
                format!("{:.2} {:.2} {:.2} a{:.2} u{:.2}", s[0] / n as f64 / 255.0, s[1] / n as f64 / 255.0, s[2] / n as f64 / 255.0, s[3] / n as f64 / 255.0, under as f64 / n as f64)
            })
            .unwrap_or_else(|| "no texture".into())
}
