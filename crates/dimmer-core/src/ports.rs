//! Segregated SOLID port traits (Interface Segregation & Dependency Inversion).

use crate::color::{GammaLut256, RgbMultipliersPermille};
use crate::types::{CoreError, DisplayDescriptor, DisplayId, Permille};

/// Discovers active display outputs and backlight devices.
pub trait DisplayEnumeratorPort {
    /// Lists up to [`crate::types::MAX_DISPLAYS`] displays.
    fn list_displays(&self) -> Result<Vec<DisplayDescriptor>, CoreError>;
}

/// Reads and writes physical display brightness (sysfs, logind, or DDC/CI).
pub trait BrightnessControlPort {
    /// Reads current hardware brightness in `[0, 1000]` permille.
    fn read_brightness(&self, id: &DisplayId) -> Result<Permille, CoreError>;

    /// Sets physical hardware brightness in `[0, 1000]` permille.
    fn write_brightness(&self, id: &DisplayId, level: Permille) -> Result<(), CoreError>;
}

/// Applies per-output 16-bit gamma lookup tables (e.g., `wlr-gamma-control`, DRM, or compositor bridge).
pub trait GammaOutputPort {
    /// Applies a 256-entry RGB gamma LUT to the target display.
    fn apply_gamma_lut(&self, id: &DisplayId, lut: &GammaLut256) -> Result<(), CoreError>;

    /// Restores the neutral identity gamma ramp for the target display.
    fn reset_gamma_lut(&self, id: &DisplayId) -> Result<(), CoreError>;
}

/// Fallback overlay dimmer for compositors without gamma LUT support (e.g., Wayland surface overlay).
pub trait OverlayDimmerPort {
    /// Applies software dimming attenuation and warm color tint via compositor overlay.
    fn set_overlay_dimming(
        &self,
        id: &DisplayId,
        dimming: Permille,
        tint: RgbMultipliersPermille,
    ) -> Result<(), CoreError>;
}

impl<T: DisplayEnumeratorPort + ?Sized> DisplayEnumeratorPort for &T {
    fn list_displays(&self) -> Result<Vec<DisplayDescriptor>, CoreError> {
        (**self).list_displays()
    }
}

impl<T: BrightnessControlPort + ?Sized> BrightnessControlPort for &T {
    fn read_brightness(&self, id: &DisplayId) -> Result<Permille, CoreError> {
        (**self).read_brightness(id)
    }

    fn write_brightness(&self, id: &DisplayId, level: Permille) -> Result<(), CoreError> {
        (**self).write_brightness(id, level)
    }
}

impl<T: GammaOutputPort + ?Sized> GammaOutputPort for &T {
    fn apply_gamma_lut(&self, id: &DisplayId, lut: &GammaLut256) -> Result<(), CoreError> {
        (**self).apply_gamma_lut(id, lut)
    }

    fn reset_gamma_lut(&self, id: &DisplayId) -> Result<(), CoreError> {
        (**self).reset_gamma_lut(id)
    }
}

impl<T: OverlayDimmerPort + ?Sized> OverlayDimmerPort for &T {
    fn set_overlay_dimming(
        &self,
        id: &DisplayId,
        dimming: Permille,
        tint: RgbMultipliersPermille,
    ) -> Result<(), CoreError> {
        (**self).set_overlay_dimming(id, dimming, tint)
    }
}
