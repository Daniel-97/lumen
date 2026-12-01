//! Hyprland IPC adapter for the per-window filter plugin.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;

use lumen_core::types::CoreError;
use serde::Deserialize;

mod screen_shader;
pub use screen_shader::{HyprlandScreenShader, VibrancyCalibration};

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

/// Brightness range accepted by the plugin's custom filter.
pub const MIN_BRIGHTNESS: f32 = 0.30;
/// Brightness range accepted by the plugin's custom filter.
pub const MAX_BRIGHTNESS: f32 = 1.50;
/// Contrast range accepted by the plugin's custom filter.
pub const MIN_CONTRAST: f32 = 0.50;
/// Contrast range accepted by the plugin's custom filter.
pub const MAX_CONTRAST: f32 = 1.80;
/// Saturation range accepted by the plugin's custom filter.
pub const MIN_SATURATION: f32 = 0.00;
/// Saturation range accepted by the plugin's custom filter.
pub const MAX_SATURATION: f32 = 1.80;
/// Temperature range accepted by the plugin's custom filter.
pub const MIN_TEMPERATURE: f32 = -1.00;
/// Temperature range accepted by the plugin's custom filter.
pub const MAX_TEMPERATURE: f32 = 1.00;

/// Manual adjustments for the parameterized `custom` filter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterParams {
    /// Brightness multiplier; `1.0` is neutral.
    pub brightness: f32,
    /// Contrast multiplier; `1.0` is neutral.
    pub contrast: f32,
    /// Saturation multiplier; `1.0` is neutral.
    pub saturation: f32,
    /// Color temperature; `-1.0` cool, `0.0` neutral, `1.0` warm.
    pub temperature: f32,
}

impl FilterParams {
    /// Neutral parameters: applying them changes nothing.
    pub const NEUTRAL: Self = Self {
        brightness: 1.0,
        contrast: 1.0,
        saturation: 1.0,
        temperature: 0.0,
    };

    /// True when every parameter is finite and inside its supported range.
    pub fn is_valid(&self) -> bool {
        (MIN_BRIGHTNESS..=MAX_BRIGHTNESS).contains(&self.brightness)
            && (MIN_CONTRAST..=MAX_CONTRAST).contains(&self.contrast)
            && (MIN_SATURATION..=MAX_SATURATION).contains(&self.saturation)
            && (MIN_TEMPERATURE..=MAX_TEMPERATURE).contains(&self.temperature)
    }

    fn args(self) -> [String; 4] {
        [
            self.brightness,
            self.contrast,
            self.saturation,
            self.temperature,
        ]
        .map(|value| format!("{value:.2}"))
    }
}

impl Default for FilterParams {
    fn default() -> Self {
        Self::NEUTRAL
    }
}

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
    /// Hyprland workspace id.
    pub workspace: i64,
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
#[derive(Debug, Clone, PartialEq)]
pub struct HyprlandFilterState {
    /// Window address.
    pub address: String,
    /// Application class/app id.
    pub class: String,
    /// Window title.
    pub title: String,
    /// Active preset name.
    pub preset: String,
    /// Manual parameters, present for the `custom` preset.
    pub params: Option<FilterParams>,
}

/// Global, system-wide filter state reported by the plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct HyprlandSystemState {
    /// True while the global filter is enabled, even if its preset is neutral.
    pub active: bool,
    /// True once the trial has been confirmed.
    pub confirmed: bool,
    /// Last/current preset name, empty when the configuration was removed.
    pub preset: String,
    /// Manual parameters for the `custom` preset.
    pub params: Option<FilterParams>,
    /// Milliseconds left in the current trial, zero when confirmed/off.
    pub remaining_ms: u64,
}

impl HyprlandSystemState {
    /// True when Lumen applies a non-neutral effect over Hyprland's normal output.
    pub fn has_effect(&self) -> bool {
        self.active
            && !self.preset.is_empty()
            && self.preset != "neutral"
            && (self.preset != "custom"
                || self
                    .params
                    .is_some_and(|params| params != FilterParams::NEUTRAL))
    }

    /// True while a trial is still pending.
    pub const fn trial_pending(&self) -> bool {
        self.active && !self.confirmed && self.remaining_ms > 0
    }
}

/// Stateless adapter around the `hyprctl` binary and the Lumen plugin.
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

    /// Returns windows from most to least recently focused.
    /// Focus history is exposed separately so callers need not infer it from
    /// the alphabetically sorted window list.
    pub fn focus_history(&self) -> Result<Vec<HyprlandWindow>, CoreError> {
        let raw = run_hyprctl(&["-j", "clients"])?;
        parse_focus_history(&raw)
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

    /// Returns the active workspace id for every monitor, keyed by monitor id.
    pub fn active_workspaces(&self) -> Result<HashMap<i64, i64>, CoreError> {
        let raw = run_hyprctl(&["-j", "monitors"])?;
        let parsed: Vec<RawMonitor> =
            serde_json::from_str(&raw).map_err(|err| CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("failed to parse monitors JSON: {err}"),
            })?;
        let mut workspaces = HashMap::new();
        for monitor in parsed {
            if let Some(workspace) = monitor.active_workspace {
                workspaces.insert(monitor.id, workspace.id);
            }
        }
        Ok(workspaces)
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
        let output = run_hyprctl(&["lumen", "presets"])?;
        let presets: Vec<String> = output
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with("lumen:"))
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

    /// Returns whether the Lumen plugin is loaded.
    pub fn plugin_loaded(&self) -> Result<bool, CoreError> {
        let output = run_hyprctl(&["plugin", "list"])?;
        Ok(output.contains("lumen-hyprland"))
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
        if let Ok(path) = std::env::var("LUMEN_HYPRLAND_PLUGIN") {
            let path = PathBuf::from(path);
            if path.is_file() {
                return Some(path);
            }
        }
        let data_home = std::env::var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|_| std::env::var("HOME").map(|home| PathBuf::from(home).join(".local/share")))
            .ok()?;
        let path = data_home
            .join("lumen")
            .join("hyprland")
            .join("lumen-hyprland.so");
        path.is_file().then_some(path)
    }

    /// Lists the active filters reported by the plugin.
    pub fn list_active_filters(&self) -> Result<Vec<HyprlandFilterState>, CoreError> {
        let output = run_hyprctl(&["lumen", "list"])?;
        parse_active_filters(&output)
    }

    /// Applies `preset` to the window identified by `selector`.
    pub fn apply_filter(
        &self,
        selector: &str,
        preset: &str,
        trial_seconds: u64,
    ) -> Result<(), CoreError> {
        validate_selector(selector)?;
        validate_trial(trial_seconds)?;

        let available = self.list_presets()?;
        if !available
            .iter()
            .any(|known| known.eq_ignore_ascii_case(preset))
        {
            return Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("unsupported filter preset: {preset}"),
            });
        }

        let trial = trial_seconds.to_string();
        let output = run_hyprctl(&["lumen", "set", selector, preset, &trial])?;
        if output.contains("filter applied") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("lumen set failed: {}", output.trim()),
            })
        }
    }

    /// Applies the parameterized `custom` filter to `selector`.
    pub fn apply_custom_filter(
        &self,
        selector: &str,
        params: FilterParams,
        trial_seconds: u64,
    ) -> Result<(), CoreError> {
        validate_selector(selector)?;
        validate_trial(trial_seconds)?;
        validate_params(params)?;

        let [brightness, contrast, saturation, temperature] = params.args();
        let trial = trial_seconds.to_string();
        let output = run_hyprctl(&[
            "lumen",
            "set",
            selector,
            "custom",
            &trial,
            &brightness,
            &contrast,
            &saturation,
            &temperature,
        ])?;
        if output.contains("filter applied") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("lumen set custom failed: {}", output.trim()),
            })
        }
    }

    /// Updates an active `custom` filter without restarting its trial.
    pub fn refresh_custom_filter(
        &self,
        selector: &str,
        params: FilterParams,
    ) -> Result<(), CoreError> {
        validate_selector(selector)?;
        validate_params(params)?;

        let [brightness, contrast, saturation, temperature] = params.args();
        let output = run_hyprctl(&[
            "lumen",
            "params",
            selector,
            &brightness,
            &contrast,
            &saturation,
            &temperature,
        ])?;
        if output.contains("params updated") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("lumen params failed: {}", output.trim()),
            })
        }
    }

    /// Updates an active `custom` filter, restarting an unconfirmed trial.
    pub fn update_custom_filter(
        &self,
        selector: &str,
        params: FilterParams,
        trial_seconds: u64,
    ) -> Result<(), CoreError> {
        validate_selector(selector)?;
        validate_trial(trial_seconds)?;
        validate_params(params)?;

        let [brightness, contrast, saturation, temperature] = params.args();
        let trial = trial_seconds.to_string();
        let output = run_hyprctl(&[
            "lumen",
            "params",
            selector,
            &brightness,
            &contrast,
            &saturation,
            &temperature,
            &trial,
        ])?;
        if output.contains("params updated") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("lumen params failed: {}", output.trim()),
            })
        }
    }

    /// Confirms the currently active filter, disarming its trial.
    pub fn confirm_filter(&self) -> Result<(), CoreError> {
        let output = run_hyprctl(&["lumen", "confirm"])?;
        if output.contains("confirmed") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("lumen confirm failed: {}", output.trim()),
            })
        }
    }

    /// Confirms only the requested window, without approving other clients' trials.
    pub fn confirm_window_filter(&self, selector: &str) -> Result<(), CoreError> {
        validate_selector(selector)?;
        let output = run_hyprctl(&["lumen", "confirm", selector])?;
        if output.trim() == "lumen: confirmed" {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: output,
            })
        }
    }

    /// Reads the global system filter state from the plugin.
    pub fn system_filter_state(&self) -> Result<HyprlandSystemState, CoreError> {
        let output = run_hyprctl(&["lumen", "system", "status"])?;
        parse_system_status(&output)
    }

    /// Reads the configured screen shader independently of Lumen's active filter.
    pub fn configured_screen_shader(&self) -> Result<Option<HyprlandScreenShader>, CoreError> {
        let output = run_hyprctl(&["lumen", "system", "screen-shader"])?;
        let output = output.strip_suffix('\n').unwrap_or(&output);
        let path = output
            .strip_prefix("lumen-screen-shader\t")
            .ok_or_else(|| CoreError::BackendFailure {
                backend: "hyprland",
                detail: "Lumen plugin did not report the configured screen shader".to_owned(),
            })?;
        Ok(screen_shader::read_configured_shader(std::path::Path::new(
            path,
        )))
    }

    /// Applies a preset to the whole system.
    pub fn apply_system_filter(
        &self,
        preset: &str,
        params: FilterParams,
        trial_seconds: u64,
    ) -> Result<(), CoreError> {
        validate_trial(trial_seconds)?;
        validate_params(params)?;

        let available = self.list_presets()?;
        if !available
            .iter()
            .any(|known| known.eq_ignore_ascii_case(preset))
        {
            return Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("unsupported filter preset: {preset}"),
            });
        }

        let trial = trial_seconds.to_string();
        let mut args = vec!["lumen", "system", "set", preset, &trial];
        let params_args;
        if preset.eq_ignore_ascii_case("custom") {
            let [brightness, contrast, saturation, temperature] = params.args();
            params_args = [brightness, contrast, saturation, temperature];
            args.extend(params_args.iter().map(String::as_str));
        }
        let output = run_hyprctl(&args)?;
        if output.contains("system filter applied") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("lumen system set failed: {}", output.trim()),
            })
        }
    }

    /// Updates the global custom parameters, optionally restarting its trial.
    pub fn update_system_filter(
        &self,
        params: FilterParams,
        trial_seconds: u64,
    ) -> Result<(), CoreError> {
        validate_trial(trial_seconds)?;
        validate_params(params)?;

        let [brightness, contrast, saturation, temperature] = params.args();
        let trial = trial_seconds.to_string();
        let mut args = vec![
            "lumen",
            "system",
            "params",
            &brightness,
            &contrast,
            &saturation,
            &temperature,
        ];
        if trial_seconds > 0 {
            args.push(&trial);
        }
        let output = run_hyprctl(&args)?;
        if output.contains("system params updated") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("lumen system params failed: {}", output.trim()),
            })
        }
    }

    /// Confirms the global trial.
    pub fn confirm_system_filter(&self) -> Result<(), CoreError> {
        let output = run_hyprctl(&["lumen", "system", "confirm"])?;
        if output.contains("system confirmed") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("lumen system confirm failed: {}", output.trim()),
            })
        }
    }

    /// Turns the global effect on (saved preset) or off.
    pub fn set_system_filter_enabled(
        &self,
        enabled: bool,
        trial_seconds: u64,
    ) -> Result<(), CoreError> {
        validate_trial(trial_seconds)?;
        let output = if enabled {
            let trial = trial_seconds.to_string();
            run_hyprctl(&["lumen", "system", "on", &trial])?
        } else {
            run_hyprctl(&["lumen", "system", "off"])?
        };
        if output.contains("system on") || output.contains("system off") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("lumen system toggle failed: {}", output.trim()),
            })
        }
    }

    /// Restores the state that existed before the current global trial.
    pub fn revert_system_filter(&self) -> Result<(), CoreError> {
        let output = run_hyprctl(&["lumen", "system", "revert"])?;
        if output.contains("system reverted") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("lumen system revert failed: {}", output.trim()),
            })
        }
    }

    /// Removes the global effect and its saved configuration.
    pub fn clear_system_filter(&self) -> Result<(), CoreError> {
        let output = run_hyprctl(&["lumen", "system", "clear"])?;
        if output.contains("system cleared") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("lumen system clear failed: {}", output.trim()),
            })
        }
    }

    /// Clears all filters, or only the filter on `selector`.
    pub fn clear_filter(&self, selector: Option<&str>) -> Result<(), CoreError> {
        let output = match selector {
            Some(selector) => run_hyprctl(&["lumen", "clear", selector])?,
            None => run_hyprctl(&["lumen", "clear"])?,
        };
        if output.contains("cleared") {
            Ok(())
        } else {
            Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("lumen clear failed: {}", output.trim()),
            })
        }
    }
}

fn validate_selector(selector: &str) -> Result<(), CoreError> {
    if selector.is_empty() || selector.len() > 64 || selector.contains(char::is_whitespace) {
        return Err(CoreError::InvalidIdentifier {
            reason: "hyprland_selector",
        });
    }
    Ok(())
}

fn validate_trial(trial_seconds: u64) -> Result<(), CoreError> {
    if trial_seconds > MAX_TRIAL_SECONDS {
        return Err(CoreError::OutOfRange {
            field: "trial_seconds",
            value: i64::try_from(trial_seconds).unwrap_or(i64::MAX),
            min: 0,
            max: MAX_TRIAL_SECONDS as i64,
        });
    }
    Ok(())
}

fn validate_params(params: FilterParams) -> Result<(), CoreError> {
    validate_param(
        "brightness",
        params.brightness,
        MIN_BRIGHTNESS,
        MAX_BRIGHTNESS,
    )?;
    validate_param("contrast", params.contrast, MIN_CONTRAST, MAX_CONTRAST)?;
    validate_param(
        "saturation",
        params.saturation,
        MIN_SATURATION,
        MAX_SATURATION,
    )?;
    validate_param(
        "temperature",
        params.temperature,
        MIN_TEMPERATURE,
        MAX_TEMPERATURE,
    )
}

fn validate_param(field: &'static str, value: f32, min: f32, max: f32) -> Result<(), CoreError> {
    if value.is_finite() && (min..=max).contains(&value) {
        return Ok(());
    }
    Err(CoreError::OutOfRange {
        field,
        value: (value * 100.0).round() as i64,
        min: (min * 100.0).round() as i64,
        max: (max * 100.0).round() as i64,
    })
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
    let output = crate::process::output(
        Command::new("hyprctl").args(args),
        std::time::Duration::from_secs(2),
        MAX_HYPRCTL_OUTPUT_BYTES,
    )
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
        if line.is_empty() || line.starts_with("lumen:") {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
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
            params: parts.get(4).and_then(|field| parse_filter_params(field)),
        });
    }
    Ok(filters)
}

fn parse_system_status(output: &str) -> Result<HyprlandSystemState, CoreError> {
    let line = output
        .lines()
        .find(|line| line.starts_with("lumen-system\t"))
        .ok_or_else(|| CoreError::BackendFailure {
            backend: "hyprland",
            detail: format!("lumen system status missing: {}", output.trim()),
        })?;
    let parts: Vec<&str> = line.split('\t').collect();
    if parts.len() < 6 {
        return Err(CoreError::BackendFailure {
            backend: "hyprland",
            detail: format!("invalid system status: {line}"),
        });
    }
    let params = if parts[4].is_empty() {
        None
    } else {
        let values: Vec<f32> = parts[4]
            .split_whitespace()
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|_| CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("invalid system params: {}", parts[4]),
            })?;
        let [brightness, contrast, saturation, temperature] = values.as_slice() else {
            return Err(CoreError::BackendFailure {
                backend: "hyprland",
                detail: format!("invalid system params: {}", parts[4]),
            });
        };
        let params = FilterParams {
            brightness: *brightness,
            contrast: *contrast,
            saturation: *saturation,
            temperature: *temperature,
        };
        params.is_valid().then_some(params)
    };
    Ok(HyprlandSystemState {
        active: parts[1] == "1",
        confirmed: parts[2] == "1",
        preset: parts[3].to_owned(),
        params,
        remaining_ms: parts[5].parse().unwrap_or(0),
    })
}

fn parse_filter_params(field: &str) -> Option<FilterParams> {
    let values: Vec<f32> = field
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let [brightness, contrast, saturation, temperature] = values.as_slice() else {
        return None;
    };
    let params = FilterParams {
        brightness: *brightness,
        contrast: *contrast,
        saturation: *saturation,
        temperature: *temperature,
    };
    params.is_valid().then_some(params)
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

#[derive(Debug, Deserialize)]
struct RawWindow {
    #[serde(default, rename = "focusHistoryID")]
    focus_history_id: Option<i64>,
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
    workspace: Option<RawWorkspace>,
    #[serde(default)]
    mapped: bool,
    #[serde(default)]
    hidden: bool,
}

fn parse_focus_history(raw: &str) -> Result<Vec<HyprlandWindow>, CoreError> {
    let mut windows: Vec<RawWindow> =
        serde_json::from_str(raw).map_err(|err| CoreError::BackendFailure {
            backend: "hyprland",
            detail: format!("failed to parse focus history: {err}"),
        })?;
    if windows.len() > MAX_HYPRLAND_WINDOWS {
        return Err(CoreError::CapacityExceeded {
            resource: "hyprland_windows",
            limit: MAX_HYPRLAND_WINDOWS,
        });
    }
    windows.retain(|window| window.focus_history_id.is_some_and(|rank| rank >= 0));
    windows.sort_by_key(|window| window.focus_history_id);
    Ok(windows
        .into_iter()
        .filter_map(RawWindow::into_window)
        .collect())
}

#[derive(Debug, Deserialize)]
struct RawWorkspace {
    #[serde(default)]
    id: i64,
}

#[derive(Debug, Deserialize)]
struct RawMonitor {
    #[serde(default)]
    id: i64,
    #[serde(default, rename = "activeWorkspace")]
    active_workspace: Option<RawWorkspace>,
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
            workspace: self.workspace.map_or(-1, |workspace| workspace.id),
            mapped: self.mapped,
            hidden: self.hidden,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_history_uses_compositor_rank_and_ignores_missing_or_negative_ranks() {
        let windows = parse_focus_history(
            r#"[
            {"address":"old","focusHistoryID":5},
            {"address":"unknown"},
            {"address":"recent","focusHistoryID":0},
            {"address":"unused","focusHistoryID":-1}
        ]"#,
        )
        .unwrap_or_default();
        assert_eq!(
            windows
                .iter()
                .map(|window| window.address.as_str())
                .collect::<Vec<_>>(),
            vec!["recent", "old"]
        );
        assert!(parse_focus_history("invalid").is_err());
    }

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
            workspace: 1,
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
        let output = "0x1111\tfirefox\tDocs | Notes\tereader\t\tactive\n\
                      0x2222\tAlacritty\tShell\tnight\t\tactive\n\
                      0x3333\tmpv\tVideo\tcustom\t0.80 1.20 0.60 0.35\tactive\n";
        let filters = parse_active_filters(output).unwrap_or_default();
        assert_eq!(filters.len(), 3);
        assert_eq!(filters[0].address, "0x1111");
        assert_eq!(filters[0].preset, "ereader");
        assert_eq!(filters[0].title, "Docs | Notes");
        assert_eq!(filters[0].params, None);
        assert_eq!(filters[1].class, "Alacritty");
        assert_eq!(
            filters[2].params,
            Some(FilterParams {
                brightness: 0.80,
                contrast: 1.20,
                saturation: 0.60,
                temperature: 0.35,
            })
        );
    }

    #[test]
    fn parses_system_status_lines() {
        let pending =
            parse_system_status("lumen-system\t1\t0\tcustom\t0.80 1.20 0.60 0.35\t4200\n");
        assert!(pending.is_ok());
        let Ok(pending) = pending else {
            return;
        };
        assert!(pending.active);
        assert!(!pending.confirmed);
        assert_eq!(pending.preset, "custom");
        assert_eq!(pending.remaining_ms, 4200);
        assert_eq!(
            pending.params,
            Some(FilterParams {
                brightness: 0.80,
                contrast: 1.20,
                saturation: 0.60,
                temperature: 0.35,
            })
        );

        let off = parse_system_status("lumen-system\t0\t1\tnight\t\t0\n");
        assert!(off.is_ok());
        let Ok(off) = off else {
            return;
        };
        assert!(!off.active);
        assert!(off.confirmed);
        assert_eq!(off.preset, "night");
        assert!(!off.trial_pending());
    }

    #[test]
    fn system_effect_excludes_off_and_neutral_presets() -> Result<(), CoreError> {
        for (status, expected) in [
            ("lumen-system\t0\t1\tnight\t\t0", false),
            ("lumen-system\t1\t1\tneutral\t\t0", false),
            ("lumen-system\t1\t0\tcustom\t1 1 1 0\t6000", false),
            ("lumen-system\t1\t0\tcustom\t1 1 1.001 0\t6000", true),
            ("lumen-system\t1\t1\tnight\t\t0", true),
        ] {
            let system = parse_system_status(status)?;
            assert_eq!(system.has_effect(), expected, "{status}");
        }
        Ok(())
    }

    #[test]
    fn rejects_invalid_custom_parameters() {
        let params = FilterParams::default();
        assert!(params.is_valid());
        assert!(
            !FilterParams {
                brightness: 2.0,
                ..params
            }
            .is_valid()
        );
        assert!(
            !FilterParams {
                temperature: f32::NAN,
                ..params
            }
            .is_valid()
        );
        assert!(parse_filter_params("0.8 1 1 0").is_some());
        assert!(parse_filter_params("0.8 1 1").is_none());
        assert!(parse_filter_params("0.8 1 1 nope").is_none());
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
        assert!(
            controller
                .apply_custom_filter("has space", FilterParams::default(), 0)
                .is_err()
        );
        assert!(
            controller
                .apply_custom_filter(
                    "0x1111",
                    FilterParams {
                        brightness: 9.0,
                        ..FilterParams::default()
                    },
                    0,
                )
                .is_err()
        );
        assert!(
            controller
                .update_custom_filter("0x1111", FilterParams::default(), MAX_TRIAL_SECONDS + 1)
                .is_err()
        );
    }
}
