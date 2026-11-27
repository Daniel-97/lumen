//! Pure-Rust Wayland wire client implementing `wlr-gamma-control-unstable-v1`
//! and `zwlr_layer_shell_v1` without C `libwayland` build dependencies.

pub mod client;
pub mod gamma;
pub mod overlay;
pub mod screencopy;
pub mod toplevel;
pub mod wire;
