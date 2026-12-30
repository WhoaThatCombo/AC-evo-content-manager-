//! The car side: AC1 car folder -> EVO car mod package.
//!
//! `convert` runs the stages in order: identity + donor clone, frame, body
//! (geometry, LODs, materials), wheels and tyres, actor clean-up, animated
//! parts, liveries, identity finish (names, final-state ids, brand),
//! physics (every physics, setup and AI file, `physics`), collider, pruning
//! of donor files nothing references, then the package and its `<id>.json`.
//! The car functions (lights, LEDs, display, cameras, exhaust, ground
//! shadow, driver) run after the actor clean-up; the sound stage edits the
//! same `Files`.

pub mod anim;
pub mod animparts;
pub mod belts;
pub mod brand;
pub mod class;
pub mod body;
pub mod cameras;
pub mod covers;
pub mod csp;
pub mod cutouts;
pub mod dashcheck;
pub mod dashfont;
pub mod display;
pub mod driver;
pub mod exhaust;
pub mod faint;
pub mod frame;
pub mod fx;
pub mod geometry;
pub mod identity;
pub mod leds;
pub mod lever;
pub mod lights;
pub mod materials;
pub mod needles;
pub mod physics;
pub mod rim;
pub mod script;
pub mod skins;
pub mod sr;
#[cfg(feature = "gpu")]
pub mod sr_gpu;
pub mod upscale;
pub mod usersettings;
pub mod wheels;

use anyhow::{Context, Result};
use crate::det::HashSet;
use std::path::{Path, PathBuf};

use crate::ac1::car::Car;
use crate::files::Files;
use crate::io::pb::{Msg, Val};

pub struct Opts {
    pub ac1: PathBuf,
    pub out: PathBuf,
    /// the mod id (default: `ids::car_id` of the folder)
    pub id: Option<String>,
    pub donor_zip: PathBuf,
    pub refmats: PathBuf,
    /// the game's content.kspkg (stock ids, brands, common assets); None = offline
    pub content: Option<PathBuf>,
}

pub struct Report {
    pub id: String,
    pub package: PathBuf,
    pub notes: Vec<String>,
}

/// Textures any AC1 skin of the car replaces (lower-case file names).
fn skin_textures(car: &Car) -> HashSet<String> {
    let mut out = HashSet::default();
    for s in &car.skins {
        for e in std::fs::read_dir(car.skin_dir(s)).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if n.ends_with(".dds") || n.ends_with(".png") || n.ends_with(".jpg") || n.ends_with(".tga") {
                out.insert(n);
            }
        }
    }
    out
}

/// What the donor's actor names that the converted car replaces or drops:
/// car animation clips (the animated-parts stage writes ours), the
/// Abarth's belts and number plate meshes, lamp / LED batch names that no
/// section carries.
fn actor_cleanup(files: &mut Files, id: &str, stem: &str, lamp_sections: &[String]) -> Result<Vec<String>> {
    let base = format!("content\\cars\\{id}");
    let ap = format!("{base}\\{id}.actor");
    let Some(b) = files.get(&ap).cloned() else { return Ok(vec![]) };
    let mut a = Msg::parse(&b)?;
    let car = a.msg_mut(103)?;
    // car animations: every slot loses its clips; legacy lists go
    if let Some(i) = car.idx(27).first().copied() {
        let an = car.open(i)?;
        an.fields.retain(|f| !(2..=19).contains(&f.num));
        for j in 0..an.fields.len() {
            if an.fields[j].num >= 100 {
                let s = an.open(j)?;
                s.remove(1);
            }
        }
    }
    // base meshes: belts (f23 / f24) and the plate (f27) are the Abarth's
    let bm = car.msg_mut(12)?;
    for f in [23u32, 24, 27] {
        if let Some(i) = bm.idx(f).first().copied() {
            let s = bm.open(i)?;
            s.remove(1);
            s.remove(2);
        }
    }
    // lamp batches: our lamp sections; LED batches: none until the LED stage
    if let Some(i) = car.idx(25).first().copied() {
        let lb = car.open(i)?;
        lb.remove(1);
        for n in lamp_sections {
            lb.push(1, Val::Bytes(n.as_bytes().to_vec()));
        }
        lb.fields.sort_by_key(|f| f.num);
    }
    if let Some(i) = car.idx(26).first().copied() {
        car.open(i)?.remove(1);
    }
    files.put(&ap, a.encode());
    let mut removed = 0;
    for p in files.under(&format!("{base}\\animations")) {
        let l = p.to_lowercase();
        if !l.contains("driver_animations") && l.ends_with(".animation") {
            files.remove(&p);
            removed += 1;
        }
    }
    for p in [format!("{base}\\meshes\\{stem}_belt_auto.mesh"), format!("{base}\\meshes\\{stem}_harness_off.mesh")] {
        files.remove(&p);
    }
    Ok(vec![format!("actor: donor car clips ({removed}), belts and plate removed")])
}

/// The AC1 collider -> the collider mesh (one section on the editor
/// default material, like stock colliders). Ours: vertices welded on a 1 cm
/// grid; a collider with no triangles, or more than 1.5 x the body's size,
/// keeps the donor's.
/// A box around the converted body: the collider when the AC1 car has none
/// we can use. (The donor's collider was kept before: the Abarth's hull on
/// every car, so a 4.6 m car hit things only within the Abarth's 3.7 m.)
fn box_collider(lo: [f32; 3], hi: [f32; 3]) -> geometry::Geo {
    let mut g = geometry::Geo::default();
    // a little off the ground, as AC1 colliders are (kerbs and bumps)
    let lo = [lo[0], lo[1].max(0.05).min(hi[1] - 0.1), lo[2]];
    let c = |x: usize, y: usize, z: usize| [if x == 1 { hi[0] } else { lo[0] }, if y == 1 { hi[1] } else { lo[1] }, if z == 1 { hi[2] } else { lo[2] }];
    // 6 faces, outward, as 2 triangles each
    let faces: [([usize; 3], [usize; 3], [usize; 3], [usize; 3]); 6] = [
        ([1, 0, 0], [1, 1, 0], [1, 1, 1], [1, 0, 1]), ([0, 0, 1], [0, 1, 1], [0, 1, 0], [0, 0, 0]),
        ([0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]), ([0, 0, 1], [0, 0, 0], [1, 0, 0], [1, 0, 1]),
        ([0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]), ([1, 0, 0], [0, 0, 0], [0, 1, 0], [1, 1, 0]),
    ];
    for (a, b, cc, d) in faces {
        let base = g.verts.len() as u32;
        for q in [a, b, cc, d] {
            g.verts.push(geometry::Vert { pos: c(q[0], q[1], q[2]), nrm: [0.0, 1.0, 0.0], tan: [1.0, 0.0, 0.0, 1.0], ..Default::default() });
        }
        g.idx.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    g
}

fn collider(files: &mut Files, car: &Car, f: &frame::Frame, id: &str, stem: &str, body: ([f32; 3], [f32; 3])) -> Vec<String> {
    let mut notes = Vec::new();
    let path = format!("content\\cars\\{id}\\collider\\{stem}_collider.mesh");
    let mut put = |files: &mut Files, g: geometry::Geo| -> usize {
        let b = geometry::Built { bones: vec![], lods: vec![vec![geometry::Section { name: "COLLIDER".into(), material: "editor/default.material".into(), geo: g }]], lod_in: vec![0.0], skinned: false };
        let tmpl = files.get(&path).cloned();
        files.put(&path, b.encode(tmpl.as_deref()));
        b.tris(0)
    };
    let fallback = |files: &mut Files, put: &mut dyn FnMut(&mut Files, geometry::Geo) -> usize, why: &str| -> String {
        put(files, box_collider(body.0, body.1));
        format!("collider: {why} - a box around the body ({:.2} x {:.2} x {:.2} m)", body.1[0] - body.0[0], body.1[1] - body.0[1], body.1[2] - body.0[2])
    };
    let Some(cp) = &car.collider else {
        notes.push(fallback(files, &mut put, "no collider.kn5"));
        return notes;
    };
    let Ok(map) = crate::ac1::kn5_decrypt::open(cp) else {
        notes.push(fallback(files, &mut put, "collider.kn5 is protected"));
        return notes;
    };
    if crate::ac1::kn5::protected(&map) {
        notes.push(fallback(files, &mut put, "collider.kn5 is protected"));
        return notes;
    }
    let Ok(k) = crate::ac1::kn5::parse(&map) else {
        notes.push(fallback(files, &mut put, "collider.kn5 unreadable"));
        return notes;
    };
    let mut dropped = Vec::new();
    let insts = geometry::flatten(&k, &mut dropped);
    let mut g = geometry::Geo::default();
    for i in &insts {
        geometry::append(&mut g, i.mesh, &f.evo_m(&i.world), 0);
    }
    for v in &mut g.verts {
        v.pos = v.pos.map(|x| (x * 100.0).round() / 100.0);
        v.uv = [0.0, 0.0];
        v.nrm = [0.0, 1.0, 0.0];
        v.tan = [1.0, 0.0, 0.0, 1.0];
    }
    geometry::compact(&mut g);
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for v in &g.verts {
        for k in 0..3 {
            lo[k] = lo[k].min(v.pos[k]);
            hi[k] = hi[k].max(v.pos[k]);
        }
    }
    let size = |l: [f32; 3], h: [f32; 3]| ((h[0] - l[0]).max(0.0), (h[1] - l[1]).max(0.0), (h[2] - l[2]).max(0.0));
    let (cs, bs) = (size(lo, hi), size(body.0, body.1));
    let tris = g.idx.len() / 3;
    if tris == 0 || cs.0 > bs.0 * 1.5 + 0.2 || cs.2 > bs.2 * 1.5 + 0.2 || cs.1 > bs.1 * 1.5 + 0.2 {
        let why = format!("implausible AC1 collider ({tris} tris, {:.2} x {:.2} x {:.2} m)", cs.0, cs.1, cs.2);
        notes.push(fallback(files, &mut put, &why));
        return notes;
    }
    let n = put(files, g);
    notes.push(format!("collider: {n} tris"));
    notes
}

/// Every `content\cars\...` path string the package's files mention
/// (lower case, raw byte scan: a protobuf string runs to the next
/// non-printable byte, so a path may carry trailing bytes - callers match
/// prefixes).
fn mentioned(files: &Files, skip: &HashSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    let pat = b"content\\cars\\";
    for (p, d) in &files.map {
        if skip.contains(&p.to_lowercase()) || p.to_lowercase().ends_with(".texturemips") {
            continue;
        }
        let mut i = 0;
        while let Some(q) = memchr::memmem::find(&d[i..], pat) {
            let s = i + q;
            let mut e = s;
            while e < d.len() && (0x20..0x7f).contains(&d[e]) {
                e += 1;
            }
            out.push(String::from_utf8_lossy(&d[s..e]).to_lowercase());
            // the next path may follow within the printable run (a field
            // tag and length can both be printable bytes)
            i = s + pat.len();
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Drop donor files nothing references any more (materials, textures,
/// meshes, colours, designs), until nothing changes.
fn prune(files: &mut Files, id: &str) -> usize {
    let base = format!("content\\cars\\{id}\\").to_lowercase();
    let prunable = |l: &str| -> bool {
        let rel = &l[base.len()..];
        let dir_ok = ["materials\\", "texture\\", "meshes\\", "customization\\", "parts\\", "skins\\"].iter().any(|d| rel.starts_with(d));
        let ext_ok = [".material", ".texture", ".mesh", ".oemmultilayercolor", ".design", ".cardesign", ".tyremesh", ".rimmesh"].iter().any(|e| rel.ends_with(e));
        dir_ok && ext_ok
    };
    let mut total = 0;
    loop {
        let skip = HashSet::default();
        let refs = mentioned(files, &skip);
        let has = |p: &str| -> bool {
            let i = refs.partition_point(|r| r.as_str() < p);
            refs.get(i).map(|r| r.starts_with(p)).unwrap_or(false)
        };
        let gone: Vec<String> = files.map.keys().filter(|k| {
            let l = k.to_lowercase();
            l.starts_with(&base) && prunable(&l) && !has(&l)
        }).cloned().collect();
        if gone.is_empty() {
            break;
        }
        for g in &gone {
            files.remove(g);
            files.remove(&format!("{g}mips"));
            total += 1;
        }
    }
    total
}

/// LOD0 bounds of an encoded mesh.
pub fn mesh_bounds(files: &Files, path: &str) -> ([f32; 3], [f32; 3]) {
    files.get(path).and_then(|b| Msg::parse(b).ok()).map(|m| {
        let v = |x: Option<Msg>| x.map(|m| [m.f32(1).unwrap_or(0.0), m.f32(2).unwrap_or(0.0), m.f32(3).unwrap_or(0.0)]).unwrap_or([0.0; 3]);
        (v(m.sub(6)), v(m.sub(7)))
    }).unwrap_or(([-1.0, 0.0, -2.0], [1.0, 1.5, 2.0]))
}

/// The car functions after the body: lamps, LEDs, cameras, the dash
/// display, exhaust and the ground shadow.
#[allow(clippy::too_many_arguments)]
fn functions(files: &mut Files, id: &str, stem: &str, car: &Car, k: &crate::ac1::kn5::Kn5, f: &frame::Frame, insts: &[geometry::Inst], plan: &body::Plan,
             written: &[(String, materials::Kind, usize, bool, String)], anim: &animparts::Plan,
             lamp_plan: &lights::LampPlan, led_plan: &leds::LedPlan, disp_plan: &display::DisplayPlan) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    let popups = anim.clips.iter().any(|c| c.slots.contains(&119));
    let skin = skins::list(car).into_iter().next().map(|s| s.dir);
    notes.extend(lights::write(files, id, stem, plan, insts, f, lamp_plan, written, popups, k, skin.as_deref())?);
    notes.extend(leds::write(files, id, plan, insts, led_plan, written, k, skin.as_deref())?);
    let body = mesh_bounds(files, &format!("content\\cars\\{id}\\meshes\\{stem}_exterior.mesh"));
    let cams = cameras::eye(car, f, body);
    notes.extend(cameras::write(files, id, car, f, &cams, body)?);
    notes.extend(display::write(files, id, stem, disp_plan, cams.eye)?);
    let (outlets, tier, n) = exhaust::outlets(car, f, k, insts);
    notes.extend(n);
    notes.extend(exhaust::write(files, id, car, &outlets, tier, led_plan.limiter as f64)?);
    // AC1 draws tyre contact shadows when the car ships them (396 of 399)
    let tyre_shadows = std::fs::read_dir(&car.dir).map(|rd| rd.flatten().any(|e| e.file_name().to_string_lossy().to_lowercase().starts_with("tyre_0_shadow"))).unwrap_or(false);
    notes.extend(shadow(files, id, body, f, tyre_shadows)?);
    Ok(notes)
}

/// The stock tyre contact-shadow mask (game content).
const TYRE_SHADOW: &str = "content\\cars\\common_assets\\parts\\tyres\\textures\\common\\Tyre_Shadow.texture";

/// The body ground shadow, sized and centred on the converted body (ours,
/// calibrated on 10 stock cars: decal length 1.02..1.07 x body length,
/// median 1.04, centred on the body's mid z; width 2.12 on every one).
///
/// Tyre contact shadows (f29 front, f30 rear), as AC1's tyre_n_shadow
/// decals and 28 of 71 stock cars: the shared stock Tyre_Shadow mask, the
/// game placing one under each wheel; sized as the stock ones are against
/// their tyres (length the tyre diameter, offset minus the radius, width
/// 1.4 x the tread: Alfa 75 0.29 m on 195 tyres, BMW M2 0.38 on 245 / 275).
fn shadow(files: &mut Files, id: &str, body: ([f32; 3], [f32; 3]), f: &frame::Frame, tyre_shadows: bool) -> Result<Vec<String>> {
    let ap = format!("content\\cars\\{id}\\{id}.actor");
    let Some(mut actor) = files.get(&ap).and_then(|b| Msg::parse(b).ok()) else { return Ok(vec![]) };
    let (lo, hi) = body;
    let (w, l) = (hi[0] - lo[0], hi[2] - lo[2]);
    let (sx, sz, pz) = ((1.05 * w).max(2.12), 1.04 * l, (hi[2] + lo[2]) * 0.5);
    let a = actor.msg_mut(103)?;
    let sd = a.msg_mut(28)?;
    sd.set_f32(1, sx);
    sd.set_f32(2, sz);
    sd.set_f32(5, pz);
    sd.remove(8);
    let mut tyres = Vec::new();
    for (field, corner) in [(29u32, "LF"), (30, "LR")].into_iter().filter(|_| tyre_shadows) {
        let t = f.tyre(corner);
        let (tw, tl) = ((1.4 * t.width) as f32, (2.0 * t.radius) as f32);
        let mut m = Msg::default();
        m.set_f32(1, tw);
        m.set_f32(2, tl);
        m.set_f32(3, -tl / 2.0);
        m.set_str(4, TYRE_SHADOW);
        m.set_f32(6, 0.1);
        m.set_f32(7, 1.0);
        a.set(field, Val::Msg(m));
        tyres.push(format!("{tw:.2} x {tl:.2}"));
    }
    files.put(&ap, actor.encode());
    Ok(vec![format!("shadow: {sx:.2} x {sz:.2} m at z {pz:.3} (body {w:.2} x {l:.2}); tyre shadows {}", tyres.join(" / "))])
}

/// Convert one AC1 car.
pub fn convert(o: &Opts) -> Result<Report> {
    let t0 = std::time::Instant::now();
    let (donor_zip, refmats) = if o.donor_zip.as_os_str().is_empty() || o.refmats.as_os_str().is_empty() {
        let (d, r) = crate::donor::paths()?;
        (if o.donor_zip.as_os_str().is_empty() { d } else { o.donor_zip.clone() }, if o.refmats.as_os_str().is_empty() { r } else { o.refmats.clone() })
    } else {
        (o.donor_zip.clone(), o.refmats.clone())
    };
    let mut car = Car::open(&o.ac1)?;
    // what a CSP physics script does, as AC1 data the stages below carry
    let scripted = script::apply(&mut car);
    let game = match &o.content {
        Some(c) if c.is_file() => Some(crate::validate::Game::open(c)?),
        _ => None,
    };
    let taken = game.as_ref().map(|g| g.ids("cars")).unwrap_or_default();
    let brands = game.as_ref().map(identity::stock_brands).unwrap_or_default();
    let ident = identity::identity(&car, o.id.as_deref(), &taken, &brands);
    let (id, stem) = (ident.id.clone(), ident.stem.clone());
    let mut notes = vec![format!("identity: {} ({} {}, brand {}{})", id, ident.display, ident.year, ident.brand, if ident.stock_brand { ", stock" } else { "" })];
    notes.extend(scripted);
    let donor = crate::files::load_donor(&donor_zip, identity::DONOR_ID).with_context(|| format!("donor {}", donor_zip.display()))?;
    let mut files = identity::clone_donor(donor, &ident);
    let base = ident.base();
    let mut k = car.kn5()?;
    // the car as CSP draws it (shader replacements, hidden meshes) before
    // any stage reads the model
    notes.extend(csp::apply(&car.dir, &car.folder, &mut k));
    let frame = frame::Frame::build(&car, &k);
    notes.extend(frame.notes.iter().cloned());
    let insts = geometry::flatten(&k, &mut notes);
    let mut hints = materials::Hints::from_data(car.ini("lights.ini"), car.ini("mirrors.ini"), skin_textures(&car));
    // The paint rules see only body parts that stay on the car: paint is
    // never assigned in the cockpit, on the wheels or to parked option parts
    // (body::parked). On nohesi_370z_widebody the dash `blkpaint_lgl|vents_a`
    // and the rims' `ext_Wheel_paint1` (skin textures, paint-like names)
    // counted as "the car has paint", its only real paint was the parked GT
    // wing, and the body itself went unpainted.
    let live_mats: crate::det::HashSet<usize> = insts.iter().filter(|i| !i.cockpit && i.under == geometry::Under::Body && !body::parked(i, &frame)).map(|i| i.material).collect();
    let mats: Vec<_> = k.materials.iter().enumerate().filter(|(n, _)| live_mats.contains(n)).map(|(_, m)| m.clone()).collect();
    hints.paint = materials::paint_fallback(&mats, &hints);
    hints.damage_not_paint = materials::damage_not_paint(&mats, &hints);
    if !hints.damage_not_paint.is_empty() {
        let mut v: Vec<&String> = hints.damage_not_paint.iter().collect();
        v.sort();
        notes.push(format!("paint: damage-shader materials that are not paint: {}", v.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
    }
    if !hints.paint.is_empty() {
        let mut v: Vec<&String> = hints.paint.iter().collect();
        v.sort();
        notes.push(format!("paint: no car-paint material; painting {} (named like the body)", v.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
    }
    let templates = materials::Templates::load(&refmats, &files, &id)?;
    // car functions that shape the body's sections (read before the body
    // overwrites the donor's materials)
    let lamp_plan = lights::prepare(&car, &k, &insts, &frame, &mut hints);
    // rpm / fuel bar segments on a screen are the display page's: the LEDs
    // again without them when the page took some
    let bars = leds::screen_series(&car, &insts);
    let h0 = hints.clone();
    let mut led_plan = leds::prepare(&car, &k, &insts, &files, &id, &mut hints);
    // a dash backlight on an LED lights the surface the page sits on: not
    // something live in front of it (bmw_z4_gt3's INT_HR_SUB4 holds the
    // whole screen, and the page lost its backdrop and bar segments)
    let live: crate::det::HashSet<String> = hints.leds.iter()
        .filter(|n| !led_plan.leds.iter().any(|l| &l.node == *n && matches!(l.what, leds::LedKind::Lights(..))))
        .cloned().collect();
    let disp_plan = display::prepare(&car, &k, &frame, &insts, &files, &id, &live, &bars);
    if !disp_plan.series_used.is_empty() {
        hints = h0;
        hints.page_series = disp_plan.series_used.clone();
        led_plan = leds::prepare(&car, &k, &insts, &files, &id, &mut hints);
    }
    notes.extend(lamp_plan.notes.iter().cloned());
    notes.extend(led_plan.notes.iter().cloned());
    let paint_tmpl = files.get(&format!("{base}\\materials\\EXT_SKIN.material")).and_then(|b| Msg::parse(b).ok());
    let donor_ext = files.get(&format!("{base}\\meshes\\{stem}_exterior.mesh")).map(|b| body::bones_of(b)).unwrap_or_default();
    let d = frame.datum;
    let mut anim = animparts::plan(&animparts::Input { k: &k, ac1_dir: &car.dir, data: &car.data, ah: [d[0] as f32, d[1] as f32, d[2] as f32] });
    let mut tex = materials::Tex::new(&k, &id);
    hints.lenses = tex.lenses();
    if !hints.lenses.is_empty() {
        let mut v: Vec<&String> = hints.lenses.iter().collect();
        v.sort();
        notes.push(format!("lamps: red or amber glass: {}", v.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
    }
    let plan = body::plan(&k, &insts, &frame, &hints, &donor_ext, Some(&mut anim));
    notes.extend(plan.notes.iter().cloned());
    tex.default_skin = car.skins.first().cloned();
    let default_skin = car.skins.first().map(|s| (s.as_str(), car.skin_dir(s)));
    // optional: low-resolution colour maps upscaled first (ACECONV_UPSCALE)
    notes.extend(upscale::car(&mut tex, &car, &k, &insts, &plan, &hints));
    let author = body::Author { files: car.lods.iter().map(|l| l.file.clone()).collect(), hints: &hints, anim: Some(&anim) };
    // each livery's paint finish (CSP car-paint templates, AC1's paint, the skin names)
    let paint_mats: Vec<usize> = plan.sections.iter().filter(|s| s.kind == materials::Kind::Paint).map(|s| s.material).collect();
    let finishes = skins::Finishes::decide(&car, &k, &paint_mats, &tex);
    notes.extend(finishes.notes.iter().cloned());
    let written = body::write(&mut files, &id, &stem, &k, &insts, &frame, &plan, &mut tex, &templates, game.as_ref(), default_skin.clone(), &author, &finishes)?;
    notes.extend(written.notes.iter().cloned());
    let wheels = wheels::write(&mut files, &id, &stem, &k, &insts, &plan.wheel_parts, &frame, &hints, &mut tex, &templates, default_skin.clone(), game.as_ref())?;
    notes.extend(wheels.notes.iter().cloned());
    notes.extend(belts::write(&mut files, &id, &stem, &k, &insts, &frame, &mut tex, &templates, default_skin.clone())?);
    let lamps: Vec<String> = written.sections.iter().filter(|s| s.1 == materials::Kind::Lamp).map(|s| s.0.clone()).collect();
    notes.extend(actor_cleanup(&mut files, &id, &stem, &lamps)?);
    notes.extend(functions(&mut files, &id, &stem, &car, &k, &frame, &insts, &plan, &written.sections, &anim, &lamp_plan, &led_plan, &disp_plan)?);
    notes.extend(animparts::write(&mut files, &id, &anim)?);
    let secs: Vec<skins::Section> = written.sections.iter().map(|(n, kind, m, int, p)| skins::Section { name: n, kind: *kind, material: *m, interior: *int, path: p }).collect();
    // the single-colour paint (made from the donor's EXT_SKIN) wears the
    // paint section's own damage / dirt maps: the donor's follow the
    // Abarth's UVs
    let paint_tmpl = paint_tmpl.map(|mut pt| {
        let ours = secs.iter().find(|s| s.kind == materials::Kind::Paint).and_then(|s| files.get(s.path)).and_then(|b| Msg::parse(b).ok());
        materials::copy_wear(&mut pt, ours.as_ref());
        pt
    });
    let sk = skins::write(&mut files, &ident, &car, &k, &secs, &wheels.rim_mats, &mut tex, &templates, paint_tmpl, &finishes)?;
    notes.extend(sk.notes);
    tex.forget();
    notes.extend(identity::apply(&mut files, &ident, &car)?);
    let class = identity::apply_class(&mut files, &ident, &car)?;
    notes.push(format!("identity: class {}", class::label(&class)));
    let phys = physics::write(&mut files, &id, &stem, &car, &frame, o.content.as_deref())?;
    notes.extend(phys.notes);
    // sound: a failed sound stage is rolled back, the donor's (the game's shared) sounds stay
    if let Some(c) = o.content.as_deref().filter(|c| c.is_file()) {
        files.begin();
        match crate::sound::car_stage(&mut files, &id, &car.dir, c, &o.out.join(format!(".sound_{id}"))) {
            Ok(n) => {
                files.commit();
                notes.extend(n);
            }
            Err(e) => {
                files.rollback();
                notes.push(format!("sound: failed ({e:#}) - the donor's sound kept"));
            }
        }
    }
    // sound emitters at AC1's points (sounds.ini [ENGINE] POSITION; docs in sound::slots)
    match crate::sound::slots::car_emitters(car.ini("sounds.ini"), &frame) {
        Some((e, pos, note)) => {
            notes.extend(note);
            let n = crate::sound::slots::place(&mut files, &id, &e)?;
            let p = |v: [f32; 3]| format!("({:.2}, {:.2}, {:.2})", v[0], v[1], v[2]);
            notes.push(format!("sound: emitters ({pos:?} engine) - engine {}, backfire {}, horn {} ({n} slots)", p(e.engine), p(e.backfire), p(e.cog)));
        }
        None => notes.push("sound: no wheel positions - the donor's emitter positions kept".into()),
    }
    let body_bounds = {
        let ep = format!("{base}\\meshes\\{stem}_exterior.mesh");
        files.get(&ep).and_then(|b| Msg::parse(b).ok()).map(|m| {
            let v = |x: Option<Msg>| x.map(|m| [m.f32(1).unwrap_or(0.0), m.f32(2).unwrap_or(0.0), m.f32(3).unwrap_or(0.0)]).unwrap_or([0.0; 3]);
            (v(m.sub(6)), v(m.sub(7)))
        }).unwrap_or(([-1.0, 0.0, -2.0], [1.0, 1.5, 2.0]))
    };
    notes.extend(collider(&mut files, &car, &frame, &id, &stem, body_bounds));
    // the driver last: a failed driver stage is rolled back, the donor's stays
    files.begin();
    match driver::write(&mut files, &id, &car, &frame, rim::Rim::of_car(&insts, &frame).as_ref(), lever::Lever::of_car(&insts, &frame).as_ref()) {
        Ok(n) => {
            files.commit();
            notes.extend(n);
        }
        Err(e) => {
            files.rollback();
            notes.push(format!("driver: failed ({e:#}) - the donor's driver kept"));
        }
    }
    notes.extend(cutouts::write(&mut files, &id, &tex)?);
    let pruned = prune(&mut files, &id);
    notes.extend(tex.notes.iter().cloned());
    notes.push(format!("textures: {} written, {:.0} MB of mips; {} unreferenced donor files pruned", tex.count, tex.bytes as f64 / 1048576.0, pruned));
    let perf = phys.perf;
    let pkg = crate::files::write_mod(&mut files, &o.out, &crate::files::ModMeta {
        id: &id, mech_preset: &ident.mech_preset(), display_name: &ident.display, perf, source_folder: Some(&car.folder), ac1_traction: Some(&phys.derived.ac1_traction),
        property: class.property,
    })?;
    notes.push(format!("done in {:.1} s: {} files -> {}", t0.elapsed().as_secs_f64(), files.map.len(), pkg.display()));
    Ok(Report { id, package: pkg, notes })
}

/// Options with the defaults: the game's content.kspkg; the donor and
/// refmats are left empty and found (or built) by `convert` only when the
/// caller does not name them.
pub fn default_opts(ac1: &Path, out: &Path) -> Opts {
    let c = crate::io::gamedir::evo_content();
    Opts { ac1: ac1.to_path_buf(), out: out.to_path_buf(), id: None, donor_zip: PathBuf::new(), refmats: PathBuf::new(), content: c.is_file().then_some(c) }
}

/// The donor's files the physics stage reads (no meshes, textures, sounds),
/// for `physics_dry_run`.
pub fn physics_donor(donor_zip: &Path) -> Result<std::collections::BTreeMap<String, Vec<u8>>> {
    let d = crate::files::load_donor(donor_zip, identity::DONOR_ID)?;
    Ok(d.map.into_iter().filter(|(k, _)| {
        let l = k.to_lowercase();
        ![".mesh", ".texture", ".texturemips", ".bank", ".dds", ".png"].iter().any(|e| l.ends_with(e))
    }).collect())
}

/// Only the physics stage of one AC1 car, on a copy of the donor's physics
/// files: what the converter would write for its drivetrain, engine, tyres,
/// setup and AI, without building the package (a library sweep).
pub fn physics_dry_run(ac1: &Path, donor: &std::collections::BTreeMap<String, Vec<u8>>, content: Option<&Path>) -> Result<serde_json::Value> {
    let mut car = Car::open(ac1)?;
    script::apply(&mut car);
    let ident = identity::identity(&car, None, &HashSet::default(), &Default::default());
    let mut d = Files::default();
    for (k, v) in donor {
        d.put(k, v.clone());
    }
    let mut files = identity::clone_donor(d, &ident);
    let mut k = car.kn5()?;
    csp::apply(&car.dir, &car.folder, &mut k);
    let frame = frame::Frame::build(&car, &k);
    let r = physics::write(&mut files, &ident.id, &ident.stem, &car, &frame, content)?;
    let cdp = files.find_ci(&format!("{}\\data\\cardata.car", ident.base())).ok_or_else(|| anyhow::anyhow!("no CarData"))?;
    let cd = Msg::parse(files.get(&cdp).unwrap())?;
    let dt = car.ini("drivetrain.ini");
    let sec = |s: &str| dt.section(s).map(|m| m.iter().map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone()))).collect::<serde_json::Map<_, _>>());
    let ctrl: Vec<&String> = car.data.keys().filter(|k| k.starts_with("ctrl_") && (k.contains("awd") || k.contains("lock") || k.contains("diff"))).collect();
    let setup_diff = cd.str(19).and_then(|p| files.get(&p).cloned()).and_then(|b| Msg::parse(&b).ok())
        .and_then(|s| s.sub(1)).and_then(|g| g.sub(4))
        .map(|m| [m.f32(1).unwrap_or(0.0), m.f32(2).unwrap_or(0.0), m.f32(3).unwrap_or(0.0)]);
    let (de, dw) = physics::dtcheck::check(&cd, Some(&r.derived.ac1_traction));
    Ok(serde_json::json!({
        "car": car.folder,
        "ac1": { "traction": r.derived.ac1_traction, "differential": sec("DIFFERENTIAL"), "awd": sec("AWD"), "awd2": sec("AWD2"), "ctrl": ctrl },
        "evo": physics::dtcheck::summary(&cd),
        "setup_diff": setup_diff,
        "check": { "errors": de, "warnings": dw },
        "notes": r.notes.iter().filter(|n| n.contains("drivetrain") || n.contains("AWD") || n.contains("lock")).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod collider_tests {
    use super::*;

    #[test]
    fn box_collider_wraps_the_body() {
        let g = box_collider([-0.9, 0.0, -2.2], [0.9, 1.3, 2.3]);
        assert_eq!(g.idx.len(), 36);
        let lo = (0..3).map(|k| g.verts.iter().map(|v| v.pos[k]).fold(f32::MAX, f32::min)).collect::<Vec<_>>();
        let hi = (0..3).map(|k| g.verts.iter().map(|v| v.pos[k]).fold(f32::MIN, f32::max)).collect::<Vec<_>>();
        assert_eq!((lo[0], lo[2], hi[0], hi[1], hi[2]), (-0.9, -2.2, 0.9, 1.3, 2.3));
        assert!((lo[1] - 0.05).abs() < 1e-6, "lifted off the ground: {}", lo[1]);
        // every face points away from the box centre
        for t in g.idx.chunks(3) {
            let p = |i: u32| g.verts[i as usize].pos;
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            let m = [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0 - 0.675, (a[2] + b[2] + c[2]) / 3.0 - 0.05];
            assert!(n[0] * m[0] + n[1] * m[1] + n[2] * m[2] > 0.0, "inward face {t:?}");
        }
    }
}
