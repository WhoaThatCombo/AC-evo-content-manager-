//! A map of a real place: the player picks a spot on a world map, ACECM gets
//! the streets, houses and woods there (OpenStreetMap, through Overpass) and
//! the heights of the land (the public Terrain Tiles), and the track editor
//! makes a project of them (evoview --edit-make).
//!
//! Every service is a free one run for everybody. Nothing is asked for while
//! somebody types or only looks: a search on Enter, the pictures of the map in
//! view (kept on disk), and one fetch for each map that is made. What goes out
//! is the place, nothing about the player.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::{logs, mapeditor, procs, viewer};

/// What these services are told is asking: their rules want the app's name and where to reach who makes it.
const AGENT: &str = concat!("ACECM/", env!("CARGO_PKG_VERSION"), " (+https://github.com/WhoaThatCombo/AC-evo-content-manager-)");
/// Two servers with the same data: one of them is often busy.
const OVERPASS: [&str; 2] = ["https://overpass-api.de/api/interpreter", "https://overpass.private.coffee/api/interpreter"];
const HEIGHTS: &str = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium";
const PLACES: &str = "https://nominatim.openstreetmap.org";
const PICTURES: &str = "https://tile.openstreetmap.org";

/// From the middle to a side, metres.
const LEAST: f64 = 500.0;
const MOST: f64 = 3000.0;
/// Zoom of the height tiles: 6 m a point in Europe, finer than measured.
const ZOOM: u32 = 14;
const TILE: usize = 256;
const R: f64 = 6_378_137.0;
const ROUND: f64 = 2.0 * std::f64::consts::PI * R;

fn client(secs: u64) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder().timeout(Duration::from_secs(secs)).connect_timeout(Duration::from_secs(10)).user_agent(AGENT).build().map_err(|e| e.to_string())
}

/// The whole answer, up to `most` bytes.
fn body(r: reqwest::blocking::Response, most: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    if !r.status().is_success() {
        return Err(format!("it answered {}", r.status()));
    }
    let mut b = Vec::new();
    r.take(most + 1).read_to_end(&mut b).map_err(|e| e.to_string())?;
    if b.len() as u64 > most {
        return Err("more than expected came".into());
    }
    Ok(b)
}

/// Nominatim wants a second between two questions.
fn ask_places(path: &str, q: &[(&str, String)]) -> Result<Value, String> {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(left) = last.and_then(|t| Duration::from_millis(1100).checked_sub(t.elapsed())) {
        std::thread::sleep(left);
    }
    let r = client(15)?.get(format!("{PLACES}/{path}")).query(q).query(&[("format", "jsonv2"), ("accept-language", "en")]).send().map_err(|e| e.without_url().to_string());
    *last = Some(Instant::now());
    serde_json::from_slice(&body(r?, 2 << 20)?).map_err(|e| e.to_string())
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

/// "50.38, 6.93": a place by its numbers.
fn by_numbers(q: &str) -> Option<(f64, f64)> {
    let n: Vec<f64> = q.split([',', ' ', ';']).filter(|s| !s.is_empty()).map(|s| s.parse().ok()).collect::<Option<_>>()?;
    (n.len() == 2 && on_earth(n[0], n[1])).then(|| (n[0], n[1]))
}

fn on_earth(lat: f64, lon: f64) -> bool {
    // (the map's projection ends there)
    lat.is_finite() && lon.is_finite() && lat.abs() <= 80.0 && lon.abs() <= 180.0
}

/// GET /api/maps/place/search?q=
pub fn search(q: &str) -> Value {
    let q: String = q.trim().chars().take(120).collect();
    if let Some((lat, lon)) = by_numbers(&q) {
        return json!({"ok": true, "places": [{"name": format!("{lat}, {lon}"), "lat": lat, "lon": lon}]});
    }
    if q.len() < 2 {
        return json!({"ok": false, "error": "type a place"});
    }
    match ask_places("search", &[("q", q), ("limit", "6".into())]) {
        Ok(v) => json!({"ok": true, "places": v.as_array().into_iter().flatten().filter_map(|p| {
            let (lat, lon) = (num(&p["lat"])?, num(&p["lon"])?);
            on_earth(lat, lon).then(|| json!({"name": p["display_name"], "lat": lat, "lon": lon}))
        }).collect::<Vec<_>>()}),
        Err(e) => json!({"ok": false, "error": format!("the place search did not answer: {e}")}),
    }
}

// ---------------------------------------------------- the world map --

fn pictures() -> PathBuf {
    crate::paths::data().join("map_pictures")
}

/// GET /api/maps/place/tile?z=&x=&y=: a picture of the world map, kept for a
/// month.
pub fn picture(z: u32, x: u32, y: u32) -> Option<PathBuf> {
    if z > 17 || x >= 1 << z || y >= 1 << z {
        return None;
    }
    let p = pictures().join(z.to_string()).join(format!("{x}_{y}.png"));
    let old = p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if old.is_some_and(|a| a.as_secs() < 30 * 86400) {
        return Some(p);
    }
    let b = client(15).ok()?.get(format!("{PICTURES}/{z}/{x}/{y}.png")).send().ok().and_then(|r| body(r, 1 << 20).ok()).filter(|b| b.starts_with(b"\x89PNG"));
    match b {
        Some(b) => {
            std::fs::create_dir_all(p.parent()?).ok()?;
            crate::safefs::write_atomic(&p, &b).ok()?;
            Some(p)
        }
        // an old one is better than none
        None => old.map(|_| p),
    }
}

/// Pictures nobody looked at for two months. Called at startup.
pub fn sweep() {
    for d in std::fs::read_dir(pictures()).into_iter().flatten().flatten() {
        for e in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a.as_secs() > 60 * 86400) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let _ = std::fs::remove_dir_all(work());
}

// ------------------------------------------------------------ the job --

#[derive(Clone, Default)]
struct Job {
    state: &'static str,
    step: &'static str,
    error: String,
    folder: String,
    notes: Vec<String>,
    stop: bool,
}

static JOB: Mutex<Option<Job>> = Mutex::new(None);

fn job<T>(f: impl FnOnce(&mut Job) -> T) -> T {
    f(JOB.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Job::default))
}

fn step(s: &'static str) -> Result<(), String> {
    job(|j| {
        j.step = s;
        if j.stop { Err("stopped".into()) } else { Ok(()) }
    })
}

/// Can this evoview make a map without its window?
pub fn able() -> bool {
    viewer::viewer_exe().is_some_and(|e| crate::evodrive::exe_has(Path::new(&e), "--edit-make"))
}

/// GET /api/maps/place
pub fn state() -> Value {
    let j = job(|j| j.clone());
    json!({"ok": true, "state": if j.state.is_empty() { "idle" } else { j.state }, "step": j.step, "error": j.error, "folder": j.folder, "notes": j.notes})
}

/// POST /api/maps/place/stop
pub fn stop() -> Value {
    job(|j| j.stop = true);
    json!({"ok": true})
}

fn work() -> PathBuf {
    crate::paths::data().join("place_work")
}

struct Want {
    lat: f64,
    lon: f64,
    half: f64,
    name: String,
    roads: u64,
    houses: bool,
    woods: bool,
}

/// POST /api/maps/place/new {lat, lon, half, name?, roads?, houses?, woods?}
pub fn start(b: &Value) -> Value {
    let no = |e: &str| json!({"ok": false, "error": e});
    let (Some(lat), Some(lon)) = (b["lat"].as_f64(), b["lon"].as_f64()) else { return no("pick a place on the map") };
    if !on_earth(lat, lon) {
        return no("there is no map of that place");
    }
    let w = Want { lat, lon, half: b["half"].as_f64().unwrap_or(1500.0).clamp(LEAST, MOST), name: b["name"].as_str().unwrap_or("").trim().to_string(),
                   roads: b["roads"].as_u64().unwrap_or(1).min(2), houses: b["houses"] != false, woods: b["woods"] != false };
    if !able() {
        return no("this evoview cannot make maps of real places yet - update ACECM");
    }
    let free = job(|j| (j.state != "running").then(|| *j = Job { state: "running", ..Default::default() }).is_some());
    if !free {
        return no("another place is being fetched");
    }
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(|| make(&w)).unwrap_or_else(|_| Err("something went wrong (see Diagnostics)".into()));
        let _ = std::fs::remove_dir_all(work());
        job(|j| match r {
            Ok((folder, notes)) => (j.state, j.folder, j.notes) = ("done", folder, notes),
            Err(e) => {
                logs::warn(format!("real place: {e}"));
                (j.state, j.error) = ("error", e);
            }
        });
    });
    json!({"ok": true})
}

fn make(w: &Want) -> Result<(String, Vec<String>), String> {
    let d = work();
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    step("place")?;
    // (its country says which side is driven on; not worth failing for)
    let at = ask_places("reverse", &[("lat", w.lat.to_string()), ("lon", w.lon.to_string()), ("zoom", "14".into())]).unwrap_or_default();
    let country: String = at["address"]["country_code"].as_str().unwrap_or("").chars().filter(char::is_ascii_alphabetic).take(2).collect();
    step("roads")?;
    let osm = streets(w)?;
    std::fs::write(d.join("roads.osm"), osm).map_err(|e| e.to_string())?;
    step("heights")?;
    std::fs::write(d.join("land.tif"), land(w)?).map_err(|e| e.to_string())?;
    step("map")?;
    let found = at["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("Real place");
    let folder = project(if w.name.is_empty() { found } else { &w.name })?;
    let dir = mapeditor::root().join(&folder);
    let r = lay(w, &d, &dir, if country.len() == 2 { &country } else { "" });
    if r.is_err() {
        // (made a moment ago, by us, and nothing in it)
        let _ = std::fs::remove_dir_all(&dir);
    }
    r.map(|n| (folder, n))
}

/// A new, empty project with that name, or that name and a number.
fn project(name: &str) -> Result<String, String> {
    let name: String = name.chars().take(34).collect();
    let mut last = String::new();
    for n in 1..50 {
        let r = mapeditor::create(&json!({"name": if n == 1 { name.clone() } else { format!("{} {n}", name.trim()) }, "template": "empty"}));
        if let (true, Some(f)) = (r["ok"] == true, r["folder"].as_str()) {
            return Ok(f.to_string());
        }
        last = r["error"].as_str().unwrap_or("could not make the map").to_string();
        if !last.contains("already") {
            break;
        }
    }
    Err(last)
}

/// Roads, houses and woods of the square.
fn streets(w: &Want) -> Result<Vec<u8>, String> {
    let dl = (w.half + 30.0) / 111_320.0;
    let dn = dl / w.lat.to_radians().cos();
    let b = format!("({:.6},{:.6},{:.6},{:.6})", w.lat - dl, w.lon - dn, w.lat + dl, w.lon + dn);
    let mut q = format!("[out:xml][timeout:80];(way[\"highway\"]{b};way[\"natural\"]{b};way[\"landuse\"]{b};way[\"leisure\"]{b};");
    q += &format!("relation[\"type\"=\"multipolygon\"][\"landuse\"]{b};relation[\"type\"=\"multipolygon\"][\"natural\"]{b};relation[\"type\"=\"multipolygon\"][\"leisure\"]{b};");
    q += &format!("way[\"amenity\"=\"parking\"]{b};way[\"place\"=\"square\"]{b};");
    // (petrol stations, mostly drawn as a point)
    q += &format!("nwr[\"amenity\"=\"fuel\"]{b};");
    q += &format!("way[\"waterway\"~\"^(river|stream|canal|riverbank)$\"]{b};relation[\"type\"=\"multipolygon\"][\"waterway\"=\"riverbank\"]{b};");
    if w.houses {
        q += &format!("way[\"building\"]{b};");
    }
    q += ");(._;>;);out body;";
    let c = client(100)?;
    let mut why = String::new();
    for (n, url) in OVERPASS.iter().chain(&OVERPASS).enumerate() {
        if n == OVERPASS.len() {
            std::thread::sleep(Duration::from_secs(4));
        }
        step("roads")?;
        match c.post(*url).form(&[("data", &q)]).send().map_err(|e| e.without_url().to_string()).and_then(|r| body(r, 300 << 20)) {
            // (it says what went wrong in an answer that looks fine)
            Ok(b) if b.windows(8).any(|w| w == b"<remark>") => why = "the area is too much for it".into(),
            Ok(b) if b.windows(5).any(|w| w == b"<way ") => return Ok(b),
            Ok(_) => return Err("OpenStreetMap has no roads there".into()),
            Err(e) => why = e,
        }
        logs::warn(format!("real place: {url}: {why}"));
    }
    Err(format!("the map server did not give the roads: {why}. Try again in a minute, or a smaller area"))
}

/// The land as a GeoTIFF the editor reads: metres, in web map coordinates.
fn land(w: &Want) -> Result<Vec<u8>, String> {
    let (c, n) = (client(30)?, (1u64 << ZOOM) as f64);
    let (mx, my) = (w.lon.to_radians() * R, R * (std::f64::consts::FRAC_PI_4 + w.lat.to_radians() / 2.0).tan().ln());
    let m = (w.half + 220.0) / w.lat.to_radians().cos();
    let (tx, ty) = (|x: f64| ((x + ROUND / 2.0) / ROUND * n).clamp(0.0, n - 1.0) as usize, |y: f64| ((ROUND / 2.0 - y) / ROUND * n).clamp(0.0, n - 1.0) as usize);
    let (x0, x1, y0, y1) = (tx(mx - m), tx(mx + m), ty(my + m), ty(my - m));
    let (wide, high) = ((x1 - x0 + 1) * TILE, (y1 - y0 + 1) * TILE);
    let mut z = vec![0f32; wide * high];
    let all: Vec<(usize, usize)> = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x, y))).collect();
    for part in all.chunks(6) {
        step("heights")?;
        let got: Vec<Result<Vec<f32>, String>> = std::thread::scope(|s| {
            let h: Vec<_> = part.iter().map(|(x, y)| { let c = &c; s.spawn(move || heights(c, *x, *y)) }).collect();
            h.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("the height map could not be read".into()))).collect()
        });
        for ((x, y), h) in part.iter().zip(got) {
            let h = h.map_err(|e| format!("the heights of the land did not come: {e}"))?;
            for (j, row) in h.chunks(TILE).enumerate() {
                let at = ((y - y0) * TILE + j) * wide + (x - x0) * TILE;
                z[at..at + TILE].copy_from_slice(row);
            }
        }
    }
    let px = ROUND / n / TILE as f64;
    Ok(tiff(&z, wide, high, px, x0 as f64 * TILE as f64 * px - ROUND / 2.0, ROUND / 2.0 - y0 as f64 * TILE as f64 * px))
}

fn heights(c: &reqwest::blocking::Client, x: usize, y: usize) -> Result<Vec<f32>, String> {
    let get = || c.get(format!("{HEIGHTS}/{ZOOM}/{x}/{y}.png")).send().map_err(|e| e.without_url().to_string()).and_then(|r| body(r, 1 << 20));
    let b = get().or_else(|_| get())?;
    let i = image::load_from_memory_with_format(&b, image::ImageFormat::Png).map_err(|e| e.to_string())?.to_rgb8();
    if i.dimensions() != (TILE as u32, TILE as u32) {
        return Err("a height map of another size came".into());
    }
    Ok(i.pixels().map(|p| metres(p.0)).collect())
}

/// Terrain Tiles write a height as three colours.
fn metres(p: [u8; 3]) -> f32 {
    (p[0] as f64 * 256.0 + p[1] as f64 + p[2] as f64 / 256.0 - 32768.0) as f32
}

/// One strip of 32 bit floats, EPSG 3857; (west, north) is its corner.
fn tiff(z: &[f32], w: usize, h: usize, px: f64, west: f64, north: f64) -> Vec<u8> {
    let f = |v: &[f64]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let keys: Vec<u8> = [1u16, 1, 0, 3, 1024, 0, 1, 1, 1025, 0, 1, 1, 3072, 0, 1, 3857].iter().flat_map(|x| x.to_le_bytes()).collect();
    let more = [f(&[px, px, 0.0]), f(&[0.0, 0.0, 0.0, west, north, 0.0]), keys];
    let bytes = (z.len() * 4) as u32;
    // (tag, type, count, value; None: where the next of `more`, or the heights, lie)
    let tags: [(u16, u16, u32, Option<u32>); 13] = [(256, 4, 1, Some(w as u32)), (257, 4, 1, Some(h as u32)), (258, 3, 1, Some(32)), (259, 3, 1, Some(1)), (262, 3, 1, Some(1)), (273, 4, 1, None),
        (277, 3, 1, Some(1)), (278, 4, 1, Some(h as u32)), (279, 4, 1, Some(bytes)), (339, 3, 1, Some(3)), (33550, 12, 3, None), (33922, 12, 6, None), (34735, 3, 16, None)];
    let first = 8 + 2 + 12 * tags.len() as u32 + 4;
    let data = first + more.iter().map(|m| m.len() as u32).sum::<u32>();
    let mut o = b"II*\0\x08\0\0\0".to_vec();
    o.extend((tags.len() as u16).to_le_bytes());
    let mut next = first;
    let mut k = 0;
    for (tag, kind, n, v) in tags {
        o.extend(tag.to_le_bytes());
        o.extend(kind.to_le_bytes());
        o.extend(n.to_le_bytes());
        o.extend(v.unwrap_or_else(|| if tag == 273 { data } else {
            next += more[k].len() as u32;
            k += 1;
            next - more[k - 1].len() as u32
        }).to_le_bytes());
    }
    o.extend([0; 4]);
    more.iter().for_each(|m| o.extend(m));
    z.iter().for_each(|v| o.extend(v.to_le_bytes()));
    o
}

/// The editor lays the land and the roads into the project, without a window.
fn lay(w: &Want, from: &Path, dir: &Path, country: &str) -> Result<Vec<String>, String> {
    let exe = viewer::viewer_exe().ok_or("evoview is not here - it comes with ACECM")?;
    // (the heights of the United States are measured finer than the rest)
    let grain = if country.eq_ignore_ascii_case("us") { 12 } else { 30 };
    let side = (((w.half + 130.0) * 2.0) / 64.0).ceil() * 64.0;
    let on = |b: bool| b as u8;
    std::fs::write(from.join("make.txt"), format!("land land.tif side {side} grain {grain}\nosm roads.osm roads {} reach {} houses {} woods {}\nsettle {country}\n", w.roads, w.half, on(w.houses), on(w.woods)))
        .map_err(|e| e.to_string())?;
    let mut c = std::process::Command::new(&exe);
    // (the script names its files by their bare names: a path may hold spaces)
    c.arg(crate::convert::game_content()).arg("--edit").arg(dir).args(["--edit-make", "make.txt"]).current_dir(from);
    if let Some(b) = crate::convert::converter() {
        c.env("EVOVIEW_MAP_BUILDER", b);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000 | 0x4000); // no window, below normal
    }
    let mut child = c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().map_err(|e| format!("the editor did not start: {e}"))?;
    procs::tie_to_us(&child);
    // (each pipe is emptied while it runs: a full one would hold it up)
    let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let read = |r: &mut dyn std::io::Read| { let mut b = Vec::new(); let _ = r.read_to_end(&mut b); String::from_utf8_lossy(&b).into_owned() };
    let (out, err, ok) = std::thread::scope(|s| {
        let (o, e) = (s.spawn(move || read(&mut out)), s.spawn(move || read(&mut err)));
        let ok = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st.success(),
                Ok(None) if job(|j| j.stop) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(_) => break false,
            }
        };
        (o.join().unwrap_or_default(), e.join().unwrap_or_default(), ok)
    });
    step("map")?;
    if !ok {
        logs::warn(format!("real place: {out}{err}"));
        return Err(err.lines().rev().find_map(|l| l.strip_prefix("edit: ")).unwrap_or("the editor could not make the map (see Diagnostics)").to_string());
    }
    let notes: Vec<String> = out.lines().filter_map(|l| l.strip_prefix("made: ")).map(String::from).collect();
    logs::info(format!("real place: {} ({:.4}, {:.4}): {}", dir.display(), w.lat, w.lon, notes.join("; ")));
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_by_their_numbers() {
        assert_eq!(by_numbers("50.383, 6.93"), Some((50.383, 6.93)));
        assert_eq!(by_numbers("-33.9 18.4"), Some((-33.9, 18.4)));
        for q in ["Adenau", "91, 0", "50.3", "1, 2, 3", "89 10", "NaN, 1", ""] {
            assert_eq!(by_numbers(q), None, "{q}");
        }
    }

    #[test]
    fn heights_in_colours() {
        assert_eq!(metres([128, 0, 0]), 0.0);
        assert_eq!(metres([130, 138, 128]), 650.5);
        assert_eq!(metres([127, 252, 0]), -4.0);
    }

    #[test]
    fn the_tiff_says_where_it_lies() {
        let t = tiff(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 3, 2, 9.5, 1000.0, -50.0);
        let at = |o: usize| u32::from_le_bytes(t[o..o + 4].try_into().unwrap()) as usize;
        let tag = |id: u16| (0..13).map(|i| 10 + i * 12).find(|o| t[*o..*o + 2] == id.to_le_bytes()).unwrap() + 8;
        let f = |o: usize| f64::from_le_bytes(t[o..o + 8].try_into().unwrap());
        assert_eq!((at(tag(256)), at(tag(257)), at(tag(279))), (3, 2, 24));
        assert_eq!((f(at(tag(33550))), f(at(tag(33922)) + 24), f(at(tag(33922)) + 32)), (9.5, 1000.0, -50.0));
        assert_eq!(t[at(tag(34735))..][..8], [1, 0, 1, 0, 0, 0, 3, 0]);
        let d = at(tag(273));
        assert_eq!((d + 24, f32::from_le_bytes(t[d + 20..d + 24].try_into().unwrap())), (t.len(), 6.0));
    }

    #[test]
    fn pictures_only_of_the_world() {
        assert!(picture(18, 0, 0).is_none() && picture(3, 8, 0).is_none() && picture(3, 0, 9).is_none());
    }
}
