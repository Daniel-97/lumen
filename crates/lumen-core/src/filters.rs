//! Desktop-independent parameters and state for Lumen window and desktop filters.

/// Minimum brightness multiplier.
pub const MIN_BRIGHTNESS: f32 = 0.30;
/// Maximum brightness multiplier.
pub const MAX_BRIGHTNESS: f32 = 1.50;
/// Minimum contrast multiplier.
pub const MIN_CONTRAST: f32 = 0.50;
/// Maximum contrast multiplier.
pub const MAX_CONTRAST: f32 = 1.80;
/// Minimum saturation multiplier.
pub const MIN_SATURATION: f32 = 0.00;
/// Maximum saturation multiplier.
pub const MAX_SATURATION: f32 = 1.80;
/// Coolest temperature adjustment.
pub const MIN_TEMPERATURE: f32 = -1.00;
/// Warmest temperature adjustment.
pub const MAX_TEMPERATURE: f32 = 1.00;

/// Manual adjustments for the parameterized `custom` filter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterParams {
    /// Brightness multiplier; `1.0` is neutral.
    pub brightness: f32,
    /// Contrast multiplier; `1.0` is neutral.
    pub contrast: f32,
    /// Saturation multiplier; `1.0` is neutral.
    pub saturation: f32,
    /// Color temperature; `-1.0` cool, `0.0` neutral, `1.0` warm.
    pub temperature: f32,
}

impl FilterParams {
    /// Neutral parameters: applying them changes nothing.
    pub const NEUTRAL: Self = Self {
        brightness: 1.0,
        contrast: 1.0,
        saturation: 1.0,
        temperature: 0.0,
    };

    /// True when every parameter is finite and inside its supported range.
    pub fn is_valid(&self) -> bool {
        (MIN_BRIGHTNESS..=MAX_BRIGHTNESS).contains(&self.brightness)
            && (MIN_CONTRAST..=MAX_CONTRAST).contains(&self.contrast)
            && (MIN_SATURATION..=MAX_SATURATION).contains(&self.saturation)
            && (MIN_TEMPERATURE..=MAX_TEMPERATURE).contains(&self.temperature)
    }
}

impl Default for FilterParams {
    fn default() -> Self {
        Self::NEUTRAL
    }
}

/// Global, system-wide Lumen filter state.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemFilterState {
    /// True while enabled, even if the preset is neutral.
    pub active: bool,
    /// True once the trial has been confirmed.
    pub confirmed: bool,
    /// Last/current preset name, empty when the configuration was removed.
    pub preset: String,
    /// Manual parameters for the `custom` preset.
    pub params: Option<FilterParams>,
    /// Milliseconds left in the current trial, zero when confirmed/off.
    pub remaining_ms: u64,
}

impl SystemFilterState {
    /// True when Lumen applies a non-neutral effect over the normal desktop output.
    pub fn has_effect(&self) -> bool {
        self.active
            && !self.preset.is_empty()
            && self.preset != "neutral"
            && (self.preset != "custom"
                || self
                    .params
                    .is_some_and(|params| params != FilterParams::NEUTRAL))
    }

    /// True while a trial is still pending.
    pub const fn trial_pending(&self) -> bool {
        self.active && !self.confirmed && self.remaining_ms > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_reject_non_finite_and_out_of_range_values() {
        assert!(FilterParams::NEUTRAL.is_valid());
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -2.0, 3.0] {
            for params in [
                FilterParams {
                    brightness: value,
                    ..FilterParams::NEUTRAL
                },
                FilterParams {
                    contrast: value,
                    ..FilterParams::NEUTRAL
                },
                FilterParams {
                    saturation: value,
                    ..FilterParams::NEUTRAL
                },
                FilterParams {
                    temperature: value,
                    ..FilterParams::NEUTRAL
                },
            ] {
                assert!(!params.is_valid());
            }
        }
    }

    #[test]
    fn system_effect_and_trial_are_independent() {
        let mut state = SystemFilterState {
            active: true,
            confirmed: false,
            preset: "custom".to_owned(),
            params: Some(FilterParams::NEUTRAL),
            remaining_ms: 6000,
        };
        assert!(!state.has_effect());
        assert!(state.trial_pending());
        state.preset = "night".to_owned();
        assert!(state.has_effect());
        state.confirmed = true;
        assert!(!state.trial_pending());
        state.active = false;
        assert!(!state.has_effect());
    }
}
