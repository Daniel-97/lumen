//! Cinema presets and their bounded GPU filter recipes.

use dimmer_core::types::VisualPreset;

use crate::filters::{FilterKind, FilterParamsGpu, MAX_FILTER_CHAIN_LEN};

/// Visual presets exposed by the Cinema / E-reader window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CinemaPreset {
    /// Passthrough color adjustment at neutral settings.
    Neutral,
    /// Warm, slightly dimmed reading mode for night use.
    NightReading,
    /// Aggressive software dimming for dark rooms.
    UltraDark,
    /// Warm paper-like E-reader rendering.
    EReader,
    /// Lifts dark shadows in video content.
    ShadowBoost,
    /// Luminance inversion that preserves photo hue.
    SmartInvert,
    /// CRT scanlines, phosphor glow and barrel distortion.
    Crt,
    /// Ordered Bayer dithering to 1-bit black and white.
    OneBit,
    /// Comic ink edges with posterized colors.
    Comic,
}

impl CinemaPreset {
    /// Every preset, in stable CLI order.
    pub const ALL: [Self; 9] = [
        Self::Neutral,
        Self::NightReading,
        Self::UltraDark,
        Self::EReader,
        Self::ShadowBoost,
        Self::SmartInvert,
        Self::Crt,
        Self::OneBit,
        Self::Comic,
    ];

    /// Stable lowercase CLI name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::NightReading => "night",
            Self::UltraDark => "ultradark",
            Self::EReader => "ereader",
            Self::ShadowBoost => "shadow",
            Self::SmartInvert => "invert",
            Self::Crt => "crt",
            Self::OneBit => "onebit",
            Self::Comic => "comic",
        }
    }

    /// Parses a stable lowercase CLI name.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "neutral" => Some(Self::Neutral),
            "night" => Some(Self::NightReading),
            "ultradark" => Some(Self::UltraDark),
            "ereader" => Some(Self::EReader),
            "shadow" => Some(Self::ShadowBoost),
            "invert" => Some(Self::SmartInvert),
            "crt" => Some(Self::Crt),
            "onebit" => Some(Self::OneBit),
            "comic" => Some(Self::Comic),
            _ => None,
        }
    }

    /// Maps a core domain preset onto its Cinema equivalent.
    pub const fn from_visual_preset(preset: VisualPreset) -> Self {
        match preset {
            VisualPreset::Neutral => Self::Neutral,
            VisualPreset::NightReading => Self::NightReading,
            VisualPreset::UltraDark => Self::UltraDark,
            VisualPreset::EReader => Self::EReader,
            VisualPreset::ShadowBoost => Self::ShadowBoost,
        }
    }

    /// Builds the bounded filter recipe for a `width_px` x `height_px` frame.
    pub fn recipe(self, width_px: u32, height_px: u32) -> FilterRecipe {
        let mut params = FilterParamsGpu::neutral(width_px, height_px);

        let kind = match self {
            Self::Neutral => FilterKind::ColorAdjust,
            Self::NightReading => {
                params.brightness = 0.82;
                params.temperature_shift = 0.55;
                params.saturation = 0.90;
                FilterKind::ColorAdjust
            }
            Self::UltraDark => {
                params.brightness = 0.18;
                FilterKind::ColorAdjust
            }
            Self::EReader => {
                params.ereader = 1.0;
                FilterKind::EReader
            }
            Self::ShadowBoost => {
                params.shadow_boost = 1.0;
                FilterKind::ShadowBoost
            }
            Self::SmartInvert => {
                params.smart_invert = 1.0;
                FilterKind::SmartInvert
            }
            Self::Crt => {
                params.crt_intensity = 1.0;
                FilterKind::Crt
            }
            Self::OneBit => {
                params.onebit_threshold = 1.0;
                FilterKind::OneBit
            }
            Self::Comic => {
                params.comic_intensity = 1.0;
                FilterKind::Comic
            }
        };

        FilterRecipe::single(kind, params)
    }
}

impl From<VisualPreset> for CinemaPreset {
    fn from(preset: VisualPreset) -> Self {
        Self::from_visual_preset(preset)
    }
}

/// Fixed-capacity filter chain plus its uniform parameters.
#[derive(Debug, Clone, Copy)]
pub struct FilterRecipe {
    kinds: [FilterKind; MAX_FILTER_CHAIN_LEN],
    len: usize,
    params: FilterParamsGpu,
}

impl FilterRecipe {
    /// Builds a single-stage recipe.
    pub fn single(kind: FilterKind, params: FilterParamsGpu) -> Self {
        let mut kinds = [FilterKind::ColorAdjust; MAX_FILTER_CHAIN_LEN];
        kinds[0] = kind;
        Self {
            kinds,
            len: 1,
            params,
        }
    }

    /// Active stages in application order.
    pub fn filters(&self) -> &[FilterKind] {
        &self.kinds[..self.len]
    }

    /// Shared uniform parameters for every stage.
    pub const fn params(&self) -> &FilterParamsGpu {
        &self.params
    }

    /// Number of active stages.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns true when the recipe has no stages (never for built-in presets).
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(left: f32, right: f32) -> bool {
        (left - right).abs() < 0.001
    }

    #[test]
    fn preset_names_roundtrip() {
        for preset in CinemaPreset::ALL {
            assert_eq!(CinemaPreset::from_name(preset.name()), Some(preset));
        }
        assert_eq!(CinemaPreset::from_name("nope"), None);
    }

    #[test]
    fn every_preset_builds_a_bounded_recipe() {
        for preset in CinemaPreset::ALL {
            let recipe = preset.recipe(1920, 1080);
            assert!(!recipe.is_empty());
            assert_eq!(recipe.len(), 1);
            assert!(recipe.len() <= MAX_FILTER_CHAIN_LEN);
            assert_eq!(recipe.params().resolution, [1920.0, 1080.0]);
        }
    }

    #[test]
    fn neutral_preset_stays_neutral() {
        let recipe = CinemaPreset::Neutral.recipe(800, 600);
        let params = recipe.params();
        assert_eq!(recipe.filters(), &[FilterKind::ColorAdjust]);
        assert!(approx_eq(params.brightness, 1.0));
        assert!(approx_eq(params.temperature_shift, 0.0));
        assert!(approx_eq(params.saturation, 1.0));
        assert!(approx_eq(params.contrast, 1.0));
    }

    #[test]
    fn filter_presets_enable_their_own_stage() {
        let cases = [
            (CinemaPreset::EReader, FilterKind::EReader),
            (CinemaPreset::ShadowBoost, FilterKind::ShadowBoost),
            (CinemaPreset::SmartInvert, FilterKind::SmartInvert),
            (CinemaPreset::Crt, FilterKind::Crt),
            (CinemaPreset::OneBit, FilterKind::OneBit),
            (CinemaPreset::Comic, FilterKind::Comic),
        ];
        for (preset, kind) in cases {
            assert_eq!(preset.recipe(2, 2).filters(), &[kind]);
        }
    }

    #[test]
    fn domain_presets_map_one_to_one() {
        assert_eq!(
            CinemaPreset::from_visual_preset(VisualPreset::Neutral),
            CinemaPreset::Neutral
        );
        assert_eq!(
            CinemaPreset::from_visual_preset(VisualPreset::NightReading),
            CinemaPreset::NightReading
        );
        assert_eq!(
            CinemaPreset::from_visual_preset(VisualPreset::UltraDark),
            CinemaPreset::UltraDark
        );
        assert_eq!(
            CinemaPreset::from_visual_preset(VisualPreset::EReader),
            CinemaPreset::EReader
        );
        assert_eq!(
            CinemaPreset::from_visual_preset(VisualPreset::ShadowBoost),
            CinemaPreset::ShadowBoost
        );
    }
}
