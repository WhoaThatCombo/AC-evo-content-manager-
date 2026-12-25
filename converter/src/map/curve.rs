//! The curve a road follows through its nodes (the track editor draws the
//! same one: this file uses nothing else of the crate).
//!
//! - A cubic spline through the node positions, x, y and z alike, with the
//!   curvature running on through every node: a car steers steadily through
//!   it. The parameter between two nodes grows with distance ^ 0.7, so
//!   uneven node spacing makes no loops. Open ends run out straight.
//! - A `tight` node splits the curve: each side ends there on its own, and
//!   the corner is cut by an arc that starts [`TIGHT_CUT`] road widths
//!   before the node.
//! - Width and bank change smoothly (3t2 - 2t3) from node to node.
//! - Stations: points along the curve, closer together in bends (a 25th of
//!   the radius, 0.6 to 2.5 m).

/// One node: position, full width (m), bank (degrees, left edge up), tight.
#[derive(Clone, Copy, Debug)]
pub struct Knot {
    pub pos: [f32; 3],
    pub width: f32,
    pub bank: f32,
    pub tight: bool,
}

/// One point of the finished road centre.
#[derive(Clone, Copy, Debug, Default)]
pub struct Station {
    pub pos: [f32; 3],
    /// distance from the start (m)
    pub s: f32,
    /// direction of travel (unit, with the slope)
    pub fwd: [f32; 3],
    /// level direction to the left (up x forward)
    pub left: [f32; 3],
    /// half the road's width
    pub half: f32,
    /// bank angle, radians, left edge up
    pub bank: f32,
    /// 1 / radius seen from above, positive in a left bend
    pub curv: f32,
    /// the node this station lies after (node + share of the way)
    pub node: f32,
}

pub const TIGHT_CUT: f32 = 1.1;
const MIN_STEP: f32 = 0.6;
const MAX_STEP: f32 = 2.5;

type P = [f64; 3];

fn d3(a: P, b: P) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Tangents of the C2 spline through `p` at parameters `h` (h[i] between
/// i and i + 1; closed: h[n - 1] back to 0).
fn tangents(p: &[P], h: &[f64], closed: bool) -> Vec<P> {
    let n = p.len();
    let mut m = vec![[0.0; 3]; n];
    if n < 2 {
        return m;
    }
    for (i, mi) in m.iter_mut().enumerate() {
        let (a, b) = if closed { ((i + n - 1) % n, (i + 1) % n) } else { (i.saturating_sub(1), (i + 1).min(n - 1)) };
        let w = if closed { h[a] + h[i] } else { (a..b).map(|k| h[k]).sum() };
        for k in 0..3 {
            mi[k] = (p[b][k] - p[a][k]) / w.max(1e-9);
        }
    }
    // the system is diagonally dominant: Gauss-Seidel settles quickly
    for _ in 0..80 {
        for i in 0..n {
            let next = if !closed && i == 0 {
                [0, 1, 2].map(|k| (3.0 * (p[1][k] - p[0][k]) / h[0] - m[1][k]) / 2.0)
            } else if !closed && i == n - 1 {
                [0, 1, 2].map(|k| (3.0 * (p[n - 1][k] - p[n - 2][k]) / h[n - 2] - m[n - 2][k]) / 2.0)
            } else {
                let (a, b) = ((i + n - 1) % n, (i + 1) % n);
                let (h0, h1) = (h[a], h[i]);
                [0, 1, 2].map(|k| (3.0 * (h1 / h0 * (p[i][k] - p[a][k]) + h0 / h1 * (p[b][k] - p[i][k])) - h1 * m[a][k] - h0 * m[b][k]) / (2.0 * (h0 + h1)))
            };
            m[i] = next;
        }
    }
    m
}

struct Fine {
    p: P,
    node: f64,
}

/// Dense points (about every 0.4 m) through a run of knots.
fn run(k: &[(usize, P)], closed: bool, total_nodes: usize) -> Vec<Fine> {
    let n = k.len();
    let p: Vec<P> = k.iter().map(|x| x.1).collect();
    let segs = if closed { n } else { n - 1 };
    let h: Vec<f64> = (0..segs).map(|i| d3(p[i], p[(i + 1) % n]).max(0.01).powf(0.7)).collect();
    let m = tangents(&p, &h, closed);
    let mut out = Vec::new();
    for i in 0..segs {
        let j = (i + 1) % n;
        let steps = (d3(p[i], p[j]) / 0.4).ceil().clamp(4.0, 20000.0) as usize;
        for s in 0..steps {
            let t = s as f64 / steps as f64;
            let (t2, t3) = (t * t, t * t * t);
            let (a, b, c, d) = (2.0 * t3 - 3.0 * t2 + 1.0, t3 - 2.0 * t2 + t, -2.0 * t3 + 3.0 * t2, t3 - t2);
            let q = [0, 1, 2].map(|x| a * p[i][x] + b * h[i] * m[i][x] + c * p[j][x] + d * h[i] * m[j][x]);
            out.push(Fine { p: q, node: k[i].0 as f64 + t });
        }
    }
    if !closed {
        // (the last knot of a closed road split at a tight node is node 0 again)
        let last = k[n - 1];
        out.push(Fine { p: last.1, node: if last.0 == 0 && n > 1 { total_nodes as f64 } else { last.0 as f64 } });
    }
    out
}

/// The stations of a road; empty with fewer than two usable nodes.
pub fn stations(knots: &[Knot], closed: bool) -> Vec<Station> {
    // nodes on top of each other are one
    let mut ks: Vec<(usize, Knot)> = Vec::new();
    for (i, k) in knots.iter().enumerate() {
        let same = ks.last().map_or(false, |l| d3(l.1.pos.map(f64::from), k.pos.map(f64::from)) < 0.05);
        if !same && k.pos.iter().all(|x| x.is_finite()) {
            ks.push((i, *k));
        }
    }
    if closed && ks.len() > 2 && d3(ks[0].1.pos.map(f64::from), ks[ks.len() - 1].1.pos.map(f64::from)) < 0.05 {
        ks.pop();
    }
    if ks.len() < 2 {
        return Vec::new();
    }
    let closed = closed && ks.len() > 2;
    let n = ks.len();
    let pos = |i: usize| (i, ks[i].1.pos.map(f64::from));
    let tights: Vec<usize> = (0..n).filter(|&i| ks[i].1.tight && (closed || (i > 0 && i < n - 1))).collect();
    let mut fine: Vec<Fine> = Vec::new();
    // positions in `fine` of the corners to cut: (index, node)
    let mut corners: Vec<(usize, usize)> = Vec::new();
    if tights.is_empty() {
        let all: Vec<(usize, P)> = (0..n).map(pos).collect();
        fine = run(&all, closed, n);
    } else {
        let first = if closed { tights[0] } else { 0 };
        let order: Vec<usize> = (0..n + closed as usize).map(|k| (first + k) % n).collect();
        let mut piece: Vec<(usize, P)> = Vec::new();
        for (k, &i) in order.iter().enumerate() {
            piece.push(pos(i));
            let end = k + 1 == order.len();
            if k > 0 && (end || ks[i].1.tight) {
                let mut f = run(&piece, false, n);
                if !end {
                    f.pop();
                }
                fine.extend(f);
                if !end {
                    corners.push((fine.len(), i));
                }
                piece = vec![pos(i)];
            }
        }
        if closed {
            // the closing point is the first one again; its corner is cut below
            fine.pop();
            corners.push((0, first));
        }
    }
    // ---- cut the tight corners
    for &(at, node) in &corners {
        let r = (ks[node].1.width as f64 * TIGHT_CUT as f64).max(3.0);
        let m = fine.len() as i64;
        let idx = |i: i64| -> usize { if closed { i.rem_euclid(m) as usize } else { i.clamp(0, m - 1) as usize } };
        let reach = |dir: i64| -> i64 {
            let (mut l, mut k) = (0.0, 0i64);
            while l < r && k < m / 3 {
                l += d3(fine[idx(at as i64 + dir * k)].p, fine[idx(at as i64 + dir * (k + 1))].p);
                k += 1;
            }
            k
        };
        let (b, f) = (reach(-1), reach(1));
        let (p0, p1, p2) = (fine[idx(at as i64 - b)].p, fine[idx(at as i64)].p, fine[idx(at as i64 + f)].p);
        let mut new = Vec::new();
        for k in -b..=f {
            let t = (k + b) as f64 / (b + f).max(1) as f64;
            new.push((idx(at as i64 + k), [0, 1, 2].map(|x| (1.0 - t) * (1.0 - t) * p0[x] + 2.0 * t * (1.0 - t) * p1[x] + t * t * p2[x])));
        }
        for (i, p) in new {
            fine[i].p = p;
        }
    }
    // ---- distances, headings and bends of the dense points
    let m = fine.len();
    if m < 2 {
        return Vec::new();
    }
    let mut s = vec![0.0f64; m + 1];
    for i in 0..m {
        s[i + 1] = s[i] + if i + 1 < m || closed { d3(fine[i].p, fine[(i + 1) % m].p) } else { 0.0 };
    }
    let total = if closed { s[m] } else { s[m - 1] };
    let at = |d: f64| -> (P, f64) {
        let d = if closed { d.rem_euclid(total) } else { d.clamp(0.0, total) };
        let i = s[..m].partition_point(|x| *x <= d).max(1) - 1;
        let j = if i + 1 < m { i + 1 } else if closed { 0 } else { i };
        let l = s[i + 1] - s[i];
        let t = if l > 1e-9 { (d - s[i]) / l } else { 0.0 };
        let nb = if j == 0 && closed { fine[i].node.floor() + 1.0 } else { fine[j].node };
        // (across a node the share jumps back to 0 of the next: still rising)
        let na = fine[i].node;
        let nd = if nb >= na { na + (nb - na) * t } else { na };
        ([0, 1, 2].map(|x| fine[i].p[x] + (fine[j].p[x] - fine[i].p[x]) * t), nd)
    };
    let bend = |d: f64, w: f64| -> f64 {
        let (a, b, c) = (at(d - w).0, at(d).0, at(d + w).0);
        let (u, v) = ([b[0] - a[0], b[2] - a[2]], [c[0] - b[0], c[2] - b[2]]);
        let (lu, lv) = ((u[0] * u[0] + u[1] * u[1]).sqrt(), (v[0] * v[0] + v[1] * v[1]).sqrt());
        if lu < 1e-6 || lv < 1e-6 {
            return 0.0;
        }
        // heading = atan2(x, z): it grows to the left (+x of a car looking along +z)
        let cr = u[1] * v[0] - u[0] * v[1];
        (cr / (lu * lv)).clamp(-1.0, 1.0).asin() / ((lu + lv) * 0.5)
    };
    // ---- stations
    let mut ds: Vec<f64> = Vec::new();
    let mut d = 0.0;
    while d < total - 1e-6 {
        ds.push(d);
        let k = (0..4).map(|q| bend(d + q as f64 * 1.0, 1.5).abs()).fold(0.0, f64::max);
        d += (0.04 / k.max(1e-6)).clamp(MIN_STEP as f64, MAX_STEP as f64);
    }
    // stretch the steps so the last one ends exactly at the end
    if d > total && !ds.is_empty() {
        let k = total / d;
        for x in &mut ds {
            *x *= k;
        }
    }
    if !closed {
        ds.push(total);
    }
    let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
    ds.iter().map(|&d| {
        let (p, node) = at(d);
        let (a, b) = (at(d - 0.5).0, at(d + 0.5).0);
        let f = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let l = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt().max(1e-9);
        let h = (f[0] * f[0] + f[2] * f[2]).sqrt().max(1e-9);
        let i = (node.floor().max(0.0) as usize).min(if closed { n * 2 } else { n - 1 });
        let (ka, kb) = (&ks[i % n].1, &ks[if closed { (i + 1) % n } else { (i + 1).min(n - 1) }].1);
        let t = smooth((node - node.floor()).clamp(0.0, 1.0));
        let mix = |a: f32, b: f32| a as f64 + (b as f64 - a as f64) * t;
        Station {
            pos: p.map(|x| x as f32),
            s: d as f32,
            fwd: [(f[0] / l) as f32, (f[1] / l) as f32, (f[2] / l) as f32],
            left: [(f[2] / h) as f32, 0.0, (-f[0] / h) as f32],
            half: (mix(ka.width, kb.width) * 0.5).max(0.5) as f32,
            bank: mix(ka.bank, kb.bank).to_radians().clamp(-0.7, 0.7) as f32,
            curv: bend(d, 2.0) as f32,
            node: ks[i % n].0 as f32 + (node - node.floor()) as f32,
        }
    }).collect()
}

/// A road over the ground of a track that is there already: along it, a few
/// centimetres over its highest spot across the road, leaning as it leans.
/// `air`: where (`Station::node`) the road is meant to be higher, a bridge;
/// there it is only kept from going under the ground. `ground`: its height
/// at a spot, no higher than a given one.
pub fn lay(l: &mut [Station], closed: bool, air: &dyn Fn(f32) -> bool, ground: &dyn Fn(f32, f32, f32) -> Option<f32>) {
    const OVER: f32 = 0.04;
    const WIDE: f32 = 5.0;
    let n = l.len();
    if n < 2 {
        return;
    }
    let at = |s: &Station, u: f32| ground(s.pos[0] + s.left[0] * u, s.pos[1] + 4.0, s.pos[2] + s.left[2] * u);
    let long = l[n - 1].s + if closed { (l[n - 1].s - l[n - 2].s).max(0.5) } else { 0.0 };
    // the stations up to `WIDE` metres away, round again on a loop
    let near: Vec<Vec<usize>> = (0..n).map(|i| {
        let mut v = vec![i];
        for dir in [1isize, -1] {
            let mut k = i as isize;
            loop {
                k += dir;
                if !closed && (k < 0 || k >= n as isize) {
                    break;
                }
                let j = k.rem_euclid(n as isize) as usize;
                let d = (l[j].s - l[i].s).abs();
                if j == i || d.min(long - d) > WIDE && closed || d > WIDE && !closed {
                    break;
                }
                v.push(j);
            }
        }
        v
    }).collect();
    let mean = |v: &[f32], i: usize| near[i].iter().map(|k| v[*k]).sum::<f32>() / near[i].len() as f32;
    // how it leans: as the point says, else as the ground does
    let lean: Vec<f32> = l.iter().map(|s| if s.bank.abs() > 1e-4 { s.bank } else {
        let h = s.half * 0.9;
        match (at(s, h), at(s, -h)) { (Some(a), Some(b)) => ((a - b) / (2.0 * h)).clamp(-0.12, 0.12).atan(), _ => 0.0 }
    }).collect();
    let lean: Vec<f32> = (0..n).map(|i| mean(&lean, i)).collect();
    let need: Vec<f32> = l.iter().zip(&lean).map(|(s, b)| {
        let y = [-1.0f32, -0.66, -0.33, 0.0, 0.33, 0.66, 1.0].iter().filter_map(|k| { let u = k * s.half; at(s, u).map(|y| y - u * b.sin()) }).fold(f32::NEG_INFINITY, f32::max);
        if y.is_finite() { y + OVER } else { s.pos[1] }
    }).collect();
    // the highest of the neighbours, then their mean: smooth, and nowhere
    // under what is needed
    let top: Vec<f32> = (0..n).map(|i| near[i].iter().map(|k| need[*k]).fold(f32::NEG_INFINITY, f32::max)).collect();
    for i in 0..n {
        let mut y = mean(&top, i);
        if !closed {
            // both ends come down onto what is there
            let d = (l[i].s - l[0].s).min(long - l[i].s);
            let k = (d / (2.0 * WIDE)).min(1.0);
            y = need[i] + (y - need[i]) * k * k * (3.0 - 2.0 * k);
        }
        l[i].pos[1] = if air(l[i].node) { l[i].pos[1].max(y) } else { y };
        l[i].bank = lean[i];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(x: f32, z: f32) -> Knot {
        Knot { pos: [x, 0.0, z], width: 8.0, bank: 0.0, tight: false }
    }

    #[test]
    fn goes_through_every_node_and_stays_smooth() {
        let ks = [k(0.0, 0.0), k(0.0, 100.0), k(60.0, 160.0), k(160.0, 160.0), k(200.0, 60.0)];
        let st = stations(&ks, false);
        for q in &ks {
            let d = st.iter().map(|s| ((s.pos[0] - q.pos[0]).powi(2) + (s.pos[2] - q.pos[2]).powi(2)).sqrt()).fold(f32::INFINITY, f32::min);
            assert!(d < 1.4, "{d}");
        }
        // no jump in the bend from station to station
        assert!(st.windows(2).skip(2).all(|w| (w[1].curv - w[0].curv).abs() < 0.004));
        assert!(st.windows(2).all(|w| w[1].s > w[0].s && w[1].node >= w[0].node));
        // a right-hand road (towards +x is LEFT when looking along +z)
        assert!(st.iter().map(|s| s.curv).fold(0.0, f32::max) > 0.005);
        assert!((st[0].left[0] - 1.0).abs() < 0.2);
    }

    #[test]
    fn closed_road_meets_itself() {
        let ks: Vec<Knot> = (0..8).map(|i| { let a = i as f32 * std::f32::consts::FRAC_PI_4; k(100.0 * a.sin(), 100.0 * a.cos()) }).collect();
        let st = stations(&ks, true);
        let (a, b) = (st[0], st[st.len() - 1]);
        let gap = ((a.pos[0] - b.pos[0]).powi(2) + (a.pos[2] - b.pos[2]).powi(2)).sqrt();
        assert!(gap < 2.6 && gap > 0.3, "{gap}");
        // a circle: the same bend everywhere
        assert!(st.iter().all(|s| (s.curv.abs() - 0.01).abs() < 0.0008), "{:?}", st.iter().map(|s| s.curv).fold(0.0, f32::max));
        assert!((st.last().unwrap().s + gap - 628.0).abs() < 3.0);
    }

    #[test]
    fn tight_corner_is_cut_not_swung() {
        let mut c = [k(0.0, 0.0), k(0.0, 50.0), k(50.0, 50.0)];
        c[1].tight = true;
        let st = stations(&c, false);
        // nothing swings out past the two straight legs
        assert!(st.iter().all(|s| s.pos[2] < 50.01 && s.pos[0] > -0.01));
        let near = st.iter().map(|s| (s.pos[0].powi(2) + (s.pos[2] - 50.0).powi(2)).sqrt()).fold(f32::INFINITY, f32::min);
        assert!(near > 1.0 && near < 6.0, "{near}");
        // closed square with four tight corners
        let mut q = vec![k(0.0, 0.0), k(0.0, 80.0), k(80.0, 80.0), k(80.0, 0.0)];
        q.iter_mut().for_each(|x| x.tight = true);
        let st = stations(&q, true);
        let len = st.last().unwrap().s;
        assert!(len > 280.0 && len < 320.0, "{len}");
        assert!(st.iter().all(|s| s.half == 4.0));
    }

    #[test]
    fn width_and_bank_follow_the_nodes() {
        let mut c = [k(0.0, 0.0), k(0.0, 100.0), k(0.0, 200.0)];
        c[1].width = 12.0;
        c[1].bank = 5.0;
        let st = stations(&c, false);
        let mid = st.iter().min_by(|a, b| (a.pos[2] - 100.0).abs().total_cmp(&(b.pos[2] - 100.0).abs())).unwrap();
        assert!((mid.half - 6.0).abs() < 0.05 && (mid.bank.to_degrees() - 5.0).abs() < 0.1);
        assert!((st.last().unwrap().pos[2] - 200.0).abs() < 1e-3);
        assert!(stations(&c[..1], false).is_empty());
    }

    #[test]
    fn a_road_is_laid_along_the_ground() {
        // waves 1 m high and 60 m long, and a hill side of 6 %
        let g = |x: f32, _: f32, z: f32| Some((z * std::f32::consts::TAU / 60.0).sin() + 0.06 * x);
        let mut st = stations(&[k(0.0, 0.0), k(0.0, 100.0), k(0.0, 200.0)], false);
        lay(&mut st, false, &|_| false, &g);
        for s in &st {
            for u in [-1.0f32, -0.5, 0.0, 0.5, 1.0] {
                let u = u * s.half;
                let (x, z) = (s.pos[0] + s.left[0] * u, s.pos[2] + s.left[2] * u);
                let over = s.pos[1] + u * s.bank.sin() - g(x, 0.0, z).unwrap();
                assert!(over > 0.0 && over < 0.75, "{over} at {z}");
            }
        }
        assert!((st[0].pos[1] - g(0.0, 0.0, 0.0).unwrap()).abs() < 0.1);
        // a bridge stays up
        let mut c = [k(0.0, 0.0), k(0.0, 100.0), k(0.0, 200.0)];
        c.iter_mut().for_each(|c| c.pos[1] = 9.0);
        let mut st = stations(&c, false);
        lay(&mut st, false, &|_| true, &g);
        assert!(st.iter().all(|s| (s.pos[1] - 9.0).abs() < 1e-3));
        // round and round
        let mut st = stations(&[k(0.0, 0.0), k(0.0, 90.0), k(90.0, 90.0), k(90.0, 0.0)], true);
        lay(&mut st, true, &|_| false, &g);
        assert!((st[0].pos[1] - st[st.len() - 1].pos[1]).abs() < 0.4);
    }
}
