//! `.material` editing (stock layout, read off content.kspkg):
//!
//! - f1: shader name (`UberVehicleMaterial`, ...);
//! - f4 (repeated): property {f1 name, f2 value};
//!   value = {f1: f32} for a scalar, {f2|f3|f4: {f1..fN: f32}} for a vector
//!   of 2..4 components. Proto3: zero components are left out, so a zero
//!   scalar or an all-zero vector is an empty value message;
//! - f5 (repeated): texture slot {f1 name, f2 {f2: texture path}}, an empty
//!   f2 for an unused slot.

use super::pb::{Msg, Val};

fn named(m: &Msg, field: u32, name: &str) -> Option<usize> {
    m.fields.iter().position(|f| {
        f.num == field
            && match &f.val {
                // (a material has hundreds: only one that holds the name is read)
                Val::Bytes(b) => memchr::memmem::find(b, name.as_bytes()).is_some() && Msg::parse(b).ok().and_then(|s| s.str(1)).as_deref() == Some(name),
                Val::Msg(s) => s.str(1).as_deref() == Some(name),
                _ => false,
            }
    })
}

/// The value message for `v` (1..=4 components).
pub fn value(v: &[f32]) -> Msg {
    let mut out = Msg::default();
    match v.len() {
        0 => {}
        1 => {
            if v[0] != 0.0 {
                out.set_f32(1, v[0]);
            }
        }
        n => {
            let mut c = Msg::default();
            for (i, x) in v.iter().enumerate().take(4) {
                if *x != 0.0 {
                    c.set_f32(i as u32 + 1, *x);
                }
            }
            out.set(n.min(4) as u32, Val::Msg(c));
        }
    }
    out
}

/// A property's components (`n` = expected count; missing ones are 0).
pub fn get_prop(m: &Msg, name: &str, n: usize) -> Option<Vec<f32>> {
    let i = named(m, 4, name)?;
    let p = match &m.fields[i].val {
        Val::Bytes(b) => Msg::parse(b).ok()?,
        Val::Msg(s) => s.clone(),
        _ => return None,
    };
    let v = p.sub(2).unwrap_or_default();
    if n <= 1 {
        return Some(vec![v.f32(1).unwrap_or(0.0)]);
    }
    let c = v.sub(n.min(4) as u32).unwrap_or_default();
    Some((1..=n as u32).map(|k| c.f32(k).unwrap_or(0.0)).collect())
}

/// Set (or add) property `name` to `v`.
pub fn set_prop(m: &mut Msg, name: &str, v: &[f32]) {
    let mut p = Msg::default();
    p.set_str(1, name);
    p.set(2, Val::Msg(value(v)));
    match named(m, 4, name) {
        Some(i) => m.fields[i].val = Val::Msg(p),
        None => m.push(4, Val::Msg(p)),
    }
}

/// Point texture slot `name` at `path` ("" = unused).
pub fn set_slot(m: &mut Msg, name: &str, path: &str) {
    let mut s = Msg::default();
    s.set_str(1, name);
    let mut t = Msg::default();
    if !path.is_empty() {
        t.set_str(2, path);
    }
    s.set(2, Val::Msg(t));
    match named(m, 5, name) {
        Some(i) => m.fields[i].val = Val::Msg(s),
        None => m.push(5, Val::Msg(s)),
    }
}

/// Flag what `m` has other than `from`, the child material it was made from,
/// as its own: a child (f20) takes its parent's variables and slots except
/// those its f21 / f22 {f1 name, f2 1} name, whatever its copies say. So do
/// the stock children (3,089 flagged values; ks_porsche_718_cayman_gt4_rs'
/// gauges have an unflagged, stale emission of 0).
pub fn own_changes(m: &mut Msg, from: &Msg) {
    for (field, flags) in [(4, 21), (5, 22)] {
        let of = |m: &Msg| -> Vec<(String, Vec<u8>)> { m.subs(field).into_iter().filter_map(|s| Some((s.str(1)?, s.sub(2).unwrap_or_default().encode()))).collect() };
        let old: crate::det::HashMap<String, Vec<u8>> = of(from).into_iter().collect();
        for (name, _) in of(m).into_iter().filter(|(n, v)| old.get(n) != Some(v)) {
            let mut o = Msg::default();
            o.set_str(1, &name);
            o.set_varint(2, 1);
            match named(m, flags, &name) {
                Some(i) => m.fields[i].val = Val::Msg(o),
                None => m.push(flags, Val::Msg(o)),
            }
        }
    }
}

/// The fields of a material's render state: blend mode, faces drawn, scale and
/// cutoff of a cut-out.
const STATE: [u32; 4] = [2, 6, 9, 10];

/// Give the child material `m` what the game shows of it: its parent's values
/// and textures for all it does not flag as its own (`own_changes`; a flag
/// counts where its f2 is 1), and its parent's render state. Many copies in
/// stock files are stale: ks_abarth_695_biposto's flags are all off, and its
/// windows are the common ones, a base colour of 0.24 at 0.3, not its own copy's
/// 0.45 at 0.25.
pub fn take_parents(m: &mut Msg, parent: &Msg) {
    for (field, flags) in [(4, 21), (5, 22)] {
        let own: crate::det::HashSet<String> = m.subs(flags).iter().filter(|f| f.varint(2).unwrap_or(0) != 0).filter_map(|f| f.str(1)).collect();
        for s in parent.subs(field) {
            let Some(i) = s.str(1).filter(|n| !own.contains(n)).and_then(|n| named(m, field, &n)) else { continue };
            m.fields[i].val = Val::Msg(s);
        }
    }
    for n in STATE {
        m.remove(n);
        if let Some(v) = parent.get(n) {
            m.push(n, v.clone());
        }
    }
}

/// Make a child a material of its own, with the values it holds.
pub fn orphan(m: &mut Msg) {
    [20, 21, 22].into_iter().for_each(|n| m.remove(n));
}

/// What of the child `m` the game does not show as it is written: whether its
/// render state is not its parent's (all but one of the 1831 stock children in `content\cars`
/// have their parent's blend mode; of all 2730 all but 44, spectators and track
/// materials; nohesi_bmw_e90's dials, a cut-out child of an opaque LED strip,
/// were solid discs in the game), and the values unlike the parent's that it
/// does not flag.
pub fn not_shown(m: &Msg, parent: &Msg) -> (bool, Vec<String>) {
    let mut taken = m.clone();
    take_parents(&mut taken, parent);
    let zero = |v: Option<&Val>| match v {
        Some(Val::Varint(n)) => *n as f64,
        Some(Val::F32(b)) => f32::from_le_bytes(*b) as f64,
        _ => 0.0,
    };
    let state = STATE.iter().any(|&n| zero(m.get(n)) != zero(taken.get(n)));
    let mut lost = Vec::new();
    for field in [4, 5] {
        for (a, b) in m.subs(field).iter().zip(taken.subs(field)) {
            if a.sub(2).unwrap_or_default().encode() != b.sub(2).unwrap_or_default().encode() {
                lost.extend(a.str(1));
            }
        }
    }
    (state, lost)
}

/// The texture a slot points at, if any.
pub fn get_slot(m: &Msg, name: &str) -> Option<String> {
    let i = named(m, 5, name)?;
    let s = match &m.fields[i].val {
        Val::Bytes(b) => Msg::parse(b).ok()?,
        Val::Msg(s) => s.clone(),
        _ => return None,
    };
    s.sub(2).and_then(|t| t.str(2)).filter(|p| !p.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_owns_what_it_changes() {
        let mut from = Msg::default();
        set_prop(&mut from, "Base_Metalness", &[0.6]);
        set_prop(&mut from, "Base_Roughness", &[0.45]);
        set_slot(&mut from, "LedMask", "a");
        set_slot(&mut from, "Base_NormalMap", "n");
        let mut o = Msg::default();
        o.set_str(1, "LedMask");
        from.push(22, Val::Msg(o));
        let mut m = Msg::parse(&from.encode()).unwrap();
        set_prop(&mut m, "Base_Metalness", &[0.0]);
        set_prop(&mut m, "Base_Roughness", &[0.45]);
        set_prop(&mut m, "Base_HasOpacityMap", &[1.0]);
        set_slot(&mut m, "LedMask", "b");
        own_changes(&mut m, &from);
        let m = Msg::parse(&m.encode()).unwrap();
        let own = |f: u32| m.subs(f).iter().map(|s| (s.str(1).unwrap(), s.varint(2).unwrap_or(0))).collect::<Vec<_>>();
        assert_eq!(own(21), [("Base_Metalness".to_string(), 1), ("Base_HasOpacityMap".to_string(), 1)]);
        assert_eq!(own(22), [("LedMask".to_string(), 1)]);
    }

    #[test]
    fn a_child_shows_its_parents_values() {
        let flag = |n: &str, on: u64| { let mut o = Msg::default(); o.set_str(1, n); if on > 0 { o.set_varint(2, on); } Val::Msg(o) };
        let mut parent = Msg::default();
        set_prop(&mut parent, "OpacityOverride", &[0.3]);
        set_prop(&mut parent, "EdgeThickness", &[1.1]);
        set_slot(&mut parent, "txDiffuse", "p");
        let mut m = Msg::default();
        m.set_str(20, "parent");
        set_prop(&mut m, "OpacityOverride", &[0.25]);
        set_prop(&mut m, "EdgeThickness", &[1.2]);
        set_slot(&mut m, "txDiffuse", "own");
        // (a flag that is off is none)
        m.push(21, flag("OpacityOverride", 0));
        m.push(21, flag("EdgeThickness", 1));
        let mut m = Msg::parse(&m.encode()).unwrap();
        assert_eq!(not_shown(&m, &parent), (false, vec!["OpacityOverride".to_string(), "txDiffuse".to_string()]));
        take_parents(&mut m, &parent);
        assert_eq!((get_prop(&m, "OpacityOverride", 1).unwrap()[0], get_prop(&m, "EdgeThickness", 1).unwrap()[0]), (0.3, 1.2));
        assert_eq!(get_slot(&m, "txDiffuse").as_deref(), Some("p"));
        assert_eq!(not_shown(&m, &parent), (false, Vec::new()));
        // a cut-out child of an opaque parent is drawn whole
        m.set_varint(2, 1);
        assert!(not_shown(&m, &parent).0);
        orphan(&mut m);
        assert!(m.str(20).is_none() && m.subs(21).is_empty() && m.varint(2) == Some(1));
    }

    #[test]
    fn stock_encodings() {
        // Splatmap_Constant = (1, 0, 0, 0) as stored by a stock material
        assert_eq!(value(&[1.0, 0.0, 0.0, 0.0]).encode(), b"\x22\x05\x0d\x00\x00\x80\x3f");
        assert!(value(&[0.0]).encode().is_empty());
        let mut m = Msg::default();
        set_prop(&mut m, "Base_Basecolor", &[0.5, 0.25, 0.0, 1.0]);
        set_prop(&mut m, "Reflectance", &[0.5]);
        set_slot(&mut m, "txDiffuse", "content\\cars\\x\\a.texture");
        let m = Msg::parse(&m.encode()).unwrap();
        assert_eq!(get_prop(&m, "Base_Basecolor", 4).unwrap(), vec![0.5, 0.25, 0.0, 1.0]);
        assert_eq!(get_prop(&m, "Reflectance", 1).unwrap(), vec![0.5]);
        assert_eq!(get_slot(&m, "txDiffuse").as_deref(), Some("content\\cars\\x\\a.texture"));
    }
}
