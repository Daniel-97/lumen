//! Hyprland IPC adapter for the per-window filter plugin.

use std::path::PathBuf;
use std::process::Command;

use dimmer_core::types::CoreError;
use serde::Deserialize;

/// Maximum windows accepted from `hyprctl clients -j`.
pub const MAX_HYPRLAND_WINDOWS: usize = 256;

/// Maximum accepted `hyprctl` stdout payload (`2 MiB`).
pub const MAX_HYPRCTL_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

/// Maximum trial duration accepted by the plugin.
pub const MAX_TRIAL_SECONDS: u64 = 300;

/// Maximum presets accepted from the plugin.
pub const MAX_HYPRLAND_PRESETS: usize = 64;

/// Maximum active filters accepted from the plugin.
pub const MAX_HYPRLAND_FILTERS: usize = 64;

/// One Hyprland client window as reported by `hyprctl clients -j`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HyprlandWindow {
    /// Hyprland address, e.g. `0x55...`.
    pub address: String,
    /// Application class/app id.
    pub class: String,
    /// Window title.
    pub title: String,
    /// Global logical X position.
    pub x: i32,
    /// Global logical Y position.
    pub y: i32,
    /// Logical width.
    pub width: i32,
    /// Logical height.
    pub height: i32,
    /// Hyprland monitor id.
    pub monitor: i64,
    /// Whether the window is currently mapped.
    pub mapped: bool,
    /// Whether the window is hidden.
    pub hidden: bool,
}

impl HyprlandWindow {
    /// Human-readable `class — title` label.
    pub fn label(&self) -> String {
        format!("{} — {}", self.class, self.title)
    }

    /// Geometry label `WxH+X+Y`.
    pub fn geometry_label(&self) -> String {
        format!("{}x{}+{}+{}", self.width, self.height, self.x, self.y)
    }

    /// True when the window can receive a filter.
    pub const fn is_visible(&self) -> bool {
        self.mapped && !self.hidden
    }

    /// Case-insensitive exact or substring match against address, class or title.
    pub fn matches(&self, query: &str) -> bool {
        let needle = query.to_ascii_lowercase();
        if needle.is_empty() {
            return false;
        }
        if self.address.eq_ignore_ascii_case(query)
            || self.class.to_ascii_lowercase().contains(&needle)
            || self.title.to_ascii_lowercase().contains(&needle)
        {
            return true;
        }
        false
    }
}

/// One active filter reported by the Hyprland plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HyprlandFilterState {
    /// Window address.
    pub address: String,
    /// Application class/app id.
    pub class: String,
    /// Window title.
    pub title: String,
    /// Active preset name.
    pub preset: String,
}

/// Stateless adapter around the `hyprctl` binary and the Dimmer plugin.
#[derive(Debug, Default, Clone, Copy)]
pub struct HyprlandController;

impl HyprlandController {
    /// Creates the adapter.
    pub const fn new() -> Self {
        Self
    }

    /// Lists Hyprland client windows, label-sorted.
    pub fn list_windows(&self) -> Result<Vec<HyprlandWindow>, CoreError> {
        let raw = run_hyprctl(&["-j", "clients"])?;
        let parsed: Vec<RawWindow> =
            serde_json::from_str(&raw).map_err(|err| CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("failed to parse clients JSON: {err}"),
            })?;
        if parsed.len() > MAX_HYPRLAND_WINDOWS {
            return Err(CoreError::CapacityExceeded {
                resource: "hyprland_windows",
                limit: MAX_HYPRLAND_WINDOWS,
            });
        }

        let mut windows: Vec<HyprlandWindow> = parsed
            .into_iter()
            .filter_map(RawWindow::into_window)
            .collect();
        windows.sort_by_key(HyprlandWindow::label);
        Ok(windows)
    }

    /// Returns the currently focused window, if any.
    pub fn active_window(&self) -> Result<Option<HyprlandWindow>, CoreError> {
        let raw = run_hyprctl(&["-j", "activewindow"])?;
        let parsed: RawWindow =
            serde_json::from_str(&raw).map_err(|err| CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("failed to parse activewindow JSON: {err}"),
            })?;
        Ok(parsed.into_window())
    }

    /// Finds a window by `active`, address, class or title.
    pub fn find_window(&self, query: &str) -> Result<HyprlandWindow, CoreError> {
        if query == "active" {
            return self
                .active_window()?
                .ok_or_else(|| CoreError::WindowNotFound {
                    query: query.to_owned(),
                });
        }

        let windows = self.list_windows()?;
        select_window(&windows, query).ok_or_else(|| CoreError::WindowNotFound {
            query: query.to_owned(),
        })
    }

    /// Returns the preset names exposed by the loaded plugin.
    pub fn list_presets(&self) -> Result<Vec<String>, CoreError> {
        let output = run_hyprctl(&["dimmer", "presets"])?;
        let presets: Vec<String> = output
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with("dimmer:"))
            .map(str::to_owned)
            .collect();
        if presets.len() > MAX_HYPRLAND_PRESETS {
            return Err(CoreError::CapacityExceeded {
                resource: "hyprland_presets",
                limit: MAX_HYPRLAND_PRESETS,
            });
        }
        Ok(presets)
    }

    /// Returns whether the Dimmer plugin is loaded.
    pub fn plugin_loaded(&self) -> Result<bool, CoreError> {
        let output = run_hyprctl(&["plugin", "list"])?;
        Ok(output.contains("dimmer-hyprland"))
    }

    /// Loads the plugin from `path` if it is not already loaded.
    pub fn load_plugin(&self, path: &std::path::Path) -> Result<(), CoreError> {
        if self.plugin_loaded()? {
            return Ok(());
        }
        let path = path.to_str().ok_or(CoreError::InvalidIdentifier {
            reason: "hyprland_plugin_path",
        })?;
        let output = run_hyprctl(&["plugin", "load", path])?;
        if output.trim().is_empty() || output.contains("ok") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("plugin load failed: {}", output.trim()),
            })
        }
    }

    /// Returns the installed plugin path from the environment or XDG data dir.
    pub fn default_plugin_path() -> Option<PathBuf> {
        if let Ok(path) = std::env::var("DIMMER_HYPRLAND_PLUGIN") {
            let path = PathBuf::from(path);
            if path.is_file() {
                return Some(path);
            }
        }
        let data_home = std::env::var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|_| {
                std::env::var("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
            .ok()?;
        let path = data_home
            .join("dimmer-switch")
            .join("hyprland")
            .join("dimmer-hyprland.so");
        path.is_file().then_some(path)
    }

    /// Lists the active filters reported by the plugin.
    pub fn list_active_filters(&self) -> Result<Vec<HyprlandFilterState>, CoreError> {
        let output = run_hyprctl(&["dimmer", "list"])?;
        parse_active_filters(&output)
    }

    /// Applies `preset` to the window identified by `selector`.
    pub fn apply_filter(
        &self,
        selector: &str,
        preset: &str,
        trial_seconds: u64,
    ) -> Result<(), CoreError> {
        if selector.is_empty() || selector.len() > 64 || selector.contains(char::is_whitespace) {
            return Err(CoreError::InvalidIdentifier {
                reason: "hyprland_selector",
            });
        }
        let available = self.list_presets()?;
        if !available.iter().any(|known| known.eq_ignore_ascii_case(preset)) {
            return Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("unsupported filter preset: {preset}"),
            });
        }
        if trial_seconds > MAX_TRIAL_SECONDS {
            return Err(CoreError::OutOfRange {
                field: "trial_seconds",
                value: i64::try_from(trial_seconds).unwrap_or(i64::MAX),
                min: 0,
                max: MAX_TRIAL_SECONDS as i64,
            });
        }

        let trial = trial_seconds.to_string();
        let output = run_hyprctl(&["dimmer", "set", selector, preset, &trial])?;
        if output.contains("filter applied") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("dimmer set failed: {}", output.trim()),
            })
        }
    }

    /// Confirms the currently active filter, disarming its trial.
    pub fn confirm_filter(&self) -> Result<(), CoreError> {
        let output = run_hyprctl(&["dimmer", "confirm"])?;
        if output.contains("confirmed") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("dimmer confirm failed: {}", output.trim()),
            })
        }
    }

    /// Clears all filters, or only the filter on `selector`.
    pub fn clear_filter(&self, selector: Option<&str>) -> Result<(), CoreError> {
        let output = match selector {
            Some(selector) => run_hyprctl(&["dimmer", "clear", selector])?,
            None => run_hyprctl(&["dimmer", "clear"])?,
        };
        if output.contains("cleared") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("dimmer clear failed: {}", output.trim()),
            })
        }
    }
}

fn select_window(windows: &[HyprlandWindow], query: &str) -> Option<HyprlandWindow> {
    if query.is_empty() {
        return None;
    }

    if let Some(window) = windows
        .iter()
        .find(|window| window.address.eq_ignore_ascii_case(query))
    {
        return Some(window.clone());
    }

    if let Some(window) = windows
        .iter()
        .find(|window| window.is_visible() && window.class.eq_ignore_ascii_case(query))
        .or_else(|| {
            windows
                .iter()
                .find(|window| window.class.eq_ignore_ascii_case(query))
        })
    {
        return Some(window.clone());
    }

    if let Some(window) = windows
        .iter()
        .find(|window| window.is_visible() && window.title.eq_ignore_ascii_case(query))
        .or_else(|| {
            windows
                .iter()
                .find(|window| window.title.eq_ignore_ascii_case(query))
        })
    {
        return Some(window.clone());
    }

    windows
        .iter()
        .find(|window| window.is_visible() && window.matches(query))
        .or_else(|| windows.iter().find(|window| window.matches(query)))
        .cloned()
}

fn run_hyprctl(args: &[&str]) -> Result<String, CoreError> {
    let output =
        Command::new("hyprctl")
            .args(args)
            .output()
            .map_err(|err| CoreError::BackendFailure {
                backend: "hyprctl",
                detail: format!("failed to execute hyprctl: {err}"),
            })?;

    if output.stdout.len() > MAX_HYPRCTL_OUTPUT_BYTES {
        return Err(CoreError::CapacityExceeded {
            resource: "hyprctl_stdout",
            limit: MAX_HYPRCTL_OUTPUT_BYTES,
        });
    }

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = truncate_chars(stderr.trim(), 512);
        return Err(CoreError::BackendFailure {
            backend: "hyprctl",
            detail: format!("`hyprctl {}` failed: {detail}", args.join(" ")),
        });
    }

    String::from_utf8(output.stdout).map_err(|err| CoreError::BackendFailure {
        backend: "hyprctl",
        detail: format!("hyprctl produced non-UTF8 output: {err}"),
    })
}

fn parse_active_filters(output: &str) -> Result<Vec<HyprlandFilterState>, CoreError> {
    let mut filters = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("dimmer:") {
            continue;
        }
        let parts: Vec<&str> = line.split(" | ").collect();
        if parts.len() < 4 {
            continue;
        }
        if filters.len() >= MAX_HYPRLAND_FILTERS {
            return Err(CoreError::CapacityExceeded {
                resource: "hyprland_filters",
                limit: MAX_HYPRLAND_FILTERS,
            });
        }
        filters.push(HyprlandFilterState {
            address: parts[0].to_owned(),
            class: parts[1].to_owned(),
            title: parts[2].to_owned(),
            preset: parts[3].to_owned(),
        });
    }
    Ok(filters)
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

#[derive(Debug, Deserialize)]
struct RawWindow {
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    class: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    at: Option<[i64; 2]>,
    #[serde(default)]
    size: Option<[i64; 2]>,
    #[serde(default)]
    monitor: Option<i64>,
    #[serde(default)]
    mapped: bool,
    #[serde(default)]
    hidden: bool,
}

impl RawWindow {
    fn into_window(self) -> Option<HyprlandWindow> {
        let address = self.address?;
        if address.is_empty() {
            return None;
        }
        let [x, y] = self.at.unwrap_or([0, 0]);
        let [width, height] = self.size.unwrap_or([0, 0]);
        Some(HyprlandWindow {
            address,
            class: self.class.unwrap_or_else(|| "(no class)".to_owned()),
            title: self.title.unwrap_or_else(|| "(untitled)".to_owned()),
            x: i32::try_from(x).unwrap_or(0),
            y: i32::try_from(y).unwrap_or(0),
            width: i32::try_from(width).unwrap_or(0),
            height: i32::try_from(height).unwrap_or(0),
            monitor: self.monitor.unwrap_or(-1),
            mapped: self.mapped,
            hidden: self.hidden,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(address: &str, class: &str, title: &str) -> HyprlandWindow {
        HyprlandWindow {
            address: address.to_owned(),
            class: class.to_owned(),
            title: title.to_owned(),
            x: 10,
            y: 20,
            width: 800,
            height: 600,
            monitor: 0,
            mapped: true,
            hidden: false,
        }
    }

    #[test]
    fn selects_by_address_class_and_title() {
        let windows = vec![
            window("0x1111", "firefox", "Docs"),
            window("0x2222", "Alacritty", "Shell"),
        ];
        assert_eq!(
            select_window(&windows, "0x1111").map(|w| w.class),
            Some("firefox".to_owned())
        );
        assert_eq!(
            select_window(&windows, "alacritty").map(|w| w.title),
            Some("Shell".to_owned())
        );
        assert_eq!(
            select_window(&windows, "docs").map(|w| w.address),
            Some("0x1111".to_owned())
        );
    }

    #[test]
    fn prefers_visible_windows_for_substring_matches() {
        let mut hidden = window("0x1111", "firefox", "Docs");
        hidden.hidden = true;
        let visible = window("0x2222", "firefox", "Docs");
        let windows = vec![hidden, visible];
        assert_eq!(
            select_window(&windows, "firefox").map(|w| w.address),
            Some("0x2222".to_owned())
        );
    }

    #[test]
    fn parses_active_filter_lines() {
        let output = "0x1111 | firefox | Docs | ereader | active\n0x2222 | Alacritty | Shell | night | active\n";
        let filters = parse_active_filters(output).unwrap_or_default();
        assert_eq!(filters.len(), 2);
        assert_eq!(filters[0].address, "0x1111");
        assert_eq!(filters[0].preset, "ereader");
        assert_eq!(filters[1].class, "Alacritty");
    }

    #[test]
    fn labels_include_geometry() {
        let w = window("0x1111", "firefox", "Docs");
        assert_eq!(w.label(), "firefox — Docs");
        assert_eq!(w.geometry_label(), "800x600+10+20");
    }

    #[test]
    fn rejects_invalid_selector_and_preset() {
        let controller = HyprlandController::new();
        assert!(controller.apply_filter("has space", "ereader", 0).is_err());
        assert!(controller.apply_filter("0x1111", "unknown", 0).is_err());
        assert!(
            controller
                .apply_filter("0x1111", "ereader", MAX_TRIAL_SECONDS + 1)
                .is_err()
        );
    }
}
