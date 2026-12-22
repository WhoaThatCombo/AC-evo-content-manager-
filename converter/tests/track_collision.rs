//! AC1 collision meshes are found by name, whatever their flags: the road of
//! a converted track must be there under its spawns.
//!
//! New Jersey Motorsports Park lost its whole road (converter 0beecb3): its
//! `1road_physical`, `1roadp_physical_pit` and `17pits-mnz01` nodes are
//! hidden (inactive, or under an inactive parent) and hidden nodes were
//! skipped, so the car spawned over nothing and the session never started.
//! The kn5 here is synthetic, with that track's node names and surface keys.

use aceconv::track::ground::Ground;
use aceconv::track::scan::{Role, Scan, Source};
use aceconv::track::spawns;

struct W(Vec<u8>);

impl W {
    fn i(&mut self, v: i32) {
        self.0.extend(v.to_le_bytes());
    }
    fn f(&mut self, v: &[f32]) {
        v.iter().for_each(|x| self.0.extend(x.to_le_bytes()));
    }
    fn s(&mut self, s: &str) {
        self.i(s.len() as i32);
        self.0.extend(s.as_bytes());
    }
    fn dummy(&mut self, name: &str, kids: i32, active: bool, at: [f32; 3]) {
        self.i(1);
        self.s(name);
        self.i(kids);
        self.0.push(active as u8);
        self.f(&[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, at[0], at[1], at[2], 1.0]);
    }
    /// A flat 20 x 20 m square centred on x, at height 0.
    fn square(&mut self, name: &str, active: bool, renderable: bool, x: f32) {
        self.i(2);
        self.s(name);
        self.i(0);
        self.0.push(active as u8);
        self.0.extend([1, 1, 0]);
        self.i(4);
        for (dx, dz) in [(-10.0, -10.0), (-10.0, 10.0), (10.0, 10.0), (10.0, -10.0)] {
            self.f(&[x + dx, 0.0, dz, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        }
        self.i(6);
        [0u16, 1, 2, 0, 2, 3].iter().for_each(|k| self.0.extend(k.to_le_bytes()));
        self.i(0);
        self.i(0);
        self.f(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        self.0.push(renderable as u8);
    }
}

fn kn5() -> Vec<u8> {
    let mut w = W(b"sc6969".to_vec());
    w.i(5);
    w.i(0); // textures
    w.i(1); // materials
    w.s("m");
    w.s("ksPerPixel");
    w.0.extend([0, 0]);
    w.i(0);
    w.i(0);
    w.i(0);
    w.dummy("root", 9, true, [0.0; 3]);
    w.square("1grass_01", true, true, -40.0);
    w.square("1KERB_01", true, true, -20.0);
    // hidden by its parent, by its own flag, and by its renderable flag
    w.dummy("collision", 1, false, [0.0; 3]);
    w.square("1road_physical", true, true, 0.0);
    w.square("1roadp_physical_pit", false, true, 20.0);
    w.square("17pits-mnz01", false, true, 40.0);
    w.square("1road_physical_paddock", true, false, 60.0);
    w.dummy("AC_START_0", 0, true, [0.0, 1.0, 0.0]);
    w.dummy("AC_PIT_0", 0, true, [40.0, 1.0, 0.0]);
    // a second pit place past the edge of the world
    w.dummy("AC_PIT_1", 0, true, [900.0, 1.0, 0.0]);
    w.0
}

#[test]
fn hidden_collision_meshes_carry_the_car() {
    let dir = std::env::temp_dir().join(format!("aceconv_njmp_{}", std::process::id())).join("nj");
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("nj.kn5"), kn5()).unwrap();
    let ini: String = ["ROAD", "GRASS", "KERB", "SAND", "SOND", "PITS", "SINTETICO", "OLD"].iter().enumerate()
        .map(|(i, k)| format!("[SURFACE_{i}]\nKEY={k}\nFRICTION=0.98\nIS_VALID_TRACK=1\nIS_PITLANE={}\n", (*k == "PITS") as u8)).collect();
    std::fs::write(dir.join("data").join("surfaces.ini"), ini).unwrap();
    let src = Source::open(&dir).unwrap();
    let scan = Scan::new(&src).unwrap();
    let mut got: Vec<(String, String)> = scan.meshes.iter().filter_map(|m| match m.role {
        Role::Physics { surface, .. } => Some((m.name.clone(), scan.surfaces[surface].key.clone())),
        _ => None,
    }).collect();
    got.sort();
    let want = [("17pits-mnz01", "PITS"), ("1KERB_01", "KERB"), ("1grass_01", "GRASS"), ("1road_physical", "ROAD"), ("1road_physical_paddock", "ROAD"), ("1roadp_physical_pit", "ROAD")];
    assert_eq!(got, want.map(|(a, b)| (a.to_string(), b.to_string())));
    // and the car stands on them; a place over nothing is not used
    let g = Ground::build(&scan, 0, vec![true; scan.surfaces.len()]);
    let s = spawns::build(&scan.layouts[0], &g);
    for p in s.grid.iter().chain(&s.pits).chain(&s.hotlap) {
        assert!(p.snapped, "{p:?}");
    }
    assert_eq!((s.grid.len(), s.pits.len()), (1, 1));
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}
