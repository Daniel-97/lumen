//! Single-instance socket for focusing the running panel.

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::Duration;

use serde::{Deserialize, Serialize};

const MAX_COMMAND_BYTES: u64 = 4096;

/// Desktop-independent request to show the panel on an optional window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShowRequest {
    /// Opaque backend window identifier, never interpreted by the socket.
    pub target: Option<String>,
}

/// Runtime socket used by `lumen-panel`.
pub fn socket_path() -> PathBuf {
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_owned());
    PathBuf::from(runtime).join("lumen-panel.sock")
}

/// Sends `command` to an existing instance. Returns true on success.
pub fn notify_existing(request: &ShowRequest) -> bool {
    let path = socket_path();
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
    let path = socket_path();
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));

    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let mut command = String::new();
            if stream
                .take(MAX_COMMAND_BYTES)
                .read_to_string(&mut command)
                .is_err()
            {
                continue;
            }
            if let Some(request) = parse_request(&command) {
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
        return Some(ShowRequest { target: None });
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
        };
        let json = serde_json::to_string(&request).unwrap_or_default();
        assert_eq!(parse_request(&json), Some(request));
        assert_eq!(parse_request("show"), Some(ShowRequest { target: None }));
        assert_eq!(parse_request("not-json"), None);
        assert_eq!(parse_request(&"x".repeat(MAX_COMMAND_BYTES as usize)), None);
    }
}
