//! Print the entities of a loose .scene whose name holds a text.
//!
//! cargo run --release --example dirdump -- <file.scene> <text>

use aceconv::io::pb::{Msg, Val};

fn dump(m: &Msg, pad: usize) {
    for f in &m.fields {
        let p = "  ".repeat(pad);
        match &f.val {
            Val::Varint(v) => println!("{p}f{} = {v}", f.num),
            Val::F32(b) => println!("{p}f{} = {}f", f.num, f32::from_le_bytes(*b)),
            Val::F64(b) => println!("{p}f{} = {:x}", f.num, u64::from_le_bytes(*b)),
            Val::Msg(s) => { println!("{p}f{}", f.num); dump(s, pad + 1) }
            Val::Bytes(b) if !b.is_empty() && b.iter().all(|c| (0x20..0x7f).contains(c)) => println!("{p}f{} = {:?}", f.num, String::from_utf8_lossy(b)),
            Val::Bytes(b) => match Msg::parse(b) { Ok(s) if b.len() < 4000 => { println!("{p}f{}", f.num); dump(&s, pad + 1) } _ => println!("{p}f{} = <{} bytes>", f.num, b.len()) },
        }
    }
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let m = Msg::parse(&std::fs::read(&a[1])?)?;
    for e in m.subs(2).iter().filter(|e| e.str(1).unwrap_or_default().contains(&a[2])).take(std::env::args().nth(3).and_then(|n| n.parse().ok()).unwrap_or(6)) {
        println!("== {}", e.str(1).unwrap_or_default());
        dump(e, 1);
    }
    Ok(())
}
