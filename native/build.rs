use std::path::{Path, PathBuf};

/// The files a shipped exe carries inside itself (it has no source tree to
/// read them from): the UI, the catalogs the server folder may lack, and the
/// car viewer.
fn bundle() {
    let repo = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).parent().unwrap().to_path_buf();
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    // the UI and the licensed Korean font (backups and stray files stay out)
    let web = repo.join("acecm").join("web");
    fn walk(base: &Path, d: &Path, out: &mut Vec<(String, PathBuf)>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        let mut ents: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        ents.sort();
        for p in ents {
            if p.is_dir() {
                if p.file_name().map(|n| n != "__pycache__").unwrap_or(false) {
                    walk(base, &p, out);
                }
            } else if p == base.join("fonts/PretendardVariable.woff2")
                || p == base.join("fonts/OFL.txt")
                || matches!(p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(), Some("html" | "css" | "js")) {
                let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                out.push((format!("web/{rel}"), p));
            }
        }
    }
    walk(&web, &web, &mut files);
    println!("cargo:rerun-if-changed={}", web.display());
    // the licence the version resource points at ("LICENSE.txt in this
    // application")
    let lic = repo.join("LICENSE.txt");
    println!("cargo:rerun-if-changed={}", lic.display());
    if lic.is_file() {
        files.push(("LICENSE.txt".into(), lic));
    } else {
        println!("cargo:warning=bundle: LICENSE.txt is missing");
    }
    for name in ["cars.json", "events_practice.json", "events_race_weekend.json", "evoview.exe"] {
        let p = repo.join("tools").join(name);
        println!("cargo:rerun-if-changed={}", p.display());
        if p.is_file() {
            files.push((format!("tools/{name}"), p));
        } else {
            println!("cargo:warning=bundle: tools/{name} is missing");
        }
    }
    // evoview's frame upscalers: nothing bundled. The player adds the vendors' DLLs (AMD's
    // FSR pair, NVIDIA's nvngx_dlss.dll) by dropping them on the app
    // (evodrive::add_dlls); evoview reaches DLSS through the NGX runtime in
    // NVIDIA's driver, so no NVIDIA code ships either.
    // the AC1 -> EVO converter (converter/, its own crate), built here
    if let Some(p) = converter(&repo) {
        // a run from the source tree (no unpacked bundle) finds it here
        println!("cargo:rustc-env=ACECM_CONVERTER_BUILT={}", p.display());
        files.push(("tools/aceconv.exe".into(), p));
    }
    let rev = repo.join("converter").join("UPSTREAM_REV");
    println!("cargo:rerun-if-changed={}", rev.display());
    let rev = std::fs::read_to_string(&rev).map(|s| s.trim().to_string()).unwrap_or_default();
    println!("cargo:rustc-env=ACECM_CONVERTER_REV={rev}");
    // xz with the x86 filter: the two programs are 46 MB, 12 packed (deflate: 18)
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // which files these are, worked out here once: at every start it cost
    // hashing 19 MB before anything was on screen
    let fnv = |h: u64, b: &[u8]| b.iter().fold(h, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3));
    let mut stamp = 0xcbf29ce484222325u64;
    let mut kept = Vec::new();
    let mut src = String::from("/// (path, xz bytes, original size)\npub static FILES: &[(&str, &[u8], usize)] = &[\n");
    for (rel, p) in &files {
        use std::io::Read;
        let raw = std::fs::read(p).unwrap();
        let id = fnv(fnv(0xcbf29ce484222325, rel.as_bytes()), &raw);
        stamp = fnv(stamp, &id.to_le_bytes());
        // packing the two programs takes 40 s: once for each version of them
        let blob = out_dir.join(format!("{id:016x}.xz"));
        kept.push(blob.clone());
        src += &format!("    ({rel:?}, include_bytes!({:?}), {}),\n", blob.to_string_lossy(), raw.len());
        if blob.is_file() {
            continue;
        }
        let mut opts = liblzma::stream::LzmaOptions::new_preset(9).unwrap();
        opts.dict_size((raw.len() as u32).clamp(1 << 16, 32 << 20));
        let mut chain = liblzma::stream::Filters::new();
        if rel.ends_with(".exe") {
            chain.x86();
        }
        chain.lzma2(&opts);
        let enc = liblzma::stream::Stream::new_stream_encoder(&chain, liblzma::stream::Check::Crc32).unwrap();
        let mut z = Vec::new();
        liblzma::read::XzEncoder::new_stream(&raw[..], enc).read_to_end(&mut z).unwrap();
        let part = blob.with_extension("part");
        std::fs::write(&part, z).unwrap();
        std::fs::rename(&part, &blob).unwrap();
    }
    for old in std::fs::read_dir(&out_dir).unwrap().flatten().map(|e| e.path()) {
        if old.extension().is_some_and(|e| e == "xz") && !kept.contains(&old) {
            let _ = std::fs::remove_file(old);
        }
    }
    src += &format!("];\npub static STAMP: &str = \"{stamp:016x}{:x}\";\n", files.len());
    std::fs::write(out_dir.join("bundle_files.rs"), src).unwrap();
}

/// The converter exe to bundle. ACECONV_EXE names a ready one; otherwise
/// converter/ is built with its own cargo run, its own target folder (beside
/// this build's) and its own .cargo/config.toml (static C runtime), so the
/// installed app needs no Visual C++ runtime for it. ACECM_NO_CONVERTER=1
/// skips it (the Convert page then says the converter is missing).
fn converter(repo: &Path) -> Option<PathBuf> {
    println!("cargo:rerun-if-env-changed=ACECONV_EXE");
    println!("cargo:rerun-if-env-changed=ACECM_NO_CONVERTER");
    if let Ok(p) = std::env::var("ACECONV_EXE") {
        let p = PathBuf::from(p);
        if p.is_file() {
            println!("cargo:rerun-if-changed={}", p.display());
            return Some(p);
        }
        println!("cargo:warning=bundle: ACECONV_EXE {} is not a file", p.display());
        return None;
    }
    if std::env::var("ACECM_NO_CONVERTER").map(|v| v == "1").unwrap_or(false) {
        println!("cargo:warning=bundle: ACECM_NO_CONVERTER=1 - built without the converter");
        return None;
    }
    let dir = repo.join("converter");
    if !dir.join("Cargo.toml").is_file() {
        println!("cargo:warning=bundle: converter/ is missing - built without the converter");
        return None;
    }
    for p in ["src", "Cargo.toml", "Cargo.lock", ".cargo", "data"] {
        println!("cargo:rerun-if-changed={}", dir.join(p).display());
    }
    // OUT_DIR = <target>/<profile>/build/<pkg>/out
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let target = out.ancestors().nth(4).map(|t| t.join("converter")).unwrap_or_else(|| out.join("converter"));
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut cmd = std::process::Command::new(cargo);
    cmd.args(["build", "--release", "--locked", "--bin", "aceconv"]).current_dir(&dir);
    // ⚠ this build script's own cargo environment must not leak in: the
    // encoded RUSTFLAGS would replace the converter's static-CRT flags, and
    // the per-package variables describe ACECM, not the converter
    for (k, _) in std::env::vars() {
        let drop = k == "CARGO_ENCODED_RUSTFLAGS" || k == "RUSTFLAGS" || k == "CARGO_TARGET_DIR" || k == "CARGO_MANIFEST_DIR"
            || k == "CARGO_MANIFEST_PATH" || k == "CARGO_MANIFEST_LINKS" || k.starts_with("CARGO_PKG_") || k.starts_with("CARGO_CFG_")
            || k.starts_with("CARGO_FEATURE_") || k.starts_with("DEP_")
            || matches!(k.as_str(), "OUT_DIR" | "TARGET" | "HOST" | "PROFILE" | "OPT_LEVEL" | "DEBUG" | "RUSTC" | "RUSTDOC" | "RUSTC_LINKER" | "CARGO_PRIMARY_PACKAGE");
        if drop {
            cmd.env_remove(&k);
        }
    }
    // after the clean-up above, which drops this build's own target dir
    cmd.env("CARGO_TARGET_DIR", &target);
    // a build that ships (build.py): the folders of this PC do not go into the
    // exe. ACECM_REMAP: from=to|from=to. As --config they are added to the
    // converter's own flags instead of taking their place
    println!("cargo:rerun-if-env-changed=ACECM_REMAP");
    if let Ok(m) = std::env::var("ACECM_REMAP") {
        let flags: Vec<String> = m.split('|').filter(|x| !x.is_empty()).map(|x| format!("'--remap-path-prefix={x}'")).collect();
        for t in ["x86_64-pc-windows-msvc", "x86_64-pc-windows-gnu"] {
            cmd.arg("--config").arg(format!("target.{t}.rustflags=[{}]", flags.join(", ")));
        }
    }
    match cmd.status() {
        Ok(s) if s.success() => {}
        Ok(s) => panic!("building the converter (converter/) failed: {s}"),
        Err(e) => panic!("could not run cargo for the converter: {e}"),
    }
    let exe = target.join("release").join(if cfg!(windows) { "aceconv.exe" } else { "aceconv" });
    if !exe.is_file() {
        panic!("the converter build made no {}", exe.display());
    }
    Some(exe)
}

fn main() {
    bundle();
    // tauri asks cargo to watch this folder; while there is none, cargo runs
    // this script and compiles all of ACECM again at every build
    let _ = std::fs::create_dir_all("capabilities");
    tauri_build::build()
}
