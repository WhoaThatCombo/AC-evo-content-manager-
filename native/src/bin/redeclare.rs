//! Dev tool: re-add custom tracks to the client's track tables (after a game update).
//!   redeclare [--apply]
fn main() {
    let apply = std::env::args().any(|a| a == "--apply");
    println!("{}", acecm::trackdeploy::redeclare_client_tracks(!apply));
}
