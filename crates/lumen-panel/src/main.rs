//! Portable Slint panel for per-window Lumen filters.

mod app_names;
mod backend;
mod controller;
mod i18n;
mod instance;
mod paths;
mod presets;
mod preview;
mod ui_bridge;

#[allow(
    missing_docs,
    clippy::all,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::float_cmp,
    clippy::arithmetic_side_effects,
    clippy::large_stack_arrays
)]
mod generated_ui {
    slint::include_modules!();
}

pub use generated_ui::*;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--system-off") {
        return run_system_flag(false);
    }
    if args.iter().any(|arg| arg == "--system-toggle") {
        return run_system_flag(true);
    }

    if instance::notify_existing("show") {
        return Ok(());
    }

    let initial_active = lumen_linux::hyprland::HyprlandController::new()
        .active_window()
        .ok()
        .flatten()
        .map(|window| window.address);

    let ui = MainWindow::new()?;
    let _ = slint::set_xdg_app_id("lumen-panel");
    let state = Rc::new(RefCell::new(controller::PanelState::new(initial_active)));

    let show_requested = Arc::new(AtomicBool::new(false));
    if let Err(err) = instance::start_listener(Arc::clone(&show_requested)) {
        state.borrow_mut().note_error("Single-instance socket", err);
    }

    let _runtime = ui_bridge::bind(&ui, Rc::clone(&state), show_requested);
    let result = ui.run();
    let _ = std::fs::remove_file(instance::socket_path());
    result
}

/// Emergency system toggle/off usable from a Hyprland bind without the UI.
fn run_system_flag(toggle: bool) -> Result<(), slint::PlatformError> {
    use crate::backend::{FilterBackend, HyprlandBackend};

    let backend = HyprlandBackend::new();
    if let Err(err) = backend.ensure_ready() {
        eprintln!("lumen-panel: plugin non disponibile: {err}");
        std::process::exit(1);
    }

    if !toggle {
        match backend.set_system_enabled(false, 0) {
            Ok(()) => {
                println!("lumen: system off");
                return Ok(());
            }
            Err(err) => {
                eprintln!("lumen-panel: spegnimento sistema: {err}");
                std::process::exit(1);
            }
        }
    }

    match backend.system_state() {
        Ok(state) if state.active => match backend.set_system_enabled(false, 0) {
            Ok(()) => println!("lumen: system off"),
            Err(err) => {
                eprintln!("lumen-panel: spegnimento sistema: {err}");
                std::process::exit(1);
            }
        },
        Ok(state) => {
            if state.preset.is_empty() {
                eprintln!("lumen-panel: nessuna configurazione di sistema salvata");
                std::process::exit(1);
            }
            let params = state.params.unwrap_or_default();
            match backend.apply_system(&state.preset, params, 0) {
                Ok(()) => println!("lumen: system on"),
                Err(err) => {
                    eprintln!("lumen-panel: attivazione sistema: {err}");
                    std::process::exit(1);
                }
            }
        }
        Err(err) => {
            eprintln!("lumen-panel: stato sistema: {err}");
            std::process::exit(1);
        }
    }
    Ok(())
}
