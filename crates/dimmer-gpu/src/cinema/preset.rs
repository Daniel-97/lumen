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

/// Metadata for one Cinema preset.
#[derive(Debug, Clone, Copy)]
pub struct PresetSpec {
    /// Preset variant.
    pub preset: CinemaPreset,
    /// Stable lowercase CLI name.
    pub name: &'static str,
    /// Filter applied by this preset.
    pub filter: FilterKind,
    /// Uniform parameter builder.
    pub params: fn(u32, u32) -> FilterParamsGpu,
}

/// Registry of every Cinema preset.
///
/// To add a preset: add a [`CinemaPreset`] variant and one entry here. To remove
/// one, remove those items. The CLI discovers names through [`CinemaPreset::all`].
pub const PRESET_SPECS: &[PresetSpec] = &[
    PresetSpec {
        preset: CinemaPreset::Neutral,
        name: "neutral",
        filter: FilterKind::ColorAdjust,
        params: neutral_params,
    },
    PresetSpec {
        preset: CinemaPreset::NightReading,
        name: "night",
        filter: FilterKind::ColorAdjust,
        params: night_params,
    },
    PresetSpec {
        preset: CinemaPreset::UltraDark,
        name: "ultradark",
        filter: FilterKind::ColorAdjust,
        params: ultradark_params,
    },
    PresetSpec {
        preset: CinemaPreset::EReader,
        name: "ereader",
        filter: FilterKind::EReader,
        params: ereader_params,
    },
    PresetSpec {
        preset: CinemaPreset::ShadowBoost,
        name: "shadow",
        filter: FilterKind::ShadowBoost,
        params: shadow_params,
    },
    PresetSpec {
        preset: CinemaPreset::SmartInvert,
        name: "invert",
        filter: FilterKind::SmartInvert,
        params: invert_params,
    },
    PresetSpec {
        preset: CinemaPreset::Crt,
        name: "crt",
        filter: FilterKind::Crt,
        params: crt_params,
    },
    PresetSpec {
        preset: CinemaPreset::OneBit,
        name: "onebit",
        filter: FilterKind::OneBit,
        params: onebit_params,
    },
    PresetSpec {
        preset: CinemaPreset::Comic,
        name: "comic",
        filter: FilterKind::Comic,
        params: comic_params,
    },
];

fn neutral_params(width_px: u32, height_px: u32) -> FilterParamsGpu {
    FilterParamsGpu::neutral(width_px, height_px)
}

fn night_params(width_px: u32, height_px: u32) -> FilterParamsGpu {
    let mut params = FilterParamsGpu::neutral(width_px, height_px);
    params.brightness = 0.82;
    params.temperature_shift = 0.55;
    params.saturation = 0.90;
    params
}

fn ultradark_params(width_px: u32, height_px: u32) -> FilterParamsGpu {
    let mut params = FilterParamsGpu::neutral(width_px, height_px);
    params.brightness = 0.18;
    params
}

fn ereader_params(width_px: u32, height_px: u32) -> FilterParamsGpu {
    let mut params = FilterParamsGpu::neutral(width_px, height_px);
    params.ereader = 1.0;
    params
}

fn shadow_params(width_px: u32, height_px: u32) -> FilterParamsGpu {
    let mut params = FilterParamsGpu::neutral(width_px, height_px);
    params.shadow_boost = 1.0;
    params
}

fn invert_params(width_px: u32, height_px: u32) -> FilterParamsGpu {
    let mut params = FilterParamsGpu::neutral(width_px, height_px);
    params.smart_invert = 1.0;
    params
}

fn crt_params(width_px: u32, height_px: u32) -> FilterParamsGpu {
    let mut params = FilterParamsGpu::neutral(width_px, height_px);
    params.crt_intensity = 1.0;
    params
}

fn onebit_params(width_px: u32, height_px: u32) -> FilterParamsGpu {
    let mut params = FilterParamsGpu::neutral(width_px, height_px);
    params.onebit_threshold = 1.0;
    params
}

fn comic_params(width_px: u32, height_px: u32) -> FilterParamsGpu {
    let mut params = FilterParamsGpu::neutral(width_px, height_px);
    params.comic_intensity = 1.0;
    params
}

impl CinemaPreset {
    /// Iterates every preset registered in [`PRESET_SPECS`].
    pub fn all() -> impl Iterator<Item = Self> {
        PRESET_SPECS.iter().map(|spec| spec.preset)
    }

    /// Returns the registry entry for this preset.
    pub fn spec(self) -> &'static PresetSpec {
        if let Some(spec) = PRESET_SPECS.iter().find(|spec| spec.preset == self) {
            return spec;
        }
        debug_assert!(false, "cinema preset missing from PRESET_SPECS");
        &PRESET_SPECS[0]
    }

    /// Stable lowercase CLI name.
    pub fn name(self) -> &'static str {
        self.spec().name
    }

    /// Parses a stable lowercase CLI name.
    pub fn from_name(name: &str) -> Option<Self> {
        PRESET_SPECS
            .iter()
            .find(|spec| spec.name == name)
            .map(|spec| spec.preset)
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
        let spec = self.spec();
        let params = (spec.params)(width_px, height_px);
        FilterRecipe::single(spec.filter, params)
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
        for preset in CinemaPreset::all() {
            assert_eq!(CinemaPreset::from_name(preset.name()), Some(preset));
        }
        assert_eq!(CinemaPreset::from_name("nope"), None);
    }

    #[test]
    fn every_preset_builds_a_bounded_recipe() {
        for preset in CinemaPreset::all() {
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
    fn preset_registry_is_consistent() {
        let mut names = Vec::new();
        for spec in PRESET_SPECS {
            assert!(!spec.name.is_empty());
            assert!(!names.contains(&spec.name), "duplicate preset name: {}", spec.name);
            names.push(spec.name);
            assert_eq!(spec.preset.name(), spec.name);
            assert!(!spec.preset.recipe(2, 2).is_empty());
        }
        assert_eq!(CinemaPreset::all().count(), PRESET_SPECS.len());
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
