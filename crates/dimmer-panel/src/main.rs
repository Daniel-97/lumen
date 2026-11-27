//! Portable egui panel for per-window Dimmer Switch filters.

mod app;
mod backend;
mod instance;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use eframe::egui;

fn main() -> eframe::Result {
    if instance::notify_existing("show") {
        return Ok(());
    }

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

    let show_requested = Arc::new(AtomicBool::new(false));
    let result = eframe::run_native(
        "Dimmer Switch",
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::PanelApp::new(
                cc,
                initial_active,
                show_requested,
            )))
        }),
    );
    let _ = std::fs::remove_file(instance::socket_path());
    result
}
