//! Window enumeration CLI feature.

use dimmer_core::types::CoreError;
use dimmer_linux::wayland_adapter::WaylandBackend;

/// Lists all foreign toplevel windows known to the compositor.
pub fn run() -> Result<(), CoreError> {
    let backend = WaylandBackend::connect_with_toplevels()?;
    if !backend.has_toplevels() {
        return Err(CoreError::Unsupported {
            capability: "zwlr_foreign_toplevel_manager_v1",
        });
    }

    let windows = backend.list_windows()?;
    if windows.is_empty() {
        println!("No toplevel windows found.");
    } else {
        println!("{} toplevel window(s):", windows.len());
        for info in &windows {
            let marker = if info.activated { "*" } else { " " };
            println!(
                "  {marker} handle={} outputs={:?} {}",
                info.handle_id,
                info.output_ids,
                info.label()
            );
        }
    }

    backend.shutdown()?;
    Ok(())
}
