//! The steering wheel's rim, measured off its own triangles, and how a hand
//! of the game's driver holds one.
//!
//! The wheel turns about the z axis of its node (AC1 STEER_HR, EVO
//! STEER_BASE), so that axis is the hub's true one, whatever plane the mesh
//! lies in. The mesh is cut by half planes from the axis outwards, one every
//! five degrees; in each cut the outermost closed piece is the rim: its middle
//! and its size. A yoke or a wheel with a cut top just has other radii there.
//! Clock angles are the driver's: 0 at the top, pi / 2 at three o'clock.

use crate::car::frame::{self, Frame, M4};
use crate::car::geometry::Inst;
use crate::car::physics::align::{add, cross, dot, len, sub};

type V3 = [f64; 3];

const CUTS: usize = 72;
const STEP: f64 = std::f64::consts::TAU / CUTS as f64;
/// A gap this wide in a cut ends the rim (between it and a spoke's cover).
const GAP: f64 = 0.003;
/// No rim is thicker; a cut that goes on further has a spoke in it.
const THICKEST: f64 = 0.055;

fn scale(a: V3, k: f64) -> V3 { [a[0] * k, a[1] * k, a[2] * k] }
fn norm(a: V3) -> V3 { let l = len(a); if l > 1e-12 { scale(a, 1.0 / l) } else { a } }

/// The rim in one cut: how far out and along the axis its middle is, and half
/// its size both ways.
#[derive(Clone, Copy, Debug)]
pub struct Cut {
    pub r: f64,
    pub h: f64,
    pub half_r: f64,
    pub half_h: f64,
}

#[derive(Clone, Debug)]
pub struct Rim {
    /// the hub (the node's origin)
    pub hub: V3,
    /// the axis, towards the driver
    pub axis: V3,
    /// twelve and three o'clock, as the driver sees the wheel
    pub up: V3,
    pub right: V3,
    /// by clock angle, from the top
    pub cuts: Vec<Option<Cut>>,
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied()
}

impl Rim {
    /// `node` is the wheel node's matrix and `tris` its triangles, both in
    /// one space with y up and z ahead. None when there is no ring to hold.
    pub fn of(node: &M4, tris: &[[V3; 3]]) -> Option<Rim> {
        let hub = [node[12], node[13], node[14]];
        let mut axis = norm([node[8], node[9], node[10]]);
        if axis[2] > 0.0 {
            axis = scale(axis, -1.0);
        }
        let up = norm(sub([0.0, 1.0, 0.0], scale(axis, axis[1])));
        if len(axis) < 0.5 || len(up) < 0.5 {
            return None;
        }
        let right = cross(up, axis);
        let q: Vec<[V3; 3]> = tris.iter().map(|t| t.map(|p| { let d = sub(p, hub); [dot(d, right), dot(d, up), dot(d, axis)] })).collect();
        // every cut: the pieces of the triangles in its half plane, as (r, h) lines
        let lines: Vec<Vec<[[f64; 2]; 2]>> = (0..CUTS).map(|k| {
            let (s, c) = (k as f64 * STEP).sin_cos();
            q.iter().filter_map(|t| {
                let e = t.map(|p| p[0] * c - p[1] * s);
                if e.iter().all(|&x| x > 0.0) || e.iter().all(|&x| x < 0.0) {
                    return None;
                }
                let mut o = Vec::with_capacity(3);
                for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                    if (e[a] < 0.0) != (e[b] < 0.0) {
                        let u = e[a] / (e[a] - e[b]);
                        let p = add(t[a], scale(sub(t[b], t[a]), u));
                        o.push([p[0] * s + p[1] * c, p[2]]);
                    }
                }
                (o.len() == 2 && o.iter().all(|p| p[0] > 0.03 && p[0] < 0.4)).then(|| [o[0], o[1]])
            }).collect()
        }).collect();
        // from the outside in, as far as there is material
        let depth = |l: &[[[f64; 2]; 2]]| -> Option<(f64, f64)> {
            let mut iv: Vec<(f64, f64)> = l.iter().map(|s| (s[0][0].min(s[1][0]), s[0][0].max(s[1][0]))).collect();
            iv.sort_by(|a, b| b.1.total_cmp(&a.1));
            let out = iv.first()?.1;
            let mut inn = out;
            for (a, b) in iv {
                if b < inn - GAP {
                    break;
                }
                inn = inn.min(a);
            }
            Some((out, out - inn))
        };
        let ds: Vec<Option<(f64, f64)>> = lines.iter().map(|l| depth(l)).collect();
        let thick = median(ds.iter().flatten().map(|d| d.1).filter(|d| (0.008..THICKEST).contains(d)).collect())?;
        let cuts = lines.iter().zip(&ds).map(|(l, d)| {
            let (out, dep) = (*d)?;
            let dep = if (0.008..THICKEST).contains(&dep) { dep } else { thick };
            let mut hs = (f64::MAX, f64::MIN);
            for s in l {
                // (the part of the line in the rim)
                let (a, b) = (s[0], s[1]);
                let lo = out - dep - 1e-6;
                for (p, o) in [(a, b), (b, a)] {
                    let h = if p[0] >= lo { p[1] } else if o[0] > lo { p[1] + (o[1] - p[1]) * (lo - p[0]) / (o[0] - p[0]) } else { continue };
                    hs = (hs.0.min(h), hs.1.max(h));
                }
            }
            Some(Cut { r: out - dep / 2.0, h: (hs.0 + hs.1) / 2.0, half_r: dep / 2.0, half_h: (hs.1 - hs.0) / 2.0 })
        }).collect();
        Some(Rim { hub, axis, up, right, cuts })
    }

    /// The converted car's wheel: what hangs under STEER_HR, on its axis.
    pub fn of_car(insts: &[Inst], f: &Frame) -> Option<Rim> {
        let node = f.node_world.iter().find(|(n, _)| n.eq_ignore_ascii_case("STEER_HR")).map(|(_, m)| f.evo_m(m))?;
        let mut tris = Vec::new();
        for i in insts.iter().filter(|i| i.steer) {
            let p = |k: usize| { let q = i.mesh.position(i.mesh.index(k) as usize); f.evo(frame::xform(&i.world, [q[0] as f64, q[1] as f64, q[2] as f64])) };
            tris.extend((0..i.mesh.index_count() / 3).map(|t| [p(t * 3), p(t * 3 + 1), p(t * 3 + 2)]));
        }
        Rim::of(&node, &tris)
    }

    /// Right, up and towards the driver from the hub.
    fn local(&self, p: V3) -> V3 {
        let d = sub(p, self.hub);
        [dot(d, self.right), dot(d, self.up), dot(d, self.axis)]
    }

    /// How far `p` is from the middle of the rim when the wheel is turned
    /// clockwise by `turn`: the nearest piece within twenty degrees.
    pub fn off(&self, p: V3, turn: f64) -> f64 {
        let [x, y, h] = self.local(p);
        let (r, a) = (x.hypot(y), x.atan2(y) - turn);
        (-4..=4).filter_map(|k| {
            let c = self.cut(a + k as f64 * STEP)?;
            // (the cut nearest to a, and those beside it)
            let near = ((a / STEP).round() + k as f64) * STEP - a;
            Some((r - c.r).hypot(h - c.h).hypot(near * r))
        }).fold(f64::MAX, f64::min)
    }

    /// Where a hand holds the turned wheel at a clock angle: the rim's middle
    /// there, evened over ten degrees each way. Where there is nothing like
    /// the rim at `rest` (the open top of a yoke) it stays that far out.
    pub fn hold(&self, clock: f64, turn: f64, rest: Cut) -> (f64, f64) {
        let v = [-2, -1, 0, 1, 2].map(|k| {
            let c = self.cut(clock - turn + k as f64 * STEP).filter(|c| (c.r - rest.r).abs() < 0.04 && (c.h - rest.h).abs() < 0.04).unwrap_or(rest);
            (c.r, c.h)
        });
        (v.iter().map(|c| c.0).sum::<f64>() / 5.0, v.iter().map(|c| c.1).sum::<f64>() / 5.0)
    }

    /// The driver's clock angle of a point, -pi..pi.
    pub fn clock(&self, p: V3) -> f64 {
        let d = sub(p, self.hub);
        dot(d, self.right).atan2(dot(d, self.up))
    }

    /// From the hub outwards at a clock angle.
    pub fn out(&self, clock: f64) -> V3 {
        add(scale(self.up, clock.cos()), scale(self.right, clock.sin()))
    }

    pub fn cut(&self, clock: f64) -> Option<Cut> {
        let k = (clock / STEP).round().rem_euclid(CUTS as f64) as usize % CUTS;
        self.cuts[k]
    }

    /// The middle of the rim at a clock angle.
    pub fn at(&self, clock: f64) -> Option<V3> {
        let c = self.cut(clock)?;
        Some(add(add(self.hub, scale(self.out(clock), c.r)), scale(self.axis, c.h)))
    }

    /// The point of the rim's middle line nearest to `p`, and its clock angle.
    pub fn nearest(&self, p: V3) -> Option<(V3, f64)> {
        (0..CUTS).filter_map(|k| { let a = k as f64 * STEP; Some((self.at(a)?, a)) })
            .min_by(|a, b| len(sub(a.0, p)).total_cmp(&len(sub(b.0, p))))
    }

    /// The middle of the ring (a dished wheel's lies in front of its hub).
    pub fn middle(&self) -> V3 {
        add(self.hub, scale(self.axis, median(self.cuts.iter().flatten().map(|c| c.h).collect()).unwrap_or(0.0)))
    }

    /// The middle radius, and how much the radii differ (10th to 90th of a
    /// hundred): a round wheel is under a centimetre.
    pub fn radius(&self) -> (f64, f64) {
        let mut v: Vec<f64> = self.cuts.iter().flatten().map(|c| c.r).collect();
        v.sort_by(f64::total_cmp);
        let at = |f: f64| v.get(((v.len() - 1) as f64 * f) as usize).copied().unwrap_or(0.0);
        if v.is_empty() { (0.0, 0.0) } else { (at(0.5), at(0.9) - at(0.1)) }
    }
}

/// The middle of the rim as each closed hand has it, in the axes of the hand's
/// bone (`examples/dev/hands.rs`: the medians of the 41 stock cars whose wheel
/// it can read; they lie within 5 mm of each other on two thirds of them).
/// The hands of every stock clip are the same closed ones.
pub const GRIP: [V3; 2] = [[0.0893, -0.0258, -0.0207], [0.0911, -0.0231, 0.0185]];

/// The middle of what a hand holds. `side` 0 = left, 1 = right.
pub fn grip(hand: &M4, side: usize) -> V3 {
    frame::xform(hand, GRIP[side])
}

/// The wheel a steer clip was made for: the circle its hands go round.
#[derive(Clone, Copy, Debug)]
pub struct Ring {
    pub hub: V3,
    /// right, up, towards the driver
    pub axes: [V3; 3],
    pub r: f64,
    /// how much of the points lies on it
    pub kept: f64,
}

/// How a hand has the wheel when that is straight: the rim there, and how far
/// off its ring the clip has the hand.
#[derive(Clone, Copy, Debug)]
pub struct Rest {
    pub cut: Cut,
    pub away: f64,
    pub h: f64,
}

/// 0 to 1 with no corner at either end.
pub fn ease(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// x of A x = b, by Cramer.
fn solve3(a: [V3; 3], b: V3) -> Option<V3> {
    let d = dot(a[0], cross(a[1], a[2]));
    if d.abs() < 1e-18 {
        return None;
    }
    // (the normal equations are symmetric: rows are columns)
    Some([dot(b, cross(a[1], a[2])) / d, dot(a[0], cross(b, a[2])) / d, dot(a[0], cross(a[1], b)) / d])
}

/// Least squares for z = x . v over rows of three.
fn fit3(rows: impl Iterator<Item = (V3, f64)>) -> Option<V3> {
    let (mut a, mut b) = ([[0.0; 3]; 3], [0.0; 3]);
    for (v, z) in rows {
        for i in 0..3 {
            b[i] += v[i] * z;
            for j in 0..3 {
                a[i][j] += v[i] * v[j];
            }
        }
    }
    solve3(a, b)
}

impl Ring {
    /// The circle through the grips of a clip, `rim` telling which way the
    /// wheel looks. Hands leave the wheel to take it again further round, so
    /// points well off the circle are left out and it is fitted again. None
    /// when the hands go round no wheel.
    pub fn of(points: &[V3], rim: &Rim) -> Option<Ring> {
        let p: Vec<V3> = points.iter().map(|p| rim.local(*p)).collect();
        let mut keep = vec![true; p.len()];
        let mut ring = None;
        for _ in 0..12 {
            let kept = || p.iter().zip(&keep).filter(|k| *k.1).map(|k| *k.0);
            // its plane, as a height over the rim's own
            let [a, b, c] = fit3(kept().map(|q| ([q[0], q[1], 1.0], q[2])))?;
            let n = norm([-a, -b, 1.0]);
            let up = norm(sub([0.0, 1.0, 0.0], scale(n, n[1])));
            let right = cross(up, n);
            let o = [0.0, 0.0, c];
            let q: Vec<V3> = p.iter().map(|q| { let d = sub(*q, o); [dot(d, right), dot(d, up), dot(d, n)] }).collect();
            let [cx, cy, k] = fit3(q.iter().zip(&keep).filter(|k| *k.1).map(|(q, _)| ([2.0 * q[0], 2.0 * q[1], 1.0], q[0] * q[0] + q[1] * q[1])))?;
            let r = (k + cx * cx + cy * cy).max(0.0).sqrt();
            let e: Vec<f64> = q.iter().map(|q| q[2].hypot((q[0] - cx).hypot(q[1] - cy) - r)).collect();
            let far = (median(e.clone())? * 2.5).max(0.004);
            let on: Vec<bool> = e.iter().map(|&e| e <= far).collect();
            let world = |v: V3| add(add(scale(rim.right, v[0]), scale(rim.up, v[1])), scale(rim.axis, v[2]));
            let hub = add(o, add(scale(right, cx), scale(up, cy)));
            ring = Some(Ring { hub: add(rim.hub, world(hub)), axes: [world(right), world(up), world(n)], r, kept: on.iter().filter(|k| **k).count() as f64 / on.len() as f64 });
            if on == keep || on.iter().filter(|k| **k).count() < 8 {
                break;
            }
            keep = on;
        }
        // a wheel a person can hold, seen from the seat
        ring.filter(|g| (0.08..0.28).contains(&g.r) && g.kept > 0.5 && dot(g.axes[2], rim.axis) > 0.8)
    }

    /// The clock angle of a hand on this ring, and how far it is off it,
    /// outwards and towards the driver.
    pub fn held(&self, hand: &M4, side: usize) -> (f64, f64, f64) {
        let d = sub(grip(hand, side), self.hub);
        let [x, y, h] = self.axes.map(|a| dot(d, a));
        (x.atan2(y), x.hypot(y) - self.r, h)
    }

    /// Where a hand rests, by its matrix with the wheel straight.
    pub fn rest(&self, hand: &M4, side: usize, rim: &Rim) -> Option<Rest> {
        let (clock, away, h) = self.held(hand, side);
        Some(Rest { cut: rim.cut(clock)?, away, h })
    }

    /// A hand that holds this ring, on `rim` instead: the same clock angle,
    /// the same way round the rim, and as far off it as the clip has it (a
    /// hand on its way to another place). `turn` is the wheel's, clockwise.
    pub fn onto(&self, hand: &M4, side: usize, rim: &Rim, turn: f64, rest: &Rest) -> M4 {
        let g = grip(hand, side);
        let (clock, away, h) = self.held(hand, side);
        let (r, ch) = rim.hold(clock, turn, rest.cut);
        // straight ahead both hands hold the wheel, whatever the clip has
        let k = 1.0 - ease(turn.abs() / std::f64::consts::FRAC_PI_2);
        let less = |x: f64, by: f64| if x * by > 0.0 { x.signum() * (x.abs() - by.abs()).max(0.0) } else { x };
        let (away, h) = (less(away, rest.away * k), less(h, rest.h * k));
        // and so does one as near as clips are true to their own wheel
        let k = ease((away.hypot(h) - 0.01) / 0.02);
        let to = add(add(rim.hub, scale(rim.out(clock), r + away * k)), scale(rim.axis, ch + h * k));
        let across = |v: V3| {
            let q = self.axes.map(|a| dot(v, a));
            add(add(scale(rim.right, q[0]), scale(rim.up, q[1])), scale(rim.axis, q[2]))
        };
        let mut m = *hand;
        for i in 0..3 {
            m[i * 4..i * 4 + 3].copy_from_slice(&across([hand[i * 4], hand[i * 4 + 1], hand[i * 4 + 2]]));
        }
        let t = add(to, across(sub([hand[12], hand[13], hand[14]], g)));
        m[12..15].copy_from_slice(&t);
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tube bent to a circle about the z axis of `node`, `gap` (clock
    /// angles) left open, with one spoke across.
    fn wheel(node: &M4, r: f64, tube: f64, gap: Option<(f64, f64)>) -> Vec<[V3; 3]> {
        let p = |i: usize, k: usize| {
            let (a, b) = (i as f64 / 90.0 * std::f64::consts::TAU, k as f64 / 12.0 * std::f64::consts::TAU);
            let q = r + tube * b.cos();
            frame::xform(node, [q * a.sin(), q * a.cos(), tube * b.sin()])
        };
        let mut t = Vec::new();
        for i in 0..90 {
            let a = i as f64 / 90.0 * std::f64::consts::TAU;
            if gap.is_some_and(|g| a > g.0 && a < g.1) {
                continue;
            }
            for k in 0..12 {
                let q = [p(i, k), p(i + 1, k), p(i + 1, k + 1), p(i, k + 1)];
                t.extend([[q[0], q[1], q[2]], [q[0], q[2], q[3]]]);
            }
        }
        let q = [[-r, -0.02, 0.0], [r, -0.02, 0.0], [r, 0.02, 0.0], [-r, 0.02, 0.0]].map(|v| frame::xform(node, v));
        t.extend([[q[0], q[1], q[2]], [q[0], q[2], q[3]]]);
        t
    }

    fn tilted() -> M4 {
        // a wheel leaning back by 20 degrees, half a metre up on the left
        let (s, c) = 20f64.to_radians().sin_cos();
        [1.0, 0.0, 0.0, 0.0, 0.0, c, s, 0.0, 0.0, -s, c, 0.0, 0.35, 0.7, 0.3, 1.0]
    }

    #[test]
    fn a_rim_is_measured() {
        let rim = Rim::of(&tilted(), &wheel(&tilted(), 0.17, 0.015, None)).unwrap();
        assert!((rim.radius().0 - 0.17).abs() < 0.001 && rim.radius().1 < 0.001, "{:?}", rim.radius());
        // three and nine o'clock run into the spoke and count all the same
        for k in 0..CUTS {
            let c = rim.cuts[k].unwrap();
            assert!((c.half_r - 0.015).abs() < 0.001 && (c.half_h - 0.015).abs() < 0.001 && c.h.abs() < 0.001, "{k} {c:?}");
        }
        assert!(rim.axis[2] < -0.9 && rim.up[1] > 0.9 && rim.right[0] < -0.99);
        assert!(rim.off(rim.at(1.0).unwrap(), 0.3) < 0.002);
    }

    #[test]
    fn a_clip_of_another_wheel_is_moved_onto_the_rim() {
        let rim = Rim::of(&tilted(), &wheel(&tilted(), 0.15, 0.015, Some((-0.1, 0.7)))).unwrap();
        // hands round a flatter, bigger wheel 9 cm higher, held at ten to
        // three; for a third of the turn they are off the wheel
        let other = Ring { hub: [0.37, 0.8, 0.25], axes: [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]], r: 0.19, kept: 1.0 };
        let hand = |clock: f64, lift: f64, side: usize| {
            let mut m = frame::I4;
            let at = add(other.hub, add(scale([-clock.sin(), clock.cos(), 0.0], other.r), [0.0, 0.0, -lift]));
            m[12..15].copy_from_slice(&sub(at, GRIP[side]));
            m
        };
        let turns: Vec<f64> = (-30..=30).map(|k| k as f64 * 0.05).collect();
        let lift = |t: f64| if t > 1.0 { 0.08 * ((t - 1.0) * 6.0).sin().abs() } else { 0.0 };
        // (and the clip's left hand is 3 cm off its wheel straight ahead)
        let slack = |t: f64, side: usize| if side == 0 { 0.03 * (1.0 - t.abs() * 5.0).max(0.0) } else { 0.0 };
        let hands: Vec<[M4; 2]> = turns.iter().map(|&t| [hand(t - 1.4, lift(t) + slack(t, 0), 0), hand(t + 1.4, lift(t), 1)]).collect();
        let points: Vec<V3> = hands.iter().flat_map(|h| [grip(&h[0], 0), grip(&h[1], 1)]).collect();
        let ring = Ring::of(&points, &rim).unwrap();
        assert!(len(sub(ring.hub, other.hub)) < 0.002 && (ring.r - 0.19).abs() < 0.002, "{ring:?}");
        assert!(rim.off(grip(&hands[30][0], 0), 0.0) > 0.05);
        let rest = ring.rest(&hands[30][0], 0, &rim).unwrap();
        assert!((rest.h.abs() - 0.03).abs() < 0.002 && rim.off(grip(&ring.onto(&hands[30][0], 0, &rim, 0.0, &rest), 0), 0.0) < 0.002);
        for (t, h) in turns.iter().zip(&hands) {
            for side in 0..2 {
                let rest = ring.rest(&hands[30][side], side, &rim).unwrap();
                let g = grip(&ring.onto(&h[side], side, &rim, *t, &rest), side);
                // (a small lift is not kept, a big one is)
                assert!(lift(*t) - rim.off(g, *t) < if lift(*t) > 0.04 { 0.008 } else { 0.021 } && rim.off(g, *t) - lift(*t) < if t.abs() < 0.2 { 0.012 } else { 0.004 }, "{t} {side} {} {}", rim.off(g, *t), lift(*t));
            }
        }
    }

    #[test]
    fn hands_that_do_not_move_show_no_wheel() {
        let rim = Rim::of(&tilted(), &wheel(&tilted(), 0.17, 0.015, None)).unwrap();
        assert!(Ring::of(&[[0.5, 0.8, 0.2]; 40], &rim).is_none());
    }
}
