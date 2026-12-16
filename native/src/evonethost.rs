//! Hosting an evoview server (evonet) from the evoview tab: `evoview --host`
//! as a background process, one at a time, its log in evonet_host.log.
//! Unlike the game's dedicated server it takes AC1 tracks and cars
//! (ac1:<folder>) as well as EVO ones; players join from the evoview tab's
//! Online page (EVOVIEW_MP=evonet://host:port).
//!
//! Besides running it: `query` asks any evonet server for its info (name,
//! track, allowed cars, players, best laps) and times the answer,
//! `discover` finds the ones on this network (a UDP broadcast the servers
//! answer), `admin` kicks / speaks on our own server with the key it was
//! started with (EVOVIEW_EVONET_ADMIN, loopback only).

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
    admin_key: String,
    /// the share entry ("evonet-<port>") when it offers mod content
    share: Option<String>,
    /// what UPnP was asked to open (closed again on stop)
    upnp: Vec<(u16, &'static str)>,
}

/// The UPnP outcome for the running server (filled in the background).
static UPNP: Mutex<Option<(u16, Value)>> = Mutex::new(None);

/// The share id of the server on `port`.
pub fn share_id(port: u16) -> String {
    format!("evonet-{port}")
}

/// The mod content a server runs, for joiners who lack it: an AC1 mod track
/// or EVO mod track, AC1 mod cars and EVO mod cars among the allowed ones.
/// Stock content never (everyone has it; it is not ours to hand out). With
/// any car allowed only the track: the host cannot know what others bring.
fn needs(track: &str, cars: &[String]) -> Value {
    let (mut mods, mut tracks, mut ac1c, mut ac1t) = (Vec::<String>::new(), Vec::<String>::new(), Vec::<String>::new(), Vec::<String>::new());
    if let Some(t) = track.strip_prefix("ac1:") {
        let folder = t.split('/').next().unwrap_or("");
        if crate::ac1share::shareable_track(folder) {
            ac1t.push(folder.to_string());
        }
    } else if crate::autoshare::imported_tracks().contains(track) {
        tracks.push(track.to_string());
    }
    let by_car = crate::autoshare::mod_by_car();
    for c in cars {
        if let Some(f) = c.strip_prefix("ac1:") {
            if crate::ac1share::shareable_car(f) && !ac1c.iter().any(|x| x == f) {
                ac1c.push(f.to_string());
            }
        } else if let Some(m) = by_car.get(c) {
            if !mods.contains(m) {
                mods.push(m.clone());
            }
        }
    }
    json!({"required_mods": mods, "required_tracks": tracks, "required_ac1_cars": ac1c, "required_ac1_tracks": ac1t})
}

fn has_needs(n: &Value) -> bool {
    ["required_mods", "required_tracks", "required_ac1_cars", "required_ac1_tracks"].iter()
        .any(|k| n[*k].as_array().is_some_and(|a| !a.is_empty()))
}

/// Undo what a running server set up: its share entry, its router ports.
fn cleanup(share: Option<String>, ports: Vec<(u16, &'static str)>) {
    if let Some(id) = share {
        crate::registry::remove(&id);
        crate::registry::forget_public_sizes();
    }
    *UPNP.lock().unwrap() = None;
    // ⚠ in line, not a thread: quitting exits right after this
    crate::upnp::close_all(&ports);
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

// ---- the evonet wire: u32 LE length + JSON ----

fn write_msg(s: &mut std::net::TcpStream, v: &Value) -> std::io::Result<()> {
    use std::io::Write;
    let b = v.to_string().into_bytes();
    let mut out = (b.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&b);
    s.write_all(&out)
}

fn read_msg(s: &mut std::net::TcpStream) -> std::io::Result<Value> {
    use std::io::Read;
    let mut n = [0u8; 4];
    s.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    if n > 1 << 20 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "message too large"));
    }
    let mut b = vec![0u8; n];
    s.read_exact(&mut b)?;
    serde_json::from_slice(&b).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// `host[:port]` (evonet:// allowed), the port defaulting to 9750.
pub fn norm_addr(a: &str) -> Option<String> {
    let a = a.trim().trim_start_matches("evonet://").trim_start_matches("evonet:").trim_end_matches('/');
    if a.is_empty() || a.len() > 255 || !a.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c)) {
        return None;
    }
    let has_port = a.rsplit_once(':').is_some_and(|(h, p)| !h.is_empty() && !h.ends_with(':') && p.parse::<u16>().is_ok())
        && !(a.starts_with('[') && a.ends_with(']'));
    Some(if has_port { a.to_string() } else { format!("{a}:{DEFAULT_PORT}") })
}

/// One request, one answer, on a fresh connection.
fn ask(addr: &str, req: &Value, timeout_ms: u64) -> Result<(Value, u128), String> {
    use std::net::ToSocketAddrs;
    let sa = addr.to_socket_addrs().map_err(|e| format!("{addr}: {e}"))?.next().ok_or_else(|| format!("{addr}: no address"))?;
    let t0 = std::time::Instant::now();
    let to = std::time::Duration::from_millis(timeout_ms);
    let mut s = std::net::TcpStream::connect_timeout(&sa, to).map_err(|e| match e.kind() {
        std::io::ErrorKind::TimedOut => "no answer (offline, or the port is not forwarded)".to_string(),
        std::io::ErrorKind::ConnectionRefused => "nothing is running there".to_string(),
        _ => e.to_string(),
    })?;
    let rtt = t0.elapsed().as_millis();
    s.set_read_timeout(Some(to)).ok();
    s.set_write_timeout(Some(to)).ok();
    s.set_nodelay(true).ok();
    write_msg(&mut s, req).map_err(|e| e.to_string())?;
    let v = read_msg(&mut s).map_err(|e| format!("no answer: {e}"))?;
    Ok((v, rtt))
}

/// POST /api/evoview/server_info {addr}: the server's info and the time a
/// connection took (its ping, near enough).
pub fn query(body: &Value) -> Value {
    let Some(addr) = body.get("addr").and_then(|v| v.as_str()).and_then(norm_addr) else {
        return json!({"ok": false, "error": "type the address, e.g. 192.168.1.20:9750"});
    };
    match ask(&addr, &json!({"t": "info"}), 2500) {
        Ok((v, rtt)) if v["t"] == "info" => {
            let mut v = v;
            v["ok"] = json!(true);
            v["addr"] = json!(addr);
            v["ping_ms"] = json!(rtt);
            v
        }
        // an evoview from before `info`: it refuses anything but a hello
        Ok((v, rtt)) if v["t"] == "refused" => json!({"ok": true, "old": true, "addr": addr, "ping_ms": rtt,
            "name": addr, "note": "an older evoview server: no details, but it is up"}),
        Ok(_) => json!({"ok": false, "addr": addr, "error": "that is not an evoview server"}),
        Err(e) => json!({"ok": false, "addr": addr, "error": e}),
    }
}

/// GET /api/evoview/discover: evonet servers on this network. A broadcast
/// of the discovery question to ports 9750-9769 and our own server's (and 127.0.0.1, for a
/// server on this PC); answers for 700 ms.
pub fn discover() -> Value {
    const Q_BYTES: usize = 512;
    let mut q = vec![0u8; Q_BYTES];
    q[0] = 0x20;
    q[1..8].copy_from_slice(b"EVONET?");
    let Ok(u) = std::net::UdpSocket::bind("0.0.0.0:0") else {
        return json!({"ok": false, "error": "no UDP socket"});
    };
    u.set_broadcast(true).ok();
    u.set_read_timeout(Some(std::time::Duration::from_millis(100))).ok();
    let mut ports: Vec<u16> = (DEFAULT_PORT..DEFAULT_PORT + 20).collect();
    if let Some(h) = HOST.lock().unwrap().as_ref() {
        if !ports.contains(&h.port) {
            ports.push(h.port);
        }
    }
    for port in ports {
        let _ = u.send_to(&q, ("255.255.255.255", port));
        let _ = u.send_to(&q, ("127.0.0.1", port));
    }
    let lan = lan_ip();
    let mut found: Vec<Value> = Vec::new();
    let end = std::time::Instant::now() + std::time::Duration::from_millis(700);
    let mut b = [0u8; 2048];
    while std::time::Instant::now() < end {
        let Ok((n, from)) = u.recv_from(&mut b) else { continue };
        if n < 2 || b[0] != 0x21 {
            continue;
        }
        let Ok(mut v) = serde_json::from_slice::<Value>(&b[1..n]) else { continue };
        let port = v["port"].as_u64().unwrap_or(from.port() as u64);
        // ours answers on loopback and on the LAN address: list it once,
        // by the address others would use
        // (an address this PC owns - any adapter, VirtualBox's too - binds)
        let mine = from.ip().is_loopback() || std::net::UdpSocket::bind((from.ip(), 0)).is_ok();
        let ip = if mine { lan.clone().unwrap_or_else(|| "127.0.0.1".into()) } else { from.ip().to_string() };
        let addr = format!("{ip}:{port}");
        if found.iter().any(|f| f["addr"] == json!(addr)) {
            continue;
        }
        v["addr"] = json!(addr);
        v["this_pc"] = json!(mine);
        found.push(v);
    }
    json!({"ok": true, "servers": found})
}

/// POST /api/evoview/host_admin {cmd: kick|say, id, text}: on our server.
pub fn admin(body: &Value) -> Value {
    let (port, key) = {
        let g = HOST.lock().unwrap();
        match g.as_ref() {
            Some(h) => (h.port, h.admin_key.clone()),
            None => return json!({"ok": false, "error": "no server running"}),
        }
    };
    let cmd = body.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
    if !matches!(cmd, "kick" | "say") {
        return json!({"ok": false, "error": "unknown command"});
    }
    let mut req = json!({"t": "admin", "key": key, "cmd": cmd,
        "text": body.get("text").and_then(|v| v.as_str()).unwrap_or("").chars().take(200).collect::<String>()});
    if let Some(id) = body.get("id").and_then(|v| v.as_u64()) {
        req["id"] = json!(id);
    }
    match ask(&format!("127.0.0.1:{port}"), &req, 2000) {
        Ok((v, _)) if v["t"] == "refused" => json!({"ok": false, "error": "this evoview cannot do that yet - update tools\\evoview.exe"}),
        Ok((v, _)) => v,
        Err(e) => json!({"ok": false, "error": e}),
    }
}

/// A key for this run of the server: only ACECM, on this PC, can kick.
fn new_key() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for i in 0..2u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(i);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

/// POST /api/evoview/host {track, layout, name, password, max, port, rate,
/// tod "HH:MM", time_mult, cars [ids], motd}: start the server on that track.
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
    let tod = s("tod");
    let tod = tod.split_once(':').and_then(|(h, m)| Some((h.trim().parse::<u32>().ok()?, m.trim().parse::<u32>().ok()?)))
        .filter(|(h, m)| *h < 24 && *m < 60).map(|(h, m)| format!("{h:02}:{m:02}"));
    let time_mult = body.get("time_mult").and_then(|v| v.as_f64()).filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 60.0));
    let motd: String = s("motd").chars().filter(|c| !c.is_control()).take(200).collect();
    let mut cars: Vec<String> = Vec::new();
    for c in body.get("cars").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str()) {
        let ok = if c.starts_with("ac1:") { crate::evodrive::ac1_name_ok(c) } else { ok_id(c) };
        if !ok {
            return json!({"ok": false, "error": format!("{c:?} is not a car name evoview can take")});
        }
        if !cars.iter().any(|x| x == c) {
            cars.push(c.to_string());
        }
    }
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
    if let Some(t) = tod {
        args.extend(["--tod".to_string(), t]);
    }
    if let Some(x) = time_mult {
        args.extend(["--time-mult".to_string(), format!("{x}")]);
    }
    if !cars.is_empty() {
        args.extend(["--cars".to_string(), cars.join(",")]);
    }
    if !motd.is_empty() {
        args.extend(["--motd".to_string(), motd]);
    }
    let admin_key = new_key();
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
    c.env("EVOVIEW_EVONET_ADMIN", &admin_key);
    crate::procs::hide(&mut c);
    let child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => return json!({"ok": false, "error": format!("could not start the server: {e}")}),
    };
    crate::logs::info(format!("evonet host: pid {} port {port} track {track}", child.id()));
    // the mod content it runs, offered to joiners who lack it (Online page)
    let n = needs(&track, &cars);
    let share = has_needs(&n).then(|| {
        let id = share_id(port);
        let mut e = n.clone();
        e["id"] = json!(id);
        e["name"] = json!(format!("{name} (evoview)"));
        e["description"] = json!(format!("evoview server on {track}"));
        e["kind"] = json!("evonet");
        e["port"] = json!(port);
        e["ip"] = json!("");
        e["public"] = json!(true);
        let _ = crate::registry::upsert(&e);
        crate::registry::forget_public_sizes();
        id
    });
    // the router opens the ports itself when it can; ACECM's own port too
    // when there is content to fetch from it
    let mut ports: Vec<(u16, &'static str)> = vec![(port, "TCP"), (port, "UDP")];
    if share.is_some() {
        ports.push((paths::listen().port, "TCP"));
    }
    let ports = if crate::upnp::enabled() { ports } else { Vec::new() };
    *UPNP.lock().unwrap() = None;
    if !ports.is_empty() {
        let (pp, nm) = (ports.clone(), name.clone());
        std::thread::spawn(move || {
            let r = crate::upnp::open_all(&pp, &format!("ACECM evoview {nm}"));
            *UPNP.lock().unwrap() = Some((port, r));
        });
    }
    *HOST.lock().unwrap() = Some(Host { child, started: std::time::Instant::now(), port, track, name, admin_key,
                                        share, upnp: ports });
    // its first line, or why it stopped at once
    std::thread::sleep(std::time::Duration::from_millis(400));
    state()
}

/// POST /api/evoview/host_stop
pub fn stop() -> Value {
    let mut g = HOST.lock().unwrap();
    if let Some(mut h) = g.take() {
        let _ = h.child.kill();
        let _ = h.child.wait();
        cleanup(h.share.take(), std::mem::take(&mut h.upnp));
    }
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
        if let Some(mut h) = g.take() {
            cleanup(h.share.take(), std::mem::take(&mut h.upnp));
        }
        return json!({"ok": true, "running": false, "stopped": why, "log": tail, "default_port": DEFAULT_PORT});
    }
    // "...; N player(s)" on every join and leave
    let players = log.lines().rev().find_map(|l| {
        let (_, rest) = l.rsplit_once("; ")?;
        rest.strip_suffix(" player(s)")?.trim().parse::<u32>().ok()
    }).unwrap_or(0);
    let lan = lan_ip();
    let port = h.port;
    let mut v = json!({"ok": true, "running": true, "port": h.port, "track": h.track, "name": h.name,
           "seconds": h.started.elapsed().as_secs(), "players": players,
           "lan": lan.as_ref().map(|ip| format!("{ip}:{}", h.port)), "local": format!("127.0.0.1:{}", h.port),
           "log": tail, "sharing": h.share.is_some(), "upnp_wanted": !h.upnp.is_empty()});
    if let Some((p, u)) = UPNP.lock().unwrap().as_ref().filter(|(p, _)| *p == port) {
        let _ = p;
        v["upnp"] = u.clone();
        if let Some(ip) = u["external_ip"].as_str() {
            v["public"] = json!(format!("{ip}:{port}"));
        }
    }
    drop(g);
    // the live list from the server itself (an older evoview: the count only)
    if let Ok((i, _)) = ask(&format!("127.0.0.1:{port}"), &json!({"t": "info"}), 800) {
        if i["t"] == "info" {
            v["info"] = i;
            v["players"] = json!(v["info"]["players"].as_array().map_or(0, |a| a.len()));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    #[test]
    fn addresses() {
        use super::norm_addr;
        assert_eq!(norm_addr("192.168.1.20").as_deref(), Some("192.168.1.20:9750"));
        assert_eq!(norm_addr(" evonet://host.example:9800/ ").as_deref(), Some("host.example:9800"));
        assert_eq!(norm_addr("[::1]").as_deref(), Some("[::1]:9750"));
        assert_eq!(norm_addr("[::1]:9751").as_deref(), Some("[::1]:9751"));
        assert_eq!(norm_addr("a b"), None);
        assert_eq!(norm_addr(""), None);
    }

    #[test]
    fn players_parse() {
        let l = "evonet: #2 \"B\" joined in x (pit 1); 2 player(s)";
        let n = l.rsplit_once("; ").and_then(|(_, r)| r.strip_suffix(" player(s)")).and_then(|x| x.parse::<u32>().ok());
        assert_eq!(n, Some(2));
    }
}

#[cfg(test)]
mod live {
    /// EVONET_TEST_ADDR=127.0.0.1:9761 cargo test --release live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn against_a_running_server() {
        let addr = std::env::var("EVONET_TEST_ADDR").unwrap();
        let q = super::query(&serde_json::json!({"addr": addr}));
        println!("query: {q}");
        assert_eq!(q["ok"], true);
        let d = super::discover();
        println!("discover: {d}");
        assert!(d["servers"].as_array().unwrap().iter().any(|s| s["port"].as_u64() == addr.rsplit(':').next().unwrap().parse().ok()));
    }
}
