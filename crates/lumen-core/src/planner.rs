//! Unified hardware + software dimming planner.

use crate::types::{MIN_TRANSMISSION_PERMILLE, Permille, UnifiedBrightness};

/// Result of splitting a unified brightness target into hardware and software components.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DimmingPlan {
    /// Target physical backlight or DDC/CI level in `[0, 1000]` permille.
    pub hardware_permille: Permille,
    /// Software attenuation (`0` = transparent, `950` = max safe dimming).
    pub software_dimming_permille: Permille,
    /// Remaining software light transmission (`1000 - software_dimming_permille`, always `>= 50`).
    pub transmission_permille: Permille,
}

/// Computes how much dimming should be handled by hardware vs software.
///
/// - When hardware brightness control is available:
///   - `[0, 1000]` adjusts hardware directly with `0` software dimming.
///   - `[-950, -1]` pins hardware to `0` (minimum) and applies software ultra-dimming.
/// - When hardware brightness control is unavailable (e.g., monitor without DDC/CI):
///   - Maps the entire `[-950, 1000]` range into safe software transmission `[50, 1000]`.
pub fn plan_unified_dimming(target: UnifiedBrightness, supports_hardware: bool) -> DimmingPlan {
    let raw = target.as_i16();

    let (hardware_u16, dimming_u16) = if supports_hardware {
        if raw >= 0 {
            (raw as u16, 0u16)
        } else {
            let extra_dim = raw.unsigned_abs();
            (0u16, extra_dim)
        }
    } else if raw >= 0 {
        // Map hardware range 0..=1000 down to software dimming 800..=0 so software-only displays
        // remain responsive across the positive slider range too.
        let scaled_transmission = 200u32.saturating_add(
            u32::from(raw as u16).saturating_mul(800u32) / 1000u32,
        );
        let dim = 1000u16.saturating_sub(scaled_transmission as u16);
        (0u16, dim)
    } else {
        // Negative range maps remaining transmission from 200 down to 50 permille.
        let abs_neg = u32::from(raw.unsigned_abs());
        let drop = abs_neg.saturating_mul(150u32) / 950u32;
        let transmission = 200u16.saturating_sub(drop as u16).max(MIN_TRANSMISSION_PERMILLE);
        (0u16, 1000u16.saturating_sub(transmission))
    };

    let hardware_permille = Permille::new_clamped(hardware_u16);
    let clamped_dim = dimming_u16.min(1000u16.saturating_sub(MIN_TRANSMISSION_PERMILLE));
    let software_dimming_permille = Permille::new_clamped(clamped_dim);
    let transmission_permille = Permille::new_clamped(1000u16.saturating_sub(clamped_dim));

    assert!(transmission_permille.as_u16() >= MIN_TRANSMISSION_PERMILLE);
    assert_eq!(
        software_dimming_permille
            .as_u16()
            .saturating_add(transmission_permille.as_u16()),
        1000
    );

    DimmingPlan {
        hardware_permille,
        software_dimming_permille,
        transmission_permille,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_range_uses_zero_software_dimming() {
        let plan = plan_unified_dimming(UnifiedBrightness::try_new(450).unwrap_or(UnifiedBrightness::FULL), true);
        assert_eq!(plan.hardware_permille.as_u16(), 450);
        assert_eq!(plan.software_dimming_permille.as_u16(), 0);
        assert_eq!(plan.transmission_permille.as_u16(), 1000);
    }

    #[test]
    fn negative_range_pins_hardware_zero_and_uses_software() {
        let plan = plan_unified_dimming(UnifiedBrightness::ULTRA_MIN, true);
        assert_eq!(plan.hardware_permille.as_u16(), 0);
        assert_eq!(plan.software_dimming_permille.as_u16(), 950);
        assert_eq!(plan.transmission_permille.as_u16(), 50);
    }

    #[test]
    fn software_only_monitor_maps_both_ranges_safely() {
        let full = plan_unified_dimming(UnifiedBrightness::FULL, false);
        let mid = plan_unified_dimming(UnifiedBrightness::HARDWARE_MIN, false);
        let ultra = plan_unified_dimming(UnifiedBrightness::ULTRA_MIN, false);

        assert_eq!(full.transmission_permille.as_u16(), 1000);
        assert_eq!(mid.transmission_permille.as_u16(), 200);
        assert_eq!(ultra.transmission_permille.as_u16(), 50);
    }
}
