//! Click-through `zwlr_layer_shell_v1` overlay surface for universal dimming/tinting fallback.

use std::collections::HashMap;
use std::os::fd::AsFd;

use dimmer_core::color::RgbMultipliersPermille;
use dimmer_core::types::{CoreError, MAX_DISPLAYS, Permille};
use rustix::fs::{MemfdFlags, memfd_create};
use rustix::io::pwrite;

use crate::client::WaylandConnection;
use crate::wire::WireReader;

/// `zwlr_layer_shell_v1` overlay layer constant (`ZWLR_LAYER_SHELL_V1_LAYER_OVERLAY`).
const LAYER_OVERLAY: u32 = 3;

/// Anchor all 4 screen edges (`TOP | BOTTOM | LEFT | RIGHT` = `1 | 2 | 4 | 8`).
const ANCHOR_ALL_EDGES: u32 = 15;

/// `WL_SHM_FORMAT_ARGB8888`.
const WL_SHM_FORMAT_ARGB8888: u32 = 0;

/// Maximum overlay dimension in pixels to guard SHM buffer allocations.
const MAX_OVERLAY_DIM_PX: u32 = 8192;

#[derive(Debug, Clone)]
struct OverlaySurfaceState {
    wl_surface_id: u32,
    layer_surface_id: u32,
    viewport_id: Option<u32>,
    width_px: u32,
    height_px: u32,
    configured: bool,
}

/// Manages click-through `wlr-layer-shell` overlay surfaces per Wayland output.
pub struct WaylandOverlayManager {
    compositor_id: u32,
    shm_id: u32,
    layer_shell_id: u32,
    viewporter_id: Option<u32>,
    empty_region_id: u32,
    surfaces: HashMap<String, OverlaySurfaceState>,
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

        let compositor_id = conn.bind_global(compositor_g.name, "wl_compositor", compositor_g.version.min(4))?;
        let shm_id = conn.bind_global(shm_g.name, "wl_shm", 1)?;
        let layer_shell_id = conn.bind_global(
            layer_g.name,
            "zwlr_layer_shell_v1",
            layer_g.version.min(4),
        )?;
        let viewporter_id = match viewporter_g {
            Some(vp) => Some(conn.bind_global(vp.name, "wp_viewporter", 1)?),
            None => None,
        };

        // Empty wl_region makes all overlay surfaces 100% click-through.
        let empty_region_id = conn.alloc_id()?;
        // wl_compositor::create_region (opcode 1)
        conn.send_request(compositor_id, 1, None, |args| args.push_u32(empty_region_id))?;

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
            conn.send_request(wl_surface_id, 5, None, |args| args.push_u32(empty_region_id))?;

            let layer_surface_id = conn.alloc_id()?;
            // zwlr_layer_shell_v1::get_layer_surface (opcode 0)
            conn.send_request(layer_shell_id, 0, None, |args| {
                args.push_u32(layer_surface_id)?;
                args.push_u32(wl_surface_id)?;
                args.push_u32(out.object_id)?;
                args.push_u32(LAYER_OVERLAY)?;
                args.push_str("dimmer-switch-overlay")
            })?;

            // set_size(0, 0) + set_anchor(all) + set_exclusive_zone(-1) + set_keyboard_interactivity(0)
            conn.send_request(layer_surface_id, 0, None, |args| {
                args.push_u32(0)?;
                args.push_u32(0)
            })?;
            conn.send_request(layer_surface_id, 1, None, |args| args.push_u32(ANCHOR_ALL_EDGES))?;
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
        let st = self
            .surfaces
            .get(output_name)
            .ok_or_else(|| CoreError::DisplayNotFound {
                id: output_name.to_owned(),
            })?;

        if dimming.as_u16() == 0 && tint == RgbMultipliersPermille::NEUTRAL {
            // Detach buffer (wl_surface::attach(0, 0, 0) + commit)
            conn.send_request(st.wl_surface_id, 1, None, |args| {
                args.push_u32(0)?;
                args.push_i32(0)?;
                args.push_i32(0)
            })?;
            conn.send_request(st.wl_surface_id, 6, None, |_args| Ok(()))?;
            conn.roundtrip()?;
            return Ok(());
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
            (st.width_px.min(MAX_OVERLAY_DIM_PX), st.height_px.min(MAX_OVERLAY_DIM_PX))
        };

        let stride = buf_w.saturating_mul(4);
        let shm_bytes = stride.saturating_mul(buf_h) as usize;
        let fd = memfd_create(c"dimmer-overlay-shm", MemfdFlags::CLOEXEC).map_err(|err| {
            CoreError::BackendFailure {
                backend: "wayland_overlay",
                detail: format!("memfd_create failed: {err}"),
            }
        })?;

        let pixel_bytes = pixel.to_le_bytes();
        let row_bytes = (buf_w as usize).saturating_mul(4);
        let mut row = Vec::with_capacity(row_bytes);
        for _ in 0..buf_w {
            row.extend_from_slice(&pixel_bytes);
        }
        for y in 0..buf_h {
            let offset = u64::from(y).saturating_mul(u64::from(stride));
            let n = pwrite(&fd, &row, offset).map_err(|err| CoreError::BackendFailure {
                backend: "wayland_overlay",
                detail: format!("pwrite shm failed: {err}"),
            })?;
            if n != row.len() {
                return Err(CoreError::BackendFailure {
                    backend: "wayland_overlay",
                    detail: "short pwrite on overlay shm".to_owned(),
                });
            }
        }

        let pool_id = conn.alloc_id()?;
        // wl_shm::create_pool (opcode 0)
        conn.send_request(self.shm_id, 0, Some(fd.as_fd()), |args| {
            args.push_u32(pool_id)?;
            args.push_i32(shm_bytes as i32)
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
        conn.roundtrip()?;
        Ok(())
    }

    /// Releases Wayland objects cleanly.
    pub fn destroy(self, conn: &mut WaylandConnection) -> Result<(), CoreError> {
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
    let r = (straight_r
        .saturating_mul(tint_mix)
        / 1000)
        .saturating_mul(u32::from(alpha))
        / 255;
    let g = (straight_g
        .saturating_mul(tint_mix)
        / 1000)
        .saturating_mul(u32::from(alpha))
        / 255;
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
    use dimmer_core::color::kelvin_to_rgb_permille;
    use dimmer_core::types::Kelvin;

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
}
