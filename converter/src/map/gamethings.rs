//! The game's own things for a map: its tyre walls, fences, tents, trucks.
//! Nothing of them is copied: a map names one by its id ("game_..."), the
//! built track names the game's mesh. For the editor and for what cars hit
//! the shape is read, made light, from the installed game.

use std::collections::BTreeMap;
use std::sync::Mutex;

use anyhow::{bail, Result};
use rayon::prelude::*;
use serde_json::{json, Value};

use super::library::Lamp;
use super::meshout::{Buf, Level};
use super::props::{Shape, Stock};
use super::v::{self, V3};
use crate::io::kspkg::Pkg;
use crate::io::material::get_slot;
use crate::io::pb::{self, Msg};
use crate::stats::albedo;
use crate::track::textures::{lin, srgb};

/// Where the game keeps them.
pub const ROOT: &str = "content\\tracks\\common_assets\\meshes\\props\\";

/// A small picture: width, height, linear colours, whether each texel shows.
struct Small(usize, usize, Vec<([f32; 3], bool)>);

/// What a material looks like: its picture and what that is multiplied by.
struct Paint {
    pic: Option<std::sync::Arc<Small>>,
    k: [f32; 3],
}

/// Reads shapes out of the game's archive.
pub struct Reader<'a> {
    pkg: &'a Pkg,
    paints: Mutex<BTreeMap<String, Option<std::sync::Arc<Paint>>>>,
}

/// A mesh, light, with a colour for every triangle.
#[derive(Default)]
pub struct Light {
    pub buf: Buf,
    pub col: Vec<[u8; 3]>,
    /// of the full mesh
    pub lo: V3,
    pub hi: V3,
    /// the game stops drawing it here (0 = never)
    pub until: f32,
}

/// Triangles above which looks no longer count.
const MOST: usize = 3000;

/// Not something to see.
fn helper(material: &str) -> bool {
    let l = material.to_lowercase();
    let b = l.rsplit('\\').next().unwrap_or("").trim_end_matches(".material");
    l.contains("editor\\default") || b == "default" || b.contains("physics") || b.starts_with("dummy") || b.contains("invis") || b.starts_with("transparent") || b.contains("collision") || b.contains("collider")
}

impl<'a> Reader<'a> {
    pub fn new(pkg: &'a Pkg) -> Reader<'a> {
        Reader { pkg, paints: Mutex::default() }
    }

    fn file(&self, path: &str) -> Option<Vec<u8>> {
        self.pkg.read(self.pkg.find(path)?).ok()
    }

    fn small(&self, path: &str) -> Option<Small> {
        let h = self.file(path)?;
        let e = self.pkg.find(&format!("{path}mips"))?;
        let (raw, plain) = (self.pkg.raw(e)?, Pkg::is_plain(e));
        let page = |i: usize| -> Option<Vec<u8>> {
            // (the last page of a file may be short)
            let mut p = raw.get(i * 65536..((i + 1) * 65536).min(raw.len()))?.to_vec();
            if !plain {
                crate::io::kspkg::xor(&mut p);
            }
            p.resize(65536, 0);
            Some(p)
        };
        let (w, h, px, s) = albedo::texture_mip(&h, &page, 128)?;
        let c = |x: u8| if s { lin(x) } else { x as f32 / 255.0 };
        Some(Small(w as usize, h as usize, px.iter().map(|p| ([c(p[0]), c(p[1]), c(p[2])], p[3] >= 110)).collect()))
    }

    fn paint(&self, material: &str) -> Option<std::sync::Arc<Paint>> {
        let key = material.to_lowercase();
        if let Some(p) = self.paints.lock().unwrap().get(&key) {
            return p.clone();
        }
        let p = self.look(&key).map(std::sync::Arc::new);
        self.paints.lock().unwrap().insert(key, p.clone());
        p
    }

    fn look(&self, material: &str) -> Option<Paint> {
        let m = albedo::resolve(Msg::parse(&self.file(material)?).ok()?, &|p| self.file(p), 0);
        let shader = m.str(1).unwrap_or_default();
        if shader.contains("Glass") {
            return Some(Paint { pic: None, k: [0.05, 0.07, 0.08] });
        }
        if albedo::skipped(material, &shader, &m) {
            return None;
        }
        let pic = ["Base_BaseColorMap", "txDiffuse", "Base_BaseMap"].iter().filter_map(|s| get_slot(&m, s)).filter(|t| !t.to_lowercase().starts_with("editor\\")).find_map(|t| self.small(&t));
        let mean = |s: &Small| -> [f32; 3] {
            let on: Vec<&[f32; 3]> = s.2.iter().filter(|p| p.1).map(|p| &p.0).collect();
            [0, 1, 2].map(|k| on.iter().map(|p| p[k]).sum::<f32>() / on.len().max(1) as f32)
        };
        // (how bright the whole comes out, the shader's own tints with it)
        let whole = albedo::material_albedo(&m, &|t| self.small(t).map(|s| { let c = mean(&s); [c[0], c[1], c[2], 1.0] })).unwrap_or([0.35; 3]);
        Some(match pic {
            Some(s) => {
                let c = mean(&s);
                Paint { k: [0, 1, 2].map(|k| (whole[k] / c[k].max(0.004)).clamp(0.02, 4.0)), pic: Some(std::sync::Arc::new(s)) }
            }
            None => Paint { pic: None, k: whole },
        })
    }

    /// `path` with about `most` triangles.
    pub fn read(&self, path: &str, most: usize) -> Option<Light> {
        let top = Msg::parse(&self.file(path)?).ok()?;
        let v3 = |m: Option<Msg>| m.map(|m| [1, 2, 3].map(|k| m.f32(k).unwrap_or(0.0))).unwrap_or_default();
        let mut out = Light { until: top.f32(4).unwrap_or(0.0), ..Default::default() };
        let mut lods: Vec<Msg> = top.subs(5);
        // (levels made only to throw a shadow)
        lods.retain(|l| l.varint(10022).unwrap_or(0) == 0);
        let tris = |l: &Msg| l.subs(4).iter().filter(|s| !helper(&s.str(4).unwrap_or_default())).map(|s| s.varint(3).unwrap_or(0) as usize / 3).sum::<usize>();
        lods.retain(|l| tris(l) > 0);
        // the finest that is light enough, else the coarsest that is not
        // yet down to a card
        let k = lods.iter().position(|l| tris(l) <= most).filter(|k| tris(&lods[*k]) * 4 >= most || *k == 0).unwrap_or_else(|| lods.iter().rposition(|l| tris(l) > most).unwrap_or(0));
        let l = lods.get(k)?;
        let f = |n: u32| -> Vec<f32> { l.bytes(n).map(|b| b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()).unwrap_or_default() };
        let (pos, nrm, uv) = (f(5), f(6), f(7));
        let n = pos.len() / 3;
        let idx: Vec<u32> = l.bytes(11).map(pb::varints).unwrap_or_default().into_iter().map(|v| v as u32).collect();
        let whole = Buf {
            pos: pos.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
            nrm: (0..n).map(|i| nrm.get(i * 3..i * 3 + 3).map_or([0.0, 1.0, 0.0], |c| [c[0], c[1], c[2]])).collect(),
            uv: (0..n).map(|i| uv.get(i * 2..i * 2 + 2).map_or([0.0; 2], |c| [c[0], c[1]])).collect(),
            ..Default::default()
        };
        let all = tris(l);
        for s in l.subs(4) {
            let mat = s.str(4).unwrap_or_default();
            if helper(&mat) {
                continue;
            }
            let Some(p) = self.paint(&mat) else { continue };
            let from = s.varint(2).unwrap_or(0) as usize;
            let Some(part) = idx.get(from..from + s.varint(3).unwrap_or(0) as usize).filter(|p| p.iter().all(|i| (*i as usize) < n)) else { continue };
            let mut b = whole.compact(part);
            if all > most * 5 / 4 {
                let (k, n) = (most as f32 / all as f32, b.tris());
                b = b.simplify(k, 0.08);
                // (many loose pieces: only their outline is kept)
                let k = k.max(MOST as f32 / all as f32);
                if b.tris() as f32 > 1.3 * k * n as f32 + 8.0 {
                    b = b.rough(k);
                }
            }
            for t in b.idx.chunks_exact(3) {
                let c = match &p.pic {
                    None => p.k,
                    Some(s) => {
                        let mut sum = [0.0f32; 4];
                        // its middle and near its corners
                        for w in [[0.34, 0.33, 0.33], [0.7, 0.15, 0.15], [0.15, 0.7, 0.15], [0.15, 0.15, 0.7]] {
                            let q = [0, 1].map(|k| (0..3).map(|i| b.uv[t[i] as usize][k] * w[i]).sum::<f32>().rem_euclid(1.0));
                            let c = s.2[((q[1] * s.1 as f32) as usize).min(s.1 - 1) * s.0 + ((q[0] * s.0 as f32) as usize).min(s.0 - 1)];
                            let on = if c.1 { 1.0 } else { 0.01 };
                            (0..3).for_each(|k| sum[k] += c.0[k] * on);
                            sum[3] += on;
                        }
                        [0, 1, 2].map(|k| sum[k] / sum[3] * p.k[k])
                    }
                };
                out.col.push(c.map(|x| srgb(x.clamp(0.0, 1.0))));
            }
            out.buf.add(&b, |p| p, |n| n);
        }
        (out.lo, out.hi) = (v3(top.sub(6)), v3(top.sub(7)));
        if out.hi == out.lo {
            (out.lo, out.hi) = out.buf.bounds();
        }
        (!out.buf.is_empty()).then_some(out)
    }
}

/// What an id of the game's things begins with.
pub const PREFIX: &str = "game_";

/// One thing worth offering.
pub struct Thing {
    pub id: &'static str,
    pub name: &'static str,
    pub group: &'static str,
    /// under [`ROOT`], without the ending
    pub mesh: &'static str,
    /// how big the game's own tracks place it
    pub size: f32,
    /// turned by so much (quarters, in degrees) so that its front looks along
    /// +z; a piece of a row runs along z, its front to +x
    pub turn: f32,
    /// a piece of a row: how long it is, in the mesh's own size
    pub row: Option<f32>,
    /// a car drives through it
    pub soft: bool,
    /// it gives light (lumens)
    pub lamp: f32,
}

const fn t(id: &'static str, name: &'static str, group: &'static str, mesh: &'static str) -> Thing {
    Thing { id, name, group, mesh, size: 1.0, turn: 0.0, row: None, soft: false, lamp: 0.0 }
}

impl Thing {
    const fn row(mut self, turn: f32, step: f32) -> Thing {
        self.turn = turn;
        self.row = Some(step);
        self
    }
    const fn turn(mut self, turn: f32) -> Thing {
        self.turn = turn;
        self
    }
    const fn size(mut self, k: f32) -> Thing {
        self.size = k;
        self
    }
    const fn soft(mut self) -> Thing {
        self.soft = true;
        self
    }
    const fn lamp(mut self, lumens: f32) -> Thing {
        self.lamp = lumens;
        self
    }
    /// A direction or, with `shift`, a point of the mesh in our shape.
    fn at(&self, p: V3, shift: V3) -> V3 {
        v::place(p, shift, self.turn, self.size)
    }
}

/// How the mesh stands: its own origin in our shape.
fn settle(t: &Thing, m: &Light) -> V3 {
    let (lo, hi) = corners(t, m, [0.0; 3]);
    // its own origin where that is under it, else its middle
    let mid = |k: usize| if t.row.is_some() && k == 2 || lo[k] > 0.1 || hi[k] < -0.1 { -(lo[k] + hi[k]) * 0.5 } else { 0.0 };
    // (a foot in the ground stays there; what hangs in the air comes down)
    let foot = -0.25 * (hi[1] - lo[1]).max(0.4);
    let high = |id: &str| HIGH.contains(&id);
    [mid(0), if (lo[1] > 0.02 || lo[1] < foot) && !high(t.id) { -lo[1] } else { 0.0 }, mid(2)]
}

/// Stand on long legs that go into the ground.
const HIGH: [&str; 2] = ["game_marshal_tower", "game_open_gazebo_white"];

fn corners(t: &Thing, m: &Light, shift: V3) -> (V3, V3) {
    let c = [m.lo, m.hi].map(|p| t.at(p, shift));
    ([0, 1, 2].map(|k| c[0][k].min(c[1][k])), [0, 1, 2].map(|k| c[0][k].max(c[1][k])))
}

fn turned(t: &Thing, m: &Light) -> (Buf, V3, V3, V3) {
    let shift = settle(t, m);
    let mut b = Buf::default();
    b.add(&m.buf, |p| t.at(p, shift), |n| v::norm(t.at(n, [0.0; 3])));
    let (lo, hi) = corners(t, m, shift);
    (b, lo, hi, shift)
}

/// Its light: under the middle of what is at its top.
fn lamps(t: &Thing, b: &Buf, hi: V3) -> Vec<Lamp> {
    if t.lamp <= 0.0 {
        return Vec::new();
    }
    let top: Vec<&V3> = b.pos.iter().filter(|p| p[1] > hi[1] * 0.93).collect();
    let mid = |k: usize| top.iter().map(|p| p[k]).sum::<f32>() / top.len().max(1) as f32;
    vec![Lamp { at: [mid(0), hi[1] * 0.93 - 0.15, mid(2)], dir: [0.0, -1.0, 0.0], colour: [1.0, 0.86, 0.68], range: (hi[1] * 4.0).clamp(12.0, 90.0), cone: 140.0, lumens: t.lamp }]
}

pub fn path(t: &Thing) -> String {
    format!("{ROOT}{}.mesh", t.mesh)
}

pub fn of(id: &str) -> Option<&'static Thing> {
    id.starts_with(PREFIX).then(|| LIST.iter().find(|t| t.id == id)).flatten()
}

/// Its corners, from the installed game.
pub fn bounds(t: &Thing) -> Option<(V3, V3)> {
    static GAME: std::sync::OnceLock<Option<Pkg>> = std::sync::OnceLock::new();
    let r = Reader::new(GAME.get_or_init(|| super::shelf::archive(&crate::io::gamedir::evo_content())).as_ref()?);
    let top = Msg::parse(&r.file(&path(t))?).ok()?;
    let v3 = |f: u32| top.sub(f).map(|m| [1, 2, 3].map(|k| m.f32(k).unwrap_or(0.0)));
    let m = Light { lo: v3(6)?, hi: v3(7)?, ..Default::default() };
    Some(corners(t, &m, settle(t, &m)))
}

/// For a build.
pub fn shape(game: Option<&Pkg>, id: &str) -> Result<Shape> {
    let Some(t) = of(id) else { bail!("no such thing in the library") };
    let Some(game) = game else { bail!("a thing of the game's, and the game was not found") };
    let Some(m) = Reader::new(game).read(&path(t), 600) else { bail!("the game no longer has it") };
    let (buf, lo, hi, shift) = turned(t, &m);
    // what throws shade: all of it in its mean colour
    let mean = [0, 1, 2].map(|k| m.col.iter().map(|c| lin(c[k])).sum::<f32>() / m.col.len().max(1) as f32);
    let size = v::len(v::sub(hi, lo));
    let lamps = lamps(t, &buf, hi);
    Ok(Shape {
        levels: vec![Level { from: 0.0, parts: vec![(String::new(), buf.clone())] }],
        solid: Vec::new(), solid_mesh: Some(buf), until: if m.until > 0.0 { m.until } else { (size * 130.0).clamp(150.0, 3000.0) },
        step: t.row.map_or(0.0, |r| r * t.size), chain: t.row.is_some(), hits: !t.soft, lamps, upright: t.row.is_none(), plant: false, lo, hi,
        stock: Some(Stock { path: path(t), turn: t.turn, size: t.size, shift, mean }),
    })
}

/// The game's trees that stand in for one of ours.
pub fn trees(ours: &str) -> Option<&'static [&'static str]> {
    Some(match ours {
        "tree_oak" => &["big\\trees\\alder_custom_3\\alder_custom_3_lod0", "big\\trees\\alder_custom_2\\alder_custom_2_lod0"],
        "tree_beech" => &["big\\trees\\beech_9\\beech_9_lod0", "big\\trees\\beech_10\\var1\\beech_10_1_lod0", "big\\trees\\beech_8\\e\\beech8e_lod0", "big\\trees\\beech_9b\\beech_9b_lod0"],
        "tree_poplar" => &["big\\trees\\aspen_white_custom_2\\lod0"],
        "tree_small" => &["big\\trees\\beech_10\\var5\\beech_10_5_lod0", "big\\trees\\beech_10\\var6\\beech_10_6_lod0", "big\\trees\\beech_10\\var3\\beech_10_lod0"],
        "tree_pine" => &["big\\trees\\pine_aleppo_custom_2\\lod0", "big\\trees\\pine_aleppo_custom_1\\lod0"],
        "tree_spruce" => &["big\\trees\\spruce_norway_custom_1\\lod0", "big\\trees\\spruce_norway_custom_2\\lod0", "big\\trees\\spruce_norway_custom_3\\lod0"],
        "bush" => &["acc\\mid\\bush_05\\bush_05_b_lod0", "acc\\mid\\bush_05\\bush_05_e_lod0"],
        "bush_big" => &["acc\\mid\\bush_05\\bush_05_c_lod0", "acc\\mid\\bush_05\\sm_bush_05"],
        _ => return None,
    })
}

/// The game's flat trees for the land far around: 18 to 100 triangles.
pub fn flat_trees(ours: &str) -> Option<&'static [&'static str]> {
    Some(match ours {
        "tree_beech" | "tree_oak" | "tree_small" => &["big\\trees\\billboards\\bb_3\\bb_3_lod0", "big\\trees\\billboards\\plane_london_cf\\cf1", "big\\trees\\billboards\\plane_london_cf\\cf2\\cf2"],
        "tree_pine" | "tree_spruce" => &["big\\trees\\billboards\\spruce_norway_cf\\cf1_b\\cf1_b"],
        _ => return None,
    })
}

/// `mesh` (under the game's vegetation) as high as `ours` and in all else as
/// that.
pub fn tree(game: &Pkg, mesh: &str, ours: &Shape) -> Option<Shape> {
    let path = format!("{}{mesh}.mesh", crate::track::vegcat::ROOT);
    let top = Msg::parse(&game.read(game.find(&path)?).ok()?).ok()?;
    let high = top.sub(7)?.f32(2).filter(|h| *h > 0.5)?;
    let size = ours.hi[1] / high;
    let mut s = ours.clone();
    s.until = top.f32(4).filter(|d| *d > 0.0).unwrap_or(1200.0);
    s.stock = Some(Stock { path, turn: 0.0, size, shift: [0.0; 3], mean: [0.08, 0.11, 0.04] });
    Some(s)
}

/// For the editor (library.rs: json).
pub fn json(game: &Pkg) -> Vec<Value> {
    let r = Reader::new(game);
    list().par_iter().filter_map(|t| {
        let m = r.read(&path(t), 1500)?;
        let (b, lo, hi, _) = turned(t, &m);
        let cm = |p: V3| p.map(|x| (x as f64 * 100.0).round() / 100.0);
        let mut j = json!({
            "id": t.id, "name": t.name, "group": t.group, "size": cm(v::sub(hi, lo)), "min": cm(lo), "max": cm(hi), "solid": !t.soft, "upright": t.row.is_none(),
            "mesh": {"pos": b.pos.iter().flatten().map(|x| (*x as f64 * 1000.0).round() / 1000.0).collect::<Vec<_>>(), "idx": b.idx, "col": m.col.iter().flatten().collect::<Vec<_>>()},
        });
        if let Some(r) = t.row {
            (j["chain"], j["spacing"]) = (json!(true), json!(r * t.size));
        }
        if t.lamp > 0.0 {
            j["light"] = json!(true);
        }
        Some(j)
    }).collect()
}

/// What is offered, in the order the editor shows it.
pub fn list() -> &'static [Thing] {
    LIST
}

#[rustfmt::skip]
const LIST: &[Thing] = &[
    t("game_tyre_stack_black", "Tyre stack, black", "Barriers", "3dtyres\\tyres_black").row(0.0, 0.8).size(0.8),
    t("game_tyre_stack_dirty", "Tyre stack, dirty", "Barriers", "3dtyres\\tyres_black_dirty\\tyres_black_dirty").row(0.0, 0.8).size(0.8),
    t("game_tyre_stack_blue", "Tyre stack, blue", "Barriers", "3dtyres\\tyres_blue_dirty\\tyres_blue_dirty").row(0.0, 0.8).size(0.8),
    t("game_tyre_stack_white", "Tyre stack, white", "Barriers", "3dtyres\\tyres_white_dirty\\tyres_white_dirty").row(0.0, 0.8).size(0.8),
    t("game_track_wall_concrete", "Track wall, concrete", "Barriers", "references_moved\\concrete_new_jersey\\concrete_jersey_lod0").row(90.0, 4.35),
    t("game_track_wall_posts", "Track wall, posts", "Barriers", "references_moved\\concrete_new_jersey\\concrete_jersey_fence_lod0").row(90.0, 4.35),
    t("game_track_wall_posts_green", "Track wall, posts, green", "Barriers", "references_moved\\concrete_new_jersey\\concrete_jersey_fence_green_lod0").row(90.0, 4.35),
    t("game_water_barrier_orange", "Water barrier, orange", "Barriers", "new_jersey\\acc\\new_jersey").row(0.0, 2.02),
    t("game_jersey_barrier", "Jersey barrier", "Barriers", "barriers\\road_closed_light\\jersey\\concrete_barrier_jersey_lod0").row(90.0, 1.8),
    t("game_guard_rail", "Guard rail", "Barriers", "guard_rails\\guard_rail_metal\\guard_rail_metal_00_lod0").row(90.0, 4.0),
    t("game_pipe_rail_red_white", "Pipe rail, red-white", "Barriers", "barriers\\modular_safety_rail\\xl_lod0").row(90.0, 3.1),
    t("game_foam_barrier", "Foam barrier", "Barriers", "soft_barriers\\soft_barrier_a").row(90.0, 1.0),
    t("game_foam_barrier_red", "Foam barrier, red", "Barriers", "soft_barriers\\soft_barrier_a_red").row(90.0, 1.0),
    t("game_plastic_bale", "Plastic bale", "Barriers", "plastic_bale\\plastic_bale_lod0").row(0.0, 1.21),
    t("game_straw_bale", "Straw bale", "Barriers", "hay_bale_squared\\hay_bale_squared_lod0").row(0.0, 1.53),
    t("game_crash_barrel", "Crash barrel", "Barriers", "barriers\\bucket_barrier\\bucket_a_lod0"),
    t("game_crash_barrel_wide", "Crash barrel, wide", "Barriers", "barriers\\bucket_barrier\\bucket_b_lod0"),
    t("game_crowd_barrier", "Crowd barrier", "Barriers", "barriers\\construction_site_barriers\\barrier_4_lod0").row(0.0, 2.54),
    t("game_site_fence", "Site fence", "Barriers", "barriers\\construction_site_barriers\\barrier_3_lod0").row(0.0, 3.3),
    t("game_work_barrier_orange", "Work barrier, orange", "Barriers", "barriers\\traffic_barrier_1\\traffic_barrier_1").row(90.0, 0.85).size(2.0),
    t("game_road_closed_barrier", "Road closed barrier", "Barriers", "barriers\\construction_site_barriers\\barrier_1_lod0"),
    t("game_warning_post", "Warning post", "Barriers", "barriers\\construction_site_barriers\\barrier_2_lod0"),
    t("game_jersey_arrow_board_left", "Jersey, arrow board left", "Barriers", "barriers\\road_closed_light\\jersey\\left\\concrete_barrier_jersey_lod0").turn(180.0),
    t("game_jersey_arrow_board_right", "Jersey, arrow board right", "Barriers", "barriers\\road_closed_light\\jersey\\right\\concrete_barrier_jersey_lod0").turn(180.0),
    t("game_railing_round_bars", "Railing, round bars", "Barriers", "barriers\\railing_2\\railing_2_lod0").row(90.0, 1.99),
    t("game_railing_dark", "Railing, dark", "Barriers", "barriers\\railing_1\\road_railing_lod0").row(90.0, 2.69),
    t("game_railing_green", "Railing, green", "Barriers", "barriers\\railing_1\\green\\road_railing_lod0").row(90.0, 2.69),
    t("game_glass_panel", "Glass panel", "Barriers", "references_moved\\glass_perimeter_barrier\\glass_barrier_lod0").row(90.0, 1.5),
    t("game_stone_cage", "Stone cage", "Barriers", "gabion_retaining_wall\\gabion_lod0").row(0.0, 1.01).size(1.2),
    t("game_dry_stone_wall", "Dry stone wall", "Barriers", "barriers\\stone_wall_2\\stone_wall_2_lod0").row(270.0, 4.2),
    t("game_stone_beam", "Stone beam", "Barriers", "barriers\\roadside_construction_barrier\\roadside_construction_barrier_lod0").row(90.0, 1.91),
    t("game_board_fence_high", "Board fence, high", "Barriers", "barriers\\modular_wood_fence\\fence001_lod0").row(0.0, 9.51),
    t("game_board_fence_old", "Board fence, old", "Barriers", "barriers\\modular_wood_fence\\fence013_lod0").row(0.0, 5.79),
    t("game_board_fence_broken", "Board fence, broken", "Barriers", "barriers\\modular_wood_fence\\fencebroken021_lod0"),
    t("game_paling_fence", "Paling fence", "Barriers", "barriers\\modular_wood_fence\\fence009_lod0").row(0.0, 3.52),
    t("game_plank_fence", "Plank fence", "Barriers", "barriers\\modular_wood_fence\\fence005_lod0").row(0.0, 2.26),
    t("game_rope_fence", "Rope fence", "Barriers", "barriers\\modular_wood_fence\\fence007_lod0").row(0.0, 2.02),
    t("game_belt_post", "Belt post", "Barriers", "belt_barrier\\belt_barrier_lod0"),
    t("game_start_lights_mobile", "Start lights, mobile", "Track", "portable_semaphore\\model_5_lights\\semaphore_mobile"),
    t("game_traffic_light_mobile", "Traffic light, mobile", "Track", "portable_semaphore\\model_3_lights_single\\semaphore_3_lights_single_lod0"),
    t("game_inflatable_arch", "Inflatable arch", "Track", "inflatable_arc\\inflatable_arc_free"),
    t("game_inflatable_post_red", "Inflatable post, red", "Track", "inflatable_arc\\single\\inflatable_arc_single_lod0"),
    t("game_inflatable_post_green", "Inflatable post, green", "Track", "inflatable_arc\\single\\inflatable_arc_single_lod0_1"),
    t("game_inflatable_post_blue", "Inflatable post, blue", "Track", "inflatable_arc\\single\\inflatable_arc_single_lod0_2"),
    t("game_light_panel_right", "Light panel, right", "Track", "flags\\digital_light_panels\\dlp_right1"),
    t("game_light_panel_left", "Light panel, left", "Track", "flags\\digital_light_panels\\dlp_left1"),
    t("game_start_banner", "Start banner", "Track", "road_banners\\roadbannerstyle01_start_lod0"),
    t("game_finish_banner", "Finish banner", "Track", "road_banners\\roadbannerstyle01_finish_lod0"),
    t("game_start_banner_wide", "Start banner, wide", "Track", "road_banners\\roadbannerstyle02_start_lod0"),
    t("game_finish_banner_wide", "Finish banner, wide", "Track", "road_banners\\roadbannerstyle02_finish_lod0"),
    t("game_cloth_banner", "Cloth banner", "Track", "road_banners\\roadclothbanner_lod0"),
    t("game_traffic_cone", "Traffic cone", "Track", "collidables\\cones\\cone_3\\cone_3_lod0").soft(),
    t("game_bollard_green", "Bollard, green", "Track", "collidables\\bollard\\green\\bollard").soft(),
    t("game_bollard_red", "Bollard, red", "Track", "collidables\\bollard\\red_white\\bollard").soft(),
    t("game_bollard_yellow", "Bollard, yellow", "Track", "collidables\\bollard\\yellow\\bollard").soft(),
    t("game_bendy_pole", "Bendy pole", "Track", "collidables\\plastic_pole\\plastic_pole_lod0").soft(),
    t("game_lane_marker", "Lane marker", "Track", "traffic_delineator_3\\traffic_delineator_3_b_lod0").soft(),
    t("game_marker_post", "Marker post", "Track", "markerpost\\markerpost_lod0").soft(),
    t("game_marshal_tower", "Marshal tower", "Track", "structures\\tower\\tower_000"),
    t("game_tv_tower", "TV tower", "Track", "structures\\tv_structure\\tv_structure_lod0"),
    t("game_tower_with_stairs", "Tower with stairs", "Track", "structures\\tower_large\\tower_large_lod0").size(1.3),
    t("game_camera_pole", "Camera pole", "Track", "poles\\camera_pole\\camera_pole_lod0").size(0.75),
    t("game_big_screen", "Big screen", "Track", "big_screen\\ac_rally\\big_screen"),
    t("game_paddock_flag", "Paddock flag", "Track", "flags\\acc\\flag_paddock\\flag_paddock"),
    t("game_three_flags", "Three flags", "Track", "flags\\flags_sets\\flagx3_lod0"),
    t("game_four_flags", "Four flags", "Track", "flags\\flags_sets\\flagx4_lod0"),
    t("game_track_side_flag", "Track side flag", "Track", "flags\\tracks_side_flags\\flag1_lod0"),
    t("game_arrow_sign_left", "Arrow sign, left", "Track", "road_signs\\simple_direction\\sign_left").turn(180.0),
    t("game_arrow_sign_right", "Arrow sign, right", "Track", "road_signs\\simple_direction\\sign_right").turn(180.0),
    t("game_pit_in_board", "Pit in board", "Track", "pit_in_out\\pit_in"),
    t("game_pit_out_board", "Pit out board", "Track", "pit_in_out\\pit_out"),
    t("game_stop", "Stop", "Signs", "road_signs\\type_7\\206"),
    t("game_give_way", "Give way", "Signs", "road_signs\\type_11\\205"),
    t("game_no_entry", "No entry", "Signs", "road_signs\\type_1\\267\\208"),
    t("game_closed_to_all", "Closed to all", "Signs", "road_signs\\type_1\\250\\208"),
    t("game_70_km_h", "70 km/h", "Signs", "road_signs\\type_1\\274_70\\208"),
    t("game_80_km_h", "80 km/h", "Signs", "road_signs\\type_1\\274_80\\208"),
    t("game_no_overtaking", "No overtaking", "Signs", "road_signs\\type_1\\276\\208"),
    t("game_end_of_no_overtaking", "End of no overtaking", "Signs", "road_signs\\type_1\\280\\208"),
    t("game_end_of_all_limits", "End of all limits", "Signs", "road_signs\\type_1\\282\\208"),
    t("game_no_stopping", "No stopping", "Signs", "road_signs\\type_1\\283\\208"),
    t("game_priority_road", "Priority road", "Signs", "road_signs\\type_3\\306\\306"),
    t("game_end_of_priority_road", "End of priority road", "Signs", "road_signs\\type_3\\307"),
    t("game_roundabout", "Roundabout", "Signs", "road_signs\\type_1\\215\\208"),
    t("game_pass_on_the_right", "Pass on the right", "Signs", "road_signs\\type_1\\222\\208"),
    t("game_turn_right", "Turn right", "Signs", "road_signs\\type_1\\209\\208"),
    t("game_turn_left", "Turn left", "Signs", "road_signs\\type_1\\209-10\\208"),
    t("game_straight_on", "Straight on", "Signs", "road_signs\\type_1\\209-30\\208"),
    t("game_pedestrian_crossing", "Pedestrian crossing", "Signs", "road_signs\\type_4\\350-10\\381-54"),
    t("game_dead_end", "Dead end", "Signs", "road_signs\\type_12\\357\\315-53"),
    t("game_traffic_mirror", "Traffic mirror", "Signs", "general_roads_props\\mirror_pole\\mirror_pole_lod_0").turn(180.0),
    t("game_town_sign_nurburg", "Town sign: Nurburg", "Signs", "road_signs\\type_9\\nurburg_1\\type_9_lod0"),
    t("game_pit_wall_stand_white", "Pit wall stand, white", "Pits", "pitlane_gazebo\\pitlane_gazebo_monitors\\gazebo_monitors_lod0"),
    t("game_pit_wall_stand_dark", "Pit wall stand, dark", "Pits", "pitlane_gazebo\\acc\\pitlanegazebo2"),
    t("game_pit_box_front_white", "Pit box front, white", "Pits", "pitlane_gazebo\\pitlane_gazebo_simple\\gazebo_simple_lod0"),
    t("game_pit_box_front_blue", "Pit box front, blue", "Pits", "pitlane_gazebo\\pitlane_gazebos\\gazebo_simple"),
    t("game_fuel_rig", "Fuel rig", "Pits", "refuellers\\refueller_b_lod0"),
    t("game_tool_trolley_open", "Tool trolley, open", "Pits", "mechanic_props\\cabinets\\cabinet_a\\cabinet_a"),
    t("game_tool_trolley_red", "Tool trolley, red", "Pits", "mechanic_props\\cabinets\\cabinet_c\\cabinet_c"),
    t("game_tool_trolley_black", "Tool trolley, black", "Pits", "mechanic_props\\cabinets\\cabinet_c\\cabinet_c_1"),
    t("game_air_compressor", "Air compressor", "Pits", "mechanic_props\\air_compressor\\compressor"),
    t("game_generator", "Generator", "Pits", "mechanic_props\\generator\\generator"),
    t("game_hose_reel", "Hose reel", "Pits", "mechanic_props\\grinder\\grinder"),
    t("game_car_jack", "Car jack", "Pits", "mechanic_props\\lifter\\lifter"),
    t("game_jack_stand", "Jack stand", "Pits", "mechanic_props\\jackstand\\jackstand"),
    t("game_fire_extinguisher", "Fire extinguisher", "Pits", "mechanic_props\\fire_extinguisher\\004\\fire_extinguisher"),
    t("game_fuel_can", "Fuel can", "Pits", "mechanic_props\\gasoline\\jerry_tank\\jerrycan").size(0.68),
    t("game_oil_drum", "Oil drum", "Pits", "mechanic_props\\gasoline\\oil_barrel\\oil_barrel"),
    t("game_parts_trolley", "Parts trolley", "Pits", "mechanic_props\\rollcart\\rollcart"),
    t("game_sack_truck", "Sack truck", "Pits", "mechanic_props\\wheeled\\cart\\cart"),
    t("game_flat_trolley_red", "Flat trolley, red", "Pits", "mechanic_props\\wheeled\\tp_trolley\\tp_trolley"),
    t("game_flat_trolley_white", "Flat trolley, white", "Pits", "mechanic_props\\wheeled\\tp_trolley\\tp_trolley_1"),
    t("game_flight_case", "Flight case", "Pits", "mechanic_props\\stage_case\\stage_case_lod0"),
    t("game_gas_bottle", "Gas bottle", "Pits", "mechanic_props\\air_tanks\\tank_1"),
    t("game_car_lift", "Car lift", "Pits", "garage_service\\car_lift_lod0"),
    t("game_open_gazebo_white", "Open gazebo, white", "Tents", "tents\\gazebo_tent\\gazebo_open_lod0"),
    t("game_open_gazebo_blue", "Open gazebo, blue", "Tents", "tents\\gazebo_tent\\blue\\gazebo_open_lod0"),
    t("game_open_gazebo_red", "Open gazebo, red", "Tents", "tents\\gazebo_tent\\red\\gazebo_open_lod0"),
    t("game_pagoda_tent", "Pagoda tent", "Tents", "tents\\acc\\gazebos_gazebo_opened_s"),
    t("game_pagoda_tents_three", "Pagoda tents, three", "Tents", "tents\\acc\\gazebos_gazebo_closed_l"),
    t("game_six_sided_tent", "Six-sided tent", "Tents", "tents\\trackday-6faces\\tent"),
    t("game_long_tent", "Long tent", "Tents", "tents\\acc\\gazebos_tent_xl"),
    t("game_hall_tent_small", "Hall tent, small", "Tents", "tents\\generic_tents\\tent_small_b_lod0"),
    t("game_hall_tent_middle", "Hall tent, middle", "Tents", "tents\\generic_tents\\tent_mid_b_lod0"),
    t("game_hall_tent_big", "Hall tent, big", "Tents", "tents\\generic_tents\\tent_big_b_lod0"),
    t("game_party_tent_open", "Party tent, open", "Tents", "tents\\tent_simple\\tent_simple_lod0").size(0.77),
    t("game_army_tent_short", "Army tent, short", "Tents", "references_moved\\camping_tents\\armytent_05"),
    t("game_army_tent_long", "Army tent, long", "Tents", "references_moved\\camping_tents\\armytent_006_lod0"),
    t("game_awning_stretched", "Awning, stretched", "Tents", "references_moved\\camping_tents\\stretch_tent1_lod0").size(1.3),
    t("game_camping_tent", "Camping tent", "Tents", "references_moved\\camping_tents\\tent1_body_lod0").size(1.2),
    t("game_villa_1", "Villa 1", "Buildings", "generic_buildings\\generic_houses\\housepaint1").size(0.76),
    t("game_villa_2", "Villa 2", "Buildings", "generic_buildings\\generic_houses\\housepaint2").size(0.76),
    t("game_villa_with_balconies", "Villa with balconies", "Buildings", "generic_buildings\\generic_houses\\housepaint3").size(0.75),
    t("game_villa_with_stairs", "Villa with stairs", "Buildings", "generic_buildings\\generic_houses\\housepaint4").size(0.75),
    t("game_bungalow", "Bungalow", "Buildings", "generic_buildings\\generic_houses\\housepaint5").size(0.75),
    t("game_hospitality_building", "Hospitality building", "Buildings", "hospitality\\1\\hospitality").size(1.3),
    t("game_carport_modern", "Carport, modern", "Buildings", "generic_buildings\\open_garages\\garage_open_modern"),
    t("game_carport_wood", "Carport, wood", "Buildings", "generic_buildings\\open_garages\\garage_open_wood").size(0.83),
    t("game_car_wash", "Car wash", "Buildings", "car_wash\\self\\car_wash_lod0"),
    t("game_ferris_wheel", "Ferris wheel", "Buildings", "panoramic_wheels\\generic\\generic_wheel_lod0"),
    t("game_wind_turbine", "Wind turbine", "Buildings", "wind_turbine\\wind_turbine_lod0"),
    t("game_container_blue", "Container, blue", "Buildings", "veichles\\container_carrier\\container_lod0"),
    t("game_container_grey", "Container, grey", "Buildings", "veichles\\container_carrier\\container_color_lod0"),
    t("game_scaffold_wide", "Scaffold, wide", "Buildings", "scaffold_modular\\scaffold_a_lod0"),
    t("game_scaffold_narrow", "Scaffold, narrow", "Buildings", "scaffold_modular\\scaffold_b_lod0"),
    t("game_toilet_cabin", "Toilet cabin", "Buildings", "plastic_bathroom\\bath_lod0"),
    t("game_stone_steps", "Stone steps", "Buildings", "structures\\stairs\\sandstone_1\\stairs_low_lod0"),
    t("game_park_lamp", "Park lamp", "Lights", "general_roads_props\\street_lamps\\eifel\\common_1\\lamp_post_a_lod0").lamp(6000.0),
    t("game_park_lamp_double", "Park lamp, double", "Lights", "general_roads_props\\street_lamps\\eifel\\common_1\\lamp_post_b_lod0").lamp(9000.0),
    t("game_boulevard_lamp", "Boulevard lamp", "Lights", "general_roads_props\\street_lamps\\eifel\\streetlights_boulevard\\congress_streetlight_single_lod0").lamp(9000.0),
    t("game_boulevard_lamp_double", "Boulevard lamp, double", "Lights", "general_roads_props\\street_lamps\\eifel\\streetlights_boulevard\\congress_streetlight_double_lod0").lamp(14000.0),
    t("game_lantern_five_lights", "Lantern, five lights", "Lights", "traditional_lantern\\traditional_5_lights_lod0").size(0.85).lamp(5000.0),
    t("game_small_lantern", "Small lantern", "Lights", "bistrot_furniture\\bistrot_lantern\\cafe_nords_lantern_post_lod0").lamp(1200.0),
    t("game_high_light_mast", "High light mast", "Lights", "general_roads_props\\street_lamps\\light_pole_high\\light_pole_tall").lamp(40000.0),
    t("game_flood_light_small", "Flood light, small", "Lights", "general_roads_props\\street_lamps\\light_pole_small\\lightpolesmall").size(2.0).lamp(9000.0),
    t("game_light_trailer", "Light trailer", "Lights", "barriers\\road_closed_light\\mobile_lighting_lod0").lamp(20000.0),
    t("game_ambulance_white", "Ambulance, white", "Vehicles", "veichles\\ambulance\\ac1\\ambulance"),
    t("game_ambulance_red", "Ambulance, red", "Vehicles", "veichles\\ambulance\\nurburgring\\ambulance"),
    t("game_ambulance_yellow", "Ambulance, yellow", "Vehicles", "veichles\\ambulance\\uk\\ambulance"),
    t("game_ambulance_van_us", "Ambulance van, US", "Vehicles", "veichles\\american_ambulances\\generic_amb_us_lod0"),
    t("game_ambulance_truck_us", "Ambulance truck, US", "Vehicles", "veichles\\american_ambulances\\international_durastar_ambulance_lod0"),
    t("game_fire_engine", "Fire engine", "Vehicles", "ow_cars\\firetruck_german\\firetruck_hd"),
    t("game_fire_engine_us", "Fire engine, US", "Vehicles", "veichles\\american_fire_truck\\fire_rescue_us_lod0"),
    t("game_recovery_truck", "Recovery truck", "Vehicles", "veichles\\service_truck\\acc\\service"),
    t("game_service_truck", "Service truck", "Vehicles", "veichles\\service_truck2\\service2"),
    t("game_concrete_mixer_truck", "Concrete mixer truck", "Vehicles", "ow_cars\\mixer_camion\\mixer_camion_hd"),
    t("game_truck_with_trailer", "Truck with trailer", "Vehicles", "veichles\\truck2\\truck2"),
    t("game_us_truck_trailer", "US truck, trailer", "Vehicles", "veichles\\american_truck\\truck_us1_lod0"),
    t("game_team_truck_two_floors", "Team truck, two floors", "Vehicles", "veichles\\motorhome\\acc\\motorhome1"),
    t("game_team_truck", "Team truck", "Vehicles", "veichles\\motorhome\\acc\\motorhome2"),
    t("game_tractor_unit", "Tractor unit", "Vehicles", "ow_cars\\truck_trailer\\truck_trailer_hd"),
    t("game_van", "Van", "Vehicles", "campers\\camions-campers_camper03"),
    t("game_camper", "Camper", "Vehicles", "campers\\camions-campers_camper06"),
    t("game_motorhome", "Motorhome", "Vehicles", "campers\\camions-campers_camper05"),
    t("game_caravan", "Caravan", "Vehicles", "campers\\camions-campers_camper01"),
    t("game_old_off_roader", "Old off-roader", "Vehicles", "veichles\\scenic_cars\\single_cars\\single_car_a_lod0"),
    t("game_old_estate_car", "Old estate car", "Vehicles", "veichles\\scenic_cars\\single_cars\\single_car_b_lod0"),
    t("game_old_saloon_white", "Old saloon, white", "Vehicles", "veichles\\scenic_cars\\single_cars\\single_car_d_lod0"),
    t("game_old_hatchback_black", "Old hatchback, black", "Vehicles", "veichles\\scenic_cars\\single_cars\\single_car_e_lod0"),
    t("game_old_hatchback_green", "Old hatchback, green", "Vehicles", "veichles\\scenic_cars\\single_cars\\single_car_f_lod0"),
    t("game_old_saloon_silver", "Old saloon, silver", "Vehicles", "veichles\\scenic_cars\\single_cars\\single_car_g_lod0"),
    t("game_car_trailer", "Car trailer", "Vehicles", "veichles\\trailer_3\\car_trailer_base_lod0"),
    t("game_trailer_with_a_board", "Trailer with a board", "Vehicles", "billboard\\trailer_cargo\\trailer_ad_lod0"),
    t("game_tractor", "Tractor", "Vehicles", "tractor_1\\tractor_1_lod0"),
    t("game_manure_spreader", "Manure spreader", "Vehicles", "trailer_1\\trailer_1_lod0"),
    t("game_plough", "Plough", "Vehicles", "plow\\plow_lod0"),
    t("game_harvester", "Harvester", "Vehicles", "combine_1\\combine_1_lod0"),
    t("game_skid_loader", "Skid loader", "Vehicles", "bobcat\\bobcat_lod0"),
    t("game_telehandler", "Telehandler", "Vehicles", "veichles\\working_machine\\working_machine"),
    t("game_burnt_out_truck", "Burnt out truck", "Vehicles", "veichles\\flatbed_burnt\\truck_burnt_lod0"),
    t("game_propeller_plane", "Propeller plane", "Vehicles", "airplanes\\aircraft\\aircraft_lod0").size(1.3),
    t("game_small_plane", "Small plane", "Vehicles", "airplanes\\small_plane\\small_plane_lod0").size(1.3),
    t("game_jet", "Jet", "Vehicles", "airplanes\\plane_mid\\plane_mid_lod0"),
    t("game_helicopter", "Helicopter", "Vehicles", "heli\\heli_lod0").size(1.2),
    t("game_mountain_bike", "Mountain bike", "Vehicles", "bicycle\\mountain_bike\\mountain_bike_a_lod0").size(1.7).soft(),
    t("game_old_bicycle", "Old bicycle", "Vehicles", "bicycle\\vintage\\var1\\bicycle_lod0").size(1.3).soft(),
    t("game_boulder_round", "Boulder, round", "Rocks", "rocks-stones\\boulder_1\\boulder_1_lod0").size(0.43),
    t("game_boulder_tall", "Boulder, tall", "Rocks", "rocks-stones\\boulder_3\\boulder_3_lod0"),
    t("game_boulder_mossy", "Boulder, mossy", "Rocks", "rocks-stones\\nature_rock_boulder\\nature_rock_boulder_lod0").size(0.73),
    t("game_forest_rock", "Forest rock", "Rocks", "rocks-stones\\nordic_forest_rock_large\\nordic_forest_rock_large_lod0").size(0.39),
    t("game_stone_grey", "Stone, grey", "Rocks", "rocks-stones\\rock_medium_04\\rock_medium_04_lod0").size(0.64),
    t("game_small_ledge", "Small ledge (front only)", "Rocks", "ground_scans\\nature_rock_6\\nature_rock_6_lod0"),
    t("game_rock_ledge", "Rock ledge (front only)", "Rocks", "ground_scans\\nature_rock_7\\nature_rock_7_lod0"),
    t("game_rock_wall", "Rock wall (front only)", "Rocks", "ground_scans\\nature_rock_1\\nature_rock_1_lod0"),
    t("game_cliff_piece", "Cliff piece (front only)", "Rocks", "rocks-stones\\dolerite_cliff\\dolerite_cliff_lod0").size(0.84),
    t("game_cliff_sharp", "Cliff, sharp (front only)", "Rocks", "rocks-stones\\sharp_cliff\\sharp_cliff_lod0"),
    t("game_sandstone", "Sandstone (front only)", "Rocks", "ground_scans\\massive_sandstone_cliff\\massive_sandstone_cliff_lod0"),
    t("game_rock_huge", "Rock, huge", "Rocks", "ground_scans\\nature_rock_2\\nature_rock_2_lod0").size(0.6),
    t("game_fallen_pine", "Fallen pine", "Rocks", "ground_scans\\fallen_pine_tree_2\\fallen_pine_tree_2lod0"),
    t("game_mossy_log", "Mossy log", "Rocks", "ground_scans\\fallen_log\\fallen_log_lod0"),
    t("game_gravel_heap", "Gravel heap", "Rocks", "construction_gravel_pile_1\\construction_gravel_pile_1_lod0"),
    t("game_sand_heap", "Sand heap", "Rocks", "construction_sand_pile_1\\construction_sand_pile_1_lod0"),
    t("game_rubble_heap", "Rubble heap", "Rocks", "concrete_rubble_pile\\concrete_rubble_pile_lod0"),
    t("game_brick_heap", "Brick heap", "Rocks", "bricks_ribble\\bricks_ribble_lod0"),
    t("game_picnic_table", "Picnic table", "Small things", "picnic_table\\picnic_table_lod0"),
    t("game_log_bench", "Log bench", "Small things", "wooden_bench_2\\wooden_bench_2_lod0"),
    t("game_parasol_big", "Parasol, big", "Small things", "bistrot_furniture\\bistrot_parasol\\bistro_parasol_lod0"),
    t("game_parasol_green", "Parasol, green", "Small things", "umbrella\\umbrella_parasol\\umbrella"),
    t("game_parasol_white", "Parasol, white", "Small things", "umbrella\\umbrella_parasol\\umbrella_color"),
    t("game_cafe_table", "Cafe table", "Small things", "bistrot_furniture\\bistrot_table\\bistro_table_lod0"),
    t("game_cafe_chair", "Cafe chair", "Small things", "bistrot_furniture\\bistrot_chair\\bistro_chair_lod0"),
    t("game_bar_table", "Bar table", "Small things", "furnishing\\bar_chair_table_1\\table_round_lod0").size(0.77),
    t("game_climbing_frame", "Climbing frame", "Small things", "playground\\climber_lod0"),
    t("game_see_saws", "See-saws", "Small things", "playground\\see_saw_lod0"),
    t("game_slide", "Slide", "Small things", "playground\\slide_lod0"),
    t("game_slide_and_swing", "Slide and swing", "Small things", "playground\\slide_swing_lod0"),
    t("game_swing", "Swing", "Small things", "playground\\swing_lod0"),
    t("game_post_box_yellow", "Post box, yellow", "Small things", "postkasten\\postkasten_lod0"),
    t("game_waste_bin_big", "Waste bin, big", "Small things", "trash_big\\trash_big_lod0"),
    t("game_wheelie_bin_red", "Wheelie bin, red", "Small things", "references_moved\\trash_small\\trash_small_lod0"),
    t("game_wheelie_bin_grey", "Wheelie bin, grey", "Small things", "trash_small\\black\\trash_small_black_lod0"),
    t("game_rubbish_bag", "Rubbish bag", "Small things", "trash_bags\\trash_bag_1_lod0").soft(),
    t("game_power_cabinet_green", "Power cabinet, green", "Small things", "electrical_cabinet_2\\electrical_cabinet_lod0"),
    t("game_power_cabinet_grey", "Power cabinet, grey", "Small things", "electrical_cabinet\\electrical_cabinet_simple"),
    t("game_advert_stand", "Advert stand", "Small things", "billboard\\ad_billboard\\ad_billboard_lod0"),
    t("game_rooftop_billboard", "Rooftop billboard", "Small things", "billboard\\billboard_rooftop\\billboard_rooftop_lod0"),
    t("game_building_site_board", "Building site board", "Small things", "billboard\\construction_site_board\\construction_sign_board_lod0").turn(180.0),
    t("game_concrete_planter", "Concrete planter", "Small things", "concrete_plant_pot\\concrete_plant_pot_lod0"),
    t("game_planter_black", "Planter, black", "Small things", "vase\\modern_squared\\modern_squared_lod0").size(0.6),
    t("game_clay_pot", "Clay pot", "Small things", "pot\\clay_pot_2\\clay_pot_2_lod0"),
    t("game_loaded_pallet", "Loaded pallet", "Small things", "industrial_storage_pallet\\industrial_junkyard_storage_pallet_lod0"),
    t("game_timber_pack", "Timber pack", "Small things", "industrial_lumber_package\\industrial_lumber_package_lod0").size(1.5),
    t("game_logs_big_pile", "Logs, big pile", "Small things", "wood_logs_pile\\large_log_lod0").size(0.7),
    t("game_firewood", "Firewood", "Small things", "wood_logs_pile_houses\\log_pile_3_lod0"),
    t("game_cable_drum", "Cable drum", "Small things", "wood_cable_roll\\wooden_cable_roll_lod0"),
    t("game_skip_green", "Skip, green", "Small things", "waste_containers\\waste_roro_v2\\waste_roro_v2_lod0"),
    t("game_skip_grey", "Skip, grey", "Small things", "waste_containers\\waste_container\\waste_container_lod0"),
    t("game_water_tank", "Water tank", "Small things", "water_tank_caged\\water_tank_caged_lod0"),
    t("game_wheelbarrow", "Wheelbarrow", "Small things", "wheelbarrow\\wheelbarrow_lod0"),
    t("game_cement_mixer", "Cement mixer", "Small things", "concrete_mixer\\concrete_mixer_lod0"),
    t("game_rubble_bag", "Rubble bag", "Small things", "debris_bag\\debris_bag_lod0"),
    t("game_cardboard_box", "Cardboard box", "Small things", "cardboard_boxes\\cardbox3_1").soft(),
    t("game_step_ladder", "Step ladder", "Small things", "ladder\\metal_ladder_steps\\metal_ladder_steps_lod0"),
    t("game_old_tyre", "Old tyre", "Small things", "rusty_wheel\\only_tyre\\rusty_tyre_lod0").soft(),
    t("game_football_huge", "Football, huge", "Small things", "collidables\\ball\\ball").soft(),
    t("game_hedge_long", "Hedge, long", "Small things", "references_moved\\hedge\\hedge1").size(0.58),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_their_own() {
        let mut ids: Vec<&str> = LIST.iter().map(|t| t.id).chain([]).collect();
        ids.sort();
        ids.windows(2).for_each(|w| assert_ne!(w[0], w[1]));
        assert!(LIST.iter().all(|t| t.id.starts_with(PREFIX) && t.size > 0.0));
    }

    #[test]
    fn the_game_has_the_trees() {
        let Ok(pkg) = Pkg::open(&crate::io::gamedir::evo_content()) else { return };
        for ours in crate::map::library::list().iter().filter(|l| l.2 == "Plants" && l.0 != "hedge") {
            for m in flat_trees(&ours.0).into_iter().flatten() {
                assert!(pkg.find(&format!("{}{m}.mesh", crate::track::vegcat::ROOT)).is_some(), "{m}");
            }
            for m in trees(&ours.0).unwrap_or_else(|| panic!("{}", ours.0)) {
                let top = Msg::parse(&pkg.read(pkg.find(&format!("{}{m}.mesh", crate::track::vegcat::ROOT)).expect(m)).unwrap()).unwrap();
                let (lo, far, levels) = (top.sub(6).unwrap().f32(2).unwrap_or(0.0), top.f32(4).unwrap_or(0.0), top.subs(5).len());
                assert!(lo > -2.5 && lo < 0.2 && far >= 350.0 && levels >= 3, "{m}: {lo} {far} {levels}");
            }
        }
    }

    #[test]
    fn a_villa_gets_level_ground() {
        if !crate::io::gamedir::evo_content().is_file() {
            return;
        }
        let (lo, hi) = crate::map::pads::wants("game_villa_1").unwrap();
        assert!(hi[0] - lo[0] > 14.0 && hi[2] - lo[2] > 12.0, "{lo:?} {hi:?}");
        assert!(crate::map::pads::wants("game_fuel_can").is_none() && crate::map::pads::wants("game_track_wall_concrete").is_none());
    }

    /// With the game installed: every one is there, stands on the ground and
    /// a row's pieces are as long as they are far apart.
    #[test]
    fn the_game_has_them() {
        let Ok(pkg) = Pkg::open(&crate::io::gamedir::evo_content()) else { return };
        let r = Reader::new(&pkg);
        let bad: Vec<String> = LIST.par_iter().filter_map(|t| {
            let Some(m) = r.read(&path(t), 600) else { return Some(format!("{}: not there", t.id)) };
            let (b, lo, hi, _) = turned(t, &m);
            let long = hi[2] - lo[2];
            let (blo, bhi) = b.bounds();
            let off = (0..3).any(|k| (blo[k] - lo[k]).abs() > 0.35 * (hi[k] - lo[k]).max(0.3) || (bhi[k] - hi[k]).abs() > 0.35 * (hi[k] - lo[k]).max(0.3)) && !t.id.contains("flag");
            let row = t.row.is_some_and(|r| (r * t.size / long - 1.0).abs() > 0.2);
            (lo[1] > 0.05 || hi[1] < 0.1 || row || off || b.tris() > 4500).then(|| format!("{}: {lo:.2?} {hi:.2?} {blo:.2?} {bhi:.2?} row {:?} {} tris", t.id, t.row, b.tris()))
        }).collect();
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }
}
