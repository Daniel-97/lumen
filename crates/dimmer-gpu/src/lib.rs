//! Portable GPU shader engine for Dimmer Switch visual filters.
//!
//! Uses `wgpu` (Vulkan primary + OpenGL ES 3.0 fallback) to run composable
//! fullscreen post-processing shaders on any Linux GPU hardware.

pub mod cinema;
pub mod context;
pub mod filters;
pub mod pipeline;
pub mod shaders;
