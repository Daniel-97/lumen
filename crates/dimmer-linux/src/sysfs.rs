//! Linux `/sys/class/backlight` enumerator and brightness adapter with `systemd-logind` fallback.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use dimmer_core::ports::{BrightnessControlPort, DisplayEnumeratorPort};
use dimmer_core::types::{
    CoreError, DisplayDescriptor, DisplayId, DisplayKind, MAX_DISPLAYS, Permille,
};

/// Default Linux sysfs backlight directory.
pub const DEFAULT_SYSFS_BACKLIGHT_DIR: &str = "/sys/class/backlight";

/// Maximum sysfs integer file size (64 bytes is far beyond `u64::MAX` text).
const MAX_SYSFS_FILE_BYTES: usize = 64;

/// Bounded sysfs + logind adapter for built-in laptop/handheld panels.
#[derive(Debug, Clone)]
pub struct SysfsBacklightAdapter {
    base_dir: PathBuf,
    allow_logind_fallback: bool,
}

impl Default for SysfsBacklightAdapter {
    fn default() -> Self {
        Self::new(PathBuf::from(DEFAULT_SYSFS_BACKLIGHT_DIR), true)
    }
}

impl SysfsBacklightAdapter {
    /// Creates an adapter rooted at `base_dir` (injectable for deterministic tests).
    pub const fn new(base_dir: PathBuf, allow_logind_fallback: bool) -> Self {
        Self {
            base_dir,
            allow_logind_fallback,
        }
    }

    fn device_dir(&self, id: &DisplayId) -> PathBuf {
        self.base_dir.join(id.as_str())
    }

    fn read_u64_bounded(path: &Path) -> Result<u64, CoreError> {
        let mut file = fs::File::open(path).map_err(|err| CoreError::BackendFailure {
            backend: "sysfs",
            detail: format!("failed to open {}: {err}", path.display()),
        })?;

        let mut buf = [0u8; MAX_SYSFS_FILE_BYTES];
        let bytes_read = file.read(&mut buf).map_err(|err| CoreError::BackendFailure {
            backend: "sysfs",
            detail: format!("failed to read {}: {err}", path.display()),
        })?;

        let text = std::str::from_utf8(&buf[..bytes_read])
            .map_err(|err| CoreError::BackendFailure {
                backend: "sysfs",
                detail: format!("non-utf8 sysfs value in {}: {err}", path.display()),
            })?
            .trim();

        text.parse::<u64>().map_err(|err| CoreError::BackendFailure {
            backend: "sysfs",
            detail: format!("invalid integer '{text}' in {}: {err}", path.display()),
        })
    }

    fn write_via_logind(device_name: &str, raw_value: u64) -> Result<(), CoreError> {
        let raw_u32 = u32::try_from(raw_value).map_err(|_| CoreError::OutOfRange {
            field: "sysfs_raw_brightness",
            value: raw_value as i64,
            min: 0,
            max: i64::from(u32::MAX),
        })?;

        let status = Command::new("busctl")
            .args([
                "call",
                "org.freedesktop.login1",
                "/org/freedesktop/login1/session/auto",
                "org.freedesktop.login1.Session",
                "SetBrightness",
                "ssu",
                "backlight",
                device_name,
                &raw_u32.to_string(),
            ])
            .status()
            .map_err(|err| CoreError::BackendFailure {
                backend: "logind",
                detail: format!("failed to invoke busctl: {err}"),
            })?;

        if !status.success() {
            return Err(CoreError::BackendFailure {
                backend: "logind",
                detail: format!("busctl exited with status {status}"),
            });
        }
        Ok(())
    }
}

impl DisplayEnumeratorPort for SysfsBacklightAdapter {
    fn list_displays(&self) -> Result<Vec<DisplayDescriptor>, CoreError> {
        if !self.base_dir.exists() {
            return Ok(Vec::new());
        }

        let entries = fs::read_dir(&self.base_dir).map_err(|err| CoreError::BackendFailure {
            backend: "sysfs",
            detail: format!("failed to read {}: {err}", self.base_dir.display()),
        })?;

        let mut displays = Vec::new();
        for entry_res in entries {
            if displays.len() >= MAX_DISPLAYS {
                break;
            }
            let entry = entry_res.map_err(|err| CoreError::BackendFailure {
                backend: "sysfs",
                detail: format!("failed reading directory entry: {err}"),
            })?;

            let name_os = entry.file_name();
            let Some(name_str) = name_os.to_str() else {
                continue;
            };
            let Ok(id) = DisplayId::try_new(name_str) else {
                continue;
            };

            displays.push(DisplayDescriptor {
                label: format!("Internal Backlight ({name_str})"),
                id,
                kind: DisplayKind::InternalPanel,
                supports_hardware_brightness: true,
            });
        }

        assert!(displays.len() <= MAX_DISPLAYS);
        Ok(displays)
    }
}

impl BrightnessControlPort for SysfsBacklightAdapter {
    fn read_brightness(&self, id: &DisplayId) -> Result<Permille, CoreError> {
        let dir = self.device_dir(id);
        if !dir.exists() {
            return Err(CoreError::DisplayNotFound {
                id: id.as_str().to_owned(),
            });
        }

        let current = Self::read_u64_bounded(&dir.join("brightness"))?;
        let max = Self::read_u64_bounded(&dir.join("max_brightness"))?;
        let max_nz = std::num::NonZeroU128::new(u128::from(max)).ok_or_else(|| {
            CoreError::BackendFailure {
                backend: "sysfs",
                detail: format!("max_brightness is 0 for {}", id.as_str()),
            }
        })?;

        let scaled = u128::from(current)
            .saturating_mul(1000u128)
            .saturating_add(max_nz.get() / 2)
            / max_nz;
        let bounded = scaled.min(1000) as u16;
        Ok(Permille::new_clamped(bounded))
    }

    fn write_brightness(&self, id: &DisplayId, level: Permille) -> Result<(), CoreError> {
        let dir = self.device_dir(id);
        if !dir.exists() {
            return Err(CoreError::DisplayNotFound {
                id: id.as_str().to_owned(),
            });
        }

        let max = Self::read_u64_bounded(&dir.join("max_brightness"))?;
        if max == 0 {
            return Err(CoreError::BackendFailure {
                backend: "sysfs",
                detail: format!("max_brightness is 0 for {}", id.as_str()),
            });
        }

        let raw_target = u128::from(level.as_u16())
            .saturating_mul(u128::from(max))
            .saturating_add(500u128)
            / 1000u128;
        let raw_clamped = raw_target.min(u128::from(max)) as u64;

        let brightness_path = dir.join("brightness");
        match fs::write(&brightness_path, raw_clamped.to_string()) {
            Ok(()) => Ok(()),
            Err(_) if self.allow_logind_fallback => Self::write_via_logind(id.as_str(), raw_clamped),
            Err(err) => Err(CoreError::BackendFailure {
                backend: "sysfs",
                detail: format!("failed writing {}: {err}", brightness_path.display()),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_sysfs_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!("dimmer_sysfs_test_{name}_{nanos}"));
        let _ = fs::create_dir_all(path.join("intel_backlight"));
        path
    }

    #[test]
    fn reads_and_writes_sysfs_brightness_with_exact_scaling() {
        let root = make_temp_sysfs_dir("rw");
        let dev = root.join("intel_backlight");
        assert!(fs::write(dev.join("max_brightness"), "24000\n").is_ok());
        assert!(fs::write(dev.join("brightness"), "12000\n").is_ok());

        let adapter = SysfsBacklightAdapter::new(root.clone(), false);
        let displays = adapter.list_displays();
        assert!(displays.is_ok());
        if let Ok(list) = displays {
            assert_eq!(list.len(), 1);
            let id = &list[0].id;
            assert_eq!(adapter.read_brightness(id), Ok(Permille::new_clamped(500)));
            assert_eq!(
                adapter.write_brightness(id, Permille::new_clamped(250)),
                Ok(())
            );
            assert_eq!(adapter.read_brightness(id), Ok(Permille::new_clamped(250)));
        }

        let _ = fs::remove_dir_all(root);
    }
}
