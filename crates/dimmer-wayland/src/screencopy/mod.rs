//! One-shot `zwlr_screencopy_manager_v1` output capture over the pure-Rust Wayland wire client.

mod shm;

use std::os::fd::{AsFd, OwnedFd};

use dimmer_core::cinema::{CapturedFrame, MAX_FRAME_BYTES};
use dimmer_core::types::{CoreError, MAX_DISPLAYS};
use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use rustix::io::pread;

pub use shm::{
    ShmFormat, ShmFrameSpec, WL_SHM_FORMAT_ABGR8888, WL_SHM_FORMAT_ARGB8888,
    WL_SHM_FORMAT_XBGR8888, WL_SHM_FORMAT_XRGB8888, convert_to_rgba8,
};

use crate::client::{OwnedEvent, WaylandConnection, WaylandOutputInfo};
use crate::wire::WireReader;

/// Maximum blocking wait for a single compositor event batch (`5 s`).
pub const CAPTURE_EVENT_TIMEOUT_MS: u64 = 5_000;

/// Maximum event dispatch iterations for one capture request.
pub const MAX_CAPTURE_READS: usize = 32;

/// Maximum unrelated events deferred while a capture is in flight.
pub const MAX_DEFERRED_EVENTS: usize = 64;

/// Maximum bounded `pread` iterations for one captured buffer.
pub const MAX_PREAD_READS: usize = 4_096;

const SCREENCOPY_MANAGER: &str = "zwlr_screencopy_manager_v1";
const SCREENCOPY_MANAGER_VERSION: u32 = 3;

/// Bound `zwlr_screencopy_manager_v1` plus the outputs it can capture.
pub struct WaylandScreencopy {
    manager_id: u32,
    manager_version: u32,
    shm_id: u32,
    outputs: Vec<WaylandOutputInfo>,
}

impl WaylandScreencopy {
    /// Binds the screencopy + SHM globals and snapshots the available outputs.
    pub fn initialize(
        conn: &mut WaylandConnection,
        outputs: &[WaylandOutputInfo],
    ) -> Result<Self, CoreError> {
        if outputs.len() > MAX_DISPLAYS {
            return Err(CoreError::CapacityExceeded {
                resource: "screencopy_outputs",
                limit: MAX_DISPLAYS,
            });
        }

        let manager_global = conn
            .find_global(SCREENCOPY_MANAGER)
            .ok_or(CoreError::Unsupported {
                capability: SCREENCOPY_MANAGER,
            })?
            .clone();
        let shm_global = conn
            .find_global("wl_shm")
            .ok_or(CoreError::Unsupported {
                capability: "wl_shm",
            })?
            .clone();

        let manager_version = manager_global.version.min(SCREENCOPY_MANAGER_VERSION);
        let manager_id =
            conn.bind_global(manager_global.name, SCREENCOPY_MANAGER, manager_version)?;
        let shm_id = conn.bind_global(shm_global.name, "wl_shm", 1)?;

        Ok(Self {
            manager_id,
            manager_version,
            shm_id,
            outputs: outputs.to_vec(),
        })
    }

    /// Returns true when this manager can capture at least one output.
    pub fn has_outputs(&self) -> bool {
        !self.outputs.is_empty()
    }

    /// Captures the next frame of `output_name`, returning tightly packed RGBA8 pixels.
    pub fn capture_rgba8(
        &self,
        conn: &mut WaylandConnection,
        output_name: &str,
    ) -> Result<CapturedFrame, CoreError> {
        let output = self
            .outputs
            .iter()
            .find(|output| output.name.as_deref() == Some(output_name))
            .or_else(|| {
                if self.outputs.len() == 1 {
                    self.outputs.first()
                } else {
                    None
                }
            })
            .ok_or_else(|| CoreError::DisplayNotFound {
                id: output_name.to_owned(),
            })?;

        let frame_id = conn.alloc_id()?;
        conn.send_request(self.manager_id, 0, None, |args| {
            args.push_u32(frame_id)?;
            args.push_i32(0)?;
            args.push_u32(output.object_id)
        })?;

        let mut spec: Option<ShmFrameSpec> = None;
        let mut pending: Option<PendingBuffer> = None;
        let mut flags: u32 = 0;
        let mut deferred: Vec<OwnedEvent> = Vec::with_capacity(4);

        for _ in 0..MAX_CAPTURE_READS {
            match conn.read_events_once_timeout(CAPTURE_EVENT_TIMEOUT_MS) {
                Ok(()) => {}
                Err(CoreError::Timeout { .. }) => {
                    Self::destroy_frame(conn, frame_id, pending.as_ref());
                    return Err(CoreError::Timeout {
                        operation: "screencopy_frame",
                        timeout_ms: CAPTURE_EVENT_TIMEOUT_MS,
                    });
                }
                Err(err) => {
                    Self::destroy_frame(conn, frame_id, pending.as_ref());
                    return Err(err);
                }
            }

            while let Some(event) = conn.pop_event() {
                if event.object_id != frame_id {
                    if deferred.len() >= MAX_DEFERRED_EVENTS {
                        return Err(CoreError::CapacityExceeded {
                            resource: "screencopy_deferred_events",
                            limit: MAX_DEFERRED_EVENTS,
                        });
                    }
                    deferred.push(event);
                    continue;
                }

                match event.opcode {
                    0 => {
                        spec = Some(parse_buffer_event(&event.payload)?);
                        if self.manager_version < 3 && pending.is_none() {
                            let Some(candidate) = spec else {
                                return Err(CoreError::BackendFailure {
                                    backend: "screencopy",
                                    detail: "missing buffer parameters".to_owned(),
                                });
                            };
                            pending = Some(self.create_pending(conn, frame_id, candidate)?);
                        }
                    }
                    1 => {
                        flags = WireReader::new(&event.payload).read_u32()?;
                    }
                    2 => {
                        let Some(candidate) = spec.take() else {
                            return Err(CoreError::BackendFailure {
                                backend: "screencopy",
                                detail: "ready event without buffer parameters".to_owned(),
                            });
                        };
                        let Some(pending_buffer) = pending.take() else {
                            return Err(CoreError::BackendFailure {
                                backend: "screencopy",
                                detail: "ready event before copy request".to_owned(),
                            });
                        };
                        if pending_buffer.spec != candidate {
                            return Err(CoreError::BackendFailure {
                                backend: "screencopy",
                                detail: "ready buffer geometry changed during capture".to_owned(),
                            });
                        }

                        let y_invert = (flags & 1) != 0;
                        let frame = match pending_buffer.read_frame(y_invert) {
                            Ok(frame) => frame,
                            Err(err) => {
                                Self::destroy_frame(conn, frame_id, Some(&pending_buffer));
                                return Err(err);
                            }
                        };

                        conn.send_request(frame_id, 1, None, |_args| Ok(()))?;
                        conn.send_request(pending_buffer.buffer_id, 0, None, |_args| Ok(()))?;
                        for event in deferred {
                            conn.requeue_event(event)?;
                        }
                        return Ok(frame);
                    }
                    3 => {
                        Self::destroy_frame(conn, frame_id, pending.as_ref());
                        return Err(CoreError::BackendFailure {
                            backend: "screencopy",
                            detail: "compositor reported frame copy failure".to_owned(),
                        });
                    }
                    6 if pending.is_none() => {
                        let Some(candidate) = spec else {
                            return Err(CoreError::BackendFailure {
                                backend: "screencopy",
                                detail: "buffer_done without wl_shm buffer".to_owned(),
                            });
                        };
                        pending = Some(self.create_pending(conn, frame_id, candidate)?);
                    }
                    6 => {}
                    _ => {}
                }
            }

            for event in deferred.drain(..) {
                conn.requeue_event(event)?;
            }
        }

        Self::destroy_frame(conn, frame_id, pending.as_ref());
        Err(CoreError::Timeout {
            operation: "screencopy_dispatch",
            timeout_ms: CAPTURE_EVENT_TIMEOUT_MS.saturating_mul(MAX_CAPTURE_READS as u64),
        })
    }

    fn create_pending(
        &self,
        conn: &mut WaylandConnection,
        frame_id: u32,
        spec: ShmFrameSpec,
    ) -> Result<PendingBuffer, CoreError> {
        let size_bytes = spec.validate()?;
        let size_i32 = i32::try_from(size_bytes).map_err(|_| CoreError::CapacityExceeded {
            resource: "screencopy_buffer_bytes",
            limit: MAX_FRAME_BYTES,
        })?;
        let width_i32 = i32::try_from(spec.width_px).map_err(|_| CoreError::CapacityExceeded {
            resource: "screencopy_width_px",
            limit: MAX_FRAME_BYTES,
        })?;
        let height_i32 =
            i32::try_from(spec.height_px).map_err(|_| CoreError::CapacityExceeded {
                resource: "screencopy_height_px",
                limit: MAX_FRAME_BYTES,
            })?;
        let stride_i32 =
            i32::try_from(spec.stride_bytes).map_err(|_| CoreError::CapacityExceeded {
                resource: "screencopy_stride_bytes",
                limit: MAX_FRAME_BYTES,
            })?;

        let fd = memfd_create(c"dimmer-screencopy", MemfdFlags::CLOEXEC).map_err(|err| {
            CoreError::BackendFailure {
                backend: "screencopy",
                detail: format!("memfd_create failed: {err}"),
            }
        })?;
        ftruncate(&fd, size_bytes as u64).map_err(|err| CoreError::BackendFailure {
            backend: "screencopy",
            detail: format!("ftruncate failed: {err}"),
        })?;

        let pool_id = conn.alloc_id()?;
        conn.send_request(self.shm_id, 0, Some(fd.as_fd()), |args| {
            args.push_u32(pool_id)?;
            args.push_i32(size_i32)
        })?;

        let buffer_id = conn.alloc_id()?;
        conn.send_request(pool_id, 0, None, |args| {
            args.push_u32(buffer_id)?;
            args.push_i32(0)?;
            args.push_i32(width_i32)?;
            args.push_i32(height_i32)?;
            args.push_i32(stride_i32)?;
            args.push_u32(spec.format.raw())
        })?;

        // zwlr_screencopy_frame_v1::copy (opcode 0)
        conn.send_request(frame_id, 0, None, |args| args.push_u32(buffer_id))?;
        // wl_shm_pool::destroy (opcode 1); the buffer keeps the pool memory alive.
        conn.send_request(pool_id, 1, None, |_args| Ok(()))?;

        Ok(PendingBuffer {
            fd,
            buffer_id,
            spec,
        })
    }

    fn destroy_frame(conn: &mut WaylandConnection, frame_id: u32, pending: Option<&PendingBuffer>) {
        let _ = conn.send_request(frame_id, 1, None, |_args| Ok(()));
        if let Some(buffer) = pending {
            let _ = conn.send_request(buffer.buffer_id, 0, None, |_args| Ok(()));
        }
    }

    /// Releases the screencopy manager object.
    pub fn destroy(self, conn: &mut WaylandConnection) -> Result<(), CoreError> {
        // zwlr_screencopy_manager_v1::destroy (opcode 2)
        conn.send_request(self.manager_id, 2, None, |_args| Ok(()))
    }
}

struct PendingBuffer {
    fd: OwnedFd,
    buffer_id: u32,
    spec: ShmFrameSpec,
}

impl PendingBuffer {
    fn read_frame(&self, y_invert: bool) -> Result<CapturedFrame, CoreError> {
        let size_bytes = self.spec.validate()?;
        let mut raw = vec![0u8; size_bytes];
        read_exact_at(&self.fd, &mut raw)?;
        let rgba8 = convert_to_rgba8(&raw, self.spec, y_invert)?;
        CapturedFrame::try_new(self.spec.width_px, self.spec.height_px, rgba8)
    }
}

fn read_exact_at(fd: &OwnedFd, buffer: &mut [u8]) -> Result<(), CoreError> {
    let mut offset = 0usize;
    for _ in 0..MAX_PREAD_READS {
        if offset >= buffer.len() {
            return Ok(());
        }
        let read = pread(fd, &mut buffer[offset..], offset as u64).map_err(|err| {
            CoreError::BackendFailure {
                backend: "screencopy",
                detail: format!("pread failed: {err}"),
            }
        })?;
        if read == 0 {
            return Err(CoreError::BackendFailure {
                backend: "screencopy",
                detail: "unexpected EOF reading captured buffer".to_owned(),
            });
        }
        offset = offset.saturating_add(read);
    }

    Err(CoreError::CapacityExceeded {
        resource: "screencopy_pread_reads",
        limit: MAX_PREAD_READS,
    })
}

fn parse_buffer_event(payload: &[u8]) -> Result<ShmFrameSpec, CoreError> {
    let mut reader = WireReader::new(payload);
    let format = ShmFormat::from_raw(reader.read_u32()?)?;
    let width_px = reader.read_u32()?;
    let height_px = reader.read_u32()?;
    let stride_bytes = reader.read_u32()?;
    let spec = ShmFrameSpec {
        format,
        width_px,
        height_px,
        stride_bytes,
    };
    spec.validate()?;
    Ok(spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_bytes(values: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(values.len().saturating_mul(4));
        for value in values {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        bytes
    }

    #[test]
    fn parses_buffer_event() {
        let payload = u32_bytes(&[WL_SHM_FORMAT_XRGB8888, 1920, 1080, 7680]);
        let parsed = parse_buffer_event(&payload);
        assert_eq!(
            parsed,
            Ok(ShmFrameSpec {
                format: ShmFormat::Xrgb8888,
                width_px: 1920,
                height_px: 1080,
                stride_bytes: 7680,
            })
        );
    }

    #[test]
    fn rejects_unsupported_buffer_event_format() {
        let payload = u32_bytes(&[0xdead_beef, 1, 1, 4]);
        assert!(parse_buffer_event(&payload).is_err());
    }
}
