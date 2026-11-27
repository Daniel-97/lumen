//! Compile-time embedded WGSL shader sources.
//!
//! Each filter lives in its own `.wgsl` file. Adding or removing a filter means
//! adding/removing the file and one [`crate::filters::FilterSpec`] entry.

/// Common vertex shader: fullscreen triangle (no vertex buffer needed).
pub const FULLSCREEN_VERT: &str = include_str!("fullscreen.wgsl");

/// Shared uniform layout read by every filter.
pub const FILTER_UNIFORMS_STRUCT: &str = include_str!("uniforms.wgsl");

/// Brightness / temperature / saturation / contrast filter.
pub const COLOR_ADJUST_FRAG: &str = include_str!("color_adjust.wgsl");

/// Warm paper-like E-reader filter.
pub const EREADER_FRAG: &str = include_str!("ereader.wgsl");

/// Shadow-lifting gamma filter.
pub const SHADOW_BOOST_FRAG: &str = include_str!("shadow_boost.wgsl");

/// Luminance inversion preserving photo hue.
pub const SMART_INVERT_FRAG: &str = include_str!("smart_invert.wgsl");

/// CRT scanlines, phosphor glow and barrel distortion.
pub const CRT_FRAG: &str = include_str!("crt.wgsl");

/// Ordered Bayer dithering to 1-bit black and white.
pub const ONEBIT_FRAG: &str = include_str!("onebit.wgsl");

/// Comic ink edges with posterized colors.
pub const COMIC_FRAG: &str = include_str!("comic.wgsl");

/// Returns a combined WGSL module for a specific filter, including vertex shader,
/// uniform struct, and the requested fragment shader.
pub fn build_shader_module(filter_frag: &str) -> String {
    let mut module = String::with_capacity(
        FULLSCREEN_VERT
            .len()
            .saturating_add(FILTER_UNIFORMS_STRUCT.len())
            .saturating_add(filter_frag.len())
            .saturating_add(32),
    );
    module.push_str(FILTER_UNIFORMS_STRUCT);
    module.push_str(FULLSCREEN_VERT);
    module.push_str(filter_frag);
    module
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::FILTER_SPECS;

    #[test]
    fn every_filter_module_parses_as_valid_wgsl() {
        for spec in FILTER_SPECS {
            let source = build_shader_module(spec.fragment);
            let parsed = naga::front::wgsl::parse_str(&source);
            assert!(
                parsed.is_ok(),
                "{} is not valid WGSL: {:?}",
                spec.entry_point,
                parsed.err()
            );
        }
    }

    #[test]
    fn every_filter_module_exposes_its_fragment_entry_point() {
        for spec in FILTER_SPECS {
            let source = build_shader_module(spec.fragment);
            let parsed = naga::front::wgsl::parse_str(&source);
            assert!(parsed.is_ok(), "{} failed to parse", spec.entry_point);

            if let Ok(module) = parsed {
                let has_entry = module
                    .entry_points
                    .iter()
                    .any(|entry| entry.name == spec.entry_point);
                assert!(
                    has_entry,
                    "missing entry point {} for {}",
                    spec.entry_point, spec.name
                );
            }
        }
    }
}
