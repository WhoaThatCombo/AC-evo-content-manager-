//! Dev tool: after a game update, run the read-only side of every page
//! against the installed game and print what each one sees. Writes nothing
//! but ACECM's own protobuf schema cache (as the app does at start).
//!
//!   update_check            short lines
//!   update_check --full     whole JSON per check

use serde_json::{json, Value};

fn main() {
    let full = std::env::args().any(|a| a == "--full");
    let show = |name: &str, v: Value| {
        let s = v.to_string();
        let err = v.get("error").is_some() || v.get("ok") == Some(&json!(false));
        let s = if full || s.len() <= 400 { s } else { format!("{} ... ({} chars)", &s[..s.char_indices().nth(400).map_or(s.len(), |c| c.0)], s.len()) };
        println!("{} {name}: {s}", if err { "!!" } else { "ok" });
    };
    let t = std::time::Instant::now();
    show("paths", acecm::detect::all_paths(true));
    show("protos.extract", acecm::protos::extract(false));
    show("protos.state", acecm::protos::state());
    let cars = acecm::content::cars();
    println!("   cars() keys: {:?}", cars.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()));
    let cars = cars.get("cars").cloned().unwrap_or(cars);
    let n = cars.as_array().map_or(0, |a| a.len());
    let ids: Vec<String> = cars.as_array().map(|a| a.iter().filter_map(|c| c.get("id").or(c.get("name")).and_then(|x| x.as_str()).map(String::from)).collect()).unwrap_or_default();
    let new = ["preset_tem_", "preset_puro_", "preset_gt63_", "preset_a45s_", "preset_g63_", "preset_super3_"];
    show("content.cars", json!({"count": n, "new_found": new.iter().filter(|c| ids.iter().any(|i| i.contains(*c))).collect::<Vec<_>>(), "sample": ids.iter().take(3).collect::<Vec<_>>()}));
    let tracks = acecm::content::tracks();
    let tracks = tracks.get("tracks").cloned().unwrap_or(tracks);
    show("content.tracks", json!({"count": tracks.as_array().map_or(0, |a| a.len()), "sample": tracks.as_array().map(|a| a.iter().take(3).cloned().collect::<Vec<_>>())}));
    let g = acecm::livery::garage();
    show("livery.garage", json!({"cars": g.len()}));
    show("livery.designs temerario", json!({"designs": acecm::livery::designs("ks_lamborghini_temerario").len()}));
    show("livery.designs m4", json!({"designs": acecm::livery::designs("ks_bmw_m4_gt3").len()}));
    show("livery.allowed temerario", acecm::livery::allowed("ks_lamborghini_temerario"));
    show("backend.probe_client_url", acecm::backend::probe_client_url());
    show("backend.probe_inspector", acecm::backend::probe_inspector());
    show("tracks.state", acecm::trackdeploy::state());
    show("tracks.missing_from_client", json!(acecm::trackdeploy::missing_from_client()));
    show("tracks.installed", json!(acecm::trackimport::installed_tracks().len()));
    show("penalties.status", acecm::penalties::status());
    show("damage.status", acecm::damage::status());
    show("gamesettings.state", acecm::gamesettings::state());
    show("assists.read", acecm::assists::read());
    show("drive.options", acecm::drive::options());
    show("mods.audit", acecm::mods::audit());
    show("overview", acecm::overview::overview());
    show("patching.overview", acecm::patching::overview());
    for p in acecm::profiles::load() {
        let name = p.get("name").and_then(|x| x.as_str()).unwrap_or("?").to_string();
        show(&format!("server blobs '{name}'"), match acecm::serverproc::build_blobs(&p) {
            Ok((c, s)) => json!({"cfg_bytes": c.to_string().len(), "season_bytes": s.to_string().len()}),
            Err(e) => json!({"error": e}),
        });
    }
    println!("{:.1} s", t.elapsed().as_secs_f64());
}
