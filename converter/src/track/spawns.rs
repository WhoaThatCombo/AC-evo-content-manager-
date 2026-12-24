//! Spawn points (grid, pit / box, hotlap) and timing gates of one layout.
//!
//! Game facts (stock containers, ACECM `protos\Scene.proto.txt`):
//! - "Start Pos" entities, f50.f104 StartingPositionData: f6 packed types
//!   (3 grid, 4 pit, 5 box; a slot may carry 4 and 5 together), f2 slot
//!   number (absent for 0), f4 tags (empty). Stock hotlap starts are type 3
//!   without a slot. Stock spawns sit on the road (measured: 0.00..0.10 m
//!   above it on oulton_park and kyalami); the car's forward is local +Z.
//! - Stock pit containers hold pit slots in the lane (type 4) and boxes in
//!   the garages (type 5).
//! - Timing: one "Zone" entity, f50.f112 ZoneActorData {f30 debug, f1000
//!   ZoneData {f1 one ZoneGeometricData per gate: 4 corner transforms
//!   (positions; rotation below), f21
//!   colour, f22 render height 0.8; f2 instance {f100 timelines}}}. The
//!   gates are in lap order with the start / finish line LAST (stock: the
//!   last gate lies at distance 0 / lap length of the ideal line, the
//!   others at the sector splits). Stock gates are thin quads 26..50 m
//!   wide and 0.7..2.4 m deep.
//! - Gates per layout (the 36 stock `timelines_*` containers, 2026-12): 3
//!   on most, 2 on fuji gp and the nurburgring sprint, 1 on cota club,
//!   the mullenbachschleife and the oldtimer layout, none (an empty file)
//!   on the point-to-point nordschleife_btg: a gate is a sector, so a
//!   layout takes as many as AC1 has time lines (Zandvoort 2, touge
//!   tracks 1).
//! - Corner rotation (same set): every finish gate's corners and about a
//!   third of the sector gates' carry none; the rest carry the editor's
//!   gizmo orientation - yaws and flips that agree with neither the gate's
//!   across nor its depth axis (cota national's corners are upside down).
//!   A corner is a point; ours carry none, like every finish line.
//! - Point-to-point (AC1 AC_AB_START / AC_AB_FINISH, Deals Gap): the game
//!   has no such timing (nordschleife_btg drives untimed); the AC1 time
//!   line stays the one gate.
//!
//! - Rotation (checked against stock brands_hatch, 2026-10): its pit
//!   container (174.87, 67.33, 174.14) x pit_spawn_0 (-1.32, 2.27, -1.78)
//!   is upright, heading 114.8 deg; ours for the same pit, written in world
//!   space, (-179.94, 64.78, -179.94): upright, heading 115.2 deg.
//!   `validate::lines` checks every spawn is upright and faces its line.
//!
//! AC1 inputs: `AC_START_n`, `AC_PIT_n`, `AC_HOTLAP_START_n`,
//! `AC_TIME_n_L` / `_R` (n = 0 is the start / finish line). Dummies point
//! along their local +Z.
//!
//! Ours: a spawn is snapped to the highest track surface under its dummy
//! (from 3 m above to 20 m below: AC1 drops cars from dummies that may
//! float metres up; Barber's hotlap start is 6.7 m above the road), else
//! to any surface there, and lifted 0.05 m; duplicates (within 0.5 m) appear once, in AC1 order. A
//! track without `AC_PIT_n` gets its pit and box spawns on the grid slots.
//! Without `AC_START_n` (free-roam and touge tracks, whose `AC_PIT_n` are
//! parking places facing anywhere) the grid is laid along the AI line
//! behind the start / finish line (two columns 5 m apart, 8 m per row; as
//! many slots as pit places, at most 24), the pit places kept as pit / box
//! spawns; without an AI line, on the pit slots. With neither dummy, grid
//! and pits are laid along the AI line. Without a hotlap dummy the hotlap start is grid slot 0. A gate is
//! the AC1 line widened by 3 m each side, 0.9 m deep; without AC1 time
//! lines one start / finish gate is laid across the AI line's first point,
//! or, without an AI line, 10 m ahead of grid slot 0.

use super::ground::Ground;
use super::scan::{norm3, Dummy, Layout};
use super::scene::{euler_of, transform, Entity, SceneBuilder};
use crate::io::pb::{Msg, Val};

/// Height above the snapped ground (ours).
pub const CLEARANCE: f32 = 0.05;
/// Snap reach above the dummy, and how far below it ground is searched (ours).
const REACH: f32 = 3.0;
const DROP: f32 = 20.0;

#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub pos: [f32; 3],
    pub fwd: [f32; 3],
    pub up: [f32; 3],
    /// snapped to the ground (false = kept at the AC1 height)
    pub snapped: bool,
}

#[derive(Clone, Debug)]
pub struct Gate {
    /// AC1 line number (0 = start / finish)
    pub n: u32,
    /// corners, world space
    pub corners: [[f32; 3]; 4],
    pub fwd: [f32; 3],
}

#[derive(Clone, Debug, Default)]
pub struct Spawns {
    pub grid: Vec<Spot>,
    /// pit-lane slots, written with types 4 + 5 (pit and box)
    pub pits: Vec<Spot>,
    pub hotlap: Vec<Spot>,
    /// in the game's order (start / finish last)
    pub gates: Vec<Gate>,
    pub notes: Vec<String>,
    /// no AC_START_n and no AI line: the grid stands on the AC1 parking
    /// places (`regrid_on_traced` moves it onto a traced line)
    pub grid_on_pits: bool,
    /// the start / finish gate was laid ahead of grid slot 0 (no AC1 time
    /// lines, no AI line)
    pub gate_laid: bool,
}

fn numbered<'a>(l: &'a Layout, prefix: &str) -> Vec<(u32, &'a Dummy)> {
    let p = prefix.to_uppercase();
    let mut v: Vec<(u32, &Dummy)> = l.dummies.iter().filter_map(|d| {
        let u = d.name.to_uppercase();
        let rest = u.strip_prefix(&p)?;
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        (!digits.is_empty() && digits.len() == rest.len()).then(|| (digits.parse().ok(), d)).and_then(|(n, d)| n.map(|n| (n, d)))
    }).collect();
    v.sort_by_key(|x| x.0);
    v
}

pub fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Half the footprint a spawn's up vector is fitted over (ours: a car's
/// wheel track and wheelbase, roughly).
const HALF_TRACK: f32 = 0.8;
const HALF_BASE: f32 = 1.3;

/// The ground's up vector under a car at `p` facing `fwd`: the plane of
/// the ground under its four corners (how the game itself sets a car down:
/// four rays down from the corners of its box), else `fallback` (the
/// normal of the one triangle under the centre: a kerb's or a drain's
/// slope, which tilts the car).
fn footprint_up(g: &Ground, p: [f32; 3], fwd: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let f = norm3([fwd[0], 0.0, fwd[2]]);
    let l = [f[2], 0.0, -f[0]];
    let at = |a: f32, b: f32| -> Option<[f32; 3]> {
        let (x, z) = (p[0] + f[0] * a + l[0] * b, p[2] + f[2] * a + l[2] * b);
        g.below(x, p[1] + 1.0, z).filter(|h| (h.y - p[1]).abs() < 1.0).map(|h| [x, h.y, z])
    };
    let (Some(fl), Some(fr), Some(rl), Some(rr)) = (at(HALF_BASE, HALF_TRACK), at(HALF_BASE, -HALF_TRACK), at(-HALF_BASE, HALF_TRACK), at(-HALF_BASE, -HALF_TRACK)) else { return fallback };
    let fw = [0, 1, 2].map(|k| (fl[k] + fr[k] - rl[k] - rr[k]) * 0.5);
    let sd = [0, 1, 2].map(|k| (fl[k] + rl[k] - fr[k] - rr[k]) * 0.5);
    // local +X (left) x +Y = +Z: up = forward x left
    let up = norm3([fw[1] * sd[2] - fw[2] * sd[1], fw[2] * sd[0] - fw[0] * sd[2], fw[0] * sd[1] - fw[1] * sd[0]]);
    if up[1] > 0.0 { up } else { fallback }
}

pub(crate) fn snap(g: &Ground, p: [f32; 3], fwd: [f32; 3]) -> Spot {
    // AC1 drops cars from their dummy: the drivable surface just under it
    // (up to DROP below, REACH above), else any surface under it
    let hs = g.hits(p[0], p[2]);
    let under = |drivable: bool| hs.iter().filter(|h| (!drivable || h.drivable) && h.y <= p[1] + REACH && h.y >= p[1] - DROP)
        .max_by(|a, b| a.y.partial_cmp(&b.y).unwrap()).copied();
    match under(true).or_else(|| under(false)) {
        Some(h) => {
            let pos = [p[0], h.y + CLEARANCE, p[2]];
            Spot { pos, fwd, up: footprint_up(g, [p[0], h.y, p[2]], fwd, h.normal), snapped: true }
        }
        None => Spot { pos: p, fwd, up: [0.0, 1.0, 0.0], snapped: false },
    }
}

fn dedup(v: Vec<Spot>) -> Vec<Spot> {
    let mut out: Vec<Spot> = Vec::new();
    for s in v {
        if !out.iter().any(|o| dist3(o.pos, s.pos) < 0.5) {
            out.push(s);
        }
    }
    out
}

/// Grid rows along the AI line (ours): 8 m apart, the first 10 m behind
/// the start, two columns 2.5 m either side of the line.
const ROW: f32 = 8.0;
const FIRST_ROW: f32 = 10.0;
const COLUMN: f32 = 2.5;

/// Spots along the AI line behind the start / finish (synthetic grid):
/// `start` = the start's distance along the line (None = its first point).
/// A closed line wraps past its first point; an open one (a hill climb, a
/// touge) keeps every row on the line, the grid moved forward from the
/// first point when it would not fit behind the start.
fn along_line(l: &Layout, g: &Ground, n: usize, start: Option<f32>) -> Vec<Spot> {
    match &l.fast_lane {
        Some(ai) => along_ai(ai, g, n, start),
        None => Vec::new(),
    }
}

pub(crate) fn along_ai(ai: &crate::ac1::ai::AiLine, g: &Ground, n: usize, start: Option<f32>) -> Vec<Spot> {
    let pts: Vec<[f32; 3]> = ai.points.iter().map(|p| p.pos).collect();
    if pts.len() < 4 || n == 0 {
        return Vec::new();
    }
    let total = ai.length();
    let closed = dist3(pts[0], pts[pts.len() - 1]) < 50.0;
    // two columns need 0.9 m of road beyond each of them (the narrowest
    // point within 100 m of the start decides, AC1 line sides)
    let s_ref = start.unwrap_or(0.0);
    let narrow = ai.points.iter().zip(&ai.extra).filter(|(p, _)| {
        let d = (s_ref - p.dist).rem_euclid(total.max(1.0));
        d < 100.0 + FIRST_ROW
    }).any(|(_, e)| e.side_left > 0.0 && e.side_right > 0.0 && e.side_left.min(e.side_right) < 1.2 + 0.9);
    let single = narrow;
    let rows = if single { n } else { n.div_ceil(2) };
    let back = FIRST_ROW + ROW * (rows - 1) as f32;
    let mut s0 = start.unwrap_or(0.0);
    if !closed {
        // the last row at least 5 m from the line's first point; and the
        // grid must fit on the line at all
        if back + 5.0 > total {
            return Vec::new();
        }
        s0 = s0.max(back + 5.0);
    }
    let mut out = Vec::new();
    for k in 0..n {
        let row = if single { k } else { k / 2 };
        let d = (s0 - FIRST_ROW - ROW * row as f32).rem_euclid(total.max(1.0));
        let i = ai.points.iter().rposition(|p| p.dist <= d).unwrap_or(0);
        let (a, b) = if i + 1 < pts.len() { (i, i + 1) } else { (i - 1, i) };
        let f = norm3([pts[b][0] - pts[a][0], 0.0, pts[b][2] - pts[a][2]]);
        let j = (i + 1).min(pts.len() - 1);
        let t = ((d - ai.points[i].dist) / (ai.points[j].dist - ai.points[i].dist).max(1e-3)).clamp(0.0, 1.0);
        let c = [pts[i][0] + (pts[j][0] - pts[i][0]) * t, pts[i][1] + (pts[j][1] - pts[i][1]) * t, pts[i][2] + (pts[j][2] - pts[i][2]) * t];
        // the columns stay on the road: a car's half width + 0.3 m inside
        // the AC1 line's edges; a road too narrow for two side by side
        // (a touge) takes the grid in single file
        let (sl, sr) = ai.extra.get(i).map(|e| (e.side_left, e.side_right)).filter(|(a, b)| *a > 0.0 && *b > 0.0).unwrap_or((COLUMN + 1.2, COLUMN + 1.2));
        let (cl, cr) = ((sl - 1.2).min(COLUMN), (sr - 1.2).min(COLUMN));
        let side = if single { 0.0 } else if k % 2 == 0 { cl } else { -cr };
        // local +X = up x forward = (fz, 0, -fx)
        let p = [c[0] + side * f[2], c[1] + 1.0, c[2] - side * f[0]];
        out.push(snap(g, p, f));
    }
    out
}

/// The AI line's distance at the start / finish gate (its nearest point).
fn start_distance(l: &Layout, gates: &[Gate]) -> Option<f32> {
    let ai = l.fast_lane.as_ref()?;
    let sf = gates.iter().find(|x| x.n == 0)?;
    let c = sf.corners.iter().fold([0f32; 3], |a, p| [a[0] + p[0] / 4.0, a[1] + p[1] / 4.0, a[2] + p[2] / 4.0]);
    ai.points.iter().min_by(|a, b| dist3(a.pos, c).partial_cmp(&dist3(b.pos, c)).unwrap()).map(|p| p.dist)
}

/// The spawns and gates of layout `l` on its ground.
pub fn build(l: &Layout, g: &Ground) -> Spawns {
    let mut s = Spawns::default();
    let spots = |prefix: &str| -> Vec<Spot> { dedup(numbered(l, prefix).into_iter().map(|(_, d)| snap(g, d.position(), d.forward())).collect()) };
    // a place with nothing under it is left out (dm_ahvenisto has one of 36
    // pits): a car put there gets no load and its session never starts
    let mut dropped = 0;
    let mut grounded = |v: Vec<Spot>| -> Vec<Spot> {
        let on: Vec<Spot> = v.iter().copied().filter(|x| x.snapped).collect();
        dropped += v.len() - on.len();
        on
    };
    let mut grid = grounded(spots("AC_START_"));
    let mut pits = grounded(spots("AC_PIT_"));
    let hot = grounded(spots("AC_HOTLAP_START_"));
    if dropped > 0 {
        s.notes.push(format!("{dropped} AC1 spawn(s) have no ground from {REACH} m above to {DROP} m below: left out"));
    }
    let gates_ac1 = gates(l, g);
    if grid.is_empty() && !pits.is_empty() {
        // free-roam and touge tracks: AC_PIT_n are parking places (a car
        // park, a lay-by), facing anywhere; a race grid on them starts
        // cars sideways or backwards. The grid goes on the road behind the
        // start / finish, as many slots as AC1 pit places (at most 24).
        let n = pits.len().min(24);
        grid = along_line(l, g, n, start_distance(l, &gates_ac1));
        if grid.is_empty() {
            s.notes.push("no AC_START_n and no AI line to lay a grid on: the grid is laid on the pit slots".into());
            grid = pits.clone();
            s.grid_on_pits = true;
        } else {
            s.notes.push(format!("no AC_START_n: a {}-slot grid is laid along the AI line behind the start (the AC1 pit places stay pit / box spawns)", grid.len()));
        }
    }
    if pits.is_empty() && !grid.is_empty() {
        s.notes.push("no AC_PIT_n: pit and box spawns are laid on the grid slots".into());
        pits = grid.clone();
    }
    if grid.is_empty() {
        grid = along_line(l, g, 20, start_distance(l, &gates_ac1));
        pits = grid.clone();
        if !grid.is_empty() {
            s.notes.push("no AC_START_n / AC_PIT_n: grid and pits laid along the AI line".into());
        }
    }
    s.hotlap = if hot.is_empty() { grid.first().copied().into_iter().collect() } else { hot };
    let unsnapped = grid.iter().chain(&pits).chain(&s.hotlap).filter(|x| !x.snapped).count();
    if unsnapped > 0 {
        s.notes.push(format!("{unsnapped} spawn(s) found no ground from {REACH} m above to {DROP} m below: kept at the AC1 height"));
    }
    s.grid = grid;
    s.pits = pits;
    s.gates = gates_ac1;
    if s.gates.is_empty() {
        // no AC1 time lines and no AI line: one start / finish line 10 m
        // ahead of grid slot 0, 30 m wide, so every mode has a lap line
        if let Some(gt) = gate_ahead(&s.grid, g) {
            s.gates.push(gt);
            s.gate_laid = true;
            s.notes.push("no AC1 time lines or AI line: a start / finish line is laid 10 m ahead of grid slot 0".into());
        }
    }
    s
}

fn gate_ahead(grid: &[Spot], g: &Ground) -> Option<Gate> {
    let p = grid.first()?;
    let f = norm3([p.fwd[0], 0.0, p.fwd[2]]);
    let c = [p.pos[0] + f[0] * 10.0, p.pos[1], p.pos[2] + f[2] * 10.0];
    let a = [c[0] + f[2] * 12.0, c[1], c[2] - f[0] * 12.0];
    let b = [c[0] - f[2] * 12.0, c[1], c[2] + f[0] * 12.0];
    Some(gate(0, a, b, Some(f), g))
}

/// A grid left on the AC1 parking places (no AC_START_n, no AI line) moves
/// onto the centre line traced from its slot 0 (gameplay::lines), as many
/// slots as before: parking places face anywhere, and fd_texas2020's 32
/// angled slots started the race sideways (game-check: 30 spawns 81..131
/// deg off the line). A laid start / finish gate follows the new slot 0.
/// The parking places stay the pit / box spawns. Returns whether it moved.
pub fn regrid_on_traced(s: &mut Spawns, line: &super::ai::Line, g: &Ground) -> bool {
    if !s.grid_on_pits || line.samples.len() < 4 {
        return false;
    }
    use crate::ac1::ai::{AiExtra, AiLine, AiPoint};
    let ai = AiLine {
        version: 7,
        points: line.samples.iter().enumerate().map(|(i, p)| AiPoint { pos: p.pos, dist: p.dist, id: i as i32 }).collect(),
        extra: line.samples.iter().map(|p| AiExtra { side_left: p.sides[0], side_right: p.sides[1], ..Default::default() }).collect(),
    };
    let grid = along_ai(&ai, g, s.grid.len().min(24), None);
    if grid.is_empty() {
        return false;
    }
    let first_was_hot = s.hotlap.len() == 1 && s.grid.first().map_or(false, |p| p.pos == s.hotlap[0].pos);
    s.notes.push(format!("the grid moved off the parking places onto the traced centre line: {} slot(s)", grid.len()));
    s.grid = grid;
    s.grid_on_pits = false;
    if first_was_hot {
        s.hotlap = s.grid.first().copied().into_iter().collect();
    }
    if s.gate_laid {
        if let Some(gt) = gate_ahead(&s.grid, g) {
            s.gates = vec![gt];
        }
    }
    true
}

fn ground_y(g: &Ground, p: [f32; 3]) -> f32 {
    g.nearest(p[0], p[1], p[2]).filter(|h| (h.y - p[1]).abs() < 10.0).map(|h| h.y).unwrap_or(p[1])
}

fn ai_forward(l: &Layout, at: [f32; 3]) -> Option<[f32; 3]> {
    let ai = l.fast_lane.as_ref()?;
    let n = ai.points.len();
    if n < 2 {
        return None;
    }
    let i = (0..n).min_by(|&a, &b| dist3(ai.points[a].pos, at).partial_cmp(&dist3(ai.points[b].pos, at)).unwrap())?;
    let (a, b) = if i + 1 < n { (ai.points[i].pos, ai.points[i + 1].pos) } else { (ai.points[i - 1].pos, ai.points[i].pos) };
    Some(norm3([b[0] - a[0], 0.0, b[2] - a[2]]))
}

/// A gate quad between two track-edge points.
pub(crate) fn gate(n: u32, a: [f32; 3], b: [f32; 3], fwd_hint: Option<[f32; 3]>, g: &Ground) -> Gate {
    let across = norm3([b[0] - a[0], 0.0, b[2] - a[2]]);
    // forward = perpendicular to the line in xz, along the driving direction
    let mut fwd = [-across[2], 0.0, across[0]];
    if let Some(h) = fwd_hint {
        if fwd[0] * h[0] + fwd[2] * h[2] < 0.0 {
            fwd = [-fwd[0], 0.0, -fwd[2]];
        }
    }
    const MARGIN: f32 = 3.0;
    const HALF_DEPTH: f32 = 0.45;
    let l = [a[0] - across[0] * MARGIN, a[1], a[2] - across[2] * MARGIN];
    let r = [b[0] + across[0] * MARGIN, b[1], b[2] + across[2] * MARGIN];
    let mut c = [
        [l[0] - fwd[0] * HALF_DEPTH, l[1], l[2] - fwd[2] * HALF_DEPTH],
        [r[0] - fwd[0] * HALF_DEPTH, r[1], r[2] - fwd[2] * HALF_DEPTH],
        [r[0] + fwd[0] * HALF_DEPTH, r[1], r[2] + fwd[2] * HALF_DEPTH],
        [l[0] + fwd[0] * HALF_DEPTH, l[1], l[2] + fwd[2] * HALF_DEPTH],
    ];
    for p in &mut c {
        p[1] = ground_y(g, *p);
    }
    Gate { n, corners: c, fwd }
}

fn gates(l: &Layout, g: &Ground) -> Vec<Gate> {
    let left = numbered_lr(l, "_L");
    let right = numbered_lr(l, "_R");
    let mut out: Vec<Gate> = Vec::new();
    for (n, a) in &left {
        let Some((_, b)) = right.iter().find(|(m, _)| m == n) else { continue };
        let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0];
        out.push(gate(*n, *a, *b, ai_forward(l, mid), g));
    }
    if out.is_empty() {
        if let Some(ai) = &l.fast_lane {
            if ai.points.len() >= 2 {
                let p = ai.points[0].pos;
                let f = norm3([ai.points[1].pos[0] - p[0], 0.0, ai.points[1].pos[2] - p[2]]);
                let (wl, wr) = ai.extra.first().map(|e| (e.side_left.clamp(3.0, 30.0), e.side_right.clamp(3.0, 30.0))).unwrap_or((8.0, 8.0));
                // local +X (left) = (fz, 0, -fx)
                let a = [p[0] + f[2] * wl, p[1], p[2] - f[0] * wl];
                let b = [p[0] - f[2] * wr, p[1], p[2] + f[0] * wr];
                out.push(gate(0, a, b, Some(f), g));
            }
        }
    }
    // lap order, start / finish last
    out.sort_by_key(|x| if x.n == 0 { u32::MAX } else { x.n });
    out
}

fn numbered_lr(l: &Layout, side: &str) -> Vec<(u32, [f32; 3])> {
    l.dummies.iter().filter_map(|d| {
        let u = d.name.to_uppercase();
        let rest = u.strip_prefix("AC_TIME_")?.strip_suffix(side)?;
        Some((rest.parse().ok()?, d.position()))
    }).collect()
}

pub(crate) fn start_pos(name: &str, s: &Spot, types: &[u64], slot: Option<u32>) -> Entity {
    let mut d = Msg::default();
    if let Some(n) = slot.filter(|n| *n > 0) {
        d.set_varint(2, n as u64);
    }
    d.push(4, Val::Msg(Msg::default()));
    let mut packed = Vec::new();
    for t in types {
        crate::io::pb::write_varint(&mut packed, *t);
    }
    d.push(6, Val::Bytes(packed));
    let mut e = Entity::new(name, "Start Pos", 104, d);
    e.position = s.pos;
    e.rotation = euler_of(s.fwd, s.up);
    e
}

/// Write the spawn and timeline containers of layout `stem` (`<stem>` is
/// the layout's container suffix): `spawnpoints_grid_<stem>`,
/// `spawnpoints_pitlane_<stem>`, `spawnpoints_hotlap_<stem>`,
/// `timelines_<stem>`. Returns the container stems written.
pub fn write(b: &mut SceneBuilder, stem: &str, s: &Spawns) -> Vec<String> {
    let mut made = Vec::new();
    let grid = format!("spawnpoints_grid_{stem}");
    for (i, p) in s.grid.iter().enumerate() {
        b.add(Some(&grid), start_pos(&format!("grid{i}"), p, &[3], Some(i as u32)));
    }
    let pit = format!("spawnpoints_pitlane_{stem}");
    for (i, p) in s.pits.iter().enumerate() {
        b.add(Some(&pit), start_pos(&format!("pit{i}"), p, &[4, 5], Some(i as u32)));
    }
    let hot = format!("spawnpoints_hotlap_{stem}");
    for (i, p) in s.hotlap.iter().enumerate() {
        b.add(Some(&hot), start_pos(&format!("hotlap_start_{i}"), p, &[3], None));
    }
    for c in [&grid, &pit, &hot] {
        if b.containers.contains_key(c.as_str()) {
            made.push(c.clone());
        }
    }
    if !s.gates.is_empty() {
        let tl = format!("timelines_{stem}");
        let mut zd = Msg::default();
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for gt in &s.gates {
            let mut geo = Msg::default();
            // the corners are points: no rotation, as every stock finish
            // gate (the sector gates' rotations are editor leftovers)
            for c in &gt.corners {
                geo.push(1, Val::Msg(transform(*c, [0.0; 3], [1.0; 3])));
                lo = [lo[0].min(c[0]), lo[1].min(c[2])];
                hi = [hi[0].max(c[0]), hi[1].max(c[2])];
            }
            geo.push(21, Val::Msg(super::scene::v3([0.0, 1.0, 0.0])));
            geo.set_f32(22, 0.8);
            zd.push(1, Val::Msg(geo));
        }
        let mut inst = Msg::default();
        inst.push(100, Val::Msg(Msg::default()));
        zd.push(2, Val::Msg(inst));
        let mut za = Msg::default();
        let mut dbg = Msg::default();
        dbg.set_f32(1, 0.05);
        dbg.set_varint(3, 3);
        za.push(30, Val::Msg(dbg));
        za.push(1000, Val::Msg(zd));
        let mut e = Entity::new(&tl, "Zone", 112, za);
        e.bounds = Some((lo, hi));
        b.add(Some(&tl), e);
        b.declare(&tl, "timelines");
        made.push(tl);
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::ground::Tri;

    fn flat() -> Ground {
        let t = vec![
            Tri { v: [[-100.0, 2.0, -100.0], [100.0, 2.0, -100.0], [100.0, 2.0, 100.0]], surface: 0 },
            Tri { v: [[-100.0, 2.0, -100.0], [100.0, 2.0, 100.0], [-100.0, 2.0, 100.0]], surface: 0 },
        ];
        Ground::from_triangles(t, vec![true])
    }

    fn dummy(name: &str, p: [f32; 3]) -> Dummy {
        let mut w = crate::ac1::kn5::IDENTITY;
        w[12] = p[0];
        w[13] = p[1];
        w[14] = p[2];
        Dummy { name: name.into(), world: w }
    }

    fn layout(d: Vec<Dummy>) -> Layout {
        Layout { name: String::new(), ui: Default::default(), surfaces_ini: Default::default(), fast_lane: None, pit_lane: None, dummies: d, data: Default::default() }
    }

    /// A closed 400 m square loop on the flat ground, driven along +z first.
    fn square_loop() -> crate::ac1::ai::AiLine {
        let mut pts = Vec::new();
        let corners = [[-50.0f32, -50.0], [-50.0, 50.0], [50.0, 50.0], [50.0, -50.0]];
        let mut d = 0.0;
        for k in 0..4 {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            for i in 0..50 {
                let t = i as f32 / 50.0;
                pts.push(crate::ac1::ai::AiPoint { pos: [a[0] + (b[0] - a[0]) * t, 2.3, a[1] + (b[1] - a[1]) * t], dist: d, id: pts.len() as i32 });
                d += 2.0;
            }
        }
        crate::ac1::ai::AiLine { version: 7, points: pts, extra: Vec::new() }
    }

    #[test]
    fn parking_pits_get_a_grid_on_the_line() {
        let g = flat();
        // pit places across a car park, facing +x (across the line); no start
        let mut d: Vec<Dummy> = (0..6).map(|i| {
            let mut x = dummy(&format!("AC_PIT_{i}"), [-30.0 + 4.0 * i as f32, 2.5, -20.0]);
            // local +Z = world +X
            x.world[0] = 0.0;
            x.world[2] = -1.0;
            x.world[8] = 1.0;
            x.world[10] = 0.0;
            x
        }).collect();
        d.push(dummy("AC_TIME_0_L", [-56.0, 2.0, 0.0]));
        d.push(dummy("AC_TIME_0_R", [-44.0, 2.0, 0.0]));
        let mut l = layout(d);
        l.fast_lane = Some(square_loop());
        let s = build(&l, &g);
        assert_eq!(s.grid.len(), 6);
        assert_eq!(s.pits.len(), 6);
        for (k, p) in s.grid.iter().enumerate() {
            // on the first side (x = -50 +- 2.5), facing +z, behind the line at z = 0
            assert!((p.pos[0] + 50.0).abs() < 2.6, "{k} {:?}", p.pos);
            assert!(p.fwd[2] > 0.99, "{k} {:?}", p.fwd);
            assert!(p.pos[2] < -9.0 && p.pos[2] > -30.0, "{k} {:?}", p.pos);
        }
        // the hotlap start is grid slot 0; the pit places stay where they are
        assert_eq!(s.hotlap[0].pos, s.grid[0].pos);
        assert!((s.pits[0].pos[2] + 20.0).abs() < 1e-3);
    }

    #[test]
    fn parking_grid_moves_onto_a_traced_line() {
        let g = flat();
        // parking places facing +x, no start, no AI line, no time lines
        let d: Vec<Dummy> = (0..6).map(|i| {
            let mut x = dummy(&format!("AC_PIT_{i}"), [-30.0 + 4.0 * i as f32, 2.5, -20.0]);
            x.world[0] = 0.0;
            x.world[2] = -1.0;
            x.world[8] = 1.0;
            x.world[10] = 0.0;
            x
        }).collect();
        let l = layout(d);
        let mut s = build(&l, &g);
        assert!(s.grid_on_pits && s.gate_laid);
        assert!(s.grid[0].fwd[0] > 0.99);
        // the traced centre line: open, straight along +z at x = 10, 8 m each side
        let samples: Vec<crate::track::ai::Sample> = (0..100).map(|i| crate::track::ai::Sample {
            pos: [10.0, 2.0, -90.0 + 1.7 * i as f32], dist: 1.7 * i as f32, fwd: [0.0, 0.0, 1.0], sides: [8.0, 8.0], ..Default::default()
        }).collect();
        let line = crate::track::ai::Line { samples, closed: false, length: 1.7 * 99.0, ..Default::default() };
        assert!(regrid_on_traced(&mut s, &line, &g));
        assert_eq!(s.grid.len(), 6);
        for (k, p) in s.grid.iter().enumerate() {
            assert!(p.fwd[2] > 0.99, "{k} {:?}", p.fwd);
            assert!((p.pos[0] - 10.0).abs() < 4.0, "{k} {:?}", p.pos);
        }
        // the parking places stay the pits; the laid gate follows slot 0
        assert!((s.pits[0].pos[2] + 20.0).abs() < 1e-3);
        assert_eq!(s.gates.len(), 1);
        // nothing to do a second time, nor with a grid from AC_START_n
        assert!(!regrid_on_traced(&mut s, &line, &g));
    }

    #[test]
    fn open_line_grid_fits_ahead_of_the_first_point() {
        let g = flat();
        let mut line = square_loop();
        line.points.truncate(100); // two sides, open
        let mut l = layout(vec![dummy("AC_PIT_0", [0.0, 2.5, 0.0]), dummy("AC_PIT_1", [3.0, 2.5, 0.0])]);
        l.fast_lane = Some(line);
        let s = build(&l, &g);
        assert_eq!(s.grid.len(), 2);
        // first point at z = -50 on x = -50: the grid sits ahead of it, on the line
        for p in &s.grid {
            assert!(p.pos[2] > -50.0 && (p.pos[0] + 50.0).abs() < 2.6 && p.fwd[2] > 0.99, "{:?}", p);
        }
    }

    #[test]
    fn grid_pits_gates() {
        let g = flat();
        let l = layout(vec![
            dummy("AC_START_1", [0.0, 2.5, -8.0]), dummy("AC_START_0", [0.0, 2.5, 0.0]), dummy("AC_START_2", [0.0, 2.5, -8.0]),
            dummy("AC_TIME_0_L", [5.0, 2.0, 10.0]), dummy("AC_TIME_0_R", [-5.0, 2.0, 10.0]),
            dummy("AC_TIME_1_L", [5.0, 2.0, 50.0]), dummy("AC_TIME_1_R", [-5.0, 2.0, 50.0]),
        ]);
        let s = build(&l, &g);
        // duplicate slot 2 dropped, AC1 order kept, snapped to the ground
        assert_eq!(s.grid.len(), 2);
        assert_eq!(s.grid[0].pos, [0.0, 2.0 + CLEARANCE, 0.0]);
        // no AC_PIT: pits on the grid; no hotlap: grid 0
        assert_eq!(s.pits.len(), 2);
        assert_eq!(s.hotlap.len(), 1);
        // start / finish last, 16 m wide (10 + 2 x 3 m margin)
        assert_eq!(s.gates.iter().map(|x| x.n).collect::<Vec<_>>(), vec![1, 0]);
        let c = s.gates[1].corners;
        assert!((dist3(c[0], c[1]) - 16.0).abs() < 1e-3 && (dist3(c[1], c[2]) - 0.9).abs() < 1e-3);
        let mut b = SceneBuilder::new("t");
        let made = write(&mut b, "x", &s);
        assert_eq!(made, ["spawnpoints_grid_x", "spawnpoints_pitlane_x", "spawnpoints_hotlap_x", "timelines_x"]);
        assert_eq!(b.containers["timelines_x"].extra, ["timelines"]);
    }
}
