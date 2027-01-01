//! Convert an Assetto Corsa (AC1) car into an EVO mod with the bundled
//! converter (`aceconv.exe`, built from converter/ in this repository), run
//! as a hidden, low-priority child process; then drop the result into the
//! game's (and optionally the server's) mods folder.
//!
//! ACECM only starts the converter and reads its output. Everything the
//! converter needs from the game (the donor car it starts from, the material
//! templates, the sound template) it builds itself from the user's own
//! content.kspkg on first use, into the work folder. One conversion at a
//! time.
//!
//! The converter's commands used here:
//!   car <ac1 dir> <out dir> --id <id> [--content <content.kspkg>]
//!   check-car <car.kspkg> [content.kspkg]
//!   car-id <folder>...            the default id of each folder
//!   legacy-id <mods> cars <ac1 dir>   earlier conversions of the same car
//!   reset-car-settings <id>       forget the game's saved cameras / mirrors

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use crate::{config, logs, mods, procs};

pub(crate) struct Job {
    pub(crate) state: &'static str,
    pub(crate) car: String,
    pub(crate) id: String,
    pub(crate) lines: Vec<String>,
    pub(crate) started: Option<Instant>,
    pub(crate) secs: f64,
    pub(crate) result: Value,
    pub(crate) cancel: bool,
    /// files are going into the game: too late to stop
    pub(crate) installing: bool,
}

pub(crate) static JOB: LazyLock<Mutex<Job>> = LazyLock::new(|| Mutex::new(Job {
    state: "idle", car: String::new(), id: String::new(), lines: Vec::new(), started: None, secs: 0.0, result: Value::Null, cancel: false, installing: false,
}));

/// The converter process of the running job, held so Stop ends exactly that
/// process (a bare pid may belong to someone else once it has exited).
static CHILD: Mutex<Option<std::process::Child>> = Mutex::new(None);

impl Job {
    pub(crate) fn running(what: String, id: String) -> Job {
        Job { state: "running", car: what, id, lines: Vec::new(), started: Some(Instant::now()), secs: 0.0, result: Value::Null, cancel: false, installing: false }
    }
}

/// Lives as long as a job's thread: a panic there ends the job as an error
/// instead of leaving it "running" (and every later one refused) for ever.
pub(crate) struct JobEnd;

impl Drop for JobEnd {
    fn drop(&mut self) {
        let mut j = JOB.lock().unwrap_or_else(|e| e.into_inner());
        if j.state == "running" {
            j.state = "error";
            j.result = json!({"ok": false, "error": "the conversion stopped unexpectedly - see ACECM's log"});
        }
        crate::convertqueue::ended(&j);
    }
}

/// From here on the job installs: false when Stop was pressed before.
pub(crate) fn begin_install() -> bool {
    let mut j = JOB.lock().unwrap();
    if !j.cancel {
        j.installing = true;
    }
    !j.cancel
}

fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default()
}

/// The converter: the copy unpacked from this exe's bundle; then one beside
/// the exe; then (a run from the source tree) the one this build compiled.
/// ACECM_ACECONV overrides all of them (development).
pub fn converter() -> Option<PathBuf> {
    let mut c: Vec<PathBuf> = Vec::new();
    if let Some(p) = std::env::var_os("ACECM_ACECONV") {
        c.push(PathBuf::from(p));
    }
    crate::bundle::wait_exes();
    c.push(crate::bundle::tools_dir().join("aceconv.exe"));
    c.push(exe_dir().join("aceconv.exe"));
    if let Some(p) = option_env!("ACECM_CONVERTER_BUILT") {
        c.push(PathBuf::from(p));
    }
    c.into_iter().find(|p| p.is_file())
}

/// The converter's source revision (converter/UPSTREAM_REV at build time).
pub const CONVERTER_REV: &str = env!("ACECM_CONVERTER_REV");

fn default_ac1_root() -> String {
    // Steam knows which library it is in (asked until it is found)
    static FOUND: Mutex<String> = Mutex::new(String::new());
    let mut f = FOUND.lock().unwrap();
    if f.is_empty() {
        *f = crate::detect::steam_app_dir("244210");
    }
    if !f.is_empty() {
        return f.clone();
    }
    let c = [
        PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\assettocorsa"),
        PathBuf::from(r"D:\SteamLibrary\steamapps\common\assettocorsa"),
        PathBuf::from(r"E:\SteamLibrary\steamapps\common\assettocorsa"),
    ];
    c.iter().find(|p| p.is_dir()).or(c.first()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

fn defaults() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("ac1_root".into(), json!(default_ac1_root()));
    // converted cars are built here (several hundred MB each), plus what the
    // converter generates from the game once (_aceconv\)
    m.insert("out_dir".into(), json!(crate::paths::data().join("converted").to_string_lossy()));
    // 0 = automatic: half the cores, fewer when memory is short
    m.insert("threads".into(), json!(0));
    // 0 = automatic: what is free, less a safety margin
    m.insert("memory_gb".into(), json!(0));
    // upscale low-resolution maps (the converter's --upscale, its own
    // upscaler): on by default; the first conversion is a little slower and
    // packages larger, later ones reuse the cache
    m.insert("upscale".into(), json!(true));
    m
}

/// The settings: defaults overlaid with config.json "convert" (and, from an
/// older development build, "dev_convert" - only its folders carry over).
pub(crate) fn settings() -> Map<String, Value> {
    let mut m = defaults();
    let cfg = config::load();
    let mut apply = |s: &Map<String, Value>, keys: &[&str]| {
        for (k, v) in s {
            if !keys.contains(&k.as_str()) {
                continue;
            }
            match v {
                Value::String(t) if !t.trim().is_empty() => { m.insert(k.clone(), json!(t.trim())); }
                Value::Number(_) | Value::Bool(_) => { m.insert(k.clone(), v.clone()); }
                _ => {}
            }
        }
    };
    if let Some(Value::Object(s)) = cfg.get("dev_convert") {
        apply(s, &["ac1_root", "out_dir"]);
    }
    if let Some(Value::Object(s)) = cfg.get("convert") {
        apply(s, &["ac1_root", "out_dir", "extra_dirs", "threads", "memory_gb", "upscale"]);
    }
    m
}

pub(crate) fn s(m: &Map<String, Value>, k: &str) -> String {
    m.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string()
}

fn n(m: &Map<String, Value>, k: &str) -> u64 {
    m.get(k).and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|t| t.trim().parse().ok()))).unwrap_or(0)
}

/// The work folder and what the converter keeps in it from the game.
pub(crate) fn out_dir() -> PathBuf {
    PathBuf::from(s(&settings(), "out_dir"))
}

fn generated_dir() -> PathBuf {
    out_dir().join("_aceconv")
}

// ------------------------------------------------------------- threads --

/// (total, available) physical memory in bytes.
pub fn memory() -> (u64, u64) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
            return (m.ullTotalPhys, m.ullAvailPhys);
        }
    }
    (0, 0)
}

/// Memory one converter worker thread can take at its peak (a car's largest
/// textures in flight), and what the converter needs before any worker.
const PER_THREAD: u64 = 700 << 20;
const BASE: u64 = 900 << 20;
/// left free for the game, the browser and everything else
const MARGIN: u64 = 2 << 30;

/// The worker threads for a build of the track editor. It takes 0.9 GB with 4
/// threads and with 12 (measured), so memory does not limit them: with the game
/// open it had one, and took 141 s for 21.
fn map_threads() -> usize {
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let asked = n(&settings(), "threads") as usize;
    if asked == 0 { (cores / 2).max(1) } else { asked.min(cores) }
}

/// The worker threads to give the converter now, and why.
pub fn threads() -> (usize, String) {
    let st = settings();
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let asked = n(&st, "threads") as usize;
    let want = if asked == 0 { (cores / 2).max(1) } else { asked.min(cores) };
    let (total, avail) = memory();
    let budget = match n(&st, "memory_gb") {
        0 => avail.saturating_sub(MARGIN),
        gb => (gb << 30).min(avail),
    };
    if total == 0 {
        return (want, format!("{want} of {cores} cores"));
    }
    let fit = (budget.saturating_sub(BASE) / PER_THREAD).max(1) as usize;
    let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
    if fit < want {
        (fit, format!("{fit} of {cores} cores: {:.1} GB of memory free, about {:.1} GB per thread", gb(avail), gb(PER_THREAD)))
    } else {
        (want, format!("{want} of {cores} cores ({:.1} GB of memory free)", gb(avail)))
    }
}

// ---------------------------------------------------------- the runner --

/// A converter command with ACECM's environment: the game's content.kspkg,
/// the work folder for what is generated from it, the thread count; hidden
/// and below normal priority so the PC stays usable.
pub(crate) fn command(conv: &Path, args: &[String]) -> Command {
    let mut cmd = Command::new(conv);
    cmd.args(args).stdin(Stdio::null());
    let game = game_content();
    if game.is_file() {
        cmd.env("ACECONV_GAME_CONTENT", &game);
    }
    let gen = generated_dir();
    cmd.env("ACECONV_DONOR_DIR", gen.join("donor"));
    cmd.env("ACECONV_FMOD_DIR", gen.join("fmod_template"));
    let t = if args.first().is_some_and(|a| a == "map") { map_threads() } else { threads().0 }.to_string();
    cmd.env("ACECONV_THREADS", &t);
    cmd.env("ACECONV_SHARE_THREADS", &t);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS (the converter
        // drops itself to idle as well)
        cmd.creation_flags(0x0800_0000 | 0x0000_4000);
    }
    cmd
}

/// The game's content.kspkg (the one every client-archive reader uses,
/// ACECM_CLIENT_KSPKG included).
pub(crate) fn game_content() -> PathBuf {
    crate::viewer::package().map(PathBuf::from).unwrap_or_else(|| Path::new(&crate::detect::find("game_dir", false)).join("content.kspkg"))
}

/// A short converter command's stdout lines (ids, earlier conversions).
pub(crate) fn query(args: &[String]) -> Result<Vec<String>, String> {
    let conv = converter().ok_or("the converter is missing from this build")?;
    let o = output(&mut command(&conv, args)).map_err(|e| format!("could not run the converter: {e}"))?;
    if !o.status.success() {
        let e = String::from_utf8_lossy(&o.stderr);
        return Err(e.lines().last().unwrap_or("the converter failed").to_string());
    }
    Ok(String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim_end().to_string()).collect())
}

/// Command::output() for a converter process that must not outlive ACECM.
pub(crate) fn output(cmd: &mut Command) -> std::io::Result<std::process::Output> {
    let child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    procs::tie_to_us(&child);
    child.wait_with_output()
}

/// Each line of `r`. ⚠ Not lines(): that ends at the first byte that is not
/// UTF-8 (a graphics driver's message), and the closed pipe then kills the
/// converter at its next print.
fn each_line(r: impl std::io::Read, f: impl Fn(String)) {
    let mut r = BufReader::new(r);
    let mut b = Vec::new();
    while matches!(r.read_until(b'\n', &mut b), Ok(n) if n > 0) {
        f(String::from_utf8_lossy(&b).trim_end().to_string());
        b.clear();
    }
}

/// Run one converter process of the job: `on(is_stderr, line)` hears its
/// output, Stop ends it. Ok = its exit code.
fn run_child(cmd: &mut Command, on: &(dyn Fn(bool, String) + Sync)) -> std::io::Result<i32> {
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    procs::tie_to_us(&child);
    let (out, err) = (child.stdout.take(), child.stderr.take());
    *CHILD.lock().unwrap() = Some(child);
    // Stop pressed before there was a process to end
    if JOB.lock().unwrap().cancel {
        kill_child();
    }
    std::thread::scope(|s| {
        s.spawn(|| { if let Some(e) = err { each_line(e, |l| on(true, l)) } });
        if let Some(o) = out { each_line(o, |l| on(false, l)) }
    });
    loop {
        let done = CHILD.lock().unwrap().as_mut().map(|c| c.try_wait());
        match done {
            Some(Ok(None)) => std::thread::sleep(std::time::Duration::from_millis(20)),
            r => {
                *CHILD.lock().unwrap() = None;
                return match r { Some(Ok(Some(s))) => Ok(s.code().unwrap_or(-1)), Some(Err(e)) => Err(e), _ => Ok(-1) };
            }
        }
    }
}

fn kill_child() {
    if let Some(c) = CHILD.lock().unwrap().as_mut() {
        let _ = c.kill();
    }
}

/// Why a conversion failed, from its output: the converter's own error (the
/// disk is full, a file it cannot read), else the exit code.
pub(crate) fn why_failed(code: i32, lines: &[String]) -> String {
    if let Some(e) = lines.iter().rev().find_map(|l| l.strip_prefix("! error: ")) {
        return e.to_string();
    }
    match lines.iter().rposition(|l| l.starts_with("! ") && l.contains("panicked at")) {
        Some(i) => format!("the converter crashed: {}", lines.get(i + 1).and_then(|l| l.strip_prefix("! ")).unwrap_or("no message")),
        None => format!("converter exited with code {code}"),
    }
}

/// What a stopped or crashed run left in the work folder: half-written
/// packages, half-generated donor / template folders (whose process is
/// gone) and day-old .acemod rebuilds. Call with no conversion running.
fn sweep_work(out: &Path) {
    let list = |d: &Path| std::fs::read_dir(d).map(|r| r.flatten().collect::<Vec<_>>()).unwrap_or_default();
    for e in list(out) {
        if e.file_name().to_string_lossy().ends_with(".kspkg.part") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    for e in list(&out.join("_aceconv")) {
        let n = e.file_name().to_string_lossy().into_owned();
        let pid = ["donor.tmp-", "fmod_template.tmp-"].iter().find_map(|p| n.strip_prefix(p)).and_then(|p| p.parse::<u32>().ok());
        if pid.is_some_and(|p| !procs::alive(p)) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    for e in list(&out.join("_acemod_install")) {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a.as_secs() > 86400);
        if old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// The work folder, ready for a conversion of up to `need` bytes.
pub(crate) fn prepare_work(out: &Path, need: u64) -> Result<(), String> {
    if !out.is_absolute() {
        return Err(format!("the work folder \"{}\" is not a full path - set it under Setup", out.display()));
    }
    std::fs::create_dir_all(out).map_err(|e| format!("work folder {}: {e}", out.display()))?;
    match crate::install::room_for(out, need) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Run a conversion, streaming its output into the job. None when it could
/// not start (the job says why). (exit code, seconds, cancelled)
pub(crate) fn run_converter(conv: &Path, args: &[String], cwd: &Path) -> Option<(i32, f64, bool)> {
    let t0 = Instant::now();
    sweep_work(cwd);
    let (t, why) = if args.first().is_some_and(|a| a == "map") { (map_threads(), "a map needs about 1 GB of memory".to_string()) } else { threads() };
    JOB.lock().unwrap().lines.push(format!("ACECM: converter {} with {t} thread(s) - {why}", if CONVERTER_REV.is_empty() { "(local build)" } else { CONVERTER_REV }));
    let mut cmd = command(conv, args);
    cmd.current_dir(cwd);
    let push = |err: bool, l: String| JOB.lock().unwrap().lines.push(if err { format!("! {l}") } else { l });
    let code = match run_child(&mut cmd, &push) {
        Ok(c) => c,
        Err(e) => {
            let mut j = JOB.lock().unwrap();
            j.state = "error";
            j.result = json!({"ok": false, "error": format!("could not start the converter: {e}")});
            return None;
        }
    };
    let cancelled = JOB.lock().unwrap().cancel;
    if code != 0 {
        sweep_work(cwd);
    }
    Some((code, t0.elapsed().as_secs_f64(), cancelled))
}

/// Run `aceconv check-car` / `check-track`: the summary {ok, errors,
/// warnings, lines}. The lines also go to the job's output.
pub(crate) fn check(conv: &Path, args: &[String]) -> Value {
    JOB.lock().unwrap().lines.push(format!("ACECM: checking the result ({})", args.first().map(|s| s.as_str()).unwrap_or("")));
    let (so, se) = (Mutex::new(Vec::new()), Mutex::new(Vec::new()));
    let code = run_child(&mut command(conv, args), &|err, l| if err { se.lock().unwrap().push(format!("! {l}")) } else { so.lock().unwrap().push(l) });
    let (ok, lines) = match code {
        Ok(c) => {
            let mut l = so.into_inner().unwrap();
            l.extend(se.into_inner().unwrap());
            (c == 0, l)
        }
        Err(e) => (false, vec![format!("could not run the validator: {e}")]),
    };
    // "<what>: N files, R references, E errors, W warnings"
    let count = |word: &str| -> Option<u64> {
        let first = lines.first()?;
        // the last one: <what> is a path and may hold the word itself
        let i = first.rfind(&format!(" {word}"))?;
        first[..i].rsplit(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
    };
    let errors = count("errors").unwrap_or(if ok { 0 } else { 1 });
    let warnings = count("warnings").unwrap_or(0);
    JOB.lock().unwrap().lines.extend(lines.iter().map(|l| format!("  check: {l}")));
    json!({"ok": ok, "errors": errors, "warnings": warnings, "lines": lines})
}

// -------------------------------------------------------------- history --

fn history_path() -> PathBuf {
    crate::paths::data().join("convert_history.json")
}

pub(crate) fn history() -> Map<String, Value> {
    let read = |p: PathBuf| std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str::<Map<String, Value>>(&t).ok());
    read(history_path())
        // an older development build's history: its ids are of the old
        // scheme, so only the "converted / in the game" marks are used
        .or_else(|| read(crate::paths::data().join("dev_convert_history.json")))
        .unwrap_or_default()
}

/// Change the history: one read-edit-write at a time (a finishing job and
/// an uninstall used to drop each other's change).
pub(crate) fn edit_history(f: impl FnOnce(&mut Map<String, Value>)) {
    static ONE: Mutex<()> = Mutex::new(());
    let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = history();
    f(&mut h);
    save_history(&h);
}

/// Remember how a conversion went. `placed`: it went where it was asked to
/// go, so what the game has is this one. ⚠ After a failure, an earlier
/// conversion still in the game keeps its id: the page's Remove button goes
/// by it.
pub(crate) fn record(kind: &str, key: String, mut entry: Value, placed: bool) {
    let newest = newest_rev(kind);
    edit_history(|h| {
        if entry["ok"] != true && entry["built"] != true {
            if let Some(old) = history_id(h, &key, kind).filter(|i| !in_game(kind, i).is_empty()) {
                entry["id"] = json!(old);
            }
        }
        if placed {
            entry["rev"] = json!(newest);
        } else if let Some(was) = h.get(&key).filter(|w| w["id"] == entry["id"]) {
            // the game still has the one before
            entry["rev"] = json!(rev_of(&revisions(), kind, was));
            entry["tried"] = json!(newest);
            if entry["built"] == true {
                entry["built_rev"] = json!(newest);
            }
        }
        h.insert(key, entry);
    });
}

/// A track built earlier went into the game now.
pub(crate) fn built_placed(id: &str) {
    edit_history(|h| for (_, e) in h.iter_mut().filter(|(k, e)| k.starts_with("track:") && e["id"] == id) {
        if let Some(r) = e.as_object_mut().and_then(|o| o.remove("built_rev")) {
            e["rev"] = r;
        }
    });
}

// -------------------------------------------------- older conversions --

/// What a version of the converter did better (`aceconv revisions`).
#[derive(Clone)]
pub(crate) struct Revision {
    kind: String,
    n: u64,
    at: u64,
    what: String,
}

/// Asked once per run; nothing while the converter is missing.
fn revisions() -> Vec<Revision> {
    static ALL: Mutex<Option<Vec<Revision>>> = Mutex::new(None);
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    if all.is_none() {
        *all = query(&["revisions".into()]).ok().map(|l| l.iter().filter_map(|l| {
            let p: Vec<&str> = l.split('\t').collect();
            Some(Revision { kind: p.first()?.to_string(), n: p.get(1)?.parse().ok()?, at: p.get(2)?.parse().ok()?, what: p.get(3)?.to_string() })
        }).collect());
    }
    all.clone().unwrap_or_default()
}

fn newest_rev(kind: &str) -> u64 {
    revisions().iter().filter(|r| r.kind == kind).map(|r| r.n).max().unwrap_or(0)
}

/// The revision behind a history entry. Before ACECM kept the number it goes
/// by the date: what had been published when it was converted.
fn rev_of(revs: &[Revision], kind: &str, e: &Value) -> u64 {
    e["rev"].as_u64().unwrap_or_else(|| {
        let at = e["at"].as_u64().unwrap_or(0);
        revs.iter().filter(|r| r.kind == kind && r.at <= at).map(|r| r.n).max().unwrap_or(0)
    })
}

/// What converting again brings a history entry: null when the game has the
/// newest (or none of it), else {what: [..], tried: this version failed on it}.
fn older(kind: &str, e: &Value) -> Value {
    if e["installed"].as_array().is_none_or(|a| a.is_empty()) {
        return Value::Null;
    }
    let revs = revisions();
    let have = rev_of(&revs, kind, e);
    let news: Vec<&str> = revs.iter().filter(|r| r.kind == kind && r.n > have).map(|r| r.what.as_str()).collect();
    if news.is_empty() {
        return Value::Null;
    }
    json!({"what": news, "tried": e["tried"].as_u64() == Some(newest_rev(kind)) && e["ok"] != true})
}

/// Older conversions in the game whose Assetto Corsa original is in none of
/// the folders (any more): nothing to convert again from.
pub(crate) fn older_lost(h: &Map<String, Value>, kind: &str, have: &std::collections::HashSet<String>) -> Vec<String> {
    h.keys().filter(|k| k.starts_with("track:") == (kind == "tracks"))
        .map(|k| (k, k.trim_start_matches("track:")))
        .filter(|(_, f)| !have.contains(*f))
        .filter(|(k, _)| !last_of(h, k, kind)["older"].is_null())
        .map(|(_, f)| f.to_string()).collect()
}

/// Where a converted id is installed now, from the folders themselves (the
/// history goes stale when a mod is removed or replaced elsewhere).
pub(crate) fn in_game(kind: &str, id: &str) -> Vec<Value> {
    if id.is_empty() || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return vec![];
    }
    if kind == "tracks" {
        return crate::converttrack::converted_here(id).map(|p| json!({"to": p.to_string_lossy()})).into_iter().collect();
    }
    [("game", mods::client_mods_dir()), ("server", mods::mods_dir())].into_iter()
        .map(|(to, d)| (to, Path::new(&d).join(format!("{id}.kspkg")))).filter(|(_, p)| p.is_file())
        .map(|(to, p)| json!({"to": to, "path": p.to_string_lossy()})).collect()
}

/// A list entry's `last`: its history, with where it is installed now.
pub(crate) fn last_of(h: &Map<String, Value>, key: &str, kind: &str) -> Value {
    let Some(mut e) = h.get(key).cloned().filter(|e| e.is_object()) else { return Value::Null };
    e["installed"] = json!(in_game(kind, e["id"].as_str().unwrap_or("")));
    e["older"] = older(kind, &e);
    e
}

fn save_history(h: &Map<String, Value>) {
    let p = history_path();
    let _ = std::fs::create_dir_all(p.parent().unwrap_or(Path::new(".")));
    let tmp = p.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_string_pretty(h).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ---------------------------------------------------------------- ids --

/// Is `id` a valid converted id of that kind (the converter's own rule:
/// the stock character set; cars ks_ + 13..37 characters, tracks 3..16)?
pub(crate) fn valid_id(kind: &str, id: &str) -> bool {
    let chars = !id.is_empty() && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        && id.starts_with(|c: char| c.is_ascii_lowercase()) && !id.ends_with('_');
    if kind == "cars" {
        chars && id.starts_with("ks_") && (13..=37).contains(&id.len())
    } else {
        chars && (3..=16).contains(&id.len())
    }
}

/// The refusal when `id` belongs to another conversion than `key`'s, or to a
/// mod ACECM did not convert: going on would replace it. The page asks and
/// sends the request again with `overwrite`.
pub(crate) fn taken(kind: &str, key: &str, id: &str, body: &Value) -> Option<Value> {
    if body["overwrite"] == true {
        return None;
    }
    let out = out_dir();
    let there = !in_game(kind, id).is_empty()
        || if kind == "tracks" { out.join(id).join("ui").join("track_decl.json").is_file() } else { out.join(format!("{id}.kspkg")).is_file() };
    if !there {
        return None;
    }
    // whoever converted under it last has it
    let h = history();
    let owner = h.iter().filter(|(k, e)| k.starts_with("track:") == (kind == "tracks") && e["id"].as_str().is_some_and(|i| i.eq_ignore_ascii_case(id)))
        .max_by_key(|(_, e)| e["at"].as_u64().unwrap_or(0)).map(|(k, _)| k.as_str());
    if owner == Some(key) {
        return None;
    }
    let what = if kind == "tracks" { "track" } else { "car" };
    let whose = match owner {
        Some(o) => format!("the converted {what} \"{}\"", o.trim_start_matches("track:")),
        None => format!("a {what} mod ACECM has no record of converting"),
    };
    Some(json!({"ok": false, "confirm": "overwrite", "error": format!("The id {id} is already used by {whose}")}))
}

/// Is `id` one of the game's own cars / tracks? A conversion under it would
/// shadow (a track: take the rows of) the stock one.
pub(crate) fn is_stock(kind: &str, id: &str) -> bool {
    crate::kspkg::find_entry(&game_content(), &format!(r"content\{kind}\{id}").to_lowercase()).ok().flatten().is_some()
}

static IDS: LazyLock<Mutex<std::collections::HashMap<String, String>>> = LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// The converter's default id for each AC1 folder (`car-id` / `track-id`,
/// which also steer clear of the stock ids). Asked once per folder per run.
pub(crate) fn default_ids(kind: &str, folders: &[String]) -> std::collections::HashMap<String, String> {
    let key = |f: &str| format!("{kind}|{f}");
    let missing: Vec<String> = {
        let c = IDS.lock().unwrap();
        folders.iter().filter(|f| !c.contains_key(&key(f))).cloned().collect()
    };
    // a long command line is split (Windows allows ~32k characters)
    for chunk in missing.chunks(200) {
        let mut args = vec![if kind == "cars" { "car-id" } else { "track-id" }.to_string()];
        args.extend(chunk.iter().cloned());
        if let Ok(lines) = query(&args) {
            let mut c = IDS.lock().unwrap();
            for l in lines {
                if let Some((f, id)) = l.split_once('\t') {
                    if valid_id(kind, id.trim()) {
                        c.insert(key(f), id.trim().to_string());
                    }
                }
            }
        }
    }
    let c = IDS.lock().unwrap();
    folders.iter().filter_map(|f| c.get(&key(f)).map(|id| (f.clone(), id.clone()))).collect()
}

/// Has anything been converted here yet?
pub fn used() -> bool {
    !history().is_empty()
}

/// Earlier conversions of the same AC1 source in a mods folder
/// (`aceconv legacy-id`): [{id, strength, path, why}], strongest first.
/// strength 2 = it names the same source folder, 1 = the same display name.
pub(crate) fn earlier(mods_dir: &Path, kind: &str, src: &Path) -> Vec<Value> {
    if !mods_dir.is_dir() {
        return vec![];
    }
    let lines = query(&["legacy-id".into(), mods_dir.to_string_lossy().into_owned(), kind.into(), src.to_string_lossy().into_owned()]).unwrap_or_default();
    lines.iter().filter_map(|l| {
        let p: Vec<&str> = l.split('\t').collect();
        if p.len() < 4 || p[0].is_empty() || !p[0].bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            return None;
        }
        Some(json!({"id": p[0], "strength": p[1].parse::<u8>().unwrap_or(1), "path": p[2], "why": p[3]}))
    }).collect()
}

/// GET /api/convert/earlier?kind=cars|tracks&folder=<ac1 folder>
pub fn earlier_api(kind: &str, folder: &str) -> Value {
    if !valid_folder(folder) || (kind != "cars" && kind != "tracks") {
        return json!({"ok": false, "error": "bad request"});
    }
    let src = source_item(kind, folder)
        .unwrap_or_else(|| Path::new(&s(&settings(), "ac1_root")).join("content").join(kind).join(folder));
    json!({"ok": true, "earlier": earlier(Path::new(&mods::client_mods_dir()), kind, &src)})
}

/// Forget the game's saved cameras and mirrors of these car ids
/// (`aceconv reset-car-settings`), after copying the two settings files to
/// <data>\convert_backups\<time>\. The game re-applies a saved entry over a
/// reinstalled car, so a replaced conversion would keep its old cameras.
pub(crate) fn reset_car_settings(ids: &[String]) -> Value {
    let Some(saved) = Some(PathBuf::from(crate::gamesettings::settings_dir())).filter(|d| d.is_dir()) else {
        return json!({"ok": true, "skipped": "no Saved Games\\ACE folder"});
    };
    if procs::game_running() {
        return json!({"ok": false, "skipped": "the game is running: its saved cameras for this car were left alone (close the game and convert again to reset them)"});
    }
    let backup = crate::paths::data().join("convert_backups").join(format!("{}_settings", now()));
    let mut copied = Vec::new();
    for f in ["CarCameras.carcamerausersettings", "CarMirrors.carmirrorsusersettings"] {
        let p = saved.join(f);
        if p.is_file() {
            if let Err(e) = std::fs::create_dir_all(&backup).and_then(|_| std::fs::copy(&p, backup.join(f))) {
                return json!({"ok": false, "error": format!("could not back up {}: {e} - nothing was reset", p.display())});
            }
            copied.push(f);
        }
    }
    if copied.is_empty() {
        return json!({"ok": true, "removed": []});
    }
    let mut removed = Vec::new();
    let mut errors = Vec::new();
    for id in ids {
        // ⚠ the folder just backed up: the converter's own default misses a
        // moved Saved Games
        match query(&["reset-car-settings".into(), id.clone(), "--dir".into(), saved.to_string_lossy().into_owned()]) {
            Ok(lines) => removed.extend(lines.into_iter().filter(|l| l.starts_with("removed "))),
            Err(e) => errors.push(format!("{id}: {e}")),
        }
    }
    json!({"ok": errors.is_empty(), "removed": removed, "backup": backup.to_string_lossy(), "error": errors.join("; ")})
}

// ------------------------------------------------------------- info --

/// GET /api/convert: settings, whether each part is there, the history.
pub fn info() -> Value {
    let st = settings();
    let game = crate::detect::find("game_dir", false);
    let conv = converter();
    let (t, why) = threads();
    let (total, avail) = memory();
    let gen = generated_dir();
    json!({
        "ok": true,
        "settings": st,
        "present": {
            "ac1_root": Path::new(&s(&st, "ac1_root")).join("content").join("cars").is_dir()
                || Path::new(&s(&st, "ac1_root")).join("content").join("tracks").is_dir(),
            "aceconv": conv.is_some(),
            "out_dir": Path::new(&s(&st, "out_dir")).is_dir(),
            "game_content": game_content().is_file(),
            // built from the game on the first conversion (a minute or two)
            "donor": gen.join("donor").join("stamp.txt").is_file(),
        },
        "converter": conv.map(|p| p.to_string_lossy().into_owned()),
        "converter_rev": CONVERTER_REV,
        "threads": t, "threads_why": why,
        "cores": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        "memory": {"total": total, "available": avail},
        "game_dir": game,
        "game_running": procs::game_running(),
        // does the running game take new cars and tracks?
        "game_takes": crate::livetracks::able(),
        "client_mods": mods::client_mods_dir(),
        "server_mods": mods::mods_dir(),
        "history": history(),
    })
}

/// POST /api/convert/settings {ac1_root, out_dir, threads, memory_gb, upscale}
pub fn save_settings(body: &Value) -> Value {
    let mut cur = match config::load().get("convert") { Some(Value::Object(m)) => m.clone(), _ => Map::new() };
    for k in ["ac1_root", "out_dir", "extra_dirs"] {
        if let Some(v) = body.get(k).and_then(|v| v.as_str()) {
            // "Copy as path" puts quotes around it
            let v = if k == "extra_dirs" { v.trim() } else { v.trim().trim_matches('"').trim() };
            // ⚠ the converter runs IN the work folder: a relative one would
            // be looked up inside itself
            if k != "extra_dirs" && !v.is_empty() && !Path::new(v).is_absolute() {
                return json!({"ok": false, "error": format!("\"{v}\" is not a full path (like D:\\Games\\assettocorsa)")});
            }
            cur.insert(k.into(), json!(v));
        }
    }
    for k in ["threads", "memory_gb"] {
        if let Some(v) = body.get(k) {
            let x = v.as_u64().or_else(|| v.as_str().and_then(|t| t.trim().parse().ok())).unwrap_or(0).min(256);
            cur.insert(k.into(), json!(x));
        }
    }
    if let Some(v) = body.get("upscale").and_then(|v| v.as_bool()) {
        cur.insert("upscale".into(), json!(v));
    }
    // The EVO game folder is ACECM's own `game_dir` setting (the same one
    // Settings edits); accept the folder or its content.kspkg / exe.
    let mut top = json!({"convert": cur});
    if let Some(v) = body.get("game_dir").and_then(|v| v.as_str()) {
        let v = v.trim().trim_matches('"');
        if v.is_empty() {
            top["game_dir"] = json!("");
        } else {
            let p = Path::new(v);
            let dir = if p.is_file() { p.parent().map(Path::to_path_buf).unwrap_or_default() } else { p.to_path_buf() };
            if !dir.join("content.kspkg").is_file() {
                return json!({"ok": false, "error": format!("{} has no content.kspkg - pick the Assetto Corsa EVO install folder", dir.display())});
            }
            top["game_dir"] = json!(dir.to_string_lossy());
        }
    }
    match config::save(&top) {
        Ok(_) => info(),
        Err(e) => json!({"ok": false, "error": e.to_string()}),
    }
}

// ------------------------------------------------------------ the list --

/// What the car list shows from AC1's ui_car.json. The file is often not
/// strict JSON (raw tabs/newlines inside strings), so it is cleaned first and
/// the fields are pulled out by hand as a last resort.
fn ui_car(dir: &Path) -> Map<String, Value> {
    let mut m = Map::new();
    let Ok(b) = std::fs::read(dir.join("ui").join("ui_car.json")) else { return m };
    let t: String = String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').chars().map(|c| if c == '\t' || c == '\r' || c == '\n' { ' ' } else { c }).collect();
    let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
    let grab = |key: &str| -> String {
        if let Some(x) = v.get(key) {
            return match x { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), _ => String::new() };
        }
        let pat = format!("\"{key}\"");
        t.find(&pat).and_then(|i| {
            let rest = t[i + pat.len()..].trim_start().strip_prefix(':')?.trim_start();
            if let Some(r) = rest.strip_prefix('"') {
                r.find('"').map(|e| r[..e].to_string())
            } else {
                Some(rest.chars().take_while(|c| c.is_ascii_digit()).collect())
            }
        }).unwrap_or_default()
    };
    for k in ["name", "brand", "class", "year", "country"] {
        let s = grab(k).trim().to_string();
        if !s.is_empty() {
            m.insert(k.into(), json!(s));
        }
    }
    let spec = |k: &str| v.get("specs").and_then(|s| s.get(k)).and_then(|x| x.as_str().map(String::from).or_else(|| x.as_f64().map(|f| f.to_string()))).unwrap_or_default();
    for (k, out) in [("bhp", "power"), ("weight", "weight")] {
        let s = spec(k).trim().to_string();
        if !s.is_empty() && s != "-" && s != "--" {
            m.insert(out.into(), json!(s));
        }
    }
    m
}

/// The picture for a car: its first skin's preview.jpg (what AC1's own car
/// picker shows), else the badge.
pub fn preview(folder: &str) -> Option<PathBuf> {
    if !valid_folder(folder) {
        return None;
    }
    let car = source_item("cars", folder)?;
    let mut skins: Vec<PathBuf> = std::fs::read_dir(car.join("skins")).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    skins.sort();
    skins.into_iter().map(|d| d.join("preview.jpg")).find(|p| p.is_file())
        .or_else(|| Some(car.join("ui").join("badge.png")).filter(|p| p.is_file()))
}

/// CSP's kn5 protection: the author locked the model. Those files are not
/// converted. Verdicts are kept on disk (data/kn5_locks.json) by file size +
/// time and the converter build, so the list is only slow the first time.
const PROTECT_MARK: &[u8] = b"__AC_SHADERS_PATCH_KN5ENC";

struct Locks {
    rev: String,
    map: std::collections::HashMap<String, (u64, u64, bool)>,
    dirty: bool,
}

/// The bundled converter's size + time: a new build (new keys, new layouts)
/// asks again about the ones that were locked.
fn lock_rev() -> String {
    converter().and_then(|c| std::fs::metadata(c).ok()).map(|m| {
        let t = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
        format!("{}:{t}", m.len())
    }).unwrap_or_default()
}

fn locks_file() -> PathBuf {
    crate::paths::data().join("kn5_locks.json")
}

static LOCKS: LazyLock<Mutex<Locks>> = LazyLock::new(|| {
    let rev = lock_rev();
    let mut map = std::collections::HashMap::new();
    if let Some(v) = std::fs::read(locks_file()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
        let same = v["rev"].as_str() == Some(rev.as_str());
        for (k, x) in v["locks"].as_object().into_iter().flatten() {
            if let (Some(l), Some(t), Some(b)) = (x[0].as_u64(), x[1].as_u64(), x[2].as_bool()) {
                // ("m|": is the author's marker in the file, nothing to do with the converter)
                if same || !b || k.starts_with("m|") {
                    map.insert(k.clone(), (l, t, b));
                }
            }
        }
    }
    Mutex::new(Locks { rev, map, dirty: false })
});

pub(crate) fn stamp_of(p: &Path) -> Option<(u64, u64)> {
    let md = std::fs::metadata(p).ok()?;
    Some((md.len(), md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)))
}

/// The cached verdict for `key` at `stamp`, else compute and remember it
/// (None = could not tell: treated as open, asked again next time).
fn lock_cached(key: String, stamp: (u64, u64), compute: impl FnOnce() -> Option<bool>) -> bool {
    if let Some(&(l, t, v)) = LOCKS.lock().unwrap().map.get(&key) {
        if (l, t) == stamp {
            return v;
        }
    }
    let Some(v) = compute() else { return false };
    let mut g = LOCKS.lock().unwrap();
    g.map.insert(key, (stamp.0, stamp.1, v));
    g.dirty = true;
    v
}

/// Write the verdicts once a list is built (not per file).
pub(crate) fn locks_flush() {
    let mut g = LOCKS.lock().unwrap();
    if !g.dirty {
        return;
    }
    let locks: Map<String, Value> = g.map.iter().map(|(k, &(l, t, b))| (k.clone(), json!([l, t, b]))).collect();
    let body = json!({"rev": g.rev, "locks": locks}).to_string();
    let f = locks_file();
    let tmp = f.with_extension("json.tmp");
    if std::fs::write(&tmp, body).is_ok() && std::fs::rename(&tmp, &f).is_ok() {
        g.dirty = false;
    }
}

/// Does the file carry CSP's protection marker (at the start or the end)?
pub(crate) fn kn5_marked(p: &Path) -> bool {
    stamp_of(p).is_some_and(|stamp| kn5_marked_at(p, stamp))
}

pub(crate) fn kn5_marked_at(p: &Path, stamp: (u64, u64)) -> bool {
    lock_cached(format!("m|{}", p.display()), stamp, || {
        // ⚠ the marker is at the START of some files and at the END of others
        use std::io::{Read, Seek, SeekFrom};
        let has = |b: &[u8]| b.windows(PROTECT_MARK.len()).any(|w| w == PROTECT_MARK);
        std::fs::File::open(p).map(|mut f| {
            let mut buf = vec![0u8; 64 * 1024];
            let n = f.read(&mut buf).unwrap_or(0);
            if has(&buf[..n]) {
                return true;
            }
            if stamp.0 > buf.len() as u64 && f.seek(SeekFrom::End(-(buf.len() as i64))).is_ok() {
                let n = f.read(&mut buf).unwrap_or(0);
                return has(&buf[..n]);
            }
            false
        }).ok()
    })
}

/// Ask the converter (`aceconv <cmd> <path>`): exit 1 = locked, 0 = it
/// opens; None when it could not be asked (missing, blocked, crashed).
fn converter_locked(cmd: &str, p: &Path) -> Option<bool> {
    let args = [cmd.to_string(), p.to_string_lossy().into_owned()];
    match output(&mut command(&converter()?, &args)).ok()?.status.code() {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    }
}

/// A car is locked when some kn5 carries the marker AND the converter cannot
/// open the car (its real model, found the way the converter finds it): an
/// unused leftover like template.kn5 doesn't lock it.
pub(crate) fn car_protected(dir: &Path) -> bool {
    car_locks(dir).1
}

/// (encrypted by its author, and locked for the converter too)
fn car_locks(dir: &Path) -> (bool, bool) {
    let kn5s = car_kn5_stamps(dir);
    if !kn5s.iter().any(|(k, st)| kn5_marked_at(k, *st)) {
        return (false, false);
    }
    // the car's stamp: every kn5 and data.acd, so any change re-checks it
    let mut stamp = (0u64, 0u64);
    for (l, t) in kn5s.iter().map(|k| k.1).chain(stamp_of(&dir.join("data.acd"))) {
        stamp = (stamp.0.wrapping_add(l), stamp.1.max(t));
    }
    (true, lock_cached(format!("c|{}", dir.display()), stamp, || converter_locked("car-lock", dir)))
}

/// One kn5 (track models): marked by CSP and not decryptable by the converter.
pub(crate) fn kn5_protected(p: &Path) -> bool {
    stamp_of(p).is_some_and(|stamp| kn5_protected_at(p, stamp))
}

pub(crate) fn kn5_protected_at(p: &Path, stamp: (u64, u64)) -> bool {
    kn5_marked_at(p, stamp) && lock_cached(format!("f|{}", p.display()), stamp, || converter_locked("kn5-lock", p))
}

/// Locked by its author (any kn5 carries CSP's marker), whether or not the
/// converter can decrypt it: not ours to hand out.
pub(crate) fn car_encrypted(dir: &Path) -> bool {
    car_kn5_stamps(dir).iter().any(|(k, st)| kn5_marked_at(k, *st))
}

pub(crate) fn car_kn5s(dir: &Path) -> Vec<PathBuf> {
    car_kn5_stamps(dir).into_iter().map(|k| k.0).collect()
}

/// A car's kn5 files with their stamp_of(). ⚠ Out of the directory listing:
/// asking each file opens it, and 400 cars with hundreds of files each made
/// that 230,000 opens for one list.
pub(crate) fn car_kn5_stamps(dir: &Path) -> Vec<(PathBuf, (u64, u64))> {
    std::fs::read_dir(dir).map(|r| r.flatten().filter_map(|e| {
        let p = e.path();
        if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("kn5")) {
            return None;
        }
        let t = e.file_type().ok()?;
        if !t.is_file() {
            return if t.is_symlink() && p.is_file() { stamp_of(&p).map(|s| (p, s)) } else { None };
        }
        let md = e.metadata().ok()?;
        Some((p, (md.len(), md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0))))
    }).collect()).unwrap_or_default()
}

/// Per-folder list entries, rebuilt only when the folder's time changes: the
/// lists are asked for on every visit and after every conversion, and
/// reading hundreds of ui JSONs and kn5 headers each time made the page slow.
pub(crate) type ListCache = LazyLock<Mutex<std::collections::HashMap<PathBuf, (u64, Option<Map<String, Value>>)>>>;
pub(crate) static CAR_CACHE: ListCache = LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

fn cached_entry(dir: &Path, cache: &ListCache, build: impl FnOnce(&Path) -> Option<Map<String, Value>>) -> Option<Map<String, Value>> {
    let md = std::fs::metadata(dir).ok().filter(|m| m.is_dir())?;
    let stamp = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
    if let Some((t, v)) = cache.lock().unwrap().get(dir) {
        if *t == stamp {
            return v.clone();
        }
    }
    let v = build(dir);
    cache.lock().unwrap().insert(dir.to_path_buf(), (stamp, v.clone()));
    v
}

/// The entries of all these folders, several looked at a time: the first look
/// at hundreds of cars starts the converter for every encrypted one, and took
/// half a minute one after another. One list at a time - two pages asking at
/// once waited for the same work done twice.
pub(crate) fn entries_of(dirs: Vec<PathBuf>, cache: &'static ListCache, build: fn(&Path) -> Option<Map<String, Value>>) -> Vec<(PathBuf, Map<String, Value>)> {
    static ONE: Mutex<()> = Mutex::new(());
    let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let got: Vec<std::sync::OnceLock<Map<String, Value>>> = dirs.iter().map(|_| Default::default()).collect();
    std::thread::scope(|s| {
        for _ in 0..dirs.len().min(6) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(d) = dirs.get(i) else { break };
                if let Some(e) = cached_entry(d, cache, build) {
                    let _ = got[i].set(e);
                }
            });
        }
    });
    dirs.into_iter().zip(got).filter_map(|(d, e)| Some((d, e.into_inner()?))).collect()
}

/// A small cached JPEG of a preview picture (the grid shows hundreds; the
/// originals are 100-300 KB each and decoding them all made the page lag).
pub fn thumb(src: &Path) -> Option<PathBuf> {
    let md = std::fs::metadata(src).ok()?;
    let stamp = md.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis();
    let mut h: u64 = 0xcbf29ce484222325;
    for b in src.to_string_lossy().bytes().chain(format!("|{}|{stamp}", md.len()).bytes()) {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    let dir = crate::paths::data().join("convert_thumbs");
    let out = dir.join(format!("{h:016x}.jpg"));
    if out.is_file() {
        return Some(out);
    }
    let img = image::open(src).ok()?;
    let t = img.thumbnail(384, 216).to_rgb8();
    let _ = std::fs::create_dir_all(&dir);
    let tmp = out.with_extension("tmp");
    let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp).ok()?);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 82).encode_image(&t).ok()?;
    drop(f);
    std::fs::rename(&tmp, &out).ok()?;
    Some(out)
}

/// A history entry's id, when it is one of the current scheme.
pub(crate) fn history_id(h: &Map<String, Value>, key: &str, kind: &str) -> Option<String> {
    let e = h.get(key)?;
    if e.get("scheme").and_then(|v| v.as_u64()) != Some(2) {
        return None;
    }
    e.get("id").and_then(|v| v.as_str()).filter(|id| valid_id(kind, id)).map(String::from)
}


/// Is `p` an AC1 car (`cars`) or track (`tracks`) folder itself?
pub(crate) fn is_source_item(kind: &str, p: &Path) -> bool {
    if kind == "cars" {
        (p.join("data.acd").is_file() || p.join("data").is_dir()) && !car_kn5s(p).is_empty()
    } else {
        p.join("data").join("surfaces.ini").is_file() || crate::converttrack::has_layouts(p)
    }
}

/// Where dropped AC1 mod archives are unpacked (one folder per archive).
pub(crate) fn imports_dir() -> PathBuf {
    crate::paths::data().join("convert_sources")
}

/// Extra folders to convert from, besides the AC1 install: `extra_dirs`
/// (Setup / "Add folder", several separated by `;`), then every archive
/// dropped on the Convert page.
pub(crate) fn extra_dirs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = s(&settings(), "extra_dirs").split(';').map(|x| x.trim().trim_matches('"'))
        .filter(|x| !x.is_empty()).map(PathBuf::from).filter(|p| p.is_dir()).collect();
    v.extend(subdirs(&imports_dir()));
    v
}

fn subdirs(d: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(d).map(|r| r.flatten().filter(is_dir_entry).map(|e| e.path()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Is this directory entry a folder? From the listing itself: only a link
/// has to be opened to see what it leads to.
pub(crate) fn is_dir_entry(e: &std::fs::DirEntry) -> bool {
    match e.file_type() {
        Ok(t) if t.is_symlink() => e.path().is_dir(),
        Ok(t) => t.is_dir(),
        Err(_) => e.path().is_dir(),
    }
}

/// The cars / tracks inside one extra folder, which may be a mod itself, a
/// folder of mods, or a pack with content\<kind> inside - also one level
/// down (a folder of unzipped packs, or a zip with one top folder).
pub(crate) fn scan_extra(kind: &str, d: &Path) -> Vec<PathBuf> {
    if is_source_item(kind, d) {
        return vec![d.to_path_buf()];
    }
    let mut roots = vec![d.join("content").join(kind), d.to_path_buf()];
    for c in subdirs(d) {
        roots.push(c.join("content").join(kind));
        roots.push(c);
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for r in roots {
        for p in subdirs(&r) {
            if is_source_item(kind, &p) && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// Every folder that may be an AC1 car / track to offer: the AC1 install's
/// content\<kind> (not filtered here: the lists check each one), then the
/// mods found in each extra folder. ⚠ A folder name seen once is skipped
/// after: the AC1 install wins, and the pick list is keyed by folder name.
pub(crate) fn source_items(kind: &str) -> Vec<PathBuf> {
    let mut items = subdirs(&Path::new(&s(&settings(), "ac1_root")).join("content").join(kind));
    let mut seen: std::collections::HashSet<String> = items.iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase())).collect();
    for d in extra_dirs() {
        for p in scan_extra(kind, &d) {
            let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            if seen.insert(n) {
                items.push(p);
            }
        }
    }
    items
}

/// source_items(), by folder name: for whoever goes through a whole list
/// (source_item() reads the settings again for each).
pub(crate) fn source_dirs(kind: &str) -> std::collections::HashMap<String, PathBuf> {
    source_items(kind).into_iter().filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), p))).collect()
}

/// POST /api/convert/import {id}: unpack AC1 mod archives dropped on the
/// Convert page into <data>\convert_sources\<name>\ and say what is inside.
pub fn import_dropped(did: &str) -> Value {
    let Some(stage) = crate::install::drop_staging(did, false).filter(|d| d.is_dir()) else {
        return json!({"ok": false, "error": "nothing was dropped"});
    };
    let files: Vec<PathBuf> = std::fs::read_dir(&stage).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect())
        .unwrap_or_default();
    let mut cars: Vec<String> = Vec::new();
    let mut tracks: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    for f in &files {
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let low = name.to_lowercase();
        if !(crate::archive::is_zip_or_7z(&low) || low.ends_with(".tar") || low.ends_with(".tar.gz") || low.ends_with(".tgz")) {
            errors.push(if low.ends_with(".rar") {
                format!("{name}: a .rar can't be opened here - unpack it, then use Add folder")
            } else {
                format!("{name}: not a .zip or .7z")
            });
            continue;
        }
        // ⚠ the whole name less its extension: cut at the first dot, "v1.2
        // BMW.zip" and "v1.2 Audi.zip" both became "v1" and replaced each other
        let cut = [".tar.gz", ".tgz", ".tar", ".zip", ".7z"].iter().find(|x| low.ends_with(*x)).map_or(0, |x| x.len());
        let stem: String = name.get(..name.len() - cut).unwrap_or(&name).chars()
            .map(|c| if c.is_ascii_alphanumeric() || "-_ ()".contains(c) { c } else { '_' }).collect();
        let stem = if stem.trim().is_empty() { "mod".to_string() } else { stem.trim().to_string() };
        // unpacked beside, then swapped in: a bad archive must not take the
        // earlier import of that name with it
        let dest = imports_dir().join(&stem);
        // (under drop\, which is swept of what a crash leaves)
        let part = imports_dir().with_file_name("drop").join(format!("unpack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&part);
        let r = crate::archive::entries(f).and_then(|es| match crate::install::room_for(&dest, es.iter().map(|e| e.size).sum()) {
            Some(e) => Err(e),
            None => unpack(f, &part),
        }).and_then(|_| {
            if scan_extra("cars", &part).is_empty() && scan_extra("tracks", &part).is_empty() {
                return Err("no Assetto Corsa car or track inside (a car has data.acd and a .kn5)".into());
            }
            std::fs::create_dir_all(imports_dir()).map_err(|e| e.to_string())?;
            crate::install::swap_in(&part, &dest)
        });
        if let Err(e) = r {
            let _ = std::fs::remove_dir_all(&part);
            errors.push(format!("{name}: {e}"));
            continue;
        }
        let (c, t) = (scan_extra("cars", &dest), scan_extra("tracks", &dest));
        // a folder name seen earlier wins the pick list (source_items)
        for (kind, p) in c.iter().map(|p| ("cars", p)).chain(t.iter().map(|p| ("tracks", p))) {
            let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if let Some(other) = source_item(kind, &n).filter(|o| o != p) {
                errors.push(format!("{n} is also at {} - that copy is the one converted, not the dropped one", other.display()));
            }
        }
        let names = |v: Vec<PathBuf>| v.into_iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect::<Vec<_>>();
        cars.extend(names(c));
        tracks.extend(names(t));
    }
    crate::install::drop_cleanup(did);
    // the lists cache per folder: new folders show up on the next listing
    logs::info(format!("convert: imported {} car(s), {} track(s) from {} archive(s)", cars.len(), tracks.len(), files.len()));
    json!({"ok": !(cars.is_empty() && tracks.is_empty()), "cars": cars, "tracks": tracks,
           "error": if errors.is_empty() { Value::Null } else { json!(errors.join("\n")) }})
}

/// Unpack an archive into `dest`. ⚠ Member names come from a downloaded
/// file: every part must be a plain name, so nothing lands outside `dest`.
fn unpack(archive: &Path, dest: &Path) -> Result<(), String> {
    let mut total: u64 = 0;
    crate::archive::each_file(archive, |name, size, r| {
        let parts: Vec<&str> = name.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect();
        if parts.is_empty() || parts.iter().any(|p| *p == ".." || p.contains(':') || p.contains('\0')) {
            return Err(format!("unsafe path in the archive: {name}"));
        }
        total += size;
        if total > crate::install::DROP_LIMIT {
            return Err("unpacks to more than 8 GB".into());
        }
        let out = parts.iter().fold(dest.to_path_buf(), |p, x| p.join(x));
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let mut f = std::fs::File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        std::io::copy(r, &mut f).map_err(|e| e.to_string())?;
        Ok(true)
    })
}

/// The folder behind a pick-list entry, wherever it came from.
pub(crate) fn source_item(kind: &str, folder: &str) -> Option<PathBuf> {
    if !valid_folder(folder) {
        return None;
    }
    let inst = Path::new(&s(&settings(), "ac1_root")).join("content").join(kind).join(folder);
    if inst.is_dir() {
        return Some(inst);
    }
    source_items(kind).into_iter().find(|p| p.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case(folder)).unwrap_or(false)
        && is_source_item(kind, p))
}

/// POST /api/pick_folder: the Windows folder picker, on THIS machine.
pub fn pick_folder(start: &str) -> Value {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let script = "[Console]::OutputEncoding = [Text.Encoding]::UTF8; \
            Add-Type -AssemblyName System.Windows.Forms; \
            $d = New-Object System.Windows.Forms.FolderBrowserDialog; \
            $d.Description = 'Pick a folder with Assetto Corsa mods (or one car / track)'; \
            $d.ShowNewFolderButton = $false; \
            if ($env:ACECM_START -and (Test-Path -LiteralPath $env:ACECM_START)) { $d.SelectedPath = $env:ACECM_START }; \
            $f = New-Object System.Windows.Forms.Form -Property @{TopMost = $true}; \
            if ($d.ShowDialog($f) -eq 'OK') { [Console]::Out.Write($d.SelectedPath) }";
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", script])
            .env("ACECM_START", start)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output();
        match out {
            Ok(o) => {
                let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
                json!({"ok": true, "path": if p.is_empty() { Value::Null } else { json!(p) }})
            }
            Err(e) => json!({"ok": false, "error": format!("could not open the folder picker: {e}")}),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = start;
        json!({"ok": false, "error": "type the folder path instead"})
    }
}

/// What the list says of one car folder (None: not a car).
fn car_entry(p: &Path) -> Option<Map<String, Value>> {
    let has_data = p.join("data.acd").is_file() || p.join("data").is_dir();
    if !has_data || car_kn5s(p).is_empty() {
        return None;
    }
    let mut c = ui_car(p);
    let (encrypted, protected) = car_locks(p);
    c.insert("protected".into(), json!(protected));
    c.insert("encrypted".into(), json!(encrypted));
    Some(c)
}

/// GET /api/convert/cars: AC1 cars that can be converted.
pub fn cars() -> Value {
    let st = settings();
    let root = Path::new(&s(&st, "ac1_root")).join("content").join("cars");
    let cands = source_items("cars");
    if !root.is_dir() && cands.is_empty() {
        return json!({"ok": false, "error": format!("No Assetto Corsa cars folder at {}", root.display()), "cars": []});
    }
    let hist = history();
    let mut out = Vec::new();
    for (p, base) in entries_of(cands, &CAR_CACHE, car_entry) {
        let folder = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut c = base;
        c.insert("folder".into(), json!(folder));
        // (not from_extra: it asks for the settings, once per car)
        if !p.starts_with(&root) {
            c.insert("from".into(), json!(p.parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default()));
        }
        c.insert("last".into(), last_of(&hist, &folder, "cars"));
        out.push(c);
    }
    locks_flush();
    let folders: Vec<String> = out.iter().filter_map(|c| c.get("folder").and_then(|v| v.as_str()).map(String::from)).collect();
    let ids = default_ids("cars", &folders);
    let mut list: Vec<Value> = out.into_iter().map(|mut c| {
        let f = c["folder"].as_str().unwrap_or("").to_string();
        let id = history_id(&hist, &f, "cars").or_else(|| ids.get(&f).cloned()).unwrap_or_default();
        c.insert("id".into(), json!(id));
        Value::Object(c)
    }).collect();
    let key = |v: &Value| format!("{} {}", v["brand"].as_str().unwrap_or(""), v["name"].as_str().or(v["folder"].as_str()).unwrap_or("")).to_lowercase();
    list.sort_by_key(key);
    let lost = older_lost(&hist, "cars", &folders.into_iter().collect());
    json!({"ok": true, "root": root.to_string_lossy(), "cars": list, "lost": lost})
}

/// GET /api/convert/status
pub fn status() -> Value {
    let queue = crate::convertqueue::list();
    let j = JOB.lock().unwrap();
    let secs = match (j.state, j.started) { ("running", Some(t)) => t.elapsed().as_secs_f64(), _ => j.secs };
    json!({"ok": true, "state": j.state, "car": j.car, "id": j.id, "secs": (secs * 10.0).round() / 10.0, "lines": j.lines, "result": j.result, "queue": queue})
}

pub(crate) fn valid_folder(f: &str) -> bool {
    !f.is_empty() && !f.contains(['/', '\\', ':', '\0']) && f != "." && f != ".."
}

/// Put a package's files into a mods folder: every one copied beside first,
/// then renamed over the old ones (a half-written kspkg there would crash
/// the game). On an error the installed copy is left as it was and no
/// partial copy stays behind.
fn place(files: &[&Path], dir: &Path) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let total = files.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum();
    if let Some(e) = crate::install::room_for(dir, total) {
        return Err(e);
    }
    let mut todo: Vec<(PathBuf, PathBuf)> = Vec::new();
    let r = (|| {
        for f in files {
            let name = f.file_name().ok_or("bad file name")?.to_string_lossy().into_owned();
            let tmp = dir.join(format!("{name}.acecm.tmp"));
            todo.push((tmp.clone(), dir.join(name)));
            std::fs::copy(f, &tmp).map_err(|e| format!("copy to {}: {e}", dir.display()))?;
        }
        for (tmp, dst) in &todo {
            std::fs::rename(tmp, dst).map_err(|e| format!("could not replace {} ({e}) - close the game / stop the server, then convert again", dst.display()))?;
        }
        Ok(())
    })();
    for (tmp, _) in &todo {
        let _ = std::fs::remove_file(tmp);
    }
    r.map(|_| todo.into_iter().map(|t| t.1).collect())
}

/// Take an earlier conversion `<id>.kspkg` + `<id>.json` out of a mods
/// folder into the work folder's _replaced\<time>\ (kept, not deleted).
fn retire_car(dir: &Path, id: &str, stamp: u64) -> Result<Vec<String>, String> {
    let mut moved = Vec::new();
    let keep = out_dir().join("_replaced").join(stamp.to_string());
    for ext in ["kspkg", "json"] {
        let p = dir.join(format!("{id}.{ext}"));
        if !p.is_file() {
            continue;
        }
        std::fs::create_dir_all(&keep).map_err(|e| format!("{}: {e}", keep.display()))?;
        let to = keep.join(format!("{id}.{ext}"));
        if std::fs::rename(&p, &to).is_err() {
            // another drive, or in use: then no copy is kept either
            if let Err(e) = std::fs::copy(&p, &to).and_then(|_| std::fs::remove_file(&p)) {
                let _ = std::fs::remove_file(&to);
                return Err(format!("the earlier {} could not be taken out ({e}) - close the game / stop the server, then remove it", p.display()));
            }
        }
        moved.push(p.to_string_lossy().into_owned());
    }
    Ok(moved)
}

/// POST /api/convert/start {car, id, install_client, install_server, replace: [old ids]}
pub fn start(body: &Value) -> Value {
    let car = body.get("car").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let client = body.get("install_client").and_then(|v| v.as_bool()).unwrap_or(true);
    let server = body.get("install_server").and_then(|v| v.as_bool()).unwrap_or(false);
    // the Convert page's tick box, else the saved choice
    let upscale = body.get("upscale").and_then(|v| v.as_bool()).unwrap_or_else(|| settings().get("upscale").and_then(|v| v.as_bool()).unwrap_or(true));
    let replace: Vec<String> = body.get("replace").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string())
        // ⚠ file names ignore case: the same id in capitals is this car
        .filter(|x| !x.eq_ignore_ascii_case(&id) && !x.is_empty() && x.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')).collect()).unwrap_or_default();
    if !valid_folder(&car) {
        return json!({"ok": false, "error": "pick a car"});
    }
    if !valid_id("cars", &id) {
        return json!({"ok": false, "error": "a car id is ks_ followed by lower-case letters, digits and _, 13 to 37 characters in all"});
    }
    if is_stock("cars", &id) {
        return json!({"ok": false, "error": format!("{id} is one of the game's own cars - pick another id")});
    }
    if let Some(r) = taken("cars", &car, &id, body) {
        return r;
    }
    let st = settings();
    let ac1 = source_item("cars", &car).unwrap_or_else(|| Path::new(&s(&st, "ac1_root")).join("content").join("cars").join(&car));
    let Some(conv) = converter() else {
        return json!({"ok": false, "error": "the converter is missing from this build"});
    };
    let out = PathBuf::from(s(&st, "out_dir"));
    if !ac1.is_dir() {
        return json!({"ok": false, "error": format!("AC1 car not found: {}", ac1.display())});
    }
    if !game_content().is_file() {
        return json!({"ok": false, "error": "Assetto Corsa EVO's content.kspkg was not found - set the game folder in Settings"});
    }
    if car_protected(&ac1) {
        return json!({"ok": false, "error": "This car is protected by its author (CSP encryption), so it can't be converted. An unprotected copy from the author will work."});
    }
    if let Err(e) = prepare_work(&out, 1 << 30) {
        return json!({"ok": false, "error": e});
    }
    {
        let mut j = JOB.lock().unwrap();
        if j.state == "running" {
            return json!({"ok": false, "busy": true, "error": format!("already converting {}", j.car)});
        }
        if crate::convertclean::CLEANING.load(std::sync::atomic::Ordering::SeqCst) {
            return json!({"ok": false, "busy": true, "error": "old files are being deleted - try again in a moment"});
        }
        *j = Job::running(car.clone(), id.clone());
    }
    let args = vec!["car".to_string(), ac1.to_string_lossy().into_owned(), out.to_string_lossy().into_owned(),
        "--id".into(), id.clone(), "--content".into(), game_content().to_string_lossy().into_owned(),
        "--upscale".into(), if upscale { "on" } else { "off" }.into()];
    logs::info(format!("convert: {car} -> {id}"));
    std::thread::spawn(move || {
        let _end = JobEnd;
        let Some((code, secs, cancelled)) = run_converter(&conv, &args, &out) else { return };
        let pkg = out.join(format!("{id}.kspkg"));
        let manifest = out.join(format!("{id}.json"));
        let mut res = Map::new();
        let mut cancelled = cancelled;
        let mut ok = code == 0 && pkg.is_file() && !cancelled;
        // never install what the validator rejects
        if ok {
            let c = check(&conv, &["check-car".into(), pkg.to_string_lossy().into_owned(), game_content().to_string_lossy().into_owned()]);
            if c["ok"] != true {
                ok = false;
                res.insert("error".into(), json!("the converted car failed the pre-install check - not installed (see Details)"));
            }
            res.insert("check".into(), c);
            // Stop during the check
            if !begin_install() {
                (ok, cancelled) = (false, true);
                res.insert("error".into(), json!("cancelled"));
            }
        }
        res.insert("code".into(), json!(code));
        res.insert("secs".into(), json!((secs * 10.0).round() / 10.0));
        let mut there = false;
        if ok {
            res.insert("kspkg".into(), json!(pkg.to_string_lossy()));
            res.insert("size".into(), json!(std::fs::metadata(&pkg).map(|m| m.len()).unwrap_or(0)));
            let mut placed = Vec::new();
            let mut warn = Vec::new();
            let mut left = 0;
            let mut retired = Vec::new();
            let stamp = now();
            let targets: Vec<(&str, String)> = [(client, "game", mods::client_mods_dir()), (server, "server", mods::mods_dir())]
                .into_iter().filter(|t| t.0).map(|t| (t.1, t.2)).collect();
            for (what, dir) in &targets {
                let dir = PathBuf::from(dir);
                let files: Vec<&Path> = [&pkg, &manifest].into_iter().filter(|f| f.is_file()).map(|p| p.as_path()).collect();
                match place(&files, &dir) {
                    Ok(ps) => placed.extend(ps.iter().map(|p| json!({"to": what, "path": p.to_string_lossy()}))),
                    Err(e) => {
                        // the earlier conversion stays while the new one is not there
                        warn.push(format!("{what}: {e}"));
                        left += 1;
                        continue;
                    }
                }
                // the earlier conversions this one replaces
                for old in &replace {
                    match retire_car(&dir, old, stamp) {
                        Ok(m) => retired.extend(m),
                        Err(e) => warn.push(format!("{what}: {e}")),
                    }
                }
            }
            let gone: Vec<String> = if retired.is_empty() { vec![] } else { replace.iter().filter(|o| in_game("cars", o).is_empty()).cloned().collect() };
            crate::install::mods_changed(&gone, &[]);
            there = left == 0 && !placed.is_empty();
            if placed.iter().any(|p| p["to"] == "game") {
                crate::liveadd::offer(vec![id.clone()]);
                // stale saved cameras / mirrors would override the new car's
                let mut ids = vec![id.clone()];
                ids.extend(replace.iter().cloned());
                let r = reset_car_settings(&ids);
                if let Some(w) = r.get("skipped").and_then(|v| v.as_str()) {
                    if r["ok"] != true {
                        warn.push(w.to_string());
                    }
                }
                if let Some(e) = r.get("error").and_then(|v| v.as_str()).filter(|e| !e.is_empty()) {
                    warn.push(format!("saved cameras: {e}"));
                }
                res.insert("settings_reset".into(), r);
            }
            res.insert("installed".into(), json!(placed));
            res.insert("replaced".into(), json!(retired));
            if !warn.is_empty() {
                res.insert("warnings".into(), json!(warn));
            }
        } else {
            res.entry("error").or_insert_with(|| json!(if cancelled { "cancelled".to_string() } else { why_failed(code, &JOB.lock().unwrap().lines) }));
        }
        res.insert("ok".into(), json!(ok));
        let result = Value::Object(res);
        logs::info(format!("convert: {} -> {id}: ok={ok} {:.0} s", args[1], secs));
        // ⚠ the history before the state: the page re-reads the list the
        // moment it sees the job end
        if !cancelled {
            record("cars", car, json!({"id": id, "scheme": 2, "at": now(), "ok": ok, "secs": (secs * 10.0).round() / 10.0, "upscale": upscale,
                "check": result.get("check").map(|c| json!({"errors": c["errors"], "warnings": c["warnings"]}))}), there);
        }
        let mut j = JOB.lock().unwrap();
        j.state = if ok { "done" } else if cancelled { "cancelled" } else { "error" };
        j.secs = secs;
        j.result = result;
    });
    json!({"ok": true, "started": true})
}

/// POST /api/convert/cancel
pub fn cancel() -> Value {
    {
        let mut j = JOB.lock().unwrap();
        if j.state != "running" {
            return json!({"ok": false, "error": "nothing is running"});
        }
        if j.installing {
            return json!({"ok": false, "error": "it is being put in the game already - remove it afterwards instead"});
        }
        j.cancel = true;
    }
    kill_child();
    json!({"ok": true})
}

/// POST /api/convert/uninstall {id}: take a converted car out of the game's
/// and the server's mods folders (the converter output is kept).
pub fn uninstall(body: &Value) -> Value {
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if id.is_empty() || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return json!({"ok": false, "error": "bad id"});
    }
    let mut removed = Vec::new();
    let mut errors = Vec::new();
    for dir in [mods::client_mods_dir(), mods::mods_dir()] {
        for ext in ["kspkg", "json"] {
            let p = Path::new(&dir).join(format!("{id}.{ext}"));
            if p.is_file() {
                match std::fs::remove_file(&p) {
                    Ok(_) => removed.push(p.to_string_lossy().into_owned()),
                    Err(e) => errors.push(format!("{} could not be deleted ({e}) - close the game / stop the server, then try again", p.display())),
                }
            }
        }
    }
    crate::install::mods_changed(&if in_game("cars", &id).is_empty() { vec![id] } else { vec![] }, &[]);
    json!({"ok": errors.is_empty(), "removed": removed, "error": errors.join("; ")})
}
