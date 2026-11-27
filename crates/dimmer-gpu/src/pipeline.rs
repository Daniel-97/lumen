//! Composable fullscreen post-processing render pipeline.

use dimmer_core::types::CoreError;

use crate::context::GpuContext;
use crate::filters::{FilterKind, FilterParamsGpu};
use crate::shaders::build_shader_module;

/// A compiled GPU render pipeline for a single visual filter.
pub struct FilterPipeline {
    /// Which filter this pipeline implements.
    pub kind: FilterKind,
    render_pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniform_buffer: wgpu::Buffer,
    sampler: wgpu::Sampler,
}

impl FilterPipeline {
    /// Compiles a render pipeline for the specified filter on the given GPU context.
    pub fn create(ctx: &GpuContext, kind: FilterKind) -> Result<Self, CoreError> {
        let wgsl_source = build_shader_module(kind.frag_source());
        let shader = ctx
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(kind.entry_point()),
                source: wgpu::ShaderSource::Wgsl(wgsl_source.into()),
            });

        let bind_group_layout =
            ctx.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("filter_bind_group_layout"),
                    entries: &[
                        // @binding(0): input texture
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                            count: None,
                        },
                        // @binding(1): sampler
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                        // @binding(2): uniform buffer
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                    ],
                });

        let pipeline_layout =
            ctx.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("filter_pipeline_layout"),
                    bind_group_layouts: &[&bind_group_layout],
                    push_constant_ranges: &[],
                });

        let render_pipeline =
            ctx.device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(kind.entry_point()),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        buffers: &[],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(kind.entry_point()),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: wgpu::TextureFormat::Rgba8UnormSrgb,
                            blend: Some(wgpu::BlendState::REPLACE),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    }),
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        ..Default::default()
                    },
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview: None,
                    cache: None,
                });

        let uniform_buffer = ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("filter_params_uniform"),
            size: std::mem::size_of::<FilterParamsGpu>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let sampler = ctx.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("filter_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Ok(Self {
            kind,
            render_pipeline,
            bind_group_layout,
            uniform_buffer,
            sampler,
        })
    }

    /// Renders the filter: reads from `input_view`, writes to `output_view`.
    pub fn render(
        &self,
        ctx: &GpuContext,
        input_view: &wgpu::TextureView,
        output_view: &wgpu::TextureView,
        params: &FilterParamsGpu,
    ) {
        ctx.queue
            .write_buffer(&self.uniform_buffer, 0, params.as_bytes());

        let bind_group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("filter_bind_group"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(input_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.uniform_buffer.as_entire_binding(),
                },
            ],
        });

        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("filter_encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("filter_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            pass.set_pipeline(&self.render_pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1); // Fullscreen triangle
        }

        ctx.queue.submit(std::iter::once(encoder.finish()));
    }
}

/// A chain of filters applied sequentially with ping-pong textures.
pub struct FilterChain {
    pipelines: Vec<FilterPipeline>,
    ping: wgpu::Texture,
    pong: wgpu::Texture,
    width: u32,
    height: u32,
}

impl FilterChain {
    /// Creates a chain of filters with intermediate ping-pong textures at `width x height`.
    pub fn create(
        ctx: &GpuContext,
        filters: &[FilterKind],
        width: u32,
        height: u32,
    ) -> Result<Self, CoreError> {
        if filters.is_empty() {
            return Err(CoreError::Unsupported {
                capability: "empty_filter_chain",
            });
        }
        if filters.len() > crate::filters::MAX_FILTER_CHAIN_LEN {
            return Err(CoreError::CapacityExceeded {
                resource: "filter_chain",
                limit: crate::filters::MAX_FILTER_CHAIN_LEN,
            });
        }
        validate_dimension("filter_width_px", width, ctx.max_texture_dim)?;
        validate_dimension("filter_height_px", height, ctx.max_texture_dim)?;

        let mut pipelines = Vec::with_capacity(filters.len());
        for kind in filters {
            pipelines.push(FilterPipeline::create(ctx, *kind)?);
        }

        let make_tex = |label| {
            ctx.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };

        let ping = make_tex("filter_chain_ping");
        let pong = make_tex("filter_chain_pong");

        Ok(Self {
            pipelines,
            ping,
            pong,
            width,
            height,
        })
    }

    /// Returns `(width, height)` of the intermediate textures.
    pub const fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Applies all filters in sequence: source → [filter₀ → filter₁ → …] → final output view.
    ///
    /// `source_view` is the initial input texture. The final result is in the last
    /// ping or pong texture and its view is returned for readback or presentation.
    pub fn apply(
        &self,
        ctx: &GpuContext,
        source_view: &wgpu::TextureView,
        params: &FilterParamsGpu,
    ) -> wgpu::TextureView {
        let ping_view = self
            .ping
            .create_view(&wgpu::TextureViewDescriptor::default());
        let pong_view = self
            .pong
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut current_input = source_view;
        for (idx, pipeline) in self.pipelines.iter().enumerate() {
            let is_even = idx % 2 == 0;
            let output = if is_even { &ping_view } else { &pong_view };
            pipeline.render(ctx, current_input, output, params);
            current_input = output;
        }

        // Return a view of whichever texture has the final result.
        let final_is_ping = self.pipelines.len() % 2 == 1;
        if final_is_ping {
            self.ping
                .create_view(&wgpu::TextureViewDescriptor::default())
        } else {
            self.pong
                .create_view(&wgpu::TextureViewDescriptor::default())
        }
    }

    /// Reads the final output texture back to CPU as RGBA8 bytes.
    pub fn read_output_rgba(
        &self,
        ctx: &GpuContext,
    ) -> Result<Vec<u8>, CoreError> {
        let final_is_ping = self.pipelines.len() % 2 == 1;
        let source_tex = if final_is_ping { &self.ping } else { &self.pong };

        let bytes_per_row = align_to(self.width.saturating_mul(4), 256);
        let buf_size = u64::from(bytes_per_row).saturating_mul(u64::from(self.height));

        let staging = ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("filter_readback"),
            size: buf_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("readback_encoder"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: source_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(self.height),
                },
            },
            wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
        );
        ctx.queue.submit(std::iter::once(encoder.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        ctx.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|_| CoreError::BackendFailure {
                backend: "wgpu",
                detail: "readback channel closed".to_owned(),
            })?
            .map_err(|err| CoreError::BackendFailure {
                backend: "wgpu",
                detail: format!("buffer map failed: {err}"),
            })?;

        let mapped = slice.get_mapped_range();
        let row_pitch = self.width.saturating_mul(4) as usize;
        let aligned_pitch = bytes_per_row as usize;
        let mut pixels = Vec::with_capacity(row_pitch.saturating_mul(self.height as usize));
        for y in 0..self.height as usize {
            let start = y.saturating_mul(aligned_pitch);
            let end = start.saturating_add(row_pitch);
            pixels.extend_from_slice(&mapped[start..end]);
        }
        drop(mapped);
        staging.unmap();

        Ok(pixels)
    }
}

/// Aligns `value` up to the next multiple of `alignment`.
fn align_to(value: u32, alignment: u32) -> u32 {
    let mask = alignment.saturating_sub(1);
    (value.saturating_add(mask)) & !mask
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
    fn align_to_256_works() {
        assert_eq!(align_to(100, 256), 256);
        assert_eq!(align_to(256, 256), 256);
        assert_eq!(align_to(257, 256), 512);
        assert_eq!(align_to(0, 256), 0);
    }
}
