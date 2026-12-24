//! Signs and boards: drawn letters, road signs and made-up adverts, each in
//! one picture (4 x 4 signs, 2 x 4 boards).

use super::paint::{mix, rgb, scale, tfbm, Canvas, C3};
use super::v::smooth;

/// Letters as strokes on a 4 x 6 grid (x right, y down), as pairs of digits.
fn strokes(c: char) -> &'static [&'static str] {
    match c {
        'A' => &["062046", "1434"],
        'B' => &["0600304132230333444536 06"],
        'C' => &["4130100105163645"],
        'D' => &["0600304145360600"],
        'E' => &["40000646", "0333"],
        'F' => &["400006", "0333"],
        'G' => &["413010010516364543 23"],
        'H' => &["0006", "4046", "0343"],
        'I' => &["2026"],
        'J' => &["4045361605"],
        'K' => &["0006", "400346"],
        'L' => &["000646"],
        'M' => &["0600234046"],
        'N' => &["06004640"],
        'O' | '0' => &["100105163645413010"],
        'P' => &["060030414233 03"],
        'Q' => &["100105163645413010", "2446"],
        'R' => &["060030414233 03", "2346"],
        'S' => &["41301001021333444536 1605"],
        'T' => &["0040", "2026"],
        'U' => &["000516364540"],
        'V' => &["002640"],
        'W' => &["0016233640"],
        'X' => &["0046", "4006"],
        'Y' => &["002340", "2326"],
        'Z' => &["00400646"],
        '1' => &["112026"],
        '2' => &["01103041420646"],
        '3' => &["0110304142 334445361605", "1333"],
        '4' => &["36300444"],
        '5' => &["400003334445361605"],
        '6' => &["41301001051636454433 1304"],
        '7' => &["004016"],
        '8' => &["13021001 1030414233130405163645443 3"],
        '9' => &["05163645413010010213 3342"],
        '-' => &["0343"],
        '!' => &["2024", "2626"],
        _ => &[],
    }
}

fn seg(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0.0, 1.0);
    ((p[0] - a[0] - dx * t).powi(2) + (p[1] - a[1] - dy * t).powi(2)).sqrt()
}

/// Width of a text of height `h`.
pub fn width(t: &str, h: f32) -> f32 {
    t.chars().map(|c| if c == ' ' { 3.0 } else { 5.6 }).sum::<f32>() * h / 6.0 - 1.6 * h / 6.0
}

/// Ink (0..1) of a text at point `p`: top left at `at`, height `h`, stroke
/// half width `w`, edge softness `e`.
pub fn text(p: [f32; 2], t: &str, at: [f32; 2], h: f32, w: f32, e: f32) -> f32 {
    let k = h / 6.0;
    if p[1] < at[1] - w - e || p[1] > at[1] + h + w + e {
        return 0.0;
    }
    let mut x = at[0];
    let mut d = 9.0f32;
    for c in t.chars() {
        if c != ' ' && p[0] > x - w - e && p[0] < x + 4.0 * k + w + e {
            for s in strokes(c.to_ascii_uppercase()) {
                let v: Vec<f32> = s.bytes().filter(|b| b.is_ascii_digit()).map(|b| (b - b'0') as f32).collect();
                let q: Vec<[f32; 2]> = v.chunks_exact(2).map(|c| [x + c[0] * k, at[1] + c[1] * k]).collect();
                for i in 0..q.len().saturating_sub(1) {
                    d = d.min(seg(p, q[i], q[i + 1]));
                }
            }
        }
        x += if c == ' ' { 3.0 } else { 5.6 } * k;
    }
    1.0 - smooth(w - e, w + e, d)
}

/// A text centred on `c`.
pub fn centred(p: [f32; 2], t: &str, c: [f32; 2], h: f32, w: f32, e: f32) -> f32 {
    text(p, t, [c[0] - width(t, h) / 2.0, c[1] - h / 2.0], h, w, e)
}

const RED: u32 = 0xb3161b;
const WHITE: u32 = 0xe2e1da;
const BLACK: u32 = 0x161617;
const BLUE: u32 = 0x1b4f9c;
const YELLOW: u32 = 0xe0b01c;

/// The cells of the sign picture, by name.
pub const SIGNS: [&str; 26] = ["bend_left", "bend_right", "board_50", "board_100", "board_150", "board_200", "limit_50", "limit_80", "give_way", "stop", "no_entry", "danger", "pit", "parking", "arrow_left", "arrow_right",
    "limit_30", "limit_60", "limit_100", "bus", "km", "curve_left", "curve_right", "crossroads", "steep", "priority"];

pub fn cell(name: &str) -> [f32; 4] {
    let i = SIGNS.iter().position(|s| *s == name).unwrap_or(0);
    let (x, y) = ((i % 4) as f32 * 0.25, (i / 4) as f32 * 0.125);
    [x + 0.002, y + 0.001, x + 0.248, y + 0.124]
}

pub fn signs() -> Canvas {
    let mut c = Canvas::new(1024, 2048, [4.0, 8.0]).fill(|u, v| {
        let (i, j) = ((u * 4.0).floor() as usize, (v * 8.0).floor() as usize);
        let p = [(u * 4.0).fract(), (v * 8.0).fract()];
        let e = 0.005;
        let k = j * 4 + i;
        let sq = |m: f32| 1.0 - smooth(0.5 - m - e, 0.5 - m + e, (p[0] - 0.5).abs().max((p[1] - 0.5).abs()));
        let circle = |r: f32| 1.0 - smooth(r - e, r + e, ((p[0] - 0.5).powi(2) + (p[1] - 0.5).powi(2)).sqrt());
        let (mut a, mut col): (f32, C3) = (sq(0.01), rgb(WHITE));
        let ink = |col: &mut C3, c: u32, t: f32| *col = mix(*col, rgb(c), t);
        // a warning triangle: outline and field
        let warn = |m: f32| { let y = 0.94 - p[1]; let w = 0.47 * (1.0 - y / 0.86); 1.0 - smooth(-e, e, ((p[0] - 0.5).abs() - w + m * 1.1).max(-y + m * 0.6)) };
        match SIGNS.get(k).copied().unwrap_or("") {
            n @ ("bend_left" | "bend_right") => {
                let x = if n == "bend_left" { p[0] } else { 1.0 - p[0] };
                // three chevrons
                let t = (x + (p[1] - 0.5).abs() * 0.8) * 3.0;
                col = if (t.fract()) < 0.5 { rgb(RED) } else { rgb(WHITE) };
            }
            n if n.starts_with("board_") => {
                let h = (0.86 / width(&n[6..], 1.0)).min(0.52);
                let t = centred(p, &n[6..], [0.5, 0.5], h, h * 0.095, e);
                let band = 1.0 - smooth(0.05, 0.05 + e, p[1].min(1.0 - p[1]));
                ink(&mut col, BLACK, t);
                ink(&mut col, RED, band);
            }
            n if n.starts_with("limit_") => {
                a = circle(0.49);
                ink(&mut col, RED, circle(0.48));
                ink(&mut col, WHITE, circle(0.375));
                ink(&mut col, BLACK, centred(p, &n[6..], [0.5, 0.5], 0.34, 0.034, e));
            }
            "give_way" => {
                let tri = |m: f32| { let y = p[1] - 0.06; let w = 0.47 * (1.0 - y / 0.86); 1.0 - smooth(-e, e, ((p[0] - 0.5).abs() - w + m * 1.1).max(-y + m * 0.6)) };
                a = tri(0.0);
                col = rgb(RED);
                ink(&mut col, WHITE, tri(0.10));
            }
            "stop" => {
                let q = [(p[0] - 0.5).abs(), (p[1] - 0.5).abs()];
                let o = |r: f32| 1.0 - smooth(r - e, r + e, q[0].max(q[1]).max((q[0] + q[1]) * 0.7071));
                a = o(0.48);
                ink(&mut col, RED, o(0.455));
                ink(&mut col, WHITE, centred(p, "STOP", [0.5, 0.5], 0.25, 0.024, e));
            }
            "no_entry" => {
                a = circle(0.49);
                ink(&mut col, RED, circle(0.47));
                ink(&mut col, WHITE, (1.0 - smooth(0.33, 0.33 + e, (p[0] - 0.5).abs())) * (1.0 - smooth(0.08, 0.08 + e, (p[1] - 0.5).abs())));
            }
            "danger" => {
                let tri = |m: f32| { let y = 0.94 - p[1]; let w = 0.47 * (1.0 - y / 0.86); 1.0 - smooth(-e, e, ((p[0] - 0.5).abs() - w + m * 1.1).max(-y + m * 0.6)) };
                a = tri(0.0);
                col = rgb(RED);
                ink(&mut col, WHITE, tri(0.10));
                ink(&mut col, BLACK, 1.0 - smooth(0.028, 0.028 + e, seg(p, [0.5, 0.42], [0.5, 0.66]).min(seg(p, [0.5, 0.765], [0.5, 0.766]))));
            }
            "pit" => {
                col = rgb(BLACK);
                ink(&mut col, YELLOW, centred(p, "PIT", [0.5, 0.36], 0.34, 0.04, e));
                ink(&mut col, WHITE, 1.0 - smooth(0.03, 0.03 + e, seg(p, [0.2, 0.76], [0.8, 0.76]).min(seg(p, [0.8, 0.76], [0.66, 0.64])).min(seg(p, [0.8, 0.76], [0.66, 0.88]))));
            }
            "parking" => {
                col = rgb(BLUE);
                ink(&mut col, WHITE, centred(p, "P", [0.5, 0.5], 0.6, 0.055, e));
            }
            "bus" => {
                a = circle(0.49);
                col = rgb(0x1c7a3c);
                ink(&mut col, YELLOW, circle(0.41));
                ink(&mut col, 0x1c7a3c, centred(p, "H", [0.5, 0.5], 0.42, 0.045, e));
            }
            "km" => {
                col = rgb(BLUE);
                ink(&mut col, WHITE, centred(p, "KM", [0.5, 0.5], 0.42, 0.045, e));
            }
            n @ ("curve_left" | "curve_right" | "crossroads" | "steep") => {
                a = warn(0.0);
                col = rgb(RED);
                ink(&mut col, WHITE, warn(0.10));
                let x = if n == "curve_right" { 1.0 - p[0] } else { p[0] };
                let q = [x, p[1]];
                let d = match n {
                    "crossroads" => seg(q, [0.5, 0.42], [0.5, 0.82]).min(seg(q, [0.34, 0.66], [0.66, 0.66])),
                    "steep" => seg(q, [0.27, 0.80], [0.70, 0.80]).min(seg(q, [0.70, 0.80], [0.52, 0.46])).min(seg(q, [0.27, 0.80], [0.52, 0.46]) + 0.012),
                    _ => seg(q, [0.56, 0.82], [0.56, 0.62]).min(seg(q, [0.56, 0.62], [0.42, 0.48])).min(seg(q, [0.42, 0.48], [0.44, 0.58])).min(seg(q, [0.42, 0.48], [0.52, 0.49])),
                };
                ink(&mut col, BLACK, 1.0 - smooth(0.026, 0.026 + e, d));
            }
            "priority" => {
                let o = |r: f32| 1.0 - smooth(r - e, r + e, (p[0] - 0.5).abs() + (p[1] - 0.5).abs());
                a = o(0.49);
                ink(&mut col, YELLOW, o(0.34));
            }
            n => {
                let x = if n == "arrow_left" { p[0] } else { 1.0 - p[0] };
                let q = [x, p[1]];
                col = rgb(BLUE);
                ink(&mut col, WHITE, 1.0 - smooth(0.05, 0.05 + e, seg(q, [0.18, 0.5], [0.82, 0.5]).min(seg(q, [0.18, 0.5], [0.42, 0.26])).min(seg(q, [0.18, 0.5], [0.42, 0.74]))));
            }
        }
        let dirt = tfbm(u, v, [40, 40], 5, 301);
        (scale(col, 0.95 + 0.07 * dirt), 0.0, 0.45, a)
    });
    // (outside a sign's outline its own edge colour stays: no dark rim)
    c.each(|_, _, _, _, _, a| *a = a.clamp(0.0, 1.0));
    c
}

/// Eight boards of 2 : 1, two across, four down.
pub const BOARDS: [&str; 8] = ["APEX TYRES", "RACE FUEL", "FULL SEND", "GRIP WORKS", "LATE BRAKE", "PIT STOP", "TRACK DAY", "NIGHT RUN"];

pub fn board(i: usize) -> [f32; 4] {
    let (x, y) = ((i % 2) as f32 * 0.5, ((i / 2) % 4) as f32 * 0.25);
    [x + 0.001, y + 0.001, x + 0.499, y + 0.249]
}

pub fn boards() -> Canvas {
    let pal: [[u32; 3]; 8] = [[0x101a2e, 0xe5402a, 0xf1efe8], [0xd62b1f, 0xf4c21a, 0xf6f4ee], [0x121212, 0x35c46a, 0xf0f0ea], [0xf0eee6, 0x1f4fa8, 0x15171c], [0xf2b417, 0xd8571e, 0x1a1a1c],
        [0xf3f1ea, 0xc7202a, 0x17191d], [0x0f5f5a, 0xf2a531, 0xf4f1e8], [0x1b1338, 0x9a3fd0, 0xf0ecf6]];
    Canvas::new(2048, 2048, [16.0, 16.0]).fill(|u, v| {
        let (i, j) = ((u * 2.0).floor() as usize, (v * 4.0).floor() as usize);
        let k = (j * 2 + i).min(7);
        // x 0..2, y 0..1 on the board
        let p = [(u * 2.0).fract() * 2.0, (v * 4.0).fract()];
        let e = 0.004;
        let c = pal[k];
        let mut col = rgb(c[0]);
        // a band of a second colour, its own way on every board
        let t = match k % 4 {
            0 => p[0] * 0.5 + p[1] - 1.05,
            1 => 0.24 - p[1],
            2 => (p[0] - p[1] * 0.6 - 0.2).abs() * -1.0 + 0.09,
            _ => p[1] - 0.78 + 0.04 * (p[0] * 5.0).sin(),
        };
        col = mix(col, rgb(c[1]), smooth(-e, e, t));
        if k % 2 == 0 {
            // checks
            let q = ((p[0] * 16.0).floor() + (p[1] * 16.0).floor()) as i32;
            if p[1] > 0.875 && q % 2 == 0 {
                col = rgb(c[2]);
            }
        }
        let n = BOARDS[k];
        let h = (1.7 / width(n, 1.0)).min(0.34);
        col = mix(col, rgb(c[2]), centred(p, n, [1.0, 0.5], h, h * 0.095, e));
        let d = tfbm(u, v, [30, 30], 5, 311);
        (scale(col, 0.96 + 0.06 * d), 0.0, 0.5, 1.0)
    })
}
