//! UPnP port mapping on the home router (IGD: WANIPConnection or
//! WANPPPConnection): servers this PC hosts open their own ports, so
//! players outside the network can join without manual forwarding.
//!
//! Plain SSDP + SOAP over the HTTP client ACECM already has. The router is
//! found once (cached; a failure is retried after a minute) through the
//! interface that carries the default route - not a VirtualBox / VPN
//! adapter. Mappings are made with no lease (some routers refuse leases)
//! and removed when the server stops; `opened()` lists what this run holds,
//! so quitting can clean up after itself.

use serde_json::{json, Value};
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone)]
struct Gateway {
    control: String,
    service: String,
    local_ip: Ipv4Addr,
    name: String,
}

enum Found {
    Yes(Gateway),
    No(String, Instant),
}

static GW: Mutex<Option<Found>> = Mutex::new(None);
/// (port, protocol, description) this run mapped
static OPEN: Mutex<Vec<(u16, String, String)>> = Mutex::new(Vec::new());

const SERVICES: [&str; 3] = ["urn:schemas-upnp-org:service:WANIPConnection:2",
                             "urn:schemas-upnp-org:service:WANIPConnection:1",
                             "urn:schemas-upnp-org:service:WANPPPConnection:1"];

/// Whether Settings allows it (`upnp`, on unless set false).
pub fn enabled() -> bool {
    crate::config::load().get("upnp").and_then(|v| v.as_bool()).unwrap_or(true)
}

fn http() -> reqwest::blocking::Client {
    // ⚠ the router is on the LAN; never follow it somewhere else
    reqwest::blocking::Client::builder().timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none()).user_agent("ACECM UPnP").build().unwrap()
}

/// The address this PC uses on the default route.
fn route_ip() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    match s.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let i = xml.find(&open)? + open.len();
    let j = xml[i..].find(&format!("</{name}>"))? + i;
    Some(xml[i..j].trim())
}

/// Find the router: SSDP from the route's interface, then its description.
fn discover() -> Result<Gateway, String> {
    let ip = route_ip().ok_or("no network")?;
    let s = UdpSocket::bind((ip, 0)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_millis(250))).ok();
    for st in ["urn:schemas-upnp-org:device:InternetGatewayDevice:1", SERVICES[1], SERVICES[2]] {
        let q = format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n");
        let _ = s.send_to(q.as_bytes(), "239.255.255.250:1900");
    }
    let mut locations: Vec<String> = Vec::new();
    let end = Instant::now() + Duration::from_millis(2500);
    let mut buf = [0u8; 2048];
    while Instant::now() < end {
        let Ok((n, from)) = s.recv_from(&mut buf) else { continue };
        let text = String::from_utf8_lossy(&buf[..n]);
        for line in text.lines() {
            let Some((k, v)) = line.split_once(':') else { continue };
            if !k.trim().eq_ignore_ascii_case("location") {
                continue;
            }
            let v = v.trim().to_string();
            // ⚠ only a description on the machine that answered (a reply
            // must not point us at a third host)
            let ok = reqwest::Url::parse(&v).ok().and_then(|u| u.host_str().map(|h| h == from.ip().to_string())).unwrap_or(false);
            if ok && !locations.contains(&v) {
                locations.push(v);
            }
        }
        if !locations.is_empty() && Instant::now() + Duration::from_millis(1500) < end {
            // the router answers within a few ms; don't wait out MX for others
            std::thread::sleep(Duration::from_millis(300));
            while let Ok((n, _)) = s.recv_from(&mut buf) {
                let _ = n;
            }
            break;
        }
    }
    if locations.is_empty() {
        return Err("no UPnP router answered (UPnP off on the router, or not supported)".into());
    }
    let mut last = String::new();
    for loc in locations {
        let xml = match http().get(&loc).send().and_then(|r| r.text()) {
            Ok(x) => x,
            Err(e) => { last = e.to_string(); continue; }
        };
        let name = tag(&xml, "friendlyName").unwrap_or("router").to_string();
        for svc in SERVICES {
            let Some(i) = xml.find(&format!("<serviceType>{svc}</serviceType>")) else { continue };
            // the controlURL of THIS <service> block
            let end = xml[i..].find("</service>").map(|j| i + j).unwrap_or(xml.len());
            let Some(ctl) = tag(&xml[i..end], "controlURL") else { continue };
            let base = tag(&xml, "URLBase").map(String::from).unwrap_or_else(|| loc.clone());
            let Ok(url) = reqwest::Url::parse(&base).and_then(|b| b.join(ctl)) else { continue };
            // same host as the description, again
            if url.host_str() != reqwest::Url::parse(&loc).ok().as_ref().and_then(|u| u.host_str()) {
                continue;
            }
            return Ok(Gateway { control: url.to_string(), service: svc.to_string(), local_ip: ip, name });
        }
        last = format!("{name} has no WAN connection service");
    }
    Err(if last.is_empty() { "the router's UPnP description was unreadable".into() } else { last })
}

fn gateway() -> Result<Gateway, String> {
    let mut g = GW.lock().unwrap();
    match g.as_ref() {
        Some(Found::Yes(gw)) => return Ok(gw.clone()),
        Some(Found::No(e, at)) if at.elapsed() < Duration::from_secs(60) => return Err(e.clone()),
        _ => {}
    }
    let r = discover();
    *g = Some(match &r {
        Ok(gw) => Found::Yes(gw.clone()),
        Err(e) => Found::No(e.clone(), Instant::now()),
    });
    r
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn soap(gw: &Gateway, action: &str, args: &[(&str, String)]) -> Result<String, String> {
    let body: String = args.iter().map(|(k, v)| format!("<{k}>{}</{k}>", xml_escape(v))).collect();
    let env = format!("<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
        s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{svc}\">{body}</u:{action}></s:Body></s:Envelope>",
        svc = gw.service);
    let r = http().post(&gw.control).header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPAction", format!("\"{}#{action}\"", gw.service)).body(env).send().map_err(|e| e.to_string())?;
    let ok = r.status().is_success();
    let text = r.text().unwrap_or_default();
    if ok {
        return Ok(text);
    }
    let code = tag(&text, "errorCode").unwrap_or("?");
    let desc = tag(&text, "errorDescription").unwrap_or("");
    Err(match code {
        "718" => "the router already maps that port to another device".to_string(),
        "725" => "the router only allows permanent mappings and refused".to_string(),
        "606" | "401" => "the router refused (UPnP control may be restricted)".to_string(),
        _ => format!("the router refused ({code} {desc})").trim().to_string(),
    })
}

/// The router's public address (what players outside type).
pub fn external_ip() -> Result<String, String> {
    let gw = gateway()?;
    let r = soap(&gw, "GetExternalIPAddress", &[])?;
    tag(&r, "NewExternalIPAddress").filter(|s| !s.is_empty()).map(String::from).ok_or_else(|| "the router did not say".into())
}

/// Map `port`/`proto` (TCP or UDP) on the router to this PC.
pub fn open(port: u16, proto: &str, desc: &str) -> Result<(), String> {
    if !enabled() {
        return Err("UPnP is off in Settings".into());
    }
    let gw = gateway()?;
    soap(&gw, "AddPortMapping", &[
        ("NewRemoteHost", String::new()), ("NewExternalPort", port.to_string()), ("NewProtocol", proto.to_string()),
        ("NewInternalPort", port.to_string()), ("NewInternalClient", gw.local_ip.to_string()),
        ("NewEnabled", "1".into()), ("NewPortMappingDescription", desc.chars().take(60).collect()),
        ("NewLeaseDuration", "0".into())])?;
    let mut o = OPEN.lock().unwrap();
    if !o.iter().any(|(p, pr, _)| *p == port && pr == proto) {
        o.push((port, proto.to_string(), desc.to_string()));
    }
    crate::logs::info(format!("upnp: {proto} {port} -> {} on {}", gw.local_ip, gw.name));
    Ok(())
}

/// Remove a mapping this run made (others' are left alone).
pub fn close(port: u16, proto: &str) {
    let had = {
        let mut o = OPEN.lock().unwrap();
        let n = o.len();
        o.retain(|(p, pr, _)| !(*p == port && pr == proto));
        o.len() != n
    };
    if !had {
        return;
    }
    if let Ok(gw) = gateway() {
        match soap(&gw, "DeletePortMapping", &[("NewRemoteHost", String::new()),
                   ("NewExternalPort", port.to_string()), ("NewProtocol", proto.to_string())]) {
            Ok(_) => crate::logs::info(format!("upnp: closed {proto} {port}")),
            Err(e) => crate::logs::warn(format!("upnp: closing {proto} {port}: {e}")),
        }
    }
}

/// Open each (port, proto); the answer for a status line: ok, the public
/// address, or why not (manual forwarding then).
pub fn open_all(ports: &[(u16, &str)], desc: &str) -> Value {
    let mut errs: Vec<String> = Vec::new();
    for (p, pr) in ports {
        if let Err(e) = open(*p, pr, desc) {
            errs.push(format!("{pr} {p}: {e}"));
            // one reason is enough when the router is not there at all
            if gateway().is_err() {
                break;
            }
        }
    }
    let ext = external_ip().ok();
    let router = match GW.lock().unwrap().as_ref() { Some(Found::Yes(g)) => g.name.clone(), _ => String::new() };
    json!({"ok": errs.is_empty(), "external_ip": ext, "router": router,
           "error": if errs.is_empty() { Value::Null } else { json!(errs.join("; ")) }})
}

pub fn close_all(ports: &[(u16, &str)]) {
    for (p, pr) in ports {
        close(*p, pr);
    }
}

/// On quit: everything this run still holds.
pub fn close_everything() {
    let held: Vec<(u16, String)> = OPEN.lock().unwrap().iter().map(|(p, pr, _)| (*p, pr.clone())).collect();
    for (p, pr) in held {
        close(p, &pr);
    }
}

/// Is `addr` this router's LAN side (for tests and status)?
#[allow(dead_code)]
pub fn router_addr() -> Option<SocketAddr> {
    let g = GW.lock().unwrap();
    match g.as_ref() {
        Some(Found::Yes(gw)) => reqwest::Url::parse(&gw.control).ok()?.socket_addrs(|| Some(80)).ok()?.into_iter().next(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tags() {
        let x = "<root><URLBase>http://a/</URLBase><s><controlURL> /ctl </controlURL></s></root>";
        assert_eq!(super::tag(x, "URLBase"), Some("http://a/"));
        assert_eq!(super::tag(x, "controlURL"), Some("/ctl"));
        assert_eq!(super::tag(x, "nope"), None);
        assert_eq!(super::xml_escape("a<b&"), "a&lt;b&amp;");
    }

    /// Against the real router: EVONET_UPNP_TEST=1 cargo test --release --lib upnp -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_map_and_unmap() {
        if std::env::var("EVONET_UPNP_TEST").is_err() {
            return;
        }
        println!("external: {:?}", super::external_ip());
        let r = super::open_all(&[(9799, "TCP"), (9799, "UDP")], "ACECM test");
        println!("open: {r}");
        assert_eq!(r["ok"], true);
        super::close_all(&[(9799, "TCP"), (9799, "UDP")]);
    }
}
