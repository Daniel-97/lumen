//! egui panel state and UI.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText};

use crate::backend::{ActiveFilter, FilterBackend, HyprlandBackend, WindowEntry};
use crate::instance;

const MIN_TRIAL_SECONDS: u64 = 3;
const MAX_TRIAL_SECONDS: u64 = 60;
const AUTO_REFRESH: Duration = Duration::from_secs(2);

struct PendingTrial {
    address: String,
    label: String,
    preset: String,
    total_seconds: u64,
    deadline: Instant,
}

pub struct PanelApp {
    backend: Box<dyn FilterBackend>,
    windows: Vec<WindowEntry>,
    active_address: Option<String>,
    selected_address: Option<String>,
    presets: Vec<String>,
    selected_preset: Option<String>,
    filters: Vec<ActiveFilter>,
    initial_active: Option<String>,
    pending: Option<PendingTrial>,
    search: String,
    focus_search: bool,
    show_requested: Arc<AtomicBool>,
    status: String,
    error: Option<String>,
    trial_seconds: u64,
    last_refresh: Instant,
}

impl PanelApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial_active: Option<String>,
        show_requested: Arc<AtomicBool>,
    ) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let mut app = Self {
            backend: Box::new(HyprlandBackend::new()),
            windows: Vec::new(),
            active_address: initial_active.clone(),
            selected_address: initial_active.clone(),
            presets: Vec::new(),
            selected_preset: None,
            filters: Vec::new(),
            initial_active,
            pending: None,
            search: String::new(),
            focus_search: false,
            show_requested: Arc::clone(&show_requested),
            status: String::from("Pronto."),
            error: None,
            trial_seconds: 15,
            last_refresh: Instant::now(),
        };
        if let Err(err) = instance::start_listener(show_requested, cc.egui_ctx.clone()) {
            app.set_error("Single-instance", err);
        }
        app.refresh_all();
        app
    }

    fn set_error(&mut self, context: &str, err: impl std::fmt::Display) {
        self.error = Some(format!("{context}: {err}"));
    }

    fn refresh_all(&mut self) {
        self.error = None;
        if let Err(err) = self.backend.ensure_ready() {
            self.set_error("Plugin non disponibile", err);
        }
        self.refresh_windows();
        self.refresh_active();
        self.refresh_presets();
        self.refresh_filters();
        self.last_refresh = Instant::now();
    }

    fn refresh_windows(&mut self) {
        match self.backend.list_windows() {
            Ok(windows) => {
                self.windows = windows
                    .into_iter()
                    .filter(|window| !is_panel_window(window))
                    .collect();
            }
            Err(err) => self.set_error("Lista finestre", err),
        }
    }

    fn refresh_active(&mut self) {
        match self.backend.active_window() {
            Ok(active) => {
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

                let selected_is_valid = self
                    .selected_address
                    .as_deref()
                    .is_some_and(|address| self.windows.iter().any(|window| window.address == address));
                if !selected_is_valid {
                    self.selected_address = self
                        .active_address
                        .clone()
                        .or_else(|| self.initial_active.clone())
                        .or_else(|| self.windows.first().map(|window| window.address.clone()));
                }
            }
            Err(err) => self.set_error("Finestra attiva", err),
        }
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
                }
            }
            Err(err) => self.set_error("Preset", err),
        }
    }

    fn refresh_filters(&mut self) {
        match self.backend.list_active_filters() {
            Ok(filters) => self.filters = filters,
            Err(err) => self.set_error("Filtri attivi", err),
        }
    }

    fn selected_window(&self) -> Option<&WindowEntry> {
        let address = self.selected_address.as_deref()?;
        self.windows.iter().find(|window| window.address == address)
    }

    fn filter_for(&self, address: &str) -> Option<&ActiveFilter> {
        self.filters.iter().find(|filter| filter.address == address)
    }

    fn select_relative(&mut self, delta: isize) {
        let visible: Vec<WindowEntry> = self
            .windows
            .iter()
            .filter(|window| self.search.is_empty() || window.matches(&self.search))
            .cloned()
            .collect();
        if visible.is_empty() {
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
        let next_window = visible[next].clone();
        self.selected_address = Some(next_window.address.clone());
        if let Some(preset) = self
            .filter_for(&next_window.address)
            .map(|filter| filter.preset.clone())
        {
            self.selected_preset = Some(preset);
        }
    }

    fn expire_pending_if_needed(&mut self) {
        let Some(pending) = self.pending.as_ref() else {
            return;
        };
        if Instant::now() < pending.deadline {
            return;
        }

        let address = pending.address.clone();
        self.pending = None;
        match self.backend.clear(Some(&address)) {
            Ok(()) => self.status = "Trial scaduto: filtro rimosso.".to_owned(),
            Err(err) => self.set_error("Rimozione trial", err),
        }
        self.refresh_filters();
    }

    fn apply_selected(&mut self) {
        let Some(window) = self.selected_window().cloned() else {
            self.status = "Seleziona una finestra.".to_owned();
            return;
        };
        let Some(preset) = self.selected_preset.clone() else {
            self.status = "Seleziona un preset.".to_owned();
            return;
        };

        match self
            .backend
            .apply(&window.address, &preset, self.trial_seconds)
        {
            Ok(()) => {
                let deadline = Instant::now()
                    .checked_add(Duration::from_secs(self.trial_seconds))
                    .unwrap_or_else(Instant::now);
                self.pending = Some(PendingTrial {
                    address: window.address.clone(),
                    label: window.label(),
                    preset: preset.clone(),
                    total_seconds: self.trial_seconds,
                    deadline,
                });
                self.status = format!("Trial '{}' su {}.", preset, window.label());
                self.refresh_filters();
            }
            Err(err) => self.set_error("Applicazione filtro", err),
        }
    }

    fn keep_pending(&mut self) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        match self.backend.confirm() {
            Ok(()) => self.status = format!("Filtro '{}' mantenuto.", pending.preset),
            Err(err) => self.set_error("Conferma filtro", err),
        }
        self.refresh_filters();
    }

    fn revert_pending(&mut self) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        match self.backend.clear(Some(&pending.address)) {
            Ok(()) => self.status = "Filtro annullato.".to_owned(),
            Err(err) => self.set_error("Annullamento filtro", err),
        }
        self.refresh_filters();
    }

    fn clear_all_filters(&mut self) {
        if let Err(err) = self.backend.clear(None) {
            self.set_error("Rimozione filtri", err);
            return;
        }
        self.pending = None;
        self.status = "Tutti i filtri rimossi.".to_owned();
        self.refresh_filters();
    }
}

fn preset_description(name: &str) -> &'static str {
    match name {
        "neutral" => "Nessuna alterazione.",
        "night" => "Luce calda e attenuata per la sera.",
        "ultradark" => "Luminosità molto bassa per ambienti bui.",
        "ereader" => "Tono carta, basso contrasto, lettura prolungata.",
        "shadow" => "Solleva le ombre nei video scuri.",
        "invert" => "Inversione della luminanza.",
        "crt" => "Scanline e fosfori da vecchio monitor.",
        "onebit" => "Dithering bianco/nero a 1 bit.",
        "comic" => "Posterizzazione con colori da fumetto.",
        _ => "Filtro personalizzato.",
    }
}

fn is_panel_window(window: &WindowEntry) -> bool {
    window.class.eq_ignore_ascii_case("Dimmer Switch")
        || window.title.contains("Dimmer Switch — filtri per finestra")
}

impl eframe::App for PanelApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.show_requested.swap(false, Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ctx.input(|input| input.modifiers.command && input.key_pressed(egui::Key::R)) {
            self.refresh_all();
        }
        if ctx.input(|input| input.modifiers.command && input.key_pressed(egui::Key::F)) {
            self.focus_search = true;
        }
        if !ctx.egui_wants_keyboard_input() {
            if ctx.input(|input| input.key_pressed(egui::Key::ArrowDown)) {
                self.select_relative(1);
            }
            if ctx.input(|input| input.key_pressed(egui::Key::ArrowUp)) {
                self.select_relative(-1);
            }
            if ctx.input(|input| input.modifiers.command && input.key_pressed(egui::Key::Enter)) {
                self.apply_selected();
            }
        }

        self.expire_pending_if_needed();
        if self.last_refresh.elapsed() >= AUTO_REFRESH {
            self.refresh_active();
            self.refresh_filters();
            self.last_refresh = Instant::now();
        }

        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("Dimmer Switch");
                ui.label(RichText::new("filtri per finestra").weak());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Aggiorna").clicked() {
                        self.refresh_all();
                    }
                    if ui.button("Finestra attiva").clicked() {
                        self.selected_address = self.active_address.clone();
                        if let Some(filter) = self.selected_address.as_deref().and_then(|a| self.filter_for(a)) {
                            self.selected_preset = Some(filter.preset.clone());
                        }
                    }
                });
            });
            ui.add_space(4.0);
        });

        if let Some(error) = self.error.clone() {
            egui::Panel::top("error").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(Color32::from_rgb(255, 140, 140), &error);
                    if ui.button("Riprova").clicked() {
                        self.refresh_all();
                    }
                });
            });
        }

        egui::Panel::left("windows")
            .resizable(true)
            .default_size(330.0)
            .show(ui, |ui| {
                ui.heading("Finestre");
                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.search).hint_text("Cerca classe o titolo"),
                );
                if self.focus_search {
                    search.request_focus();
                    self.focus_search = false;
                }
                ui.separator();
                if self.windows.is_empty() {
                    ui.label(RichText::new("Nessuna finestra disponibile.").weak());
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for window in &self.windows {
                        if !self.search.is_empty() && !window.matches(&self.search) {
                            continue;
                        }
                        let selected = self.selected_address.as_deref() == Some(&window.address);
                        let active = self.active_address.as_deref() == Some(&window.address);
                        let filter_preset = self
                            .filter_for(&window.address)
                            .map(|filter| filter.preset.clone());

                        let mut text = String::new();
                        if active {
                            text.push_str("* ");
                        }
                        if !window.visible {
                            text.push_str("[hidden] ");
                        }
                        text.push_str(&window.label());
                        if let Some(preset) = &filter_preset {
                            text.push_str(&format!("  [{preset}]"));
                        }

                        let response = ui.selectable_label(selected, RichText::new(text).strong());
                        if response.clicked() {
                            self.selected_address = Some(window.address.clone());
                            if let Some(preset) = filter_preset {
                                self.selected_preset = Some(preset);
                            }
                        }
                        ui.label(
                            RichText::new(format!("{}  {}", window.geometry, window.address))
                                .small()
                                .weak(),
                        );
                        ui.add_space(2.0);
                    }
                });
            });

        egui::CentralPanel::default().show(ui, |ui| {
            let Some(window) = self.selected_window().cloned() else {
                ui.heading("Nessuna finestra selezionata");
                ui.label("Scegli una finestra dalla lista o usa 'Finestra attiva'.");
                return;
            };

            ui.heading(window.label());
            ui.label(RichText::new(format!("{}  {}", window.address, window.geometry)).weak());
            if let Some(filter) = self.filter_for(&window.address) {
                ui.label(RichText::new(format!("Filtro attivo: {}", filter.preset)).color(Color32::LIGHT_GREEN));
            } else {
                ui.label(RichText::new("Nessun filtro attivo").weak());
            }

            ui.separator();
            ui.heading("Preset");
            if self.presets.is_empty() {
                ui.label("Nessun preset disponibile: carica il plugin Hyprland.");
            } else {
                ui.horizontal_wrapped(|ui| {
                    for preset in &self.presets {
                        let selected = self.selected_preset.as_deref() == Some(preset);
                        if ui.selectable_label(selected, preset).clicked() {
                            self.selected_preset = Some(preset.clone());
                        }
                    }
                });
                if let Some(preset) = &self.selected_preset {
                    ui.label(RichText::new(preset_description(preset)).small().weak());
                }
            }

            ui.add_space(8.0);
            ui.add(
                egui::Slider::new(&mut self.trial_seconds, MIN_TRIAL_SECONDS..=MAX_TRIAL_SECONDS)
                    .text("trial (secondi)"),
            );

            ui.horizontal(|ui| {
                let can_apply = self.pending.is_none() && self.selected_preset.is_some();
                if ui
                    .add_enabled(can_apply, egui::Button::new("Applica"))
                    .clicked()
                {
                    self.apply_selected();
                }
                if let Some(pending) = &self.pending {
                    let remaining = pending
                        .deadline
                        .saturating_duration_since(Instant::now())
                        .as_secs_f32();
                    let total = pending.total_seconds.max(1) as f32;
                    let fraction = (remaining / total).clamp(0.0, 1.0);
                    ui.add(
                        egui::ProgressBar::new(fraction).text(format!(
                            "Trial '{}' — {remaining:.1}s",
                            pending.preset
                        )),
                    );
                    ui.label(
                        RichText::new(format!("su {}", pending.label))
                            .small()
                            .weak(),
                    );
                    if ui.button("Tieni").clicked() {
                        self.keep_pending();
                    }
                    if ui.button("Annulla").clicked() {
                        self.revert_pending();
                    }
                }
            });

            ui.separator();
            ui.horizontal(|ui| {
                ui.heading("Filtri attivi");
                if ui.button("Rimuovi tutti").clicked() {
                    self.clear_all_filters();
                }
            });
            if self.filters.is_empty() {
                ui.label(RichText::new("Nessuno").weak());
            } else {
                let filters = self.filters.clone();
                for filter in &filters {
                    ui.horizontal(|ui| {
                        ui.label(format!("{} — {}", filter.label(), filter.preset));
                        if ui.small_button("Rimuovi").clicked() {
                            match self.backend.clear(Some(&filter.address)) {
                                Ok(()) => {
                                    self.status = "Filtro rimosso.".to_owned();
                                    self.refresh_filters();
                                }
                                Err(err) => self.set_error("Rimozione filtro", err),
                            }
                        }
                    });
                }
            }

            ui.separator();
            ui.label(RichText::new(&self.status).weak());
            ui.label(
                RichText::new("Esc chiude · Ctrl+Enter applica · Ctrl+F cerca · Ctrl+R aggiorna")
                    .small()
                    .weak(),
            );
            if let Some(error) = &self.error {
                ui.colored_label(Color32::from_rgb(255, 140, 140), error);
            }
        });

        let repaint = if self.pending.is_some() {
            Duration::from_millis(200)
        } else {
            AUTO_REFRESH
        };
        ctx.request_repaint_after(repaint);
    }
}
