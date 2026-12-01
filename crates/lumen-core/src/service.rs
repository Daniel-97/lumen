//! Application service orchestrating ports without depending on concrete OS adapters.

use std::cell::RefCell;

use crate::color::{GammaLut256, GammaParams, kelvin_to_rgb_permille};
use crate::planner::{DimmingPlan, plan_unified_dimming};
use crate::ports::{
    BrightnessControlPort, DisplayEnumeratorPort, GammaOutputPort, OverlayLumenPort,
};
use crate::types::{
    CoreError, DisplayDescriptor, DisplayId, DisplayRenderState, Kelvin, MAX_DISPLAYS, Permille,
    UnifiedBrightness,
};

/// Describes which backend mechanisms handled the requested display state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppliedOutcome {
    /// Computed dimming split.
    pub plan: DimmingPlan,
    /// True if hardware backlight/DDC was updated.
    pub hardware_applied: bool,
    /// True if gamma LUT was applied directly.
    pub gamma_applied: bool,
    /// True if overlay fallback was used for software dimming/tint.
    pub overlay_applied: bool,
}

/// Dependency-injected controller following SOLID principles.
pub struct LumenService<E, B, G, O> {
    enumerator: E,
    brightness: B,
    gamma: G,
    overlay: O,
    baselines: RefCell<Vec<(DisplayId, Permille)>>,
    states: RefCell<Vec<(DisplayId, DisplayRenderState)>>,
}

impl<E, B, G, O> LumenService<E, B, G, O>
where
    E: DisplayEnumeratorPort,
    B: BrightnessControlPort,
    G: GammaOutputPort,
    O: OverlayLumenPort,
{
    /// Constructs a new [`LumenService`] from abstract ports.
    pub const fn new(enumerator: E, brightness: B, gamma: G, overlay: O) -> Self {
        Self {
            enumerator,
            brightness,
            gamma,
            overlay,
            baselines: RefCell::new(Vec::new()),
            states: RefCell::new(Vec::new()),
        }
    }

    /// Captures the initial hardware brightness of all discovered displays if not already recorded.
    pub fn capture_baselines(&self) -> Result<(), CoreError> {
        let displays = self.list_displays()?;
        for desc in &displays {
            if desc.supports_hardware_brightness {
                self.record_baseline_if_absent(&desc.id);
            }
        }
        Ok(())
    }

    /// Returns the captured initial hardware brightness for `id`, if available.
    pub fn baseline_for(&self, id: &DisplayId) -> Option<Permille> {
        self.baselines
            .borrow()
            .iter()
            .find(|(stored_id, _)| stored_id == id)
            .map(|(_, level)| *level)
    }

    fn record_baseline_if_absent(&self, id: &DisplayId) {
        if self.baseline_for(id).is_some() {
            return;
        }
        if self.baselines.borrow().len() >= MAX_DISPLAYS {
            return;
        }
        if let Ok(initial) = self.brightness.read_brightness(id) {
            self.baselines.borrow_mut().push((id.clone(), initial));
        }
    }

    /// Lists discovered displays, enforcing [`MAX_DISPLAYS`].
    pub fn list_displays(&self) -> Result<Vec<DisplayDescriptor>, CoreError> {
        let displays = self.enumerator.list_displays()?;
        if displays.len() > MAX_DISPLAYS {
            return Err(CoreError::CapacityExceeded {
                resource: "displays",
                limit: MAX_DISPLAYS,
            });
        }
        Ok(displays)
    }

    /// Applies the requested [`DisplayRenderState`] to a single display with graceful fallback.
    pub fn current_state(&self, id: &DisplayId) -> Result<DisplayRenderState, CoreError> {
        if let Some((_, state)) = self.states.borrow().iter().find(|(key, _)| key == id) {
            return Ok(*state);
        }
        let displays = self.list_displays()?;
        let descriptor = displays
            .iter()
            .find(|display| &display.id == id)
            .ok_or_else(|| CoreError::DisplayNotFound {
                id: id.as_str().to_owned(),
            })?;
        let brightness = if descriptor.supports_hardware_brightness {
            UnifiedBrightness::new_clamped(self.brightness.read_brightness(id)?.as_u16() as i16)
        } else {
            UnifiedBrightness::FULL
        };
        Ok(DisplayRenderState {
            brightness,
            ..DisplayRenderState::default()
        })
    }

    /// Applies a state, restoring the hardware value if software application fails.
    pub fn apply_display_state(
        &self,
        id: &DisplayId,
        state: &DisplayRenderState,
    ) -> Result<AppliedOutcome, CoreError> {
        let displays = self.list_displays()?;
        let descriptor =
            displays
                .iter()
                .find(|d| &d.id == id)
                .ok_or_else(|| CoreError::DisplayNotFound {
                    id: id.as_str().to_owned(),
                })?;

        let plan = plan_unified_dimming(state.brightness, descriptor.supports_hardware_brightness);

        let mut hardware_applied = false;
        let mut previous_hardware = None;
        if descriptor.supports_hardware_brightness {
            previous_hardware = Some(self.brightness.read_brightness(id)?);
            self.record_baseline_if_absent(id);
            self.brightness
                .write_brightness(id, plan.hardware_permille)?;
            hardware_applied = true;
        }

        let lut = GammaLut256::build(&GammaParams {
            temperature: state.temperature,
            transmission_permille: plan.transmission_permille,
            shadow_boost_permille: state.shadow_boost_permille,
            ereader_permille: state.ereader_permille,
        });

        let mut gamma_applied = false;
        let mut overlay_applied = false;

        let software_result = match self.gamma.apply_gamma_lut(id, &lut) {
            Ok(()) => {
                gamma_applied = true;
                Ok(())
            }
            Err(CoreError::Unsupported { .. }) => {
                let tint = kelvin_to_rgb_permille(state.temperature);
                self.overlay
                    .set_overlay_dimming(id, plan.software_dimming_permille, tint)
                    .map(|()| {
                        overlay_applied = true;
                    })
            }
            Err(err) => Err(err),
        };
        if let Err(err) = software_result {
            if let Some(previous) = previous_hardware
                && let Err(rollback) = self.brightness.write_brightness(id, previous)
            {
                return Err(CoreError::BackendFailure {
                    backend: "rollback",
                    detail: format!("{err}; restoring hardware also failed: {rollback}"),
                });
            }
            return Err(err);
        }

        assert!(gamma_applied || overlay_applied);
        let mut states = self.states.borrow_mut();
        if let Some((_, stored)) = states.iter_mut().find(|(key, _)| key == id) {
            *stored = *state;
        } else {
            states.retain(|(key, _)| displays.iter().any(|display| &display.id == key));
            if states.len() < MAX_DISPLAYS {
                states.push((id.clone(), *state));
            }
        }

        Ok(AppliedOutcome {
            plan,
            hardware_applied,
            gamma_applied,
            overlay_applied,
        })
    }

    /// Restores a display to its captured baseline hardware brightness and neutral color/gamma.
    pub fn reset_display(&self, id: &DisplayId) -> Result<AppliedOutcome, CoreError> {
        let brightness = match self.baseline_for(id) {
            Some(initial) => {
                UnifiedBrightness::new_clamped(i16::try_from(initial.as_u16()).unwrap_or(1000))
            }
            None => UnifiedBrightness::FULL,
        };
        let state = DisplayRenderState {
            brightness,
            temperature: Kelvin::NEUTRAL,
            shadow_boost_permille: Permille::ZERO,
            ereader_permille: Permille::ZERO,
        };
        self.apply_display_state(id, &state)
    }

    /// Restores all displays that had a baseline recorded.
    pub fn reset_all_baselines(&self) -> Result<(), CoreError> {
        let ids: Vec<DisplayId> = self
            .baselines
            .borrow()
            .iter()
            .map(|(id, _)| id.clone())
            .collect();
        let mut first_error = None;
        for id in &ids {
            if let Err(err) = self.reset_display(id) {
                first_error.get_or_insert(err);
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::RgbMultipliersPermille;
    use crate::types::{DisplayKind, Kelvin, Permille, UnifiedBrightness, VisualPreset};
    use std::cell::RefCell;

    struct FakeEnumerator(Vec<DisplayDescriptor>);
    impl DisplayEnumeratorPort for FakeEnumerator {
        fn list_displays(&self) -> Result<Vec<DisplayDescriptor>, CoreError> {
            Ok(self.0.clone())
        }
    }

    struct FakeBrightness(RefCell<Option<Permille>>);
    impl BrightnessControlPort for FakeBrightness {
        fn read_brightness(&self, _id: &DisplayId) -> Result<Permille, CoreError> {
            Ok(self.0.borrow().unwrap_or(Permille::FULL))
        }
        fn write_brightness(&self, _id: &DisplayId, level: Permille) -> Result<(), CoreError> {
            *self.0.borrow_mut() = Some(level);
            Ok(())
        }
    }

    struct UnsupportedGamma;
    struct BrokenGamma;
    impl GammaOutputPort for BrokenGamma {
        fn apply_gamma_lut(&self, _: &DisplayId, _: &GammaLut256) -> Result<(), CoreError> {
            Err(CoreError::BackendFailure {
                backend: "test",
                detail: "gamma failed".to_owned(),
            })
        }
        fn reset_gamma_lut(&self, _: &DisplayId) -> Result<(), CoreError> {
            Ok(())
        }
    }

    #[test]
    fn software_failure_restores_hardware_and_does_not_store_failed_state() {
        let id = DisplayId::try_new("eDP-1").unwrap_or_else(|_| unreachable!());
        let service = LumenService::new(
            FakeEnumerator(vec![DisplayDescriptor {
                id: id.clone(),
                label: "test".to_owned(),
                kind: DisplayKind::InternalPanel,
                supports_hardware_brightness: true,
            }]),
            FakeBrightness(RefCell::new(Some(Permille::new_clamped(700)))),
            BrokenGamma,
            FakeOverlay(RefCell::new(None)),
        );
        assert!(
            service
                .apply_display_state(&id, &VisualPreset::UltraDark.to_state())
                .is_err()
        );
        assert_eq!(
            service.brightness.read_brightness(&id),
            Ok(Permille::new_clamped(700))
        );
        assert_eq!(
            service
                .current_state(&id)
                .map(|state| state.brightness.as_i16()),
            Ok(700)
        );
    }
    impl GammaOutputPort for UnsupportedGamma {
        fn apply_gamma_lut(&self, _id: &DisplayId, _lut: &GammaLut256) -> Result<(), CoreError> {
            Err(CoreError::Unsupported {
                capability: "gamma_lut",
            })
        }
        fn reset_gamma_lut(&self, _id: &DisplayId) -> Result<(), CoreError> {
            Ok(())
        }
    }

    struct FakeOverlay(RefCell<Option<(Permille, RgbMultipliersPermille)>>);
    impl OverlayLumenPort for FakeOverlay {
        fn set_overlay_dimming(
            &self,
            _id: &DisplayId,
            dimming: Permille,
            tint: RgbMultipliersPermille,
        ) -> Result<(), CoreError> {
            *self.0.borrow_mut() = Some((dimming, tint));
            Ok(())
        }
    }

    #[test]
    fn falls_back_to_overlay_when_gamma_unsupported() {
        let Ok(id) = DisplayId::try_new("eDP-1") else {
            return;
        };
        let service = LumenService::new(
            FakeEnumerator(vec![DisplayDescriptor {
                id: id.clone(),
                label: "Built-in".to_owned(),
                kind: DisplayKind::InternalPanel,
                supports_hardware_brightness: true,
            }]),
            FakeBrightness(RefCell::new(None)),
            UnsupportedGamma,
            FakeOverlay(RefCell::new(None)),
        );

        let state = VisualPreset::UltraDark.to_state();
        let outcome = service.apply_display_state(&id, &state);
        assert!(outcome.is_ok());
        if let Ok(applied) = outcome {
            assert!(applied.hardware_applied);
            assert!(!applied.gamma_applied);
            assert!(applied.overlay_applied);
            assert_eq!(applied.plan.hardware_permille, Permille::ZERO);
            assert_eq!(
                applied.plan.software_dimming_permille,
                Permille::new_clamped(600)
            );
        }

        // Verify neutral state also succeeds cleanly.
        let neutral = DisplayRenderState {
            brightness: UnifiedBrightness::FULL,
            temperature: Kelvin::NEUTRAL,
            shadow_boost_permille: Permille::ZERO,
            ereader_permille: Permille::ZERO,
        };
        assert!(service.apply_display_state(&id, &neutral).is_ok());
    }

    #[test]
    fn reset_restores_initial_baseline_instead_of_full_brightness() {
        let Ok(id) = DisplayId::try_new("eDP-1") else {
            return;
        };
        let initial = Permille::new_clamped(291);
        let service = LumenService::new(
            FakeEnumerator(vec![DisplayDescriptor {
                id: id.clone(),
                label: "Built-in".to_owned(),
                kind: DisplayKind::InternalPanel,
                supports_hardware_brightness: true,
            }]),
            FakeBrightness(RefCell::new(Some(initial))),
            UnsupportedGamma,
            FakeOverlay(RefCell::new(None)),
        );

        assert!(service.capture_baselines().is_ok());
        assert_eq!(service.baseline_for(&id), Some(initial));

        let dark = VisualPreset::UltraDark.to_state();
        assert!(service.apply_display_state(&id, &dark).is_ok());

        let reset_res = service.reset_display(&id);
        assert!(reset_res.is_ok());
        if let Ok(applied) = reset_res {
            assert_eq!(applied.plan.hardware_permille, initial);
            assert_eq!(applied.plan.software_dimming_permille, Permille::ZERO);
        }
    }
}
