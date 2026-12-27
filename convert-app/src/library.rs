//! Los coches de Assetto Corsa que se pueden convertir. Solo lee.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use serde_json::Value;

use crate::install::{Owner, owner};
use crate::runner::Runner;

/// Lo que Custom Shaders Patch escribe en un modelo cifrado, al principio o al final.
const MARK: &[u8] = b"__AC_SHADERS_PATCH_KN5ENC";
const BLOCK: usize = 64 * 1024;
/// Carpetas por consulta: Windows limita el largo de una orden.
const BATCH: usize = 200;

#[derive(Debug, Clone)]
pub struct Car {
    pub folder: String,
    pub dir: PathBuf,
    pub name: String,
    pub brand: String,
    pub detail: String,
    pub preview: Option<PathBuf>,
    /// Cifrado por su autor sin que el conversor pueda abrirlo.
    pub locked: bool,
    pub id: String,
    pub owner: Owner,
}

fn is_kn5(path: &Path) -> bool {
    path.extension().is_some_and(|x| x.eq_ignore_ascii_case("kn5"))
}

fn files(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
}

pub fn is_car(dir: &Path) -> bool {
    (dir.join("data.acd").is_file() || dir.join("data").is_dir()) && files(dir).any(|p| is_kn5(&p))
}

/// Una carpeta añadida puede ser un coche, traer coches dentro o ser un Assetto Corsa entero.
pub fn cars_in(dir: &Path) -> Vec<PathBuf> {
    if is_car(dir) {
        return vec![dir.to_owned()];
    }
    let mut found = Vec::new();
    for inside in files(dir).filter(|p| p.is_dir()) {
        if is_car(&inside) {
            found.push(inside);
        } else {
            let cars = inside.join("content").join("cars");
            let cars = if cars.is_dir() { cars } else { inside.join("cars") };
            found.extend(files(&cars).filter(|p| is_car(p)));
        }
    }
    found
}

fn encrypted(path: &Path) -> bool {
    let has = |b: &[u8]| b.windows(MARK.len()).any(|w| w == MARK);
    let Ok(mut file) = fs::File::open(path) else { return false };
    let mut block = Vec::with_capacity(BLOCK);
    let _ = file.by_ref().take(BLOCK as u64).read_to_end(&mut block);
    if has(&block) {
        return true;
    }
    block.clear();
    file.seek(SeekFrom::End(-(BLOCK as i64))).is_ok() && file.read_to_end(&mut block).is_ok() && has(&block)
}

/// Muchos ui_car.json llevan saltos de línea sin escapar o una coma de más.
fn ui(dir: &Path) -> HashMap<&'static str, String> {
    let bytes = fs::read(dir.join("ui").join("ui_car.json")).unwrap_or_default();
    let text: String = String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').replace(['\r', '\n', '\t'], " ");
    let json: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let by_hand = |key: &str| {
        let rest = &text[text.find(&format!("\"{key}\""))? + key.len() + 2..];
        let rest = rest.trim_start().strip_prefix(':')?.trim_start();
        match rest.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next().map(str::to_owned),
            None => Some(rest.chars().take_while(char::is_ascii_digit).collect()),
        }
    };
    let own = |v: &Value| v.as_str().map(str::to_owned).or_else(|| v.as_i64().map(|n| n.to_string()));
    ["name", "brand", "year", "bhp"]
        .into_iter()
        .filter_map(|k| Some((k, own(&json[k]).or_else(|| own(&json["specs"][k])).or_else(|| by_hand(k))?.trim().to_owned())))
        .filter(|(_, v)| !v.is_empty() && !v.starts_with('-'))
        .collect()
}

fn preview(dir: &Path) -> Option<PathBuf> {
    let mut skins: Vec<_> = files(&dir.join("skins")).collect();
    skins.sort();
    let badge = dir.join("ui").join("badge.png");
    skins.into_iter().map(|s| s.join("preview.jpg")).find(|p| p.is_file()).or_else(|| badge.is_file().then_some(badge))
}

fn read(dir: PathBuf, runner: &Runner) -> Car {
    let folder = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut ui = ui(&dir);
    let detail: Vec<String> = [ui.remove("year"), ui.remove("bhp")].into_iter().flatten().collect();
    let marked = files(&dir).any(|p| is_kn5(&p) && encrypted(&p));
    // Marcado no es perdido: el conversor sabe abrir muchos.
    let locked = marked && matches!(runner.ask(&["car-lock", &dir.to_string_lossy()]), Ok((1, ..)));
    Car {
        name: ui.remove("name").unwrap_or_else(|| folder.clone()),
        brand: ui.remove("brand").unwrap_or_default(),
        detail: detail.join(" · "),
        preview: preview(&dir),
        locked,
        id: String::new(),
        owner: Owner::Nobody,
        folder,
        dir,
    }
}

pub fn scan(runner: &Runner, extra: &[PathBuf]) -> Result<Vec<Car>, String> {
    let installed = runner.places.cars.as_deref().map(|d| files(d).filter(|p| is_car(p)).collect::<Vec<_>>()).unwrap_or_default();
    let mut dirs: Vec<PathBuf> = Vec::new();
    // El identificador sale del nombre de la carpeta: con dos iguales manda la primera.
    let mut seen = std::collections::HashSet::new();
    for dir in installed.into_iter().chain(extra.iter().flat_map(|d| cars_in(d))) {
        if seen.insert(dir.file_name().unwrap_or_default().to_string_lossy().to_lowercase()) {
            dirs.push(dir);
        }
    }
    let mut cars: Vec<Car> = dirs.into_par_iter().map(|d| read(d, runner)).collect();
    let mut ids = HashMap::new();
    for batch in cars.chunks(BATCH) {
        let args: Vec<&str> = std::iter::once("car-id").chain(batch.iter().map(|c| c.folder.as_str())).collect();
        let (code, out, error) = runner.ask(&args).map_err(|e| format!("No pude abrir el conversor: {e}"))?;
        if code != 0 {
            return Err(error.lines().last().unwrap_or("el conversor no respondió").trim_start_matches("error: ").to_owned());
        }
        ids.extend(out.lines().filter_map(|l| l.split_once('\t')).map(|(f, id)| (f.to_owned(), id.trim().to_owned())));
    }
    let mods = runner.places.mods();
    for car in &mut cars {
        car.id = ids.remove(&car.folder).unwrap_or_default();
        car.owner = owner(&mods, &car.id, &car.folder);
    }
    cars.sort_by_cached_key(|c| (c.brand.to_lowercase(), c.name.to_lowercase()));
    Ok(cars)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ac-a-evo-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn broken_ui_json_still_gives_a_name() {
        let dir = temp("ui");
        fs::create_dir_all(dir.join("ui")).unwrap();
        fs::write(dir.join("ui/ui_car.json"), "{\"name\": \"BMW M3\",\n \"year\": 1990,\n \"description\": \"a\nb\", }").unwrap();
        let ui = ui(&dir);
        assert_eq!((ui["name"].as_str(), ui["year"].as_str()), ("BMW M3", "1990"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_mark_is_found_at_either_end() {
        let dir = temp("marca");
        for (name, front, back) in [("a", 0, 200_000), ("b", 200_000, 0), ("c", 0, 0)] {
            fs::write(dir.join(name), [vec![1; front], MARK.to_vec(), vec![2; back]].concat()).unwrap();
            assert!(encrypted(&dir.join(name)), "{name}");
        }
        fs::write(dir.join("d"), vec![3; 200_000]).unwrap();
        assert!(!encrypted(&dir.join("d")));
        fs::remove_dir_all(dir).unwrap();
    }
}
