//! Championships: chosen results as rounds, a points table, standings.
//!
//! One file each, <data>/championships/<id>.json. ⚠ A round keeps its own copy
//! of what counts from the results file, so a deleted or moved file never
//! changes a championship that is already running.
//!
//! The rules, as the page says them:
//!   - drivers are matched by their id; a name can change or exist twice
//!   - a driver without a full lap gets no points for a race
//!   - a disqualified driver gets none and the ones behind move up
//!   - the dropped rounds are each driver's worst ones, missed ones first; a
//!     disqualification cannot be dropped, and points taken off always count
//!   - a tie goes to more wins, then more second places, and so on; still the
//!     same: both share the place
//!   - cars and teams get the points of all their drivers, nothing is dropped

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::results::{self, clean, file_name, label, points, Csv};
use crate::{paths, safefs};

const MAX_ROUNDS: usize = 200;
static WRITE: Mutex<()> = Mutex::new(());

fn no(e: impl Into<String>) -> Value {
    json!({"ok": false, "error": e.into()})
}

fn sv(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn num(v: &Value) -> f64 {
    v.as_f64().filter(|n| n.is_finite()).unwrap_or(0.0).clamp(-100_000.0, 100_000.0)
}

fn dir() -> PathBuf {
    paths::data().join("championships")
}

/// ⚠ The id is part of a path: letters and digits only.
fn file_of(id: &str) -> Option<PathBuf> {
    (!id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| dir().join(format!("{id}.json")))
}

fn random(head: &str) -> String {
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    format!("{head}{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>())
}

fn read(id: &str) -> Result<Value, String> {
    let p = file_of(id).ok_or("no such championship")?;
    let b = std::fs::read(p).map_err(|_| "no such championship".to_string())?;
    serde_json::from_slice::<Value>(&b).ok().filter(|v| v.is_object()).ok_or_else(|| "this file is damaged or not complete".into())
}

// --------------------------------------------------------------- rounds --
/// Who a row is: its id, or the name when the game gave none (AI drivers).
fn who(d: &Value) -> String {
    let id = sv(d, "id");
    if !id.is_empty() { id } else { format!("name:{}", sv(d, "name").to_lowercase()) }
}

/// What a round keeps of a session.
fn snapshot(s: &Value) -> Value {
    let rows: Vec<Value> = s["drivers"].as_array().into_iter().flatten().map(|d| json!({
        "id": who(d), "name": d["name"], "car": d["car"], "team": d["team"], "laps": d["laps"], "best": d["best"], "total": d["total"], "dsq": d["dsq"] == true,
    })).collect();
    json!({"at": s["at"], "track": s["track"], "layout": s["layout"], "type": s["type"], "server": s["server"], "drivers": rows})
}

/// The championship as it is kept: known fields, sane numbers, and for every
/// round the copy of its results (from `old`, else from the file).
fn tidy(v: &Value, old: &Value) -> Result<Value, String> {
    let name = clean(&sv(v, "name"), 80);
    let table: Vec<f64> = v["points"].as_array().into_iter().flatten().take(100).map(num).collect();
    let mut rounds: Vec<Value> = vec![];
    for r in v["rounds"].as_array().into_iter().flatten().take(MAX_ROUNDS) {
        let id = sv(r, "session");
        if id.is_empty() || rounds.iter().any(|x| sv(x, "session") == id) {
            continue;
        }
        let was = old["rounds"].as_array().into_iter().flatten().find(|x| sv(x, "session") == id);
        let data = match was.map(|w| w["data"].clone()).filter(|d| d.is_object()) {
            Some(d) => d,
            None => snapshot(&results::session(&id)?),
        };
        let quali = sv(r, "quali");
        let pole = if quali.is_empty() { Value::Null } else {
            match was.filter(|w| sv(w, "quali") == quali && !w["pole"].is_null()) {
                Some(w) => w["pole"].clone(),
                None => results::session(&quali).ok().and_then(|s| s["drivers"].as_array()?.iter().find(|d| !d["best"].is_null()).map(|d| json!(who(d)))).unwrap_or(Value::Null),
            }
        };
        rounds.push(json!({"session": id, "name": clean(&sv(r, "name"), 60), "quali": quali, "pole": pole, "data": data}));
    }
    let mut teams = serde_json::Map::new();
    for (k, t) in v["teams"].as_object().into_iter().flatten().take(5000) {
        let t = clean(t.as_str().unwrap_or(""), 40);
        if !t.is_empty() && k.len() <= 200 {
            teams.insert(k.clone(), json!(t));
        }
    }
    let mut fixes: Vec<Value> = vec![];
    for f in v["fixes"].as_array().into_iter().flatten().take(5000) {
        let (round, driver) = (sv(f, "round"), sv(f, "driver"));
        if driver.len() > 200 || !rounds.iter().any(|r| sv(r, "session") == round) {
            continue;
        }
        let (off, note) = (num(&f["off"]), clean(&sv(f, "note"), 120));
        if f["dsq"].is_boolean() || off != 0.0 || !note.is_empty() {
            fixes.push(json!({"round": round, "driver": driver, "dsq": f["dsq"].as_bool(), "off": off, "note": note}));
        }
    }
    Ok(json!({"v": 1, "id": v["id"], "name": name, "points": table, "pole": num(&v["pole"]), "best_lap": num(&v["best_lap"]),
        "drop": v["drop"].as_i64().unwrap_or(0).clamp(0, 50), "rounds": rounds, "teams": teams, "fixes": fixes}))
}

// ------------------------------------------------------------- standings --
#[derive(Clone, Default)]
struct Cell {
    here: bool,
    pos: usize,
    pts: f64,
    off: f64,
    dsq: bool,
    pole: bool,
    best: bool,
    dropped: bool,
    note: String,
}

#[derive(Default)]
struct Line {
    name: String,
    car: String,
    team: String,
    cells: Vec<Cell>,
}

/// One round: every driver once, with what the round gave.
fn round_cells(ch: &Value, r: &Value) -> Vec<(String, Cell, Value)> {
    let race = r["data"]["type"] == "race";
    let key = sv(r, "session");
    let fixes: HashMap<String, &Value> = ch["fixes"].as_array().into_iter().flatten().filter(|f| sv(f, "round") == key).map(|f| (sv(f, "driver"), f)).collect();
    let mut out: Vec<(String, Cell, Value)> = vec![];
    let mut seen = std::collections::HashSet::new();
    let mut place = 0;
    for d in r["data"]["drivers"].as_array().into_iter().flatten() {
        let id = sv(d, "id");
        // (somebody who came back in another car: the better place counts)
        if !seen.insert(id.clone()) {
            continue;
        }
        let f = fixes.get(&id).copied().unwrap_or(&Value::Null);
        let mut c = Cell { here: true, dsq: f["dsq"].as_bool().unwrap_or(d["dsq"] == true), off: num(&f["off"]), note: sv(f, "note"), ..Default::default() };
        let counts = !c.dsq && if race { d["laps"].as_i64() != Some(0) } else { !d["best"].is_null() };
        if counts {
            place += 1;
            c.pos = place;
            c.pts = ch["points"].get(place - 1).map(num).unwrap_or(0.0);
        }
        out.push((id, c, d.clone()));
    }
    let fastest = out.iter().filter(|(_, c, _)| c.pos > 0).filter_map(|(_, c, d)| d["best"].as_i64().map(|b| (b, c.pos))).min().map(|x| x.1);
    let pole = sv(r, "pole");
    for (id, c, _) in &mut out {
        if !c.dsq && !pole.is_empty() && *id == pole {
            c.pole = true;
            c.pts += num(&ch["pole"]);
        }
        if race && c.pos > 0 && Some(c.pos) == fastest {
            c.best = true;
            c.pts += num(&ch["best_lap"]);
        }
    }
    out
}

/// Ranks: `better` orders two lines, Equal shares the place.
fn ranked(mut rows: Vec<(f64, Vec<usize>, Value)>) -> Vec<Value> {
    let order = |a: &(f64, Vec<usize>, Value), b: &(f64, Vec<usize>, Value)| b.0.total_cmp(&a.0).then_with(|| {
        // more wins, then more second places, ...
        (0..a.1.len().max(b.1.len())).map(|i| b.1.get(i).unwrap_or(&0).cmp(a.1.get(i).unwrap_or(&0))).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal)
    });
    rows.sort_by(|a, b| order(a, b).then_with(|| sv(&a.2, "name").to_lowercase().cmp(&sv(&b.2, "name").to_lowercase())));
    let mut out: Vec<Value> = vec![];
    for i in 0..rows.len() {
        let same = i > 0 && order(&rows[i - 1], &rows[i]).is_eq();
        let rank = if same { out.last().map(|r: &Value| r["rank"].clone()).unwrap_or(json!(i + 1)) } else { json!(i + 1) };
        let mut v = rows[i].2.clone();
        v["rank"] = rank;
        out.push(v);
    }
    out
}

fn round2(n: f64) -> f64 {
    // (+ 0.0: a sum of nothing is -0, which would sort behind 0)
    (n * 100.0).round() / 100.0 + 0.0
}

/// The tables of drivers, cars and teams.
pub fn standings(ch: &Value) -> Value {
    let rounds: Vec<&Value> = ch["rounds"].as_array().into_iter().flatten().collect();
    let n = rounds.len();
    let mut lines: BTreeMap<String, Line> = BTreeMap::new();
    let mut cars: BTreeMap<String, (f64, Vec<usize>, Vec<f64>)> = BTreeMap::new();
    let mut teams = cars.clone();
    let add = |t: &mut BTreeMap<String, (f64, Vec<usize>, Vec<f64>)>, k: &str, i: usize, c: &Cell| {
        if k.is_empty() {
            return;
        }
        let e = t.entry(k.to_string()).or_insert_with(|| (0.0, vec![], vec![0.0; n]));
        e.0 += c.pts - c.off;
        e.2[i] += c.pts - c.off;
        place(&mut e.1, c.pos);
    };
    for (i, r) in rounds.iter().enumerate() {
        for (id, c, d) in round_cells(ch, r) {
            let team = ch["teams"].get(&id).and_then(|t| t.as_str()).map(String::from).unwrap_or_else(|| sv(&d, "team"));
            add(&mut cars, &sv(&d, "car"), i, &c);
            add(&mut teams, &team, i, &c);
            let l = lines.entry(id).or_insert_with(|| Line { cells: vec![Cell::default(); n], ..Default::default() });
            // the latest round knows the name best
            if !sv(&d, "name").is_empty() { l.name = sv(&d, "name") }
            if !sv(&d, "car").is_empty() { l.car = sv(&d, "car") }
            l.team = team;
            l.cells[i] = c;
        }
    }
    let drop = (ch["drop"].as_i64().unwrap_or(0).max(0) as usize).min(n.saturating_sub(1));
    let drivers = ranked(lines.into_iter().map(|(id, mut l)| {
        let mut worst: Vec<usize> = (0..n).filter(|i| !l.cells[*i].dsq).collect();
        worst.sort_by(|a, b| l.cells[*a].pts.total_cmp(&l.cells[*b].pts).then(l.cells[*a].here.cmp(&l.cells[*b].here)));
        for i in worst.into_iter().take(drop) {
            l.cells[i].dropped = true;
        }
        let mut places = vec![];
        l.cells.iter().for_each(|c| place(&mut places, c.pos));
        let off: f64 = l.cells.iter().map(|c| c.off).sum();
        let total = l.cells.iter().filter(|c| !c.dropped).map(|c| c.pts).sum::<f64>() - off;
        let cells: Vec<Value> = l.cells.iter().map(|c| if !c.here { json!({"missed": true, "dropped": c.dropped}) } else {
            json!({"pos": if c.pos > 0 { json!(c.pos) } else { Value::Null }, "points": round2(c.pts), "off": round2(c.off), "dsq": c.dsq, "pole": c.pole, "best": c.best,
                   "dropped": c.dropped, "note": c.note})
        }).collect();
        let wins = places.first().copied().unwrap_or(0);
        (round2(total), places, json!({"id": id, "name": l.name, "car": l.car, "team": l.team, "total": round2(total), "off": round2(off), "wins": wins, "rounds": cells}))
    }).collect());
    let group = |t: BTreeMap<String, (f64, Vec<usize>, Vec<f64>)>| ranked(t.into_iter().map(|(k, (sum, places, each))| {
        let v = json!({"name": k, "total": round2(sum), "wins": places.first().copied().unwrap_or(0), "rounds": each.iter().map(|p| json!({"points": round2(*p)})).collect::<Vec<_>>()});
        (round2(sum), places, v)
    }).collect());
    json!({"drivers": drivers, "cars": group(cars), "teams": group(teams)})
}

/// places[0] counts wins, places[1] second places, ...
fn place(places: &mut Vec<usize>, pos: usize) {
    if pos > 0 && pos <= 10_000 {
        if places.len() < pos {
            places.resize(pos, 0);
        }
        places[pos - 1] += 1;
    }
}

// --------------------------------------------------------------- the API --
/// GET /api/championships
pub fn list() -> Value {
    let mut out: Vec<Value> = std::fs::read_dir(dir()).into_iter().flatten().flatten().filter_map(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        let id = n.strip_suffix(".json").filter(|i| file_of(i).is_some())?.to_string();
        Some(match read(&id) {
            Ok(c) => {
                let s = standings(&c);
                json!({"id": id, "name": sv(&c, "name"), "rounds": c["rounds"].as_array().map(|a| a.len()).unwrap_or(0),
                    "drivers": s["drivers"].as_array().map(|a| a.len()).unwrap_or(0), "leader": s["drivers"][0]["name"], "total": s["drivers"][0]["total"]})
            }
            Err(e) => json!({"id": id, "name": n, "bad": e}),
        })
    }).collect();
    out.sort_by_key(|c| sv(c, "name").to_lowercase());
    json!({"ok": true, "list": out})
}

fn shown(mut c: Value) -> Value {
    let s = standings(&c);
    for r in c["rounds"].as_array_mut().into_iter().flatten() {
        let gone = !results::exists(&sv(r, "session"));
        let d = r["data"].take();
        for k in ["at", "track", "layout", "type", "server"] {
            r[k] = d[k].clone();
        }
        r["count"] = json!(d["drivers"].as_array().map(|a| a.len()).unwrap_or(0));
        r["gone"] = json!(gone);
        if let Some(o) = r.as_object_mut() {
            o.shift_remove("data");
        }
    }
    json!({"ok": true, "championship": c, "standings": s})
}

/// GET /api/championships/one?id=
pub fn one(id: &str) -> Value {
    match read(id) { Ok(c) => shown(c), Err(e) => no(e) }
}

/// POST /api/championships/save: the whole championship, without "id" a new one.
pub fn save(body: &Value) -> Value {
    let _w = WRITE.lock();
    let mut v = body.clone();
    let mut id = sv(body, "id");
    let old = if id.is_empty() { Value::Null } else {
        match read(&id) { Ok(o) => o, Err(e) => return no(e) }
    };
    if id.is_empty() {
        id = random("ch");
    }
    v["id"] = json!(id);
    let Some(path) = file_of(&id) else { return no("no such championship") };
    let c = match tidy(&v, &old) { Ok(c) => c, Err(e) => return no(e) };
    let done = std::fs::create_dir_all(dir()).and_then(|_| safefs::write_atomic(&path, &serde_json::to_vec_pretty(&c).unwrap_or_default()));
    match done { Ok(()) => shown(c), Err(e) => no(format!("could not save the championship: {e}")) }
}

/// POST /api/championships/delete {id}
pub fn delete(id: &str) -> Value {
    let _w = WRITE.lock();
    match file_of(id).map(std::fs::remove_file) {
        Some(Ok(())) => json!({"ok": true}),
        Some(Err(e)) => no(e.to_string()),
        None => no("no such championship"),
    }
}

// --------------------------------------------------------------- to share --
/// How wide a letter is in a fixed-width font (Chinese, Japanese, Korean: 2).
fn wide(c: char) -> usize {
    let u = c as u32;
    if (0x1100..0x1160).contains(&u) || (0x2e80..0xa4d0).contains(&u) || (0xac00..0xd7a4).contains(&u) || (0xf900..0xfb00).contains(&u)
        || (0xff00..0xff61).contains(&u) || (0x1f300..0x1fb00).contains(&u) || (0x20000..0x3fffe).contains(&u) { 2 } else { 1 }
}

fn width(s: &str) -> usize {
    s.chars().map(wide).sum()
}

fn cut(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.into();
    }
    let (mut out, mut w) = (String::new(), 0);
    for c in s.chars() {
        if w + wide(c) > max - 1 {
            break;
        }
        w += wide(c);
        out.push(c);
    }
    out + "…"
}

/// The table as Discord messages (2000 characters each at most), every one a
/// block of its own. ⚠ A name cannot end the block: its backticks go.
pub fn text_blocks(title: &str, rows: &[Vec<String>]) -> Vec<String> {
    let plain = |s: &str| s.replace('`', "'").replace(['\n', '\r'], " ");
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let w: Vec<usize> = (0..cols).map(|i| rows.iter().filter_map(|r| r.get(i)).map(|s| width(s)).max().unwrap_or(0)).collect();
    let line = |r: &Vec<String>| {
        let cells: Vec<String> = r.iter().enumerate().map(|(i, s)| {
            let pad = " ".repeat(w.get(i).copied().unwrap_or(0).saturating_sub(width(s)));
            // names to the left, numbers to the right
            if i == 1 { format!("{}{pad}", plain(s)) } else { format!("{pad}{}", plain(s)) }
        }).collect();
        cells.join("  ").trim_end().to_string()
    };
    let head = format!("**{}**\n", plain(title).replace('*', ""));
    let mut out = vec![];
    let mut block = head + "```\n";
    for r in rows {
        let l = line(r);
        // (Discord counts UTF-16 units)
        if block.encode_utf16().count() + l.encode_utf16().count() > 1900 {
            out.push(block + "```");
            block = "```\n".into();
        }
        block += &l;
        block.push('\n');
    }
    out.push(block + "```");
    out
}

/// POST /api/championships/share {id, kind: csv | text, table: drivers | cars | teams, ids, labels, sep}
pub fn share(body: &Value) -> Value {
    let c = match read(&sv(body, "id")) { Ok(c) => c, Err(e) => return no(e) };
    let table = match body["table"].as_str() { Some(t @ ("cars" | "teams")) => t, _ => "drivers" };
    let all = standings(&c);
    let rows: Vec<&Value> = all[table].as_array().into_iter().flatten().collect();
    let rounds: Vec<&Value> = c["rounds"].as_array().into_iter().flatten().collect();
    let drivers = table == "drivers";
    let what = match table { "cars" => label(body, "car", "Car"), "teams" => label(body, "team", "Team"), _ => label(body, "driver", "Driver") };
    let dsq = label(body, "dsq_short", "DSQ");
    if body["kind"] == "text" {
        let mut t = vec![vec!["#".to_string(), what, label(body, "points_short", "Pts"), label(body, "wins", "Wins")]];
        t.extend(rows.iter().map(|r| vec![r["rank"].to_string(), cut(&sv(r, "name"), 28), points(num(&r["total"])), r["wins"].to_string()]));
        let title = format!("{} ({})", sv(&c, "name"), label(body, "after", "after {0} rounds").replace("{0}", &rounds.len().to_string()));
        return json!({"ok": true, "blocks": text_blocks(&title, &t)});
    }
    let mut csv = Csv::new(body);
    let mut head = vec![label(body, "pos", "Position"), what];
    if drivers {
        head.push(label(body, "car", "Car"));
        head.push(label(body, "team", "Team"));
    }
    head.extend(rounds.iter().enumerate().map(|(i, r)| {
        let n = sv(r, "name");
        format!("{} {}", i + 1, if n.is_empty() { sv(&r["data"], "track") } else { n })
    }));
    if drivers {
        head.push(label(body, "off", "Points taken off"));
    }
    head.push(label(body, "total", "Total"));
    head.push(label(body, "wins", "Wins"));
    let ids = drivers && body["ids"] == true;
    if ids {
        head.push("id".into());
    }
    csv.row(&head);
    for r in rows {
        let mut l = vec![r["rank"].to_string(), sv(r, "name")];
        if drivers {
            l.push(sv(r, "car"));
            l.push(sv(r, "team"));
        }
        for x in r["rounds"].as_array().into_iter().flatten() {
            let p = csv.number(num(&x["points"]));
            l.push(if x["missed"] == true { String::new() } else if x["dsq"] == true { dsq.clone() } else if x["dropped"] == true { format!("[{p}]") } else { p });
        }
        if drivers {
            l.push(csv.number(num(&r["off"])));
        }
        l.push(csv.number(num(&r["total"])));
        l.push(r["wins"].to_string());
        if ids {
            // (a name in place of an id is no id)
            l.push(if sv(r, "id").starts_with("name:") { String::new() } else { sv(r, "id") });
        }
        csv.row(&l);
    }
    json!({"ok": true, "name": file_name(&[&sv(&c, "name"), table], "csv"), "text": csv.done()})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A race from (driver, laps, best lap), in finishing order.
    fn race(id: &str, rows: &[(&str, i64, i64)]) -> Value {
        let d: Vec<Value> = rows.iter().map(|(n, laps, best)| json!({"id": n, "name": n.to_uppercase(), "car": format!("car {}", n.len()), "team": "", "laps": laps, "best": best, "dsq": false})).collect();
        json!({"session": id, "name": "", "pole": null, "data": {"type": "race", "track": "Spa", "drivers": d}})
    }

    fn champ(rounds: Vec<Value>) -> Value {
        json!({"name": "Cup", "points": [10, 6, 4, 1], "pole": 0, "best_lap": 0, "drop": 0, "rounds": rounds, "teams": {}, "fixes": []})
    }

    fn table(c: &Value) -> Vec<(i64, String, f64)> {
        standings(c)["drivers"].as_array().unwrap().iter().map(|r| (r["rank"].as_i64().unwrap(), sv(r, "id"), r["total"].as_f64().unwrap())).collect()
    }

    #[test]
    fn points_and_ties() {
        // a 10+4, b 6+6+..: a and c both have 14, a has the same places as c: shared
        let c = champ(vec![race("1", &[("a", 5, 90), ("b", 5, 91), ("c", 5, 92)]), race("2", &[("c", 5, 90), ("b", 5, 91), ("a", 5, 92)])]);
        assert_eq!(table(&c), vec![(1, "a".into(), 14.0), (1, "c".into(), 14.0), (3, "b".into(), 12.0)]);
        // equal points: the one with a win is ahead
        let mut c = champ(vec![race("1", &[("z", 5, 90), ("y", 5, 91)]), race("2", &[("x", 5, 90), ("y", 5, 91)])]);
        c["points"] = json!([10, 5]);
        assert_eq!(table(&c), vec![(1, "x".into(), 10.0), (1, "z".into(), 10.0), (3, "y".into(), 10.0)]);
        // no lap, no points; past the table, no points
        let c = champ(vec![race("1", &[("a", 5, 90), ("b", 0, 91), ("c", 5, 92), ("d", 5, 92), ("e", 5, 92), ("f", 5, 92)])]);
        assert_eq!(table(&c).iter().map(|r| r.2).collect::<Vec<_>>(), vec![10.0, 6.0, 4.0, 1.0, 0.0, 0.0]);
        assert_eq!(standings(&c)["drivers"][5]["rounds"][0]["pos"], Value::Null);
        assert_eq!(table(&champ(vec![])), vec![]);
    }

    #[test]
    fn dropped_rounds() {
        let r = vec![race("1", &[("a", 5, 90), ("b", 5, 91)]), race("2", &[("b", 5, 90), ("c", 5, 90), ("a", 5, 91)]), race("3", &[("b", 5, 90)])];
        let mut c = champ(r);
        c["drop"] = json!(1);
        // a: 10 + 4 (missed the 3rd: dropped), b: 10 + 10 (the 6 goes)
        assert_eq!(table(&c), vec![(1, "b".into(), 20.0), (2, "a".into(), 14.0), (3, "c".into(), 6.0)]);
        let s = standings(&c);
        assert_eq!((s["drivers"][0]["rounds"][0]["dropped"].as_bool(), s["drivers"][1]["rounds"][2]["dropped"].as_bool()), (Some(true), Some(true)));
        // one round always counts; 10 each then, b has two wins and a one
        c["drop"] = json!(9);
        assert_eq!(table(&c)[..2], [(1, "b".into(), 10.0), (2, "a".into(), 10.0)]);
    }

    #[test]
    fn corrections() {
        let mut c = champ(vec![race("1", &[("a", 5, 90), ("b", 5, 91), ("c", 5, 92)]), race("2", &[("a", 5, 90), ("b", 5, 91), ("c", 5, 92)])]);
        c["drop"] = json!(1);
        c["fixes"] = json!([{"round": "1", "driver": "a", "dsq": true, "off": 0}, {"round": "2", "driver": "b", "off": 2.5, "note": "contact"}]);
        // a's disqualification cannot be dropped, its win of the 2nd round is; the others moved up; b's 2.5 always count
        assert_eq!(table(&c), vec![(1, "b".into(), 7.5), (2, "c".into(), 6.0), (3, "a".into(), 0.0)]);
        let s = standings(&c);
        let b = &s["drivers"][0]["rounds"];
        assert_eq!((b[0]["pos"].as_i64(), b[0]["points"].as_f64(), b[1]["note"].as_str()), (Some(1), Some(10.0), Some("contact")));
        // the game's own disqualification, and one the host takes back
        let mut c = champ(vec![race("1", &[("a", 5, 90), ("b", 5, 91)])]);
        c["rounds"][0]["data"]["drivers"][0]["dsq"] = json!(true);
        assert_eq!(table(&c)[0], (1, "b".into(), 10.0));
        c["fixes"] = json!([{"round": "1", "driver": "a", "dsq": false}]);
        assert_eq!(table(&c)[0], (1, "a".into(), 10.0));
    }

    #[test]
    fn extras_cars_and_teams() {
        let mut c = champ(vec![race("1", &[("a", 5, 93), ("bb", 5, 91), ("c", 5, 92), ("a", 2, 80)])]);
        c["pole"] = json!(1);
        c["best_lap"] = json!(2);
        c["rounds"][0]["pole"] = json!("c");
        c["teams"] = json!({"a": "Red", "bb": "Red"});
        // (a's second car does not count, its 80 is no fastest lap)
        assert_eq!(table(&c), vec![(1, "a".into(), 10.0), (2, "bb".into(), 8.0), (3, "c".into(), 5.0)]);
        let s = standings(&c);
        assert_eq!((s["cars"][0]["name"].as_str(), s["cars"][0]["total"].as_f64()), (Some("car 1"), Some(15.0)));
        assert_eq!((s["teams"].as_array().unwrap().len(), s["teams"][0]["total"].as_f64()), (1, Some(18.0)));
        // no id in the file: matched by name, never mixed with an id
        assert_eq!(who(&json!({"id": "", "name": "Bot One"})), "name:bot one");
    }

    #[test]
    fn odd_files_are_survived() {
        for v in [json!(null), json!([]), json!({"rounds": 5}), json!({"rounds": [null, 5, {}, {"data": {"drivers": [null, 7, {}]}}], "points": "x", "drop": -3, "fixes": {}, "teams": []})] {
            standings(&v);
        }
        assert!(file_of("../x").is_none() && file_of("").is_none() && file_of("ch12ab").is_some());
        let t = tidy(&json!({"id": "ch1", "name": "\u{202e}Cup", "points": [25, 1e300, "x", null], "drop": 999, "rounds": [{"session": ""}, 7], "fixes": [{"round": "gone", "driver": "a", "dsq": true}], "teams": {"a": " ", "b": "Blue"}}), &Value::Null).unwrap();
        assert_eq!((t["name"].as_str(), &t["points"], t["drop"].as_i64()), (Some("Cup"), &json!([25.0, 100000.0, 0.0, 0.0]), Some(50)));
        assert_eq!((t["rounds"].as_array().unwrap().len(), t["fixes"].as_array().unwrap().len(), &t["teams"]), (0, 0, &json!({"b": "Blue"})));
    }

    #[test]
    fn a_round_outlives_its_file() {
        let old = json!({"rounds": [race("game/gone.sessionresults", &[("a", 5, 90)])]});
        let t = tidy(&json!({"id": "ch1", "name": "x", "points": [10], "rounds": [{"session": "game/gone.sessionresults"}]}), &old).unwrap();
        assert_eq!(table(&t), vec![(1, "a".into(), 10.0)]);
        // a new round needs its file
        assert!(tidy(&json!({"id": "ch1", "rounds": [{"session": "game/gone.sessionresults"}]}), &Value::Null).is_err());
    }

    #[test]
    fn text_for_discord() {
        let row = |a: &str, b: &str| vec![a.to_string(), b.to_string(), "10".to_string()];
        let b = text_blocks("Cup", &[row("#", "Driver"), row("1", "A```@everyone"), row("10", "李 雷")]);
        assert_eq!(b, vec!["**Cup**\n```\n #  Driver         10\n 1  A'''@everyone  10\n10  李 雷          10\n```".to_string()]);
        let many: Vec<Vec<String>> = (0..200).map(|i| row(&i.to_string(), &"😀".repeat(14))).collect();
        let b = text_blocks("Cup", &many);
        assert!(b.len() > 3 && b.iter().all(|x| x.encode_utf16().count() < 2000 && x.ends_with("```")));
        assert_eq!(b.iter().map(|x| x.matches("😀").count()).sum::<usize>(), 200 * 14);
        assert_eq!((cut("abcdef", 4), cut("李雷李雷", 5)), ("abc…".into(), "李雷…".into()));
    }
}
