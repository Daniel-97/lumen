//! Wayland compositor detection for capability routing across GNOME, KDE, wlroots, and Hyprland.

/// Known Linux Wayland compositor families.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositorFamily {
    /// Hyprland (wlroots/aquamarine, supports `wlr-gamma-control` & `wlr-layer-shell`).
    Hyprland,
    /// Sway, River, Wayfire, Labwc (wlroots-based).
    Wlroots,
    /// KDE Plasma KWin Wayland.
    KWin,
    /// GNOME Mutter Wayland.
    Mutter,
    /// System76 COSMIC.
    Cosmic,
    /// Unrecognized Wayland or unknown session.
    Unknown,
}

/// Runtime Wayland session capabilities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCapabilities {
    /// Active Wayland socket name if detected.
    pub wayland_display: Option<String>,
    /// Detected compositor family.
    pub compositor: CompositorFamily,
    /// Whether `wlr-gamma-control-unstable-v1` is expected to be supported.
    pub expected_wlr_gamma_control: bool,
    /// Whether `zwlr_layer_shell_v1` is expected to be supported.
    pub expected_wlr_layer_shell: bool,
}

/// Probes environment variables safely to identify the active Wayland compositor.
pub fn probe_wayland_session() -> SessionCapabilities {
    let wayland_display = std::env::var("WAYLAND_DISPLAY").ok().filter(|s| !s.is_empty());
    let desktop = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_ascii_lowercase();

    let has_hyprland_env = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some();
    let has_sway_env = std::env::var_os("SWAYSOCK").is_some();

    let compositor = if has_hyprland_env || desktop.contains("hyprland") {
        CompositorFamily::Hyprland
    } else if has_sway_env || desktop.contains("sway") || desktop.contains("river") || desktop.contains("wayfire") {
        CompositorFamily::Wlroots
    } else if desktop.contains("kde") || desktop.contains("plasma") {
        CompositorFamily::KWin
    } else if desktop.contains("gnome") {
        CompositorFamily::Mutter
    } else if desktop.contains("cosmic") {
        CompositorFamily::Cosmic
    } else {
        CompositorFamily::Unknown
    };

    let (expected_wlr_gamma_control, expected_wlr_layer_shell) = match compositor {
        CompositorFamily::Hyprland | CompositorFamily::Wlroots | CompositorFamily::Cosmic => {
            (true, true)
        }
        CompositorFamily::KWin => (false, true),
        CompositorFamily::Mutter | CompositorFamily::Unknown => (false, false),
    };

    SessionCapabilities {
        wayland_display,
        compositor,
        expected_wlr_gamma_control,
        expected_wlr_layer_shell,
    }
}
