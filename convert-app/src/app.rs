use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

use ac_a_evo::engine::{Engine, Item, Snapshot, State, Want};
use ac_a_evo::install::{self, Owner};
use ac_a_evo::library::{self, Car};
use ac_a_evo::runner::Runner;
use ac_a_evo::store::{self, Settings};
use ac_a_evo::system::{self, Places};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, Context, FontId, Frame, Layout, Margin, Modal, Rect, RichText, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, Ui, UiBuilder, ViewportCommand,
};

use crate::pictures::Pictures;
use crate::theme::{self, alpha, icon, white, BASE, DANGER, OK, TEXT, TEXT_2, TEXT_3, WARN};
use crate::widgets::{focus_ring, icon_button, primary_button, segmented, switch, text_button, text_button_if};
use crate::window::{self, TITLEBAR};

const SIDEBAR: f32 = 176.0;
const QUEUE: f32 = 300.0;
const MARGIN: f32 = 24.0;
const GAP: f32 = 12.0;
const SAY_FOR: f64 = 6.0;
const ACCENT: Color32 = Color32::from_rgb(168, 168, 182);

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Cars,
    Tracks,
    Settings,
}

/// Lo que tapa la ventana hasta que se responde.
enum Dialog {
    /// Coches cuyo identificador ya usa otro mod, y todo lo que se iba a añadir.
    Replace(Vec<String>, Vec<Want>),
    Remove(Box<Car>),
    /// Cerrar con coches por convertir.
    Quit(usize),
    Text { title: String, text: String },
}

type Scan = Result<Vec<Car>, String>;

pub struct Window {
    data: PathBuf,
    settings: Settings,
    places: Places,
    engine: Engine,
    snap: Snapshot,
    pictures: Pictures,
    page: Page,
    cars: Scan,
    scan: Option<Receiver<Scan>>,
    report: Option<(String, Receiver<String>)>,
    /// Los cambios de la cola que ya se reflejan en la lista.
    seen: u64,
    filter: usize,
    search: String,
    picked: HashSet<String>,
    dialog: Option<Dialog>,
    quitting: bool,
    toasts: Vec<(String, Color32, f64)>,
}

fn label(ui: &mut Ui, text: impl Into<String>, font: FontId, color: Color32) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(text.into()).font(font).color(color)).wrap())
}

fn line(ui: &mut Ui, text: impl Into<String>, font: FontId, color: Color32) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(text.into()).font(font).color(color)).truncate())
}

fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let frame = Frame::new().fill(Color32::from_black_alpha(72)).stroke(Stroke::new(1.0, white(0.055))).corner_radius(16);
    let show = |ui: &mut Ui| {
        ui.set_width(ui.available_width());
        add(ui)
    };
    frame.inner_margin(Margin::symmetric(18, 16)).show(ui, show).inner
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

fn time(secs: f64) -> String {
    match secs.round() as u64 {
        s @ 0..=89 => format!("{s} s"),
        s @ 90..=5399 => format!("{} min", (s + 30) / 60),
        s => format!("{:.1} h", s as f64 / 3600.0),
    }
}

fn elapsed(item: &Item) -> f64 {
    item.started.map_or(0.0, |t| t.elapsed().as_secs_f64())
}

/// El conversor no dice por dónde va: es una estimación por tiempo, y nunca llega al final sola.
fn progress(item: &Item) -> f32 {
    match item.state {
        State::Converting | State::Preparing => (elapsed(item) / item.guess.max(1.0)).min(0.94) as f32,
        State::Checking | State::Installing => 0.97,
        _ => 0.0,
    }
}

fn status(item: &Item) -> (String, Color32) {
    match item.state {
        State::Waiting => ("En espera".into(), TEXT_3),
        State::Preparing => ("Preparando desde tu juego, solo la primera vez".into(), TEXT_2),
        State::Converting => (format!("Convirtiendo · {}", time(elapsed(item))), TEXT_2),
        State::Checking => ("Comprobando".into(), TEXT_2),
        State::Installing => ("Instalando".into(), TEXT_2),
        State::Built => ("Listo. Se instala cuando cierres el juego".into(), WARN),
        State::Done if item.interior == Some(0) => ("En el juego, pero SIN interior".into(), WARN),
        State::Done if !item.warnings.is_empty() => (item.warnings.join(". "), WARN),
        State::Done => (format!("En el juego · {}", time(item.secs)), OK),
        State::Failed => (item.error.clone(), DANGER),
        State::Stopped => ("Parado".into(), TEXT_3),
    }
}

impl Window {
    pub fn new(cc: &eframe::CreationContext<'_>, data: PathBuf) -> Self {
        theme::install(&cc.egui_ctx);
        window::round_corners(cc);
        let ctx = cc.egui_ctx.clone();
        let settings = store::settings(&data);
        let mut window = Self {
            places: Places::find(&settings, &data),
            settings,
            engine: Engine::spawn(&data, move || ctx.request_repaint()),
            data,
            snap: Snapshot::default(),
            pictures: Pictures::new(&cc.egui_ctx),
            page: Page::Cars,
            cars: Ok(Vec::new()),
            scan: None,
            report: None,
            seen: 0,
            filter: 0,
            search: String::new(),
            picked: HashSet::new(),
            dialog: None,
            quitting: false,
            toasts: Vec::new(),
        };
        window.reload(&cc.egui_ctx);
        window
    }

    fn runner(&self) -> Runner {
        // Solo para probar la interfaz sin los juegos: la versión publicada no lo mira.
        let other = if cfg!(debug_assertions) { std::env::var_os("AC_A_EVO_PRUEBA").map(PathBuf::from) } else { None };
        let exe = other.or_else(|| std::env::current_exe().ok()).unwrap_or_default();
        Runner { exe, places: self.places.clone() }
    }

    /// Vuelve a mirar dónde están los juegos y qué coches hay.
    fn reload(&mut self, ctx: &Context) {
        self.places = Places::find(&self.settings, &self.data);
        let runner = self.runner();
        self.engine.configure(runner.clone(), self.settings.upscale);
        let (send, receive) = channel();
        let (extra, ctx) = (self.settings.extra.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = send.send(library::scan(&runner, &extra));
            ctx.request_repaint();
        });
        self.scan = Some(receive);
    }

    fn change(&mut self, ctx: &Context, settings: Settings) {
        let rescan = Settings { upscale: settings.upscale, ..self.settings.clone() } != settings;
        self.settings = settings;
        if let Err(e) = store::save_settings(&self.data, &self.settings) {
            self.toast(ctx, format!("No pude guardar los ajustes: {e}"), DANGER);
        }
        if rescan {
            self.reload(ctx);
        } else {
            self.engine.configure(self.runner(), self.settings.upscale);
        }
    }

    fn toast(&mut self, ctx: &Context, text: impl Into<String>, color: Color32) {
        self.toasts.push((text.into(), color, ctx.input(|i| i.time)));
    }

    fn add_folder(&mut self, ctx: &Context, dir: PathBuf) {
        let found = library::cars_in(&dir).len();
        if found == 0 {
            self.toast(ctx, "Ahí no hay coches de Assetto Corsa. Si es un .zip, descomprímelo antes", WARN);
        } else if self.settings.extra.contains(&dir) {
            self.toast(ctx, "Esa carpeta ya estaba añadida", ACCENT);
        } else {
            let mut settings = self.settings.clone();
            settings.extra.push(dir);
            self.change(ctx, settings);
            self.toast(ctx, plural(found, "coche añadido", "coches añadidos"), OK);
        }
    }

    fn item(&self, folder: &str) -> Option<&Item> {
        self.snap.items.iter().find(|i| i.want.folder == folder)
    }

    fn queued(&self, folder: &str) -> bool {
        self.item(folder).is_some_and(|i| !i.state.ended())
    }

    fn enqueue(&mut self, ctx: &Context, folders: &HashSet<String>) {
        let cars: Vec<Car> = self.cars.iter().flatten().filter(|c| folders.contains(&c.folder)).cloned().collect();
        let others: Vec<String> = cars.iter().filter(|c| c.owner == Owner::Other).map(|c| c.name.clone()).collect();
        let want = |c: Car| Want { folder: c.folder, name: c.name, dir: c.dir, id: c.id };
        let wanted: Vec<Want> = cars.into_iter().map(want).collect();
        if others.is_empty() {
            self.send(ctx, wanted);
        } else {
            self.dialog = Some(Dialog::Replace(others, wanted));
        }
    }

    fn send(&mut self, ctx: &Context, wanted: Vec<Want>) {
        let asked = wanted.len();
        let added = self.engine.add(wanted);
        if added < asked {
            self.toast(ctx, format!("{} ya en la cola o con el mismo identificador que otro", asked - added), WARN);
        }
        self.picked.clear();
    }

    fn sidebar(&mut self, ui: &mut Ui, area: Rect) {
        ui.painter().rect_filled(area, 0.0, theme::SIDE);
        ui.painter().vline(area.right(), area.y_range(), Stroke::new(1.0, white(0.05)));
        ui.painter().text(area.min + vec2(18.0, 22.0), Align2::LEFT_CENTER, "AC a EVO", theme::semibold(14.0), TEXT);
        let mut top = area.top() + TITLEBAR + 6.0;
        let pages = [
            (Page::Cars, icon::CAR, "Coches"),
            (Page::Tracks, icon::TRACK, "Circuitos"),
            (Page::Settings, icon::SETTINGS, "Ajustes"),
        ];
        for (page, glyph, name) in pages {
            let rect = Rect::from_min_size(pos2(area.left() + 8.0, top), vec2(area.width() - 16.0, 34.0));
            let response = ui.interact(rect, egui::Id::unique(("página", name)), Sense::click());
            let on = self.page == page;
            let fill = if on { 0.12 } else if response.hovered() { 0.05 } else { 0.0 };
            ui.painter().rect_filled(rect, 9.0, white(fill));
            let ink = if on { TEXT } else { TEXT_2 };
            ui.painter().text(rect.left_center() + vec2(18.0, 0.0), Align2::CENTER_CENTER, glyph, theme::icons(15.0), ink);
            ui.painter().text(rect.left_center() + vec2(38.0, 0.0), Align2::LEFT_CENTER, name, theme::medium(13.5), ink);
            if page == Page::Tracks {
                ui.painter().text(rect.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER, "pronto", theme::regular(11.0), TEXT_3);
            }
            focus_ring(ui, &response, rect, 9.0);
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
            if response.clicked() {
                self.page = page;
            }
            top += 38.0;
        }
        let foot = Rect::from_min_max(pos2(area.left() + 18.0, area.bottom() - 62.0), area.max - vec2(12.0, 12.0));
        for (n, (name, found)) in
            [("Assetto Corsa", self.places.cars.is_some()), ("Assetto Corsa EVO", self.places.content.is_some())].into_iter().enumerate()
        {
            let y = foot.top() + 12.0 + n as f32 * 22.0;
            ui.painter().circle_filled(pos2(foot.left() + 3.0, y), 3.0, if found { OK } else { DANGER });
            ui.painter().text(pos2(foot.left() + 14.0, y), Align2::LEFT_CENTER, name, theme::regular(11.5), TEXT_3);
        }
    }

    fn header(ui: &mut Ui, title: &str, subtitle: &str, right: impl FnOnce(&mut Ui)) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(RichText::new(title).font(theme::semibold(26.0)));
                ui.label(RichText::new(subtitle).font(theme::regular(13.0)).color(TEXT_2));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), right);
        });
        ui.add_space(8.0);
    }

    fn cars(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let all = match &self.cars {
            Ok(cars) => cars.clone(),
            Err(_) => Vec::new(),
        };
        let words = self.search.to_lowercase();
        let shown: Vec<&Car> = all
            .iter()
            .filter(|c| match self.filter {
                1 => c.owner != Owner::Same,
                2 => c.owner == Owner::Same,
                _ => true,
            })
            .filter(|c| words.split_whitespace().all(|w| format!("{} {} {}", c.brand, c.name, c.folder).to_lowercase().contains(w)))
            .collect();
        let in_game = all.iter().filter(|c| c.owner == Owner::Same).count();
        let subtitle = match self.scan {
            Some(_) if all.is_empty() => "Buscando tus coches…".to_owned(),
            _ => format!("{} · {in_game} en EVO", plural(all.len(), "coche", "coches")),
        };
        let free: Vec<&&Car> = shown.iter().filter(|c| !c.locked && !self.queued(&c.folder)).collect();
        let whole = !free.is_empty() && free.iter().all(|c| self.picked.contains(&c.folder));
        let (mut go, mut every, mut add, mut refresh) = (false, false, false, false);
        Self::header(ui, "Coches", &subtitle, |ui| {
            let n = self.picked.len();
            let text = if n == 0 { "Convertir".to_owned() } else { format!("Convertir {n}") };
            go = primary_button(ui, icon::CONVERT, &text, n > 0 && self.places.content.is_some()).clicked();
            let text = if whole { "Quitar selección" } else { "Elegir todos" };
            every = text_button_if(ui, icon::CHECK, text, !free.is_empty()).clicked();
        });
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(220.0, 32.0), Sense::hover());
            ui.painter().rect_filled(rect, 10.0, Color32::from_black_alpha(70));
            ui.painter().text(rect.left_center() + vec2(16.0, 0.0), Align2::CENTER_CENTER, icon::SEARCH, theme::icons(13.0), TEXT_3);
            let inner = Rect::from_min_max(rect.min + vec2(28.0, 7.0), rect.max - vec2(8.0, 5.0));
            let hint = RichText::new("Buscar").color(TEXT_3);
            let edit = TextEdit::singleline(&mut self.search).frame(Frame::NONE).hint_text(hint).font(theme::regular(13.0));
            ui.put(inner, edit.desired_width(inner.width()));
            segmented(ui, "filtro", &["Todos", "Sin convertir", "En EVO"], &mut self.filter);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                refresh = icon_button(ui, icon::REFRESH, "Volver a buscar", self.scan.is_none()).clicked();
                add = icon_button(ui, icon::PLUS, "Añadir una carpeta con coches", true).clicked();
            });
        });
        ui.add_space(4.0);
        if go {
            let picked = self.picked.clone();
            self.enqueue(&ctx, &picked);
        }
        if every && whole {
            self.picked.clear();
        } else if every {
            self.picked.extend(free.iter().map(|c| c.folder.clone()));
        }
        if refresh {
            self.reload(&ctx);
        }
        if add {
            if let Some(dir) = rfd::FileDialog::new().set_title("Carpeta con coches de Assetto Corsa").pick_folder() {
                self.add_folder(&ctx, dir);
            }
        }
        if shown.is_empty() {
            self.nothing(ui, all.is_empty());
            return;
        }
        let width = ui.available_width() - 10.0;
        let columns = ((width + GAP) / (190.0 + GAP)).floor().max(1.0);
        let cell = vec2((width - GAP * (columns - 1.0)) / columns, 0.0);
        let cell = vec2(cell.x, (cell.x * 0.5625 + 54.0).round());
        let rows = shown.len().div_ceil(columns as usize);
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        ScrollArea::vertical().id_salt("coches").auto_shrink(false).show_rows(ui, cell.y, rows, |ui, range| {
            for row in range {
                ui.horizontal(|ui| {
                    for car in shown.iter().skip(row * columns as usize).take(columns as usize) {
                        self.car(ui, car, cell);
                    }
                });
            }
        });
    }

    fn nothing(&mut self, ui: &mut Ui, empty: bool) {
        if self.scan.is_some() {
            return;
        }
        let (title, text) = match &self.cars {
            Err(e) => ("No pude preparar la lista", e.clone()),
            _ if !empty => ("Ninguno coincide", "Cambia la búsqueda o el filtro.".to_owned()),
            _ if self.places.cars.is_none() => {
                ("No encuentro Assetto Corsa", "Elige su carpeta en Ajustes, o arrastra aquí una carpeta con coches.".to_owned())
            }
            _ => ("No hay coches", "Arrastra aquí una carpeta con coches de Assetto Corsa.".to_owned()),
        };
        card(ui, |ui| {
            label(ui, title, theme::medium(14.0), TEXT);
            label(ui, text, theme::regular(13.0), TEXT_2);
        });
    }

    fn car(&mut self, ui: &mut Ui, car: &Car, size: egui::Vec2) {
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let queued = self.queued(&car.folder);
        let picked = self.picked.contains(&car.folder);
        let hover = ui.ctx().animate_bool_with_time(response.id, response.hovered() && !car.locked, 0.14);
        let paint = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        paint.rect_filled(rect, 12.0, Color32::from_black_alpha(72));
        let photo = Rect::from_min_size(rect.min, vec2(rect.width(), rect.height() - 54.0));
        let top = egui::CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 };
        paint.rect_filled(photo, top, white(0.03));
        let faint = if car.locked { 0.35 } else { 1.0 };
        match car.preview.as_deref().and_then(|p| self.pictures.get(p)) {
            Some(texture) => {
                // Recorta la foto para llenar el hueco sin deformarla.
                let (have, need) = (texture.resolution_vec2(), photo.size());
                let scale = (need.x / have.x).max(need.y / have.y);
                let part = need / (have * scale);
                let uv = Rect::from_center_size(pos2(0.5, 0.5), part);
                let mut shape = egui::epaint::RectShape::filled(photo, top, Color32::WHITE.gamma_multiply(faint));
                shape.brush = Some(std::sync::Arc::new(egui::epaint::Brush { fill_texture_id: texture.id(), uv }));
                paint.add(shape);
            }
            None => {
                paint.text(photo.center(), Align2::CENTER_CENTER, icon::CAR, theme::icons(26.0), white(0.14));
            }
        }
        let edge = if picked { TEXT } else { white(0.055 + 0.12 * hover) };
        paint.rect_stroke(rect, 12.0, Stroke::new(if picked { 2.0 } else { 1.0 }, edge), StrokeKind::Inside);
        let text = |y: f32, text: &str, font: FontId, ink: Color32| {
            let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, ink);
            job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 24.0);
            paint.galley(pos2(rect.left() + 12.0, photo.bottom() + y), paint.layout_job(job), ink);
        };
        text(9.0, &car.name, theme::medium(13.0), alpha(TEXT, faint.max(0.5)));
        let detail: Vec<&str> = [car.brand.as_str(), car.detail.as_str()].into_iter().filter(|t| !t.is_empty()).collect();
        text(29.0, &detail.join(" · "), theme::regular(11.5), TEXT_3);
        let bare = self.engine.past(&car.folder).is_some_and(|p| p.interior == Some(0));
        let tag = match self.item(&car.folder).map(|i| i.state) {
            _ if car.locked => Some((icon::LOCK, "Protegido", TEXT_2)),
            Some(s) if s.running() => Some((icon::CONVERT, "Convirtiendo", TEXT)),
            Some(s) if !s.ended() => Some((icon::CHECK, "En la cola", TEXT)),
            Some(State::Failed) => Some((icon::ALERT, "Falló", DANGER)),
            _ if car.owner == Owner::Same && bare => Some((icon::SEAT, "Sin interior", WARN)),
            _ if car.owner == Owner::Same => Some((icon::CHECK, "En EVO", OK)),
            _ => None,
        };
        if let Some((glyph, name, ink)) = tag {
            let galley = paint.layout_no_wrap(name.to_owned(), theme::medium(11.0), ink);
            let pill = Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(galley.size().x + 30.0, 21.0));
            paint.rect_filled(pill, 10.5, Color32::from_black_alpha(190));
            paint.text(pill.left_center() + vec2(13.0, 0.0), Align2::CENTER_CENTER, glyph, theme::icons(10.5), ink);
            paint.galley(pos2(pill.left() + 22.0, pill.center().y - galley.size().y / 2.0), galley, ink);
        }
        if picked {
            let at = pos2(rect.right() - 19.0, rect.top() + 19.0);
            paint.circle_filled(at, 10.0, TEXT);
            paint.text(at, Align2::CENTER_CENTER, icon::CHECK, theme::icons(12.0), BASE);
        }
        focus_ring(ui, &response, rect, 12.0);
        let able = !car.locked && !queued;
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, able, picked, &car.name));
        if response.clicked() && able && !self.picked.remove(&car.folder) {
            self.picked.insert(car.folder.clone());
        }
        response.context_menu(|ui| self.menu(ui, car));
        if car.locked {
            response.on_hover_text("Lo cifró su autor y el conversor no puede abrirlo. Hace falta una copia sin proteger");
        }
    }

    fn menu(&mut self, ui: &mut Ui, car: &Car) {
        ui.set_min_width(190.0);
        if !car.locked && ui.button("Revisar su interior").clicked() {
            let (send, receive) = channel();
            let (runner, dir, ctx) = (self.runner(), car.dir.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let text = match runner.ask(&["interior", &dir.to_string_lossy()]) {
                    Ok((0, text, _)) => text,
                    Ok((_, _, error)) => error,
                    Err(e) => e.to_string(),
                };
                let _ = send.send(text.trim().to_owned());
                ctx.request_repaint();
            });
            self.report = Some((car.name.clone(), receive));
        }
        if ui.button("Abrir su carpeta").clicked() {
            system::open_folder(&car.dir);
        }
        if car.owner == Owner::Same && !self.queued(&car.folder) && ui.button("Quitar de EVO…").clicked() {
            self.dialog = Some(Dialog::Remove(Box::new(car.clone())));
        }
    }

    fn queue(&mut self, ui: &mut Ui, area: Rect) {
        ui.painter().rect_filled(area, 0.0, theme::SIDE);
        ui.painter().vline(area.left(), area.y_range(), Stroke::new(1.0, white(0.05)));
        let inside = Rect::from_min_max(area.min + vec2(18.0, TITLEBAR + 6.0), area.max - vec2(12.0, 0.0));
        let items = self.snap.items.clone();
        ui.scope_builder(UiBuilder::new().max_rect(inside).layout(Layout::top_down(Align::Min)), |ui| {
            let open: Vec<&Item> = items.iter().filter(|i| !i.state.ended() && i.state != State::Built).collect();
            let left: f64 = open.iter().map(|i| (i.guess - elapsed(i)).max(5.0)).sum();
            let good = items.iter().filter(|i| i.state == State::Done).count();
            let bad = items.iter().filter(|i| i.state == State::Failed).count();
            let text = match (open.len(), bad) {
                (0, 0) => plural(good, "listo", "listos"),
                (0, _) => format!("{}, {}", plural(good, "listo", "listos"), plural(bad, "falló", "fallaron")),
                (n, _) => format!("{} · unos {}", if n == 1 { "Falta 1".into() } else { format!("Faltan {n}") }, time(left)),
            };
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    label(ui, "Cola", theme::semibold(17.0), TEXT);
                    label(ui, text, theme::regular(12.0), TEXT_2);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !open.is_empty() {
                        if text_button(ui, icon::STOP, "Parar todo").clicked() {
                            self.engine.stop_all();
                        }
                    } else if text_button(ui, icon::CHECK, "Vaciar").clicked() {
                        self.engine.clear();
                    }
                });
            });
            ui.add_space(6.0);
            ScrollArea::vertical().id_salt("cola").auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                for item in &items {
                    self.queue_item(ui, item);
                }
                ui.add_space(14.0);
            });
        });
    }

    fn queue_item(&mut self, ui: &mut Ui, item: &Item) {
        let frame = Frame::new().fill(white(0.035)).corner_radius(12).inner_margin(Margin { left: 12, right: 6, top: 9, bottom: 10 });
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.horizontal(|ui| {
                ui.set_height(28.0);
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let running = item.state.running();
                    let text = if running { "Parar este" } else { "Quitar de la cola" };
                    if icon_button(ui, if running { icon::STOP } else { icon::CLOSE }, text, item.state != State::Installing).clicked() {
                        self.engine.remove(item.n);
                    }
                    if matches!(item.state, State::Failed | State::Stopped) && icon_button(ui, icon::RETRY, "Probar otra vez", true).clicked() {
                        self.engine.retry(item.n);
                    }
                    if item.state != State::Waiting && icon_button(ui, icon::LOG, "Ver el registro", true).clicked() {
                        let text = item.log.lock().unwrap_or_else(|e| e.into_inner()).join("\n");
                        self.dialog = Some(Dialog::Text { title: item.want.name.clone(), text });
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| line(ui, &item.want.name, theme::medium(13.0), TEXT));
                });
            });
            let (text, ink) = status(item);
            label(ui, text, theme::regular(12.0), ink);
            if item.state.running() {
                ui.add_space(4.0);
                let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, 4.0), Sense::hover());
                ui.painter().rect_filled(bar, 2.0, white(0.10));
                let part = ui.ctx().animate_value_with_time(egui::Id::unique(("avance", item.n)), progress(item), 0.4);
                ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * part, 4.0)), 2.0, TEXT);
                ui.ctx().request_repaint_after_secs(0.25);
            }
        });
    }

    fn tracks(ui: &mut Ui) {
        Self::header(ui, "Circuitos", "Todavía no están en esta app", |_| {});
        card(ui, |ui| {
            label(ui, "Por ahora, conviértelos con ACECM", theme::medium(14.0), TEXT);
            let text = "Un coche es un archivo aparte en la carpeta de mods. Un circuito obliga a escribir dentro de \
                        content.kspkg, el archivo del propio juego. Antes de hacerlo aquí hace falta una copia completa y un botón \
                        para deshacerlo.";
            label(ui, text, theme::regular(13.0), TEXT_2);
        });
    }

    fn settings(&mut self, ui: &mut Ui) {
        Self::header(ui, "Ajustes", "Solo hace falta tocar algo si no se encontró un juego", |_| {});
        let mut new = self.settings.clone();
        let row = |ui: &mut Ui, title: &str, text: &str, ink: Color32, add: &mut dyn FnMut(&mut Ui)| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - 200.0).max(200.0));
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(RichText::new(title).font(theme::medium(13.5)));
                    label(ui, text, theme::regular(12.5), ink);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| add(ui));
            });
            ui.add_space(6.0);
        };
        let place = |ui: &mut Ui, title: &str, found: Option<String>, missing: &str, value: &mut PathBuf| {
            let ink = if found.is_some() { TEXT_3 } else { WARN };
            row(ui, title, &found.unwrap_or_else(|| missing.to_owned()), ink, &mut |ui| {
                if text_button(ui, icon::FOLDER, "Elegir").clicked() {
                    if let Some(dir) = rfd::FileDialog::new().set_title(title).pick_folder() {
                        *value = dir;
                    }
                }
                if !value.as_os_str().is_empty() && icon_button(ui, icon::RETRY, "Volver a la que diga Steam", true).clicked() {
                    *value = PathBuf::new();
                }
            });
        };
        let shown = |p: &Option<PathBuf>, up: usize| p.as_ref().and_then(|p| p.ancestors().nth(up)).map(|p| p.display().to_string());
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            card(ui, |ui| {
                let missing = "No lo encontré. Elige la carpeta que tiene content.kspkg";
                place(ui, "Assetto Corsa EVO", shown(&self.places.content, 1), missing, &mut new.evo);
                let missing = "No lo encontré. Elige la carpeta que tiene acs.exe";
                place(ui, "Assetto Corsa", shown(&self.places.cars, 2), missing, &mut new.ac);
                row(ui, "Los coches convertidos van a", &self.places.mods().display().to_string(), TEXT_3, &mut |ui| {
                    if text_button(ui, icon::FOLDER, "Abrir").clicked() {
                        system::open_folder(&self.places.mods());
                    }
                });
            });
            card(ui, |ui| {
                let text = "Afina las texturas por debajo del nivel de los coches de EVO. El mod pesa más y tarda algo más.";
                row(ui, "Mejorar texturas de baja resolución", text, TEXT_3, &mut |ui| {
                    switch(ui, &mut new.upscale, "Mejorar texturas de baja resolución", ACCENT);
                });
                let text = "Para coches que no están instalados en Assetto Corsa. También puedes arrastrarlas a la ventana.";
                row(ui, "Otras carpetas con coches", text, TEXT_3, &mut |ui| {
                    if text_button(ui, icon::PLUS, "Añadir").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder().filter(|d| !new.extra.contains(d)) {
                            new.extra.push(dir);
                        }
                    }
                });
                let mut gone = None;
                for (n, dir) in new.extra.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if icon_button(ui, icon::CLOSE, "Dejar de mirar esta carpeta (no se borra)", true).clicked() {
                            gone = Some(n);
                        }
                        line(ui, dir.display().to_string(), theme::regular(12.5), TEXT_2);
                    });
                }
                if let Some(n) = gone {
                    new.extra.remove(n);
                }
            });
            let text = concat!(
                "AC a EVO ",
                env!("CARGO_PKG_VERSION"),
                ". Usa el conversor de ACECM, de WhoaThatCombo y colaboradores (GPL-3.0-or-later). No se conecta a internet ni \
                 modifica los archivos de ninguno de los dos juegos: solo escribe en la carpeta de mods y reinicia las cámaras \
                 guardadas del coche convertido, con copia previa."
            );
            label(ui, text, theme::regular(12.0), TEXT_3);
            ui.add_space(20.0);
        });
        if new != self.settings {
            self.change(&ui.ctx().clone(), new);
        }
    }

    fn dialogs(&mut self, ctx: &Context) {
        let Some(dialog) = self.dialog.take() else { return };
        let mut keep = true;
        let mut wanted = None;
        let frame = Frame::new().fill(Color32::from_rgb(34, 34, 38)).stroke(Stroke::new(1.0, white(0.08))).corner_radius(16);
        let wide = if matches!(dialog, Dialog::Text { .. }) { 680.0 } else { 420.0 };
        let modal = Modal::new(egui::Id::unique("diálogo")).frame(frame.inner_margin(22)).show(ctx, |ui| {
            ui.set_width(wide);
            ui.spacing_mut().item_spacing.y = 10.0;
            let buttons = |ui: &mut Ui, glyph: &str, yes: &str| {
                ui.add_space(6.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let yes = primary_button(ui, glyph, yes, true).clicked();
                    (yes, text_button(ui, icon::CLOSE, "Cancelar").clicked())
                })
                .inner
            };
            match &dialog {
                Dialog::Replace(names, wants) => {
                    label(ui, "Ya hay otro mod con ese identificador", theme::semibold(17.0), TEXT);
                    let more = names.len().saturating_sub(6);
                    let mut list = names.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
                    if more > 0 {
                        list += &format!(" y {more} más");
                    }
                    let text = format!("{list}. Convertir reemplaza el que está en la carpeta de mods, y no se guarda copia.");
                    label(ui, text, theme::regular(13.0), TEXT_2);
                    let (yes, no) = buttons(ui, icon::CONVERT, "Reemplazar");
                    if yes {
                        wanted = Some(wants.clone());
                    }
                    keep = !yes && !no;
                }
                Dialog::Remove(car) => {
                    label(ui, format!("¿Quitar {} de EVO?", car.name), theme::semibold(17.0), TEXT);
                    let text = "Se borra el mod convertido. El coche original de Assetto Corsa no se toca, y puedes convertirlo otra vez.";
                    label(ui, text, theme::regular(13.0), TEXT_2);
                    let (yes, no) = buttons(ui, icon::TRASH, "Quitar");
                    if yes {
                        match install::remove(&self.places, &car.id, &car.folder) {
                            Ok(()) => self.toast(ctx, format!("{} ya no está en EVO", car.name), OK),
                            Err(e) => self.toast(ctx, e, DANGER),
                        }
                        self.reload(ctx);
                    }
                    keep = !yes && !no;
                }
                Dialog::Quit(left) => {
                    label(ui, format!("¿Cerrar con {} por terminar?", plural(*left, "coche", "coches")), theme::semibold(17.0), TEXT);
                    let text = "La cola no se guarda: al volver tendrás que elegirlos otra vez. Los que ya están en EVO se quedan.";
                    label(ui, text, theme::regular(13.0), TEXT_2);
                    let (yes, no) = buttons(ui, icon::STOP, "Cerrar igualmente");
                    if yes {
                        self.quitting = true;
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                    keep = !yes && !no;
                }
                Dialog::Text { title, text } => {
                    line(ui, title, theme::semibold(17.0), TEXT);
                    let shown = if text.is_empty() { "Todavía no hay nada que contar" } else { text };
                    ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
                        let text = RichText::new(shown).font(theme::regular(12.0)).color(TEXT_2);
                        ui.add(egui::Label::new(text).wrap().selectable(true));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if primary_button(ui, icon::COPY, "Copiar", true).clicked() {
                            ctx.copy_text(format!("{title}\n{text}"));
                            self.toast(ctx, "Copiado", OK);
                        }
                        keep = !text_button(ui, icon::CLOSE, "Cerrar").clicked();
                    });
                }
            }
        });
        if let Some(wanted) = wanted {
            self.send(ctx, wanted);
        }
        if keep && !modal.should_close() && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
    }

    fn overlay(&mut self, ui: &Ui, area: Rect) {
        let now = ui.input(|i| i.time);
        self.toasts.retain(|t| now - t.2 < SAY_FOR);
        let mut bottom = area.bottom() - 18.0;
        let paint = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("avisos")));
        for (text, color, _) in self.toasts.iter().rev().take(3) {
            let galley = paint.layout(text.clone(), theme::medium(12.5), TEXT, 420.0);
            let size = galley.size() + vec2(44.0, 20.0);
            let rect = Rect::from_min_size(pos2(area.center().x - size.x / 2.0, bottom - size.y), size);
            paint.rect(rect, 12.0, Color32::from_rgb(44, 44, 49), Stroke::new(1.0, white(0.09)), StrokeKind::Inside);
            paint.circle_filled(pos2(rect.left() + 17.0, rect.center().y), 4.0, *color);
            paint.galley(rect.min + vec2(30.0, 10.0), galley, TEXT);
            bottom = rect.top() - 8.0;
        }
        if !self.toasts.is_empty() {
            ui.ctx().request_repaint_after_secs(0.5);
        }
    }
}

impl eframe::App for Window {
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.pictures.update(ctx);
        self.snap = self.engine.snapshot();
        if let Some(cars) = self.scan.as_ref().and_then(|s| s.try_recv().ok()) {
            self.scan = None;
            self.cars = cars;
            let found: HashSet<&String> = self.cars.iter().flatten().map(|c| &c.folder).collect();
            self.picked.retain(|f| found.contains(f));
        }
        if self.snap.changes != self.seen && self.scan.is_none() {
            self.seen = self.snap.changes;
            let mods = self.places.mods();
            self.cars.iter_mut().flatten().for_each(|c| c.owner = install::owner(&mods, &c.id, &c.folder));
        }
        if let Some((title, text)) = self.report.as_ref().and_then(|(t, r)| Some((t.clone(), r.try_recv().ok()?))) {
            self.report = None;
            self.dialog = Some(Dialog::Text { title, text });
        }
        let left = self.snap.items.iter().filter(|i| !i.state.ended()).count();
        if left > 0 && !self.quitting && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::Quit(left));
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect());
        for path in dropped {
            self.add_folder(ctx, path);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let screen = ui.max_rect();
        ui.painter().rect_filled(screen, 0.0, theme::BACK);
        let side = if self.snap.items.is_empty() { 0.0 } else { QUEUE };
        self.sidebar(ui, Rect::from_min_size(screen.min, vec2(SIDEBAR, screen.height())));
        if side > 0.0 {
            self.queue(ui, Rect::from_min_max(pos2(screen.right() - side, screen.top()), screen.max));
        }
        let main = Rect::from_min_max(
            screen.min + vec2(SIDEBAR + MARGIN, TITLEBAR + 6.0),
            screen.max - vec2(side + if side > 0.0 { MARGIN - 10.0 } else { MARGIN }, 0.0),
        );
        ui.scope_builder(UiBuilder::new().max_rect(main).layout(Layout::top_down(Align::Min)), |ui| match self.page {
            Page::Cars => self.cars(ui),
            Page::Tracks => Self::tracks(ui),
            Page::Settings => self.settings(ui),
        });
        window::titlebar(ui);
        self.dialogs(&ui.ctx().clone());
        self.overlay(ui, main);
        window::resize_edges(ui);
    }
}
