//! `wlr-gamma-control-unstable-v1` client managing per-output 16-bit gamma LUTs.

use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};

use dimmer_core::color::GammaLut256;
use dimmer_core::types::{CoreError, GAMMA_LUT_LEN, MAX_DISPLAYS};
use rustix::fs::{MemfdFlags, memfd_create};
use rustix::io::pwrite;

use crate::client::WaylandConnection;
use crate::wire::WireReader;

/// Upper bound on compositor-advertised gamma ramp length.
pub const MAX_GAMMA_SIZE: usize = 8192;

#[derive(Debug, Clone)]
struct OutputGammaState {
    control_id: u32,
    gamma_size: usize,
    failed: bool,
}

/// Manages `zwlr_gamma_control_manager_v1` controls across Wayland outputs.
pub struct WaylandGammaManager {
    manager_id: u32,
    controls: HashMap<String, OutputGammaState>,
}

impl WaylandGammaManager {
    /// Binds `zwlr_gamma_control_manager_v1` and allocates per-output controls.
    pub fn initialize(conn: &mut WaylandConnection) -> Result<Self, CoreError> {
        let global = conn
            .find_global("zwlr_gamma_control_manager_v1")
            .ok_or(CoreError::Unsupported {
                capability: "zwlr_gamma_control_manager_v1",
            })?
            .clone();

        let outputs = conn.enumerate_outputs()?;
        if outputs.len() > MAX_DISPLAYS {
            return Err(CoreError::CapacityExceeded {
                resource: "wayland_outputs",
                limit: MAX_DISPLAYS,
            });
        }

        let manager_id = conn.bind_global(global.name, "zwlr_gamma_control_manager_v1", 1)?;
        let mut controls = HashMap::new();
        let mut pending_by_id: HashMap<u32, String> = HashMap::new();

        for (idx, out) in outputs.iter().enumerate() {
            let output_key = out
                .name
                .clone()
                .unwrap_or_else(|| format!("wl_output_{idx}"));
            let control_id = conn.alloc_id()?;
            // zwlr_gamma_control_manager_v1::get_gamma_control (opcode 0)
            conn.send_request(manager_id, 0, None, |args| {
                args.push_u32(control_id)?;
                args.push_u32(out.object_id)
            })?;
            pending_by_id.insert(control_id, output_key.clone());
            controls.insert(
                output_key,
                OutputGammaState {
                    control_id,
                    gamma_size: 0,
                    failed: false,
                },
            );
        }

        if !controls.is_empty() {
            conn.roundtrip()?;
            while let Some(ev) = conn.pop_event() {
                if let Some(key) = pending_by_id.get(&ev.object_id)
                    && let Some(state) = controls.get_mut(key)
                {
                    match ev.opcode {
                        0 => {
                            // gamma_size(size: uint)
                            let mut reader = WireReader::new(&ev.payload);
                            let size = reader.read_u32()? as usize;
                            if (1..=MAX_GAMMA_SIZE).contains(&size) {
                                state.gamma_size = size;
                            } else {
                                state.failed = true;
                            }
                        }
                        1 => {
                            // failed()
                            state.failed = true;
                        }
                        _ => {}
                    }
                }
            }
        }

        Ok(Self {
            manager_id,
            controls,
        })
    }

    /// Lists output names discovered by this gamma manager along with their hardware LUT sizes.
    pub fn output_gamma_sizes(&self) -> Vec<(String, usize, bool)> {
        self.controls
            .iter()
            .map(|(name, st)| (name.clone(), st.gamma_size, st.failed))
            .collect()
    }

    /// Applies `lut` to `output_name` (or all outputs if `output_name == "all"`).
    pub fn apply_lut(
        &self,
        conn: &mut WaylandConnection,
        output_name: &str,
        lut: &GammaLut256,
    ) -> Result<(), CoreError> {
        let state = self
            .controls
            .get(output_name)
            .ok_or_else(|| CoreError::DisplayNotFound {
                id: output_name.to_owned(),
            })?;

        if state.failed || state.gamma_size == 0 {
            return Err(CoreError::Unsupported {
                capability: "zwlr_gamma_control_v1",
            });
        }

        let memfd = build_gamma_memfd(lut, state.gamma_size)?;
        // zwlr_gamma_control_v1::set_gamma (opcode 0, fd)
        conn.send_request(state.control_id, 0, Some(memfd.as_fd()), |_args| Ok(()))?;
        conn.roundtrip()?;
        Ok(())
    }

    /// Destroys protocol objects cleanly on shutdown.
    pub fn destroy(self, conn: &mut WaylandConnection) -> Result<(), CoreError> {
        for state in self.controls.values() {
            // zwlr_gamma_control_v1::destroy (opcode 1)
            conn.send_request(state.control_id, 1, None, |_args| Ok(()))?;
        }
        // zwlr_gamma_control_manager_v1::destroy (opcode 1)
        conn.send_request(self.manager_id, 1, None, |_args| Ok(()))?;
        Ok(())
    }
}

/// Resamples a 256-entry [`GammaLut256`] to any compositor-advertised `target_size` (`1..=8192`).
pub fn resample_gamma_lut(lut: &GammaLut256, target_size: usize) -> Result<Vec<u8>, CoreError> {
    if !(1..=MAX_GAMMA_SIZE).contains(&target_size) {
        return Err(CoreError::OutOfRange {
            field: "gamma_size",
            value: target_size as i64,
            min: 1,
            max: MAX_GAMMA_SIZE as i64,
        });
    }

    let channel_bytes = target_size.saturating_mul(2);
    let total_bytes = channel_bytes.saturating_mul(3);
    let mut out = Vec::with_capacity(total_bytes);

    let channels = [&lut.red, &lut.green, &lut.blue];
    for channel in channels {
        for idx in 0..target_size {
            let sample = interpolate_channel_sample(channel, idx, target_size);
            out.extend_from_slice(&sample.to_ne_bytes());
        }
    }

    assert_eq!(out.len(), total_bytes);
    Ok(out)
}

fn interpolate_channel_sample(channel: &[u16; GAMMA_LUT_LEN], idx: usize, target_size: usize) -> u16 {
    if target_size == 1 {
        return channel[GAMMA_LUT_LEN - 1];
    }
    if target_size == GAMMA_LUT_LEN {
        return channel[idx];
    }

    let max_src = (GAMMA_LUT_LEN - 1) as f64;
    let max_dst = target_size.saturating_sub(1) as f64;
    let pos = (idx as f64) * max_src / max_dst;
    let lo = (pos.floor() as usize).min(GAMMA_LUT_LEN - 1);
    let hi = (lo.saturating_add(1)).min(GAMMA_LUT_LEN - 1);
    let frac = pos - (lo as f64);

    let v0 = f64::from(channel[lo]);
    let v1 = f64::from(channel[hi]);
    let interpolated = (v0 + (v1 - v0) * frac).round().clamp(0.0, f64::from(u16::MAX));
    interpolated as u16
}

fn build_gamma_memfd(lut: &GammaLut256, gamma_size: usize) -> Result<OwnedFd, CoreError> {
    let bytes = resample_gamma_lut(lut, gamma_size)?;
    let fd = memfd_create(c"dimmer-gamma-lut", MemfdFlags::CLOEXEC).map_err(|err| {
        CoreError::BackendFailure {
            backend: "wayland_gamma",
            detail: format!("memfd_create failed: {err}"),
        }
    })?;

    let mut written = 0usize;
    while written < bytes.len() {
        let n = pwrite(&fd, &bytes[written..], written as u64).map_err(|err| {
            CoreError::BackendFailure {
                backend: "wayland_gamma",
                detail: format!("pwrite gamma memfd failed: {err}"),
            }
        })?;
        if n == 0 {
            return Err(CoreError::BackendFailure {
                backend: "wayland_gamma",
                detail: "pwrite wrote 0 bytes".to_owned(),
            });
        }
        written = written.saturating_add(n);
    }

    assert_eq!(written, bytes.len());
    Ok(fd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_identity_lut_to_256_and_1024_cleanly() {
        let lut = GammaLut256::identity();
        let exact = resample_gamma_lut(&lut, 256);
        assert!(exact.is_ok());
        if let Ok(buf) = exact {
            assert_eq!(buf.len(), 256 * 3 * 2);
        }

        let upscaled = resample_gamma_lut(&lut, 1024);
        assert!(upscaled.is_ok());
        if let Ok(buf) = upscaled {
            assert_eq!(buf.len(), 1024 * 3 * 2);
            let first = u16::from_ne_bytes([buf[0], buf[1]]);
            let last_r = u16::from_ne_bytes([buf[2046], buf[2047]]);
            assert_eq!(first, 0);
            assert_eq!(last_r, u16::MAX);
        }
    }

    #[test]
    fn rejects_out_of_range_gamma_size() {
        let lut = GammaLut256::identity();
        assert!(resample_gamma_lut(&lut, 0).is_err());
        assert!(resample_gamma_lut(&lut, MAX_GAMMA_SIZE + 1).is_err());
    }
}
