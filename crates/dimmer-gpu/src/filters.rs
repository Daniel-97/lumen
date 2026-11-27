//! Named visual filter descriptors and their parameter mappings.

use dimmer_core::types::Permille;

/// Maximum number of composable filter stages in a single pipeline pass.
pub const MAX_FILTER_CHAIN_LEN: usize = 8;

/// Identifies a visual filter by name (maps 1:1 to a fragment shader entry point).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilterKind {
    /// Base brightness/temperature/saturation/contrast adjustment.
    ColorAdjust,
    /// Paper-like warm matte tone mapping.
    EReader,
    /// Dark shadow lifting via gamma curve.
    ShadowBoost,
    /// Luminance-only inversion preserving photo hue.
    SmartInvert,
    /// CRT TV scanlines, barrel distortion, phosphor glow.
    Crt,
    /// Ordered Bayer dithering to 1-bit black/white.
    OneBit,
    /// Sobel edge ink + posterized color quantization.
    Comic,
}

impl FilterKind {
    /// Returns the WGSL fragment shader source for this filter.
    pub const fn frag_source(self) -> &'static str {
        match self {
            Self::ColorAdjust => crate::shaders::COLOR_ADJUST_FRAG,
            Self::EReader => crate::shaders::EREADER_FRAG,
            Self::ShadowBoost => crate::shaders::SHADOW_BOOST_FRAG,
            Self::SmartInvert => crate::shaders::SMART_INVERT_FRAG,
            Self::Crt => crate::shaders::CRT_FRAG,
            Self::OneBit => crate::shaders::ONEBIT_FRAG,
            Self::Comic => crate::shaders::COMIC_FRAG,
        }
    }

    /// Returns the fragment entry point function name for this filter.
    pub const fn entry_point(self) -> &'static str {
        match self {
            Self::ColorAdjust => "fs_color_adjust",
            Self::EReader => "fs_ereader",
            Self::ShadowBoost => "fs_shadow_boost",
            Self::SmartInvert => "fs_smart_invert",
            Self::Crt => "fs_crt",
            Self::OneBit => "fs_onebit",
            Self::Comic => "fs_comic",
        }
    }
}

/// GPU-uploadable uniform buffer matching the WGSL `FilterParams` struct (64 bytes, 16-aligned).
#[repr(C, align(16))]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FilterParamsGpu {
    /// Brightness multiplier (`0.0` = black, `1.0` = neutral).
    pub brightness: f32,
    /// Temperature shift (`-1.0` = cool, `0.0` = neutral, `1.0` = warm).
    pub temperature_shift: f32,
    /// Saturation (`0.0` = grayscale, `1.0` = neutral).
    pub saturation: f32,
    /// Contrast pivot at 0.5 (`1.0` = neutral).
    pub contrast: f32,

    /// Shadow boost intensity `[0.0, 1.0]`.
    pub shadow_boost: f32,
    /// E-reader paper intensity `[0.0, 1.0]`.
    pub ereader: f32,
    /// Smart invert intensity `[0.0, 1.0]`.
    pub smart_invert: f32,
    /// Padding.
    pub _pad0: f32,

    /// CRT effect intensity `[0.0, 1.0]`.
    pub crt_intensity: f32,
    /// 1-bit dither threshold (`0.0` = off, `0.5`..`1.5` typical).
    pub onebit_threshold: f32,
    /// Comic/posterize intensity `[0.0, 1.0]`.
    pub comic_intensity: f32,
    /// Padding.
    pub _pad1: f32,

    /// Output resolution `(width, height)` in pixels.
    pub resolution: [f32; 2],
    /// Monotonic time in seconds.
    pub time: f32,
    /// Padding.
    pub _pad2: f32,
}

impl Default for FilterParamsGpu {
    fn default() -> Self {
        Self {
            brightness: 1.0,
            temperature_shift: 0.0,
            saturation: 1.0,
            contrast: 1.0,
            shadow_boost: 0.0,
            ereader: 0.0,
            smart_invert: 0.0,
            _pad0: 0.0,
            crt_intensity: 0.0,
            onebit_threshold: 0.0,
            comic_intensity: 0.0,
            _pad1: 0.0,
            resolution: [1920.0, 1080.0],
            time: 0.0,
            _pad2: 0.0,
        }
    }
}

impl FilterParamsGpu {
    /// Constructs neutral (passthrough) parameters for a given resolution.
    pub const fn neutral(width: u32, height: u32) -> Self {
        Self {
            brightness: 1.0,
            temperature_shift: 0.0,
            saturation: 1.0,
            contrast: 1.0,
            shadow_boost: 0.0,
            ereader: 0.0,
            smart_invert: 0.0,
            _pad0: 0.0,
            crt_intensity: 0.0,
            onebit_threshold: 0.0,
            comic_intensity: 0.0,
            _pad1: 0.0,
            resolution: [width as f32, height as f32],
            time: 0.0,
            _pad2: 0.0,
        }
    }

    /// Converts a `Permille` intensity to a `[0.0, 1.0]` float.
    pub fn from_permille(p: Permille) -> f32 {
        f32::from(p.as_u16()) / 1000.0
    }

    /// Returns this struct as raw bytes suitable for `wgpu::Queue::write_buffer`.
    pub fn as_bytes(&self) -> &[u8] {
        bytemuck::bytes_of(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_params_gpu_is_64_bytes_aligned() {
        assert_eq!(std::mem::size_of::<FilterParamsGpu>(), 64);
        assert_eq!(std::mem::align_of::<FilterParamsGpu>(), 16);
    }

    #[test]
    fn neutral_params_pass_through() {
        let p = FilterParamsGpu::neutral(1920, 1080);
        assert_eq!(p.brightness, 1.0);
        assert_eq!(p.shadow_boost, 0.0);
        assert_eq!(p.ereader, 0.0);
        assert_eq!(p.crt_intensity, 0.0);
    }
}
