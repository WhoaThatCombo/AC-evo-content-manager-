//! AC1 ini / lut text.
//!
//! INI (AC1 conventions): `[SECTION]` headers, `KEY=VALUE` lines, comments
//! from `;` or `//` to the end of the line, section and key names
//! upper-cased, values trimmed and kept as text, a UTF-8 BOM tolerated.
//! Lines before the first section belong to the section "".
//! Sections keep file order. As AC1's INIReader has it, a repeated key keeps
//! its first non-empty value (ss_james_deane_rtr_2025's drivetrain.ini has
//! FINAL=4.2000 then FINAL=3.5: the car runs 4.2) and a repeated section
//! header starts the section over; `parse_csp` is the reader for CSP's own
//! configs, where the last value wins and sections merge.
//!
//! LUT: `x|y` lines, blank and comment lines skipped; an inline LUT as AC1
//! writes it in an ini value is `(|0=0|1000=1|)`.

use indexmap::IndexMap;

/// Section -> key -> value, both in file order.
#[derive(Clone, Debug, Default)]
pub struct Ini {
    pub sections: IndexMap<String, IndexMap<String, String>>,
}

fn strip_comment(l: &str) -> &str {
    let mut end = l.len();
    if let Some(p) = l.find(';') {
        end = end.min(p);
    }
    if let Some(p) = l.find("//") {
        end = end.min(p);
    }
    &l[..end]
}

/// An AC1 file, by AC1's rules for repeated keys and sections.
pub fn parse(text: &str) -> Ini {
    parse_with(text, true)
}

/// A CSP config: the last value of a repeated key, repeated sections merged.
pub fn parse_csp(text: &str) -> Ini {
    parse_with(text, false)
}

fn parse_with(text: &str, ac1: bool) -> Ini {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut ini = Ini::default();
    let mut cur = String::new();
    for raw in text.lines() {
        let l = strip_comment(raw).trim();
        if l.is_empty() {
            continue;
        }
        if let Some(rest) = l.strip_prefix('[') {
            if let Some(end) = rest.find(']') {
                cur = rest[..end].trim().to_uppercase();
                let s = ini.sections.entry(cur.clone()).or_default();
                if ac1 {
                    s.clear();
                }
                continue;
            }
        }
        if let Some((k, v)) = l.split_once('=') {
            let k = k.trim().to_uppercase();
            if k.is_empty() {
                continue;
            }
            let s = ini.sections.entry(cur.clone()).or_default();
            if ac1 && s.get(&k).is_some_and(|old| !old.is_empty()) {
                continue;
            }
            s.insert(k, v.trim().to_string());
        }
    }
    ini
}

impl Ini {
    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.sections.get(&section.to_uppercase())?.get(&key.to_uppercase()).map(|s| s.as_str())
    }
    pub fn section(&self, section: &str) -> Option<&IndexMap<String, String>> {
        self.sections.get(&section.to_uppercase())
    }
    pub fn has(&self, section: &str) -> bool {
        self.sections.contains_key(&section.to_uppercase())
    }
    /// Set keys of a section (made when it is not there).
    pub fn put(&mut self, section: &str, kv: &[(&str, String)]) {
        let s = self.sections.entry(section.to_uppercase()).or_default();
        for (k, v) in kv {
            s.insert(k.to_uppercase(), v.clone());
        }
    }
    /// The file's text again.
    pub fn text(&self) -> String {
        self.sections.iter().map(|(s, kv)| format!("[{s}]\n{}\n", kv.iter().map(|(k, v)| format!("{k}={v}\n")).collect::<String>())).collect()
    }
    /// Section names in file order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.sections.keys().map(|s| s.as_str())
    }
    /// Sections whose name starts with `prefix` (`LIGHT_0`, `LIGHT_1`, ...), in file order.
    pub fn with_prefix<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = (&'a str, &'a IndexMap<String, String>)> + 'a {
        let p = prefix.to_uppercase();
        self.sections.iter().filter(move |(k, _)| k.starts_with(&p)).map(|(k, v)| (k.as_str(), v))
    }
    pub fn num(&self, section: &str, key: &str) -> Option<f64> {
        self.get(section, key).and_then(num_of)
    }
    pub fn nums(&self, section: &str, key: &str) -> Vec<f64> {
        self.get(section, key).map(nums_of).unwrap_or_default()
    }
}

/// The leading number of a value (`"7000 ; rpm"` is already cut; `"0.5f"`,
/// `"1,"` tolerated), as C's atof reads it: the longest prefix that is a
/// number (lotus_evora_gte's COLOR=255.0.0 is 255, then nothing).
pub fn num_of(v: &str) -> Option<f64> {
    let v = v.trim();
    if let Ok(x) = v.parse() {
        return Some(x);
    }
    let end = v.char_indices().take_while(|(i, c)| c.is_ascii_digit() || *c == '.' || ((*c == '-' || *c == '+') && *i == 0) || *c == 'e' || *c == 'E').map(|(i, c)| i + c.len_utf8()).last()?;
    (1..=end).rev().filter(|&e| v.is_char_boundary(e)).find_map(|e| v[..e].parse().ok())
}

/// Every number in a comma / space separated value.
pub fn nums_of(v: &str) -> Vec<f64> {
    v.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).filter_map(num_of).collect()
}

/// Free-function forms of the accessors.
pub fn get<'a>(ini: &'a Ini, section: &str, key: &str) -> Option<&'a str> {
    ini.get(section, key)
}
pub fn num(ini: &Ini, section: &str, key: &str) -> Option<f64> {
    ini.num(section, key)
}
pub fn nums(ini: &Ini, section: &str, key: &str) -> Vec<f64> {
    ini.nums(section, key)
}

/// A `.lut` file, or an inline `(|x=y|x=y|)` value.
pub fn lut(text: &str) -> Vec<(f64, f64)> {
    let t = text.trim();
    if t.starts_with('(') && t.ends_with(')') {
        return t[1..t.len() - 1]
            .split('|')
            .filter_map(|p| p.split_once('='))
            .filter_map(|(a, b)| Some((num_of(a)?, num_of(b)?)))
            .collect();
    }
    let t = t.strip_prefix('\u{feff}').unwrap_or(t);
    t.lines()
        .map(|l| strip_comment(l).trim())
        .filter(|l| !l.is_empty())
        .filter_map(|l| l.split_once('|'))
        .filter_map(|(a, b)| Some((num_of(a)?, num_of(b)?)))
        .collect()
}

/// Linear interpolation in a LUT (clamped at the ends).
pub fn lut_at(l: &[(f64, f64)], x: f64) -> Option<f64> {
    let first = l.first()?;
    if x <= first.0 {
        return Some(first.1);
    }
    for w in l.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if x <= x1 {
            return Some(if x1 > x0 { y0 + (y1 - y0) * (x - x0) / (x1 - x0) } else { y1 });
        }
    }
    Some(l.last()?.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules() {
        let i = parse_csp("\u{feff}top=1\n[header]\nVersion = 3 ; comment\n// full comment\n[ENGINE_DATA]\nlimiter=7000\nLIMITER=7200\nidle=900//x\n[Header]\nextra=a b\n");
        assert_eq!(i.get("", "TOP"), Some("1"));
        assert_eq!(i.get("HEADER", "version"), Some("3"));
        assert_eq!(i.num("engine_data", "LIMITER"), Some(7200.0));
        assert_eq!(i.num("ENGINE_DATA", "IDLE"), Some(900.0));
        assert_eq!(i.get("HEADER", "EXTRA"), Some("a b"));
        assert_eq!(i.names().collect::<Vec<_>>(), vec!["", "HEADER", "ENGINE_DATA"]);
        assert_eq!(i.section("ENGINE_DATA").unwrap().keys().collect::<Vec<_>>(), vec!["LIMITER", "IDLE"]);
    }

    #[test]
    fn repeated_keys_and_sections_as_ac1() {
        let i = parse("[GEARS]\nFINAL=\nFINAL=4.2000\nFINAL=3.5\n[DATA]\nA=1\nB=2\n[data]\nB=3\n");
        assert_eq!(i.num("GEARS", "FINAL"), Some(4.2));
        assert_eq!(i.get("DATA", "A"), None);
        assert_eq!(i.num("DATA", "B"), Some(3.0));
    }

    #[test]
    fn luts() {
        assert_eq!(lut("0|0\n; c\n\n1000|0.5\n2000 | 1 // x\n"), vec![(0.0, 0.0), (1000.0, 0.5), (2000.0, 1.0)]);
        assert_eq!(lut("(|0=0|1000=1|)"), vec![(0.0, 0.0), (1000.0, 1.0)]);
        assert_eq!(lut_at(&lut("(|0=0|1000=1|)"), 250.0), Some(0.25));
        assert_eq!(nums_of("0.1, -2,3e1"), vec![0.1, -2.0, 30.0]);
    }

    #[test]
    fn numbers_read_as_atof_does() {
        assert_eq!(num_of("255.0.0"), Some(255.0));
        assert_eq!(num_of("0.5f"), Some(0.5));
        assert_eq!(num_of("1e"), Some(1.0));
        assert_eq!(num_of("-"), None);
        assert_eq!(nums_of("255.0.0"), vec![255.0]);
    }
}
