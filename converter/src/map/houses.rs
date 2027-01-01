//! More buildings and the small things of a village and a country road.

use super::library::{asset, gable, house, levels, plate, roof_face, walls, Asset, S};
use super::signs;
use super::v::V3;

/// (id, name, group), in the order the editor shows them.
pub const LIST: [(&str, &str, &str); 39] = [
    ("house_d", "Cottage", "Buildings"), ("house_e", "House with a wing", "Buildings"), ("house_f", "Town house", "Buildings"), ("house_g", "Chalet", "Buildings"),
    ("house_h", "House, green", "Buildings"), ("house_i", "Row of houses", "Buildings"), ("inn", "Inn", "Buildings"), ("bakery", "Shop with flats", "Buildings"),
    ("church", "Church", "Buildings"), ("lighthouse", "Lighthouse", "Buildings"), ("stable", "Stable", "Buildings"), ("garage_small", "Car garage", "Buildings"),
    ("picket_fence", "Garden fence", "Barriers"), ("garden_wall", "Garden wall", "Barriers"),
    ("reflector_post", "Reflector post", "Signs"), ("km_post", "Kilometre post", "Signs"), ("chevron_left", "Bend board, left", "Signs"), ("chevron_right", "Bend board, right", "Signs"),
    ("bus_stop", "Bus stop", "Small things"), ("bin", "Litter bin", "Small things"), ("well", "Village well", "Small things"), ("garden_bed", "Flower bed", "Small things"),
    ("log_pile", "Log pile", "Small things"), ("drain", "Road drain", "Small things"), ("letter_box", "Letter box", "Small things"),
    ("city_a", "City house, 3 floors", "Buildings"), ("city_b", "City house, 4 floors", "Buildings"), ("city_c", "City house, 2 floors", "Buildings"), ("city_d", "Flats, 4 floors", "Buildings"),
    ("city_e", "Offices, 5 floors", "Buildings"), ("city_f", "Flats, 4 floors, wide", "Buildings"), ("city_g", "Flats, 7 floors", "Buildings"), ("city_h", "Offices, 5 floors, wide", "Buildings"),
    ("city_i", "Long block of flats", "Buildings"), ("city_j", "Offices, 8 floors", "Buildings"), ("city_k", "Department store", "Buildings"), ("city_l", "Office tower", "Buildings"),
    ("city_m", "Skyscraper", "Buildings"), ("city_n", "Block of flats, 10 floors", "Buildings"),
];

/// A building of a city, with a flat roof: (id, bays along the front, bays
/// deep, floors, wall, all glass). A bay and a floor are 3 m.
const CITY: [(&str, usize, usize, usize, &str, bool); 14] = [
    ("city_a", 3, 4, 3, "front_sand", false), ("city_b", 3, 5, 4, "front_white", false), ("city_c", 3, 4, 2, "front_brick", false), ("city_d", 5, 4, 4, "front_brick", false),
    ("city_e", 5, 4, 5, "front_grey", true), ("city_f", 8, 5, 4, "front_sand", false), ("city_g", 8, 5, 7, "front_white", false), ("city_h", 8, 5, 5, "front_grey", true),
    ("city_i", 14, 6, 5, "front_brick", false), ("city_j", 14, 8, 8, "front_dark", true), ("city_k", 16, 12, 3, "front_white", true), ("city_l", 8, 8, 12, "front_grey", true),
    ("city_m", 9, 9, 22, "front_dark", true), ("city_n", 6, 6, 10, "front_sand", false),
];

fn city(id: &str) -> Option<Asset> {
    let (_, name, group) = LIST.iter().find(|x| x.0 == id)?;
    let &(_, nx, nz, floors, wall, glass) = CITY.iter().find(|x| x.0 == id)?;
    let (hw, hd, h) = (nx as f32 * 1.5, nz as f32 * 1.5, floors as f32 * 3.0);
    let door = nx / 2;
    let mut a = asset(id, name, group, levels(|s| {
        // shops along the front and round its corners, the door among them
        walls(s, wall, hw, hd, floors, &|f, k, side| match (f, side) {
            (0, 0) => if k == door { 2 } else { 3 },
            (0, 1) if k == 0 => 3,
            (0, 3) if k + 1 == nz => 3,
            _ => glass as usize,
        });
        // the roof in its parapet
        s.face("concrete_dark", &[[-hw, h, hd], [hw, h, hd], [hw, h, -hd], [-hw, h, -hd]]);
        for (lo, hi) in [([-hw - 0.08, h - 0.1, hd - 0.25], [hw + 0.08, h + 0.7, hd + 0.08]), ([-hw - 0.08, h - 0.1, -hd - 0.08], [hw + 0.08, h + 0.7, -hd + 0.25]),
                         ([-hw - 0.08, h - 0.1, -hd + 0.25], [-hw + 0.25, h + 0.7, hd - 0.25]), ([hw - 0.25, h - 0.1, -hd + 0.25], [hw + 0.08, h + 0.7, hd - 0.25])] {
            s.block("concrete", lo, hi);
        }
        // the stairs' way out, and machines
        let (x, z) = (hw * 0.35, -hd * 0.3);
        s.stand("concrete", [x - 1.6, h, z - 1.3], [x + 1.6, h + 2.5, z + 1.3]);
        if s.d < 2 {
            for k in 0..(nx / 3).min(4) {
                let x = -hw + 2.0 + 2.6 * k as f32;
                if x + 1.0 < hw * 0.35 - 1.8 {
                    s.stand("steel", [x - 0.8, h, hd * 0.2 - 0.5], [x + 0.8, h + 1.1, hd * 0.2 + 0.5]);
                }
            }
            // a roof over the door
            let x = -hw + 3.0 * (door as f32 + 0.5);
            s.block("concrete", [x - 1.4, 2.75, hd], [x + 1.4, 2.9, hd + 1.1]);
        }
    }));
    a.solid = vec![([-hw, -0.5, -hd], [hw, h + 0.7, hd])];
    a.until = 0.0;
    Some(a)
}

/// A gable roof with its ridge along x: made along z and turned.
fn across(s: &mut S, roof: &'static str, hw: f32, hd: f32, h: f32, ridge: f32, over: f32, at: V3) {
    let mut g = S::new(s.d);
    gable(&mut g, roof, hd, hw, h, ridge, over);
    for (m, b) in &g.p {
        s.m(m).add(b, |p| [p[2] + at[0], p[1] + at[1], -p[0] + at[2]], |n| [n[2], n[1], -n[0]]);
    }
}

fn plain(wall: &str) -> &'static str {
    match wall { "facade_cream" => "plaster_cream", "facade_ochre" => "plaster_ochre", "facade_rose" => "plaster_rose", "facade_grey" => "plaster_grey", "facade_green" => "plaster_green", _ => "plaster_white" }
}

/// The triangles under a roof: front and back when the ridge runs along z.
fn ends_z(s: &mut S, m: &'static str, hw: f32, hd: f32, h: f32, ridge: f32, at: V3) {
    let p = |x: f32, y: f32, z: f32| [x + at[0], y + at[1], z + at[2]];
    s.face(m, &[p(-hw, h, hd), p(hw, h, hd), p(0.0, ridge, hd)]);
    s.face(m, &[p(hw, h, -hd), p(-hw, h, -hd), p(0.0, ridge, -hd)]);
}
fn ends_x(s: &mut S, m: &'static str, hw: f32, hd: f32, h: f32, ridge: f32, at: V3) {
    let p = |x: f32, y: f32, z: f32| [x + at[0], y + at[1], z + at[2]];
    s.face(m, &[p(hw, h, hd), p(hw, h, -hd), p(hw, ridge, 0.0)]);
    s.face(m, &[p(-hw, h, -hd), p(-hw, h, hd), p(-hw, ridge, 0.0)]);
}

fn chimney(s: &mut S, x: f32, z: f32, y0: f32, y1: f32) {
    s.block("brick", [x - 0.32, y0, z - 0.28], [x + 0.32, y1, z + 0.28]);
    s.block("concrete", [x - 0.39, y1, z - 0.35], [x + 0.39, y1 + 0.1, z + 0.35]);
}

/// Walls of a block somewhere else than the middle.
#[allow(clippy::too_many_arguments)]
fn walls_at(s: &mut S, m: &'static str, hw: f32, hd: f32, floors: usize, at: V3, pick: &dyn Fn(usize, usize, usize) -> usize) {
    let mut w = S::new(s.d);
    walls(&mut w, m, hw, hd, floors, pick);
    for (m, b) in &w.p {
        s.m(m).add(b, |p| [p[0] + at[0], p[1] + at[1], p[2] + at[2]], |n| n);
    }
}

/// Windows of a front: 0 plain, 1 with shutters, 2 door, 3 shop window.
fn panes(door: usize, seed: usize) -> impl Fn(usize, usize, usize) -> usize {
    move |f, k, side| if f == 0 && side == 0 && k == door { 2 } else if (k * 2 + f + side + seed) % 3 == 0 { 0 } else { 1 }
}

/// A door's step and small roof at x on the front.
fn porch(s: &mut S, x: f32, z: f32) {
    s.block("concrete", [x - 0.85, -0.3, z], [x + 0.85, 0.15, z + 1.0]);
    if s.d < 2 {
        s.block("wood_dark", [x - 0.95, 2.45, z], [x + 0.95, 2.54, z + 1.0]);
        for sg in [-1.0f32, 1.0] {
            s.block("wood_dark", [x + sg * 0.88 - 0.04, 0.15, z + 0.9], [x + sg * 0.88 + 0.04, 2.45, z + 0.98]);
        }
    }
}

/// Flower boxes under the windows of a floor.
fn boxes(s: &mut S, hw: f32, z: f32, y: f32, skip: Option<usize>) {
    if s.d > 0 { return; }
    for k in 0..(2.0 * hw / 3.0).round() as usize {
        if Some(k) == skip { continue; }
        let x = -hw + 3.0 * (k as f32 + 0.5);
        s.block("wood_dark", [x - 0.6, y + 0.68, z], [x + 0.6, y + 0.86, z + 0.2]);
        for i in 0..5 {
            let a = x - 0.48 + 0.24 * i as f32;
            s.block(if (i + k) % 2 == 0 { "paint_red" } else { "seat_white" }, [a - 0.09, y + 0.86, z + 0.03], [a + 0.09, y + 1.0, z + 0.18]);
        }
    }
}

pub fn make(id: &str) -> Option<Asset> {
    if let Some(a) = city(id) {
        return Some(a);
    }
    let &(_, name, group) = LIST.iter().find(|x| x.0 == id)?;
    let mk = |l| asset(id, name, group, l);
    let building = |l, solid: Vec<(V3, V3)>| { let mut a = asset(id, name, group, l); a.solid = solid; a.until = 0.0; a };
    Some(match id {
        "house_d" => building(levels(|s| {
            // stone below, a big roof with two dormers
            let (hw, hd, h, ridge) = (4.6f32, 3.6f32, 2.7f32, 6.2f32);
            s.stand("stone", [-hw, -0.4, -hd], [hw, h, hd]);
            for (x, c) in [(-3.0f32, 1usize), (0.0, 2), (3.0, 1)] {
                let (u, w) = ((c % 2) as f32 * 0.5, (c / 2) as f32 * 0.5);
                s.m("facade_white").picture([[x - 1.05, 0.0, hd + 0.04], [x + 1.05, 0.0, hd + 0.04], [x + 1.05, 2.45, hd + 0.04], [x - 1.05, 2.45, hd + 0.04]], [u + 0.075, w + 0.09, u + 0.425, w + 0.499]);
            }
            across(s, "roof_dark", hw, hd, h, ridge, 0.55, [0.0; 3]);
            ends_x(s, "wood", hw, hd, h, ridge, [0.0; 3]);
            for x in [-2.1f32, 2.1] {
                if s.d < 2 {
                    let (z, y) = (hd - 0.5, h + 0.55);
                    s.block("plaster_white", [x - 0.75, y - 0.4, 0.3], [x + 0.75, y + 1.15, z]);
                    s.m("facade_white").picture([[x - 0.62, y - 0.05, z + 0.02], [x + 0.62, y - 0.05, z + 0.02], [x + 0.62, y + 1.1, z + 0.02], [x - 0.62, y + 1.1, z + 0.02]], [0.142, 0.11, 0.358, 0.35]);
                    for sg in [1.0f32, -1.0] {
                        let mut c = vec![[x + sg * 1.0, y + 1.0, z + 0.25], [x + sg * 1.0, y + 1.0, 0.2], [x, y + 1.85, 0.2], [x, y + 1.85, z + 0.25]];
                        if sg < 0.0 { c.reverse(); }
                        roof_face(s, "roof_dark", &c);
                        let mut c: Vec<V3> = c.iter().map(|p| [p[0], p[1] - 0.06, p[2]]).collect();
                        c.reverse();
                        s.face("wood", &c);
                    }
                    s.face("plaster_white", &[[x - 0.75, y + 1.15, z], [x + 0.75, y + 1.15, z], [x, y + 1.8, z]]);
                }
            }
            chimney(s, -hw + 0.7, 0.4, ridge - 1.6, ridge + 0.9);
            porch(s, 0.0, hd);
        }), vec![([-4.6, -0.4, -3.6], [4.6, 4.4, 3.6])]),
        "house_e" => building(levels(|s| {
            let (hw, hd) = (5.5f32, 4.0f32);
            house(s, 2.0 * hw, 2.0 * hd, 2, "facade_rose", "roof_tiles", 1);
            // a low wing to the right with a garage door
            let at = [hw + 2.4, 0.0, -0.6];
            walls_at(s, "facade_rose", 2.4, 3.0, 1, at, &|_, _, side| if side == 0 { 9 } else { 0 });
            s.face("plaster_rose", &[[hw, -0.2, 2.42], [hw + 4.8, -0.2, 2.42], [hw + 4.8, 3.0, 2.42], [hw, 3.0, 2.42]]);
            s.block("sheet_grey", [hw + 0.9, 0.0, 2.42], [hw + 3.9, 2.3, 2.47]);
            let mut g = S::new(s.d);
            gable(&mut g, "roof_tiles", 2.4, 3.0, 3.0, 4.7, 0.35);
            for (m, b) in &g.p {
                s.m(m).add(b, |p| [p[0] + at[0], p[1], p[2] + at[2]], |n| n);
            }
            ends_z(s, "plaster_rose", 2.4, 3.02, 3.0, 4.7, at);
            boxes(s, hw, hd, 3.0, None);
        }), vec![([-5.5, -0.5, -4.0], [5.5, 7.5, 4.0]), ([5.5, -0.5, -3.6], [10.3, 3.6, 2.4])]),
        "house_f" => building(levels(|s| {
            // gable to the street, three floors
            let (hw, hd, h, ridge) = (4.5f32, 5.5f32, 9.0f32, 13.4f32);
            walls(s, "facade_grey", hw, hd, 3, &panes(1, 0));
            gable(s, "roof_dark", hw, hd, h, ridge, 0.45);
            ends_z(s, "plaster_grey", hw, hd, h, ridge, [0.0; 3]);
            s.m("facade_grey").picture([[-0.95, h + 0.3, hd + 0.03], [0.95, h + 0.3, hd + 0.03], [0.95, h + 2.3, hd + 0.03], [-0.95, h + 2.3, hd + 0.03]], [0.09, 0.07, 0.41, 0.4]);
            chimney(s, 2.0, -2.0, ridge - 3.0, ridge + 0.6);
            porch(s, 0.0, hd);
            boxes(s, hw, hd, 3.0, None);
        }), vec![([-4.5, -0.5, -5.5], [4.5, 11.0, 5.5])]),
        "house_g" => building(levels(|s| {
            // white below, wood above, a balcony all along
            let (hw, hd, h, ridge) = (6.0f32, 4.9f32, 5.6f32, 8.6f32);
            walls(s, "facade_white", hw, hd, 1, &panes(1, 1));
            s.m("wood").cuboid([-hw, 3.0, -hd], [hw, h, hd], 1.0, [true, true, false, false, true, true]);
            for k in 0..4 {
                let x = -hw + 3.0 * k as f32 + 1.5;
                s.m("facade_white").picture([[x - 0.75, 3.1, hd + 0.03], [x + 0.75, 3.1, hd + 0.03], [x + 0.75, 5.3, hd + 0.03], [x - 0.75, 5.3, hd + 0.03]], [0.12, 0.08, 0.38, 0.37]);
            }
            gable(s, "roof_brown", hw, hd, h, ridge, 1.1);
            ends_z(s, "wood", hw, hd, h, ridge, [0.0; 3]);
            s.block("wood_dark", [-hw - 0.2, 2.9, hd], [hw + 0.2, 3.04, hd + 1.35]);
            s.block("wood_dark", [-hw - 0.2, 3.95, hd + 1.27], [hw + 0.2, 4.05, hd + 1.35]);
            let n = [40, 10, 0][s.d];
            for k in 0..n {
                let x = -hw - 0.1 + (2.0 * hw + 0.2) * (k as f32 + 0.5) / n as f32;
                s.m("wood_dark").cuboid([x - 0.1, 3.04, hd + 1.29], [x + 0.1, 3.95, hd + 1.33], 1.0, [false, false, false, false, true, true]);
            }
            for sg in [-1.0f32, 1.0] {
                s.block("wood_dark", [sg * hw - 0.08, 0.0, hd + 1.2], [sg * hw + 0.08, 2.9, hd + 1.35]);
            }
            chimney(s, 2.2, -1.0, ridge - 1.8, ridge + 0.8);
            s.block("concrete", [-2.4, -0.3, hd], [-0.6, 0.15, hd + 1.0]);
        }), vec![([-6.0, -0.5, -4.9], [6.0, 7.0, 4.9])]),
        "house_h" => building(levels(|s| {
            house(s, 9.0, 8.0, 2, "facade_green", "roof_brown", 2);
            // a glass porch on the garden side
            s.block("glass", [-3.0, 0.0, -6.0], [1.0, 2.3, -4.0]);
            s.block("paint_white", [-3.1, 2.3, -6.1], [1.1, 2.42, -4.0]);
            boxes(s, 4.5, 4.0, 3.0, None);
        }), vec![([-4.5, -0.5, -4.0], [4.5, 7.5, 4.0]), ([-3.0, -0.3, -6.0], [1.0, 2.4, -4.0])]),
        "house_i" => building(levels(|s| {
            // four houses wall to wall, each its own colour and height
            for (k, (wall, fl, roof)) in [("facade_white", 2usize, "roof_tiles"), ("facade_ochre", 3, "roof_dark"), ("facade_green", 2, "roof_brown"), ("facade_rose", 3, "roof_tiles")].into_iter().enumerate() {
                let at = [-10.5 + 7.0 * k as f32, 0.0, 0.0];
                let (hw, hd, h) = (3.5f32, 4.5f32, 3.0 * fl as f32);
                walls_at(s, wall, hw, hd, fl, at, &panes(k % 2, k));
                across(s, roof, hw, hd, h, h + 3.3, 0.02 + 0.3 * (k % 2) as f32, at);
                ends_x(s, plain(wall), hw, hd, h, h + 3.3, at);
                chimney(s, at[0] + 1.6, -1.2, h + 1.0, h + 3.9);
                let bay = 7.0 / 2.0;
                s.block("concrete", [at[0] - hw + bay * ((k % 2) as f32 + 0.5) - 0.7, -0.3, hd], [at[0] - hw + bay * ((k % 2) as f32 + 0.5) + 0.7, 0.15, hd + 0.6]);
            }
        }), vec![([-14.0, -0.5, -4.5], [14.0, 7.5, 4.5])]),
        "inn" => building(levels(|s| {
            let (hw, hd, h, ridge) = (9.0f32, 5.5f32, 9.0f32, 13.0f32);
            walls(s, "facade_cream", hw, hd, 3, &panes(2, 2));
            across(s, "roof_brown", hw, hd, h, ridge, 0.9, [0.0; 3]);
            ends_x(s, "wood", hw, hd, h, ridge, [0.0; 3]);
            for y in [3.0f32, 6.0] {
                s.block("wood_dark", [-hw + 0.1, y - 0.1, hd], [hw - 0.1, y + 0.02, hd + 1.1]);
                s.block("wood_dark", [-hw + 0.1, y + 0.25, hd + 1.04], [hw - 0.1, y + 0.95, hd + 1.1]);
            }
            for x in [-hw + 0.2, -3.0, 3.0, hw - 0.2] {
                s.block("wood_dark", [x - 0.09, 0.0, hd + 0.95], [x + 0.09, 6.9, hd + 1.1]);
            }
            s.block("concrete", [-3.0, -0.3, hd], [0.0, 0.15, hd + 1.5]);
            // its sign over the street
            s.block("steel", [hw - 0.4, 4.4, hd + 1.1], [hw - 0.34, 4.46, hd + 2.2]);
            s.block("paint_green", [hw - 0.41, 3.5, hd + 1.35], [hw - 0.33, 4.4, hd + 2.15]);
            chimney(s, -5.0, -1.5, ridge - 2.0, ridge + 0.8);
            chimney(s, 5.0, -1.5, ridge - 2.0, ridge + 0.8);
        }), vec![([-9.0, -0.5, -5.5], [9.0, 10.5, 5.5])]),
        "bakery" => building(levels(|s| {
            let (hw, hd, h, ridge) = (6.0f32, 5.0f32, 6.0f32, 9.6f32);
            walls(s, "facade_ochre", hw, hd, 2, &|f, k, side| if f == 0 && side == 0 { if k == 1 { 2 } else { 3 } } else { (k + side) % 2 });
            across(s, "roof_tiles", hw, hd, h, ridge, 0.5, [0.0; 3]);
            ends_x(s, "plaster_ochre", hw, hd, h, ridge, [0.0; 3]);
            // a board over the windows and a striped awning
            s.block("paint_red", [-hw + 0.1, 2.75, hd], [hw - 0.1, 3.2, hd + 0.12]);
            for k in 0..12 {
                let x = -hw + 0.3 + 0.95 * k as f32;
                if s.d < 2 {
                    s.face(if k % 2 == 0 { "tarp_red" } else { "tarp_white" }, &[[x, 2.15, hd + 1.35], [x + 0.95, 2.15, hd + 1.35], [x + 0.95, 2.72, hd + 0.1], [x, 2.72, hd + 0.1]]);
                }
            }
            chimney(s, 3.0, -1.5, ridge - 1.8, ridge + 0.8);
            s.block("concrete", [-2.6, -0.3, hd], [-0.4, 0.12, hd + 0.8]);
            boxes(s, hw, hd, 3.0, None);
        }), vec![([-6.0, -0.5, -5.0], [6.0, 7.5, 5.0])]),
        "church" => building(levels(|s| {
            let (hw, hd, h, ridge) = (4.8f32, 9.5f32, 7.0f32, 12.0f32);
            s.stand("plaster_white", [-hw, -0.5, -hd], [hw, h, hd]);
            gable(s, "roof_dark", hw, hd, h, ridge, 0.4);
            ends_z(s, "plaster_white", hw, hd, h, ridge, [0.0; 3]);
            let window = |s: &mut S, x: f32, z: f32, sg: f32, y0: f32, y1: f32, w: f32| {
                // a tall one with a pointed top, dark glass in a stone frame
                let mut c: Vec<V3> = vec![[x, y0, z + w * sg], [x, y0, z - w * sg], [x, y1, z - w * sg], [x, y1 + w * 1.5, z], [x, y1, z + w * sg]];
                if sg < 0.0 { c.rotate_left(0); }
                let big: Vec<V3> = { let m = (y0 + y1) / 2.0; c.iter().map(|p| [p[0] - 0.01 * sg, m + (p[1] - m) * 1.08, z + (p[2] - z) * 1.4]).collect() };
                s.face("stone", &big);
                s.face("glass", &c);
            };
            for k in 0..4 {
                let z = -6.6 + 4.0 * k as f32;
                window(s, hw + 0.04, z, 1.0, 2.0, 4.6, 0.55);
                window(s, -hw - 0.04, z, -1.0, 2.0, 4.6, 0.55);
                if s.d < 2 {
                    for sg in [-1.0f32, 1.0] {
                        s.stand("stone", [if sg > 0.0 { hw } else { -hw - 0.7 }, -0.5, z + 1.75], [if sg > 0.0 { hw + 0.7 } else { -hw }, 5.2, z + 2.25]);
                    }
                }
            }
            // the tower at the front
            let (t, z0, z1, top) = (2.5f32, hd - 0.6, hd + 4.4, 17.0f32);
            s.stand("plaster_white", [-t, -0.5, z0], [t, top, z1]);
            for y in [6.0f32, 12.2] {
                s.block("stone", [-t - 0.15, y, z0 - 0.15], [t + 0.15, y + 0.25, z1 + 0.15]);
            }
            let zc = (z0 + z1) / 2.0;
            for (x, sg) in [(t + 0.05, 1.0f32), (-t - 0.05, -1.0)] {
                window(s, x, zc, sg, 13.2, 15.2, 0.7);
            }
            // bell windows and the clock to the front, the door below
            s.block("glass", [-0.7, 13.2, z1], [0.7, 15.4, z1 + 0.03]);
            let n = [24, 14, 8][s.d];
            s.m("paint_white").tube(&[([0.0, 10.3, z1], 0.95), ([0.0, 10.3, z1 + 0.08], 0.95)], n, 1.0, true);
            s.block("paint_black", [-0.04, 10.3, z1 + 0.08], [0.04, 11.05, z1 + 0.1]);
            s.block("paint_black", [0.0, 10.26, z1 + 0.08], [0.55, 10.34, z1 + 0.1]);
            s.block("stone", [-1.35, 0.0, z1], [1.35, 3.3, z1 + 0.12]);
            s.block("wood_dark", [-1.05, 0.0, z1 + 0.12], [1.05, 2.9, z1 + 0.18]);
            s.block("concrete", [-1.8, -0.3, z1], [1.8, 0.16, z1 + 1.4]);
            // the spire
            let (o, tip) = (t + 0.35, [0.0, top + 10.5, zc]);
            let q = [[-o, top, zc - o], [o, top, zc - o], [o, top, zc + o], [-o, top, zc + o]];
            for k in 0..4 {
                roof_face(s, "sheet_green", &[q[(k + 1) % 4], q[k], tip]);
            }
            s.face("wood", &[q[0], q[1], q[2], q[3]]);
            s.block("paint_yellow", [-0.05, top + 10.4, zc - 0.05], [0.05, top + 12.0, zc + 0.05]);
            s.block("paint_yellow", [-0.4, top + 11.3, zc - 0.05], [0.4, top + 11.4, zc + 0.05]);
        }), vec![([-4.8, -0.5, -9.5], [4.8, 9.0, 9.5]), ([-2.5, -0.5, 8.9], [2.5, 17.0, 13.9])]),
        "lighthouse" => building(levels(|s| {
            let n = [28, 16, 10][s.d];
            for k in 0..5 {
                let r = |y: f32| 3.1 - 0.055 * y;
                let (y0, y1) = (4.0 * k as f32, 4.0 * (k + 1) as f32);
                let y0 = if k == 0 { -1.5 } else { y0 };
                s.m(if k % 2 == 0 { "plaster_white" } else { "paint_red" }).tube(&[([0.0, y0, 0.0], r(y0)), ([0.0, y1, 0.0], r(y1))], n, 3.0, false);
            }
            s.m("concrete").tube(&[([0.0, 20.0, 0.0], 2.9), ([0.0, 20.3, 0.0], 2.9)], n, 4.0, true);
            s.m("glass").tube(&[([0.0, 20.3, 0.0], 1.35), ([0.0, 22.7, 0.0], 1.35)], n, 4.0, true);
            s.m("glow_warm").tube(&[([0.0, 21.0, 0.0], 0.45), ([0.0, 22.0, 0.0], 0.45)], 8, 1.0, true);
            s.m("paint_red").tube(&[([0.0, 22.7, 0.0], 1.7), ([0.0, 24.2, 0.0], 0.1)], n, 1.0, true);
            for y in [20.8f32, 21.3] {
                let k = 24;
                let l: Vec<(V3, f32)> = (0..=k).map(|i| { let a = i as f32 / k as f32 * std::f32::consts::TAU; ([2.75 * a.cos(), y, 2.75 * a.sin()], 0.035) }).collect();
                if s.d < 2 { s.m("paint_white").tube(&l, 4, 1.0, false); }
            }
            s.block("wood_dark", [-0.6, 0.0, 2.9], [0.6, 2.1, 3.15]);
        }), vec![([-2.4, -1.5, -2.4], [2.4, 20.0, 2.4])]),
        "stable" => building(levels(|s| {
            let (hw, hd, h, ridge) = (10.0f32, 4.0f32, 3.4f32, 5.4f32);
            s.stand("brick", [-hw, -0.3, -hd], [hw, 1.2, hd]);
            s.m("wood").cuboid([-hw, 1.2, -hd], [hw, h, hd], 1.0, [true, true, false, false, true, true]);
            across(s, "sheet_red", hw, hd, h, ridge, 0.6, [0.0; 3]);
            ends_x(s, "wood", hw, hd, h, ridge, [0.0; 3]);
            for k in 0..5 {
                let x = -8.0 + 4.0 * k as f32;
                s.block("wood_dark", [x - 0.65, 0.0, hd], [x + 0.65, 1.25, hd + 0.06]);
                s.block("paint_black", [x - 0.6, 1.3, hd], [x + 0.6, 2.4, hd + 0.02]);
            }
        }), vec![([-10.0, -0.3, -4.0], [10.0, 4.4, 4.0])]),
        "garage_small" => building(levels(|s| {
            s.stand("plaster_white", [-1.8, -0.3, -3.0], [1.8, 2.5, 3.0]);
            s.block("concrete", [-1.95, 2.5, -3.15], [1.95, 2.66, 3.2]);
            s.block("sheet_grey", [-1.35, 0.0, 3.0], [1.35, 2.1, 3.05]);
        }), vec![([-1.8, -0.3, -3.0], [1.8, 2.6, 3.0])]),
        "picket_fence" => {
            let mut a = mk(levels(|s| {
                for y in [0.32f32, 0.78] {
                    s.block("paint_white", [0.0, y - 0.04, -1.0], [0.04, y + 0.04, 1.0]);
                }
                if s.d < 2 {
                    let n = [16, 8][s.d];
                    for k in 0..n {
                        let z = -1.0 + 2.0 * (k as f32 + 0.5) / n as f32;
                        s.stand("paint_white", [0.04, 0.0, z - 0.04], [0.065, 0.98, z + 0.04]);
                    }
                } else {
                    s.m("paint_white").picture([[0.05, 0.3, 1.0], [0.05, 0.3, -1.0], [0.05, 0.9, -1.0], [0.05, 0.9, 1.0]], [0.0, 0.0, 1.0, 1.0]);
                }
                s.stand("paint_white", [-0.09, -0.3, -1.05], [0.02, 1.05, -0.95]);
            }));
            a.step = 2.0;
            a.until = 260.0;
            a.solid = vec![([-0.05, 0.0, -1.0], [0.07, 1.0, 1.0])];
            a
        }
        "garden_wall" => {
            let mut a = mk(levels(|s| {
                s.stand("stone", [-0.15, -0.4, -1.25], [0.15, 0.82, 1.25]);
                s.block("concrete", [-0.2, 0.82, -1.25], [0.2, 0.9, 1.25]);
            }));
            a.step = 2.5;
            a.until = 700.0;
            a.solid = vec![([-0.15, -0.4, -1.25], [0.15, 0.9, 1.25])];
            a
        }
        "reflector_post" => {
            let mut a = mk(levels(|s| {
                s.stand("paint_white", [-0.055, -0.3, -0.04], [0.055, 1.0, 0.04]);
                s.block("paint_black", [-0.058, 0.68, -0.043], [0.058, 0.9, 0.043]);
                if s.d < 2 {
                    for sg in [-1.0f32, 1.0] {
                        s.block(if sg > 0.0 { "glow_warm" } else { "paint_white" }, [-0.025, 0.71, if sg > 0.0 { 0.043 } else { -0.047 }], [0.025, 0.87, if sg > 0.0 { 0.047 } else { -0.043 }]);
                    }
                }
            }));
            a.step = 50.0;
            a.until = 300.0;
            a.hits = false;
            a
        }
        "km_post" => {
            let mut a = mk(levels(|s| {
                s.tube("steel", [0.0, -0.3, -0.03], [0.0, 1.25, -0.03], 0.03);
                plate(s, [-0.24, 0.8], [0.24, 1.28], 0.0, signs::cell("km"));
            }));
            a.step = 500.0;
            a.until = 220.0;
            a.hits = false;
            a
        }
        "chevron_left" | "chevron_right" => {
            let c = signs::cell(if id == "chevron_left" { "bend_left" } else { "bend_right" });
            let mut a = mk(levels(|s| {
                s.stand("steel", [-0.04, -0.3, -0.08], [0.04, 0.6, -0.02]);
                plate(s, [-0.3, 0.55], [0.3, 1.15], 0.0, c);
            }));
            a.step = 12.0;
            a.until = 350.0;
            a.hits = false;
            a
        }
        "bus_stop" => {
            let mut a = mk(levels(|s| {
                for x in [-1.8f32, 1.8] {
                    for z in [-0.6f32, 0.6] {
                        s.block("paint_green", [x - 0.05, -0.2, z - 0.05], [x + 0.05, 2.35, z + 0.05]);
                    }
                }
                s.block("glass", [-1.8, 0.25, -0.62], [1.8, 2.1, -0.6]);
                s.block("glass", [-1.82, 0.25, -0.6], [-1.8, 2.1, 0.5]);
                s.block("paint_green", [-2.05, 2.35, -0.85], [2.05, 2.45, 0.95]);
                s.block("wood", [-1.4, 0.42, -0.5], [1.0, 0.48, -0.12]);
                for x in [-1.2f32, 0.8] {
                    s.block("steel", [x - 0.03, 0.0, -0.45], [x + 0.03, 0.42, -0.15]);
                }
                s.tube("steel", [2.6, -0.3, 0.6], [2.6, 2.7, 0.6], 0.03);
                plate(s, [2.35, 2.2], [2.85, 2.7], 0.64, signs::cell("bus"));
            }));
            a.solid = vec![([-1.85, 0.0, -0.65], [1.85, 2.4, -0.55])];
            a
        }
        "bin" => {
            let mut a = mk(levels(|s| {
                s.bar("paint_green", &[([0.0, 0.25, 0.0], 0.19), ([0.0, 0.82, 0.0], 0.23)]);
                s.tube("steel", [0.0, -0.2, -0.24], [0.0, 1.0, -0.24], 0.025);
            }));
            a.until = 160.0;
            a
        }
        "well" => {
            let mut a = mk(levels(|s| {
                let n = [20, 12, 8][s.d];
                s.m("stone").tube(&[([0.0, -0.3, 0.0], 1.5), ([0.0, 0.62, 0.0], 1.5)], n, 3.0, true);
                s.m("concrete").tube(&[([0.0, 0.62, 0.0], 1.62), ([0.0, 0.72, 0.0], 1.62)], n, 4.0, true);
                s.m("glass").tube(&[([0.0, 0.70, 0.0], 1.32), ([0.0, 0.725, 0.0], 1.32)], n, 4.0, true);
                s.bar("concrete", &[([0.0, 0.5, 0.0], 0.24), ([0.0, 2.0, 0.0], 0.16), ([0.0, 2.1, 0.0], 0.34), ([0.0, 2.3, 0.0], 0.1)]);
                for x in [-1.0f32, 1.0] {
                    s.tube("steel", [x * 0.15, 1.6, 0.0], [x * 0.6, 1.5, 0.0], 0.03);
                }
            }));
            a.solid = vec![([-1.4, 0.0, -1.4], [1.4, 0.75, 1.4])];
            a
        }
        "garden_bed" => {
            let mut a = mk(levels(|s| {
                s.block("stone", [-1.5, -0.2, -0.5], [1.5, 0.28, 0.5]);
                s.face("ground_soil", &[[-1.4, 0.285, 0.42], [1.4, 0.285, 0.42], [1.4, 0.285, -0.42], [-1.4, 0.285, -0.42]]);
                let n = [36, 14, 0][s.d];
                for k in 0..n {
                    let (x, z) = (-1.3 + 2.6 * ((k * 7 % n) as f32 + 0.5) / n as f32, -0.36 + 0.72 * ((k * 5 % 9) as f32) / 8.0);
                    let h = 0.42 + 0.05 * (k % 4) as f32;
                    s.block("paint_green", [x - 0.05, 0.28, z - 0.05], [x + 0.05, h, z + 0.05]);
                    s.block(["paint_red", "paint_yellow", "seat_white", "paint_orange"][k % 4], [x - 0.07, h, z - 0.07], [x + 0.07, h + 0.09, z + 0.07]);
                }
            }));
            a.until = 220.0;
            a
        }
        "log_pile" => {
            let mut a = mk(levels(|s| {
                let n = [8, 6, 4][s.d];
                for r in 0..3 {
                    for k in 0..5 - r {
                        let x = -0.8 + 0.4 * k as f32 + 0.2 * r as f32;
                        s.m("bark").tube(&[([x, 0.2 + 0.35 * r as f32, -1.5], 0.2), ([x, 0.2 + 0.35 * r as f32, 1.5], 0.2)], n, 1.0, true);
                    }
                }
            }));
            a.solid = vec![([-1.0, 0.0, -1.5], [1.0, 1.0, 1.5])];
            a
        }
        "drain" => {
            let mut a = mk(levels(|s| {
                s.block("concrete_dark", [-0.3, -0.1, -0.3], [0.3, 0.014, 0.3]);
                for k in 0..[7, 0, 0][s.d] {
                    let z = -0.21 + 0.07 * k as f32;
                    s.block("paint_black", [-0.22, 0.014, z - 0.014], [0.22, 0.017, z + 0.014]);
                }
            }));
            a.step = 30.0;
            a.until = 90.0;
            a.hits = false;
            a.upright = false;
            a
        }
        _ => {
            let mut a = mk(levels(|s| {
                s.block("wood_dark", [-0.05, -0.2, -0.05], [0.05, 1.0, 0.05]);
                s.block("paint_yellow", [-0.17, 1.0, -0.2], [0.17, 1.35, 0.2]);
                s.block("paint_black", [-0.1, 1.24, 0.2], [0.1, 1.27, 0.205]);
            }));
            a.until = 130.0;
            a.hits = false;
            a
        }
    })
}
