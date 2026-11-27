//! `dimmer-core` port implementations backed by `dimmer-wayland`.

use std::cell::RefCell;

use dimmer_core::cinema::{CapturedFrame, FramePresentationPort, FrameView, ScreenCapturePort};
use dimmer_core::color::{GammaLut256, RgbMultipliersPermille};
use dimmer_core::ports::{DisplayEnumeratorPort, GammaOutputPort, OverlayDimmerPort};
use dimmer_core::types::{CoreError, DisplayDescriptor, DisplayId, DisplayKind, Permille};
use dimmer_wayland::client::{WaylandConnection, WaylandOutputInfo};
use dimmer_wayland::gamma::WaylandGammaManager;
use dimmer_wayland::overlay::WaylandOverlayManager;
use dimmer_wayland::screencopy::WaylandScreencopy;
use dimmer_wayland::toplevel::{ToplevelInfo, WaylandToplevels};

/// Holds the active Wayland connection plus optional `wlr-gamma-control`, `wlr-layer-shell`, screencopy and toplevel managers.
pub struct WaylandBackend {
    conn: RefCell<WaylandConnection>,
    gamma: RefCell<Option<WaylandGammaManager>>,
    overlay: RefCell<Option<WaylandOverlayManager>>,
    screencopy: RefCell<Option<WaylandScreencopy>>,
    toplevels: RefCell<Option<WaylandToplevels>>,
    outputs: Vec<WaylandOutputInfo>,
}

impl WaylandBackend {
    /// Connects to the active Wayland compositor and binds gamma + overlay managers if supported.
    pub fn connect(enable_gamma: bool, enable_overlay: bool) -> Result<Self, CoreError> {
        Self::connect_features(enable_gamma, enable_overlay, false, false)
    }

    /// Connects with the Cinema / E-reader stack: screencopy capture plus layer-shell presentation.
    pub fn connect_with_cinema() -> Result<Self, CoreError> {
        Self::connect_features(false, true, true, false)
    }

    /// Connects only the foreign-toplevel enumeration manager.
    pub fn connect_with_toplevels() -> Result<Self, CoreError> {
        Self::connect_features(false, false, false, true)
    }

    fn connect_features(
        enable_gamma: bool,
        enable_overlay: bool,
        enable_screencopy: bool,
        enable_toplevels: bool,
    ) -> Result<Self, CoreError> {
        let mut conn = WaylandConnection::connect_env()?;
        let outputs = conn.enumerate_outputs()?;

        let gamma = if enable_gamma {
            match WaylandGammaManager::initialize(&mut conn) {
                Ok(mgr) => Some(mgr),
                Err(CoreError::Unsupported { .. }) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };

        let overlay = if enable_overlay {
            match WaylandOverlayManager::initialize(&mut conn) {
                Ok(mgr) => Some(mgr),
                Err(CoreError::Unsupported { .. }) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };

        let screencopy = if enable_screencopy {
            match WaylandScreencopy::initialize(&mut conn, &outputs) {
                Ok(mgr) => Some(mgr),
                Err(CoreError::Unsupported { .. }) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };

        let toplevels = if enable_toplevels {
            match WaylandToplevels::initialize(&mut conn) {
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
            outputs,
        })
    }

    /// Returns discovered Wayland outputs.
    pub fn outputs(&self) -> &[WaylandOutputInfo] {
        &self.outputs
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

    /// Dispatches any pending compositor events (non-blocking if none, or single read).
    pub fn pump_events(&self) -> Result<(), CoreError> {
        self.conn.borrow_mut().roundtrip()
    }

    /// Cleanly releases Wayland resources before closing the socket.
    pub fn shutdown(&self) -> Result<(), CoreError> {
        let mut conn = self.conn.borrow_mut();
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
        let screencopy_ref = self.screencopy.borrow();
        let Some(mgr) = screencopy_ref.as_ref() else {
            return Err(CoreError::Unsupported {
                capability: "zwlr_screencopy_manager_v1",
            });
        };
        let mut conn = self.conn.borrow_mut();
        mgr.capture_rgba8(&mut conn, id.as_str())
    }
}

impl FramePresentationPort for WaylandBackend {
    fn present_frame(&self, id: &DisplayId, frame: &FrameView<'_>) -> Result<(), CoreError> {
        let overlay_ref = self.overlay.borrow();
        let Some(mgr) = overlay_ref.as_ref() else {
            return Err(CoreError::Unsupported {
                capability: "zwlr_layer_shell_v1",
            });
        };
        let mut conn = self.conn.borrow_mut();
        mgr.set_rgba8_image(&mut conn, id.as_str(), frame)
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
