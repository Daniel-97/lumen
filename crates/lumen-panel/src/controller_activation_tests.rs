//! Activation tests with no compositor or plugin.
use super::*;

struct TestBackend;

macro_rules! no_effect {
    ($($name:ident($($arg:ident: $ty:ty),*);)*) => {$(
        fn $name(&self, $($arg: $ty),*) -> Result<(), CoreError> {
            $(let _ = $arg;)*
            Err(CoreError::Unsupported { capability: "test_no_effects" })
        }
    )*};
}

fn window(id: &str) -> WindowEntry {
    WindowEntry {
        address: id.to_owned(),
        class: "test".to_owned(),
        app_name: "Test".to_owned(),
        icon_path: None,
        title: id.to_owned(),
        geometry: "800x600+0+0".to_owned(),
        workspace: 1,
        visible: true,
    }
}

impl FilterBackend for TestBackend {
    fn ensure_ready(&self) -> Result<(), CoreError> {
        Ok(())
    }
    fn list_windows(&self) -> Result<Vec<WindowEntry>, CoreError> {
        Ok(vec![window("first"), window("second")])
    }
    fn active_window(&self) -> Result<Option<WindowEntry>, CoreError> {
        Ok(Some(window("first")))
    }
    fn list_presets(&self) -> Result<Vec<String>, CoreError> {
        Ok(vec!["night".to_owned()])
    }
    fn list_active_filters(&self) -> Result<Vec<ActiveFilter>, CoreError> {
        Ok(Vec::new())
    }
    fn system_state(&self) -> Result<HyprlandSystemState, CoreError> {
        Ok(HyprlandSystemState {
            active: false,
            confirmed: true,
            preset: String::new(),
            params: None,
            remaining_ms: 0,
        })
    }
    fn configured_screen_shader(&self) -> Result<Option<HyprlandScreenShader>, CoreError> {
        Ok(None)
    }
    no_effect! {
        apply(address: &str, preset: &str, trial_seconds: u64);
        apply_custom(address: &str, params: FilterParams, trial_seconds: u64);
        refresh_custom(address: &str, params: FilterParams);
        update_custom(address: &str, params: FilterParams, trial_seconds: u64);
        confirm();
        clear(address: Option<&str>);
        apply_system(preset: &str, params: FilterParams, trial_seconds: u64);
        update_system(params: FilterParams, trial_seconds: u64);
        confirm_system();
        set_system_enabled(enabled: bool, trial_seconds: u64);
        revert_system();
        clear_system();
    }
}

#[test]
fn activation_is_backend_injected_and_preserves_a_pending_trial() {
    let mut state = PanelState::new(Box::new(TestBackend), Some("second".to_owned()));
    assert_eq!(state.selected_address(), Some("second"));
    state.pending = Some(PendingTrial {
        target: TrialTarget::Window("second".to_owned()),
        label: "second".to_owned(),
        preset: "night".to_owned(),
        deadline: Instant::now(),
    });
    let deadline = state.pending.as_ref().map(|pending| pending.deadline);
    state.set_search("hidden".to_owned());
    state.activate_target(Some("first"));
    assert_eq!(state.selected_address(), Some("first"));
    assert!(state.search().is_empty());
    assert_eq!(
        state.pending.as_ref().map(|pending| pending.deadline),
        deadline
    );
}

#[test]
fn missing_targets_and_open_dialogs_preserve_selection() {
    let mut state = PanelState::new(Box::new(TestBackend), Some("second".to_owned()));
    state.activate_target(None);
    state.activate_target(Some("closed"));
    assert_eq!(state.selected_address(), Some("second"));
    state.open_preset_dialog();
    state.activate_target(Some("first"));
    assert_eq!(state.selected_address(), Some("second"));
    assert!(state.preset_dialog_open());
}
