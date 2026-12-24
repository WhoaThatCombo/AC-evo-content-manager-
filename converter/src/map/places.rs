//! Free roam places: where players start, petrol stations, garages, sights.
//!
//! Two things describe a place (docs/FORMATS.md, "Free roam places"):
//! - in the scene a Zone entity with a `poi` instance (f127): what the player
//!   meets when driving there;
//! - in the SERVER's `system\freeroam_spawns.table` one line with the same id:
//!   where cars are put. We cannot write that file, so the lines go into
//!   `ui\free_roam.json` for ACECM.
//!
//! The zones go into the main scene: inside a container the game changes
//! their ids, and the table's line would not find them.

use serde_json::json;

use crate::io::pb::{Msg, Val};
use crate::track::ids::Ids;
use crate::track::scene::{transform, v3, Entity};

pub const PREFIX: &str = "poi_";
pub const JSON: &str = "ui\\free_roam.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Parking,
    Gas,
    Garage,
    Landmark,
}

impl Kind {
    pub fn of(s: &str) -> Kind {
        match s {
            "gas" => Kind::Gas,
            "garage" => Kind::Garage,
            "landmark" => Kind::Landmark,
            _ => Kind::Parking,
        }
    }
    /// (number in the scene, name in the table, how close it is reached,
    /// found and shown (m)); the distances are stock's usual ones
    fn data(self) -> (u64, &'static str, [f32; 3]) {
        match self {
            Kind::Parking => (1, "ParkingLot", [30.0, 60.0, 60.0]),
            Kind::Garage => (2, "CarGarage", [15.0, 60.0, 60.0]),
            Kind::Gas => (5, "GasStation", [8.7, 80.0, 80.0]),
            Kind::Landmark => (7, "Landmark", [30.0, 80.0, 80.0]),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Place {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub pos: [f32; 3],
    /// parking spots: position on the ground, degrees; the first ones are where
    /// a petrol station serves and a garage lets you in
    pub spots: Vec<([f32; 3], f32)>,
}

#[derive(Default)]
pub struct Output {
    /// for the main scene
    pub entities: Vec<(u64, Entity)>,
    /// one per place: {name, type, spots, row}; `row` = hex of the line for
    /// `system\freeroam_spawns.table` (its f2.f3)
    pub rows: Vec<serde_json::Value>,
    pub notes: Vec<String>,
}

fn at(p: [f32; 3], yaw: f32) -> Msg {
    transform(p, [0.0, yaw, 0.0], [1.0; 3])
}

pub fn build(track: &str, places: &[Place]) -> Output {
    let mut out = Output::default();
    let mut ids = Ids::new(track);
    for p in places {
        let (num, word, [reach, found, shown]) = p.kind.data();
        if p.spots.is_empty() {
            out.notes.push(format!("{}: no parking spots, so nobody can start there.", p.name));
        }
        let name = format!("{PREFIX}{}", p.id);
        let id = ids.unique("Zone", &name);
        let rel = |q: [f32; 3]| [q[0] - p.pos[0], q[1] - p.pos[1], q[2] - p.pos[2]];
        // the area: all spots, at least as far as it is reached
        let r = p.spots.iter().map(|s| { let q = rel(s.0); q[0].hypot(q[2]) + 4.0 }).fold(reach, f32::max);

        let mut geo = Msg::default();
        for i in 0..16 {
            let a = i as f32 * std::f32::consts::TAU / 16.0;
            geo.push(1, Val::Msg(transform([r * a.cos(), -1.0, r * a.sin()], [0.0; 3], [1.0; 3])));
        }
        let mut colour = v3([0.003, 0.162, 0.982]);
        colour.set_f32(4, 1.0);
        geo.push(21, Val::Msg(colour));
        geo.set_f32(22, 6.0);

        let mut poi = Msg::default();
        poi.set_str(3, &p.name);
        poi.set_f32(10, reach);
        poi.set_f32(11, found);
        poi.set_f32(12, shown);
        if matches!(p.kind, Kind::Gas | Kind::Garage) {
            for s in p.spots.iter().take(4) {
                poi.push(13, Val::Msg(at(rel(s.0), s.1)));
            }
        }
        poi.set_varint(14, num);
        for s in &p.spots {
            poi.push(24, Val::Msg(at(rel(s.0), s.1)));
        }
        if p.kind == Kind::Gas {
            poi.set_varint(28, 1);
        }
        if matches!(p.kind, Kind::Gas | Kind::Garage) {
            poi.set_varint(29, 1);
        }
        poi.set_varint(31, 1);

        let mut inst = Msg::default();
        inst.push(127, Val::Msg(poi));
        let mut zd = Msg::default();
        zd.push(1, Val::Msg(geo));
        zd.push(2, Val::Msg(inst));
        let mut dbg = Msg::default();
        dbg.set_f32(1, 0.36);
        dbg.set_varint(3, 3);
        let mut za = Msg::default();
        za.push(30, Val::Msg(dbg));
        za.push(1000, Val::Msg(zd));
        let mut e = Entity::new(&name, "Zone", 112, za);
        e.position = p.pos;
        e.bounds = Some(([-r, -r], [r, r]));
        out.entities.push((id, e));

        let mut row = Msg::default();
        row.set_varint(1, id);
        row.set_str(2, &p.name);
        row.set_str(3, word);
        // only parking places are offered to start from
        if p.kind == Kind::Parking && !p.spots.is_empty() {
            row.set_varint(4, 1);
            row.set_varint(5, 1);
        }
        for s in &p.spots {
            row.push(6, Val::Msg(at(s.0, s.1)));
        }
        row.push(7, Val::Msg(at(p.pos, 0.0)));
        let mut line = Msg::default();
        line.push(29, Val::Msg(row));
        let hex: String = line.encode().iter().map(|b| format!("{b:02x}")).collect();
        out.rows.push(json!({"name": p.name, "type": word, "spots": p.spots.len(), "start": p.kind == Kind::Parking && !p.spots.is_empty(), "row": hex}));
    }
    out
}

/// `ui\free_roam.json`: what a free roam server needs to know about the map.
pub fn json_file(track: &str, places: &Output, traffic: Option<&super::traffic::Output>) -> Vec<u8> {
    let t = traffic.filter(|t| t.stats.lanes > 0).map(|t| json!({
        "lanes": t.stats.lanes, "lane_km": (t.stats.lane_km * 100.0).round() / 100.0, "crossings": t.stats.crossings,
        "server_files": t.files.iter().map(|f| f.0.clone()).collect::<Vec<_>>(), "server_flags": t.server_flags,
    }));
    serde_json::to_vec_pretty(&json!({"format": "acecm-free-roam", "version": 1, "chart": super::chart::name(track), "places": places.rows, "traffic": t})).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_a_zone_and_a_line_with_one_id() {
        let o = build("t", &[Place { id: "p1".into(), name: "Old mill".into(), kind: Kind::Parking, pos: [100.0, 5.0, -20.0],
                                     spots: vec![([104.0, 5.1, -20.0], 90.0), ([140.0, 5.1, -20.0], 90.0)] },
                              Place { id: "p2".into(), name: "Fuel".into(), kind: Kind::Gas, pos: [0.0; 3], spots: vec![([2.0, 0.0, 0.0], 0.0)] }]);
        let zone = |i: usize| o.entities[i].1.actor.1.sub(1000).unwrap().sub(2).unwrap().sub(127).unwrap();
        let row = |i: usize| {
            let h = o.rows[i]["row"].as_str().unwrap().to_string();
            let b: Vec<u8> = (0..h.len() / 2).map(|k| u8::from_str_radix(&h[2 * k..2 * k + 2], 16).unwrap()).collect();
            Msg::parse(&b).unwrap().sub(29).unwrap()
        };
        assert_eq!(row(0).varint(1), Some(o.entities[0].0));
        assert_eq!(zone(0).varint(14), Some(1));
        // the scene counts from the place, the table from the map's middle
        assert_eq!(zone(0).subs(24)[0].sub(1).unwrap().f32(1), Some(4.0));
        assert_eq!(row(0).subs(6)[0].sub(1).unwrap().f32(1), Some(104.0));
        // the far spot is inside the area
        assert!(o.entities[0].1.bounds.unwrap().1[0] > 40.0);
        assert!(zone(1).varint(28) == Some(1) && zone(1).subs(13).len() == 1 && row(1).varint(4).is_none());
        let j: serde_json::Value = serde_json::from_slice(&json_file("t", &o, None)).unwrap();
        assert_eq!(j["places"].as_array().unwrap().len(), 2);
    }
}
