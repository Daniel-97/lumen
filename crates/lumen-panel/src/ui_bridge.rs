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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use slint::{ComponentHandle, Image, ModelRc, VecModel};

use crate::controller::{preset_label, PanelState};
use crate::{FilterRow, MainWindow, PresetRow, WindowRow};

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
    state: Rc<RefCell<PanelState>>,
    show_requested: Arc<AtomicBool>,
) -> PanelRuntime {
    let icons = Rc::new(RefCell::new(IconCache::default()));

    sync_ui(ui, &state.borrow(), &mut icons.borrow_mut());
    let weak = ui.as_weak();

    ui.on_refresh(unit_action(&weak, &state, &icons, |_, state| {
        state.refresh_all();
    }));
    ui.on_retry(unit_action(&weak, &state, &icons, |_, state| {
        state.refresh_all();
    }));
    ui.on_select_active(unit_action(&weak, &state, &icons, |_, state| {
        state.select_active();
    }));
    ui.on_apply(unit_action(&weak, &state, &icons, |_, state| {
        state.apply_selected();
    }));
    ui.on_keep(unit_action(&weak, &state, &icons, |_, state| {
        state.keep_pending();
    }));
    ui.on_revert(unit_action(&weak, &state, &icons, |_, state| {
        state.revert_pending();
    }));
    ui.on_reset_custom(unit_action(&weak, &state, &icons, |_, state| {
        state.reset_custom();
    }));
    ui.on_reset_window(unit_action(&weak, &state, &icons, |_, state| {
        state.reset_selected_filter();
    }));
    ui.on_select_system(unit_action(&weak, &state, &icons, |_, state| {
        state.select_system();
    }));
    ui.on_toggle_system(unit_action(&weak, &state, &icons, |_, state| {
        state.toggle_system();
    }));
    ui.on_remove_system(unit_action(&weak, &state, &icons, |_, state| {
        state.remove_system();
    }));
    ui.on_clear_filters(unit_action(&weak, &state, &icons, |_, state| {
        state.clear_all_filters();
    }));
    ui.on_select_prev(unit_action(&weak, &state, &icons, |_, state| {
        state.select_relative(-1);
    }));
    ui.on_select_next(unit_action(&weak, &state, &icons, |_, state| {
        state.select_relative(1);
    }));

    ui.on_select_window({
        let weak = weak.clone();
        let state = Rc::clone(&state);
        let icons = Rc::clone(&icons);
        move |address| {
            run_action(&weak, &state, &icons, |_, state| {
                state.select_window(address.as_str());
            });
        }
    });
    ui.on_select_preset({
        let weak = weak.clone();
        let state = Rc::clone(&state);
        let icons = Rc::clone(&icons);
        move |name| {
            run_action(&weak, &state, &icons, |_, state| {
                state.select_preset(name.as_str());
                state.apply_selected();
            });
        }
    });
    ui.on_remove_filter({
        let weak = weak.clone();
        let state = Rc::clone(&state);
        let icons = Rc::clone(&icons);
        move |address| {
            run_action(&weak, &state, &icons, |_, state| {
                state.remove_filter(address.as_str());
            });
        }
    });
    ui.on_search_changed({
        let weak = weak.clone();
        let state = Rc::clone(&state);
        let icons = Rc::clone(&icons);
        move || {
            run_action(&weak, &state, &icons, |ui, state| {
                state.set_search(ui.get_search().to_string());
            });
        }
    });
    ui.on_custom_changed({
        let weak = weak.clone();
        let state = Rc::clone(&state);
        let icons = Rc::clone(&icons);
        move || {
            run_action(&weak, &state, &icons, |ui, state| {
                state.on_custom_changed(lumen_linux::hyprland::FilterParams {
                    brightness: ui.get_brightness(),
                    contrast: ui.get_contrast(),
                    saturation: ui.get_saturation(),
                    temperature: ui.get_temperature(),
                });
            });
        }
    });

    let timer = slint::Timer::default();
    let weak_timer = ui.as_weak();
    let state_timer = Rc::clone(&state);
    let icons_timer = Rc::clone(&icons);

    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(TICK_MS),
        move || {
            let Some(ui) = weak_timer.upgrade() else {
                return;
            };
            if show_requested.swap(false, Ordering::SeqCst) {
                let _ = ui.show();
            }

            let state_changed = state_timer.borrow_mut().tick();
            if state_changed {
                sync_ui(&ui, &state_timer.borrow(), &mut icons_timer.borrow_mut());
            } else if state_timer.borrow().pending().is_some() {
                sync_trial(&ui, &state_timer.borrow());
            }
        },
    );

    PanelRuntime { _timer: timer }
}

fn run_action<F>(
    weak: &slint::Weak<MainWindow>,
    state: &Rc<RefCell<PanelState>>,
    icons: &Rc<RefCell<IconCache>>,
    apply: F,
) where
    F: FnOnce(&MainWindow, &mut PanelState),
{
    let Some(ui) = weak.upgrade() else {
        return;
    };
    {
        let mut state = state.borrow_mut();
        apply(&ui, &mut state);
    }
    sync_ui(&ui, &state.borrow(), &mut icons.borrow_mut());
}

fn unit_action<F>(
    weak: &slint::Weak<MainWindow>,
    state: &Rc<RefCell<PanelState>>,
    icons: &Rc<RefCell<IconCache>>,
    apply: F,
) -> impl Fn() + 'static
where
    F: Fn(&MainWindow, &mut PanelState) + 'static,
{
    let weak = weak.clone();
    let state = Rc::clone(state);
    let icons = Rc::clone(icons);
    move || run_action(&weak, &state, &icons, &apply)
}

fn sync_ui(ui: &MainWindow, state: &PanelState, icons: &mut IconCache) {
    ui.set_windows(ModelRc::new(VecModel::from(window_rows(state, icons))));
    ui.set_presets(ModelRc::new(VecModel::from(preset_rows(state))));
    ui.set_filters(ModelRc::new(VecModel::from(filter_rows(state))));

    let selected = state.selected_window();
    let system_selected = state.system_selected();
    ui.set_system_selected(system_selected);
    ui.set_system_enabled(state.system_enabled());
    ui.set_system_active(state.system_active());
    let system_label = if state.system_preset().is_empty() {
        ""
    } else {
        preset_label(state.system_preset())
    };
    ui.set_system_preset(system_label.into());
    if system_selected {
        let calibration = match state.screen_shader() {
            Ok(Some(shader)) => match shader.vibrancy {
                Some(values) => {
                    let temperature = if values.warmth == 0.0 {
                        "neutra".to_owned()
                    } else {
                        format!("{:+.2}", values.warmth).replace('.', ",")
                    };
                    let saturation = format!("{:.2}", values.saturation).replace('.', ",");
                    let contrast = format!("{:.2}", values.contrast).replace('.', ",");
                    format!(
                        "Saturazione {saturation} · Contrasto {contrast} · Temperatura {temperature}"
                    )
                }
                None => shader.name.clone(),
            },
            Ok(None) => "Nessuno shader configurato".to_owned(),
            Err(_) => "Informazioni non disponibili".to_owned(),
        };
        ui.set_system_calibration(calibration.into());
    }

    let has_selection = system_selected || selected.is_some();
    ui.set_has_selection(has_selection);
    let (title, detail, icon) = if system_selected {
        (
            "Tutto il sistema".to_owned(),
            "Si applica alle finestre senza un filtro proprio".to_owned(),
            Image::default(),
        )
    } else {
        (
            selected.map_or_else(String::new, |window| window.label()),
            selected.map_or_else(String::new, |window| window.geometry.clone()),
            selected
                .and_then(|window| window.icon_path.as_deref())
                .map_or_else(Image::default, |path| icons.icon_for(path)),
        )
    };
    ui.set_selected_title(title.into());
    ui.set_selected_detail(detail.into());
    ui.set_selected_icon(icon);

    let selected_filter = selected.and_then(|window| state.filter_for(&window.address));
    let has_filter = if system_selected {
        !system_label.is_empty()
    } else {
        selected_filter.is_some()
    };
    let filter_label = if system_selected {
        system_label.to_owned()
    } else {
        selected_filter.map_or_else(String::new, |filter| preset_label(&filter.preset).to_owned())
    };
    ui.set_has_filter(has_filter);
    ui.set_selected_filter(filter_label.into());
    ui.set_custom_visible(has_selection);

    let description = if system_selected && state.selected_preset() == Some("invert") {
        "Effetto molto forte su tutto il sistema: parte un trial e potrai annullare."
    } else {
        ""
    };
    ui.set_preset_description(description.into());

    ui.set_custom_applied(state.custom_active() && (!system_selected || state.system_active()));
    let params = state.custom_params();
    ui.set_brightness(params.brightness);
    ui.set_contrast(params.contrast);
    ui.set_saturation(params.saturation);
    ui.set_temperature(params.temperature);
    let hint = if state.custom_active() {
        "Modifiche in tempo reale; il trial di 6s riparte 1,5s dopo l'ultima modifica."
    } else {
        "Muovi uno slider per avviare un trial di 6s."
    };
    ui.set_custom_hint(hint.into());

    sync_trial(ui, state);

    ui.set_can_apply(state.can_apply());
    ui.set_status(state.status().into());
    ui.set_error(state.error().unwrap_or_default().into());
    if ui.get_search().as_str() != state.search() {
        ui.set_search(state.search().into());
    }
}

/// Trial countdown with whole seconds, rounded up so the last second is shown.
fn countdown_text(preset: &str, remaining_seconds: f32) -> String {
    format!(
        "{} · {}s",
        preset_label(preset),
        remaining_seconds.ceil() as u32
    )
}

/// Updates only the trial pill; called every 50 ms without rebuilding models.
fn sync_trial(ui: &MainWindow, state: &PanelState) {
    if let Some(pending) = state.pending() {
        ui.set_trial_visible(true);
        ui.set_trial_paused(state.trial_restart_pending());
        ui.set_trial_fraction(if state.trial_restart_pending() {
            1.0
        } else {
            pending.fraction()
        });
        let text = if state.trial_restart_pending() {
            "in pausa".to_owned()
        } else {
            countdown_text(&pending.preset, pending.remaining_seconds())
        };
        ui.set_trial_text(text.into());
        ui.set_trial_window(format!("su {}", pending.label).into());
    } else {
        ui.set_trial_visible(false);
        ui.set_trial_paused(false);
        ui.set_trial_fraction(1.0);
        ui.set_trial_text("".into());
        ui.set_trial_window("".into());
    }
}

fn window_rows(state: &PanelState, icons: &mut IconCache) -> Vec<WindowRow> {
    let needle = state.search().to_ascii_lowercase();
    state
        .windows()
        .iter()
        .filter(|window| needle.is_empty() || window.matches(&needle))
        .map(|window| {
            let badge = state
                .filter_for(&window.address)
                .map_or_else(String::new, |filter| preset_label(&filter.preset).to_owned());
            let icon = window
                .icon_path
                .as_deref()
                .map_or_else(Image::default, |path| icons.icon_for(path));
            WindowRow {
                address: window.address.clone().into(),
                label: window.label().into(),
                detail: window.size_label().to_owned().into(),
                icon,
                active: state.active_address() == Some(window.address.as_str()),
                selected: state.selected_address() == Some(window.address.as_str()),
                badge: badge.into(),
                system: state.system_active()
                    && state.filter_for(&window.address).is_none(),
            }
        })
        .collect()
}

fn preset_rows(state: &PanelState) -> Vec<PresetRow> {
    let applied = if state.system_selected() {
        state
            .system_active()
            .then(|| state.system_preset())
            .filter(|preset| !preset.is_empty())
    } else {
        state
            .selected_address()
            .and_then(|address| state.filter_for(address))
            .map(|filter| filter.preset.as_str())
    };
    state
        .presets()
        .iter()
        .filter(|preset| preset.as_str() != "custom")
        .map(|preset| PresetRow {
            name: preset.clone().into(),
            label: preset_label(preset).into(),
            applied: applied == Some(preset.as_str()),
        })
        .collect()
}

fn filter_rows(state: &PanelState) -> Vec<FilterRow> {
    state
        .filters()
        .iter()
        .map(|filter| FilterRow {
            address: filter.address.clone().into(),
            label: filter.label().into(),
            preset: preset_label(&filter.preset).into(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::countdown_text;

    #[test]
    fn countdown_shows_whole_seconds() {
        assert_eq!(countdown_text("night", 6.0), "night · 6s");
        assert_eq!(countdown_text("night", 5.1), "night · 6s");
        assert_eq!(countdown_text("night", 1.0), "night · 1s");
        assert_eq!(countdown_text("night", 0.1), "night · 1s");
        assert_eq!(countdown_text("night", 0.0), "night · 0s");
    }
}
