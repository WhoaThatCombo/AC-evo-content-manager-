//! The car's own gear lever, as far as the model names it: what hangs under
//! AC1's SHIFT_HD (the node it shakes with the engine), or meshes called a
//! shifter, a gear lever or a knob. (No mod whose shift clip is another car's
//! has a `car_shift.ksanim`, which would move the lever's nodes.)

use crate::car::frame::{self, Frame};
use crate::car::geometry::Inst;
use crate::car::physics::align::{add, cross, dot, len, sub};

type V3 = [f64; 3];

/// Its triangles, in EVO car space.
#[derive(Clone, Debug, Default)]
pub struct Lever(pub Vec<[V3; 3]>);

impl Lever {
    pub fn of_car(insts: &[Inst], f: &Frame) -> Option<Lever> {
        let mut t = Vec::new();
        for i in insts.iter().filter(|i| !i.steer && i.corner.is_none() && is_lever(&i.path)) {
            let p = |k: usize| { let q = i.mesh.position(i.mesh.index(k) as usize); f.evo(frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64])) };
            t.extend((0..i.mesh.index_count() / 3).map(|t| [p(t * 3), p(t * 3 + 1), p(t * 3 + 2)]));
        }
        (!t.is_empty()).then_some(Lever(t))
    }

    /// How far a point is from it.
    pub fn off(&self, p: V3) -> f64 {
        self.0.iter().map(|t| len(sub(p, nearest(t, p)))).fold(f64::MAX, f64::min)
    }
}

/// By the names of a mesh and the two nodes above it.
fn is_lever(path: &str) -> bool {
    let low = path.to_lowercase();
    let mut last = low.rsplit('/');
    let n = [last.next(), last.next(), last.next()].map(|x| x.unwrap_or(""));
    let has = |w: &[&str]| w.iter().any(|w| n.iter().any(|n| n.contains(w)));
    low.split('/').any(|n| n == "shift_hd")
        || has(&["shift", "gear", "lever", "stick", "knob"])
            && !has(&["paddle", "brake", "wiper", "indicator", "blink", "gearbox", "sticker", "arrow", "screen", "display", "light", "decal", "text"])
}

/// The point of a triangle nearest to `p`.
fn nearest(t: &[V3; 3], p: V3) -> V3 {
    let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
    let side = |k: usize| (t[k], t[(k + 1) % 3]);
    let q = sub(p, n.map(|x| x * dot(sub(p, t[0]), n) / dot(n, n).max(1e-30)));
    if dot(n, n) > 1e-20 && (0..3).map(side).all(|(a, b)| dot(cross(sub(b, a), sub(q, a)), n) >= 0.0) {
        return q;
    }
    (0..3).map(side).map(|(a, b)| {
        let e = sub(b, a);
        let u = (dot(sub(p, a), e) / dot(e, e).max(1e-20)).clamp(0.0, 1.0);
        add(a, e.map(|x| x * u))
    }).min_by(|a, b| len(sub(*a, p)).total_cmp(&len(sub(*b, p)))).unwrap_or(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lever_is_known_by_its_name() {
        for n in ["COCKPIT_HR/GEO_gearlever/GEO_gearlever_SUB0", "a/SHIFT_HD/x/y/z/Sphere.001", "Fanatec_Shifter", "COCKPIT_HR/INT_METAL_KNOB_DETAIL"] {
            assert!(is_lever(n), "{n}");
        }
        for n in ["COCKPIT_HR/INT_LEATHER", "SHIFT_PADDLE_L/mesh", "handbrake_lever", "ARROW_SPEED_KNOB", "INT_STICKERS_02", "gearbox_casing", "shifter/a/b/dash"] {
            assert!(!is_lever(n), "{n}");
        }
    }

    #[test]
    fn a_point_is_as_far_as_the_nearest_triangle() {
        let l = Lever(vec![[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], [[5.0, 0.0, 0.0], [5.0, 0.0, 0.0], [5.0, 1.0, 0.0]]]);
        for (p, d) in [([0.2, 0.2, 0.3], 0.3), ([-0.3, 0.5, 0.4], 0.5), ([2.0, 0.0, 0.0], 1.0), ([1.0, 1.0, 0.0], 0.5f64.sqrt()), ([5.0, 2.0, 0.0], 1.0)] {
            assert!((l.off(p) - d).abs() < 1e-9, "{p:?} {}", l.off(p));
        }
    }
}
