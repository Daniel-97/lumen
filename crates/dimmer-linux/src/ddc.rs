//! External monitor DDC/CI brightness adapter (`ddcutil` CLI + VCP `0x10` protocol helpers).

use std::process::Command;

use dimmer_core::ports::{BrightnessControlPort, DisplayEnumeratorPort};
use dimmer_core::types::{
    CoreError, DisplayDescriptor, DisplayId, DisplayKind, MAX_DISPLAYS, Permille,
};

/// VCP feature code for display Luminance / Brightness.
pub const VCP_LUMINANCE_CODE: u8 = 0x10;

/// DDC/CI adapter using `ddcutil` for maximum monitor compatibility across GPU/I2C quirks.
#[derive(Debug, Clone, Default)]
pub struct DdcUtilAdapter {
    cached_monitors: Vec<DdcMonitorInfo>,
}

/// Discovered external DDC/CI monitor metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DdcMonitorInfo {
    /// Synthetic display ID (`ddc:<display_num>`).
    pub id: DisplayId,
    /// `ddcutil` 1-based display number.
    pub ddc_display_num: u16,
    /// Optional DRM connector name (e.g., `card1-DP-1` -> `DP-1`).
    pub drm_connector: Option<String>,
    /// Monitor model string.
    pub model: String,
}

impl DdcUtilAdapter {
    /// Probes connected DDC/CI monitors via `ddcutil detect --brief` (bounded & non-fatal if absent).
    pub fn probe() -> Self {
        let Ok(output) = Command::new("ddcutil").args(["detect", "--brief"]).output() else {
            return Self::default();
        };
        if !output.status.success() {
            return Self::default();
        }
        let text = String::from_utf8_lossy(&output.stdout);
        Self {
            cached_monitors: parse_ddcutil_detect_brief(&text),
        }
    }

    /// Returns cached DDC/CI monitors.
    pub fn monitors(&self) -> &[DdcMonitorInfo] {
        &self.cached_monitors
    }

    /// Finds a DDC monitor either by `ddc:<n>` ID or matching Wayland connector name (`DP-1`).
    pub fn find_monitor(&self, id: &DisplayId) -> Option<&DdcMonitorInfo> {
        let key = id.as_str();
        self.cached_monitors
            .iter()
            .find(|m| m.id.as_str() == key || m.drm_connector.as_deref() == Some(key))
    }
}

impl DisplayEnumeratorPort for DdcUtilAdapter {
    fn list_displays(&self) -> Result<Vec<DisplayDescriptor>, CoreError> {
        let mut out = Vec::with_capacity(self.cached_monitors.len());
        for mon in self.cached_monitors.iter().take(MAX_DISPLAYS) {
            out.push(DisplayDescriptor {
                id: mon.id.clone(),
                label: format!("External Monitor ({})", mon.model),
                kind: DisplayKind::ExternalMonitor,
                supports_hardware_brightness: true,
            });
        }
        Ok(out)
    }
}

impl BrightnessControlPort for DdcUtilAdapter {
    fn read_brightness(&self, id: &DisplayId) -> Result<Permille, CoreError> {
        let mon = self
            .find_monitor(id)
            .ok_or_else(|| CoreError::DisplayNotFound {
                id: id.as_str().to_owned(),
            })?;

        let disp_str = mon.ddc_display_num.to_string();
        let output = Command::new("ddcutil")
            .args(["--display", &disp_str, "getvcp", "10", "--brief"])
            .output()
            .map_err(|err| CoreError::BackendFailure {
                backend: "ddcutil",
                detail: format!("failed to run ddcutil getvcp: {err}"),
            })?;

        if !output.status.success() {
            return Err(CoreError::BackendFailure {
                backend: "ddcutil",
                detail: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            });
        }

        let text = String::from_utf8_lossy(&output.stdout);
        parse_ddcutil_getvcp_brief(&text).ok_or_else(|| CoreError::BackendFailure {
            backend: "ddcutil",
            detail: format!("unexpected getvcp output: {}", text.trim()),
        })
    }

    fn write_brightness(&self, id: &DisplayId, level: Permille) -> Result<(), CoreError> {
        let mon = self
            .find_monitor(id)
            .ok_or_else(|| CoreError::DisplayNotFound {
                id: id.as_str().to_owned(),
            })?;

        // DDC/CI VCP 0x10 standard brightness uses 0..=100 integer percent.
        let percent = u32::from(level.as_u16()).saturating_add(5) / 10;
        let clamped_pct = percent.min(100);
        let disp_str = mon.ddc_display_num.to_string();
        let val_str = clamped_pct.to_string();

        let status = Command::new("ddcutil")
            .args(["--display", &disp_str, "setvcp", "10", &val_str])
            .status()
            .map_err(|err| CoreError::BackendFailure {
                backend: "ddcutil",
                detail: format!("failed to run ddcutil setvcp: {err}"),
            })?;

        if !status.success() {
            return Err(CoreError::BackendFailure {
                backend: "ddcutil",
                detail: format!("ddcutil setvcp exited with {status}"),
            });
        }
        Ok(())
    }
}

/// Parses `ddcutil detect --brief` output into bounded monitor descriptors.
pub fn parse_ddcutil_detect_brief(text: &str) -> Vec<DdcMonitorInfo> {
    let mut monitors = Vec::new();
    let mut current_num: Option<u16> = None;
    let mut current_connector: Option<String> = None;
    let mut current_model: Option<String> = None;

    let flush = |monitors: &mut Vec<DdcMonitorInfo>,
                 num_opt: &mut Option<u16>,
                 conn_opt: &mut Option<String>,
                 model_opt: &mut Option<String>| {
        if monitors.len() >= MAX_DISPLAYS {
            return;
        }
        if let Some(num) = num_opt.take() {
            let conn = conn_opt.take();
            let model = model_opt
                .take()
                .unwrap_or_else(|| format!("DDC Display {num}"));
            if let Ok(id) = DisplayId::try_new(format!("ddc:{num}")) {
                monitors.push(DdcMonitorInfo {
                    id,
                    ddc_display_num: num,
                    drm_connector: conn,
                    model,
                });
            }
        }
    };

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if let Some(rest) = line.strip_prefix("Display ") {
            flush(
                &mut monitors,
                &mut current_num,
                &mut current_connector,
                &mut current_model,
            );
            if let Ok(num) = rest.trim().parse::<u16>() {
                current_num = Some(num);
            }
        } else if let Some(rest) = line.strip_prefix("DRM connector:") {
            let raw_conn = rest.trim();
            // Normalize `card1-DP-1` -> `DP-1`.
            let normalized = raw_conn
                .split_once('-')
                .map(|(_, tail)| tail)
                .unwrap_or(raw_conn);
            if !normalized.is_empty() {
                current_connector = Some(normalized.to_owned());
            }
        } else if let Some(rest) = line.strip_prefix("Monitor:") {
            let model = rest.trim();
            if !model.is_empty() {
                current_model = Some(model.to_owned());
            }
        }
    }

    flush(
        &mut monitors,
        &mut current_num,
        &mut current_connector,
        &mut current_model,
    );
    monitors
}

/// Parses `ddcutil getvcp 10 --brief` (`VCP 10 C 45 100`) into normalized [`Permille`].
pub fn parse_ddcutil_getvcp_brief(text: &str) -> Option<Permille> {
    // Format: `VCP 10 C <current> <max>`
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.len() < 5 || tokens[0] != "VCP" || tokens[1] != "10" {
        return None;
    }
    let current = tokens[3].parse::<u32>().ok()?;
    let max = std::num::NonZeroU32::new(tokens[4].parse::<u32>().ok()?)?;
    let permille = current.saturating_mul(1000) / max;
    Some(Permille::new_clamped(permille.min(1000) as u16))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ddcutil_detect_and_getvcp_brief() {
        let sample = "\
Display 1
   I2C bus:  /dev/i2c-4
   DRM connector:  card1-DP-1
   Monitor:  DEL:DELL U2723QE:XYZ
";
        let mons = parse_ddcutil_detect_brief(sample);
        assert_eq!(mons.len(), 1);
        assert_eq!(mons[0].id.as_str(), "ddc:1");
        assert_eq!(mons[0].drm_connector.as_deref(), Some("DP-1"));

        let parsed = parse_ddcutil_getvcp_brief("VCP 10 C 50 100\n");
        assert_eq!(parsed, Some(Permille::new_clamped(500)));
    }
}
