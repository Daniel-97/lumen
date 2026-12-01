//! Panel state machine, independent from the UI toolkit.
//!
//! The Slint bridge reads this state to populate models and properties, and
//! forwards user actions through the public methods. Keeping the backend and
//! trial logic here makes the declarative UI replaceable without touching the
//! compositor adapter.

use std::time::{Duration, Instant};

use lumen_core::types::CoreError;
use lumen_linux::hyprland::{FilterParams, HyprlandScreenShader, HyprlandSystemState};

use crate::app_names::AppNames;
use crate::backend::{ActiveFilter, FilterBackend, HyprlandBackend, WindowEntry};
use crate::i18n::{Language, Notice, Preference};

/// Fixed trial duration used by the panel.
pub const TRIAL_SECONDS: u64 = 6;
const AUTO_REFRESH: Duration = Duration::from_secs(2);
const PARAM_UPDATE_INTERVAL: Duration = Duration::from_millis(100);
const TRIAL_RESET_DELAY: Duration = Duration::from_millis(1500);
const CUSTOM_PRESET: &str = "custom";

/// Target of the single trial tracked by the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrialTarget {
    /// A single window, by address.
    Window(String),
    /// The global system effect.
    System,
}

/// One trial currently shown in the panel.
pub struct PendingTrial {
    pub target: TrialTarget,
    pub label: String,
    pub preset: String,
    pub deadline: Instant,
}

impl PendingTrial {
    /// Seconds left before the trial expires.
    pub fn remaining_seconds(&self) -> f32 {
        self.deadline
            .saturating_duration_since(Instant::now())
            .as_secs_f32()
    }

    /// Fraction of the fixed trial still available, in `0.0..=1.0`.
    pub fn fraction(&self) -> f32 {
        (self.remaining_seconds() / TRIAL_SECONDS as f32).clamp(0.0, 1.0)
    }
}

/// Panel state and backend actions.
pub struct PanelState {
    backend: Box<dyn FilterBackend>,
    app_names: AppNames,
    windows: Vec<WindowEntry>,
    active_address: Option<String>,
    selected_address: Option<String>,
    system_selected: bool,
    system: HyprlandSystemState,
    screen_shader: Result<Option<HyprlandScreenShader>, CoreError>,
    presets: Vec<String>,
    selected_preset: Option<String>,
    filters: Vec<ActiveFilter>,
    initial_active: Option<String>,
    pending: Option<PendingTrial>,
    search: String,
    status: Notice,
    error: Option<Notice>,
    language_preference: Preference,
    language: Language,
    custom_params: FilterParams,
    params_dirty: bool,
    trial_restart_pending: bool,
    last_param_change: Instant,
    last_param_update: Instant,
    last_refresh: Instant,
}

impl PanelState {
    /// Creates the state, loads the plugin and performs the first refresh.
    pub fn new(initial_active: Option<String>) -> Self {
        let language_preference = Preference::load();
        let mut state = Self {
            backend: Box::new(HyprlandBackend::new()),
            app_names: AppNames::new(),
            windows: Vec::new(),
            active_address: initial_active.clone(),
            selected_address: initial_active.clone(),
            system_selected: false,
            system: HyprlandSystemState {
                active: false,
                confirmed: true,
                preset: String::new(),
                params: None,
                remaining_ms: 0,
            },
            screen_shader: Ok(None),
            presets: Vec::new(),
            selected_preset: None,
            filters: Vec::new(),
            initial_active,
            pending: None,
            search: String::new(),
            status: Notice::new("Ready."),
            error: None,
            language_preference,
            language: language_preference.language(),
            custom_params: FilterParams::NEUTRAL,
            params_dirty: false,
            trial_restart_pending: false,
            last_param_change: Instant::now(),
            last_param_update: Instant::now(),
            last_refresh: Instant::now(),
        };
        state.refresh_all();
        state
    }

    /// Loaded windows, already filtered to hide the panel itself.
    pub fn windows(&self) -> &[WindowEntry] {
        &self.windows
    }

    /// Preset names from the plugin.
    pub fn presets(&self) -> &[String] {
        &self.presets
    }

    /// Preset currently highlighted in the panel.
    pub fn selected_preset(&self) -> Option<&str> {
        self.selected_preset.as_deref()
    }

    /// Active filters from the plugin.
    pub fn filters(&self) -> &[ActiveFilter] {
        &self.filters
    }

    /// Current search query.
    pub fn search(&self) -> &str {
        &self.search
    }

    /// Currently focused window, when known.
    pub fn active_address(&self) -> Option<&str> {
        self.active_address.as_deref()
    }

    /// Window selected in the panel.
    pub fn selected_address(&self) -> Option<&str> {
        self.selected_address.as_deref()
    }

    /// True when the global system target is selected.
    pub const fn system_selected(&self) -> bool {
        self.system_selected
    }

    /// True while the global filter is enabled, even at neutral settings.
    pub const fn system_enabled(&self) -> bool {
        self.system.active
    }

    /// True while the global filter visibly changes the output.
    pub fn system_active(&self) -> bool {
        self.system.has_effect()
    }

    /// Preset label of the global effect, empty when no configuration exists.
    pub fn system_preset(&self) -> &str {
        &self.system.preset
    }

    /// The compositor's configured shader, independent of the current Lumen preset.
    pub fn screen_shader(&self) -> Result<Option<&HyprlandScreenShader>, &CoreError> {
        self.screen_shader.as_ref().map(Option::as_ref)
    }

    /// Manual filter parameters shown in the sliders.
    pub const fn custom_params(&self) -> FilterParams {
        self.custom_params
    }

    /// Pending trial, when any.
    pub fn pending(&self) -> Option<&PendingTrial> {
        self.pending.as_ref()
    }

    /// True while slider interaction postpones the trial reset.
    pub const fn trial_restart_pending(&self) -> bool {
        self.trial_restart_pending
    }

    /// True when the selected target and preset can be applied.
    pub fn can_apply(&self) -> bool {
        self.selected_preset.is_some() && (self.system_selected || self.selected_window().is_some())
    }

    /// Currently selected window, if the system target is not selected.
    pub fn selected_window(&self) -> Option<&WindowEntry> {
        if self.system_selected {
            return None;
        }
        let address = self.selected_address.as_deref()?;
        self.windows.iter().find(|window| window.address == address)
    }

    /// Active filter for `address`, if any.
    pub fn filter_for(&self, address: &str) -> Option<&ActiveFilter> {
        self.filters.iter().find(|filter| filter.address == address)
    }

    /// True when the selected target runs the custom preset.
    pub fn custom_active(&self) -> bool {
        if self.system_selected {
            return self.system.active && self.system.preset == CUSTOM_PRESET;
        }
        self.selected_address
            .as_deref()
            .and_then(|address| self.filter_for(address))
            .is_some_and(|filter| filter.preset == CUSTOM_PRESET)
    }

    /// Status line shown in the footer.
    pub fn status(&self) -> &str {
        self.status.render(self.language())
    }

    /// Last error, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_ref().map(|error| error.render(self.language()))
    }

    pub const fn language(&self) -> Language {
        self.language
    }

    pub const fn language_preference(&self) -> Preference {
        self.language_preference
    }

    pub fn set_language(&mut self, preference: Preference) {
        self.language_preference = preference;
        self.language = preference.language();
        if let Err(err) = preference.save() {
            self.set_error("Could not save language preference", err);
        }
    }

    /// Updates the search query.
    pub fn set_search(&mut self, query: String) {
        self.search = query;
    }

    /// Records an external error (for example the single-instance socket).
    pub fn note_error(&mut self, context: &str, err: impl std::fmt::Display) {
        self.set_error(context, err);
    }

    /// Refreshes every backend view.
    pub fn refresh_all(&mut self) {
        self.error = None;
        if let Err(err) = self.backend.ensure_ready() {
            self.set_error("Plugin unavailable", err);
        }
        self.refresh_windows();
        self.refresh_active();
        self.refresh_presets();
        self.refresh_filters();
        self.refresh_system();
        self.refresh_screen_shader();
        if !self.params_dirty && !self.trial_restart_pending {
            self.sync_custom_from_selection();
        }
        self.last_refresh = Instant::now();
    }

    /// Selects the focused window.
    pub fn select_active(&mut self) {
        if let Some(address) = self.active_address.clone() {
            self.select_window(&address);
        }
    }

    /// Selects a window by address.
    pub fn select_window(&mut self, address: &str) {
        let window = self
            .windows
            .iter()
            .find(|window| window.address == address)
            .cloned();
        let Some(window) = window else {
            return;
        };
        self.system_selected = false;
        self.selected_address = Some(window.address.clone());
        if let Some(filter) = self.filter_for(&window.address) {
            self.selected_preset = Some(filter.preset.clone());
        }
        self.params_dirty = false;
        self.trial_restart_pending = false;
        self.sync_custom_from_selection();
    }

    /// Selects the global system target.
    pub fn select_system(&mut self) {
        let _ = self.refresh_system();
        self.system_selected = true;
        self.refresh_screen_shader();
        self.selected_address = None;
        self.params_dirty = false;
        self.trial_restart_pending = false;
        self.selected_preset = (!self.system.preset.is_empty()).then(|| self.system.preset.clone());
        self.sync_custom_from_selection();
    }

    /// Selects the previous or next window in the filtered list.
    pub fn select_relative(&mut self, delta: isize) {
        let visible: Vec<WindowEntry> = self
            .windows
            .iter()
            .filter(|window| self.matches_search(window))
            .cloned()
            .collect();
        if visible.is_empty() {
            return;
        }

        if self.system_selected {
            let index = if delta < 0 { visible.len().saturating_sub(1) } else { 0 };
            let address = visible[index].address.clone();
            self.select_window(&address);
            return;
        }

        let current = self
            .selected_address
            .as_deref()
            .and_then(|address| visible.iter().position(|window| window.address == address));
        let next = match current {
            Some(index) => index
                .saturating_add_signed(delta)
                .checked_rem(visible.len())
                .unwrap_or(0),
            None => 0,
        };
        let address = visible[next].address.clone();
        self.select_window(&address);
    }

    /// Selects a preset by name.
    pub fn select_preset(&mut self, name: &str) {
        if !self.presets.iter().any(|known| known == name) {
            return;
        }
        self.selected_preset = Some(name.to_owned());
        if name == CUSTOM_PRESET {
            self.sync_custom_from_selection();
        }
        self.params_dirty = false;
        self.trial_restart_pending = false;
    }

    /// Applies the selected preset or custom parameters.
    pub fn apply_selected(&mut self) {
        let Some(preset) = self.selected_preset.clone() else {
            self.status = Notice::new("Select a preset.");
            return;
        };

        if self.system_selected {
            self.cancel_window_trial();
            let params = if preset == CUSTOM_PRESET {
                self.custom_params
            } else {
                FilterParams::NEUTRAL
            };
            match self.backend.apply_system(&preset, params, TRIAL_SECONDS) {
                Ok(()) => {
                    self.begin_system_trial(&preset);
                    self.params_dirty = false;
                    self.trial_restart_pending = false;
                    self.refresh_system();
                }
                Err(err) => self.set_error("Could not apply system filter", err),
            }
            return;
        }

        let Some(window) = self.selected_window().cloned() else {
            self.status = Notice::new("Select a window.");
            return;
        };

        // The panel tracks one trial at a time: a new apply cancels a pending
        // trial on a different target.
        self.cancel_window_trial_except(&window.address);
        self.cancel_system_trial();

        let result = if preset == CUSTOM_PRESET {
            self.backend
                .apply_custom(&window.address, self.custom_params, TRIAL_SECONDS)
        } else {
            self.backend.apply(&window.address, &preset, TRIAL_SECONDS)
        };
        match result {
            Ok(()) => {
                self.begin_window_trial(&window, &preset);
                self.params_dirty = false;
                self.trial_restart_pending = false;
                self.refresh_filters();
            }
            Err(err) => self.set_error("Could not apply filter", err),
        }
    }

    /// Records a slider change from the UI.
    pub fn on_custom_changed(&mut self, params: FilterParams) {
        self.custom_params = params;
        self.selected_preset = Some(CUSTOM_PRESET.to_owned());
        self.params_dirty = true;
        self.trial_restart_pending = true;
        self.last_param_change = Instant::now();
    }

    /// Removes a window's custom override or resets the sliders to neutral.
    pub fn reset_custom(&mut self) {
        self.params_dirty = false;
        self.trial_restart_pending = false;

        if !self.system_selected && self.custom_active()
            && let Some(address) = self.selected_address.clone()
        {
            self.remove_filter(&address);
            return;
        }

        self.custom_params = FilterParams::NEUTRAL;
        if self.custom_active() {
            self.params_dirty = true;
            self.trial_restart_pending = true;
            self.last_param_change = Instant::now();
        }
    }

    /// Confirms the pending trial.
    pub fn keep_pending(&mut self) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        self.params_dirty = false;
        self.trial_restart_pending = false;
        let target_system = matches!(pending.target, TrialTarget::System);
        let result = if target_system {
            self.backend.confirm_system()
        } else {
            self.backend.confirm()
        };
        match result {
            Ok(()) => {
                let message = if target_system { "System filter {0} kept." } else { "Filter {0} kept." };
                self.status = Notice::translated(|language| {
                    language.format(message, &[preset_label(language, &pending.preset)])
                });
            }
            Err(err) => self.set_error("Could not keep filter", err),
        }
        if target_system {
            self.refresh_system();
        } else {
            self.refresh_filters();
        }
    }

    /// Cancels the pending trial.
    pub fn revert_pending(&mut self) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        self.params_dirty = false;
        self.trial_restart_pending = false;
        let target_system = matches!(pending.target, TrialTarget::System);
        let result = match &pending.target {
            TrialTarget::System => self.backend.revert_system(),
            TrialTarget::Window(address) => self.backend.clear(Some(address)),
        };
        match result {
            Ok(()) => {
                self.status = Notice::new(if target_system {
                    "System filter canceled."
                } else {
                    "Filter canceled."
                });
            }
            Err(err) => self.set_error("Could not cancel filter", err),
        }
        if target_system {
            self.refresh_system();
        } else {
            self.refresh_filters();
        }
    }

    /// Removes one active filter.
    pub fn remove_filter(&mut self, address: &str) {
        match self.backend.clear(Some(address)) {
            Ok(()) => {
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.target == TrialTarget::Window(address.to_owned()))
                {
                    self.pending = None;
                    self.params_dirty = false;
                    self.trial_restart_pending = false;
                }
                self.status = Notice::new("Filter removed.");
                self.refresh_filters();
            }
            Err(err) => self.set_error("Could not remove filter", err),
        }
    }

    /// Removes the global effect and its saved configuration.
    pub fn remove_system(&mut self) {
        match self.backend.clear_system() {
            Ok(()) => {
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.target == TrialTarget::System)
                {
                    self.pending = None;
                    self.params_dirty = false;
                    self.trial_restart_pending = false;
                }
                self.status = Notice::new("System filter removed.");
                self.refresh_system();
            }
            Err(err) => self.set_error("Could not remove system filter", err),
        }
    }

    /// Removes the filter from the selected target, if any.
    pub fn reset_selected_filter(&mut self) {
        if self.system_selected {
            self.remove_system();
            return;
        }
        let Some(address) = self.selected_address.clone() else {
            return;
        };
        self.remove_filter(&address);
    }

    /// Toggles the global effect, preserving its preset when turned off.
    pub fn toggle_system(&mut self) {
        self.refresh_system();
        if self.system.active {
            match self.backend.set_system_enabled(false, 0) {
                Ok(()) => {
                    if self
                        .pending
                        .as_ref()
                        .is_some_and(|pending| pending.target == TrialTarget::System)
                    {
                        self.pending = None;
                        self.params_dirty = false;
                        self.trial_restart_pending = false;
                    }
                    self.status = Notice::new("System filter turned off.");
                    self.refresh_system();
                }
                Err(err) => self.set_error("Could not turn off system filter", err),
            }
            return;
        }

        if self.system.preset.is_empty() {
            self.select_system();
            self.status = Notice::new("Select a system preset.");
            return;
        }

        match self.backend.set_system_enabled(true, TRIAL_SECONDS) {
            Ok(()) => {
                self.cancel_window_trial();
                let preset = self.system.preset.clone();
                self.begin_system_trial(&preset);
                self.status = Notice::translated(|language| {
                    language.format("System filter {0} enabled.", &[preset_label(language, &preset)])
                });
                self.params_dirty = false;
                self.trial_restart_pending = false;
                self.refresh_system();
            }
            Err(err) => self.set_error("Could not turn on system filter", err),
        }
    }

    /// Removes every active window filter and the global system effect.
    pub fn clear_all_filters(&mut self) {
        let windows = self.backend.clear(None);
        let system = self.backend.clear_system();
        match (windows, system) {
            (Ok(()), Ok(())) => {
                self.pending = None;
                self.params_dirty = false;
                self.trial_restart_pending = false;
                self.status = Notice::new("All filters removed.");
                self.refresh_filters();
                self.refresh_system();
            }
            (Err(err), _) => self.set_error("Could not remove filters", err),
            (_, Err(err)) => self.set_error("Could not remove system filter", err),
        }
    }

    /// Runs the timers. Returns true when the UI should be refreshed.
    ///
    /// Idle panels only repaint on the 2 s backend refresh; the 10 Hz tick is
    /// reserved for a running countdown or active slider editing to keep CPU
    /// usage low while the window is covered or on another workspace.
    pub fn tick(&mut self) -> bool {
        let mut refresh = false;
        let previous_error = self.error.clone();

        if self.trial_restart_pending {
            self.maybe_restart_custom_trial();
            refresh = true;
        }
        if self.params_dirty && self.last_param_update.elapsed() >= PARAM_UPDATE_INTERVAL {
            self.push_custom_params(false);
            refresh = true;
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.target == TrialTarget::System)
        {
            // Only the plugin expires system trials. Repaint the full UI when
            // a rollback or an external action removes the pending trial.
            refresh |= self.refresh_system();
            refresh |= self.pending.is_none();
        }
        if self.pending.is_some() {
            let was_pending = self.pending.is_some();
            self.expire_pending_if_needed();
            // The countdown itself is a lightweight property update; only a
            // full model refresh is needed when the trial disappears.
            if was_pending && self.pending.is_none() {
                refresh = true;
            }
        }
        if self.last_refresh.elapsed() >= AUTO_REFRESH {
            let mut changed = self.refresh_windows();
            changed |= self.refresh_active();
            changed |= self.refresh_filters();
            changed |= self.refresh_system();
            changed |= self.refresh_screen_shader();
            self.last_refresh = Instant::now();
            refresh |= changed;
        }

        refresh || self.error != previous_error
    }

    fn matches_search(&self, window: &WindowEntry) -> bool {
        self.search.is_empty() || window.matches(&self.search)
    }

    fn set_error(&mut self, context: &str, err: impl std::fmt::Display) {
        let detail = err.to_string();
        self.error = Some(Notice::translated(|language| {
            format!("{}: {detail}", language.tr(context))
        }));
    }

    fn refresh_windows(&mut self) -> bool {
        match self.backend.list_windows() {
            Ok(windows) => {
                let mut windows: Vec<WindowEntry> = windows
                    .into_iter()
                    .filter(|window| !is_panel_window(window))
                    .collect();
                for window in &mut windows {
                    window.app_name = self.app_names.resolve(&window.class);
                    window.icon_path = self.app_names.resolve_icon(&window.class);
                }
                let changed = self.windows != windows;
                self.windows = windows;
                changed
            }
            Err(err) => {
                self.set_error("Could not list windows", err);
                false
            }
        }
    }

    fn refresh_active(&mut self) -> bool {
        let previous_active = self.active_address.clone();
        let previous_selected = self.selected_address.clone();
        match self.backend.active_window() {
            Ok(active) => {
                if self.active_address.as_deref().is_some_and(|address| {
                    !self.windows.iter().any(|window| window.address == address)
                }) {
                    self.active_address = None;
                }
                if let Some(active) = active.as_ref()
                    && !is_panel_window(active)
                    && self.windows.iter().any(|window| window.address == active.address)
                {
                    self.active_address = Some(active.address.clone());
                }

                if self.active_address.is_none() {
                    self.active_address = self
                        .initial_active
                        .clone()
                        .filter(|address| self.windows.iter().any(|window| &window.address == address));
                }

                let selected_is_valid = self.system_selected
                    || self.selected_address.as_deref().is_some_and(|address| {
                        self.windows.iter().any(|window| window.address == address)
                    });
                if !selected_is_valid {
                    self.selected_address = self
                        .active_address
                        .clone()
                        .or_else(|| self.windows.first().map(|window| window.address.clone()));
                    self.params_dirty = false;
                    self.trial_restart_pending = false;
                    self.sync_custom_from_selection();
                }
            }
            Err(err) => self.set_error("Could not read focused window", err),
        }
        self.active_address != previous_active || self.selected_address != previous_selected
    }

    fn refresh_presets(&mut self) {
        match self.backend.list_presets() {
            Ok(presets) => {
                self.presets = presets;
                let selected_is_valid = self
                    .selected_preset
                    .as_deref()
                    .is_some_and(|preset| self.presets.iter().any(|known| known == preset));
                if !selected_is_valid {
                    self.selected_preset = self.presets.first().cloned();
                    self.params_dirty = false;
                    self.trial_restart_pending = false;
                }
            }
            Err(err) => self.set_error("Could not list presets", err),
        }
    }

    fn refresh_filters(&mut self) -> bool {
        match self.backend.list_active_filters() {
            Ok(mut filters) => {
                for filter in &mut filters {
                    filter.app_name = self.app_names.resolve(&filter.class);
                }
                if filters == self.filters {
                    return false;
                }
                self.filters = filters;
                if !self.system_selected && !self.params_dirty && !self.trial_restart_pending {
                    self.sync_custom_from_selection();
                }
                true
            }
            Err(err) => {
                self.set_error("Could not list active filters", err);
                false
            }
        }
    }

    fn refresh_system(&mut self) -> bool {
        let state = match self.backend.system_state() {
            Ok(state) => state,
            Err(err) => {
                self.set_error("Could not read system filter state", err);
                return false;
            }
        };
        // Countdown ticks update the trial properties independently. Do not
        // rebuild the panel's models just because the remaining time changed.
        let changed = state.active != self.system.active
            || state.confirmed != self.system.confirmed
            || state.preset != self.system.preset
            || state.params != self.system.params;
        self.system = state;

        if self.system.trial_pending() {
            let deadline = Instant::now()
                .checked_add(Duration::from_millis(self.system.remaining_ms))
                .unwrap_or_else(Instant::now);
            if let Some(pending) = self
                .pending
                .as_mut()
                .filter(|pending| pending.target == TrialTarget::System)
            {
                pending.deadline = deadline;
                pending.preset.clone_from(&self.system.preset);
            } else if !self
                .pending
                .as_ref()
                .is_some_and(|pending| matches!(pending.target, TrialTarget::Window(_)))
            {
                self.pending = Some(PendingTrial {
                    target: TrialTarget::System,
                    label: String::new(),
                    preset: self.system.preset.clone(),
                    deadline,
                });
            }
        } else if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.target == TrialTarget::System)
        {
            self.pending = None;
            self.params_dirty = false;
            self.trial_restart_pending = false;
            self.status = Notice::new("System trial ended.");
        }

        if changed && self.system_selected && !self.params_dirty && !self.trial_restart_pending {
            self.sync_custom_from_selection();
        }

        changed
    }

    fn refresh_screen_shader(&mut self) -> bool {
        if !self.system_selected {
            return false;
        }
        let shader = self.backend.configured_screen_shader();
        let changed = shader != self.screen_shader;
        self.screen_shader = shader;
        changed
    }

    fn sync_custom_from_selection(&mut self) {
        let params = if self.system_selected {
            self.system.params
        } else {
            self.selected_window()
                .and_then(|window| self.filter_for(&window.address))
                .and_then(|filter| filter.params)
        };
        self.custom_params = params.unwrap_or(FilterParams::NEUTRAL);
    }

    fn begin_window_trial(&mut self, window: &WindowEntry, preset: &str) {
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(TRIAL_SECONDS))
            .unwrap_or_else(Instant::now);
        self.pending = Some(PendingTrial {
            target: TrialTarget::Window(window.address.clone()),
            label: window.label(),
            preset: preset.to_owned(),
            deadline,
        });
        self.status = Notice::translated(|language| {
            language.format("Testing {0} on {1}.", &[preset_label(language, preset), &window.label()])
        });
    }

    fn begin_system_trial(&mut self, preset: &str) {
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(TRIAL_SECONDS))
            .unwrap_or_else(Instant::now);
        self.pending = Some(PendingTrial {
            target: TrialTarget::System,
            label: String::new(),
            preset: preset.to_owned(),
            deadline,
        });
        self.status = Notice::translated(|language| {
            language.format("Testing {0} system-wide.", &[preset_label(language, preset)])
        });
    }

    fn cancel_window_trial_except(&mut self, address: &str) {
        let target = self.pending.as_ref().and_then(|pending| match &pending.target {
            TrialTarget::Window(pending_address) if pending_address != address => {
                Some(pending_address.clone())
            }
            _ => None,
        });
        if let Some(address) = target {
            let _ = self.backend.clear(Some(&address));
            self.pending = None;
            self.params_dirty = false;
            self.trial_restart_pending = false;
        }
    }

    fn cancel_window_trial(&mut self) {
        let target = self.pending.as_ref().and_then(|pending| match &pending.target {
            TrialTarget::Window(address) => Some(address.clone()),
            TrialTarget::System => None,
        });
        if let Some(address) = target {
            let _ = self.backend.clear(Some(&address));
            self.pending = None;
            self.params_dirty = false;
            self.trial_restart_pending = false;
        }
    }

    fn cancel_system_trial(&mut self) {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.target == TrialTarget::System)
        {
            let _ = self.backend.revert_system();
            self.pending = None;
            self.params_dirty = false;
            self.trial_restart_pending = false;
        }
    }

    fn expire_pending_if_needed(&mut self) {
        if self.trial_restart_pending {
            return;
        }
        let Some(pending) = self.pending.as_ref() else {
            return;
        };
        let TrialTarget::Window(address) = &pending.target else {
            return;
        };
        if Instant::now() < pending.deadline {
            return;
        }

        let result = self.backend.clear(Some(address));
        self.pending = None;
        match result {
            Ok(()) => self.status = Notice::new("Trial expired: filter removed."),
            Err(err) => self.set_error("Could not remove trial filter", err),
        }
        self.refresh_filters();
    }

    fn maybe_restart_custom_trial(&mut self) {
        if !self.trial_restart_pending {
            return;
        }
        if self.selected_preset.as_deref() != Some(CUSTOM_PRESET) {
            self.trial_restart_pending = false;
            return;
        }
        if self.last_param_change.elapsed() < TRIAL_RESET_DELAY {
            return;
        }
        self.push_custom_params(true);
    }

    fn push_custom_params(&mut self, restart_trial: bool) {
        self.params_dirty = false;
        self.last_param_update = Instant::now();

        if self.system_selected {
            let active_custom = self.system.active && self.system.preset == CUSTOM_PRESET;
            let result = if active_custom {
                let trial_seconds = if restart_trial || !self.system.trial_pending() {
                    TRIAL_SECONDS
                } else {
                    0
                };
                self.backend.update_system(self.custom_params, trial_seconds)
            } else {
                self.backend
                    .apply_system(CUSTOM_PRESET, self.custom_params, TRIAL_SECONDS)
            };
            match result {
                Ok(()) => {
                    if restart_trial {
                        self.trial_restart_pending = false;
                        if active_custom {
                            self.reset_pending_deadline(&TrialTarget::System);
                        } else {
                            self.begin_system_trial(CUSTOM_PRESET);
                        }
                    }
                    self.refresh_system();
                }
                Err(err) => {
                    self.trial_restart_pending = false;
                    self.params_dirty = false;
                    self.set_error("Could not apply custom filter", err);
                }
            }
            return;
        }

        let Some(window) = self.selected_window().cloned() else {
            self.trial_restart_pending = false;
            return;
        };
        let active_custom = self
            .filter_for(&window.address)
            .is_some_and(|filter| filter.preset == CUSTOM_PRESET);

        if active_custom {
            let result = if restart_trial {
                self.backend
                    .update_custom(&window.address, self.custom_params, TRIAL_SECONDS)
            } else {
                self.backend
                    .refresh_custom(&window.address, self.custom_params)
            };
            match result {
                Ok(()) => {
                    if restart_trial {
                        self.trial_restart_pending = false;
                        self.reset_pending_deadline(&TrialTarget::Window(window.address.clone()));
                    }
                }
                Err(_) => {
                    if self.restart_custom_filter(&window) && restart_trial {
                        self.trial_restart_pending = false;
                    }
                }
            }
        } else if self.restart_custom_filter(&window) && restart_trial {
            self.trial_restart_pending = false;
        }
    }

    fn restart_custom_filter(&mut self, window: &WindowEntry) -> bool {
        match self
            .backend
            .apply_custom(&window.address, self.custom_params, TRIAL_SECONDS)
        {
            Ok(()) => {
                self.begin_window_trial(window, CUSTOM_PRESET);
                self.refresh_filters();
                true
            }
            Err(err) => {
                self.trial_restart_pending = false;
                self.params_dirty = false;
                self.set_error("Could not apply custom filter", err);
                false
            }
        }
    }

    fn reset_pending_deadline(&mut self, target: &TrialTarget) {
        if let Some(pending) = self.pending.as_mut().filter(|pending| pending.target == *target) {
            pending.deadline = Instant::now()
                .checked_add(Duration::from_secs(TRIAL_SECONDS))
                .unwrap_or_else(Instant::now);
        }
    }
}

/// Human-readable preset name.
pub fn preset_label(language: Language, name: &str) -> &str {
    let label = match name {
        "neutral" => "Neutral",
        "night" => "Night",
        "ultradark" => "Ultra dark",
        "ereader" => "Reading",
        "shadow" => "Lift shadows",
        "invert" => "Invert colors",
        "crt" => "CRT",
        "comic" => "Comic",
        CUSTOM_PRESET => "Custom",
        _ => name,
    };
    language.tr(label)
}

fn is_panel_window(window: &WindowEntry) -> bool {
    window.class.eq_ignore_ascii_case("lumen-panel")
        || window.class.eq_ignore_ascii_case("Lumen")
        || window
            .title
            .contains("Lumen — filtri per finestra")
        || window.title.contains("Lumen — window filters")
}
