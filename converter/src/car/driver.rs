//! The driver (requirements car-driver.md).
//!
//! # Mode (ours): an EVO stock driver posed to the AC1 seat
//!
//! The game dresses its own driver (head, suit, gloves, shoes, helmet from
//! `content\characters`, the player's choice) and poses it with the car's
//! driver animation layers; each layer's tracks are bone LOCALS of the
//! shared rig (COG > A_Hips > ... > A_Head; the parent table below is read
//! off the stock character meshes) and are already in car space - A_Hips
//! carries the seat. So the driver is placed by rewriting the layers: the
//! donor's (Kunos SDK sample) seated pose is retargeted onto the AC1 driver's
//! joints, taken from AC1's `driver_base_pos.knh` (the seated pose in the
//! kn5 frame) and `animations\steer.ksanim`, plus the body datum.
//! Where the knh has no joints, AC1's own driver model and the clip pose him
//! (`rig`): on the 14 fleet cars seated so the hands are 4..19 cm from the
//! wheel's hub, as on the cars with a knh.
//!
//! # Retarget (ours)
//!
//! Joint pairs: RIG_Hips / A_Hips, RIG_Cest / A_CEST, RIG_Nek / A_Neck,
//! RIG_Head / A_Head, RIG_Clave / *_Shoulder, RIG_Arm / *Arm, RIG_ForeArm /
//! *ForeArm (elbow), RIG_HAND / *Hand (wrist), RIG_Leg / *UpLeg (hip),
//! RIG_Shin / *Leg (knee), RIG_Hill / *Foot (ankle), RIG_Foot / *ToeBase.
//! 1. the pelvis turned and moved so the hip sockets and the chest line up;
//! 2. the torso and the neck aimed at the AC1 chest / neck / head;
//! 3. the clavicles aimed at the AC1 shoulders;
//! 4. arms and legs by two-bone IK: wrists and ankles onto the AC1 ones,
//!    elbows and knees bent towards the AC1 elbows and knees; the bone
//!    lengths stay the EVO driver's (an unreachable target is approached
//!    in a straight line);
//! 5. hands and feet aimed along the AC1 hand / foot, the palm turned by the
//!    index-to-pinkie line; the fingers keep the donor's grip.
//!
//! # Layers
//!
//! - position (109): the retargeted seat, 201 frames as stock.
//! - steer (101): 201 frames from -360 to +360 degrees of wheel, like every
//!   stock clip (frame = middle + middle x angle / 360). The AC1 clip spans
//!   -LOCK..+LOCK over its frames (orbit direction matched to the donor's);
//!   past 180 degrees each frame blends towards the pose one turn back
//!   (smoothstep), so the clip ends on its centre pose: a continuous full
//!   turn whatever LOCK is, and a periodic AC1 clip is left unchanged.
//! - accelerator / brake (102, 103): the donor's pedal motion (per bone,
//!   relative to its seat: the ankle and knee press) on our legs, so the
//!   feet visibly press. The clutch layer stays empty as on stock (the
//!   brake layer drives the same leg).
//! - H-shifter (105..107): where AC1 has `shift.ksanim`, the approach is the
//!   AC1 hand path to the lever (resampled to the donor's 32 frames; the arm
//!   alone where the clip's body sits in another car's seat), the
//!   shift itself the hand held at the lever; else those slots are emptied.
//! - idle, handbrake and the paddle layers are emptied (their arm motion is
//!   the donor's car).
//!
//! # Hands on this car's wheel
//!
//! The AC1 clip is followed as it is on the cars it was made for (all of
//! Kunos' own: the palms within 3 cm of the rim's middle). A fifth of the
//! mods carry another car's clip, whose hands go round a wheel in another
//! place and of another size: they floated beside this one. `car::rim`
//! measures the rim off the model and reads the wheel the hands go round off
//! the clip; hands further than `OFF_RIM` from the one are moved onto it from
//! the other, frame by frame: same clock angle, same hold, same way of taking
//! the wheel again. The arms follow by IK, the shoulders come forward and
//! then the back leans where they are too short, and the way to the gear
//! lever begins on the rim and ends where the clip has the lever.
//!
//! A failed stage leaves the donor's driver (the caller rolls the journal
//! back).

use crate::car::physics::align::{add, cross, dot, len, sub};
use crate::det::HashMap;

use anyhow::{anyhow, bail, Result};

use crate::ac1::car::{find_ci, Car};
use crate::car::anim::encode_clip;
use crate::car::frame::{self, Frame, M4};
use crate::car::lever::Lever;
use crate::car::rim::{ease, grip, Rest, Rim, Ring};
use crate::files::Files;
use crate::io::pb::{Msg, Val};

/// The stock driver rig: (bone, parent), from the stock character meshes.
const RIG: &[(&str, &str)] = &[
    ("COG", ""), ("A_Hips", "COG"), ("A_Abdom_LW", "A_Hips"), ("A_Abdom_UP", "A_Abdom_LW"), ("A_CEST", "A_Abdom_UP"),
    ("RIGHT_Shoulder", "A_CEST"), ("RightArm", "RIGHT_Shoulder"), ("RighttForeArm", "RightArm"), ("RightHand", "RighttForeArm"),
    ("RightHandThumb1", "RightHand"), ("RightHandThumb2", "RightHandThumb1"), ("RightHandThumb3", "RightHandThumb2"),
    ("RightHandIndex1", "RightHand"), ("RightHandIndex2", "RightHandIndex1"), ("RightHandIndex3", "RightHandIndex2"),
    ("RightHandMiddle1", "RightHand"), ("RightHandMiddle2", "RightHandMiddle1"), ("RightHandMiddle3", "RightHandMiddle2"),
    ("RightHandRing1", "RightHand"), ("RightHandRing2", "RightHandRing1"), ("RightHandRing3", "RightHandRing2"),
    ("RightHandPinky1", "RightHand"), ("RightHandPinky2", "RightHandPinky1"), ("RightHandPinky3", "RightHandPinky2"),
    ("RightForeArmMiddle", "RighttForeArm"), ("RightForeArmScale", "RighttForeArm"), ("RightArm_joint", "RIGHT_Shoulder"),
    ("LEFT_Shoulder", "A_CEST"), ("LeftArm", "LEFT_Shoulder"), ("LeftForeArm", "LeftArm"), ("LeftHand", "LeftForeArm"),
    ("LeftHandPinky1", "LeftHand"), ("LeftHandPinky2", "LeftHandPinky1"), ("LeftHandPinky3", "LeftHandPinky2"),
    ("LeftHandThumb1", "LeftHand"), ("LeftHandThumb2", "LeftHandThumb1"), ("LeftHandThumb3", "LeftHandThumb2"),
    ("LeftHandMiddle1", "LeftHand"), ("LeftHandMiddle2", "LeftHandMiddle1"), ("LeftHandMiddle3", "LeftHandMiddle2"),
    ("LeftHandIndex1", "LeftHand"), ("LeftHandIndex2", "LeftHandIndex1"), ("LeftHandIndex3", "LeftHandIndex2"),
    ("LeftHandRing1", "LeftHand"), ("LeftHandRing2", "LeftHandRing1"), ("LeftHandRing3", "LeftHandRing2"),
    ("LeftForeArmMiddle", "LeftForeArm"), ("LeftForeArmScale", "LeftForeArm"), ("LeftArm_joint", "LEFT_Shoulder"),
    ("A_Neck", "A_CEST"), ("A_Head", "A_Neck"),
    ("LeftUpLeg", "A_Hips"), ("LeftLeg", "LeftUpLeg"), ("LeftFoot", "LeftLeg"), ("LeftToeBase", "LeftFoot"),
    ("RightUpLeg", "A_Hips"), ("RightLeg", "RightUpLeg"), ("RightFoot", "RightLeg"), ("RightToeBase", "RightFoot"),
];

// ------------------------------------------------------------------ maths --

type V3 = [f64; 3];

fn scale(a: V3, k: f64) -> V3 { [a[0] * k, a[1] * k, a[2] * k] }
fn norm(a: V3) -> V3 { let l = len(a); if l > 1e-12 { scale(a, 1.0 / l) } else { [0.0, 0.0, 0.0] } }
fn lerp(a: V3, b: V3, t: f64) -> V3 { add(a, scale(sub(b, a), t)) }
fn pos(m: &M4) -> V3 { [m[12], m[13], m[14]] }

/// Row-vector rotation (v' = v R) about unit `axis` by `ang` radians.
fn axis_angle(axis: V3, ang: f64) -> [[f64; 3]; 3] {
    let (s, c) = ang.sin_cos();
    let [x, y, z] = axis;
    let t = 1.0 - c;
    // column form, then transposed
    let col = [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ];
    [[col[0][0], col[1][0], col[2][0]], [col[0][1], col[1][1], col[2][1]], [col[0][2], col[1][2], col[2][2]]]
}

fn rmul(v: V3, r: &[[f64; 3]; 3]) -> V3 {
    [v[0] * r[0][0] + v[1] * r[1][0] + v[2] * r[2][0], v[0] * r[0][1] + v[1] * r[1][1] + v[2] * r[2][1], v[0] * r[0][2] + v[1] * r[1][2] + v[2] * r[2][2]]
}

fn rcompose(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut o = [[0.0; 3]; 3];
    for i in 0..3 {
        o[i] = rmul(a[i], b);
    }
    o
}

/// The smallest rotation taking direction `a` onto `b`.
fn from_to(a: V3, b: V3) -> [[f64; 3]; 3] {
    let (a, b) = (norm(a), norm(b));
    let c = dot(a, b).clamp(-1.0, 1.0);
    let ax = cross(a, b);
    if len(ax) < 1e-9 {
        if c > 0.0 {
            return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        }
        let perp = if a[0].abs() < 0.9 { norm(cross(a, [1.0, 0.0, 0.0])) } else { norm(cross(a, [0.0, 1.0, 0.0])) };
        return axis_angle(perp, std::f64::consts::PI);
    }
    axis_angle(norm(ax), c.acos())
}

/// Signed angle about `axis` from `a` to `b` (both projected on its plane).
fn twist_angle(axis: V3, a: V3, b: V3) -> f64 {
    let n = norm(axis);
    let pa = norm(sub(a, scale(n, dot(a, n))));
    let pb = norm(sub(b, scale(n, dot(b, n))));
    if len(pa) < 1e-9 || len(pb) < 1e-9 {
        return 0.0;
    }
    dot(cross(pa, pb), n).atan2(dot(pa, pb))
}

/// `w` rotated by `r` about the world point `c`.
fn rotate_about(w: &M4, c: V3, r: &[[f64; 3]; 3]) -> M4 {
    let mut o = *w;
    for i in 0..3 {
        let row = rmul([w[i * 4], w[i * 4 + 1], w[i * 4 + 2]], r);
        o[i * 4] = row[0];
        o[i * 4 + 1] = row[1];
        o[i * 4 + 2] = row[2];
    }
    let t = add(rmul(sub(pos(w), c), r), c);
    o[12] = t[0];
    o[13] = t[1];
    o[14] = t[2];
    o
}

fn slerp_m(a: &M4, b: &M4, t: f64) -> M4 {
    // locals of the same bone: blend rows and re-orthonormalise (small angles)
    let mut o = [0f64; 16];
    for i in 0..16 {
        o[i] = a[i] + (b[i] - a[i]) * t;
    }
    let x = norm([o[0], o[1], o[2]]);
    let y0 = [o[4], o[5], o[6]];
    let z = norm(cross(x, y0));
    let y = cross(z, x);
    o[0..3].copy_from_slice(&x);
    o[4..7].copy_from_slice(&y);
    o[8..11].copy_from_slice(&z);
    o
}

// ------------------------------------------------------------------- pose --

#[derive(Clone)]
struct Pose {
    local: HashMap<String, M4>,
    parent: HashMap<String, String>,
}

impl Pose {
    fn world(&self, n: &str) -> M4 {
        let mut m = self.local.get(n).copied().unwrap_or(frame::I4);
        let mut p = self.parent.get(n).cloned().unwrap_or_default();
        let mut guard = 0;
        while !p.is_empty() && guard < 64 {
            if let Some(l) = self.local.get(&p) {
                m = frame::mul(&m, l);
            }
            p = self.parent.get(&p).cloned().unwrap_or_default();
            guard += 1;
        }
        m
    }
    fn p(&self, n: &str) -> V3 {
        pos(&self.world(n))
    }
    fn set_world(&mut self, n: &str, w: &M4) {
        let pw = match self.parent.get(n).filter(|p| !p.is_empty()) {
            Some(p) => self.world(p),
            None => frame::I4,
        };
        let inv = frame::inv(&pw).unwrap_or(frame::I4);
        self.local.insert(n.to_string(), frame::mul(w, &inv));
    }
    /// Turn `bone` about its own origin so its `child` lies along `dir`;
    /// then about `dir` so the vector `from` (world, after the first turn)
    /// lines up with `to`.
    fn aim(&mut self, bone: &str, child: &str, dir: V3, twist: Option<(V3, V3)>) {
        let w = self.world(bone);
        let c = pos(&w);
        let cur = sub(self.p(child), c);
        if len(cur) < 1e-6 || len(dir) < 1e-6 {
            return;
        }
        let mut r = from_to(cur, dir);
        if let Some((from, to)) = twist {
            let f = rmul(from, &r);
            let a = twist_angle(dir, f, to);
            r = rcompose(&r, &axis_angle(norm(dir), a));
        }
        let nw = rotate_about(&w, c, &r);
        self.set_world(bone, &nw);
    }
    /// Two-bone IK: `upper` > `lower` > `end`; the end onto `target`, the
    /// middle joint bent towards `pole`.
    fn ik(&mut self, upper: &str, lower: &str, end: &str, target: V3, pole: V3) {
        let s = self.p(upper);
        let l1 = len(sub(self.p(lower), s));
        let l2 = len(sub(self.p(end), self.p(lower)));
        if l1 < 1e-4 || l2 < 1e-4 {
            return;
        }
        let to = sub(target, s);
        let d = len(to).clamp((l1 - l2).abs() + 1e-3, (l1 + l2) * 0.999);
        let dir = norm(to);
        let a = (l1 * l1 - l2 * l2 + d * d) / (2.0 * d);
        let h = (l1 * l1 - a * a).max(0.0).sqrt();
        let pv = sub(pole, s);
        let mut pd = sub(pv, scale(dir, dot(pv, dir)));
        if len(pd) < 1e-5 {
            let cur = sub(self.p(lower), s);
            pd = sub(cur, scale(dir, dot(cur, dir)));
        }
        let e = add(add(s, scale(dir, a)), scale(norm(pd), h));
        self.aim(upper, lower, sub(e, s), None);
        let t = add(s, scale(dir, d));
        self.aim(lower, end, sub(t, self.p(lower)), None);
    }
}

// ---------------------------------------------------------------- AC1 rig --

/// AC1 driver joints in EVO space (knh pose with some locals replaced).
struct Ac1 {
    nodes: Vec<(String, M4, Option<String>)>,
    datum: [f64; 3],
}

impl Ac1 {
    fn joints(&self, over: &HashMap<String, M4>) -> HashMap<String, V3> {
        let mut w: HashMap<String, M4> = HashMap::default();
        let mut out = HashMap::default();
        for (n, l, p) in &self.nodes {
            let l = over.get(n).copied().unwrap_or(*l);
            let m = match p.as_ref().and_then(|p| w.get(p)) {
                Some(pw) => frame::mul(&l, pw),
                None => l,
            };
            w.insert(n.clone(), m);
            out.insert(n.clone(), add(pos(&m), self.datum));
        }
        out
    }
}

/// The AC1 driver's joints: `driver_base_pos.knh`, or, where that has none
/// (ks_porsche_908_lh, ks_mazda_787b, ks_porsche_911_gt1), the driver model's
/// own (`content\\driver\\<driver3d.ini NAME>.kn5`), which AC1 then poses with
/// the steer clip alone - so only with a clip that moves the hips. A mod can
/// name a model that is not installed (driver_no_helmet:
/// nohesi_toyota_chaser_jzx100, nohesi_mercedes_c63_amg_w204_blackseries):
/// one of AC1's own then, they share the skeleton. The text says what the knh
/// lacks.
fn rig(car: &Car, datum: [f64; 3]) -> (Option<Ac1>, &'static str) {
    let has = |n: &[(String, M4, Option<String>)]| n.iter().any(|n| n.0 == "DRIVER:RIG_Hips");
    let knh = find_ci(&car.dir, "driver_base_pos.knh");
    let why = if knh.is_none() { "no driver_base_pos.knh" } else { "driver_base_pos.knh has no DRIVER:RIG_* joints" };
    let k = knh.and_then(|p| std::fs::read(p).ok()).and_then(|b| crate::ac1::knh::parse(&b).ok());
    if let Some(nodes) = k.map(|k| k.flat()).filter(|n| has(n)) {
        return (Some(Ac1 { nodes, datum }), "");
    }
    let d3 = car.ini("driver3d.ini");
    let clip = ksanim(car, d3.get("STEER_ANIMATION", "NAME").unwrap_or("steer.ksanim"));
    if !clip.is_some_and(|c| c.iter().any(|t| t.node == "DRIVER:RIG_Hips" && !t.frames.is_empty())) {
        return (None, why);
    }
    let model = || -> Option<Vec<(String, M4, Option<String>)>> {
        let dir = find_ci(car.dir.parent()?.parent()?, "driver")?;
        let named = [d3.get("MODEL", "NAME").unwrap_or("").trim(), "driver_no_HANS", "driver"];
        let b = std::fs::read(named.iter().find_map(|n| find_ci(&dir, &format!("{n}.kn5")))?).ok()?;
        let k = crate::ac1::kn5::parse(&b).ok()?;
        fn walk(n: &crate::ac1::kn5::Node, parent: Option<&str>, out: &mut Vec<(String, M4, Option<String>)>) {
            let l = match &n.kind {
                crate::ac1::kn5::NodeKind::Transform(m) => frame::m64(m),
                _ => frame::I4,
            };
            out.push((n.name.clone(), l, parent.map(str::to_string)));
            n.children.iter().for_each(|c| walk(c, Some(&n.name), out));
        }
        let mut out = Vec::new();
        walk(&k.root, None, &mut out);
        Some(out)
    };
    (model().filter(|n| has(n)).map(|nodes| Ac1 { nodes, datum }), why)
}

fn j(jt: &HashMap<String, V3>, n: &str) -> Result<V3> {
    jt.get(&format!("DRIVER:{n}")).copied().ok_or_else(|| anyhow!("the AC1 driver has no {n}"))
}

struct Side {
    clave: &'static str,
    arm: &'static str,
    fore: &'static str,
    hand: &'static str,
    index: &'static str,
    middle: &'static str,
    pinky: &'static str,
    a_clave: &'static str,
    a_arm: &'static str,
    a_fore: &'static str,
    a_hand: &'static str,
    a_index: &'static str,
    a_middle: &'static str,
    a_pinky: &'static str,
}

const LEFT: Side = Side {
    clave: "LEFT_Shoulder", arm: "LeftArm", fore: "LeftForeArm", hand: "LeftHand", index: "LeftHandIndex1", middle: "LeftHandMiddle1", pinky: "LeftHandPinky1",
    a_clave: "RIG_Clave_L", a_arm: "RIG_Arm_L", a_fore: "RIG_ForeArm_L", a_hand: "RIG_HAND_L", a_index: "HAND_Index1", a_middle: "HAND_Middle1", a_pinky: "HAND_Pinkie1",
};
const RIGHT: Side = Side {
    clave: "RIGHT_Shoulder", arm: "RightArm", fore: "RighttForeArm", hand: "RightHand", index: "RightHandIndex1", middle: "RightHandMiddle1", pinky: "RightHandPinky1",
    a_clave: "RIG_Clave_R", a_arm: "RIG_Arm_R", a_fore: "RIG_ForeArm_R", a_hand: "RIG_HAND_R", a_index: "HAND_Index4", a_middle: "HAND_Middle4", a_pinky: "HAND_Pinkie4",
};

fn solve_arm(p: &mut Pose, jt: &HashMap<String, V3>, s: &Side) -> Result<()> {
    let (cl, ar, fo, ha) = (j(jt, s.a_clave)?, j(jt, s.a_arm)?, j(jt, s.a_fore)?, j(jt, s.a_hand)?);
    let _ = cl;
    let c = p.p(s.clave);
    p.aim(s.clave, s.arm, sub(ar, c), None);
    p.ik(s.arm, s.fore, s.hand, ha, fo);
    let (mi, ix, pk) = (j(jt, s.a_middle)?, j(jt, s.a_index)?, j(jt, s.a_pinky)?);
    let from = sub(p.p(s.index), p.p(s.pinky));
    p.aim(s.hand, s.middle, sub(mi, ha), Some((from, sub(ix, pk))));
    Ok(())
}

fn solve_leg(p: &mut Pose, jt: &HashMap<String, V3>, left: bool) -> Result<()> {
    let (up, lo, ft, toe) = if left { ("LeftUpLeg", "LeftLeg", "LeftFoot", "LeftToeBase") } else { ("RightUpLeg", "RightLeg", "RightFoot", "RightToeBase") };
    let sfx = if left { "L" } else { "R" };
    let (knee, ankle, foot) = (j(jt, &format!("RIG_Shin_{sfx}"))?, j(jt, &format!("RIG_Hill_{sfx}"))?, j(jt, &format!("RIG_Foot_{sfx}"))?);
    p.ik(up, lo, ft, ankle, knee);
    // the foot along the AC1 foot, its sole kept facing down
    let a = p.p(ft);
    let side = sub(p.p("LeftUpLeg"), p.p("RightUpLeg"));
    let cur = cross(sub(p.p(toe), a), side);
    let want = cross(sub(foot, ankle), side);
    p.aim(ft, toe, sub(foot, ankle), Some((cur, want)));
    Ok(())
}

/// The whole body onto the AC1 joints.
fn solve_body(p: &mut Pose, jt: &HashMap<String, V3>) -> Result<()> {
    // 1. pelvis: hip sockets and chest
    let (hl, hr, cest) = (j(jt, "RIG_Leg_L")?, j(jt, "RIG_Leg_R")?, j(jt, "RIG_Cest")?);
    // some AC1 driver rigs (ks_toyota_supra_mkiv) have no neck / head joints
    let (nek, head) = (j(jt, "RIG_Nek").ok(), j(jt, "RIG_Head").ok());
    let ht = lerp(hl, hr, 0.5);
    let hc = lerp(p.p("LeftUpLeg"), p.p("RightUpLeg"), 0.5);
    let r1 = from_to(sub(p.p("LeftUpLeg"), p.p("RightUpLeg")), sub(hl, hr));
    let up_cur = rmul(sub(p.p("A_CEST"), hc), &r1);
    let side_t = sub(hl, hr);
    let a = twist_angle(side_t, up_cur, sub(cest, ht));
    let r = rcompose(&r1, &axis_angle(norm(side_t), a));
    let w = p.world("A_Hips");
    let mut nw = rotate_about(&w, hc, &r);
    let d = sub(ht, hc);
    nw[12] += d[0];
    nw[13] += d[1];
    nw[14] += d[2];
    p.set_world("A_Hips", &nw);
    // 2. torso and neck
    let shoulders_cur = sub(p.p("LeftArm"), p.p("RightArm"));
    let shoulders_t = sub(j(jt, "RIG_Arm_L")?, j(jt, "RIG_Arm_R")?);
    // the lower spine leans the whole torso: hips-to-neck along AC1's
    match nek {
        Some(n) => p.aim("A_Abdom_LW", "A_Neck", sub(n, ht), Some((shoulders_cur, shoulders_t))),
        None => p.aim("A_Abdom_LW", "A_CEST", sub(cest, ht), Some((shoulders_cur, shoulders_t))),
    }
    if let (Some(n), Some(h)) = (nek, head) {
        p.aim("A_Neck", "A_Head", sub(h, n), None);
    }
    // 3..5. arms and legs
    solve_arm(p, jt, &LEFT)?;
    solve_arm(p, jt, &RIGHT)?;
    solve_leg(p, jt, true)?;
    solve_leg(p, jt, false)?;
    Ok(())
}

// ------------------------------------------------------------ on the rim --

/// Where one arm is to go: the hand's matrix (its place wanted, whether the
/// arm gets there or not) and the elbow.
#[derive(Clone, Copy)]
struct Arm {
    hand: M4,
    elbow: V3,
}

/// A solved arm as the clip wants it.
fn wanted(p: &Pose, jt: &HashMap<String, V3>, s: &Side) -> Result<Arm> {
    let mut hand = p.world(s.hand);
    hand[12..15].copy_from_slice(&j(jt, s.a_hand)?);
    Ok(Arm { hand, elbow: j(jt, s.a_fore)? })
}

/// Further from the middle of the rim than this and a closed hand does not
/// hold it (straight ahead, or half the time within a quarter turn). Of
/// Kunos' own 177 cars the furthest is at 2.7 cm and the median at 1.4.
pub const OFF_RIM: f64 = 0.03;
/// A hand whose middle is this near to the gear lever's surface has it. On
/// Kunos' cars whose lever moves it is 2 cm off (median), 8 at most.
const AT_LEVER: f64 = 0.10;
/// Whether a shift clip whose driver sits elsewhere was made on this car's
/// lever all the same: its hand ends there as it is, and nearer than by its
/// arm alone, which is what AC1 shows and what is taken otherwise.
fn made_for_it(whole: f64, arm: f64) -> bool {
    whole < AT_LEVER && whole < arm - 0.01
}
/// How far a shoulder comes forward for a hand out of reach.
const SHOULDER: f64 = 25.0;
/// How far the whole back leans forward for what the shoulders do not reach.
const LEAN: f64 = 12.0;

/// How far the hands are from the rim: the worse one's, straight ahead or the
/// median over a quarter turn each way.
pub fn off_rim(hands: &[[M4; 2]], rim: &Rim) -> f64 {
    (0..2).map(|side| {
        let d = |k: usize| rim.off(grip(&hands[k][side], side), turn_of(k, hands.len()));
        let mut v: Vec<f64> = (0..hands.len()).filter(|&k| turn_of(k, hands.len()).abs() < 1.58).map(d).collect();
        v.sort_by(f64::total_cmp);
        d((hands.len() - 1) / 2).max(v[v.len() / 2])
    }).fold(0.0, f64::max)
}

/// The wheel's angle at a frame of a steer clip, radians clockwise.
fn turn_of(k: usize, n: usize) -> f64 {
    (k as f64 / (n - 1) as f64 * 2.0 - 1.0) * std::f64::consts::TAU
}

/// How the hands of a clip came onto the car's rim.
struct Moved {
    ring: Ring,
    rim: Rim,
    rest: [Rest; 2],
}

/// Put an arm's hand at `to` (its place and its turn), the elbow towards
/// `elbow`; a shoulder too far away comes forward.
fn place(p: &mut Pose, s: &Side, to: &M4, elbow: V3) {
    let t = pos(to);
    let reach = (len(sub(p.p(s.fore), p.p(s.arm))) + len(sub(p.p(s.hand), p.p(s.fore)))) * 0.99;
    let c = p.p(s.clave);
    let a = sub(p.p(s.arm), c);
    let turn = from_to(a, sub(t, c));
    let w = p.world(s.clave);
    let full = dot(norm(a), norm(sub(t, c))).clamp(-1.0, 1.0).acos().to_degrees();
    let axis = norm(cross(a, sub(t, c)));
    if full > 1e-3 && len(sub(t, p.p(s.arm))) > reach {
        // (the least turn that reaches, by halves of a degree)
        for k in 1..=(SHOULDER * 2.0) as usize {
            let deg = (k as f64 * 0.5).min(full);
            let r = if deg < full { axis_angle(axis, deg.to_radians()) } else { turn };
            p.set_world(s.clave, &rotate_about(&w, c, &r));
            if len(sub(t, p.p(s.arm))) <= reach || deg >= full {
                break;
            }
        }
    }
    p.ik(s.arm, s.fore, s.hand, t, elbow);
    let mut h = *to;
    h[12..15].copy_from_slice(&p.p(s.hand));
    p.set_world(s.hand, &h);
}

/// Hands that do not hold the car's own wheel are put onto it. The clip of
/// such a mod was made for another car, whose wheel the hands' way shows
/// (`Ring`): what they do there they do here. The shoulders come forward where
/// the arms are too short, the back leans for the rest. Hands on the rim, and
/// those that go round no wheel, stay as they are.
fn onto_rim(seat: &mut Pose, poses: &mut [Pose], arms: &[[Arm; 2]], rim: &Rim, notes: &mut Vec<String>) -> Option<Moved> {
    let sides = [&LEFT, &RIGHT];
    let hands = |poses: &[Pose]| -> Vec<[M4; 2]> { poses.iter().map(|p| sides.map(|s| p.world(s.hand))).collect() };
    let was = off_rim(&hands(poses), rim);
    if was < OFF_RIM {
        return None;
    }
    let n = poses.len();
    let points: Vec<V3> = (0..n).filter(|&k| turn_of(k, n).abs() < 2.52).flat_map(|k| [0, 1].map(|i| grip(&arms[k][i].hand, i))).collect();
    let Some(ring) = Ring::of(&points, rim) else {
        notes.push(format!("driver: the hands are {:.0} cm off the steering wheel's rim and go round no wheel of their own - left there", was * 100.0));
        return None;
    };
    let mid = (n - 1) / 2;
    let rest = [0, 1].map(|i| ring.rest(&arms[mid][i].hand, i, rim));
    let [Some(l), Some(r)] = rest else { return None };
    let m = Moved { ring, rim: rim.clone(), rest: [l, r] };
    let to: Vec<[Arm; 2]> = arms.iter().enumerate().map(|(k, a)| [0, 1].map(|i| {
        let hand = m.ring.onto(&a[i].hand, i, rim, turn_of(k, n), &m.rest[i]);
        Arm { hand, elbow: add(a[i].elbow, scale(sub(pos(&hand), pos(&a[i].hand)), 0.5)) }
    })).collect();
    let all = |seat: &Pose, lean: f64| -> Vec<Pose> {
        let back = leaned(seat, lean);
        poses.iter().zip(&to).map(|(p, t)| {
            let mut p = p.clone();
            p.local.insert("A_Abdom_LW".into(), back.local["A_Abdom_LW"]);
            for (s, t) in sides.iter().zip(t) {
                place(&mut p, s, &t.hand, t.elbow);
            }
            p
        }).collect()
    };
    // what is still short within a third of a turn, where the hands stay on
    let short = |v: &[Pose]| (0..n).filter(|&k| turn_of(k, n).abs() < 2.1).flat_map(|k| [0, 1].map(|i| len(sub(v[k].p(sides[i].hand), pos(&to[k][i].hand))))).fold(0.0, f64::max);
    let mut lean = 0.0;
    let mut out = all(seat, lean);
    while short(&out) > 0.01 && lean < LEAN {
        lean += 2.0;
        out = all(seat, lean);
    }
    let now = off_rim(&hands(&out), rim);
    if now > was * 0.7 {
        notes.push(format!("driver: the hands are {:.0} cm off the steering wheel's rim ({:.0} cm if moved) - left there", was * 100.0, now * 100.0));
        return None;
    }
    *seat = leaned(seat, lean);
    for b in ["LEFT_Shoulder", "LeftArm", "LeftForeArm", "LeftHand", "RIGHT_Shoulder", "RightArm", "RighttForeArm", "RightHand"] {
        seat.local.insert(b.into(), out[mid].local[b]);
    }
    notes.push(format!("driver: the steer clip is another car's (a wheel of {:.0} cm, {:.0} cm away, the hands {:.1} cm off this rim) - its hands put onto this one of {:.0} cm: {:.1} cm off, {:.0} and {:.0} degrees from the top{}",
        m.ring.r * 200.0, len(sub(m.ring.hub, rim.middle())) * 100.0, was * 100.0, rim.radius().0 * 200.0, now * 100.0, m.ring.held(&arms[mid][0].hand, 0).0.to_degrees(), m.ring.held(&arms[mid][1].hand, 1).0.to_degrees(),
        if lean > 0.0 { format!(", the back leaning {lean:.0} degrees further forward to reach it") } else { String::new() }));
    poses.clone_from_slice(&out);
    Some(m)
}

/// The seated driver with the back further forward, the head as it was.
fn leaned(seat: &Pose, deg: f64) -> Pose {
    let mut p = seat.clone();
    if deg > 0.0 {
        let (back, head) = (p.world("A_Abdom_LW"), p.world("A_Neck"));
        // (about x, up goes to z: forward)
        p.set_world("A_Abdom_LW", &rotate_about(&back, pos(&back), &axis_angle([1.0, 0.0, 0.0], deg.to_radians())));
        let mut h = head;
        h[12..15].copy_from_slice(&p.p("A_Neck"));
        p.set_world("A_Neck", &h);
    }
    p
}

impl Moved {
    /// The hand on its way to the gear lever: off the rim it holds now, onto
    /// the clip's own way as it comes to the lever. `first` is where that way
    /// begins, `rest` where the clip's hand is on its wheel, `end` the lever.
    fn on_the_way(&self, p: &mut Pose, w: &Arm, s: &Side, side: usize, first: V3, rest: V3, end: V3) {
        let all = len(sub(end, first));
        // a way that does not begin by the clip's wheel stays (Kunos' cars:
        // 7 cm from where the hand holds it, 15 at most)
        if len(sub(first, rest)) > 0.2 || all < 0.05 {
            return;
        }
        let k = ease(len(sub(end, pos(&w.hand))) / all);
        let on = self.ring.onto(&w.hand, side, &self.rim, 0.0, &self.rest[side]);
        let mut to = w.hand;
        for i in 0..16 {
            to[i] += (on[i] - to[i]) * k;
        }
        // (a blend of two turns of one hand: its lengths back)
        for r in 0..3 {
            let l = |m: &M4| len([m[r * 4], m[r * 4 + 1], m[r * 4 + 2]]);
            let f = l(&w.hand) / l(&to).max(1e-9);
            (0..3).for_each(|c| to[r * 4 + c] *= f);
        }
        let elbow = add(w.elbow, scale(sub(pos(&to), pos(&w.hand)), 0.5));
        place(p, s, &to, elbow);
    }
}

// ----------------------------------------------------------------- driver --

fn read_anim(files: &Files, path: &str) -> Option<Vec<(String, Vec<M4>)>> {
    let m = Msg::parse(files.get(path)?).ok()?;
    let mut out = Vec::new();
    for take in m.subs(2) {
        for t in take.subs(3) {
            let frames: Vec<M4> = t.subs(2).iter().map(|f| {
                let mut o = [0f64; 16];
                for (i, v) in o.iter_mut().enumerate() {
                    *v = f.f32(i as u32 + 1).unwrap_or(0.0) as f64;
                }
                o
            }).collect();
            out.push((t.str(1).unwrap_or_default(), frames));
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Driver slot -> its first animation path (actor f103.31).
fn slot_paths(actor: &Msg) -> HashMap<u32, String> {
    let mut out = HashMap::default();
    let Some(car) = actor.sub(103) else { return out };
    let Some(da) = car.sub(31) else { return out };
    for f in &da.fields {
        if let Some(s) = match &f.val { Val::Bytes(b) => Msg::parse(b).ok(), Val::Msg(m) => Some(m.clone()), _ => None } {
            if let Some(p) = s.subs(1).first().and_then(|a| a.str(1)) {
                if p.to_lowercase().ends_with(".animation") {
                    out.insert(f.num, p);
                }
            }
        }
    }
    out
}

/// Where the driver's hands are, by the clips of a car in EVO form (stock or
/// ours): left and right at every frame of a layer (101 the steer clip, 107
/// the way to the gear lever) over the seated pose.
pub fn hands(files: &Files, id: &str, layer: u32) -> Option<Vec<[M4; 2]>> {
    let actor = Msg::parse(files.get(&format!("content\\cars\\{id}\\{id}.actor"))?).ok()?;
    let slots = slot_paths(&actor);
    let seat = read_anim(files, slots.get(&109)?)?;
    let steer = read_anim(files, slots.get(&layer)?)?;
    let mut p = Pose { local: HashMap::default(), parent: RIG.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() };
    p.local.extend(seat.iter().filter_map(|(b, f)| Some((b.clone(), *f.first()?))));
    let n = steer.iter().map(|t| t.1.len()).max()?;
    Some((0..n).map(|k| {
        p.local.extend(steer.iter().filter_map(|(b, f)| Some((b.clone(), *f.get(k).or(f.last())?))));
        [p.world(LEFT.hand), p.world(RIGHT.hand)]
    }).collect())
}

fn ksanim(car: &Car, name: &str) -> Option<Vec<crate::ac1::ksanim::Track>> {
    let p = find_ci(&car.dir.join("animations"), name)?;
    crate::ac1::ksanim::read(&std::fs::read(p).ok()?).ok()
}

/// Frame `f` (fractional) of an AC1 clip as locals by node name.
fn ac1_frame(tr: &[crate::ac1::ksanim::Track], f: f64) -> HashMap<String, M4> {
    let mut out = HashMap::default();
    for t in tr {
        if t.frames.is_empty() {
            continue;
        }
        let n = t.frames.len();
        let x = f.clamp(0.0, (n - 1) as f64);
        let (a, b) = (x.floor() as usize, (x.ceil() as usize).min(n - 1));
        let m = if a == b { t.frames[a] } else { slerp_m(&t.frames[a], &t.frames[b], x - a as f64) };
        out.insert(t.node.clone(), m);
    }
    out
}

/// Orbit direction of a hand path about the car's forward axis.
fn orbit(a: V3, b: V3, c: V3) -> f64 {
    dot(cross(sub(a, c), sub(b, c)), [0.0, 0.0, 1.0]).signum()
}

/// Eye-to-head offset of a seated stock driver: AC1 DRIVEREYES minus the
/// retargeted A_Head over the fleet's Kunos road cars (ks_toyota_gt86,
/// ks_mazda_mx5_nd, ks_nissan_370z, ks_porsche_718_cayman_s, bmw_1m:
/// 0.05..0.14 m above, 0.03..0.13 m ahead of the head joint).
const EYE_ABOVE_HEAD: f64 = 0.09;
const EYE_AHEAD_OF_HEAD: f64 = 0.12;

/// Idle, handbrake and the paddles: moves made for the donor's car.
const DONOR_LAYERS: [u32; 5] = [110, 115, 112, 113, 114];

/// The bones of a clip as poses have them, frame by frame.
fn clip_of<'a>(poses: &[Pose], like: &'a [(String, Vec<M4>)]) -> Vec<(&'a str, Vec<M4>)> {
    like.iter().map(|(b, _)| (b.as_str(), poses.iter().map(|p| p.local.get(b).copied().unwrap_or(frame::I4)).collect())).collect()
}

/// No usable AC1 rig (a mod's driver_base_pos.knh that is a copy of some
/// car's node tree, w_datsun_240z): the donor's whole seated driver moved so
/// its head sits under car.ini DRIVEREYES, instead of left at the donor's
/// seat (its head came through the datsun's roof, on the wrong side).
#[allow(clippy::too_many_arguments)]
fn seat_at_eye(files: &mut Files, car: &Car, f: &Frame, pos_path: &str, donor_pos: &[(String, Vec<M4>)], rest: &Pose, why: &str, steer: (&str, &[(String, Vec<M4>)]), rim: Option<&Rim>) -> Result<Vec<String>> {
    let ci = car.ini("car.ini");
    let e = ci.nums("GRAPHICS", "DRIVEREYES");
    if e.len() < 3 {
        bail!("{why}, and car.ini has no DRIVEREYES");
    }
    let eye = f.evo([e[0], e[1], e[2]]);
    let head = rest.p("A_Head");
    let target = [eye[0], eye[1] - EYE_ABOVE_HEAD, eye[2] - EYE_AHEAD_OF_HEAD];
    let d = sub(target, head);
    let mut seat = rest.clone();
    let mut w = seat.world("A_Hips");
    w[12] += d[0];
    w[13] += d[1];
    w[14] += d[2];
    seat.set_world("A_Hips", &w);
    // his hands go round the donor's wheel: onto this car's
    let mut notes = Vec::new();
    let mut poses: Vec<Pose> = (0..steer.1.iter().map(|t| t.1.len()).max().unwrap_or(0)).map(|k| {
        let mut p = seat.clone();
        p.local.extend(steer.1.iter().filter_map(|(b, f)| Some((b.clone(), *f.get(k).or(f.last())?))));
        p
    }).collect();
    let arms: Vec<[Arm; 2]> = poses.iter().map(|p| [&LEFT, &RIGHT].map(|s| Arm { hand: p.world(s.hand), elbow: p.p(s.fore) })).collect();
    let moved = rim.filter(|_| poses.len() > 1).and_then(|r| onto_rim(&mut seat, &mut poses, &arms, r, &mut notes));
    if moved.is_some() {
        files.put(steer.0, encode_clip(&stem_of(steer.0), &clip_of(&poses, steer.1)));
    }
    let n = donor_pos.iter().map(|(_, fr)| fr.len()).max().unwrap_or(201).max(1);
    let tracks: Vec<(&str, Vec<M4>)> = donor_pos.iter().map(|(b, fr)| {
        let mut v = fr.clone();
        if b == "A_Hips" || moved.is_some() {
            v = vec![seat.local[b.as_str()]; n];
        }
        (b.as_str(), v)
    }).collect();
    files.put(pos_path, encode_clip(&stem_of(pos_path), &tracks));
    let h = seat.p("A_Head");
    notes.insert(0, format!("driver: {why} - the donor's driver moved under DRIVEREYES by ({:.2}, {:.2}, {:.2}): head ({:.2}, {:.2}, {:.2}); its hands stay the donor's",
        d[0], d[1], d[2], h[0], h[1], h[2]));
    Ok(notes)
}

pub fn write(files: &mut Files, id: &str, car: &Car, f: &Frame, rim: Option<&Rim>, lever: Option<&Lever>) -> Result<Vec<String>> {
    let base = format!("content\\cars\\{id}");
    let ap = format!("{base}\\{id}.actor");
    let mut actor = Msg::parse(files.get(&ap).ok_or_else(|| anyhow!("no actor"))?)?;
    let slots = slot_paths(&actor);
    let pos_path = slots.get(&109).cloned().ok_or_else(|| anyhow!("the donor has no driver position layer"))?;
    let steer_path = slots.get(&101).cloned().ok_or_else(|| anyhow!("the donor has no driver steer layer"))?;
    let donor_pos = read_anim(files, &pos_path).ok_or_else(|| anyhow!("{pos_path} unreadable"))?;
    let donor_steer = read_anim(files, &steer_path).ok_or_else(|| anyhow!("{steer_path} unreadable"))?;
    // the donor's seat: position frame 0, the steer clip's middle frame (grip)
    let parent: HashMap<String, String> = RIG.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let mut base_pose = Pose { local: HashMap::default(), parent: parent.clone() };
    for (b, fr) in &donor_pos {
        if let Some(m) = fr.first() {
            base_pose.local.insert(b.clone(), *m);
        }
    }
    let (ac1, why) = rig(car, f.datum);
    let Some(ac1) = ac1 else {
        let notes = seat_at_eye(files, car, f, &pos_path, &donor_pos, &base_pose, why, (&steer_path, &donor_steer), rim)?;
        // (they would put him back into the donor's seat)
        for s in DONOR_LAYERS {
            set_slot(&mut actor, s, None)?;
        }
        files.put(&ap, actor.encode());
        return Ok(notes);
    };
    let donor_rest = base_pose.clone();
    let mid = |fr: &Vec<M4>| fr[(fr.len() - 1) / 2];
    for (b, fr) in &donor_steer {
        if !fr.is_empty() {
            base_pose.local.insert(b.clone(), mid(fr));
        }
    }
    let donor_grip = base_pose.clone();
    for (b, _) in RIG {
        if !base_pose.local.contains_key(*b) {
            bail!("the donor's position layer lacks {b}");
        }
    }
    // AC1 steer clip
    let d3 = car.ini("driver3d.ini");
    let steer_name = d3.get("STEER_ANIMATION", "NAME").unwrap_or("steer.ksanim").to_string();
    let lock = d3.num("STEER_ANIMATION", "LOCK").unwrap_or(360.0).abs().max(30.0);
    let steer = ksanim(car, &steer_name);
    let mut notes = Vec::new();
    // seat
    let jt0 = match &steer {
        Some(tr) => ac1.joints(&ac1_frame(tr, (tr.iter().map(|t| t.frames.len()).max().unwrap_or(1) - 1) as f64 / 2.0)),
        None => ac1.joints(&HashMap::default()),
    };
    let mut seat = base_pose.clone();
    solve_body(&mut seat, &jt0)?;
    let hips = seat.p("A_Hips");
    let head = seat.p("A_Head");
    notes.push(format!("driver: stock driver seated per {}: hips ({:.2}, {:.2}, {:.2}), head ({:.2}, {:.2}, {:.2}); hands {:.3} / {:.3} m from the AC1 wrists",
        if why.is_empty() { "driver_base_pos.knh" } else { "AC1's driver model and steer clip" },
        hips[0], hips[1], hips[2], head[0], head[1], head[2],
        len(sub(seat.p("LeftHand"), j(&jt0, "RIG_HAND_L")?)), len(sub(seat.p("RightHand"), j(&jt0, "RIG_HAND_R")?))));
    // steer: 201 frames, -360..+360
    let n_out = 201usize;
    let mut poses: Vec<Pose> = Vec::with_capacity(n_out);
    // where the clip wants the hands (the arms may be too short) and elbows
    let mut arms: Vec<[Arm; 2]> = Vec::with_capacity(n_out);
    match &steer {
        Some(tr) => {
            let n = tr.iter().map(|t| t.frames.len()).max().unwrap_or(1);
            let m = (n - 1) as f64 / 2.0;
            // orbit direction: AC1 per frame vs the donor per frame
            let jm = ac1.joints(&ac1_frame(tr, m));
            let jk = ac1.joints(&ac1_frame(tr, (m + (n as f64 / 20.0).max(1.0)).min((n - 1) as f64)));
            let c = lerp(j(&jm, "RIG_HAND_L")?, j(&jm, "RIG_HAND_R")?, 0.5);
            let s_ac1 = orbit(j(&jm, "RIG_HAND_L")?, j(&jk, "RIG_HAND_L")?, c);
            let dl = donor_steer.iter().find(|(b, _)| b == "LeftHand").map(|x| x.1.clone());
            let s_evo = match dl {
                Some(fr) if fr.len() > 10 => {
                    let mut a = donor_rest.clone();
                    let mut b = donor_rest.clone();
                    for (bn, frs) in &donor_steer {
                        a.local.insert(bn.clone(), frs[(frs.len() - 1) / 2]);
                        b.local.insert(bn.clone(), frs[((frs.len() - 1) / 2 + 10).min(frs.len() - 1)]);
                    }
                    let cc = lerp(a.p("LeftHand"), a.p("RightHand"), 0.5);
                    orbit(a.p("LeftHand"), b.p("LeftHand"), cc)
                }
                _ => 1.0,
            };
            let sign = if s_ac1 == s_evo || s_ac1 == 0.0 { 1.0 } else { -1.0 };
            let at = |deg: f64| -> f64 { (sign * deg.clamp(-lock, lock) / lock + 1.0) * m };
            for kf in 0..n_out {
                let ang = -360.0 + 720.0 * kf as f64 / (n_out - 1) as f64;
                let ja = ac1.joints(&ac1_frame(tr, at(ang)));
                let w = ((ang.abs() - 180.0) / 180.0).clamp(0.0, 1.0);
                let w = w * w * (3.0 - 2.0 * w);
                let jt: HashMap<String, V3> = if w > 0.0 {
                    let jb = ac1.joints(&ac1_frame(tr, at(ang - 360.0 * ang.signum())));
                    ja.iter().map(|(k, v)| (k.clone(), lerp(*v, jb.get(k).copied().unwrap_or(*v), w))).collect()
                } else {
                    ja
                };
                let mut p = seat.clone();
                for (b, _) in &donor_steer {
                    p.local.insert(b.clone(), donor_grip.local[b]);
                }
                // fingers stay the donor's grip; arms onto this frame's hands
                for b in ["LEFT_Shoulder", "LeftArm", "LeftForeArm", "LeftHand", "RIGHT_Shoulder", "RightArm", "RighttForeArm", "RightHand"] {
                    p.local.insert(b.to_string(), seat.local[b]);
                }
                solve_arm(&mut p, &jt, &LEFT)?;
                solve_arm(&mut p, &jt, &RIGHT)?;
                arms.push([wanted(&p, &jt, &LEFT)?, wanted(&p, &jt, &RIGHT)?]);
                poses.push(p);
            }
            notes.push(format!("driver: steer layer from {steer_name} (LOCK {lock:.0}, {n} frames) as a full turn, 201 frames{}", if lock < 359.0 || lock > 361.0 { ", faded to the pose one turn back past 180 deg" } else { "" }));
        }
        None => {
            // no AC1 clip: the seat, arms held (the wheel turns under the grip)
            poses = vec![seat.clone(); n_out];
            arms = vec![[wanted(&seat, &jt0, &LEFT)?, wanted(&seat, &jt0, &RIGHT)?]; n_out];
            notes.push("driver: no AC1 steer clip - hands held at the seat pose".into());
        }
    }
    let moved = rim.and_then(|r| onto_rim(&mut seat, &mut poses, &arms, r, &mut notes));
    let names_pos: Vec<String> = donor_pos.iter().map(|(b, _)| b.clone()).collect();
    let pos_frames = donor_pos.iter().map(|(_, fr)| fr.len()).max().unwrap_or(201).max(1);
    let tracks: Vec<(&str, Vec<M4>)> = names_pos.iter().map(|b| (b.as_str(), vec![seat.local[b]; pos_frames])).collect();
    files.put(&pos_path, encode_clip(&stem_of(&pos_path), &tracks));
    files.put(&steer_path, encode_clip(&stem_of(&steer_path), &clip_of(&poses, &donor_steer)));
    // pedals: the donor's motion relative to its seat, on ours
    let mut pedal_notes = Vec::new();
    // (the clutch slot stays empty, as on stock: the brake layer already
    // drives the left leg and a second one would override it)
    for (slot, what) in [(102u32, "accelerator"), (103, "brake")] {
        let Some(path) = slots.get(&slot).cloned() else { continue };
        let Some(clip) = read_anim(files, &path) else { continue };
        let mut out: Vec<(String, Vec<M4>)> = Vec::new();
        let mut moved = 0.0f64;
        for (b, fr) in &clip {
            let rest = donor_rest.local.get(b).copied().unwrap_or(frame::I4);
            let inv = frame::inv(&rest).unwrap_or(frame::I4);
            let ours = seat.local.get(b).copied().unwrap_or(rest);
            let v: Vec<M4> = fr.iter().map(|m| {
                let d = frame::mul(m, &inv);
                frame::mul(&d, &ours)
            }).collect();
            for m in &v {
                moved = moved.max((0..12).map(|i| (m[i] - ours[i]).abs()).fold(0.0, f64::max));
            }
            out.push((b.clone(), v));
        }
        let refs: Vec<(&str, Vec<M4>)> = out.iter().map(|(a, b)| (a.as_str(), b.clone())).collect();
        files.put(&path, encode_clip(&stem_of(&path), &refs));
        pedal_notes.push(format!("{what} {} tracks (rotation up to {:.2})", out.len(), moved));
    }
    notes.push(format!("driver: pedal layers {}", pedal_notes.join(", ")));
    // H-shifter from AC1 shift.ksanim
    let shift = ksanim(car, "shift.ksanim");
    let approach = slots.get(&107).cloned();
    let change = slots.get(&105).cloned();
    let mut shifted = false;
    if let (Some(tr), Some(ap_path), Some(ch_path)) = (&shift, &approach, &change) {
        let n = tr.iter().map(|t| t.frames.len()).max().unwrap_or(1);
        let moves = |nm: &str| tr.iter().any(|t| t.node == nm && t.frames.iter().any(|m| (0..16).any(|i| (m[i] - t.frames[0][i]).abs() > 1e-3)));
        // AC1 moves the right arm, the left one with INVERT_SHIFTING_HANDS; a
        // clip where only the other one goes anywhere means that one
        let invert = d3.num("SHIFT_ANIMATION", "INVERT_SHIFTING_HANDS").unwrap_or(0.0) > 0.0;
        let goes = |s: &&Side| moves(&format!("DRIVER:{}", s.a_arm)) || moves(&format!("DRIVER:{}", s.a_hand));
        let side = if invert { [&LEFT, &RIGHT] } else { [&RIGHT, &LEFT] }.into_iter().find(goes);
        if let Some(sd) = side {
            // AC1 plays only the tracks from RIG_Clave_R (_L) down, blended in
            // over the steer clip's pose (acs.exe binds the shift clip to that
            // node's subtree, 0xf978b and 0x208b80). A clip of another car has
            // its whole driver, in that car's seat (up to 2.5 m away, 85
            // mods): the arm alone is what AC1 shows. (On Kunos' cars the two
            // clips have one body to 3 cm and it is all the same.)
            let alone = |f: f64| -> HashMap<String, M4> {
                let mut m = steer.as_ref().map(|s| ac1_frame(s, (s.iter().map(|t| t.frames.len()).max().unwrap_or(1) - 1) as f64 / 2.0)).unwrap_or_default();
                m.extend(ac1_frame(tr, f).into_iter().filter(|(n, _)| ["RIG_Clave", "Arm", "HAND_"].iter().any(|a| n.contains(a))));
                m
            };
            let elsewhere = len(sub(j(&ac1.joints(&alone(0.0)), sd.a_hand)?, j(&ac1.joints(&ac1_frame(tr, 0.0)), sd.a_hand)?)) > 0.05;
            let whole = |f: f64| ac1.joints(&ac1_frame(tr, f));
            let end = (n - 1) as f64;
            // some of those clips were made on this car's lever all the same,
            // with a driver who sits elsewhere: then the hand goes there
            let right = std::ptr::eq(sd, &RIGHT) as usize;
            let holds = |jt: HashMap<String, V3>| -> Result<V3> {
                let mut p = seat.clone();
                solve_arm(&mut p, &jt, sd)?;
                Ok(grip(&p.world(sd.hand), right))
            };
            let off = |p: V3| lever.map_or(f64::MAX, |l| l.off(p));
            let (arm_off, whole_off) = if elsewhere { (off(holds(ac1.joints(&alone(end)))?), off(holds(whole(end))?)) } else { (0.0, 0.0) };
            let own_lever = made_for_it(whole_off, arm_off);
            // (it starts as the one that starts nearer to the hand on the wheel)
            let wheel = grip(&arms[(n_out - 1) / 2][right].hand, right);
            let from_whole = own_lever && len(sub(holds(whole(0.0))?, wheel)) <= len(sub(holds(ac1.joints(&alone(0.0)))?, wheel));
            let at = |f: f64| {
                if !elsewhere || from_whole {
                    return whole(f);
                }
                let mut a = ac1.joints(&alone(f));
                if own_lever {
                    let (b, k) = (whole(f), ease(f / end));
                    a.iter_mut().for_each(|(n, v)| *v = lerp(*v, b[n], k));
                }
                a
            };
            let dn = read_anim(files, ap_path).map(|c| c.len()).unwrap_or(22);
            let arm_bones: Vec<String> = RIG.iter().map(|x| x.0.to_string()).filter(|b| {
                let mut q = b.clone();
                loop {
                    if q == sd.clave {
                        return true;
                    }
                    match parent.get(&q) { Some(p) if !p.is_empty() => q = p.clone(), _ => return false }
                }
            }).collect();
            let _ = dn;
            let frames_ap = 32usize;
            let mut ap_tracks: Vec<Vec<M4>> = vec![Vec::new(); arm_bones.len()];
            let mut last = seat.clone();
            let mut first: Option<V3> = None;
            for kf in 0..frames_ap {
                let fa = (n - 1) as f64 * kf as f64 / (frames_ap - 1) as f64;
                let jt = at(fa);
                let mut p = seat.clone();
                solve_arm(&mut p, &jt, sd)?;
                if let Some(m) = &moved {
                    let w = wanted(&p, &jt, sd)?;
                    let first = *first.get_or_insert(pos(&w.hand));
                    let rest = pos(&arms[(n_out - 1) / 2][right].hand);
                    let end = at(end);
                    m.on_the_way(&mut p, &w, sd, right, first, rest, j(&end, sd.a_hand)?);
                }
                for (ti, b) in arm_bones.iter().enumerate() {
                    ap_tracks[ti].push(p.local[b]);
                }
                last = p;
            }
            let at: Vec<(&str, Vec<M4>)> = arm_bones.iter().zip(ap_tracks).map(|(b, v)| (b.as_str(), v)).collect();
            files.put(ap_path, encode_clip(&stem_of(ap_path), &at));
            let ch: Vec<(&str, Vec<M4>)> = arm_bones.iter().map(|b| (b.as_str(), vec![last.local[b]; 22])).collect();
            files.put(ch_path, encode_clip(&stem_of(ch_path), &ch));
            shifted = true;
            notes.push(format!("driver: H-shifter layers from shift.ksanim ({} hand{})", if std::ptr::eq(sd, &LEFT) { "left" } else { "right" },
                match (elsewhere, own_lever) {
                    (true, true) => format!(", the clip's driver sits in another seat but its hand ends {:.0} cm from this car's lever (by its arm alone {:.0} cm): it goes there", whole_off * 100.0, arm_off * 100.0),
                    (true, false) => ", its arm on this car's driver: the clip's own sits in another seat".into(),
                    _ => String::new(),
                }));
        }
    }
    let mut emptied = DONOR_LAYERS.to_vec();
    if !shifted {
        emptied.extend([105, 106, 107]);
    }
    for s in &emptied {
        set_slot(&mut actor, *s, None)?;
        if let Some(p) = slots.get(s) {
            // shared files (up / down use one clip) only go when nothing else names them
            if !slots.iter().any(|(k, v)| v == p && !emptied.contains(k)) {
                files.remove(p);
            }
        }
    }
    // race cars get the racing outfit (stock race cars set the mechanical
    // presets' driver_model_type f18 and the actor's f200 to Racing)
    let racing = crate::car::exhaust::race_car(car);
    if racing {
        actor.msg_mut(103)?.set_varint(200, 1);
        for p in files.under(&format!("{base}\\presets")) {
            if !p.to_lowercase().ends_with(".mechanicalcarpreset") {
                continue;
            }
            let Some(mut m) = files.get(&p).and_then(|b| Msg::parse(b).ok()) else { continue };
            m.remove(18);
            let at = m.fields.iter().position(|f| f.num > 18).unwrap_or(m.fields.len());
            m.fields.insert(at, crate::io::pb::Field { num: 18, val: Val::Varint(1) });
            files.put(&p, m.encode());
        }
    }
    files.put(&ap, actor.encode());
    notes.push(format!("driver: {} outfit; idle / handbrake / paddle layers emptied{}", if racing { "racing" } else { "street" },
        if shifted { "" } else { ", no AC1 shift clip: H-shifter layers emptied" }));
    Ok(notes)
}

fn stem_of(p: &str) -> String {
    let n = p.rsplit('\\').next().unwrap_or(p);
    n.trim_end_matches(".animation").to_string()
}

/// Point driver slot `slot` at `path` (None = no clip; the slot and its
/// play type stay).
fn set_slot(actor: &mut Msg, slot: u32, path: Option<&str>) -> Result<()> {
    let car = actor.msg_mut(103)?;
    let da = car.msg_mut(31)?;
    let i = match da.fields.iter().position(|f| f.num == slot) {
        Some(i) => i,
        None => {
            da.push(slot, Val::Msg(Msg::default()));
            da.fields.len() - 1
        }
    };
    let s = da.open(i)?;
    s.remove(1);
    let mut a = Msg::default();
    if let Some(p) = path {
        a.set_str(1, p);
    }
    s.fields.insert(0, crate::io::pb::Field { num: 1, val: Val::Msg(a) });
    // the legacy mirror (slot - 100: {f1 path}) the donor's actor also carries
    if let Some(j) = da.fields.iter().position(|f| f.num == slot - 100) {
        let mut l = Msg::default();
        l.set_str(1, path.unwrap_or(""));
        da.fields[j].val = Val::Msg(l);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotations() {
        let r = from_to([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let v = rmul([1.0, 0.0, 0.0], &r);
        assert!((v[1] - 1.0).abs() < 1e-9 && v[0].abs() < 1e-9);
        let a = twist_angle([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert!((a - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    }

    #[test]
    fn a_shift_clip_made_on_the_cars_own_lever_is_kept() {
        // the Monster, the Aasbo A90 and the Golf R; the Impala, the viper,
        // a name that is no lever, and a car that names none
        assert!([(0.006, 0.29), (0.002, 0.11), (0.012, 0.059)].iter().all(|d| made_for_it(d.0, d.1)));
        assert!(![(0.37, 0.029), (0.049, 0.05), (0.62, 0.66), (f64::MAX, f64::MAX)].iter().any(|d| made_for_it(d.0, d.1)));
    }

    #[test]
    fn two_bone_ik_reaches() {
        let parent: HashMap<String, String> = [("a", ""), ("b", "a"), ("c", "b")].iter().map(|(x, y)| (x.to_string(), y.to_string())).collect();
        let mut p = Pose { local: HashMap::default(), parent };
        p.local.insert("a".into(), frame::I4);
        p.local.insert("b".into(), frame::translation([0.3, 0.0, 0.0]));
        p.local.insert("c".into(), frame::translation([0.25, 0.0, 0.0]));
        p.ik("a", "b", "c", [0.2, 0.3, 0.1], [0.0, 1.0, 0.0]);
        let e = p.p("c");
        assert!(len(sub(e, [0.2, 0.3, 0.1])) < 1e-6, "{e:?}");
        assert!((len(p.p("b")) - 0.3).abs() < 1e-9);
    }
}
