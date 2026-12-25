//! The tests that run whole stages, most of them over the files of the two
//! games (each passes without a look where those are not installed). One
//! program: a program a file cost a link of the whole converter each, and
//! they waited for one another.

mod ac1_library;
mod car_physics;
mod determinism;
mod map_builder;
mod track_collision;

use std::path::PathBuf;

/// AC1's cars: AC1_CARS, else the install the converter finds.
fn cars_dir() -> Option<PathBuf> {
    // (the tests share one pool, and leave the machine some room)
    let _ = rayon::ThreadPoolBuilder::new().num_threads(6).build_global();
    let p = std::env::var_os("AC1_CARS").map(PathBuf::from).or_else(|| Some(aceconv::io::gamedir::ac1_dir()?.join("content").join("cars")))?;
    p.is_dir().then_some(p)
}
