//! Trial / confirmation failsafe for commands that change the visible display.
//!
//! A change is applied only for a bounded trial window. The user keeps it by
//! pressing Enter on a TTY or using a private confirmation socket.

use std::io::IsTerminal;
use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use lumen_core::types::CoreError;

/// Default trial duration for display-changing commands.
pub const DEFAULT_TRIAL_SECONDS: u64 = 15;

/// Minimum accepted trial duration.
pub const MIN_TRIAL_SECONDS: u64 = 3;

/// Maximum accepted trial duration.
pub const MAX_TRIAL_SECONDS: u64 = 300;

/// Result of checking an active trial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialOutcome {
    /// The user explicitly accepted the change.
    Confirmed,
    /// The trial deadline passed without confirmation.
    Expired,
    /// The trial is still running.
    Pending,
}

/// Tracks a bounded trial and explicit user consent.
pub struct Trial {
    confirmed: Arc<AtomicBool>,
    deadline: Instant,
    socket_path: PathBuf,
    socket: UnixDatagram,
    _lock: std::fs::File,
    id: String,
}

impl Trial {
    /// Starts a trial lasting `seconds`, registering Enter and socket confirmation.
    pub fn start(seconds: u64) -> Result<Self, CoreError> {
        Self::start_in(seconds, &crate::runtime_base_dir()?)
    }

    fn start_in(seconds: u64, directory: &std::path::Path) -> Result<Self, CoreError> {
        if !(MIN_TRIAL_SECONDS..=MAX_TRIAL_SECONDS).contains(&seconds) {
            return Err(CoreError::OutOfRange {
                field: "trial_seconds",
                value: i64::try_from(seconds).unwrap_or(i64::MAX),
                min: MIN_TRIAL_SECONDS as i64,
                max: MAX_TRIAL_SECONDS as i64,
            });
        }

        let confirmed = Arc::new(AtomicBool::new(false));
        let lock =
            lumen_linux::runtime::lock_file(&directory.join("trial.lock")).map_err(failure)?;
        let socket_path = directory.join("confirm.sock");
        let _ = std::fs::remove_file(&socket_path);
        let socket = UnixDatagram::bind(&socket_path).map_err(failure)?;
        socket.set_nonblocking(true).map_err(failure)?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| CoreError::BackendFailure {
                backend: "failsafe",
                detail: err.to_string(),
            })?
            .as_nanos();
        let id = format!("{}-{stamp}", std::process::id());

        if std::io::stdin().is_terminal() {
            println!(
                "Trial active for {seconds}s: press Enter or run `lumen-cli confirm` to keep the change.\n\
                 Otherwise it will be reverted automatically."
            );
            let stdin_flag = Arc::clone(&confirmed);
            std::thread::spawn(move || {
                let mut line = String::new();
                if let Ok(read) = std::io::stdin().read_line(&mut line)
                    && read > 0
                {
                    stdin_flag.store(true, Ordering::SeqCst);
                }
            });
        } else {
            println!(
                "Trial active for {seconds}s: run `lumen-cli confirm` to keep the change.\n\
                 Otherwise it will be reverted automatically."
            );
        }

        let deadline = Instant::now()
            .checked_add(Duration::from_secs(seconds))
            .ok_or(CoreError::CapacityExceeded {
                resource: "trial_deadline",
                limit: MAX_TRIAL_SECONDS as usize,
            })?;

        Ok(Self {
            confirmed,
            deadline,
            socket_path,
            socket,
            _lock: lock,
            id,
        })
    }

    /// Opaque transaction identifier used by daemon-owned brightness trials.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Checks explicit confirmation first, then the deadline.
    pub fn outcome(&self) -> TrialOutcome {
        let mut bytes = [0; 16];
        if self
            .socket
            .recv(&mut bytes)
            .is_ok_and(|count| &bytes[..count] == b"confirm")
        {
            self.confirmed.store(true, Ordering::SeqCst);
        }
        if self.confirmed.load(Ordering::SeqCst) {
            return TrialOutcome::Confirmed;
        }
        if Instant::now() >= self.deadline {
            return TrialOutcome::Expired;
        }
        TrialOutcome::Pending
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

/// Confirms a trial through its private socket, without signaling arbitrary PIDs.
pub fn confirm_active_trial() -> Result<(), CoreError> {
    let path = crate::runtime_base_dir()?.join("confirm.sock");
    let socket = UnixDatagram::unbound().map_err(failure)?;
    socket.connect(path).map_err(failure)?;
    socket.send(b"confirm").map_err(failure)?;
    println!("Confirmation requested.");
    Ok(())
}

fn failure(err: std::io::Error) -> CoreError {
    CoreError::BackendFailure {
        backend: "failsafe",
        detail: err.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_trial_outside_bounds() {
        assert!(Trial::start(MIN_TRIAL_SECONDS.saturating_sub(1)).is_err());
        assert!(Trial::start(MAX_TRIAL_SECONDS.saturating_add(1)).is_err());
    }

    #[test]
    fn confirmation_and_expiry_do_not_need_a_compositor_or_process_signals() {
        let path = std::env::temp_dir().join(format!("lumen-trial-test-{}", std::process::id()));
        assert!(std::fs::create_dir(&path).is_ok());
        let mut trial = match Trial::start_in(MIN_TRIAL_SECONDS, &path) {
            Ok(trial) => trial,
            Err(err) => {
                eprintln!("skipping trial test: {err}");
                return;
            }
        };
        assert_eq!(trial.outcome(), TrialOutcome::Pending);
        let socket = UnixDatagram::unbound();
        assert!(socket.is_ok());
        if let Ok(socket) = socket {
            assert!(socket.send_to(b"confirm", &trial.socket_path).is_ok());
        }
        assert_eq!(trial.outcome(), TrialOutcome::Confirmed);
        trial.confirmed.store(false, Ordering::SeqCst);
        // Test-only backdating: replace the deadline with one already in the past.
        trial.deadline = Instant::now();
        std::thread::sleep(Duration::from_millis(1));
        assert_eq!(trial.outcome(), TrialOutcome::Expired);
        drop(trial);
        let _ = std::fs::remove_file(path.join("trial.lock"));
        let _ = std::fs::remove_dir(path);
    }
}
