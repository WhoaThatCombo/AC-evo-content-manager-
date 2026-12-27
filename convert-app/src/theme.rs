//! Colores, letras e iconos. Estilo grafito, el mismo de Solera.

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke};

pub const TEXT: Color32 = Color32::from_rgb(244, 244, 247);
pub const TEXT_2: Color32 = Color32::from_rgb(172, 172, 182);
pub const TEXT_3: Color32 = Color32::from_rgb(134, 134, 146);
pub const BASE: Color32 = Color32::from_rgb(15, 15, 18);
pub const BACK: Color32 = Color32::from_rgb(27, 27, 29);
pub const SIDE: Color32 = Color32::from_rgb(21, 21, 23);
pub const WARN: Color32 = Color32::from_rgb(255, 190, 92);
pub const DANGER: Color32 = Color32::from_rgb(255, 107, 107);
pub const OK: Color32 = Color32::from_rgb(98, 214, 140);

pub mod icon {
    pub const CAR: &str = "\u{e1d5}";
    pub const TRACK: &str = "\u{e53e}";
    pub const SETTINGS: &str = "\u{e154}";
    pub const REFRESH: &str = "\u{e145}";
    pub const PLUS: &str = "\u{e13d}";
    pub const CHECK: &str = "\u{e06c}";
    pub const SEARCH: &str = "\u{e151}";
    pub const LOCK: &str = "\u{e10b}";
    pub const ALERT: &str = "\u{e193}";
    pub const FOLDER: &str = "\u{e0d7}";
    pub const TRASH: &str = "\u{e18d}";
    pub const COPY: &str = "\u{e09e}";
    pub const SEAT: &str = "\u{e2c0}";
    pub const LOG: &str = "\u{e0cc}";
    pub const RETRY: &str = "\u{e148}";
    pub const CONVERT: &str = "\u{e146}";
    pub const STOP: &str = "\u{e167}";
    pub const MINIMIZE: &str = "\u{e11c}";
    pub const MAXIMIZE: &str = "\u{e167}";
    pub const CLOSE: &str = "\u{e1b2}";
}

/// Blanco translúcido, para superficies sobre el fondo animado.
pub fn white(alpha: f32) -> Color32 {
    Color32::from_white_alpha((alpha * 255.0) as u8)
}

pub fn alpha(color: Color32, alpha: f32) -> Color32 {
    color.gamma_multiply(alpha)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn icons(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::empty();
    let files: [(&str, &'static [u8]); 4] = [
        ("regular", include_bytes!("../assets/fonts/Inter-Regular.ttf")),
        ("medium", include_bytes!("../assets/fonts/Inter-Medium.ttf")),
        ("semibold", include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
        ("icons", include_bytes!("../assets/fonts/lucide.ttf")),
    ];
    for (name, bytes) in files {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
        fonts.families.insert(FontFamily::Name(name.into()), vec![name.into()]);
    }
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts.families.insert(family, vec!["regular".into()]);
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.interaction.selectable_labels = false;
        style.interaction.tooltip_delay = 0.35;
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        let v = &mut style.visuals;
        v.override_text_color = Some(TEXT);
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = Color32::from_rgb(38, 38, 44);
        v.window_stroke = Stroke::new(1.0, white(0.08));
        v.menu_corner_radius = CornerRadius::same(9);
        v.window_corner_radius = CornerRadius::same(14);
        v.selection.bg_fill = white(0.22);
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.text_edit_bg_color = Some(Color32::TRANSPARENT);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.bg_fill = Color32::TRANSPARENT;
            w.weak_bg_fill = Color32::TRANSPARENT;
            w.bg_stroke = Stroke::NONE;
            w.corner_radius = CornerRadius::same(6);
            w.expansion = 0.0;
        }
        v.widgets.hovered.weak_bg_fill = white(0.08);
        v.widgets.active.weak_bg_fill = white(0.12);
    });
}
