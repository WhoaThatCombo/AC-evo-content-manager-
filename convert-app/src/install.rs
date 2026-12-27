//! Del trabajo a la carpeta de mods del juego, y de vuelta.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::runner::Runner;
use crate::system::{self, Places};

const CAMERAS: [&str; 2] = ["CarCameras.carcamerausersettings", "CarMirrors.carmirrorsusersettings"];
/// Lo que se deja siempre libre en el disco.
const SPARE: u64 = 1 << 30;

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// ¿Quién ocupa un identificador en la carpeta de mods?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Nobody,
    /// Una conversión anterior del mismo coche.
    Same,
    Other,
}

pub fn owner(mods: &Path, id: &str, folder: &str) -> Owner {
    if !mods.join(format!("{id}.kspkg")).is_file() {
        return Owner::Nobody;
    }
    let source = fs::read(mods.join(format!("{id}.json"))).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let source = source.as_ref().and_then(|v| v["cars"][0]["aceconv_source"].as_str());
    if source.is_some_and(|s| s.eq_ignore_ascii_case(folder)) { Owner::Same } else { Owner::Other }
}

/// Falta de espacio, dicho en palabras.
pub fn room(dir: &Path, needed: u64) -> Result<(), String> {
    match system::free_space(dir) {
        Some(free) if free < needed + SPARE => {
            let gb = |b: u64| b as f64 / (1_u64 << 30) as f64;
            Err(format!("Faltan {:.1} GB libres en el disco de {}", gb(needed + SPARE - free), dir.display()))
        }
        _ => Ok(()),
    }
}

/// Pone el coche en el juego. Se copia al lado y se renombra, para que nunca haya un mod a medias.
/// Devuelve avisos que no impiden usarlo.
pub fn install(runner: &Runner, id: &str) -> Result<Vec<String>, String> {
    let mods = runner.places.mods();
    fs::create_dir_all(&mods).map_err(|e| format!("No pude crear {}: {e}", mods.display()))?;
    let files: Vec<PathBuf> =
        ["kspkg", "json"].map(|x| runner.places.work.join(format!("{id}.{x}"))).into_iter().filter(|p| p.is_file()).collect();
    if !files.iter().any(|p| p.extension().is_some_and(|x| x == "kspkg")) {
        return Err("El paquete convertido ya no está en la carpeta de trabajo".into());
    }
    room(&mods, files.iter().filter_map(|p| p.metadata().ok()).map(|m| m.len()).sum())?;
    let pairs: Vec<(PathBuf, PathBuf)> = files
        .iter()
        .filter_map(|p| p.file_name())
        .map(|n| (mods.join(format!("{}.nuevo.tmp", n.to_string_lossy())), mods.join(n)))
        .collect();
    let place = || -> Result<(), String> {
        for (from, (temp, _)) in files.iter().zip(&pairs) {
            fs::copy(from, temp).map_err(|e| format!("No pude copiar a {}: {e}", mods.display()))?;
        }
        for (temp, to) in &pairs {
            fs::rename(temp, to).map_err(|e| format!("No pude reemplazar {}: {e}. Cierra el juego e inténtalo otra vez", to.display()))?;
        }
        Ok(())
    };
    let placed = place();
    for (temp, _) in &pairs {
        let _ = fs::remove_file(temp);
    }
    placed?;
    // Ya está en el juego: guardar otra copia solo gastaría disco.
    files.iter().for_each(|p| drop(fs::remove_file(p)));
    Ok(reset_cameras(runner, id).err().into_iter().collect())
}

/// El juego recuerda cámaras y espejos por coche y los pondría encima de los nuevos.
fn reset_cameras(runner: &Runner, id: &str) -> Result<(), String> {
    let ace = &runner.places.ace;
    let saved: Vec<_> = CAMERAS.iter().filter(|f| ace.join(f).is_file()).collect();
    if saved.is_empty() {
        return Ok(());
    }
    let backup = runner.places.work.join("copias").join(now().to_string());
    let copy = |f: &&str| fs::copy(ace.join(f), backup.join(f)).map(drop);
    fs::create_dir_all(&backup)
        .and_then(|()| saved.into_iter().try_for_each(copy))
        .map_err(|e| format!("No reinicié las cámaras guardadas porque no pude copiarlas antes: {e}"))?;
    match runner.ask(&["reset-car-settings", id, "--dir", &ace.to_string_lossy()]) {
        Ok((0, ..)) => Ok(()),
        Ok((_, _, error)) => Err(format!("Cámaras guardadas sin reiniciar: {}", error.trim())),
        Err(e) => Err(format!("Cámaras guardadas sin reiniciar: {e}")),
    }
}

/// Quita del juego una conversión, y solo si lo es de ese coche.
pub fn remove(places: &Places, id: &str, folder: &str) -> Result<(), String> {
    let mods = places.mods();
    if owner(&mods, id, folder) != Owner::Same {
        return Err("Ese mod no es una conversión de este coche, así que no lo toco".into());
    }
    // Primero el paquete: si el juego lo tiene abierto, no queda a medias.
    for ext in ["kspkg", "json"] {
        let path = mods.join(format!("{id}.{ext}"));
        fs::remove_file(&path).map_err(|e| format!("No pude borrar {}: {e}. ¿Está el juego abierto?", path.display()))?;
    }
    Ok(())
}
