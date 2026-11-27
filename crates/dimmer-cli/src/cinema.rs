//! Cinema / E-reader CLI feature: capture one frame, GPU-filter it, then save or present it.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use dimmer_core::cinema::{
    FrameFilterPort, FramePresentationPort, FrameView, MAX_FRAME_BYTES, ScreenCapturePort,
};
use dimmer_core::types::{CoreError, DisplayId};
use dimmer_gpu::cinema::{CinemaPreset, CinemaProcessor};
use dimmer_linux::wayland_adapter::WaylandBackend;

use crate::failsafe::{Trial, TrialOutcome};

/// Sleep interval while holding the presented overlay (`100 ms`).
const HOLD_POLL_MS: u64 = 100;

/// Live capture/presentation target interval (`~30 fps`).
const LIVE_FRAME_INTERVAL_US: u64 = 33_333;

/// Capture backend selected by the M3 full-output commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureMode {
    /// Prefer `wlr-screencopy`, fall back to `ext-image-copy-capture`.
    Preferred,
    /// Force the portable `ext-image-copy-capture` path.
    Ext,
}

/// Runs `dimmer-cli cinema <display_id> <preset> [--save <path.ppm>]`.
pub fn run(
    display_id: &str,
    preset: CinemaPreset,
    save_path: Option<&Path>,
    trial_seconds: Option<u64>,
    capture_mode: CaptureMode,
) -> Result<(), CoreError> {
    let id = DisplayId::try_new(display_id)?;
    let backend = match capture_mode {
        CaptureMode::Preferred => WaylandBackend::connect_with_cinema()?,
        CaptureMode::Ext => WaylandBackend::connect_with_cinema_ext()?,
    };

    let capture_supported = match capture_mode {
        CaptureMode::Preferred => backend.has_screencopy() || backend.has_ext_capture(),
        CaptureMode::Ext => backend.has_ext_capture(),
    };
    if !capture_supported {
        return Err(CoreError::Unsupported {
            capability: match capture_mode {
                CaptureMode::Preferred => "screen_capture",
                CaptureMode::Ext => "ext_image_copy_capture_manager_v1",
            },
        });
    }

    let captured = match capture_mode {
        CaptureMode::Preferred => backend.capture_frame(&id)?,
        CaptureMode::Ext => backend.capture_frame_ext(&id)?,
    };
    println!(
        "Captured {}x{} RGBA8 frame from {}",
        captured.width_px(),
        captured.height_px(),
        id.as_str()
    );

    let processor = CinemaProcessor::create(captured.width_px(), captured.height_px(), preset)?;
    println!(
        "GPU backend: {} | preset: {}",
        processor.backend_name(),
        preset.name()
    );

    let filtered = processor.filter_frame(&captured.view())?;

    if let Some(path) = save_path {
        write_ppm(path, &filtered.view())?;
        println!(
            "Saved filtered frame to {} ({} bytes)",
            path.display(),
            filtered.rgba8().len()
        );
        backend.shutdown()?;
        return Ok(());
    }

    if !backend.has_overlay() {
        return Err(CoreError::Unsupported {
            capability: "zwlr_layer_shell_v1",
        });
    }

    let trial = trial_seconds.map(Trial::start).transpose()?;
    backend.present_frame(&id, &filtered.view())?;
    println!(
        "Cinema overlay active on {} (press Ctrl+C to exit)",
        id.as_str()
    );

    let shutdown = crate::install_shutdown_flag()?;
    loop {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        if let Some(trial) = &trial {
            match trial.outcome() {
                TrialOutcome::Confirmed => {}
                TrialOutcome::Expired => {
                    println!("Trial expired: reverting cinema overlay.");
                    break;
                }
                TrialOutcome::Pending => {}
            }
        }
        std::thread::sleep(Duration::from_millis(HOLD_POLL_MS));
    }

    backend.clear_frame(&id)?;
    backend.shutdown()?;
    println!("Cinema overlay cleared");
    Ok(())
}

/// Runs `dimmer-cli window-capture <query> <preset> --save <path.ppm>`.
pub fn capture_window_frame(
    query: &str,
    preset: CinemaPreset,
    save_path: &Path,
) -> Result<(), CoreError> {
    let backend = WaylandBackend::connect_with_window_capture()?;
    if !backend.has_toplevels() {
        return Err(CoreError::Unsupported {
            capability: "zwlr_foreign_toplevel_manager_v1",
        });
    }
    if !backend.has_toplevel_export() {
        return Err(CoreError::Unsupported {
            capability: "hyprland_toplevel_export_manager_v1",
        });
    }

    let window = backend.find_window(query)?;
    println!(
        "Selected window: {} (handle {})",
        window.label(),
        window.handle_id
    );

    let captured = backend.capture_window(window.handle_id)?;
    println!(
        "Captured {}x{} RGBA8 frame from window",
        captured.width_px(),
        captured.height_px()
    );

    let processor = CinemaProcessor::create(captured.width_px(), captured.height_px(), preset)?;
    println!(
        "GPU backend: {} | preset: {}",
        processor.backend_name(),
        preset.name()
    );

    let filtered = processor.filter_frame(&captured.view())?;
    write_ppm(save_path, &filtered.view())?;
    println!(
        "Saved filtered window frame to {} ({} bytes)",
        save_path.display(),
        filtered.rgba8().len()
    );

    backend.shutdown()?;
    Ok(())
}

/// Captures one window frame through the portable ext-image-copy adapter.
pub fn capture_window_frame_ext(
    query: &str,
    preset: CinemaPreset,
    save_path: &Path,
) -> Result<(), CoreError> {
    let backend = WaylandBackend::connect_with_cinema_ext()?;
    if !backend.has_ext_capture() {
        return Err(CoreError::Unsupported {
            capability: "ext_image_copy_capture_manager_v1",
        });
    }

    let captured = backend.capture_toplevel_ext(query)?;
    println!(
        "Captured {}x{} RGBA8 frame from ext toplevel '{}'",
        captured.width_px(),
        captured.height_px(),
        query
    );

    let processor = CinemaProcessor::create(captured.width_px(), captured.height_px(), preset)?;
    println!(
        "GPU backend: {} | preset: {}",
        processor.backend_name(),
        preset.name()
    );

    let filtered = processor.filter_frame(&captured.view())?;
    write_ppm(save_path, &filtered.view())?;
    println!(
        "Saved filtered ext window frame to {} ({} bytes)",
        save_path.display(),
        filtered.rgba8().len()
    );

    backend.shutdown()?;
    Ok(())
}

/// Runs `dimmer-cli cinema-live <query> <preset> [--trial <seconds>|--no-trial>` until Ctrl+C.
pub fn run_live(
    query: &str,
    preset: CinemaPreset,
    trial_seconds: Option<u64>,
) -> Result<(), CoreError> {
    let backend = WaylandBackend::connect_with_cinema_live()?;
    if !backend.has_toplevels() {
        return Err(CoreError::Unsupported {
            capability: "zwlr_foreign_toplevel_manager_v1",
        });
    }
    if !backend.has_toplevel_export() {
        return Err(CoreError::Unsupported {
            capability: "hyprland_toplevel_export_manager_v1",
        });
    }
    if !backend.has_overlay() {
        return Err(CoreError::Unsupported {
            capability: "zwlr_layer_shell_v1",
        });
    }

    let window = backend.find_window(query)?;
    let output_name = window
        .output_ids
        .first()
        .and_then(|object_id| backend.output_name_for_id(*object_id))
        .or_else(|| backend.first_output_name())
        .ok_or(CoreError::Unsupported {
            capability: "wayland_output",
        })?
        .to_owned();
    let output_id = DisplayId::try_new(&output_name)?;

    println!(
        "Live window: {} (handle {}) -> output {}",
        window.label(),
        window.handle_id,
        output_name
    );

    let initial = backend.capture_window(window.handle_id)?;
    let mut processor = CinemaProcessor::create(initial.width_px(), initial.height_px(), preset)?;
    println!(
        "GPU backend: {} | preset: {} | {}x{}",
        processor.backend_name(),
        preset.name(),
        processor.width_px(),
        processor.height_px()
    );
    println!("Cinema live overlay active (press Ctrl+C to exit)");

    let trial = trial_seconds.map(Trial::start).transpose()?;
    let shutdown = crate::install_shutdown_flag()?;
    let interval = Duration::from_micros(LIVE_FRAME_INTERVAL_US);
    let started_at = Instant::now();
    let mut presented_frames: u64 = 0;

    while !shutdown.load(Ordering::SeqCst) {
        if let Some(trial) = &trial {
            match trial.outcome() {
                TrialOutcome::Confirmed => {}
                TrialOutcome::Expired => {
                    println!("Trial expired: reverting live overlay.");
                    break;
                }
                TrialOutcome::Pending => {}
            }
        }

        let started = Instant::now();

        let captured = match backend.capture_window(window.handle_id) {
            Ok(frame) => frame,
            Err(CoreError::Interrupted { .. }) => break,
            Err(err) => {
                eprintln!("window capture stopped: {err}");
                break;
            }
        };

        if captured.width_px() != processor.width_px()
            || captured.height_px() != processor.height_px()
        {
            processor =
                CinemaProcessor::create(captured.width_px(), captured.height_px(), preset)?;
        }

        let filtered = match processor.filter_frame(&captured.view()) {
            Ok(frame) => frame,
            Err(err) => {
                eprintln!("GPU filter stopped: {err}");
                break;
            }
        };

        match backend.present_frame_status(&output_id, &filtered.view()) {
            Ok(presented) => {
                if presented {
                    presented_frames = presented_frames.saturating_add(1);
                }
            }
            Err(CoreError::Interrupted { .. }) => break,
            Err(err) => {
                eprintln!("overlay presentation stopped: {err}");
                break;
            }
        }

        if let Some(remaining) = interval.checked_sub(started.elapsed()) {
            std::thread::sleep(remaining);
        }
    }

    let clear_result = backend.clear_frame(&output_id);
    let shutdown_result = backend.shutdown();
    clear_result?;
    shutdown_result?;
    println!(
        "Cinema live overlay cleared ({} frames in {:.1}s)",
        presented_frames,
        started_at.elapsed().as_secs_f64()
    );
    Ok(())
}

fn write_ppm(path: &Path, frame: &FrameView<'_>) -> Result<(), CoreError> {
    let file = File::create(path).map_err(|err| io_failure("create ppm failed", err))?;
    let mut out = BufWriter::new(file);

    let header = format!("P6\n{} {}\n255\n", frame.width_px(), frame.height_px());
    out.write_all(header.as_bytes())
        .map_err(|err| io_failure("write ppm header failed", err))?;

    let width = usize::try_from(frame.width_px()).map_err(|_| CoreError::CapacityExceeded {
        resource: "ppm_width_px",
        limit: MAX_FRAME_BYTES,
    })?;
    let row_bytes = width.checked_mul(4).ok_or(CoreError::CapacityExceeded {
        resource: "ppm_row_bytes",
        limit: MAX_FRAME_BYTES,
    })?;
    let rgb_capacity = width.checked_mul(3).ok_or(CoreError::CapacityExceeded {
        resource: "ppm_row_bytes",
        limit: MAX_FRAME_BYTES,
    })?;

    let mut rgb_row = Vec::with_capacity(rgb_capacity);
    for rgba_row in frame.rgba8().chunks_exact(row_bytes) {
        rgb_row.clear();
        for pixel in rgba_row.as_chunks::<4>().0 {
            rgb_row.extend_from_slice(&pixel[..3]);
        }
        out.write_all(&rgb_row)
            .map_err(|err| io_failure("write ppm row failed", err))?;
    }

    out.flush()
        .map_err(|err| io_failure("flush ppm failed", err))?;
    Ok(())
}

fn io_failure(context: &str, err: std::io::Error) -> CoreError {
    CoreError::BackendFailure {
        backend: "cinema_ppm",
        detail: format!("{context}: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dimmer_core::cinema::CapturedFrame;

    #[test]
    fn writes_ppm_header_and_rgb_rows() {
        let path =
            std::env::temp_dir().join(format!("dimmer-cinema-ppm-{}.ppm", std::process::id()));
        let frame = CapturedFrame::try_new(2, 1, vec![1, 2, 3, 255, 4, 5, 6, 255]);
        assert!(frame.is_ok());
        let Ok(frame) = frame else {
            return;
        };

        let result = write_ppm(&path, &frame.view());
        assert!(result.is_ok());

        if let Ok(bytes) = std::fs::read(&path) {
            assert_eq!(bytes, b"P6\n2 1\n255\n\x01\x02\x03\x04\x05\x06");
        }
        let _ = std::fs::remove_file(&path);
    }
}
