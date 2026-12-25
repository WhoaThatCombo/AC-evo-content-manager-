//! propshapes <list of mesh paths> <out.bin> [triangles] : the game's things as the editor would get them,
//! for a sheet of pictures. Per mesh: tris u32, until f32, lo, hi, then per triangle 9 f32 and 3 f32 colours.
use std::io::Write;
pub fn main() {
    let a: Vec<String> = crate::args().collect();
    let most: usize = a.get(3).and_then(|x| x.parse().ok()).unwrap_or(900);
    let pkg = aceconv::io::kspkg::Pkg::open(&aceconv::io::gamedir::evo_content()).unwrap();
    let r = aceconv::map::gamethings::Reader::new(&pkg);
    let mut o = std::io::BufWriter::new(std::fs::File::create(&a[2]).unwrap());
    for l in std::fs::read_to_string(&a[1]).unwrap().lines() {
        let m = r.read(&l.replace('/', "\\"), most).unwrap_or_default();
        o.write_all(&(m.buf.tris() as u32).to_le_bytes()).unwrap();
        let mut f = |x: f32| o.write_all(&x.to_le_bytes()).unwrap();
        f(m.until);
        m.lo.iter().chain(&m.hi).for_each(|x| f(*x));
        for (t, c) in m.buf.idx.chunks_exact(3).zip(&m.col) {
            t.iter().for_each(|i| m.buf.pos[*i as usize].iter().for_each(|x| f(*x)));
            c.iter().for_each(|x| f(*x as f32));
        }
    }
}
