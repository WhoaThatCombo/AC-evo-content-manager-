//! The car body: routes every kn5 instance to the exterior or interior mesh,
//! a section and a bone; builds the two skeletons; writes both meshes (5 LODs
//! each) and one material per section.
//!
//! Routing (requirements car-geometry):
//! - under COCKPIT_HR / STEER_HR -> interior (STEER_HR parts on STEER_BASE);
//!   everything else -> exterior;
//! - under SUSP_xx / HUB_xx -> the SUSP_xx bone (calipers, static uprights);
//!   loose rotors under WHEEL_xx -> DISC_xx; the rest under WHEEL_xx (rims,
//!   tyres, rim blur) is the wheel stage's;
//! - an animated node (animparts) -> its own bone;
//! - mirrors.ini meshes -> MIRROR_0 (inside, near the centre line) or MIRROR_1 /
//!   MIRROR_2 (left / right), with the stock mirror materials.
//!
//! Skeletons (names as stock actors use them): exterior CAR_BODY, DOOR_L / R,
//! MIRROR_1 / 2, FRONT_BUMPER, REAR_BUMPER, HOOD (the actor's damage parts),
//! the donor's wiper chain, and per corner HUB_xx with DISC / WHEEL / SUSP /
//! TYRE_xx children, all at the wheel centre with car axes (as on the stock
//! 992 GT3 Cup); interior COCKPIT_HR, STEER_BASE (the AC1 STEER_HR frame),
//! MIRROR_0, SEATBELT_ON / OFF.

use anyhow::Result;
use std::collections::BTreeMap;
use crate::det::{HashMap, HashSet};

use crate::ac1::kn5::Kn5;
use crate::car::frame::{self, Frame, M4, CORNERS};
use crate::car::geometry::{self, Bone, Built, Geo, Inst, Section, Under};
use crate::car::materials::{self, Hints, Kind, MatIn, Templates, Tex};
use crate::files::Files;

pub const EXT_ROOT: &str = "CAR_BODY";
pub const INT_ROOT: &str = "COCKPIT_HR";

/// One section of the plan.
pub struct Sec {
    pub name: String,
    pub kind: Kind,
    /// kn5 material index
    pub material: usize,
    pub interior: bool,
    /// (instance, bone name)
    pub parts: Vec<(usize, String)>,
    /// the exterior windows copied into the interior (no cockpit-side glass
    /// in the kn5): drawn `GLASS_INSET` inside the exterior glass
    pub copied: bool,
    /// such a copy whose AC1 sheets all face outwards: AC1 shows the driver
    /// nothing of them
    pub unseen: bool,
}

/// How far copied interior glass sits inside the exterior glass. Stock cars
/// carry their cockpit glass inside the exterior windows: ks_mazda_mx5_na's
/// INT_WINDOWS / INT_WINDSHIELD 2.0 mm, ks_bmw_m4_gt3's 4.5 mm (median
/// distance to EXT_WINDOWS). A copy on the very same surface drew two
/// transparent layers in one place (z-fighting, the tint twice).
const GLASS_INSET: f32 = 0.002;

pub struct Plan {
    pub ext_bones: Vec<Bone>,
    pub int_bones: Vec<Bone>,
    pub sections: Vec<Sec>,
    /// instances left to the wheel stage (rims, tyres, rim blur)
    pub wheel_parts: Vec<usize>,
    pub notes: Vec<String>,
}

fn bone(name: &str, parent: &str, local: M4) -> Bone {
    Bone { name: name.into(), parent: parent.into(), local }
}

fn centroid(i: &Inst) -> [f64; 3] {
    let m = i.mesh;
    let n = m.vertex_count.max(1);
    let mut s = [0f64; 3];
    for v in 0..m.vertex_count {
        let p = m.position(v);
        let q = frame::xform(&i.world, [p[0] as f64, p[1] as f64, p[2] as f64]);
        for k in 0..3 {
            s[k] += q[k];
        }
    }
    [s[0] / n as f64, s[1] / n as f64, s[2] / n as f64]
}

/// The EVO-space centroids of an outside mirror mesh's two halves (car left
/// +X, right -X) when its glass lies on both sides of the car: one mesh for
/// both mirrors (hiroya_minowa_frs_public's ext_mirror_l, 1.9 m across).
/// None for a mirror on one side.
fn both_sides(i: &Inst, f: &Frame) -> Option<([f64; 3], [f64; 3])> {
    let m = i.mesh;
    let (mut l, mut r) = (([0f64; 3], 0f64), ([0f64; 3], 0f64));
    for v in 0..m.vertex_count {
        let p = m.position(v);
        let q = f.evo(frame::xform(&i.world, [p[0] as f64, p[1] as f64, p[2] as f64]));
        let h = if q[0] >= 0.0 { &mut l } else { &mut r };
        for k in 0..3 {
            h.0[k] += q[k];
        }
        h.1 += 1.0;
    }
    if l.1 < 3.0 || r.1 < 3.0 {
        return None;
    }
    let (a, b) = (l.0.map(|x| x / l.1), r.0.map(|x| x / r.1));
    (a[0] > 0.3 && b[0] < -0.3).then_some((a, b))
}

/// The band either side of the centre line where an inside rear-view mirror
/// sits (outside mirrors are beyond it on every car in the library).
const MIRROR_CENTRE: f64 = 0.25;

/// A mirror mesh's x extent and the centroid of its vertices inside the
/// centre band (EVO axes), if it has any there.
fn mirror_span(i: &Inst, f: &Frame) -> ((f64, f64), Option<[f64; 3]>) {
    let m = i.mesh;
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    let (mut c, mut n) = ([0f64; 3], 0f64);
    for v in 0..m.vertex_count {
        let p = m.position(v);
        let q = f.evo(frame::xform(&i.world, [p[0] as f64, p[1] as f64, p[2] as f64]));
        lo = lo.min(q[0]);
        hi = hi.max(q[0]);
        if q[0].abs() < MIRROR_CENTRE {
            for k in 0..3 {
                c[k] += q[k];
            }
            n += 1.0;
        }
    }
    ((lo, hi), (n >= 3.0).then(|| c.map(|x| x / n)))
}

/// Which mirror a mesh is: the inside rear-view (MIRROR_0) when it sits on the
/// centre line - in the cockpit, or a narrow mesh anywhere (ks_porsche_cayman_gt4_
/// clubsport's mirror_center and bmw_m4_gt3's MIRRORC hang off the exterior;
/// as outside mirrors the rear-view showed a side view) - else by side.
fn mirror_of(i: &Inst, f: &Frame, interior: bool) -> &'static str {
    let c = f.evo(centroid(i));
    let ((lo, hi), _) = mirror_span(i, f);
    if c[0].abs() < MIRROR_CENTRE && (interior || hi - lo < 2.0 * MIRROR_CENTRE) {
        "MIRROR_0"
    } else if c[0] >= 0.0 {
        "MIRROR_1"
    } else {
        "MIRROR_2"
    }
}

/// A part parked far from the car: wholly more than 3 m up, 3 m to a side,
/// 6 m fore or aft, or 1 m under the ground. Mods keep optional parts there
/// for CSP to move into place when chosen (nohesi_bmw_f81_m3's aero kit and
/// nohesi_370z_widebody's GT wing at 12.9 m); AC1 never shows them where
/// they are, and converted as they were they floated above the car.
pub(crate) fn parked(i: &Inst, f: &Frame) -> bool {
    let m = i.mesh;
    if m.vertex_count == 0 {
        return false;
    }
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for v in 0..m.vertex_count {
        let p = m.position(v);
        let q = f.evo(frame::xform(&i.world, [p[0] as f64, p[1] as f64, p[2] as f64]));
        for k in 0..3 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    lo[1] > 3.0 || hi[1] < -1.0 || lo[0] > 3.0 || hi[0] < -3.0 || lo[2] > 6.0 || hi[2] < -6.0
}

/// Area-weighted face normal of an instance in EVO axes (unnormalised).
fn facing(i: &Inst, f: &Frame) -> [f64; 3] {
    let m = i.mesh;
    let p = |v: usize| { let q = m.position(v); f.evo(frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64])) };
    let mut n = [0f64; 3];
    for t in 0..m.index_count() / 3 {
        let (a, b, c) = (p(m.index(t * 3) as usize), p(m.index(t * 3 + 1) as usize), p(m.index(t * 3 + 2) as usize));
        let (u, w) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        n[0] += u[1] * w[2] - u[2] * w[1];
        n[1] += u[2] * w[0] - u[0] * w[2];
        n[2] += u[0] * w[1] - u[1] * w[0];
    }
    n
}

/// The area of `i` that faces the middle of the cabin (0, 0.6, 0), and all of it.
fn inner_area(i: &Inst, f: &Frame) -> (f64, f64) {
    let m = i.mesh;
    let p = |v: u16| { let q = m.position(v as usize); f.evo(frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64])) };
    let front = if geometry::det3(&i.world) < 0.0 { -1.0 } else { 1.0 };
    let (mut inner, mut all) = (0.0, 0.0);
    for t in 0..m.index_count() / 3 {
        let [a, b, c] = [0, 1, 2].map(|j| p(m.index(t * 3 + j)));
        let (u, w) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
        let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        all += l;
        if front * (-a[0] * n[0] + (0.6 - a[1]) * n[1] - a[2] * n[2]) > 0.0 {
            inner += l;
        }
    }
    (inner, all)
}

/// A sheet of glass for the cabin alone: nearly all of it (`inner_area`) faces
/// inwards, and it is a window or stands in the cockpit, no small lens outside.
fn inner_sheet((inner, all): (f64, f64), in_cockpit: bool) -> bool {
    (in_cockpit || all > 2.0 * 0.05) && inner > 0.9 * all
}

/// Where the cabin is, for a kn5 without a cockpit node (nohesi_lexus_lc500):
/// away from the ends and sides, where the lamps are.
fn amidships(c: [f64; 3]) -> bool {
    c[0].abs() < 0.7 && c[2].abs() < 0.9
}

/// Of windows (material, `inner_area`) the material the driver looks through: the
/// largest whose sheets face the cabin (a quarter of them: a pane with two sides
/// has half). None: all of them face outwards, and AC1 draws no back faces.
fn seen_from_inside(parts: impl Iterator<Item = (usize, (f64, f64))>) -> Option<usize> {
    let mut by: BTreeMap<usize, f64> = BTreeMap::new();
    for (m, (inner, all)) in parts {
        if inner > 0.25 * all {
            *by.entry(m).or_default() += inner;
        }
    }
    by.into_iter().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0))).map(|x| x.0)
}

fn sec_name(kind: Kind, interior: bool, mat: &str, used: &mut HashMap<String, usize>) -> String {
    let side = if interior { "INT" } else { "EXT" };
    let base = match kind {
        Kind::Paint => format!("{side}_SKIN"),
        // stock: one EXT_WINDOWS per car, the cockpit's own sheets
        // INT_WINDSHIELD / INT_WINDOWS (named by `plan`), INT_GLASS over the gauges
        Kind::Glass => if interior { "INT_WINDOWS".to_string() } else { "EXT_WINDOWS".to_string() },
        Kind::GaugeGlass => "INT_GLASS".to_string(),
        Kind::LampGlass => "EXT_LIGHTS_GLASS".to_string(),
        Kind::Lamp => "EXT_LIGHTS".to_string(),
        Kind::Disc => "EXT_DISC".to_string(),
        Kind::Led => "INT_LED".to_string(),
        _ => {
            let s: String = materials::slug(mat).to_uppercase().chars().take(32).collect();
            let s = s.strip_prefix("EXT_").or_else(|| s.strip_prefix("INT_")).unwrap_or(&s).to_string();
            // an AC1 material named like a stock role (ks_mclaren_p1's opaque
            // "Windows") would take that role's name: the game and check-car
            // read EXT_WINDOWS as the glass, and the real glass became
            // EXT_WINDOWS_2
            let n = format!("{side}_{s}");
            const ROLES: [&str; 11] = ["EXT_SKIN", "INT_SKIN", "EXT_WINDOWS", "INT_WINDOWS", "INT_WINDSHIELD", "INT_GLASS",
                "EXT_LIGHTS_GLASS", "EXT_LIGHTS", "EXT_DISC", "INT_LED", "EXT_GLASS"];
            if ROLES.contains(&n.as_str()) { format!("{n}_MAT") } else { n }
        }
    };
    let n = used.entry(base.clone()).or_insert(0);
    *n += 1;
    if *n == 1 { base } else { format!("{base}_{n}") }
}

/// The batches the game takes for a car's exterior, by exact name: with none
/// of them it throws "Exteriors are missing car renderer cache" when it shows
/// the car (0.10.2+release.122 RVA 0xDE43D0 collects them, 0xDE8E10 throws).
pub const EXTERIORS: [&str; 3] = ["EXT_SKIN", "EXT_BANNER", "EXT_CARBON"];

/// A car without a paint material (five nohesi_traffic_* cars: one plain
/// `08_default` atlas) has none of `EXTERIORS`: its largest plain exterior
/// section takes the name EXT_SKIN and keeps its own material. Returns the
/// name it had.
fn name_the_body(sections: &mut [Sec], area: impl Fn(usize) -> f64) -> Option<String> {
    if sections.iter().any(|s| !s.interior && EXTERIORS.contains(&s.name.as_str())) {
        return None;
    }
    let size = |s: &Sec| s.parts.iter().map(|p| area(p.0)).sum::<f64>();
    let best = (0..sections.len()).filter(|&i| !sections[i].interior && sections[i].kind == Kind::Generic)
        .max_by(|&a, &b| size(&sections[a]).total_cmp(&size(&sections[b])).then(b.cmp(&a)))?;
    Some(std::mem::replace(&mut sections[best].name, "EXT_SKIN".into()))
}

/// The surface of an instance (m^2).
fn area(i: &Inst) -> f64 {
    let m = i.mesh;
    let p = |t: usize| { let q = m.position(m.index(t) as usize); frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64]) };
    (0..m.index_count() / 3).map(|t| {
        let (a, b, c) = (p(t * 3), p(t * 3 + 1), p(t * 3 + 2));
        let (u, w) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
        (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() / 2.0
    }).sum()
}

/// The corners whose DISC_xx subtree has a mesh named like a disc
/// (`materials::disc_like`). Under a DISC_xx node without one, every plain
/// mesh is the disc (AC1 hangs the rotor there and nothing else).
fn disc_named(k: &Kn5, insts: &[Inst]) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = insts.iter().filter(|i| i.under == Under::Disc)
        .filter(|i| k.materials.get(i.material).map(|m| materials::disc_like(m, &i.node)).unwrap_or(false))
        .filter_map(|i| i.corner).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The wheel corner a body-level part sits inside: its vertices within the
/// rim radius of that wheel's axle and within the tyre width of its centre
/// plane (a loose rotor or drum modelled outside the wheel nodes).
fn wheel_at(i: &Inst, f: &Frame) -> Option<&'static str> {
    let m = f.evo_m(&i.world);
    CORNERS.into_iter().find(|c| {
        let Some(w) = f.wheel_centres.get(*c) else { return false };
        let t = f.tyre(c);
        (0..i.mesh.vertex_count).all(|v| {
            let p = i.mesh.position(v);
            let q = frame::xform(&m, [p[0] as f64, p[1] as f64, p[2] as f64]);
            let (dx, dy, dz) = (q[0] - w[0], q[1] - w[1], q[2] - w[2]);
            (dy * dy + dz * dz).sqrt() < t.rim_radius && dx.abs() < t.width
        })
    })
}

/// The material kind refined for brake discs the material rules miss, and
/// the corner whose DISC_xx bone a disc rides: under a DISC_xx node (by name,
/// or every plain mesh there when nothing is named like a disc); a
/// disc-like body-level part inside a wheel.
fn disc_route(kind: Kind, m: &crate::ac1::kn5::Material, i: &Inst, f: &Frame, interior: bool, named: &[&str]) -> (Kind, Option<&'static str>) {
    if interior {
        return (kind, i.corner);
    }
    match i.under {
        Under::Disc if kind == Kind::Generic => {
            let c = i.corner.unwrap_or("");
            if materials::disc_like(m, &i.node) || !named.contains(&c) { (Kind::Disc, i.corner) } else { (kind, i.corner) }
        }
        Under::Body if kind == Kind::Disc || (kind == Kind::Generic && materials::disc_like(m, &i.node)) => match wheel_at(i, f) {
            Some(c) => (Kind::Disc, Some(c)),
            None => (kind, None),
        },
        _ => (kind, i.corner),
    }
}

/// The exterior bone of a non-animated part.
fn ext_bone(under: Under, corner: Option<&str>, kind: Kind) -> String {
    match (under, corner, kind) {
        (_, Some(c), Kind::Disc) => format!("DISC_{c}"),
        (Under::Wheel | Under::Disc, Some(c), _) => format!("DISC_{c}"),
        (Under::Susp, Some(c), _) => format!("SUSP_{c}"),
        _ => EXT_ROOT.into(),
    }
}

/// INT_WINDSHIELD for a sheet facing forward / back in the front half of
/// the car, INT_WINDOWS for the side and rear glass.
fn glass_role(i: &Inst, f: &Frame, lo: [f64; 3], hi: [f64; 3]) -> &'static str {
    let n = facing(i, f);
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
    let c = f.evo(centroid(i));
    if n[2].abs() / l > 0.5 && c[2] > (lo[2] + hi[2]) / 2.0 { "INT_WINDSHIELD" } else { "INT_WINDOWS" }
}

/// Route the instances. `anim`: animated-part bones (`None` = none).
pub fn plan(k: &Kn5, insts: &[Inst], f: &Frame, h: &Hints, donor_ext_bones: &[Bone], mut anim: Option<&mut crate::car::animparts::Plan>) -> Plan {
    let mut notes = Vec::new();
    let mut ext: Vec<Bone> = vec![bone(EXT_ROOT, "", frame::I4)];
    let mut int: Vec<Bone> = vec![bone(INT_ROOT, "", frame::I4)];
    // the body's extent for the damage bones
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for i in insts.iter().filter(|i| !i.cockpit && i.under == Under::Body) {
        let c = f.evo(centroid(i));
        for kk in 0..3 {
            lo[kk] = lo[kk].min(c[kk]);
            hi[kk] = hi[kk].max(c[kk]);
        }
    }
    if !lo[0].is_finite() {
        lo = [-0.9, 0.2, -2.0];
        hi = [0.9, 1.2, 2.0];
    }
    let midy = (lo[1] + hi[1]) / 2.0;
    // mirrors: placed where their meshes are
    let mut mirror_pos: BTreeMap<&str, [f64; 3]> = BTreeMap::new();
    for i in insts.iter() {
        if h.mirrors.contains(&i.node.to_lowercase()) {
            if let Some((a, b)) = both_sides(i, f).filter(|_| !i.cockpit) {
                mirror_pos.entry("MIRROR_1").or_insert(a);
                mirror_pos.entry("MIRROR_2").or_insert(b);
                // all the car's mirrors in one mesh: its centre is the rear-view
                if let (_, Some(c)) = mirror_span(i, f) {
                    mirror_pos.entry("MIRROR_0").or_insert(c);
                }
                continue;
            }
            let which = mirror_of(i, f, i.cockpit);
            mirror_pos.entry(which).or_insert(f.evo(centroid(i)));
        }
    }
    let door_y = midy;
    ext.push(bone("DOOR_L", EXT_ROOT, frame::translation([hi[0] * 0.95, door_y, (lo[2] + hi[2]) * 0.5 + 0.4])));
    ext.push(bone("DOOR_R", EXT_ROOT, frame::translation([lo[0] * 0.95, door_y, (lo[2] + hi[2]) * 0.5 + 0.4])));
    for (name, side) in [("MIRROR_1", 1.0), ("MIRROR_2", -1.0)] {
        let p = mirror_pos.get(name).copied().unwrap_or([side * hi[0].abs().max(0.8), hi[1] * 0.75, (lo[2] + hi[2]) * 0.5 + 0.6]);
        ext.push(bone(name, EXT_ROOT, frame::translation(p)));
    }
    ext.push(bone("FRONT_BUMPER", EXT_ROOT, frame::translation([0.0, lo[1] + 0.3, hi[2]])));
    ext.push(bone("REAR_BUMPER", EXT_ROOT, frame::translation([0.0, lo[1] + 0.3, lo[2]])));
    ext.push(bone("HOOD", EXT_ROOT, frame::translation([0.0, midy + 0.25, hi[2] * 0.6])));
    // the donor's wiper chain (the wiper system names its bones)
    for b in donor_ext_bones.iter().filter(|b| b.name.starts_with("WIPER")) {
        ext.push(b.clone());
    }
    // HUB bones where the physics puts the wheels (Frame::hub); the parts
    // bound under them move with them (section_geo), the rims and tyres are
    // attached to them
    let shifted: Vec<String> = CORNERS.iter().filter(|c| f.hub_shift(c) != [0.0; 3])
        .map(|c| { let d = f.hub_shift(c); format!("{c} {:+.0}/{:+.0} mm", d[0] * 1000.0, d[2] * 1000.0) }).collect();
    if !shifted.is_empty() {
        notes.push(format!("frame: wheels drawn at the physics wheels (suspensions.ini), across/along: {}", shifted.join(", ")));
    }
    for c in CORNERS {
        ext.push(bone(&format!("HUB_{c}"), EXT_ROOT, frame::translation(f.hub(c))));
        for part in ["DISC", "WHEEL", "SUSP", "TYRE"] {
            ext.push(bone(&format!("{part}_{c}"), &format!("HUB_{c}"), frame::I4));
        }
    }
    // interior
    let steer = f.node_world.iter().find(|(n, _)| n.eq_ignore_ascii_case("STEER_HR")).map(|(_, m)| f.evo_m(m)).unwrap_or(frame::translation([0.35, 0.75, 0.1]));
    int.push(bone("STEER_BASE", INT_ROOT, steer));
    let m0 = mirror_pos.get("MIRROR_0").copied().unwrap_or([0.0, hi[1] * 0.9, 0.2]);
    int.push(bone("MIRROR_0", INT_ROOT, frame::translation(m0)));
    int.push(bone("SEATBELT_ON", INT_ROOT, frame::I4));
    int.push(bone("SEATBELT_OFF", INT_ROOT, frame::I4));
    // sections
    let mut sections: Vec<Sec> = Vec::new();
    let mut by_key: HashMap<(Kind, usize, bool, String), usize> = HashMap::default();
    let mut used: HashMap<String, usize> = HashMap::default();
    let mut wheel_parts = Vec::new();
    let mut bound: Vec<(String, bool)> = Vec::new();
    let named = disc_named(k, insts);
    let cockpit_mats: HashSet<usize> = insts.iter().filter(|i| i.cockpit).map(|i| i.material).collect();
    let cockpit_box = crate::car::geometry::cockpit_box(insts);
    let mut cabin_parts: Vec<String> = Vec::new();
    let mut window_sheets: Vec<String> = Vec::new();
    let mut parked_parts: Vec<String> = Vec::new();
    for (ii, i) in insts.iter().enumerate() {
        if parked(i, f) {
            parked_parts.push(i.node.clone());
            continue;
        }
        // the seat belts are meshes of their own (car::belts)
        if crate::car::belts::belt_of(&i.path).is_some() || h.drop.contains(&i.node.to_lowercase()) {
            continue;
        }
        let Some(m) = k.materials.get(i.material) else {
            notes.push(format!("geometry: {} has no material {} - dropped", i.node, i.material));
            continue;
        };
        let forced_int = anim.as_ref().map(|a| a.force_interior(&i.path)).unwrap_or(false);
        // a part outside COCKPIT_HR on an interior material the cockpit uses
        // (ks_toyota_ae86's gauge faces, GEO_DASH_OPAQUE at the kn5 root on
        // INT_DETAILS_OPAQUE) is the cabin's: in the exterior mesh it was
        // shaded as bodywork, near black under the roof
        // - opaque, and inside the cockpit's bounds: not a door mirror or a
        // side window on an INT material (bdc_streetspec_miata_v4)
        // - or a self-lit part there that is no lamp (bdc_streetspec_aristo_v4's
        //   s14int_jvc_screen, ksEmissive 3, beside the cockpit's nodes): an
        //   exterior part has no emission, so the screen showed only lit
        let lit = m.prop("ksEmissive").is_some_and(|p| p.v3.iter().any(|&e| e > 0.05)) && !h.lamps.contains(&i.node.to_lowercase());
        let cabin = !i.cockpit && i.under == Under::Body && (m.name.to_ascii_uppercase().starts_with("INT") && cockpit_mats.contains(&i.material) || lit)
            && m.blend_mode == 0 && !m.alpha_tested && !m.shader.to_lowercase().contains("glass")
            && crate::car::geometry::in_cockpit_box(i, cockpit_box);
        // an LED outside COCKPIT_HR inside its bounds (leds::plan took it)
        // (and one the lamp stage found there: a tell-tale or a pane under the
        // names of lamp glass, a backlit dial)
        let node = i.node.to_lowercase();
        let lit_cabin = !i.cockpit && h.cabin.contains(&node) && (h.panes.contains(&node) || h.dark_screens.contains(&node) || h.backlights.contains_key(&node)
            || materials::kind_of(m, &i.node, false, i.blur, false, h) == Kind::LampGlass);
        let interior = i.cockpit || forced_int || cabin || lit_cabin || h.leds.contains(&node);
        if cabin {
            cabin_parts.push(i.node.clone());
        }
        let kind = materials::kind_of(m, &i.node, i.under == Under::Wheel, i.blur, interior, h);
        // AC1's ksWindscreen is the cockpit side of the windscreen / windows
        // (shown from inside only): the interior's INT_WINDSHIELD / INT_WINDOWS
        let interior = interior || (kind == Kind::Glass && m.shader.to_lowercase().contains("windscreen"));
        // so is a sheet that shows to the cabin only, wherever the kn5 keeps it:
        // a window (nohesi_bmw_g87_adro's INT_WINDOW, nohesituned_dodge_viper's
        // door_glasslf_int) or the pane over the dials (nohesi_lexus_lc500's
        // Base Weight017). On the outer glass's material it was a brown haze
        // over what lies behind in the game
        let sheet = kind == Kind::Glass && !interior && i.under == Under::Body
            && inner_sheet(inner_area(i, f), crate::car::geometry::in_cockpit_box(i, cockpit_box) || amidships(f.evo(centroid(i))));
        let kind = if sheet {
            window_sheets.push(i.node.clone());
            materials::kind_of(m, &i.node, false, i.blur, true, h)
        } else {
            kind
        };
        let interior = interior || sheet;
        let (kind, corner) = disc_route(kind, m, i, f, interior, &named);
        if matches!(kind, Kind::Tyre | Kind::Rim | Kind::RimBlur) {
            wheel_parts.push(ii);
            continue;
        }
        let mut mirror_bone = String::new();
        let (kind, name_hint) = if kind == Kind::Mirror {
            let which = mirror_of(i, f, interior);
            mirror_bone = which.to_string();
            (kind, which.to_string())
        } else if matches!(kind, Kind::Lamp | Kind::Led) {
            // car functions: one section per function set / LED
            (kind, h.groups.get(&i.node.to_lowercase()).cloned().unwrap_or_default())
        } else if kind == Kind::Glass && interior {
            (kind, glass_role(i, f, lo, hi).to_string())
        } else if h.backlights.contains_key(&i.node.to_lowercase()) {
            // dash backlights: a section of their own per colour (lit by
            // the lamp stage)
            (kind, h.groups.get(&i.node.to_lowercase()).cloned().unwrap_or_else(|| "backlight".to_string()))
        } else {
            (kind, String::new())
        };
        let interior = if kind == Kind::Mirror { mirror_bone == "MIRROR_0" } else { interior };
        let anim_bone = anim.as_ref().and_then(|a| a.bone_for(&i.path, interior));
        if anim_bone.is_some() {
            bound.push((i.path.clone(), interior));
        }
        let bone_name = anim_bone.unwrap_or_else(|| {
            if kind == Kind::Mirror && !interior {
                return mirror_bone.clone();
            }
            if interior {
                if i.steer { "STEER_BASE".into() } else { INT_ROOT.into() }
            } else {
                ext_bone(i.under, corner, kind)
            }
        });
        // one batch per mirror, per window role (stock: one EXT_WINDOWS,
        // one INT_WINDSHIELD, one INT_WINDOWS); an INT_GLASS per AC1 material
        // (ks_ferrari_250_gto's is its lamps' red lenses)
        let one = matches!(kind, Kind::Mirror | Kind::Glass);
        let key = (kind, if one { 0 } else { i.material }, interior, name_hint.clone());
        let si = *by_key.entry(key).or_insert_with(|| {
            let name = if kind == Kind::Mirror || (kind == Kind::Glass && interior) { name_hint.clone() } else { sec_name(kind, interior, &m.name, &mut used) };
            sections.push(Sec { name, kind, material: i.material, interior, parts: Vec::new(), copied: false, unseen: false });
            sections.len() - 1
        });
        sections[si].parts.push((ii, bone_name));
        // one mesh for both outside mirrors: its other half is the other
        // mirror (`section_geo` keeps each side's triangles)
        if kind == Kind::Mirror && !interior && both_sides(i, f).is_some() {
            let other = if mirror_bone == "MIRROR_1" { "MIRROR_2" } else { "MIRROR_1" };
            let si = *by_key.entry((kind, 0, false, other.to_string())).or_insert_with(|| {
                sections.push(Sec { name: other.to_string(), kind, material: i.material, interior: false, parts: Vec::new(), copied: false, unseen: false });
                sections.len() - 1
            });
            sections[si].parts.push((ii, other.to_string()));
            // and its centre band, if it has one, the inside rear-view
            // (bdc_streetspec_aristo_v4's one "mirror" mesh holds all three)
            if mirror_span(i, f).1.is_some() {
                let si = *by_key.entry((kind, 0, true, "MIRROR_0".to_string())).or_insert_with(|| {
                    sections.push(Sec { name: "MIRROR_0".to_string(), kind, material: i.material, interior: true, parts: Vec::new(), copied: false, unseen: false });
                    sections.len() - 1
                });
                sections[si].parts.push((ii, INT_ROOT.to_string()));
            }
        }
    }
    // a window section holds every glass of its role and wears the material
    // most of it has (ks_porsche_919_hybrid_2016's wore its first part's,
    // the sponsor print on the glass)
    for s in sections.iter_mut().filter(|s| matches!(s.kind, Kind::Glass)) {
        let mut by: BTreeMap<usize, f64> = BTreeMap::new();
        for (ii, _) in &s.parts {
            *by.entry(insts[*ii].material).or_default() += area(&insts[*ii]);
        }
        if let Some((m, _)) = by.into_iter().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0))) {
            s.material = m;
        }
    }
    if let Some(s) = name_the_body(&mut sections, |i| area(&insts[i])) {
        notes.push(format!("geometry: no paint material; the largest body part ({s}) is EXT_SKIN"));
    }
    // stock cars carry the windows twice: EXT_WINDOWS outside and the cockpit's
    // INT_WINDSHIELD / INT_WINDOWS. An AC1 car without cockpit-side glass gets
    // its windows copied into the interior (on the cockpit root).
    if !sections.iter().any(|s| s.kind == Kind::Glass && s.interior) {
        let ext: Vec<(usize, usize)> = sections.iter().filter(|s| s.kind == Kind::Glass && !s.interior).flat_map(|s| s.parts.iter().map(move |p| (s.material, p.0))).collect();
        for (mat, ii) in ext {
            let role = glass_role(&insts[ii], f, lo, hi);
            let si = match sections.iter().position(|s| s.kind == Kind::Glass && s.interior && s.name == role) {
                Some(x) => x,
                None => {
                    sections.push(Sec { name: role.to_string(), kind: Kind::Glass, material: mat, interior: true, parts: Vec::new(), copied: true, unseen: false });
                    sections.len() - 1
                }
            };
            sections[si].parts.push((ii, INT_ROOT.to_string()));
        }
        // they wear the material of the sheets that face the cabin
        for s in sections.iter_mut().filter(|s| s.copied) {
            let seen = seen_from_inside(s.parts.iter().map(|(ii, _)| (insts[*ii].material, inner_area(&insts[*ii], f))));
            s.unseen = seen.is_none();
            s.material = seen.unwrap_or(s.material);
        }
        if sections.iter().any(|s| s.kind == Kind::Glass && s.interior) {
            notes.push("geometry: no cockpit-side glass in the kn5 - the windows are copied into the interior (stock INT_WINDSHIELD / INT_WINDOWS)".into());
        }
    }
    // animated-part bones: only where they carry geometry
    if let Some(a) = anim.as_mut() {
        a.settle(bound.iter().map(|(p, i)| (p.as_str(), *i)));
        ext.extend(a.bone_list(false));
        int.extend(a.bone_list(true));
        a.fix_steer_bones(&mut int);
    }
    let lamps = sections.iter().filter(|s| s.kind == Kind::Lamp).count();
    if !parked_parts.is_empty() {
        parked_parts.dedup();
        notes.push(format!("geometry: {} part(s) parked far from the car (optional parts CSP moves into place) left out: {}", parked_parts.len(), parked_parts.iter().take(8).cloned().collect::<Vec<_>>().join(" ")));
    }
    if !cabin_parts.is_empty() {
        cabin_parts.dedup();
        notes.push(format!("geometry: {} part(s) outside COCKPIT_HR on cockpit materials go to the interior: {}", cabin_parts.len(), cabin_parts.join(" ")));
    }
    if !window_sheets.is_empty() {
        notes.push(format!("geometry: {} glass sheet(s) that face the cabin go to the interior: {}", window_sheets.len(), window_sheets.join(" ")));
    }
    notes.push(format!("geometry: {} sections ({} exterior, {} interior, {lamps} lamp), {} wheel parts",
        sections.len(), sections.iter().filter(|s| !s.interior).count(), sections.iter().filter(|s| s.interior).count(), wheel_parts.len()));
    // WHEEL_xx / TYRE_xx at the AC1 tyre's mid-plane (stock skeletons carry
    // them off the HUB, always together): the one lathed tyre per axle is
    // centred on its bone, so a tyre the AC1 model sits off the WHEEL node
    // (bdc_streetspec_rx7_v4: 21 mm) would otherwise be drawn off its rim;
    // the wheel stage shifts the rims back by the same amount
    let offs = crate::car::wheels::tyre_offsets(insts, &wheel_parts, f, k, h);
    for b in ext.iter_mut() {
        if let Some(c) = b.name.strip_prefix("WHEEL_").or_else(|| b.name.strip_prefix("TYRE_")) {
            if let Some(&o) = offs.get(c) {
                b.local = frame::translation([o, 0.0, 0.0]);
            }
        }
    }
    Plan { ext_bones: ext, int_bones: int, sections, wheel_parts, notes }
}

/// Shift a section's UVs by whole tiles into 0..1 (kn5 v runs 0..-1; stock
/// mirrors and discs run 0..1 with the same orientation, and a wrapped
/// texture reads the same either way).
///
/// A span of at most one tile is shifted by the tile its middle falls in and
/// the few thousandths past the tile edge clamped; the floor of the low end
/// is thrown off by float noise at the edge: ks_ferrari_488_gt3's centre
/// mirror runs v -1.0002..0 (shifted to 1..2) and ks_toyota_ts040's right
/// mirror u -0.003..0.48 (shifted to 1..1.48; check-car: "MIRROR_2 UVs
/// leave 0..1"). A longer span keeps the low end's tile.
fn unit_uvs(g: &mut Geo) {
    for k in 0..2 {
        let lo = g.verts.iter().map(|v| v.uv[k]).fold(f32::INFINITY, f32::min);
        let hi = g.verts.iter().map(|v| v.uv[k]).fold(f32::NEG_INFINITY, f32::max);
        if !lo.is_finite() {
            return;
        }
        let mut d = if hi - lo <= 1.006 { ((lo + hi) / 2.0).floor() } else { (lo + 2e-3).floor() };
        // a span that fits one tile but pokes out of it after the shift
        // slides in whole (ks_maserati_quattroporte's MIRROR_0 runs v
        // -0.01..0.94: past the clamp tolerance, check-car "UVs leave 0..1")
        if hi - lo <= 1.0 {
            if lo - d < 0.0 {
                d = lo;
            } else if hi - d > 1.0 {
                d = hi - 1.0;
            }
        }
        for v in g.verts.iter_mut() {
            v.uv[k] -= d;
            if v.uv[k] > -6e-3 && v.uv[k] < 1.006 {
                v.uv[k] = v.uv[k].clamp(0.0, 1.0);
            }
        }
    }
}

/// Mirror glass UVs a render target can be stretched over: each axis spans
/// something (w_datsun_240z's MIRROR_1 has every vertex on one UV) and fits
/// one tile (its MIRROR_2 runs v 0.21..12).
fn mirror_uvs_usable(g: &Geo) -> bool {
    let spans = (0..2).all(|k| {
        let lo = g.verts.iter().map(|v| v.uv[k]).fold(f32::INFINITY, f32::min);
        let hi = g.verts.iter().map(|v| v.uv[k]).fold(f32::NEG_INFINITY, f32::max);
        hi - lo > 0.02 && hi - lo <= 1.0 + 1e-3
    });
    // u must follow the glass across (car X) and v up / down (car Y), or the
    // image's orientation is undefined: ma_t180_grx's MIRROR_0 is a
    // cylinder ("Cilindro.008") whose u runs round it (correlation with X
    // 0.00), the validator then reads a flipped image
    spans && corr(g, 0, 0).abs() >= 0.3 && corr(g, 1, 1).abs() >= 0.3
}

/// Correlation of uv component `k` with position axis `a` over the vertices.
fn corr(g: &Geo, k: usize, a: usize) -> f64 {
    let n = g.verts.len().max(1) as f64;
    let (mu, mp) = g.verts.iter().fold((0.0, 0.0), |s, v| (s.0 + v.uv[k] as f64, s.1 + v.pos[a] as f64));
    let (mu, mp) = (mu / n, mp / n);
    let (mut c, mut su, mut sp) = (0.0, 0.0, 0.0);
    for v in &g.verts {
        let (du, dp) = (v.uv[k] as f64 - mu, v.pos[a] as f64 - mp);
        c += du * dp;
        su += du * du;
        sp += dp * dp;
    }
    if su <= 1e-18 || sp <= 1e-18 { 0.0 } else { c / (su * sp).sqrt() }
}

/// UVs 0..1 from the glass's own plane: u across it (horizontal), v down it.
fn planar_uvs(g: &mut Geo) {
    let mut n = [0f64; 3];
    for t in g.idx.chunks_exact(3) {
        let p = |i: u32| g.verts[i as usize].pos.map(|x| x as f64);
        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
        let (e, f) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        n[0] += e[1] * f[2] - e[2] * f[1];
        n[1] += e[2] * f[0] - e[0] * f[2];
        n[2] += e[0] * f[1] - e[1] * f[0];
    }
    // u: horizontal in the plane (up x n), else car +X
    let mut u = [n[2], 0.0, -n[0]];
    let l = (u[0] * u[0] + u[2] * u[2]).sqrt();
    u = if l > 1e-9 { [u[0] / l, 0.0, u[2] / l] } else { [1.0, 0.0, 0.0] };
    // v: down the glass
    let axes = [u, [0.0, -1.0, 0.0]];
    for k in 0..2 {
        let d: Vec<f64> = g.verts.iter().map(|v| (0..3).map(|i| v.pos[i] as f64 * axes[k][i]).sum()).collect();
        let lo = d.iter().cloned().fold(f64::MAX, f64::min);
        let span = (d.iter().cloned().fold(f64::MIN, f64::max) - lo).max(1e-6);
        for (v, x) in g.verts.iter_mut().zip(d) {
            v.uv[k] = ((x - lo) / span) as f32;
        }
    }
}

/// A mirror's render-target UVs (texcoords1). Each mirror renders into its
/// own target (the renderer makes one `mirror_texture` per mirror) and
/// stock mirrors map it with texcoords1: on all 202 stock MIRROR_0 / 1 / 2
/// batches texcoords1 is an affine stretch of texcoords0 (residual under
/// 0.001 on the MX-5 NA) into a per-mirror box, u rising with +X (car left)
/// and v rising downwards (-Y). An axis whose AC1 UVs already span most of
/// 0..1 keeps them (stock does: the MX-5 NA's MIRROR_0 and the side mirrors'
/// v); AC1's side mirrors share one target, each on half of it, so their u is
/// stretched into the stock box (medians: side mirrors u 0.11..0.89, the
/// centre mirror 0.03..0.97, v 0.01..0.99). Ours were all zero: the whole
/// glass showed one texel of the target.
pub const MIRROR_UV1_SIDE: [f32; 4] = [0.11, 0.01, 0.89, 0.99];
pub const MIRROR_UV1_CENTRE: [f32; 4] = [0.03, 0.01, 0.97, 0.99];

pub fn mirror_uv1(g: &mut Geo, centre: bool) {
    let n = g.verts.len();
    if n == 0 {
        return;
    }
    let bx = if centre { MIRROR_UV1_CENTRE } else { MIRROR_UV1_SIDE };
    // the stock orientation: d(u)/d(x) > 0, d(v)/d(y) < 0
    let cov = |k: usize, a: usize| -> f64 {
        let (mu, mp) = g.verts.iter().fold((0.0, 0.0), |s, v| (s.0 + v.uv[k] as f64, s.1 + v.pos[a] as f64));
        let (mu, mp) = (mu / n as f64, mp / n as f64);
        g.verts.iter().map(|v| (v.uv[k] as f64 - mu) * (v.pos[a] as f64 - mp)).sum()
    };
    let flip = [cov(0, 0) < 0.0, cov(1, 1) > 0.0];
    for k in 0..2 {
        let lo = g.verts.iter().map(|v| v.uv[k]).fold(f32::INFINITY, f32::min);
        let hi = g.verts.iter().map(|v| v.uv[k]).fold(f32::NEG_INFINITY, f32::max);
        let span = (hi - lo).max(1e-6);
        if !flip[k] && span >= 0.6 && lo >= 0.0 && hi <= 1.0 {
            for v in g.verts.iter_mut() {
                v.uv1[k] = v.uv[k];
            }
            continue;
        }
        for v in g.verts.iter_mut() {
            let mut t = (v.uv[k] - lo) / span;
            if flip[k] {
                t = 1.0 - t;
            }
            v.uv1[k] = bx[k] + t * (bx[k + 2] - bx[k]);
        }
    }
}

/// The UV fix-ups of the sections that need them: mirrors (0..1 + their
/// render-target UVs) and the brake discs (0..1, as on all 71 stock EXT_DISC).
pub fn fix_uvs(name: &str, g: &mut Geo) {
    if name.starts_with("MIRROR_") {
        if !mirror_uvs_usable(g) {
            planar_uvs(g);
        }
        unit_uvs(g);
        mirror_uv1(g, name == "MIRROR_0");
    } else if name.starts_with("EXT_DISC") {
        unit_uvs(g);
    }
}

// ------------------------------------------------------- fallback disc --

/// The disc's outer radius over the rim radius (RIM_RADIUS) for a generated
/// disc. OURS, calibrated on the 70 stock cars with a disc
/// (`examples/dev/discsurvey.rs`): the stock disc's outer radius over the inner
/// radius of its tyre is 0.62..0.78 (p10..p90), median 0.71.
pub const DISC_RIM_RATIO: f64 = 0.70;

fn f32v(b: Option<&[u8]>) -> Vec<f32> {
    b.map(|b| b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()).unwrap_or_default()
}

/// The EXT_DISC of a stock-format mesh (the donor's exterior) per corner:
/// LOD0 triangles whose vertices all ride DISC_xx, in that bone's frame.
pub fn stock_discs(mesh: &[u8]) -> BTreeMap<&'static str, Geo> {
    let mut out = BTreeMap::new();
    let Ok(top) = crate::io::pb::Msg::parse(mesh) else { return out };
    let Some(lod) = top.subs(5).into_iter().next() else { return out };
    let (pos, nrm, uv, tan, bi) = (f32v(lod.bytes(5)), f32v(lod.bytes(6)), f32v(lod.bytes(7)), f32v(lod.bytes(8)), f32v(lod.bytes(10)));
    let idx = lod.bytes(11).map(crate::io::pb::varints).unwrap_or_default();
    let bones = lod.subs(12);
    let names: Vec<String> = bones.iter().map(|b| b.str(1).unwrap_or_default()).collect();
    let worlds = geometry::bone_worlds(&bones);
    let nv = pos.len() / 3;
    if nrm.len() < nv * 3 || uv.len() < nv * 2 || tan.len() < nv * 4 || bi.len() < nv * 4 {
        return out;
    }
    for c in CORNERS {
        let Some(b) = names.iter().position(|n| *n == format!("DISC_{c}")) else { continue };
        let Some(to_bone) = frame::inv(&frame::m64(&worlds[b])) else { continue };
        let mut g = Geo::default();
        let mut remap: HashMap<usize, u32> = HashMap::default();
        for s in lod.subs(4).iter().filter(|s| s.str(1).as_deref() == Some("EXT_DISC")) {
            let (st, n) = (s.varint(2).unwrap_or(0) as usize, s.varint(3).unwrap_or(0) as usize);
            for t in idx.get(st..st + n).unwrap_or(&[]).chunks_exact(3) {
                let t: Vec<usize> = t.iter().map(|&v| v as usize).collect();
                if !t.iter().all(|&v| v < nv && bi[v * 4] as usize == b) {
                    continue;
                }
                for &v in &t {
                    let k = *remap.entry(v).or_insert_with(|| {
                        let p = frame::xform(&to_bone, [pos[v * 3] as f64, pos[v * 3 + 1] as f64, pos[v * 3 + 2] as f64]);
                        let d = frame::xdir(&to_bone, [nrm[v * 3] as f64, nrm[v * 3 + 1] as f64, nrm[v * 3 + 2] as f64]);
                        let e = frame::xdir(&to_bone, [tan[v * 4] as f64, tan[v * 4 + 1] as f64, tan[v * 4 + 2] as f64]);
                        g.verts.push(geometry::Vert {
                            pos: [p[0] as f32, p[1] as f32, p[2] as f32],
                            nrm: [d[0] as f32, d[1] as f32, d[2] as f32],
                            uv: [uv[v * 2], uv[v * 2 + 1]],
                            uv1: [0.0; 2],
                            tan: [e[0] as f32, e[1] as f32, e[2] as f32, tan[v * 4 + 3]],
                            bone: 0,
                            pad: 0,
                        });
                        g.verts.len() as u32 - 1
                    });
                    g.idx.push(k);
                }
            }
        }
        if g.tris() > 0 {
            out.insert(c, g);
        }
    }
    out
}

/// A plain generated disc (ring 0.45..1 of `r`, 22 mm thick, 48 segments)
/// for a corner the template mesh has no disc for.
fn ring_disc(r: f64) -> Geo {
    let (ri, h) = (0.45 * r, 0.011);
    let prof = [(h, ri), (h, r), (-h, r), (-h, ri), (h, ri)];
    let mut g = crate::car::wheels::lathe(&prof, 48);
    for v in g.verts.iter_mut() {
        v.uv[1] = v.uv[1].clamp(0.0, 1.0);
    }
    g
}

/// EXT_DISC for a car whose model has no brake disc: per corner the
/// template's (the donor's stock) disc scaled to DISC_RIM_RATIO of that
/// wheel's rim radius, on its DISC_xx bone at the wheel centre; the
/// generated ring where the template has none for a corner. The game needs
/// the batch: the car renderer's material commit dereferences the EXT_DISC
/// slot without a null check.
pub fn fallback_disc(template: Option<&[u8]>, f: &Frame, bones: &[Bone]) -> (Geo, String) {
    let stock = template.map(stock_discs).unwrap_or_default();
    let worlds = geometry::worlds_of(bones);
    let mut g = Geo::default();
    let mut from = Vec::new();
    for c in CORNERS {
        let name = format!("DISC_{c}");
        let (Some(bi), Some(w)) = (bones.iter().position(|b| b.name == name), worlds.get(&name)) else { continue };
        let target = DISC_RIM_RATIO * f.tyre(c).rim_radius;
        let (src, scale) = match stock.get(c) {
            Some(s) => {
                let r = s.verts.iter().map(|v| ((v.pos[1] * v.pos[1] + v.pos[2] * v.pos[2]) as f64).sqrt()).fold(0.0, f64::max);
                (s.clone(), if r > 1e-3 { target / r } else { 1.0 })
            }
            None => (ring_disc(target), 1.0),
        };
        from.push(if stock.contains_key(c) { format!("{c} x{scale:.2}") } else { format!("{c} ring") });
        let base = g.verts.len() as u32;
        for v in &src.verts {
            let p = frame::xform(w, [v.pos[0] as f64 * scale, v.pos[1] as f64 * scale, v.pos[2] as f64 * scale]);
            let d = frame::xdir(w, [v.nrm[0] as f64, v.nrm[1] as f64, v.nrm[2] as f64]);
            let e = frame::xdir(w, [v.tan[0] as f64, v.tan[1] as f64, v.tan[2] as f64]);
            g.verts.push(geometry::Vert {
                pos: [p[0] as f32, p[1] as f32, p[2] as f32],
                nrm: [d[0] as f32, d[1] as f32, d[2] as f32],
                tan: [e[0] as f32, e[1] as f32, e[2] as f32, v.tan[3]],
                bone: bi as u16,
                ..*v
            });
        }
        g.idx.extend(src.idx.iter().map(|i| i + base));
    }
    (g, format!("geometry: no brake disc in the model - stock disc on DISC_xx ({})", from.join(", ")))
}

/// The section's geometry in EVO space.
fn section_geo(s: &Sec, insts: &[Inst], f: &Frame, bones: &[Bone]) -> (Geo, usize) {
    let idx: HashMap<&str, u16> = bones.iter().enumerate().map(|(i, b)| (b.name.as_str(), i as u16)).collect();
    let mut g = Geo::default();
    for (ii, b) in &s.parts {
        let i = &insts[*ii];
        let m = f.evo_m(&i.world);
        let bi = idx.get(b.as_str()).copied().unwrap_or(0);
        let from = g.idx.len();
        let vfrom = g.verts.len();
        geometry::append(&mut g, i.mesh, &m, bi);
        // brake parts follow their HUB to the physics wheel (Frame::hub)
        if let Some(c) = b.strip_prefix("DISC_").or_else(|| b.strip_prefix("SUSP_")) {
            let d = f.hub_shift(c);
            if d != [0.0; 3] {
                for v in &mut g.verts[vfrom..] {
                    v.pos[0] += d[0] as f32;
                    v.pos[2] += d[2] as f32;
                }
            }
        }
        // a mirror keeps its own triangles: an outside one its side of the car
        // (+X MIRROR_1, -X MIRROR_2); from a mesh holding every mirror (see
        // `both_sides`) the sides beyond the centre band and MIRROR_0 the band
        if s.kind == Kind::Mirror {
            let all = both_sides(i, f).is_some();
            let c = MIRROR_CENTRE as f32;
            let keep = |x: f32| match s.name.as_str() {
                "MIRROR_1" => if all { x >= c } else { x >= 0.0 },
                "MIRROR_2" => if all { x <= -c } else { x < 0.0 },
                _ => !all || x.abs() < c,
            };
            let verts = &g.verts;
            let tail: Vec<u32> = g.idx[from..].chunks_exact(3).filter(|t| keep(t.iter().map(|&v| verts[v as usize].pos[0]).sum::<f32>() / 3.0)).flatten().copied().collect();
            g.idx.truncate(from);
            g.idx.extend(tail);
        }
    }
    if s.copied {
        inset(&mut g);
    }
    let pairs = geometry::split_double_sided(&mut g, 0.0004);
    geometry::compact(&mut g);
    (g, pairs)
}

/// Copied interior glass moved `GLASS_INSET` into the car: along each
/// vertex normal turned to face away from the cabin centre (0, 0.6, 0) (a
/// window seen from outside faces out; a double-sided pane's inner face
/// moves inward too).
fn inset(g: &mut Geo) {
    for v in &mut g.verts {
        let n = v.nrm;
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if !(l > 1e-6) {
            continue;
        }
        let out = v.pos[0] * n[0] + (v.pos[1] - 0.6) * n[1] + v.pos[2] * n[2];
        let k = if out >= 0.0 { GLASS_INSET / l } else { -GLASS_INSET / l };
        for c in 0..3 {
            v.pos[c] -= k * n[c];
        }
    }
}

pub struct Written {
    /// (section name, kind, kn5 material, interior, material path)
    pub sections: Vec<(String, Kind, usize, bool, String)>,
    pub notes: Vec<String>,
}

/// Build both meshes and their materials into `files`.
#[allow(clippy::too_many_arguments)]
pub fn write(files: &mut Files, id: &str, stem: &str, k: &Kn5, insts: &[Inst], f: &Frame, p: &Plan, tex: &mut Tex, t: &Templates, game: Option<&crate::validate::Game>, default_skin: Option<(&str, std::path::PathBuf)>, author: &Author, fin: &crate::car::skins::Finishes) -> Result<Written> {
    let base = format!("content\\cars\\{id}");
    let mut notes = Vec::new();
    let mut out = Vec::new();
    let mut ext_secs = Vec::new();
    let mut int_secs = Vec::new();
    let mut pairs_total = 0;
    for s in &p.sections {
        let m = &k.materials[s.material];
        let bones = if s.interior { &p.int_bones } else { &p.ext_bones };
        let (mut geo, pairs) = section_geo(s, insts, f, bones);
        pairs_total += pairs;
        if geo.tris() == 0 {
            continue;
        }
        fix_uvs(&s.name, &mut geo);
        let mat_path = if s.kind == Kind::Mirror {
            let stock = format!("content\\cars\\common_assets\\materials\\{}.material", s.name);
            if game.map(|g| g.has(&stock)).unwrap_or(false) {
                stock
            } else {
                format!("{base}\\materials\\{}.material", s.name)
            }
        } else {
            let skin = default_skin.clone();
            let d = fin.of(default_skin.as_ref().map(|(n, _)| *n), s.material);
            let inp = MatIn { kind: s.kind, m, interior: s.interior, finish: d.finish, metallic: d.metallic, skin };
            let mm = if s.unseen {
                materials::clear_sheet(if s.name == "INT_WINDSHIELD" { &t.windshield_int } else { &t.glass_int })
            } else if s.kind == Kind::Glass && s.name == "INT_WINDSHIELD" {
                materials::windscreen_in(tex, &t.windshield_int, m, inp.skin.as_ref().map(|(n, p)| (*n, p.as_path())))
            } else {
                materials::build(files, tex, t, &inp)
            };
            let path = format!("{base}\\materials\\{}.material", s.name);
            files.put(&path, mm.encode());
            path
        };
        let sec = Section { name: s.name.clone(), material: mat_path.clone(), geo };
        if s.interior { int_secs.push(sec) } else { ext_secs.push(sec) }
        out.push((s.name.clone(), s.kind, s.material, s.interior, mat_path));
    }
    if pairs_total > 0 {
        notes.push(format!("geometry: {pairs_total} double-sided triangle pairs separated"));
    }
    let ep = format!("{base}\\meshes\\{stem}_exterior.mesh");
    let ip = format!("{base}\\meshes\\{stem}_interior.mesh");
    let et = files.get(&ep).cloned();
    let it = files.get(&ip).cloned();
    if !ext_secs.iter().any(|s| s.name == "EXT_DISC") {
        let (geo, note) = fallback_disc(et.as_deref(), f, &p.ext_bones);
        if geo.tris() > 0 {
            let path = format!("{base}\\materials\\EXT_DISC.material");
            files.put(&path, t.disc.encode());
            ext_secs.push(Section { name: "EXT_DISC".into(), material: path, geo });
            notes.push(note);
        }
    }
    // no cabin batch (none at all, or only glass / mirrors / lamps copied in:
    // nohesi_traffic_bmw_x5 has no cockpit, only its windows)
    let cabin = out.iter().any(|(_, kind, _, interior, _)| *interior && !matches!(kind, Kind::Glass | Kind::GaugeGlass | Kind::Mirror | Kind::Led | Kind::Lamp));
    if !cabin {
        notes.push(if int_secs.is_empty() { "geometry: no interior parts - placeholder interior".to_string() } else { "geometry: no cabin parts (only glass / mirrors / lamps) - placeholder interior batch added".to_string() });
        int_secs.push(geometry::placeholder(&format!("{base}\\materials\\INT_PLACEHOLDER.material"), "INT_PLACEHOLDER"));
        // on the interior shader: a car with no cockpit at all
        // (traffic_isuzu_npr, lightning_mcqueen) had only this batch, on
        // `simple` (exterior shader) - check-car / game-check: "no batch
        // uses UberVehicleInteriorMaterial" (the game throws "Interiors are
        // missing car renderer cache")
        files.put(&format!("{base}\\materials\\INT_PLACEHOLDER.material"), t.simple_int.encode());
    }
    if ext_secs.is_empty() {
        anyhow::bail!("the kn5 has no exterior geometry");
    }
    // (a car of glass and lamps only)
    if !ext_secs.iter().any(|s| EXTERIORS.contains(&s.name.as_str())) {
        notes.push("geometry: no body part - placeholder EXT_SKIN batch added".to_string());
        let path = format!("{base}\\materials\\EXT_SKIN.material");
        ext_secs.push(geometry::placeholder(&path, "EXT_SKIN"));
        files.put(&path, t.simple.encode());
    }
    let mut ext = Built { bones: p.ext_bones.clone(), lods: vec![ext_secs], lod_in: vec![0.0], skinned: true };
    let mut int = Built { bones: p.int_bones.clone(), lods: vec![int_secs], lod_in: vec![0.0], skinned: true };
    geometry::make_lods(&mut ext, &geometry::EXT_LODS);
    geometry::make_lods(&mut int, &geometry::INT_LODS);
    notes.extend(author_lods(&mut ext, k, p, f, author));
    let (ext_tris, int_tris) = (ext.tris(0), int.tris(0));
    files.put(&ep, ext.encode(et.as_deref()));
    files.put(&ip, int.encode(it.as_deref()));
    notes.push(format!("geometry: exterior {} tris (LODs {}), interior {} tris (LODs {})",
        ext_tris, (1..5).map(|l| ext.tris(l).to_string()).collect::<Vec<_>>().join("/"),
        int_tris, (1..5).map(|l| int.tris(l).to_string()).collect::<Vec<_>>().join("/")));
    Ok(Written { sections: out, notes })
}

/// The donor mesh's bones (as `Bone`s) from its LOD0.
pub fn bones_of(mesh: &[u8]) -> Vec<Bone> {
    let Ok(top) = crate::io::pb::Msg::parse(mesh) else { return vec![] };
    let Some(lod) = top.subs(5).into_iter().next() else { return vec![] };
    lod.subs(12).iter().map(|b| {
        let t = b.sub(3).unwrap_or_default();
        let mut l = [0f64; 16];
        for (i, v) in l.iter_mut().enumerate() {
            *v = t.f32(i as u32 + 1).unwrap_or(0.0) as f64;
        }
        Bone { name: b.str(1).unwrap_or_default(), parent: b.str(2).unwrap_or_default(), local: l }
    }).collect()
}

// ------------------------------------------------------------ author LODs --

/// The AC1 author LODs (`lods.ini` LOD_1.. kn5s) and what routing needs.
pub struct Author<'a> {
    pub files: Vec<std::path::PathBuf>,
    pub hints: &'a Hints,
    pub anim: Option<&'a crate::car::animparts::Plan>,
}

/// Exterior LOD2..4 from the AC1 author LODs B, C, D where they exist (the
/// requirement: author LODs first, simplification otherwise). AC1 switches
/// to LOD_B at 13-16 m and Kunos's LOD_B carries about a quarter of the
/// triangles, which is what stock EVO cars carry at their 20 m level, so
/// B -> level 2, C -> 3, D -> 4; level 1 (10 m) is LOD0 simplified. Their parts go to the LOD0 section of the
/// same AC1 material name and kind (a material LOD0 does not have is
/// dropped from that level); cockpit and wheel parts stay out (the interior
/// mesh and the wheel meshes have their own levels). A level that comes out
/// empty, mostly on other materials, or not lighter than the level before,
/// keeps the simplified one.
fn author_lods(ext: &mut Built, k0: &Kn5, p: &Plan, f: &Frame, a: &Author) -> Vec<String> {
    let mut notes = Vec::new();
    if a.files.is_empty() {
        return notes;
    }
    let idx: HashMap<&str, u16> = ext.bones.iter().enumerate().map(|(i, b)| (b.name.as_str(), i as u16)).collect();
    // LOD0 sections by (material name, kind)
    let mut by_mat: HashMap<(String, Kind), (String, String)> = HashMap::default();
    for s in p.sections.iter().filter(|s| !s.interior) {
        let mname = k0.materials[s.material].name.to_lowercase();
        if let Some(sec) = ext.lods[0].iter().find(|x| x.name == s.name) {
            by_mat.entry((mname, s.kind)).or_insert((sec.name.clone(), sec.material.clone()));
        }
    }
    let mut used = 0;
    for (li, file) in a.files.iter().take(3).enumerate() {
        let level = li + 2;
        let Ok(map) = crate::ac1::kn5_decrypt::open(file) else {
            notes.push(format!("lods: {} is protected - simplified level kept", file.display()));
            continue;
        };
        if crate::ac1::kn5::protected(&map) {
            notes.push(format!("lods: {} is protected - simplified level kept", file.display()));
            continue;
        }
        let Ok(mut k) = crate::ac1::kn5::parse(&map) else {
            notes.push(format!("lods: {} unreadable - simplified level kept", file.display()));
            continue;
        };
        // the CSP config applies to every LOD, as in CSP
        if let Some(dir) = file.parent() {
            let folder = dir.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            crate::car::csp::apply(dir, &folder, &mut k);
        }
        let mut dropped = Vec::new();
        let insts = geometry::flatten(&k, &mut dropped);
        let named = disc_named(&k, &insts);
        let mut secs: Vec<Section> = Vec::new();
        let mut lost = 0usize;
        for i in &insts {
            if i.cockpit {
                continue;
            }
            let Some(m) = k.materials.get(i.material) else { continue };
            let kind = materials::kind_of(m, &i.node, i.under == Under::Wheel, i.blur, false, a.hints);
            let (kind, corner) = disc_route(kind, m, i, f, false, &named);
            if matches!(kind, Kind::Tyre | Kind::Rim | Kind::RimBlur) {
                continue;
            }
            let key = (m.name.to_lowercase(), kind);
            let Some((sname, smat)) = by_mat.get(&key).or_else(|| by_mat.iter().find(|((_, kk), _)| *kk == kind && matches!(kind, Kind::Paint | Kind::Glass)).map(|(_, v)| v)) else {
                lost += i.mesh.index_count() / 3;
                continue;
            };
            let bone = a.anim.and_then(|x| x.bone_for(&i.path, false)).filter(|b| idx.contains_key(b.as_str())).unwrap_or_else(|| ext_bone(i.under, corner, kind));
            let bi = idx.get(bone.as_str()).copied().unwrap_or(0);
            let si = match secs.iter().position(|x| x.name == *sname) {
                Some(si) => si,
                None => {
                    secs.push(Section { name: sname.clone(), material: smat.clone(), geo: Geo::default() });
                    secs.len() - 1
                }
            };
            geometry::append(&mut secs[si].geo, i.mesh, &f.evo_m(&i.world), bi);
        }
        for s in &mut secs {
            geometry::split_double_sided(&mut s.geo, 0.0004);
            geometry::compact(&mut s.geo);
            fix_uvs(&s.name, &mut s.geo);
        }
        secs.retain(|s| s.geo.tris() > 0);
        let tris: usize = secs.iter().map(|s| s.geo.tris()).sum();
        let prev = ext.tris(level - 1);
        if tris == 0 || tris as f64 > prev as f64 * 0.95 {
            notes.push(format!("lods: {} gives {tris} tris for level {level} (level {} has {prev}) - simplified level kept", file.file_name().unwrap_or_default().to_string_lossy(), level - 1));
            continue;
        }
        // (Kunos' LOD_B of 2012 has a third of what the game's cars show there)
        let least = geometry::EXT_LODS.least[level].min(ext.tris(0));
        if tris * 4 < least * 3 {
            notes.push(format!("lods: {} has only {tris} tris for level {level} (the game's cars {least} or more) - simplified level kept", file.file_name().unwrap_or_default().to_string_lossy()));
            continue;
        }
        // (nohesi_bmw_e90's has 35k, 2k of them paint: the reflections stood on
        // flats of a hand's width)
        let paint = |v: &[Section]| v.iter().filter(|s| s.name.starts_with("EXT_SKIN")).map(|s| s.geo.tris()).sum::<usize>();
        let (has, want) = (paint(&secs), geometry::STOCK_PAINT[level].min(paint(&ext.lods[0])));
        if has * 4 < want * 3 {
            notes.push(format!("lods: {} has only {has} tris of paint for level {level} (the game's cars {want} or more) - simplified level kept", file.file_name().unwrap_or_default().to_string_lossy()));
            continue;
        }
        // a far model on an atlas of its own (the nohesi_traffic_* LOD_D: 9 of
        // 4000 triangles matched) is not this car any more
        if lost > tris {
            notes.push(format!("lods: {} is mostly on materials LOD0 does not have ({lost} of {} tris) - simplified level kept", file.file_name().unwrap_or_default().to_string_lossy(), lost + tris));
            continue;
        }
        if lost > 0 {
            notes.push(format!("lods: {}: {lost} tris on materials LOD0 does not have - left out", file.file_name().unwrap_or_default().to_string_lossy()));
        }
        ext.lods[level] = secs;
        used = level;
    }
    if used > 0 {
        // levels after the last author level: that level, simplified
        let last = ext.lods[used].clone();
        for l in used + 1..5 {
            let r = (geometry::EXT_LODS.ratio[l] / geometry::EXT_LODS.ratio[used].max(1e-3)).max(geometry::EXT_LODS.least[l] as f32 / ext.tris(used).max(1) as f32).min(1.0);
            ext.lods[l] = last.iter().map(|s| Section { name: s.name.clone(), material: s.material.clone(), geo: geometry::simplify(&s.geo, r) }).collect();
        }
        notes.push(format!("lods: author levels up to {used} from lods.ini"));
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The game shows no car without an EXT_SKIN / EXT_BANNER / EXT_CARBON.
    #[test]
    fn a_body_without_paint_is_named() {
        let sec = |name: &str, kind: Kind, interior: bool, part: usize| Sec { name: name.into(), kind, material: 0, interior, parts: vec![(part, String::new())], copied: false, unseen: false };
        let area = |i: usize| [9.0, 5.0, 7.0, 1.0][i];
        let mut v = vec![sec("EXT_WINDOWS", Kind::Glass, false, 0), sec("EXT_BLACK", Kind::Generic, false, 3), sec("EXT_08_DEFAULT", Kind::Generic, false, 1), sec("INT_DASH", Kind::Generic, true, 2)];
        assert_eq!(name_the_body(&mut v, area).as_deref(), Some("EXT_08_DEFAULT"));
        assert_eq!(v[2].name, "EXT_SKIN");
        assert_eq!(name_the_body(&mut v, area), None);
        assert_eq!(name_the_body(&mut v[..1], area), None);
    }
    #[test]
    fn a_window_sheet_for_the_cabin() {
        // (inner_area counts twice the area)
        assert!(inner_sheet((5.4, 5.5), false)); // nohesi_bmw_g87_adro's INT_WINDOW
        assert!(!inner_sheet((0.1, 5.5), true)); // its EXT_WINDOW
        assert!(!inner_sheet((2.7, 5.5), true)); // a pane with two sides
        assert!(!inner_sheet((0.02, 0.02), false)); // a small lens
        assert!(inner_sheet((0.076, 0.076), true)); // nohesi_lexus_lc500's pane over the dials
        assert!(amidships([0.37, 0.87, 0.43]) && !amidships([0.7, 0.6, 2.0]) && !amidships([0.95, 0.9, 0.5]));
    }
    #[test]
    fn a_copied_window_is_the_one_seen_from_inside() {
        // nohesi_bmw_g87_adro: the dark window faces outwards, a light sheet in
        assert_eq!(seen_from_inside([(0, (0.0, 3.0)), (1, (0.9, 1.0)), (2, (0.2, 1.0))].into_iter()), Some(1));
        // two-sided panes; al_dodge_stealth_turbo_96's all face outwards
        assert_eq!(seen_from_inside([(0, (1.5, 3.0)), (1, (0.9, 1.0))].into_iter()), Some(0));
        assert_eq!(seen_from_inside([(0, (0.0, 3.0))].into_iter()), None);
    }
    use crate::car::geometry::Vert;

    fn quad(uv: [[f32; 2]; 4]) -> Geo {
        // a side mirror: +X outward, +Y up; AC1 UVs on half of the target
        let pos = [[0.75, 0.80, 0.0], [0.90, 0.80, 0.0], [0.90, 0.92, 0.0], [0.75, 0.92, 0.0]];
        Geo { verts: (0..4).map(|i| Vert { pos: pos[i], uv: uv[i], ..Default::default() }).collect(), idx: vec![0, 1, 2, 0, 2, 3] }
    }

    #[test]
    fn unit_uvs_edge_noise() {
        // ks_toyota_ts040 right mirror (u just under 0) and ks_ferrari_488_gt3
        // centre mirror (v just under -1): both land in 0..1
        for uv in [[[-0.003, -0.92], [0.48, -0.92], [0.48, -0.09], [-0.003, -0.09]],
                   [[0.34, -1.0002], [0.66, -1.0002], [0.66, 0.0], [0.34, 0.0]]] {
            let mut g = quad(uv);
            unit_uvs(&mut g);
            for v in &g.verts {
                assert!(v.uv.iter().all(|x| (0.0..=1.0).contains(x)), "{:?}", v.uv);
            }
        }
        // ks_maserati_quattroporte MIRROR_0: v -0.01..0.94 slides into 0..1
        let mut g = quad([[0.0, -0.01], [1.0, -0.01], [1.0, 0.94], [0.0, 0.94]]);
        unit_uvs(&mut g);
        for v in &g.verts {
            assert!(v.uv.iter().all(|x| (0.0..=1.0).contains(x)), "{:?}", v.uv);
        }
        assert!((g.verts[2].uv[1] - 0.95).abs() < 1e-5);
        // a long strip keeps its low end's tile
        let mut g = quad([[0.2, 0.0], [3.5, 0.0], [3.5, 1.0], [0.2, 1.0]]);
        unit_uvs(&mut g);
        assert!((g.verts[0].uv[0] - 0.2).abs() < 1e-6);
    }

    fn disc_bones() -> Vec<Bone> {
        let mut b = vec![bone(EXT_ROOT, "", frame::I4)];
        for (c, x, z) in [("LF", 0.75, 1.3), ("RF", -0.75, 1.3), ("LR", 0.75, -1.2), ("RR", -0.75, -1.2)] {
            b.push(bone(&format!("HUB_{c}"), EXT_ROOT, frame::translation([x, 0.3, z])));
            b.push(bone(&format!("DISC_{c}"), &format!("HUB_{c}"), frame::I4));
        }
        b
    }

    fn disc_frame() -> Frame {
        let mut f = Frame::default();
        for (c, x, z) in [("LF", 0.70, 1.4), ("RF", -0.70, 1.4), ("LR", 0.72, -1.1), ("RR", -0.72, -1.1)] {
            f.wheel_centres.insert(c.into(), [x, 0.31, z]);
        }
        f.tyres = [frame::Tyre { radius: 0.30, width: 0.2, rim_radius: 0.19 }, frame::Tyre { radius: 0.32, width: 0.22, rim_radius: 0.215 }];
        f
    }

    #[test]
    fn fallback_disc_scales_the_template_disc_onto_disc_bones() {
        // a template mesh: one EXT_DISC ring of radius 0.15 per corner, on DISC_xx
        let tb = disc_bones();
        let w = geometry::worlds_of(&tb);
        let mut g = Geo::default();
        for (bi, b) in tb.iter().enumerate().filter(|(_, b)| b.name.starts_with("DISC_")) {
            let mut r = ring_disc(0.15);
            for v in r.verts.iter_mut() {
                let p = frame::xform(&w[&b.name], [v.pos[0] as f64, v.pos[1] as f64, v.pos[2] as f64]);
                v.pos = [p[0] as f32, p[1] as f32, p[2] as f32];
                v.bone = bi as u16;
                v.uv = [0.25, 0.75];
            }
            geometry::merge(&mut g, &r);
        }
        let other = placeholder_like("EXT_SKIN");
        let mesh = Built { bones: tb, lods: vec![vec![other, Section { name: "EXT_DISC".into(), material: "m".into(), geo: g }]], lod_in: vec![0.0], skinned: true }.encode(None);
        let stock = stock_discs(&mesh);
        assert_eq!(stock.len(), 4);
        let f = disc_frame();
        let ours = disc_bones_at(&f);
        let (d, note) = fallback_disc(Some(&mesh), &f, &ours);
        assert!(note.contains("LF x"), "{note}");
        let wo = geometry::worlds_of(&ours);
        for c in CORNERS {
            let bi = ours.iter().position(|b| b.name == format!("DISC_{c}")).unwrap() as u16;
            let o = wo[&format!("DISC_{c}")];
            let vs: Vec<_> = d.verts.iter().filter(|v| v.bone == bi).collect();
            assert!(!vs.is_empty(), "{c}");
            let r = vs.iter().map(|v| ((v.pos[1] as f64 - o[13]).powi(2) + (v.pos[2] as f64 - o[14]).powi(2)).sqrt()).fold(0.0, f64::max);
            let want = DISC_RIM_RATIO * f.tyre(c).rim_radius;
            assert!((r - want).abs() < 1e-3, "{c}: {r} vs {want}");
            // the stock UVs ride along
            assert!(vs.iter().all(|v| v.uv == [0.25, 0.75]));
        }
        // every vertex rides a DISC_xx bone
        assert!(d.verts.iter().all(|v| ours[v.bone as usize].name.starts_with("DISC_")));
    }

    #[test]
    fn fallback_disc_without_template_is_a_ring_inside_the_rim() {
        let f = disc_frame();
        let ours = disc_bones_at(&f);
        let (d, note) = fallback_disc(None, &f, &ours);
        assert!(note.contains("ring"), "{note}");
        assert!(d.tris() > 0);
        assert!(d.verts.iter().all(|v| ours[v.bone as usize].name.starts_with("DISC_") && (0.0..=1.0).contains(&v.uv[0]) && (0.0..=1.0).contains(&v.uv[1])));
    }

    fn placeholder_like(name: &str) -> Section {
        geometry::placeholder("m", name)
    }

    /// Our skeleton's corner bones at the frame's wheel centres (as `plan`).
    fn disc_bones_at(f: &Frame) -> Vec<Bone> {
        let mut b = vec![bone(EXT_ROOT, "", frame::I4)];
        for c in CORNERS {
            b.push(bone(&format!("HUB_{c}"), EXT_ROOT, frame::translation(f.wheel_centres[c])));
            b.push(bone(&format!("DISC_{c}"), &format!("HUB_{c}"), frame::I4));
        }
        b
    }

    #[test]
    fn copied_glass_sits_inside_the_exterior_glass() {
        // a side window at x 0.7 as an outward face and as its inner twin,
        // and a windscreen vertex facing forward and up
        let v = |pos: [f32; 3], nrm: [f32; 3]| Vert { pos, nrm, ..Default::default() };
        let mut g = Geo { verts: vec![v([0.7, 1.0, 0.0], [1.0, 0.0, 0.0]), v([0.7, 1.0, 0.0], [-1.0, 0.0, 0.0]), v([0.0, 1.1, 0.8], [0.0, 0.6, 0.8])], idx: vec![] };
        inset(&mut g);
        assert!((g.verts[0].pos[0] - 0.698).abs() < 1e-6);
        assert!((g.verts[1].pos[0] - 0.698).abs() < 1e-6);
        assert!((g.verts[2].pos[1] - (1.1 - 0.0012)).abs() < 1e-6 && (g.verts[2].pos[2] - (0.8 - 0.0016)).abs() < 1e-6);
    }

    #[test]
    fn mirror_uv1_stock_box_and_orientation() {
        // kn5 v runs 0..-1; u on the right half of a shared target
        let mut g = quad([[0.52, -0.01], [0.88, -0.01], [0.88, -0.99], [0.52, -0.99]]);
        fix_uvs("MIRROR_1", &mut g);
        let u: Vec<f32> = g.verts.iter().map(|v| v.uv1[0]).collect();
        let v: Vec<f32> = g.verts.iter().map(|v| v.uv1[1]).collect();
        assert!((u[0] - 0.11).abs() < 1e-4 && (u[1] - 0.89).abs() < 1e-4, "{u:?}");
        // v (0.01..0.99 after the tile shift) already spans the target: kept, rising downwards
        assert!(v[2] < v[0], "{v:?}");
        assert!(g.verts.iter().all(|x| (0.0..=1.0).contains(&x.uv[1])));
        // a mirror authored the other way round is turned to the stock orientation
        let mut f = quad([[0.88, 0.99], [0.52, 0.99], [0.52, 0.01], [0.88, 0.01]]);
        mirror_uv1(&mut f, false);
        assert!(f.verts[1].uv1[0] > f.verts[0].uv1[0] && f.verts[2].uv1[1] < f.verts[1].uv1[1]);
    }

    #[test]
    fn mirror_whose_uvs_ignore_the_glass_axes_gets_planar_ones() {
        // u round a cylinder: no relation to X - the render target cannot be
        // oriented from it
        let mut g = Geo::default();
        for i in 0..8 {
            let a = i as f32 / 8.0 * std::f32::consts::TAU;
            for (x, u) in [(-0.17f32, 0.0f32), (0.17, 1.0)] {
                g.verts.push(Vert { pos: [x, 1.0 + 0.02 * a.sin(), 0.3 + 0.02 * a.cos()], nrm: [0.0, 0.0, -1.0], uv: [i as f32 / 8.0, u], uv1: [0.0; 2], tan: [1.0, 0.0, 0.0, 1.0], bone: 0, pad: 0 });
            }
        }
        assert!(!mirror_uvs_usable(&g));
        fix_uvs("MIRROR_0", &mut g);
        assert!(corr(&g, 0, 0) > 0.9, "{}", corr(&g, 0, 0));
    }

    #[test]
    fn mirror_with_unusable_uvs_gets_planar_ones() {
        // every vertex on one UV (w_datsun_240z MIRROR_1), and v over 12 tiles (MIRROR_2)
        for uv in [[[0.3, 0.4]; 4], [[0.0, 0.21], [0.85, 0.21], [0.85, 12.0], [0.0, 12.0]]] {
            let mut g = quad(uv);
            fix_uvs("MIRROR_1", &mut g);
            for k in 0..2 {
                let lo = g.verts.iter().map(|v| v.uv1[k]).fold(f32::INFINITY, f32::min);
                let hi = g.verts.iter().map(|v| v.uv1[k]).fold(f32::NEG_INFINITY, f32::max);
                assert!(hi - lo > 0.4 && lo >= 0.0 && hi <= 1.0, "{k} {lo} {hi}");
                assert!(g.verts.iter().all(|v| (0.0..=1.0).contains(&v.uv[k])));
            }
        }
    }
}
