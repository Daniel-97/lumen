//! Optional graphical-session process. The autostart entry is also the
//! preference: removing it stops the resident icon without touching filters.
use std::sync::atomic::{AtomicBool, Ordering};
use std::{env, fs, io, path::PathBuf, process::Command, thread, time::Duration};

use ksni::{MenuItem, blocking::TrayMethods, menu::StandardItem};
use lumen_core::filters::SystemFilterState;

use crate::{backend, controller::preset_label, i18n::Preference, instance, paths, presets};

fn entry_path() -> io::Result<PathBuf> {
    let dir = paths::config_dir().ok_or_else(|| io::Error::other("No configuration directory"))?;
    Ok(dir.with_file_name("autostart").join("lumen-tray.desktop"))
}

/// Whether the XDG autostart entry exists, i.e. the tray is enabled.
pub fn enabled() -> bool {
    entry_path().is_ok_and(|path| path.is_file())
}

fn spawn(args: &[&str]) -> io::Result<()> {
    let mut child = Command::new(env::current_exe()?).args(args).spawn()?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn desktop_exec(path: &str) -> io::Result<String> {
    if path.contains(['\n', '\r']) {
        return Err(io::Error::other(
            "Invalid executable path for XDG autostart",
        ));
    }
    // Exec quoting is interpreted after desktop-entry string escaping.
    let escaped = path
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$")
        .replace('%', "%%");
    Ok(format!("\"{}\" --tray", escaped.replace('\\', "\\\\")))
}

/// Writes or removes the autostart entry and starts or stops the icon now.
pub fn set_enabled(value: bool) -> io::Result<()> {
    let path = entry_path()?;
    if !value {
        return match fs::remove_file(path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    }
    let exe = env::current_exe()?;
    let exec = desktop_exec(
        exe.to_str()
            .ok_or_else(|| io::Error::other("Non-UTF-8 executable path"))?,
    )?;
    paths::write_atomic(
        &path,
        &format!(
            "[Desktop Entry]\nType=Application\nName=Lumen Tray\nExec={exec}\nTerminal=false\n"
        ),
    )?;
    if let Err(err) = spawn(&["--tray"]) {
        fs::remove_file(path)?;
        return Err(err);
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    None,
    Manage,
    Suspend,
    Resume,
}

fn action(state: &SystemFilterState, panel_trial: bool) -> Action {
    if panel_trial || state.trial_pending() {
        Action::Manage
    } else if state.preset.is_empty() {
        Action::None
    } else if state.active {
        Action::Suspend
    } else {
        Action::Resume
    }
}

struct Tray {
    online: AtomicBool,
    backend: Option<Box<dyn backend::FilterBackend>>,
    icon: ksni::Icon,
    open: String,
    status: String,
    quick: String,
    action: Action,
}

impl Tray {
    fn refresh(&mut self) {
        let language = Preference::load().language();
        self.open = language.tr("Open Lumen").into();
        let trial = instance::panel_trial();
        let state = self.backend.as_ref().and_then(|b| b.system_state().ok());
        self.action = match (&state, trial) {
            (_, Ok(true)) => Action::Manage,
            (Some(s), Ok(false)) => action(s, false),
            _ => Action::None,
        };
        self.status = match &state {
            _ if self.action == Action::Manage => language.tr("Trial in progress").into(),
            Some(s) if s.preset.is_empty() => language.tr("No system filter configured").into(),
            Some(s) => {
                let saved = if s.preset == "custom" {
                    s.params.and_then(|p| {
                        presets::matching_preset(&presets::load().ok()?, p).map(|p| p.name.clone())
                    })
                } else {
                    None
                };
                let name = saved
                    .as_deref()
                    .unwrap_or_else(|| preset_label(language, &s.preset));
                language.format(
                    if s.active {
                        "System filter: {0}"
                    } else {
                        "System filter: {0} (paused)"
                    },
                    &[name],
                )
            }
            None if self
                .backend
                .as_ref()
                .is_some_and(|b| !b.supports_system_filter()) =>
            {
                language
                    .tr("Whole-system filters are not yet available on this desktop.")
                    .into()
            }
            None => language.tr("Desktop integration unavailable").into(),
        };
        self.quick = language
            .tr(match self.action {
                Action::Manage => "Open Lumen to manage trial",
                Action::Suspend => "Pause system filter",
                Action::Resume => "Resume system filter…",
                Action::None => "",
            })
            .into();
    }

    fn perform(&mut self, requested: Action) {
        self.refresh();
        if self.action != requested {
            return;
        }
        let result = match requested {
            Action::None => return,
            Action::Manage => spawn(&["--manage-trial"]),
            Action::Resume => spawn(&["--resume-system-trial"]),
            Action::Suspend => self.backend.as_ref().map_or(Ok(()), |b| {
                b.set_system_enabled(false, 0).map_err(io::Error::other)
            }),
        };
        self.refresh();
        if let Err(err) = result {
            self.status = err.to_string();
        }
    }
}

impl ksni::Tray for Tray {
    fn watcher_online(&self) {
        self.online.store(true, Ordering::Relaxed);
    }
    fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
        self.online.store(false, Ordering::Relaxed);
        true
    }
    fn id(&self) -> String {
        "lumen".into()
    }
    fn title(&self) -> String {
        "Lumen".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }
    fn activate(&mut self, _: i32, _: i32) {
        if let Err(err) = spawn(&[]) {
            self.status = err.to_string();
        }
    }
    fn menu_about_to_show(&mut self) {
        self.refresh();
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut menu = vec![
            StandardItem {
                label: self.open.clone(),
                activate: Box::new(|tray: &mut Self| ksni::Tray::activate(tray, 0, 0)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: self.status.clone(),
                enabled: false,
                ..Default::default()
            }
            .into(),
        ];
        let requested = self.action;
        if requested != Action::None {
            menu.push(
                StandardItem {
                    label: self.quick.clone(),
                    activate: Box::new(move |tray: &mut Self| tray.perform(requested)),
                    ..Default::default()
                }
                .into(),
            );
        }
        menu
    }
}

/// Runs the resident tray process until the preference is disabled.
pub fn run() -> io::Result<()> {
    let _lock = match lumen_linux::runtime::lock("tray.lock") {
        Ok(lock) => lock,
        Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Ok(()),
        Err(err) => return Err(err),
    };
    if !enabled() {
        return Ok(());
    }
    let image = image::load_from_memory(include_bytes!("../ui/icons/lumen.png"))
        .map_err(io::Error::other)?;
    let rgba = image.thumbnail(64, 64).to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut data = rgba.into_raw();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.rotate_right(1);
    }
    let mut tray = Tray {
        online: AtomicBool::new(true),
        backend: backend::for_session().ok(),
        icon: ksni::Icon {
            width: width as i32,
            height: height as i32,
            data,
        },
        open: String::new(),
        status: String::new(),
        quick: String::new(),
        action: Action::None,
    };
    tray.refresh();
    let handle = tray
        .assume_sni_available(true)
        .spawn()
        .map_err(io::Error::other)?;
    while enabled() && !handle.is_closed() {
        thread::sleep(Duration::from_secs(2));
        // Some hosts cache the menu and never send AboutToShow.
        handle.update(|tray| {
            if tray.online.load(Ordering::Relaxed) {
                tray.refresh();
            }
        });
    }
    handle.shutdown().wait();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_quotes_exec_and_rejects_line_breaks() {
        assert_eq!(
            desktop_exec("/a b/%/$x").ok().as_deref(),
            Some("\"/a b/%%/\\\\$x\" --tray")
        );
        assert!(desktop_exec("/tmp/x\nHidden=true").is_err());
    }

    #[test]
    fn quick_actions_follow_configuration_and_never_override_a_trial() {
        let mut state = SystemFilterState {
            active: false,
            confirmed: true,
            preset: String::new(),
            params: None,
            remaining_ms: 0,
        };
        assert_eq!(action(&state, false), Action::None);
        state.preset = "night".into();
        assert_eq!(action(&state, false), Action::Resume);
        state.active = true;
        assert_eq!(action(&state, false), Action::Suspend);
        assert_eq!(action(&state, true), Action::Manage);
        state.confirmed = false;
        state.remaining_ms = 5000;
        assert_eq!(action(&state, false), Action::Manage);
    }
}
