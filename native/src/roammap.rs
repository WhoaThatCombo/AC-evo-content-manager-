//! The minimap of free roam on a custom map.
//!
//! The game's page always loads the picture of Eifel, whatever map it is on, and
//! so shows nothing elsewhere. Maps from the track editor bring their own
//! (<folder>.terrainchart); while the game is on such a map the page is told to
//! load that. Nothing on disk changes.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use crate::{gamesettings, gameui, logs, trackimport};

struct Log {
    path: PathBuf,
    at: u64,
    rest: Vec<u8>,
    folder: String,
    said: String,
}

/// The track folder of the last scene the log speaks of.
fn scene_in(text: &str) -> Option<String> {
    let mut found = None;
    for l in text.lines() {
        let Some((_, r)) = l.split_once(r"Loading Scene content\tracks\") else { continue };
        let f = r.split('\\').next().unwrap_or("").trim();
        // (the garage behind the menu is a scene too: tracks\interns\...)
        if !f.is_empty() && f.len() < 64 && f.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            found = Some(f.to_string());
        }
    }
    found
}

/// The track the running game is on, from its newest log, read on from where
/// the last call stopped.
fn track_now(state: &mut Option<Log>) -> Option<()> {
    let dir = Path::new(&gamesettings::settings_dir()).join("Logs");
    let newest = std::fs::read_dir(dir).ok()?.flatten().filter(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        n.starts_with("log-") && n.ends_with(".txt")
    }).filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).max_by_key(|x: &(SystemTime, PathBuf)| x.0)?.1;
    if state.as_ref().map_or(true, |l| l.path != newest) {
        *state = Some(Log { path: newest, at: 0, rest: vec![], folder: String::new(), said: String::new() });
    }
    let l = state.as_mut()?;
    let mut f = std::fs::File::open(&l.path).ok()?;
    f.seek(SeekFrom::Start(l.at)).ok()?;
    let mut b = std::mem::take(&mut l.rest);
    l.at += (&mut f).take(64 << 20).read_to_end(&mut b).ok()? as u64;
    let end = b.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
    l.rest = b.split_off(end);
    if let Some(s) = scene_in(&String::from_utf8_lossy(&b)) {
        l.folder = s;
    }
    Some(())
}

/// Called every few seconds while the game's HUD is up.
pub fn tick() {
    static STATE: Mutex<Option<Log>> = Mutex::new(None);
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if track_now(&mut g).is_none() {
        return;
    }
    let Some(l) = g.as_mut() else { return };
    if l.folder.is_empty() || l.folder == "eifel" {
        return;
    }
    let chart = Path::new(&trackimport::tracks_dir()).join(&l.folder).join(format!("{}.terrainchart", l.folder));
    if !chart.is_file() {
        return;
    }
    let r = gameui::minimap_chart(&format!("content/tracks/{0}/{0}.terrainchart", l.folder));
    if r == "set" && l.said != l.folder {
        l.said = l.folder.clone();
        logs::info(format!("free roam: the minimap shows {}", l.folder));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_track_is_in_the_log() {
        let t = "[t] [dataUtils] [info] Loading Scene content\\tracks\\interns\\track_garage\\track_garage.scene\n\
                 [t] [dataUtils] [info] Loading Scene content\\tracks\\spruce_pass\\spruce_pass.scene\n";
        assert_eq!(scene_in(t).as_deref(), Some("spruce_pass"));
        assert_eq!(scene_in("nothing here"), None);
    }
}
