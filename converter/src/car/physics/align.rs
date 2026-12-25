//! Static wheel alignment: camber, toe and caster at rest, solved from the
//! hard points the way AC1 and EVO both hold the hub.
//!
//! - Both games build the hub as one rigid body at the wheel centre with the
//!   body's orientation and hold it with fixed-length rods (two per wishbone,
//!   the tie rod) and, for a strut, a slider along STRUT_CAR - STRUT_TYRE
//!   through the top mount (AC1 `Suspension::attach` / `SuspensionStrut`,
//!   EVO SuspensionWishboneCoil / SuspensionStrut). Points are the -x wheel's
//!   (x + inboard), less RIM_OFFSET on x in both. At the design point the hub
//!   is square to the body: the hard points carry no camber or toe of their
//!   own there; they appear with travel (camber gain, bump steer).
//! - Camber = STATIC_CAMBER (a fixed lean of the wheel on the hub, AC1
//!   `getHubWorldMatrix`, EVO the tyre's camber on the hub) + the hub's lean.
//! - Toe: the tie rod's body end moves along x. AC1 (`setSteerLengthOffset`)
//!   moves it by sign(hub x) TOE_OUT; EVO (20260907 FUN_1424360e0 /
//!   FUN_14241cea0) by sign(hub x) sign(tie rod's hub z) toe_out_linear. So
//!   EVO's + is toe-out on every axle, AC1's only where the steering arm is
//!   ahead of the axis: toe_out_linear = TOE_OUT x sign(WBTYRE_STEER z) at the
//!   same pose (ks_mazda_miata's rear TOE_OUT +0.00007 is toe-in; stock
//!   mx5_na's rear setup toe_out_linear -0.00037 is toe-in too).
//! - The setup's `camber` / `toe` (TyreAlignment f2 / f3) are the alignment
//!   AT REST, the targets the setup screen solves `static_camber` /
//!   `toe_out_linear` (f5 / f6) for.
//!   Checked here against the game's own solves: stock mx5_na's two setups
//!   (ride 165 / 170 and 135 / 140 mm) give -0.31 / -0.90 deg and -0.05 /
//!   +0.12 deg from their f5 / f6 on one rest pose each, against the files'
//!   -0.30 / -0.90 and -0.05 / +0.12 (test `mx5_na_setups_resolve`).
//! - The setup's `caster` (f4, m) is written over the front's top point z
//!   (double wishbone WBTYRE_TOP, strut STRUT_CAR) by the setup apply
//!   (20260907 FUN_142231810), read whether the file has it or not: a setup
//!   without it moves the top ball to z = 0 (mx5 caster 4.4 -> ~1 deg).
//! - AC1's rest: the corner spring (k + progressive) on travel = hub height
//!   + ROD_LENGTH (a strut: strut compression + ROD_LENGTH, along the strut),
//!   packers past PACKER_RANGE, bump stops, and the heave spring of
//!   all-wishbone cars, against the static spring load; no aero.

use crate::source::Geometry;

type V3 = [f64; 3];
type M3 = [[f64; 3]; 3];

pub(crate) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(crate) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub(crate) fn len(a: V3) -> f64 {
    dot(a, a).sqrt()
}

/// The rotation of a scaled axis (Rodrigues).
fn rot(w: V3) -> M3 {
    let th = len(w);
    if th < 1e-15 {
        return [[1.0, -w[2], w[1]], [w[2], 1.0, -w[0]], [-w[1], w[0], 1.0]];
    }
    let k = [w[0] / th, w[1] / th, w[2] / th];
    let (s, c) = th.sin_cos();
    let v = 1.0 - c;
    [
        [c + k[0] * k[0] * v, k[0] * k[1] * v - k[2] * s, k[0] * k[2] * v + k[1] * s],
        [k[1] * k[0] * v + k[2] * s, c + k[1] * k[1] * v, k[1] * k[2] * v - k[0] * s],
        [k[2] * k[0] * v - k[1] * s, k[2] * k[1] * v + k[0] * s, c + k[2] * k[2] * v],
    ]
}

fn mul(r: &M3, p: V3) -> V3 {
    [dot(r[0], p), dot(r[1], p), dot(r[2], p)]
}

/// The hub's pose: rotation and wheel-centre position (body frame, from
/// the design wheel centre).
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    r: M3,
    t: V3,
}

impl Pose {
    fn of(u: &[f64; 6]) -> Pose {
        Pose { r: rot([u[0], u[1], u[2]]), t: [u[3], u[4], u[5]] }
    }
    pub fn at(&self, p: V3) -> V3 {
        add(mul(&self.r, p), self.t)
    }
    /// The hub's lean, degrees (- = top inboard), without static camber.
    pub fn camber(&self) -> f64 {
        -(self.r[0][1].clamp(-1.0, 1.0)).asin().to_degrees()
    }
    /// The hub's heading, degrees (+ = toe-in).
    pub fn toe(&self) -> f64 {
        self.r[0][2].atan2(self.r[2][2]).to_degrees()
    }
}

/// One wheel's linkage (the -x wheel's points, rim offset applied).
#[derive(Clone, Debug)]
pub struct Kin {
    rods: Vec<(V3, V3)>,
    /// the tie rod (its body end moves with toe)
    tie: usize,
    /// strut: (top mount on the body, the strut's point on the hub)
    slider: Option<(V3, V3)>,
    /// steering axis: upper point (body for a strut, hub for a wishbone), lower hub point
    axis: (V3, V3),
    /// sign of the tie rod's hub point z (EVO's toe sign)
    pub steer_sign: f64,
}

impl Kin {
    /// Double wishbone or strut points (`source::Geometry` order) less the
    /// rim offset on x; None for the other layouts.
    pub fn new(g: &Geometry, rim_offset: f64) -> Option<Kin> {
        let m = |p: V3| [p[0] - rim_offset, p[1], p[2]];
        let k = match g {
            Geometry::DoubleWishbone(p) => {
                let p = p.map(m);
                Kin { rods: vec![(p[0], p[4]), (p[1], p[4]), (p[2], p[5]), (p[3], p[5]), (p[6], p[7])], tie: 4, slider: None, axis: (p[4], p[5]), steer_sign: if p[7][2] < 0.0 { -1.0 } else { 1.0 } }
            }
            Geometry::Strut(p) => {
                let p = p.map(m);
                if len(sub(p[0], p[1])) < 1e-6 {
                    return None;
                }
                Kin { rods: vec![(p[2], p[4]), (p[3], p[4]), (p[5], p[6])], tie: 2, slider: Some((p[0], p[1])), axis: (p[0], p[4]), steer_sign: if p[6][2] < 0.0 { -1.0 } else { 1.0 } }
            }
            _ => return None,
        };
        Some(k)
    }

    fn residual(&self, u: &[f64; 6], y: f64, rack: f64, out: &mut Vec<f64>) {
        out.clear();
        let p = Pose::of(u);
        for (i, &(b, h)) in self.rods.iter().enumerate() {
            let l0 = len(sub(b, h));
            let b = if i == self.tie { [b[0] + rack, b[1], b[2]] } else { b };
            out.push(len(sub(p.at(h), b)) - l0);
        }
        if let Some((top, s)) = self.slider {
            let d = sub(s, top);
            let a = mul(&p.r, [d[0] / len(d), d[1] / len(d), d[2] / len(d)]);
            out.extend(cross(a, sub(top, p.at(s))));
        }
        out.push(u[4] - y);
    }

    /// The hub's pose with the wheel centre `y` m above its design height
    /// and the tie rod's body end `rack` m along x (Gauss-Newton from `u`,
    /// which takes the solution).
    pub fn pose(&self, y: f64, rack: f64, u: &mut [f64; 6]) -> Option<Pose> {
        let (mut r, mut rp, mut rm) = (Vec::new(), Vec::new(), Vec::new());
        let mut x = *u;
        for _ in 0..40 {
            self.residual(&x, y, rack, &mut r);
            if r.iter().map(|v| v * v).sum::<f64>() < 1e-26 {
                break;
            }
            let mut a = [[0.0f64; 6]; 6];
            let mut g = [0.0f64; 6];
            let mut j = vec![[0.0f64; 6]; r.len()];
            for c in 0..6 {
                let h = 1e-7;
                let (mut xp, mut xm) = (x, x);
                xp[c] += h;
                xm[c] -= h;
                self.residual(&xp, y, rack, &mut rp);
                self.residual(&xm, y, rack, &mut rm);
                for i in 0..r.len() {
                    j[i][c] = (rp[i] - rm[i]) / (2.0 * h);
                }
            }
            for i in 0..r.len() {
                for c in 0..6 {
                    g[c] += j[i][c] * r[i];
                    for d in 0..6 {
                        a[c][d] += j[i][c] * j[i][d];
                    }
                }
            }
            for (c, row) in a.iter_mut().enumerate() {
                row[c] += 1e-12;
            }
            let d = solve6(a, g)?;
            for c in 0..6 {
                x[c] -= d[c];
            }
        }
        self.residual(&x, y, rack, &mut r);
        if r.iter().map(|v| v * v).sum::<f64>() > 1e-16 || x.iter().any(|v| !v.is_finite()) {
            return None;
        }
        *u = x;
        Some(Pose::of(&x))
    }

    /// Caster and kingpin inclination (degrees, + = top rearward / inboard)
    /// of the steering axis at a pose.
    pub fn axis_angles(&self, p: &Pose) -> (f64, f64) {
        let top = if self.slider.is_some() { self.axis.0 } else { p.at(self.axis.0) };
        let d = sub(top, p.at(self.axis.1));
        ((-d[2]).atan2(d[1]).to_degrees(), d[0].atan2(d[1]).to_degrees())
    }

    /// The spring's travel measure of a pose, m (+ = compressed): the hub's
    /// height for a wishbone, the strut's shortening for a strut.
    fn spring_travel(&self, p: &Pose, y: f64) -> f64 {
        match self.slider {
            Some((top, s)) => len(sub(top, s)) - len(sub(top, p.at(s))),
            None => y,
        }
    }
}

fn solve6(mut a: [[f64; 6]; 6], mut b: [f64; 6]) -> Option<[f64; 6]> {
    for c in 0..6 {
        let p = (c..6).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[p][c].abs() < 1e-300 {
            return None;
        }
        a.swap(c, p);
        b.swap(c, p);
        for i in c + 1..6 {
            let f = a[i][c] / a[c][c];
            for k in c..6 {
                a[i][k] -= f * a[c][k];
            }
            b[i] -= f * b[c];
        }
    }
    let mut x = [0.0; 6];
    for c in (0..6).rev() {
        let s: f64 = (c + 1..6).map(|k| a[c][k] * x[k]).sum();
        x[c] = (b[c] - s) / a[c][c];
    }
    Some(x)
}

/// AC1's spring side of one corner (suspensions.ini [FRONT] / [REAR], the
/// [HEAVE_*] spring of an all-wishbone car).
#[derive(Clone, Debug, Default)]
pub struct Ac1Springs {
    pub k: f64,
    pub progressive: f64,
    pub rod: f64,
    pub packer_range: f64,
    pub bump_rate: f64,
    pub bump_progressive: f64,
    /// bump stops on the hub height (BUMPSTOP_UP, -BUMPSTOP_DN), 0 = none
    pub bump_up: f64,
    pub bump_dn: f64,
    /// heave: k, progressive, packer range, packer rate, stops up / down
    pub heave: Option<[f64; 6]>,
}

impl Ac1Springs {
    /// The vertical force at the wheel (N) with the hub `y` above design,
    /// the spring compressed `t` (its own measure) and `mr` = dt / dy.
    fn force(&self, y: f64, t: f64, mr: f64) -> f64 {
        let tr = t + self.rod;
        let mut f = (tr * self.progressive + self.k) * tr;
        if self.packer_range != 0.0 && tr > self.packer_range {
            let d = tr - self.packer_range;
            f += (d * self.bump_progressive + self.bump_rate) * d;
        }
        let mut f = f.max(0.0) * mr;
        if let Some([k, pk, packer, rate, up, dn]) = self.heave {
            // AC1 HeaveSpring::step: travel = hub height + the corners' rod
            let th = y + self.rod;
            f += (th * pk + k) * th + if packer != 0.0 && th > packer { (th - packer) * rate } else { 0.0 };
            if up != 0.0 && y > up {
                f += (y - up) * 500000.0;
            }
            if dn != 0.0 && y < dn {
                f += (y - dn) * 500000.0;
            }
        }
        for (stop, past) in [(self.bump_up, y > self.bump_up), (self.bump_dn, y < self.bump_dn)] {
            if stop != 0.0 && past {
                let d = y - stop;
                f += (d * self.bump_progressive + self.bump_rate) * d;
            }
        }
        f
    }
}

/// The spring's travel (its own measure, m) and motion ratio dt / dy with
/// the hub `y` above design: a strut's shortening along the strut, else
/// the hub height itself (ratio 1; also with no linkage, an AC1 [AXLE] or
/// multi-link whose spring sits on the hub height).
pub fn spring_at(kin: Option<&Kin>, y: f64, rack: f64, u: &mut [f64; 6]) -> Option<(f64, f64)> {
    let Some(kin) = kin.filter(|k| k.slider.is_some()) else { return Some((y, 1.0)) };
    let h = 1e-4;
    let mut t = [0.0; 3];
    for (k, dy) in [-h, 0.0, h].into_iter().enumerate() {
        let mut v = *u;
        let p = kin.pose(y + dy, rack, &mut v)?;
        t[k] = kin.spring_travel(&p, y + dy);
        if dy == 0.0 {
            *u = v;
        }
    }
    Some((t[1], (t[2] - t[0]) / (2.0 * h)))
}

/// AC1's rest: the hub height over design (m) where the springs carry
/// `load` (N, the corner's static spring load): the nearest such height to
/// the design point; None when none within 0.2 m (that the linkage reaches)
/// does. Without a linkage the spring is on the hub height.
pub fn ac1_rest(kin: Option<&Kin>, s: &Ac1Springs, load: f64, rack: f64) -> Option<f64> {
    // the springs' force less the load at hub height y (u: the pose guess)
    let excess = |y: f64, u: &mut [f64; 6]| -> Option<f64> {
        let (t, mr) = spring_at(kin, y, rack, u)?;
        Some(s.force(y, t, mr) - load)
    };
    // walk from the design point toward the load in 5 mm steps to the first
    // sign change (far out a strut's arm can fold over and the force turn
    // back), then bisect
    let mut u = [0.0; 6];
    let e0 = excess(0.0, &mut u)?;
    let dir = if e0 > 0.0 { -1.0 } else { 1.0 };
    let (mut lo, mut hi) = (0.0, 0.0);
    let mut found = false;
    for i in 1..=40 {
        let y = dir * 0.005 * i as f64;
        let e = excess(y, &mut u)?;
        if (e > 0.0) != (e0 > 0.0) {
            (lo, hi) = if dir > 0.0 { (y - 0.005, y) } else { (y, y + 0.005) };
            found = true;
            break;
        }
    }
    if !found {
        return None;
    }
    for _ in 0..60 {
        let m = 0.5 * (lo + hi);
        if excess(m, &mut u)? > 0.0 {
            hi = m;
        } else {
            lo = m;
        }
    }
    Some(0.5 * (lo + hi))
}

/// One axle's alignment (degrees unless noted).
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct Alignment {
    /// AC1's camber / toe at its rest: the setup's targets (f2 / f3)
    pub camber: f64,
    pub toe: f64,
    /// what puts them on the converted car at its rest: setup f5 / f6
    /// (and CarData's basic data); toe_out_linear in m, EVO's sign
    pub static_camber: f64,
    pub toe_out_linear: f64,
    /// steering axis at AC1's rest
    pub caster: f64,
    pub kpi: f64,
    /// hub height over design at rest, m: AC1's and the converted car's
    pub rest_ac1: f64,
    pub rest_ours: f64,
}

/// The alignment of a wheel with AC1's STATIC_CAMBER / TOE_OUT resting at
/// `y_ac1`, carried to the converted car resting at `y_ours`.
pub fn carry(kin: &Kin, static_camber: f64, toe_out: f64, y_ac1: f64, y_ours: f64) -> Option<Alignment> {
    let mut u = [0.0; 6];
    // AC1 moves the -x wheel's rod end by -TOE_OUT
    let ac1 = kin.pose(y_ac1, -toe_out, &mut u)?;
    let (camber, toe) = (static_camber + ac1.camber(), ac1.toe());
    let (caster, kpi) = kin.axis_angles(&ac1);
    // the rack that gives AC1's toe at our rest (toe is near linear in it)
    let mut rack = -toe_out;
    let mut p = kin.pose(y_ours, rack, &mut u)?;
    for _ in 0..8 {
        let err = p.toe() - toe;
        if err.abs() < 1e-7 {
            break;
        }
        let h = 1e-5;
        let mut v = u;
        let slope = (kin.pose(y_ours, rack + h, &mut v)?.toe() - p.toe()) / h;
        if slope.abs() < 1e-9 {
            break;
        }
        rack -= err / slope;
        p = kin.pose(y_ours, rack, &mut u)?;
    }
    Some(Alignment {
        camber,
        toe,
        static_camber: camber - p.camber(),
        // EVO moves the -x wheel's rod end by -sign(z) toe_out_linear
        toe_out_linear: -rack * kin.steer_sign,
        caster,
        kpi,
        rest_ac1: y_ac1,
        rest_ours: y_ours,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    /// Stock ks_mazda_mx5_na (its CarData points, the setup's caster z on
    /// the front top ball, rim offset 0.045): each setup's f5 / f6 resolve
    /// to its f2 / f3 on ONE rest height per axle, and the 30 mm lower
    /// setup's at that height + 30 mm.
    #[test]
    fn mx5_na_setups_resolve() {
        let front = Geometry::DoubleWishbone([
            [0.39155, 0.08791, 0.09822], [0.40073, 0.06834, -0.11636], [0.43256, -0.09858, -0.01857], [0.43256, -0.09858, -0.35385],
            [0.12921, 0.12008, -0.01556], [0.08764, -0.09195, 0.00361], [0.43253, -0.083015, 0.11588], [0.06407, -0.07123, 0.10616],
        ]);
        let rear = Geometry::DoubleWishbone([
            [0.364486, 0.113219, 0.122937], [0.364486, 0.113219, -0.049422], [0.499486, -0.068281, 0.160305], [0.499486, -0.068281, -0.160159],
            [0.151872, 0.12007, 0.036855], [0.136869, -0.099061, 0.0], [0.499486, -0.068281, -0.160159], [0.136869, -0.098061, -0.160159],
        ]);
        // (geometry, f2, f3, stock f5 / f6, 30 mm lower f5 / f6)
        for (g, f2, f3, a, b) in [(front, -0.3, -0.05, (-0.208615, 9.65e-5), (0.944284, 1.64577e-4)), (rear, -0.9, 0.12, (-0.340885, -3.70667e-4), (0.941585, -4.27663e-4))] {
            let k = Kin::new(&g, 0.045).unwrap();
            let rack = |lin: f64| -k.steer_sign * lin;
            // the rest height whose camber is f2 with the stock f5
            let (mut lo, mut hi) = (-0.05, 0.08);
            for _ in 0..60 {
                let m = 0.5 * (lo + hi);
                let c = a.0 + k.pose(m, rack(a.1), &mut [0.0; 6]).unwrap().camber();
                if c > f2 { lo = m } else { hi = m }
            }
            let y = 0.5 * (lo + hi);
            let p = k.pose(y, rack(a.1), &mut [0.0; 6]).unwrap();
            assert!(close(p.toe(), f3, 0.003), "toe {} for {f3}", p.toe());
            let q = k.pose(y + 0.03, rack(b.1), &mut [0.0; 6]).unwrap();
            assert!(close(b.0 + q.camber(), f2, 0.012), "lower camber {} for {f2}", b.0 + q.camber());
            assert!(close(q.toe(), f3, 0.003), "lower toe {} for {f3}", q.toe());
        }
    }

    /// AC1 ks_mazda_miata's own points (suspensions.ini): camber gain and
    /// toe at rest, and the carry to a different rest height.
    #[test]
    fn miata_carry() {
        let rear = Geometry::DoubleWishbone([
            [0.364486, 0.113219, 0.122937], [0.364486, 0.113219, -0.049422], [0.499486, -0.068281, 0.160305], [0.499486, -0.068281, -0.160159],
            [0.151872, 0.120070, 0.036855], [0.136869, -0.099061, 0.0], [0.499486, -0.068281, -0.160159], [0.136869, -0.098061, -0.160159],
        ]);
        let k = Kin::new(&rear, 0.045).unwrap();
        assert_eq!(k.steer_sign, -1.0);
        // bump gains negative camber (about -1.07 deg at +30 mm)
        let c30 = k.pose(0.03, 0.0, &mut [0.0; 6]).unwrap().camber();
        assert!(close(c30, -1.07, 0.03), "{c30}");
        // TOE_OUT +0.00007 behind the axle is toe-in in AC1 (about +0.025)
        let same = carry(&k, -1.1, 0.00007, 0.0, 0.0).unwrap();
        assert!(close(same.toe, 0.025, 0.005) && same.toe > 0.0, "{}", same.toe);
        // (the toe offset itself leans the hub a little)
        assert!(close(same.camber, -1.1, 0.01) && close(same.static_camber, -1.1, 1e-9));
        // EVO's toe_out_linear for it is negative (toe-in) and the same size
        assert!(close(same.toe_out_linear, -0.00007, 1e-9), "{}", same.toe_out_linear);
        // resting 20 mm lower than AC1: static camber and rack take up the gain
        let low = carry(&k, -1.1, 0.00007, 0.0, 0.02).unwrap();
        let mut u = [0.0; 6];
        let p = k.pose(0.02, -k.steer_sign * low.toe_out_linear, &mut u).unwrap();
        assert!(close(low.static_camber + p.camber(), same.camber, 1e-9) && close(p.toe(), same.toe, 1e-5));
        assert!(low.static_camber > -0.6, "{}", low.static_camber);
        // caster of the rear upright (top ahead of the bottom: negative)
        assert!(same.caster < -9.0 && same.caster > -10.0, "{}", same.caster);
    }

    /// AC1 ks_toyota_ae86's front strut (suspensions.ini VERSION 4, RIM_OFFSET
    /// 0.098): the slider closes and the rest solve finds AC1's
    /// equilibrium (44.3 mm, the scipy prototype's), the spring along the
    /// leaning strut.
    #[test]
    fn ae86_strut_rest() {
        // STRUT_CAR, STRUT_TYRE, WBCAR_BOTTOM_FRONT / REAR, WBTYRE_BOTTOM, WBCAR_STEER, WBTYRE_STEER
        let g = Geometry::Strut([
            [0.177, 0.5262, -0.018], [0.135, -0.1238, 0.01125], [0.440, -0.0688, 0.425], [0.440, -0.0688, 0.0],
            [0.135, -0.1238, 0.01125], [0.440, -0.0688, -0.100], [0.135, -0.1238, -0.100],
        ]);
        let k = Kin::new(&g, 0.098).unwrap();
        assert_eq!(k.steer_sign, -1.0);
        // k 18000, ROD_LENGTH 0.08, PACKER_RANGE 0.18, BUMP_STOP_RATE 30000, BUMPSTOP_UP / DN 0.1 / 0.045
        let s = Ac1Springs { k: 18000.0, rod: 0.08, packer_range: 0.18, bump_rate: 30000.0, bump_up: 0.1, bump_dn: -0.045, ..Default::default() };
        // the spring load: (995 kg + 30 l of fuel) x 0.53 / 2 less the 46 kg hub
        let y = ac1_rest(Some(&k), &s, 2194.27, -0.0001).unwrap();
        assert!(close(y, 0.0443, 0.0005), "{y}");
        let p = k.pose(y, -0.0001, &mut [0.0; 6]).unwrap();
        let t = k.spring_travel(&p, y);
        assert!(t < y, "y {y} t {t}");
        // the steering axis (top mount to lower ball) at design
        let (caster, kpi) = k.axis_angles(&k.pose(0.0, 0.0, &mut [0.0; 6]).unwrap());
        assert!(close(caster, 2.58, 0.01) && close(kpi, 3.70, 0.01), "{caster} {kpi}");
        // TOE_OUT +0.0001 with the arm behind the axis: toe-in, and EVO's
        // toe_out_linear the opposite sign at the same pose
        let a = carry(&k, 0.65, 0.0001, y, y).unwrap();
        assert!(a.toe > 0.0 && close(a.toe_out_linear, -0.0001, 1e-9), "{} {}", a.toe, a.toe_out_linear);
        assert!(close(a.camber, -0.0625, 0.002), "{}", a.camber);
    }
}
