//! Daemon-owned brightness deadlines, independent of the client's lifetime.
use lumen_core::ports::*;
use lumen_core::service::{AppliedOutcome, LumenService};
use lumen_core::types::{CoreError, DisplayId, DisplayRenderState, MAX_DISPLAYS};
use std::time::{Duration, Instant};

struct Pending {
    display: DisplayId,
    previous: DisplayRenderState,
    deadline: Instant,
    token: String,
}

#[derive(Default)]
pub(crate) struct BrightnessTrials {
    pending: Vec<Pending>,
}

impl BrightnessTrials {
    pub fn apply<E, B, G, O>(
        &mut self,
        service: &LumenService<E, B, G, O>,
        id: &DisplayId,
        state: &DisplayRenderState,
        seconds: u64,
        token: &str,
    ) -> Result<AppliedOutcome, CoreError>
    where
        E: DisplayEnumeratorPort,
        B: BrightnessControlPort,
        G: GammaOutputPort,
        O: OverlayLumenPort,
    {
        if seconds > 300
            || (seconds > 0
                && (token.is_empty()
                    || token.len() > 64
                    || !token
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')))
        {
            return Err(error("invalid trial duration or token"));
        }
        let previous = match self.pending.iter().find(|pending| &pending.display == id) {
            Some(pending) => pending.previous,
            None => service.current_state(id)?,
        };
        if seconds > 0
            && self.pending.len() >= MAX_DISPLAYS
            && !self.pending.iter().any(|pending| &pending.display == id)
        {
            return Err(error("too many pending brightness trials"));
        }
        let outcome = service.apply_display_state(id, state)?;
        self.cancel(id);
        if seconds > 0 {
            self.pending.push(Pending {
                display: id.clone(),
                previous,
                token: token.to_owned(),
                deadline: Instant::now()
                    .checked_add(Duration::from_secs(seconds))
                    .ok_or_else(|| error("trial deadline overflow"))?,
            });
        }
        Ok(outcome)
    }

    pub fn confirm(&mut self, token: &str) -> Result<(), CoreError> {
        let index = self
            .pending
            .iter()
            .position(|pending| pending.token == token)
            .ok_or_else(|| error("trial is no longer pending"))?;
        self.pending.remove(index);
        Ok(())
    }

    pub fn cancel(&mut self, id: &DisplayId) {
        self.pending.retain(|pending| &pending.display != id);
    }

    pub fn revert<E, B, G, O>(
        &mut self,
        service: &LumenService<E, B, G, O>,
        token: &str,
    ) -> Result<(), CoreError>
    where
        E: DisplayEnumeratorPort,
        B: BrightnessControlPort,
        G: GammaOutputPort,
        O: OverlayLumenPort,
    {
        let Some(index) = self
            .pending
            .iter()
            .position(|pending| pending.token == token)
        else {
            // A late cancellation must never reset a newer transaction.
            return Ok(());
        };
        let pending = &self.pending[index];
        service.apply_display_state(&pending.display, &pending.previous)?;
        self.pending.remove(index);
        Ok(())
    }

    pub fn expire<E, B, G, O>(
        &mut self,
        service: &LumenService<E, B, G, O>,
    ) -> Result<(), CoreError>
    where
        E: DisplayEnumeratorPort,
        B: BrightnessControlPort,
        G: GammaOutputPort,
        O: OverlayLumenPort,
    {
        let tokens: Vec<String> = self
            .pending
            .iter()
            .filter(|pending| pending.deadline <= Instant::now())
            .map(|pending| pending.token.clone())
            .collect();
        let mut first_error = None;
        for token in tokens {
            if let Err(err) = self.revert(service, &token) {
                if let Some(pending) = self
                    .pending
                    .iter_mut()
                    .find(|pending| pending.token == token)
                {
                    pending.deadline = Instant::now()
                        .checked_add(Duration::from_secs(1))
                        .unwrap_or_else(Instant::now);
                }
                first_error.get_or_insert(err);
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

fn error(detail: &str) -> CoreError {
    CoreError::BackendFailure {
        backend: "brightness_trial",
        detail: detail.to_owned(),
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;
    use lumen_core::color::{GammaLut256, RgbMultipliersPermille};
    use lumen_core::types::{DisplayDescriptor, DisplayKind, Permille, UnifiedBrightness};
    use std::cell::Cell;

    struct FakeDisplay;
    impl DisplayEnumeratorPort for FakeDisplay {
        fn list_displays(&self) -> Result<Vec<DisplayDescriptor>, CoreError> {
            Ok(vec![DisplayDescriptor {
                id: DisplayId::try_new("eDP-1").unwrap_or_else(|_| panic!("test id")),
                label: "fake".to_owned(),
                kind: DisplayKind::InternalPanel,
                supports_hardware_brightness: true,
            }])
        }
    }
    struct FakeBrightness<'a>(&'a Cell<u16>);
    impl BrightnessControlPort for FakeBrightness<'_> {
        fn read_brightness(&self, _: &DisplayId) -> Result<Permille, CoreError> {
            Ok(Permille::new_clamped(self.0.get()))
        }
        fn write_brightness(&self, _: &DisplayId, level: Permille) -> Result<(), CoreError> {
            self.0.set(level.as_u16());
            Ok(())
        }
    }
    struct NoGamma;
    impl GammaOutputPort for NoGamma {
        fn apply_gamma_lut(&self, _: &DisplayId, _: &GammaLut256) -> Result<(), CoreError> {
            Err(CoreError::Unsupported { capability: "test" })
        }
        fn reset_gamma_lut(&self, _: &DisplayId) -> Result<(), CoreError> {
            Ok(())
        }
    }
    struct NoOverlay;
    impl OverlayLumenPort for NoOverlay {
        fn set_overlay_dimming(
            &self,
            _: &DisplayId,
            _: Permille,
            _: RgbMultipliersPermille,
        ) -> Result<(), CoreError> {
            Ok(())
        }
    }

    fn service(
        brightness: &Cell<u16>,
    ) -> LumenService<FakeDisplay, FakeBrightness<'_>, NoGamma, NoOverlay> {
        LumenService::new(FakeDisplay, FakeBrightness(brightness), NoGamma, NoOverlay)
    }

    fn state(brightness: i16) -> DisplayRenderState {
        DisplayRenderState {
            brightness: UnifiedBrightness::new_clamped(brightness),
            ..DisplayRenderState::default()
        }
    }

    #[test]
    fn expiry_restores_the_value_from_before_the_trial() {
        let id = DisplayId::try_new("eDP-1").unwrap_or_else(|_| panic!("test id"));
        let brightness = Cell::new(700);
        let service = service(&brightness);
        let mut trials = BrightnessTrials::default();
        assert!(
            trials
                .apply(&service, &id, &state(200), 1, "trial-1")
                .is_ok()
        );
        assert_eq!(brightness.get(), 200);
        std::thread::sleep(Duration::from_millis(1050));
        assert_eq!(trials.expire(&service), Ok(()));
        assert_eq!(brightness.get(), 700);
    }

    #[test]
    fn a_late_revert_does_not_reset_a_newer_trial() {
        let id = DisplayId::try_new("eDP-1").unwrap_or_else(|_| panic!("test id"));
        let brightness = Cell::new(700);
        let service = service(&brightness);
        let mut trials = BrightnessTrials::default();
        assert!(trials.apply(&service, &id, &state(200), 60, "old").is_ok());
        assert!(trials.apply(&service, &id, &state(400), 60, "new").is_ok());
        assert!(trials.revert(&service, "old").is_ok());
        assert_eq!(brightness.get(), 400);
        assert!(trials.confirm("new").is_ok());
        assert!(trials.expire(&service).is_ok());
        assert_eq!(brightness.get(), 400);
    }

    #[test]
    fn invalid_tokens_and_unbounded_durations_are_rejected_before_apply() {
        let id = DisplayId::try_new("eDP-1").unwrap_or_else(|_| panic!("test id"));
        let brightness = Cell::new(700);
        let service = service(&brightness);
        let mut trials = BrightnessTrials::default();
        assert!(
            trials
                .apply(&service, &id, &state(200), 3, "bad token")
                .is_err()
        );
        assert!(
            trials
                .apply(&service, &id, &state(200), 301, "trial-1")
                .is_err()
        );
        assert_eq!(brightness.get(), 700);
    }
}
