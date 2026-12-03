//! Portable Slint panel for per-window Lumen filters.

mod app_names;
mod appearance;
mod backend;
mod controller;
mod i18n;
mod instance;
mod paths;
mod presets;
mod preview;
mod tray;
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

use std::sync::mpsc;

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--tray") {
        return tray::run().map_err(|e| slint::PlatformError::Other(e.to_string()));
    }
    if args.iter().any(|arg| arg == "--system-off") {
        return run_system_flag(false);
    }
    if args.iter().any(|arg| arg == "--system-toggle") {
        return run_system_flag(true);
    }

    // Capture focus before constructing/showing any UI, also when forwarding
    // to the existing process. Desktop specifics stay inside the adapter.
    let backend =
        backend::for_session().map_err(|err| slint::PlatformError::Other(err.to_string()))?;
    let initial_active = backend
        .activation_target()
        .ok()
        .flatten()
        .map(|window| window.address);
    let request = instance::ShowRequest {
        target: if args.iter().any(|arg| arg == "--manage-trial") {
            None
        } else {
            initial_active.clone()
        },
        resume_system: args.iter().any(|arg| arg == "--resume-system-trial"),
    };
    if instance::notify_existing(&request) {
        return Ok(());
    }
    let _instance_lock = match lumen_linux::runtime::lock("panel.lock") {
        Ok(lock) => lock,
        Err(err) => {
            // The first instance may still be starting; never unlink its socket.
            eprintln!("lumen-panel: cannot own panel instance: {err}");
            return Ok(());
        }
    };
    if instance::notify_existing(&request) {
        return Ok(());
    }

    let ui = MainWindow::new()?;
    let _ = slint::set_xdg_app_id("lumen-panel");
    let mut state = controller::PanelState::new(backend, initial_active);

    let (show_sender, show_requested) = mpsc::channel();
    if request.resume_system {
        let _ = show_sender.send(request);
    }
    if let Err(err) = instance::start_listener(show_sender) {
        state.note_error("Single-instance socket", err);
    }

    let _runtime = ui_bridge::bind(&ui, state, show_requested)
        .map_err(|err| slint::PlatformError::Other(err.to_string()))?;
    let weak = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_reveal_selected_window();
        }
    });
    let result = ui.run();
    if let Ok(path) = instance::socket_path() {
        let _ = std::fs::remove_file(path);
    }
    result
}

/// Emergency system toggle/off usable from a desktop shortcut without the UI.
fn run_system_flag(toggle: bool) -> Result<(), slint::PlatformError> {
    let backend =
        backend::for_session().map_err(|err| slint::PlatformError::Other(err.to_string()))?;
    if let Err(err) = backend.ensure_ready() {
        eprintln!("lumen-panel: backend non disponibile: {err}");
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
