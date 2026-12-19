//! Car class: where car select lists the car (type, generation, power) and
//! the tags its filters and info panel show.
//!
//! # What the game does (facts: content.kspkg)
//!
//! - Stock cars: `system\cars.table` (TableData f2 -> lines f3 -> f1
//!   CarContentData). A mod: its `.moddedcarcontent` (ModdedCarContentData),
//!   the same fields at the same numbers:
//!   - f41 property_1: Road 0 / Race 1 / Track 2;
//!   - f42 property_2: Modern 0 / Vintage 1 / YoungTimer 2;
//!   - f43 property_3: ICE 0 / EV 1 / Hybrid 2;
//!   - f30 sub_categories: repeated CarSubCategorizations {f1 packed
//!     CarSubCategoryEnum}, one value per message (`CAT_*` below);
//!   - f17 sub_tags (strings): empty on every stock car.
//!   Zero enums are left out (proto3), as in the stock rows.
//! - Car select (`uiresources\js\components.js`): the type / generation /
//!   engine filter buttons are `Property1_Road|Race|Track`,
//!   `Property2_*`, `Property3_*`; the info panel binds `property_1..3`;
//!   `assignTags` sorts `sub_categories` into the groups `layout` (fwd / rwd
//!   / awd, front / mid / rear engine), `engine` (na / turbo / supercharger /
//!   battery / hydrogen), `body` (coupe, sedan, suv, estate, convertible,
//!   cabriolet, open wheel; hatchback is not listed there, it lands in
//!   "misc") and `racing_class` (drift, cup, gt2, gt3, gt4, tcx, rally,
//!   prototype, formula, drag, touring, hillclimb, stock, dirt, legends).
//!   The multiplayer server list filters on `property_1..3` too.
//! - The mod `<id>.json` sidecar repeats `property_1..3` (`files::write_mod`).
//! - Every stock row, in this order: one drivetrain (fwd / rwd / awd), one
//!   engine position, one body, optionally concept / no_assists, the racing
//!   classes, then one of na / turbo / supercharger (EVs: battery only).
//!   All 22 race cars are property_1 Race (GT2 / GT3 / GT4 / cup / formula /
//!   prototype), Dallara EXP alone is Track, every road car Road. Generation
//!   by year: 1965..1988 Vintage, 1990..2003 YoungTimer (one exception, the
//!   2003 BMW M3 E46 CSL: Modern), 2004 on Modern. Hybrid: Ferrari 296 GTB,
//!   SF-25, Temerario.
//! - There is no country anywhere in CarContentData / ModdedCarContentData:
//!   AC1's `country` has no place to go (the brand tile carries none either).
//!
//! # Ours (AC1 `ui_car.json` "class" / "tags" / name + the car data)
//!
//! - property_1: class race / racing / pro / drift / nascar / stock -> Race;
//!   track / trackday -> Track; else Road (also with no class, unless the
//!   tags say "race").
//! - property_2: the car's year by the stock boundaries. A car that states
//!   no year (half the AC1 cars: ks_ferrari_488_gt3, ks_mazda_miata; the
//!   identity writes YEAR_UNKNOWN) is Modern: its YEAR_UNKNOWN would make
//!   every one of them YoungTimer.
//! - property_3: an `ers.ini` [KINETIC] system (AC1 hybrids: P1, 918, the F1
//!   cars) or a "hybrid" tag -> Hybrid; an "electric" / "ev" tag -> EV.
//! - drivetrain: the AC1 traction (as the converted CarData).
//! - engine position: a tag (mr / rr / fr, mid / rear / front engine) wins;
//!   else from where the driver sits along the wheelbase (`car.ini`
//!   DRIVEREYES + GRAPHICS_OFFSET, from the rear axle as a fraction of
//!   WHEELBASE) and the front weight share CG_LOCATION, measured on Kunos
//!   cars: front-engined 0.27..0.46 (C7, 599XX, MX-5, GT-R, Cayenne),
//!   mid-engined 0.43..0.63 (488 GT3, 288 GTO, Elise, Cayman, F1 cars),
//!   911s 0.37..0.40 with CG_LOCATION 0.38..0.41: mid when the seat is at
//!   0.465 or more, or at 0.42 with CG_LOCATION under 0.48; rear when the
//!   seat is behind 0.42 and CG_LOCATION under 0.43; else front.
//! - body: tags and name words (open wheel: singleseater / formula / f1 /
//!   indycar; cabriolet: spider / roadster / cabrio...; suv; estate; sedan;
//!   hatchback); else coupe.
//! - racing classes: from the tags (and the name, for race cars only, so a
//!   road "GT3 RS" stays a road car).
//! - aspiration: an engine.ini [TURBO_n] -> turbo, a compressor /
//!   supercharger tag -> supercharger (AC1 models both as TURBO_n), else na.

use crate::ac1::car::Car;
use crate::io::pb::{Msg, Val};

pub const ROAD: u8 = 0;
pub const RACE: u8 = 1;
pub const TRACK: u8 = 2;
pub const MODERN: u8 = 0;
pub const VINTAGE: u8 = 1;
pub const YOUNGTIMER: u8 = 2;
pub const ICE: u8 = 0;
pub const EV: u8 = 1;
pub const HYBRID: u8 = 2;

pub const CAT_FWD: u8 = 0;
pub const CAT_RWD: u8 = 1;
pub const CAT_AWD: u8 = 2;
pub const CAT_MID: u8 = 10;
pub const CAT_FRONT: u8 = 11;
pub const CAT_REAR: u8 = 12;
pub const CAT_BATTERY: u8 = 13;
pub const CAT_CONCEPT: u8 = 19;
pub const CAT_COUPE: u8 = 20;
pub const CAT_HATCHBACK: u8 = 21;
pub const CAT_SEDAN: u8 = 22;
pub const CAT_SUV: u8 = 23;
pub const CAT_ESTATE: u8 = 24;
pub const CAT_CABRIOLET: u8 = 26;
pub const CAT_OPEN_WHEEL: u8 = 27;
pub const CAT_DRIFT: u8 = 29;
pub const CAT_TIME_ATTACK: u8 = 30;
pub const CAT_CUP: u8 = 40;
pub const CAT_GT2: u8 = 41;
pub const CAT_GT3: u8 = 42;
pub const CAT_GT4: u8 = 43;
pub const CAT_RALLY: u8 = 50;
pub const CAT_PROTOTYPE: u8 = 51;
pub const CAT_FORMULA: u8 = 52;
pub const CAT_DRAG: u8 = 53;
pub const CAT_TOURING: u8 = 54;
pub const CAT_HILLCLIMB: u8 = 55;
pub const CAT_STOCK: u8 = 56;
pub const CAT_NA: u8 = 70;
pub const CAT_TURBO: u8 = 71;
pub const CAT_SUPERCHARGER: u8 = 72;

/// The drivetrain categories: exactly one per car.
pub const DRIVETRAIN: [u8; 3] = [CAT_FWD, CAT_RWD, CAT_AWD];
/// The engine positions: exactly one per car.
pub const POSITION: [u8; 3] = [CAT_MID, CAT_FRONT, CAT_REAR];
/// The bodies: exactly one per car.
pub const BODY: [u8; 7] = [CAT_COUPE, CAT_HATCHBACK, CAT_SEDAN, CAT_SUV, CAT_ESTATE, 25, CAT_CABRIOLET];

/// The car data the class is read from (plain values: tests give real AC1 ones).
#[derive(Clone, Debug, Default)]
pub struct Input {
    pub name: String,
    /// ui_car.json "class"
    pub class: Option<String>,
    /// ui_car.json "tags"
    pub tags: Vec<String>,
    /// None: unknown
    pub year: Option<u32>,
    /// AC1 drivetrain.ini [TRACTION] TYPE
    pub traction: String,
    /// an engine.ini [TURBO_n] section
    pub turbo: bool,
    /// an ers.ini [KINETIC] system
    pub ers: bool,
    /// suspensions.ini CG_LOCATION
    pub cg_front: Option<f64>,
    /// the driver's eyes along the wheelbase, from the rear axle (0..1)
    pub seat: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Class {
    pub property: [u8; 3],
    pub categories: Vec<u8>,
}

impl Input {
    pub fn of(car: &Car, year: Option<u32>) -> Input {
        let ui = crate::ac1::ui::lenient(&car.ui_text);
        let tags = ui.as_ref().and_then(|v| v["tags"].as_array().cloned()).unwrap_or_default()
            .iter().filter_map(|t| t.as_str().map(|s| s.to_string())).collect();
        let s = car.ini("suspensions.ini");
        let cg = s.num("BASIC", "CG_LOCATION").filter(|v| *v > 0.05 && *v < 0.95);
        let wb = s.num("BASIC", "WHEELBASE").filter(|v| *v > 0.5);
        let g = car.ini("car.ini");
        let eye = g.nums("GRAPHICS", "DRIVEREYES");
        let off = g.nums("GRAPHICS", "GRAPHICS_OFFSET");
        let seat = match (cg, wb, eye.get(2)) {
            (Some(cg), Some(wb), Some(z)) => Some((z + off.get(2).copied().unwrap_or(0.0) + wb * cg) / wb),
            _ => None,
        };
        let e = car.ini("ers.ini");
        Input {
            name: car.ui("name").unwrap_or_else(|| car.folder.clone()),
            class: car.ui("class"),
            tags,
            year,
            traction: crate::car::physics::drivetrain::ac1_traction(car.ini("drivetrain.ini")),
            turbo: car.ini("engine.ini").names().any(|n| n.to_uppercase().starts_with("TURBO_")),
            ers: e.has("KINETIC") || e.has("KERS"),
            cg_front: cg,
            seat,
        }
    }
}

fn norm(s: &str) -> String {
    s.trim().trim_start_matches('#').trim().to_lowercase()
}

/// The year's generation by the stock cars' boundaries.
pub fn generation(year: Option<u32>) -> u8 {
    match year {
        Some(y) if y < 1990 => VINTAGE,
        Some(y) if y <= 2003 => YOUNGTIMER,
        _ => MODERN,
    }
}

pub fn classify(i: &Input) -> Class {
    let tags: Vec<String> = i.tags.iter().map(|t| norm(t)).collect();
    let tag = |t: &[&str]| tags.iter().any(|x| t.contains(&x.as_str()));
    let tag_pre = |t: &[&str]| tags.iter().any(|x| t.iter().any(|p| x.starts_with(p)));
    let name = format!(" {} ", i.name.to_lowercase().replace(['-', '_', '/', '(', ')', ','], " "));
    let word = |w: &[&str]| w.iter().any(|x| name.contains(&format!(" {x} ")));
    let part = |w: &[&str]| w.iter().any(|x| name.contains(x));
    let class = i.class.as_deref().map(norm).unwrap_or_default();
    let p1 = match class.as_str() {
        "race" | "racing" | "pro" | "drift" | "nascar" | "stock" => RACE,
        "track" | "trackday" => TRACK,
        "" if tag(&["race"]) && !tag(&["street"]) => RACE,
        _ => ROAD,
    };
    let race = p1 == RACE;
    let ev = tag(&["electric", "ev", "bev"]) || word(&["electric", "ev"]);
    let p3 = if ev { EV } else if i.ers || tag(&["hybrid"]) || word(&["hybrid"]) { HYBRID } else { ICE };
    let mut cats = Vec::new();
    // drivetrain
    cats.push(match crate::car::physics::drivetrain::evo_traction(&i.traction) {
        0 => CAT_RWD,
        1 => CAT_FWD,
        _ => CAT_AWD,
    });
    // body (open wheel first: it decides the engine position of a formula car)
    let formula_drift = tag(&["formula drift", "fd"]);
    let open = tag(&["singleseater", "single seater", "open wheel", "openwheel", "formula", "f1", "f2", "f3", "f4", "indycar", "formula 1", "formula one"])
        || (word(&["formula", "indycar"]) && !formula_drift && !word(&["drift"]));
    let prototype = tag_pre(&["lmp", "prototype", "proto c", "group c", "gr.c", "lmh", "lmdh"]) || word(&["lmp1", "lmp2", "lmp3", "lmp", "lmh", "lmdh"]);
    let open = open && !prototype;
    let body = if open {
        27
    } else if tag(&["suv", "crossover", "pickup", "truck"]) || word(&["suv", "cayenne", "urus", "bronco", "g63", "purosangue", "hauler"]) {
        CAT_SUV
    } else if tag(&["cabrio", "cabriolet", "convertible", "roadster", "spider", "spyder", "barchetta", "speedster"])
        || word(&["spider", "spyder", "roadster", "cabrio", "cabriolet", "convertible", "barchetta", "speedster", "miata", "mx5", "elise", "caterham", "seven", "s2000"]) || part(&["mx 5"]) {
        CAT_CABRIOLET
    } else if tag(&["estate", "wagon", "avant", "shooting brake"]) || word(&["wagon", "estate", "avant", "sportwagon", "variant"]) {
        CAT_ESTATE
    } else if tag(&["hatchback", "hot hatchback", "hot hatch", "hatch"]) || word(&["hatch", "hatchback", "golf", "mini", "clio", "fiesta", "polo", "yaris", "500", "205", "i30"]) {
        CAT_HATCHBACK
    } else if tag(&["sedan", "saloon"]) || word(&["sedan", "saloon"]) {
        CAT_SEDAN
    } else {
        CAT_COUPE
    };
    // engine position
    let pos = if tag(&["mr", "mid engine", "mid-engine", "midship", "rmr"]) {
        CAT_MID
    } else if tag(&["rr", "rear engine", "rear-engine"]) {
        CAT_REAR
    } else if tag(&["fr", "ff", "front engine", "front-engine", "fmr"]) {
        CAT_FRONT
    } else if open {
        CAT_MID
    } else {
        match (i.seat, i.cg_front) {
            (Some(s), Some(cg)) if s >= 0.465 || (s >= 0.42 && cg < 0.48) => CAT_MID,
            (Some(s), Some(cg)) if s < 0.42 && cg < 0.43 => CAT_REAR,
            (None, Some(cg)) if cg < 0.465 => CAT_MID,
            _ => CAT_FRONT,
        }
    };
    cats.push(pos);
    cats.push(body);
    if tag(&["concept", "vision gt", "vgt"]) || word(&["concept"]) {
        cats.push(CAT_CONCEPT);
    }
    // racing classes
    let mut class_cats = Vec::new();
    let mut add = |c: u8, on: bool| {
        if on && !class_cats.contains(&c) {
            class_cats.push(c);
        }
    };
    let gte = tag(&["gte", "gtlm", "gt2"]) || (race && word(&["gte", "gtlm", "gt2"]));
    add(CAT_DRIFT, class == "drift" || tag(&["drift", "formula drift", "d1gp", "drifting"]) || word(&["drift"]));
    add(CAT_CUP, (tag(&["cup", "global cup", "one make", "challenge", "trofeo", "supercup", "carrera cup"]) || (race && word(&["cup", "challenge", "trofeo"]))) && !tag(&["cup series"]));
    add(CAT_GT2, gte);
    add(CAT_GT3, tag(&["gt3"]) || (tag(&["gte-gt3"]) && !gte) || (race && word(&["gt3"]) && !word(&["rs", "cup"])));
    add(CAT_GT4, tag(&["gt4"]) || (race && word(&["gt4"])));
    add(CAT_TOURING, tag(&["touring", "90s touring", "vintage touring", "dtm", "btcc", "wtcc", "tcr", "supertouring", "group a", "gr.a"]) || (race && word(&["dtm", "btcc", "wtcc", "tcr"])));
    add(CAT_RALLY, tag(&["rally", "wrc", "group b", "gr.b", "rallycross"]) || word(&["rally", "wrc", "rallycross"]));
    add(CAT_PROTOTYPE, prototype);
    add(CAT_FORMULA, open && (race || p1 == TRACK || tag(&["formula", "f1", "indycar", "gp", "singleseater"])));
    add(CAT_DRAG, tag(&["drag"]) || word(&["drag"]));
    add(CAT_HILLCLIMB, tag(&["hillclimb", "hill climb"]));
    add(CAT_STOCK, tag(&["nascar", "stock car", "cup series", "assettonascar", "nextgen"]) || word(&["nascar"]));
    add(CAT_TIME_ATTACK, tag(&["time attack", "timeattack"]) || word(&["time attack"]));
    cats.extend(class_cats);
    // aspiration (an EV: battery alone)
    if p3 == EV {
        cats.push(CAT_BATTERY);
    } else if tag(&["compressor", "supercharged", "supercharger", "kompressor"]) || word(&["supercharged", "kompressor", "sc"]) {
        cats.push(CAT_SUPERCHARGER);
    } else if i.turbo {
        cats.push(CAT_TURBO);
    } else {
        cats.push(CAT_NA);
    }
    Class { property: [p1, generation(i.year), p3], categories: cats }
}

/// Write the class into the `.moddedcarcontent` (the donor's tags replaced).
pub fn apply(mc: &mut Msg, c: &Class) {
    for n in [30, 41, 42, 43] {
        mc.remove(n);
    }
    for &cat in &c.categories {
        let mut s = Msg::default();
        s.set(1, Val::Bytes(vec![cat]));
        mc.push(30, Val::Msg(s));
    }
    for (n, v) in [41u32, 42, 43].into_iter().zip(c.property) {
        if v != 0 {
            mc.set_varint(n, v as u64);
        }
    }
    mc.fields.sort_by_key(|f| f.num);
}

/// The class a `.moddedcarcontent` carries.
pub fn read(mc: &Msg) -> Class {
    let p = |n: u32| mc.varint(n).unwrap_or(0) as u8;
    let mut cats = Vec::new();
    for s in mc.subs(30) {
        if let Some(b) = s.bytes(1) {
            cats.extend(crate::io::pb::varints(b).into_iter().map(|v| v as u8));
        } else if let Some(v) = s.varint(1) {
            cats.push(v as u8);
        }
    }
    Class { property: [p(41), p(42), p(43)], categories: cats }
}

pub fn label(c: &Class) -> String {
    let p1 = ["Road", "Race", "Track"].get(c.property[0] as usize).unwrap_or(&"?");
    let p2 = ["Modern", "Vintage", "YoungTimer"].get(c.property[1] as usize).unwrap_or(&"?");
    let p3 = ["ICE", "EV", "Hybrid"].get(c.property[2] as usize).unwrap_or(&"?");
    let names: Vec<&str> = c.categories.iter().map(|&x| cat_name(x)).collect();
    format!("{p1} / {p2} / {p3}; {}", names.join(" "))
}

pub fn cat_name(c: u8) -> &'static str {
    match c {
        0 => "fwd", 1 => "rwd", 2 => "awd", 10 => "mid_engine", 11 => "front_engine", 12 => "rear_engine", 13 => "battery", 14 => "hydrogen",
        19 => "concept", 20 => "coupe", 21 => "hatchback", 22 => "sedan", 23 => "suv", 24 => "estate", 25 => "convertible", 26 => "cabriolet",
        27 => "open_wheel", 28 => "no_assists", 29 => "drift", 30 => "time_attack", 40 => "cup", 41 => "gt2", 42 => "gt3", 43 => "gt4", 44 => "tcx",
        50 => "rally", 51 => "prototype", 52 => "formula", 53 => "drag", 54 => "touring", 55 => "hillclimb", 56 => "stock", 57 => "dirt", 58 => "legends",
        70 => "na", 71 => "turbo", 72 => "supercharger", 73 => "three_wheeler", 74 => "lm_prototype",
        _ => "?",
    }
}

/// The package's class problems: errors and warnings.
pub fn check(c: &Class, cardata_traction: Option<u64>, sidecar: Option<[u8; 3]>) -> (Vec<String>, Vec<String>) {
    let (mut err, warn) = (Vec::new(), Vec::new());
    for (i, (&v, max)) in c.property.iter().zip([2u8, 2, 2]).enumerate() {
        if v > max {
            err.push(format!("class: property_{} = {v} is not an enum value (0..{max})", i + 1));
        }
    }
    let count = |set: &[u8]| c.categories.iter().filter(|x| set.contains(x)).count();
    for (what, set) in [("drivetrain", &DRIVETRAIN[..]), ("engine position", &POSITION[..]), ("body", &[&BODY[..], &[CAT_OPEN_WHEEL]].concat()[..])] {
        let n = count(set);
        if n != 1 {
            err.push(format!("class: {n} {what} tags (every stock car has exactly one)"));
        }
    }
    let asp = count(&[CAT_NA, CAT_TURBO, CAT_SUPERCHARGER, CAT_BATTERY]);
    if asp != 1 {
        err.push(format!("class: {asp} engine (na / turbo / supercharger / battery) tags (every stock car has exactly one)"));
    }
    if let Some(tt) = cardata_traction {
        let want = match tt {
            0 => CAT_RWD,
            1 => CAT_FWD,
            _ => CAT_AWD,
        };
        if let Some(have) = c.categories.iter().find(|x| DRIVETRAIN.contains(x)) {
            if *have != want {
                err.push(format!("class: tagged {} but CarData drives {}", cat_name(*have), cat_name(want)));
            }
        }
    }
    if let Some(s) = sidecar {
        if s != c.property {
            err.push(format!("class: <id>.json property_1..3 {s:?} differ from the .moddedcarcontent {:?}", c.property));
        }
    }
    (err, warn)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inp(name: &str, class: &str, tags: &[&str], year: u32, traction: &str, turbo: bool, ers: bool, cg: f64, seat: f64) -> Input {
        Input {
            name: name.into(), class: Some(class.into()), tags: tags.iter().map(|s| s.to_string()).collect(), year: Some(year),
            traction: traction.into(), turbo, ers, cg_front: Some(cg), seat: Some(seat),
        }
    }

    fn names(c: &Class) -> Vec<&'static str> {
        c.categories.iter().map(|&x| cat_name(x)).collect()
    }

    // ui_car.json and data values of the Kunos AC1 cars
    #[test]
    fn kunos_race_cars() {
        // ks_ferrari_488_gt3: CG 0.46, eyes z 0.34 + offset -0.195, wheelbase 2.70
        let c = classify(&inp("Ferrari 488 GT3", "race", &["#GTE-GT3", "rwd", "race", "sequential", "gt", "gt3", "italy"], 2016, "RWD", true, false, 0.46, 0.51));
        assert_eq!(c.property, [RACE, MODERN, ICE]);
        assert_eq!(names(&c), ["rwd", "mid_engine", "coupe", "gt3", "turbo"]);
        // ks_corvette_c7r: Kunos tag it gt2 (GTE)
        let c = classify(&inp("Chevrolet Corvette C7.R", "race", &["#GTE-GT3", "rwd", "sequential", "race", "gt", "gt2", "usa"], 2016, "RWD", false, false, 0.49, 0.31));
        assert_eq!(names(&c), ["rwd", "front_engine", "coupe", "gt2", "na"]);
        // ks_ferrari_sf15t: ERS -> hybrid, open wheel formula
        let c = classify(&inp("Ferrari SF15-T", "race", &["#SF15T", "rwd", "race", "sequential", "gp", "singleseater", "italy"], 2015, "RWD", true, true, 0.454, 0.60));
        assert_eq!(c.property, [RACE, MODERN, HYBRID]);
        assert_eq!(names(&c), ["rwd", "mid_engine", "open_wheel", "formula", "turbo"]);
        // lotus_49: vintage F1
        let c = classify(&inp("Lotus 49", "race", &["#Vintage Racecar", "rwd", "race", "manual", "gp", "singleseater", "vintage", "great britain"], 1967, "RWD", false, false, 0.38, 0.48));
        assert_eq!(c.property, [RACE, VINTAGE, ICE]);
        assert_eq!(names(&c), ["rwd", "mid_engine", "open_wheel", "formula", "na"]);
        // ks_praga_r1: a closed single-seat prototype, not open wheel
        let c = classify(&inp("Praga R1", "race", &["#lmp3", "rwd", "sequential", "race", "singleseater"], 2016, "RWD", false, false, 0.40, 0.49));
        assert_eq!(names(&c), ["rwd", "mid_engine", "coupe", "prototype", "na"]);
        // ks_mercedes_c9
        let c = classify(&inp("Mercedes-Benz C9", "race", &["#Proto C", "rwd", "race", "manual", "gt", "prototype C", "vintage", "germany"], 1989, "RWD", true, false, 0.4367, 0.58));
        assert_eq!(c.property, [RACE, VINTAGE, ICE]);
        assert_eq!(names(&c), ["rwd", "mid_engine", "coupe", "prototype", "turbo"]);
        // bmw_m3_e30_dtm
        let c = classify(&inp("BMW M3 E30 Group A", "race", &["#90s touring", "rwd", "manual", "race", "touring", "germany", "vintage"], 1992, "RWD", false, false, 0.52, 0.41));
        assert_eq!(c.property, [RACE, YOUNGTIMER, ICE]);
        assert_eq!(names(&c), ["rwd", "front_engine", "coupe", "touring", "na"]);
        // ks_porsche_911_gt3_r_2016: rear engine from the seat and CG
        let c = classify(&inp("Porsche 911 GT3 R 2016", "race", &["#GTE-GT3", "rwd", "race", "sequential", "gt", "gt3", "germany"], 2016, "RWD", false, false, 0.405, 0.37));
        assert_eq!(names(&c), ["rwd", "rear_engine", "coupe", "gt3", "na"]);
        // ks_mazda_mx5_cup
        let c = classify(&inp("Mazda MX5 Cup", "race", &["#global cup", "rwd", "manual", "race", "japan"], 2016, "RWD", false, false, 0.54, 0.27));
        assert_eq!(names(&c), ["rwd", "front_engine", "cabriolet", "cup", "na"]);
    }

    #[test]
    fn kunos_road_cars() {
        // ks_mazda_miata
        let c = classify(&inp("Mazda MX-5 NA", "street", &["#small sports", "rwd", "manual", "street", "japan"], 1989, "RWD", false, false, 0.515, 0.28));
        assert_eq!(c.property, [ROAD, VINTAGE, ICE]);
        assert_eq!(names(&c), ["rwd", "front_engine", "cabriolet", "na"]);
        // ks_mclaren_p1: a hybrid
        let c = classify(&inp("McLaren P1", "street", &["#Hypercars", "rwd", "street", "semiautomatic", "great britain"], 2013, "RWD", true, true, 0.40, 0.52));
        assert_eq!(c.property, [ROAD, MODERN, HYBRID]);
        assert_eq!(names(&c), ["rwd", "mid_engine", "coupe", "turbo"]);
        // ks_ferrari_288_gto (CG 0.47 alone would say front)
        let c = classify(&inp("Ferrari 288 GTO", "street", &["#Vintage Supercars", "rwd", "manual", "street", "turbo", "supercar", "vintage", "italy"], 1984, "RWD", true, false, 0.47, 0.53));
        assert_eq!(names(&c), ["rwd", "mid_engine", "coupe", "turbo"]);
        // ks_porsche_cayenne: SUV, front engine although the seat is at 0.44
        let c = classify(&inp("Porsche Cayenne Turbo S", "street", &["#SUV", "awd", "street", "germany"], 2016, "AWD", true, false, 0.525, 0.44));
        assert_eq!(names(&c), ["awd", "front_engine", "suv", "turbo"]);
        // lotus_elise_sc: supercharged roadster
        let c = classify(&inp("Lotus Elise SC", "street", &["#Sportscars", "rwd", "manual", "compressor", "lightweight", "street", "great britain"], 2008, "RWD", true, false, 0.41, 0.43));
        assert_eq!(names(&c), ["rwd", "mid_engine", "cabriolet", "supercharger"]);
        // ks_porsche_911_r: a road 911 stays a road car
        let c = classify(&inp("Porsche 911 R", "street", &["#Sportscars", "rwd", "manual", "street", "germany"], 2016, "RWD", false, false, 0.38, 0.40));
        assert_eq!(c.property, [ROAD, MODERN, ICE]);
        assert_eq!(names(&c), ["rwd", "rear_engine", "coupe", "na"]);
        // ks_toyota_supra_mkiv_drift: a road car with the drift tag
        let c = classify(&inp("Toyota Supra MKIV Drift", "street", &["#drift", "rwd", "manual", "street", "turbo", "japan"], 1998, "RWD", true, false, 0.54, 0.36));
        assert_eq!(c.property, [ROAD, YOUNGTIMER, ICE]);
        assert_eq!(names(&c), ["rwd", "front_engine", "coupe", "drift", "turbo"]);
        // a road "GT3 RS" is no GT3 race car
        let c = classify(&inp("Porsche 911 GT3 RS", "street", &["rwd", "street"], 2016, "RWD", false, false, 0.39, 0.40));
        assert!(!c.categories.contains(&CAT_GT3));
    }

    #[test]
    fn generations_match_stock() {
        // cars.table: 75 Turbo Evo 1987 Vintage, E30 Evo III 1990 YoungTimer,
        // S2000 2003 YoungTimer, F2004 2004 Modern, GTA 1965 Vintage
        assert_eq!(generation(Some(1987)), VINTAGE);
        assert_eq!(generation(Some(1965)), VINTAGE);
        assert_eq!(generation(Some(1990)), YOUNGTIMER);
        assert_eq!(generation(Some(2003)), YOUNGTIMER);
        assert_eq!(generation(Some(2004)), MODERN);
        assert_eq!(generation(None), MODERN);
    }

    #[test]
    fn written_like_stock() {
        let c = classify(&inp("Ferrari 488 GT3", "race", &["gt3"], 2016, "RWD", true, false, 0.46, 0.51));
        let mut m = Msg::default();
        m.set_str(4, "x");
        m.push(30, Val::Msg(Msg::default()));
        apply(&mut m, &c);
        // the stock row of ks_bmw_m4_gt3 holds f30 {f1 packed [42]} etc., f41 = 1
        let b = m.encode();
        assert!(b.windows(5).any(|w| w == [0xf2, 0x01, 0x03, 0x0a, 0x01]));
        assert_eq!(read(&Msg::parse(&b).unwrap()), c);
        let (e, _) = check(&c, Some(0), Some(c.property));
        assert!(e.is_empty(), "{e:?}");
        let (e, _) = check(&c, Some(1), Some([0, 2, 0]));
        assert_eq!(e.len(), 2, "{e:?}");
    }
}
