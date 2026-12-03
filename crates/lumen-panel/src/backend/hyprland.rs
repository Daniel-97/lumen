//! Hyprland adapter backed by the Lumen plugin and `hyprctl`.

use super::{ActiveFilter, CalibrationValues, DisplayCalibration, FilterBackend, WindowEntry};
use lumen_core::filters::{FilterParams, SystemFilterState};
use lumen_core::types::CoreError;
use lumen_linux::hyprland::{HyprlandController, HyprlandFilterState, HyprlandWindow};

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
    fn focus_panel(&self) -> Result<(), CoreError> {
        self.controller.focus_lumen_panel()
    }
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

    fn system_state(&self) -> Result<SystemFilterState, CoreError> {
        self.controller.system_filter_state()
    }

    fn display_calibration(&self) -> Result<Option<DisplayCalibration>, CoreError> {
        self.controller.configured_screen_shader().map(|shader| {
            shader.map(|shader| DisplayCalibration {
                name: shader.name,
                values: shader.vibrancy.map(|values| CalibrationValues {
                    saturation: values.saturation,
                    contrast: values.contrast,
                    temperature: values.warmth,
                }),
                replaced_by_system_filter: true,
            })
        })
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
        workspace: (window.workspace > 0).then(|| window.workspace.to_string()),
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
