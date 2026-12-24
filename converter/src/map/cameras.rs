//! The map's cameras: TV cameras beside the track and the slow shots shown
//! before a session.
//!
//! # Shots (the game's `camera_sequence_*` containers, 40 of them read)
//!
//! A shot is two entities of one name: a Spline (kinds `Spline`,
//! `camera_spline`; its nodes are relative to the entity) the camera moves
//! along, and a Camera (kinds `Camera`, `camera_sequence`), f50.f102
//! CameraData {f14 {f2 field of view, f21 depth-of-field settings}, f15 the
//! TV data every camera carries, f16 CamSeqData {f1 spline name, f2 speed,
//! f3 target (0 the car, 1 a point, 2 the camera's own direction), f4 the
//! point}}. The game's own shots move 8.4 m at 0.4 to 0.6 m/s. A camera looks
//! along its -Z.

use super::lines::Path;
use super::project::{Object, Project};
use super::v::{self, V3};
use crate::io::pb::{Msg, Val};
use crate::track::ai::Line;
use crate::track::ground::Ground;
use crate::track::scene::{euler_of, transform, v3, Entity, SceneBuilder};
use crate::track::tvcams::{self, Cam};

const DOF: &str = "content\\tracks\\common_assets\\camera_settings\\dof_fixedcam_generic.graphicsoverride";

/// The project's TV cameras by set, else a set laid out round the track.
pub fn tv(p: &Project, line: &Line, path: Option<&Path>, g: &Ground) -> Vec<(u32, Vec<Cam>)> {
    let objs: Vec<&Object> = p.of_kind("tv_camera").collect();
    if objs.is_empty() {
        return path.filter(|q| q.closed).map(|q| vec![(1, round(q, line, g))]).unwrap_or_default();
    }
    let mut sets: std::collections::BTreeMap<u32, Vec<(&Object, f32)>> = Default::default();
    for o in objs {
        let s = line.samples[line.nearest(o.pos).0].dist;
        sets.entry(o.f("set").unwrap_or(1.0).clamp(1.0, 2.0) as u32).or_default().push((o, s));
    }
    sets.into_iter().map(|(set, mut l)| {
        l.sort_by(|a, b| a.1.total_cmp(&b.1));
        let n = l.len();
        let len = line.length.max(1.0);
        // without `from` / `to` a camera has the car till halfway to the next
        let half = |i: usize| -> f32 {
            if n == 1 {
                return if line.closed { (l[0].1 + len / 2.0).rem_euclid(len) } else { len };
            }
            let (a, b) = (l[i].1, l[(i + 1) % n].1);
            if i + 1 == n && !line.closed { len } else { (a + (b - a).rem_euclid(len) / 2.0).rem_euclid(len) }
        };
        let cams = (0..n).map(|i| {
            let o = l[i].0;
            let from = o.f("from").unwrap_or_else(|| if i == 0 && !line.closed { 0.0 } else { half((i + n - 1) % n) });
            let to = o.f("to").unwrap_or_else(|| half(i));
            let (a, b) = (o.f("fov_far").unwrap_or(8.0).clamp(1.0, 120.0), o.f("fov_near").unwrap_or(40.0).clamp(1.0, 120.0));
            // looks at a point when it has one, else follows the car
            let fwd = o.v3("target").map(|t| v::norm(v::sub(t, o.pos))).unwrap_or([0.0; 3]);
            Cam { name: o.id.clone(), pos: o.pos, fwd, up: [0.0, 1.0, 0.0], min_fov: a.min(b), max_fov: a.max(b), in_point: (from / len).clamp(0.0, 1.0), out_point: (to / len).clamp(0.0, 1.0) }
        }).collect();
        (set, cams)
    }).collect()
}

/// A camera every 300 m or so: outside the bends, 5 m up.
fn round(p: &Path, line: &Line, g: &Ground) -> Vec<Cam> {
    let n = ((p.length / 300.0).round() as usize).clamp(4, 30);
    let count = p.pos.len();
    (0..n).map(|k| {
        let mid = (k as f32 + 0.5) / n as f32;
        let i = (mid * count as f32) as usize % count;
        // the outside of the bend here
        let w = (30.0 / p.length * count as f32).max(1.0) as usize;
        let (a, b) = (p.fwd((i + count - w) % count), p.fwd((i + w) % count));
        let turn = b[0] * a[2] - b[2] * a[0];
        let side = if turn > 0.0 { -1.0 } else { 1.0 };
        let q = v::mad(p.pos[i], p.left[i], side * (p.half[i] + 13.0));
        let y = g.below(q[0], q[1] + 40.0, q[2]).map(|h| h.y).unwrap_or(q[1]).max(p.pos[i][1] - 3.0);
        let _ = line;
        Cam { name: format!("round_{k}"), pos: [q[0], y + 5.0, q[2]], fwd: [0.0; 3], up: [0.0, 1.0, 0.0], min_fov: 7.0, max_fov: 42.0, in_point: k as f32 / n as f32, out_point: (k + 1) as f32 / n as f32 }
    }).collect()
}

/// One shot.
struct Shot {
    name: String,
    keys: Vec<(V3, V3, f32)>,
    seconds: f32,
}

fn shots(p: &Project) -> Vec<Shot> {
    p.of_kind("flyover_camera").enumerate().filter_map(|(i, o)| {
        let keys: Vec<(V3, V3, f32, f32)> = o.more.get("keys").and_then(|k| k.as_array())?.iter().filter_map(|k| {
            let k: Object = serde_json::from_value(k.clone()).ok()?;
            Some((k.pos, k.v3("look")?, k.f("fov").unwrap_or(40.0), k.f("t").unwrap_or(0.0)))
        }).collect();
        if keys.is_empty() {
            return None;
        }
        let t = keys[keys.len() - 1].3 - keys[0].3;
        Some(Shot { name: format!("shot_{:02}", i + 1), seconds: if t > 0.5 { t } else { 12.0 }, keys: keys.into_iter().map(|k| (k.0, k.1, k.2)).collect() })
    }).collect()
}

/// Shots of the start and the longest straight for a map without any.
fn own_shots(path: &Path, g: &Ground) -> Vec<Shot> {
    let n = path.pos.len();
    let at = |i: usize, side: f32, up: f32| -> V3 {
        let q = v::mad(path.pos[i % n], path.left[i % n], side);
        let y = g.below(q[0], path.pos[i % n][1] + 60.0, q[2]).map(|h| h.y).unwrap_or(q[1]);
        [q[0], y.max(path.pos[i % n][1]) + up, q[2]]
    };
    let step = |m: f32| (m / path.length * n as f32) as usize;
    let mut out = Vec::new();
    for (k, share) in [0.0f32, 0.36, 0.71].iter().enumerate() {
        let i = (share * n as f32) as usize;
        let side = if k % 2 == 0 { 11.0 } else { -11.0 };
        let (a, look) = (at(i + step(40.0), side, 3.2 + k as f32), v::add(path.pos[(i + n - step(25.0).min(n - 1)) % n], [0.0, 1.0, 0.0]));
        let d = v::norm(v::cross([0.0, 1.0, 0.0], v::sub(look, a)));
        out.push(Shot { name: format!("shot_{:02}", k + 1), keys: vec![(a, look, 38.0), (v::add(v::mad(a, d, 7.0), [0.0, 0.8, 0.0]), look, 38.0)], seconds: 16.0 });
    }
    out
}

/// Write the shots; returns the container stem.
pub fn flyover(p: &Project, path: Option<&Path>, g: &Ground, b: &mut SceneBuilder, stem: &str) -> Option<String> {
    let mut list = shots(p);
    if list.is_empty() && !p.from_track() {
        list = path.map(|q| own_shots(q, g)).unwrap_or_default();
    }
    if list.is_empty() {
        return None;
    }
    let c = format!("camera_sequence_practice_{stem}");
    for s in &list {
        let name = format!("camera_sequence_practice_{stem}_{}", s.name);
        let o = s.keys[0].0;
        // ---- the way it moves
        let pts: Vec<V3> = if s.keys.len() == 1 { vec![o, v::add(o, [0.0, 0.05, 0.0])] } else { s.keys.iter().map(|k| k.0).collect() };
        let n = pts.len();
        let mut sd = Msg::default();
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for i in 0..n {
            let q = v::sub(pts[i], o);
            let m = v::mul(v::sub(pts[(i + 1).min(n - 1)], pts[i.saturating_sub(1)]), 1.0 / 6.0);
            let mut node = Msg::default();
            node.push(1, Val::Msg(transform(q, [0.0; 3], [1.0; 3])));
            node.set_varint(4, 1);
            node.push(10, Val::Msg(v3(v::mul(m, -1.0))));
            node.push(11, Val::Msg(v3(m)));
            sd.push(3, Val::Msg(node));
            lo = [lo[0].min(q[0]), lo[1].min(q[2])];
            hi = [hi[0].max(q[0]), hi[1].max(q[2])];
        }
        let mut a = Msg::default();
        a.push(1, Val::Msg(sd));
        let mut col = Msg::default();
        col.set_f32(1, 1.0);
        col.set_f32(3, 1.0);
        col.set_f32(4, 1.0);
        a.push(21, Val::Msg(col));
        let mut dbg = Msg::default();
        dbg.set_f32(1, 0.2);
        dbg.set_varint(2, 10);
        dbg.set_varint(3, 3);
        a.push(30, Val::Msg(dbg));
        let mut e = Entity::new(&name, "Spline", 108, a);
        e.kinds.push("camera_spline".into());
        e.position = o;
        e.bounds = Some((lo, hi));
        b.add(Some(&c), e);
        // ---- the camera
        let long: f32 = pts.windows(2).map(|w| v::dist(w[0], w[1])).sum();
        let looks: Vec<V3> = s.keys.iter().map(|k| k.1).collect();
        let mid = v::mul(looks.iter().fold([0.0; 3], |a, x| v::add(a, *x)), 1.0 / looks.len() as f32);
        // one point all along: turn with it; else keep the first direction
        let one = looks.iter().all(|l| v::dist(*l, mid) < 4.0);
        let mut cd = Msg::default();
        cd.push(12, Val::Msg(Msg::default()));
        let mut base = Msg::default();
        base.set_f32(2, s.keys[0].2.clamp(3.0, 110.0));
        base.set_str(21, DOF);
        cd.push(14, Val::Msg(base));
        let mut tvd = Msg::default();
        for (f, z, w, h) in [(1u32, -10.0f32, 30.0f32, 10.0f32), (2, -20.0, 10.0, 5.0)] {
            let mut g = Msg::default();
            g.push(1, Val::Msg(v3([0.0, 0.0, z])));
            g.set_f32(2, w);
            g.set_f32(3, h);
            tvd.push(f, Val::Msg(g));
        }
        tvd.set_varint(4, 1);
        tvd.set_varint(5, 1);
        cd.push(15, Val::Msg(tvd));
        let mut seq = Msg::default();
        seq.set_str(1, &name);
        seq.set_f32(2, (long / s.seconds).clamp(0.002, 60.0));
        seq.set_varint(3, if one { 1 } else { 2 });
        seq.push(4, Val::Msg(if one { v3(mid) } else { Msg::default() }));
        cd.push(16, Val::Msg(seq));
        let mut e = Entity::new(&name, "Camera", 102, cd);
        e.kinds.push("camera_sequence".into());
        e.position = o;
        let f = v::norm(v::sub(looks[0], o));
        e.rotation = euler_of(v::mul(f, -1.0), [0.0, 1.0, 0.0]);
        e.distance_override = Some(2000.0);
        b.add(Some(&c), e);
    }
    Some(c)
}

/// Write TV camera sets (files and containers).
pub fn write_tv(b: &mut SceneBuilder, stem: &str, sets: &[(u32, Vec<Cam>)], line: &Line) -> tvcams::Written {
    let track = b.track.clone();
    tvcams::write_sets(b, &track, stem, sets, line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::ai::Sample;

    fn line() -> Line {
        Line { samples: (0..500).map(|i| Sample { pos: [0.0, 0.0, i as f32 * 2.0], dist: i as f32 * 2.0, fwd: [0.0, 0.0, 1.0], ..Default::default() }).collect(), closed: true, length: 1000.0, ..Default::default() }
    }

    #[test]
    fn cameras_share_the_track() {
        let p: Project = serde_json::from_str(r#"{"objects":[
            {"id":"b","kind":"tv_camera","pos":[10,3,600],"target":"car","fov_near":30,"fov_far":5},
            {"id":"a","kind":"tv_camera","pos":[10,3,200],"from":50,"to":400}]}"#).unwrap();
        let g = Ground::from_triangles(vec![crate::track::ground::Tri { v: [[-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]], surface: 0 }], vec![true]);
        let s = tv(&p, &line(), None, &g);
        assert_eq!((s.len(), s[0].0, s[0].1.len()), (1, 1, 2));
        let (a, b) = (&s[0].1[0], &s[0].1[1]);
        assert_eq!((a.in_point, a.out_point), (0.05, 0.4));
        assert!((b.in_point - 0.4).abs() < 0.01 && (b.out_point - 0.9).abs() < 0.01, "{} {}", b.in_point, b.out_point);
        assert_eq!((b.min_fov, b.max_fov), (5.0, 30.0));
    }

    #[test]
    fn a_shot_is_a_spline_and_a_camera() {
        let p: Project = serde_json::from_str(r#"{"objects":[{"id":"f","kind":"flyover_camera","keys":[
            {"pos":[0,5,0],"look":[0,1,20],"fov":35,"t":0},{"pos":[10,5,0],"look":[0,1,20],"fov":35,"t":5}]}]}"#).unwrap();
        let g = Ground::from_triangles(Vec::new(), vec![true]);
        let mut b = SceneBuilder::new("t");
        let c = flyover(&p, None, &g, &mut b, "main").unwrap();
        let s = &b.containers[c.as_str()].scene;
        assert_eq!(s.entities.len(), 2);
        let cam = &s.entities[1].1;
        assert_eq!(cam.kinds, ["Camera", "camera_sequence"]);
        let q = cam.actor.1.sub(16).unwrap();
        assert_eq!((q.f32(2), q.varint(3), q.str(1).unwrap()), (Some(2.0), Some(1), s.entities[0].1.name.clone()));
        // looks along its -Z
        let m = crate::track::scene::matrix_of(cam.rotation);
        assert!(m[2][2] < -0.9);
    }
}
