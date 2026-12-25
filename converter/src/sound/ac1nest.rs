//! Event instruments of an AC1 bank (EVIS): an instrument that plays another event of the bank.
//! The Integra DC2's engine events hold nothing else - the layers sit in a nested event that is
//! placed twice, once per throttle side - and several turbo events loop their spool in one.
//! The in-house writer has no event instruments, so the nested event is copied into the event that
//! plays it: its instruments, buses, effects and automation, driven by the outer event's parameters.
//!
//! EVIB: guid, guid event, f32 100, [u32 property key, guid nested parameter, f32 initial value]; the
//! key is the property (PRPS / CTRL) by which the outer event drives that parameter, its curve's y
//! being the nested parameter's range as 0 .. 1.

use anyhow::{bail, Result};
use std::collections::{BTreeMap, BTreeSet};
use crate::det::HashMap;

use super::ac1bank::{remap_code, term_of, with_sheet};
use super::bankread::{Bank, Effect, Inst, Instrument, Prop};
use super::bankwrite::prj::Guid;

pub struct EvInst {
    pub event: Guid,
    /// (property key, the nested event's parameter)
    pub links: Vec<(u32, Guid)>,
    pub inst: Inst,
}

/// What the reader keeps beside the bank model.
pub struct Side<'a> {
    pub event_insts: &'a mut HashMap<Guid, Vec<Guid>>,
    pub placed: &'a mut HashMap<Guid, (Guid, f32, f32)>,
    pub cond: &'a mut HashMap<Guid, Vec<u8>>,
    pub curve_param: &'a mut HashMap<Guid, Guid>,
    /// sheets of the event instruments
    pub on: &'a HashMap<Guid, Vec<(Guid, f32, f32)>>,
}

/// Instruments one bank may grow by (a made-up bank could nest 2^n of them).
const MAX_COPIES: usize = 4096;

pub(crate) fn inst_mut(i: &mut Instrument) -> &mut Inst {
    match i {
        Instrument::Wave { inst, .. } | Instrument::Multi { inst, .. } | Instrument::Scatter { inst, .. } => inst,
    }
}

fn join(code: &mut Vec<u8>, more: &[u8]) {
    if !code.is_empty() && !more.is_empty() {
        code.extend_from_slice(&0x1002u32.to_le_bytes());
    }
    code.extend_from_slice(more);
}

/// Replace every event instrument by the event it plays; what cannot be copied is dropped with a note.
pub fn inline(bk: &mut Bank, side: &mut Side, evs: &BTreeMap<Guid, EvInst>) {
    if evs.is_empty() {
        return;
    }
    for v in side.event_insts.values_mut() {
        v.sort();
        v.dedup();
    }
    let mut copies = 0;
    loop {
        // an event whose own instruments are all plain first
        let nested = |side: &Side, e: &Guid| side.event_insts.get(e).is_some_and(|v| v.iter().any(|i| evs.contains_key(i)));
        let mut todo: Vec<(Guid, Guid)> = side.event_insts.iter()
            .flat_map(|(p, v)| v.iter().filter(|i| evs.get(*i).is_some_and(|x| !nested(side, &x.event))).map(|i| (*p, *i))).collect();
        todo.sort();
        if todo.is_empty() {
            break;
        }
        for (p, e) in todo {
            let r = if copies > MAX_COPIES { Err(anyhow::anyhow!("too many nested instruments")) } else { copy_in(bk, side, p, e, &evs[&e]) };
            match r {
                Ok(n) => copies += n,
                Err(x) => bk.notes.push(format!("event {p}: the event it plays ({}) left out: {x}", evs[&e].event)),
            }
            if let Some(v) = side.event_insts.get_mut(&p) {
                v.retain(|i| *i != e);
            }
            if let Some(tl) = bk.events.get(&p).map(|x| x.timeline).and_then(|t| bk.timelines.get_mut(&t)) {
                tl.insts.retain(|x| x.0 != e);
            }
        }
    }
    let left = side.event_insts.values().flatten().filter(|i| evs.contains_key(i)).count();
    if left > 0 {
        bk.notes.push(format!("{left} event instruments play each other in a loop - left out"));
    }
}

/// Copies the event `x` plays into event `p`; returns the number of instruments added.
fn copy_in(bk: &mut Bank, side: &mut Side, p: Guid, e: Guid, x: &EvInst) -> Result<usize> {
    let Some(ev) = bk.events.get(&x.event).cloned() else { bail!("not in the bank") };
    let outer = bk.events[&p].clone();
    let top = side.event_insts.get(&x.event).cloned().unwrap_or_default();
    if top.is_empty() {
        bail!("it holds no sounds (a snapshot)");
    }
    let id = |g: &Guid| if g.is_zero() { *g } else { g.xor(&e) };

    // ---- nested parameter -> the outer event's
    let mut pm: HashMap<Guid, Guid> = HashMap::default();
    for cp in ev.pinst.iter().map(|q| q.xor(&x.event)) {
        let Some(c) = bk.params.get(&cp) else { continue };
        if c.ptype != 0 {
            // distance, cone angle ...: each event has its own, of the same position
            if let Some(o) = outer.pinst.iter().map(|q| q.xor(&p)).find(|q| bk.params.get(q).is_some_and(|o| o.ptype == c.ptype)) {
                pm.insert(cp, o);
            }
            continue;
        }
        let key = x.links.iter().find(|l| l.1 == cp).map(|l| l.0);
        let cv = key.and_then(|k| x.inst.props.iter().find(|q| q.index == k)).and_then(|q| q.curves.first());
        let (Some(cv), Some(gp)) = (cv.and_then(|c| bk.curves.get(c)), cv.and_then(|c| side.curve_param.get(c))) else {
            bail!("its parameter {} is not driven", c.name);
        };
        // (every AC1 bank seen passes the value through)
        let same = cv.pts.iter().all(|q| (c.min + q.1 * (c.max - c.min) - f32::from_bits(q.0)).abs() <= 0.005 * (c.max - c.min).abs() && q.2 == 0.0);
        if !same || cv.pts.len() < 2 {
            bail!("its parameter {} is not the outer event's value", c.name);
        }
        pm.insert(cp, *gp);
    }
    let par = |g: &Guid| pm.get(g).copied().unwrap_or(*g);

    // ---- its timeline: a looped sound, or sounds that start a while after the event does
    let tl = bk.timelines.get(&ev.timeline).cloned();
    let looped = match &tl {
        Some(t) if !t.trans.is_empty() => match (&t.insts[..], &t.trans[..]) {
            ([(_, 0, len)], [tr]) if tr.code.is_empty() && top.len() == 1 && *len > 0 => true,
            _ => bail!("its timeline has transitions"),
        },
        _ => false,
    };

    // ---- buses
    let mut buses: BTreeSet<Guid> = BTreeSet::from([ev.master_bus]);
    loop {
        let more: Vec<Guid> = bk.buses.values().filter(|b| buses.contains(&b.output) && !buses.contains(&b.id)).map(|b| b.id).collect();
        if more.is_empty() {
            break;
        }
        buses.extend(more);
    }
    buses.remove(&ev.mixer_input);
    let Some(master) = bk.buses.get(&ev.master_bus).cloned() else { bail!("no master bus") };
    if master.props.iter().any(|q| q.index == 1) {
        bail!("its pitch is automated");
    }

    // ---- instruments
    let mut insts: BTreeSet<Guid> = BTreeSet::new();
    let mut walk = top.clone();
    while let Some(i) = walk.pop() {
        if insts.insert(i) {
            match bk.instruments.get(&i) {
                Some(Instrument::Multi { sounds, .. }) => walk.extend(sounds.iter().map(|s| s.0)),
                Some(Instrument::Scatter { sound, .. }) => walk.push(*sound),
                _ => {}
            }
        }
    }
    insts.retain(|i| bk.instruments.contains_key(i));
    if insts.iter().any(|i| !buses.contains(&bk.instruments[i].inst().bus)) {
        bail!("a sound of it plays through another event");
    }
    let effects: BTreeSet<Guid> = buses.iter().filter_map(|b| bk.buses.get(b)).flat_map(|b| b.pre.iter().chain(&b.post)).copied().collect();
    let on_tl = |bk: &Bank, side: &Side, c: &Guid| side.curve_param.get(c).is_some_and(|g| bk.timelines.contains_key(g));
    let all_props = |bk: &Bank| -> Vec<Prop> {
        insts.iter().flat_map(|i| bk.instruments[i].inst().props.clone())
            .chain(buses.iter().filter_map(|b| bk.buses.get(b)).flat_map(|b| b.props.clone()))
            .chain(effects.iter().filter_map(|f| bk.effects.get(f)).flat_map(|f| f.props().to_vec())).collect()
    };
    let used = all_props(bk);
    // automation along the nested timeline: an effect that sweeps in as the event starts holds its last
    // value from then on (the Integra's EQs, 0.6 s); anything else cannot be told apart from the sound
    let mut held: BTreeSet<Guid> = BTreeSet::new();
    let of_effect: BTreeSet<Guid> = effects.iter().filter_map(|f| bk.effects.get(f)).flat_map(|f| f.props()).flat_map(|q| &q.curves).copied().collect();
    for c in used.iter().flat_map(|q| &q.curves).filter(|c| on_tl(bk, side, c)) {
        let end = bk.curves.get(c).and_then(|v| v.pts.last()).map(|q| q.0);
        if !of_effect.contains(c) || looped || end.is_none_or(|e| e > 48000) {
            bail!("it is automated along its timeline");
        }
        held.insert(*c);
    }
    let hold = if held.is_empty() { None } else {
        let mut g: Vec<Guid> = pm.values().filter(|g| bk.params.get(g).is_some_and(|q| q.ptype == 0 && q.max > q.min)).copied().collect();
        g.sort();
        let Some(g) = g.first() else { bail!("it is automated along its timeline") };
        Some((*g, bk.params[g].min, bk.params[g].max))
    };

    // ---- nothing fails from here on
    let props = |v: &[Prop]| -> Vec<Prop> {
        v.iter().map(|q| Prop { curves: q.curves.iter().map(id).collect(), mods: q.mods.iter().map(id).collect(), ..q.clone() }).collect()
    };
    for q in &used {
        for c in &q.curves {
            if let Some(mut n) = bk.curves.get(c).cloned() {
                (n.id, n.g2) = (id(c), id(&n.g2));
                if let (true, Some((g, lo, hi)), Some(end)) = (held.contains(c), hold, n.pts.last().copied()) {
                    // the held value, as a flat curve over a parameter that is there anyway
                    n.pts = vec![(lo.to_bits(), end.1, 0.0, end.3), (hi.to_bits(), end.1, 0.0, end.3)];
                    side.curve_param.insert(n.id, g);
                }
                bk.curves.insert(n.id, n);
            }
            if held.contains(c) {
                continue;
            }
            if let Some(g) = side.curve_param.get(c).map(par) {
                side.curve_param.insert(id(c), g);
            }
        }
        for m in &q.mods {
            if let Some(mut n) = bk.mods.get(m).cloned() {
                (n.id, n.target) = (id(m), id(&n.target));
                bk.mods.insert(n.id, n);
            }
        }
    }
    for f in &effects {
        if let Some(n) = bk.effects.get(f).cloned() {
            let n = match n {
                Effect::Builtin { dsp, params, props: q, .. } => Effect::Builtin { id: id(f), dsp, params, props: props(&q) },
                Effect::Plugin { ident, params, props: q, .. } => Effect::Plugin { id: id(f), ident, params, props: props(&q) },
                Effect::Send { ret, level, props: q, .. } => {
                    Effect::Send { id: id(f), ret: if buses.contains(&ret) { id(&ret) } else { ret }, level, props: props(&q) }
                }
            };
            bk.effects.insert(id(f), n);
        }
        if let Some(b) = bk.effb.get(f).copied() {
            bk.effb.insert(id(f), b);
        }
    }
    // the event instrument's own level goes onto the copy of the nested event's master (1.08 plays an
    // instrument's volume twice, see `fold_base_volume`), its pitch and fades onto the sounds
    let prop = |k: u32| x.inst.props.iter().filter(move |q| q.index == k && !q.curves.is_empty());
    let vol = x.inst.volume * if prop(0).next().is_some() { 1.0 } else { 2.0 };
    let over = (master.volume + vol - 10.0).max(0.0);
    for b in &buses {
        let Some(mut n) = bk.buses.get(b).cloned() else { continue };
        n.id = id(b);
        n.pre = n.pre.iter().map(id).collect();
        n.post = n.post.iter().map(id).collect();
        n.props = props(&n.props);
        if *b == ev.master_bus {
            n.list = *b"GBSS";
            n.output = x.inst.bus;
            n.volume = (master.volume + vol).clamp(-80.0, 10.0);
            n.pitch = 0.0;
            for q in prop(0) {
                match n.props.iter_mut().find(|z| z.index == 0) {
                    Some(z) => z.curves.extend(&q.curves),
                    None => n.props.push(Prop { mods: Vec::new(), ..q.clone() }),
                }
            }
        } else {
            // (a bus plays at most +10 dB: the rest goes one level down)
            if n.output == ev.master_bus {
                n.volume = (n.volume + over).min(10.0);
            }
            n.output = id(&n.output);
        }
        bk.buses.insert(n.id, n);
    }
    let at = side.on.get(&e).cloned().unwrap_or_default();
    let pmax = |bk: &Bank, g: &Guid| bk.params.get(g).map(|q| q.max).unwrap_or(f32::MAX);
    let outer_tl = bk.timelines.get(&outer.timeline).and_then(|t| t.insts.iter().find(|q| q.0 == e)).copied();
    for i in &insts {
        let mut n = bk.instruments[i].clone();
        match &mut n {
            Instrument::Wave { id: g, .. } => *g = id(i),
            Instrument::Multi { id: g, sounds, .. } => {
                *g = id(i);
                sounds.iter_mut().for_each(|s| s.0 = id(&s.0));
            }
            Instrument::Scatter { id: g, sound, .. } => {
                *g = id(i);
                *sound = id(sound);
            }
        }
        let is_top = top.contains(i);
        let start = tl.as_ref().and_then(|t| t.insts.iter().find(|q| q.0 == *i)).map(|q| q.1);
        let c = inst_mut(&mut n);
        c.bus = id(&c.bus);
        c.ap_param = par(&c.ap_param);
        c.props = props(&c.props);
        c.timeline = Guid::ZERO;
        if is_top {
            c.pitch += x.inst.pitch + master.pitch;
            c.prob *= x.inst.prob / 100.0;
            let delay = x.inst.dmin + start.unwrap_or(0) as f32 / 48.0;
            c.dmin += delay;
            c.dmax += delay + x.inst.dmax - x.inst.dmin;
            if looped {
                (c.loops, c.cutoff) = (-1, 1);
            }
            for q in [1, 4].into_iter().flat_map(prop) {
                // one curve object per sound
                let own: Vec<Guid> = q.curves.iter().filter_map(|k| {
                    let mut cv = bk.curves.get(k)?.clone();
                    let g = k.xor(&id(i));
                    (cv.id, cv.g2) = (g, g);
                    bk.curves.insert(g, cv);
                    let d = *side.curve_param.get(k)?;
                    side.curve_param.insert(g, d);
                    Some(g)
                }).collect();
                match c.props.iter_mut().find(|z| z.index == q.index) {
                    Some(z) => z.curves.extend(own),
                    None => c.props.push(Prop { curves: own, mods: Vec::new(), ..q.clone() }),
                }
            }
            // where it plays: its own sheet and conditions, inside the event instrument's
            let mut rest = remap_code(side.cond.get(i).map(|v| v.as_slice()).unwrap_or(&[]), &par);
            let mut at = at.clone();
            let main = match side.placed.get(i) {
                Some((g, s, l)) => Some((par(g), *s, *l)),
                None if outer_tl.is_some() => None,
                None => at.pop(),
            };
            for (g, s, l) in &at {
                join(&mut rest, &term_of(g, *s, *l, pmax(bk, g)));
            }
            if let Some((_, s, l)) = outer_tl {
                c.timeline = outer.timeline;
                if let Some(t) = bk.timelines.get_mut(&outer.timeline) {
                    t.insts.push((id(i), s, l));
                }
            }
            if !rest.is_empty() {
                side.cond.insert(id(i), rest.clone());
            }
            c.code = match main {
                Some((g, s, l)) => {
                    side.placed.insert(id(i), (g, s, l));
                    if let Some(lay) = bk.layouts.get_mut(&g.xor(&p)) {
                        lay.insts.push(id(i));
                    }
                    with_sheet(&g, s, s + l, pmax(bk, &g), &rest)
                }
                None => {
                    // (several conditions are closed, one stands alone)
                    if rest.len() > 32 {
                        rest.extend_from_slice(&0x30u32.to_le_bytes());
                    }
                    rest
                }
            };
            side.event_insts.entry(p).or_default().push(id(i));
        }
        bk.instruments.insert(id(i), n);
    }
    if x.inst.props.iter().any(|q| !q.mods.is_empty()) {
        bk.notes.push(format!("event {p}: modulators on the event instrument {e} left out"));
    }
    Ok(insts.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::bankread::{Bus, Curve, Event, Param};

    #[test]
    fn nested_event_becomes_part_of_its_player() {
        let g = |n: u8| Guid([n; 16]);
        let inst = |bus: u8, volume: f32| Inst { timeline: Guid::ZERO, volume, pitch: 0.0, loops: 0, cutoff: 0, prob: 100.0, dmin: 0.0, dmax: 0.0, ap_param: Guid::ZERO,
            ap_root: 0.0, ap_min: 0.0, max_voices: 0, bus: g(bus), fmt: 0, steal: 0, tl_off: 0, start_off: 0.0, code: Vec::new(), props: Vec::new() };
        let bus = |id: u8, output: Guid, list: &[u8; 4]| Bus { list: *list, id: g(id), output, out_mode: 3, flags: 0, in_mode: 3, pre: vec![], post: vec![], volume: 0.0,
            pitch: 0.0, vcas: vec![], max_inst: 0, steal: 0, props: vec![] };
        let event = |id: u8, master: u8, par: u8| Event { id: g(id), snab: Guid::ZERO, timeline: g(id + 90), mixer_input: g(id + 91), master_bus: g(master), max_voices: 0,
            priority: 0, steal_flag: 0, sched: 0, pinst: vec![g(par).xor(&g(id))], user_props: vec![], doppler: 0.0, steal: 0, flags: 0, buses: vec![], min_dist: 1.0,
            max_dist: 20.0, props: vec![] };
        let param = |id: u8| Param { id: g(id), flags: 0, ptype: 0, name: "rpms".into(), min: 0.0, max: 8000.0, init: 0.0, labels: vec![], props: vec![] };
        // event 1 (parameter 11, bus 21) plays event 2 (parameter 12, bus 22, wave 32) through instrument 31
        let make = |top: f32| {
            let mut bk = Bank::default();
            for b in [bus(21, g(92), b"MBSS"), bus(22, g(93), b"MBSS")] {
                bk.buses.insert(b.id, b);
            }
            for e in [event(1, 21, 11), event(2, 22, 12)] {
                bk.events.insert(e.id, e);
            }
            for q in [param(11), param(12)] {
                bk.params.insert(q.id, q);
            }
            bk.instruments.insert(g(32), Instrument::Wave { id: g(32), audio: g(40), inst: inst(22, 0.0) });
            bk.curves.insert(g(50), Curve { id: g(50), g2: g(50), pts: vec![(0f32.to_bits(), 0.0, 0.0, 0), (8000f32.to_bits(), top, 0.0, 0)] });
            let mut ei = inst(21, -3.0);
            ei.props.push(Prop { index: 777, a: 0, b: 0, map: Guid::ZERO, curves: vec![g(50)], mods: vec![] });
            let evs = BTreeMap::from([(g(31), EvInst { event: g(2), links: vec![(777, g(12))], inst: ei })]);
            let mut insts: HashMap<Guid, Vec<Guid>> = [(g(1), vec![g(31)]), (g(2), vec![g(32)])].into_iter().collect();
            let mut placed: HashMap<Guid, (Guid, f32, f32)> = [(g(32), (g(12), 1000.0, 2000.0))].into_iter().collect();
            let (mut cond, mut cp) = (HashMap::default(), [(g(50), g(11))].into_iter().collect());
            let on = [(g(31), vec![(g(11), 0.0, 2500.0)])].into_iter().collect();
            inline(&mut bk, &mut Side { event_insts: &mut insts, placed: &mut placed, cond: &mut cond, curve_param: &mut cp, on: &on }, &evs);
            (bk, insts, placed, cond)
        };
        let (bk, insts, placed, cond) = make(1.0);
        let c = g(32).xor(&g(31));
        assert_eq!(insts[&g(1)], [c]);
        // on the outer event's parameter, inside both sheets
        assert_eq!(placed[&c], (g(11), 1000.0, 2000.0));
        assert_eq!(cond[&c], term_of(&g(11), 0.0, 2500.0, 8000.0));
        // through a copy of the nested master bus, which carries the event instrument's level (twice, as 1.08)
        let b = &bk.buses[&bk.instruments[&c].inst().bus];
        assert_eq!((b.output, b.volume, &b.list), (g(21), -6.0, b"GBSS"));
        // a parameter that is not passed through as it is: left out, with a note
        let (bk, insts, ..) = make(0.5);
        assert!(insts[&g(1)].is_empty() && !bk.notes.is_empty());
    }
}
