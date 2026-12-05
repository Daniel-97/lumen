//! Desktop-independent panel contract and backend selection.

mod gnome;
mod hyprland;

use std::path::PathBuf;

use lumen_core::filters::{FilterParams, SystemFilterState};
use lumen_core::types::CoreError;
use lumen_linux::compositor::{CompositorFamily, probe_wayland_session};

/// Selects only an adapter implemented for the current desktop.
pub fn for_session() -> Result<Box<dyn FilterBackend>, CoreError> {
    for_compositor(probe_wayland_session().compositor)
}

fn for_compositor(compositor: CompositorFamily) -> Result<Box<dyn FilterBackend>, CoreError> {
    match compositor {
        CompositorFamily::Hyprland => Ok(Box::new(hyprland::HyprlandBackend::new())),
        CompositorFamily::Mutter => Ok(Box::new(gnome::GnomeBackend::default())),
        _ => Err(CoreError::Unsupported {
            capability: "desktop_filter_backend",
        }),
    }
}

/// One window shown in the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowEntry {
    /// Opaque backend-owned identifier; the panel never parses it.
    pub address: String,
    pub class: String,
    pub app_name: String,
    pub icon_path: Option<PathBuf>,
    pub title: String,
    pub geometry: String,
    /// Desktop name/number, or None for a special desktop.
    pub workspace: Option<String>,
    pub visible: bool,
}

impl WindowEntry {
    /// Application name, falling back to its compositor class.
    pub fn application_name(&self) -> &str {
        if self.app_name.is_empty() {
            &self.class
        } else {
            &self.app_name
        }
    }

    /// Document/page title first, with an application fallback for untitled windows.
    pub fn sidebar_title(&self) -> &str {
        if self.title.trim().is_empty() {
            self.application_name()
        } else {
            &self.title
        }
    }

    pub fn label(&self) -> String {
        format!("{} — {}", self.application_name(), self.title)
    }

    /// Window size without position, e.g. `1906x1152`.
    pub fn size_label(&self) -> &str {
        self.geometry
            .split_once('+')
            .map_or(self.geometry.as_str(), |(size, _)| size)
    }

    pub fn matches(&self, query: &str) -> bool {
        let needle = query.to_ascii_lowercase();
        self.address.to_ascii_lowercase().contains(&needle)
            || self.class.to_ascii_lowercase().contains(&needle)
            || self.app_name.to_ascii_lowercase().contains(&needle)
            || self.title.to_ascii_lowercase().contains(&needle)
    }
}

/// One active filter shown in the panel.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveFilter {
    pub address: String,
    pub class: String,
    pub app_name: String,
    pub title: String,
    pub preset: String,
    pub params: Option<FilterParams>,
}

/// External desktop calibration, independent of how the desktop implements it.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayCalibration {
    pub name: String,
    pub values: Option<CalibrationValues>,
    pub replaced_by_system_filter: bool,
}

/// Read-only calibration values; not constrained to Lumen's slider ranges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalibrationValues {
    pub saturation: f32,
    pub contrast: f32,
    pub temperature: f32,
}

/// Compositor-independent operations needed by the panel.
///
/// Identifiers are opaque. Parameters use the domain ranges and two-decimal
/// precision. Trial expiry and rollback are owned by the backend, not the UI.
pub trait FilterBackend: Send + Sync {
    /// Session revision used to discard queued edits after a backend restart.
    fn session_generation(&self) -> Result<Option<String>, CoreError> {
        Ok(None)
    }
    /// Whether this adapter supports global filters, rather than windows only.
    fn supports_system_filter(&self) -> bool {
        true
    }
    /// Brings the panel window forward after an explicit activation request.
    /// Adapters without window control keep the default no-op.
    fn focus_panel(&self) -> Result<(), CoreError> {
        Ok(())
    }
    /// Window to edit when opening the panel. None preserves the current target.
    /// Adapters may use focus history when a desktop launcher owns the focus.
    fn activation_target(&self) -> Result<Option<WindowEntry>, CoreError> {
        self.active_window()
    }
    fn ensure_ready(&self) -> Result<(), CoreError>;
    fn list_windows(&self) -> Result<Vec<WindowEntry>, CoreError>;
    fn active_window(&self) -> Result<Option<WindowEntry>, CoreError>;
    fn list_presets(&self) -> Result<Vec<String>, CoreError>;
    fn list_active_filters(&self) -> Result<Vec<ActiveFilter>, CoreError>;
    fn apply(&self, address: &str, preset: &str, trial_seconds: u64) -> Result<(), CoreError>;
    fn apply_custom(
        &self,
        address: &str,
        params: FilterParams,
        trial_seconds: u64,
    ) -> Result<(), CoreError>;
    fn refresh_custom(&self, address: &str, params: FilterParams) -> Result<(), CoreError>;
    fn update_custom(
        &self,
        address: &str,
        params: FilterParams,
        trial_seconds: u64,
    ) -> Result<(), CoreError>;
    fn confirm(&self, address: &str) -> Result<(), CoreError>;
    fn clear(&self, address: Option<&str>) -> Result<(), CoreError>;
    fn system_state(&self) -> Result<SystemFilterState, CoreError>;
    /// None when no external calibration is exposed by this adapter.
    fn display_calibration(&self) -> Result<Option<DisplayCalibration>, CoreError> {
        Ok(None)
    }
    fn apply_system(
        &self,
        preset: &str,
        params: FilterParams,
        trial_seconds: u64,
    ) -> Result<(), CoreError>;
    fn update_system(&self, params: FilterParams, trial_seconds: u64) -> Result<(), CoreError>;
    fn confirm_system(&self) -> Result<(), CoreError>;
    fn set_system_enabled(&self, enabled: bool, trial_seconds: u64) -> Result<(), CoreError>;
    fn revert_system(&self) -> Result<(), CoreError>;
    fn clear_system(&self) -> Result<(), CoreError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_desktops_never_fall_back_to_hyprland() {
        assert!(for_compositor(CompositorFamily::Hyprland).is_ok());
        for desktop in [
            CompositorFamily::KWin,
            CompositorFamily::Wlroots,
            CompositorFamily::Cosmic,
            CompositorFamily::Unknown,
        ] {
            assert!(matches!(
                for_compositor(desktop),
                Err(CoreError::Unsupported { .. })
            ));
        }
    }

    #[test]
    fn window_labels_include_class_and_title() {
        let window = WindowEntry {
            address: "opaque-window-id".to_owned(),
            class: "firefox".to_owned(),
            app_name: "Firefox".to_owned(),
            icon_path: None,
            title: "Docs".to_owned(),
            geometry: "800x600+0+0".to_owned(),
            workspace: Some("Work".to_owned()),
            visible: true,
        };
        assert_eq!(window.label(), "Firefox — Docs");
        assert_eq!(window.size_label(), "800x600");
        assert_eq!(window.sidebar_title(), "Docs");
        assert!(window.matches("FIRE"));
        assert!(window.matches("docs"));
        assert!(!window.matches("terminal"));
        let untitled = WindowEntry {
            title: " ".to_owned(),
            ..window
        };
        assert_eq!(untitled.sidebar_title(), "Firefox");
    }
}
