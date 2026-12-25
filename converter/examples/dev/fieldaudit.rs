//! Every physics field of every stock car beside every converted one: which
//! fields each side sets and over what range. A value can look plausible in a
//! converted car and still sit in a field no stock car uses, or in another
//! unit (AC1's downshift rpm in the game's downshift margin did); this lists
//! the fields where the two sides differ, to be looked at one by one.
//!
//! CarData and every file it names (engine, gearbox, drivetrain, clutch,
//! brakes, discs, suspension, coilovers, tyres, wings, turbos, electronics,
//! setups, limits, AI, curves) are flattened to `message.field` paths with the
//! names of the game's own .proto descriptors. A list keeps one path for all
//! its elements, except the setup's suspensions / dampers / alignments, whose
//! index is a wheel. A curve becomes its length and x / y ranges.
//!
//! cargo run --release --example dev -- fieldaudit <protos dir> <out dir> <converted .kspkg or folder> ...
//!
//! out: table.tsv (one row per field, most suspicious first), values.tsv
//! (side, car, field, values: for looking up single cars). Read-only on all input.

use aceconv::io::kspkg::Pkg;
use aceconv::io::pb::{Msg, Val};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

#[derive(Clone)]
struct Fld {
    name: String,
    ty: String,
    list: bool,
}
#[derive(Default)]
struct Schema {
    msgs: HashMap<String, HashMap<u32, Fld>>,
    enums: HashMap<String, HashMap<u64, String>>,
}

/// The .proto text of the game's descriptors: nested types by full name.
fn schema(dir: &Path) -> anyhow::Result<Schema> {
    let mut s = Schema::default();
    for e in std::fs::read_dir(dir)? {
        let text = std::fs::read_to_string(e?.path())?;
        let mut stack: Vec<(bool, String)> = Vec::new();
        for l in text.lines() {
            let l = l.split("//").next().unwrap_or("").trim();
            let w: Vec<&str> = l.split_whitespace().collect();
            if l.starts_with('}') {
                stack.pop();
            } else if w.len() >= 2 && (w[0] == "message" || w[0] == "enum") && l.contains('{') {
                let full = stack.last().map(|p| format!("{}.{}", p.1, w[1])).unwrap_or_else(|| w[1].to_string());
                stack.push((w[0] == "message", full));
            } else if let (Some((is_msg, owner)), Some((left, right))) = (stack.last(), l.split_once('=')) {
                let Some(n) = right.trim().trim_end_matches(';').split_whitespace().next().and_then(|n| n.trim_end_matches(';').parse::<i64>().ok()) else { continue };
                let left: Vec<&str> = left.split_whitespace().collect();
                if *is_msg && left.len() >= 2 {
                    let ty = left[left.len() - 2].trim_start_matches('.').to_string();
                    s.msgs.entry(owner.clone()).or_default().insert(n as u32, Fld { name: left[left.len() - 1].into(), ty, list: left[0] == "repeated" });
                } else if !*is_msg && left.len() == 1 {
                    s.enums.entry(owner.clone()).or_default().insert(n as u64, left[0].into());
                }
            }
        }
    }
    Ok(s)
}

#[derive(Default)]
struct Flat {
    vals: BTreeMap<String, Vec<String>>,
    seen: BTreeSet<String>,
    unread: BTreeSet<String>,
}

/// The message a named file holds.
fn file_type(p: &str) -> Option<&'static str> {
    Some(match p.rsplit('.').next()? {
        "carengine" => "EngineData",
        "gearbox" => "GearBoxData",
        "drivetrain" => "DrivetrainData",
        "clutch" => "ClutchData",
        "carelectronics" => "ElectronicsData",
        "suspension" => "SuspensionGeometryData",
        "coilover" => "CoiloverData",
        "brakesystem" => "BrakesData",
        "brakes" => "BrakeDiscData",
        "wing" => "WingData",
        "turbo" => "TurboData",
        "tyre" => "TyresCompoundData",
        "carsetup" => "CarSetupData",
        "carsetuplimits" => "CarSetupDataLimits",
        "aicardata" => "AiCarData",
        _ => return None,
    })
}

/// A CarData field's file, when its extension does not say what it holds.
fn field_type(name: &str) -> Option<&'static str> {
    Some(match name {
        "stock_setup" | "ai_setup" | "wet_setup" => "CarSetupData",
        "setupLimits" => "CarSetupDataLimits",
        "ai_car_data" => "AiCarData",
        "general_path" => "GeneralCarData",
        _ => return None,
    })
}

const BY_INDEX: [&str; 5] = ["suspensions", "dampers", "alignments", "arbs", "collar_positions_mm"];

fn num(v: f64) -> String {
    format!("{}", (v * 1e7).round() / 1e7)
}

fn walk(s: &Schema, m: &Msg, ty: &str, at: &str, get: &dyn Fn(&str) -> Option<Vec<u8>>, o: &mut Flat, depth: usize) {
    let empty = HashMap::new();
    let def = s.msgs.get(ty).unwrap_or(&empty);
    let mut nth: HashMap<u32, usize> = HashMap::new();
    for f in &m.fields {
        let n = nth.entry(f.num).or_default();
        let k = *n;
        *n += 1;
        let Some(d) = def.get(&f.num) else {
            o.vals.entry(format!("{at}.?{}", f.num)).or_default().push("set".into());
            continue;
        };
        let mut p = format!("{at}.{}", d.name);
        if d.list && at.contains("etup") && BY_INDEX.contains(&d.name.as_str()) {
            if let (Val::Bytes(b), "float") = (&f.val, d.ty.as_str()) {
                // stock files pack them, ours are single: the same to the game
                for (k, c) in b.chunks_exact(4).enumerate() {
                    o.vals.entry(format!("{p}[{k}]")).or_default().push(num(f32::from_le_bytes(c.try_into().unwrap()) as f64));
                }
                continue;
            }
            let _ = write!(p, "[{k}]");
        }
        let out = o.vals.entry(p.clone()).or_default();
        match &f.val {
            Val::Varint(v) => match s.enums.get(&d.ty) {
                Some(e) => out.push(e.get(v).cloned().unwrap_or_else(|| format!("{v}?"))),
                None => out.push(format!("{}", *v as i64)),
            },
            Val::F32(b) => out.push(num(f32::from_le_bytes(*b) as f64)),
            Val::F64(b) => out.push(num(f64::from_le_bytes(*b))),
            Val::Msg(_) => {}
            Val::Bytes(b) if d.ty == "float" => {
                out.extend(b.chunks_exact(4).map(|c| num(f32::from_le_bytes(c.try_into().unwrap()) as f64)));
            }
            Val::Bytes(b) if s.msgs.contains_key(&d.ty) => {
                out.push("{}".into());
                if d.ty == "CurveDataEx" {
                    curve(b, &p, o);
                } else if let Ok(sub) = Msg::parse(b) {
                    walk(s, &sub, &d.ty, &p, get, o, depth);
                }
            }
            Val::Bytes(b) => {
                let t = String::from_utf8_lossy(b).into_owned();
                if !(t.starts_with("content") || t.starts_with("system")) || !t.contains(['\\', '/']) {
                    out.push(format!("'{t}'"));
                    continue;
                }
                let l = t.to_lowercase();
                out.push(l.rsplit(['\\', '/']).next().unwrap_or("").to_string());
                let Some(data) = get(&t) else {
                    o.vals.entry(format!("{p} (file missing)")).or_default().push(l);
                    continue;
                };
                if l.ends_with(".curve") {
                    curve(&data, &p, o);
                } else if let Some(ft) = file_type(&l).or_else(|| field_type(&d.name)) {
                    // one file named twice (all compounds list the same disc) counts once
                    if depth < 6 && o.seen.insert(format!("{p}|{l}")) {
                        if let Ok(sub) = Msg::parse(&data) {
                            walk(s, &sub, ft, &format!("{p}>"), get, o, depth + 1);
                        }
                    }
                } else {
                    o.unread.insert(l.rsplit('.').next().unwrap_or("").to_string());
                }
            }
        }
    }
}

fn curve(b: &[u8], p: &str, o: &mut Flat) {
    let c = aceconv::car::physics::pbx::read_curve(b);
    let mm = |v: &mut dyn Iterator<Item = f64>| v.fold((f64::MAX, f64::MIN), |a, x| (a.0.min(x), a.1.max(x)));
    let mut put = |k: &str, v: f64| o.vals.entry(format!("{p}~{k}")).or_default().push(num(v));
    put("points", c.len() as f64);
    if !c.is_empty() {
        let (x, y) = (mm(&mut c.iter().map(|q| q.0)), mm(&mut c.iter().map(|q| q.1)));
        put("x_min", x.0);
        put("x_max", x.1);
        put("y_min", y.0);
        put("y_max", y.1);
    }
}

#[derive(Default)]
struct Side {
    cars: Vec<(String, Flat)>,
}
struct Sum {
    set: usize,
    nums: Vec<f64>,
    words: BTreeMap<String, usize>,
}

impl Side {
    fn sum(&self, f: &str) -> Sum {
        let mut s = Sum { set: 0, nums: vec![], words: BTreeMap::new() };
        for (_, c) in &self.cars {
            let Some(v) = c.vals.get(f) else { continue };
            s.set += 1;
            for x in v {
                match x.parse::<f64>() {
                    Ok(n) => s.nums.push(n),
                    Err(_) => *s.words.entry(x.clone()).or_default() += 1,
                }
            }
        }
        s.nums.sort_by(f64::total_cmp);
        s
    }
}

impl Sum {
    fn q(&self, t: f64) -> f64 {
        if self.nums.is_empty() { f64::NAN } else { self.nums[((self.nums.len() - 1) as f64 * t).round() as usize] }
    }
    fn text(&self) -> String {
        if !self.nums.is_empty() {
            return format!("{}\t{}\t{}", self.q(0.0), self.q(0.5), self.q(1.0));
        }
        let mut w: Vec<_> = self.words.iter().collect();
        w.sort_by(|a, b| b.1.cmp(a.1));
        let t: Vec<String> = w.iter().take(4).map(|(k, n)| format!("{k} x{n}")).collect();
        format!("{}\t{}\t", w.len(), t.join(", "))
    }
}

/// How suspicious a field is (0 = the two sides agree) and why.
fn rank(st: &Sum, us: &Sum, nst: usize, nus: usize) -> (f64, String) {
    let (a, b) = (st.set as f64 / nst.max(1) as f64, us.set as f64 / nus.max(1) as f64);
    let mut why = Vec::new();
    let mut score = 0.0;
    if st.set == 0 && us.set > 0 {
        score += 10.0 * (0.5 + b);
        why.push("only ours".to_string());
    }
    if a > 0.8 && us.set == 0 {
        score += 9.0 * a;
        why.push("never ours".into());
    } else if a > 0.8 && b < 0.5 {
        score += 5.0;
        why.push("mostly missing".into());
    } else if st.set > 0 && a < 0.1 && b > 0.5 {
        score += 5.0;
        why.push("rare in stock".into());
    }
    if !st.nums.is_empty() && !us.nums.is_empty() {
        let (lo, mid, hi) = (st.q(0.0), st.q(0.5), st.q(1.0));
        let m = us.q(0.5);
        if m < lo || m > hi {
            score += 8.0;
            why.push("median outside stock".into());
        } else if m < st.q(0.1) || m > st.q(0.9) {
            score += 3.0;
            why.push("median in stock's tail".into());
        }
        if mid.abs() > 1e-9 && m.abs() > 1e-9 && !(0.12..8.0).contains(&(m / mid).abs()) {
            score += 4.0;
            why.push(format!("x{:.3}", m / mid));
        }
        if m * mid < 0.0 {
            score += 4.0;
            why.push("sign".into());
        }
        let w = (hi - lo).max(hi.abs() * 0.05).max(1e-6);
        if us.q(0.02) < lo - w || us.q(0.98) > hi + w {
            score += 2.0;
            why.push("spread".into());
        }
        if st.nums.len() > 9 && us.nums.len() > 9 && us.q(0.0) == us.q(1.0) && st.q(0.1) != st.q(0.9) {
            score += 1.5;
            why.push("one value for all ours".into());
        }
    }
    let odd: Vec<&String> = us.words.keys().filter(|w| !st.words.contains_key(*w) && !w.contains('.') && !w.starts_with('\'') && *w != "{}").collect();
    if !odd.is_empty() && st.set > 0 {
        score += 5.0;
        why.push(format!("new {odd:?}"));
    }
    (score, why.join(", "))
}

pub fn main() -> anyhow::Result<()> {
    let a: Vec<String> = crate::args().collect();
    anyhow::ensure!(a.len() > 3, "fieldaudit <protos dir> <out dir> <converted .kspkg or folder> ...");
    let s = schema(Path::new(&a[1]))?;
    let out = PathBuf::from(&a[2]);
    std::fs::create_dir_all(&out)?;
    let game = Pkg::open(&aceconv::io::gamedir::evo_content())?;
    let gget = |p: &str| game.find(&p.replace('/', "\\")).and_then(|e| game.read(e).ok());
    let is_car = |l: &str| l.starts_with("content\\cars\\") && l.ends_with("\\data\\cardata.car");

    let mut stock = Side::default();
    let mut ids: Vec<&String> = game.entries.iter().map(|e| &e.path).filter(|p| {
        let l = p.to_lowercase().replace('/', "\\");
        l.starts_with("content\\cars\\") && l.ends_with(".car") && l.contains("\\data\\")
    }).collect();
    ids.sort();
    ids.dedup();
    for p in ids {
        let Some(m) = gget(p).and_then(|b| Msg::parse(&b).ok()) else { continue };
        let mut f = Flat::default();
        walk(&s, &m, "CarData", "car", &gget, &mut f, 0);
        stock.cars.push((p.to_lowercase().trim_start_matches("content\\cars\\").to_string(), f));
    }
    let mut ours = Side::default();
    let mut pkgs = Vec::new();
    for p in &a[3..] {
        let p = PathBuf::from(p);
        if p.is_dir() {
            pkgs.extend(std::fs::read_dir(&p)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "kspkg")));
        } else {
            pkgs.push(p);
        }
    }
    pkgs.sort();
    for p in pkgs {
        let Ok(k) = Pkg::open(&p) else { eprintln!("cannot open {}", p.display()); continue };
        let get = |q: &str| k.find(&q.replace('/', "\\")).and_then(|e| k.read(e).ok()).or_else(|| gget(q));
        for e in k.entries.iter().filter(|e| is_car(&e.path.to_lowercase())) {
            let Some(m) = k.read(e).ok().and_then(|b| Msg::parse(&b).ok()) else { continue };
            let mut f = Flat::default();
            walk(&s, &m, "CarData", "car", &get, &mut f, 0);
            ours.cars.push((p.file_stem().unwrap().to_string_lossy().into_owned(), f));
        }
    }

    let mut vals = String::new();
    let mut fields = BTreeSet::new();
    let mut unread = BTreeSet::new();
    for (side, cars) in [("stock", &stock.cars), ("ours", &ours.cars)] {
        for (id, c) in cars {
            unread.extend(c.unread.iter().cloned());
            for (f, v) in &c.vals {
                fields.insert(f.clone());
                let _ = writeln!(vals, "{side}\t{id}\t{f}\t{}", v.join(" "));
            }
        }
    }
    std::fs::write(out.join("values.tsv"), vals)?;
    let (ns, no) = (stock.cars.len(), ours.cars.len());
    let mut rows: Vec<(f64, String)> = fields.iter().map(|f| {
        let (st, us) = (stock.sum(f), ours.sum(f));
        let (r, why) = rank(&st, &us, ns, no);
        (r, format!("{r:.1}\t{f}\t{}\t{}\t{}\t{}\t{why}", st.set, st.text(), us.set, us.text()))
    }).collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut t = format!("rank\tfield\tstock set (of {ns})\tmin\tmedian\tmax\tours set (of {no})\tmin\tmedian\tmax\twhy\n");
    for (_, r) in &rows {
        t.push_str(r);
        t.push('\n');
    }
    std::fs::write(out.join("table.tsv"), t)?;
    println!("{ns} stock CarData, {no} converted, {} fields -> {}; files not opened: {unread:?}", rows.len(), out.display());
    Ok(())
}
