//! Single-instance socket for focusing the running panel.

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use serde::{Deserialize, Serialize};

const MAX_COMMAND_BYTES: u64 = 4096;
static PANEL_TRIAL: AtomicBool = AtomicBool::new(false);

/// Publishes whether the open panel is showing a trial that needs a decision.
pub fn report_trial(pending: bool) {
    PANEL_TRIAL.store(pending, Ordering::Relaxed);
}

/// None of the per-window trial timers are exposed by the window list.
/// Ask their UI owner instead. A closed panel has no UI trial to manage.
pub fn panel_trial() -> std::io::Result<bool> {
    let mut stream = match UnixStream::connect(socket_path()?) {
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
            ) =>
        {
            return Ok(false);
        }
        result => result?,
    };
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    stream.write_all(b"trial?")?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut reply = [0];
    stream.read_exact(&mut reply)?;
    Ok(reply == [1])
}

/// Desktop-independent request to show the panel on an optional window.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShowRequest {
    /// Opaque backend window identifier, never interpreted by the socket.
    pub target: Option<String>,
    /// Ask the panel to reopen the system filter with its normal trial.
    #[serde(default)]
    pub resume_system: bool,
}

/// Runtime socket used by `lumen-panel`.
pub fn socket_path() -> std::io::Result<PathBuf> {
    Ok(lumen_linux::runtime::directory()?.join("panel.sock"))
}

/// Sends `command` to an existing instance. Returns true on success.
pub fn notify_existing(request: &ShowRequest) -> bool {
    let Ok(path) = socket_path() else {
        return false;
    };
    let Ok(mut stream) = UnixStream::connect(&path) else {
        return false;
    };
    let Ok(command) = serde_json::to_string(request) else {
        return false;
    };
    if command.len() as u64 >= MAX_COMMAND_BYTES {
        return false;
    }
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    stream.write_all(command.as_bytes()).is_ok()
}

/// Binds the single-instance socket and forwards show requests.
pub fn start_listener(show_requested: Sender<ShowRequest>) -> Result<(), std::io::Error> {
    let path = socket_path()?;
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));

    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let mut command = String::new();
            if (&stream)
                .take(MAX_COMMAND_BYTES)
                .read_to_string(&mut command)
                .is_err()
            {
                continue;
            }
            if command == "trial?" {
                let _ = stream.write_all(&[u8::from(PANEL_TRIAL.load(Ordering::Relaxed))]);
            } else if let Some(request) = parse_request(&command) {
                let _ = show_requested.send(request);
            }
        }
    });

    Ok(())
}

fn parse_request(command: &str) -> Option<ShowRequest> {
    if command.len() as u64 >= MAX_COMMAND_BYTES {
        return None;
    }
    if command.trim() == "show" {
        return Some(ShowRequest::default());
    }
    serde_json::from_str(command).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_request_preserves_opaque_window_ids() {
        let request = ShowRequest {
            target: Some("window:42/日本語".to_owned()),
            ..Default::default()
        };
        let json = serde_json::to_string(&request).unwrap_or_default();
        assert_eq!(parse_request(&json), Some(request));
        assert_eq!(parse_request("show"), Some(ShowRequest::default()));
        assert_eq!(
            parse_request(r#"{"target":null}"#),
            Some(ShowRequest::default())
        );
        assert_eq!(parse_request("not-json"), None);
        assert_eq!(parse_request(&"x".repeat(MAX_COMMAND_BYTES as usize)), None);
    }
}
