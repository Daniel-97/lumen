//! Backend abstraction and Hyprland implementation for the portable panel.

use std::path::PathBuf;

use lumen_core::types::CoreError;
use lumen_linux::hyprland::{
    FilterParams, HyprlandController, HyprlandFilterState, HyprlandScreenShader,
    HyprlandSystemState, HyprlandWindow,
};

/// One window shown in the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowEntry {
    pub address: String,
    pub class: String,
    pub app_name: String,
    pub icon_path: Option<PathBuf>,
    pub title: String,
    pub geometry: String,
    pub workspace: i64,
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
        let name = if self.app_name.is_empty() {
            &self.class
        } else {
            &self.app_name
        };
        format!("{name} — {}", self.title)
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
    /// Manual parameters, present for the `custom` preset.
    pub params: Option<FilterParams>,
}

/// Compositor-independent operations needed by the panel.
pub trait FilterBackend: Send + Sync {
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
    fn system_state(&self) -> Result<HyprlandSystemState, CoreError>;
    fn configured_screen_shader(&self) -> Result<Option<HyprlandScreenShader>, CoreError>;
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

/// Hyprland adapter backed by the Lumen plugin and `hyprctl`.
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
    fn activation_target(&self) -> Result<Option<WindowEntry>, CoreError> {
        let active = self.controller.active_window()?;
        if active
            .as_ref()
            .is_some_and(|window| is_panel_app(&window.class))
        {
            return Ok(None);
        }
        if let Some(window) = active
            && window.mapped
            && !window.hidden
            && !is_launcher(&window.class)
        {
            return Ok(Some(map_window(window)));
        }
        Ok(self
            .controller
            .focus_history()?
            .into_iter()
            .find(|window| {
                window.mapped
                    && !window.hidden
                    && !is_panel_app(&window.class)
                    && !is_launcher(&window.class)
            })
            .map(map_window))
    }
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
            capability: "hyprland_lumen_plugin",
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

    fn apply_custom(
        &self,
        address: &str,
        params: FilterParams,
        trial_seconds: u64,
    ) -> Result<(), CoreError> {
        self.controller
            .apply_custom_filter(address, params, trial_seconds)
    }

    fn refresh_custom(&self, address: &str, params: FilterParams) -> Result<(), CoreError> {
        self.controller.refresh_custom_filter(address, params)
    }

    fn update_custom(
        &self,
        address: &str,
        params: FilterParams,
        trial_seconds: u64,
    ) -> Result<(), CoreError> {
        self.controller
            .update_custom_filter(address, params, trial_seconds)
    }

    fn confirm(&self, address: &str) -> Result<(), CoreError> {
        self.controller.confirm_window_filter(address)
    }

    fn clear(&self, address: Option<&str>) -> Result<(), CoreError> {
        self.controller.clear_filter(address)
    }

    fn system_state(&self) -> Result<HyprlandSystemState, CoreError> {
        self.controller.system_filter_state()
    }

    fn configured_screen_shader(&self) -> Result<Option<HyprlandScreenShader>, CoreError> {
        self.controller.configured_screen_shader()
    }

    fn apply_system(
        &self,
        preset: &str,
        params: FilterParams,
        trial_seconds: u64,
    ) -> Result<(), CoreError> {
        self.controller
            .apply_system_filter(preset, params, trial_seconds)
    }

    fn update_system(&self, params: FilterParams, trial_seconds: u64) -> Result<(), CoreError> {
        self.controller.update_system_filter(params, trial_seconds)
    }

    fn confirm_system(&self) -> Result<(), CoreError> {
        self.controller.confirm_system_filter()
    }

    fn set_system_enabled(&self, enabled: bool, trial_seconds: u64) -> Result<(), CoreError> {
        self.controller
            .set_system_filter_enabled(enabled, trial_seconds)
    }

    fn revert_system(&self) -> Result<(), CoreError> {
        self.controller.revert_system_filter()
    }

    fn clear_system(&self) -> Result<(), CoreError> {
        self.controller.clear_system_filter()
    }
}

fn is_panel_app(class: &str) -> bool {
    class.eq_ignore_ascii_case("lumen-panel") || class.eq_ignore_ascii_case("Lumen")
}

fn is_launcher(class: &str) -> bool {
    // shortcut: known window-based launchers only, extend when another app ID is reported.
    ["rofi", "wofi", "fuzzel", "walker", "tofi", "anyrun"]
        .iter()
        .any(|launcher| class.eq_ignore_ascii_case(launcher))
}

fn map_window(window: HyprlandWindow) -> WindowEntry {
    let geometry = window.geometry_label();
    let visible = window.is_visible();
    WindowEntry {
        address: window.address,
        class: window.class,
        app_name: String::new(),
        icon_path: None,
        title: window.title,
        geometry,
        workspace: window.workspace,
        visible,
    }
}

fn map_filter(filter: HyprlandFilterState) -> ActiveFilter {
    ActiveFilter {
        address: filter.address,
        class: filter.class,
        app_name: String::new(),
        title: filter.title,
        preset: filter.preset,
        params: filter.params,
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
            app_name: "Firefox".to_owned(),
            icon_path: None,
            title: "Docs".to_owned(),
            geometry: "800x600+0+0".to_owned(),
            workspace: 2,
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
