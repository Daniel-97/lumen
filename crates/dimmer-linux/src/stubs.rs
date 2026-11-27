//! Placeholder/fallback adapters for Milestone 2 Wayland gamma & overlay backends.

use dimmer_core::color::{GammaLut256, RgbMultipliersPermille};
use dimmer_core::ports::{GammaOutputPort, OverlayDimmerPort};
use dimmer_core::types::{CoreError, DisplayId, Permille};

/// Stub gamma adapter returning [`CoreError::Unsupported`] until Milestone 2 Wayland wire protocol is wired.
#[derive(Debug, Default, Clone, Copy)]
pub struct PendingWaylandGammaAdapter;

impl GammaOutputPort for PendingWaylandGammaAdapter {
    fn apply_gamma_lut(&self, _id: &DisplayId, _lut: &GammaLut256) -> Result<(), CoreError> {
        Err(CoreError::Unsupported {
            capability: "wayland_gamma_lut_milestone_2",
        })
    }

    fn reset_gamma_lut(&self, _id: &DisplayId) -> Result<(), CoreError> {
        Err(CoreError::Unsupported {
            capability: "wayland_gamma_lut_milestone_2",
        })
    }
}

/// No-op overlay adapter logging/recording fallback until Milestone 2 `wlr-layer-shell` surface is added.
#[derive(Debug, Default, Clone, Copy)]
pub struct PendingWaylandOverlayAdapter;

impl OverlayDimmerPort for PendingWaylandOverlayAdapter {
    fn set_overlay_dimming(
        &self,
        _id: &DisplayId,
        _dimming: Permille,
        _tint: RgbMultipliersPermille,
    ) -> Result<(), CoreError> {
        Ok(())
    }
}
