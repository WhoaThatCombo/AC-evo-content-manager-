//! The digital dash (requirements car-lights-leds-display.md): AC1
//! `digital_instruments.ini` items -> an EVO display page in the AC1
//! screens' place.
//!
//! # What the game wants (stock cars and the SDK sample)
//!
//! - `CarActorData.displays` (f11): {f1 html page, f2 display material,
//!   f4 / f5 page size, f9 display enum, f10 custom `.cardisplaysystem`}.
//!   The page renders into a texture the display material shows over the
//!   section's UVs: u to the right, v down. The display materials are opaque
//!   (blendMode 0 on all 80 stock ones): the page is the screen's whole look.
//! - Pages are HTML + CSS + JS (Coherent Gameface): the shared scripts in
//!   `content\cars\common_assets\displays\js`, values bound with
//!   `data-bind-value="..."` over `{{ModelCurrentCar...}}` (`display_speed_kmh`,
//!   `gear`, `rpm`, `water_temperature_c`, `tyre_lf.tyre_pression` (psi),
//!   `g_forces`, `delta_time_ms`, `low_frequency.last_laptime_ms`, ...), the
//!   body driven by `CarDisplay.process({{ModelCurrentCar}})` from
//!   `getNewDisplay` (dark while the ignition is off: `body[data-page=off]`
//!   in common.css). Fonts are files beside the page (`fonts\*.ttf`, CSS
//!   `@font-face`), images `.texture` files (BC7 sRGB) named in the CSS.
//!
//! # From AC1
//!
//! `[ITEM_n]` PARENT (a null - `DISPLAY_DATA*`, also `STEER_HR` itself or
//! any null under it on wheel displays), POSITION (in the null's frame, z
//! included), TYPE, SIZE (the font strip's height, m), COLOR x INTENSITY
//! (r, g, b / 255; dark values are dark text on a lit LCD), FONT (an AC1
//! bitmap font in `content\fonts`), ALIGN, DECIMALS, UNITS, PREFIX /
//! POSTFIX, TYRE_NUMBER, DIRECTION... The null's XY plane is the screen,
//! +Z away from the driver (ks_porsche_911_gt3_rs DISPLAY_DATA_0: x = car
//! left, z = forward), so the driver's left-to-right is the null's -x: the
//! page's u runs along -x, v along -y. AC1 draws a text cell from POSITION
//! up (POSITION.y is the cell's bottom edge) and from POSITION along -x as
//! ALIGN says.
//!
//! # Ours (the page design)
//!
//! One page for the whole car: every cluster of items (items closer than
//! 0.8 character heights, at the same depth, on the same null) gets a
//! rectangle of the page and one quad in its AC1 place, 1.5 mm in front of
//! the item, so the AC1 dials around a digital inset stay visible. The
//! rectangle's background is the AC1 screen surface under it (its texture
//! resampled), so dark text keeps its lit LCD and light text its screen.
//! Text is in the car's own AC1 font (traced to TrueType, `dashfont`), at
//! the AC1 size and colour; RPM_GRAPH is a bar from its AC1 textures.
//! Quads on the steering wheel are skinned to STEER_BASE.

use anyhow::Result;

use crate::ac1::car::Car;
use crate::car::dashfont::BitmapFont;
use crate::car::frame::{self, Frame, M4};
use crate::car::fx;
use crate::files::Files;
use crate::io::pb::{Field, Msg, Val};

#[derive(Clone, Debug)]
pub struct Item {
    pub kind: String,
    /// position in the null's frame (m)
    pub pos: [f64; 3],
    pub size: f64,
    /// the text colour (COLOR / 255 x INTENSITY; above 1 scaled back with the hue kept)
    pub colour: [f32; 3],
    pub font: String,
    pub align: String,
    pub text: String,
    pub prefix: String,
    pub postfix: String,
    pub decimals: Option<usize>,
    pub units: String,
    /// PRESSURE: 0..3 = LF, RF, LR, RR
    pub tyre: usize,
    /// GFORCES: X / Y / Z, ADDSIGN
    pub axis: String,
    pub addsign: bool,
    /// GEAR_COLOR: COLOR_2 from RPM_TRIGGER on
    pub colour2: Option<([f32; 3], f64)>,
    /// RPM_GRAPH
    pub wh: [f64; 2],
    pub rpm_min: f64,
    pub rpm_max: f64,
    pub textures: [Option<String>; 2],
    /// GEAR_TX: the gear its texture shows (TRIGGER: 0 = R, 1 = N, 2 = 1st)
    pub trigger: i32,
}

pub struct Screen {
    pub parent: String,
    /// the null's world (EVO space, datum applied)
    pub world: M4,
    /// the null's AC1 world (no datum)
    pub ac1_world: M4,
    /// on the steering wheel (under STEER_HR)
    pub steer: bool,
    pub items: Vec<Item>,
    /// its clusters at one depth are one quad: they sit on one continuous
    /// screen surface (else the uncovered screen between them showed the
    /// converted mesh's own look beside the page's backdrop)
    pub join: bool,
    /// the whole screen (u0, v0, u1, v1, the null's page metres) a joined
    /// cluster covers at least (the CSP fallback's screen mesh)
    pub area: Option<[f64; 4]>,
    /// rpm / fuel bar segments on it (page rect, depth): a cluster
    /// beside one takes it in, the page draws it (see `backdrop`)
    pub extra: Vec<([f64; 4], f64)>,
}

pub struct DisplayPlan {
    pub screens: Vec<Screen>,
    pub template: Option<Msg>,
    pub limiter: f64,
    pub notes: Vec<String>,
    /// AC1 fonts by name (lower case); None = not found
    pub fonts: Vec<(String, Option<BitmapFont>)>,
    /// cluster backgrounds: (screen, page rect in the null's u / v metres) -> RGBA
    pub backdrops: Vec<Backdrop>,
    /// rpm / fuel bar segments the page draws (lower-case nodes)
    pub series_used: crate::det::HashSet<String>,
}

pub struct Backdrop {
    pub screen: usize,
    pub rect: [f64; 4],
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    /// share of the rect over a screen surface
    pub cover: f32,
    /// the screen textures it shows (tex cache indices)
    pub texs: Vec<usize>,
    /// where the page quad goes (the null's frame, m, +z away from the
    /// driver) when something live sits between the screen and the text
    /// plane: just behind it, with only what is behind baked
    pub quad_z: Option<f64>,
    /// the rpm / fuel bar segments it draws as steps
    pub series: Vec<String>,
    /// a needle turning behind the quad (ks_lamborghini_aventador_sv's
    /// rpm bar arc, masked by the dial in front): the backdrop is baked at
    /// the needle's lowest value and each step is the patch that changes
    /// from the step before, shown from its value up
    pub steps: Vec<Step>,
}

pub struct Step {
    /// the page binding the step follows ("rpm", "display_speed_kmh")
    pub channel: &'static str,
    pub value: f64,
    /// texels of the backdrop
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// A needle (rpm / speed) whose meshes may turn behind a page quad.
pub struct Sweep {
    /// its node (lower case), as in the mesh paths
    obj: String,
    /// the node's AC1 world matrix: the needle turns about its local Z
    wn: frame::M4,
    lut: Vec<(f64, f64)>,
    channel: &'static str,
}

/// Steps a turning needle behind a page is baked in.
const SWEEP_STEPS: usize = 32;

fn lut_at(lut: &[(f64, f64)], v: f64) -> f64 {
    if v <= lut[0].0 {
        return lut[0].1;
    }
    for w in lut.windows(2) {
        if v <= w[1].0 {
            let t = if w[1].0 > w[0].0 { (v - w[0].0) / (w[1].0 - w[0].0) } else { 1.0 };
            return w[0].1 + (w[1].1 - w[0].1) * t;
        }
    }
    lut[lut.len() - 1].1
}

/// Item types the page shows (others are left out with a note).
pub(crate) const SUPPORTED: &[&str] = &["GEAR", "GEAR_COLOR", "SPEED", "RPM", "RPM_GRAPH", "CLOCK", "WATER_TEMP", "OIL_TEMP", "AMBIENT_TEMP", "FUEL", "FUEL_PERC",
    "TURBO_BOOST", "TURBO", "PLACE_HOLDER", "LAPTIME", "LAST_LAP", "BEST_LAP", "CURRENT_LAP", "TC_LEVEL", "ABS_LEVEL", "PRESSURE", "PERF", "GFORCES",
    "FUEL_CONS", "KERS_CHARGE", "EST_LAPS", "MAX_RPM", "GEAR_TX"];

/// Page pixels per metre to start the atlas at (an 8 mm text is 64 px, the
/// height of the AC1 font strips).
const PPM: f64 = 8000.0;
/// Page width; the height grows to fit, up to `MAX_H` (then the scale drops).
const PAGE_W: u32 = 1024;
const MAX_H: u32 = 1024;
/// The page widens to this before the scale drops: stock pages go up to
/// 2048 x 1024 (39 of the 100 stock displays; 1024 x 1024 28). One
/// cluster wider than 128 mm (ks_mclaren_570s's 270 mm screen with its rpm
/// arc) dropped a 1024 page to 3,540 px/m: its 3.5 mm tyre pressures were
/// 12 px high, 8 px of ink.
const PAGE_W_MAX: u32 = 2048;

/// `live`: lower-case node names of LEDs; needle objects are added here.
/// Live parts between the screen and the text plane set the page quad's
/// depth; only what lies behind the quad is baked.
///
/// `series`: AC1 rpm-series / fuel-bar segments (lower-case node ->
/// (binding, value); shown from their value up): the ones beside a
/// cluster are drawn by the page (`DisplayPlan::series_used`).
pub fn prepare(car: &Car, k: &crate::ac1::kn5::Kn5, f: &Frame, insts: &[crate::car::geometry::Inst], files: &Files, id: &str,
               live: &crate::det::HashSet<String>, series: &crate::det::HashMap<String, (&'static str, f32)>) -> DisplayPlan {
    let mut p = DisplayPlan {
        screens: Vec::new(),
        template: files.get(&format!("content\\cars\\{id}\\materials\\INT_DISPLAY.material")).and_then(|b| Msg::parse(b).ok()),
        limiter: car.ini("engine.ini").num("ENGINE_DATA", "LIMITER").unwrap_or(7000.0),
        notes: Vec::new(),
        fonts: Vec::new(),
        backdrops: Vec::new(),
        series_used: Default::default(),
    };
    let steer_nodes = steer_subtree(k);
    let mut live = live.clone();
    let needle_specs = crate::car::needles::car_specs(&car.dir, &car.data, &mut Vec::new());
    live.extend(needle_specs.iter().map(|n| n.object.to_lowercase()));
    // rpm / speed needles: the frame of the node AC1 turns
    let sweeps: Vec<Sweep> = needle_specs.iter().filter(|n| n.lut.len() >= 2 && (n.field == 1 || n.field == 3)).filter_map(|n| {
        let o = n.object.to_lowercase();
        let wn = f.node_world.iter().find(|(k, _)| k.eq_ignore_ascii_case(&o)).map(|(_, m)| *m)?;
        let mut lut = n.lut.clone();
        lut.sort_by(|a, b| a.0.total_cmp(&b.0));
        Some(Sweep { obj: o, wn, lut, channel: if n.field == 1 { "rpm" } else { "display_speed_kmh" } })
    }).collect();
    let di = car.ini("digital_instruments.ini");
    let mut skipped: Vec<String> = Vec::new();
    for (sec, kv) in di.sections.iter() {
        if !sec.starts_with("ITEM_") {
            continue;
        }
        let kind = kv.get("TYPE").map(|s| s.trim().to_uppercase()).unwrap_or_default();
        if !SUPPORTED.contains(&kind.as_str()) {
            if !skipped.contains(&kind) {
                skipped.push(kind);
            }
            continue;
        }
        let parent = kv.get("PARENT").map(|s| s.trim().to_string()).unwrap_or_default();
        let Some(aw) = null_world(&f.node_world, &k.root.name, &parent) else {
            p.notes.push(format!("display: {sec} parent {parent} is not in the kn5"));
            continue;
        };
        if zero_high(&kind, kv.get("SIZE").map(|s| s.as_str())) {
            continue;
        }
        // a car-frame item over no surface: a template's leftover
        // (nohesi_bmw_f90_m5cs_vlct's ITEM_35..39, PARENT= at the car's
        // origin, 4 mm off the ground); drawn, its quad stood in the floor
        let root = parent.is_empty() || (parent.eq_ignore_ascii_case("NULL") && !f.node_world.keys().any(|n| n.eq_ignore_ascii_case(&parent)));
        let parent = if parent.is_empty() { "NULL".to_string() } else { parent };
        if root {
            let v = kv.get("POSITION").map(|s| crate::ac1::ini::nums_of(s)).unwrap_or_default();
            let h = kv.get("SIZE").and_then(|s| crate::ac1::ini::num_of(s)).unwrap_or(0.01).abs();
            let c = [v.first().copied().unwrap_or(0.0), v.get(1).copied().unwrap_or(0.0) + h / 2.0, v.get(2).copied().unwrap_or(0.0)];
            if !over_surface(insts, &aw, frame::xform(&aw, c)) {
                p.notes.push(format!("display: {sec} (no PARENT) lies over no surface at {:.3}, {:.3}, {:.3} - left out", c[0], c[1], c[2]));
                continue;
            }
        }
        // a scaled null (aw_nissan_silvia_specr_sp_alt's DISPLAY_DATA is
        // 0.01: POSITION -0.6, -0.75, 0.5 and SIZE 1 are centimetres): the
        // scale goes into the item, so the screen's frame is in metres
        let (aw, sc) = unscaled(&aw);
        let v = kv.get("POSITION").map(|s| crate::ac1::ini::nums_of(s)).unwrap_or_default();
        let num = |k: &str, d: f64| kv.get(k).and_then(|s| crate::ac1::ini::num_of(s)).unwrap_or(d);
        let colour = |ck: &str, ik: &str| {
            let c = fx::rgb(kv.get(ck));
            let i = num(ik, 1.0) as f32;
            let c = [c[0] / 255.0 * i, c[1] / 255.0 * i, c[2] / 255.0 * i];
            let m = c[0].max(c[1]).max(c[2]);
            if m > 1.0 { [c[0] / m, c[1] / m, c[2] / m] } else { c }
        };
        let col = if kv.get("COLOR").is_none() { [1.0; 3] } else { colour("COLOR", "INTENSITY") };
        let tex = |k: &str| kv.get(k).and_then(|n| crate::ac1::car::find_ci(&car.dir.join("texture"), n.trim()).or_else(|| crate::ac1::car::find_ci(&car.dir, n.trim()))).map(|p| p.to_string_lossy().into_owned());
        let s = |k: &str| kv.get(k).map(|s| s.trim().to_string()).unwrap_or_default();
        let font = s("FONT").to_lowercase();
        if !font.is_empty() && !p.fonts.iter().any(|(n, _)| *n == font) {
            let bf = crate::car::dashfont::load(&car.dir, &font);
            if bf.is_none() {
                p.notes.push(format!("display: AC1 font {font} not found - a stand-in font"));
            }
            p.fonts.push((font.clone(), bf));
        }
        let item = Item {
            kind: if kind == "TURBO" { "TURBO_BOOST".into() } else { kind.clone() },
            pos: [v.first().copied().unwrap_or(0.0) * sc[0], v.get(1).copied().unwrap_or(0.0) * sc[1], v.get(2).copied().unwrap_or(0.0) * sc[2]],
            // (AC1's own size, however small: ks_lamborghini_huracan_performante's
            // 1 mm GEAR under its GEAR_TX pictures grew 2 mm and 0.5 mm higher)
            size: (num("SIZE", 0.01).abs() * sc[1]).max(1e-4),
            colour: col,
            font,
            align: s("ALIGN").to_uppercase(),
            text: s("TEXT"),
            // CSP-era cars quote them (bdc_streetspec_miata_v4: POSTFIX="0")
            prefix: unquote(s("PREFIX")),
            postfix: unquote(s("POSTFIX")),
            decimals: kv.get("DECIMALS").and_then(|v| crate::ac1::ini::num_of(v)).map(|d| d.clamp(0.0, 4.0) as usize),
            units: s("UNITS").to_uppercase(),
            tyre: num("TYRE_NUMBER", 0.0).clamp(0.0, 3.0) as usize,
            axis: s("DIRECTION").to_uppercase(),
            addsign: num("ADDSIGN", 0.0) != 0.0,
            colour2: if kind == "GEAR_COLOR" && kv.get("COLOR_2").is_some() { Some((colour("COLOR_2", "INTENSITY_2"), num("RPM_TRIGGER", p.limiter))) } else { None },
            wh: [num("WIDTH", 0.1).abs() * sc[0], num("HEIGHT", 0.02).abs() * sc[1]],
            rpm_min: num("RPM_MIN", 0.0),
            rpm_max: num("RPM_MAX", p.limiter),
            textures: [tex("TEXTURE_BASE"), tex("TEXTURE_TOP")],
            trigger: num("TRIGGER", -9.0) as i32,
        };
        match p.screens.iter_mut().find(|s| s.parent.eq_ignore_ascii_case(&parent)) {
            Some(s) => s.items.push(item),
            None => p.screens.push(Screen {
                steer: steer_nodes.iter().any(|n| n.eq_ignore_ascii_case(&parent)),
                parent, world: f.evo_m(&aw), ac1_world: aw, items: vec![item], join: false, area: None, extra: Vec::new(),
            }),
        }
    }
    merge_coplanar(&mut p.screens, &p.fonts, &mut p.notes);
    // a CSP scriptable display (Lua, not convertible) and no AC1 items: a
    // fallback page with gear / speed / rpm on its screen
    if p.screens.is_empty() {
        if let Some(mut s) = csp_fallback(car, insts, &mut p.notes) {
            s.world = f.evo_m(&s.ac1_world);
            p.screens.push(s);
        }
    }
    // rpm / fuel bar segments facing the screen at its depth: a cluster
    // beside them takes them in (bmw_m3_gt2's 61 LCD_STEP_ bar segments
    // beside its gear / speed, ks_nissan_gtr_gt3's TAG_ arc): AC1 shows a
    // dark segment from its rpm up, which an EVO LED (light only) cannot
    for s in p.screens.iter_mut() {
        s.extra = bar_segments(s, insts, series);
    }
    merge_grown(&mut p.screens, &p.fonts, insts, series, &mut p.notes);
    // the screen surfaces under every cluster
    let mut tex_cache: Vec<(String, Option<crate::io::texture::Image>)> = Vec::new();
    for si in 0..p.screens.len() {
        let cs = clusters(&p.screens[si], &p.fonts);
        let singles: Vec<Option<Backdrop>> = cs.iter().map(|c| backdrop(k, insts, &live, series, &sweeps, &p.screens[si], c.rect, c.z, &mut tex_cache)).collect();
        // one quad when the whole span between the clusters is covered by
        // the surfaces under the clusters themselves (an LCD and its printed
        // boxes; not the dash plastic between separate screens)
        if (cs.len() > 1 || p.screens[si].area.is_some()) && cs.iter().all(|c| (c.z - cs[0].z).abs() < 0.002) {
            let seen: Vec<usize> = singles.iter().flatten().flat_map(|b| b.texs.iter().copied()).collect();
            p.screens[si].join = true;
            let j = clusters(&p.screens[si], &p.fonts);
            match backdrop(k, insts, &live, series, &sweeps, &p.screens[si], j[0].rect, j[0].z, &mut tex_cache) {
                Some(b) if b.cover > 0.97 && b.texs.iter().all(|t| seen.contains(t)) => {
                    p.backdrops.push(Backdrop { screen: si, ..b });
                    continue;
                }
                b => p.notes.push(format!("display: screen {} kept as {} quads ({} surface(s) under the span, {} under the clusters, covered {:.0}%)",
                    p.screens[si].parent, cs.len(), b.as_ref().map_or(0, |b| b.texs.len()), seen.len(), b.as_ref().map_or(0.0, |b| b.cover * 100.0))),
            }
            p.screens[si].join = false;
        }
        for b in singles.into_iter().flatten() {
            p.backdrops.push(Backdrop { screen: si, ..b });
        }
    }
    p.series_used = p.backdrops.iter().flat_map(|b| b.series.iter().cloned()).collect();
    if !p.series_used.is_empty() {
        p.notes.push(format!("display: {} rpm / fuel bar segment(s) drawn by the page ({} step(s))", p.series_used.len(),
            p.backdrops.iter().map(|b| b.steps.len()).sum::<usize>()));
    }
    skipped.sort();
    p.notes.push(format!("display: {} screen(s), {} item(s){}{}", p.screens.len(), p.screens.iter().map(|s| s.items.len()).sum::<usize>(),
        if p.screens.iter().any(|s| s.steer) { ", on the steering wheel too" } else { "" },
        if skipped.is_empty() { String::new() } else { format!(", types left out: {}", skipped.join(" ")) }));
    p
}

/// An item's PARENT null's AC1 world: the named node, or with no PARENT
/// (or NULL) the car's own frame, POSITION in kn5 space (lotus_98t's
/// PARENT=NULL items at 0.035, 0.635, 0.955 lie on its dash LCD, the
/// screen mesh under 98% of their cells; nohesi_ct5v's have no PARENT).
fn null_world(nodes: &std::collections::BTreeMap<String, M4>, root: &str, parent: &str) -> Option<M4> {
    let named = nodes.iter().find(|(n, _)| !parent.is_empty() && n.eq_ignore_ascii_case(parent)).map(|(_, m)| *m);
    named.or_else(|| (parent.is_empty() || parent.eq_ignore_ascii_case("NULL")).then(|| nodes.get(root).copied().unwrap_or(frame::I4)))
}

/// A surface facing along a frame's z (a screen, not a side) within 3 cm
/// of depth under a point (AC1 space).
fn over_surface(insts: &[crate::car::geometry::Inst], w: &M4, at: [f64; 3]) -> bool {
    let Some(inv) = frame::inv(w) else { return false };
    let q = frame::xform(&inv, at);
    insts.iter().any(|i| {
        let m = frame::mul(&i.world, &inv);
        let n = i.mesh.vertex_count;
        let local: Vec<[f64; 3]> = (0..n).map(|v| {
            let p = i.mesh.position(v);
            frame::xform(&m, [p[0] as f64, p[1] as f64, p[2] as f64])
        }).collect();
        (0..i.mesh.index_count() / 3).any(|t| {
            let ix = [i.mesh.index(t * 3) as usize, i.mesh.index(t * 3 + 1) as usize, i.mesh.index(t * 3 + 2) as usize];
            if ix.iter().any(|&v| v >= n) {
                return false;
            }
            let p = ix.map(|v| local[v]);
            if p.iter().any(|v| (v[2] - q[2]).abs() > REACH) {
                return false;
            }
            let nn = cross3(sub3(p[1], p[0]), sub3(p[2], p[0]));
            let l = dot3(nn, nn).sqrt();
            l > 1e-12 && nn[2].abs() / l >= 0.9 && inside(p.map(|v| [v[0], v[1]]), q[0], q[1])
        })
    })
}

/// A text item with SIZE 0: AC1 draws it zero high (nohesi_audi_rs6_c8's
/// three spare GEAR items); the minimum height showed it.
fn zero_high(kind: &str, size: Option<&str>) -> bool {
    kind != "RPM_GRAPH" && kind != "GEAR_TX" && size.and_then(crate::ac1::ini::num_of) == Some(0.0)
}

/// Screens on one plane whose cluster quads would overlap become one
/// screen in the first null's frame, so the overlapping cells share a
/// cluster: as two quads the front one's opaque backdrop hid the other's
/// text (bmw_m4_gt3: DISPLAY_GEAR2's gear cell runs down over
/// DISPLAY_SPEED's speed; AC1 draws text without a backdrop).
fn merge_coplanar(screens: &mut Vec<Screen>, fonts: &[(String, Option<BitmapFont>)], notes: &mut Vec<String>) {
    let mut a = 0;
    while a < screens.len() {
        let mut merged = false;
        let mut b = a + 1;
        while b < screens.len() {
            match coplanar_items(&screens[a], &screens[b], fonts) {
                Some(items) => {
                    notes.push(format!("display: screen {} joins {} (one plane, overlapping cells)", screens[b].parent, screens[a].parent));
                    screens[a].items.extend(items);
                    screens.remove(b);
                    merged = true;
                }
                None => b += 1,
            }
        }
        if !merged {
            a += 1;
        }
    }
}

/// The rpm / fuel bar segments (`series` nodes) lying flat on a screen:
/// their page rect (the null's u / v metres) and depth.
fn bar_segments(s: &Screen, insts: &[crate::car::geometry::Inst],
                series: &crate::det::HashMap<String, (&'static str, f32)>) -> Vec<([f64; 4], f64)> {
    let mut out = Vec::new();
    let Some(inv) = frame::inv(&s.ac1_world) else { return out };
    for i in insts.iter().filter(|i| series.contains_key(&i.node.to_lowercase())) {
        let m = frame::mul(&i.world, &inv);
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for v in 0..i.mesh.vertex_count {
            let q = i.mesh.position(v);
            let w = frame::xform(&m, [q[0] as f64, q[1] as f64, q[2] as f64]);
            for c in 0..3 {
                lo[c] = lo[c].min(w[c]);
                hi[c] = hi[c].max(w[c]);
            }
        }
        // a small flat part facing the screen's way
        if lo[0] <= hi[0] && hi[2] - lo[2] < 0.01 && hi[0] - lo[0] < 0.06 && hi[1] - lo[1] < 0.06 {
            out.push(([-hi[0], -hi[1], -lo[0], -lo[1]], (lo[2] + hi[2]) / 2.0));
        }
    }
    out
}

/// Screens on one plane whose clusters, grown over the bar segments beside
/// them, would overlap become one screen (as `merge_coplanar`, which looks
/// at the cells alone): two quads, the front one's opaque backdrop hid the
/// other's text (ks_mclaren_570s: DISPLAY_DATA_R's fuel cell took in the
/// rpm arc over the centre and covered DISPLAY_DATA's gear and speed).
fn merge_grown(screens: &mut Vec<Screen>, fonts: &[(String, Option<BitmapFont>)], insts: &[crate::car::geometry::Inst],
               series: &crate::det::HashMap<String, (&'static str, f32)>, notes: &mut Vec<String>) {
    'again: loop {
        let cs: Vec<Vec<Cluster>> = screens.iter().map(|s| clusters(s, fonts)).collect();
        for a in 0..screens.len() {
            for b in 0..screens.len() {
                if a == b || !parallel(&screens[a], &screens[b]) {
                    continue;
                }
                let Some(inv) = frame::inv(&screens[a].ac1_world) else { continue };
                // b's rects in a's frame (bounding box of the corners)
                let m = frame::mul(&screens[b].ac1_world, &inv);
                let hit = cs[b].iter().any(|cb| {
                    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
                    for (u, v) in [(cb.rect[0], cb.rect[1]), (cb.rect[2], cb.rect[1]), (cb.rect[0], cb.rect[3]), (cb.rect[2], cb.rect[3])] {
                        let w = frame::xform(&m, [-u, -v, cb.z]);
                        let q = [-w[0], -w[1], w[2]];
                        for c in 0..3 {
                            lo[c] = lo[c].min(q[c]);
                            hi[c] = hi[c].max(q[c]);
                        }
                    }
                    cs[a].iter().any(|ca| {
                        let r = ca.rect;
                        (ca.z - (lo[2] + hi[2]) / 2.0).abs() < 0.01 && r[0] < hi[0] && lo[0] < r[2] && r[1] < hi[1] && lo[1] < r[3]
                    })
                });
                if !hit {
                    continue;
                }
                notes.push(format!("display: screen {} joins {} (one plane, quads grown over the bar segments overlap)",
                    screens[b].parent, screens[a].parent));
                let items: Vec<Item> = screens[b].items.iter().map(|it| {
                    let mut it = it.clone();
                    it.pos = frame::xform(&m, it.pos);
                    it
                }).collect();
                screens[a].items.extend(items);
                screens.remove(b);
                let a = if b < a { a - 1 } else { a };
                screens[a].extra = bar_segments(&screens[a], insts, series);
                continue 'again;
            }
        }
        return;
    }
}

/// Two screens that may share a page: the same wheel or not, nulls facing
/// within 20 deg, neither a joined / CSP screen.
fn parallel(a: &Screen, b: &Screen) -> bool {
    if a.steer != b.steer || a.join || b.join || a.area.is_some() || b.area.is_some() {
        return false;
    }
    (0..3).all(|r| (0..3).map(|c| a.ac1_world[r * 4 + c] * b.ac1_world[r * 4 + c]).sum::<f64>() >= 0.94)
}

/// `b`'s items in `a`'s frame when the two nulls face within 20 deg of one
/// another and one of `b`'s cluster quads overlaps one of `a`'s within
/// 1 cm of depth. `b`'s text is then drawn on `a`'s plane
/// (bmw_m4_gt3_acc's GEAR / SPEED / RPM frames on one display are tilted
/// 5 / 10 / 17.5 deg).
fn coplanar_items(a: &Screen, b: &Screen, fonts: &[(String, Option<BitmapFont>)]) -> Option<Vec<Item>> {
    if !parallel(a, b) {
        return None;
    }
    let m = frame::mul(&b.ac1_world, &frame::inv(&a.ac1_world)?);
    let items: Vec<Item> = b.items.iter().map(|it| {
        let mut it = it.clone();
        it.pos = frame::xform(&m, it.pos);
        it
    }).collect();
    items.iter().any(|x| a.items.iter().any(|y| quads_overlap(x, y, fonts))).then_some(items)
}

/// Two items' cluster quads (their cells plus the 0.3-size margin) overlap,
/// within 1 cm of depth.
fn quads_overlap(x: &Item, y: &Item, fonts: &[(String, Option<BitmapFont>)]) -> bool {
    let (ex, ey) = (extent(x, fonts), extent(y, fonts));
    let g = 0.3 * (x.size + y.size);
    (x.pos[2] - y.pos[2]).abs() < 0.01 && ex.0 - g < ey.1 && ey.0 - g < ex.1 && ex.2 - g < ey.3 && ey.2 - g < ex.3
}

/// A node's world without its scale, and the scale per local axis.
fn unscaled(m: &M4) -> (M4, [f64; 3]) {
    let mut o = *m;
    let mut sc = [1.0; 3];
    for r in 0..3 {
        let l = (m[r * 4] * m[r * 4] + m[r * 4 + 1] * m[r * 4 + 1] + m[r * 4 + 2] * m[r * 4 + 2]).sqrt();
        if l > 1e-9 && (l - 1.0).abs() > 1e-3 {
            sc[r] = l;
            for c in 0..3 {
                o[r * 4 + c] = m[r * 4 + c] / l;
            }
        }
    }
    (o, sc)
}

/// A CSP `MESHES` pattern (`?` one character, `*` any run), case-insensitive.
fn glob(pat: &str, name: &str) -> bool {
    fn go(p: &[u8], n: &[u8]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some(b'*') => (0..=n.len()).any(|i| go(&p[1..], &n[i..])),
            Some(b'?') => !n.is_empty() && go(&p[1..], &n[1..]),
            Some(c) => n.first().is_some_and(|d| d.eq_ignore_ascii_case(c)) && go(&p[1..], &n[1..]),
        }
    }
    go(pat.as_bytes(), name.as_bytes())
}

/// CSP `[SCRIPTABLE_DISPLAY_...]` screens: their Lua draws the page, which
/// a game page cannot run. The biggest screen (in the cockpit or not:
/// hiroya_minowa_frs_public's int_dash_screen is outside COCKPIT_HR) (scripts named
/// like flags / position / LEDs / mirrors left out) gets a plain page:
/// gear in the middle, rpm above, speed below, white on its own surface.
/// The frame is the mesh's plane: x against its texture's u, y against v
/// (up), +z away from the driver, like an AC1 display null.
fn csp_fallback(car: &Car, insts: &[crate::car::geometry::Inst], notes: &mut Vec<String>) -> Option<Screen> {
    let (_, secs) = fx::csp_config(car)?;
    let disp: Vec<&fx::CspSection> = secs.iter().filter(|s| s.name.starts_with("SCRIPTABLE_DISPLAY")).collect();
    if disp.is_empty() {
        return None;
    }
    let skip = ["flag", "position", "led", "mirror", "camera", "light", "logo"];
    let mut best: Option<(f64, Vec<usize>)> = None;
    for s in &disp {
        let script = s.get("SCRIPT").unwrap_or("").to_lowercase();
        if skip.iter().any(|w| script.contains(w)) || s.get("ACTIVE").is_some_and(|v| v.trim() == "0") {
            continue;
        }
        let pats: Vec<String> = s.get("MESHES").unwrap_or("").split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
        let hit: Vec<usize> = insts.iter().enumerate().filter(|(_, i)| i.under == crate::car::geometry::Under::Body && pats.iter().any(|p| glob(p, &i.node))).map(|(n, _)| n).collect();
        if hit.is_empty() {
            continue;
        }
        let area: f64 = hit.iter().map(|&n| mesh_area(&insts[n])).sum();
        if best.as_ref().map_or(true, |b| area > b.0) {
            best = Some((area, hit));
        }
    }
    let (_, hit) = best?;
    // the plane: area-weighted dP/du, dP/dv and normal over the triangles
    let (mut du, mut dv, mut nn, mut c, mut wsum) = ([0f64; 3], [0f64; 3], [0f64; 3], [0f64; 3], 0f64);
    let mut pts: Vec<[f64; 3]> = Vec::new();
    for &n in &hit {
        let i = &insts[n];
        let w: Vec<[f64; 3]> = (0..i.mesh.vertex_count).map(|v| {
            let p = i.mesh.position(v);
            frame::xform(&i.world, [p[0] as f64, p[1] as f64, p[2] as f64])
        }).collect();
        for t in 0..i.mesh.index_count() / 3 {
            let ix = [i.mesh.index(t * 3) as usize, i.mesh.index(t * 3 + 1) as usize, i.mesh.index(t * 3 + 2) as usize];
            if ix.iter().any(|&v| v >= w.len()) {
                continue;
            }
            let (p0, p1, p2) = (w[ix[0]], w[ix[1]], w[ix[2]]);
            let (t0, t1, t2) = (i.mesh.uv(ix[0]), i.mesh.uv(ix[1]), i.mesh.uv(ix[2]));
            let e1 = sub3(p1, p0);
            let e2 = sub3(p2, p0);
            let (s1, s2) = ([(t1[0] - t0[0]) as f64, (t1[1] - t0[1]) as f64], [(t2[0] - t0[0]) as f64, (t2[1] - t0[1]) as f64]);
            let det = s1[0] * s2[1] - s2[0] * s1[1];
            let cr = cross3(e1, e2);
            let a = dot3(cr, cr).sqrt() * 0.5;
            if a < 1e-10 || det.abs() < 1e-12 {
                continue;
            }
            let r = 1.0 / det;
            for k in 0..3 {
                du[k] += a * (e1[k] * s2[1] - e2[k] * s1[1]) * r;
                dv[k] += a * (e2[k] * s1[0] - e1[k] * s2[0]) * r;
                c[k] += a * (p0[k] + p1[k] + p2[k]) / 3.0;
            }
            // one side: the normal the forward way (AC1 +z = forward)
            let s = if cr[2] < 0.0 { -1.0 } else { 1.0 };
            for k in 0..3 {
                nn[k] += cr[k] * s;
            }
            wsum += a;
        }
        pts.extend(w);
    }
    if wsum <= 0.0 {
        return None;
    }
    let c = c.map(|x| x / wsum);
    let z = norm3(nn);
    // y: up the page (against v), then x: against u, both in the plane
    let y = norm3(sub3(dv.map(|x| -x), z.map(|q| q * dot3(dv.map(|x| -x), z))));
    let xr = du.map(|x| -x);
    let x = norm3(sub3(sub3(xr, z.map(|q| q * dot3(xr, z))), y.map(|q| q * dot3(xr, y))));
    if dot3(x, x) < 0.5 || dot3(y, y) < 0.5 {
        return None;
    }
    let ac1_world: M4 = [
        x[0], x[1], x[2], 0.0,
        y[0], y[1], y[2], 0.0,
        z[0], z[1], z[2], 0.0,
        c[0], c[1], c[2], 1.0,
    ];
    // extent in that frame
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in &pts {
        let d = sub3(*p, c);
        let l = [dot3(d, x), dot3(d, y), dot3(d, z)];
        for k in 0..3 {
            lo[k] = lo[k].min(l[k]);
            hi[k] = hi[k].max(l[k]);
        }
    }
    let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
    if w < 0.02 || h < 0.01 {
        return None;
    }
    let cx = (lo[0] + hi[0]) / 2.0;
    let cy = (lo[1] + hi[1]) / 2.0;
    let zf = lo[2];
    let item = |kind: &str, size: f64, y: f64| Item {
        kind: kind.into(), pos: [cx, y, zf], size, colour: [1.0; 3], font: String::new(), align: "CENTER".into(),
        text: String::new(), prefix: String::new(), postfix: String::new(), decimals: None, units: String::new(), tyre: 0,
        axis: String::new(), addsign: false, colour2: None, wh: [0.0; 2], rpm_min: 0.0, rpm_max: 0.0, textures: [None, None], trigger: 0,
    };
    // the stand-in font's digits run past their cell: room between rows
    let g = (0.36 * h).min(0.9 * w);
    let small = (0.15 * h).min(0.25 * w);
    let items = vec![
        item("GEAR", g, cy - g / 2.0),
        item("RPM", small, hi[1] - 0.06 * h - small),
        item("SPEED", small, lo[1] + 0.06 * h),
    ];
    let names: Vec<&str> = hit.iter().map(|&n| insts[n].node.as_str()).collect();
    notes.push(format!("display: CSP scriptable display ({} Lua screen(s)) - a fallback page (gear, speed, rpm) on {}", disp.len(), names.join(" ")));
    // a CSP screen is on the wheel when its mesh is
    let steer = hit.iter().any(|&n| insts[n].steer);
    Some(Screen { parent: format!("csp:{}", names.first().copied().unwrap_or("")), world: ac1_world, ac1_world, steer, items, join: false,
        area: Some([-hi[0], -hi[1], -lo[0], -lo[1]]), extra: Vec::new() })
}

fn mesh_area(i: &crate::car::geometry::Inst) -> f64 {
    let w: Vec<[f64; 3]> = (0..i.mesh.vertex_count).map(|v| {
        let p = i.mesh.position(v);
        frame::xform(&i.world, [p[0] as f64, p[1] as f64, p[2] as f64])
    }).collect();
    (0..i.mesh.index_count() / 3).map(|t| {
        let ix = [i.mesh.index(t * 3) as usize, i.mesh.index(t * 3 + 1) as usize, i.mesh.index(t * 3 + 2) as usize];
        if ix.iter().any(|&v| v >= w.len()) {
            return 0.0;
        }
        let cr = cross3(sub3(w[ix[1]], w[ix[0]]), sub3(w[ix[2]], w[ix[0]]));
        dot3(cr, cr).sqrt() * 0.5
    }).sum()
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm3(a: [f64; 3]) -> [f64; 3] {
    let l = dot3(a, a).sqrt();
    if l < 1e-12 { [0.0; 3] } else { a.map(|x| x / l) }
}

/// Every node name in the STEER_HR subtrees (STEER_HR included).
fn steer_subtree(k: &crate::ac1::kn5::Kn5) -> Vec<String> {
    fn walk(n: &crate::ac1::kn5::Node, inside: bool, out: &mut Vec<String>) {
        let inside = inside || n.name.eq_ignore_ascii_case("STEER_HR");
        if inside {
            out.push(n.name.clone());
        }
        for c in &n.children {
            walk(c, inside, out);
        }
    }
    let mut out = Vec::new();
    walk(&k.root, false, &mut out);
    out
}

// ------------------------------------------------------------------- text --

/// A string as wide as the widest the item shows (for its box).
pub(crate) fn sample(it: &Item) -> String {
    let d = |n: usize| if n == 0 { String::new() } else { format!(".{}", "8".repeat(n)) };
    let body = match it.kind.as_str() {
        "GEAR" | "GEAR_COLOR" => "N".to_string(),
        "SPEED" => format!("888{}", d(it.decimals.unwrap_or(0))),
        "RPM" | "MAX_RPM" => "88888".into(),
        "CLOCK" => "88:88".into(),
        "LAPTIME" | "LAST_LAP" | "BEST_LAP" => "8:88.888".into(),
        "WATER_TEMP" | "OIL_TEMP" | "AMBIENT_TEMP" => format!("188{}", d(it.decimals.unwrap_or(0))),
        "FUEL" | "FUEL_PERC" => format!("188{}", d(it.decimals.unwrap_or(0))),
        "KERS_CHARGE" => format!("188{}", d(it.decimals.unwrap_or(1))),
        "TURBO_BOOST" => format!("8{}", d(it.decimals.unwrap_or(1))),
        "PRESSURE" => format!("88{}", d(it.decimals.unwrap_or(1))),
        "PERF" => format!("+8{}", d(it.decimals.unwrap_or(2))),
        "GFORCES" => format!("+8{}", d(it.decimals.unwrap_or(1))),
        "FUEL_CONS" | "EST_LAPS" => format!("88{}", d(it.decimals.unwrap_or(1))),
        "CURRENT_LAP" => "88".into(),
        "TC_LEVEL" | "ABS_LEVEL" => "8".into(),
        _ => it.text.clone(),
    };
    format!("{}{}{}", it.prefix, body, it.postfix)
}

/// Text width (m) in the item's font.
fn text_width(it: &Item, s: &str, fonts: &[(String, Option<BitmapFont>)]) -> f64 {
    match fonts.iter().find(|(n, _)| *n == it.font).and_then(|(_, f)| f.as_ref()) {
        Some(f) => f.width(s) * it.size,
        None => s.chars().count().max(1) as f64 * 0.6 * it.size,
    }
}

fn unquote(s: String) -> String {
    match s.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        Some(t) => t.to_string(),
        None => s,
    }
}

/// Item extent in page axes (u = -x, v = -y of the null): (u0, u1, v0, v1);
/// the text cell sits on POSITION (its bottom edge).
fn extent(it: &Item, fonts: &[(String, Option<BitmapFont>)]) -> (f64, f64, f64, f64) {
    let (u, v) = (-it.pos[0], -it.pos[1]);
    if it.kind == "RPM_GRAPH" || it.kind == "GEAR_TX" {
        return (u, u + it.wh[0], v - it.wh[1], v);
    }
    let w = text_width(it, &sample(it), fonts);
    let (a, b) = match it.align.as_str() {
        "CENTER" => (u - w / 2.0, u + w / 2.0),
        "RIGHT" => (u - w, u),
        _ => (u, u + w),
    };
    (a, b, v - it.size, v)
}

struct Cluster {
    items: Vec<usize>,
    /// u0, v0, u1, v1 (m, the null's page axes), margin included
    rect: [f64; 4],
    /// depth in the null's frame (m)
    z: f64,
}

/// Items closer than 0.8 character heights and within 1 mm of depth share
/// a cluster (one quad).
fn clusters(s: &Screen, fonts: &[(String, Option<BitmapFont>)]) -> Vec<Cluster> {
    let ext: Vec<(f64, f64, f64, f64)> = s.items.iter().map(|it| extent(it, fonts)).collect();
    let mut group: Vec<usize> = (0..ext.len()).collect();
    fn root(g: &mut [usize], i: usize) -> usize {
        let mut r = i;
        while g[r] != r {
            r = g[r];
        }
        g[i] = r;
        r
    }
    for a in 0..ext.len() {
        for b in a + 1..ext.len() {
            let gap = s.items[a].size.max(s.items[b].size) * 0.8;
            let (ea, eb) = (ext[a], ext[b]);
            let near = ea.0 - gap < eb.1 && eb.0 - gap < ea.1 && ea.2 - gap < eb.3 && eb.2 - gap < ea.3;
            // (quads that would overlap share one whatever the depth: the
            // front one's backdrop would hide the other's text)
            if near && ((s.items[a].pos[2] - s.items[b].pos[2]).abs() < 0.001 || quads_overlap(&s.items[a], &s.items[b], fonts)) {
                let (ra, rb) = (root(&mut group, a), root(&mut group, b));
                group[ra] = rb;
            }
        }
    }
    if s.join {
        // one continuous screen surface (prepare): every item one cluster
        let n = ext.len();
        group = vec![0; n];
    }
    loop {
        let mut out: Vec<Cluster> = Vec::new();
        let mut roots: Vec<usize> = Vec::new();
        for i in 0..ext.len() {
            let r = root(&mut group, i);
            match roots.iter().position(|x| *x == r) {
                Some(j) => out[j].items.push(i),
                None => {
                    roots.push(r);
                    out.push(Cluster { items: vec![i], rect: [0.0; 4], z: 0.0 });
                }
            }
        }
        for c in &mut out {
            let (mut a0, mut a1, mut b0, mut b1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
            let mut sz: f64 = 0.0;
            for &k in &c.items {
                a0 = a0.min(ext[k].0);
                a1 = a1.max(ext[k].1);
                b0 = b0.min(ext[k].2);
                b1 = b1.max(ext[k].3);
                sz = sz.max(s.items[k].size.max(if s.items[k].kind == "RPM_GRAPH" { 0.0 } else { 0.0 }));
            }
            let m = (sz * 0.3).max(0.001);
            c.rect = [a0 - m, b0 - m, a1 + m, b1 + m];
            if let Some(a) = s.area.filter(|_| s.join) {
                c.rect = [c.rect[0].min(a[0]), c.rect[1].min(a[1]), c.rect[2].max(a[2]), c.rect[3].max(a[3])];
            }
            c.z = c.items.iter().map(|&k| s.items[k].pos[2]).sum::<f64>() / c.items.len() as f64;
            // rpm-series segments within 3 cm (a bar beside the text), chained
            let mut taken = vec![false; s.extra.len()];
            loop {
                let mut grew = false;
                for (e, (r, z)) in s.extra.iter().enumerate() {
                    let g = 0.03;
                    if !taken[e] && (z - c.z).abs() < REACH && r[0] < c.rect[2] + g && r[2] > c.rect[0] - g && r[1] < c.rect[3] + g && r[3] > c.rect[1] - g {
                        c.rect = [c.rect[0].min(r[0]), c.rect[1].min(r[1]), c.rect[2].max(r[2]), c.rect[3].max(r[3])];
                        taken[e] = true;
                        grew = true;
                    }
                }
                if !grew {
                    break;
                }
            }
        }
        // quads grown over the same bar segments (ks_maserati_levante's
        // gear and speed both took its fuel / water bars) overlap: the one
        // drawn last hid the other's text. One cluster then.
        let mut merged = false;
        for a in 0..out.len() {
            for b in a + 1..out.len() {
                let (ra, rb) = (out[a].rect, out[b].rect);
                if ra[0] < rb[2] && rb[0] < ra[2] && ra[1] < rb[3] && rb[1] < ra[3] {
                    let (x, y) = (root(&mut group, out[a].items[0]), root(&mut group, out[b].items[0]));
                    if x != y {
                        group[x] = y;
                        merged = true;
                    }
                }
            }
        }
        if !merged {
            return out;
        }
    }
}

// --------------------------------------------------------------- backdrop --

// triangles in the null's frame: (corners xy, z, uv, texture)
struct Tri {
    p: [[f64; 2]; 3],
    z: [f64; 3],
    uv: [[f32; 2]; 3],
    tex: usize,
    /// linear brightness of the AC1 surface (emissive + lit), per channel
    gain: [f32; 3],
    /// a decal over the screen (alpha-tested / blended): blended over
    decal: bool,
    /// under a needle / LED node
    live: bool,
    /// multimap detail: its mean linear colour, laid under the diffuse
    /// where the diffuse alpha is low
    detail: Option<[f32; 3]>,
    /// under a sweeping needle: (sweep, corners in AC1 world)
    sweep: Option<(usize, [[f64; 3]; 3])>,
    /// a bar segment: (its value, node index in `snames`)
    ser: Option<(f64, usize)>,
    /// left out of this raster
    hide: bool,
}

/// The AC1 screen surface under a cluster: the front-most surface facing
/// the driver within REACH of the cluster's depth (and what lies within
/// 8 mm of it), its diffuse texture
/// resampled over the cluster rectangle (`rect`, the null's u / v metres).
#[allow(clippy::too_many_arguments)]
/// A windscreen head-up display (ks_bmw_m4's DISPLAY_DATA_HUD): AC1 draws
/// its text and blended graphics on the glass with nothing behind them, so
/// its page is see-through and its quad blended.
fn is_hud(s: &Screen) -> bool {
    s.parent.to_ascii_uppercase().contains("HUD")
}

fn backdrop(k: &crate::ac1::kn5::Kn5, insts: &[crate::car::geometry::Inst], live: &crate::det::HashSet<String>,
            series: &crate::det::HashMap<String, (&'static str, f32)>, sweeps: &[Sweep], s: &Screen, rect: [f64; 4], z: f64,
            cache: &mut Vec<(String, Option<crate::io::texture::Image>)>) -> Option<Backdrop> {
    let Some(inv) = frame::inv(&s.ac1_world) else { return None };
    let mut tris: Vec<Tri> = Vec::new();
    let mut snames: Vec<(String, &'static str)> = Vec::new();
    let (x0, x1, y0, y1) = (-rect[2], -rect[0], -rect[3], -rect[1]);
    for i in insts {
        let Some(mat) = k.materials.get(i.material) else { continue };
        let Some(tn) = mat.texture("txDiffuse") else { continue };
        // the glass over a screen is not its picture
        let sh = mat.shader.to_lowercase();
        if sh.contains("glass") || sh.contains("windscreen") || mat.name.to_lowercase().contains("glass") {
            continue;
        }
        let node = i.node.to_lowercase();
        let ser = series.get(&node).map(|(ch, v)| {
            if !snames.iter().any(|n| n.0 == node) {
                snames.push((node.clone(), *ch));
            }
            (*v as f64, snames.iter().position(|n| n.0 == node).unwrap_or(0))
        });
        let is_live = ser.is_none() && i.path.to_lowercase().split('/').any(|c| live.contains(c));
        let sw = sweeps.iter().position(|w| i.path.to_lowercase().split('/').any(|c| c == w.obj));
        let gain = surface_gain(mat);
        let m = frame::mul(&i.world, &inv);
        // cheap reject on the mesh's bounds
        let n = i.mesh.vertex_count;
        let local: Vec<[f64; 3]> = (0..n).map(|v| {
            let p = i.mesh.position(v);
            frame::xform(&m, [p[0] as f64, p[1] as f64, p[2] as f64])
        }).collect();
        if !local.iter().any(|p| (p[2] - z).abs() < REACH && p[0] > x0 - 0.05 && p[0] < x1 + 0.05 && p[1] > y0 - 0.05 && p[1] < y1 + 0.05) {
            continue;
        }
        let ti = match cache.iter().position(|(n, _)| n == tn) {
            Some(t) => t,
            None => {
                let img = k.textures.iter().find(|t| t.name.eq_ignore_ascii_case(tn)).and_then(|t| crate::io::texture::decode_any(t.data).ok());
                cache.push((tn.to_string(), img));
                cache.len() - 1
            }
        };
        let Some(img) = cache[ti].1.as_ref() else { continue };
        // a blended material over an opaque texture is an opaque surface, as
        // the material stage makes it (aw_nissan_silvia_specr_sp_alt's gauge
        // faces: blend mode 1, alpha 1 all over, around its LCDs); so is a
        // multimap, whose alpha is its detail mask (bmw_m3_gt2's LCD panel:
        // blend mode 1, alpha 0 all over)
        let multimap = mat.texture("txDetail").is_some() && crate::car::materials::uses_detail(mat);
        let decal = !multimap && (mat.alpha_tested || (mat.blend_mode != 0 && crate::car::materials::mean(img)[3] < 0.98));
        // AC1 multimap: colour = diffuse x lerp(detail, 1, diffuse alpha)
        // (materials::albedo); a tiled detail averages out at screen scale.
        // ks_ferrari_sf70h's wheel housing is a light grey atlas texel over a
        // dark plastic detail: left out, it baked as a grey band.
        let detail = mat.texture("txDetail").filter(|_| !decal && crate::car::materials::uses_detail(mat)).and_then(|dn| {
            let dt = k.textures.iter().find(|t| t.name.eq_ignore_ascii_case(dn))?;
            let img = crate::io::texture::decode_any(dt.data).ok()?;
            let n = (img.w * img.h).max(1) as f64;
            let mut s = [0f64; 3];
            for p in img.px.chunks_exact(4) {
                for j in 0..3 {
                    s[j] += srgb_lin(p[j] as f32 / 255.0) as f64;
                }
            }
            Some(s.map(|v| (v / n) as f32))
        });
        for t in 0..i.mesh.index_count() / 3 {
            let ix = [i.mesh.index(t * 3) as usize, i.mesh.index(t * 3 + 1) as usize, i.mesh.index(t * 3 + 2) as usize];
            if ix.iter().any(|&v| v >= n) {
                continue;
            }
            let p = ix.map(|v| local[v]);
            if p.iter().any(|q| (q[2] - z).abs() > REACH) {
                continue;
            }
            // facing along z (a screen, not its bezel's side)
            let e1 = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
            let e2 = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
            let nn = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            let l = (nn[0] * nn[0] + nn[1] * nn[1] + nn[2] * nn[2]).sqrt();
            if l < 1e-12 || nn[2].abs() / l < 0.9 {
                continue;
            }
            let (mx0, mx1) = (p.iter().map(|q| q[0]).fold(f64::MAX, f64::min), p.iter().map(|q| q[0]).fold(f64::MIN, f64::max));
            let (my0, my1) = (p.iter().map(|q| q[1]).fold(f64::MAX, f64::min), p.iter().map(|q| q[1]).fold(f64::MIN, f64::max));
            // a needle's parts are kept whole: they turn into the rect
            if sw.is_none() && (mx1 < x0 || mx0 > x1 || my1 < y0 || my0 > y1) {
                continue;
            }
            let sweep = sw.map(|w| (w, ix.map(|v| {
                let q = i.mesh.position(v);
                frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64])
            })));
            tris.push(Tri { p: p.map(|q| [q[0], q[1]]), z: p.map(|q| q[2]), uv: ix.map(|v| i.mesh.uv(v)), tex: ti, gain, decal, live: is_live, detail, sweep, ser, hide: ser.is_some() });
        }
    }
    // the screen: the front-most opaque surface under the rect's centre
    // (ks_ferrari_488_gt3's LCD is 1-2 cm behind its DISPLAY_DATA null),
    // and what lies within 8 mm of its depth
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let zs = tris.iter().filter(|t| !t.decal && !t.live && t.ser.is_none()).filter_map(|t| {
        let [a, b, c] = t.p;
        let d = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
        if d.abs() < 1e-14 {
            return None;
        }
        let l0 = ((b[1] - c[1]) * (cx - c[0]) + (c[0] - b[0]) * (cy - c[1])) / d;
        let l1 = ((c[1] - a[1]) * (cx - c[0]) + (a[0] - c[0]) * (cy - c[1])) / d;
        let l2 = 1.0 - l0 - l1;
        (l0 >= -1e-6 && l1 >= -1e-6 && l2 >= -1e-6).then(|| l0 * t.z[0] + l1 * t.z[1] + l2 * t.z[2])
    }).fold(f64::MAX, f64::min);
    let zs = if zs == f64::MAX { z } else { zs };
    // (by the depth under each texel: a tilted gauge face around an LCD,
    // aw_nissan_silvia_specr_sp_alt's, has corners 2 cm off the screen)
    let mut win = (zs - 0.008, zs + 0.008);
    tris.retain(|t| t.z.iter().any(|q| *q > win.0) && t.z.iter().any(|q| *q < win.1));
    // live parts between the screen and the text plane (ks_ferrari_488_gt3's
    // shift lights, ks_lamborghini_aventador_sv's rpm needle and bar arc):
    // the quad goes just behind one of them and only what lies behind the
    // quad is baked; static layers in front stay meshes in front of it, as
    // in AC1. The deepest live part whose static layers in front leave the
    // screen mostly open (the quad is opaque: a covering layer in front
    // would hide the text); live parts behind the quad are hidden.
    let covered = |qz: f64| {
        let mut hit = 0;
        for gy in 0..16 {
            for gx in 0..16 {
                let (x, y) = (x0 + (gx as f64 + 0.5) / 16.0 * (x1 - x0), y0 + (gy as f64 + 0.5) / 16.0 * (y1 - y0));
                if tris.iter().any(|t| !t.live && t.ser.is_none() && t.z.iter().any(|q| *q <= qz) && inside(t.p, x, y)) {
                    hit += 1;
                }
            }
        }
        hit as f64 / 256.0
    };
    let mut cands: Vec<f64> = tris.iter().filter(|t| t.live).map(|t| t.z.iter().cloned().fold(f64::MIN, f64::max) + 0.0003)
        .filter(|q| *q > z - 0.0015).collect();
    cands.sort_by(|a, b| b.total_cmp(a));
    cands.dedup_by(|a, b| (*a - *b).abs() < 0.0001);
    let quad_z = cands.into_iter().find(|q| covered(*q) < 0.3);
    // what lies behind the quad is hidden by it: baked as it is at rest,
    // live or not (ks_ferrari_sf70h's shift lights reach into its screen
    // rect; left out, the bake showed the grey housing behind them)
    // bar segments are the page's wherever they lie: in front of the quad
    // they stayed EVO LEDs, black when off, over the page's text and unlit
    // bar (ks_lotus_3_eleven's TAG_ arc lies 0.4 mm before its FUEL_ /
    // WATER_ bars, the quad went behind those) - but not one over a live
    // part, which the page behind it cannot cover (ks_ferrari_488_gt3's
    // limiter strip over its shift lights stays the LEDs' rule)
    if let Some(qz) = quad_z {
        win.0 = win.0.max(qz);
        let bb = |t: &Tri| {
            let xs = t.p.map(|q| q[0]);
            let ys = t.p.map(|q| q[1]);
            [xs.iter().cloned().fold(f64::MAX, f64::min), ys.iter().cloned().fold(f64::MAX, f64::min),
             xs.iter().cloned().fold(f64::MIN, f64::max), ys.iter().cloned().fold(f64::MIN, f64::max)]
        };
        let lives: Vec<[f64; 4]> = tris.iter().filter(|t| t.live).map(bb).collect();
        let over_live = |t: &Tri| {
            let a = bb(t);
            lives.iter().any(|l| a[0] < l[2] && l[0] < a[2] && a[1] < l[3] && l[1] < a[3])
        };
        tris.retain(|t| t.z.iter().any(|q| *q > qz) || (t.ser.is_some() && !over_live(t)));
    }
    if tris.is_empty() {
        return None;
    }
    // 2 page pixels per backdrop texel is plenty for a flat LCD
    let ppm = PPM / 2.0;
    let (w, h) = ((((rect[2] - rect[0]) * ppm).ceil() as u32).clamp(4, 512), (((rect[3] - rect[1]) * ppm).ceil() as u32).clamp(4, 512));
    // a sweeping needle with meshes behind the quad: posed at each value
    let active: Vec<usize> = (0..sweeps.len()).filter(|&w| tris.iter().any(|t| t.sweep.map_or(false, |s| s.0 == w))).collect();
    let pose = |tris: &mut Vec<Tri>, vals: &[(usize, f64)]| {
        for &(wi, v) in vals {
            let sw = &sweeps[wi];
            let Some(a) = frame::inv(&sw.wn) else { continue };
            let (c, sn) = (lut_at(&sw.lut, v).to_radians().cos(), lut_at(&sw.lut, v).to_radians().sin());
            let r = [c, sn, 0.0, 0.0, -sn, c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
            let m = frame::mul(&frame::mul(&frame::mul(&a, &r), &sw.wn), &inv);
            for t in tris.iter_mut() {
                if let Some((ti, wp)) = t.sweep {
                    if ti == wi {
                        let q = wp.map(|p| frame::xform(&m, p));
                        t.p = q.map(|p| [p[0], p[1]]);
                        t.z = q.map(|p| p[2]);
                    }
                }
            }
        }
    };
    let lows: Vec<(usize, f64)> = active.iter().map(|&wi| (wi, sweeps[wi].lut[0].0)).collect();
    pose(&mut tris, &lows);
    let mut per_tex: crate::det::HashMap<usize, usize> = crate::det::HashMap::default();
    let clear = is_hud(s);
    let (rgba, hit) = raster(&tris, cache, rect, w, h, win, Some(&mut per_tex), clear);
    if hit * 2 < (w * h) as usize {
        return None;
    }
    let mut rgba = rgba;
    // pixels the surface left uncovered take their nearest neighbour's
    // colour (a see-through HUD's stay open)
    let fill = |px: &mut Vec<u8>| if !clear { fill_holes(px, w, h) };
    fill(&mut rgba);
    // each step: the texels that change from the step before
    let mut steps = Vec::new();
    for &wi in &active {
        let sw = &sweeps[wi];
        let (lo, hi) = (sw.lut[0].0, sw.lut[sw.lut.len() - 1].0);
        let mut prev = rgba.clone();
        for k in 1..=SWEEP_STEPS {
            let v = lo + (hi - lo) * k as f64 / SWEEP_STEPS as f64;
            pose(&mut tris, &[(wi, v)]);
            let (mut cur, _) = raster(&tris, cache, rect, w, h, win, None, clear);
            fill(&mut cur);
            if let Some(st) = changed(&prev, &cur, w, h, sw.channel, v) {
                steps.push(st);
            }
            prev = cur;
        }
        pose(&mut tris, &[(wi, lo)]);
    }
    // bar segments (hidden in the rest bake): shown from their
    // value up, per binding at most SWEEP_STEPS steps (neighbours share one)
    let mut ser_used: Vec<String> = Vec::new();
    for t in &tris {
        if let Some((_, n)) = t.ser {
            if !ser_used.contains(&snames[n].0) {
                ser_used.push(snames[n].0.clone());
            }
        }
    }
    let mut chans: Vec<&'static str> = snames.iter().map(|n| n.1).collect();
    chans.sort();
    chans.dedup();
    for ch in chans {
        let mut vals: Vec<f64> = tris.iter().filter_map(|t| t.ser.filter(|s| snames[s.1].1 == ch).map(|s| s.0)).collect();
        vals.sort_by(f64::total_cmp);
        vals.dedup();
        if vals.is_empty() {
            continue;
        }
        let mut prev = rgba.clone();
        for g in vals.chunks(vals.len().div_ceil(SWEEP_STEPS)) {
            let last = g[g.len() - 1];
            for t in tris.iter_mut() {
                if let Some((v, n)) = t.ser {
                    t.hide = snames[n].1 != ch || v > last;
                }
            }
            let (mut cur, _) = raster(&tris, cache, rect, w, h, win, None, clear);
            fill(&mut cur);
            if let Some(st) = changed(&prev, &cur, w, h, ch, g[0]) {
                steps.push(st);
            }
            prev = cur;
        }
    }
    Some(Backdrop { screen: 0, rect, w, h, rgba, cover: hit as f32 / (w * h) as f32,
        texs: per_tex.keys().copied().collect(), quad_z, series: ser_used, steps })
}

/// The patch of `cur` that differs from `prev`, as a step shown from `value`.
fn changed(prev: &[u8], cur: &[u8], w: u32, h: u32, channel: &'static str, value: f64) -> Option<Step> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0u32, 0u32);
    for y in 0..h {
        for x in 0..w {
            let o = ((y * w + x) * 4) as usize;
            if (0..3).any(|j| (cur[o + j] as i32 - prev[o + j] as i32).abs() > 2) {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
    }
    if x0 > x1 {
        return None;
    }
    // at least 4 x 4 texels (a block-compressed texture)
    let (x0, y0) = (x0.min(w.saturating_sub(4)), y0.min(h.saturating_sub(4)));
    let (x1, y1) = ((x1 + 1).max(x0 + 4).min(w), (y1 + 1).max(y0 + 4).min(h));
    let mut px = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
    for y in y0..y1 {
        let o = ((y * w + x0) * 4) as usize;
        px.extend_from_slice(&cur[o..o + ((x1 - x0) * 4) as usize]);
    }
    Some(Step { channel, value, x: x0, y: y0, w: x1 - x0, h: y1 - y0, rgba: px })
}

/// Shade the backdrop texels: per texel the front-most opaque triangle
/// (smallest z, towards the driver) is the picture, decals in front blend
/// over. Returns the RGBA (alpha 0 where nothing covers) and the covered
/// count.
fn raster(tris: &[Tri], cache: &[(String, Option<crate::io::texture::Image>)], rect: [f64; 4], w: u32, h: u32, win: (f64, f64),
                      mut per_tex: Option<&mut crate::det::HashMap<usize, usize>>, clear: bool) -> (Vec<u8>, usize) {
    // the triangles binned into 8 x 8 texel cells
    const CELL: u32 = 8;
    let (gw, gh) = ((w + CELL - 1) / CELL, (h + CELL - 1) / CELL);
    let mut grid: Vec<Vec<usize>> = vec![Vec::new(); (gw * gh) as usize];
    let to_px = |x: f64, y: f64| ((-x - rect[0]) / (rect[2] - rect[0]) * w as f64 - 0.5, (-y - rect[1]) / (rect[3] - rect[1]) * h as f64 - 0.5);
    for (k, t) in tris.iter().enumerate().filter(|(_, t)| !t.hide) {
        let c = t.p.map(|p| to_px(p[0], p[1]));
        let fx0 = c.iter().map(|p| p.0).fold(f64::MAX, f64::min).floor().max(0.0);
        let fx1 = c.iter().map(|p| p.0).fold(f64::MIN, f64::max).ceil().min(w as f64 - 1.0);
        let fy0 = c.iter().map(|p| p.1).fold(f64::MAX, f64::min).floor().max(0.0);
        let fy1 = c.iter().map(|p| p.1).fold(f64::MIN, f64::max).ceil().min(h as f64 - 1.0);
        if fx1 < fx0 || fy1 < fy0 {
            continue;
        }
        for cy in (fy0 as u32 / CELL)..=(fy1 as u32 / CELL) {
            for cx in (fx0 as u32 / CELL)..=(fx1 as u32 / CELL) {
                grid[(cy * gw + cx) as usize].push(k);
            }
        }
    }
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let mut hit = 0usize;
    for py in 0..h {
        for px in 0..w {
            let u = rect[0] + (px as f64 + 0.5) / w as f64 * (rect[2] - rect[0]);
            let v = rect[1] + (py as f64 + 0.5) / h as f64 * (rect[3] - rect[1]);
            let (x, y) = (-u, -v);
            let mut hits: Vec<(f64, [f32; 2], usize)> = Vec::new();
            for &k in &grid[((py / CELL) * gw + px / CELL) as usize] {
                let t = &tris[k];
                let [a, b, c] = t.p;
                let d = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
                if d.abs() < 1e-14 {
                    continue;
                }
                let l0 = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / d;
                let l1 = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / d;
                let l2 = 1.0 - l0 - l1;
                if l0 < -1e-6 || l1 < -1e-6 || l2 < -1e-6 {
                    continue;
                }
                let (z, uv) = (t.z, t.uv);
                let tz = l0 * z[0] + l1 * z[1] + l2 * z[2];
                if (tz <= win.0 && t.ser.is_none()) || tz >= win.1 {
                    continue;
                }
                let uv = [
                    (l0 as f32) * uv[0][0] + (l1 as f32) * uv[1][0] + (l2 as f32) * uv[2][0],
                    (l0 as f32) * uv[0][1] + (l1 as f32) * uv[1][1] + (l2 as f32) * uv[2][1],
                ];
                hits.push((tz, uv, k));
            }
            // back to front
            hits.sort_by(|a, b| b.0.total_cmp(&a.0));
            // a blended screen with nothing opaque behind it (488 GT3's
            // INT_LCD) is drawn over black, as AC1's dark housing shows it
            if hits.is_empty() {
                continue;
            }
            let base = hits.iter().rposition(|h| !tris[h.2].decal).unwrap_or(0);
            if let Some(pt) = per_tex.as_deref_mut() {
                *pt.entry(tris[hits[base].2].tex).or_default() += 1;
            }
            let mut col = [0f32; 3];
            // coverage: a see-through screen (`clear`, a windscreen HUD)
            // keeps what its blended layers leave open
            let mut cov = 0f32;
            for (n, &(_, uv, k)) in hits[base..].iter().enumerate() {
                let t = &tris[k];
                let Some(img) = cache[t.tex].1.as_ref() else { continue };
                let c = sample_img(img, uv);
                let a = if n == 0 && !t.decal { 1.0 } else { c[3] as f32 / 255.0 };
                let da = c[3] as f32 / 255.0;
                for j in 0..3 {
                    let d = t.detail.map_or(1.0, |d| d[j] + (1.0 - d[j]) * da);
                    let lin = srgb_lin(c[j] as f32 / 255.0) * d * t.gain[j];
                    col[j] = col[j] * (1.0 - a) + lin * a;
                }
                cov = cov * (1.0 - a) + a;
            }
            let alpha = if clear {
                // un-premultiplied: the page blends it over the glass
                if cov > 1e-4 {
                    col = col.map(|c| c / cov);
                }
                (cov.clamp(0.0, 1.0) * 255.0).round() as u8
            } else {
                255
            };
            // past white: scaled down whole, keeping the hue (clipping each
            // channel turned the Aventador's amber yellow)
            let mx = col[0].max(col[1]).max(col[2]);
            if mx > 1.0 {
                col = col.map(|c| c / mx);
            }
            let o = ((py * w + px) * 4) as usize;
            rgba[o..o + 4].copy_from_slice(&[lin_srgb8(col[0]), lin_srgb8(col[1]), lin_srgb8(col[2]), alpha]);
            hit += 1;
        }
    }
    (rgba, hit)
}

fn inside(p: [[f64; 2]; 3], x: f64, y: f64) -> bool {
    let [a, b, c] = p;
    let d = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
    if d.abs() < 1e-14 {
        return false;
    }
    let l0 = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / d;
    let l1 = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / d;
    l0 >= -1e-6 && l1 >= -1e-6 && 1.0 - l0 - l1 >= -1e-6
}

/// How far behind (or before) a cluster the screen surface under it may be.
const REACH: f64 = 0.03;

/// OURS: the share of an AC1 surface's ksEmissive the baked page carries.
/// The page is shown at the display gain, the same surface as a backlit
/// interior mesh at the interior emissive gain (evoview: 0.6 / 1.4) and
/// the mesh's ksEmissive scale (materials::EMISSIVE_SCALE); at the full
/// ksEmissive the ks_lamborghini_aventador_sv screen (2.2) baked clipped and
/// came out a lighter yellow than the converted meshes around it.
const PAGE_EMISSIVE: f32 = 0.43 * crate::car::materials::EMISSIVE_SCALE;

/// How bright an AC1 screen surface looks, per channel, as a linear factor
/// on its texture: its own emission plus ambient + diffuse under a
/// cockpit's light (about half).
fn surface_gain(m: &crate::ac1::kn5::Material) -> [f32; 3] {
    let v = |n: &str| m.prop(n).map(|p| p.value).unwrap_or(0.0);
    let em = m.prop("ksEmissive").map(|p| p.v3).unwrap_or([0.0; 3]);
    em.map(|e| (e * PAGE_EMISSIVE + 0.5 * (v("ksAmbient") + v("ksDiffuse"))).clamp(0.05, 4.0))
}

fn srgb_lin(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn lin_srgb8(l: f32) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let c = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
    (c * 255.0).round() as u8
}

fn sample_img(img: &crate::io::texture::Image, uv: [f32; 2]) -> [u8; 4] {
    let fx = (uv[0] - uv[0].floor()) * img.w as f32 - 0.5;
    let fy = (uv[1] - uv[1].floor()) * img.h as f32 - 0.5;
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let px = |x: f32, y: f32| {
        let xi = (x as i64).rem_euclid(img.w as i64) as usize;
        let yi = (y as i64).rem_euclid(img.h as i64) as usize;
        let o = (yi * img.w as usize + xi) * 4;
        [img.px[o] as f32, img.px[o + 1] as f32, img.px[o + 2] as f32, img.px[o + 3] as f32]
    };
    let (a, b, c, d) = (px(x0, y0), px(x0 + 1.0, y0), px(x0, y0 + 1.0), px(x0 + 1.0, y0 + 1.0));
    let mut o = [0u8; 4];
    for i in 0..4 {
        let v = (a[i] * (1.0 - tx) + b[i] * tx) * (1.0 - ty) + (c[i] * (1.0 - tx) + d[i] * tx) * ty;
        o[i] = v.round().clamp(0.0, 255.0) as u8;
    }
    o
}

fn fill_holes(rgba: &mut [u8], w: u32, h: u32) {
    let (w, h) = (w as usize, h as usize);
    for _ in 0..(w + h) {
        let mut changed = false;
        let src = rgba.to_vec();
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                if src[o + 3] != 0 {
                    continue;
                }
                let n = [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)].into_iter()
                    .filter(|&(a, b)| a < w && b < h).map(|(a, b)| (b * w + a) * 4).find(|&q| src[q + 3] != 0);
                if let Some(q) = n {
                    rgba.copy_within(q..q + 4, o);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

// ------------------------------------------------------------------- page --

/// The page binding of an item: (expression, the text shown before data arrives).
fn binding(it: &Item) -> (String, String) {
    let m = "{{ModelCurrentCar}}";
    let fixed = |v: &str, d: usize| format!("({m}.{v}).toFixed({d})");
    let dec = |d: usize| it.decimals.unwrap_or(d);
    let zero = |d: usize| if d == 0 { "0".to_string() } else { format!("0.{}", "0".repeat(d)) };
    match it.kind.as_str() {
        "GEAR" | "GEAR_COLOR" => (format!("{m}.gear"), "N".into()),
        "SPEED" => {
            let d = dec(0);
            if it.units == "MPH" { (format!("({m}.display_speed_kmh / 1.609344).toFixed({d})"), zero(d)) } else { (fixed("display_speed_kmh", d), zero(d)) }
        }
        "RPM" => (fixed("rpm", 0), "0".into()),
        // the highest rpm this session (ks_mazda_787b's left LCD)
        "MAX_RPM" => (format!("CarDisplay.ac1MaxRpm({m}.rpm)"), "0".into()),
        "WATER_TEMP" => (fixed("water_temperature_c", dec(0)), zero(dec(0))),
        "OIL_TEMP" => (fixed("oil_temperature", dec(0)), zero(dec(0))),
        "AMBIENT_TEMP" => (fixed("air_temperature_c", dec(0)), zero(dec(0))),
        "FUEL" => (fixed("fuel_liter_current_quantity", dec(0)), zero(dec(0))),
        "FUEL_PERC" => (format!("({m}.fuel_liter_current_quantity_percent * 100).toFixed({})", dec(0)), zero(dec(0))),
        "KERS_CHARGE" => (format!("({m}.kers_charge_perc * 100).toFixed({})", dec(1)), zero(dec(1))),
        "EST_LAPS" => (fixed("laps_possible_with_fuel", dec(1)), zero(dec(1))),
        "TURBO_BOOST" => (fixed("turbo_boost", dec(1)), zero(dec(1))),
        "PRESSURE" => {
            let w = ["tyre_lf", "tyre_rf", "tyre_lr", "tyre_rr"][it.tyre.min(3)];
            (fixed(&format!("{w}.tyre_pression"), dec(1)), zero(dec(1)))
        }
        "CLOCK" => ("CarDisplay.ac1Clock({{ModelCurrentCar}})".into(), "12:00".into()),
        "LAPTIME" => (format!("CarDisplay.ac1Time({m}.current_lap_time_ms)"), "0:00.000".into()),
        "LAST_LAP" => (format!("CarDisplay.ac1Time({m}.low_frequency.last_laptime_ms)"), "-:--.---".into()),
        "BEST_LAP" => (format!("CarDisplay.ac1Time({m}.low_frequency.best_laptime_ms)"), "-:--.---".into()),
        "PERF" => (format!("CarDisplay.ac1Signed({m}.delta_time_ms / 1000, {}, true)", dec(2)), zero(dec(2))),
        "GFORCES" => {
            let a = match it.axis.as_str() { "Y" => "y", "Z" => "z", _ => "x" };
            (format!("CarDisplay.ac1Signed({m}.g_forces.{a}, {}, {})", dec(1), it.addsign), zero(dec(1)))
        }
        "FUEL_CONS" => {
            if it.units == "KML" { (fixed("km_per_fuel_liter", dec(1)), zero(dec(1))) } else { (format!("({m}.fuel_liter_per_km * 100).toFixed({})", dec(1)), zero(dec(1))) }
        }
        "CURRENT_LAP" => (format!("{m}.low_frequency.total_lap_count + 1"), "1".into()),
        "TC_LEVEL" => (format!("{m}.low_frequency.electronics.tc_level"), "0".into()),
        "ABS_LEVEL" => (format!("{m}.low_frequency.electronics.abs_level"), "0".into()),
        _ => (String::new(), it.text.clone()),
    }
}

fn hex(c: [f32; 3]) -> String {
    let b = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The font family of an AC1 font name (CSS identifier).
fn family(name: &str) -> String {
    format!("ac1_{}", name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect::<String>())
}

/// One quad: corners in EVO space (TL, TR, BR, BL), the page rect it shows
/// (u0, v0, u1, v1 in 0..1), on the steering wheel or not.
pub type Quad = ([[f64; 3]; 4], [f32; 4], bool);

pub struct Page {
    pub html: String,
    pub css: String,
    pub js: String,
    pub width: u32,
    pub height: u32,
    pub quads: Vec<Quad>,
    /// (file name under displays\, RGBA image)
    pub images: Vec<(String, crate::io::texture::Image)>,
    /// (file name under displays\fonts\, TrueType bytes)
    pub fonts: Vec<(String, Vec<u8>)>,
    pub clusters: usize,
    /// a see-through page's coverage (page pixels, one byte each): its
    /// graphics' alpha and its text cells; the quad's opacity map, since
    /// the page itself only lights the material
    pub opacity: Option<Vec<u8>>,
}

/// The page of the car: every cluster of every screen packed in rows; the
/// windscreen HUD's (`hud`) is a page of its own, see-through.
pub fn page(p: &DisplayPlan, hud: bool) -> Option<Page> {
    let (stem, pre) = page_names(hud);
    // clusters with their screen
    let mut cl: Vec<(usize, Cluster)> = Vec::new();
    for (si, s) in p.screens.iter().enumerate().filter(|(_, s)| is_hud(s) == hud) {
        cl.extend(clusters(s, &p.fonts).into_iter().map(|c| (si, c)));
    }
    if cl.is_empty() {
        return None;
    }
    // shelf packing at a scale that fits MAX_H (largest first)
    let mut order: Vec<usize> = (0..cl.len()).collect();
    order.sort_by(|&a, &b| (cl[b].1.rect[3] - cl[b].1.rect[1]).total_cmp(&(cl[a].1.rect[3] - cl[a].1.rect[1])));
    let pack = |pw: u32| {
        let mut ppm = PPM;
        loop {
            let mut place = vec![(0.0f64, 0.0f64); cl.len()];
            let (mut x, mut y, mut row) = (0.0f64, 0.0f64, 0.0f64);
            let gap = 4.0;
            for &i in &order {
                let r = cl[i].1.rect;
                let (w, h) = ((r[2] - r[0]) * ppm, (r[3] - r[1]) * ppm);
                if x > 0.0 && x + w > pw as f64 {
                    x = 0.0;
                    y += row + gap;
                    row = 0.0;
                }
                place[i] = (x.round(), y.round());
                x += w.ceil() + gap;
                row = row.max(h.ceil());
            }
            let wmax = cl.iter().map(|c| (c.1.rect[2] - c.1.rect[0]) * ppm).fold(0.0, f64::max);
            let height = y + row;
            if (height <= MAX_H as f64 && wmax <= pw as f64) || ppm < 500.0 {
                return (ppm, place, height);
            }
            ppm *= 0.85;
        }
    };
    // the narrow page when it holds every cluster at full scale, else the wide one
    let (mut width, (mut ppm, mut place, mut height)) = (PAGE_W, pack(PAGE_W));
    if ppm < PPM {
        width = PAGE_W_MAX;
        (ppm, place, height) = pack(PAGE_W_MAX);
    }
    let ppm = ppm;
    let height = ((height.ceil() as u32 + 31) / 32 * 32).clamp(64, MAX_H);
    let mut css = String::new();
    let mut fonts_out = Vec::new();
    for (name, f) in &p.fonts {
        if let Some(f) = f {
            let file = format!("{}.ttf", family(name));
            css.push_str(&format!("@font-face {{ font-family: {}; src: url('fonts/{file}'); }}\n", family(name)));
            fonts_out.push((file, f.ttf(&family(name))));
        }
    }
    css.push_str("@font-face { font-family: ac1digital; src: url('../../common_assets/displays/fonts/digital-7_mono.ttf'); }\n");
    let (bg, cbg) = if hud { ("transparent", "transparent") } else { ("#000000", "#050607") };
    css.push_str(&format!("body {{ width: {width}px; height: {height}px; margin: 0; overflow: hidden; background-color: {bg}; }}\n"));
    css.push_str(&format!(".cl {{ position: absolute; overflow: hidden; background-color: {cbg}; background-size: 100% 100%; }}\n"));
    css.push_str(".item { position: absolute; white-space: nowrap; line-height: 1; }\n");
    css.push_str(".bar { position: absolute; overflow: hidden; background-size: 100% 100%; }\n");
    let mut html = String::new();
    html.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n\n<head>\n");
    html.push_str("    <script src='../../common_assets/displays/js/cohtml.js'></script>\n");
    html.push_str("    <script src='../../common_assets/displays/js/displays.js'></script>\n\n");
    html.push_str("    <link rel='stylesheet' type='text/css' href='../../common_assets/displays/css/common.css'>\n");
    html.push_str(&format!("    <link rel='stylesheet' type='text/css' href='{stem}.css'>\n\n"));
    html.push_str(&format!("    <script src='{stem}.js'></script>\n</head>\n\n"));
    html.push_str("<body class=\"cardisplay\" data-mode=\"off\"\n    data-bind-car=\"CarDisplay.process({{ModelCurrentCar}})\">\n\n");
    let mut images = Vec::new();
    let mut gear_hi = Vec::new();
    let mut quads = Vec::new();
    let mut n = 0usize;
    // a see-through page's coverage: (x, y, w, h) page pixels at alpha a,
    // or an image's own alpha stretched over the box
    let mut op: Option<Vec<u8>> = hud.then(|| vec![0u8; (width * height) as usize]);
    let cover = |op: &mut Option<Vec<u8>>, b: [f64; 4], img: Option<&crate::io::texture::Image>, a: u8| {
        let Some(o) = op.as_mut() else { return };
        let (x0, y0) = (b[0].max(0.0) as u32, b[1].max(0.0) as u32);
        let (x1, y1) = (((b[0] + b[2]).ceil() as u32).min(width), ((b[1] + b[3]).ceil() as u32).min(height));
        for y in y0..y1 {
            for x in x0..x1 {
                let v = match img {
                    Some(im) if im.w > 0 && im.h > 0 => {
                        let ix = (((x as f64 + 0.5 - b[0]) / b[2] * im.w as f64) as u32).min(im.w - 1);
                        let iy = (((y as f64 + 0.5 - b[1]) / b[3] * im.h as f64) as u32).min(im.h - 1);
                        im.px[((iy * im.w + ix) * 4 + 3) as usize]
                    }
                    _ => a,
                };
                let d = &mut o[(y * width + x) as usize];
                *d = (*d).max(v);
            }
        }
    };
    for (ci, (si, c)) in cl.iter().enumerate() {
        let s = &p.screens[*si];
        let r = c.rect;
        let (cx, cy) = place[ci];
        let (cw, ch) = (((r[2] - r[0]) * ppm).ceil(), ((r[3] - r[1]) * ppm).ceil());
        // the quad: 1.5 mm in front of the cluster (towards the driver, -z),
        // or just behind live parts between the screen and the text plane
        let bd = p.backdrops.iter().find(|b| b.screen == *si && b.rect == r);
        let qz = match bd {
            Some(Backdrop { quad_z: Some(q), .. }) => *q,
            _ => c.z - 0.0015,
        };
        let corner = |u: f64, v: f64| frame::xform(&s.world, [-u, -v, qz]);
        let (u1, v1) = (r[0] + cw / ppm, r[1] + ch / ppm);
        quads.push(([corner(r[0], r[1]), corner(u1, r[1]), corner(u1, v1), corner(r[0], v1)],
            [(cx / width as f64) as f32, (cy / height as f64) as f32, ((cx + cw) / width as f64) as f32, ((cy + ch) / height as f64) as f32], s.steer));
        let mut style = format!("left: {cx:.0}px; top: {cy:.0}px; width: {cw:.0}px; height: {ch:.0}px;");
        if let Some(b) = bd {
            let name = format!("images/{pre}_bg_{ci}.texture");
            style.push_str(&format!(" background-image: url('{name}');"));
            let img = crate::io::texture::Image { w: b.w, h: b.h, px: b.rgba.clone() };
            cover(&mut op, [cx, cy, cw, ch], Some(&img), 0);
            images.push((name, img));
        }
        css.push_str(&format!("#c{ci} {{ {style} }}\n"));
        html.push_str(&format!("    <div id=\"c{ci}\" class=\"cl\">\n"));
        // a needle turning behind the page: its patches, each shown from
        // its value up (a bound width, 0 below it: no comparisons needed;
        // the image is the box, as the cluster's own)
        for (sk, st) in bd.map(|b| b.steps.as_slice()).unwrap_or(&[]).iter().enumerate() {
            let b = bd.unwrap();
            let (kx, ky) = (cw / b.w as f64, ch / b.h as f64);
            let (sx, sy, sw, sh) = (st.x as f64 * kx, st.y as f64 * ky, st.w as f64 * kx, st.h as f64 * ky);
            let name = format!("images/{pre}_bg_{ci}_s{sk}.texture");
            css.push_str(&format!("#c{ci}s{sk} {{ position: absolute; left: {sx:.1}px; top: {sy:.1}px; width: 0px; height: {sh:.1}px; overflow: hidden; background-image: url('{name}'); background-size: 100% 100%; background-repeat: no-repeat; }}\n"));
            html.push_str(&format!("        <div id=\"c{ci}s{sk}\" data-bind-style-width=\"ksUI.clamp({{{{ModelCurrentCar}}}}.{} - {:.0} + 1, 0, 1) * {sw:.1}\"></div>\n", st.channel, st.value.ceil()));
            let img = crate::io::texture::Image { w: st.w, h: st.h, px: st.rgba.clone() };
            cover(&mut op, [cx + sx, cy + sy, sw, sh], Some(&img), 0);
            images.push((name, img));
        }
        for &k in &c.items {
            let it = &s.items[k];
            let e = extent(it, &p.fonts);
            let (x, y) = ((e.0 - r[0]) * ppm, (e.2 - r[1]) * ppm);
            let id = format!("i{n}");
            n += 1;
            // its cell: text over the glass (a dimmed box behind it, the
            // nearest a static mask gets to glyphs that change)
            let cell = if it.kind == "GEAR_TX" || it.kind == "RPM_GRAPH" { [it.wh[0] * ppm, it.wh[1] * ppm] } else { [(e.1 - e.0) * ppm, it.size * ppm] };
            cover(&mut op, [cx + x, cy + y, cell[0], cell[1]], None, HUD_TEXT_ALPHA);
            if it.kind == "GEAR_TX" {
                // one picture per gear, shown while gear_int (R = 0, N = 1,
                // 1st = 2: AC1's TRIGGER) is its own: a bound width, as the
                // bars (ks_lamborghini_huracan_performante's gear)
                let (w, h) = (it.wh[0] * ppm, it.wh[1] * ppm);
                let img = it.textures[0].as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|b| crate::io::texture::decode_any(&b).ok());
                if let Some(b) = img {
                    let name = format!("images/{pre}_{id}_gear.texture");
                    css.push_str(&format!("#{id} {{ position: absolute; left: {x:.0}px; top: {y:.0}px; width: 0px; height: {h:.0}px; overflow: hidden; background-image: url('{name}'); background-size: {w:.0}px {h:.0}px; background-repeat: no-repeat; }}\n"));
                    images.push((name, b));
                    let g = "{{ModelCurrentCar}}.gear_int";
                    html.push_str(&format!("        <div id=\"{id}\" data-bind-style-width=\"ksUI.clamp(1 - ({g} - {t}) * ({g} - {t}), 0, 1) * {w:.0}\"></div>\n", t = it.trigger));
                }
                continue;
            }
            if it.kind == "RPM_GRAPH" {
                let (w, h) = (it.wh[0] * ppm, it.wh[1] * ppm);
                let mut st = format!("left: {x:.0}px; top: {y:.0}px; width: {w:.0}px; height: {h:.0}px;");
                let img = |path: &Option<String>| path.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|b| crate::io::texture::decode_any(&b).ok());
                if let Some(b) = img(&it.textures[0]) {
                    let name = format!("images/{pre}_{id}_base.texture");
                    st.push_str(&format!(" background-image: url('{name}');"));
                    images.push((name, b));
                }
                let top = match img(&it.textures[1]) {
                    Some(mut t) => {
                        // AC1 tints the fill by COLOR x INTENSITY (the base
                        // is drawn as it is): hd_viper_tt_drift's white
                        // display.png at 10,10,10 x 3 is a dark bar
                        for px in t.px.chunks_exact_mut(4) {
                            for (j, c) in px.iter_mut().take(3).enumerate() {
                                *c = (*c as f32 * it.colour[j].clamp(0.0, 1.0)).round() as u8;
                            }
                        }
                        let name = format!("images/{pre}_{id}_top.texture");
                        images.push((name.clone(), t));
                        format!("background-image: url('{name}'); background-size: {w:.0}px {h:.0}px;")
                    }
                    None => format!("background-color: {};", hex(it.colour)),
                };
                css.push_str(&format!("#{id} {{ {st} }}\n#{id}b {{ position: absolute; left: 0; top: 0; height: 100%; width: 0px; overflow: hidden; {top} }}\n"));
                // the fill as a bound width, as stock pages bind their rpm bars
                let (a, b) = (it.rpm_min, it.rpm_max.max(it.rpm_min + 100.0));
                html.push_str(&format!("        <div id=\"{id}\" class=\"bar\"><div id=\"{id}b\" data-bind-style-width=\"ksUI.clamp(({{{{ModelCurrentCar}}}}.rpm - {a:.0}) / {:.0}, 0, 1) * {w:.0}\"></div></div>\n", b - a));
                continue;
            }
            let fs = it.size * ppm;
            let w = (e.1 - e.0) * ppm;
            let align = match it.align.as_str() { "CENTER" => "center", "RIGHT" => "right", _ => "left" };
            let fam = if p.fonts.iter().any(|(nm, f)| *nm == it.font && f.is_some()) { family(&it.font) } else { "ac1digital".into() };
            css.push_str(&format!("#{id} {{ left: {x:.1}px; top: {y:.1}px; width: {w:.1}px; height: {fs:.1}px; font-size: {fs:.1}px; font-family: {fam}; color: {}; text-align: {align}; }}\n",
                hex(it.colour)));
            if let Some((c2, rpm)) = it.colour2 {
                css.push_str(&format!("body.ac1-gear-hi #{id} {{ color: {}; }}\n", hex(c2)));
                gear_hi.push(rpm);
            }
            let (b, text) = binding(it);
            let value = if b.is_empty() { esc(&text) } else { format!("<span data-bind-value=\"{b}\">{}</span>", esc(&text)) };
            let pre = if it.prefix.is_empty() { String::new() } else { format!("<span>{}</span>", esc(&it.prefix)) };
            let post = if it.postfix.is_empty() { String::new() } else { format!("<span>{}</span>", esc(&it.postfix)) };
            html.push_str(&format!("        <div id=\"{id}\" class=\"item\">{pre}{value}{post}</div>\n"));
        }
        html.push_str("    </div>\n");
    }
    html.push_str("\n</body>\n\n</html>\n");
    let mut js = String::new();
    js.push_str("/// <reference path=\"../../common_assets/displays/js/displays.js\" />\n");
    js.push_str("// AC1 digital instruments as an EVO page (aceconv)\n\n");
    js.push_str(&format!("const AC1_GEAR_HI = {:.0};\n\n", gear_hi.iter().cloned().fold(f64::MAX, f64::min).min(1e9)));
    js.push_str("const CarDisplay = {\n\n    ...window.getNewDisplay(\"race\", 800),\n\n");
    js.push_str("    ac1Pad: (x) => (x < 10 ? \"0\" : \"\") + x,\n\n");
    js.push_str("    ac1Time: (ms) => {\n        if (!(ms > 0)) {\n            return \"-:--.---\";\n        }\n        const t = Math.floor(ms);\n        const s = Math.floor(t / 1000) % 60;\n        const f = t % 1000;\n        return Math.floor(t / 60000) + \":\" + CarDisplay.ac1Pad(s) + \".\" + (f < 100 ? \"0\" : \"\") + CarDisplay.ac1Pad(f);\n    },\n\n");
    js.push_str("    ac1Clock: (c) => CarDisplay.ac1Pad(c.time_of_day_hours) + \":\" + CarDisplay.ac1Pad(c.time_of_day_minutes),\n\n");
    js.push_str("    ac1Max: 0,\n\n    ac1MaxRpm: (r) => {\n        CarDisplay.ac1Max = Math.max(CarDisplay.ac1Max, Number.isFinite(r) ? r : 0);\n        return CarDisplay.ac1Max.toFixed(0);\n    },\n\n");
    js.push_str("    ac1Signed: (v, d, sign) => {\n        const x = Number.isFinite(v) ? v : 0;\n        return (sign && x >= 0 ? \"+\" : \"\") + x.toFixed(d);\n    },\n\n");
    js.push_str("    process: (cardata) => {\n        if (!COMMON.process(cardata)) {\n            return;\n        }\n");
    js.push_str("        document.body.classList.toggle(\"ac1-gear-hi\", cardata.rpm >= AC1_GEAR_HI);\n    }\n}\n");
    Some(Page { html, css, js, width, height, quads, images, fonts: fonts_out, clusters: cl.len(), opacity: op })
}

/// A see-through page's text cells: how much of the glass behind them the
/// quad covers (OURS: AC1 draws the glyphs alone; a cell is the most a
/// static opacity map can follow, so it is dimmed, not blacked out).
const HUD_TEXT_ALPHA: u8 = 166;

/// A page's file stem under displays\ and its image prefix.
fn page_names(hud: bool) -> (&'static str, &'static str) {
    if hud { ("display_ac1_hud", "ac1h") } else { ("display_ac1", "ac1") }
}

/// Append quads as one section to every LOD of an encoded mesh, skinned to
/// the mesh's root bone or (a steering-wheel quad) to `steer_bone`. Corners:
/// top-left, top-right, bottom-right, bottom-left; the front face looks
/// towards `eye`.
pub fn append_quad(mesh: &[u8], name: &str, material: &str, quads: &[Quad], eye: [f64; 3], steer_bone: u32) -> Result<Vec<u8>> {
    let mut b = mesh.to_vec();
    for (k, (q, uv, steer)) in quads.iter().enumerate() {
        b = append_one(&b, name, material, q, *uv, eye, k == 0, if *steer { steer_bone } else { 0 })?;
    }
    Ok(b)
}

/// One quad; `new_section`: start the section, else extend the last one.
#[allow(clippy::too_many_arguments)]
fn append_one(mesh: &[u8], name: &str, material: &str, q: &[[f64; 3]; 4], r: [f32; 4], eye: [f64; 3], new_section: bool, bone: u32) -> Result<Vec<u8>> {
    let mut top = Msg::parse(mesh)?;
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let norm = |a: [f64; 3]| { let l = dot(a, a).sqrt().max(1e-9); [a[0] / l, a[1] / l, a[2] / l] };
    let c = [(q[0][0] + q[2][0]) / 2.0, (q[0][1] + q[2][1]) / 2.0, (q[0][2] + q[2][2]) / 2.0];
    let mut n = norm(cross(sub(q[1], q[0]), sub(q[3], q[0])));
    // triangles (0, 3, 2), (0, 2, 1): cross(b - a, c - a) along -n of (1-0)x(3-0)
    let mut tris = [[0u32, 3, 2], [0, 2, 1]];
    let tn = norm(cross(sub(q[3], q[0]), sub(q[2], q[0])));
    let to_eye = sub(eye, c);
    if dot(tn, to_eye) < 0.0 {
        tris = [[0, 2, 3], [0, 1, 2]];
    }
    if dot(n, to_eye) < 0.0 {
        n = [-n[0], -n[1], -n[2]];
    }
    let t = norm(sub(q[1], q[0]));
    let uv = [[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]]];
    for li in top.idx(5) {
        let lod = top.open(li)?;
        let mut pos = fx::stream(lod, 5);
        let base = (pos.len() / 3) as u32;
        let mut nrm = fx::stream(lod, 6);
        let mut uvs = fx::stream(lod, 7);
        let mut tan = fx::stream(lod, 8);
        let mut w = fx::stream(lod, 9);
        let mut bi = fx::stream(lod, 10);
        let skinned = !w.is_empty();
        for k in 0..4 {
            pos.extend(q[k].iter().map(|x| *x as f32));
            nrm.extend(n.iter().map(|x| *x as f32));
            uvs.extend(uv[k]);
            tan.extend([t[0] as f32, t[1] as f32, t[2] as f32, 1.0]);
            if skinned {
                w.extend([1.0, 0.0, 0.0, 0.0]);
                bi.extend([bone as f32, 0.0, 0.0, 0.0]);
            }
        }
        let mut idx: Vec<u32> = lod.bytes(11).map(|b| crate::io::pb::varints(b).into_iter().map(|x| x as u32).collect()).unwrap_or_default();
        let first = idx.len();
        for tr in tris {
            idx.extend(tr.iter().map(|i| base + i));
        }
        fx::set_stream(lod, 5, &pos);
        fx::set_stream(lod, 6, &nrm);
        fx::set_stream(lod, 7, &uvs);
        fx::set_stream(lod, 8, &tan);
        if skinned {
            fx::set_stream(lod, 9, &w);
            fx::set_stream(lod, 10, &bi);
        }
        lod.set(11, Val::Bytes(crate::io::pb::varint_bytes(&idx)));
        for (f, per) in [(13u32, 4usize), (14, 2), (15, 2), (16, 2)] {
            if lod.get(f).is_some() {
                let mut s = fx::stream(lod, f);
                s.extend(std::iter::repeat(0.0).take(per * 4));
                fx::set_stream(lod, f, &s);
            }
        }
        if new_section {
            let mut sec = Msg::default();
            sec.set_str(1, name);
            sec.set_varint(2, first as u64);
            sec.set_varint(3, 6);
            sec.set_str(4, material);
            let at = lod.fields.iter().rposition(|x| x.num == 4).map(|i| i + 1).unwrap_or(0);
            lod.fields.insert(at, Field { num: 4, val: Val::Msg(sec) });
        } else if let Some(j) = lod.fields.iter().rposition(|x| x.num == 4) {
            // our section is the last one and its indices the last ones
            let sec = lod.open(j)?;
            let c = sec.varint(3).unwrap_or(0);
            sec.set_varint(3, c + 6);
        }
    }
    Ok(top.encode())
}

/// Write the page, the quads, the display material and the actor's
/// display; without AC1 items the donor's displays are removed.
pub fn write(files: &mut Files, id: &str, stem: &str, p: &DisplayPlan, eye: [f64; 3]) -> Result<Vec<String>> {
    let base = format!("content\\cars\\{id}");
    let mut notes = p.notes.clone();
    let ap = format!("{base}\\{id}.actor");
    let Some(mut actor) = files.get(&ap).and_then(|b| Msg::parse(b).ok()) else { return Ok(notes) };
    // the donor's pages, scripts and display systems go
    for d in files.under(&format!("{base}\\displays")) {
        files.remove(&d);
    }
    for d in files.under(&format!("{base}\\instruments")) {
        if d.to_lowercase().ends_with(".cardisplaysystem") {
            files.remove(&d);
        }
    }
    let car = actor.msg_mut(103)?;
    car.remove(11);
    let ip = format!("{base}\\meshes\\{stem}_interior.mesh");
    let mut displays = Vec::new();
    for hud in [false, true] {
        let Some(pg) = page(p, hud) else { continue };
        let (pstem, _) = page_names(hud);
        let html = format!("{base}\\displays\\{pstem}.html");
        files.put(&html, pg.html.clone().into_bytes());
        files.put(&format!("{base}\\displays\\{pstem}.css"), pg.css.clone().into_bytes());
        files.put(&format!("{base}\\displays\\{pstem}.js"), pg.js.clone().into_bytes());
        for (n, ttf) in &pg.fonts {
            files.put(&format!("{base}\\displays\\fonts\\{n}"), ttf.clone());
        }
        // dev: the page and its images as PNG files
        if let Some(d) = std::env::var_os("ACECONV_PAGE_DUMP").map(std::path::PathBuf::from) {
            let _ = std::fs::create_dir_all(d.join("images"));
            let _ = std::fs::write(d.join(format!("{pstem}.html")), &pg.html);
            let _ = std::fs::write(d.join(format!("{pstem}.css")), &pg.css);
            for (n, img) in &pg.images {
                let _ = image::save_buffer(d.join(n.replace(".texture", ".png")), &img.px, img.w, img.h, image::ExtendedColorType::Rgba8);
            }
        }
        let imgs: Vec<(&crate::io::texture::Image, crate::io::texture::Fmt, bool, &str)> = pg.images.iter()
            .map(|(n, img)| (img, crate::io::texture::Fmt::Bc7, true, n.rsplit('/').next().unwrap_or(n))).collect();
        for ((n, _), e) in pg.images.iter().zip(crate::io::texture::encode_batch(&imgs)) {
            let path = format!("{base}\\displays\\{}", n.replace('/', "\\"));
            files.put(&path, e.header);
            files.put(&format!("{path}mips"), e.mips);
        }
        let sec = if hud { "INT_AC1_HUD" } else { "INT_AC1_DISPLAY" };
        let mat = format!("{base}\\materials\\{sec}.material");
        let mut m = p.template.clone().unwrap_or_default();
        if hud {
            // blended over the windscreen by the page's own alpha (no stock
            // display material is see-through: all are INT_DISPLAY clones,
            // blendMode 0)
            crate::io::material::set_prop(&mut m, "blendMode", &[1.0]);
            // its opacity: the page's coverage (the page lights the
            // material, it does not cut it)
            if let Some(o) = &pg.opacity {
                let img = crate::io::texture::Image { w: pg.width, h: pg.height, px: o.iter().flat_map(|&a| [a, a, a, 255]).collect() };
                let tp = format!("{base}\\displays\\images\\ac1h_opacity.texture");
                let e = crate::io::texture::encode(&img, crate::io::texture::Fmt::Bc4, false, "ac1h_opacity.texture");
                files.put(&tp, e.header);
                files.put(&format!("{tp}mips"), e.mips);
                crate::io::material::set_slot(&mut m, "Base_OpacityMap", &tp);
                crate::io::material::set_prop(&mut m, "Base_HasOpacityMap", &[1.0]);
            }
            // the pipeline blend state to match the variable (stock pairs
            // them on every material; the variable alone draws opaque)
            crate::car::materials::sync_blend(&mut m);
        }
        files.put(&mat, m.encode());
        let steer_bone = files.get(&ip).map(|b| crate::car::body::bones_of(b)).and_then(|bs| bs.iter().position(|b| b.name == "STEER_BASE")).unwrap_or(0) as u32;
        if let Some(b) = files.get(&ip).cloned() {
            files.put(&ip, append_quad(&b, sec, &mat, &pg.quads, eye, steer_bone)?);
        }
        let mut sys = Msg::default();
        sys.push(2, Val::Msg(Msg::default()));
        let sp = format!("{base}\\instruments\\{id}_{pstem}.cardisplaysystem");
        files.put(&sp, sys.encode());
        let mut d = Msg::default();
        d.set_str(1, &html);
        d.set_str(2, &mat);
        d.set_varint(4, pg.width as u64);
        d.set_varint(5, pg.height as u64);
        d.set_str(10, &sp);
        displays.push(d);
        notes.push(format!("display: {}{}x{} page, {} cluster quad(s) ({} on the wheel), {} backdrop(s), {} AC1 font(s) traced [{}]", if hud { "see-through HUD " } else { "one " }, pg.width, pg.height, pg.quads.len(),
            pg.quads.iter().filter(|q| q.2).count(), p.backdrops.len(), pg.fonts.len(),
            pg.quads.iter().map(|(q, _, _)| format!("{:.0}x{:.0}", dist(q[0], q[1]) * 1000.0, dist(q[0], q[3]) * 1000.0)).collect::<Vec<_>>().join(" ")));
    }
    if displays.is_empty() {
        notes.push("display: no AC1 digital items - the donor's displays removed".into());
    }
    let at = car.fields.iter().position(|x| x.num > 11 && x.num != 12).unwrap_or(car.fields.len());
    for (k, d) in displays.into_iter().enumerate() {
        car.fields.insert(at + k, Field { num: 11, val: Val::Msg(d) });
    }
    files.put(&ap, actor.encode());
    Ok(notes)
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(k: &str, x: f64, colour: [f32; 3]) -> Item {
        Item { kind: k.into(), pos: [x, 0.0, 0.0], size: 0.01, colour, font: "digital_big".into(), align: "CENTER".into(), text: String::new(),
            prefix: String::new(), postfix: String::new(), decimals: None, units: String::new(), tyre: 0, axis: String::new(), addsign: false,
            colour2: None, wh: [0.1, 0.02], rpm_min: 0.0, rpm_max: 8000.0, textures: [None, None], trigger: 0 }
    }

    #[test]
    fn quoted_postfix_is_unquoted() {
        assert_eq!(unquote("\"0\"".into()), "0");
        assert_eq!(unquote("km/h".into()), "km/h");
        assert_eq!(unquote("\"".into()), "\"");
    }

    #[test]
    fn a_cluster_takes_in_a_bar_beside_it() {
        let mut s = Screen { parent: "D".into(), world: frame::I4, ac1_world: frame::I4, steer: false,
            items: vec![item("GEAR", 0.0, [1.0; 3])], join: false, area: None, extra: Vec::new() };
        let r0 = clusters(&s, &[])[0].rect;
        // a segment 2 cm left of the text, a second 1.5 cm past it (chained),
        // one 20 cm away and one far behind the screen
        s.extra = vec![([r0[0] - 0.025, r0[1], r0[0] - 0.02, r0[3]], 0.0), ([r0[0] - 0.045, r0[1], r0[0] - 0.04, r0[3]], 0.0),
            ([r0[2] + 0.2, r0[1], r0[2] + 0.21, r0[3]], 0.0), ([r0[2] + 0.01, r0[1], r0[2] + 0.02, r0[3]], 0.2)];
        let r = clusters(&s, &[])[0].rect;
        assert!((r[0] - (r0[0] - 0.045)).abs() < 1e-9 && r[2] == r0[2] && r[1] == r0[1] && r[3] == r0[3], "{r0:?} -> {r:?}");
    }

    #[test]
    fn a_joined_screen_is_one_cluster() {
        let mut s = Screen { parent: "D".into(), world: frame::I4, ac1_world: frame::I4, steer: false,
            items: vec![item("GEAR", 0.0, [1.0; 3]), item("SPEED", 0.2, [1.0; 3])], join: false, area: None, extra: Vec::new() };
        assert_eq!(clusters(&s, &[]).len(), 2);
        s.join = true;
        let c = clusters(&s, &[]);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].items, [0, 1]);
    }

    #[test]
    fn page_binds_speed_gear_rpm() {
        let s = Screen { parent: "DISPLAY_DATA".into(), world: frame::I4, ac1_world: frame::I4, steer: false,
            items: vec![item("GEAR", 0.0, [1.0; 3]), item("SPEED", 0.03, [1.0; 3]), item("RPM", -0.03, [0.04, 0.04, 0.04])], join: false, area: None, extra: Vec::new() };
        let p = DisplayPlan { screens: vec![s], template: None, limiter: 7000.0, notes: vec![], fonts: vec![], backdrops: vec![], series_used: Default::default() };
        let pg = page(&p, false).unwrap();
        assert!(pg.html.contains(".gear") && pg.html.contains("display_speed_kmh") && pg.html.contains(".rpm"));
        // dark text stays dark (an LCD's)
        assert!(pg.css.contains("color: #0a0a0a"));
        // a small dash keeps the narrow page at full scale
        assert_eq!(pg.width, 1024);
        assert!(pg.css.contains("font-size: 80.0px"));
        // u runs along -x: a quad's first corner is at its +x side
        assert!(pg.quads[0].0[0][0] > pg.quads[0].0[1][0]);
        // the text cell stands on POSITION: the quad reaches above y = 0
        assert!(pg.quads.iter().all(|q| q.0[0][1] > 0.005));
    }

    #[test]
    fn a_windscreen_hud_is_a_see_through_page_of_its_own() {
        let mk = |parent: &str| Screen { parent: parent.into(), world: frame::I4, ac1_world: frame::I4, steer: false,
            items: vec![item("SPEED", 0.0, [1.0; 3])], join: false, area: None, extra: Vec::new() };
        let p = DisplayPlan { screens: vec![mk("DISPLAY_DATA"), mk("DISPLAY_DATA_HUD")], template: None, limiter: 7000.0, notes: vec![],
            fonts: vec![], backdrops: vec![], series_used: Default::default() };
        let (dash, hud) = (page(&p, false).unwrap(), page(&p, true).unwrap());
        assert_eq!((dash.quads.len(), hud.quads.len()), (1, 1));
        assert!(dash.css.contains("background-color: #000000") && dash.html.contains("display_ac1.css"));
        assert!(!hud.css.contains("#000000") && hud.css.contains("background-color: transparent") && hud.html.contains("display_ac1_hud.css"));
        // the HUD quad's opacity: its text cell only
        assert!(dash.opacity.is_none());
        let o = hud.opacity.as_ref().unwrap();
        assert_eq!(o.len(), (hud.width * hud.height) as usize);
        assert!(o.contains(&HUD_TEXT_ALPHA) && o.contains(&0) && o.iter().all(|&a| a == 0 || a == HUD_TEXT_ALPHA));
        // no HUD screen: no second page
        let q = DisplayPlan { screens: vec![mk("DISPLAY_DATA")], ..p };
        assert!(page(&q, true).is_none());
    }

    #[test]
    fn a_null_parent_is_the_car_frame() {
        let d = frame::translation([0.0, 0.62, 0.95]);
        let nodes: std::collections::BTreeMap<String, M4> = [("lotus_98t.fbx".to_string(), frame::I4), ("DISPLAY_DATA".to_string(), d)].into_iter().collect();
        // lotus_98t: PARENT=NULL; nohesi_ct5v: no PARENT
        assert_eq!(null_world(&nodes, "lotus_98t.fbx", "NULL"), Some(frame::I4));
        assert_eq!(null_world(&nodes, "lotus_98t.fbx", "null"), Some(frame::I4));
        assert_eq!(null_world(&nodes, "lotus_98t.fbx", ""), Some(frame::I4));
        assert_eq!(null_world(&nodes, "lotus_98t.fbx", "display_data"), Some(d));
        // a named null the model lacks (bdc_streetspec_ae86_v4's DISPLAY_DATA): left out
        assert_eq!(null_world(&nodes, "lotus_98t.fbx", "DISPLAY_HUD"), None);
    }

    #[test]
    fn a_zero_size_item_is_not_drawn() {
        // nohesi_audi_rs6_c8 ITEM_1: TYPE=GEAR, SIZE=0
        assert!(zero_high("GEAR", Some("0")));
        assert!(!zero_high("GEAR", Some("0.012")) && !zero_high("GEAR", None) && !zero_high("RPM_GRAPH", Some("0")));
    }

    #[test]
    fn a_wide_screen_widens_the_page_not_shrinks_the_text() {
        // ks_mclaren_570s: one cluster ~270 mm wide (the rpm arc beside
        // DISPLAY_DATA), tyre pressures SIZE 0.0035
        let mut bar = item("RPM_GRAPH", 0.0, [1.0; 3]);
        bar.wh = [0.27, 0.03];
        let mut pr = item("PRESSURE", -0.02, [1.0; 3]);
        pr.size = 0.0035;
        pr.pos[1] = -0.01;
        let s = Screen { parent: "DISPLAY_DATA".into(), world: frame::I4, ac1_world: frame::I4, steer: false,
            items: vec![bar, pr], join: false, area: None, extra: Vec::new() };
        let p = DisplayPlan { screens: vec![s], template: None, limiter: 7000.0, notes: vec![], fonts: vec![], backdrops: vec![], series_used: Default::default() };
        let pg = page(&p, false).unwrap();
        assert_eq!(pg.width, 2048);
        let fs: f64 = pg.css.split("font-size: ").nth(1).and_then(|t| t.split("px").next()).and_then(|v| v.parse().ok()).unwrap();
        // 6800 px/m (the 1024 page: 3550, a 12 px cell)
        assert!(fs > 23.0, "{fs}");
        // the quad keeps the AC1 size: 270 mm + margins
        let q = &pg.quads[0].0;
        let w = ((q[0][0] - q[1][0]).powi(2) + (q[0][1] - q[1][1]).powi(2)).sqrt();
        assert!((w - 0.27).abs() < 0.01, "{w}");
    }

    #[test]
    fn csp_mesh_patterns() {
        assert!(glob("PositionPanelText_?", "PositionPanelText_3"));
        assert!(glob("display*", "DISPLAY_main"));
        assert!(!glob("DISPLAY_FLAGS", "DISPLAY_FLAGS_2"));
    }

    #[test]
    fn units_and_decimals() {
        let mut it = item("SPEED", 0.0, [1.0; 3]);
        it.units = "MPH".into();
        it.decimals = Some(1);
        assert!(binding(&it).0.contains("/ 1.609344).toFixed(1)"));
        let mut g = item("GFORCES", 0.0, [1.0; 3]);
        g.axis = "Z".into();
        g.addsign = true;
        assert!(binding(&g).0.contains("g_forces.z, 1, true"));
    }
}
