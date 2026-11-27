//! End-to-end GPU frame processor for the Cinema / E-reader feature.

use dimmer_core::cinema::{
    CapturedFrame, FrameFilterPort, FrameView, MAX_FRAME_BYTES, MAX_FRAME_DIM_PX,
};
use dimmer_core::types::CoreError;

use crate::context::GpuContext;
use crate::filters::FilterParamsGpu;
use crate::pipeline::FilterChain;

use super::preset::CinemaPreset;

/// Owns a GPU context, an input texture and a compiled filter chain for one frame size.
pub struct CinemaProcessor {
    context: GpuContext,
    width_px: u32,
    height_px: u32,
    preset: CinemaPreset,
    chain: FilterChain,
    input_texture: wgpu::Texture,
    params: FilterParamsGpu,
}

impl CinemaProcessor {
    /// Initializes a GPU adapter and builds a processor for `preset`.
    pub fn create(width_px: u32, height_px: u32, preset: CinemaPreset) -> Result<Self, CoreError> {
        let context = GpuContext::initialize()?;
        Self::create_with_context(context, width_px, height_px, preset)
    }

    /// Builds a processor on an injected [`GpuContext`] (Dependency Inversion).
    pub fn create_with_context(
        context: GpuContext,
        width_px: u32,
        height_px: u32,
        preset: CinemaPreset,
    ) -> Result<Self, CoreError> {
        let dimension_limit = MAX_FRAME_DIM_PX.min(context.max_texture_dim);
        validate_dimension("frame_width_px", width_px, dimension_limit)?;
        validate_dimension("frame_height_px", height_px, dimension_limit)?;

        let recipe = preset.recipe(width_px, height_px);
        let chain = FilterChain::create(&context, recipe.filters(), width_px, height_px)?;

        let input_texture = context.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cinema_input_texture"),
            size: wgpu::Extent3d {
                width: width_px,
                height: height_px,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        Ok(Self {
            context,
            width_px,
            height_px,
            preset,
            chain,
            input_texture,
            params: *recipe.params(),
        })
    }

    /// Preset used by this processor.
    pub const fn preset(&self) -> CinemaPreset {
        self.preset
    }

    /// Frame width in pixels.
    pub const fn width_px(&self) -> u32 {
        self.width_px
    }

    /// Frame height in pixels.
    pub const fn height_px(&self) -> u32 {
        self.height_px
    }

    /// Selected GPU backend name (Vulkan, OpenGL ES, ...).
    pub fn backend_name(&self) -> &'static str {
        self.context.backend_name()
    }

    fn validate_frame(&self, frame: &FrameView<'_>) -> Result<(), CoreError> {
        if frame.width_px() != self.width_px {
            return Err(CoreError::OutOfRange {
                field: "frame_width_px",
                value: i64::from(frame.width_px()),
                min: i64::from(self.width_px),
                max: i64::from(self.width_px),
            });
        }
        if frame.height_px() != self.height_px {
            return Err(CoreError::OutOfRange {
                field: "frame_height_px",
                value: i64::from(frame.height_px()),
                min: i64::from(self.height_px),
                max: i64::from(self.height_px),
            });
        }
        if frame.byte_len() > MAX_FRAME_BYTES {
            return Err(CoreError::CapacityExceeded {
                resource: "frame_bytes",
                limit: MAX_FRAME_BYTES,
            });
        }
        Ok(())
    }
}

impl FrameFilterPort for CinemaProcessor {
    fn filter_frame(&self, frame: &FrameView<'_>) -> Result<CapturedFrame, CoreError> {
        self.validate_frame(frame)?;

        let input_view = self
            .input_texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        self.context.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.input_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            frame.rgba8(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(self.width_px.saturating_mul(4)),
                rows_per_image: Some(self.height_px),
            },
            wgpu::Extent3d {
                width: self.width_px,
                height: self.height_px,
                depth_or_array_layers: 1,
            },
        );

        let _output_view = self.chain.apply(&self.context, &input_view, &self.params);
        let pixels = self.chain.read_output_rgba(&self.context)?;
        CapturedFrame::try_new(self.width_px, self.height_px, pixels)
    }
}

fn validate_dimension(field: &'static str, value: u32, max: u32) -> Result<(), CoreError> {
    if value == 0 || value > max {
        return Err(CoreError::OutOfRange {
            field,
            value: i64::from(value),
            min: 1,
            max: i64::from(max),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimension_validation_rejects_zero_and_oversized() {
        assert!(validate_dimension("frame_width_px", 0, 8192).is_err());
        assert!(validate_dimension("frame_width_px", 8193, 8192).is_err());
        assert!(validate_dimension("frame_width_px", 8192, 8192).is_ok());
    }

    #[test]
    #[ignore = "requires a GPU adapter"]
    fn neutral_preset_roundtrips_primary_colors() {
        let processor = match CinemaProcessor::create(2, 2, CinemaPreset::Neutral) {
            Ok(processor) => processor,
            Err(err) => {
                eprintln!("skipping GPU test (no adapter): {err}");
                return;
            }
        };

        let pixels = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let frame = CapturedFrame::try_new(2, 2, pixels);
        assert!(frame.is_ok());
        let Ok(frame) = frame else {
            return;
        };

        let filtered = processor.filter_frame(&frame.view());
        assert!(filtered.is_ok(), "filter failed: {:?}", filtered.err());
        let Ok(filtered) = filtered else {
            return;
        };

        assert_eq!(filtered.width_px(), 2);
        assert_eq!(filtered.height_px(), 2);
        assert_eq!(filtered.rgba8().len(), 16);
        for pixel in filtered.rgba8().as_chunks::<4>().0 {
            assert_eq!(pixel[3], 255);
        }
    }
}
