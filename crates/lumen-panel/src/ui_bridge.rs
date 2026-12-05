//! Bridge between the Slint UI and [`PanelState`].
//!
//! Slint properties and models are rebuilt from the controller state after each
//! action and on a 50 ms timer. The timer also drives the trial countdown and
//! polls the single-instance socket. App icons are loaded here on the UI thread;
//! preset thumbnails are drawn declaratively in `app.slint`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::Duration;

use slint::{Color, ComponentHandle, Image, ModelRc, VecModel};

use crate::appearance::ThemePreference;
use crate::backend::WindowEntry;
use crate::controller::{PanelState, PresetTab, TrialTarget, preset_label};
use crate::i18n::{Language, Preference};
use crate::instance::ShowRequest;
use crate::presets::params_match;
use crate::preview;
use crate::{MainWindow, PresetRow, WindowRow};

const TICK_MS: u64 = 50;

/// Runtime handles that must stay alive until the Slint event loop exits.
pub struct PanelRuntime {
    _timer: slint::Timer,
}

#[derive(Default)]
struct IconCache {
    icons: HashMap<PathBuf, Image>,
}

impl IconCache {
    fn icon_for(&mut self, path: &Path) -> Image {
        if let Some(icon) = self.icons.get(path) {
            return icon.clone();
        }
        let icon = Image::load_from_path(path).unwrap_or_default();
        self.icons.insert(path.to_path_buf(), icon.clone());
        icon
    }
}

/// Binds callbacks, initial data and the periodic timer to the window.
pub fn bind(
    ui: &MainWindow,
    mut state: PanelState,
    show_requested: Receiver<ShowRequest>,
) -> std::io::Result<PanelRuntime> {
    let icons = Rc::new(RefCell::new(IconCache::default()));
    let mut language = state.language();
    let _ = slint::select_bundled_translation(language.code());
    sync_ui(ui, &state, &mut icons.borrow_mut());
    let weak = ui.as_weak();
    ui.set_tray_enabled(crate::tray::enabled());
    ui.on_tray_changed({
        let weak = weak.clone();
        move |enabled| {
            if let Some(ui) = weak.upgrade() {
                if let Err(err) = crate::tray::set_enabled(enabled) {
                    ui.set_error(err.to_string().into());
                }
                ui.set_tray_enabled(crate::tray::enabled());
            }
        }
    });
    let (actions, inbox) = mpsc::sync_channel::<Action>(128);
    let (snapshots, updates) = mpsc::sync_channel::<PanelState>(1);
    let mut snapshot = Some(state.clone());
    std::thread::Builder::new()
        .name("lumen-controller".to_owned())
        .spawn(move || {
            let mut dirty = false;
            loop {
                match inbox.recv_timeout(Duration::from_millis(TICK_MS)) {
                    Ok(action) => {
                        action(&mut state);
                        dirty = true;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
                // Drain a bounded batch so repeated slider events coalesce before IPC.
                for action in inbox.try_iter().take(127) {
                    action(&mut state);
                    dirty = true;
                }
                dirty |= state.tick();
                crate::instance::report_trial(
                    state.pending().is_some() || state.trial_restart_pending(),
                );
                if dirty {
                    match snapshots.try_send(state.clone()) {
                        Ok(()) => dirty = false,
                        Err(mpsc::TrySendError::Disconnected(_)) => break,
                        Err(mpsc::TrySendError::Full(_)) => {}
                    }
                }
            }
        })?;
    ui.on_refresh(unit_action(&weak, &actions, PanelState::refresh_all));
    ui.on_retry(unit_action(&weak, &actions, PanelState::refresh_all));
    ui.on_select_active(unit_action(&weak, &actions, PanelState::select_active));
    ui.on_apply(unit_action(&weak, &actions, PanelState::apply_selected));
    ui.on_keep(unit_action(&weak, &actions, PanelState::keep_pending));
    ui.on_revert(unit_action(&weak, &actions, PanelState::revert_pending));
    ui.on_reset_custom(unit_action(&weak, &actions, PanelState::reset_custom));
    ui.on_reset_window(unit_action(
        &weak,
        &actions,
        PanelState::reset_selected_filter,
    ));
    ui.on_select_system(unit_action(&weak, &actions, PanelState::select_system));
    ui.on_toggle_system(unit_action(&weak, &actions, PanelState::toggle_system));
    ui.on_remove_system(unit_action(&weak, &actions, PanelState::remove_system));
    ui.on_clear_filters(unit_action(&weak, &actions, PanelState::clear_all_filters));
    ui.on_select_prev(unit_action(&weak, &actions, |state| {
        state.select_relative(-1)
    }));
    ui.on_select_next(unit_action(&weak, &actions, |state| {
        state.select_relative(1)
    }));
    ui.on_open_preset_dialog(unit_action(&weak, &actions, PanelState::open_preset_dialog));
    ui.on_cancel_preset_dialog(unit_action(
        &weak,
        &actions,
        PanelState::cancel_preset_dialog,
    ));
    ui.on_confirm_delete_preset(unit_action(
        &weak,
        &actions,
        PanelState::confirm_delete_preset,
    ));
    ui.on_cancel_delete_preset(unit_action(
        &weak,
        &actions,
        PanelState::cancel_delete_preset,
    ));
    macro_rules! text_action {
        ($callback:ident, $method:ident) => {{
            let weak = weak.clone();
            let actions = actions.clone();
            ui.$callback(move |value| {
                let value = value.to_string();
                queue_action(&weak, &actions, move |state| state.$method(&value));
            });
        }};
    }
    text_action!(on_select_window, select_window);
    text_action!(on_save_preset, save_user_preset);
    text_action!(on_request_remove_preset, request_delete_preset);
    text_action!(on_remove_filter, remove_filter);
    ui.on_select_preset({
        let weak = weak.clone();
        let actions = actions.clone();
        move |name| {
            let name = name.to_string();
            queue_action(&weak, &actions, move |state| {
                state.select_preset(&name);
                state.apply_selected();
            });
        }
    });
    ui.on_language_changed({
        let weak = weak.clone();
        let actions = actions.clone();
        move |index| {
            queue_action(&weak, &actions, move |state| {
                state.set_language(Preference::from_index(index))
            })
        }
    });
    ui.on_preset_tab_changed({
        let weak = weak.clone();
        let actions = actions.clone();
        move |index| {
            queue_action(&weak, &actions, move |state| {
                state.set_preset_tab(PresetTab::from_index(index))
            })
        }
    });
    ui.on_search_changed({
        let weak = weak.clone();
        let actions = actions.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                let search = ui.get_search().to_string();
                queue_action(&weak, &actions, move |state| state.set_search(search));
            }
        }
    });
    ui.on_theme_changed({
        let weak = weak.clone();
        let actions = actions.clone();
        move |index| {
            queue_action(&weak, &actions, move |state| {
                state.set_theme(ThemePreference::from_index(index))
            });
        }
    });
    ui.on_window_filter_changed({
        let weak = weak.clone();
        let actions = actions.clone();
        move |only_filtered| {
            queue_action(&weak, &actions, move |state| {
                state.set_only_filtered(only_filtered)
            });
        }
    });
    ui.on_custom_changed({
        let weak = weak.clone();
        let actions = actions.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                let params = lumen_core::filters::FilterParams {
                    brightness: ui.get_brightness(),
                    contrast: ui.get_contrast(),
                    saturation: ui.get_saturation(),
                    temperature: ui.get_temperature(),
                };
                queue_action(&weak, &actions, move |state| {
                    state.on_custom_changed(params)
                });
            }
        }
    });

    let timer = slint::Timer::default();
    let weak_timer = ui.as_weak();
    let icons_timer = Rc::clone(&icons);
    let mut reveal = false;

    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(TICK_MS),
        move || {
            let Some(ui) = weak_timer.upgrade() else {
                return;
            };
            if let Ok(request) = show_requested.try_recv() {
                let _ = ui.show();
                ui.set_help_visible(false);
                ui.set_settings_open(false);
                queue_action(&weak_timer, &actions, move |state| {
                    state.show_request(&request)
                });
                reveal = true;
            }

            if let Some(state) = updates.try_iter().last() {
                if language != state.language() {
                    language = state.language();
                    let _ = slint::select_bundled_translation(language.code());
                }
                sync_ui(&ui, &state, &mut icons_timer.borrow_mut());
                if reveal {
                    ui.invoke_reveal_selected_window();
                    reveal = false;
                }
                snapshot = Some(state);
            } else if let Some(state) = snapshot.as_ref() {
                sync_trial(&ui, state);
            }
        },
    );

    Ok(PanelRuntime { _timer: timer })
}

type Action = Box<dyn FnOnce(&mut PanelState) + Send>;

fn queue_action(
    weak: &slint::Weak<MainWindow>,
    actions: &SyncSender<Action>,
    apply: impl FnOnce(&mut PanelState) + Send + 'static,
) {
    if actions.try_send(Box::new(apply)).is_err()
        && let Some(ui) = weak.upgrade()
    {
        let language = Preference::from_index(ui.get_language_index()).language();
        ui.set_error(language.tr("Lumen is busy. Please retry.").into());
    }
}

fn unit_action(
    weak: &slint::Weak<MainWindow>,
    actions: &SyncSender<Action>,
    apply: fn(&mut PanelState),
) -> impl Fn() + 'static {
    let weak = weak.clone();
    let actions = actions.clone();
    move || queue_action(&weak, &actions, apply)
}

fn sync_ui(ui: &MainWindow, state: &PanelState, icons: &mut IconCache) {
    let language = state.language();
    ui.set_language_index(state.language_preference().index());
    ui.set_theme_index(state.theme_preference().index());
    ui.set_only_filtered(state.only_filtered());
    ui.set_windows(ModelRc::new(VecModel::from(window_rows(state, icons))));
    let index = state
        .windows()
        .iter()
        .filter(|window| state.matches_window_view(window))
        .position(|window| {
            !state.system_selected() && state.selected_address() == Some(window.address.as_str())
        });
    ui.set_selected_window_index(
        index
            .and_then(|index| i32::try_from(index).ok())
            .unwrap_or(-1),
    );
    ui.set_presets(ModelRc::new(VecModel::from(preset_rows(state))));
    ui.set_filtered_window_count(i32::try_from(state.filters().len()).unwrap_or(i32::MAX));
    ui.set_has_window_filters(!state.filters().is_empty());
    ui.set_preset_tab(state.preset_tab().index());
    ui.set_builtin_preset_count(i32::try_from(state.builtin_preset_count()).unwrap_or(i32::MAX));
    ui.set_user_preset_count(i32::try_from(state.user_preset_count()).unwrap_or(i32::MAX));
    ui.set_builtin_preset_applied(state.builtin_preset_applied());
    ui.set_user_preset_applied(state.user_preset_applied());

    let selected = state.selected_window();
    let system_selected = state.system_selected();
    ui.set_system_selected(system_selected);
    ui.set_system_supported(state.supports_system_filter());
    ui.set_system_enabled(state.system_enabled());
    ui.set_system_active(state.system_active());
    let system_label = if state.system_preset().is_empty() {
        String::new()
    } else {
        state.preset_display(state.system_preset(), state.system_params())
    };
    ui.set_system_preset(system_label.clone().into());
    if system_selected {
        let calibration = match state.calibration() {
            Ok(Some(calibration)) => match calibration.values {
                Some(values) => {
                    let temperature = if values.temperature == 0.0 {
                        language.tr("neutral").to_owned()
                    } else {
                        language.decimal(format!("{:+.2}", values.temperature))
                    };
                    let saturation = language.decimal(format!("{:.2}", values.saturation));
                    let contrast = language.decimal(format!("{:.2}", values.contrast));
                    language.format(
                        "Saturation {0} · Contrast {1} · Temperature {2}",
                        &[&saturation, &contrast, &temperature],
                    )
                }
                None => calibration.name.clone(),
            },
            Ok(None) => language.tr("No external calibration reported").to_owned(),
            Err(_) => language.tr("Information unavailable").to_owned(),
        };
        let replaces_calibration = state.system_active()
            && state.calibration().is_ok_and(|calibration| {
                calibration.is_some_and(|calibration| calibration.replaced_by_system_filter)
            });
        ui.set_calibration_warning(if replaces_calibration {
            language
                .tr("Lumen's system filter replaces this calibration while active.")
                .into()
        } else {
            "".into()
        });
        ui.set_system_calibration(calibration.into());
    }

    let has_selection = system_selected || selected.is_some();
    ui.set_has_selection(has_selection);
    let (title, detail, icon) = if system_selected {
        (
            language.tr("Whole system").to_owned(),
            language
                .tr("Applies to windows without their own filter")
                .to_owned(),
            Image::default(),
        )
    } else {
        (
            selected.map_or_else(String::new, |window| {
                if window.sidebar_title() == window.application_name() {
                    window.application_name().to_owned()
                } else {
                    window.label()
                }
            }),
            selected.map_or_else(String::new, |window| {
                format!(
                    "{} · {}",
                    window_desktop(window, language),
                    window.size_label()
                )
            }),
            selected
                .and_then(|window| window.icon_path.as_deref())
                .map_or_else(Image::default, |path| icons.icon_for(path)),
        )
    };
    ui.set_selected_title(title.into());
    ui.set_selected_detail(detail.into());
    ui.set_selected_icon(icon);

    let selected_filter = selected.and_then(|window| state.filter_for(&window.address));
    let window_effect = if selected.is_none() {
        String::new()
    } else if let Some(filter) = selected_filter {
        let own = state.preset_display(&filter.preset, filter.params);
        if state.system_active() {
            language.format(
                "Own filter: {0} · After reset: {1} (system)",
                &[&own, &system_label],
            )
        } else {
            language.format("Own filter: {0} · After reset: no Lumen filter", &[&own])
        }
    } else if state.system_active() {
        language.format("Inherits from system: {0}", &[&system_label])
    } else {
        String::new()
    };
    ui.set_window_effect(window_effect.into());
    let has_filter = if system_selected {
        !system_label.is_empty()
    } else {
        selected_filter.is_some()
    };
    let filter_label = if system_selected {
        system_label.to_owned()
    } else {
        selected_filter.map_or_else(String::new, |filter| {
            state.preset_display(&filter.preset, filter.params)
        })
    };
    ui.set_has_filter(has_filter);
    ui.set_selected_filter(filter_label.into());
    ui.set_custom_visible(has_selection);

    let description = if system_selected && state.selected_preset() == Some("invert") {
        language.tr("Strong system-wide effect. You can cancel it during the trial.")
    } else {
        ""
    };
    ui.set_preset_description(description.into());

    ui.set_custom_applied(
        state.custom_active()
            && !state.custom_matches_saved_preset()
            && (!system_selected || state.system_active()),
    );
    let params = state.custom_params();
    ui.set_brightness(params.brightness);
    ui.set_contrast(params.contrast);
    ui.set_saturation(params.saturation);
    ui.set_temperature(params.temperature);
    let hint = if state.custom_active() {
        language.tr("Changes apply live during the 6s trial.")
    } else {
        language.tr("Move a slider to start a Custom filter (6s trial).")
    };
    ui.set_custom_hint(hint.into());

    ui.set_preset_dialog_visible(state.preset_dialog_open());
    ui.set_preset_dialog_error(state.preset_dialog_error().unwrap_or_default().into());
    ui.set_preset_values(state.preset_values_summary().into());
    ui.set_preset_delete_visible(state.preset_delete_visible());
    ui.set_preset_delete_question(state.preset_delete_question().into());
    ui.set_preset_delete_note(state.preset_delete_note().into());
    ui.set_preset_delete_error(state.preset_delete_error().unwrap_or_default().into());

    sync_trial(ui, state);

    ui.set_can_apply(state.can_apply());
    ui.set_status(state.status().into());
    ui.set_error(state.error().unwrap_or_default().into());
    if ui.get_search().as_str() != state.search() {
        ui.set_search(state.search().into());
    }
}

/// Trial countdown with whole seconds, rounded up so the last second is shown.
fn countdown_text(display: &str, remaining_seconds: f32) -> String {
    format!("{display} · {}s", remaining_seconds.ceil() as u32)
}

/// Updates only the trial pill; called every 50 ms without rebuilding models.
fn sync_trial(ui: &MainWindow, state: &PanelState) {
    if let Some(pending) = state.pending() {
        let language = state.language();
        ui.set_trial_visible(true);
        ui.set_trial_paused(state.trial_restart_pending());
        ui.set_trial_fraction(if state.trial_restart_pending() {
            1.0
        } else {
            pending.fraction()
        });
        let text = if state.trial_restart_pending() {
            language.tr("paused").to_owned()
        } else {
            let params = match &pending.target {
                TrialTarget::System => state.system_params(),
                TrialTarget::Window(address) => {
                    state.filter_for(address).and_then(|filter| filter.params)
                }
            };
            let display = state.preset_display(&pending.preset, params);
            countdown_text(&display, pending.remaining_seconds())
        };
        ui.set_trial_text(text.into());
        let target = match pending.target {
            TrialTarget::System => language.tr("Whole system"),
            TrialTarget::Window(_) => &pending.label,
        };
        ui.set_trial_window(language.format("on {0}", &[target]).into());
    } else {
        ui.set_trial_visible(false);
        ui.set_trial_paused(false);
        ui.set_trial_fraction(1.0);
        ui.set_trial_text("".into());
        ui.set_trial_window("".into());
    }
}

fn window_rows(state: &PanelState, icons: &mut IconCache) -> Vec<WindowRow> {
    let language = state.language();
    let show_desktop = state.windows().first().is_some_and(|first| {
        state
            .windows()
            .iter()
            .any(|window| window.workspace != first.workspace)
    });
    state
        .windows()
        .iter()
        .filter(|window| state.matches_window_view(window))
        .map(|window| {
            let badge = state
                .filter_for(&window.address)
                .map_or_else(String::new, |filter| {
                    state.preset_display(&filter.preset, filter.params)
                });
            let icon = window
                .icon_path
                .as_deref()
                .map_or_else(Image::default, |path| icons.icon_for(path));
            WindowRow {
                address: window.address.clone().into(),
                label: window.sidebar_title().into(),
                detail: window_subtitle(window, language, show_desktop).into(),
                full_detail: window_detail(window, language).into(),
                icon,
                active: state.active_address() == Some(window.address.as_str()),
                selected: state.selected_address() == Some(window.address.as_str()),
                badge: badge.into(),
                system: state.system_active() && state.filter_for(&window.address).is_none(),
            }
        })
        .collect()
}

fn window_subtitle(window: &WindowEntry, language: Language, show_desktop: bool) -> String {
    if window.sidebar_title() == window.application_name() {
        return window_desktop(window, language);
    }
    if !show_desktop {
        return window.application_name().to_owned();
    }
    format!(
        "{} · {}",
        window.application_name(),
        window_desktop(window, language)
    )
}

fn window_desktop(window: &WindowEntry, language: Language) -> String {
    window.workspace.as_ref().map_or_else(
        || language.tr("Special desktop").to_owned(),
        |name| language.format("Desktop {0}", &[name]),
    )
}

fn window_detail(window: &WindowEntry, language: Language) -> String {
    format!(
        "{} · {} · {}",
        window.application_name(),
        window_desktop(window, language),
        window.size_label()
    )
}

fn preset_rows(state: &PanelState) -> Vec<PresetRow> {
    let language = state.language();
    let applied_preset = state.applied_preset().unwrap_or("");
    let applied_params = state.applied_params();
    match state.preset_tab() {
        PresetTab::BuiltIn => state
            .presets()
            .iter()
            .filter(|preset| preset.as_str() != "custom")
            .map(|preset| PresetRow {
                name: preset.clone().into(),
                label: preset_label(language, preset).into(),
                applied: applied_preset == preset.as_str(),
                user: false,
                preview_page: Color::from_rgb_u8(0, 0, 0),
                preview_ink: Color::from_rgb_u8(0, 0, 0),
                preview_link: Color::from_rgb_u8(0, 0, 0),
            })
            .collect(),
        PresetTab::User => state
            .user_presets()
            .iter()
            .map(|saved| {
                let applied = applied_preset == saved.id
                    || (applied_preset == "custom"
                        && applied_params.is_some_and(|params| params_match(params, saved.params)));
                let preview = preview::colors(saved.params);
                PresetRow {
                    name: saved.id.clone().into(),
                    label: saved.name.clone().into(),
                    applied,
                    user: true,
                    preview_page: preview_color(preview.page),
                    preview_ink: preview_color(preview.ink),
                    preview_link: preview_color(preview.link),
                }
            })
            .collect(),
    }
}

fn preview_color(rgb: [u8; 3]) -> Color {
    Color::from_rgb_u8(rgb[0], rgb[1], rgb[2])
}

#[cfg(test)]
mod tests {
    use super::{Language, WindowEntry, countdown_text, window_detail, window_subtitle};

    #[test]
    fn sidebar_details_distinguish_windows_by_application_and_desktop() {
        let window = WindowEntry {
            address: "0x1".to_owned(),
            class: "firefox".to_owned(),
            app_name: "Firefox".to_owned(),
            icon_path: None,
            title: "Documentation".to_owned(),
            geometry: "1280x720+0+0".to_owned(),
            workspace: Some("2".to_owned()),
            visible: true,
        };
        assert_eq!(
            window_detail(&window, Language::English),
            "Firefox · Desktop 2 · 1280x720"
        );
        assert_eq!(
            window_subtitle(&window, Language::English, false),
            "Firefox"
        );
        assert_eq!(
            window_subtitle(&window, Language::English, true),
            "Firefox · Desktop 2"
        );
        let named = WindowEntry {
            workspace: Some("Work".to_owned()),
            ..window.clone()
        };
        let untitled = WindowEntry {
            title: String::new(),
            ..window.clone()
        };
        assert_eq!(
            window_subtitle(&untitled, Language::English, false),
            "Desktop 2"
        );
        assert_eq!(
            window_detail(&named, Language::English),
            "Firefox · Desktop Work · 1280x720"
        );
        let special = WindowEntry {
            workspace: None,
            ..window
        };
        assert_eq!(
            window_detail(&special, Language::Italian),
            "Firefox · Desktop speciale · 1280x720"
        );
    }

    #[test]
    fn countdown_shows_whole_seconds() {
        for (remaining, shown) in [(6.0, 6), (5.1, 6), (1.0, 1), (0.1, 1), (0.0, 0)] {
            assert_eq!(
                countdown_text("Night", remaining),
                format!("Night · {shown}s")
            );
            assert_eq!(
                countdown_text("Notte", remaining),
                format!("Notte · {shown}s")
            );
        }
    }
}
