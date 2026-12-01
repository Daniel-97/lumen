//! Hyprland per-window filter CLI feature.

use std::sync::atomic::Ordering;
use std::time::Duration;

use lumen_core::types::CoreError;
use lumen_linux::hyprland::HyprlandController;

use crate::failsafe::{Trial, TrialOutcome};

/// Poll interval while waiting for trial confirmation (`100 ms`).
const TRIAL_POLL_MS: u64 = 100;

/// Lists Hyprland windows with their addresses.
pub fn list_windows() -> Result<(), CoreError> {
    let windows = HyprlandController::new().list_windows()?;
    if windows.is_empty() {
        println!("No Hyprland windows found.");
        return Ok(());
    }

    println!("{} Hyprland window(s):", windows.len());
    for window in &windows {
        let state = if window.is_visible() {
            "visible"
        } else {
            "hidden/mapped"
        };
        println!(
            "  {}  {}  {}  {}  monitor={}",
            window.address,
            window.geometry_label(),
            state,
            window.label(),
            window.monitor
        );
    }
    Ok(())
}

/// Lists the filter presets exposed by the loaded Hyprland plugin.
pub fn list_presets() -> Result<(), CoreError> {
    let presets = HyprlandController::new().list_presets()?;
    if presets.is_empty() {
        println!("No presets reported by the Hyprland plugin.");
        return Ok(());
    }
    for preset in presets {
        println!("{preset}");
    }
    Ok(())
}

/// Applies `preset` to the matching Hyprland window with a CLI-side trial.
pub fn apply(query: &str, preset: &str, trial_seconds: Option<u64>) -> Result<(), CoreError> {
    let controller = HyprlandController::new();
    let window = controller.find_window(query)?;
    println!("Selected window: {} ({})", window.label(), window.address);

    let seconds = trial_seconds.unwrap_or(0);
    let trial = trial_seconds.map(Trial::start).transpose()?;
    controller.apply_filter(&window.address, preset, seconds)?;
    println!("Filter '{preset}' applied to {}.", window.label());

    let Some(trial) = trial else {
        controller.confirm_window_filter(&window.address)?;
        println!("Filter applied without trial (explicit consent).");
        return Ok(());
    };

    let shutdown = crate::install_shutdown_flag()?;
    loop {
        if shutdown.load(Ordering::SeqCst) {
            controller.clear_filter(Some(&window.address))?;
            println!("Trial cancelled: filter removed.");
            return Ok(());
        }

        match trial.outcome() {
            TrialOutcome::Confirmed => {
                controller.confirm_window_filter(&window.address)?;
                println!(
                    "Filter kept on {}. Use `lumen-cli hyprland-clear` to remove it.",
                    window.label()
                );
                return Ok(());
            }
            TrialOutcome::Expired => {
                controller.clear_filter(Some(&window.address))?;
                println!("Trial expired: filter removed.");
                return Ok(());
            }
            TrialOutcome::Pending => std::thread::sleep(Duration::from_millis(TRIAL_POLL_MS)),
        }
    }
}

/// Clears one window filter or all Hyprland filters.
pub fn clear(query: Option<&str>) -> Result<(), CoreError> {
    let controller = HyprlandController::new();
    match query {
        Some(query) => {
            let window = controller.find_window(query)?;
            controller.clear_filter(Some(&window.address))?;
            println!("Filter cleared on {}.", window.label());
        }
        None => {
            controller.clear_filter(None)?;
            println!("All Hyprland filters cleared.");
        }
    }
    Ok(())
}
