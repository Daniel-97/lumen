//! Pure domain crate for Lumen Wayland.
//!
//! Contains zero OS/IO calls so all invariants, color math, and dimming plans
//! remain deterministic, portable, and testable across any hardware.

pub mod cinema;
pub mod color;
pub mod filters;
pub mod planner;
pub mod ports;
pub mod service;
pub mod types;
