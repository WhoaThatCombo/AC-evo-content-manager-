//! The Convert page's jobs end to end, against temporary folders and a
//! stand-in converter: this same binary, which acts as `aceconv` when it is
//! started with one of its commands (hence no test harness). FAKE picks how
//! the stand-in behaves.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use acecm::{convert, convertclean, convertqueue, converttrack};
use serde_json::{json, Value};

const ID: &str = "ks_my_test_car_1";

fn fake(a: &[String]) -> i32 {
    let mode = std::env::var("FAKE").unwrap_or_default();
    let is = |m: &str| mode == m;
    match a[1].as_str() {
        "car" => {
            let (src, out, id) = (Path::new(&a[2]), Path::new(&a[3]), &a[5]);
            assert!(src.join("data.acd").is_file(), "{src:?}");
            std::fs::write(out.join(format!("{id}.kspkg.part")), b"half").unwrap();
            if is("slow") {
                std::fs::write(out.join("started"), std::process::id().to_string()).unwrap();
                std::thread::sleep(Duration::from_secs(60));
            }
            if is("full") {
                eprintln!("error: write x: There is not enough space on the disk. (os error 112)");
                return 1;
            }
            if is("bytes") {
                std::io::stderr().write_all(b"driver: \xff\xfe\n").unwrap();
                for i in 0..20_000 {
                    eprintln!("line {i} after the bad bytes");
                }
            }
            std::fs::rename(out.join(format!("{id}.kspkg.part")), out.join(format!("{id}.kspkg"))).unwrap();
            std::fs::write(out.join(format!("{id}.json")), b"{\"cars\":[]}").unwrap();
            println!("note: done");
        }
        "check-car" | "check-track" => {
            if is("slowcheck") {
                std::thread::sleep(Duration::from_secs(60));
            }
            println!("{}: 1 files, 0 references, 0 errors, 3 warnings", a[2]);
        }
        "track" => {
            let out = Path::new(&a[3]).join(&a[5]);
            if out.exists() && !out.join("ui").join("track_decl.json").is_file() {
                eprintln!("error: {} exists and was not written by aceconv", out.display());
                return 1;
            }
            std::fs::create_dir_all(out.join("containers")).unwrap();
            std::fs::create_dir_all(out.join("ui")).unwrap();
            if is("slow") {
                std::fs::write(Path::new(&a[3]).join("started"), b"").unwrap();
                std::thread::sleep(Duration::from_secs(60));
            }
            std::fs::write(out.join("ui").join("track_decl.json"), b"{}").unwrap();
        }
        "car-id" | "track-id" => a[2..].iter().for_each(|f| println!("{f}\t{}", if a[1] == "car-id" { ID } else { "test_trk" })),
        "revisions" => println!("cars\t1\t1000\tfirst\ncars\t2\t2000\tsecond\ntracks\t1\t2000\tflat grass"),
        "reset-car-settings" => println!("removed {} in {}", a[2], a[4]),
        _ => return 1,
    }
    0
}

fn wait() -> Value {
    let t = Instant::now();
    loop {
        let s = convert::status();
        if s["state"] != "running" {
            return s;
        }
        assert!(t.elapsed().as_secs() < 30, "still running: {s}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_file(p: &Path) {
    let t = Instant::now();
    while !p.is_file() {
        assert!(t.elapsed().as_secs() < 20, "{p:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn last(folder: &str) -> Value {
    convert::cars()["cars"].as_array().unwrap().iter().find(|c| c["folder"] == folder).unwrap()["last"].clone()
}

fn listed(folder: &str) -> bool {
    convert::cars()["cars"].as_array().unwrap().iter().any(|c| c["folder"] == folder)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.get(1).is_some_and(|c| ["car", "track", "check-car", "check-track", "car-id", "track-id", "revisions", "reset-car-settings", "legacy-id", "car-lock"].contains(&c.as_str())) {
        std::process::exit(fake(&a));
    }
    // started by the last check below: convert, and be killed meanwhile
    if std::env::var_os("FLOW_ORPHAN").is_some() {
        println!("{}", convert::start(&json!({"car": "my càr & co", "id": ID, "overwrite": true})));
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    // a path with spaces, brackets and non-ASCII letters throughout
    let base = std::env::var("ACECM_TEST_DIR").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    let root = base.join(format!("acecm flow é ({})", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (data, ac1, out, client, server, ace) = (root.join("data"), root.join("ac 1"), root.join("wörk"), root.join("mods"), root.join("srv"), root.join("moved ACE"));
    for d in [&data, &out, &client, &server, &ace] {
        std::fs::create_dir_all(d).unwrap();
    }
    let car = "my càr & co";
    let cdir = ac1.join("content").join("cars").join(car);
    std::fs::create_dir_all(&cdir).unwrap();
    std::fs::write(cdir.join("data.acd"), b"x").unwrap();
    std::fs::write(cdir.join("car.kn5"), b"x").unwrap();
    let tdir = ac1.join("content").join("tracks").join("trk").join("data");
    std::fs::create_dir_all(&tdir).unwrap();
    std::fs::write(tdir.join("surfaces.ini"), b"x").unwrap();
    std::fs::write(root.join("content.kspkg"), b"not an archive").unwrap();
    std::fs::write(ace.join("CarCameras.carcamerausersettings"), b"").unwrap();
    std::fs::write(data.join("config.json"), json!({"client_mods_dir": client, "mods_dir": server, "ace_dir": ace,
        "convert": {"ac1_root": ac1, "out_dir": out}}).to_string()).unwrap();
    std::env::set_var("ACECM_DATA", &data);
    std::env::set_var("ACECM_ROOT", &data);
    std::env::set_var("ACECM_ACECONV", std::env::current_exe().unwrap());
    std::env::set_var("ACECM_CLIENT_KSPKG", root.join("content.kspkg"));
    let kspkg = client.join(format!("{ID}.kspkg"));
    let go = |mode: &str, extra: Value| {
        std::env::set_var("FAKE", mode);
        let mut b = json!({"car": car, "id": ID});
        b.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let r = convert::start(&b);
        assert_eq!(r["ok"], true, "{r}");
    };

    // a plain conversion; the same id in capitals is the same file, not an earlier one
    go("", json!({"replace": [ID.to_uppercase()]}));
    let s = wait();
    assert_eq!(s["state"], "done", "{s}");
    assert_eq!(s["result"]["check"]["warnings"], 3);
    assert!(kspkg.is_file() && client.join(format!("{ID}.json")).is_file());
    if s["result"]["settings_reset"]["backup"].is_string() {
        // (not with the game running) the folder that was backed up is the one reset
        assert!(s["result"]["settings_reset"]["removed"][0].as_str().unwrap().ends_with("moved ACE"), "{s}");
    }
    assert_eq!(last(car)["installed"].as_array().unwrap().len(), 1);

    // which version made what is in the game: the number, or before it was
    // kept the date
    let entry = |key: &str, f: &dyn Fn(&mut serde_json::Map<String, Value>)| {
        let p = data.join("convert_history.json");
        let mut h: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        f(h[key].as_object_mut().unwrap());
        std::fs::write(&p, h.to_string()).unwrap();
    };
    let older = || last(car)["older"].clone();
    assert_eq!((&last(car)["rev"], older()), (&json!(2), Value::Null));
    for (at, want) in [(500, json!(["first", "second"])), (1500, json!(["second"])), (2000, Value::Null)] {
        entry(car, &|e| { e.remove("rev"); e.insert("at".into(), json!(at)); });
        assert_eq!(older()["what"], want, "{at}");
    }
    // trying again and failing: still the old one, and said to have been tried
    entry(car, &|e| { e.insert("at".into(), json!(1500)); });
    assert_eq!(older()["tried"], false);
    go("full", json!({}));
    wait();
    assert_eq!(older(), json!({"what": ["second"], "tried": true}), "{}", last(car));
    go("", json!({}));
    wait();
    assert_eq!(older(), Value::Null);

    // a failure says the converter's reason, leaves no half package, and the
    // installed car stays "in the game"
    go("full", json!({}));
    let s = wait();
    assert_eq!(s["state"], "error");
    assert_eq!(s["result"]["error"], "write x: There is not enough space on the disk. (os error 112)");
    assert!(!out.join(format!("{ID}.kspkg.part")).exists());
    let l = last(car);
    assert_eq!((l["ok"].as_bool(), l["installed"].as_array().unwrap().len()), (Some(false), 1));

    // output that is not UTF-8 neither ends the run nor hides what follows
    go("bytes", json!({}));
    let s = wait();
    assert_eq!(s["state"], "done", "{}", s["result"]);
    assert!(s["lines"].as_array().unwrap().iter().any(|l| l == "! line 19999 after the bad bytes"));

    // a target that cannot be written: the earlier conversion stays there
    std::fs::write(client.join("old_one.kspkg"), b"old").unwrap();
    std::fs::remove_file(&kspkg).unwrap();
    std::fs::create_dir(&kspkg).unwrap();
    go("", json!({"replace": ["old_one"]}));
    let s = wait();
    assert_eq!(s["result"]["installed"], json!([]), "{s}");
    assert!(client.join("old_one.kspkg").is_file());
    // (it stayed as it was, so its number stays too)
    assert_eq!(last(car)["rev"], 2);
    assert!(std::fs::read_dir(&client).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".tmp")));
    std::fs::remove_dir(&kspkg).unwrap();
    // and goes once the new one is in, kept in _replaced
    go("", json!({"replace": ["old_one"]}));
    assert_eq!(wait()["state"], "done");
    assert!(kspkg.is_file() && !client.join("old_one.kspkg").exists());
    assert!(std::fs::read_dir(out.join("_replaced")).unwrap().flatten().any(|e| e.path().join("old_one.kspkg").is_file()));

    // Stop: before the process exists, while it runs, and during the check
    std::fs::remove_file(&kspkg).unwrap();
    for (mode, delay) in [("slow", 0), ("slow", 1), ("slowcheck", 1500)] {
        let _ = std::fs::remove_file(out.join("started"));
        go(mode, json!({}));
        if mode == "slow" && delay > 0 {
            wait_file(&out.join("started"));
        }
        std::thread::sleep(Duration::from_millis(if mode == "slowcheck" { delay } else { 0 }));
        let t = Instant::now();
        assert_eq!(convert::cancel()["ok"], true);
        let s = wait();
        assert_eq!((s["state"].as_str(), s["result"]["error"].as_str()), (Some("cancelled"), Some("cancelled")), "{mode}: {s}");
        assert!(t.elapsed().as_secs() < 10);
        assert!(!kspkg.exists() && !out.join(format!("{ID}.kspkg.part")).exists());
    }

    // a stopped track converts again (its half-made folder is cleared)
    std::env::set_var("FAKE", "slow");
    let _ = std::fs::remove_file(out.join("started"));
    let b = json!({"track": "trk", "id": "test_trk", "install": false});
    assert_eq!(converttrack::start(&b)["ok"], true);
    wait_file(&out.join("started"));
    convert::cancel();
    assert_eq!(wait()["state"], "cancelled");
    assert!(!out.join("test_trk").exists());
    std::env::set_var("FAKE", "");
    assert_eq!(converttrack::start(&b)["ok"], true);
    let s = wait();
    assert_eq!(s["state"], "done", "{s}");
    let t = converttrack::tracks();
    assert_eq!((&t["tracks"][0]["last"]["built"], &t["tracks"][0]["last"]["installed"]), (&json!(true), &json!([])), "{t}");

    // an installed one of before: its layouts are known from its own record
    let there = PathBuf::from(acecm::trackimport::tracks_dir()).join("test_trk").join("ui");
    assert!(there.starts_with(&root), "{there:?}");
    std::fs::create_dir_all(&there).unwrap();
    std::fs::write(there.join("track_decl.json"), json!({"layouts": [{"ac1_layout": "gp"}, {"ac1_layout": ""}]}).to_string()).unwrap();
    let of = || converttrack::tracks()["tracks"][0]["last"].clone();
    assert_eq!(of()["older"], Value::Null);
    entry("track:trk", &|e| { e.remove("rev"); e.insert("at".into(), json!(1999)); });
    assert_eq!((of()["older"]["what"].clone(), of()["layouts"].clone()), (json!(["flat grass"]), json!(["gp"])));
    std::fs::remove_dir_all(there.parent().unwrap()).unwrap();

    // settings: quotes from "Copy as path" go, a relative folder is refused
    let q = convert::save_settings(&json!({"out_dir": format!("\"{}\"", out.display())}));
    assert_eq!(q["settings"]["out_dir"].as_str(), out.to_str(), "{q}");
    assert_eq!(convert::save_settings(&json!({"out_dir": "converted"}))["ok"], false);

    // two archives that differ only after the first dot do not share a folder,
    // and a broken one leaves the earlier import alone
    let zip = |stage: &Path, name: &str, folder: &str| {
        let mut z = zip::ZipWriter::new(std::fs::File::create(stage.join(name)).unwrap());
        for f in ["data.acd", "m.kn5"] {
            z.start_file(format!("{folder}/{f}"), zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b"x").unwrap();
        }
        z.finish().unwrap();
    };
    let stage = data.join("drop").join("0123456789ab");
    std::fs::create_dir_all(&stage).unwrap();
    zip(&stage, "v1.2 one.zip", "car_one");
    zip(&stage, "v1.2 two.zip", car);
    // (packed by 7-Zip: car_seven/data.acd + m.kn5)
    std::fs::write(stage.join("v1.2 three.7z"), include_bytes!("car.7z")).unwrap();
    std::fs::write(stage.join("four.rar"), b"Rar!").unwrap();
    let r = convert::import_dropped("0123456789ab");
    assert_eq!(r["cars"].as_array().unwrap().len(), 3, "{r}");
    assert!(listed("car_one") && listed("car_seven"));
    assert!(r["error"].as_str().unwrap().contains(".rar can't be opened"), "{r}");
    // the installed copy wins the list, and the answer says so
    assert!(r["error"].as_str().unwrap().contains("that copy is the one converted"), "{r}");
    std::fs::create_dir_all(&stage).unwrap();
    std::fs::write(stage.join("v1.2 one.zip"), b"PK broken").unwrap();
    assert_eq!(convert::import_dropped("0123456789ab")["ok"], false);
    assert!(listed("car_one"));

    // removal is read from the folder, not the history
    go("", json!({}));
    wait();
    assert_eq!(last(car)["installed"].as_array().unwrap().len(), 1);
    std::fs::remove_file(&kspkg).unwrap();
    assert_eq!(last(car)["installed"], json!([]));

    // an id another conversion or another mod has: asked first, then replaced
    let car2 = ac1.join("content").join("cars").join("second");
    std::fs::create_dir_all(&car2).unwrap();
    std::fs::write(car2.join("data.acd"), b"x").unwrap();
    std::fs::write(car2.join("car.kn5"), b"x").unwrap();
    let r = convert::start(&json!({"car": "second", "id": ID}));
    assert_eq!((r["ok"].as_bool(), r["confirm"].as_str()), (Some(false), Some("overwrite")), "{r}");
    assert!(r["error"].as_str().unwrap().contains(car), "{r}");
    assert_eq!(convert::start(&json!({"car": "second", "id": ID, "overwrite": true}))["ok"], true);
    assert_eq!(wait()["state"], "done");
    // it is "second"'s now, so it asks the other way round
    assert_eq!(convert::start(&json!({"car": "second", "id": ID}))["ok"], true);
    wait();
    assert_eq!(convert::start(&json!({"car": car, "id": ID}))["confirm"], "overwrite");
    std::fs::write(client.join("ks_somebody_elses.kspkg"), b"x").unwrap();
    assert_eq!(convert::start(&json!({"car": car, "id": "ks_somebody_elses"}))["confirm"], "overwrite");
    let r = converttrack::start(&json!({"track": "trk", "id": "test_trk", "install": false}));
    assert_eq!(r["ok"], true, "its own track: {r}");
    wait();

    // an original that is gone is named, not offered
    entry("second", &|e| { e.insert("rev".into(), json!(1)); });
    assert_eq!(last("second")["older"]["what"], json!(["second"]));
    std::fs::rename(&car2, root.join("away")).unwrap();
    assert_eq!(convert::cars()["lost"], json!(["second"]));
    std::fs::rename(root.join("away"), &car2).unwrap();
    assert_eq!(convert::cars()["lost"], json!([]));

    // the queue: one after another, a failure does not hold the rest
    let queue = || convert::status()["queue"].as_array().unwrap().clone();
    let states = || queue().iter().map(|i| i["state"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let drained = || {
        let t = Instant::now();
        while convertqueue::active() {
            assert!(t.elapsed().as_secs() < 40, "{:?}", queue());
            std::thread::sleep(Duration::from_millis(20));
        }
        states()
    };
    for name in ["third", "fourth"] {
        let d = ac1.join("content").join("cars").join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("data.acd"), b"x").unwrap();
        std::fs::write(d.join("car.kn5"), b"x").unwrap();
    }
    let (a, b, c) = (json!({"car": "fourth", "id": "ks_queue_fourth_1"}), json!({"car": "no such car", "id": "ks_queue_missing_1"}), json!({"car": "third", "id": "ks_queue_third_1"}));
    std::env::set_var("FAKE", "");
    let r = convertqueue::edit(&json!({"op": "add", "items": [a, b, c, {"track": "trk", "id": "test_trk", "install": false}]}));
    assert_eq!((r["ok"].as_bool(), r["added"].as_u64()), (Some(true), Some(4)), "{r}");
    assert_eq!(drained(), ["done", "error", "done", "done"], "{:?}", queue());
    assert!(queue()[1]["error"].as_str().unwrap().contains("not found"), "{:?}", queue());
    assert!(client.join("ks_queue_fourth_1.kspkg").is_file() && client.join("ks_queue_third_1.kspkg").is_file());
    // what is queued already, or under an id another one there has, is refused; an id in use is asked about
    std::env::set_var("FAKE", "slow");
    let _ = std::fs::remove_file(out.join("started"));
    let r = convertqueue::edit(&json!({"op": "add", "items": [a, a, {"car": "third", "id": "ks_queue_fourth_1", "overwrite": true}, {"car": "third", "id": "ks_somebody_elses"}, c]}));
    assert_eq!((r["added"].as_u64(), r["refused"].as_array().unwrap().len()), (Some(2), 3), "{r}");
    assert_eq!(r["refused"][2]["confirm"], "overwrite", "{r}");
    wait_file(&out.join("started"));
    assert_eq!(states(), ["error", "done", "running", "waiting"], "{:?}", queue());
    // Stop ends this one only: the next goes on
    std::fs::remove_file(out.join("started")).unwrap();
    assert_eq!(convert::cancel()["ok"], true);
    wait_file(&out.join("started"));
    assert_eq!(states()[2..], ["cancelled", "running"]);
    assert_eq!(convertclean::cleanup(&json!({"what": ["replaced"]}))["ok"], false);
    // stopping the queue: what waits goes, what runs is stopped
    convertqueue::edit(&json!({"op": "add", "items": [{"car": car, "id": "ks_queue_first_1"}]}));
    assert_eq!(convertqueue::edit(&json!({"op": "stop"}))["ok"], true);
    assert_eq!(drained()[2..], ["cancelled", "cancelled"]);
    // one of them again, after a conversion that was started by itself
    std::env::set_var("FAKE", "slow");
    let _ = std::fs::remove_file(out.join("started"));
    assert_eq!(convert::start(&json!({"car": car, "id": "ks_queue_first_1"}))["ok"], true);
    wait_file(&out.join("started"));
    convertqueue::edit(&json!({"op": "retry", "n": queue()[3]["n"]}));
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(states()[3], "waiting");
    std::env::set_var("FAKE", "");
    convert::cancel();
    assert_eq!(drained()[3], "done");
    convertqueue::edit(&json!({"op": "clear"}));
    assert!(queue().is_empty());
    // a failed one is not tried again while another one has its id
    convertqueue::edit(&json!({"op": "add", "items": [{"car": "no such car", "name": "A name", "id": "ks_queue_fourth_1", "overwrite": true}]}));
    assert_eq!(drained(), ["error"]);
    assert_eq!(queue()[0]["name"], "A name");
    std::env::set_var("FAKE", "slow");
    let _ = std::fs::remove_file(out.join("started"));
    convertqueue::edit(&json!({"op": "add", "items": [a]}));
    wait_file(&out.join("started"));
    let b = convertqueue::brief();
    assert_eq!((b["running"].as_bool(), b["name"].as_str(), b["failed"].as_u64()), (Some(true), Some("fourth"), Some(1)), "{b}");
    assert_eq!(convertqueue::edit(&json!({"op": "retry", "n": queue()[0]["n"]}))["ok"], false);
    convertqueue::edit(&json!({"op": "stop"}));
    assert_eq!(drained(), ["error", "cancelled"]);
    std::env::set_var("FAKE", "");
    convertqueue::edit(&json!({"op": "clear"}));
    for id in ["ks_queue_fourth_1", "ks_queue_third_1"] {
        assert_eq!(convert::uninstall(&json!({"id": id}))["ok"], true);
        std::fs::remove_file(out.join(format!("{id}.kspkg"))).unwrap();
        std::fs::remove_file(out.join(format!("{id}.json"))).unwrap();
    }

    // old files: measured, and only what was picked and is ours goes
    let bytes = |k: &str| convertclean::leftovers()["groups"].as_array().unwrap().iter().find(|g| g["key"] == k).unwrap()["count"].as_u64().unwrap();
    std::fs::write(out.join("ks_not_from_acecm.kspkg"), b"x").unwrap();
    std::fs::create_dir_all(out.join("_replaced").join("my notes")).unwrap();
    assert_eq!((bytes("packages"), bytes("replaced"), bytes("uninstalled"), bytes("sources")), (1, 1, 1, 3));
    assert_eq!(convertclean::cleanup(&json!({"what": []}))["ok"], false);
    let r = convertclean::cleanup(&json!({"what": ["packages", "replaced"]}));
    assert!(r["ok"] == true && r["freed"].as_u64().unwrap() > 0, "{r}");
    assert_eq!((bytes("packages"), bytes("replaced"), bytes("uninstalled"), bytes("sources")), (0, 0, 1, 3));
    assert!(kspkg.is_file() && out.join("ks_not_from_acecm.kspkg").is_file() && out.join("_replaced").join("my notes").is_dir());
    convertclean::cleanup(&json!({"what": ["uninstalled", "sources"]}));
    assert_eq!((bytes("uninstalled"), bytes("sources")), (0, 0));
    assert!(cdir.is_dir() && !out.join("test_trk").exists());
    // a work folder that is the mods folder: its packages are the installed ones
    convert::save_settings(&json!({"out_dir": client}));
    assert_eq!(bytes("packages"), 0);
    convert::save_settings(&json!({"out_dir": out}));
    // not during a conversion
    let _ = std::fs::remove_file(out.join("started"));
    std::env::set_var("FAKE", "slow");
    assert_eq!(convert::start(&json!({"car": "second", "id": ID}))["ok"], true);
    assert_eq!(convertclean::cleanup(&json!({"what": ["replaced"]}))["ok"], false);
    convert::cancel();
    wait();

    // a converter does not outlive us (its job object closes with the process)
    {
        std::env::set_var("FAKE", "slow");
        let _ = std::fs::remove_file(out.join("started"));
        let mut c = std::process::Command::new(std::env::current_exe().unwrap()).env("FLOW_ORPHAN", "1").spawn().unwrap();
        wait_file(&out.join("started"));
        std::thread::sleep(Duration::from_millis(200));
        let pid: u32 = std::fs::read_to_string(out.join("started")).unwrap().parse().unwrap();
        assert!(acecm::procs::alive(pid));
        c.kill().unwrap();
        let _ = c.wait();
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!acecm::procs::alive(pid), "the converter outlived ACECM");
    }
    let _ = std::fs::remove_dir_all(&root);
    println!("convert flow: ok");
}
