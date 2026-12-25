//! One of the game's own tracks as the base of a new one.
//!
//! Nothing of the game is changed, and little of it is copied: a scene names
//! its meshes, materials and textures by their whole path, so the new track's
//! scenes go on naming the ones in the game's package. Copied under the new
//! name are the scenes themselves, the `.track`, the AI lines and the other
//! small files a track has by convention (the game looks for them beside the
//! scene). Very big containers (grass: up to 40 MB) stay where they are too,
//! unless something in them changes.
//!
//! The layouts are the game's own rows of `system\track_containers.table`:
//! they list more than the files' names tell (marshals, light panels, rolling
//! starts, a Hotlap row).

use anyhow::{anyhow, Result};
use std::collections::{BTreeMap, BTreeSet};

use crate::io::kspkg::{Entry, Pkg};
use crate::io::pb::{Msg, Val};
use crate::track::declare::LayoutDecl;

/// Containers above this stay in the game's package.
const BIG: usize = 3 << 20;

pub struct Stock {
    /// the folder under `content\tracks\`
    pub folder: String,
    /// the name in the game's menus
    pub name: String,
    /// the main scene and the `.track`, within the folder
    pub scene: String,
    pub track: String,
    pub nation: String,
    pub continent: String,
}

/// The game's own circuits: what the package had when it was shipped, not
/// what tools put into its tables since (those name folders it has not got).
pub fn list(pkg: &Pkg) -> Vec<Stock> {
    let have: BTreeSet<String> = pkg.entries.iter().filter_map(|e| { let p = e.path.to_lowercase(); let r = p.strip_prefix("content\\tracks\\")?; let (f, rest) = r.split_once('\\')?; (rest.ends_with(".scene") && !rest.contains('\\')).then(|| f.to_string()) }).collect();
    let Some(t) = pkg.find("system\\tracks.table").and_then(|e| pkg.read(e).ok()).and_then(|b| Msg::parse(&b).ok()).and_then(|t| t.sub(2)) else { return Vec::new() };
    t.subs(3).iter().filter_map(|l| l.sub(2)).filter_map(|d| {
        let folder = d.str(3)?.to_lowercase().strip_prefix("content\\tracks\\")?.to_string();
        if folder.contains('\\') || !have.contains(&folder) {
            return None;
        }
        let within = |p: Option<String>, ext: &str| p.and_then(|p| p.rsplit('\\').next().map(String::from)).filter(|p| !p.is_empty()).unwrap_or_else(|| format!("{folder}.{ext}"));
        Some(Stock { name: d.str(1).unwrap_or_default(), scene: within(d.str(4), "scene"), track: within(d.str(8), "track"), nation: d.str(5).unwrap_or_default(), continent: d.str(13).unwrap_or_default(), folder })
    }).collect()
}

pub fn find(pkg: &Pkg, folder: &str) -> Option<Stock> {
    list(pkg).into_iter().find(|s| s.folder.eq_ignore_ascii_case(folder))
}

impl Stock {
    pub fn prefix(&self) -> String {
        format!("content\\tracks\\{}\\", self.folder)
    }

    /// The files that go into the new track, by their path in the folder.
    pub fn files<'a>(&self, pkg: &'a Pkg) -> Vec<(String, &'a Entry)> {
        let pre = self.prefix();
        let mut v: Vec<(String, &Entry)> = pkg.entries.iter().filter(|e| e.path.len() > pre.len() && e.path.is_char_boundary(pre.len()) && e.path[..pre.len()].eq_ignore_ascii_case(&pre)).filter_map(|e| {
            let rel = e.path[pre.len()..].to_string();
            let low = rel.to_lowercase();
            let ext = low.rsplit('\\').next().unwrap_or("").rsplit_once('.')?.1.to_string();
            let main = low == self.scene.to_lowercase();
            // (sessions name the game's own track, and its laps are its own)
            let stays = matches!(ext.as_str(), "mesh" | "material" | "texture" | "texturemips" | "seasondefinition" | "sessiondefinition" | "sessionconfiguration")
                || (ext == "scene" && !main && (e.size > BIG || !low.starts_with("containers\\") || e.size == 0));
            (!stays && e.size > 0).then_some((rel, e))
        }).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    /// The layouts as the game's own table has them. `path`: a path of the
    /// game's to the new track's.
    pub fn layouts(&self, pkg: &Pkg, path: &dyn Fn(&str) -> String) -> Result<Vec<LayoutDecl>> {
        let t = pkg.find("system\\track_containers.table").ok_or_else(|| anyhow!("the game's list of layouts is missing"))?;
        let rows: Vec<Msg> = Msg::parse(&pkg.read(t)?)?.sub(2).map(|t| t.subs(3)).unwrap_or_default().iter().filter_map(|l| l.sub(8)).filter(|d| d.str(10).as_deref() == Some(self.name.as_str())).collect();
        let mut names: Vec<String> = Vec::new();
        for r in &rows {
            let n = r.str(14).unwrap_or_default();
            if !names.contains(&n) {
                names.push(n);
            }
        }
        let pre = format!("{}containers\\", self.prefix());
        let stem = |p: &str| -> Option<String> { let l = p.to_lowercase(); l.strip_prefix(&pre).and_then(|x| x.strip_suffix(".scene")).filter(|x| !x.contains('\\')).map(|_| p[pre.len()..p.len() - 6].to_string()) };
        let paths = |r: &Msg| -> Vec<String> { r.all(11).filter_map(|v| if let Val::Bytes(b) = v { Some(String::from_utf8_lossy(b).into_owned()) } else { None }).collect() };
        // what cars start from is told by what is in a container: cota's grid is
        // `grid_spawns`, its pits are `pit_spawns`
        let mut known: BTreeMap<String, BTreeMap<u64, usize>> = BTreeMap::new();
        let mut spawns = |s: &str| known.entry(s.to_lowercase()).or_insert_with(|| pkg.find(&format!("{pre}{s}.scene")).and_then(|e| pkg.read(e).ok()).filter(|b| b.len() < BIG).map(|b| crate::validate::decl::spawn_types(&b)).unwrap_or_default()).clone();
        let mut out = Vec::new();
        for n in names {
            let mut mine: Vec<Msg> = rows.iter().filter(|r| r.str(14).unwrap_or_default() == n).cloned().collect();
            // Race, Time Attack, Hotstint, No Game Mode, then the others
            let order = |r: &Msg| [5u32, 6, 7, 15].iter().position(|f| r.varint(*f) == Some(1)).unwrap_or(4);
            mine.sort_by_key(order);
            let mut d = LayoutDecl { name: n, length_m: mine.iter().find_map(|r| r.varint(8)).unwrap_or(0) as u32, ..Default::default() };
            for r in &mine {
                for s in paths(r).iter().filter_map(|p| stem(p)) {
                    let l = s.to_lowercase();
                    let types = if l.contains("rolling") { Default::default() } else { spawns(&s) };
                    let has = |t: u64| types.contains_key(&t);
                    let one = if l.starts_with("layout") {
                        if d.layout_container.is_empty() { d.layout_container = s; continue }
                        None
                    } else if l.starts_with("timelines") {
                        Some(&mut d.timelines)
                    } else if !types.is_empty() && l.contains("hot") {
                        Some(&mut d.hotlap)
                    } else if has(4) || has(5) {
                        Some(&mut d.pits)
                    } else if has(3) {
                        Some(&mut d.grid)
                    } else {
                        None
                    };
                    match one {
                        Some(o) if o.as_deref().map_or(true, |x| x.eq_ignore_ascii_case(&s)) => *o = Some(s),
                        _ if l.starts_with("tv") => if !d.tv.contains(&s) { d.tv.push(s) },
                        _ => if !d.extra.contains(&s) { d.extra.push(s) },
                    }
                }
            }
            if d.layout_container.is_empty() {
                // (mount_panorama's is `track_layout`)
                let Some(i) = d.extra.iter().position(|s| s.to_lowercase().contains("layout")) else { continue };
                d.layout_container = d.extra.remove(i);
            }
            if let Some(f) = mine.iter().find_map(|r| r.sub(18).filter(|f| f.f32(4).is_some())) {
                let (lo, k) = ([f.f32(2).unwrap_or(0.0), f.f32(3).unwrap_or(0.0)], f.f32(4).unwrap_or(1000.0));
                d.bounds = (lo, [lo[0] + k - f.f32(5).unwrap_or(0.0), lo[1] + k - f.f32(6).unwrap_or(0.0)]);
            }
            for r in &mut mine {
                let list = paths(r);
                r.remove(11);
                let at = r.fields.iter().rposition(|f| f.num < 11).map_or(0, |i| i + 1);
                for (i, p) in list.iter().enumerate() {
                    r.fields.insert(at + i, crate::io::pb::Field { num: 11, val: Val::Bytes(path(p).into_bytes()) });
                }
                // (Kunos's own records of the layout are not this one's)
                r.remove(21);
            }
            d.was = d.stems();
            d.given = mine;
            out.push(d);
        }
        Ok(out)
    }
}
