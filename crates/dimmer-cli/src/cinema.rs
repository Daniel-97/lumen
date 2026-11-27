//! Cinema / E-reader CLI feature: capture one frame, GPU-filter it, then save or present it.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

use dimmer_core::cinema::{
    FrameFilterPort, FramePresentationPort, FrameView, MAX_FRAME_BYTES, ScreenCapturePort,
};
use dimmer_core::types::{CoreError, DisplayId};
use dimmer_gpu::cinema::{CinemaPreset, CinemaProcessor};
use dimmer_linux::wayland_adapter::WaylandBackend;

/// Sleep interval while holding the presented overlay (`100 ms`).
const HOLD_POLL_MS: u64 = 100;

/// Runs `dimmer-cli cinema <display_id> <preset> [--save <path.ppm>]`.
pub fn run(
    display_id: &str,
    preset: CinemaPreset,
    save_path: Option<&Path>,
) -> Result<(), CoreError> {
    let id = DisplayId::try_new(display_id)?;
    let backend = WaylandBackend::connect_with_cinema()?;

    if !backend.has_screencopy() {
        return Err(CoreError::Unsupported {
            capability: "zwlr_screencopy_manager_v1",
        });
    }

    let captured = backend.capture_frame(&id)?;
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

    backend.present_frame(&id, &filtered.view())?;
    println!(
        "Cinema overlay active on {} (press Ctrl+C to exit)",
        id.as_str()
    );

    let shutdown = crate::install_shutdown_flag()?;
    while !shutdown.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(HOLD_POLL_MS));
    }

    backend.clear_frame(&id)?;
    backend.shutdown()?;
    println!("Cinema overlay cleared");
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
