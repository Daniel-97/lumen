//! Hyprland `hyprland_toplevel_export_manager_v1` window capture over `wl_shm`.

use dimmer_core::cinema::CapturedFrame;
use dimmer_core::types::CoreError;

use crate::client::WaylandConnection;

use super::{FrameOpcodes, capture_shm_frame};

const EXPORT_MANAGER: &str = "hyprland_toplevel_export_manager_v1";
const EXPORT_MANAGER_VERSION: u32 = 2;

/// Bound `hyprland_toplevel_export_manager_v1` plus its SHM binding.
pub struct WaylandToplevelExport {
    manager_id: u32,
    manager_version: u32,
    shm_id: u32,
}

impl WaylandToplevelExport {
    /// Binds the Hyprland toplevel export manager and `wl_shm`.
    pub fn initialize(conn: &mut WaylandConnection) -> Result<Self, CoreError> {
        let manager_global = conn
            .find_global(EXPORT_MANAGER)
            .ok_or(CoreError::Unsupported {
                capability: EXPORT_MANAGER,
            })?
            .clone();
        let manager_version = manager_global.version.min(EXPORT_MANAGER_VERSION);
        if manager_version < 2 {
            return Err(CoreError::Unsupported {
                capability: "hyprland_toplevel_export_v2",
            });
        }

        let shm_global = conn
            .find_global("wl_shm")
            .ok_or(CoreError::Unsupported {
                capability: "wl_shm",
            })?
            .clone();

        let manager_id = conn.bind_global(manager_global.name, EXPORT_MANAGER, manager_version)?;
        let shm_id = conn.bind_global(shm_global.name, "wl_shm", 1)?;

        Ok(Self {
            manager_id,
            manager_version,
            shm_id,
        })
    }

    /// Bound protocol version.
    pub const fn manager_version(&self) -> u32 {
        self.manager_version
    }

    /// Captures the next frame of a `zwlr_foreign_toplevel_handle_v1` window as packed RGBA8.
    pub fn capture_rgba8(
        &self,
        conn: &mut WaylandConnection,
        handle_id: u32,
    ) -> Result<CapturedFrame, CoreError> {
        let frame_id = conn.alloc_id()?;
        // hyprland_toplevel_export_manager_v1::capture_toplevel_with_wlr_toplevel_handle (opcode 2)
        conn.send_request(self.manager_id, 2, None, |args| {
            args.push_u32(frame_id)?;
            args.push_i32(0)?;
            args.push_u32(handle_id)
        })?;

        let opcodes = FrameOpcodes {
            buffer: 0,
            flags: 2,
            ready: 3,
            failed: 4,
            buffer_done: Some(6),
        };
        capture_shm_frame(
            conn,
            self.shm_id,
            frame_id,
            opcodes,
            "hyprland_toplevel_export",
            |conn, buffer_id| {
                // hyprland_toplevel_export_frame_v1::copy (opcode 0)
                // ignore_damage = 1: copy immediately instead of waiting for damage.
                conn.send_request(frame_id, 0, None, |args| {
                    args.push_u32(buffer_id)?;
                    args.push_i32(1)
                })
            },
        )
    }

    /// Releases the export manager object.
    pub fn destroy(self, conn: &mut WaylandConnection) -> Result<(), CoreError> {
        // hyprland_toplevel_export_manager_v1::destroy (opcode 1)
        conn.send_request(self.manager_id, 1, None, |_args| Ok(()))
    }
}
