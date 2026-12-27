//! La cola de principio a fin en carpetas temporales. Este mismo ejecutable hace de conversor cuando
//! la app lo lanza (por eso no usa el arnés de pruebas); el nombre de cada coche decide cómo se porta.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use ac_a_evo::cli::CHILD;
use ac_a_evo::engine::{Engine, Item, State, Want};
use ac_a_evo::install::{self, Owner, owner};
use ac_a_evo::library;
use ac_a_evo::runner::Runner;
use ac_a_evo::store;
use ac_a_evo::system::Places;

fn fake(args: &[String]) -> i32 {
    match args[1].as_str() {
        "car-id" => args[2..].iter().for_each(|f| println!("{f}\tks_{f}_prueba")),
        "car-lock" => return 1,
        "car" => {
            let (source, out, id) = (Path::new(&args[2]), Path::new(&args[3]), &args[5]);
            let folder = source.file_name().unwrap().to_string_lossy().into_owned();
            fs::write(out.join(format!("{id}.kspkg.part")), "medio").unwrap();
            match folder.as_str() {
                "lento" => std::thread::sleep(Duration::from_secs(60)),
                "roto" => {
                    eprintln!("error: el modelo no tiene ruedas");
                    return 1;
                }
                _ => {}
            }
            fs::rename(out.join(format!("{id}.kspkg.part")), out.join(format!("{id}.kspkg"))).unwrap();
            fs::write(out.join(format!("{id}.json")), format!("{{\"cars\":[{{\"aceconv_source\":\"{folder}\"}}]}}")).unwrap();
            if folder == "vacio" {
                println!("note: geometry: no interior parts - placeholder interior");
            }
            println!("note: geometry: exterior 9 tris (LODs 1/1/1/1), interior 7 tris (LODs 1/1/1/1)");
        }
        "check-car" if args[2].contains("ks_malo") => return 2,
        "interior" => println!("Interior: hay piezas de habitáculo, pero no cuelgan de COCKPIT_HR"),
        _ => {}
    }
    0
}

fn until(engine: &Engine, what: &str, done: impl Fn(&[Item]) -> bool) -> Vec<Item> {
    let start = Instant::now();
    loop {
        let items = engine.snapshot().items;
        if done(&items) {
            return items;
        }
        let states: Vec<_> = items.iter().map(|i| (&i.want.folder, i.state)).collect();
        assert!(start.elapsed().as_secs() < 30, "{what}: {states:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if std::env::var_os(CHILD).is_some() {
        std::process::exit(fake(&args));
    }
    let root = std::env::temp_dir().join(format!("ac a evo ñ ({})", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let cars = root.join("ac").join("content").join("cars");
    for name in ["bueno", "vacio", "roto", "malo", "lento", "cerrado"] {
        fs::create_dir_all(cars.join(name).join("ui")).unwrap();
        fs::write(cars.join(name).join("data.acd"), "x").unwrap();
        fs::write(cars.join(name).join("a.kn5"), if name == "cerrado" { "__AC_SHADERS_PATCH_KN5ENC" } else { "x" }).unwrap();
        fs::write(cars.join(name).join("ui/ui_car.json"), format!("{{\"name\":\"Coche {name}\"}}")).unwrap();
    }
    fs::create_dir_all(cars.join("no_es_un_coche")).unwrap();
    fs::write(root.join("content.kspkg"), "x").unwrap();
    let data = root.join("datos");
    let places =
        Places { content: Some(root.join("content.kspkg")), cars: Some(cars.clone()), ace: root.join("ACE"), work: data.join("trabajo") };
    let runner = Runner { exe: std::env::current_exe().unwrap(), places: places.clone() };
    let mods = places.mods();

    let list = library::scan(&runner, &[]).unwrap();
    assert_eq!(list.len(), 6);
    assert_eq!(list.iter().filter(|c| c.locked).map(|c| c.folder.as_str()).collect::<Vec<_>>(), ["cerrado"]);
    let want = |name: &str| {
        let car = list.iter().find(|c| c.folder == name).unwrap();
        Want { folder: car.folder.clone(), name: car.name.clone(), dir: car.dir.clone(), id: car.id.clone() }
    };

    // Uno detrás de otro, y los que fallan no detienen a los demás.
    let engine = Engine::spawn(&data, || {});
    engine.configure(runner.clone(), true);
    assert_eq!(engine.add(["roto", "malo", "vacio", "bueno"].map(want).into()), 4);
    let items = until(&engine, "cola", |i| i.iter().all(|i| i.state.ended()));
    let states: Vec<_> = items.iter().map(|i| i.state).collect();
    assert_eq!(states, [State::Failed, State::Failed, State::Done, State::Done]);
    assert_eq!(items[0].error, "el modelo no tiene ruedas");
    assert_eq!((items[2].interior, items[3].interior), (Some(0), Some(7)));
    assert!(items[2].log.lock().unwrap().iter().any(|l| l.contains("COCKPIT_HR")));
    assert_eq!(owner(&mods, "ks_bueno_prueba", "bueno"), Owner::Same);
    assert_eq!(owner(&mods, "ks_bueno_prueba", "otro"), Owner::Other);
    assert_eq!(owner(&mods, "ks_malo_prueba", "malo"), Owner::Nobody);
    let left = || fs::read_dir(&places.work).unwrap().flatten().filter(|e| e.path().is_file()).count();
    assert_eq!(left(), 0, "no queda nada en la carpeta de trabajo");
    assert!(store::history(&data)["bueno"].ok && !store::history(&data)["roto"].ok);

    // Parar el que está en marcha deja seguir al siguiente; repetir uno que espera no lo duplica.
    engine.clear();
    engine.add(vec![want("lento"), want("bueno")]);
    assert_eq!(engine.add(vec![want("bueno")]), 0);
    let part = places.work.join("ks_lento_prueba.kspkg.part");
    until(&engine, "arranque", |_| part.is_file());
    engine.remove(engine.snapshot().items[0].n);
    let items = until(&engine, "parar uno", |i| i.iter().all(|i| i.state.ended()));
    assert_eq!(items.iter().map(|i| i.state).collect::<Vec<_>>(), [State::Stopped, State::Done]);
    assert_eq!(left(), 0);

    // Parar todo vacía lo que espera.
    engine.clear();
    engine.add(vec![want("lento"), want("bueno"), want("vacio")]);
    until(&engine, "arranque", |_| part.is_file());
    engine.stop_all();
    let items = until(&engine, "parar todo", |i| i.iter().all(|i| i.state.ended()));
    assert_eq!(items.len(), 1);

    // Solo se borra lo que es una conversión de ese coche.
    fs::write(mods.join("ks_ajeno.kspkg"), "x").unwrap();
    assert!(install::remove(&places, "ks_ajeno", "ajeno").is_err());
    assert!(mods.join("ks_ajeno.kspkg").is_file());
    install::remove(&places, "ks_bueno_prueba", "bueno").unwrap();
    assert!(!mods.join("ks_bueno_prueba.kspkg").exists());

    // Cerrar la app con uno en marcha lo para y no espera a que termine.
    engine.clear();
    engine.add(vec![want("lento")]);
    until(&engine, "arranque", |_| part.is_file());
    let start = Instant::now();
    drop(engine);
    assert!(start.elapsed().as_secs() < 5);
    fs::remove_dir_all(&root).unwrap();
    println!("cola: bien");
}
