//! CLI & persistent Wayland daemon entrypoint for Dimmer Switch.

mod cinema;
mod failsafe;
mod hyprland;
mod windows;

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dimmer_core::ports::{BrightnessControlPort, GammaOutputPort, OverlayDimmerPort};
use dimmer_core::service::DimmerService;
use dimmer_core::types::{
    CoreError, DisplayId, DisplayRenderState, Kelvin, Permille, UnifiedBrightness, VisualPreset,
};
use dimmer_gpu::cinema::CinemaPreset;
use dimmer_linux::composite::CompositePlatformAdapter;
use failsafe::{DEFAULT_TRIAL_SECONDS, MAX_TRIAL_SECONDS, MIN_TRIAL_SECONDS, Trial, TrialOutcome};
use dimmer_linux::compositor::probe_wayland_session;
use dimmer_linux::ddc::DdcUtilAdapter;
use dimmer_linux::stubs::{PendingWaylandGammaAdapter, PendingWaylandOverlayAdapter};
use dimmer_linux::sysfs::SysfsBacklightAdapter;
use dimmer_linux::wayland_adapter::WaylandBackend;
use rustix::event::{PollFd, PollFlags, Timespec, poll};

/// Maximum IPC line bytes accepted by the daemon socket.
const MAX_IPC_LINE_BYTES: usize = 512;

/// Poll interval in milliseconds for checking `SIGINT`/`SIGTERM` shutdown flags.
const DAEMON_POLL_NS: i64 = 100_000_000;

#[derive(Debug, PartialEq, Eq)]
enum CliCommand {
    Probe,
    Daemon,
    Set {
        display_id: String,
        brightness: UnifiedBrightness,
        kelvin: Kelvin,
        trial_seconds: Option<u64>,
    },
    Preset {
        display_id: String,
        preset: VisualPreset,
        trial_seconds: Option<u64>,
    },
    Reset {
        display_id: String,
    },
    Cinema {
        display_id: String,
        preset: CinemaPreset,
        save_path: Option<PathBuf>,
        trial_seconds: Option<u64>,
    },
    CinemaExt {
        display_id: String,
        preset: CinemaPreset,
        save_path: Option<PathBuf>,
        trial_seconds: Option<u64>,
    },
    WindowCapture {
        query: String,
        preset: CinemaPreset,
        save_path: PathBuf,
    },
    WindowCaptureExt {
        query: String,
        preset: CinemaPreset,
        save_path: PathBuf,
    },
    CinemaLive {
        query: String,
        preset: CinemaPreset,
        trial_seconds: Option<u64>,
    },
    HyprlandWindows,
    HyprlandPresets,
    HyprlandFilter {
        query: String,
        preset: String,
        trial_seconds: Option<u64>,
    },
    HyprlandClear {
        query: Option<String>,
    },
    Confirm,
    Windows,
    Help,
}

fn parse_args(args: &[String]) -> Result<CliCommand, String> {
    if args.len() <= 1 {
        return Ok(CliCommand::Probe);
    }

    match args[1].as_str() {
        "probe" => Ok(CliCommand::Probe),
        "daemon" => Ok(CliCommand::Daemon),
        "windows" | "list-windows" => Ok(CliCommand::Windows),
        "confirm" => Ok(CliCommand::Confirm),
        "help" | "--help" | "-h" => Ok(CliCommand::Help),
        "set" => {
            if args.len() < 4 {
                return Err("usage: dimmer-cli set <display_id> <brightness_-950..1000> [kelvin_1200..10000]".to_owned());
            }
            let brightness_raw = args[3]
                .parse::<i16>()
                .map_err(|err| format!("invalid brightness '{}': {err}", args[3]))?;
            let brightness =
                UnifiedBrightness::try_new(brightness_raw).map_err(|e| e.to_string())?;

            let kelvin = match args.get(4) {
                Some(k_arg) if !k_arg.starts_with("--") => {
                    let k_raw = k_arg
                        .parse::<u16>()
                        .map_err(|err| format!("invalid kelvin '{k_arg}': {err}"))?;
                    Kelvin::try_new(k_raw).map_err(|e| e.to_string())?
                }
                _ => Kelvin::NEUTRAL,
            };

            Ok(CliCommand::Set {
                display_id: args[2].clone(),
                brightness,
                kelvin,
                trial_seconds: parse_trial_seconds(args)?,
            })
        }
        "preset" => {
            if args.len() < 4 {
                return Err("usage: dimmer-cli preset <display_id> <neutral|night|ultradark|ereader|shadow>".to_owned());
            }
            let preset = parse_preset_name(&args[3])?;
            Ok(CliCommand::Preset {
                display_id: args[2].clone(),
                preset,
                trial_seconds: parse_trial_seconds(args)?,
            })
        }
        "reset" => {
            if args.len() < 3 {
                return Err("usage: dimmer-cli reset <display_id>".to_owned());
            }
            Ok(CliCommand::Reset {
                display_id: args[2].clone(),
            })
        }
        "cinema" => {
            let (display_id, preset, save_path, trial_seconds) = parse_cinema_args(args)?;
            Ok(CliCommand::Cinema {
                display_id,
                preset,
                save_path,
                trial_seconds,
            })
        }
        "cinema-ext" => {
            let (display_id, preset, save_path, trial_seconds) = parse_cinema_args(args)?;
            Ok(CliCommand::CinemaExt {
                display_id,
                preset,
                save_path,
                trial_seconds,
            })
        }
        "window-capture" => {
            if args.len() < 4 {
                return Err(
                    "usage: dimmer-cli window-capture <query> <preset> --save <path.ppm>".to_owned(),
                );
            }
            let preset = parse_cinema_preset(&args[3])?;
            let save_path = match args.iter().position(|arg| arg == "--save") {
                Some(index) => {
                    let path = args
                        .get(index.saturating_add(1))
                        .ok_or_else(|| "--save requires a destination path".to_owned())?;
                    PathBuf::from(path)
                }
                None => {
                    return Err("window-capture requires --save <path.ppm>".to_owned());
                }
            };
            Ok(CliCommand::WindowCapture {
                query: args[2].clone(),
                preset,
                save_path,
            })
        }
        "window-capture-ext" => {
            if args.len() < 4 {
                return Err(
                    "usage: dimmer-cli window-capture-ext <query> <preset> --save <path.ppm>"
                        .to_owned(),
                );
            }
            let preset = parse_cinema_preset(&args[3])?;
            let save_path = match args.iter().position(|arg| arg == "--save") {
                Some(index) => {
                    let path = args
                        .get(index.saturating_add(1))
                        .ok_or_else(|| "--save requires a destination path".to_owned())?;
                    PathBuf::from(path)
                }
                None => {
                    return Err("window-capture-ext requires --save <path.ppm>".to_owned());
                }
            };
            Ok(CliCommand::WindowCaptureExt {
                query: args[2].clone(),
                preset,
                save_path,
            })
        }
        "cinema-live" => {
            if args.len() < 4 {
                return Err(
                    "usage: dimmer-cli cinema-live <query> <preset>".to_owned(),
                );
            }
            let preset = parse_cinema_preset(&args[3])?;
            Ok(CliCommand::CinemaLive {
                query: args[2].clone(),
                preset,
                trial_seconds: parse_trial_seconds(args)?,
            })
        }
        "hyprland-windows" | "hyprland-list" => Ok(CliCommand::HyprlandWindows),
        "hyprland-presets" | "hyprland-filters" => Ok(CliCommand::HyprlandPresets),
        "hyprland-filter" => {
            if args.len() < 4 {
                return Err(
                    "usage: dimmer-cli hyprland-filter <query> <preset> [--trial <seconds> | --no-trial]"
                        .to_owned(),
                );
            }
            let preset = args[3].clone();
            if preset.is_empty() || preset.contains(char::is_whitespace) {
                return Err(format!("invalid hyprland preset '{}'", args[3]));
            }
            Ok(CliCommand::HyprlandFilter {
                query: args[2].clone(),
                preset,
                trial_seconds: parse_trial_seconds(args)?,
            })
        }
        "hyprland-clear" => Ok(CliCommand::HyprlandClear {
            query: args.get(2).cloned(),
        }),
        unknown => Err(format!("unknown command '{unknown}' (try --help)")),
    }
}

fn parse_preset_name(name: &str) -> Result<VisualPreset, String> {
    match name {
        "neutral" => Ok(VisualPreset::Neutral),
        "night" => Ok(VisualPreset::NightReading),
        "ultradark" => Ok(VisualPreset::UltraDark),
        "ereader" => Ok(VisualPreset::EReader),
        "shadow" => Ok(VisualPreset::ShadowBoost),
        other => Err(format!("unknown preset '{other}'")),
    }
}

fn parse_cinema_preset(name: &str) -> Result<CinemaPreset, String> {
    CinemaPreset::from_name(name).ok_or_else(|| {
        format!(
            "unknown cinema preset '{name}' (neutral|night|ultradark|ereader|shadow|invert|crt|onebit|comic)"
        )
    })
}

fn parse_cinema_args(
    args: &[String],
) -> Result<(String, CinemaPreset, Option<PathBuf>, Option<u64>), String> {
    if args.len() < 4 {
        return Err("usage: dimmer-cli cinema <display_id> <preset> [--save <path.ppm>]".to_owned());
    }
    let preset = parse_cinema_preset(&args[3])?;
    let save_path = match args.iter().position(|arg| arg == "--save") {
        Some(index) => {
            let path = args
                .get(index.saturating_add(1))
                .ok_or_else(|| "--save requires a destination path".to_owned())?;
            Some(PathBuf::from(path))
        }
        None => None,
    };
    Ok((
        args[2].clone(),
        preset,
        save_path,
        parse_trial_seconds(args)?,
    ))
}

fn parse_trial_seconds(args: &[String]) -> Result<Option<u64>, String> {
    let no_trial = args.iter().any(|arg| arg == "--no-trial");
    let trial_index = args.iter().position(|arg| arg == "--trial");
    if no_trial && trial_index.is_some() {
        return Err("use either --trial <seconds> or --no-trial, not both".to_owned());
    }
    if no_trial {
        return Ok(None);
    }
    let Some(index) = trial_index else {
        return Ok(Some(DEFAULT_TRIAL_SECONDS));
    };
    let raw = args
        .get(index.saturating_add(1))
        .ok_or_else(|| "--trial requires a duration in seconds".to_owned())?;
    let seconds = raw
        .parse::<u64>()
        .map_err(|err| format!("invalid --trial duration '{raw}': {err}"))?;
    if !(MIN_TRIAL_SECONDS..=MAX_TRIAL_SECONDS).contains(&seconds) {
        return Err(format!(
            "--trial must be between {MIN_TRIAL_SECONDS} and {MAX_TRIAL_SECONDS} seconds"
        ));
    }
    Ok(Some(seconds))
}

fn print_usage() {
    println!(
        "Dimmer Switch for Wayland (Milestone 3 CLI, daemon & cinema)\n\
         Commands:\n\
         \x20 probe                                         Detect Wayland outputs, gamma LUTs, sysfs & DDC/CI\n\
         \x20 windows                                       List toplevel windows (handle, app_id, title)\n\
         \x20 confirm                                       Keep the current trial configuration\n\
         \x20 window-capture <query> <preset> --save <path>  Capture and filter one window frame (PPM)\n\
         \x20 window-capture-ext <query> <preset> --save     Same via portable ext-image-copy-capture\n\
         \x20 cinema-live <query> <preset>                    Live-filter a window full-screen\n\
         \x20                                              Trial: [--trial <seconds> | --no-trial]\n\
         \x20 hyprland-windows                              List Hyprland windows (address, class, title)\n\
         \x20 hyprland-presets                              List presets exposed by the loaded plugin\n\
         \x20 hyprland-filter <query> <preset>              Apply a filter to one window (in-place plugin)\n\
         \x20                                              Trial: [--trial <seconds> | --no-trial]\n\
         \x20 hyprland-clear [query]                        Clear one or all Hyprland window filters\n\
         \x20 daemon                                        Run persistent Wayland gamma/overlay service\n\
         \x20 set <display_id> <brightness> [kelvin]        Apply unified brightness (-950..1000)\n\
         \x20 preset <display_id> <name>                    Apply preset (neutral|night|ultradark|ereader|shadow)\n\
         \x20 reset <display_id>                            Restore initial baseline brightness & neutral gamma\n\
         \x20 cinema <display_id> <preset> [--save <path>]  Capture, GPU-filter and present one full-screen frame\n\
         \x20 cinema-ext <display_id> <preset> [--save]      Same via portable ext-image-copy-capture\n\
         \x20                                              Presets: neutral|night|ultradark|ereader|shadow|invert|crt|onebit|comic\n\
         \x20                                              Trial: [--trial <seconds> | --no-trial]\n\
         \n\
         Display-changing commands run a {DEFAULT_TRIAL_SECONDS}s trial by default.\n\
         Press Enter or run `dimmer-cli confirm` to keep the change; otherwise it is reverted.\n\
         Use --no-trial to apply immediately (explicit consent)."
    );
}

pub(crate) fn runtime_base_dir() -> PathBuf {
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_owned());
    PathBuf::from(runtime_dir)
}

fn ipc_socket_path() -> PathBuf {
    runtime_base_dir().join("dimmer-switch.sock")
}

fn baseline_file_path(id: &DisplayId) -> PathBuf {
    let safe_name: String = id
        .as_str()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    runtime_base_dir().join(format!("dimmer-switch-baseline-{safe_name}"))
}

#[allow(unsafe_code)]
pub(crate) fn install_shutdown_flag() -> Result<Arc<AtomicBool>, CoreError> {
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;
    let flag = Arc::new(AtomicBool::new(false));
    for sig in [SIGINT, SIGTERM] {
        let cloned = Arc::clone(&flag);
        // SAFETY: Closure only performs an async-signal-safe atomic store.
        unsafe {
            signal_hook_registry::register(sig, move || {
                cloned.store(true, Ordering::SeqCst);
            })
        }
        .map_err(|err| CoreError::BackendFailure {
            backend: "signal",
            detail: format!("failed to register signal {sig}: {err}"),
        })?;
    }
    Ok(flag)
}

fn run_probe() -> Result<(), CoreError> {
    let caps = probe_wayland_session();
    println!("Wayland session:");
    println!(
        "  WAYLAND_DISPLAY: {}",
        caps.wayland_display.as_deref().unwrap_or("<none>")
    );
    println!("  Compositor:      {:?}", caps.compositor);
    println!(
        "  Expected:        wlr-gamma-control={}, wlr-layer-shell={}",
        caps.expected_wlr_gamma_control, caps.expected_wlr_layer_shell
    );

    let wayland = match WaylandBackend::connect(true, false) {
        Ok(wl) => {
            println!(
                "  Live Wayland:    connected (gamma={}, outputs={})",
                wl.has_gamma(),
                wl.outputs().len()
            );
            for out in wl.outputs() {
                println!(
                    "    * {} ({}x{} scale={}) {}",
                    out.name.as_deref().unwrap_or("<unnamed>"),
                    out.width_px,
                    out.height_px,
                    out.scale,
                    out.description.as_deref().unwrap_or("")
                );
            }
            Some(wl)
        }
        Err(err) => {
            println!("  Live Wayland:    unavailable ({err})");
            None
        }
    };

    let sysfs = SysfsBacklightAdapter::default();
    let ddc = DdcUtilAdapter::probe();
    let composite = CompositePlatformAdapter::new(wayland.as_ref(), &sysfs, &ddc);

    let service = DimmerService::new(
        &composite,
        &composite,
        PendingWaylandGammaAdapter,
        PendingWaylandOverlayAdapter,
    );

    let displays = service.list_displays()?;
    println!("Unified displays ({}):", displays.len());
    for disp in &displays {
        let current = composite
            .read_brightness(&disp.id)
            .map(|p| format!("{} permille", p.as_u16()))
            .unwrap_or_else(|_| "software-only".to_owned());
        println!(
            "  - {} [{}] kind={:?} hw={} current={}",
            disp.id.as_str(),
            disp.label,
            disp.kind,
            disp.supports_hardware_brightness,
            current
        );
    }

    if let Some(wl) = wayland {
        wl.shutdown()?;
    }
    Ok(())
}

fn run_daemon() -> Result<(), CoreError> {
    let shutdown_flag = install_shutdown_flag()?;
    let sock_path = ipc_socket_path();
    let _ = std::fs::remove_file(&sock_path);

    let wayland = match WaylandBackend::connect(true, true) {
        Ok(wl) => Some(wl),
        Err(err) => {
            eprintln!("warning: Wayland backend unavailable ({err}); running hardware-only");
            None
        }
    };
    let sysfs = SysfsBacklightAdapter::default();
    let ddc = DdcUtilAdapter::probe();
    let composite = CompositePlatformAdapter::new(wayland.as_ref(), &sysfs, &ddc);

    let gamma_port: &dyn GammaOutputPort = match wayland.as_ref() {
        Some(wl) => wl,
        None => &PendingWaylandGammaAdapter,
    };
    let overlay_port: &dyn OverlayDimmerPort = match wayland.as_ref() {
        Some(wl) => wl,
        None => &PendingWaylandOverlayAdapter,
    };

    let service = DimmerService::new(&composite, &composite, gamma_port, overlay_port);
    service.capture_baselines()?;

    let listener = UnixListener::bind(&sock_path).map_err(|err| CoreError::BackendFailure {
        backend: "ipc",
        detail: format!("failed to bind {}: {err}", sock_path.display()),
    })?;
    listener
        .set_nonblocking(true)
        .map_err(|err| CoreError::BackendFailure {
            backend: "ipc",
            detail: format!("failed setting nonblocking listener: {err}"),
        })?;

    println!(
        "Dimmer Switch daemon listening on {} (wayland_gamma={}, wayland_overlay={})",
        sock_path.display(),
        wayland.as_ref().is_some_and(WaylandBackend::has_gamma),
        wayland.as_ref().is_some_and(WaylandBackend::has_overlay),
    );

    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: DAEMON_POLL_NS,
    };

    while !shutdown_flag.load(Ordering::SeqCst) {
        let mut fds = [PollFd::new(&listener, PollFlags::IN)];
        if poll(&mut fds, Some(&timeout)).is_err() {
            continue;
        }
        if fds[0].revents().contains(PollFlags::IN) {
            while let Ok((stream, _)) = listener.accept() {
                if let Err(err) = handle_ipc_client(stream, &service) {
                    eprintln!("ipc client error: {err}");
                }
            }
        }
    }

    println!("\nShutting down, restoring initial brightness & neutral gamma...");
    if let Err(err) = service.reset_all_baselines() {
        eprintln!("warning: failed restoring baselines: {err}");
    }
    if let Some(wl) = wayland {
        let _ = wl.shutdown();
    }
    let _ = std::fs::remove_file(&sock_path);
    Ok(())
}

fn handle_ipc_client<E, B, G, O>(
    mut stream: UnixStream,
    service: &DimmerService<E, B, G, O>,
) -> Result<(), CoreError>
where
    E: dimmer_core::ports::DisplayEnumeratorPort,
    B: BrightnessControlPort,
    G: GammaOutputPort,
    O: OverlayDimmerPort,
{
    let _ = stream.set_nonblocking(false);
    let mut limited = (&stream).take(MAX_IPC_LINE_BYTES as u64);
    let mut line = String::new();
    let mut reader = BufReader::new(&mut limited);
    let _ = reader
        .read_line(&mut line)
        .map_err(|err| CoreError::BackendFailure {
            backend: "ipc",
            detail: format!("failed reading ipc command: {err}"),
        })?;

    let response =
        dispatch_ipc_line(line.trim(), service).unwrap_or_else(|err| format!("ERR {err}\n"));

    stream
        .write_all(response.as_bytes())
        .map_err(|err| CoreError::BackendFailure {
            backend: "ipc",
            detail: format!("failed writing ipc reply: {err}"),
        })?;
    Ok(())
}

fn dispatch_ipc_line<E, B, G, O>(
    line: &str,
    service: &DimmerService<E, B, G, O>,
) -> Result<String, CoreError>
where
    E: dimmer_core::ports::DisplayEnumeratorPort,
    B: BrightnessControlPort,
    G: GammaOutputPort,
    O: OverlayDimmerPort,
{
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.is_empty() {
        return Ok("ERR empty command\n".to_owned());
    }

    match tokens[0] {
        "SET" => {
            if tokens.len() < 6 {
                return Ok(
                    "ERR usage: SET <id> <brightness> <kelvin> <shadow> <ereader>\n".to_owned(),
                );
            }
            let id = DisplayId::try_new(tokens[1])?;
            let brightness = UnifiedBrightness::try_new(parse_i16(tokens[2], "brightness")?)?;
            let kelvin = Kelvin::try_new(parse_u16(tokens[3], "kelvin")?)?;
            let shadow = Permille::try_new(parse_u16(tokens[4], "shadow_boost")?)?;
            let ereader = Permille::try_new(parse_u16(tokens[5], "ereader")?)?;

            let state = DisplayRenderState {
                brightness,
                temperature: kelvin,
                shadow_boost_permille: shadow,
                ereader_permille: ereader,
            };
            let outcome = service.apply_display_state(&id, &state)?;
            Ok(format!(
                "OK hw={} sw_dim={} gamma={} overlay={}\n",
                outcome.plan.hardware_permille.as_u16(),
                outcome.plan.software_dimming_permille.as_u16(),
                outcome.gamma_applied,
                outcome.overlay_applied
            ))
        }
        "RESET" => {
            if tokens.len() < 2 {
                return Ok("ERR usage: RESET <id>\n".to_owned());
            }
            let id = DisplayId::try_new(tokens[1])?;
            let outcome = service.reset_display(&id)?;
            Ok(format!(
                "OK reset hw={} sw_dim={} gamma={} overlay={}\n",
                outcome.plan.hardware_permille.as_u16(),
                outcome.plan.software_dimming_permille.as_u16(),
                outcome.gamma_applied,
                outcome.overlay_applied
            ))
        }
        _ => Ok("ERR unknown command\n".to_owned()),
    }
}

fn send_ipc_line(cmd: &str) -> Result<Option<String>, CoreError> {
    let sock_path = ipc_socket_path();
    let Ok(mut stream) = UnixStream::connect(&sock_path) else {
        return Ok(None);
    };
    stream
        .write_all(cmd.as_bytes())
        .map_err(|err| CoreError::BackendFailure {
            backend: "ipc",
            detail: format!("failed writing to daemon: {err}"),
        })?;
    let mut reply = String::new();
    let _ = BufReader::new(stream).read_line(&mut reply);
    Ok(Some(reply))
}

fn send_set_or_fallback(
    display_id: &str,
    state: &DisplayRenderState,
    trial_seconds: Option<u64>,
) -> Result<(), CoreError> {
    let id = DisplayId::try_new(display_id)?;
    let cmd = format!(
        "SET {} {} {} {} {}\n",
        id.as_str(),
        state.brightness.as_i16(),
        state.temperature.as_u16(),
        state.shadow_boost_permille.as_u16(),
        state.ereader_permille.as_u16()
    );
    if let Some(reply) = send_ipc_line(&cmd)? {
        print!("{reply}");
        return wait_or_revert(display_id, trial_seconds);
    }

    let sysfs = SysfsBacklightAdapter::default();
    let ddc = DdcUtilAdapter::probe();
    let composite = CompositePlatformAdapter::new(None, &sysfs, &ddc);
    // Record baseline on disk if absent before mutating hardware brightness without daemon.
    let baseline_path = baseline_file_path(&id);
    if !baseline_path.exists()
        && let Ok(current) = composite.read_brightness(&id)
    {
        let _ = std::fs::write(&baseline_path, current.as_u16().to_string());
    }

    let svc = DimmerService::new(
        &composite,
        &composite,
        PendingWaylandGammaAdapter,
        PendingWaylandOverlayAdapter,
    );
    let outcome = svc.apply_display_state(&id, state)?;
    println!(
        "OK hw={} sw_dim={} gamma={} overlay={}",
        outcome.plan.hardware_permille.as_u16(),
        outcome.plan.software_dimming_permille.as_u16(),
        outcome.gamma_applied,
        outcome.overlay_applied
    );
    eprintln!(
        "note: dimmer-cli daemon is not running; only hardware brightness persisted. Run `dimmer-cli daemon` for live Wayland gamma/overlay."
    );
    wait_or_revert(display_id, trial_seconds)
}

fn wait_or_revert(display_id: &str, trial_seconds: Option<u64>) -> Result<(), CoreError> {
    let Some(seconds) = trial_seconds else {
        return Ok(());
    };

    let trial = Trial::start(seconds)?;
    let shutdown = install_shutdown_flag()?;
    loop {
        if shutdown.load(Ordering::SeqCst) {
            send_reset_or_fallback(display_id)?;
            println!("Trial cancelled: reverted.");
            return Ok(());
        }
        match trial.outcome() {
            TrialOutcome::Confirmed => {
                println!("Configuration kept.");
                return Ok(());
            }
            TrialOutcome::Expired => {
                send_reset_or_fallback(display_id)?;
                println!("Trial expired: reverted.");
                return Ok(());
            }
            TrialOutcome::Pending => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
}

fn send_reset_or_fallback(display_id: &str) -> Result<(), CoreError> {
    let id = DisplayId::try_new(display_id)?;
    let cmd = format!("RESET {}\n", id.as_str());
    if let Some(reply) = send_ipc_line(&cmd)? {
        print!("{reply}");
        return Ok(());
    }

    let baseline_path = baseline_file_path(&id);
    let saved_hw = std::fs::read_to_string(&baseline_path)
        .ok()
        .and_then(|s| s.trim().parse::<i16>().ok())
        .and_then(|v| UnifiedBrightness::try_new(v).ok())
        .unwrap_or(UnifiedBrightness::FULL);
    let _ = std::fs::remove_file(&baseline_path);

    let state = DisplayRenderState {
        brightness: saved_hw,
        temperature: Kelvin::NEUTRAL,
        shadow_boost_permille: Permille::ZERO,
        ereader_permille: Permille::ZERO,
    };
    let sysfs = SysfsBacklightAdapter::default();
    let ddc = DdcUtilAdapter::probe();
    let composite = CompositePlatformAdapter::new(None, &sysfs, &ddc);
    let svc = DimmerService::new(
        &composite,
        &composite,
        PendingWaylandGammaAdapter,
        PendingWaylandOverlayAdapter,
    );
    let outcome = svc.apply_display_state(&id, &state)?;
    println!(
        "OK reset hw={} sw_dim={} gamma={} overlay={}",
        outcome.plan.hardware_permille.as_u16(),
        outcome.plan.software_dimming_permille.as_u16(),
        outcome.gamma_applied,
        outcome.overlay_applied
    );
    Ok(())
}

fn parse_i16(raw: &str, field: &'static str) -> Result<i16, CoreError> {
    raw.parse::<i16>().map_err(|_| CoreError::BackendFailure {
        backend: "ipc",
        detail: format!("invalid i16 for {field}: {raw}"),
    })
}

fn parse_u16(raw: &str, field: &'static str) -> Result<u16, CoreError> {
    raw.parse::<u16>().map_err(|_| CoreError::BackendFailure {
        backend: "ipc",
        detail: format!("invalid u16 for {field}: {raw}"),
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let cmd = match parse_args(&args) {
        Ok(c) => c,
        Err(msg) => {
            eprintln!("error: {msg}");
            return ExitCode::FAILURE;
        }
    };

    let result = match cmd {
        CliCommand::Help => {
            print_usage();
            Ok(())
        }
        CliCommand::Probe => run_probe(),
        CliCommand::Daemon => run_daemon(),
        CliCommand::Set {
            display_id,
            brightness,
            kelvin,
            trial_seconds,
        } => {
            let state = DisplayRenderState {
                brightness,
                temperature: kelvin,
                shadow_boost_permille: Permille::ZERO,
                ereader_permille: Permille::ZERO,
            };
            send_set_or_fallback(&display_id, &state, trial_seconds)
        }
        CliCommand::Preset {
            display_id,
            preset,
            trial_seconds,
        } => send_set_or_fallback(&display_id, &preset.to_state(), trial_seconds),
        CliCommand::Reset { display_id } => send_reset_or_fallback(&display_id),
        CliCommand::Cinema {
            display_id,
            preset,
            save_path,
            trial_seconds,
        } => cinema::run(
            &display_id,
            preset,
            save_path.as_deref(),
            trial_seconds,
            cinema::CaptureMode::Preferred,
        ),
        CliCommand::CinemaExt {
            display_id,
            preset,
            save_path,
            trial_seconds,
        } => cinema::run(
            &display_id,
            preset,
            save_path.as_deref(),
            trial_seconds,
            cinema::CaptureMode::Ext,
        ),
        CliCommand::WindowCapture {
            query,
            preset,
            save_path,
        } => cinema::capture_window_frame(&query, preset, &save_path),
        CliCommand::WindowCaptureExt {
            query,
            preset,
            save_path,
        } => cinema::capture_window_frame_ext(&query, preset, &save_path),
        CliCommand::CinemaLive {
            query,
            preset,
            trial_seconds,
        } => cinema::run_live(&query, preset, trial_seconds),
        CliCommand::HyprlandWindows => hyprland::list_windows(),
        CliCommand::HyprlandPresets => hyprland::list_presets(),
        CliCommand::HyprlandFilter {
            query,
            preset,
            trial_seconds,
        } => hyprland::apply(&query, &preset, trial_seconds),
        CliCommand::HyprlandClear { query } => hyprland::clear(query.as_deref()),
        CliCommand::Confirm => failsafe::confirm_active_trial(),
        CliCommand::Windows => windows::run(),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_probe_by_default() {
        let args = vec!["dimmer-cli".to_owned()];
        assert_eq!(parse_args(&args), Ok(CliCommand::Probe));
    }

    #[test]
    fn parses_daemon_and_reset() {
        let d = vec!["dimmer-cli".to_owned(), "daemon".to_owned()];
        assert_eq!(parse_args(&d), Ok(CliCommand::Daemon));

        let r = vec![
            "dimmer-cli".to_owned(),
            "reset".to_owned(),
            "eDP-1".to_owned(),
        ];
        assert_eq!(
            parse_args(&r),
            Ok(CliCommand::Reset {
                display_id: "eDP-1".to_owned()
            })
        );
    }

    #[test]
    fn parses_set_with_negative_ultra_dimming() {
        let args = vec![
            "dimmer-cli".to_owned(),
            "set".to_owned(),
            "intel_backlight".to_owned(),
            "-450".to_owned(),
            "3200".to_owned(),
        ];
        assert_eq!(
            parse_args(&args),
            Ok(CliCommand::Set {
                display_id: "intel_backlight".to_owned(),
                brightness: UnifiedBrightness::new_clamped(-450),
                kelvin: Kelvin::try_new(3200).unwrap_or(Kelvin::NEUTRAL),
                trial_seconds: Some(DEFAULT_TRIAL_SECONDS),
            })
        );
    }

    #[test]
    fn parses_set_and_preset_trial_flags() {
        let set = vec![
            "dimmer-cli".to_owned(),
            "set".to_owned(),
            "intel_backlight".to_owned(),
            "500".to_owned(),
            "3200".to_owned(),
            "--no-trial".to_owned(),
        ];
        assert_eq!(
            parse_args(&set),
            Ok(CliCommand::Set {
                display_id: "intel_backlight".to_owned(),
                brightness: UnifiedBrightness::new_clamped(500),
                kelvin: Kelvin::try_new(3200).unwrap_or(Kelvin::NEUTRAL),
                trial_seconds: None,
            })
        );

        let preset = vec![
            "dimmer-cli".to_owned(),
            "preset".to_owned(),
            "eDP-1".to_owned(),
            "night".to_owned(),
            "--trial".to_owned(),
            "20".to_owned(),
        ];
        assert_eq!(
            parse_args(&preset),
            Ok(CliCommand::Preset {
                display_id: "eDP-1".to_owned(),
                preset: VisualPreset::NightReading,
                trial_seconds: Some(20),
            })
        );
    }

    #[test]
    fn parses_cinema_with_and_without_save() {
        let plain = vec![
            "dimmer-cli".to_owned(),
            "cinema".to_owned(),
            "eDP-1".to_owned(),
            "ereader".to_owned(),
        ];
        assert_eq!(
            parse_args(&plain),
            Ok(CliCommand::Cinema {
                display_id: "eDP-1".to_owned(),
                preset: CinemaPreset::EReader,
                save_path: None,
                trial_seconds: Some(DEFAULT_TRIAL_SECONDS),
            })
        );

        let saved = vec![
            "dimmer-cli".to_owned(),
            "cinema".to_owned(),
            "eDP-1".to_owned(),
            "onebit".to_owned(),
            "--save".to_owned(),
            "/tmp/frame.ppm".to_owned(),
        ];
        assert_eq!(
            parse_args(&saved),
            Ok(CliCommand::Cinema {
                display_id: "eDP-1".to_owned(),
                preset: CinemaPreset::OneBit,
                save_path: Some(PathBuf::from("/tmp/frame.ppm")),
                trial_seconds: Some(DEFAULT_TRIAL_SECONDS),
            })
        );
    }

    #[test]
    fn parses_cinema_ext_with_save() {
        let args = vec![
            "dimmer-cli".to_owned(),
            "cinema-ext".to_owned(),
            "eDP-1".to_owned(),
            "comic".to_owned(),
            "--save".to_owned(),
            "/tmp/ext.ppm".to_owned(),
        ];
        assert_eq!(
            parse_args(&args),
            Ok(CliCommand::CinemaExt {
                display_id: "eDP-1".to_owned(),
                preset: CinemaPreset::Comic,
                save_path: Some(PathBuf::from("/tmp/ext.ppm")),
                trial_seconds: Some(DEFAULT_TRIAL_SECONDS),
            })
        );
    }

    #[test]
    fn rejects_unknown_cinema_preset() {
        let args = vec![
            "dimmer-cli".to_owned(),
            "cinema".to_owned(),
            "eDP-1".to_owned(),
            "sepia".to_owned(),
        ];
        assert!(parse_args(&args).is_err());
    }

    #[test]
    fn parses_windows_alias() {
        let args = vec!["dimmer-cli".to_owned(), "list-windows".to_owned()];
        assert_eq!(parse_args(&args), Ok(CliCommand::Windows));
    }

    #[test]
    fn parses_window_capture_with_save() {
        let args = vec![
            "dimmer-cli".to_owned(),
            "window-capture".to_owned(),
            "dimmer-switch".to_owned(),
            "comic".to_owned(),
            "--save".to_owned(),
            "/tmp/window.ppm".to_owned(),
        ];
        assert_eq!(
            parse_args(&args),
            Ok(CliCommand::WindowCapture {
                query: "dimmer-switch".to_owned(),
                preset: CinemaPreset::Comic,
                save_path: PathBuf::from("/tmp/window.ppm"),
            })
        );
    }

    #[test]
    fn parses_window_capture_ext() {
        let args = vec![
            "dimmer-cli".to_owned(),
            "window-capture-ext".to_owned(),
            "dimmer-switch".to_owned(),
            "ereader".to_owned(),
            "--save".to_owned(),
            "/tmp/ext-window.ppm".to_owned(),
        ];
        assert_eq!(
            parse_args(&args),
            Ok(CliCommand::WindowCaptureExt {
                query: "dimmer-switch".to_owned(),
                preset: CinemaPreset::EReader,
                save_path: PathBuf::from("/tmp/ext-window.ppm"),
            })
        );
    }

    #[test]
    fn window_capture_requires_save() {
        let args = vec![
            "dimmer-cli".to_owned(),
            "window-capture".to_owned(),
            "dimmer-switch".to_owned(),
            "comic".to_owned(),
        ];
        assert!(parse_args(&args).is_err());
    }

    #[test]
    fn parses_cinema_live() {
        let args = vec![
            "dimmer-cli".to_owned(),
            "cinema-live".to_owned(),
            "firefox".to_owned(),
            "crt".to_owned(),
        ];
        assert_eq!(
            parse_args(&args),
            Ok(CliCommand::CinemaLive {
                query: "firefox".to_owned(),
                preset: CinemaPreset::Crt,
                trial_seconds: Some(DEFAULT_TRIAL_SECONDS),
            })
        );
    }

    #[test]
    fn parses_trial_options() {
        let no_trial = vec![
            "dimmer-cli".to_owned(),
            "cinema-live".to_owned(),
            "firefox".to_owned(),
            "crt".to_owned(),
            "--no-trial".to_owned(),
        ];
        assert_eq!(
            parse_args(&no_trial),
            Ok(CliCommand::CinemaLive {
                query: "firefox".to_owned(),
                preset: CinemaPreset::Crt,
                trial_seconds: None,
            })
        );

        let custom = vec![
            "dimmer-cli".to_owned(),
            "cinema".to_owned(),
            "eDP-1".to_owned(),
            "ereader".to_owned(),
            "--trial".to_owned(),
            "20".to_owned(),
        ];
        assert_eq!(
            parse_args(&custom),
            Ok(CliCommand::Cinema {
                display_id: "eDP-1".to_owned(),
                preset: CinemaPreset::EReader,
                save_path: None,
                trial_seconds: Some(20),
            })
        );

        let invalid = vec![
            "dimmer-cli".to_owned(),
            "cinema".to_owned(),
            "eDP-1".to_owned(),
            "ereader".to_owned(),
            "--trial".to_owned(),
            "1".to_owned(),
        ];
        assert!(parse_args(&invalid).is_err());

        let conflict = vec![
            "dimmer-cli".to_owned(),
            "cinema".to_owned(),
            "eDP-1".to_owned(),
            "ereader".to_owned(),
            "--trial".to_owned(),
            "20".to_owned(),
            "--no-trial".to_owned(),
        ];
        assert!(parse_args(&conflict).is_err());
    }

    #[test]
    fn parses_confirmation_command() {
        let args = vec!["dimmer-cli".to_owned(), "confirm".to_owned()];
        assert_eq!(parse_args(&args), Ok(CliCommand::Confirm));
    }

    #[test]
    fn parses_hyprland_commands() {
        let list = vec!["dimmer-cli".to_owned(), "hyprland-windows".to_owned()];
        assert_eq!(parse_args(&list), Ok(CliCommand::HyprlandWindows));

        let filter = vec![
            "dimmer-cli".to_owned(),
            "hyprland-filter".to_owned(),
            "0x1234".to_owned(),
            "ereader".to_owned(),
            "--no-trial".to_owned(),
        ];
        assert_eq!(
            parse_args(&filter),
            Ok(CliCommand::HyprlandFilter {
                query: "0x1234".to_owned(),
                preset: "ereader".to_owned(),
                trial_seconds: None,
            })
        );

        let presets = vec!["dimmer-cli".to_owned(), "hyprland-presets".to_owned()];
        assert_eq!(parse_args(&presets), Ok(CliCommand::HyprlandPresets));

        let clear = vec![
            "dimmer-cli".to_owned(),
            "hyprland-clear".to_owned(),
            "0x1234".to_owned(),
        ];
        assert_eq!(
            parse_args(&clear),
            Ok(CliCommand::HyprlandClear {
                query: Some("0x1234".to_owned())
            })
        );

        let clear_all = vec!["dimmer-cli".to_owned(), "hyprland-clear".to_owned()];
        assert_eq!(
            parse_args(&clear_all),
            Ok(CliCommand::HyprlandClear { query: None })
        );
    }
}
