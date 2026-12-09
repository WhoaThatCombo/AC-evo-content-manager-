//! Dev: serverblob_test <profile.json> - print the -serverconfig / -seasondefinition args for a profile.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let p: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&a[1]).unwrap()).unwrap();
    let (cfg, season) = acecm::serverproc::build_blobs(&p).unwrap();
    if a.get(2).map(|s| s.as_str()) == Some("json") {
        println!("{}", serde_json::to_string_pretty(&season).unwrap());
        return;
    }
    println!("-serverconfig={}", acecm::serverproc::encode_blob(&cfg));
    println!("-seasondefinition={}", acecm::serverproc::encode_blob(&season));
}
