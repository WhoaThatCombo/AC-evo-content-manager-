//! Dev tool: the launch arguments of a free roam server profile (nothing saved).
//!   freeroam_test <tcp port> <http port> [spawn index] [traffic]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut p = serde_json::Value::Object(acecm::serverproc::template());
    p["id"] = "frtest".into();
    p["name"] = "ACECM free roam test".into();
    p["game_mode"] = "FREEROAM".into();
    p["tcp_port"] = a[1].parse::<i64>().unwrap().into();
    p["http_port"] = a[2].parse::<i64>().unwrap().into();
    p["fr_spawn"] = a.get(3).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0).into();
    p["fr_traffic"] = a.get(4).cloned().unwrap_or("Medium".into()).into();
    let (c, s) = acecm::serverproc::build_blobs(&p).unwrap();
    eprintln!("{}", serde_json::to_string_pretty(&s).unwrap());
    println!("-serverconfig={}", acecm::serverproc::encode_blob(&c));
    println!("-seasondefinition={}", acecm::serverproc::encode_blob(&s));
    println!("-no_lobby=true");
}
