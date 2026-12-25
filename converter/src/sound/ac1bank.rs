//! Reader for Assetto Corsa's car sound banks: FMOD Studio 1.08 banks (RIFF `FEV `,
//! FMT version 0x50). The object lists are the ones FMOD Studio 2.03 still writes
//! (docs/FMOD_BANK.md); some items are laid out differently (docs/FMOD_BANK.md,
//! "FMOD Studio 1.08 banks"). The reader turns the bank into the same runtime model
//! `bankread` gives for a 2.03 bank, so `mkfmod` can decompile its events into an FMOD
//! Studio 2.03 project:
//!
//! * sheet placement lives in the parameter layout (instrument, start, length) and is
//!   moved into the instrument's trigger code as its first term, as 2.03 stores it;
//! * event parameter instances become `event ^ parameter` (2.03 derived ids);
//! * curves name their driving parameter in the CTRL item (returned in `curve_param`);
//! * parameter velocity / seek speed become a seek modulator (`seek`);
//! * the event bus list (2.03 EVTB) is rebuilt from the bus graph.

use anyhow::{anyhow, bail, Context, Result};
use std::collections::BTreeMap;
use crate::det::HashMap;

use super::bankread::{self as br, Bank, Bus, Curve, Ctrl, Effect, Event, Inst, Instrument, Layout, Marker, Modu, Node, PVal, Param, Prop, Timeline,
    Tran, R};
use super::ac1nest::{inline, EvInst, Side};
use super::bankwrite::prj::Guid;

/// A 1.08 bank in the 2.03 model.
pub struct Ac1Bank {
    pub bank: Bank,
    /// curve -> the parameter driving it
    pub curve_param: HashMap<Guid, Guid>,
    /// parameter -> seek modulator (1.08 seek speed)
    pub seek: HashMap<Guid, Modu>,
    /// FSB5 codec of the bank's samples (2 PCM16, 0x0f Vorbis, 0x10 FADPCM)
    pub codec: u32,
    /// event -> the instruments placed on its timeline / sheets (top level)
    pub event_insts: HashMap<Guid, Vec<Guid>>,
    /// instrument -> its sheet placement (parameter, start, length)
    pub sheet: HashMap<Guid, (Guid, f32, f32)>,
    /// instrument -> its own trigger conditions (without the sheet range)
    pub cond: HashMap<Guid, Vec<u8>>,
}

pub const FORMAT: u32 = 0x50;
/// The older layout (FMOD Studio 1.07; two AC1 cars ship it): docs/FMOD_BANK.md, "0x38 banks".
pub const FORMAT_OLD: u32 = 0x38;

/// 0x38 banks give speaker formats as the Studio channel enum; 0x50 as the speaker mode.
fn speaker(old: bool, m: u32) -> u32 {
    if !old {
        return m;
    }
    match m {
        0 => 2,
        1 => 3,
        2 | 5 => 6,
        3 => 4,
        4 => 5,
        6 => 7,
        x => x,
    }
}

fn items<'a>(proj: &'a Node, l: &[u8; 4]) -> Vec<&'a Node> {
    proj.list(l).map(|n| n.kids().iter().filter(|k| k.id() != *b"LCNT").collect()).unwrap_or_default()
}

fn chunk<'a>(it: &'a Node, id: &[u8; 4]) -> Result<&'a [u8]> {
    it.chunk(id).ok_or_else(|| anyhow!("{} item without {}", String::from_utf8_lossy(&it.id()), String::from_utf8_lossy(id)))
}

fn bus(list: [u8; 4], it: &Node, head: &[u8; 4], old: bool) -> Result<Bus> {
    let mut r = R::new(chunk(it, head)?);
    let id = r.guid()?;
    // 0x38 master buses end after the guid
    let (output, out_mode) = if r.left() == 0 { (Guid::ZERO, 3) } else { r.sub(|s| Ok((s.guid()?, s.u32()?)))? };
    let out_mode = speaker(old, out_mode);
    // 1.08 BUS: u8 flags, u32 input mode, [pre], [post], {f32 volume, f32 pitch}, u32 max instances, u32 stealing
    let mut r = R::new(chunk(it, b"BUS ")?);
    let flags = r.u8()? as u32;
    let in_mode = speaker(old, r.u32()?);
    let pre = r.guids()?;
    let post = r.guids()?;
    // {f32 volume, f32 pitch}: the pitch is the event master's (semitones)
    let (volume, pitch) = r.sub(|s| Ok((s.f32()?, s.f32().unwrap_or(0.0))))?;
    // 0x38: no instance limit / stealing
    let max_inst = if r.left() >= 4 { r.u32()? } else { 0x7fff_ffff };
    let steal = if r.left() >= 4 { r.u32()? } else { 0 };
    Ok(Bus { list, id, output, out_mode, flags, in_mode, pre, post, volume, pitch, vcas: Vec::new(), max_inst, steal, props: br::prps(it)? })
}

/// 1.08 INST: as 2.03 but a u8 where 2.03 has its first reserved f32 and the bus block's last
/// word is the output format; it ends after the f32 that follows the start offset (no trigger
/// code on any AC1 bank seen; one is read if the item is longer).
/// 0x38 INST: the instrument speaker format is the Studio channel enum and the item ends
/// after the stealing word (no timeline / start offset, no trigger code).
fn inst(b: &[u8], old: bool) -> Result<Inst> {
    let mut r = R::new(b);
    let timeline = r.guid()?;
    let volume = r.f32()?;
    let pitch = r.f32()?;
    let loops = r.i32()?;
    let cutoff = r.u32()?;
    let _ = r.u8()?;
    let prob = r.f32()?;
    let dmin = r.f32()?;
    let dmax = r.f32()?;
    let _ = (r.u32()?, r.u32()?);
    let ap_param = r.guid()?;
    let ap_root = r.f32()?;
    let ap_min = r.f32()?;
    let max_voices = r.u32()?;
    let (bus, fmt) = r.sub(|s| Ok((s.guid()?, s.u32()?)))?;
    let fmt = speaker(old, fmt);
    let steal = r.u32()?;
    let (tl_off, start_off, code) = if old {
        (0, 0.0, Vec::new())
    } else {
        let t = r.u32()?;
        let s = r.f32()?;
        let _ = r.f32()?;
        (t, s, if r.left() >= 4 { r.code()? } else { Vec::new() })
    };
    Ok(Inst { timeline, volume, pitch, loops, cutoff, prob, dmin, dmax, ap_param, ap_root, ap_min, max_voices, bus, fmt, steal, tl_off, start_off, code,
        props: Vec::new() })
}

/// 1.08 pan DSP (21 parameters) -> the 2.03 one (24): 2D height blend 0, attenuation range
/// (empty data), override range on (1.08 spatialisers carry their own min / max distance).
fn pan_203(mut p: Vec<PVal>) -> Vec<PVal> {
    if p.len() == 21 {
        p.push(PVal::F(0.0));
        p.push(PVal::D(Vec::new()));
        p.push(PVal::B(true));
    }
    p
}

pub(crate) fn term(gp: &Guid, tag: u32, lo: f32, hi: f32) -> Vec<u8> {
    let mut v = 0x11u32.to_le_bytes().to_vec();
    v.extend_from_slice(&gp.0);
    v.extend_from_slice(&tag.to_le_bytes());
    v.extend_from_slice(&lo.to_le_bytes());
    v.extend_from_slice(&hi.to_le_bytes());
    v
}

/// Trigger code with a sheet range in front of the instrument's own conditions (2.03 form).
pub fn with_sheet(gp: &Guid, lo: f32, hi: f32, pmax: f32, cond: &[u8]) -> Vec<u8> {
    // (a sheet of no length holds its one point)
    let tag = if hi >= pmax || hi <= lo { 0x5020 } else { 0x5220 };
    let mut v = term(gp, tag, lo, hi);
    if !cond.is_empty() {
        v.extend_from_slice(&0x1002u32.to_le_bytes());
        v.extend_from_slice(cond);
        v.extend_from_slice(&0x30u32.to_le_bytes());
    }
    v
}

/// A sheet placement as a condition.
pub(super) fn term_of(gp: &Guid, start: f32, len: f32, pmax: f32) -> Vec<u8> {
    with_sheet(gp, start, start + len, pmax, &[])
}

/// Trigger code with its parameters replaced.
pub(super) fn remap_code(code: &[u8], f: &dyn Fn(&Guid) -> Guid) -> Vec<u8> {
    let mut out = Vec::with_capacity(code.len());
    let mut i = 0;
    while i + 4 <= code.len() {
        let t = u32::from_le_bytes(code[i..i + 4].try_into().unwrap());
        out.extend_from_slice(&code[i..i + 4]);
        i += 4;
        if t == 0x11 && i + 16 + 12 <= code.len() {
            let gp = Guid(code[i..i + 16].try_into().unwrap());
            out.extend_from_slice(&f(&gp).0);
            out.extend_from_slice(&code[i + 16..i + 28]);
            i += 28;
        }
    }
    out.extend_from_slice(&code[i..]);
    out
}

pub fn read(data: &[u8]) -> Result<Ac1Bank> {
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"FEV " {
        bail!("not an FMOD bank (no RIFF FEV header)");
    }
    let top = br::tree(&data[12..])?;
    let ver = br::version(&top)?;
    if ver != FORMAT && ver != FORMAT_OLD {
        bail!("bank format version {ver:#x} (the AC1 reader knows {FORMAT:#x} = FMOD Studio 1.08 and {FORMAT_OLD:#x})");
    }
    let old = ver == FORMAT_OLD;
    let proj = top.iter().find(|n| matches!(n, Node::List(t, _) if t == b"PROJ")).ok_or_else(|| anyhow!("bank without PROJ"))?;
    let mut bk = Bank::default();
    if let Some(b) = proj.chunk(b"BNKI") {
        let mut r = R::new(b);
        bk.id = r.guid()?;
        // 0x38: guid + 8 bytes, no event count
        bk.n_events = if old { items(proj, b"EVTS").len() as u32 } else {
            r.u32()?;
            r.u32()?;
            r.u32()?
        };
    }
    for (l, head) in [(b"IBSS", b"IBSB"), (b"GBSS", b"GBSB"), (b"RBSS", b"RBSB"), (b"MBSS", b"MBSB")] {
        for it in items(proj, l) {
            let b = bus(*l, it, head, old).with_context(|| format!("{}", String::from_utf8_lossy(l)))?;
            bk.buses.insert(b.id, b);
        }
    }
    // ---- effects: BEFB {guid, u32 speaker mode, u32 DSP type, u8 bypass}
    for it in items(proj, b"BEFX") {
        let mut r = R::new(chunk(it, b"BEFB")?);
        let (id, _mode, dsp) = (r.guid()?, r.u32()?, r.u32()?);
        let bypass = r.u8().unwrap_or(0);
        let mut params = br::pmef(it.chunk(b"PMEF").unwrap_or(&[0, 0, 0, 0]))?;
        if dsp == 27 {
            params = pan_203(params);
        }
        bk.effects.insert(id, Effect::Builtin { id, dsp, params, props: br::prps(it)? });
        bk.effb.insert(id, (bypass as u32 & 1, [100.0, 0.0, -80.0, 0.0]));
    }
    // PEFB {guid, u32 speaker mode, str identifier, str, u8}
    for it in items(proj, b"PEFX") {
        let mut r = R::new(chunk(it, b"PEFB")?);
        let id = r.guid()?;
        let _mode = r.u32()?;
        let ident = r.str()?;
        let params = br::pmef(it.chunk(b"PMEF").unwrap_or(&[0, 0, 0, 0]))?;
        let props = br::prps(it)?;
        // 1.08 shipped some FMOD effects as plugins; 2.03 has them built in
        let e = match ident.as_str() {
            "FMOD Distortion" => Effect::Builtin { id, dsp: 9, params, props },
            _ => Effect::Plugin { id, ident, params, props },
        };
        bk.effects.insert(id, e);
        bk.effb.insert(id, (0, [100.0, 0.0, -80.0, 0.0]));
    }
    for it in items(proj, b"SEFX") {
        let mut r = R::new(chunk(it, b"SEFB")?);
        // guid, u32 channel mode, guid return bus, f32 level, u8
        let id = r.guid()?;
        r.u32()?;
        let (ret, level) = (r.guid()?, r.f32()?);
        bk.effects.insert(id, Effect::Send { id, ret, level, props: br::prps(it)? });
        bk.effb.insert(id, (0, [100.0, 0.0, -80.0, 0.0]));
    }
    for l in [b"SCFX", b"VCAS", b"PRIS", b"EFIS", b"SNAS"] {
        let n = items(proj, l).len();
        if n > 0 {
            bk.notes.push(format!("{} items not modelled ({n})", String::from_utf8_lossy(l)));
        }
    }
    // ---- events: EVTB {id, snapshot, timeline, mixer input, master bus, u32 max voices, u32 priority,
    //      u8, u32 scheduling, [parameter], [str u32], [str str], f32 doppler, u32 stealing, u32}
    for it in items(proj, b"EVTS") {
        let mut r = R::new(chunk(it, b"EVTB")?);
        let id = r.guid()?;
        let snab = r.guid()?;
        let timeline = r.guid()?;
        let mixer_input = r.guid()?;
        let master_bus = r.guid()?;
        let max_voices = r.u32()?;
        let priority = r.u32()?;
        let steal_flag = r.u8()?;
        let sched = r.u32()?;
        let params = r.guids()?;
        let _nums = r.arr(|s| Ok((s.str()?, s.u32()?)))?;
        let user_props = r.arr(|s| Ok((s.str()?, s.str()?)))?;
        if old {
            // a third (always empty) list before the doppler scale
            let n = r.arr(|s| Ok(s.left()))?.len();
            if n > 0 {
                bk.notes.push(format!("event {id}: {n} items in the 0x38 third event list not modelled"));
            }
        }
        let doppler = r.f32()?;
        let steal = r.u32().unwrap_or(2);
        let mut flags = 0x1441 | 0x20;
        if doppler > 0.0 {
            flags |= 0x100;
        }
        let pinst = params.iter().map(|p| p.xor(&id)).collect();
        bk.events.insert(id, Event { id, snab, timeline, mixer_input, master_bus, max_voices, priority, steal_flag, sched, pinst, user_props,
            doppler: if doppler > 0.0 { doppler } else { 100.0 }, steal: if steal <= 4 { steal } else { 2 }, flags, buses: Vec::new(), min_dist: 1.0,
            max_dist: 20.0, props: br::prps(it)? });
    }
    // ---- timelines: TLNB {guid, guid event, [guid u32 u32], [guid u32 start u32 length], [u32 code],
    //      [guid u32 position str name], [..]} (the first list: non-timelocked instruments); TRNB {guid, guid destination, u32 start,
    //      u32 end, [guid parameter, f32 min, f32 max], u32, u32, f32 probability, u32, u8}
    let mut tl_event: HashMap<Guid, Guid> = HashMap::default();
    for it in items(proj, b"TLNS") {
        let mut r = R::new(chunk(it, b"TLNB")?);
        let id = r.guid()?;
        let ev = r.guid()?;
        tl_event.insert(id, ev);
        // two placement lists: non-timelocked (async) instruments, then timelocked ones
        let mut insts = r.arr(|s| Ok((s.guid()?, s.u32()?, s.u32()?)))?;
        insts.extend(r.arr(|s| Ok((s.guid()?, s.u32()?, s.u32()?)))?);
        let _codes = r.arr(|s| Ok(s.left()))?;
        let markers = r.arr(|s| Ok(Marker { id: s.guid()?, pos: s.u32()?, name: s.str()?, len: 0 }))?;
        let mut trans = Vec::new();
        if let Some(tl) = it.list(b"TRNS") {
            for t in tl.kids().iter().filter(|k| k.id() == *b"TRAN") {
                let mut r = R::new(chunk(t, b"TRNB")?);
                let tid = r.guid()?;
                let dest = r.guid()?;
                let start = r.u32()?;
                let end = r.u32()?;
                // conditions {guid parameter, f32 min, f32 max} -> 2.03 trigger code (continuous, inclusive)
                let conds = r.arr(|s| Ok((s.guid()?, s.f32()?, s.f32()?)))?;
                let mut code = Vec::new();
                for (k, (gp, lo, hi)) in conds.iter().enumerate() {
                    if k > 0 {
                        code.extend_from_slice(&0x1002u32.to_le_bytes());
                    }
                    code.extend(term(gp, 0x5020, *lo, *hi));
                }
                if conds.len() > 1 {
                    code.extend_from_slice(&0x30u32.to_le_bytes());
                }
                // a point is a transition marker, a span a transition region
                trans.push(Tran { id: tid, dest, start, end, code, flags: (start == end) as u32, trtl: None });
            }
        }
        // 1.08 gives a transition back to a marker that marker's own GUID: a separate object in 2.03
        for t in trans.iter_mut() {
            if markers.iter().any(|m| m.id == t.id) {
                t.id = t.id.xor(&Guid([0x7a; 16]));
            }
        }
        bk.timelines.insert(id, Timeline { id, insts, markers, trans });
    }
    // ---- parameters: PRMB {guid, u8 flags, u32 type (0 game, 1 distance, 2 cone angle, 4 direction ...),
    //      str name, f32 min, f32 max, f32 initial, f32 velocity, f32 seek speed, [guid], u8}
    let mut seek = HashMap::default();
    for it in items(proj, b"PRMS") {
        let mut r = R::new(chunk(it, b"PRMB")?);
        let id = r.guid()?;
        let _fl = r.u8()?;
        let ptype = r.u32()?;
        let name = r.str()?;
        let (min, max, init, velocity, speed) = (r.f32()?, r.f32()?, r.f32()?, r.f32()?, r.f32()?);
        if velocity != 0.0 {
            bk.notes.push(format!("parameter {name}: velocity {velocity} not modelled"));
        }
        if speed > 0.0 {
            let mut d = 0u32.to_le_bytes().to_vec();
            d.extend_from_slice(&speed.to_le_bytes());
            d.extend_from_slice(&speed.to_le_bytes());
            seek.insert(id, Modu { id: id.xor(&Guid([0x5e; 16])), target: id, prop: 2, typ: 4, a: 0, b: 1, data: d });
        }
        let flags = if ptype != 0 { 16 } else { 0 };
        bk.params.insert(id, Param { id, flags, ptype, name, min, max, init, labels: Vec::new(), props: br::prps(it)? });
    }
    // ---- parameter layouts: PMLB {guid layout (= parameter), guid parameter, guid event, [guid instrument, f32 start, f32 length]}
    // an instrument on several sheets plays only where the cursors are inside all of them (AC1's
    // runtime: the BMW M4 GT3's transmission, on throttle 0.1 .. 1 and 30 .. 123 km/h, is silent
    // when either is outside)
    let mut on: HashMap<Guid, Vec<(Guid, f32, f32)>> = HashMap::default();
    let mut event_insts: HashMap<Guid, Vec<Guid>> = HashMap::default();
    for it in items(proj, b"PMLS") {
        let mut r = R::new(chunk(it, b"PMLB")?);
        let id = r.guid()?;
        let gp = r.guid()?;
        let ev = r.guid()?;
        let pl = r.arr(|s| Ok((s.guid()?, s.f32()?, s.f32()?)))?;
        let ctrls = it.chunk(b"CTRO").map(|b| R::new(b).guids()).transpose()?.unwrap_or_default();
        for (i, s, l) in &pl {
            on.entry(*i).or_default().push((gp, *s, *l));
            event_insts.entry(ev).or_default().push(*i);
        }
        bk.layouts.insert(id.xor(&ev), Layout { id: id.xor(&ev), gp, insts: pl.iter().map(|x| x.0).collect(), global: false, ctrls });
    }
    for tl in bk.timelines.values() {
        if let Some(ev) = tl_event.get(&tl.id) {
            event_insts.entry(*ev).or_default().extend(tl.insts.iter().map(|x| x.0));
        }
    }
    // ---- automation: CTRL {guid, guid target, guid parameter, guid curve, u32 property}
    let mut curve_param = HashMap::default();
    for it in items(proj, b"CTRS") {
        if let Node::Chunk(_, b) = it {
            let mut r = R::new(b);
            let id = r.guid()?;
            let target = r.guid()?;
            let gp = r.guid()?;
            let curve = r.guid()?;
            let prop = r.u32()?;
            curve_param.insert(curve, gp);
            bk.ctrls.insert(id, Ctrl { id, target, curve, prop });
        }
    }
    for it in items(proj, b"CRVS") {
        if let Node::Chunk(_, b) = it {
            let mut r = R::new(b);
            let id = r.guid()?;
            let g2 = r.guid()?;
            let pts = r.arr(|s| Ok((s.u32()?, s.f32()?, s.f32()?, s.u32()?)))?;
            bk.curves.insert(id, Curve { id, g2, pts });
        }
    }
    for it in items(proj, b"MPGS") {
        if let Node::Chunk(_, b) = it {
            let mut r = R::new(b);
            let id = r.guid()?;
            bk.maps.insert(id, r.arr(|s| Ok((s.f32()?, s.f32()?)))?);
        }
    }
    // ---- instruments
    for it in items(proj, b"WAIS") {
        let mut r = R::new(chunk(it, b"WAIB")?);
        let id = r.guid()?;
        if old {
            r.u32()?;
        }
        let audio = r.guid()?;
        let mut i = inst(chunk(it, b"INST")?, old).with_context(|| format!("sound {id}"))?;
        i.props = br::prps(it)?;
        bk.instruments.insert(id, Instrument::Wave { id, audio, inst: i });
    }
    for it in items(proj, b"MUIS") {
        let id = R::new(chunk(it, b"MUIB")?).guid()?;
        let mut r = R::new(chunk(it, b"PLST")?);
        let mode = r.u32()?;
        r.u32()?;
        let raw = r.arr(|s| Ok((s.guid()?, s.f32()?)))?;
        let total: f32 = raw.iter().map(|x| x.1.max(0.0)).sum();
        let sounds = raw.iter().map(|(g, w)| (*g, if total > 0.0 { 100.0 * w.max(0.0) / total } else { 100.0 / raw.len().max(1) as f32 })).collect();
        let mut i = inst(chunk(it, b"INST")?, old).with_context(|| format!("multi sound {id}"))?;
        i.props = br::prps(it)?;
        bk.instruments.insert(id, Instrument::Multi { id, mode, sounds, inst: i });
    }
    for it in items(proj, b"SPIS") {
        let mut r = R::new(chunk(it, b"SPIB")?);
        let id = r.guid()?;
        let (poly, total, tmin, tmax, steal, rate) = (r.u32()?, r.u32()?, r.f32()?, r.f32()?, r.u32()?, r.f32()?);
        let mut r = R::new(chunk(it, b"PLST")?);
        r.u32()?;
        r.u32()?;
        let sound = r.arr(|s| s.guid())?.first().copied().unwrap_or(Guid::ZERO);
        let mut i = inst(chunk(it, b"INST")?, old).with_context(|| format!("scatterer {id}"))?;
        i.props = br::prps(it)?;
        bk.instruments.insert(id, Instrument::Scatter { id, poly, total, tmin, tmax, steal: steal.clamp(2, 3), rate, sound, inst: i });
    }
    let mut evs = BTreeMap::new();
    for it in items(proj, b"EVIS") {
        let mut r = R::new(chunk(it, b"EVIB")?);
        let (id, event) = (r.guid()?, r.guid()?);
        r.f32()?;
        let links = r.arr(|s| {
            let l = (s.u32()?, s.guid()?);
            s.f32()?;
            Ok(l)
        })?;
        let mut i = inst(chunk(it, b"INST")?, old).with_context(|| format!("event instrument {id}"))?;
        i.props = br::prps(it)?;
        evs.insert(id, EvInst { event, links, inst: i });
    }
    // sheet placement -> the first trigger term, the other sheets as conditions
    let mut placed: HashMap<Guid, (Guid, f32, f32)> = HashMap::default();
    let mut cond = HashMap::default();
    for ins in bk.instruments.values_mut() {
        let id = ins.id();
        let i = match ins {
            Instrument::Wave { inst, .. } | Instrument::Multi { inst, .. } | Instrument::Scatter { inst, .. } => inst,
        };
        let mut at = on.remove(&id).unwrap_or_default();
        // (a gear event's `state` sheet says which way the shift goes: `map` looks for it)
        let main = at.iter().position(|x| bk.params.get(&x.0).is_some_and(|p| p.name == "state")).or(at.len().checked_sub(1));
        let main = main.map(|k| at.remove(k));
        for (gp, s, l) in &at {
            let pmax = bk.params.get(gp).map(|p| p.max).unwrap_or(f32::MAX);
            if !i.code.is_empty() {
                i.code.extend_from_slice(&0x1002u32.to_le_bytes());
            }
            i.code.extend(term_of(gp, *s, *l, pmax));
        }
        if !i.code.is_empty() {
            cond.insert(id, i.code.clone());
        }
        if let Some((gp, s, l)) = main {
            let pmax = bk.params.get(&gp).map(|p| p.max).unwrap_or(f32::MAX);
            i.code = with_sheet(&gp, s, s + l, pmax, &i.code);
            placed.insert(id, (gp, s, l));
        }
    }
    // ---- modulators: MODU {guid, guid target, u32 property, u32 type, u16 size, data}
    for it in items(proj, b"MODS") {
        let b = match it {
            Node::Chunk(_, b) => b.as_slice(),
            Node::List(..) => chunk(it, b"MODB")?,
        };
        let mut r = R::new(b);
        let (id, target, prop, typ) = (r.guid()?, r.guid()?, r.u32()?, r.u32()?);
        let n = r.u16()? as usize;
        let d = r.bytes(n.min(r.left()))?;
        let f: Vec<f32> = d.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        let (a, bb, data) = match typ {
            // ADSR: initial, peak, sustain, attack, hold, decay, release (s), 3 shapes -> 2.03 (ms) + final value;
            // 1.08 keeps volume levels in the fader-mapped domain, 2.03 in dB
            0 if f.len() >= 7 => {
                let lv = |x: f32| if prop == 0 { fader_db(x) } else { x };
                let mut v = vec![lv(f[0]), lv(f[1]), lv(f[2]), f[3] * 1000.0, f[4] * 1000.0, f[5] * 1000.0, f[6] * 1000.0];
                v.extend(f.iter().skip(7).take(3).copied());
                while v.len() < 10 {
                    v.push(0.0);
                }
                v.push(lv(f[0]));
                (1, 0, v)
            }
            // randomizer: (-amount, +amount) -> amount
            1 if !f.is_empty() => (if prop == 0 { 1 } else { 0 }, 0, vec![f.iter().fold(0f32, |m, x| m.max(x.abs()))]),
            _ => {
                bk.notes.push(format!("modulator {id} type {typ} not modelled"));
                continue;
            }
        };
        bk.mods.insert(id, Modu { id, target, prop, typ, a, b: bb, data: data.iter().flat_map(|x| x.to_le_bytes()).collect() });
    }
    inline(&mut bk, &mut Side { event_insts: &mut event_insts, placed: &mut placed, cond: &mut cond, curve_param: &mut curve_param, on: &on }, &evs);
    // ---- samples: WAV {guid, {u32 FSB, u32 index, u32}}; SNDH = [(offset, size)] per FSB5
    let mut fsbs: Vec<(u32, u32)> = Vec::new();
    if let Some(b) = proj.chunk(b"SNDH") {
        if !b.is_empty() {
            fsbs = R::new(b).arr(|s| Ok((s.u32()?, s.u32()?)))?;
        }
    }
    let mut base = Vec::new();
    let mut codec = 2;
    for (off, size) in &fsbs {
        let blob = br::sndh(data, *off, *size)?;
        if blob.len() >= 28 {
            let c = u32::from_le_bytes(blob[24..28].try_into().unwrap());
            // one codec for the bank only when every FSB has it (else PCM16)
            codec = if base.is_empty() || c == codec { c } else { 2 };
        }
        base.push(bk.samples.len() as u32);
        bk.samples.extend(br::fsb(blob).context("bank FSB5")?);
    }
    nesting(&bk.instruments)?;
    for it in items(proj, b"WAVS") {
        if let Node::Chunk(_, b) = it {
            let mut r = R::new(b);
            let id = r.guid()?;
            let (f, idx) = r.sub(|s| Ok((s.u32()?, s.u32()?)))?;
            let b0 = base.get(f as usize).copied().ok_or_else(|| anyhow!("audio file {id}: FSB {f} missing"))?;
            bk.waves.insert(id, b0.saturating_add(idx));
        }
    }
    // ---- event buses (2.03 EVTB lists them): every group / return bus whose output chain reaches the event's master bus
    let outs: BTreeMap<Guid, Guid> = bk.buses.values().map(|b| (b.id, b.output)).collect();
    let reaches = |mut b: Guid, m: Guid| -> bool {
        for _ in 0..64 {
            if b == m {
                return true;
            }
            match outs.get(&b) {
                Some(o) if !o.is_zero() => b = *o,
                _ => return false,
            }
        }
        false
    };
    let cands: Vec<(Guid, [u8; 4])> = bk.buses.values().filter(|b| &b.list == b"GBSS" || &b.list == b"RBSS").map(|b| (b.id, b.list)).collect();
    for ev in bk.events.values_mut() {
        let mut v: Vec<Guid> = cands.iter().filter(|(b, _)| *b != ev.master_bus && reaches(*b, ev.master_bus)).map(|x| x.0).collect();
        v.sort();
        ev.buses = v;
        // spatialiser range -> event min / max distance
        if let Some(mb) = bk.buses.get(&ev.master_bus) {
            for e in mb.pre.iter().chain(mb.post.iter()) {
                if let Some(Effect::Builtin { dsp: 27, params, .. }) = bk.effects.get(e) {
                    if let (Some(PVal::F(lo)), Some(PVal::F(hi)), Some(PVal::F(blend))) = (params.get(12), params.get(13), params.get(17)) {
                        if *blend == 1.0 {
                            ev.min_dist = *lo;
                            ev.max_dist = *hi;
                        }
                    }
                }
            }
        }
    }
    // the in-house writer builds for a 5.1 platform: 7.1 formats become 5.1 (as for the game's banks)
    for b in bk.buses.values_mut() {
        for m in [&mut b.in_mode, &mut b.out_mode] {
            if *m == 7 {
                *m = 6;
            }
        }
    }
    for ins in bk.instruments.values_mut() {
        let i = match ins {
            Instrument::Wave { inst, .. } | Instrument::Multi { inst, .. } | Instrument::Scatter { inst, .. } => inst,
        };
        if i.fmt == 7 {
            i.fmt = 6;
        }
    }
    fold_base_volume(&mut bk);
    let _ = Prop::default();
    Ok(Ac1Bank { bank: bk, curve_param, seek, codec, event_insts, sheet: placed, cond })
}

/// Playlists and scatterers may hold each other a few levels deep; one that
/// holds itself would be followed for ever.
fn nesting(ins: &BTreeMap<Guid, Instrument>) -> Result<()> {
    let mut at: std::collections::BTreeSet<Guid> = ins.keys().copied().collect();
    for _ in 0..16 {
        at = at.iter().filter_map(|g| ins.get(g)).flat_map(|i| match i {
            Instrument::Wave { .. } => Vec::new(),
            Instrument::Multi { sounds, .. } => sounds.iter().map(|s| s.0).collect(),
            Instrument::Scatter { sound, .. } => vec![*sound],
        }).collect();
        if at.is_empty() {
            return Ok(());
        }
    }
    bail!("instruments nested in a loop")
}

/// FMOD 1.08 applies an instrument's volume twice: once as the instrument's own gain and once as its
/// volume property, which automation curves replace (AC1's runtime, channel by channel against the
/// same instruments in 2.03 with identical bus DSP: an instrument at -7 dB without curves sounds at
/// -14 dB; one at -8.5 dB whose distance curve starts at -8.5 dB sounds at -17 dB). In 2.03 the
/// curves replace the volume and nothing else applies it: the volume goes onto the first volume
/// curve, or doubles where nothing automates it.
fn fold_base_volume(bk: &mut Bank) {
    let mut edits: Vec<(Guid, Guid, f32, Guid)> = Vec::new();
    let mut over: Vec<(Guid, f32)> = Vec::new();
    for ins in bk.instruments.values_mut() {
        let i = match ins {
            Instrument::Wave { inst, .. } | Instrument::Multi { inst, .. } | Instrument::Scatter { inst, .. } => inst,
        };
        if i.volume == 0.0 {
            continue;
        }
        match i.props.iter().find(|p| p.index == 0 && !p.curves.is_empty()) {
            Some(p) => edits.push((p.curves[0], p.map, i.volume, i.bus)),
            None => {
                let v = (2.0 * i.volume).max(-80.0);
                i.volume = v.min(VOLUME_MAX);
                if v > VOLUME_MAX {
                    over.push((i.bus, v - VOLUME_MAX));
                }
            }
        }
    }
    let mut done = crate::det::HashSet::default();
    for (c, map, v, bus) in edits {
        // (a curve shared by several instruments is folded once)
        if !done.insert(c) {
            continue;
        }
        let top = shift_curve(bk, c, map, v);
        if top > VOLUME_MAX {
            shift_curve(bk, c, map, VOLUME_MAX - top);
            over.push((bus, top - VOLUME_MAX));
        }
    }
    // The 2.03 runtime caps an instrument's volume (and a volume curve's points) at +10 dB (the
    // Maserati 250F's transmission, +10 dB in 1.08 and so +20 dB, plays the same at +10 and +20 in
    // 2.03): what is over goes onto the instrument's bus when nothing else plays through it.
    for (bus, x) in over {
        let shared = bk.instruments.values().filter(|ins| match ins {
            Instrument::Wave { inst, .. } | Instrument::Multi { inst, .. } | Instrument::Scatter { inst, .. } => inst.bus == bus,
        }).count() > 1;
        let curve = bk.buses.get(&bus).and_then(|b| b.props.iter().find(|p| p.index == 0 && !p.curves.is_empty()).map(|p| (p.curves[0], p.map)));
        let left = match (bk.buses.contains_key(&bus) && !shared, curve) {
            (false, _) => x,
            (true, Some((c, map))) => (shift_curve(bk, c, map, x) - VOLUME_MAX).max(0.0),
            (true, None) => {
                let b = bk.buses.get_mut(&bus).unwrap();
                let v = b.volume + x;
                b.volume = v.min(VOLUME_MAX);
                (v - VOLUME_MAX).max(0.0)
            }
        };
        if left > 0.05 {
            bk.notes.push(format!("an instrument's volume is {left:.1} dB over what 2.03 plays (+{VOLUME_MAX} dB)"));
        }
    }
}

/// The 2.03 runtime's ceiling on an instrument's or a bus's volume (dB).
const VOLUME_MAX: f32 = 10.0;

/// Adds `v` dB to every point of a volume curve (on its mapping, or Studio's fader); returns the curve's loudest point (dB).
fn shift_curve(bk: &mut Bank, c: Guid, map: Guid, v: f32) -> f32 {
    let m = bk.maps.get(&map).cloned().filter(|m| m.len() >= 2 && m.windows(2).all(|w| w[1].0 > w[0].0 && w[1].1 > w[0].1));
    let Some(cv) = bk.curves.get_mut(&c) else { return f32::MIN };
    let mut top = f32::MIN;
    for p in cv.pts.iter_mut() {
        let db = match &m {
            Some(m) => {
                let d = (map_pts(m, p.1) + v).max(m[0].1);
                p.1 = unmap_pts(m, d);
                d
            }
            None => {
                let d = (fader_db(p.1) + v).max(-80.0);
                p.1 = db_fader(d);
                d
            }
        };
        top = top.max(db);
    }
    top
}

/// Mapping position -> value (piecewise linear over the MAP points, held at the ends below, extended above).
fn map_pts(m: &[(f32, f32)], x: f32) -> f32 {
    if x <= m[0].0 {
        return m[0].1;
    }
    for w in m.windows(2) {
        if x <= w[1].0 {
            return w[0].1 + (x - w[0].0) / (w[1].0 - w[0].0) * (w[1].1 - w[0].1);
        }
    }
    let (a, b) = (m[m.len() - 2], m[m.len() - 1]);
    a.1 + (x - a.0) / (b.0 - a.0) * (b.1 - a.1)
}

/// Value -> mapping position (the inverse of `map_pts`).
fn unmap_pts(m: &[(f32, f32)], y: f32) -> f32 {
    if y <= m[0].1 {
        return m[0].0;
    }
    for w in m.windows(2) {
        if y <= w[1].1 {
            return w[0].0 + (y - w[0].1) / (w[1].1 - w[0].1) * (w[1].0 - w[0].0);
        }
    }
    let (a, b) = (m[m.len() - 2], m[m.len() - 1]);
    a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0)
}

/// Fader-mapped value -> dB (Studio's fader mapping: -42 = -80 dB, identity from -10 up).
pub fn fader_db(x: f32) -> f32 {
    const M: [(f32, f32); 9] = [(-42.0, -80.0), (-39.0, -60.0), (-36.0, -50.0), (-32.0, -40.0), (-27.0, -30.0), (-20.0, -20.0), (-10.0, -10.0), (0.0, 0.0),
        (10.0, 10.0)];
    if x <= M[0].0 {
        return -80.0;
    }
    for w in M.windows(2) {
        if x <= w[1].0 {
            return w[0].1 + (x - w[0].0) / (w[1].0 - w[0].0) * (w[1].1 - w[0].1);
        }
    }
    x
}

/// dB -> fader-mapped value (the inverse of `fader_db`).
pub fn db_fader(y: f32) -> f32 {
    const M: [(f32, f32); 9] = [(-42.0, -80.0), (-39.0, -60.0), (-36.0, -50.0), (-32.0, -40.0), (-27.0, -30.0), (-20.0, -20.0), (-10.0, -10.0), (0.0, 0.0),
        (10.0, 10.0)];
    if y <= M[0].1 {
        return -42.0;
    }
    for w in M.windows(2) {
        if y <= w[1].1 {
            return w[0].0 + (y - w[0].1) / (w[1].1 - w[0].1) * (w[1].0 - w[0].0);
        }
    }
    y
}

/// `GUIDs.txt`: `{guid} path` lines -> path by GUID.
/// (In file order: one event can be listed under two paths.)
pub fn guids_txt(text: &str) -> Vec<(Guid, String)> {
    let mut m = Vec::new();
    for l in text.lines() {
        let mut it = l.split_whitespace();
        if let (Some(g), Some(p)) = (it.next(), it.next()) {
            if let Some(g) = Guid::parse(g) {
                m.push((g, p.to_string()));
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_volume_folds_or_doubles() {
        let g = |n: u8| Guid([n; 16]);
        let inst = |volume: f32, curves: Vec<Guid>| Inst {
            timeline: Guid::ZERO, volume, pitch: 0.0, loops: -1, cutoff: 0, prob: 100.0, dmin: 0.0, dmax: 0.0, ap_param: Guid::ZERO,
            ap_root: 0.0, ap_min: 0.0, max_voices: 0, bus: Guid::ZERO, fmt: 2, steal: 0, tl_off: 0, start_off: 0.0, code: Vec::new(),
            props: vec![Prop { index: 0, curves, ..Prop::default() }],
        };
        let mut bk = Bank::default();
        // two instruments share curve 9 (folded once); instrument 2 has no volume curve
        bk.instruments.insert(g(1), Instrument::Wave { id: g(1), audio: Guid::ZERO, inst: inst(-8.5, vec![g(9)]) });
        bk.instruments.insert(g(3), Instrument::Wave { id: g(3), audio: Guid::ZERO, inst: inst(-8.5, vec![g(9)]) });
        bk.instruments.insert(g(2), Instrument::Wave { id: g(2), audio: Guid::ZERO, inst: inst(-7.0, Vec::new()) });
        let y = db_fader(-8.5);
        bk.curves.insert(g(9), Curve { id: g(9), g2: Guid::ZERO, pts: vec![(0f32.to_bits(), y, 0.0, 0), (300f32.to_bits(), db_fader(-80.0), 0.0, 0)] });
        fold_base_volume(&mut bk);
        let c = &bk.curves[&g(9)];
        assert!((fader_db(c.pts[0].1) + 17.0).abs() < 1e-3, "{}", fader_db(c.pts[0].1));
        assert_eq!(fader_db(c.pts[1].1), -80.0);
        assert_eq!(bk.instruments[&g(1)].inst().volume, -8.5);
        assert_eq!(bk.instruments[&g(2)].inst().volume, -14.0);
    }

    #[test]
    fn made_up_banks_are_errors() {
        let riff = |body: &[u8]| [b"RIFF\0\0\0\0FEV ", body].concat();
        // a LIST too short for its type, an FMT too short for its version
        assert!(read(&riff(b"LIST\x02\0\0\0ab")).is_err());
        assert!(read(&riff(b"FMT \x02\0\0\0ab")).is_err());
        // lists nested without end
        let mut b = Vec::new();
        for _ in 0..2000 {
            b = [&b"LIST"[..], &(b.len() as u32 + 4).to_le_bytes(), b"PROJ", &b].concat();
        }
        assert!(read(&riff(&b)).is_err());
        // a playlist that holds itself
        let g = |n: u8| Guid([n; 16]);
        let inst = br::Inst { timeline: Guid::ZERO, volume: 0.0, pitch: 0.0, loops: 0, cutoff: 0, prob: 100.0, dmin: 0.0, dmax: 0.0, ap_param: Guid::ZERO, ap_root: 0.0,
            ap_min: 0.0, max_voices: 0, bus: Guid::ZERO, fmt: 0, steal: 0, tl_off: 0, start_off: 0.0, code: Vec::new(), props: Vec::new() };
        let multi = |a: u8, b: u8| (g(a), Instrument::Multi { id: g(a), mode: 0, sounds: vec![(g(b), 100.0)], inst: inst.clone() });
        assert!(nesting(&BTreeMap::from([multi(1, 2), multi(2, 1)])).is_err());
        assert!(nesting(&BTreeMap::from([multi(1, 2), multi(2, 3)])).is_ok());
    }

    /// A bank of one send and one sound on two sheets.
    #[test]
    fn sends_and_sheets() {
        let ck = |id: &[u8; 4], b: &[u8]| [&id[..], &(b.len() as u32).to_le_bytes(), b, &[0u8; 1][..b.len() % 2]].concat();
        let ls = |t: &[u8; 4], b: &[u8]| ck(b"LIST", &[&t[..], b].concat());
        let g = |n: u8| Guid([n; 16]);
        let f = |v: f32| v.to_le_bytes();
        // SEFB: guid, u32 channel mode, guid return bus, f32 level, u8
        let send = [&g(1).0[..], &3u32.to_le_bytes(), &g(2).0, &f(-4.5), &[0]].concat();
        let par = |id: u8, name: &str, max: f32| {
            let b = [&g(id).0[..], &[0], &0u32.to_le_bytes(), &(name.len() as u16).to_le_bytes(), name.as_bytes(), &f(0.0), &f(max), &f(0.0), &f(0.0), &f(0.0), &[0; 3]].concat();
            ls(b"PARM", &ck(b"PRMB", &b))
        };
        let sheet = |p: u8, s: f32, l: f32| ls(b"PMLO", &ck(b"PMLB", &[&g(p).0[..], &g(p).0, &g(9).0, &[3, 0, 24, 0], &g(5).0, &f(s), &f(l)].concat()));
        // timeline .. cutoff, u8, probability .. u32, autopitch, max voices, {bus, format, u32}, stealing, offsets
        let inst = [&[0u8; 32][..], &[0], &f(100.0), &[0; 16], &[0; 24], &[0; 4], &[24, 0], &g(4).0, &[3, 0, 0, 0], &[0; 4], &[0; 16]].concat();
        let wave = ls(b"WAIT", &[ck(b"WAIB", &[g(5).0, g(6).0].concat()), ck(b"INST", &inst)].concat());
        let proj = [ls(b"SEFX", &ls(b"SEFF", &ck(b"SEFB", &send))), ls(b"PMLS", &[sheet(7, 1000.0, 500.0), sheet(8, 0.1, 0.9)].concat()),
            ls(b"PRMS", &[par(7, "rpms", 8000.0), par(8, "throttle", 1.0)].concat()), ls(b"WAIS", &wave)].concat();
        let bank = [b"RIFF\0\0\0\0FEV ".to_vec(), ck(b"FMT ", &[0x50, 0, 0, 0, 0x50, 0, 0, 0]), ls(b"PROJ", &proj)].concat();
        let b = read(&bank).unwrap();
        match &b.bank.effects[&g(1)] {
            Effect::Send { ret, level, .. } => assert_eq!((*ret, *level), (g(2), -4.5)),
            x => panic!("{x:?}"),
        }
        // both sheets have to hold: one places the sound, the other is a condition
        assert_eq!(b.sheet[&g(5)].0, g(8));
        assert_eq!(b.cond[&g(5)], term_of(&g(7), 1000.0, 500.0, 8000.0));
        assert_eq!(b.bank.instruments[&g(5)].inst().code, with_sheet(&g(8), 0.1, 1.0, 1.0, &b.cond[&g(5)]));
    }

    #[test]
    fn fader_round_trip() {
        for db in [-80.0f32, -60.0, -45.0, -20.0, -3.5, 0.0, 6.0] {
            assert!((fader_db(db_fader(db)) - db).abs() < 1e-3, "{db}");
        }
        assert_eq!(fader_db(-42.0), -80.0);
    }

    #[test]
    fn sheet_term_tags() {
        let g = Guid([3; 16]);
        // ends below the maximum: exclusive; at the maximum: inclusive
        let c = with_sheet(&g, 0.0, 0.5, 1.0, &[]);
        assert_eq!(u32::from_le_bytes(c[20..24].try_into().unwrap()), 0x5220);
        let c = with_sheet(&g, 0.5, 1.0, 1.0, &[]);
        assert_eq!(u32::from_le_bytes(c[20..24].try_into().unwrap()), 0x5020);
        // conditions are joined and the list closed
        let c = with_sheet(&g, 0.5, 1.0, 1.0, &[1, 2, 3, 4]);
        assert_eq!(&c[c.len() - 4..], &0x30u32.to_le_bytes());
    }

    #[test]
    fn inst_0x38() {
        // the MGA's first multi sound INST (111 bytes): -3 dB, looping, cutoff, 66 % probability, mono
        let h = "24b589c3c9938048 8a0e7b91fbc392f9 000040c000000000 ffffffff01000000 0000008442000000 0000000000000000 \
                 0000000000000000 0000000000000000 00000000 000000803f000000 00ffffff7f1800dc 8f1d39559d104b81 ed946ac95ab66200 \
                 000000ffffffff00 000000";
        let h: String = h.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        let b: Vec<u8> = (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap()).collect();
        assert_eq!(b.len(), 111);
        let i = inst(&b, true).unwrap();
        assert_eq!((i.volume, i.pitch, i.loops, i.cutoff, i.prob), (-3.0, 0.0, -1, 1, 66.0));
        assert_eq!((i.fmt, i.steal, i.tl_off, i.code.len()), (2, 0, 0, 0));
        assert!(inst(&b, false).is_err());
        assert_eq!((speaker(true, 1), speaker(true, 2), speaker(false, 7)), (3, 6, 7));
    }
}
