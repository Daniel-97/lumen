//! Composite display enumerator & brightness router uniting Wayland outputs, sysfs, and DDC/CI.

use dimmer_core::ports::{BrightnessControlPort, DisplayEnumeratorPort};
use dimmer_core::types::{CoreError, DisplayDescriptor, DisplayId, DisplayKind, MAX_DISPLAYS, Permille};

use crate::ddc::DdcUtilAdapter;
use crate::sysfs::SysfsBacklightAdapter;
use crate::wayland_adapter::{WaylandBackend, is_internal_connector};

/// Routes display discovery and physical brightness across Wayland outputs, internal sysfs, and DDC/CI.
pub struct CompositePlatformAdapter<'a> {
    wayland: Option<&'a WaylandBackend>,
    sysfs: &'a SysfsBacklightAdapter,
    ddc: &'a DdcUtilAdapter,
}

impl<'a> CompositePlatformAdapter<'a> {
    /// Creates a composite router over available hardware and Wayland backends.
    pub const fn new(
        wayland: Option<&'a WaylandBackend>,
        sysfs: &'a SysfsBacklightAdapter,
        ddc: &'a DdcUtilAdapter,
    ) -> Self {
        Self {
            wayland,
            sysfs,
            ddc,
        }
    }

    fn resolve_sysfs_for_output(&self, id: &DisplayId) -> Result<Option<DisplayId>, CoreError> {
        let sysfs_displays = self.sysfs.list_displays()?;
        if sysfs_displays.iter().any(|d| &d.id == id) {
            return Ok(Some(id.clone()));
        }
        // When Wayland output is e.g. `eDP-1`, map to primary internal sysfs backlight if unique/present.
        if is_internal_connector(id.as_str()) {
            return Ok(sysfs_displays.into_iter().next().map(|d| d.id));
        }
        Ok(None)
    }
}

impl DisplayEnumeratorPort for CompositePlatformAdapter<'_> {
    fn list_displays(&self) -> Result<Vec<DisplayDescriptor>, CoreError> {
        if let Some(wl) = self.wayland {
            let wl_outputs = wl.list_displays()?;
            if !wl_outputs.is_empty() {
                let sysfs_list = self.sysfs.list_displays()?;
                let mut enriched = Vec::with_capacity(wl_outputs.len().min(MAX_DISPLAYS));
                for mut desc in wl_outputs.into_iter().take(MAX_DISPLAYS) {
                    let has_internal_hw = is_internal_connector(desc.id.as_str()) && !sysfs_list.is_empty();
                    let has_ddc_hw = self.ddc.find_monitor(&desc.id).is_some();
                    desc.supports_hardware_brightness = has_internal_hw || has_ddc_hw;
                    if desc.kind == DisplayKind::ExternalMonitor && has_ddc_hw {
                        desc.label = format!("{} [DDC/CI]", desc.label);
                    }
                    enriched.push(desc);
                }
                return Ok(enriched);
            }
        }

        // Fallback when running headless/outside Wayland: combine sysfs + DDC/CI directly.
        let mut combined = self.sysfs.list_displays()?;
        for ddc_desc in self.ddc.list_displays()? {
            if combined.len() >= MAX_DISPLAYS {
                break;
            }
            combined.push(ddc_desc);
        }
        Ok(combined)
    }
}

impl BrightnessControlPort for CompositePlatformAdapter<'_> {
    fn read_brightness(&self, id: &DisplayId) -> Result<Permille, CoreError> {
        if let Some(sysfs_id) = self.resolve_sysfs_for_output(id)? {
            return self.sysfs.read_brightness(&sysfs_id);
        }
        if self.ddc.find_monitor(id).is_some() {
            return self.ddc.read_brightness(id);
        }
        Err(CoreError::Unsupported {
            capability: "hardware_brightness",
        })
    }

    fn write_brightness(&self, id: &DisplayId, level: Permille) -> Result<(), CoreError> {
        if let Some(sysfs_id) = self.resolve_sysfs_for_output(id)? {
            return self.sysfs.write_brightness(&sysfs_id, level);
        }
        if self.ddc.find_monitor(id).is_some() {
            return self.ddc.write_brightness(id, level);
        }
        Err(CoreError::Unsupported {
            capability: "hardware_brightness",
        })
    }
}
