//! Which version of the conversion made a mod. ACECM keeps the number with
//! each conversion and offers to convert again what an older one made.
//!
//! ⚠ Add a line whenever cars / tracks come out BETTER than before (not for
//! speed, a fix for one mod, or the map builder): everybody with converted
//! mods is then asked to convert them again.

pub struct Rev {
    pub n: u32,
    /// When it was published (unix time): what was converted before numbers
    /// were kept goes by its date.
    pub at: u64,
    /// What a player gets from converting again.
    pub what: &'static str,
}

const fn rev(n: u32, at: u64, what: &'static str) -> Rev {
    Rev { n, at, what }
}

/// Oldest first.
pub const CARS: &[Rev] = &[
    rev(1, 1_798_148_995, "clutches, gearboxes, tyres, brakes and aero drive as they should"),
    rev(2, 1_798_604_037, "readable dials, tail lamps and indicators that light up, clear windows"),
    rev(3, 1_798_621_229, "clean reflections on the paint from a distance"),
    rev(4, 1_798_895_172, "headlamps that light the road on flat noses and with pop-up lamps"),
];
pub const TRACKS: &[Rev] = &[
    rev(1, 1_798_148_995, "pit lanes that work, grass you can drive on, no tracks that are dark at noon"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisions_count_up_from_one() {
        for l in [CARS, TRACKS] {
            for (i, r) in l.iter().enumerate() {
                assert_eq!(r.n as usize, i + 1);
                assert!(i == 0 || l[i - 1].at < r.at);
                assert!(!r.what.is_empty() && !r.what.contains(['\t', '\n']));
            }
        }
    }
}
