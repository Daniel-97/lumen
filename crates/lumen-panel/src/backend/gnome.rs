//! GNOME Shell extension bridge. Only implemented capabilities are exposed.
use std::sync::Mutex;
use std::time::Duration;

use lumen_core::filters::{FilterParams, SystemFilterState};
use lumen_core::types::CoreError;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use zbus::blocking::{Connection, Proxy, connection::Builder};

use super::{ActiveFilter, FilterBackend, WindowEntry};

const BUS: &str = "io.github.lumen.Gnome";
const PATH: &str = "/io/github/lumen/Gnome";

/// Adapter for the versioned session-bus API exposed by lumen@lumen.
#[derive(Default)]
pub struct GnomeBackend {
    connection: Mutex<Option<Connection>>,
}

fn failure(error: impl std::fmt::Display) -> CoreError {
    CoreError::BackendFailure {
        backend: "gnome",
        detail: format!("{error}. Enable the Lumen GNOME Shell extension (lumen@lumen)."),
    }
}

#[derive(Deserialize)]
struct Hello {
    version: u32,
    system: bool,
    presets: Vec<String>,
    generation: Option<String>,
}

#[derive(Deserialize)]
struct Window {
    id: String,
    class: String,
    title: String,
    geometry: String,
    workspace: Option<String>,
    visible: bool,
}

impl From<Window> for WindowEntry {
    fn from(window: Window) -> Self {
        Self {
            address: window.id,
            class: window.class,
            app_name: String::new(),
            icon_path: None,
            title: window.title,
            geometry: window.geometry,
            workspace: window.workspace,
            visible: window.visible,
        }
    }
}

#[derive(Deserialize)]
struct Filter {
    #[serde(flatten)]
    window: Window,
    preset: String,
    params: Option<[f32; 4]>,
}

#[derive(Deserialize)]
struct System {
    active: bool,
    confirmed: bool,
    preset: String,
    params: Option<[f32; 4]>,
    remaining_ms: u64,
}

impl TryFrom<System> for SystemFilterState {
    type Error = CoreError;

    fn try_from(state: System) -> Result<Self, CoreError> {
        let params = state.params.map(|p| FilterParams {
            brightness: p[0],
            contrast: p[1],
            saturation: p[2],
            temperature: p[3],
        });
        if params.is_some_and(|p| !p.is_valid()) || (state.preset == "custom" && params.is_none()) {
            return Err(failure("Invalid GNOME system filter state"));
        }
        Ok(Self {
            active: state.active,
            confirmed: state.confirmed,
            preset: state.preset,
            params,
            remaining_ms: state.remaining_ms,
        })
    }
}

impl GnomeBackend {
    fn request<T: DeserializeOwned>(&self, request: Value) -> Result<T, CoreError> {
        let mut connection = self.connection.lock().map_err(failure)?;
        if connection.is_none() {
            *connection = Some(
                Builder::session()
                    .map_err(failure)?
                    .method_timeout(Duration::from_secs(2))
                    .build()
                    .map_err(failure)?,
            );
        }
        let connection = connection
            .as_ref()
            .ok_or_else(|| failure("No session bus"))?;
        let proxy = Proxy::new(connection, BUS, PATH, BUS).map_err(failure)?;
        let reply: String = proxy
            .call("Request", &(request.to_string(),))
            .map_err(failure)?;
        if reply.len() > 1024 * 1024 {
            return Err(failure("GNOME response too large"));
        }
        serde_json::from_str(&reply).map_err(failure)
    }

    fn update(&self, id: &str, params: FilterParams, trial: u64) -> Result<(), CoreError> {
        let params = checked_params(params)?;
        self.request(json!({"op":"update", "id":id, "params":params, "trial":trial}))
    }
}

fn checked_params(params: FilterParams) -> Result<[f32; 4], CoreError> {
    if !params.is_valid() {
        return Err(failure("Invalid filter parameters"));
    }
    Ok([
        params.brightness,
        params.contrast,
        params.saturation,
        params.temperature,
    ])
}

impl FilterBackend for GnomeBackend {
    fn session_generation(&self) -> Result<Option<String>, CoreError> {
        let hello: Hello = self.request(json!({"op":"hello"}))?;
        if hello.version != 2
            || !hello.system
            || hello
                .generation
                .as_ref()
                .is_none_or(|generation| generation.is_empty())
        {
            return Err(failure(
                "Incompatible GNOME extension: update it and log out/in",
            ));
        }
        Ok(hello.generation)
    }
    fn supports_system_filter(&self) -> bool {
        true
    }

    fn ensure_ready(&self) -> Result<(), CoreError> {
        self.session_generation().map(|_| ())
    }

    fn focus_panel(&self) -> Result<(), CoreError> {
        self.request(json!({"op":"focus_panel"}))
    }

    fn list_windows(&self) -> Result<Vec<WindowEntry>, CoreError> {
        let windows: Vec<Window> = self.request(json!({"op":"windows"}))?;
        Ok(windows.into_iter().map(Into::into).collect())
    }

    fn active_window(&self) -> Result<Option<WindowEntry>, CoreError> {
        let window: Option<Window> = self.request(json!({"op":"active"}))?;
        Ok(window.map(Into::into))
    }

    fn list_presets(&self) -> Result<Vec<String>, CoreError> {
        let hello: Hello = self.request(json!({"op":"hello"}))?;
        Ok(hello.presets)
    }

    fn list_active_filters(&self) -> Result<Vec<ActiveFilter>, CoreError> {
        let filters: Vec<Filter> = self.request(json!({"op":"filters"}))?;
        filters
            .into_iter()
            .map(|filter| {
                let params = filter.params.map(|p| FilterParams {
                    brightness: p[0],
                    contrast: p[1],
                    saturation: p[2],
                    temperature: p[3],
                });
                if params.is_some_and(|p| !p.is_valid()) {
                    return Err(failure("Invalid GNOME filter state"));
                }
                Ok(ActiveFilter {
                    address: filter.window.id,
                    class: filter.window.class,
                    app_name: String::new(),
                    title: filter.window.title,
                    preset: filter.preset,
                    params,
                })
            })
            .collect()
    }

    fn apply(&self, id: &str, preset: &str, trial_seconds: u64) -> Result<(), CoreError> {
        self.apply_custom_preset(id, preset, FilterParams::NEUTRAL, trial_seconds)
    }

    fn apply_custom(
        &self,
        id: &str,
        params: FilterParams,
        trial_seconds: u64,
    ) -> Result<(), CoreError> {
        self.apply_custom_preset(id, "custom", params, trial_seconds)
    }

    fn refresh_custom(&self, id: &str, params: FilterParams) -> Result<(), CoreError> {
        self.update(id, params, 0)
    }

    fn update_custom(
        &self,
        id: &str,
        params: FilterParams,
        trial_seconds: u64,
    ) -> Result<(), CoreError> {
        self.update(id, params, trial_seconds)
    }

    fn confirm(&self, id: &str) -> Result<(), CoreError> {
        self.request(json!({"op":"confirm", "id":id}))
    }

    fn clear(&self, id: Option<&str>) -> Result<(), CoreError> {
        self.request(json!({"op":"clear", "id":id}))
    }

    fn system_state(&self) -> Result<SystemFilterState, CoreError> {
        let state: System = self.request(json!({"op":"system_state"}))?;
        state.try_into()
    }
    fn apply_system(
        &self,
        preset: &str,
        params: FilterParams,
        trial: u64,
    ) -> Result<(), CoreError> {
        let params = checked_params(params)?;
        self.request(json!({"op":"system_apply", "preset":preset, "params":params, "trial":trial}))
    }
    fn update_system(&self, params: FilterParams, trial: u64) -> Result<(), CoreError> {
        let params = checked_params(params)?;
        self.request(json!({"op":"system_update", "params":params, "trial":trial}))
    }
    fn confirm_system(&self) -> Result<(), CoreError> {
        self.request(json!({"op":"system_confirm"}))
    }
    fn set_system_enabled(&self, enabled: bool, trial: u64) -> Result<(), CoreError> {
        self.request(json!({"op":"system_enabled", "enabled":enabled, "trial":trial}))
    }
    fn revert_system(&self) -> Result<(), CoreError> {
        self.request(json!({"op":"system_revert"}))
    }
    fn clear_system(&self) -> Result<(), CoreError> {
        self.request(json!({"op":"system_clear"}))
    }
}

impl GnomeBackend {
    fn apply_custom_preset(
        &self,
        id: &str,
        preset: &str,
        params: FilterParams,
        trial: u64,
    ) -> Result<(), CoreError> {
        let params = checked_params(params)?;
        self.request(
            json!({"op":"apply", "id":id, "preset":preset, "params":params, "trial":trial}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_parameters_never_reach_the_bus() {
        let backend = GnomeBackend::default();
        let params = FilterParams {
            brightness: f32::NAN,
            ..FilterParams::NEUTRAL
        };
        assert!(backend.apply_custom("opaque", params, 6).is_err());
        assert!(backend.supports_system_filter());
        assert!(backend.apply_system("custom", params, 6).is_err());
        assert!(backend.update_system(params, 6).is_err());
    }

    #[test]
    fn system_mapping_preserves_trial_and_rejects_missing_custom_params() {
        let state = System {
            active: true,
            confirmed: false,
            preset: "custom".into(),
            params: Some([0.75, 1.0, 1.0, 0.0]),
            remaining_ms: 5500,
        };
        assert!(
            SystemFilterState::try_from(state)
                .is_ok_and(|s| s.trial_pending() && s.remaining_ms == 5500)
        );
        let state = System {
            active: false,
            confirmed: true,
            preset: "custom".into(),
            params: None,
            remaining_ms: 0,
        };
        assert!(SystemFilterState::try_from(state).is_err());
    }

    #[test]
    fn window_mapping_preserves_opaque_ids() {
        let window: Result<Window, _> = serde_json::from_value(json!({
            "id":"epoch:42", "class":"org.gnome.TextEditor", "title":"日本語",
            "geometry":"600x400+10+20", "workspace":"2", "visible":true
        }));
        let entry = window.map(WindowEntry::from);
        assert!(entry.is_ok_and(|w| w.address == "epoch:42" && w.title == "日本語"));
    }
}
