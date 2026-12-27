#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod pictures;
mod theme;
mod widgets;
mod window;

use ac_a_evo::{cli, system};
use eframe::egui::ViewportBuilder;

const TITLE: &str = "AC a EVO";

fn tell(text: &str) {
    rfd::MessageDialog::new().set_level(rfd::MessageLevel::Warning).set_title(TITLE).set_description(text).show();
}

fn main() -> eframe::Result {
    if cli::run_if_child() {
        return Ok(());
    }
    let data = system::data_dir();
    // Dos copias a la vez se pisarían la carpeta de trabajo. El candado se suelta solo al salir.
    let lock = std::fs::create_dir_all(&data).and_then(|()| std::fs::File::create(data.join("abierta")));
    if matches!(lock.as_ref().map(std::fs::File::try_lock), Ok(Err(std::fs::TryLockError::WouldBlock))) {
        tell("Ya está abierta.");
        return Ok(());
    }
    let viewport = ViewportBuilder::default()
        .with_title(TITLE)
        .with_app_id("ac-a-evo")
        .with_inner_size([1120.0, 740.0])
        .with_min_inner_size([860.0, 520.0])
        .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("icono incluido"))
        .with_decorations(false);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let result = eframe::run_native(TITLE, options, Box::new(move |cc| Ok(Box::new(app::Window::new(cc, data)))));
    if let Err(e) = &result {
        tell(&format!("No pude iniciar la interfaz gráfica.\n\n{e}"));
    }
    result
}
