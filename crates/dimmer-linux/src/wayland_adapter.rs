//! `dimmer-core` port implementations backed by `dimmer-wayland`.

use std::cell::RefCell;

use dimmer_core::cinema::{CapturedFrame, FramePresentationPort, FrameView, ScreenCapturePort};
use dimmer_core::color::{GammaLut256, RgbMultipliersPermille};
use dimmer_core::ports::{DisplayEnumeratorPort, GammaOutputPort, OverlayDimmerPort};
use dimmer_core::types::{CoreError, DisplayDescriptor, DisplayId, DisplayKind, Permille};
use dimmer_wayland::client::{WaylandConnection, WaylandOutputInfo};
use dimmer_wayland::gamma::WaylandGammaManager;
use dimmer_wayland::ext_image_copy::WaylandExtImageCopy;
use dimmer_wayland::ext_toplevel::ExtToplevelInfo;
use dimmer_wayland::overlay::WaylandOverlayManager;
use dimmer_wayland::screencopy::WaylandScreencopy;
use dimmer_wayland::toplevel::{ToplevelInfo, WaylandToplevels};
use dimmer_wayland::toplevel_export::WaylandToplevelExport;

/// Optional Wayland capabilities to bind at connect time.
#[derive(Debug, Clone, Copy, Default)]
pub struct BackendFeatures {
    /// Bind `zwlr_gamma_control_manager_v1`.
    pub gamma: bool,
    /// Bind `zwlr_layer_shell_v1` and create overlay surfaces.
    pub overlay: bool,
    /// Bind `zwlr_screencopy_manager_v1`.
    pub screencopy: bool,
    /// Bind `zwlr_foreign_toplevel_manager_v1`.
    pub toplevels: bool,
    /// Bind `hyprland_toplevel_export_manager_v1`.
    pub toplevel_export: bool,
    /// Bind `ext_image_copy_capture_v1` and its source managers.
    pub ext_capture: bool,
}

/// Holds the active Wayland connection plus optional compositor managers.
pub struct WaylandBackend {
    conn: RefCell<WaylandConnection>,
    gamma: RefCell<Option<WaylandGammaManager>>,
    overlay: RefCell<Option<WaylandOverlayManager>>,
    screencopy: RefCell<Option<WaylandScreencopy>>,
    toplevels: RefCell<Option<WaylandToplevels>>,
    toplevel_export: RefCell<Option<WaylandToplevelExport>>,
    ext_capture: RefCell<Option<WaylandExtImageCopy>>,
    outputs: Vec<WaylandOutputInfo>,
}

impl WaylandBackend {
    /// Connects to the active Wayland compositor and binds gamma + overlay managers if supported.
    pub fn connect(enable_gamma: bool, enable_overlay: bool) -> Result<Self, CoreError> {
        Self::connect_features(BackendFeatures {
            gamma: enable_gamma,
            overlay: enable_overlay,
            ..BackendFeatures::default()
        })
    }

    /// Connects with the Cinema / E-reader stack: screencopy capture plus layer-shell presentation.
    pub fn connect_with_cinema() -> Result<Self, CoreError> {
        Self::connect_features(BackendFeatures {
            overlay: true,
            screencopy: true,
            ext_capture: true,
            ..BackendFeatures::default()
        })
    }

    /// Connects the portable ext-image-copy capture stack with overlay presentation.
    pub fn connect_with_cinema_ext() -> Result<Self, CoreError> {
        Self::connect_features(BackendFeatures {
            overlay: true,
            ext_capture: true,
            ..BackendFeatures::default()
        })
    }

    /// Connects only the foreign-toplevel enumeration manager.
    pub fn connect_with_toplevels() -> Result<Self, CoreError> {
        Self::connect_features(BackendFeatures {
            toplevels: true,
            ..BackendFeatures::default()
        })
    }

    /// Connects only window-capture capabilities: toplevel enumeration plus Hyprland export.
    pub fn connect_with_window_capture() -> Result<Self, CoreError> {
        Self::connect_features(BackendFeatures {
            toplevels: true,
            toplevel_export: true,
            ..BackendFeatures::default()
        })
    }

    /// Connects the live window-capture stack: toplevels, Hyprland export and overlay presentation.
    pub fn connect_with_cinema_live() -> Result<Self, CoreError> {
        Self::connect_features(BackendFeatures {
            overlay: true,
            toplevels: true,
            toplevel_export: true,
            ..BackendFeatures::default()
        })
    }

    fn connect_features(features: BackendFeatures) -> Result<Self, CoreError> {
        let mut conn = WaylandConnection::connect_env()?;
        let outputs = conn.enumerate_outputs()?;

        let gamma = if features.gamma {
            match WaylandGammaManager::initialize(&mut conn) {
                Ok(mgr) => Some(mgr),
                Err(CoreError::Unsupported { .. }) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };

        let overlay = if features.overlay {
            match WaylandOverlayManager::initialize(&mut conn) {
                Ok(mgr) => Some(mgr),
                Err(CoreError::Unsupported { .. }) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };

        let screencopy = if features.screencopy {
            match WaylandScreencopy::initialize(&mut conn, &outputs) {
                Ok(mgr) => Some(mgr),
                Err(CoreError::Unsupported { .. }) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };

        let toplevels = if features.toplevels {
            match WaylandToplevels::initialize(&mut conn) {
                Ok(mgr) => Some(mgr),
                Err(CoreError::Unsupported { .. }) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };

        let toplevel_export = if features.toplevel_export {
            match WaylandToplevelExport::initialize(&mut conn) {
                Ok(mgr) => Some(mgr),
                Err(CoreError::Unsupported { .. }) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };

        let ext_capture = if features.ext_capture {
            match WaylandExtImageCopy::initialize(&mut conn, &outputs) {
                Ok(mgr) => Some(mgr),
                Err(CoreError::Unsupported { .. }) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };

        Ok(Self {
            conn: RefCell::new(conn),
            gamma: RefCell::new(gamma),
            overlay: RefCell::new(overlay),
            screencopy: RefCell::new(screencopy),
            toplevels: RefCell::new(toplevels),
            toplevel_export: RefCell::new(toplevel_export),
            ext_capture: RefCell::new(ext_capture),
            outputs,
        })
    }

    /// Returns discovered Wayland outputs.
    pub fn outputs(&self) -> &[WaylandOutputInfo] {
        &self.outputs
    }

    /// Resolves a `wl_output` object ID to its connector name.
    pub fn output_name_for_id(&self, object_id: u32) -> Option<&str> {
        self.outputs
            .iter()
            .find(|output| output.object_id == object_id)
            .and_then(|output| output.name.as_deref())
    }

    /// Returns the first output connector name, if any.
    pub fn first_output_name(&self) -> Option<&str> {
        self.outputs
            .first()
            .and_then(|output| output.name.as_deref())
    }

    /// Returns true if `zwlr_gamma_control_manager_v1` is bound.
    pub fn has_gamma(&self) -> bool {
        self.gamma.borrow().is_some()
    }

    /// Returns true if `zwlr_layer_shell_v1` overlay surfaces are bound.
    pub fn has_overlay(&self) -> bool {
        self.overlay.borrow().is_some()
    }

    /// Returns true if `zwlr_screencopy_manager_v1` frame capture is bound.
    pub fn has_screencopy(&self) -> bool {
        self.screencopy.borrow().is_some()
    }

    /// Returns true if `zwlr_foreign_toplevel_manager_v1` enumeration is bound.
    pub fn has_toplevels(&self) -> bool {
        self.toplevels.borrow().is_some()
    }

    /// Returns true if `hyprland_toplevel_export_manager_v1` capture is bound.
    pub fn has_toplevel_export(&self) -> bool {
        self.toplevel_export.borrow().is_some()
    }

    /// Returns true if portable `ext_image_copy_capture_v1` capture is bound.
    pub fn has_ext_capture(&self) -> bool {
        self.ext_capture.borrow().is_some()
    }

    /// Refreshes and returns all currently known toplevel windows.
    pub fn list_windows(&self) -> Result<Vec<ToplevelInfo>, CoreError> {
        let mut toplevels_ref = self.toplevels.borrow_mut();
        let Some(manager) = toplevels_ref.as_mut() else {
            return Err(CoreError::Unsupported {
                capability: "zwlr_foreign_toplevel_manager_v1",
            });
        };
        let mut conn = self.conn.borrow_mut();
        manager.refresh(&mut conn)?;
        Ok(manager.list())
    }

    /// Finds one toplevel window matching `query`, refreshing the list first.
    pub fn find_window(&self, query: &str) -> Result<ToplevelInfo, CoreError> {
        let mut toplevels_ref = self.toplevels.borrow_mut();
        let Some(manager) = toplevels_ref.as_mut() else {
            return Err(CoreError::Unsupported {
                capability: "zwlr_foreign_toplevel_manager_v1",
            });
        };
        let mut conn = self.conn.borrow_mut();
        manager.refresh(&mut conn)?;
        manager
            .find(query)
            .ok_or_else(|| CoreError::WindowNotFound {
                query: query.to_owned(),
            })
    }

    /// Captures one output frame through the portable ext-image-copy adapter.
    pub fn capture_frame_ext(&self, id: &DisplayId) -> Result<CapturedFrame, CoreError> {
        let mut ext_ref = self.ext_capture.borrow_mut();
        let Some(manager) = ext_ref.as_mut() else {
            return Err(CoreError::Unsupported {
                capability: "ext_image_copy_capture_manager_v1",
            });
        };
        let mut conn = self.conn.borrow_mut();
        manager.capture_output_rgba8(&mut conn, id.as_str())
    }

    /// Captures one ext foreign-toplevel frame by identifier, app id or title.
    pub fn capture_toplevel_ext(&self, query: &str) -> Result<CapturedFrame, CoreError> {
        let mut ext_ref = self.ext_capture.borrow_mut();
        let Some(manager) = ext_ref.as_mut() else {
            return Err(CoreError::Unsupported {
                capability: "ext_foreign_toplevel_image_capture_source_manager_v1",
            });
        };
        let mut conn = self.conn.borrow_mut();
        manager.capture_toplevel_rgba8(&mut conn, query)
    }

    /// Lists ext foreign toplevels exposed by the portable capture adapter.
    pub fn list_ext_toplevels(&self) -> Result<Vec<ExtToplevelInfo>, CoreError> {
        let mut ext_ref = self.ext_capture.borrow_mut();
        let Some(manager) = ext_ref.as_mut() else {
            return Err(CoreError::Unsupported {
                capability: "ext_foreign_toplevel_list_v1",
            });
        };
        let mut conn = self.conn.borrow_mut();
        manager.toplevels(&mut conn)
    }

    /// Captures one packed RGBA8 frame of the given toplevel handle.
    pub fn capture_window(&self, handle_id: u32) -> Result<CapturedFrame, CoreError> {
        let export_ref = self.toplevel_export.borrow();
        let Some(manager) = export_ref.as_ref() else {
            return Err(CoreError::Unsupported {
                capability: "hyprland_toplevel_export_manager_v1",
            });
        };
        let mut conn = self.conn.borrow_mut();
        manager.capture_rgba8(&mut conn, handle_id)
    }

    /// Presents a frame and reports whether a recycled buffer was available.
    pub fn present_frame_status(
        &self,
        id: &DisplayId,
        frame: &FrameView<'_>,
    ) -> Result<bool, CoreError> {
        let overlay_ref = self.overlay.borrow();
        let Some(manager) = overlay_ref.as_ref() else {
            return Err(CoreError::Unsupported {
                capability: "zwlr_layer_shell_v1",
            });
        };
        let mut conn = self.conn.borrow_mut();
        manager.present_rgba8_frame(&mut conn, id.as_str(), frame)
    }

    /// Dispatches any pending compositor events (non-blocking if none, or single read).
    pub fn pump_events(&self) -> Result<(), CoreError> {
        self.conn.borrow_mut().roundtrip()
    }

    /// Cleanly releases Wayland resources before closing the socket.
    pub fn shutdown(&self) -> Result<(), CoreError> {
        let mut conn = self.conn.borrow_mut();
        if let Some(ext_mgr) = self.ext_capture.borrow_mut().take() {
            ext_mgr.destroy(&mut conn)?;
        }
        if let Some(export_mgr) = self.toplevel_export.borrow_mut().take() {
            export_mgr.destroy(&mut conn)?;
        }
        if let Some(toplevel_mgr) = self.toplevels.borrow_mut().take() {
            toplevel_mgr.destroy(&mut conn)?;
        }
        if let Some(screencopy_mgr) = self.screencopy.borrow_mut().take() {
            screencopy_mgr.destroy(&mut conn)?;
        }
        if let Some(gamma_mgr) = self.gamma.borrow_mut().take() {
            gamma_mgr.destroy(&mut conn)?;
        }
        if let Some(overlay_mgr) = self.overlay.borrow_mut().take() {
            overlay_mgr.destroy(&mut conn)?;
        }
        conn.roundtrip()
    }
}

impl DisplayEnumeratorPort for WaylandBackend {
    fn list_displays(&self) -> Result<Vec<DisplayDescriptor>, CoreError> {
        let mut list = Vec::with_capacity(self.outputs.len());
        for (idx, out) in self.outputs.iter().enumerate() {
            let raw_name = out
                .name
                .clone()
                .unwrap_or_else(|| format!("wl_output_{idx}"));
            let Ok(id) = DisplayId::try_new(&raw_name) else {
                continue;
            };
            let is_internal = is_internal_connector(&raw_name);
            let label = out
                .description
                .clone()
                .unwrap_or_else(|| format!("Wayland Output ({raw_name})"));
            list.push(DisplayDescriptor {
                id,
                label,
                kind: if is_internal {
                    DisplayKind::InternalPanel
                } else {
                    DisplayKind::ExternalMonitor
                },
                supports_hardware_brightness: is_internal,
            });
        }
        Ok(list)
    }
}

impl GammaOutputPort for WaylandBackend {
    fn apply_gamma_lut(&self, id: &DisplayId, lut: &GammaLut256) -> Result<(), CoreError> {
        let gamma_ref = self.gamma.borrow();
        let Some(mgr) = gamma_ref.as_ref() else {
            return Err(CoreError::Unsupported {
                capability: "zwlr_gamma_control_manager_v1",
            });
        };
        let mut conn = self.conn.borrow_mut();
        mgr.apply_lut(&mut conn, id.as_str(), lut)
    }

    fn reset_gamma_lut(&self, id: &DisplayId) -> Result<(), CoreError> {
        self.apply_gamma_lut(id, &GammaLut256::identity())
    }
}

impl OverlayDimmerPort for WaylandBackend {
    fn set_overlay_dimming(
        &self,
        id: &DisplayId,
        dimming: Permille,
        tint: RgbMultipliersPermille,
    ) -> Result<(), CoreError> {
        let overlay_ref = self.overlay.borrow();
        let Some(mgr) = overlay_ref.as_ref() else {
            return Err(CoreError::Unsupported {
                capability: "zwlr_layer_shell_v1",
            });
        };
        let mut conn = self.conn.borrow_mut();
        mgr.set_dimming(&mut conn, id.as_str(), dimming, tint)
    }
}

impl ScreenCapturePort for WaylandBackend {
    fn capture_frame(&self, id: &DisplayId) -> Result<CapturedFrame, CoreError> {
        {
            let screencopy_ref = self.screencopy.borrow();
            if let Some(mgr) = screencopy_ref.as_ref() {
                let mut conn = self.conn.borrow_mut();
                return mgr.capture_rgba8(&mut conn, id.as_str());
            }
        }

        if self.has_ext_capture() {
            return self.capture_frame_ext(id);
        }

        Err(CoreError::Unsupported {
            capability: "screen_capture",
        })
    }
}

impl FramePresentationPort for WaylandBackend {
    fn present_frame(&self, id: &DisplayId, frame: &FrameView<'_>) -> Result<(), CoreError> {
        self.present_frame_status(id, frame).map(|_presented| ())
    }

    fn clear_frame(&self, id: &DisplayId) -> Result<(), CoreError> {
        let overlay_ref = self.overlay.borrow();
        let Some(mgr) = overlay_ref.as_ref() else {
            return Err(CoreError::Unsupported {
                capability: "zwlr_layer_shell_v1",
            });
        };
        let mut conn = self.conn.borrow_mut();
        mgr.clear(&mut conn, id.as_str())
    }
}

/// Identifies internal panel connector names (`eDP-*`, `LVDS-*`, `DSI-*`).
pub fn is_internal_connector(name: &str) -> bool {
    name.starts_with("eDP") || name.starts_with("LVDS") || name.starts_with("DSI")
}
