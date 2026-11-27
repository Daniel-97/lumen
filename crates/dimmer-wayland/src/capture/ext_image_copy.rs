//! Portable `ext_image_copy_capture_v1` output and toplevel capture.
//!
//! Uses `ext_output_image_capture_source_manager_v1` and
//! `ext_foreign_toplevel_image_capture_source_manager_v1` to create an opaque
//! source, then captures one SHM frame through `ext_image_copy_capture_v1`.

use dimmer_core::cinema::{CapturedFrame, MAX_FRAME_BYTES};
use dimmer_core::types::CoreError;

use crate::client::{OwnedEvent, WaylandConnection, WaylandOutputInfo};

use super::ext_toplevel::{ExtToplevelInfo, WaylandExtToplevels};
use super::shm::{ShmFormat, ShmFrameSpec};
use super::PendingShmBuffer;

const CAPTURE_MANAGER: &str = "ext_image_copy_capture_manager_v1";
const OUTPUT_SOURCE_MANAGER: &str = "ext_output_image_capture_source_manager_v1";
const TOPLEVEL_SOURCE_MANAGER: &str = "ext_foreign_toplevel_image_capture_source_manager_v1";

/// Maximum compositor event batches processed for one capture request.
const MAX_CAPTURE_EVENTS: usize = 128;

/// Maximum unrelated events deferred during one capture.
const MAX_DEFERRED_EVENTS: usize = 128;

/// Maximum blocking wait for one compositor event batch.
const CAPTURE_EVENT_TIMEOUT_MS: u64 = 5_000;

/// Bound `ext_image_copy_capture_v1` plus its source managers.
pub struct WaylandExtImageCopy {
    manager_id: u32,
    output_source_manager_id: Option<u32>,
    toplevel_source_manager_id: Option<u32>,
    shm_id: u32,
    outputs: Vec<WaylandOutputInfo>,
    toplevels: Option<WaylandExtToplevels>,
}

impl WaylandExtImageCopy {
    /// Binds the capture manager, source managers and SHM global.
    pub fn initialize(
        conn: &mut WaylandConnection,
        outputs: &[WaylandOutputInfo],
    ) -> Result<Self, CoreError> {
        let manager_global = conn
            .find_global(CAPTURE_MANAGER)
            .ok_or(CoreError::Unsupported {
                capability: CAPTURE_MANAGER,
            })?
            .clone();
        let shm_global = conn
            .find_global("wl_shm")
            .ok_or(CoreError::Unsupported {
                capability: "wl_shm",
            })?
            .clone();

        let manager_id = conn.bind_global(manager_global.name, CAPTURE_MANAGER, 1)?;
        let shm_id = conn.bind_global(shm_global.name, "wl_shm", 1)?;

        let output_source_manager_id = conn
            .find_global(OUTPUT_SOURCE_MANAGER)
            .cloned()
            .map(|global| {
                conn.bind_global(global.name, OUTPUT_SOURCE_MANAGER, 1)
            })
            .transpose()?;

        let toplevel_source_manager_id = conn
            .find_global(TOPLEVEL_SOURCE_MANAGER)
            .cloned()
            .map(|global| {
                conn.bind_global(global.name, TOPLEVEL_SOURCE_MANAGER, 1)
            })
            .transpose()?;

        let toplevels = if toplevel_source_manager_id.is_some() {
            match WaylandExtToplevels::initialize(conn) {
                Ok(toplevels) => Some(toplevels),
                Err(CoreError::Unsupported { .. }) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };

        if output_source_manager_id.is_none() && toplevel_source_manager_id.is_none() {
            return Err(CoreError::Unsupported {
                capability: "ext_image_capture_source_manager",
            });
        }

        Ok(Self {
            manager_id,
            output_source_manager_id,
            toplevel_source_manager_id,
            shm_id,
            outputs: outputs.to_vec(),
            toplevels,
        })
    }

    /// Captures one output frame by connector name.
    pub fn capture_output_rgba8(
        &mut self,
        conn: &mut WaylandConnection,
        output_name: &str,
    ) -> Result<CapturedFrame, CoreError> {
        let source_manager = self
            .output_source_manager_id
            .ok_or(CoreError::Unsupported {
                capability: OUTPUT_SOURCE_MANAGER,
            })?;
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

        let source_id = conn.alloc_id()?;
        // ext_output_image_capture_source_manager_v1::create_source (opcode 0)
        conn.send_request(source_manager, 0, None, |args| {
            args.push_u32(source_id)?;
            args.push_u32(output.object_id)
        })?;

        let result = self.capture_source(conn, source_id, "ext_output_capture");
        let _ = conn.send_request(source_id, 0, None, |_args| Ok(()));
        result
    }

    /// Captures one toplevel frame by identifier, app id or title.
    pub fn capture_toplevel_rgba8(
        &mut self,
        conn: &mut WaylandConnection,
        query: &str,
    ) -> Result<CapturedFrame, CoreError> {
        let source_manager = self
            .toplevel_source_manager_id
            .ok_or(CoreError::Unsupported {
                capability: TOPLEVEL_SOURCE_MANAGER,
            })?;
        let Some(toplevels) = self.toplevels.as_mut() else {
            return Err(CoreError::Unsupported {
                capability: "ext_foreign_toplevel_list_v1",
            });
        };

        toplevels.refresh(conn)?;
        let toplevel = toplevels
            .find(query)
            .ok_or_else(|| CoreError::WindowNotFound {
                query: query.to_owned(),
            })?;

        let source_id = conn.alloc_id()?;
        // ext_foreign_toplevel_image_capture_source_manager_v1::create_source (opcode 0)
        conn.send_request(source_manager, 0, None, |args| {
            args.push_u32(source_id)?;
            args.push_u32(toplevel.handle_id)
        })?;

        let result = self.capture_source(conn, source_id, "ext_toplevel_capture");
        let _ = conn.send_request(source_id, 0, None, |_args| Ok(()));
        result
    }

    /// Returns the current ext toplevel snapshot.
    pub fn toplevels(&mut self, conn: &mut WaylandConnection) -> Result<Vec<ExtToplevelInfo>, CoreError> {
        let Some(toplevels) = self.toplevels.as_mut() else {
            return Err(CoreError::Unsupported {
                capability: "ext_foreign_toplevel_list_v1",
            });
        };
        toplevels.refresh(conn)?;
        Ok(toplevels.list())
    }

    fn capture_source(
        &mut self,
        conn: &mut WaylandConnection,
        source_id: u32,
        backend: &'static str,
    ) -> Result<CapturedFrame, CoreError> {
        let session_id = conn.alloc_id()?;
        // ext_image_copy_capture_manager_v1::create_session (opcode 0)
        conn.send_request(self.manager_id, 0, None, |args| {
            args.push_u32(session_id)?;
            args.push_u32(source_id)?;
            args.push_u32(0)
        })?;

        let constraints = match read_constraints(conn, session_id) {
            Ok(constraints) => constraints,
            Err(err) => {
                let _ = conn.send_request(session_id, 1, None, |_args| Ok(()));
                return Err(err);
            }
        };

        let frame_id = conn.alloc_id()?;
        // ext_image_copy_capture_session_v1::create_frame (opcode 0)
        conn.send_request(session_id, 0, None, |args| args.push_u32(frame_id))?;

        let spec = ShmFrameSpec {
            format: constraints.format,
            width_px: constraints.width_px,
            height_px: constraints.height_px,
            stride_bytes: constraints
                .width_px
                .checked_mul(4)
                .ok_or(CoreError::CapacityExceeded {
                    resource: "ext_capture_stride",
                    limit: MAX_FRAME_BYTES,
                })?,
        };
        let pending = match PendingShmBuffer::create(conn, self.shm_id, spec) {
            Ok(pending) => pending,
            Err(err) => {
                cleanup_capture(conn, session_id, Some(frame_id), None);
                return Err(err);
            }
        };

        let width_i32 = i32::try_from(constraints.width_px).map_err(|_| {
            CoreError::CapacityExceeded {
                resource: "ext_capture_width_px",
                limit: MAX_FRAME_BYTES,
            }
        })?;
        let height_i32 = i32::try_from(constraints.height_px).map_err(|_| {
            CoreError::CapacityExceeded {
                resource: "ext_capture_height_px",
                limit: MAX_FRAME_BYTES,
            }
        })?;

        // attach_buffer (1), damage_buffer (2), capture (3)
        conn.send_request(frame_id, 1, None, |args| args.push_u32(pending.buffer_id()))?;
        conn.send_request(frame_id, 2, None, |args| {
            args.push_i32(0)?;
            args.push_i32(0)?;
            args.push_i32(width_i32)?;
            args.push_i32(height_i32)
        })?;
        conn.send_request(frame_id, 3, None, |_args| Ok(()))?;

        match read_frame(conn, frame_id, &pending, backend) {
            Ok(frame) => {
                let _ = conn.send_request(frame_id, 0, None, |_args| Ok(()));
                let _ = conn.send_request(pending.buffer_id(), 0, None, |_args| Ok(()));
                conn.retire_buffer_id(pending.buffer_id());
                let _ = conn.send_request(session_id, 1, None, |_args| Ok(()));
                Ok(frame)
            }
            Err(err) => {
                cleanup_capture(conn, session_id, Some(frame_id), Some(&pending));
                Err(err)
            }
        }
    }

    /// Releases all capture objects.
    pub fn destroy(self, conn: &mut WaylandConnection) -> Result<(), CoreError> {
        if let Some(toplevels) = self.toplevels {
            toplevels.destroy(conn)?;
        }
        if let Some(manager) = self.output_source_manager_id {
            // ext_output_image_capture_source_manager_v1::destroy (opcode 1)
            conn.send_request(manager, 1, None, |_args| Ok(()))?;
        }
        if let Some(manager) = self.toplevel_source_manager_id {
            // ext_foreign_toplevel_image_capture_source_manager_v1::destroy (opcode 1)
            conn.send_request(manager, 1, None, |_args| Ok(()))?;
        }
        // ext_image_copy_capture_manager_v1::destroy (opcode 2)
        conn.send_request(self.manager_id, 2, None, |_args| Ok(()))
    }
}

struct CaptureConstraints {
    width_px: u32,
    height_px: u32,
    format: ShmFormat,
}

fn read_constraints(
    conn: &mut WaylandConnection,
    session_id: u32,
) -> Result<CaptureConstraints, CoreError> {
    let mut width_px = 0u32;
    let mut height_px = 0u32;
    let mut format: Option<ShmFormat> = None;
    let mut deferred: Vec<OwnedEvent> = Vec::with_capacity(4);

    for _ in 0..MAX_CAPTURE_EVENTS {
        conn.read_events_once_timeout(CAPTURE_EVENT_TIMEOUT_MS)?;
        let mut done = false;

        while let Some(event) = conn.pop_event() {
            if event.object_id != session_id {
                if deferred.len() >= MAX_DEFERRED_EVENTS {
                    return Err(CoreError::CapacityExceeded {
                        resource: "ext_capture_deferred_events",
                        limit: MAX_DEFERRED_EVENTS,
                    });
                }
                deferred.push(event);
                continue;
            }

            let mut reader = crate::wire::WireReader::new(&event.payload);
            match event.opcode {
                0 => {
                    width_px = reader.read_u32()?;
                    height_px = reader.read_u32()?;
                }
                1 => {
                    let raw = reader.read_u32()?;
                    if format.is_none()
                        && let Ok(candidate) = ShmFormat::from_raw(raw)
                    {
                        format = Some(candidate);
                    }
                }
                4 => done = true,
                5 => {
                    return Err(CoreError::BackendFailure {
                        backend: "ext_image_copy_capture",
                        detail: "capture session stopped".to_owned(),
                    });
                }
                _ => {}
            }
        }

        for event in deferred.drain(..) {
            conn.requeue_event(event)?;
        }

        if done {
            break;
        }
    }

    if width_px == 0 || height_px == 0 {
        return Err(CoreError::BackendFailure {
            backend: "ext_image_copy_capture",
            detail: "missing buffer_size constraint".to_owned(),
        });
    }
    let Some(format) = format else {
        return Err(CoreError::Unsupported {
            capability: "ext_capture_shm_format",
        });
    };

    Ok(CaptureConstraints {
        width_px,
        height_px,
        format,
    })
}

fn read_frame(
    conn: &mut WaylandConnection,
    frame_id: u32,
    pending: &PendingShmBuffer,
    backend: &'static str,
) -> Result<CapturedFrame, CoreError> {
    let mut transform = 0u32;
    let mut deferred: Vec<OwnedEvent> = Vec::with_capacity(4);

    for _ in 0..MAX_CAPTURE_EVENTS {
        conn.read_events_once_timeout(CAPTURE_EVENT_TIMEOUT_MS)?;

        while let Some(event) = conn.pop_event() {
            if event.object_id != frame_id {
                if deferred.len() >= MAX_DEFERRED_EVENTS {
                    return Err(CoreError::CapacityExceeded {
                        resource: "ext_capture_deferred_events",
                        limit: MAX_DEFERRED_EVENTS,
                    });
                }
                deferred.push(event);
                continue;
            }

            let mut reader = crate::wire::WireReader::new(&event.payload);
            match event.opcode {
                0 => transform = reader.read_u32()?,
                1 | 2 => {}
                3 => {
                    if transform != 0 {
                        return Err(CoreError::Unsupported {
                            capability: "ext_capture_transform",
                        });
                    }
                    let frame = pending.read_frame(false)?;
                    for event in deferred {
                        conn.requeue_event(event)?;
                    }
                    return Ok(frame);
                }
                4 => {
                    let reason = reader.read_u32()?;
                    return Err(CoreError::BackendFailure {
                        backend,
                        detail: format!("capture frame failed (reason {reason})"),
                    });
                }
                _ => {}
            }
        }

        for event in deferred.drain(..) {
            conn.requeue_event(event)?;
        }
    }

    Err(CoreError::Timeout {
        operation: "ext_capture_frame",
        timeout_ms: CAPTURE_EVENT_TIMEOUT_MS.saturating_mul(MAX_CAPTURE_EVENTS as u64),
    })
}

fn cleanup_capture(
    conn: &mut WaylandConnection,
    session_id: u32,
    frame_id: Option<u32>,
    pending: Option<&PendingShmBuffer>,
) {
    if let Some(frame_id) = frame_id {
        let _ = conn.send_request(frame_id, 0, None, |_args| Ok(()));
    }
    if let Some(pending) = pending {
        let _ = conn.send_request(pending.buffer_id(), 0, None, |_args| Ok(()));
        conn.retire_buffer_id(pending.buffer_id());
    }
    let _ = conn.send_request(session_id, 1, None, |_args| Ok(()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constraints_use_full_width_stride() {
        let spec = ShmFrameSpec {
            format: ShmFormat::Xrgb8888,
            width_px: 1920,
            height_px: 1080,
            stride_bytes: 7680,
        };
        assert_eq!(spec.validate(), Ok(7680 * 1080));
    }
}
