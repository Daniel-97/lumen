//! Activation tests with no compositor or plugin.
use super::*;

#[derive(Default)]
struct TestBackend {
    updates: std::sync::Arc<std::sync::Mutex<Vec<u64>>>,
}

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
        workspace: Some("1".to_owned()),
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
        Ok(vec![ActiveFilter {
            address: "first".to_owned(),
            class: "test".to_owned(),
            app_name: "Test".to_owned(),
            title: "first".to_owned(),
            preset: "custom".to_owned(),
            params: Some(FilterParams::NEUTRAL),
        }])
    }
    fn system_state(&self) -> Result<SystemFilterState, CoreError> {
        Ok(SystemFilterState {
            active: false,
            confirmed: true,
            preset: String::new(),
            params: None,
            remaining_ms: 0,
        })
    }
    fn update_custom(&self, _: &str, _: FilterParams, trial_seconds: u64) -> Result<(), CoreError> {
        self.updates
            .lock()
            .map_err(|_| CoreError::Unsupported {
                capability: "test_lock",
            })?
            .push(trial_seconds);
        Ok(())
    }
    no_effect! {
        apply(address: &str, preset: &str, trial_seconds: u64);
        apply_custom(address: &str, params: FilterParams, trial_seconds: u64);
        refresh_custom(address: &str, params: FilterParams);
        confirm(address: &str);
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
fn sidebar_view_combines_search_and_own_filters_without_changing_target() {
    let mut state = PanelState::new(Box::new(TestBackend::default()), Some("second".to_owned()));
    assert!(!state.only_filtered());
    state.system.active = true;
    state.system.preset = "night".to_owned();
    let filters = state.filters.clone();
    state.set_only_filtered(true);
    assert_eq!(state.selected_address(), Some("second"));
    assert_eq!(state.filters, filters);
    assert!(state.matches_window_view(&window("first")));
    assert!(!state.matches_window_view(&window("second")));

    state.set_search("SECOND".to_owned());
    assert!(!state.matches_window_view(&window("first")));
    assert!(!state.matches_window_view(&window("second")));
    state.set_only_filtered(false);
    assert!(state.matches_window_view(&window("second")));
    assert_eq!(state.selected_address(), Some("second"));

    state.set_search(String::new());
    state.set_only_filtered(true);
    state.select_relative(1);
    assert_eq!(state.selected_address(), Some("first"));
    state.select_relative(1);
    assert_eq!(state.selected_address(), Some("first"));
    state.filters.clear();
    assert!(!state.matches_window_view(&window("first")));
    state.select_relative(-1);
    assert_eq!(state.selected_address(), Some("first"));
}

#[test]
fn activation_is_backend_injected_and_preserves_a_pending_trial() {
    let mut state = PanelState::new(Box::new(TestBackend::default()), Some("second".to_owned()));
    assert_eq!(state.selected_address(), Some("second"));
    assert_eq!(state.calibration(), Ok(None));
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
    let mut state = PanelState::new(Box::new(TestBackend::default()), Some("second".to_owned()));
    state.activate_target(None);
    state.activate_target(Some("closed"));
    assert_eq!(state.selected_address(), Some("second"));
    state.open_preset_dialog();
    state.activate_target(Some("first"));
    assert_eq!(state.selected_address(), Some("second"));
    assert!(state.preset_dialog_open());
}

#[test]
fn editing_kept_custom_starts_a_backend_and_ui_trial() {
    let backend = TestBackend::default();
    let updates = backend.updates.clone();
    let mut state = PanelState::new(Box::new(backend), Some("first".to_owned()));
    assert!(state.pending().is_none());
    state.on_custom_changed(FilterParams {
        brightness: 0.6,
        ..FilterParams::NEUTRAL
    });
    state.push_custom_params(false);
    assert!(
        state
            .pending()
            .is_some_and(|pending| pending.target == TrialTarget::Window("first".to_owned()))
    );
    assert_eq!(
        updates
            .lock()
            .ok()
            .as_deref()
            .map(|updates| updates.as_slice()),
        Some(&[TRIAL_SECONDS][..])
    );
}

#[test]
fn save_dialog_keeps_its_snapshot_after_the_trial_expires() {
    let mut state = PanelState::new(Box::new(TestBackend::default()), Some("first".to_owned()));
    let params = FilterParams {
        brightness: 0.6,
        ..FilterParams::NEUTRAL
    };
    state.custom_params = params;
    state.open_preset_dialog();
    state.custom_params = FilterParams::NEUTRAL;
    assert_eq!(state.preset_dialog_params, Some(params));
    assert!(state.preset_values_summary().contains("60%"));
}

#[test]
fn a_failed_library_load_blocks_saving_without_touching_the_file() {
    let mut state = PanelState::new(Box::new(TestBackend::default()), Some("first".to_owned()));
    state.preset_load_error = Some("damaged file".to_owned());
    let previous = state.user_presets.clone();
    state.open_preset_dialog();
    state.save_user_preset("New preset");
    assert_eq!(state.user_presets, previous);
    assert!(state.preset_dialog_error().is_some());
    assert!(state.preset_dialog_open());
}
