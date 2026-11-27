//! Portable egui panel for per-window Dimmer Switch filters.

mod app;
mod backend;

use eframe::egui;

fn main() -> eframe::Result {
    let initial_active = dimmer_linux::hyprland::HyprlandController::new()
        .active_window()
        .ok()
        .flatten()
        .map(|window| window.address);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980.0, 680.0])
            .with_min_inner_size([760.0, 520.0])
            .with_title("Dimmer Switch — filtri per finestra"),
        ..Default::default()
    };

    eframe::run_native(
        "Dimmer Switch",
        options,
        Box::new(move |cc| Ok(Box::new(app::PanelApp::new(cc, initial_active)))),
    )
}
