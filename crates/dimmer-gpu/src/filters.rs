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

/// Metadata for one filter implementation.
#[derive(Debug, Clone, Copy)]
pub struct FilterSpec {
    /// Filter variant.
    pub kind: FilterKind,
    /// Stable lowercase name.
    pub name: &'static str,
    /// WGSL fragment shader source.
    pub fragment: &'static str,
    /// WGSL fragment entry point.
    pub entry_point: &'static str,
}

/// Registry of every implemented filter.
///
/// To add a filter: add a [`FilterKind`] variant, a `.wgsl` file in
/// `src/shaders/`, one entry here, and (optionally) a preset in
/// `cinema::preset`. To remove one, remove those items.
pub const FILTER_SPECS: &[FilterSpec] = &[
    FilterSpec {
        kind: FilterKind::ColorAdjust,
        name: "color_adjust",
        fragment: crate::shaders::COLOR_ADJUST_FRAG,
        entry_point: "fs_color_adjust",
    },
    FilterSpec {
        kind: FilterKind::EReader,
        name: "ereader",
        fragment: crate::shaders::EREADER_FRAG,
        entry_point: "fs_ereader",
    },
    FilterSpec {
        kind: FilterKind::ShadowBoost,
        name: "shadow_boost",
        fragment: crate::shaders::SHADOW_BOOST_FRAG,
        entry_point: "fs_shadow_boost",
    },
    FilterSpec {
        kind: FilterKind::SmartInvert,
        name: "smart_invert",
        fragment: crate::shaders::SMART_INVERT_FRAG,
        entry_point: "fs_smart_invert",
    },
    FilterSpec {
        kind: FilterKind::Crt,
        name: "crt",
        fragment: crate::shaders::CRT_FRAG,
        entry_point: "fs_crt",
    },
    FilterSpec {
        kind: FilterKind::OneBit,
        name: "onebit",
        fragment: crate::shaders::ONEBIT_FRAG,
        entry_point: "fs_onebit",
    },
    FilterSpec {
        kind: FilterKind::Comic,
        name: "comic",
        fragment: crate::shaders::COMIC_FRAG,
        entry_point: "fs_comic",
    },
];

impl FilterKind {
    /// Iterates every filter registered in [`FILTER_SPECS`].
    pub fn all() -> impl Iterator<Item = Self> {
        FILTER_SPECS.iter().map(|spec| spec.kind)
    }

    /// Returns the registry entry for this filter.
    pub fn spec(self) -> &'static FilterSpec {
        if let Some(spec) = FILTER_SPECS.iter().find(|spec| spec.kind == self) {
            return spec;
        }
        debug_assert!(false, "filter kind missing from FILTER_SPECS");
        &FILTER_SPECS[0]
    }

    /// Stable lowercase filter name.
    pub fn name(self) -> &'static str {
        self.spec().name
    }

    /// Returns the WGSL fragment shader source for this filter.
    pub fn frag_source(self) -> &'static str {
        self.spec().fragment
    }

    /// Returns the fragment entry point function name for this filter.
    pub fn entry_point(self) -> &'static str {
        self.spec().entry_point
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

    #[test]
    fn filter_registry_is_consistent() {
        let mut names = Vec::new();
        for spec in FILTER_SPECS {
            assert!(!spec.name.is_empty());
            assert!(!spec.fragment.is_empty());
            assert!(!spec.entry_point.is_empty());
            assert!(!names.contains(&spec.name), "duplicate filter name: {}", spec.name);
            names.push(spec.name);
            assert_eq!(spec.kind.spec().name, spec.name);
            assert_eq!(spec.kind.frag_source(), spec.fragment);
            assert_eq!(spec.kind.entry_point(), spec.entry_point);
        }
        assert_eq!(FilterKind::all().count(), FILTER_SPECS.len());
    }
}
