//! Backend abstraction and Hyprland implementation for the portable panel.

use dimmer_core::types::CoreError;
use dimmer_linux::hyprland::{HyprlandController, HyprlandFilterState, HyprlandWindow};

/// One window shown in the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowEntry {
    pub address: String,
    pub class: String,
    pub title: String,
    pub geometry: String,
    pub visible: bool,
}

impl WindowEntry {
    pub fn label(&self) -> String {
        format!("{} — {}", self.class, self.title)
    }

    pub fn matches(&self, query: &str) -> bool {
        let needle = query.to_ascii_lowercase();
        self.address.to_ascii_lowercase().contains(&needle)
            || self.class.to_ascii_lowercase().contains(&needle)
            || self.title.to_ascii_lowercase().contains(&needle)
    }
}

/// One active filter shown in the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveFilter {
    pub address: String,
    pub class: String,
    pub title: String,
    pub preset: String,
}

impl ActiveFilter {
    pub fn label(&self) -> String {
        format!("{} — {}", self.class, self.title)
    }
}

/// Compositor-independent operations needed by the panel.
pub trait FilterBackend {
    fn ensure_ready(&self) -> Result<(), CoreError>;
    fn list_windows(&self) -> Result<Vec<WindowEntry>, CoreError>;
    fn active_window(&self) -> Result<Option<WindowEntry>, CoreError>;
    fn list_presets(&self) -> Result<Vec<String>, CoreError>;
    fn list_active_filters(&self) -> Result<Vec<ActiveFilter>, CoreError>;
    fn apply(&self, address: &str, preset: &str, trial_seconds: u64) -> Result<(), CoreError>;
    fn confirm(&self) -> Result<(), CoreError>;
    fn clear(&self, address: Option<&str>) -> Result<(), CoreError>;
}

/// Hyprland adapter backed by the Dimmer plugin and `hyprctl`.
#[derive(Debug, Default, Clone, Copy)]
pub struct HyprlandBackend {
    controller: HyprlandController,
}

impl HyprlandBackend {
    pub const fn new() -> Self {
        Self {
            controller: HyprlandController::new(),
        }
    }
}

impl FilterBackend for HyprlandBackend {
    fn ensure_ready(&self) -> Result<(), CoreError> {
        if self.controller.plugin_loaded()? {
            return Ok(());
        }

        if let Some(path) = HyprlandController::default_plugin_path() {
            self.controller.load_plugin(&path)?;
            if self.controller.plugin_loaded()? {
                return Ok(());
            }
        }

        Err(CoreError::Unsupported {
            capability: "hyprland_dimmer_plugin",
        })
    }

    fn list_windows(&self) -> Result<Vec<WindowEntry>, CoreError> {
        self.controller
            .list_windows()
            .map(|windows| windows.into_iter().map(map_window).collect())
    }

    fn active_window(&self) -> Result<Option<WindowEntry>, CoreError> {
        self.controller
            .active_window()
            .map(|window| window.map(map_window))
    }

    fn list_presets(&self) -> Result<Vec<String>, CoreError> {
        self.controller.list_presets()
    }

    fn list_active_filters(&self) -> Result<Vec<ActiveFilter>, CoreError> {
        self.controller
            .list_active_filters()
            .map(|filters| filters.into_iter().map(map_filter).collect())
    }

    fn apply(&self, address: &str, preset: &str, trial_seconds: u64) -> Result<(), CoreError> {
        self.controller.apply_filter(address, preset, trial_seconds)
    }

    fn confirm(&self) -> Result<(), CoreError> {
        self.controller.confirm_filter()
    }

    fn clear(&self, address: Option<&str>) -> Result<(), CoreError> {
        self.controller.clear_filter(address)
    }
}

fn map_window(window: HyprlandWindow) -> WindowEntry {
    let geometry = window.geometry_label();
    let visible = window.is_visible();
    WindowEntry {
        address: window.address,
        class: window.class,
        title: window.title,
        geometry,
        visible,
    }
}

fn map_filter(filter: HyprlandFilterState) -> ActiveFilter {
    ActiveFilter {
        address: filter.address,
        class: filter.class,
        title: filter.title,
        preset: filter.preset,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_labels_include_class_and_title() {
        let window = WindowEntry {
            address: "0x1".to_owned(),
            class: "firefox".to_owned(),
            title: "Docs".to_owned(),
            geometry: "800x600+0+0".to_owned(),
            visible: true,
        };
        assert_eq!(window.label(), "firefox — Docs");
        assert!(window.matches("FIRE"));
        assert!(window.matches("docs"));
        assert!(!window.matches("terminal"));
    }
}
