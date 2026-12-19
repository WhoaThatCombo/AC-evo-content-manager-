//! Offline check of the converted digital dash (docs/FIDELITY_CHECKS.md
//! rows 55 / 56): no game, no browser.
//!
//! AC1 side, from the car alone: every `[ITEM_n]` of
//! `digital_instruments.ini` as the cell AC1 draws, in AC1 car space: the
//! PARENT null's world (its scale included), POSITION the cell's bottom
//! edge, SIZE high, as wide as the item's widest text in its AC1 font,
//! laid along the null's -x as ALIGN says (`display` module doc).
//!
//! Ours, from the page the display stage writes: the cluster and item boxes
//! of the page CSS / HTML (page pixels) through each cluster quad's page
//! rect -> car-space corners. Measured per item: the offset of the cell
//! centre (in the null's plane and in depth, mm), the cell height and
//! width, the on-texture pixel height (CSS font-size, and the ink height
//! of the font's '8'), whether the item box lies inside its cluster box
//! (the cluster clips) and the cluster inside the page; and the AC1 cell
//! against the screen mesh: the share of the cell over the front-most
//! surface facing the driver that most of it lies on (an LCD mesh), for
//! the convention above and for the alternatives (POSITION the cell's top
//! or middle, ALIGN mirrored) - the convention should fit best.

use std::path::Path;

use anyhow::Result;

use crate::ac1::car::Car;
use crate::car::display::{self, Item, Page};
use crate::car::frame::{self, M4};

/// One AC1 item and what the page made of it.
pub struct Row {
    pub car: String,
    pub section: String,
    pub kind: String,
    pub parent: String,
    pub size_mm: f64,
    /// why the page does not draw it (unsupported type, parent missing)
    pub skipped: Option<String>,
    /// AC1 font found (else the stand-in font: widths estimated)
    pub font: bool,
    /// our cell centre - AC1's: along the driver's right, up, away (mm)
    pub d: [f64; 3],
    /// our cell height / width - AC1's (mm)
    pub dh: f64,
    pub dw: f64,
    /// how much wider (mm) the widest text the item can show is than its
    /// box (the widest digit for each digit of the sample; gears R, N, 1-9)
    pub over: f64,
    /// the cell's height in page pixels (font-size) and its '8's ink height
    pub px: f64,
    pub ink_px: f64,
    /// item box inside its cluster box, cluster inside the page
    pub on_page: bool,
    /// share of the AC1 cell over any surface facing the driver
    pub on_surface: f64,
    /// share over its main surface: bottom-edge (ours), top-edge, centred,
    /// ALIGN mirrored
    pub fit: [f64; 4],
}

impl Row {
    pub fn header() -> &'static str {
        "car\titem\tkind\tparent\tsize_mm\tskipped\tfont\tdx_mm\tdy_mm\tdz_mm\tdh_mm\tdw_mm\tover_mm\tpx\tink_px\ton_page\ton_surface\tfit_bottom\tfit_top\tfit_mid\tfit_mirror"
    }
    pub fn tsv(&self) -> String {
        format!("{}\t{}\t{}\t{}\t{:.2}\t{}\t{}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.1}\t{:.1}\t{}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.2}",
            self.car, self.section, self.kind, self.parent, self.size_mm, self.skipped.as_deref().unwrap_or("-"), self.font as u8,
            self.d[0], self.d[1], self.d[2], self.dh, self.dw, self.over, self.px, self.ink_px, self.on_page as u8, self.on_surface,
            self.fit[0], self.fit[1], self.fit[2], self.fit[3])
    }
}

/// An AC1 cell: the null's frame (unscaled) and the cell in it (m).
struct Cell {
    row: Row,
    /// null world (AC1, unscaled) and the cell: x0, x1, y0, y1, z (m, in it)
    nw: M4,
    r: [f64; 5],
    /// mirror point for ALIGN (the anchor x)
    ax: f64,
    /// car-space corners (EVO): TL, TR, BR, BL as the driver sees them
    q: [[f64; 3]; 4],
}

/// A page box: page pixels (x, y, w, h), its quad, and the cluster box.
struct PBox {
    b: [f64; 4],
    quad: usize,
    hud: bool,
    cl: [f64; 4],
    px: f64,
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn len(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}
fn mid(q: &[[f64; 3]; 4]) -> [f64; 3] {
    [0, 1, 2].map(|k| (q[0][k] + q[1][k] + q[2][k] + q[3][k]) / 4.0)
}

/// A null's world without its scale, and the scale per local axis.
fn unscale(m: &M4) -> (M4, [f64; 3]) {
    let mut o = *m;
    let mut sc = [1.0; 3];
    for r in 0..3 {
        let l = (0..3).map(|c| m[r * 4 + c] * m[r * 4 + c]).sum::<f64>().sqrt();
        if l > 1e-9 {
            sc[r] = l;
            for c in 0..3 {
                o[r * 4 + c] = m[r * 4 + c] / l;
            }
        }
    }
    (o, sc)
}

/// The share of a font's cell its '8' inks (rows with coverage).
fn ink(f: &crate::car::dashfont::BitmapFont) -> f64 {
    let Some(&(u0, u1)) = f.u.get((b'8' - 32) as usize) else { return 1.0 };
    let (a, b) = (((u0 * f.w as f32) as u32).min(f.w), ((u1 * f.w as f32).ceil() as u32).min(f.w));
    let rows: Vec<u32> = (0..f.h).filter(|&y| (a..b).any(|x| f.cov[(y * f.w + x) as usize] > 128)).collect();
    match (rows.first(), rows.last()) {
        (Some(t), Some(e)) => (e - t + 1) as f64 / f.h as f64,
        _ => 1.0,
    }
}

/// The page's boxes: items by id, in page pixels with their cluster.
fn page_boxes(pg: &Page, hud: bool, out: &mut Vec<PBox>) {
    // `#id { k: v; ... }` -> (id, [(k, px)])
    let mut rules: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for l in pg.css.lines() {
        let Some(rest) = l.strip_prefix('#') else { continue };
        let Some((id, body)) = rest.split_once('{') else { continue };
        let body = body.trim().trim_end_matches('}');
        let kv = body.split(';').filter_map(|p| p.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
        rules.push((id.trim().to_string(), kv));
    }
    let get = |id: &str, k: &str| -> Option<f64> {
        let r = rules.iter().find(|(i, _)| i == id)?;
        let v = &r.1.iter().find(|(kk, _)| kk == k)?.1;
        v.split_whitespace().next()?.trim_end_matches("px").parse().ok()
    };
    let bgsize = |id: &str| -> Option<(f64, f64)> {
        let r = rules.iter().find(|(i, _)| i == id)?;
        let v = &r.1.iter().find(|(kk, _)| kk == "background-size")?.1;
        let mut it = v.split_whitespace().map(|s| s.trim_end_matches("px").parse::<f64>());
        Some((it.next()?.ok()?, it.next()?.ok()?))
    };
    let mut cur: Option<(usize, [f64; 4])> = None;
    for l in pg.html.lines() {
        let t = l.trim();
        let Some(rest) = t.strip_prefix("<div id=\"") else { continue };
        let id: String = rest.chars().take_while(|c| *c != '"').collect();
        if let Some(n) = id.strip_prefix('c').filter(|n| n.chars().all(|c| c.is_ascii_digit())) {
            let ci: usize = n.parse().unwrap_or(0);
            let b = [get(&id, "left").unwrap_or(0.0), get(&id, "top").unwrap_or(0.0), get(&id, "width").unwrap_or(0.0), get(&id, "height").unwrap_or(0.0)];
            cur = Some((ci, b));
        } else if id.starts_with('i') && id[1..].chars().all(|c| c.is_ascii_digit()) {
            let Some((ci, cb)) = cur else { continue };
            let (x, y) = (get(&id, "left").unwrap_or(0.0), get(&id, "top").unwrap_or(0.0));
            let fs = get(&id, "font-size");
            let (w, h) = match (get(&id, "width"), get(&id, "height")) {
                (Some(w), Some(h)) if w > 0.0 || fs.is_some() => (w, h),
                // GEAR_TX: a bound width over its picture
                _ => bgsize(&id).unwrap_or((0.0, 0.0)),
            };
            out.push(PBox { b: [cb[0] + x, cb[1] + y, w, h], quad: ci, hud, cl: cb, px: fs.unwrap_or(h) });
        }
    }
}

/// Page pixels -> car space through a quad.
fn to_car(pg: &Page, q: usize, x: f64, y: f64) -> [f64; 3] {
    let (c, r, _) = &pg.quads[q];
    let s = (x / pg.width as f64 - r[0] as f64) / (r[2] - r[0]) as f64;
    let t = (y / pg.height as f64 - r[1] as f64) / (r[3] - r[1]) as f64;
    [0, 1, 2].map(|k| c[0][k] + s * (c[1][k] - c[0][k]) + t * (c[3][k] - c[0][k]))
}

/// Car space -> page pixels in a quad's plane.
fn to_page(pg: &Page, q: usize, p: [f64; 3]) -> (f64, f64) {
    let (c, r, _) = &pg.quads[q];
    let (e1, e2) = (sub(c[1], c[0]), sub(c[3], c[0]));
    let d = sub(p, c[0]);
    let (s, t) = (dot(d, e1) / dot(e1, e1), dot(d, e2) / dot(e2, e2));
    ((r[0] as f64 + s * (r[2] - r[0]) as f64) * pg.width as f64, (r[1] as f64 + t * (r[3] - r[1]) as f64) * pg.height as f64)
}

/// Triangles facing along a null's z: (corners xy, z, inst).
struct Faces {
    tris: Vec<([[f64; 2]; 3], [f64; 3], usize)>,
}

fn faces(insts: &[crate::car::geometry::Inst], k: &crate::ac1::kn5::Kn5, nw: &M4, cells: &[&Cell]) -> Faces {
    let mut tris = Vec::new();
    let Some(inv) = frame::inv(nw) else { return Faces { tris } };
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for c in cells {
        for (i, v) in [(0, c.r[0].min(2.0 * c.ax - c.r[1])), (1, c.r[2] - (c.r[3] - c.r[2])), (2, c.r[4] - 0.03)] {
            lo[i] = lo[i].min(v);
        }
        for (i, v) in [(0, c.r[1].max(2.0 * c.ax - c.r[0])), (1, c.r[3]), (2, c.r[4] + 0.03)] {
            hi[i] = hi[i].max(v);
        }
    }
    for (ii, i) in insts.iter().enumerate() {
        if let Some(m) = k.materials.get(i.material) {
            let sh = m.shader.to_lowercase();
            if sh.contains("glass") || sh.contains("windscreen") || m.name.to_lowercase().contains("glass") {
                continue;
            }
        }
        let m = frame::mul(&i.world, &inv);
        let n = i.mesh.vertex_count;
        let local: Vec<[f64; 3]> = (0..n).map(|v| {
            let p = i.mesh.position(v);
            frame::xform(&m, [p[0] as f64, p[1] as f64, p[2] as f64])
        }).collect();
        for t in 0..i.mesh.index_count() / 3 {
            let ix = [i.mesh.index(t * 3) as usize, i.mesh.index(t * 3 + 1) as usize, i.mesh.index(t * 3 + 2) as usize];
            if ix.iter().any(|&v| v >= n) {
                continue;
            }
            let p = ix.map(|v| local[v]);
            if (0..3).any(|a| p.iter().all(|q| q[a] < lo[a]) || p.iter().all(|q| q[a] > hi[a])) {
                continue;
            }
            let e1 = sub(p[1], p[0]);
            let e2 = sub(p[2], p[0]);
            let nn = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            let l = len(nn);
            if l < 1e-12 || nn[2].abs() / l < 0.9 {
                continue;
            }
            tris.push((p.map(|q| [q[0], q[1]]), p.map(|q| q[2]), ii));
        }
    }
    Faces { tris }
}

impl Faces {
    /// The front-most surface (inst) at (x, y) within 3 cm of depth z.
    fn at(&self, x: f64, y: f64, z: f64) -> Option<usize> {
        let mut best: Option<(f64, usize)> = None;
        for (p, zz, ii) in &self.tris {
            let [a, b, c] = *p;
            let d = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
            if d.abs() < 1e-14 {
                continue;
            }
            let l0 = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / d;
            let l1 = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / d;
            let l2 = 1.0 - l0 - l1;
            if l0 < -1e-6 || l1 < -1e-6 || l2 < -1e-6 {
                continue;
            }
            let tz = l0 * zz[0] + l1 * zz[1] + l2 * zz[2];
            if (tz - z).abs() > 0.03 {
                continue;
            }
            if best.map_or(true, |b| tz < b.0) {
                best = Some((tz, *ii));
            }
        }
        best.map(|b| b.1)
    }

    /// (share over any surface, share over the main one) of a cell
    /// (x0, x1, y0, y1) at depth z: a 9 x 3 grid inset a tenth.
    fn cover(&self, r: [f64; 4], z: f64) -> (f64, f64) {
        let mut hits: Vec<Option<usize>> = Vec::new();
        for gy in 0..3 {
            for gx in 0..9 {
                let x = r[0] + (0.1 + 0.8 * gx as f64 / 8.0) * (r[1] - r[0]);
                let y = r[2] + (0.1 + 0.8 * gy as f64 / 2.0) * (r[3] - r[2]);
                hits.push(self.at(x, y, z));
            }
        }
        let n = hits.len() as f64;
        let any = hits.iter().filter(|h| h.is_some()).count() as f64 / n;
        let mut best = 0;
        for h in hits.iter().flatten() {
            best = best.max(hits.iter().filter(|g| **g == Some(*h)).count());
        }
        (any, best as f64 / n)
    }
}

/// Check one AC1 car: the rows, and (with `png`) the page drawn as boxes:
/// clusters grey, our item boxes green, AC1's cells red.
pub fn check(dir: &Path, png: Option<&Path>) -> Result<Vec<Row>> {
    let car = Car::open(dir)?;
    let name = dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let k = car.kn5()?;
    let f = frame::Frame::build(&car, &k);
    let insts = crate::car::geometry::flatten(&k, &mut Vec::new());
    let bars = crate::car::leds::screen_series(&car, &insts);
    let files = crate::files::Files::default();
    let plan = display::prepare(&car, &k, &f, &insts, &files, "x", &Default::default(), &bars);
    let pages: Vec<(bool, Page)> = [false, true].into_iter().filter_map(|h| display::page(&plan, h).map(|p| (h, p))).collect();
    let mut boxes = Vec::new();
    // (a CSP fallback page - gear, speed, rpm on a Lua screen - is not AC1's items)
    for (h, pg) in pages.iter().filter(|_| !plan.screens.iter().all(|s| s.parent.starts_with("csp:"))) {
        page_boxes(pg, *h, &mut boxes);
    }
    // the AC1 cells
    let di = car.ini("digital_instruments.ini");
    let mut cells: Vec<Cell> = Vec::new();
    let mut fonts: Vec<(String, Option<crate::car::dashfont::BitmapFont>)> = Vec::new();
    for (sec, kv) in di.sections.iter().filter(|(s, _)| s.starts_with("ITEM_")) {
        let s = |k: &str| kv.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
        let num = |k: &str, d: f64| kv.get(k).and_then(|v| crate::ac1::ini::num_of(v)).unwrap_or(d);
        let kind = s("TYPE").to_uppercase();
        let kind = if kind == "TURBO" { "TURBO_BOOST".to_string() } else { kind };
        let parent = s("PARENT");
        let size = num("SIZE", 0.01).abs();
        let mut row = Row { car: name.clone(), section: sec.clone(), kind: kind.clone(), parent: parent.clone(), size_mm: size * 1000.0,
            skipped: None, font: true, d: [f64::NAN; 3], dh: f64::NAN, dw: f64::NAN, over: f64::NAN, px: f64::NAN, ink_px: f64::NAN, on_page: false,
            on_surface: f64::NAN, fit: [f64::NAN; 4] };
        // no PARENT / NULL: the car's frame (kn5 space)
        let root = (parent.is_empty() || parent.eq_ignore_ascii_case("NULL")).then(|| f.node_world.get(&k.root.name).copied().unwrap_or(frame::I4));
        let aw = f.node_world.iter().find(|(n, _)| !parent.is_empty() && n.eq_ignore_ascii_case(&parent)).map(|(_, m)| *m).or(root);
        if !display::SUPPORTED.contains(&kind.as_str()) {
            row.skipped = Some("type".into());
        } else if aw.is_none() {
            row.skipped = Some("parent".into());
        } else if size == 0.0 && kind != "RPM_GRAPH" && kind != "GEAR_TX" {
            // AC1 draws it zero high
            row.skipped = Some("size0".into());
        }
        let Some(aw) = aw else {
            cells.push(Cell { row, nw: frame::I4, r: [0.0; 5], ax: 0.0, q: [[0.0; 3]; 4] });
            continue;
        };
        let (nw, sc) = unscale(&aw);
        let p = kv.get("POSITION").map(|v| crate::ac1::ini::nums_of(v)).unwrap_or_default();
        let p = [0, 1, 2].map(|i| p.get(i).copied().unwrap_or(0.0) * sc[i]);
        let font = s("FONT").to_lowercase();
        if !fonts.iter().any(|(n, _)| *n == font) {
            let bf = if font.is_empty() { None } else { crate::car::dashfont::load(&car.dir, &font) };
            fonts.push((font.clone(), bf));
        }
        let bf = fonts.iter().find(|(n, _)| *n == font).and_then(|(_, b)| b.as_ref());
        row.font = bf.is_some() || kind == "RPM_GRAPH" || kind == "GEAR_TX";
        let h = size * sc[1];
        row.size_mm = h * 1000.0;
        let it = Item {
            kind: kind.clone(), pos: p, size: h, colour: [1.0; 3], font: font.clone(), align: s("ALIGN").to_uppercase(), text: s("TEXT"),
            prefix: unq(s("PREFIX")), postfix: unq(s("POSTFIX")),
            decimals: kv.get("DECIMALS").and_then(|v| crate::ac1::ini::num_of(v)).map(|d| d.clamp(0.0, 4.0) as usize),
            units: String::new(), tyre: 0, axis: String::new(), addsign: false, colour2: None, wh: [0.0; 2], rpm_min: 0.0, rpm_max: 0.0,
            textures: [None, None], trigger: 0,
        };
        let (x0, x1, y0, y1) = if kind == "RPM_GRAPH" || kind == "GEAR_TX" {
            let (w, hh) = (num("WIDTH", 0.1).abs() * sc[0], num("HEIGHT", 0.02).abs() * sc[1]);
            (p[0] - w, p[0], p[1], p[1] + hh)
        } else {
            let text = display::sample(&it);
            let w = match bf {
                Some(b) => b.width(&text) * h,
                None => text.chars().count().max(1) as f64 * 0.6 * h,
            };
            let (a, b) = match it.align.as_str() {
                "CENTER" => (p[0] - w / 2.0, p[0] + w / 2.0),
                "RIGHT" => (p[0], p[0] + w),
                _ => (p[0] - w, p[0]),
            };
            row.ink_px = bf.map_or(1.0, ink);
            if let Some(b) = bf {
                let wide = |c: char| if c.is_ascii_digit() { ('0'..='9').map(|d| b.advance(d)).fold(0.0, f64::max) } else { b.advance(c) };
                let mut worst: f64 = text.chars().map(wide).sum();
                if kind == "GEAR" || kind == "GEAR_COLOR" {
                    worst = "RN123456789".chars().map(|c| b.advance(c)).fold(0.0, f64::max) + b.width(&format!("{}{}", it.prefix, it.postfix));
                }
                row.over = (worst - b.width(&text)) * h * 1000.0;
            }
            (a, b, p[1], p[1] + h)
        };
        let c = |x: f64, y: f64| f.evo(frame::xform(&nw, [x, y, p[2]]));
        let q = [c(x1, y1), c(x0, y1), c(x0, y0), c(x1, y0)];
        cells.push(Cell { row, nw, r: [x0, x1, y0, y1, p[2]], ax: p[0], q });
    }
    // the screen surface under each AC1 cell, per null
    let mut done = vec![false; cells.len()];
    for a in 0..cells.len() {
        if done[a] || cells[a].row.skipped.as_deref() == Some("parent") {
            continue;
        }
        let same: Vec<usize> = (a..cells.len()).filter(|&b| cells[b].row.skipped.as_deref() != Some("parent") && cells[b].nw == cells[a].nw).collect();
        let fc = faces(&insts, &k, &cells[a].nw, &same.iter().map(|&b| &cells[b]).collect::<Vec<_>>());
        for &b in &same {
            done[b] = true;
            let c = &mut cells[b];
            let [x0, x1, y0, y1, z] = c.r;
            let hgt = y1 - y0;
            let (any, main) = fc.cover([x0, x1, y0, y1], z);
            let (_, top) = fc.cover([x0, x1, y0 - hgt, y1 - hgt], z);
            let (_, midv) = fc.cover([x0, x1, y0 - hgt / 2.0, y1 - hgt / 2.0], z);
            let (_, mir) = fc.cover([2.0 * c.ax - x1, 2.0 * c.ax - x0, y0, y1], z);
            c.row.on_surface = any;
            c.row.fit = [main, top, midv, mir];
        }
    }
    // pair each drawn AC1 cell with the nearest page box (greedy, nearest first)
    let ours: Vec<([[f64; 3]; 4], usize)> = boxes.iter().enumerate().map(|(n, b)| {
        let pg = &pages.iter().find(|(h, _)| *h == b.hud).unwrap().1;
        let [x, y, w, h] = b.b;
        ([to_car(pg, b.quad, x, y), to_car(pg, b.quad, x + w, y), to_car(pg, b.quad, x + w, y + h), to_car(pg, b.quad, x, y + h)], n)
    }).collect();
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (ci, c) in cells.iter().enumerate().filter(|(_, c)| c.row.skipped.is_none()) {
        for (q, oi) in &ours {
            pairs.push((len(sub(mid(q), mid(&c.q))), ci, *oi));
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut used_c, mut used_o) = (vec![false; cells.len()], vec![false; ours.len()]);
    let mut img = png.map(|_| pages.iter().map(|(_, pg)| image::RgbaImage::from_pixel(pg.width, pg.height, image::Rgba([0, 0, 0, 255]))).collect::<Vec<_>>());
    if let Some(im) = img.as_mut() {
        for b in &boxes {
            let pi = pages.iter().position(|(h, _)| *h == b.hud).unwrap();
            rect(&mut im[pi], b.cl, [70, 70, 70, 255], true);
        }
    }
    for (_, ci, oi) in pairs {
        if used_c[ci] || used_o[oi] {
            continue;
        }
        used_c[ci] = true;
        used_o[oi] = true;
        let b = &boxes[oi];
        let pg = &pages.iter().find(|(h, _)| *h == b.hud).unwrap().1;
        let c = &mut cells[ci];
        let oq = &ours[oi].0;
        let d = sub(mid(oq), mid(&c.q));
        let ax = |r: usize| [c.nw[r * 4], c.nw[r * 4 + 1], c.nw[r * 4 + 2]];
        // the driver's right is the null's -x
        c.row.d = [-dot(d, ax(0)) * 1000.0, dot(d, ax(1)) * 1000.0, dot(d, ax(2)) * 1000.0];
        c.row.dh = (len(sub(oq[0], oq[3])) - len(sub(c.q[0], c.q[3]))) * 1000.0;
        c.row.dw = (len(sub(oq[0], oq[1])) - len(sub(c.q[0], c.q[1]))) * 1000.0;
        c.row.px = b.px;
        c.row.ink_px = if c.row.ink_px.is_nan() { b.px } else { b.px * c.row.ink_px };
        let [x, y, w, h] = b.b;
        let cl = b.cl;
        c.row.on_page = x >= cl[0] - 0.6 && y >= cl[1] - 0.6 && x + w <= cl[0] + cl[2] + 0.6 && y + h <= cl[1] + cl[3] + 0.6
            && cl[0] >= 0.0 && cl[1] >= 0.0 && cl[0] + cl[2] <= pg.width as f64 + 0.5 && cl[1] + cl[3] <= pg.height as f64 + 0.5;
        if let Some(im) = img.as_mut() {
            let pi = pages.iter().position(|(h, _)| *h == b.hud).unwrap();
            rect(&mut im[pi], b.b, [40, 220, 40, 255], false);
            let pp: Vec<(f64, f64)> = c.q.iter().map(|p| to_page(pg, b.quad, *p)).collect();
            let (x0, y0) = (pp.iter().map(|p| p.0).fold(f64::MAX, f64::min), pp.iter().map(|p| p.1).fold(f64::MAX, f64::min));
            let (x1, y1) = (pp.iter().map(|p| p.0).fold(f64::MIN, f64::max), pp.iter().map(|p| p.1).fold(f64::MIN, f64::max));
            rect(&mut im[pi], [x0, y0, x1 - x0, y1 - y0], [230, 40, 40, 255], false);
        }
    }
    for c in cells.iter_mut().filter(|c| c.row.skipped.is_none() && c.row.px.is_nan()) {
        // (a car-frame item over no surface is left out: a template's leftover)
        c.row.skipped = Some(if c.row.on_surface == 0.0 { "no surface" } else { "no page box" }.into());
    }
    if let (Some(dir), Some(im)) = (png, img) {
        std::fs::create_dir_all(dir)?;
        for ((h, _), im) in pages.iter().zip(im) {
            im.save(dir.join(format!("{name}{}.png", if *h { "_hud" } else { "" })))?;
        }
    }
    Ok(cells.into_iter().map(|c| c.row).collect())
}

fn unq(s: String) -> String {
    match s.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        Some(t) => t.to_string(),
        None => s,
    }
}

fn rect(im: &mut image::RgbaImage, b: [f64; 4], c: [u8; 4], fill: bool) {
    let (w, h) = (im.width() as i64, im.height() as i64);
    let (x0, y0) = (b[0].round() as i64, b[1].round() as i64);
    let (x1, y1) = ((b[0] + b[2]).round() as i64 - 1, (b[1] + b[3]).round() as i64 - 1);
    for y in y0.max(0)..=y1.min(h - 1) {
        for x in x0.max(0)..=x1.min(w - 1) {
            if fill || x == x0 || x == x1 || y == y0 || y == y1 {
                im.put_pixel(x as u32, y as u32, image::Rgba(c));
            }
        }
    }
}
