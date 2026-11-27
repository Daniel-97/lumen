//! Shared bounded `wl_shm` capture primitives used by screen and toplevel capture.

pub mod ext_image_copy;
pub mod ext_toplevel;
pub mod screencopy;
pub mod shm;
pub mod toplevel_export;

use std::os::fd::{AsFd, OwnedFd};

use dimmer_core::cinema::{CapturedFrame, MAX_FRAME_BYTES};
use dimmer_core::types::CoreError;
use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use rustix::io::pread;

use crate::client::{OwnedEvent, WaylandConnection};
use crate::wire::WireReader;
use shm::{ShmFormat, ShmFrameSpec, convert_to_rgba8};

/// Maximum blocking wait for a single compositor event batch (`5 s`).
pub(crate) const CAPTURE_EVENT_TIMEOUT_MS: u64 = 5_000;

/// Maximum event dispatch iterations for one capture request.
pub(crate) const MAX_CAPTURE_READS: usize = 32;

/// Maximum unrelated events deferred while a capture is in flight.
pub(crate) const MAX_DEFERRED_EVENTS: usize = 256;

/// Maximum bounded `pread` iterations for one captured buffer.
pub(crate) const MAX_PREAD_READS: usize = 4_096;

/// Protocol-specific event opcodes for a screencopy-like frame object.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FrameOpcodes {
    pub(crate) buffer: u16,
    pub(crate) flags: u16,
    pub(crate) ready: u16,
    pub(crate) failed: u16,
    pub(crate) buffer_done: Option<u16>,
}

/// Owned SHM buffer for one in-flight frame copy.
pub(crate) struct PendingShmBuffer {
    fd: OwnedFd,
    buffer_id: u32,
    spec: ShmFrameSpec,
}

impl PendingShmBuffer {
    /// Creates a `wl_shm` pool + buffer matching `spec`, then destroys the pool.
    pub(crate) fn create(
        conn: &mut WaylandConnection,
        shm_id: u32,
        spec: ShmFrameSpec,
    ) -> Result<Self, CoreError> {
        let size_bytes = spec.validate()?;
        let size_i32 = i32::try_from(size_bytes).map_err(|_| CoreError::CapacityExceeded {
            resource: "capture_buffer_bytes",
            limit: MAX_FRAME_BYTES,
        })?;
        let width_i32 = i32::try_from(spec.width_px).map_err(|_| CoreError::CapacityExceeded {
            resource: "capture_width_px",
            limit: MAX_FRAME_BYTES,
        })?;
        let height_i32 =
            i32::try_from(spec.height_px).map_err(|_| CoreError::CapacityExceeded {
                resource: "capture_height_px",
                limit: MAX_FRAME_BYTES,
            })?;
        let stride_i32 =
            i32::try_from(spec.stride_bytes).map_err(|_| CoreError::CapacityExceeded {
                resource: "capture_stride_bytes",
                limit: MAX_FRAME_BYTES,
            })?;

        let fd = memfd_create(c"dimmer-capture", MemfdFlags::CLOEXEC).map_err(|err| {
            CoreError::BackendFailure {
                backend: "wl_shm_capture",
                detail: format!("memfd_create failed: {err}"),
            }
        })?;
        ftruncate(&fd, size_bytes as u64).map_err(|err| CoreError::BackendFailure {
            backend: "wl_shm_capture",
            detail: format!("ftruncate failed: {err}"),
        })?;

        let pool_id = conn.alloc_id()?;
        conn.send_request(shm_id, 0, Some(fd.as_fd()), |args| {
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
        conn.register_buffer_id(buffer_id)?;

        // wl_shm_pool::destroy (opcode 1); the buffer keeps the pool memory alive.
        conn.send_request(pool_id, 1, None, |_args| Ok(()))?;

        Ok(Self {
            fd,
            buffer_id,
            spec,
        })
    }

    /// Client-side `wl_buffer` object ID to pass to the protocol copy request.
    pub(crate) const fn buffer_id(&self) -> u32 {
        self.buffer_id
    }

    /// Advertised frame geometry.
    pub(crate) const fn spec(&self) -> ShmFrameSpec {
        self.spec
    }

    /// Reads and converts the captured pixels into packed RGBA8.
    pub(crate) fn read_frame(&self, y_invert: bool) -> Result<CapturedFrame, CoreError> {
        let size_bytes = self.spec.validate()?;
        let mut raw = vec![0u8; size_bytes];
        read_exact_at(&self.fd, &mut raw)?;
        let rgba8 = convert_to_rgba8(&raw, self.spec, y_invert)?;
        CapturedFrame::try_new(self.spec.width_px, self.spec.height_px, rgba8)
    }
}

/// Runs the bounded copy/ready event loop shared by screencopy-like protocols.
pub(crate) fn capture_shm_frame<F>(
    conn: &mut WaylandConnection,
    shm_id: u32,
    frame_id: u32,
    opcodes: FrameOpcodes,
    backend: &'static str,
    send_copy: F,
) -> Result<CapturedFrame, CoreError>
where
    F: Fn(&mut WaylandConnection, u32) -> Result<(), CoreError>,
{
    let mut spec: Option<ShmFrameSpec> = None;
    let mut pending: Option<PendingShmBuffer> = None;
    let mut flags: u32 = 0;
    let mut deferred: Vec<OwnedEvent> = Vec::with_capacity(4);

    for _ in 0..MAX_CAPTURE_READS {
        match conn.read_events_once_timeout(CAPTURE_EVENT_TIMEOUT_MS) {
            Ok(()) => {}
            Err(CoreError::Timeout { .. }) => {
                destroy_frame(conn, frame_id, pending.as_ref());
                return Err(CoreError::Timeout {
                    operation: "capture_frame",
                    timeout_ms: CAPTURE_EVENT_TIMEOUT_MS,
                });
            }
            Err(err) => {
                destroy_frame(conn, frame_id, pending.as_ref());
                return Err(err);
            }
        }

        while let Some(event) = conn.pop_event() {
            if event.object_id != frame_id {
                if deferred.len() >= MAX_DEFERRED_EVENTS {
                    return Err(CoreError::CapacityExceeded {
                        resource: "capture_deferred_events",
                        limit: MAX_DEFERRED_EVENTS,
                    });
                }
                deferred.push(event);
                continue;
            }

            if event.opcode == opcodes.buffer {
                spec = Some(parse_buffer_event(&event.payload)?);
                if opcodes.buffer_done.is_none() && pending.is_none() {
                    let Some(candidate) = spec else {
                        return Err(CoreError::BackendFailure {
                            backend,
                            detail: "missing buffer parameters".to_owned(),
                        });
                    };
                    pending = Some(create_pending(
                        conn,
                        shm_id,
                        candidate,
                        &send_copy,
                    )?);
                }
            } else if event.opcode == opcodes.flags {
                flags = WireReader::new(&event.payload).read_u32()?;
            } else if event.opcode == opcodes.ready {
                let Some(candidate) = spec.take() else {
                    return Err(CoreError::BackendFailure {
                        backend,
                        detail: "ready event without buffer parameters".to_owned(),
                    });
                };
                let Some(pending_buffer) = pending.take() else {
                    return Err(CoreError::BackendFailure {
                        backend,
                        detail: "ready event before copy request".to_owned(),
                    });
                };
                if pending_buffer.spec() != candidate {
                    return Err(CoreError::BackendFailure {
                        backend,
                        detail: "buffer geometry changed during capture".to_owned(),
                    });
                }

                let y_invert = (flags & 1) != 0;
                let frame = match pending_buffer.read_frame(y_invert) {
                    Ok(frame) => frame,
                    Err(err) => {
                        destroy_frame(conn, frame_id, Some(&pending_buffer));
                        return Err(err);
                    }
                };

                // zwlr_screencopy_frame_v1::destroy / hyprland frame destroy (opcode 1)
                conn.send_request(frame_id, 1, None, |_args| Ok(()))?;
                // wl_buffer::destroy (opcode 0)
                conn.send_request(pending_buffer.buffer_id(), 0, None, |_args| Ok(()))?;
                conn.retire_buffer_id(pending_buffer.buffer_id());
                for event in deferred {
                    conn.requeue_event(event)?;
                }
                return Ok(frame);
            } else if event.opcode == opcodes.failed {
                destroy_frame(conn, frame_id, pending.as_ref());
                return Err(CoreError::BackendFailure {
                    backend,
                    detail: "compositor reported frame copy failure".to_owned(),
                });
            } else if Some(event.opcode) == opcodes.buffer_done && pending.is_none() {
                let Some(candidate) = spec else {
                    return Err(CoreError::BackendFailure {
                        backend,
                        detail: "buffer_done without wl_shm buffer".to_owned(),
                    });
                };
                pending = Some(create_pending(
                    conn,
                    shm_id,
                    candidate,
                    &send_copy,
                )?);
            }
        }

        for event in deferred.drain(..) {
            conn.requeue_event(event)?;
        }
    }

    destroy_frame(conn, frame_id, pending.as_ref());
    Err(CoreError::Timeout {
        operation: "capture_dispatch",
        timeout_ms: CAPTURE_EVENT_TIMEOUT_MS.saturating_mul(MAX_CAPTURE_READS as u64),
    })
}

fn create_pending<F>(
    conn: &mut WaylandConnection,
    shm_id: u32,
    spec: ShmFrameSpec,
    send_copy: &F,
) -> Result<PendingShmBuffer, CoreError>
where
    F: Fn(&mut WaylandConnection, u32) -> Result<(), CoreError>,
{
    let pending = PendingShmBuffer::create(conn, shm_id, spec)?;
    send_copy(conn, pending.buffer_id())?;
    Ok(pending)
}

fn destroy_frame(
    conn: &mut WaylandConnection,
    frame_id: u32,
    pending: Option<&PendingShmBuffer>,
) {
    let _ = conn.send_request(frame_id, 1, None, |_args| Ok(()));
    if let Some(buffer) = pending {
        let _ = conn.send_request(buffer.buffer_id(), 0, None, |_args| Ok(()));
        conn.retire_buffer_id(buffer.buffer_id());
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
                backend: "wl_shm_capture",
                detail: format!("pread failed: {err}"),
            }
        })?;
        if read == 0 {
            return Err(CoreError::BackendFailure {
                backend: "wl_shm_capture",
                detail: "unexpected EOF reading captured buffer".to_owned(),
            });
        }
        offset = offset.saturating_add(read);
    }

    Err(CoreError::CapacityExceeded {
        resource: "capture_pread_reads",
        limit: MAX_PREAD_READS,
    })
}

pub(crate) fn parse_buffer_event(payload: &[u8]) -> Result<ShmFrameSpec, CoreError> {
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
    use crate::capture::shm::{WL_SHM_FORMAT_XRGB8888, ShmFormat};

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
