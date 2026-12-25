//! Geography of a converted track: nation, continent, time zone, coordinates.
//!
//! Game facts (stock `system\tracks.table` rows of the 18 Kunos circuits):
//! - nation: three-letter codes, ISO 3166-1 alpha-3 (GBR, ITA, USA, JPN,
//!   BEL, DEU, FRA, AUT) except South Africa, which the game writes RSA;
//! - continent: "Europe", "North America", "Asia", "Africa", and
//!   "Australia" for Oceania (Mount Panorama);
//! - coordinates: {f1 longitude, f2 latitude} as doubles;
//! - time zone: the `TimeZone` enum of the game's `DateTime` proto
//!   ([`TimeZone`]); stock uses the country's own value where one exists
//!   (Italy 2 ... Japan 16) and the US zones by region.
//!
//! The country comes from `ui_track.json` "country" (a name or a code),
//! matched against data/countries.tsv (ISO 3166-1 / UN M49) with a few
//! common aliases. Countries without an enum value of their own get the
//! value whose rules match (CET countries: Germany; WET: United Kingdom) or
//! else the nearest standard offset, estimated from the longitude (ours).

use super::{countries, Country};

/// The game's `TimeZone` enum (ACECM `protos\DateTime.proto.txt`), with the
/// standard UTC offset (hours) of each zone.
pub const TIME_ZONES: [(u32, &str, f32); 18] = [
    (0, "UTC", 0.0), (1, "LocalSystemTime", f32::NAN), (2, "Italy", 1.0), (3, "Germany", 1.0), (4, "Belgium", 1.0),
    (5, "Spain_Madrid", 1.0), (6, "Spain_Barcelona", 1.0), (7, "France", 1.0), (8, "Netherlands", 1.0), (9, "UnitedKingdom", 0.0),
    (10, "Hungary", 1.0), (11, "Austria", 1.0), (12, "Australia_Bathurst", 10.0), (13, "US_Texas", -6.0), (14, "South_Africa", 2.0),
    (15, "Pacific_North_America", -8.0), (16, "Japan", 9.0), (17, "EasternStandardTime", -5.0),
];

#[derive(Clone, Debug)]
pub struct Geo {
    pub country: Option<Country>,
    /// the game's nation code (alpha-3, RSA for South Africa)
    pub nation: String,
    pub continent: String,
    pub timezone: u32,
    pub latitude: f64,
    pub longitude: f64,
    /// false when the AC1 track gave no usable geotags (coordinates are
    /// then the stock twin's, the country's representative point, or
    /// without a country the time-zone meridian at the equator)
    pub located: bool,
    /// where the coordinates come from
    pub source: Source,
}

/// Where a track's coordinates come from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// the AC1 ui_track.json geotags
    Geotags,
    /// the game's own row of the same circuit (stock tracks.table: name and
    /// nation equal), for Kunos tracks whose geotags are placeholders
    Twin(String),
    /// the circuit's known position (data/circuits.tsv, by AC1 folder)
    Place(String),
    /// the country's representative point (countries.tsv)
    CountryPoint,
    /// the time zone's meridian at the equator (no country either)
    ZoneMeridian,
}

/// A stock track row's position (see [`twin`]).
#[derive(Clone, Debug)]
pub struct Twin {
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

/// The stock row of the same circuit in a `system\tracks.table`: the same
/// name (case-insensitive) and the same nation code (rows without a nation
/// are mods, never twins), in another folder than `own_folder`.
pub fn twin(table: &crate::io::pb::Msg, name: &str, nation: &str, own_folder: &str) -> Option<Twin> {
    if name.trim().is_empty() || nation.is_empty() {
        return None;
    }
    table.sub(2)?.subs(3).iter().filter_map(|l| l.sub(2)).find_map(|d| {
        let ok = d.str(1).is_some_and(|n| n.trim().eq_ignore_ascii_case(name.trim()))
            && d.str(5).is_some_and(|n| n == nation)
            && d.str(3).is_some_and(|f| !f.eq_ignore_ascii_case(own_folder));
        if !ok {
            return None;
        }
        let c = d.sub(6)?;
        let f = |k: u32| match c.get(k)? {
            crate::io::pb::Val::F64(b) => Some(f64::from_le_bytes(*b)),
            _ => None,
        };
        let (lon, lat) = (f(1)?, f(2)?);
        (lat.is_finite() && lon.is_finite() && lat.abs() <= 90.0 && lon.abs() <= 180.0).then(|| Twin { name: d.str(1).unwrap_or_default(), latitude: lat, longitude: lon })
    })
}

/// A known AC1 track position (data/circuits.tsv).
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

/// The known position of an AC1 track folder (data/circuits.tsv).
pub fn place(folder: &str) -> Option<Place> {
    let f = folder.trim().to_lowercase();
    include_str!("../../data/circuits.tsv").lines().map(|l| l.trim_end_matches('\r')).filter(|l| !l.starts_with('#') && !l.is_empty()).find_map(|l| {
        let c: Vec<&str> = l.split('\t').collect();
        (c.len() >= 4 && c[0].split(',').any(|k| k.trim() == f)).then(|| Some(Place { name: c[3].to_string(), latitude: c[1].trim().parse().ok()?, longitude: c[2].trim().parse().ok()? })).flatten()
    })
}

/// Great-circle distance in km.
pub fn distance_km(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (la1, lo1, la2, lo2) = (a.0.to_radians(), a.1.to_radians(), b.0.to_radians(), b.1.to_radians());
    let h = ((la2 - la1) / 2.0).sin().powi(2) + la1.cos() * la2.cos() * ((lo2 - lo1) / 2.0).sin().powi(2);
    2.0 * 6371.0 * h.sqrt().min(1.0).asin()
}

/// Geotags farther than this from the country's point are not in it (ours:
/// mainland Europe's largest countries span ~1500 km from their point; the
/// listed ones span continents or own far territories).
pub fn country_reach_km(alpha2: &str) -> f64 {
    match alpha2 {
        "US" | "CA" | "RU" | "CN" | "BR" | "AU" | "FR" | "DK" | "NO" | "CL" | "AR" | "ID" | "IN" | "KZ" | "MX" => 7500.0,
        _ => 3000.0,
    }
}

const ALIASES: [(&str, &str); 22] = [
    ("usa", "US"), ("united states", "US"), ("united states of america", "US"), ("america", "US"), ("uk", "GB"), ("united kingdom", "GB"),
    ("great britain", "GB"), ("england", "GB"), ("scotland", "GB"), ("wales", "GB"), ("northern ireland", "GB"), ("russia", "RU"),
    ("south korea", "KR"), ("korea", "KR"), ("czech republic", "CZ"), ("holland", "NL"), ("the netherlands", "NL"), ("uae", "AE"),
    ("macau", "MO"), ("vietnam", "VN"), ("turkey", "TR"), ("iran", "IR"),
];

/// Match an AC1 country text ("Italy", "USA", "GB", "Deutschland"...).
pub fn find_country(text: &str) -> Option<Country> {
    // "U.S.A." / "U.K." / "Italy." as their letters
    let t: String = text.trim().to_lowercase().chars().filter(|c| *c != '.').collect();
    let t = t.trim().to_string();
    if t.is_empty() {
        return None;
    }
    let all = countries();
    let code = ALIASES.iter().find(|(a, _)| *a == t).map(|(_, c)| c.to_string());
    if let Some(c) = code {
        return all.into_iter().find(|x| x.alpha2 == c);
    }
    let local = [("deutschland", "DE"), ("italia", "IT"), ("espana", "ES"), ("españa", "ES"), ("nippon", "JP"), ("osterreich", "AT"), ("österreich", "AT"), ("belgique", "BE"), ("schweiz", "CH"), ("suisse", "CH")];
    if let Some((_, c)) = local.iter().find(|(a, _)| *a == t) {
        return all.into_iter().find(|x| x.alpha2 == *c);
    }
    all.iter().find(|x| x.alpha2.to_lowercase() == t || x.alpha3.to_lowercase() == t || x.name.to_lowercase() == t).cloned()
        .or_else(|| all.iter().filter(|x| x.name.len() >= 4).find(|x| t.contains(&x.name.to_lowercase()) || x.name.to_lowercase().starts_with(&t)).cloned())
}

/// The game's time-zone value for a country (alpha-2) at a longitude.
pub fn timezone(alpha2: &str, lon: f64, lat: f64) -> u32 {
    match alpha2 {
        "IT" | "SM" | "VA" => 2,
        "DE" => 3,
        "BE" => 4,
        // Catalonia (Barcelona) has its own value; the rest of Spain Madrid's
        "ES" => if lon > 0.2 && lat > 40.5 { 6 } else { 5 },
        "FR" | "MC" | "AD" => 7,
        "NL" => 8,
        "GB" | "IE" | "PT" | "IM" | "JE" | "GG" | "IS" | "FO" => 9,
        "HU" => 10,
        "AT" => 11,
        // Australia by state: Western Australia (UTC+8) and the Northern
        // Territory (+9.5) keep no daylight saving, like Japan (+9); South
        // Australia (+9.5), Queensland and the south-east (+10) take
        // Bathurst's value
        "AU" => if lon < 129.0 || (lon < 138.0 && lat > -26.0) { 16 } else { 12 },
        "NZ" => 12,
        "ZA" | "LS" | "SZ" | "BW" | "NA" | "ZW" => 14,
        "JP" => 16,
        // the US and Canada by region: Eastern east of ~87.5 W (Deals Gap,
        // Road Atlanta, Montreal), Central and Mountain as Texas, Pacific
        // west of ~115 W (Alaska and Hawaii too: the nearest)
        "US" | "CA" => if lon > -87.5 { 17 } else if lon > -115.0 { 13 } else { 15 },
        "MX" => if lon < -114.5 && lat > 28.0 { 15 } else { 13 },
        // Russia and Brazil span many zones: their real standard offset,
        // then the nearest of the game's zones
        "RU" => nearest_zone(russia_offset(lon)),
        "BR" => nearest_zone(if lon < -66.5 && lat > -11.5 { -5.0 } else if lon < -50.5 && lat > -22.5 && !(lon > -54.5 && lat < -2.0) { -4.0 } else { -3.0 }),
        // the rest of central Europe keeps CET / CEST like Germany
        "CH" | "LI" | "LU" | "DK" | "NO" | "SE" | "PL" | "CZ" | "SK" | "SI" | "HR" | "BA" | "RS" | "ME" | "MK" | "AL" | "MT" => 3,
        _ => nearest_offset(lon),
    }
}

/// Russia's standard offset (hours) by longitude: Kaliningrad +2, Moscow
/// +3 (to the Volga), then one hour per ~15 deg east, Kamchatka +12.
fn russia_offset(lon: f64) -> f32 {
    if lon < 22.9 { 2.0 } else if lon < 48.0 { 3.0 } else { (((lon - 48.0) / 14.0).floor() as f32 + 4.0).min(12.0) }
}

/// The zone whose standard offset is nearest the longitude's (lon / 15 h).
fn nearest_offset(lon: f64) -> u32 {
    nearest_zone((lon / 15.0) as f32)
}

/// The zone whose standard offset is nearest `off` hours.
fn nearest_zone(off: f32) -> u32 {
    // a country without its own value: prefer the generic zones
    let candidates = [0u32, 3, 12, 13, 14, 15, 16, 17];
    *candidates.iter().min_by(|&&a, &&b| {
        let da = (TIME_ZONES[a as usize].2 - off).abs();
        let db = (TIME_ZONES[b as usize].2 - off).abs();
        da.partial_cmp(&db).unwrap()
    }).unwrap()
}

/// The game's continent word for a countries.tsv continent.
pub fn continent_word(c: &str) -> String {
    match c {
        "Oceania" => "Australia".into(),
        x => x.into(),
    }
}

/// Geography from the AC1 ui fields.
#[cfg(test)]
pub fn of(country_text: &str, geo: Option<(f64, f64)>) -> Geo {
    of_with(country_text, geo, None, None).0
}

/// Geography from the AC1 ui fields and the stock twin's row, with a note
/// when the geotags were not used. Geotags lying outside the named country
/// (farther from its point than [`country_reach_km`]: ebisu_touge_course,
/// "Japan" at 46.15 N 6.29 E) count as none.
pub fn of_with(country_text: &str, geo: Option<(f64, f64)>, twin: Option<&Twin>, place: Option<&Place>) -> (Geo, Option<String>) {
    let c = find_country(country_text);
    let mut note = None;
    let geo = match (geo, c.as_ref().and_then(|c| c.point.map(|p| (c, p)))) {
        (Some(g), Some((c, p))) if distance_km(g, p) > country_reach_km(&c.alpha2) => {
            note = Some(format!("geotags {:.4}, {:.4} lie {:.0} km from {} (not in the country): ignored", g.0, g.1, distance_km(g, p), c.name));
            None
        }
        (g, _) => g,
    };
    let (lat, lon, located, source) = match (geo, twin) {
        (Some((la, lo)), _) => (la, lo, true, Source::Geotags),
        // no geotags (Kunos ui_track.json files carry the placeholder
        // ["lat", "lon"]): the game's own row of the same circuit
        (None, Some(t)) => (t.latitude, t.longitude, false, Source::Twin(t.name.clone())),
        // else the circuit's known position (data/circuits.tsv)
        (None, None) if place.is_some() => {
            let p = place.unwrap();
            (p.latitude, p.longitude, false, Source::Place(p.name.clone()))
        }
        // else the country's representative point, so the sun stands as
        // high as it does there (at the equator it stood ~24 deg higher at
        // Brands Hatch's 13:00); else the zone meridian at the equator
        (None, None) if c.as_ref().and_then(|c| c.point).is_some() => {
            let (la, lo) = c.as_ref().and_then(|c| c.point).unwrap();
            (la, lo, false, Source::CountryPoint)
        }
        (None, None) => {
            let tz = c.as_ref().map(|c| timezone(&c.alpha2, 0.0, 0.0)).unwrap_or(0);
            let off = TIME_ZONES[tz as usize].2;
            (0.0, if off.is_finite() { off as f64 * 15.0 } else { 0.0 }, false, Source::ZoneMeridian)
        }
    };
    let nation = c.as_ref().map(|c| if c.alpha2 == "ZA" { "RSA".to_string() } else { c.alpha3.clone() }).unwrap_or_default();
    let continent = c.as_ref().map(|c| continent_word(&c.continent)).unwrap_or_default();
    let timezone = match &c {
        Some(c) => timezone(&c.alpha2, lon, lat),
        None => nearest_offset(lon),
    };
    (Geo { country: c, nation, continent, timezone, latitude: lat, longitude: lon, located, source }, note)
}

/// The game's nation code for an AC1 country text (empty when unknown).
pub fn nation_of(country_text: &str) -> String {
    find_country(country_text).map(|c| if c.alpha2 == "ZA" { "RSA".to_string() } else { c.alpha3 }).unwrap_or_default()
}

/// The latitude the vegetation's climate is read at: the track's
/// position (geotags, stock twin or the country's point - the same one the
/// sun and the time zone use); None without a country or geotags.
pub fn climate_latitude(g: &Geo) -> Option<f64> {
    (g.source != Source::ZoneMeridian).then_some(g.latitude)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_like() {
        // the stock rows: Oulton Park GBR / Europe / 9, Kyalami RSA / Africa / 14, Laguna Seca USA / 15, COTA 13, Road Atlanta 17
        let g = of("UK", Some((53.18, -2.61)));
        assert_eq!((g.nation.as_str(), g.continent.as_str(), g.timezone), ("GBR", "Europe", 9));
        let g = of("South Africa", Some((-25.99, 28.07)));
        assert_eq!((g.nation.as_str(), g.continent.as_str(), g.timezone), ("RSA", "Africa", 14));
        assert_eq!(of("USA", Some((36.58, -121.75))).timezone, 15);
        assert_eq!(of("United States", Some((30.13, -97.64))).timezone, 13);
        assert_eq!(of("USA", Some((34.15, -83.81))).timezone, 17);
        assert_eq!(of("Australia", Some((-33.44, 149.55))).continent, "Australia");
        assert_eq!(of("Australia", Some((-33.44, 149.55))).timezone, 12);
        // Perth, Darwin: no daylight saving, +8 / +9.5 -> Japan's +9
        assert_eq!(of("Australia", Some((-32.0, 115.9))).timezone, 16);
        assert_eq!(of("Australia", Some((-12.4, 130.8))).timezone, 16);
        assert_eq!(of("Australia", Some((-34.9, 138.6))).timezone, 12);
        // Montreal Eastern, Calgary Mountain (as Texas), Vancouver Pacific
        assert_eq!(of("Canada", Some((45.5, -73.52))).timezone, 17);
        assert_eq!(of("Canada", Some((51.05, -114.07))).timezone, 13);
        assert_eq!(of("Canada", Some((49.28, -123.12))).timezone, 15);
        // Sochi +3 -> South Africa's +2; Vladivostok +10 -> Japan; Interlagos -3 -> Eastern
        assert_eq!(of("Russia", Some((43.41, 39.96))).timezone, 14);
        assert_eq!(of("Russia", Some((43.12, 131.89))).timezone, 16);
        assert_eq!(of("Brazil", Some((-23.70, -46.70))).timezone, 17);
        assert_eq!(of("Italy", None).timezone, 2);
        assert_eq!(of("Japan", Some((35.37, 138.93))).timezone, 16);
        assert_eq!(of("Spain", Some((41.57, 2.26))).timezone, 6);
        assert_eq!(of("Poland", Some((52.0, 17.0))).timezone, 3);
        assert_eq!(of("Malaysia", Some((2.76, 101.74))).timezone, 16);
        assert!(!of("Nowhere", None).located);
        // no geotags: the country's point, not the equator
        let g = of("Great Britain", None);
        assert!(!g.located && g.latitude > 50.0 && g.timezone == 9);
        assert_eq!(of("Nowhere", None).latitude, 0.0);
    }

    #[test]
    fn climate_without_geotags() {
        // the country's point, as the sun's position
        let a = of("Austria", None);
        assert_eq!(climate_latitude(&a), Some(a.latitude));
        assert!((a.latitude - 47.589).abs() < 1e-6);
        assert_eq!(climate_latitude(&of("Italy", Some((44.34, 11.71)))), Some(44.34));
        assert_eq!(climate_latitude(&of("Nowhere", None)), None);
    }

    #[test]
    fn geotags_outside_the_country() {
        // ebisu_touge_course: "Japan" with Geneva's coordinates
        let (g, note) = of_with("Japan", Some((46.1508, 6.2943)), None, None);
        assert!(note.is_some() && !g.located && g.source == Source::CountryPoint && g.longitude > 130.0);
        // real ones stay: Suzuka, Laguna Seca (far from the US point)
        assert_eq!(of_with("Japan", Some((34.84, 136.54)), None, None).0.source, Source::Geotags);
        assert_eq!(of_with("USA", Some((36.58, -121.75)), None, None).0.source, Source::Geotags);
    }

    #[test]
    fn known_places() {
        // Kunos placeholders ["lat", "lon"]: the circuit, not the country
        let p = place("ks_zandvoort").unwrap();
        let (g, _) = of_with("Netherlands", None, None, Some(&p));
        assert!(matches!(g.source, Source::Place(_)) && distance_km((g.latitude, g.longitude), (52.389, 4.541)) < 2.0);
        // Deals Gap is US Eastern, Black Cat County (Los Angeles) Pacific
        assert_eq!(of_with("United States", None, None, place("dealsgap").as_ref()).0.timezone, 17);
        assert_eq!(of_with("U.S.A.", None, None, place("ks_black_cat_county").as_ref()).0.timezone, 15);
        // geotags outside the country fall to the place (ebisu: Geneva's)
        let (g, _) = of_with("Japan", Some((46.1508, 6.2943)), None, place("ebisu_touge_course").as_ref());
        assert!(matches!(g.source, Source::Place(_)) && g.latitude > 37.0 && g.latitude < 38.0);
        // geotags and the game's own row win
        assert_eq!(of_with("Germany", Some((50.0, 7.0)), None, place("ks_nordschleife").as_ref()).0.source, Source::Geotags);
        assert!(place("Monza").is_some() && place("ks_monza66").is_some() && place("nowhere").is_none());
        // every row parses
        let rows = include_str!("../../data/circuits.tsv").lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).count();
        let found = include_str!("../../data/circuits.tsv").lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .filter(|l| place(l.split('\t').next().unwrap().split(',').next().unwrap()).is_some()).count();
        assert_eq!(rows, found);
    }

    #[test]
    fn stock_twin() {
        use crate::io::pb::{Msg, Val};
        let row = |name: &str, nation: &str, folder: &str, lat: f64, lon: f64| {
            let mut d = Msg::default();
            d.set_str(1, name);
            d.set_str(3, folder);
            if !nation.is_empty() {
                d.set_str(5, nation);
            }
            let mut c = Msg::default();
            c.push(1, Val::F64(lon.to_le_bytes()));
            c.push(2, Val::F64(lat.to_le_bytes()));
            d.push(6, Val::Msg(c));
            let mut l = Msg::default();
            l.push(2, Val::Msg(d));
            l
        };
        let mut td = Msg::default();
        td.push(3, Val::Msg(row("Ks Brands", "", "content\\tracks\\ks_brands_bobr", 51.0, 0.0)));
        td.push(3, Val::Msg(row("Brands Hatch", "GBR", "content\\tracks\\brands_hatch", 51.36, 0.26)));
        let mut t = Msg::default();
        t.push(2, Val::Msg(td));
        let tw = twin(&t, "brands hatch", "GBR", "content\\tracks\\ks_brands_bobr").unwrap();
        assert_eq!((tw.latitude, tw.longitude), (51.36, 0.26));
        assert!(twin(&t, "Brands Hatch", "ITA", "x").is_none());
        assert!(twin(&t, "Ks Brands", "", "x").is_none());
        // used only without geotags; the time zone stays the country's
        let (g, _) = of_with("Great Britain", None, Some(&tw), place("ks_brands_hatch").as_ref());
        assert_eq!((g.latitude, g.source.clone(), g.timezone), (51.36, Source::Twin("Brands Hatch".into()), 9));
        assert_eq!(of_with("Great Britain", Some((52.07, -1.02)), Some(&tw), None).0.latitude, 52.07);
    }
}
