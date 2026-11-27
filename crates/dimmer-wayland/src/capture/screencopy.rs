//! One-shot `zwlr_screencopy_manager_v1` output capture over the pure-Rust Wayland wire client.

use dimmer_core::cinema::CapturedFrame;
use dimmer_core::types::{CoreError, MAX_DISPLAYS};

use crate::client::{WaylandConnection, WaylandOutputInfo};

use super::{FrameOpcodes, capture_shm_frame};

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

        let opcodes = FrameOpcodes {
            buffer: 0,
            flags: 1,
            ready: 2,
            failed: 3,
            buffer_done: if self.manager_version >= 3 {
                Some(6)
            } else {
                None
            },
        };
        capture_shm_frame(
            conn,
            self.shm_id,
            frame_id,
            opcodes,
            "screencopy",
            |conn, buffer_id| {
                // zwlr_screencopy_frame_v1::copy (opcode 0)
                conn.send_request(frame_id, 0, None, |args| args.push_u32(buffer_id))
            },
        )
    }

    /// Releases the screencopy manager object.
    pub fn destroy(self, conn: &mut WaylandConnection) -> Result<(), CoreError> {
        // zwlr_screencopy_manager_v1::destroy (opcode 2)
        conn.send_request(self.manager_id, 2, None, |_args| Ok(()))
    }
}
