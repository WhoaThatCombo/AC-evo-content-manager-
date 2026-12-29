//! The game's own settings files - ported from the read side of
//! acecm/settings.py (state, discover, read, backups, export_bundle).
//! Files under Saved Games\ACE are raw protobuf whose EXTENSION is the
//! message name (video.videosettings -> VideoSettings).
//! Writing / importing / restoring stay in the backend for now.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use prost_reflect::SerializeOptions;
use serde_json::{json, Map, Value};

use crate::{config, detect, procs, protos};

const FEATURED: &[(&str, &str)] = &[
    ("input_settings.inputsettings", "Force feedback & steering"),
    ("video.videosettings", "Graphics & display"),
    ("audio.audiosettings", "Audio"),
    ("input_devices.inputdeviceconfiguration", "Controller bindings"),
    ("input_keyboard.keyboardinputconfiguration", "Keyboard bindings"),
    ("vr.videosettings", "VR"),
];

pub fn settings_dir() -> String {
    let cfg = config::load();
    let a = config::get_str(&cfg, "ace_dir");
    if !a.is_empty() {
        return a;
    }
    let d = detect::find("ace_dir", false);
    if !d.is_empty() {
        return d;
    }
    // the known-folder Saved Games (moved or redirected), not %USERPROFILE%
    Path::new(&detect::saved_games()).join("ACE").to_string_lossy().into_owned()
}

/// lowercase top-level message name -> real name.
fn index() -> HashMap<String, String> {
    let mut out = HashMap::new();
    for m in protos::pool().all_messages() {
        if m.parent_message().is_none() {
            out.entry(m.name().to_lowercase()).or_insert_with(|| m.name().to_string());
        }
    }
    out
}

fn message_for(idx: &HashMap<String, String>, path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    // os.path.splitext: the extension after the last dot (not a leading one)
    let ext = match name.rfind('.') {
        Some(i) if name[..i].chars().any(|c| c != '.') => &name[i + 1..],
        _ => "",
    };
    let ext = ext.to_lowercase();
    // (the one file whose message is not called like its extension)
    let ext = if ext == "audiosettings" && idx.contains_key("audiosettingsdata") { "audiosettingsdata".into() } else { ext };
    idx.get(&ext).cloned()
}

pub fn state() -> Value {
    json!({"dir": settings_dir(), "game_running": procs::game_running()})
}

/// (file, size) under `dir`. ⚠ Size and type come from the directory
/// listing itself (free on Windows): a metadata() call per file opened each
/// one, and the settings folder holds thousands - most of the page's load.
fn walk(dir: &Path, root: &Path, out: &mut Vec<(PathBuf, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let ft = e.file_type().ok();
        let is_dir = ft.map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            // ⚠ PRUNE mods/ (the multi-GB library), logs and crashdumps
            if dir == root {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if n == "logs" || n == "crashdumps" || n == "mods" {
                    continue;
                }
            }
            walk(&p, root, out);
        } else if ft.map(|t| t.is_file()).unwrap_or(false) {
            out.push((p, e.metadata().map(|m| m.len()).unwrap_or(0)));
        } else if p.is_file() {
            // a symlink: follow it, as os.walk + isfile did
            out.push((p.clone(), std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0)));
        }
    }
}

/// Every settings file we can decode, featured ones first.
pub fn discover() -> Value {
    let d = settings_dir();
    let root = Path::new(&d);
    if !root.is_dir() {
        return json!({"dir": d, "files": [], "error": "settings folder not found"});
    }
    let idx = index();
    let mut paths = vec![];
    walk(root, root, &mut paths);
    let mut found: BTreeMap<String, Value> = BTreeMap::new();
    for (p, size) in paths {
        let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
        let msg = message_for(&idx, &p);
        let decodable = msg.as_deref().map(protos::has).unwrap_or(false);
        found.insert(rel.clone(), json!({"file": rel, "message": msg, "size": size, "decodable": decodable}));
    }
    let mut order = vec![];
    for (name, label) in FEATURED {
        if let Some(mut v) = found.remove(*name) {
            v["label"] = json!(label);
            order.push(v);
        }
    }
    order.extend(found.into_values());
    let n = order.iter().filter(|f| f["decodable"] == true).count();
    json!({"dir": d, "files": order, "decodable": n})
}

/// A file under the settings folder, or None if the path walks out.
fn safe_path(rel: &str) -> Option<PathBuf> {
    let rel = rel.replace('\\', "/");
    let parts: Vec<&str> = rel.trim_start_matches('/').split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    if parts.is_empty() || parts.contains(&"..") {
        return None;
    }
    let root = PathBuf::from(settings_dir());
    if root.as_os_str().is_empty() {
        return None;
    }
    let mut p = root.clone();
    for part in parts {
        let c = Path::new(part);
        if c.components().any(|x| !matches!(x, Component::Normal(_))) {
            return None;
        }
        p.push(part);
    }
    p.starts_with(&root).then_some(p)
}

/// Decode one settings file to plain JSON (proto3 JSON mapping, snake_case
/// names, every field printed - as json_format.MessageToDict did).
pub fn read(rel: &str) -> Value {
    let Some(path) = safe_path(rel).filter(|p| p.is_file()) else {
        return json!({"ok": false, "error": "not found"});
    };
    let idx = index();
    let msg = message_for(&idx, &path);
    let Some(name) = msg.clone().filter(|m| protos::has(m)) else {
        return json!({"ok": false, "error": format!("no schema for '{rel}'"), "message": msg});
    };
    let raw = match std::fs::read(&path) {
        Ok(r) => r,
        Err(e) => return json!({"ok": false, "error": format!("cannot parse: {e}")}),
    };
    let m = match protos::decode(&name, &raw) {
        Ok(m) => m,
        Err(e) => return json!({"ok": false, "error": format!("cannot parse: {e}")}),
    };
    let opts = SerializeOptions::new().use_proto_field_name(true).skip_default_fields(false);
    let mut ser = serde_json::Serializer::new(vec![]);
    let values = match m.serialize_with_options(&mut ser, &opts) {
        Ok(()) => serde_json::from_slice::<Value>(&ser.into_inner()).unwrap_or(Value::Null),
        Err(e) => return json!({"ok": false, "error": format!("cannot parse: {e}")}),
    };
    let mut kinds = Map::new();
    kinds_of(&prost_reflect::ReflectMessage::descriptor(&m), &values, "", &mut kinds);
    json!({"ok": true, "file": rel, "message": name, "values": values, "kinds": kinds})
}

/// What the schema says of each value there is, by its path: the choices of
/// an enum in order, or "whole" for a number without decimals.
fn kinds_of(d: &prost_reflect::MessageDescriptor, v: &Value, at: &str, out: &mut Map<String, Value>) {
    fn one(k: &prost_reflect::Kind, v: &Value, at: String, out: &mut Map<String, Value>) {
        use prost_reflect::Kind;
        match k {
            Kind::Message(m) => kinds_of(m, v, &at, out),
            Kind::Enum(e) => { out.insert(at, e.values().map(|x| json!(x.name())).collect()); }
            Kind::Float | Kind::Double | Kind::Bool | Kind::String | Kind::Bytes => {}
            _ => { out.insert(at, json!("whole")); }
        }
    }
    let Some(o) = v.as_object() else { return };
    for (name, x) in o {
        let Some(f) = d.get_field_by_name(name) else { continue };
        let here = if at.is_empty() { name.clone() } else { format!("{at}.{name}") };
        match (f.kind(), x) {
            (prost_reflect::Kind::Message(m), Value::Object(e)) if f.is_map() => {
                let k = m.map_entry_value_field().kind();
                e.iter().for_each(|(n, x)| one(&k, x, format!("{here}.{n}"), out));
            }
            (k, Value::Array(l)) => l.iter().enumerate().for_each(|(i, x)| one(&k, x, format!("{here}.{i}"), out)),
            (k, x) => one(&k, x, here, out),
        }
    }
}

/// Every timestamped copy we have taken of one settings file.
pub fn backups(rel: &str) -> Value {
    let Some(path) = safe_path(rel) else {
        return json!({"ok": false, "file": rel, "backups": []});
    };
    let (d, base) = (path.parent().map(Path::to_path_buf).unwrap_or_default(),
                     path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let mut names: Vec<String> = std::fs::read_dir(&d).map(|rd| {
        rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
    }).unwrap_or_default();
    names.sort();
    names.reverse();
    let mut out = vec![];
    for f in names {
        if f.starts_with(&format!("{base}.")) && (f.ends_with(".bak") || f.ends_with(".bak_acecm")) {
            let m = std::fs::metadata(d.join(&f)).ok();
            out.push(json!({
                "name": f,
                "size": m.as_ref().map(|m| m.len()).unwrap_or(0),
                "mtime": m.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs()).unwrap_or(0),
            }));
        }
    }
    json!({"ok": true, "file": rel, "backups": out})
}

fn game_running() -> bool {
    crate::procs::game_running()
}

fn stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

/// `<file>.<stamp>.bak`, never an existing one: two edits in one second
/// overwrote the first backup (restore_backup even overwrote the backup it
/// was about to restore).
pub(crate) fn history_path(path: &Path) -> PathBuf {
    let st = stamp();
    let mut p = PathBuf::from(format!("{}.{st}.bak", path.display()));
    let mut n = 2;
    while p.exists() {
        p = PathBuf::from(format!("{}.{st}-{n}.bak", path.display()));
        n += 1;
    }
    p
}

/// Encode JSON back into the settings file, with a backup (the first one
/// kept as .bak_acecm, every edit also timestamped).
pub fn write(rel: &str, values: &Value) -> Value {
    use prost::Message;
    let Some(path) = safe_path(rel) else { return json!({"ok": false, "error": "bad settings path"}) };
    let idx = index();
    let Some(name) = message_for(&idx, &path).filter(|m| protos::has(m)) else {
        return json!({"ok": false, "error": "no schema"});
    };
    if game_running() {
        return json!({"ok": false, "error": "close the game first - it rewrites these files on exit and would overwrite your changes"});
    }
    let Some(desc) = protos::find(&name) else { return json!({"ok": false, "error": "no schema"}) };
    let opts = prost_reflect::DeserializeOptions::new().deny_unknown_fields(true);
    let obj = match prost_reflect::DynamicMessage::deserialize_with_options(desc.clone(), values.clone(), &opts) {
        Ok(m) => m,
        Err(e) => return json!({"ok": false, "error": format!("invalid values: {e}")}),
    };
    let mut blob = obj.encode_to_vec();
    // ⚠ fields the file has but our schema does not know (a game update
    // ahead of it) are carried over, not dropped (top level)
    if let Some(old) = std::fs::read(&path).ok().and_then(|b| prost_reflect::DynamicMessage::decode(desc, b.as_slice()).ok()) {
        for f in old.unknown_fields() {
            f.encode(&mut blob);
        }
    }
    // ⚠ both backups BEFORE the write, and a failed one stops it (Python
    // raised here; ignoring it overwrote settings with no way back)
    let bak = PathBuf::from(format!("{}.bak_acecm", path.display()));
    let hist = history_path(&path);
    if path.exists() {
        if let Err(e) = crate::safefs::backup_once(&path, &bak).and_then(|_| crate::safefs::copy_atomic(&path, &hist)) {
            return json!({"ok": false, "error": format!("could not back the file up first ({e}) - nothing was changed")});
        }
    }
    if let Err(e) = crate::safefs::write_atomic(&path, &blob) {
        return json!({"ok": false, "error": e.to_string()});
    }
    let base = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    json!({"ok": true, "file": rel, "bytes": blob.len(), "backup": base(&bak), "history": base(&hist)})
}

pub const BUNDLE_KIND: &str = "acecm.gamesettings";

/// Decoded settings as one shareable JSON document (values, not bytes, so
/// it can be reviewed and re-encoded against the receiver's schema).
pub fn export_bundle(files: Option<&[String]>) -> Value {
    let mut picked = Map::new();
    let mut skipped = Map::new();
    for info in discover()["files"].as_array().cloned().unwrap_or_default() {
        let rel = info.get("file").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if let Some(f) = files {
            if !f.contains(&rel) {
                continue;
            }
        }
        if info.get("decodable") != Some(&json!(true)) {
            if files.is_some() {
                skipped.insert(rel, json!("no schema for this file"));
            }
            continue;
        }
        let r = read(&rel);
        if r.get("ok") == Some(&json!(true)) {
            picked.insert(rel, json!({"message": r["message"], "values": r["values"]}));
        } else {
            skipped.insert(rel, r.get("error").cloned().unwrap_or(json!("could not read")));
        }
    }
    json!({"kind": BUNDLE_KIND, "bundle_version": 1, "created": chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
           "acecm": env!("CARGO_PKG_VERSION"), "files": picked, "skipped": skipped,
           "note": "device bindings only make sense on identical hardware"})
}

fn is_device_file(rel: &str) -> bool {
    let low = rel.to_lowercase();
    low.contains("device") || low.contains("input_devices")
}

/// Apply a bundle from export_bundle; every file backed up first.
pub fn import_bundle(bundle: &Value, only: Option<&[String]>, include_devices: bool) -> Value {
    if bundle.get("kind").and_then(|v| v.as_str()) != Some(BUNDLE_KIND) {
        return json!({"ok": false, "error": "that is not an ACECM game-settings bundle"});
    }
    if game_running() {
        return json!({"ok": false, "error": "close the game first - it rewrites these files on exit and would overwrite whatever we import"});
    }
    let (mut applied, mut failed, mut skipped) = (Vec::new(), Map::new(), Map::new());
    for (rel, entry) in bundle.get("files").and_then(|v| v.as_object()).cloned().unwrap_or_default() {
        if let Some(o) = only {
            if !o.is_empty() && !o.contains(&rel) {
                continue;
            }
        }
        if is_device_file(&rel) && !include_devices {
            skipped.insert(rel, json!("device bindings are tied to specific hardware - tick 'include device bindings' to apply anyway"));
            continue;
        }
        // ⚠ re-encoded against THIS machine's schema
        let r = write(&rel, entry.get("values").filter(|v| !v.is_null()).unwrap_or(&json!({})));
        if r.get("ok") == Some(&json!(true)) {
            applied.push(rel);
        } else {
            failed.insert(rel, r.get("error").cloned().unwrap_or(Value::Null));
        }
    }
    json!({"ok": failed.is_empty(), "applied": applied, "failed": failed, "skipped": skipped})
}

/// Put a specific timestamped backup back (keeping the current state too).
pub fn restore_backup(rel: &str, name: &str) -> Value {
    let Some(path) = safe_path(rel) else { return json!({"ok": false, "error": "bad settings path"}) };
    let bn = Path::new(&name.replace('\\', "/")).file_name().map(|n| n.to_owned()).unwrap_or_default();
    let src = path.parent().map(|p| p.join(&bn)).unwrap_or_default();
    // ⚠ only a backup OF THIS file: any sibling name used to be accepted
    // (audio settings restored over video)
    let own = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let b = bn.to_string_lossy();
    let mine = b.starts_with(&format!("{own}.")) && (b.ends_with(".bak") || b.ends_with(".bak_acecm"));
    if bn.is_empty() || !mine || !src.is_file() {
        return json!({"ok": false, "error": "no such backup"});
    }
    if game_running() {
        return json!({"ok": false, "error": "close the game first"});
    }
    if path.exists() {
        if let Err(e) = crate::safefs::copy_atomic(&path, &history_path(&path)) {
            return json!({"ok": false, "error": format!("could not keep the current file first ({e})")});
        }
    }
    if let Err(e) = crate::safefs::copy_atomic(&src, &path) {
        return json!({"ok": false, "error": e.to_string()});
    }
    json!({"ok": true, "restored": rel, "from": bn.to_string_lossy()})
}

pub fn restore(rel: &str) -> Value {
    let Some(path) = safe_path(rel) else { return json!({"ok": false, "error": "bad settings path"}) };
    let bak = PathBuf::from(format!("{}.bak_acecm", path.display()));
    if !bak.is_file() {
        return json!({"ok": false, "error": "no ACECM backup for this file"});
    }
    if game_running() {
        return json!({"ok": false, "error": "close the game first"});
    }
    // keep the current state too, as restore_backup does
    if path.exists() {
        if let Err(e) = crate::safefs::copy_atomic(&path, &history_path(&path)) {
            return json!({"ok": false, "error": format!("could not keep the current file first ({e})")});
        }
    }
    if let Err(e) = crate::safefs::copy_atomic(&bak, &path) {
        return json!({"ok": false, "error": e.to_string()});
    }
    json!({"ok": true, "restored": rel})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_schema_says_of_each_value() {
        use prost_types::{field_descriptor_proto::{Label, Type}, *};
        let f = |n: &str, i: i32, t: Type, many: bool, of: &str| FieldDescriptorProto {
            name: Some(n.into()), number: Some(i), r#type: Some(t as i32), type_name: (!of.is_empty()).then(|| of.into()),
            label: Some(if many { Label::Repeated } else { Label::Optional } as i32), ..Default::default()
        };
        let m = |n: &str, field: Vec<FieldDescriptorProto>| DescriptorProto { name: Some(n.into()), field, ..Default::default() };
        let mut top = m("Top", vec![f("list", 1, Type::Message, true, ".Item"), f("cars", 2, Type::Message, true, ".Top.CarsEntry"), f("gain", 3, Type::Float, false, "")]);
        let mut entry = m("CarsEntry", vec![f("key", 1, Type::String, false, ""), f("value", 2, Type::Message, false, ".Item")]);
        entry.options = Some(MessageOptions { map_entry: Some(true), ..Default::default() });
        top.nested_type.push(entry);
        let value = |n: &str, i: i32| EnumValueDescriptorProto { name: Some(n.into()), number: Some(i), ..Default::default() };
        let file = FileDescriptorProto {
            name: Some("t.proto".into()), syntax: Some("proto3".into()),
            message_type: vec![m("Item", vec![f("n", 1, Type::Int32, false, ""), f("mode", 2, Type::Enum, false, ".Mode")]), top],
            enum_type: vec![EnumDescriptorProto { name: Some("Mode".into()), value: vec![value("Mode_Off", 0), value("Mode_On", 1)], ..Default::default() }],
            ..Default::default()
        };
        let pool = prost_reflect::DescriptorPool::from_file_descriptor_set(FileDescriptorSet { file: vec![file] }).unwrap();
        let mut out = Map::new();
        kinds_of(&pool.get_message_by_name("Top").unwrap(), &json!({"list": [{"n": 1, "mode": "Mode_On"}], "cars": {"ks_a": {"n": 2}}, "gain": 0.5}), "", &mut out);
        assert_eq!(serde_json::Value::Object(out), json!({"list.0.n": "whole", "list.0.mode": ["Mode_Off", "Mode_On"], "cars.ks_a.n": "whole"}));
    }

    #[test]
    fn the_sound_file_finds_its_message() {
        let idx = |names: &[&str]| names.iter().map(|n| (n.to_lowercase(), n.to_string())).collect::<HashMap<_, _>>();
        let of = |idx: &HashMap<String, String>, f: &str| message_for(idx, Path::new(f));
        let full = idx(&["AudioSettingsData", "VideoSettings"]);
        assert_eq!(of(&full, "audio.audiosettings").as_deref(), Some("AudioSettingsData"));
        assert_eq!(of(&full, "video.videosettings").as_deref(), Some("VideoSettings"));
        assert_eq!(of(&full, "notes.txt"), None);
        // a schema that names it like the rest keeps working
        assert_eq!(of(&idx(&["AudioSettings"]), "audio.audiosettings").as_deref(), Some("AudioSettings"));
    }
}
