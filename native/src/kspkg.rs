//! Reading Kunos .kspkg archives - ported from acecm/kspkg.py.
//!
//! ```text
//! [data region: every file XOR'd with the engine key; the key phase RESETS
//!  TO 0 at each file's own start]
//! [fixed 64 MiB table: one 256-byte bucket per path, phase 0 per bucket]
//! bucket: [0:N] NUL-terminated path (backslashes) [232:240] u64 FNV-1a-64
//!         id of the path as UTF-16LE  [240:244] u32 size  [248:256] u64 offset
//! ```
//! ⚠ `.texturemips` are stored UNENCRYPTED (mip pages stream straight off
//! disk); decrypting them turns them into noise that looks like a tiling bug.
//! ⚠ Offsets need all 64 bits - Kunos's own content.kspkg is ~74 GB.
#![allow(dead_code)]

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const KEY: [u8; 8] = [0xc1, 0x35, 0x11, 0x7d, 0xa9, 0x21, 0x97, 0x9f];
pub const BUCKET: usize = 256;
pub const TABLE: u64 = 64 * 1024 * 1024;

/// XOR with the engine key, phase taken from `offset` (relative to the
/// start of the thing being decrypted - a file, or the table).
pub fn decrypt(buf: &mut [u8], offset: u64) {
    let ph = (offset % 8) as usize;
    let key: [u8; 8] = std::array::from_fn(|i| KEY[(i + ph) % 8]);
    let word = u64::from_ne_bytes(key);
    let (words, rest) = buf.as_chunks_mut::<8>();
    for w in words {
        *w = (u64::from_ne_bytes(*w) ^ word).to_ne_bytes();
    }
    for (b, k) in rest.iter_mut().zip(key) {
        *b ^= k;
    }
}

fn plain(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".texturemips")
}

/// The file name of an entry. ⚠ Entries use Windows separators, so this is
/// NOT Path::file_name on Linux (a backslash is a normal character there).
pub fn entry_name(entry: &str) -> &str {
    entry.rsplit(['\\', '/']).next().unwrap_or(entry)
}

pub fn entry_dir(entry: &str) -> String {
    let n = entry.replace('/', "\\");
    n.rsplit_once('\\').map(|(d, _)| d.to_string()).unwrap_or_default()
}

pub const FNV_BASIS: u64 = 0xcbf29ce484222325;
pub const FNV_PRIME: u64 = 0x100000001b3;

/// The record's sort key: FNV-1a-64 over the path as UTF-16LE (as given -
/// the hash is case-sensitive).
pub fn entry_id(path: &str) -> u64 {
    let mut h = FNV_BASIS;
    for u in path.encode_utf16() {
        for c in u.to_le_bytes() {
            h = (h ^ c as u64).wrapping_mul(FNV_PRIME);
        }
    }
    h
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: String,
    pub size: u32,
    pub offset: u64,
}

fn parse_bucket(dec: &[u8]) -> Option<Entry> {
    let end = dec.iter().position(|&b| b == 0)?;
    if end == 0 {
        return None;
    }
    let path = std::str::from_utf8(&dec[..end]).ok()?;
    if !path.contains('\\') {
        return None;
    }
    let size = u32::from_le_bytes(dec[240..244].try_into().unwrap());
    let offset = u64::from_le_bytes(dec[248..256].try_into().unwrap());
    Some(Entry { path: path.to_string(), size, offset })
}

/// Every named entry. ⚠ Empty for a file too small to BE an archive (a
/// partial download in a mods folder must not abort the whole scan).
pub fn entries(path: &Path) -> std::io::Result<Vec<Entry>> {
    entries_under(path, "")
}

/// Every entry whose path starts with `prefix` (backslashes, any case):
/// most callers want one folder of the game's 250,000 files, and a string
/// for each of the others was most of the time. (Compared up to the first
/// character that is not plain ASCII.)
pub fn entries_under(path: &Path, prefix: &str) -> std::io::Result<Vec<Entry>> {
    let prefix = prefix.as_bytes();
    let prefix = &prefix[..prefix.iter().position(|b| !b.is_ascii()).unwrap_or(prefix.len())];
    if prefix.len() >= 232 {
        return Ok(vec![]); // longer than any path in the table
    }
    let total = std::fs::metadata(path)?.len();
    if total < TABLE {
        return Ok(vec![]);
    }
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(total - TABLE))?;
    // most buckets are empty and hold the bare keystream; skip those undecrypted
    let mut filler = [0u8; BUCKET];
    decrypt(&mut filler, 0);
    let mut out = vec![];
    let mut chunk = vec![0u8; BUCKET * 4096];
    let mut left = TABLE as usize;
    while left > 0 {
        let want = chunk.len().min(left);
        f.read_exact(&mut chunk[..want])?;
        left -= want;
        for b in chunk[..want].chunks_exact_mut(BUCKET) {
            if *b == filler[..] {
                continue;
            }
            // buckets are 256-aligned: always phase 0
            let (head, tail) = b.split_at_mut((prefix.len() + 7) & !7);
            decrypt(head, 0);
            if !head[..prefix.len()].iter().zip(prefix).all(|(a, p)| a.eq_ignore_ascii_case(p) || (*a == b'/' && *p == b'\\')) {
                continue;
            }
            decrypt(tail, 0);
            if let Some(e) = parse_bucket(b) {
                out.push(e);
            }
        }
    }
    Ok(out)
}

/// Is this still the archive we read? Its size, its time to the nanosecond
/// and the first 256 records of its table, without reading all 64 MB.
pub fn fingerprint(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let m = f.metadata()?;
    let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
    let mut head = Vec::new();
    if m.len() >= TABLE {
        f.seek(SeekFrom::Start(m.len() - TABLE))?;
        f.take(256 * BUCKET as u64).read_to_end(&mut head)?;
    }
    let mut h = FNV_BASIS;
    for w in head.chunks_exact(8) {
        h = (h ^ u64::from_le_bytes(w.try_into().unwrap())).wrapping_mul(FNV_PRIME);
        h ^= h >> 29;
    }
    Ok(format!("{}:{t}:{h:016x}", m.len()))
}

/// The bytes of one entry, decrypted unless it is a .texturemips.
pub fn read_entry(f: &mut File, e: &Entry) -> std::io::Result<Vec<u8>> {
    f.seek(SeekFrom::Start(e.offset))?;
    let mut buf = vec![0u8; e.size as usize];
    f.read_exact(&mut buf)?;
    if !plain(&e.path) {
        decrypt(&mut buf, 0);
    }
    Ok(buf)
}

/// One entry by exact path WITHOUT scanning: the table is a dense array
/// sorted by entry_id, so this is a binary search of ~18 bucket reads.
/// ⚠ the empty tail is marked by a zero id, NOT the kind field (0 is a real
/// kind). ⚠ equal ids are walked - a hash collision must not return the
/// wrong file.
pub fn find_entry(path: &Path, entry_path: &str) -> std::io::Result<Option<Entry>> {
    let total = std::fs::metadata(path)?.len();
    if total < TABLE {
        return Ok(None);
    }
    let start = total - TABLE;
    let mut f = File::open(path)?;
    let mut rec = |i: u64| -> std::io::Result<[u8; BUCKET]> {
        let mut b = [0u8; BUCKET];
        f.seek(SeekFrom::Start(start + i * BUCKET as u64))?;
        f.read_exact(&mut b)?;
        decrypt(&mut b, 0);
        Ok(b)
    };
    let id = |b: &[u8; BUCKET]| u64::from_le_bytes(b[232..240].try_into().unwrap());
    let (mut lo, mut hi) = (0u64, TABLE / BUCKET as u64);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if id(&rec(mid)?) != 0 { lo = mid + 1 } else { hi = mid }
    }
    let count = lo;
    let want = entry_id(entry_path);
    let (mut lo, mut hi) = (0u64, count);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if id(&rec(mid)?) < want { lo = mid + 1 } else { hi = mid }
    }
    let target = entry_path.to_lowercase();
    let mut i = lo;
    while i < count {
        let b = rec(i)?;
        if id(&b) != want {
            break;
        }
        if let Some(e) = parse_bucket(&b) {
            if e.path.to_lowercase() == target {
                return Ok(Some(e));
            }
        }
        i += 1;
    }
    Ok(None)
}

/// Extract one entry by exact path (case-insensitive) to `dst`.
pub fn extract_one(path: &Path, entry_path: &str, dst: &Path) -> std::io::Result<bool> {
    let e = match find_entry(path, entry_path)? {
        Some(e) => e,
        None => {
            let t = entry_path.to_lowercase();
            match entries(path)?.into_iter().find(|e| e.size > 0 && e.path.to_lowercase() == t) {
                Some(e) => e,
                None => return Ok(false),
            }
        }
    };
    let mut f = File::open(path)?;
    let data = read_entry(&mut f, &e)?;
    if let Some(d) = dst.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(dst, data)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decrypt_at_any_phase() {
        for off in 0..9u64 {
            for n in 0..20usize {
                let mut b: Vec<u8> = (0..n as u8).collect();
                decrypt(&mut b, off);
                let want: Vec<u8> = (0..n).map(|i| i as u8 ^ KEY[(i + off as usize) % 8]).collect();
                assert_eq!(b, want);
            }
        }
    }

    #[test]
    fn a_folder_of_an_archive() {
        let dir = crate::safefs::test_dir().join(format!("kspkg_under_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.kspkg");
        let names = ["content\\cars\\a\\x.mesh", "Content\\Cars\\b\\y.mesh", "content\\tracks\\t\\z.mesh", "system\\q"];
        let mut table = vec![0u8; TABLE as usize];
        for (i, n) in names.iter().enumerate() {
            let b = &mut table[i * BUCKET..(i + 1) * BUCKET];
            b[..n.len()].copy_from_slice(n.as_bytes());
            b[240..244].copy_from_slice(&(i as u32 + 1).to_le_bytes());
            b[248..256].copy_from_slice(&(i as u64 * 10).to_le_bytes());
        }
        decrypt(&mut table, 0);
        std::fs::write(&p, &table).unwrap();
        let get = |pre: &str| entries_under(&p, pre).unwrap().into_iter().map(|e| (e.path, e.size, e.offset)).collect::<Vec<_>>();
        assert_eq!(get("").len(), 4);
        assert_eq!(get("content\\cars\\"), vec![(names[0].to_string(), 1, 0), (names[1].to_string(), 2, 10)]);
        assert_eq!(get("content\\tracks\\t\\"), vec![(names[2].to_string(), 3, 20)]);
        assert!(get("content\\cars\\a\\x.mesh.longer").is_empty());
        // the same archive again; another one after a change
        let id = fingerprint(&p).unwrap();
        assert_eq!(id, fingerprint(&p).unwrap());
        table[7] ^= 1;
        std::fs::write(&p, &table).unwrap();
        assert_ne!(id, fingerprint(&p).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fnv_utf16() {
        // FNV-1a-64 of "" is the basis; of "a" in UTF-16LE is two bytes
        assert_eq!(entry_id(""), FNV_BASIS);
        let mut h = FNV_BASIS;
        for c in [b'a', 0u8] { h = (h ^ c as u64).wrapping_mul(FNV_PRIME); }
        assert_eq!(entry_id("a"), h);
    }

    #[test]
    fn names() {
        assert_eq!(entry_name("content\\cars\\ks_x\\a.json"), "a.json");
        assert_eq!(entry_dir("content\\cars\\ks_x\\a.json"), "content\\cars\\ks_x");
        assert_eq!(entry_dir("a.json"), "");
    }
}
