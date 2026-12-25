//! Dev: time the building blocks of the slow routes in-process.
//!     ACECM_ROOT=... perf_probe
use std::time::Instant;

fn t<T>(name: &str, f: impl FnOnce() -> T) -> T {
    let s = Instant::now();
    let r = f();
    println!("{:>9.2} ms  {name}", s.elapsed().as_secs_f64() * 1000.0);
    r
}

fn main() {
    for round in 0..2 {
        println!("--- round {round}");
        if round == 0 {
            // what the first page waits for, as a fresh start does it
            acecm::startup::rescan_content();
            t("config::load", acecm::config::load);
            t("protos::has", || acecm::protos::has("BackendMessage"));
            t("mods::installed", || (acecm::mods::installed("server"), acecm::mods::installed("client")));
            t("carsmap::table", || acecm::carsmap::table(false));
            t("viewer::index", || acecm::viewer::index(false));
            t("trackimport::track_map", || acecm::trackimport::track_map(false));
            t("trackimport::importable", acecm::trackimport::importable);
            t("content::cars + tracks", acecm::content::cars);
            t("backend::ensure_cert", || acecm::backend::ensure_cert(false));
            t("backend::state", acecm::backend::state);
            t("thumbs::ensure_renders", acecm::thumbs::ensure_renders);
            t("drive::options", acecm::drive::options);
        }
        t("config::load", acecm::config::load);
        t("profiles::load", acecm::profiles::load);
        let profs = acecm::profiles::load();
        t("serverproc::server_pids", acecm::serverproc::server_pids);
        for p in profs.iter().take(3) {
            t("serverproc::status(profile)", || acecm::serverproc::status(p));
        }
        t("procs::tcp_listen_pids(9700)", || acecm::procs::tcp_listen_pids(9700));
        t("backend::state", acecm::backend::state);
        t("serverproc::port_clashes", acecm::serverproc::port_clashes);
        t("mods::audit", acecm::mods::audit);
        t("registry::load", acecm::registry::load);
        t("trackimport::track_map", || acecm::trackimport::track_map(false));
        t("contentsync::installed_cars", acecm::contentsync::installed_cars);
        t("content::tracks", acecm::content::tracks);
        t("content::cars", acecm::content::cars);
        t("detect::find(server_exe)", || acecm::detect::find("server_exe", false));
        t("overview::overview", acecm::overview::overview);
        t("overview::state", acecm::overview::state);
        t("gamesettings::state", acecm::gamesettings::state);
        t("autoshare state", || acecm::registry::public_list(""));
        t("events snapshot(fresh)", || acecm::events::snapshot(true));
        t("drive::status", acecm::drive::status);
        t("jobs::progress", acecm::jobs::progress);
        t("compress::status", acecm::compress::status);
        t("evoshare::status", acecm::evoshare::status);
        t("thumbs::job", acecm::thumbs::job);
        t("backend::join_state", acecm::backend::join_state);
        t("convert::cars", acecm::convert::cars);
        t("converttrack::tracks", acecm::converttrack::tracks);
        t("viewer::index", || acecm::viewer::index(false));
        t("evodrive::state", acecm::evodrive::state);
        t("evodrive::catalog", acecm::evodrive::catalog);
        t("mapeditor::list", acecm::mapeditor::list);
        t("serverproc::start_state", acecm::serverproc::start_state);
    }
}
