//! Single-instance socket for focusing the running panel.

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui;

const MAX_COMMAND_BYTES: u64 = 64;

/// Runtime socket used by `dimmer-panel`.
pub fn socket_path() -> PathBuf {
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_owned());
    PathBuf::from(runtime).join("dimmer-panel.sock")
}

/// Sends `command` to an existing instance. Returns true on success.
pub fn notify_existing(command: &str) -> bool {
    let path = socket_path();
    let Ok(mut stream) = UnixStream::connect(&path) else {
        return false;
    };
    stream.write_all(command.as_bytes()).is_ok()
}

/// Binds the single-instance socket and forwards show requests.
pub fn start_listener(
    show_requested: Arc<AtomicBool>,
    ctx: egui::Context,
) -> Result<(), std::io::Error> {
    let path = socket_path();
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));

    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut command = String::new();
            let _ = stream
                .take(MAX_COMMAND_BYTES)
                .read_to_string(&mut command);
            if command.trim() == "show" {
                show_requested.store(true, Ordering::SeqCst);
                ctx.request_repaint();
            }
        }
    });

    Ok(())
}
