//! Every physics file the converter writes for an AC1 car (or a stock car
//! holds), as one json line per car: CarData, the stock setup, its limits,
//! the tyres as field-number trees, every `.curve` they name, plus the
//! stage's derived numbers and notes and the AC1 inis. For checks written
//! outside the converter. Read-only on both installs.
//!
//! cargo run --release --example dev -- physaudit ac1 <car dir> ...
//! cargo run --release --example dev -- physaudit stock [CarData path ...]

use aceconv::car::{csp, frame, identity, physics};
use aceconv::files::Files;
use aceconv::io::kspkg::Pkg;
use aceconv::io::pb::{Msg, Val};
use serde_json::{json, Map, Value};

fn tree(m: &Msg, paths: &mut Vec<String>) -> Value {
    let mut o = Map::new();
    for f in &m.fields {
        let v = match &f.val {
            Val::Varint(v) => json!(*v),
            Val::F32(b) => json!(f32::from_le_bytes(*b)),
            Val::F64(b) => json!(f64::from_le_bytes(*b)),
            Val::Msg(s) => tree(s, paths),
            Val::Bytes(b) => {
                if !b.is_empty() && b.iter().all(|c| (0x20..0x7f).contains(c)) {
                    let s = String::from_utf8_lossy(b).into_owned();
                    if s.starts_with("content") {
                        paths.push(s.clone());
                    }
                    json!(s)
                } else if let Ok(s) = Msg::parse(b) {
                    tree(&s, paths)
                } else {
                    json!(format!("<{} bytes>", b.len()))
                }
            }
        };
        o.entry(f.num.to_string()).or_insert_with(|| json!([])).as_array_mut().unwrap().push(v);
    }
    Value::Object(o)
}

fn package(cdp: &str, get: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<Map<String, Value>> {
    let cd = Msg::parse(&get(cdp)?).ok()?;
    let mut paths = Vec::new();
    let mut out = Map::new();
    out.insert("cd".into(), tree(&cd, &mut paths));
    for (k, n) in [("setup", 19u32), ("limits", 16), ("tyre_f", 10), ("tyre_r", 11), ("ai", 29)] {
        if let Some(m) = cd.str(n).and_then(|p| get(&p)).and_then(|b| Msg::parse(&b).ok()) {
            out.insert(k.into(), tree(&m, &mut paths));
        }
    }
    let mut curves = Map::new();
    paths.sort();
    paths.dedup();
    let mut missing = Vec::new();
    for p in paths {
        match get(&p) {
            Some(b) if p.to_lowercase().ends_with(".curve") => {
                curves.insert(p, json!(aceconv::car::physics::pbx::read_curve(&b)));
            }
            Some(_) => {}
            None => missing.push(p),
        }
    }
    out.insert("curves".into(), Value::Object(curves));
    out.insert("missing".into(), json!(missing));
    Some(out)
}

pub fn main() -> anyhow::Result<()> {
    let a: Vec<String> = crate::args().collect();
    let content = aceconv::io::gamedir::evo_content();
    let pkg = Pkg::open(&content)?;
    let game = |p: &str| pkg.find(p).and_then(|e| pkg.read(e).ok());
    if a[1] == "stock" {
        let mut ids: Vec<String> = a[2..].to_vec();
        if ids.is_empty() {
            // every CarData, variants included
            ids = pkg.entries.iter().map(|e| e.path.to_lowercase().replace('/', "\\")).filter(|l| l.starts_with("content\\cars\\") && l.ends_with(".car") && l.contains("\\data\\")).collect();
            ids.sort();
            ids.dedup();
        }
        for id in ids {
            if let Some(mut m) = package(&id, &game) {
                m.insert("car".into(), json!(id));
                println!("{}", Value::Object(m));
            }
        }
        return Ok(());
    }
    let (donor, _) = aceconv::donor::paths()?;
    let pd = aceconv::car::physics_donor(&donor)?;
    for dir in &a[2..] {
        let p = std::path::Path::new(dir);
        let name = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let one = || -> anyhow::Result<Value> {
            let car = aceconv::ac1::car::Car::open(p)?;
            let ident = identity::identity(&car, None, &Default::default(), &Default::default());
            let mut donor = Files::default();
            for (k, v) in &pd {
                donor.put(k, v.clone());
            }
            let mut files = identity::clone_donor(donor, &ident);
            let mut k = car.kn5()?;
            csp::apply(&car.dir, &car.folder, &mut k);
            let frame = frame::Frame::build(&car, &k);
            let r = physics::write(&mut files, &ident.id, &ident.stem, &car, &frame, Some(&content))?;
            let base = ident.base();
            let get = |p: &str| files.find_ci(p).and_then(|k| files.get(&k).cloned()).or_else(|| game(p));
            let mut m = package(&format!("{base}\\data\\cardata.car"), &get).ok_or_else(|| anyhow::anyhow!("no CarData"))?;
            m.insert("derived".into(), serde_json::to_value(&r.derived)?);
            m.insert("notes".into(), json!(r.notes));
            m.insert("ac1".into(), json!(car.data));
            m.insert("car".into(), json!(name));
            Ok(Value::Object(m))
        };
        println!("{}", one().unwrap_or_else(|e| json!({"car": name, "error": format!("{e:#}")})));
    }
    Ok(())
}
