//! Hosting an evoview server (evonet) from the evoview tab: `evoview --host`
//! as a background process, one at a time, its log in evonet_host.log.
//! Unlike the game's dedicated server it takes AC1 tracks and cars
//! (ac1:<folder>) as well as EVO ones; players join from the evoview tab's
//! Online section (EVOVIEW_MP=evonet://host:port).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::{paths, viewer};

struct Host {
    child: std::process::Child,
    started: std::time::Instant,
    port: u16,
    track: String,
    name: String,
}
static HOST: Mutex<Option<Host>> = Mutex::new(None);

pub const DEFAULT_PORT: u16 = 9750;

fn log_path() -> PathBuf {
    crate::logs::log_dir().join("evonet_host.log")
}

fn read_log() -> String {
    std::fs::read(log_path()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

/// This PC's address on the local network (the interface a route out would
/// use; a UDP connect sends nothing).
fn lan_ip() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then(|| ip.to_string())
}

/// Whether TCP and UDP `port` are free (a busy port made the game's server
/// retry in a storm; this one would just exit, but say so up front).
fn port_free(port: u16) -> Result<(), String> {
    std::net::TcpListener::bind(("0.0.0.0", port)).map_err(|e| format!("TCP port {port} is in use ({e})"))?;
    std::net::UdpSocket::bind(("0.0.0.0", port)).map_err(|e| format!("UDP port {port} is in use ({e})"))?;
    Ok(())
}

fn evonet_exe() -> Result<String, String> {
    let exe = viewer::viewer_exe().ok_or("evoview.exe not found. Put it in the tools folder next to ACECM, or set viewer_exe in Settings.")?;
    if !crate::evodrive::exe_has(Path::new(&exe), "--evonet-bot") {
        return Err("this evoview has no server (evonet) yet - update tools\\evoview.exe".into());
    }
    Ok(exe)
}

/// POST /api/evoview/host {track, layout, name, password, max, port, rate}:
/// start the server on that track.
pub fn start(body: &Value) -> Value {
    let s = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let n = |k: &str, d: u64| body.get(k).and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|x| x.trim().parse().ok()))).unwrap_or(d);
    let (mut track, layout) = (s("track"), s("layout"));
    let ok_id = |x: &str| !x.is_empty() && x.len() < 120 && x.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c));
    if track.starts_with("ac1:") {
        if !track.contains('/') {
            let lay = if layout.is_empty() {
                crate::convert::source_item("tracks", &track[4..]).map(|d| crate::converttrack::layouts(&d))
                    .and_then(|v| v.into_iter().next()).unwrap_or_default()
            } else {
                layout.clone()
            };
            if !lay.is_empty() {
                track = format!("{track}/{lay}");
            }
        }
        if !crate::evodrive::ac1_name_ok(&track) {
            return json!({"ok": false, "error": "that AC1 track name has characters evoview cannot take"});
        }
    } else if !ok_id(&track) {
        return json!({"ok": false, "error": "pick a track first"});
    }
    let port = n("port", DEFAULT_PORT as u64);
    if !(1024..=65535).contains(&port) {
        return json!({"ok": false, "error": "the port must be between 1024 and 65535"});
    }
    let port = port as u16;
    let name: String = s("name").chars().filter(|c| !c.is_control()).take(48).collect();
    let name = if name.is_empty() { "evoview server".to_string() } else { name };
    let password: String = s("password").chars().filter(|c| !c.is_control()).take(48).collect();
    let max = n("max", 16).clamp(1, 64);
    let rate = n("rate", 30).clamp(10, 60);
    let exe = match evonet_exe() {
        Ok(e) => e,
        Err(e) => return json!({"ok": false, "error": e}),
    };
    {
        let mut g = HOST.lock().unwrap();
        if let Some(h) = g.as_mut() {
            if matches!(h.child.try_wait(), Ok(None)) {
                return json!({"ok": false, "error": format!("a server is already running on port {} - stop it first", h.port)});
            }
            *g = None;
        }
    }
    if let Err(e) = port_free(port) {
        return json!({"ok": false, "error": format!("{e}. Pick another port, or stop what is using it.")});
    }
    let mut args = vec!["--host".to_string(), "--port".into(), port.to_string(), "--track".into(), track.clone(),
                        "--server-name".into(), name.clone(), "--max".into(), max.to_string(), "--rate".into(), rate.to_string()];
    if !track.starts_with("ac1:") && ok_id(&layout) {
        args.extend(["--layout".to_string(), layout]);
    }
    if !password.is_empty() {
        args.extend(["--password".to_string(), password]);
    }
    let f = match std::fs::File::create(log_path()) {
        Ok(f) => f,
        Err(e) => return json!({"ok": false, "error": format!("cannot write the server log: {e}")}),
    };
    let mut c = std::process::Command::new(&exe);
    c.args(&args).current_dir(paths::data()).stdin(std::process::Stdio::null());
    match f.try_clone() {
        Ok(f2) => { c.stdout(f2).stderr(f); }
        Err(e) => return json!({"ok": false, "error": e.to_string()}),
    }
    for (k, _) in std::env::vars() {
        if k.to_uppercase().starts_with("EVOVIEW_") {
            c.env_remove(k);
        }
    }
    crate::procs::hide(&mut c);
    let child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => return json!({"ok": false, "error": format!("could not start the server: {e}")}),
    };
    crate::logs::info(format!("evonet host: pid {} port {port} track {track}", child.id()));
    *HOST.lock().unwrap() = Some(Host { child, started: std::time::Instant::now(), port, track, name });
    // its first line, or why it stopped at once
    std::thread::sleep(std::time::Duration::from_millis(400));
    state()
}

/// POST /api/evoview/host_stop
pub fn stop() -> Value {
    let mut g = HOST.lock().unwrap();
    if let Some(h) = g.as_mut() {
        let _ = h.child.kill();
        let _ = h.child.wait();
    }
    *g = None;
    json!({"ok": true, "running": false})
}

/// GET /api/evoview/host_state: running, players, the address to share.
pub fn state() -> Value {
    let mut g = HOST.lock().unwrap();
    let log = read_log();
    let tail: Vec<&str> = log.lines().collect();
    let tail = tail[tail.len().saturating_sub(12)..].join("\n");
    let Some(h) = g.as_mut() else {
        return json!({"ok": true, "running": false, "log": tail, "default_port": DEFAULT_PORT});
    };
    if !matches!(h.child.try_wait(), Ok(None)) {
        let why = log.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").to_string();
        *g = None;
        return json!({"ok": true, "running": false, "stopped": why, "log": tail, "default_port": DEFAULT_PORT});
    }
    // "...; N player(s)" on every join and leave
    let players = log.lines().rev().find_map(|l| {
        let (_, rest) = l.rsplit_once("; ")?;
        rest.strip_suffix(" player(s)")?.trim().parse::<u32>().ok()
    }).unwrap_or(0);
    let lan = lan_ip();
    json!({"ok": true, "running": true, "port": h.port, "track": h.track, "name": h.name,
           "seconds": h.started.elapsed().as_secs(), "players": players,
           "lan": lan.as_ref().map(|ip| format!("{ip}:{}", h.port)), "local": format!("127.0.0.1:{}", h.port),
           "log": tail})
}

#[cfg(test)]
mod tests {
    #[test]
    fn players_parse() {
        let l = "evonet: #2 \"B\" joined in x (pit 1); 2 player(s)";
        let n = l.rsplit_once("; ").and_then(|(_, r)| r.strip_suffix(" player(s)")).and_then(|x| x.parse::<u32>().ok());
        assert_eq!(n, Some(2));
    }
}
