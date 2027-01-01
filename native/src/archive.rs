//! Zip, 7z and tar (plain or gzip) behind one face - what install.py did with
//! zipfile and `tarfile.open(path, "r:*")`.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

pub struct Entry {
    pub name: String,
    pub size: u64,
    /// compressed size (zip only)
    pub packed: Option<u64>,
}

fn is_zip(path: &Path) -> bool {
    path.to_string_lossy().to_lowercase().ends_with(".zip")
}

/// The archive kinds that hold a car's or a track's files by name, as people
/// share them. ⚠ Not .rar: every free unpacker for it is under a licence that
/// does not go with ours.
pub fn is_zip_or_7z(path: &str) -> bool {
    let low = path.to_lowercase();
    low.ends_with(".zip") || low.ends_with(".7z")
}

fn is_7z(path: &Path) -> bool {
    path.to_string_lossy().to_lowercase().ends_with(".7z")
}

/// ⚠ 7z packs many files as one stream: one pass over it in order is as fast
/// as a zip, a jump to one file unpacks everything before it.
fn open_7z(path: &Path) -> Result<sevenz_rust2::ArchiveReader<File>, String> {
    let f = File::open(path).map_err(|e| e.to_string())?;
    sevenz_rust2::ArchiveReader::new_with_memory_limit(f, sevenz_rust2::Password::empty(), MEMORY_7Z_KB).map_err(words_7z)
}

/// The window an archive may ask for (7-Zip's "ultra" takes 64 MB). ⚠ The
/// file says how much it wants: without a limit a small one takes 4 GB.
const MEMORY_7Z_KB: usize = 1 << 20;

fn words_7z(e: sevenz_rust2::Error) -> String {
    use sevenz_rust2::Error as E;
    match e {
        E::PasswordRequired | E::MaybeBadPassword(_) => "it has a password - unpack it first".into(),
        // (this build reads no AES, the one thing a password uses)
        E::UnsupportedCompressionMethod(m) if m.contains("AES") => "it has a password - unpack it first".into(),
        E::UnsupportedCompressionMethod(m) => format!("packed in a way that can't be read here ({m}) - unpack it first"),
        E::MaxMemLimited { .. } => "it needs more than 1 GB of memory to unpack - unpack it yourself first".into(),
        E::BadSignature(_) => "not a .7z file, or only part of one".into(),
        E::ExternalUnsupported | E::UnsupportedVersion { .. } => "not a .7z this version can read".into(),
        e => e.to_string(),
    }
}

fn tar_reader(path: &Path) -> std::io::Result<Box<dyn Read>> {
    let mut f = BufReader::new(File::open(path)?);
    let mut magic = [0u8; 2];
    let n = f.read(&mut magic)?;
    let f = BufReader::new(File::open(path)?);
    let _ = n;
    if magic == [0x1f, 0x8b] {
        Ok(Box::new(flate2::read::GzDecoder::new(f)))
    } else {
        Ok(Box::new(f))
    }
}

fn tar_name(e: &tar::Entry<'_, Box<dyn Read>>) -> String {
    e.path().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default()
}

fn tar_is_file(e: &tar::Entry<'_, Box<dyn Read>>) -> bool {
    matches!(e.header().entry_type(), tar::EntryType::Regular | tar::EntryType::Continuous)
}

/// Every FILE in the archive (directories left out).
pub fn entries(path: &Path) -> Result<Vec<Entry>, String> {
    if is_zip(path) {
        let mut z = zip::ZipArchive::new(File::open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for i in 0..z.len() {
            let f = z.by_index_raw(i).map_err(|e| e.to_string())?;
            if f.is_dir() {
                continue;
            }
            out.push(Entry { name: f.name().to_string(), size: f.size(), packed: Some(f.compressed_size()) });
        }
        return Ok(out);
    }
    if is_7z(path) {
        let r = open_7z(path)?;
        return Ok(r.archive().files.iter().filter(|f| !f.is_directory() && !f.is_anti_item())
            .map(|f| Entry { name: f.name().to_string(), size: f.size(), packed: None }).collect());
    }
    let mut t = tar::Archive::new(tar_reader(path).map_err(|e| e.to_string())?);
    let mut out = Vec::new();
    for e in t.entries().map_err(|e| e.to_string())? {
        let e = e.map_err(|e| e.to_string())?;
        if tar_is_file(&e) {
            out.push(Entry { name: tar_name(&e), size: e.header().size().unwrap_or(0), packed: None });
        }
    }
    Ok(out)
}

/// Every member name, files only (install._archive_names).
pub fn names(path: &Path) -> Vec<String> {
    entries(path).map(|v| v.into_iter().map(|e| e.name).collect()).unwrap_or_default()
}

/// A member's reader that yields at most its DECLARED size and fails if the
/// stream holds more. ⚠ The zip crate bounds the compressed input, not the
/// output: a member declaring 1 KB could inflate to 100 GB and fill the
/// disk past every archive_budget check (Python's zipfile stops at the
/// declared size).
struct Capped<'a> {
    inner: &'a mut dyn Read,
    left: u64,
}

impl Read for Capped<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            let mut probe = [0u8; 1];
            return match self.inner.read(&mut probe)? {
                0 => Ok(0),
                _ => Err(std::io::Error::other("archive member is larger than it declares")),
            };
        }
        let want = buf.len().min(self.left as usize);
        let n = self.inner.read(&mut buf[..want])?;
        self.left -= n as u64;
        Ok(n)
    }
}

/// Call `f(name, size, reader)` for each file, in archive order; `f`
/// returns false to stop early.
pub fn each_file(path: &Path, mut f: impl FnMut(&str, u64, &mut dyn Read) -> Result<bool, String>) -> Result<(), String> {
    if is_zip(path) {
        let mut z = zip::ZipArchive::new(File::open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        for i in 0..z.len() {
            let mut m = z.by_index(i).map_err(|e| e.to_string())?;
            if m.is_dir() {
                continue;
            }
            let (name, size) = (m.name().to_string(), m.size());
            let mut capped = Capped { inner: &mut m, left: size };
            if !f(&name, size, &mut capped)? {
                break;
            }
        }
        return Ok(());
    }
    if is_7z(path) {
        use sevenz_rust2::EntryDecision::{Continue, Stop};
        // what `f` said, past the library's own error type
        let mut told = None;
        // ⚠ not for_each_entries: false there ends one block, not the loop
        let r = open_7z(path)?.for_each_entries_with_decision(|e, r| {
            if e.is_directory() || e.is_anti_item() {
                return Ok(Continue);
            }
            Ok(match f(e.name(), e.size(), &mut Capped { inner: r, left: e.size() }) {
                Ok(true) => Continue,
                Ok(false) => Stop,
                Err(e) => {
                    told = Some(e);
                    Stop
                }
            })
        });
        return match told {
            Some(e) => Err(e),
            None => r.map_err(words_7z),
        };
    }
    let mut t = tar::Archive::new(tar_reader(path).map_err(|e| e.to_string())?);
    for e in t.entries().map_err(|e| e.to_string())? {
        let mut e = e.map_err(|e| e.to_string())?;
        if !tar_is_file(&e) {
            continue;
        }
        let (name, size) = (tar_name(&e), e.header().size().unwrap_or(0));
        if !f(&name, size, &mut e)? {
            break;
        }
    }
    Ok(())
}

/// Biggest member read_member() will hold in memory (sidecars and markers
/// are a few KB).
const MEMBER_CAP: u64 = 4 << 20;

/// One member's bytes by exact name (None past MEMBER_CAP).
pub fn read_member(path: &Path, want: &str) -> Option<Vec<u8>> {
    let mut out = None;
    let _ = each_file(path, |name, size, r| {
        if name == want {
            if size > MEMBER_CAP {
                return Ok(false);
            }
            let mut b = Vec::new();
            r.read_to_end(&mut b).map_err(|e| e.to_string())?;
            out = Some(b);
            return Ok(false);
        }
        Ok(true)
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_members_read_whole_and_capped() {
        use std::io::Write;
        let p = std::env::temp_dir().join(format!("acecm_cap_{}.zip", std::process::id()));
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
            z.start_file("a/b.txt", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(&vec![7u8; 100_000]).unwrap();
            z.finish().unwrap();
        }
        let mut n = 0;
        each_file(&p, |name, size, r| {
            let mut v = Vec::new();
            r.read_to_end(&mut v).map_err(|e| e.to_string())?;
            assert_eq!((name, size, v.len()), ("a/b.txt", 100_000, 100_000));
            n += 1;
            Ok(true)
        }).unwrap();
        assert_eq!(n, 1);
        assert_eq!(read_member(&p, "a/b.txt").map(|v| v.len()), Some(100_000));
        let _ = std::fs::remove_file(p);
    }

    /// Three files in two blocks (one solid of two), an empty one and a folder.
    const SEVEN: &[u8] = include_bytes!("../tests/three.7z");

    #[test]
    fn a_7z_is_read_like_a_zip() {
        let d = std::env::temp_dir().join(format!("acecm_7z_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("Three.7Z");
        std::fs::write(&p, SEVEN).unwrap();
        let mut names = names(&p);
        names.sort();
        assert_eq!(names, ["empty.txt", "my car/a.txt", "my car/b.txt", "other.bin"]);
        let all = || {
            let mut got = Vec::new();
            // (nothing is read of a.txt: b.txt must be whole all the same)
            each_file(&p, |n, size, r| {
                let mut v = Vec::new();
                if n != "my car/a.txt" {
                    r.read_to_end(&mut v).map_err(|e| e.to_string())?;
                    assert_eq!(v.len() as u64, size, "{n}");
                }
                got.push((n.to_string(), v));
                Ok(true)
            }).unwrap();
            got
        };
        let got = all();
        assert_eq!(got.len(), 4);
        assert_eq!(got.iter().find(|g| g.0 == "my car/b.txt").unwrap().1, b"second\n".repeat(500));
        assert_eq!(read_member(&p, "other.bin").map(|v| v.len()), Some(70_000));
        // false and an error both end it, over the blocks too
        for stop in [Ok(false), Err("no".to_string())] {
            let mut n = 0;
            let r = each_file(&p, |_, _, _| { n += 1; stop.clone() });
            assert_eq!((n, r.is_err()), (1, stop.is_err()));
        }
        // half of it, and something else under that name: words, no panic
        for bad in [&SEVEN[..SEVEN.len() / 2], &b"PK\x03\x04 not this"[..], &[][..]] {
            std::fs::write(&p, bad).unwrap();
            assert!(entries(&p).is_err() && each_file(&p, |_, _, _| Ok(true)).is_err());
        }
        let _ = std::fs::remove_dir_all(d);
    }
}
