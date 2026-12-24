//! The racing line: the way round the layout and the smoothest path along
//! it, inside the road. The AI splines are made from it by src/track/ai.rs.

use super::project::Project;
use super::roads::{signed_len, Roads};
use super::v::{self, V3};

/// The middle of the layout's road with the room to both sides.
#[derive(Clone, Debug, Default)]
pub struct Path {
    pub pos: Vec<V3>,
    /// level, to the left
    pub left: Vec<V3>,
    pub half: Vec<f32>,
    pub s: Vec<f32>,
    pub closed: bool,
    pub length: f32,
    /// (road, runs with it) in order
    pub over: Vec<(usize, bool)>,
}

const STEP: f32 = 3.0;

/// The layout's road, evenly spaced; None without one.
pub fn path(p: &Project, roads: &Roads) -> Option<Path> {
    let first = match &p.layout.racing_line {
        Some(id) => roads.roads.iter().position(|r| r.id == *id)?,
        // none named: a loop if there is one, else the longest road
        None => (0..roads.roads.len()).filter(|&i| !roads.roads[i].pit).max_by(|&a, &b| {
            let k = |i: usize| (roads.roads[i].race as u32, roads.roads[i].closed as u32, roads.roads[i].length as u32);
            k(a).cmp(&k(b))
        })?,
    };
    let over = roads.route(first, p.layout.closed);
    let closed = roads.roads[first].closed || over.len() > 1;
    let mut raw: Vec<(V3, f32)> = Vec::new();
    for &(ri, with) in &over {
        let r = &roads.roads[ri];
        let mut l: Vec<(V3, f32)> = r.line.iter().map(|s| (s.pos, s.half)).collect();
        if !with {
            l.reverse();
        }
        for x in l {
            if raw.last().map_or(true, |q| v::flat(q.0, x.0) > 0.05) {
                raw.push(x);
            }
        }
    }
    if closed && raw.len() > 2 && v::flat(raw[0].0, raw[raw.len() - 1].0) < 0.05 {
        raw.pop();
    }
    if raw.len() < 4 {
        return None;
    }
    // evenly spaced
    let n = raw.len();
    let mut cum = vec![0.0f32];
    for i in 1..n + closed as usize {
        cum.push(cum[i - 1] + v::dist(raw[i - 1].0, raw[i % n].0));
    }
    let length = cum[cum.len() - 1];
    let m = (length / STEP).round().max(4.0) as usize;
    let count = if closed { m } else { m + 1 };
    let mut out = Path { closed, length, over, ..Default::default() };
    let mut k = 0;
    for i in 0..count {
        let d = length * i as f32 / m as f32;
        while k + 2 < cum.len() && cum[k + 1] < d {
            k += 1;
        }
        let t = ((d - cum[k]) / (cum[k + 1] - cum[k]).max(1e-6)).clamp(0.0, 1.0);
        let (a, b) = (raw[k], raw[(k + 1) % n]);
        out.pos.push(v::lerp3(a.0, b.0, t));
        out.half.push(v::lerp(a.1, b.1, t));
        out.s.push(d);
    }
    let c = out.pos.len();
    out.left = (0..c).map(|i| {
        let (a, b) = if closed { ((i + c - 1) % c, (i + 1) % c) } else { (i.saturating_sub(1), (i + 1).min(c - 1)) };
        v::left_of(v::sub(out.pos[b], out.pos[a]))
    }).collect();
    Some(out)
}

impl Path {
    /// The nearest point: (index, metres left of the middle).
    pub fn nearest(&self, p: V3) -> (usize, f32) {
        let i = (0..self.pos.len()).min_by(|&a, &b| v::flat(self.pos[a], p).total_cmp(&v::flat(self.pos[b], p))).unwrap_or(0);
        let d = v::sub(p, self.pos[i]);
        (i, d[0] * self.left[i][0] + d[2] * self.left[i][2])
    }
    pub fn fwd(&self, i: usize) -> V3 {
        let l = self.left[i];
        // left = up x forward, so forward = left x up
        [-l[2], 0.0, l[0]]
    }
    /// Start the path at another point (closed paths).
    pub fn rotate(&mut self, i: usize) {
        if !self.closed || i == 0 {
            return;
        }
        self.pos.rotate_left(i);
        self.left.rotate_left(i);
        self.half.rotate_left(i);
        let n = self.pos.len();
        self.s = (0..n).map(|k| self.length * k as f32 / n as f32).collect();
    }
    /// The longest straight: (from, to) distances; bends wider than
    /// `radius` count as straight.
    pub fn straight(&self, radius: f32) -> (f32, f32) {
        let n = self.pos.len();
        let ds = self.length / if self.closed { n } else { n - 1 } as f32;
        let bend = |i: usize| -> f32 {
            let w = 4;
            let g = |k: i64| -> V3 { self.left[if self.closed { k.rem_euclid(n as i64) as usize } else { k.clamp(0, n as i64 - 1) as usize }] };
            let (a, b) = (g(i as i64 - w), g(i as i64 + w));
            (a[0] * b[2] - a[2] * b[0]).clamp(-1.0, 1.0).asin().abs() / (2.0 * w as f32 * ds)
        };
        let ok: Vec<bool> = (0..n).map(|i| bend(i) < 1.0 / radius).collect();
        let (mut best, mut from) = ((0usize, 0usize), None::<usize>);
        let laps = if self.closed { 2 } else { 1 };
        for k in 0..=n * laps {
            let on = k < n * laps && ok[k % n];
            match (on, from) {
                (true, None) => from = Some(k),
                (false, Some(a)) => {
                    let l = (k - a).min(n);
                    if l > best.1 - best.0 {
                        best = (a, a + l);
                    }
                    from = None;
                }
                _ => {}
            }
        }
        (best.0 as f32 * ds, best.1 as f32 * ds)
    }
}

/// The line of least bending inside the road, `margin` metres from its
/// edges.
pub fn racing(p: &Path, margin: f32) -> Vec<V3> {
    let n = p.pos.len();
    let room: Vec<f32> = p.half.iter().map(|h| (h - margin).max(0.0)).collect();
    let mut o = vec![0.0f32; n];
    let g = |i: i64| -> usize { if p.closed { i.rem_euclid(n as i64) as usize } else { i.clamp(0, n as i64 - 1) as usize } };
    // from far apart to close together: each point moves so that the second
    // difference over `w` points on both sides shrinks
    for (w, rounds) in [(16i64, 250), (8, 500), (4, 700), (2, 500), (1, 120)] {
        for _ in 0..rounds {
            for i in 0..n {
                let k = i as i64;
                if !p.closed && (k < w || k + w >= n as i64) {
                    continue;
                }
                let at = |j: usize, off: f32| [p.pos[j][0] + p.left[j][0] * off, p.pos[j][2] + p.left[j][2] * off];
                let (a, b) = (g(k - w), g(k + w));
                let (pa, pb) = (at(a, o[a]), at(b, o[b]));
                let mid = [(pa[0] + pb[0]) * 0.5, (pa[1] + pb[1]) * 0.5];
                // least squares of the bend here and at both neighbours: the
                // plain middle flattens too much into the edges
                let (aa, bb) = (g(k - 2 * w), g(k + 2 * w));
                let (qa, qb) = (at(aa, o[aa]), at(bb, o[bb]));
                let t = [(4.0 * (pa[0] + pb[0]) - qa[0] - qb[0]) / 6.0, (4.0 * (pa[1] + pb[1]) - qa[1] - qb[1]) / 6.0];
                let t = if !p.closed && (k < 2 * w || k + 2 * w >= n as i64) { mid } else { t };
                let c = p.pos[i];
                let want = (t[0] - c[0]) * p.left[i][0] + (t[1] - c[2]) * p.left[i][2];
                let next = (o[i] + 0.7 * (want - o[i])).clamp(-room[i], room[i]);
                o[i] = next;
            }
        }
    }
    (0..n).map(|i| v::mad(p.pos[i], p.left[i], o[i])).collect()
}

/// Metres from distance `a` to `b` along a path, the short way.
pub fn between(p: &Path, a: f32, b: f32) -> f32 {
    signed_len(b - a, p.closed, p.length)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::project::{Node, Road};
    use crate::map::roads;

    #[test]
    fn line_cuts_the_bends() {
        // a stadium: two straights of 300 m, two half circles of 60 m
        let mut nodes = Vec::new();
        for i in 0..6 { nodes.push([60.0f32, 0.0, -150.0 + 60.0 * i as f32]); }
        for i in 1..8 { let a = i as f32 / 8.0 * std::f32::consts::PI; nodes.push([60.0 * a.cos(), 0.0, 150.0 + 60.0 * a.sin()]); }
        for i in 0..6 { nodes.push([-60.0f32, 0.0, 150.0 - 60.0 * i as f32]); }
        for i in 1..8 { let a = i as f32 / 8.0 * std::f32::consts::PI; nodes.push([-60.0 * a.cos(), 0.0, -150.0 - 60.0 * a.sin()]); }
        let r = Road { id: "r".into(), closed: true, nodes: nodes.iter().map(|p| Node { pos: *p, width: 12.0, ..Default::default() }).collect(), ..Default::default() };
        let p = Project { roads: vec![r], ..Default::default() };
        let rs = roads::build(&p);
        let c = path(&p, &rs).unwrap();
        assert!(c.closed && (c.length - 977.0).abs() < 12.0, "{}", c.length);
        let (a, b) = c.straight(400.0);
        assert!(b - a > 230.0 && b - a < 330.0, "{a} {b}");
        let l = racing(&c, 1.4);
        // inside at the middle of the bend, outside before it
        let at = |x: f32, z: f32| l.iter().map(|q| v::flat(*q, [x, 0.0, z])).fold(f32::INFINITY, f32::min);
        assert!(at(0.0, 150.0 + 55.4) < 2.2, "{}", at(0.0, 205.4));
        let worst = l.iter().map(|q| c.nearest(*q).1.abs()).fold(0.0, f32::max);
        assert!(worst < 4.75, "{worst}");
        // less bending in all than the middle of the road (in a half circle
        // the least-bent line runs along the inside for a while)
        let n = l.len();
        let bends = |l: &[V3]| -> Vec<f32> { (0..n).map(|i| { let (a, b, d) = (l[(i + n - 5) % n], l[i], l[(i + 5) % n]); let (u, w) = (v::sub(b, a), v::sub(d, b)); let x = (u[0] * w[2] - u[2] * w[0]) / (v::len(u) * v::len(w)); x.asin().abs() / v::len(u) }).collect() };
        let (own, mid) = (bends(&l), bends(&c.pos));
        assert!(own.iter().fold(0.0, |a: f32, b| a.max(*b)) < 1.0 / 54.0);
        let sum = |b: &[f32]| b.iter().map(|x| x * x).sum::<f32>();
        assert!(sum(&own) < 0.985 * sum(&mid), "{} {}", sum(&own), sum(&mid));
        // forward is left x up
        assert!((c.fwd(0)[0] * c.left[0][0] + c.fwd(0)[2] * c.left[0][2]).abs() < 1e-5);
        assert!(v::dot(c.fwd(3), v::sub(c.pos[4], c.pos[3])) > 0.0);
    }
}
