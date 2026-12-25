//! A pipeline state stream (D3D12_PIPELINE_STATE_STREAM_DESC): what is in
//! it, and one with a cached blob added.

/// Bytes a part takes in the stream, its type word and padding with it.
fn size_of(kind: u32) -> Option<usize> {
    Some(match kind {
        0 => 16,                       // the root signature (a pointer)
        1..=6 | 24 | 25 => 24,         // shaders: pointer, length
        7 => 40,                       // stream output
        8 => 336,                      // blend
        9 | 13 | 14 | 16 | 18 | 20 => 8,
        10 | 27 | 28 => 48,            // rasterizer
        11 => 56,                      // depth, stencil
        12 => 24,                      // input layout: pointer, count
        15 => 40,                      // target formats
        17 => 16,                      // samples
        19 => 24,                      // a cached blob: pointer, length
        21 | 26 => 64,                 // depth, stencil 1 and 2
        22 => 32,                      // view instancing
        _ => return None,
    })
}
const CACHED: u32 = 19;

/// Two different 64 bit hashes over the same bytes.
struct Mix(u64, u64);

impl Mix {
    fn bytes(&mut self, b: &[u8]) {
        self.word(b.len() as u64);
        for c in b.chunks(8) {
            let mut w = [0u8; 8];
            w[..c.len()].copy_from_slice(c);
            self.word(u64::from_le_bytes(w));
        }
    }
    fn word(&mut self, w: u64) {
        self.0 = (self.0 ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 ^= self.0 >> 32;
        self.1 = (self.1.rotate_left(27) ^ w).wrapping_mul(0xc2b2_ae3d_27d4_eb4f).wrapping_add(0x1656_67b1_9e37_79f9);
        self.1 ^= self.1 >> 29;
    }
    fn done(&self) -> [u8; 16] {
        let mut k = [0u8; 16];
        k[..8].copy_from_slice(&self.0.to_le_bytes());
        k[8..].copy_from_slice(&self.1.to_le_bytes());
        k
    }
}

/// `n` bytes at `p`, none for a null pointer.
///
/// # Safety
/// `p` is null or has `n` readable bytes.
unsafe fn at<'a>(p: usize, n: usize) -> &'a [u8] {
    if p == 0 { &[] } else { std::slice::from_raw_parts(p as *const u8, n) }
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn ptr_at(b: &[u8], o: usize) -> Option<usize> {
    Some(u64::from_le_bytes(b.get(o..o + 8)?.try_into().ok()?) as usize)
}

/// 16 bytes that stand for `b`.
pub fn digest(b: &[u8]) -> [u8; 16] {
    let mut m = Mix(0x243f_6a88_85a3_08d3, 0x1319_8a2e_0370_7344);
    m.bytes(b);
    m.done()
}

/// What the request is, in 16 bytes: its shaders and states by content. The
/// root signature is only a pointer here: `root` knows what it was made of.
/// None: there is something in it that is not known here.
///
/// # Safety
/// The pointers in the stream are good, as for Direct3D itself.
pub unsafe fn key(s: &[u8], root: impl Fn(usize) -> Option<[u8; 16]>) -> Option<[u8; 16]> {
    let (mut o, mut m, mut shaders) = (0usize, Mix(0x243f_6a88_85a3_08d3, 0x1319_8a2e_0370_7344), 0);
    // (the last part may end without its padding)
    while o + 8 <= s.len() {
        let kind = u32_at(s, o)?;
        let n = size_of(kind)?;
        m.word(kind as u64);
        match kind {
            0 => match ptr_at(s, o + 8)? {
                0 => {}
                p => m.bytes(&root(p)?),
            },
            1..=6 | 24 | 25 => {
                let (p, len) = (ptr_at(s, o + 8)?, ptr_at(s, o + 16)?);
                let b = at(p, len);
                shaders += !b.is_empty() as u32;
                m.bytes(b);
            }
            12 => {
                // each: name (a text), index, format, slot, offset, class, step
                let (p, count) = (ptr_at(s, o + 8)?, u32_at(s, o + 16)? as usize);
                if count > 64 {
                    return None;
                }
                for i in 0..if p == 0 { 0 } else { count } {
                    let e = at(p + i * 32, 32);
                    let name = ptr_at(e, 0)?;
                    if name != 0 {
                        m.bytes(std::ffi::CStr::from_ptr(name as *const _).to_bytes());
                    }
                    m.bytes(&e[8..32]);
                }
            }
            // with pointers of their own, and not used by the game
            7 | 22 => return None,
            CACHED => {
                if ptr_at(s, o + 8)? != 0 {
                    return None;
                }
            }
            _ => {
                let len = match kind { 8 => 328, 10 | 27 => 44, 28 => 40, 11 => 52, 15 => 36, 17 => 8, 21 | 26 => 56, _ => 4 };
                m.bytes(s.get(o + 4..o + 4 + len)?);
            }
        }
        o += n;
    }
    if shaders == 0 {
        return None;
    }
    Some(m.done())
}

/// The same request with `blob` as its cached pipeline. (Words, for the
/// alignment; the length in bytes is that of the whole.)
pub fn with_blob(s: &[u8], blob: &[u8]) -> Vec<u64> {
    let mut v = vec![0u64; s.len().div_ceil(8) + 3];
    for (w, c) in v.iter_mut().zip(s.chunks(8)) {
        let mut b = [0u8; 8];
        b[..c.len()].copy_from_slice(c);
        *w = u64::from_le_bytes(b);
    }
    let n = v.len();
    v[n - 3] = CACHED as u64;
    v[n - 2] = blob.as_ptr() as u64;
    v[n - 1] = blob.len() as u64;
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(shader: &[u8], root: u64, format: u32) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(0u64.to_le_bytes());
        b.extend(root.to_le_bytes());
        b.extend(1u64.to_le_bytes());
        b.extend((shader.as_ptr() as u64).to_le_bytes());
        b.extend((shader.len() as u64).to_le_bytes());
        b.extend(16u32.to_le_bytes());
        b.extend(format.to_le_bytes());
        // samples last, without its padding
        for x in [17u32, 1, 0] {
            b.extend(x.to_le_bytes());
        }
        b
    }

    #[test]
    fn a_key_is_the_content() {
        let (a, same, other) = (b"a shader of some length".to_vec(), b"a shader of some length".to_vec(), b"a shader of some lengtH".to_vec());
        // 1 and 77 are the same root signature, 2 is another, 3 unknown
        let root = |p: usize| match p { 1 | 77 => Some(digest(b"one")), 2 => Some(digest(b"two")), _ => None };
        let key = |s: &[u8]| unsafe { super::key(s, root) };
        {
            let k = key(&stream(&a, 1, 40)).unwrap();
            assert_ne!(key(&stream(&a, 2, 40)), Some(k));
            assert_eq!(key(&stream(&a, 3, 40)), None);
            // elsewhere in memory: the same
            assert_eq!(key(&stream(&same, 77, 40)), Some(k));
            assert_ne!(key(&stream(&other, 1, 40)), Some(k));
            assert_ne!(key(&stream(&a, 1, 41)), Some(k));
            // something unknown, cut off, or without a shader: hands off
            let mut odd = stream(&a, 1, 40);
            odd[0] = 99;
            assert_eq!(key(&odd), None);
            assert_eq!(key(&stream(&a, 1, 40)[..36]), None);
            assert_eq!(key(&[]), None);
        }
    }

    #[test]
    fn the_blob_is_the_last_part() {
        let (a, blob) = (b"shader".to_vec(), vec![7u8; 100]);
        let s = stream(&a, 1, 40);
        assert_eq!(s.len() % 8, 4);
        let v = with_blob(&s, &blob);
        let b: Vec<u8> = v.iter().flat_map(|w| w.to_le_bytes()).collect();
        assert_eq!(&b[..s.len()], &s[..]);
        assert_eq!((b.len() - 24) % 8, 0);
        assert_eq!((v[v.len() - 3], v[v.len() - 2], v[v.len() - 1]), (19, blob.as_ptr() as u64, 100));
        // and one that has a blob is left alone
        assert_eq!(unsafe { key(&b, |_| Some([0; 16])) }, None);
    }
}
