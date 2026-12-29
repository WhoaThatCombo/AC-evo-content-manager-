//! The web server the page talks to, and the UI's own files (acecm/web).
//!
//! ⚠ The files are served to anyone: the page has to LOAD before it can ask a
//! remote viewer for a token. They carry no secrets; /api/ stays gated.

use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};

use axum::extract::{ConnectInfo, Request};
use axum::http::{header, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;

fn web_dir() -> PathBuf {
    if let Ok(w) = std::env::var("ACECM_WEB") {
        return PathBuf::from(w);
    }
    crate::bundle::web_dir()
}

fn mime(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Only plain relative names: no `..`, no drive or root, nothing that can
/// step outside the web folder.
fn safe_rel(rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(s) => out.push(s),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if out.as_os_str().is_empty() { None } else { Some(out) }
}

/// Names the UI files by what is IN them, so the browser may keep them (and
/// their compiled code) between starts and still never paints an old one.
fn cache_tag(web: &Path) -> String {
    let mut files: Vec<PathBuf> = ["style.css", "redesign.css", "skin.css"].iter().map(|n| web.join(n)).collect();
    if let Ok(rd) = std::fs::read_dir(web.join("js")) {
        files.extend(rd.flatten().map(|e| e.path()).filter(|p| p.extension().and_then(|x| x.to_str()) == Some("js")));
    }
    files.sort();
    let mut h = sha1_smol::Sha1::new();
    for f in files {
        h.update(f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().as_bytes());
        h.update(&std::fs::read(&f).unwrap_or_default());
    }
    h.digest().to_string()[..16].to_string()
}

const UI_LANGUAGES: &[&str] = &[
    "de", "es-ES", "es-419", "fr", "it", "ja", "ko", "pl", "pt-BR", "ru", "tr", "zh-CN", "zh-TW",
];

fn apply_preferences(html: String, c: &serde_json::Map<String, serde_json::Value>) -> String {
    // ⚠ kept in config, not only localStorage: an update wipes the webview
    // profile. Injected before first paint so there is no flash of default.
    let t = c.get("ui_theme").and_then(|v| v.as_str()).unwrap_or("").trim();
    let theme: String = t.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(24).collect();
    // Only a known language may supply a script URL. English is built in.
    let lang = c.get("ui_language").and_then(|v| v.as_str())
        .filter(|s| UI_LANGUAGES.contains(s)).unwrap_or("en");
    let script = if lang == "en" { String::new() } else {
        format!(r#"<script src="/locales/{lang}.js"></script>"#)
    };
    html.replace("__ACECM_THEME__", &theme)
        .replace("<!-- locale -->", &script)
        .replace(r#"<html lang="en">"#, &format!(r#"<html lang="{lang}">"#))
}

#[test]
fn ui_language_is_allowlisted_and_keeps_the_theme() {
    let mut cfg = crate::config::defaults();
    cfg.insert("ui_theme".into(), serde_json::json!("blue"));
    let html = include_str!("../../acecm/web/index.html");
    for asset in ["web/fonts/PretendardVariable.woff2", "web/fonts/OFL.txt"] {
        assert!(crate::bundle::FILES.iter().any(|f| f.0 == asset && f.2 > 0));
    }
    for value in UI_LANGUAGES.iter().copied().chain(["en", "unknown", "../escape"]) {
        let expected = if UI_LANGUAGES.contains(&value) { value } else { "en" };
        cfg.insert("ui_language".into(), serde_json::json!(value));
        let page = apply_preferences(html.to_owned(), &cfg);
        assert!(page.contains(&format!(r#"<html lang="{expected}">"#)));
        assert!(page.contains("var t = 'blue'"));
        if expected == "en" {
            assert!(!page.contains("/locales/"));
        } else {
            let src = format!("/locales/{expected}.js");
            assert!(page.contains(&src));
            assert!(crate::bundle::FILES.iter().any(|f| f.0 == format!("web{src}")));
        }
    }
}

fn index_html(raw: String, tag: &str) -> String {
    let mut s = raw
        .replace(r#"href="/style.css""#, &format!(r#"href="/style.css?v={tag}""#))
        .replace(r#"href="/redesign.css""#, &format!(r#"href="/redesign.css?v={tag}""#))
        .replace(r#"href="/skin.css""#, &format!(r#"href="/skin.css?v={tag}""#));
    // every UI script (web/js/NN-*.js)
    let mut out = String::with_capacity(s.len() + 512);
    let needle = r#"src="/js/"#;
    while let Some(i) = s.find(needle) {
        let start = i + needle.len();
        let end = match s[start..].find('"') { Some(e) => start + e, None => break };
        let name = &s[start..end];
        out.push_str(&s[..end]);
        if name.ends_with(".js") && !name.contains('?') {
            out.push_str("?v=");
            out.push_str(tag);
        }
        s = s[end..].to_string();
    }
    out.push_str(&s);
    apply_preferences(out, &crate::config::load())
}

pub fn serve(path: &str, query: &str) -> Response {
    let rel = match path {
        "/" | "" => "index.html",
        p => p.trim_start_matches('/'),
    };
    let web = web_dir();
    let Some(rel) = safe_rel(rel) else { return StatusCode::NOT_FOUND.into_response() };
    let full = web.join(&rel);
    let Ok(bytes) = std::fs::read(&full) else { return StatusCode::NOT_FOUND.into_response() };
    // ⚠ kept only under the name index.html gave it (?v=<what is in it>)
    let keep = if query.starts_with("v=") { "max-age=31536000, immutable" } else { "no-store" };
    let body: Vec<u8> = if rel == Path::new("index.html") {
        index_html(String::from_utf8_lossy(&bytes).into_owned(), &cache_tag(&web)).into_bytes()
    } else {
        bytes
    };
    ([(header::CONTENT_TYPE, mime(&full)), (header::CACHE_CONTROL, keep)], body)
        .into_response()
}

/// Every request: the API under /api/, a file of the UI otherwise.
async fn answer(ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let path = req.uri().path();
    let get = req.method() == Method::GET || req.method() == Method::HEAD;
    if path.starts_with("/api/") {
        crate::api::handle(peer.ip(), req).await
    } else if get {
        serve(path, req.uri().query().unwrap_or(""))
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

/// Serves until the app quits.
pub async fn run(listener: tokio::net::TcpListener) {
    let app = Router::new().fallback(answer).into_make_service_with_connect_info::<SocketAddr>();
    if let Err(e) = axum::serve(listener, app).await {
        eprintln!("http server stopped: {e}");
    }
}
