use eframe::egui::{Align2, Color32, Id, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};

use crate::theme::{self, TEXT, TEXT_2, alpha, mix, white};

fn fade(ui: &Ui, response: &Response, name: &str, on: bool) -> f32 {
    ui.ctx().animate_bool_with_time(response.id.with(name), on, 0.14)
}

pub fn focus_ring(ui: &Ui, response: &Response, rect: Rect, radius: f32) {
    if response.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), radius + 2.0, Stroke::new(1.5, white(0.7)), StrokeKind::Outside);
    }
}

/// Botón cuadrado con icono. `label` se muestra al pasar el ratón y lo leen los lectores de pantalla.
pub fn icon_button(ui: &mut Ui, icon: &str, label: &str, enabled: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), sense);
    paint_icon_button(ui, rect, &response, icon, enabled, white(0.10));
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    response.on_hover_text(label)
}

pub fn paint_icon_button(ui: &Ui, rect: Rect, response: &Response, icon: &str, enabled: bool, hover_fill: Color32) {
    let hover = fade(ui, response, "hover", enabled && response.hovered());
    let press = fade(ui, response, "press", response.is_pointer_button_down_on());
    ui.painter().rect_filled(rect, 8.0, alpha(hover_fill, hover));
    let color = if enabled { mix(TEXT_2, TEXT, hover) } else { white(0.20) };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, theme::icons(16.0 - press), color);
    focus_ring(ui, response, rect, 8.0);
}

pub fn text_button(ui: &mut Ui, icon: &str, label: &str) -> Response {
    text_button_if(ui, icon, label, true)
}

pub fn text_button_if(ui: &mut Ui, icon: &str, label: &str, enabled: bool) -> Response {
    let ink = if enabled { TEXT } else { white(0.35) };
    label_button(ui, icon, label, enabled, |hover| (white(if enabled { 0.08 + 0.06 * hover } else { 0.05 }), ink))
}

/// La acción principal de la pantalla.
pub fn primary_button(ui: &mut Ui, icon: &str, label: &str, enabled: bool) -> Response {
    let ink = if enabled { theme::BASE } else { white(0.35) };
    label_button(ui, icon, label, enabled, |hover| (if enabled { white(0.92 + 0.08 * hover) } else { white(0.07) }, ink))
}

fn label_button(ui: &mut Ui, icon: &str, label: &str, enabled: bool, colors: impl Fn(f32) -> (Color32, Color32)) -> Response {
    let width = ui.painter().layout_no_wrap(label.into(), theme::medium(12.5), TEXT).size().x;
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(width + 42.0, 30.0), sense);
    let (fill, ink) = colors(fade(ui, &response, "hover", enabled && response.hovered()));
    let y = rect.center().y;
    ui.painter().rect_filled(rect, 8.0, fill);
    ui.painter().text(pos2(rect.left() + 18.0, y), Align2::CENTER_CENTER, icon, theme::icons(14.0), ink);
    ui.painter().text(pos2(rect.left() + 31.0, y), Align2::LEFT_CENTER, label, theme::medium(12.5), ink);
    focus_ring(ui, &response, rect, 8.0);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    response
}

pub fn switch(ui: &mut Ui, on: &mut bool, label: &str, accent: Color32) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(34.0, 20.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time_and_easing(response.id, *on, 0.2, |t| 1.0 - (1.0 - t).powi(3));
    ui.painter().rect_filled(rect, 10.0, mix(Color32::from_rgb(66, 66, 76), accent, t));
    let x = rect.left() + 10.0 + t * 14.0;
    ui.painter().circle_filled(pos2(x, rect.center().y), 8.0, Color32::WHITE);
    focus_ring(ui, &response, rect, 10.0);
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, label));
    response
}

/// Opciones excluyentes en una misma barra. Devuelve `true` si cambia la elegida.
pub fn segmented(ui: &mut Ui, name: &str, options: &[&str], selected: &mut usize) -> bool {
    let widest = |text: &&str| ui.painter().layout_no_wrap((*text).into(), theme::medium(12.5), TEXT).size().x + 20.0;
    let width = options.iter().map(widest).fold(58.0, f32::max);
    let (bar, _) = ui.allocate_exact_size(vec2(width * options.len() as f32 + 6.0, 32.0), Sense::hover());
    ui.painter().rect_filled(bar, 10.0, Color32::from_black_alpha(70));
    let before = *selected;
    let slide = ui.ctx().animate_value_with_time(Id::unique(("segmented", name)), before as f32, 0.16);
    let cell = |i: f32| Rect::from_min_size(bar.min + vec2(3.0 + i * width, 3.0), vec2(width, 26.0));
    ui.painter().rect_filled(cell(slide), 8.0, white(0.16));
    for (i, label) in options.iter().enumerate() {
        let rect = cell(i as f32);
        let response = ui.interact(rect, Id::unique(("segment", name, i)), Sense::click());
        if response.clicked() {
            *selected = i;
        }
        let ink = mix(TEXT_2, TEXT, fade(ui, &response, "ink", i == before || response.hovered()));
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, *label, theme::medium(12.5), ink);
        focus_ring(ui, &response, rect, 8.0);
        response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, i == before, format!("{name} {label}")));
    }
    *selected != before
}
