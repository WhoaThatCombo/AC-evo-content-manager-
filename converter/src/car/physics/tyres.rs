//! Tyres: one EVO compound (`TyreCompound_Mod_<n>`) per source compound,
//! front and rear (one file for both when the axles are identical).
//!
//! EVO's tyres are generated per class (eco, road, supercar, hypercar,
//! racing slicks, F1). The converter starts from the class's stock tyre
//! closest in size (the template: its heat model, wear, pressure, speed
//! sensitivity, combined-slip form and brush exponent stay) and FITS the
//! force-curve fields to the source tyre (`tyrefit`): Dy0 / Dx0, the load
//! exponents, the peak slip angle and its load gain, the post-peak falloff
//! and the brake modifier, so the EVO tyre reproduces the source's
//! lateral and longitudinal force against slip at 0.4 .. 1.9 x the static
//! wheel load. Fz0 becomes the static wheel load.
//!
//! The grip level target is the source's x GRIP_K (OURS, docs/FORMATS.md,
//! "Car physics"): on 26 axles of the stock twins the EVO tyre's lateral
//! mu at 3 kN is 0.978 x AC1's (median; most within +-5 %). The class is
//! chosen by that target mu and the source name (slicks).
//!
//! Before the fit (master 18b6d27) only Dy0 / Dx0 were scaled so mu at the
//! static load matched; the template's peak slip angle, load sensitivity
//! and falloff stayed (`scaled_template` keeps that rule for reports).
//!
//! Temperature, wear, pressure (`perf_curve`, one note per tyre):
//! - grip by temperature: AC1's PERFORMANCE_CURVE ([THERMAL_FRONT] ...)
//!   becomes the tyre's thermalPerformanceCurve (TyresThermalPatchData f25,
//!   a `.curve` beside the tyre), points as they are: both are tread
//!   temperature in deg C -> grip multiplier, and the stock EVO curves are
//!   AC1 luts carried over (F1 2025 / 2026 inters = AC1 ks_ferrari_f2004
//!   tcurvesoft.lut point for point but the plateau, AC1 70 .. 115 C, EVO
//!   80 .. 100 C; F1 2004 dry keeps its 70 C plateau start and 300 C = 0.6;
//!   eco keeps tcurve_street.lut's 110 .. 220 C).
//! - the heat model (warm-up, cooling, core) stays the template's: AC1's
//!   SURFACE / PATCH / CORE_TRANSFER, FRICTION_K, ROLLING_K, COOL_FACTOR
//!   drive a different model (EVO: density, specific heat, conductivity,
//!   road conduction, Reynolds cooling) with no field-for-field match.
//! - wear stays the template's: AC1 WEAR_CURVE is grip % by virtual km,
//!   EVO wearCurve (TyresModelData f14) grip % by tread mm left, used at a
//!   rate (treadConsumptionK) that no stock pair calibrates against km.
//! - pressure stays the template's: AC1 PRESSURE_IDEAL is not carried by
//!   the stock twins (every one uses its class tyre: AC1 Countach ideal 45
//!   / cold 38 psi -> EVO road / supercar 31 / 30 with a 28 psi setup; AC1
//!   F2004 23 / 10 -> 27 with 23), and AC1 road ideals (median 42 psi) sit
//!   far above every EVO road class (29 .. 31).

use anyhow::Result;

use super::pbx::{self, f};
use super::sctm::{Falloff, Sctm};
use super::Ctx;
use crate::io::pb::{Msg, Val};
use crate::source::{Shape, Thermal, Tyre};

/// EVO lateral mu over source lateral mu (OURS, from the stock twins).
pub const GRIP_K: f64 = 0.98;

/// Lateral / longitudinal peak mu of a source tyre at a load (from its curve).
pub fn source_mu(t: &Tyre, fz: f64) -> (f64, f64) {
    let mut my = 0.0f64;
    let mut a = 0.5f64;
    while a < 30.0 {
        my = my.max(t.curve.force(fz, a.to_radians(), 0.0, super::tyrefit::SPEED).0);
        a += 0.25;
    }
    let mut mx = 0.0f64;
    let mut s = 0.005f64;
    while s < 0.6 {
        mx = mx.max(t.curve.force(fz, 0.0, s, super::tyrefit::SPEED).1);
        s *= 1.05;
    }
    (my / fz, mx / fz)
}

/// The EVO class directory for a compound.
pub fn class_of(name: &str, mu: f64) -> &'static str {
    let n = name.to_lowercase();
    let slick = n.contains("slick") && !n.contains("semi");
    if mu >= 1.70 {
        "f1_2004"
    } else if slick || mu >= 1.45 {
        "racing_slicks"
    } else if mu < 1.12 {
        "eco"
    } else if mu < 1.32 {
        "road"
    } else if mu < 1.40 {
        "supercar"
    } else {
        "hypercar"
    }
}

pub struct Template {
    pub path: String,
    pub msg: Msg,
}

fn size_of(m: &Msg) -> (f64, f64, f64) {
    let t = m.sub(3).unwrap_or_default();
    (pbx::rf(&t, 1).unwrap_or(0.2), pbx::rf(&t, 2).unwrap_or(0.3), pbx::rf(&t, 6).unwrap_or(0.2))
}

/// The stock tyre of `class` closest in size; offline: the donor's.
pub fn template(files: &crate::files::Files, base: &str, game: Option<&crate::io::kspkg::Pkg>, class: &str, t: &Tyre) -> Option<Template> {
    let score = |m: &Msg| {
        let (w, r, rim) = size_of(m);
        ((w - t.width) / 0.05).powi(2) + ((r - t.radius) / 0.02).powi(2) + ((rim - t.rim_radius) / 0.0254).powi(2)
    };
    let mut cands: Vec<(String, Vec<u8>)> = Vec::new();
    if let Some(g) = game {
        let pre = format!("content\\cars\\common_phsx\\tyres\\{class}\\");
        // (the f1 families hold their rain tyres too, the slicks' size to the
        // millimetre: an F1 car's fronts came out on an intermediate)
        let dry = |p: &str| !p.contains("_wet_") && !p.contains("_inter_");
        for e in g.entries.iter().filter(|e| e.path.to_lowercase().starts_with(&pre) && e.path.to_lowercase().ends_with(".tyre") && dry(&e.path.to_lowercase())) {
            if let Ok(b) = g.read(e) {
                cands.push((e.path.clone(), b));
            }
        }
    }
    if cands.is_empty() {
        // offline: the donor's own (eco / road / supercar 215/35 R18)
        let alt = match class { "eco" => "eco", "road" => "road", _ => "supercar" };
        let pre = format!("{base}\\tyres\\{alt}\\").to_lowercase();
        for (p, b) in files.map.iter().filter(|(k, _)| k.to_lowercase().starts_with(&pre) && k.to_lowercase().ends_with(".tyre")) {
            cands.push((p.clone(), b.clone()));
        }
    }
    let mut best: Option<(f64, Template)> = None;
    for (path, b) in cands {
        if let Ok(m) = Msg::parse(&b) {
            let s = score(&m);
            if best.as_ref().map(|(bs, _)| s < *bs).unwrap_or(true) {
                best = Some((s, Template { path, msg: m }));
            }
        }
    }
    best.map(|b| b.1)
}

/// Every `content\...\*.curve` string in a file.
fn curve_refs(b: &[u8]) -> Vec<String> {
    let re = regex::bytes::Regex::new(r"(?i)content\\[ -~]*?\.curve").unwrap();
    re.find_iter(b).map(|m| String::from_utf8_lossy(m.as_bytes()).into_owned()).collect()
}

/// The template's forms for what the source leaves undocumented.
pub fn shape_of(t: &Sctm) -> Shape {
    let ky = 1.0 / t.tan_peak(t.fz0);
    let kx = if t.sr_peak > 0.0 { 1.0 / t.sr_peak } else { t.cf_x_mult * ky };
    Shape {
        brush_exp: t.brush_exp,
        post_exp_y: if t.post_y[2] > 0.0 { t.post_y[2] } else { 1.0 },
        post_exp_x: if t.post_x[2] > 0.0 { t.post_x[2] } else { 1.0 },
        kx_over_ky: kx / ky,
    }
}

/// The pre-fit rule (master 18b6d27): the template with Dy0 / Dx0 scaled so
/// mu at the static load is GRIP_K x the source's. For reports.
pub fn scaled_template(t: &Sctm, src: &Tyre, fz: f64) -> Sctm {
    let (my, mx) = source_mu(src, fz);
    let mut o = *t;
    o.dy0 *= GRIP_K * my / t.d_y(fz);
    o.dx0 *= GRIP_K * mx / t.d_x(fz);
    o
}

/// The source's grip-by-temperature curve for EVO's thermalPerformanceCurve
/// (TyresThermalPatchData f25): both map the tread's working temperature
/// in deg C to a grip multiplier, so the points carry over as they are.
/// None when the source has no usable curve (the template's stays).
pub fn perf_curve(th: &Thermal) -> Option<Vec<(f64, f64)>> {
    let mut p: Vec<(f64, f64)> = th.perf.iter().copied().filter(|(x, y)| x.is_finite() && y.is_finite()).collect();
    p.sort_by(|a, b| a.0.total_cmp(&b.0));
    p.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-9);
    let peak = p.iter().map(|q| q.1).fold(f64::MIN, f64::max);
    (p.len() >= 2 && (0.5..=2.0).contains(&peak) && p.iter().all(|q| q.1 >= 0.0)).then_some(p)
}

/// The temperatures (deg C) where a performance curve is within 0.5 % of
/// its peak: the first and last such point.
pub fn optimum(c: &[(f64, f64)]) -> Option<(f64, f64)> {
    let peak = c.iter().map(|q| q.1).fold(f64::MIN, f64::max);
    let w: Vec<f64> = c.iter().filter(|q| q.1 >= peak * 0.995).map(|q| q.0).collect();
    Some((*w.first()?, *w.last()?))
}

/// What the tyre took from the source's temperature, wear and pressure data
/// and what stayed the template's (`m` = the written compound).
fn heat_note(file: &str, th: &Thermal, perf: Option<&[(f64, f64)]>, t_window: Option<(f64, f64)>, m: &Msg) -> String {
    let win = |w: Option<(f64, f64)>| w.map(|(a, b)| format!("{a:.0}-{b:.0} C")).unwrap_or_else(|| "?".into());
    let name = if th.perf_name.is_empty() { "none" } else { th.perf_name.as_str() };
    let heat = match perf {
        Some(p) => format!("grip by temperature from AC1 {name} (optimum {}; template's {})", win(optimum(p)), win(t_window)),
        None => format!("grip by temperature kept the template's (optimum {}; AC1 {name} unusable)", win(t_window)),
    };
    let wear = match (th.wear.first(), th.wear.last()) {
        (Some(a), Some(b)) => format!("AC1 WEAR_CURVE {:.1} % new, {:.1} % at {:.1} km", a.1, b.1, b.0),
        _ => "no AC1 WEAR_CURVE".into(),
    };
    let tread = pbx::rf_at(m, &[3, 8]).unwrap_or(0.0);
    let ideal = pbx::rf_at(m, &[6, 5]).unwrap_or(0.0);
    let psi = |v: Option<f64>| v.map(|x| format!("{x:.0}")).unwrap_or_else(|| "-".into());
    format!(
        "physics: tyre {file} heat / wear / pressure: {heat}; warm-up and cooling, wear ({tread:.0} mm tread, the template's wear curve; {wear}) and pressure (ideal {ideal:.0} psi; AC1 ideal {} / cold {}) kept the template's (not carried: no matching EVO form or calibration)",
        psi(th.ideal_psi), psi(th.static_psi)
    )
}

/// The fitted compound and how close it came.
pub struct Fitted {
    pub path: String,
    pub rate: f64,
    pub class: &'static str,
    pub template: String,
    pub sctm: Sctm,
    pub before: Sctm,
    pub err: super::tyrefit::Error,
    pub err_before: super::tyrefit::Error,
}

/// Fit one source tyre onto `class`'s nearest template; the EVO tyre file.
pub fn fit_one(files: &crate::files::Files, base: &str, game: Option<&crate::io::kspkg::Pkg>, a: &mut Tyre, fz: f64, class: &'static str) -> Result<(Template, Fitted)> {
    let t = template(files, base, game, class, a).ok_or_else(|| anyhow::anyhow!("no tyre template for class {class} (no game content and no donor tyre)"))?;
    let tm = Sctm::from_compound(&t.msg).ok_or_else(|| anyhow::anyhow!("template {} has no tyre model", t.path))?;
    let mut tm = tm;
    // its own fade with sliding speed: the stock slicks' differ four times
    // over from one size to the next, and the nearest size gave a GT2 car the
    // most of it (its locked fronts held 0.75 where AC1's hold 1.15)
    if let Some(k) = a.speed_sensitivity {
        (tm.falloff_y, tm.falloff_x) = (Falloff::of_sensitivity(k, 120.0), Falloff::of_sensitivity(k, 80.0));
    }
    a.curve.set_shape(&shape_of(&tm));
    let (fit, err) = super::tyrefit::fit(a.curve.as_ref(), GRIP_K, fz, &tm);
    let before = scaled_template(&tm, a, fz);
    let err_before = super::tyrefit::error(a.curve.as_ref(), GRIP_K, fz, &before);
    let path = t.path.clone();
    Ok((t, Fitted { path: String::new(), rate: 0.0, class, template: path, sctm: fit, before, err, err_before }))
}

fn build(c: &mut Ctx, a: &Tyre, file: &str, class: &'static str, (t, mut out): (Template, Fitted)) -> Result<Fitted> {
    let fit = out.sctm;
    let dir = format!("{}\\tyres\\{class}", c.base);
    // the source's grip-by-temperature curve replaces the template's
    let perf = perf_curve(&a.thermal);
    let t_perf = t.msg.sub(5).and_then(|th| th.str(25));
    let t_window = t_perf.as_ref().and_then(|p| c.read_any(p)).map(|b| pbx::read_curve(&b)).and_then(|l| optimum(&l));
    // the template's other curves (wear, pressure spring) move into the car folder
    let tbytes = t.msg.encode();
    let mut pairs: Vec<(String, String)> = Vec::new();
    for r in curve_refs(&tbytes) {
        if perf.is_some() && t_perf.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(&r)) {
            continue;
        }
        let name = r.rsplit('\\').next().unwrap_or("x.curve").to_lowercase();
        let dst = format!("{dir}\\{name}");
        if !r.eq_ignore_ascii_case(&dst) {
            if let Some(b) = c.read_any(&r) {
                c.put(&dst, b);
            }
            pairs.push((r, dst));
        }
    }
    let pr: Vec<(&str, &str)> = pairs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut m = Msg::parse(&crate::donor::rename_content(file, &tbytes, &pr))?;
    m.set_str(1, &a.name);
    m.set_str(2, &a.short.chars().take(3).collect::<String>());
    let (tw, tr, _) = size_of(&t.msg);
    {
        let td = m.msg_mut(3)?;
        let ai = pbx::rf(td, 5).unwrap_or(1.5);
        f(td, 1, a.width);
        f(td, 2, a.radius);
        f(td, 6, a.rim_radius);
        // angular inertia scales with width x radius^2
        f(td, 5, ai * (a.width / tw) * (a.radius / tr).powi(2));
    }
    {
        let md = m.msg_mut(4)?;
        for (num, v) in [(1u32, fit.dy0), (2, fit.dx0), (3, fit.ls_y), (4, fit.ls_x), (5, fit.fz0), (6, fit.fla), (7, fit.fla_gain), (9, fit.brake_dx_mod)] {
            f(md, num, v);
        }
        for (k, v) in fit.post_y.iter().chain(fit.post_x.iter()).enumerate() {
            f(md, 80 + k as u32, *v);
        }
        // use_slip_falloff: without it the game leaves 80..85 unread
        // (20260907 FUN_142369bd0) and the tyre keeps all its grip past the
        // peak. The stock f1, wet and vintage families have it off: every
        // car on f1_2004 (mu from 1.70) slid and locked at full grip
        pbx::b(md, 79, true);
        md.fields.sort_by_key(|x| x.num);
    }
    if a.speed_sensitivity.is_some() {
        let sd = m.msg_mut(8)?;
        for (o, x) in [([8, 9, 11, 12, 13], fit.falloff_y), ([113, 114, 112, 115, 116], fit.falloff_x)] {
            for (n, v) in o.into_iter().zip([x.ref_speed, x.sens, x.mu0t, x.t_sens, x.t_ref]) {
                sd.remove(n);
                if v != 0.0 {
                    f(sd, n, v);
                }
            }
        }
        sd.fields.sort_by_key(|x| x.num);
    }
    if let Some([gain, k0, k1]) = a.camber {
        let cd = m.msg_mut(7)?;
        // (8 / 9: the same on the longitudinal peak, which AC1 leaves alone)
        for n in [1, 4, 5, 8, 9] {
            cd.remove(n);
        }
        for (n, v) in [(1u32, gain), (4, k0), (5, k1)] {
            f(cd, n, v);
        }
        cd.fields.sort_by_key(|x| x.num);
    }
    {
        let init = m.msg_mut(12)?;
        f(init, 1, (a.width * 1000.0).round());
        f(init, 2, ((a.radius - a.rim_radius) / a.width * 100.0).round().clamp(20.0, 90.0));
        f(init, 3, (a.rim_radius * 2.0 / 0.0254).round());
    }
    if let Some(p) = &perf {
        let dst = format!("{dir}\\{}", file.replace(".tyre", "_tcurve.curve"));
        c.put(&dst, pbx::curve(p));
        m.msg_mut(5)?.set_str(25, &dst);
    }
    out.rate = m.sub(3).and_then(|t| pbx::rf(&t, 3)).unwrap_or(280000.0);
    out.path = format!("{dir}\\{file}");
    c.put(&out.path, m.encode());
    let (e, b) = (&out.err, &out.err_before);
    c.note(format!(
        "physics: tyre {file} fitted on {}: lateral RMS {:.1} % (template rule {:.1}), peak {:+.1} % at {:+.2} deg, falloff {:+.1} %, load mu {:+.1} / {:+.1} %; braking peak {:+.1} % (was {:+.1})",
        t.path, e.rms_y, b.rms_y, e.peak_y, e.peak_alpha, e.falloff_y, e.mu_y_light, e.mu_y_heavy, e.peak_x_brake, b.peak_x_brake
    ));
    c.note(heat_note(file, &a.thermal, perf.as_deref(), t_window, &m));
    Ok(out)
}

pub fn write(c: &mut Ctx) -> Result<()> {
    let fz = [c.src.wheel_load(0), c.src.wheel_load(1)];
    let mut comps = std::mem::take(&mut c.src.compounds);
    if comps.is_empty() {
        anyhow::bail!("the source car has no tyre compound (tyres.ini [FRONT] / [REAR])");
    }
    // the game's mod compounds are TyreCompound_Mod_1..10
    if comps.len() > 10 {
        c.note(format!("physics: {} source compounds; the first 10 are kept", comps.len()));
        comps.truncate(10);
    }
    let default = c.src.default_compound.min(comps.len() - 1);
    let cg = c.src.cg_front;
    let mut physic: Vec<(String, String)> = Vec::new();
    let mut fits: Vec<[Fitted; 2]> = Vec::new();
    let slug = |s: &str| s.to_lowercase().chars().map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' }).collect::<String>();
    // one class per compound (both axles), from the weight-averaged target mu
    let mus: Vec<_> = comps.iter().map(|comp| {
        let (mf, mr) = (source_mu(&comp.tyres[0], fz[0]).0, source_mu(&comp.tyres[1], fz[1]).0);
        (mf, mr, class_of(&comp.tyres[0].name, GRIP_K * (mf * cg + mr * (1.0 - cg))))
    }).collect();
    // the fits, a second or two each and none needing another: side by side
    // (they were nearly all of the physics stage, one after the other)
    let mut fitted = {
        use rayon::prelude::*;
        let (files, base, game) = (&*c.files, c.base.as_str(), c.game.as_ref());
        let jobs: Vec<(&mut Tyre, f64, &'static str)> = comps.iter_mut().zip(&mus).flat_map(|(comp, m)| {
            let [f, r] = &mut comp.tyres;
            [(f, fz[0], m.2), (r, fz[1], m.2)]
        }).collect();
        jobs.into_par_iter().map(|(t, z, class)| fit_one(files, base, game, t, z, class)).collect::<Vec<_>>()
    }.into_iter();
    for (k, comp) in comps.iter().enumerate() {
        let [fa, ra] = &comp.tyres;
        let (mf, mr, class) = mus[k];
        let stem = c.stem.clone();
        let ff = build(c, fa, &format!("{stem}_{k}_{}_front.tyre", slug(&fa.short)), class, fitted.next().expect("a fit a tyre")?)?;
        let fr = build(c, ra, &format!("{stem}_{k}_{}_rear.tyre", slug(&ra.short)), class, fitted.next().expect("a fit a tyre")?)?;
        c.note(format!("physics: compound {k} {:?}: {}, mu_y {:.3} / {:.3} (source {:.3} / {:.3} at {:.0} / {:.0} N)",
            fa.name, class, ff.sctm.d_y(fz[0]), fr.sctm.d_y(fz[1]), mf, mr, fz[0], fz[1]));
        if k == default {
            c.d.tyre_radius = [fa.radius, ra.radius];
            c.d.mu_y = [ff.sctm.d_y(fz[0]), fr.sctm.d_y(fz[1])];
            c.d.mu_x = [ff.sctm.d_x(fz[0]), fr.sctm.d_x(fz[1])];
            c.d.tyre_rate = [ff.rate, fr.rate];
        }
        physic.push((ff.path.clone(), fr.path.clone()));
        fits.push([ff, fr]);
    }
    c.src.compounds = comps;
    c.fits = fits;
    c.d.compounds = physic.len();
    c.d.default_compound = default;
    // CarData: the default compound's files
    c.cd.remove(10);
    c.cd.remove(11);
    c.cd.push(10, Val::Bytes(physic[default].0.clone().into_bytes()));
    c.cd.push(11, Val::Bytes(physic[default].1.clone().into_bytes()));
    // compatible tyres: Mod_1.. in source order, each with the car's tyre textures
    let pre = format!("{}\\presets\\", c.base).to_lowercase();
    let ct: Vec<String> = c.files.map.keys().filter(|k| k.to_lowercase().starts_with(&pre) && k.to_lowercase().ends_with(".compatibletyres")).cloned().collect();
    let mut dressed: Vec<String> = Vec::new();
    for p in ct {
        let mut m = Msg::parse(c.files.get(&p).unwrap())?;
        let tex = m.subs(3).first().and_then(|g| g.str(2));
        dressed.extend(tex.clone());
        m.remove(2);
        m.remove(3);
        for (k, (pf, pr)) in physic.iter().enumerate() {
            let mut e = Msg::default();
            pbx::i(&mut e, 1, 5001 + k as i64);
            e.set_str(2, pf);
            e.set_str(3, pr);
            m.push(2, Val::Msg(e));
            let mut g = Msg::default();
            pbx::i(&mut g, 1, 5001 + k as i64);
            if let Some(t) = &tex {
                g.set_str(2, t);
            }
            m.push(3, Val::Msg(g));
        }
        c.files.put(&p, m.encode());
    }
    // the tyre textures also name the compounds they dress (f4, packed):
    // a reader that picks the brand by compound id finds the car's own set
    // (with only the donor's road compound listed, the car's 5001.. found
    // none and the tyre fell back to a blank stock one)
    for t in dressed {
        let Some(b) = c.files.get(&t) else { continue };
        let mut tt = Msg::parse(b)?;
        let mut ids: Vec<u64> = tt.all(4).flat_map(|v| match v {
            Val::Varint(x) => vec![*x],
            Val::Bytes(b) => crate::io::pb::varints(b),
            _ => vec![],
        }).collect();
        for k in 0..physic.len() {
            let id = 5001 + k as u64;
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let packed: Vec<u32> = ids.iter().map(|x| *x as u32).collect();
        tt.remove(4);
        tt.push(4, Val::Bytes(crate::io::pb::varint_bytes(&packed)));
        c.files.put(&t, tt.encode());
    }
    // the mechanical preset's default compound
    let mp: Vec<String> = c.files.map.keys().filter(|k| k.to_lowercase().starts_with(&pre) && k.to_lowercase().ends_with(".mechanicalcarpreset")).cloned().collect();
    for p in mp {
        let mut m = Msg::parse(c.files.get(&p).unwrap())?;
        pbx::i(&mut m, 7, 5001 + default as i64);
        c.files.put(&p, m.encode());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lut(s: &str) -> Vec<(f64, f64)> {
        crate::ac1::ini::lut(&format!("({s})"))
    }

    // AC1 ks_ferrari_488_gt3 tcurve_slicksGT3s.lut
    const GT3_SOFT: &str = "0=0.70|20=0.80|45=0.90|60=0.98|70=1.0|80=1.0|85=1.0|100=0.97|140=0.95|160=0.95|180=0.95|240=0.80|300=0.60";
    // AC1 ks_mazda_miata tcurve_street90.lut
    const STREET90: &str = "0=0.80|20=0.95|40=0.98|60=0.99|75=1.0|80=1.0|95=0.98|100=0.94|110=0.94|140=0.93|160=0.90|220=0.90|250=0.60";

    #[test]
    fn ac1_performance_curve_carries_as_is() {
        let th = Thermal { perf: lut(GT3_SOFT), perf_name: "tcurve_slicksGT3s.lut".into(), ..Default::default() };
        let p = perf_curve(&th).unwrap();
        assert_eq!(p, lut(GT3_SOFT));
        assert_eq!(optimum(&p), Some((70.0, 85.0)));
        // round trip through the game's .curve form
        let back = pbx::read_curve(&pbx::curve(&p));
        assert_eq!(back.len(), 13);
        assert!(back.iter().zip(&p).all(|(a, b)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-6));
        let th = Thermal { perf: lut(STREET90), ..Default::default() };
        assert_eq!(optimum(&perf_curve(&th).unwrap()), Some((75.0, 80.0)));
    }

    #[test]
    fn optimum_of_stock_curves() {
        // EVO f1_2004 tcurve_f12004_dry.curve (the stock F2004's slicks)
        let f2004 = [(56.73, 0.9583), (62.97, 0.9849), (68.98, 0.999), (70.0, 1.0), (90.0, 1.0), (105.0, 1.0), (112.9, 0.9865)];
        assert_eq!(optimum(&f2004), Some((68.98, 105.0)));
        // AC1 ks_lotus_25 tcurve_f167.lut: a wide window
        assert_eq!(optimum(&lut("0=0.98|20=0.99|40=1.0|80=1.0|90=1.0|110=0.995|140=0.98|180=0.95|240=0.80|300=0.60")), Some((40.0, 110.0)));
    }

    #[test]
    fn unusable_curves_keep_the_template() {
        assert!(perf_curve(&Thermal::default()).is_none());
        assert!(perf_curve(&Thermal { perf: vec![(80.0, 1.0)], ..Default::default() }).is_none());
        assert!(perf_curve(&Thermal { perf: lut("0=0|100=0"), ..Default::default() }).is_none());
        assert!(perf_curve(&Thermal { perf: lut("0=0.9|50=-1|100=1"), ..Default::default() }).is_none());
        // unsorted and repeated points are put in order
        let p = perf_curve(&Thermal { perf: vec![(100.0, 0.95), (0.0, 0.8), (70.0, 1.0), (70.0, 1.0)], ..Default::default() }).unwrap();
        assert_eq!(p, vec![(0.0, 0.8), (70.0, 1.0), (100.0, 0.95)]);
    }

    #[test]
    fn heat_note_names_what_was_kept() {
        // the stock slick template's tread and ideal pressure
        let mut m = Msg::default();
        f(m.msg_mut(3).unwrap(), 8, 3.0);
        f(m.msg_mut(6).unwrap(), 5, 27.0);
        let th = Thermal {
            perf: lut(GT3_SOFT),
            perf_name: "tcurve_slicksGT3s.lut".into(),
            wear: lut("0=99.5|0.48=100|0.96=100|4.8=98|12=94|19.2=90|28.8=88"),
            ideal_psi: Some(26.0),
            static_psi: Some(16.0),
        };
        let p = perf_curve(&th).unwrap();
        let n = heat_note("x_0_s_front.tyre", &th, Some(&p), Some((68.98, 105.0)), &m);
        assert!(n.contains("from AC1 tcurve_slicksGT3s.lut (optimum 70-85 C; template's 69-105 C)"), "{n}");
        assert!(n.contains("3 mm tread"), "{n}");
        assert!(n.contains("AC1 WEAR_CURVE 99.5 % new, 88.0 % at 28.8 km"), "{n}");
        assert!(n.contains("ideal 27 psi; AC1 ideal 26 / cold 16"), "{n}");
        let n = heat_note("x.tyre", &Thermal::default(), None, Some((70.0, 105.0)), &m);
        assert!(n.contains("kept the template's (optimum 70-105 C; AC1 none unusable)"), "{n}");
    }
}
