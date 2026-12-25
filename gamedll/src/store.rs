//! The file of finished pipelines: only ever added to. An entry is its
//! length, a check of it, the key and the blob; a tail that was cut off (the
//! game may end at any time) is not read, and the next start writes on from
//! there.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MAGIC: &[u8; 8] = b"ACECMPL2";
/// the magic, and for which graphics driver
const TOP: usize = 16;
/// More than this, and it starts anew.
const MOST: u64 = 400 << 20;
const HEAD: usize = 4 + 4 + 16;

fn check(key: &[u8], blob: &[u8]) -> u32 {
    let mut x = 0x811c_9dc5u32;
    for c in key.chunks(4).chain(blob.chunks(4)) {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        x = (x ^ u32::from_le_bytes(w)).wrapping_mul(0x0100_0193).rotate_left(5);
    }
    x
}

#[derive(Default)]
struct New {
    /// not yet in the file
    entries: Vec<([u8; 16], Vec<u8>)>,
    /// what the file held is of another driver or card
    stale: bool,
    good: u64,
}

pub struct Store {
    at: PathBuf,
    top: [u8; TOP],
    bytes: Vec<u8>,
    index: HashMap<[u8; 16], (usize, usize)>,
    new: Mutex<New>,
}

impl Store {
    /// `driver`: what is written down by another is not read.
    pub fn open(at: &Path, driver: u64) -> Store {
        let mut top = [0u8; TOP];
        top[..8].copy_from_slice(MAGIC);
        top[8..].copy_from_slice(&driver.to_le_bytes());
        let mut bytes = Vec::new();
        if std::fs::metadata(at).is_ok_and(|m| m.len() <= MOST) {
            let _ = std::fs::File::open(at).and_then(|mut f| f.read_to_end(&mut bytes));
        }
        let mut index = HashMap::new();
        let mut o = 0;
        if bytes.get(..TOP) == Some(&top) {
            o = TOP;
            while let Some(h) = bytes.get(o..o + HEAD) {
                let n = u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as usize;
                let c = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
                let Some(b) = bytes.get(o + HEAD..o + HEAD + n).filter(|b| !b.is_empty() && check(&h[8..24], b) == c) else { break };
                let _ = b;
                let mut k = [0u8; 16];
                k.copy_from_slice(&h[8..24]);
                // (the last one with this key counts)
                index.insert(k, (o + HEAD, n));
                o += HEAD + n;
            }
        }
        bytes.truncate(o);
        Store { at: at.into(), top, bytes, index, new: Mutex::new(New { good: o as u64, ..Default::default() }) }
    }

    pub fn get(&self, key: &[u8; 16]) -> Option<&[u8]> {
        self.index.get(key).map(|(o, n)| &self.bytes[*o..*o + *n])
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub fn add(&self, key: [u8; 16], blob: Vec<u8>) {
        if let Ok(mut n) = self.new.lock() {
            n.entries.push((key, blob));
        }
    }

    /// Refused by Direct3D: what is in the file is of no use any more.
    pub fn stale(&self) {
        if let Ok(mut n) = self.new.lock() {
            n.stale = true;
        }
    }

    pub fn waiting(&self) -> usize {
        self.new.lock().map(|n| n.entries.len()).unwrap_or(0)
    }

    /// Write down what is new.
    pub fn save(&self) -> std::io::Result<()> {
        let (list, fresh, good) = {
            let Ok(mut n) = self.new.lock() else { return Ok(()) };
            if n.entries.is_empty() {
                return Ok(());
            }
            let fresh = n.stale || n.good < TOP as u64;
            n.stale = false;
            (std::mem::take(&mut n.entries), fresh, n.good)
        };
        let mut b = Vec::new();
        if fresh {
            b.extend_from_slice(&self.top);
        }
        for (k, blob) in &list {
            b.extend_from_slice(&(blob.len() as u32).to_le_bytes());
            b.extend_from_slice(&check(k, blob).to_le_bytes());
            b.extend_from_slice(k);
            b.extend_from_slice(blob);
        }
        if let Some(d) = self.at.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&self.at)?;
        let from = if fresh { 0 } else { good };
        // (what follows the last whole entry goes)
        f.set_len(from)?;
        f.seek(SeekFrom::Start(from))?;
        f.write_all(&b)?;
        if let Ok(mut n) = self.new.lock() {
            n.good = from + b.len() as u64;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_added_to_and_cut_off() {
        let at = std::env::temp_dir().join(format!("acecm_start_{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&at);
        let open = || Store::open(&at, 7);
        let s = open();
        assert!(s.is_empty());
        s.add([1; 16], vec![5; 1000]);
        s.add([2; 16], vec![6; 33]);
        s.save().unwrap();
        s.add([3; 16], vec![7; 10]);
        s.save().unwrap();
        s.save().unwrap();
        let s = open();
        assert_eq!((s.len(), s.get(&[1; 16]), s.get(&[2; 16]), s.get(&[4; 16])), (3, Some(&[5; 1000][..]), Some(&[6; 33][..]), None));
        // the end is lost: the rest stays, and it goes on from there
        let whole = std::fs::read(&at).unwrap();
        std::fs::write(&at, &whole[..whole.len() - 3]).unwrap();
        let s = open();
        assert_eq!((s.len(), s.get(&[3; 16])), (2, None));
        // (and the same key again: the later one)
        s.add([2; 16], vec![8; 4]);
        s.save().unwrap();
        let s = open();
        assert_eq!((s.len(), s.get(&[2; 16])), (2, Some(&[8; 4][..])));
        // damaged in the middle: up to there
        let mut b = std::fs::read(&at).unwrap();
        b[TOP + HEAD + 1000 + HEAD + 5] ^= 1;
        std::fs::write(&at, &b).unwrap();
        assert_eq!(open().len(), 1);
        // refused: only the new ones
        let s = open();
        s.stale();
        s.add([9; 16], vec![1; 9]);
        s.save().unwrap();
        assert_eq!((open().len(), open().get(&[9; 16])), (1, Some(&[1; 9][..])));
        // another driver: nothing of it, and it starts anew
        let s = Store::open(&at, 8);
        assert!(s.is_empty());
        s.add([1; 16], vec![2; 5]);
        s.save().unwrap();
        assert_eq!((Store::open(&at, 8).len(), open().len()), (1, 0));
        std::fs::write(&at, b"something else").unwrap();
        assert!(open().is_empty());
        std::fs::remove_file(&at).unwrap();
    }
}
