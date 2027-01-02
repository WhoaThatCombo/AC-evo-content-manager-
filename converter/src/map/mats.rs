//! The materials of the builder's own shapes: which picture, how it is
//! tinted and how it shines.

use super::paint::{rgb, C3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    Solid,
    /// the picture's alpha cuts holes; both sides show
    Cut,
    /// leaves: both sides show, lit alike
    Leaves,
    /// shines by itself
    Glow(f32),
    /// a house front with the light on behind its windows
    Lit(f32),
}

/// How bright a lit window is. A material's own light stays the same while the
/// eye opens a hundredfold for the night: nothing of this is seen by day.
const LAMPLIGHT: f32 = 0.002;

/// (material, picture, tint, roughness (0 = the picture's own), metal, look)
pub type Def = (&'static str, &'static str, u32, f32, f32, Look);

pub const DEFS: [Def; 83] = [
    ("concrete", "concrete", 0xffffff, 0.0, 0.0, Look::Solid),
    ("concrete_dark", "concrete", 0xb0b0b0, 0.0, 0.0, Look::Solid),
    ("steel", "metal_plain", 0xf2f4f6, 0.0, 0.55, Look::Solid),
    ("paint_white", "metal_plain", 0xffffff, 0.45, 0.0, Look::Solid),
    ("paint_red", "metal_plain", 0xc83a34, 0.45, 0.0, Look::Solid),
    ("paint_blue", "metal_plain", 0x3d6cb4, 0.45, 0.0, Look::Solid),
    ("paint_yellow", "metal_plain", 0xf0c038, 0.45, 0.0, Look::Solid),
    ("paint_orange", "metal_plain", 0xf08034, 0.45, 0.0, Look::Solid),
    ("paint_green", "metal_plain", 0x3a7a50, 0.45, 0.0, Look::Solid),
    ("paint_black", "metal_plain", 0x38393c, 0.5, 0.0, Look::Solid),
    ("seat_blue", "metal_plain", 0x3c68b0, 0.55, 0.0, Look::Solid),
    ("seat_red", "metal_plain", 0xc0423c, 0.55, 0.0, Look::Solid),
    ("seat_white", "metal_plain", 0xeceff0, 0.55, 0.0, Look::Solid),
    ("seat_black", "metal_plain", 0x3a3a3c, 0.6, 0.0, Look::Solid),
    ("cone", "metal_plain", 0xf06a28, 0.6, 0.0, Look::Solid),
    ("sheet_grey", "metal_sheet", 0xd8dcde, 0.0, 0.2, Look::Solid),
    ("sheet_red", "metal_sheet", 0xb0483e, 0.0, 0.0, Look::Solid),
    ("sheet_blue", "metal_sheet", 0x7d98b4, 0.0, 0.0, Look::Solid),
    ("plaster_white", "plaster", 0xffffff, 0.0, 0.0, Look::Solid),
    ("plaster_cream", "plaster", 0xf6ead0, 0.0, 0.0, Look::Solid),
    ("plaster_ochre", "plaster", 0xe6c088, 0.0, 0.0, Look::Solid),
    ("facade_white", "facade", 0xffffff, 0.0, 0.0, Look::Solid),
    ("facade_cream", "facade", 0xf6ead0, 0.0, 0.0, Look::Solid),
    ("facade_ochre", "facade", 0xe6c088, 0.0, 0.0, Look::Solid),
    ("plaster_rose", "plaster", 0xdca48e, 0.0, 0.0, Look::Solid),
    ("plaster_grey", "plaster", 0xc6ccd0, 0.0, 0.0, Look::Solid),
    ("plaster_green", "plaster", 0xc3ccae, 0.0, 0.0, Look::Solid),
    ("facade_rose", "facade", 0xdca48e, 0.0, 0.0, Look::Solid),
    ("facade_grey", "facade", 0xc6ccd0, 0.0, 0.0, Look::Solid),
    ("facade_green", "facade", 0xc3ccae, 0.0, 0.0, Look::Solid),
    ("front_white", "front", 0xffffff, 0.0, 0.0, Look::Solid),
    ("front_sand", "front", 0xe9d9ba, 0.0, 0.0, Look::Solid),
    ("front_brick", "front", 0xb98672, 0.0, 0.0, Look::Solid),
    ("front_grey", "front", 0xb9bfc4, 0.0, 0.0, Look::Solid),
    ("front_dark", "front", 0x8b9299, 0.0, 0.0, Look::Solid),
    ("roof_brown", "roof_tiles", 0xb49684, 0.0, 0.0, Look::Solid),
    ("sheet_green", "metal_sheet", 0x88ab9c, 0.0, 0.0, Look::Solid),
    ("tarp_white", "plaster", 0xffffff, 0.7, 0.0, Look::Cut),
    ("tarp_red", "plaster", 0xc84038, 0.7, 0.0, Look::Cut),
    ("brick", "brick", 0xffffff, 0.0, 0.0, Look::Solid),
    ("roof_tiles", "roof_tiles", 0xffffff, 0.0, 0.0, Look::Solid),
    ("roof_dark", "roof_tiles", 0x8e8a8c, 0.0, 0.0, Look::Solid),
    ("wood", "wood", 0xffffff, 0.0, 0.0, Look::Solid),
    ("wood_dark", "wood", 0xa89888, 0.0, 0.0, Look::Solid),
    ("straw", "det_grass", 0xf2d488, 0.95, 0.0, Look::Solid),
    ("tyres", "tyres", 0xffffff, 0.0, 0.0, Look::Solid),
    ("kerb", "kerb", 0xffffff, 0.0, 0.0, Look::Solid),
    ("road_asphalt", "road_asphalt", 0xffffff, 0.85, 0.0, Look::Solid),
    ("stone", "stone", 0xfff0dc, 0.0, 0.0, Look::Solid),
    ("glass", "metal_plain", 0x2a3238, 0.06, 0.0, Look::Solid),
    ("signs", "signs", 0xffffff, 0.45, 0.0, Look::Cut),
    ("signs_back", "signs", 0x8a8d90, 0.5, 0.0, Look::Cut),
    ("boards", "boards", 0xffffff, 0.5, 0.0, Look::Solid),
    ("fence", "chain_link", 0xffffff, 0.5, 0.0, Look::Cut),
    ("bark", "bark", 0xe6d2ba, 0.95, 0.0, Look::Solid),
    // (as dark as the crowns of the game's own trees, which stand beside them)
    ("leaves_broad", "leaves_broad", 0xbcadbc, 0.75, 0.0, Look::Leaves),
    ("leaves_oak", "leaves_oak", 0xbcadbc, 0.75, 0.0, Look::Leaves),
    ("leaves_needle", "leaves_needle", 0xffffff, 0.8, 0.0, Look::Leaves),
    ("leaves_bush", "leaves_bush", 0xbcadbc, 0.75, 0.0, Look::Leaves),
    ("far_tree_oak", "far_tree_oak", 0xbcadbc, 0.8, 0.0, Look::Leaves),
    ("far_tree_beech", "far_tree_beech", 0xbcadbc, 0.8, 0.0, Look::Leaves),
    ("far_tree_poplar", "far_tree_poplar", 0xbcadbc, 0.8, 0.0, Look::Leaves),
    ("far_tree_small", "far_tree_small", 0xbcadbc, 0.8, 0.0, Look::Leaves),
    ("far_tree_pine", "far_tree_pine", 0xffffff, 0.8, 0.0, Look::Leaves),
    ("far_tree_spruce", "far_tree_spruce", 0xffffff, 0.8, 0.0, Look::Leaves),
    ("glow_white", "metal_plain", 0xfff8ec, 0.5, 0.0, Look::Glow(2.0)),
    ("glow_warm", "metal_plain", 0xffd8a0, 0.5, 0.0, Look::Glow(3.0)),
    ("glow_red", "metal_plain", 0xff3020, 0.5, 0.0, Look::Glow(1.5)),
    ("asset_colour", "metal_plain", 0xffffff, 0.6, 0.0, Look::Solid),
    ("ground_soil", "det_soil", 0x9a7c5c, 0.95, 0.0, Look::Solid),
    ("cobbles", "road_cobbles", 0xffffff, 0.0, 0.0, Look::Solid),
    ("road_concrete", "road_concrete", 0xffffff, 0.0, 0.0, Look::Solid),
    ("facade_white_lit", "facade", 0xffffff, 0.0, 0.0, Look::Lit(LAMPLIGHT)),
    ("facade_cream_lit", "facade", 0xf6ead0, 0.0, 0.0, Look::Lit(LAMPLIGHT)),
    ("facade_ochre_lit", "facade", 0xe6c088, 0.0, 0.0, Look::Lit(LAMPLIGHT)),
    ("facade_rose_lit", "facade", 0xdca48e, 0.0, 0.0, Look::Lit(LAMPLIGHT)),
    ("facade_grey_lit", "facade", 0xc6ccd0, 0.0, 0.0, Look::Lit(LAMPLIGHT)),
    ("facade_green_lit", "facade", 0xc3ccae, 0.0, 0.0, Look::Lit(LAMPLIGHT)),
    ("front_white_lit", "front", 0xffffff, 0.0, 0.0, Look::Lit(LAMPLIGHT)),
    ("front_sand_lit", "front", 0xe9d9ba, 0.0, 0.0, Look::Lit(LAMPLIGHT)),
    ("front_brick_lit", "front", 0xb98672, 0.0, 0.0, Look::Lit(LAMPLIGHT)),
    ("front_grey_lit", "front", 0xb9bfc4, 0.0, 0.0, Look::Lit(LAMPLIGHT)),
    ("front_dark_lit", "front", 0x8b9299, 0.0, 0.0, Look::Lit(LAMPLIGHT)),
];

/// A front's material with the light on.
pub fn lit(name: &str) -> Option<&'static str> {
    DEFS.iter().find(|d| matches!(d.5, Look::Lit(_)) && d.0.strip_suffix("_lit") == Some(name)).map(|d| d.0)
}

pub fn get(name: &str) -> Option<&'static Def> {
    DEFS.iter().find(|d| d.0 == name)
}
#[cfg(test)]
pub fn known(name: &str) -> bool {
    get(name).is_some()
}
pub fn tint(d: &Def) -> C3 {
    rgb(d.2)
}

/// About the colour a picture shows (sRGB), for the editor.
fn picture_colour(p: &str) -> [u8; 3] {
    match p {
        "concrete" | "road_concrete" => [156, 153, 146],
        "metal_plain" => [178, 181, 182],
        "metal_sheet" => [184, 186, 186],
        "plaster" => [192, 187, 175],
        "facade" => [150, 146, 136],
        "front" => [128, 130, 129],
        "brick" => [136, 78, 58],
        "roof_tiles" => [140, 70, 50],
        "wood" => [118, 96, 72],
        "tyres" => [44, 44, 45],
        "kerb" => [150, 100, 96],
        "road_asphalt" => [70, 71, 74],
        "stone" | "road_cobbles" => [130, 126, 116],
        "signs" => [190, 120, 118],
        "boards" => [120, 90, 86],
        "chain_link" => [150, 154, 154],
        "bark" => [88, 76, 62],
        "det_grass" | "det_soil" => [168, 166, 150],
        _ => [84, 104, 52],
    }
}

/// The colour of a material in the editor.
pub fn preview(name: &str) -> [u8; 3] {
    let Some(d) = get(name) else { return [200, 0, 200] };
    let (c, t) = (picture_colour(d.1), rgb(d.2));
    [0, 1, 2].map(|k| crate::track::textures::srgb((crate::track::textures::lin(c[k]) * t[k]).min(1.0)))
}
