//! Cinema / E-reader GPU feature: presets and frame processing.

mod preset;
mod processor;

pub use preset::{CinemaPreset, FilterRecipe};
pub use processor::CinemaProcessor;
