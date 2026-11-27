//! GPU device/adapter initialization with automatic Vulkan → GLES3 fallback.

use dimmer_core::types::CoreError;

/// Maximum texture dimension supported by the pipeline guard.
pub const MAX_TEXTURE_DIM: u32 = 16384;

/// Wraps a `wgpu` device + queue initialized on the best available backend.
pub struct GpuContext {
    /// The GPU device handle.
    pub device: wgpu::Device,
    /// The command submission queue.
    pub queue: wgpu::Queue,
    /// Backend that was selected (Vulkan, GL, etc.).
    pub backend: wgpu::Backend,
    /// Maximum supported 2D texture dimension.
    pub max_texture_dim: u32,
}

impl GpuContext {
    /// Creates a GPU context preferring Vulkan, falling back to GLES3, then software.
    pub fn initialize() -> Result<Self, CoreError> {
        pollster::block_on(Self::initialize_async())
    }

    async fn initialize_async() -> Result<Self, CoreError> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
            ..Default::default()
        });

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: false,
                compatible_surface: None,
            })
            .await
            .ok_or(CoreError::Unsupported {
                capability: "gpu_adapter",
            })?;

        let backend = adapter.get_info().backend;

        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("dimmer-gpu"),
                    required_features: wgpu::Features::empty(),
                    required_limits: wgpu::Limits::downlevel_defaults(),
                    memory_hints: wgpu::MemoryHints::Performance,
                },
                None,
            )
            .await
            .map_err(|err| CoreError::BackendFailure {
                backend: "wgpu",
                detail: format!("failed to create device: {err}"),
            })?;

        // Use the limits actually granted to the device, not the adapter maxima.
        let max_texture_dim = device
            .limits()
            .max_texture_dimension_2d
            .min(MAX_TEXTURE_DIM);

        Ok(Self {
            device,
            queue,
            backend,
            max_texture_dim,
        })
    }

    /// Returns a human-readable description of the selected GPU backend.
    pub fn backend_name(&self) -> &'static str {
        match self.backend {
            wgpu::Backend::Vulkan => "Vulkan",
            wgpu::Backend::Gl => "OpenGL ES",
            wgpu::Backend::Metal => "Metal",
            wgpu::Backend::Dx12 => "DirectX 12",
            wgpu::Backend::BrowserWebGpu => "WebGPU",
            wgpu::Backend::Empty => "Empty/Software",
        }
    }
}
