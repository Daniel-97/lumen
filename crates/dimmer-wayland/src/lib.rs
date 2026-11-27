//! Pure-Rust Wayland wire client implementing `wlr-gamma-control-unstable-v1`
//! and `zwlr_layer_shell_v1` without C `libwayland` build dependencies.

pub mod capture;
pub mod client;
pub mod gamma;
pub mod overlay;
pub mod toplevel;
pub mod wire;

pub use capture::{ext_image_copy, ext_toplevel, screencopy, toplevel_export};
