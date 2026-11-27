//! Trial / confirmation failsafe for commands that change the visible display.
//!
//! A change is applied only for a bounded trial window. The user keeps it by
//! pressing Enter on a TTY or sending `SIGUSR1`; otherwise the caller reverts.

use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use dimmer_core::types::CoreError;

/// Default trial duration for display-changing commands.
pub const DEFAULT_TRIAL_SECONDS: u64 = 15;

/// Minimum accepted trial duration.
pub const MIN_TRIAL_SECONDS: u64 = 3;

/// Maximum accepted trial duration.
pub const MAX_TRIAL_SECONDS: u64 = 300;

/// Linux `SIGUSR1`.
const SIGUSR1: i32 = 10;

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
    pid_path: PathBuf,
}

impl Trial {
    /// Starts a trial lasting `seconds`, registering Enter and `SIGUSR1` confirmation.
    #[allow(unsafe_code)]
    pub fn start(seconds: u64) -> Result<Self, CoreError> {
        if !(MIN_TRIAL_SECONDS..=MAX_TRIAL_SECONDS).contains(&seconds) {
            return Err(CoreError::OutOfRange {
                field: "trial_seconds",
                value: i64::try_from(seconds).unwrap_or(i64::MAX),
                min: MIN_TRIAL_SECONDS as i64,
                max: MAX_TRIAL_SECONDS as i64,
            });
        }

        let confirmed = Arc::new(AtomicBool::new(false));
        let signal_flag = Arc::clone(&confirmed);
        // SAFETY: the handler only performs an async-signal-safe atomic store.
        unsafe {
            signal_hook_registry::register(SIGUSR1, move || {
                signal_flag.store(true, Ordering::SeqCst);
            })
        }
        .map_err(|err| CoreError::BackendFailure {
            backend: "failsafe",
            detail: format!("failed to register SIGUSR1: {err}"),
        })?;

        let pid = std::process::id();
        let pid_path = trial_pid_path();
        if let Err(err) = std::fs::write(&pid_path, pid.to_string()) {
            eprintln!(
                "warning: could not write trial confirmation file {}: {err}",
                pid_path.display()
            );
        }

        if std::io::stdin().is_terminal() {
            println!(
                "Trial active for {seconds}s: press Enter or run `dimmer-cli confirm` to keep the change.\n\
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
                "Trial active for {seconds}s: run `dimmer-cli confirm` to keep the change.\n\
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
            pid_path,
        })
    }

    /// Checks explicit confirmation first, then the deadline.
    pub fn outcome(&self) -> TrialOutcome {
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
        let _ = std::fs::remove_file(&self.pid_path);
    }
}

/// Runtime path holding the PID of the process that owns the active trial.
pub fn trial_pid_path() -> PathBuf {
    crate::runtime_base_dir().join("dimmer-switch-trial.pid")
}

/// Sends `SIGUSR1` to the active trial owner, confirming the current configuration.
pub fn confirm_active_trial() -> Result<(), CoreError> {
    let path = trial_pid_path();
    let text = std::fs::read_to_string(&path).map_err(|err| CoreError::BackendFailure {
        backend: "failsafe",
        detail: format!("no active trial at {}: {err}", path.display()),
    })?;
    let raw = text.trim();
    let pid_raw = raw.parse::<i32>().map_err(|err| CoreError::BackendFailure {
        backend: "failsafe",
        detail: format!("invalid trial pid '{raw}': {err}"),
    })?;
    let pid = rustix::process::Pid::from_raw(pid_raw).ok_or(CoreError::BackendFailure {
        backend: "failsafe",
        detail: format!("trial pid out of range: {pid_raw}"),
    })?;

    match rustix::process::kill_process(pid, rustix::process::Signal::USR1) {
        Ok(()) => {
            let _ = std::fs::remove_file(&path);
            println!("Trial confirmed.");
            Ok(())
        }
        Err(rustix::io::Errno::SRCH) => {
            let _ = std::fs::remove_file(&path);
            Err(CoreError::BackendFailure {
                backend: "failsafe",
                detail: "trial process is not running".to_owned(),
            })
        }
        Err(err) => Err(CoreError::BackendFailure {
            backend: "failsafe",
            detail: format!("failed to confirm trial: {err}"),
        }),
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
    fn fresh_trial_is_pending() {
        let Ok(trial) = Trial::start(MIN_TRIAL_SECONDS) else {
            return;
        };
        assert_eq!(trial.outcome(), TrialOutcome::Pending);
    }

    #[test]
    fn expired_trial_is_reported() {
        let Ok(mut trial) = Trial::start(MIN_TRIAL_SECONDS) else {
            return;
        };
        // Test-only backdating: replace the deadline with one already in the past.
        trial.deadline = Instant::now();
        std::thread::sleep(Duration::from_millis(1));
        assert_eq!(trial.outcome(), TrialOutcome::Expired);
    }
}
