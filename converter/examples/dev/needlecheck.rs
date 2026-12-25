//! dev: the needles the car stage would rig, per AC1 car folder (one json line each):
//! `needlecheck <ac1 car dir>...`
use aceconv::car::animparts;
pub fn main() {
    for d in crate::args().skip(1) {
        let r = (|| -> anyhow::Result<serde_json::Value> {
            let car = aceconv::ac1::car::Car::open(std::path::Path::new(&d))?;
            let k = car.kn5()?;
            let p = animparts::plan(&animparts::Input { k: &k, ac1_dir: &car.dir, data: &car.data, ah: [0.0; 3] });
            let needles: Vec<serde_json::Value> = p.needles.iter().map(|n| serde_json::json!({"what": n.what, "bone": n.bone, "field": n.field, "lut": n.lut})).collect();
            let notes: Vec<&String> = p.notes.iter().filter(|n| n.to_lowercase().contains("needle")).collect();
            Ok(serde_json::json!({"car": car.folder, "needles": needles, "notes": notes}))
        })();
        println!("{}", r.unwrap_or_else(|e| serde_json::json!({"car": d, "error": format!("{e:#}")})));
    }
}
