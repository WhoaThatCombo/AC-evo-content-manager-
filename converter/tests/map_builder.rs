//! The map builder end to end on the example projects (examples/maps): a new
//! map passes the validator, a base track with nothing changed comes out
//! equivalent, changes land where they should. Needs the game's files;
//! skipped without them.

use aceconv::io::pb::{Msg, Val};
use aceconv::map;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn example(n: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join("maps").join(n)
}

fn files(d: &Path) -> BTreeMap<String, Vec<u8>> {
    aceconv::slim::read_dir(d).unwrap().into_iter().map(|(k, v)| (k.replace('/', "\\"), v)).collect()
}

fn names(scene: &[u8]) -> Vec<(String, String)> {
    Msg::parse(scene).unwrap().subs(2).iter().map(|e| (e.str(1).unwrap_or_default(), match e.get(3) { Some(Val::Bytes(b)) => String::from_utf8_lossy(b).into_owned(), _ => String::new() })).collect()
}

#[test]
fn new_map_then_changed() {
    let content = aceconv::io::gamedir::evo_content();
    if !content.is_file() {
        eprintln!("skipped: no game files");
        return;
    }
    let game = aceconv::validate::Game::open(&content).unwrap();
    let out = std::env::temp_dir().join("aceconv_map_builder_test");
    let _ = std::fs::remove_dir_all(&out);
    let check = |b: &map::Built| {
        let r = aceconv::validate::track(&b.dir, &b.id, &game).unwrap();
        assert!(r.errors.is_empty(), "{}: {:#?}", b.id, r.errors);
    };
    // ---- a new map
    let a = map::build(&example("small_circuit"), &out, |_, _| {}).unwrap();
    check(&a);
    let fa = files(&a.dir);
    let d: serde_json::Value = serde_json::from_slice(&fa["ui\\track_decl.json"]).unwrap();
    assert_eq!((d["track_id"].as_str(), d["display_name"].as_str()), (Some("hollow_park"), Some(a.name.as_str())));
    assert!(fa.contains_key("ui\\free_roam.json"));
    // ---- the same track as a base, nothing changed
    let opt = map::Options { content: None, tracks: Some(out.clone()), ..Default::default() };
    let p = out.join("_same");
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(p.join("map.json"), r#"{"format":"acecm-map","version":1,"id":"hollow_same_x","name":"Hollow Same","base":{"kind":"track","folder":"hollow_park"},"layout":{"id":"full"}}"#).unwrap();
    let b = map::build_with(&p, &out, &opt, &|_, _| {}).unwrap();
    check(&b);
    let fb = files(&b.dir);
    let back = |s: &str| s.replace("hollow_same_x", "hollow_park");
    let keys: Vec<String> = fb.keys().filter(|k| !k.starts_with("ui\\")).map(|k| back(k)).collect();
    assert_eq!(keys, fa.keys().filter(|k| !k.starts_with("ui\\")).cloned().collect::<Vec<_>>());
    for (k, v) in fb.iter().filter(|(k, _)| !k.starts_with("ui\\")) {
        let was = &fa[&back(k)];
        if k.ends_with(".scene") {
            assert_eq!(names(v), names(was), "{k}");
        } else {
            // the same bytes but for the track's own name
            let now = aceconv::donor::rename_content(k, v, &[("hollow_same_x", "hollow_park")]);
            assert!(&now == was, "{k} differs");
        }
    }
    // ---- and changed
    let c = map::build_with(&example("change_a_track"), &out, &opt, &|_, _| {}).unwrap();
    check(&c);
    let fc = files(&c.dir);
    let grid = |f: &BTreeMap<String, Vec<u8>>| names(&f["containers\\spawnpoints_grid_full.scene"]);
    // one place moved, one added
    assert_eq!(grid(&fc).len(), grid(&fa).len() + 1);
    assert!(names(&fc["containers\\decor_props.scene"]).len() > names(&fa["containers\\decor_props.scene"]).len());
    assert!(!names(&fc["containers\\decor_props.scene"]).iter().any(|n| n.0.contains("footbridge")));
    assert!(fc.contains_key("containers\\tv2_cameras_map.scene") && fc.contains_key("containers\\camera_sequence_practice_map.scene"));
    // the base is as it was
    assert!(files(&a.dir) == fa);
    let _ = std::fs::remove_dir_all(&out);
}
