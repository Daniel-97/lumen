//! Core bounded domain types and invariants following TigerStyle.

use core::fmt;

/// Hard upper bound on simultaneously managed displays to prevent unbounded allocations.
pub const MAX_DISPLAYS: usize = 16;

/// Fixed length of a hardware/compositor 1D gamma lookup table per channel.
pub const GAMMA_LUT_LEN: usize = 256;

/// Maximum byte length allowed for a display identifier.
pub const MAX_DISPLAY_ID_LEN: usize = 64;

/// Minimum allowed software transmission permille (5%) so a display is never bricked to 0% black.
pub const MIN_TRANSMISSION_PERMILLE: u16 = 50;

/// Minimum color temperature in Kelvin.
pub const MIN_KELVIN: u16 = 1200;

/// Neutral D65-like color temperature in Kelvin.
pub const NEUTRAL_KELVIN: u16 = 6500;

/// Maximum color temperature in Kelvin.
pub const MAX_KELVIN: u16 = 10000;

/// Minimum unified brightness (`-950` = 0% hardware + 95% software ultra-dimming).
pub const MIN_UNIFIED_BRIGHTNESS: i16 = -950;

/// Maximum unified brightness (`1000` = 100% hardware + 0% software dimming).
pub const MAX_UNIFIED_BRIGHTNESS: i16 = 1000;

/// Domain errors returned explicitly without panicking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    /// Numeric value violated domain boundaries.
    OutOfRange {
        /// Name of the validated field.
        field: &'static str,
        /// Provided value.
        value: i64,
        /// Inclusive lower bound.
        min: i64,
        /// Inclusive upper bound.
        max: i64,
    },
    /// Identifier exceeded length or character constraints.
    InvalidIdentifier {
        /// Reason for rejection.
        reason: &'static str,
    },
    /// Requested display was not found by the enumerator.
    DisplayNotFound {
        /// Missing display identifier.
        id: String,
    },
    /// Requested toplevel window was not found by the compositor.
    WindowNotFound {
        /// Query that matched no window.
        query: String,
    },
    /// Enumerator or store exceeded fixed safety limits.
    CapacityExceeded {
        /// Resource name.
        resource: &'static str,
        /// Configured hard limit.
        limit: usize,
    },
    /// Underlying OS/hardware backend failed.
    BackendFailure {
        /// Adapter name.
        backend: &'static str,
        /// Diagnostic message.
        detail: String,
    },
    /// Requested operation is not supported by the current hardware or compositor.
    Unsupported {
        /// Capability name.
        capability: &'static str,
    },
    /// Operation exceeded its bounded timeout.
    Timeout {
        /// Operation name.
        operation: &'static str,
        /// Timeout in milliseconds.
        timeout_ms: u64,
    },
    /// Blocking operation was interrupted by a signal.
    Interrupted {
        /// Operation name.
        operation: &'static str,
    },
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfRange {
                field,
                value,
                min,
                max,
            } => write!(f, "{field} out of range: {value} (expected {min}..={max})"),
            Self::InvalidIdentifier { reason } => write!(f, "invalid identifier: {reason}"),
            Self::DisplayNotFound { id } => write!(f, "display not found: {id}"),
            Self::WindowNotFound { query } => write!(f, "window not found: {query}"),
            Self::CapacityExceeded { resource, limit } => {
                write!(f, "{resource} exceeded max capacity of {limit}")
            }
            Self::BackendFailure { backend, detail } => {
                write!(f, "{backend} backend failure: {detail}")
            }
            Self::Unsupported { capability } => write!(f, "unsupported capability: {capability}"),
            Self::Timeout {
                operation,
                timeout_ms,
            } => write!(f, "{operation} timed out after {timeout_ms} ms"),
            Self::Interrupted { operation } => write!(f, "{operation} interrupted by signal"),
        }
    }
}

impl std::error::Error for CoreError {}

/// Normalized ratio in `[0, 1000]` permille (`0` = 0.0%, `1000` = 100.0%).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Permille(u16);

impl Permille {
    /// Zero (`0` permille / 0%).
    pub const ZERO: Self = Self(0);
    /// Full (`1000` permille / 100%).
    pub const FULL: Self = Self(1000);

    /// Validates and constructs a [`Permille`] within `0..=1000`.
    pub fn try_new(value: u16) -> Result<Self, CoreError> {
        if value > 1000 {
            return Err(CoreError::OutOfRange {
                field: "permille",
                value: i64::from(value),
                min: 0,
                max: 1000,
            });
        }
        Ok(Self(value))
    }

    /// Clamps any `u16` into `0..=1000`.
    pub fn new_clamped(value: u16) -> Self {
        let clamped = value.min(1000);
        assert!(clamped <= 1000);
        Self(clamped)
    }

    /// Returns the raw permille integer (`0..=1000`).
    pub const fn as_u16(self) -> u16 {
        self.0
    }
}

/// Unified brightness slider spanning hardware backlight and software ultra-dimming.
///
/// - `0..=1000`: hardware backlight `[0%, 100%]`, software dimming `0%`.
/// - `-950..=-1`: hardware backlight `0%`, software dimming `[1%, 95%]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnifiedBrightness(i16);

impl UnifiedBrightness {
    /// Neutral full brightness (`1000`).
    pub const FULL: Self = Self(MAX_UNIFIED_BRIGHTNESS);
    /// Hardware minimum with zero software dimming (`0`).
    pub const HARDWARE_MIN: Self = Self(0);
    /// Deepest safe ultra-dimming (`-950`, leaving 5% light transmission).
    pub const ULTRA_MIN: Self = Self(MIN_UNIFIED_BRIGHTNESS);

    /// Validates and constructs a [`UnifiedBrightness`] within `-950..=1000`.
    pub fn try_new(value: i16) -> Result<Self, CoreError> {
        if !(MIN_UNIFIED_BRIGHTNESS..=MAX_UNIFIED_BRIGHTNESS).contains(&value) {
            return Err(CoreError::OutOfRange {
                field: "unified_brightness",
                value: i64::from(value),
                min: i64::from(MIN_UNIFIED_BRIGHTNESS),
                max: i64::from(MAX_UNIFIED_BRIGHTNESS),
            });
        }
        Ok(Self(value))
    }

    /// Clamps any `i16` into `-950..=1000`.
    pub fn new_clamped(value: i16) -> Self {
        let clamped = value.clamp(MIN_UNIFIED_BRIGHTNESS, MAX_UNIFIED_BRIGHTNESS);
        assert!((MIN_UNIFIED_BRIGHTNESS..=MAX_UNIFIED_BRIGHTNESS).contains(&clamped));
        Self(clamped)
    }

    /// Returns the raw value in `-950..=1000`.
    pub const fn as_i16(self) -> i16 {
        self.0
    }
}

/// Color temperature in Kelvin within `[1200, 10000]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Kelvin(u16);

impl Kelvin {
    /// Neutral white (`6500K`).
    pub const NEUTRAL: Self = Self(NEUTRAL_KELVIN);
    /// Warm candle/night reading (`2700K`).
    pub const WARM_NIGHT: Self = Self(2700);
    /// Deep amber E-reader (`3400K`).
    pub const EREADER: Self = Self(3400);

    /// Validates and constructs a [`Kelvin`] within `1200..=10000`.
    pub fn try_new(value: u16) -> Result<Self, CoreError> {
        if !(MIN_KELVIN..=MAX_KELVIN).contains(&value) {
            return Err(CoreError::OutOfRange {
                field: "kelvin",
                value: i64::from(value),
                min: i64::from(MIN_KELVIN),
                max: i64::from(MAX_KELVIN),
            });
        }
        Ok(Self(value))
    }

    /// Returns the temperature in Kelvin.
    pub const fn as_u16(self) -> u16 {
        self.0
    }
}

/// Bounded display identifier (e.g., `eDP-1`, `DP-2`, `intel_backlight`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DisplayId(String);

impl DisplayId {
    /// Validates non-empty, ASCII-safe display identifiers up to [`MAX_DISPLAY_ID_LEN`].
    pub fn try_new(raw: impl Into<String>) -> Result<Self, CoreError> {
        let s = raw.into();
        if s.is_empty() {
            return Err(CoreError::InvalidIdentifier {
                reason: "display id cannot be empty",
            });
        }
        if s.len() > MAX_DISPLAY_ID_LEN {
            return Err(CoreError::InvalidIdentifier {
                reason: "display id exceeds max length",
            });
        }
        if !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
        {
            return Err(CoreError::InvalidIdentifier {
                reason: "display id contains unsafe characters",
            });
        }
        Ok(Self(s))
    }

    /// Returns the identifier as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Physical category of a display output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayKind {
    /// Built-in laptop or handheld panel (`sysfs` / `logind` backlight).
    InternalPanel,
    /// External monitor (`DDC/CI` or software-only fallback).
    ExternalMonitor,
    /// Virtual or headless output.
    Virtual,
}

/// Metadata describing a discovered display and its hardware capabilities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayDescriptor {
    /// Stable display identifier.
    pub id: DisplayId,
    /// Human-readable label.
    pub label: String,
    /// Display category.
    pub kind: DisplayKind,
    /// Whether physical backlight / DDC brightness control is supported.
    pub supports_hardware_brightness: bool,
}

/// Desired visual state to apply to a display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayRenderState {
    /// Unified hardware + ultra-dimming brightness target.
    pub brightness: UnifiedBrightness,
    /// Color temperature in Kelvin.
    pub temperature: Kelvin,
    /// Shadow lift strength in `[0, 1000]` permille (`0` = off).
    pub shadow_boost_permille: Permille,
    /// E-reader paper warmth/contrast compression in `[0, 1000]` permille (`0` = off).
    pub ereader_permille: Permille,
}

impl Default for DisplayRenderState {
    fn default() -> Self {
        Self {
            brightness: UnifiedBrightness::FULL,
            temperature: Kelvin::NEUTRAL,
            shadow_boost_permille: Permille::ZERO,
            ereader_permille: Permille::ZERO,
        }
    }
}

/// Built-in visual presets inspired by Dimmer Switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualPreset {
    /// Neutral factory appearance.
    Neutral,
    /// Warm low-glare reading at night.
    NightReading,
    /// Ultra-dimmed dark room usage.
    UltraDark,
    /// Soft paper-like E-reader mode.
    EReader,
    /// Lifts dark video shadows under bright ambient light.
    ShadowBoost,
}

impl VisualPreset {
    /// Converts a preset into a concrete [`DisplayRenderState`].
    pub const fn to_state(self) -> DisplayRenderState {
        match self {
            Self::Neutral => DisplayRenderState {
                brightness: UnifiedBrightness::FULL,
                temperature: Kelvin::NEUTRAL,
                shadow_boost_permille: Permille::ZERO,
                ereader_permille: Permille::ZERO,
            },
            Self::NightReading => DisplayRenderState {
                brightness: UnifiedBrightness(200),
                temperature: Kelvin::WARM_NIGHT,
                shadow_boost_permille: Permille::ZERO,
                ereader_permille: Permille::ZERO,
            },
            Self::UltraDark => DisplayRenderState {
                brightness: UnifiedBrightness(-600),
                temperature: Kelvin(2400),
                shadow_boost_permille: Permille::ZERO,
                ereader_permille: Permille::ZERO,
            },
            Self::EReader => DisplayRenderState {
                brightness: UnifiedBrightness(350),
                temperature: Kelvin::EREADER,
                shadow_boost_permille: Permille::ZERO,
                ereader_permille: Permille(700),
            },
            Self::ShadowBoost => DisplayRenderState {
                brightness: UnifiedBrightness::FULL,
                temperature: Kelvin::NEUTRAL,
                shadow_boost_permille: Permille(650),
                ereader_permille: Permille::ZERO,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permille_enforces_bounds() {
        assert_eq!(Permille::try_new(0), Ok(Permille::ZERO));
        assert_eq!(Permille::try_new(1000), Ok(Permille::FULL));
        assert!(Permille::try_new(1001).is_err());
        assert_eq!(Permille::new_clamped(5000), Permille::FULL);
    }

    #[test]
    fn unified_brightness_enforces_safe_floor() {
        assert!(UnifiedBrightness::try_new(-950).is_ok());
        assert!(UnifiedBrightness::try_new(-951).is_err());
        assert!(UnifiedBrightness::try_new(1000).is_ok());
        assert!(UnifiedBrightness::try_new(1001).is_err());
    }

    #[test]
    fn display_id_rejects_path_traversal() {
        assert!(DisplayId::try_new("intel_backlight").is_ok());
        assert!(DisplayId::try_new("eDP-1").is_ok());
        assert!(DisplayId::try_new("../etc/passwd").is_err());
        assert!(DisplayId::try_new("").is_err());
    }
}
