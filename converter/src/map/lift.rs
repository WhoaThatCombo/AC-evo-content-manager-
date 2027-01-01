//! The game draws no light from the sky, and a black sky, where the camera is
//! below world height 0 (seen on a map with roads at -78 .. 2 m and on a
//! track at -263 .. -141 m; tracks at -9 m look right). A map that goes deeper
//! than [`DEEPEST`] is therefore built higher: everything in it that has a height moves up by the same whole
//! number of metres, right after the project was read, so that all that
//! follows sees a map drawn up there. The project's files stay as they are.

use serde_json::Value;

use super::project::{Ground, Project};

/// What of an object is a place, or a list of places, or of lists of them.
const PLACES: [&str; 14] = ["points", "holes", "course", "spots", "look", "target", "left", "right", "start", "end", "entry", "exit", "detect", "keys"];

/// Down to here a map stays as it is drawn (the game shows those right).
const DEEPEST: f32 = -10.0;

/// The lowest place cars get to: roads, and land that is not under water.
fn lowest(p: &Project) -> f32 {
    let sea = sea(p);
    let land = p.terrain.as_ref().and_then(|t| Ground::read(&p.dir, t).ok());
    let land = land.iter().flat_map(|g| g.h.iter().copied()).filter(|h| sea.map_or(true, |s| *h >= s));
    p.roads.iter().flat_map(|r| r.nodes.iter().map(|n| n.pos[1])).chain(land).chain(sea).fold(f32::INFINITY, f32::min)
}

fn sea(p: &Project) -> Option<f32> {
    p.extra.get("sea_level").and_then(|x| x.as_f64()).map(|x| x as f32).filter(|x| x.is_finite())
}

/// Move every [x, y, z, ...] in a value up. `None` of it is a place: as it is.
fn raise(v: &mut Value, by: f32) {
    match v {
        Value::Array(a) if a.len() >= 3 && a.iter().all(|x| x.is_number()) => {
            if let Some(y) = a[1].as_f64() {
                a[1] = Value::from((y as f32 + by) as f64);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| raise(x, by)),
        // (a camera's keys: {pos, look, fov, t})
        Value::Object(o) => o.iter_mut().filter(|(k, _)| k.as_str() == "pos" || PLACES.contains(&k.as_str())).for_each(|(_, x)| raise(x, by)),
        _ => {}
    }
}

/// Move a project up by `by` metres.
fn up(p: &mut Project, by: f32) {
    if let Some(t) = &mut p.terrain {
        t.lift += by;
    }
    if let Some(s) = sea(p) {
        p.extra.insert("sea_level".into(), Value::from((s + by) as f64));
    }
    p.roads.iter_mut().flat_map(|r| &mut r.nodes).for_each(|n| n.pos[1] += by);
    p.junctions.iter_mut().for_each(|j| j.pos[1] += by);
    for o in &mut p.objects {
        o.pos[1] += by;
        for (k, v) in o.more.iter_mut() {
            if PLACES.contains(&k.as_str()) {
                raise(v, by);
            }
        }
    }
}

/// Lift a map that goes below [`DEEPEST`] so that its lowest place lies 1 to 2 m
/// above it; how far. Any other map stays as it is, and so does a changed
/// copy of an installed track: most of it is that track's own files.
pub fn above_zero(p: &mut Project) -> Option<f32> {
    if p.from_track() {
        return None;
    }
    let low = lowest(p);
    if !(low < DEEPEST && low > -20_000.0) {
        return None;
    }
    let by = (1.0 - low).ceil();
    up(p, by);
    Some(by)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::Path;

    fn files(d: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(at).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                files(d, &p, out);
            } else {
                out.insert(p.strip_prefix(d).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&p).unwrap());
            }
        }
    }

    /// Shift the numbers of a map's files by hand, without the code above.
    fn write(from: &Path, to: &Path, by: f32) {
        let _ = std::fs::remove_dir_all(to);
        std::fs::create_dir_all(to).unwrap();
        // (heights to 1/8 m: moved by whole metres they stay exact)
        let q = |y: f64| Value::from(((y * 8.0).round() / 8.0 + by as f64) as f64);
        fn walk(v: &mut Value, key: &str, q: &dyn Fn(f64) -> Value) {
            match v {
                Value::Array(a) if a.len() >= 3 && a.iter().all(|x| x.is_number()) && key != "scale" && key != "stretch" && key != "color" => a[1] = q(a[1].as_f64().unwrap()),
                Value::Array(a) => a.iter_mut().for_each(|x| walk(x, key, q)),
                Value::Object(o) => o.iter_mut().for_each(|(k, x)| if k == "sea_level" { *x = q(x.as_f64().unwrap()) } else { let k = k.clone(); walk(x, &k, q) }),
                _ => {}
            }
        }
        let mut j: Value = serde_json::from_slice(&std::fs::read(from.join("map.json")).unwrap()).unwrap();
        walk(&mut j, "", &q);
        std::fs::write(to.join("map.json"), j.to_string()).unwrap();
        let h: Vec<u8> = std::fs::read(from.join("terrain.f32")).unwrap().chunks_exact(4).flat_map(|c| (q(f32::from_le_bytes(c.try_into().unwrap()) as f64).as_f64().unwrap() as f32).to_le_bytes()).collect();
        std::fs::write(to.join("terrain.f32"), h).unwrap();
        std::fs::copy(from.join("terrain.u8"), to.join("terrain.u8")).unwrap();
    }

    #[test]
    fn a_deep_pass_comes_out_as_one_drawn_higher() {
        deep_as_drawn_higher("touge", "deep_pass");
    }

    #[test]
    fn a_deep_coast_comes_out_as_one_drawn_higher() {
        deep_as_drawn_higher("island", "deep_coast");
    }

    /// A map once as drawn, once 78 m deep in the ground and once at the
    /// height it is lifted to from there: the last two give the same files.
    fn deep_as_drawn_higher(template: &str, id: &str) {
        let t = std::env::temp_dir().join(format!("aceconv_map_lift_{id}"));
        let _ = std::fs::remove_dir_all(&t);
        crate::map::templates::new(&t.join("as_drawn"), id, template, None).unwrap();
        // every kind of place there is
        let f = t.join("as_drawn").join("map.json");
        let mut j: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        let more: Vec<Value> = serde_json::from_str(r#"[
            {"id":"tv","kind":"tv_camera","pos":[10,40,20],"target":[0,31,5]}, {"id":"tv2","kind":"tv_camera","pos":[30,40,20],"target":"car"},
            {"id":"fly","kind":"flyover_camera","pos":[0,0,0],"keys":[{"pos":[0,60,0],"look":[0,30,20],"fov":35,"t":0},{"pos":[10,61,0],"look":[0,30,20],"fov":35,"t":5}]},
            {"id":"lamp","kind":"light","pos":[5,44,5],"look":[5,30,9],"color":[1,0.9,0.8]}, {"id":"snd","kind":"sound","pos":[3,33,3],"event":"event:/free_roam/forest","radius":90,"fade":true},
            {"id":"lake","kind":"water","pos":[-300,25,-300],"points":[[-340,25,-340],[-260,25,-340],[-260,25,-260],[-340,25,-260]],"holes":[[[-310,25,-310],[-290,25,-310],[-290,25,-290]]],"course":[[-300,25,-300]],"deep":1.5},
            {"id":"brook","kind":"stream","pos":[300,25,300],"points":[[200,26,200],[300,25,300],[380,24,300]],"width":3},
            {"id":"mark","kind":"marking","pos":[0,30,0],"points":[[0,30,0],[4,30,9]],"color":"red"},
            {"id":"moo","kind":"figure","pos":[8,41,8],"mesh":"content\\characters\\npc_characters\\Animated_various\\deer\\deer_lod0.mesh","scale":1},
            {"id":"sect","kind":"sector_line","pos":[0,30,0],"left":[-9,30,0],"right":[9,30,0],"order":1}]"#).unwrap();
        j["objects"].as_array_mut().unwrap().extend(more);
        std::fs::write(&f, j.to_string()).unwrap();

        write(&t.join("as_drawn"), &t.join("deep"), -78.0);
        let mut p = Project::read(&t.join("deep")).unwrap();
        let by = above_zero(&mut p).unwrap();
        assert!(by == by.floor() && lowest(&p) >= 1.0 && lowest(&p) < 2.0, "{by} {}", lowest(&p));
        assert_eq!(above_zero(&mut p), None);
        write(&t.join("as_drawn"), &t.join("hand"), by - 78.0);
        assert_eq!(above_zero(&mut Project::read(&t.join("hand")).unwrap()), None);

        let build = |d: &str| {
            let opt = crate::map::build::Options { content: Some(t.join("no game here")), quick: true, ..Default::default() };
            let r = crate::map::build::build_with(&t.join(d), &t.join(format!("out_{d}")), &opt, &|_, _| {}).unwrap();
            let mut m = BTreeMap::new();
            files(&r.dir, &r.dir, &mut m);
            (m, r.notes)
        };
        let ((deep, said), (hand, quiet)) = (build("deep"), build("hand"));
        assert!(said.iter().any(|n| n.contains("higher")) && !quiet.iter().any(|n| n.contains("higher")));
        assert_eq!(deep.keys().collect::<Vec<_>>(), hand.keys().collect::<Vec<_>>());
        // (all but the words about it)
        let other: Vec<&String> = deep.iter().filter(|(k, b)| hand[*k] != **b && !k.starts_with("ui/build_report") && k.as_str() != "ui/track_decl.json").map(|x| x.0).collect();
        assert!(other.is_empty() && deep.len() > 100, "{template}: {} of {} files differ: {:?}", other.len(), deep.len(), &other[..other.len().min(8)]);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn only_deep_maps_are_lifted() {
        let map = |y: f32| -> Project {
            serde_json::from_value(serde_json::json!({"roads": [{"id": "r", "nodes": [{"pos": [0, 5, 0]}, {"pos": [50, y, 0]}]}], "objects": [{"id": "s", "kind": "sound", "pos": [0, y, 0], "scale": [1, 2, 3]}]})).unwrap()
        };
        for y in [40.0f32, 0.5, -1.5, -9.0, -10.0] {
            assert_eq!(above_zero(&mut map(y)), None, "{y}");
        }
        let mut p = map(-10.5);
        assert_eq!(above_zero(&mut p), Some(12.0));
        assert_eq!((p.roads[0].nodes[0].pos[1], p.roads[0].nodes[1].pos[1], p.objects[0].pos[1]), (17.0, 1.5, 1.5));
        // a size is no place
        assert_eq!(p.objects[0].v3("scale"), Some([1.0, 2.0, 3.0]));
        // water: its bed does not count, it goes up too
        let mut p = map(-60.0);
        p.extra.insert("sea_level".into(), serde_json::json!(-70.0));
        assert_eq!(above_zero(&mut p), Some(71.0));
        assert_eq!(p.extra["sea_level"], 1.0);
        // most of a changed track is that track's own files
        let mut p = map(-60.0);
        p.base.kind = "track".into();
        assert_eq!(above_zero(&mut p), None);
    }
}
