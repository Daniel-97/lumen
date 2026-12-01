//! Click-through `zwlr_layer_shell_v1` overlay surface for universal dimming/tinting fallback.

use std::cell::RefCell;
use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};

use lumen_core::cinema::{FrameView, MAX_FRAME_BYTES};
use lumen_core::color::RgbMultipliersPermille;
use lumen_core::types::{CoreError, MAX_DISPLAYS, Permille};
use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use rustix::io::pwrite;

use crate::client::{OwnedEvent, WaylandConnection};
use crate::wire::WireReader;

/// `zwlr_layer_shell_v1` overlay layer constant (`ZWLR_LAYER_SHELL_V1_LAYER_OVERLAY`).
const LAYER_OVERLAY: u32 = 3;

/// Anchor all 4 screen edges (`TOP | BOTTOM | LEFT | RIGHT` = `1 | 2 | 4 | 8`).
const ANCHOR_ALL_EDGES: u32 = 15;

/// `WL_SHM_FORMAT_ARGB8888`.
const WL_SHM_FORMAT_ARGB8888: u32 = 0;

/// Maximum overlay dimension in pixels to guard SHM buffer allocations.
const MAX_OVERLAY_DIM_PX: u32 = 8192;

/// Number of recycled full-frame buffers per output.
const FRAME_POOL_SIZE: usize = 3;

/// Maximum non-blocking release polls per presentation.
const MAX_RELEASE_POLLS: usize = 4;

/// Maximum unrelated events deferred during release pumping.
const MAX_DEFERRED_EVENTS: usize = 64;

#[derive(Debug, Clone)]
struct OverlaySurfaceState {
    wl_surface_id: u32,
    layer_surface_id: u32,
    viewport_id: Option<u32>,
    width_px: u32,
    height_px: u32,
    configured: bool,
}

struct FrameBufferSlot {
    buffer_id: u32,
    fd: OwnedFd,
    in_use: bool,
}

struct FramePool {
    width_px: u32,
    height_px: u32,
    slots: Vec<FrameBufferSlot>,
    id_to_index: HashMap<u32, usize>,
}

/// Manages click-through `wlr-layer-shell` overlay surfaces per Wayland output.
pub struct WaylandOverlayManager {
    compositor_id: u32,
    shm_id: u32,
    layer_shell_id: u32,
    viewporter_id: Option<u32>,
    empty_region_id: u32,
    surfaces: HashMap<String, OverlaySurfaceState>,
    frame_pools: RefCell<HashMap<String, FramePool>>,
}

impl WaylandOverlayManager {
    /// Binds required globals and creates click-through overlay surfaces for every output.
    pub fn initialize(conn: &mut WaylandConnection) -> Result<Self, CoreError> {
        let compositor_g = conn
            .find_global("wl_compositor")
            .ok_or(CoreError::Unsupported {
                capability: "wl_compositor",
            })?
            .clone();
        let shm_g = conn
            .find_global("wl_shm")
            .ok_or(CoreError::Unsupported {
                capability: "wl_shm",
            })?
            .clone();
        let layer_g = conn
            .find_global("zwlr_layer_shell_v1")
            .ok_or(CoreError::Unsupported {
                capability: "zwlr_layer_shell_v1",
            })?
            .clone();
        let viewporter_g = conn.find_global("wp_viewporter").cloned();

        let outputs = conn.enumerate_outputs()?;
        if outputs.len() > MAX_DISPLAYS {
            return Err(CoreError::CapacityExceeded {
                resource: "wayland_overlay_outputs",
                limit: MAX_DISPLAYS,
            });
        }

        let compositor_id = conn.bind_global(
            compositor_g.name,
            "wl_compositor",
            compositor_g.version.min(4),
        )?;
        let shm_id = conn.bind_global(shm_g.name, "wl_shm", 1)?;
        let layer_shell_id =
            conn.bind_global(layer_g.name, "zwlr_layer_shell_v1", layer_g.version.min(4))?;
        let viewporter_id = match viewporter_g {
            Some(vp) => Some(conn.bind_global(vp.name, "wp_viewporter", 1)?),
            None => None,
        };

        // Empty wl_region makes all overlay surfaces 100% click-through.
        let empty_region_id = conn.alloc_id()?;
        // wl_compositor::create_region (opcode 1)
        conn.send_request(compositor_id, 1, None, |args| {
            args.push_u32(empty_region_id)
        })?;

        let mut surfaces = HashMap::new();
        let mut by_layer_id: HashMap<u32, String> = HashMap::new();

        for (idx, out) in outputs.iter().enumerate() {
            let key = out
                .name
                .clone()
                .unwrap_or_else(|| format!("wl_output_{idx}"));

            let wl_surface_id = conn.alloc_id()?;
            // wl_compositor::create_surface (opcode 0)
            conn.send_request(compositor_id, 0, None, |args| args.push_u32(wl_surface_id))?;

            // wl_surface::set_input_region (opcode 5)
            conn.send_request(wl_surface_id, 5, None, |args| {
                args.push_u32(empty_region_id)
            })?;

            let layer_surface_id = conn.alloc_id()?;
            // zwlr_layer_shell_v1::get_layer_surface (opcode 0)
            conn.send_request(layer_shell_id, 0, None, |args| {
                args.push_u32(layer_surface_id)?;
                args.push_u32(wl_surface_id)?;
                args.push_u32(out.object_id)?;
                args.push_u32(LAYER_OVERLAY)?;
                args.push_str("lumen-overlay")
            })?;

            // set_size(0, 0) + set_anchor(all) + set_exclusive_zone(-1) + set_keyboard_interactivity(0)
            conn.send_request(layer_surface_id, 0, None, |args| {
                args.push_u32(0)?;
                args.push_u32(0)
            })?;
            conn.send_request(layer_surface_id, 1, None, |args| {
                args.push_u32(ANCHOR_ALL_EDGES)
            })?;
            conn.send_request(layer_surface_id, 2, None, |args| args.push_i32(-1))?;
            conn.send_request(layer_surface_id, 4, None, |args| args.push_u32(0))?;

            let viewport_id = if let Some(vp_mgr) = viewporter_id {
                let vp = conn.alloc_id()?;
                // wp_viewporter::get_viewport (opcode 1)
                conn.send_request(vp_mgr, 1, None, |args| {
                    args.push_u32(vp)?;
                    args.push_u32(wl_surface_id)
                })?;
                Some(vp)
            } else {
                None
            };

            // wl_surface::commit (opcode 6)
            conn.send_request(wl_surface_id, 6, None, |_args| Ok(()))?;

            by_layer_id.insert(layer_surface_id, key.clone());
            surfaces.insert(
                key,
                OverlaySurfaceState {
                    wl_surface_id,
                    layer_surface_id,
                    viewport_id,
                    width_px: out.width_px.max(1),
                    height_px: out.height_px.max(1),
                    configured: false,
                },
            );
        }

        if !surfaces.is_empty() {
            conn.roundtrip()?;
            while let Some(ev) = conn.pop_event() {
                if let Some(key) = by_layer_id.get(&ev.object_id)
                    && let Some(st) = surfaces.get_mut(key)
                    && ev.opcode == 0
                {
                    // zwlr_layer_surface_v1::configure(serial, width, height)
                    let mut reader = WireReader::new(&ev.payload);
                    let serial = reader.read_u32()?;
                    let w = reader.read_u32()?;
                    let h = reader.read_u32()?;
                    if w > 0 && h > 0 {
                        st.width_px = w.min(MAX_OVERLAY_DIM_PX);
                        st.height_px = h.min(MAX_OVERLAY_DIM_PX);
                    }
                    st.configured = true;
                    // zwlr_layer_surface_v1::ack_configure (opcode 6)
                    conn.send_request(st.layer_surface_id, 6, None, |args| args.push_u32(serial))?;
                }
            }
        }

        Ok(Self {
            compositor_id,
            shm_id,
            layer_shell_id,
            viewporter_id,
            empty_region_id,
            surfaces,
            frame_pools: RefCell::new(HashMap::new()),
        })
    }

    /// Updates the overlay dimming/tint color on `output_name` (`0` dimming clears/detaches buffer).
    pub fn set_dimming(
        &self,
        conn: &mut WaylandConnection,
        output_name: &str,
        dimming: Permille,
        tint: RgbMultipliersPermille,
    ) -> Result<(), CoreError> {
        let st = self.surface(output_name)?;
        if !st.configured {
            return Err(not_configured(output_name));
        }

        if dimming.as_u16() == 0 && tint == RgbMultipliersPermille::NEUTRAL {
            return self.clear(conn, output_name);
        }

        let pixel = compute_premultiplied_argb8888(dimming, tint);
        let (buf_w, buf_h) = if let Some(vp_id) = st.viewport_id {
            // wp_viewport::set_destination(width, height) (opcode 2)
            conn.send_request(vp_id, 2, None, |args| {
                args.push_i32(st.width_px as i32)?;
                args.push_i32(st.height_px as i32)
            })?;
            (1u32, 1u32)
        } else {
            (
                st.width_px.min(MAX_OVERLAY_DIM_PX),
                st.height_px.min(MAX_OVERLAY_DIM_PX),
            )
        };

        self.attach_argb8888_buffer(conn, st, buf_w, buf_h, |fd, stride| {
            let pixel_bytes = pixel.to_le_bytes();
            let row_bytes = (buf_w as usize).saturating_mul(4);
            let mut row = Vec::with_capacity(row_bytes);
            for _ in 0..buf_w {
                row.extend_from_slice(&pixel_bytes);
            }
            for y in 0..buf_h {
                write_row(fd, &row, y, stride)?;
            }
            Ok(())
        })
    }

    /// Presents a validated opaque RGBA8 frame as a full-screen overlay on `output_name`.
    pub fn set_rgba8_image(
        &self,
        conn: &mut WaylandConnection,
        output_name: &str,
        frame: &FrameView<'_>,
    ) -> Result<(), CoreError> {
        let _ = self.present_rgba8_frame(conn, output_name, frame)?;
        Ok(())
    }

    /// Presents one frame with a recycled buffer pool, returning `false` when all buffers are busy.
    pub fn present_rgba8_frame(
        &self,
        conn: &mut WaylandConnection,
        output_name: &str,
        frame: &FrameView<'_>,
    ) -> Result<bool, CoreError> {
        let st = self.surface(output_name)?;
        if !st.configured {
            return Err(not_configured(output_name));
        }
        validate_frame_dimensions(frame)?;

        if let Some(vp_id) = st.viewport_id {
            // wp_viewport::set_destination(width, height) (opcode 2)
            conn.send_request(vp_id, 2, None, |args| {
                args.push_i32(st.width_px as i32)?;
                args.push_i32(st.height_px as i32)
            })?;
        } else if frame.width_px() != st.width_px || frame.height_px() != st.height_px {
            return Err(CoreError::Unsupported {
                capability: "wp_viewporter_scaled_frame",
            });
        }

        self.pump_frame_releases(conn)?;

        let mut pools = self.frame_pools.borrow_mut();
        let needs_new_pool = pools.get(output_name).is_none_or(|pool| {
            pool.width_px != frame.width_px() || pool.height_px != frame.height_px()
        });
        if needs_new_pool {
            if let Some(existing) = pools.get(output_name)
                && existing.slots.iter().any(|slot| slot.in_use)
            {
                // Release the displayed buffer before waiting for a resized pool.
                self.clear(conn, output_name)?;
                return Ok(false);
            }
            if let Some(old_pool) = pools.remove(output_name) {
                for slot in &old_pool.slots {
                    // wl_buffer::destroy (opcode 0)
                    conn.send_request(slot.buffer_id, 0, None, |_args| Ok(()))?;
                    conn.retire_buffer_id(slot.buffer_id);
                }
            }
            let pool = self.create_frame_pool(conn, frame.width_px(), frame.height_px())?;
            pools.insert(output_name.to_owned(), pool);
        }

        let Some(pool) = pools.get_mut(output_name) else {
            return Err(CoreError::BackendFailure {
                backend: "wayland_overlay",
                detail: "frame pool missing after creation".to_owned(),
            });
        };
        let Some(index) = pool.slots.iter().position(|slot| !slot.in_use) else {
            return Ok(false);
        };

        let slot = &mut pool.slots[index];
        write_rgba8_frame(&slot.fd, frame, pool.width_px, pool.height_px)?;
        slot.in_use = true;
        let buffer_id = slot.buffer_id;

        // wl_surface::attach (1), damage (2), commit (6)
        conn.send_request(st.wl_surface_id, 1, None, |args| {
            args.push_u32(buffer_id)?;
            args.push_i32(0)?;
            args.push_i32(0)
        })?;
        conn.send_request(st.wl_surface_id, 2, None, |args| {
            args.push_i32(0)?;
            args.push_i32(0)?;
            args.push_i32(st.width_px as i32)?;
            args.push_i32(st.height_px as i32)
        })?;
        conn.send_request(st.wl_surface_id, 6, None, |_args| Ok(()))?;
        Ok(true)
    }

    fn create_frame_pool(
        &self,
        conn: &mut WaylandConnection,
        width_px: u32,
        height_px: u32,
    ) -> Result<FramePool, CoreError> {
        let stride = width_px.checked_mul(4).ok_or(CoreError::CapacityExceeded {
            resource: "overlay_stride_bytes",
            limit: MAX_FRAME_BYTES,
        })?;
        let size_bytes = u64::from(stride).checked_mul(u64::from(height_px)).ok_or(
            CoreError::CapacityExceeded {
                resource: "overlay_shm_bytes",
                limit: MAX_FRAME_BYTES,
            },
        )?;
        if size_bytes > MAX_FRAME_BYTES as u64 {
            return Err(CoreError::CapacityExceeded {
                resource: "overlay_shm_bytes",
                limit: MAX_FRAME_BYTES,
            });
        }
        let size_i32 = i32::try_from(size_bytes).map_err(|_| CoreError::CapacityExceeded {
            resource: "overlay_shm_bytes",
            limit: MAX_FRAME_BYTES,
        })?;
        let width_i32 = i32::try_from(width_px).map_err(|_| CoreError::CapacityExceeded {
            resource: "overlay_width_px",
            limit: MAX_FRAME_BYTES,
        })?;
        let height_i32 = i32::try_from(height_px).map_err(|_| CoreError::CapacityExceeded {
            resource: "overlay_height_px",
            limit: MAX_FRAME_BYTES,
        })?;
        let stride_i32 = i32::try_from(stride).map_err(|_| CoreError::CapacityExceeded {
            resource: "overlay_stride_bytes",
            limit: MAX_FRAME_BYTES,
        })?;

        let mut slots = Vec::with_capacity(FRAME_POOL_SIZE);
        let mut id_to_index = HashMap::with_capacity(FRAME_POOL_SIZE);
        for index in 0..FRAME_POOL_SIZE {
            let fd = memfd_create(c"lumen-frame", MemfdFlags::CLOEXEC).map_err(|err| {
                CoreError::BackendFailure {
                    backend: "wayland_overlay",
                    detail: format!("memfd_create failed: {err}"),
                }
            })?;
            ftruncate(&fd, size_bytes).map_err(|err| CoreError::BackendFailure {
                backend: "wayland_overlay",
                detail: format!("ftruncate failed: {err}"),
            })?;

            let pool_id = conn.alloc_id()?;
            // wl_shm::create_pool (opcode 0)
            conn.send_request(self.shm_id, 0, Some(fd.as_fd()), |args| {
                args.push_u32(pool_id)?;
                args.push_i32(size_i32)
            })?;
            let buffer_id = conn.alloc_id()?;
            // wl_shm_pool::create_buffer (opcode 0)
            conn.send_request(pool_id, 0, None, |args| {
                args.push_u32(buffer_id)?;
                args.push_i32(0)?;
                args.push_i32(width_i32)?;
                args.push_i32(height_i32)?;
                args.push_i32(stride_i32)?;
                args.push_u32(WL_SHM_FORMAT_ARGB8888)
            })?;
            // wl_shm_pool::destroy (opcode 1)
            conn.send_request(pool_id, 1, None, |_args| Ok(()))?;
            conn.register_buffer_id(buffer_id)?;

            slots.push(FrameBufferSlot {
                buffer_id,
                fd,
                in_use: false,
            });
            id_to_index.insert(buffer_id, index);
        }

        Ok(FramePool {
            width_px,
            height_px,
            slots,
            id_to_index,
        })
    }

    fn pump_frame_releases(&self, conn: &mut WaylandConnection) -> Result<(), CoreError> {
        let mut pools = self.frame_pools.borrow_mut();
        let mut deferred: Vec<OwnedEvent> = Vec::with_capacity(8);
        let mut polls = 0usize;

        loop {
            while let Some(event) = conn.pop_event() {
                if event.opcode == 0 {
                    let mut released = false;
                    for pool in pools.values_mut() {
                        if let Some(&index) = pool.id_to_index.get(&event.object_id) {
                            pool.slots[index].in_use = false;
                            released = true;
                            break;
                        }
                    }
                    if released {
                        continue;
                    }
                }
                if deferred.len() >= MAX_DEFERRED_EVENTS {
                    return Err(CoreError::CapacityExceeded {
                        resource: "overlay_deferred_events",
                        limit: MAX_DEFERRED_EVENTS,
                    });
                }
                deferred.push(event);
            }

            if polls >= MAX_RELEASE_POLLS || !conn.poll_events_once()? {
                break;
            }
            polls = polls.saturating_add(1);
        }

        for event in deferred {
            conn.requeue_event(event)?;
        }
        Ok(())
    }

    /// Detaches any buffer from `output_name`, making the overlay fully transparent.
    pub fn clear(&self, conn: &mut WaylandConnection, output_name: &str) -> Result<(), CoreError> {
        let st = self.surface(output_name)?;
        // wl_surface::attach(0, 0, 0) + commit
        conn.send_request(st.wl_surface_id, 1, None, |args| {
            args.push_u32(0)?;
            args.push_i32(0)?;
            args.push_i32(0)
        })?;
        conn.send_request(st.wl_surface_id, 6, None, |_args| Ok(()))?;
        conn.roundtrip()?;
        Ok(())
    }

    fn surface(&self, output_name: &str) -> Result<&OverlaySurfaceState, CoreError> {
        self.surfaces
            .get(output_name)
            .ok_or_else(|| CoreError::DisplayNotFound {
                id: output_name.to_owned(),
            })
    }

    fn attach_argb8888_buffer<F>(
        &self,
        conn: &mut WaylandConnection,
        st: &OverlaySurfaceState,
        buf_w: u32,
        buf_h: u32,
        write_rows: F,
    ) -> Result<(), CoreError>
    where
        F: FnOnce(&OwnedFd, u32) -> Result<(), CoreError>,
    {
        let stride = buf_w.checked_mul(4).ok_or(CoreError::CapacityExceeded {
            resource: "overlay_stride_bytes",
            limit: MAX_FRAME_BYTES,
        })?;
        let shm_bytes =
            u64::from(stride)
                .checked_mul(u64::from(buf_h))
                .ok_or(CoreError::CapacityExceeded {
                    resource: "overlay_shm_bytes",
                    limit: MAX_FRAME_BYTES,
                })?;
        if shm_bytes > MAX_FRAME_BYTES as u64 {
            return Err(CoreError::CapacityExceeded {
                resource: "overlay_shm_bytes",
                limit: MAX_FRAME_BYTES,
            });
        }
        let shm_bytes_i32 = i32::try_from(shm_bytes).map_err(|_| CoreError::CapacityExceeded {
            resource: "overlay_shm_bytes",
            limit: MAX_FRAME_BYTES,
        })?;

        let fd = memfd_create(c"lumen-overlay-shm", MemfdFlags::CLOEXEC).map_err(|err| {
            CoreError::BackendFailure {
                backend: "wayland_overlay",
                detail: format!("memfd_create failed: {err}"),
            }
        })?;
        write_rows(&fd, stride)?;

        let pool_id = conn.alloc_id()?;
        // wl_shm::create_pool (opcode 0)
        conn.send_request(self.shm_id, 0, Some(fd.as_fd()), |args| {
            args.push_u32(pool_id)?;
            args.push_i32(shm_bytes_i32)
        })?;

        let buffer_id = conn.alloc_id()?;
        // wl_shm_pool::create_buffer (opcode 0)
        conn.send_request(pool_id, 0, None, |args| {
            args.push_u32(buffer_id)?;
            args.push_i32(0)?;
            args.push_i32(buf_w as i32)?;
            args.push_i32(buf_h as i32)?;
            args.push_i32(stride as i32)?;
            args.push_u32(WL_SHM_FORMAT_ARGB8888)
        })?;

        // wl_surface::attach (1), damage (2), commit (6)
        conn.send_request(st.wl_surface_id, 1, None, |args| {
            args.push_u32(buffer_id)?;
            args.push_i32(0)?;
            args.push_i32(0)
        })?;
        conn.send_request(st.wl_surface_id, 2, None, |args| {
            args.push_i32(0)?;
            args.push_i32(0)?;
            args.push_i32(st.width_px as i32)?;
            args.push_i32(st.height_px as i32)
        })?;
        conn.send_request(st.wl_surface_id, 6, None, |_args| Ok(()))?;
        // Destroy pool (buffer stays valid until compositor releases it; surface keeps ref).
        conn.send_request(pool_id, 1, None, |_args| Ok(()))?;
        // The surface retains its attachment even after the protocol object dies.
        conn.send_request(buffer_id, 0, None, |_args| Ok(()))?;
        conn.retire_buffer_id(buffer_id);
        conn.roundtrip()?;
        Ok(())
    }

    /// Releases Wayland objects cleanly.
    pub fn destroy(self, conn: &mut WaylandConnection) -> Result<(), CoreError> {
        for pool in self.frame_pools.borrow().values() {
            for slot in &pool.slots {
                // wl_buffer::destroy (opcode 0)
                conn.send_request(slot.buffer_id, 0, None, |_args| Ok(()))?;
                conn.retire_buffer_id(slot.buffer_id);
            }
        }
        for st in self.surfaces.values() {
            if let Some(vp) = st.viewport_id {
                conn.send_request(vp, 0, None, |_args| Ok(()))?;
            }
            conn.send_request(st.layer_surface_id, 7, None, |_args| Ok(()))?;
            conn.send_request(st.wl_surface_id, 0, None, |_args| Ok(()))?;
        }
        conn.send_request(self.empty_region_id, 0, None, |_args| Ok(()))?;
        if let Some(vp_mgr) = self.viewporter_id {
            // wp_viewporter::destroy (opcode 0)
            conn.send_request(vp_mgr, 0, None, |_args| Ok(()))?;
        }
        let _ = (self.compositor_id, self.layer_shell_id);
        Ok(())
    }
}

fn validate_frame_dimensions(frame: &FrameView<'_>) -> Result<(), CoreError> {
    if frame.width_px() > MAX_OVERLAY_DIM_PX {
        return Err(CoreError::OutOfRange {
            field: "overlay_frame_width_px",
            value: i64::from(frame.width_px()),
            min: 1,
            max: i64::from(MAX_OVERLAY_DIM_PX),
        });
    }
    if frame.height_px() > MAX_OVERLAY_DIM_PX {
        return Err(CoreError::OutOfRange {
            field: "overlay_frame_height_px",
            value: i64::from(frame.height_px()),
            min: 1,
            max: i64::from(MAX_OVERLAY_DIM_PX),
        });
    }
    Ok(())
}

fn write_rgba8_frame(
    fd: &OwnedFd,
    frame: &FrameView<'_>,
    width_px: u32,
    height_px: u32,
) -> Result<(), CoreError> {
    let width = usize::try_from(width_px).unwrap_or(usize::MAX);
    let row_bytes = width.saturating_mul(4);
    let stride = width_px.saturating_mul(4);
    let mut row = Vec::with_capacity(row_bytes);

    for y in 0..height_px {
        row.clear();
        let row_start = usize::try_from(y)
            .unwrap_or(usize::MAX)
            .saturating_mul(row_bytes);
        let row_end = row_start.saturating_add(row_bytes);
        let Some(source) = frame.rgba8().get(row_start..row_end) else {
            return Err(CoreError::BackendFailure {
                backend: "wayland_overlay",
                detail: "frame row escaped validated payload".to_owned(),
            });
        };
        for pixel in source.as_chunks::<4>().0 {
            row.extend_from_slice(&argb8888_opaque_pixel(pixel));
        }
        write_row(fd, &row, y, stride)?;
    }
    Ok(())
}

fn not_configured(output_name: &str) -> CoreError {
    CoreError::BackendFailure {
        backend: "wayland_overlay",
        detail: format!("layer surface {output_name} is not configured"),
    }
}

fn write_row(fd: &OwnedFd, row: &[u8], y: u32, stride_bytes: u32) -> Result<(), CoreError> {
    let offset = u64::from(y).saturating_mul(u64::from(stride_bytes));
    let written = pwrite(fd, row, offset).map_err(|err| CoreError::BackendFailure {
        backend: "wayland_overlay",
        detail: format!("pwrite shm failed: {err}"),
    })?;
    if written != row.len() {
        return Err(CoreError::BackendFailure {
            backend: "wayland_overlay",
            detail: "short pwrite on overlay shm".to_owned(),
        });
    }
    Ok(())
}

fn argb8888_opaque_pixel(pixel: &[u8]) -> [u8; 4] {
    debug_assert_eq!(pixel.len(), 4);
    [pixel[2], pixel[1], pixel[0], 255]
}

/// Computes a valid premultiplied `ARGB8888` pixel for overlay dimming + warm tint.
pub fn compute_premultiplied_argb8888(dimming: Permille, tint: RgbMultipliersPermille) -> u32 {
    // Combine software dimming opacity with gentle warm amber tint when blue < 1000.
    let warmth_deficiency = 1000u16.saturating_sub(tint.blue.as_u16());
    let warm_alpha = warmth_deficiency / 3; // max ~33% warm amber haze if overlay-only
    let combined_alpha_permille = dimming.as_u16().max(warm_alpha).min(950);
    let alpha = (u32::from(combined_alpha_permille).saturating_mul(255) / 1000) as u8;

    // Color of the tint in straight alpha (warm amber if blue is attenuated, pure black otherwise).
    let straight_r = if warmth_deficiency > 0 { 255u32 } else { 0u32 };
    let straight_g = if warmth_deficiency > 0 {
        u32::from(tint.green.as_u16()).saturating_mul(180) / 1000
    } else {
        0u32
    };
    let straight_b = 0u32;

    // Weight straight tint inversely to dimming darkness so deep ultra-dimming stays dark.
    let tint_mix = u32::from(warmth_deficiency)
        .saturating_mul(1000u32.saturating_sub(u32::from(dimming.as_u16())))
        / 1000;
    let r = (straight_r.saturating_mul(tint_mix) / 1000).saturating_mul(u32::from(alpha)) / 255;
    let g = (straight_g.saturating_mul(tint_mix) / 1000).saturating_mul(u32::from(alpha)) / 255;
    let b = straight_b.saturating_mul(u32::from(alpha)) / 255;

    let r = r as u8;
    let g = g as u8;
    let b = b as u8;

    assert!(r <= alpha);
    assert!(g <= alpha);
    assert!(b <= alpha);

    (u32::from(alpha) << 24) | (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumen_core::color::kelvin_to_rgb_permille;
    use lumen_core::types::Kelvin;

    #[test]
    fn premultiplied_argb_preserves_alpha_invariant() {
        let warm = kelvin_to_rgb_permille(Kelvin::WARM_NIGHT);
        let pixel = compute_premultiplied_argb8888(Permille::new_clamped(700), warm);
        let a = ((pixel >> 24) & 0xFF) as u8;
        let r = ((pixel >> 16) & 0xFF) as u8;
        let g = ((pixel >> 8) & 0xFF) as u8;
        let b = (pixel & 0xFF) as u8;
        assert!(a >= 170);
        assert!(r <= a);
        assert!(g <= a);
        assert!(b <= a);
    }

    #[test]
    fn rgba_pixel_becomes_opaque_argb_bytes() {
        assert_eq!(argb8888_opaque_pixel(&[10, 20, 30, 40]), [30, 20, 10, 255]);
        assert_eq!(argb8888_opaque_pixel(&[0, 0, 0, 0]), [0, 0, 0, 255]);
    }
}
