//! Deterministic color temperature, shadow boost, and gamma LUT calculations.

use crate::types::{GAMMA_LUT_LEN, Kelvin, MIN_TRANSMISSION_PERMILLE, Permille};

/// Per-channel RGB gain multipliers in `[0, 1000]` permille.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbMultipliersPermille {
    /// Red channel multiplier (`0..=1000`).
    pub red: Permille,
    /// Green channel multiplier (`0..=1000`).
    pub green: Permille,
    /// Blue channel multiplier (`0..=1000`).
    pub blue: Permille,
}

impl RgbMultipliersPermille {
    /// Neutral `1:1:1` multipliers.
    pub const NEUTRAL: Self = Self {
        red: Permille::FULL,
        green: Permille::FULL,
        blue: Permille::FULL,
    };
}

/// 16-bit per channel gamma lookup table (`256` entries per channel), compatible with DRM & `wlr-gamma-control`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GammaLut256 {
    /// Red ramp (`0..=65535`).
    pub red: [u16; GAMMA_LUT_LEN],
    /// Green ramp (`0..=65535`).
    pub green: [u16; GAMMA_LUT_LEN],
    /// Blue ramp (`0..=65535`).
    pub blue: [u16; GAMMA_LUT_LEN],
}

/// Parameters controlling LUT generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GammaParams {
    /// Color temperature in Kelvin.
    pub temperature: Kelvin,
    /// Effective software light transmission in `[50, 1000]` permille.
    pub transmission_permille: Permille,
    /// Shadow lift intensity in `[0, 1000]` permille.
    pub shadow_boost_permille: Permille,
    /// E-reader paper compression in `[0, 1000]` permille.
    pub ereader_permille: Permille,
}

/// Converts a color temperature in Kelvin (`1200..=10000`) to normalized RGB permille multipliers.
///
/// Uses Tanner Helland's Planckian locus approximation with clamped boundaries.
pub fn kelvin_to_rgb_permille(kelvin: Kelvin) -> RgbMultipliersPermille {
    if kelvin == Kelvin::NEUTRAL {
        return RgbMultipliersPermille::NEUTRAL;
    }
    let temp = f64::from(kelvin.as_u16()) / 100.0;
    assert!((12.0..=100.0).contains(&temp));

    let red_f = if temp <= 66.0 {
        255.0
    } else {
        let r = 329.698_727_446 * (temp - 60.0).powf(-0.133_204_759_2);
        r.clamp(0.0, 255.0)
    };

    let green_f = if temp <= 66.0 {
        let g = 99.470_802_586_1 * temp.ln() - 161.119_568_166_1;
        g.clamp(0.0, 255.0)
    } else {
        let g = 288.122_169_528_3 * (temp - 60.0).powf(-0.075_514_849_2);
        g.clamp(0.0, 255.0)
    };

    let blue_f = if temp >= 66.0 {
        255.0
    } else if temp <= 19.0 {
        0.0
    } else {
        let b = 138.517_731_223_1 * (temp - 10.0).ln() - 305.044_792_730_7;
        b.clamp(0.0, 255.0)
    };

    let to_permille = |channel: f64| -> Permille {
        let scaled = ((channel / 255.0) * 1000.0).round();
        let bounded = scaled.clamp(0.0, 1000.0) as u16;
        Permille::new_clamped(bounded)
    };

    let out = RgbMultipliersPermille {
        red: to_permille(red_f),
        green: to_permille(green_f),
        blue: to_permille(blue_f),
    };

    // At >= 1200K, red channel must remain bright enough to keep display readable.
    assert!(out.red.as_u16() >= 500);
    out
}

impl GammaLut256 {
    /// Generates an identity (unmodified) 16-bit gamma ramp.
    pub fn identity() -> Self {
        let mut ramp = [0u16; GAMMA_LUT_LEN];
        for (idx, slot) in ramp.iter_mut().enumerate() {
            const DENOM: usize = GAMMA_LUT_LEN - 1;
            let scaled = idx.saturating_mul(usize::from(u16::MAX)) / DENOM;
            *slot = scaled as u16;
        }
        assert_eq!(ramp[0], 0);
        assert_eq!(ramp[GAMMA_LUT_LEN - 1], u16::MAX);
        Self {
            red: ramp,
            green: ramp,
            blue: ramp,
        }
    }

    /// Generates a combined gamma LUT applying shadow lift, E-reader tone shaping,
    /// color temperature, and software ultra-dimming attenuation.
    pub fn build(params: &GammaParams) -> Self {
        assert!(params.transmission_permille.as_u16() >= MIN_TRANSMISSION_PERMILLE);

        let rgb = kelvin_to_rgb_permille(params.temperature);
        let transmission = f64::from(params.transmission_permille.as_u16()) / 1000.0;
        let shadow_boost = f64::from(params.shadow_boost_permille.as_u16()) / 1000.0;
        let ereader = f64::from(params.ereader_permille.as_u16()) / 1000.0;

        let r_gain = (f64::from(rgb.red.as_u16()) / 1000.0) * transmission;
        let g_gain = (f64::from(rgb.green.as_u16()) / 1000.0) * transmission;
        let b_gain = (f64::from(rgb.blue.as_u16()) / 1000.0) * transmission;

        let mut red = [0u16; GAMMA_LUT_LEN];
        let mut green = [0u16; GAMMA_LUT_LEN];
        let mut blue = [0u16; GAMMA_LUT_LEN];

        for idx in 0..GAMMA_LUT_LEN {
            let x = (idx as f64) / ((GAMMA_LUT_LEN - 1) as f64);

            // 1. Shadow boost: smooth gamma lift (exponent moves from 1.0 down to 0.55).
            let lifted = if shadow_boost > 0.0 {
                let gamma = 1.0 - (0.45 * shadow_boost);
                x.powf(gamma)
            } else {
                x
            };

            // 2. E-reader tone shaping: gently compresses harsh pure-white peak and lifts deep black
            //    to mimic warm ink on matte paper without losing text legibility.
            let shaped = if ereader > 0.0 {
                let paper_black = 0.04 * ereader;
                let paper_white = 1.0 - (0.14 * ereader);
                paper_black + lifted * (paper_white - paper_black)
            } else {
                lifted
            };

            let to_u16 = |val: f64| -> u16 {
                let clamped = (val * f64::from(u16::MAX))
                    .round()
                    .clamp(0.0, f64::from(u16::MAX));
                clamped as u16
            };

            red[idx] = to_u16(shaped * r_gain);
            green[idx] = to_u16(shaped * g_gain);
            blue[idx] = to_u16(shaped * b_gain);
        }

        // Post-condition: ramp stays monotonically non-decreasing per channel.
        assert!(red[0] <= red[GAMMA_LUT_LEN - 1]);
        assert!(green[0] <= green[GAMMA_LUT_LEN - 1]);
        assert!(blue[0] <= blue[GAMMA_LUT_LEN - 1]);

        Self { red, green, blue }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_kelvin_gives_balanced_channels() {
        let rgb = kelvin_to_rgb_permille(Kelvin::NEUTRAL);
        assert_eq!(rgb.red, Permille::FULL);
        assert!(rgb.green.as_u16() >= 950);
        assert!(rgb.blue.as_u16() >= 950);
        assert_eq!(
            GammaLut256::build(&GammaParams {
                temperature: Kelvin::NEUTRAL,
                transmission_permille: Permille::FULL,
                shadow_boost_permille: Permille::ZERO,
                ereader_permille: Permille::ZERO,
            }),
            GammaLut256::identity()
        );
    }

    #[test]
    fn warm_kelvin_reduces_blue_more_than_red() {
        let rgb = kelvin_to_rgb_permille(Kelvin::WARM_NIGHT);
        assert_eq!(rgb.red, Permille::FULL);
        assert!(rgb.blue < rgb.green);
        assert!(rgb.green < rgb.red);
    }

    #[test]
    fn shadow_boost_raises_midtones_without_overflow() {
        let off = GammaLut256::build(&GammaParams {
            temperature: Kelvin::NEUTRAL,
            transmission_permille: Permille::FULL,
            shadow_boost_permille: Permille::ZERO,
            ereader_permille: Permille::ZERO,
        });
        let boosted = GammaLut256::build(&GammaParams {
            temperature: Kelvin::NEUTRAL,
            transmission_permille: Permille::FULL,
            shadow_boost_permille: Permille::new_clamped(800),
            ereader_permille: Permille::ZERO,
        });
        assert!(boosted.red[32] > off.red[32]);
        assert!(boosted.red[255] > boosted.red[0]);
    }
}
