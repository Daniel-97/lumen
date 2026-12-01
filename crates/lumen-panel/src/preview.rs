//! Approximate thumbnail colors for saved presets.
//!
//! The panel cannot run the compositor shader on a thumbnail, so this mirrors
//! the `custom` shader on the neutral page, ink and link colours. It is a
//! preview, not a pixel-accurate render.

use lumen_linux::hyprland::FilterParams;

/// RGB preview colours for one preset thumbnail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewColors {
    /// Page background.
    pub page: [u8; 3],
    /// Body ink.
    pub ink: [u8; 3],
    /// Link colour.
    pub link: [u8; 3],
}

const PAGE: [u8; 3] = [0xf4, 0xf1, 0xea];
const INK: [u8; 3] = [0x2b, 0x2b, 0x2b];
const LINK: [u8; 3] = [0x3b, 0x6f, 0xd1];

/// Preview colours for `params`, using the same order as the custom shader:
/// brightness, contrast, temperature, saturation.
pub fn colors(params: FilterParams) -> PreviewColors {
    PreviewColors {
        page: transform(PAGE, params),
        ink: transform(INK, params),
        link: transform(LINK, params),
    }
}

fn transform(base: [u8; 3], params: FilterParams) -> [u8; 3] {
    let mut color = base.map(|channel| f32::from(channel) / 255.0);

    for channel in &mut color {
        *channel = (*channel * params.brightness - 0.5) * params.contrast + 0.5;
    }

    let temperature = params.temperature.clamp(-1.0, 1.0);
    let warm = temperature.max(0.0);
    let cool = (-temperature).max(0.0);
    for (index, channel) in color.iter_mut().enumerate() {
        let warm_multiplier = 1.0 + (WARM[index] - 1.0) * warm;
        let cool_multiplier = 1.0 + (COOL[index] - 1.0) * cool;
        *channel *= warm_multiplier * cool_multiplier;
    }

    let luma = 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2];
    color.map(|channel| {
        let mixed = luma + (channel - luma) * params.saturation;
        (mixed.clamp(0.0, 1.0) * 255.0).round() as u8
    })
}

const WARM: [f32; 3] = [1.0, 0.82, 0.62];
const COOL: [f32; 3] = [0.72, 0.86, 1.0];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_parameters_keep_the_base_palette() {
        let colors = colors(FilterParams::NEUTRAL);
        assert_eq!(colors.page, PAGE);
        assert_eq!(colors.ink, INK);
        assert_eq!(colors.link, LINK);
    }

    #[test]
    fn brightness_darkens_and_temperature_warms() {
        let neutral = colors(FilterParams::NEUTRAL);
        let dark = colors(FilterParams {
            brightness: 0.5,
            ..FilterParams::NEUTRAL
        });
        assert!(dark.page[0] < neutral.page[0]);
        assert!(dark.ink[0] < neutral.ink[0]);

        let warm = colors(FilterParams {
            temperature: 0.5,
            ..FilterParams::NEUTRAL
        });
        assert!(warm.page[0] >= neutral.page[0]);
        assert!(warm.page[2] < neutral.page[2]);
    }

    #[test]
    fn zero_saturation_produces_grey() {
        let grey = colors(FilterParams {
            saturation: 0.0,
            ..FilterParams::NEUTRAL
        });
        assert_eq!(grey.page[0], grey.page[1]);
        assert_eq!(grey.page[1], grey.page[2]);
        assert_eq!(grey.ink[0], grey.ink[1]);
        assert_eq!(grey.ink[1], grey.ink[2]);
    }
}
