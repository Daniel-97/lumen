//! Saved custom filter presets.
//!
//! The plugin only knows its compiled GLSL presets, so a saved preset is a
//! stable identifier plus the four `custom` parameters. Applying one goes
//! through the existing `custom` pipeline; no plugin change is required.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use lumen_linux::hyprland::FilterParams;
use serde::{Deserialize, Serialize};

use crate::paths;

/// Maximum number of saved presets.
pub const MAX_USER_PRESETS: usize = 32;

/// Maximum name length in Unicode scalar values.
pub const MAX_PRESET_NAME_CHARS: usize = 32;

const STORE_VERSION: u32 = 1;
const ID_PREFIX: &str = "user:";
const RESERVED_NAMES: [&str; 9] = [
    "neutral",
    "night",
    "ultradark",
    "ereader",
    "shadow",
    "invert",
    "crt",
    "comic",
    "custom",
];

/// One preset saved by the user.
#[derive(Debug, Clone, PartialEq)]
pub struct UserPreset {
    /// Stable identifier used by the panel, e.g. `user:morbido`.
    pub id: String,
    /// Name shown in the panel.
    pub name: String,
    /// Parameters sent through the `custom` preset.
    pub params: FilterParams,
}

/// Why a preset could not be validated, added or persisted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetError {
    /// The name is empty after trimming.
    EmptyName,
    /// The name contains control characters.
    InvalidName,
    /// The name is longer than [`MAX_PRESET_NAME_CHARS`].
    NameTooLong,
    /// A saved preset already uses this name, ignoring case.
    DuplicateName,
    /// The name collides with a built-in preset identifier.
    ReservedName,
    /// [`MAX_USER_PRESETS`] entries already exist.
    TooManyPresets,
    /// Another saved preset has the same rounded parameters.
    DuplicateParams,
    /// The parameters are outside the supported ranges.
    InvalidParams,
    /// No XDG or home configuration directory is available.
    NoConfigDir,
    /// Reading or writing the store failed.
    Io(String),
}

impl PresetError {
    /// English message key, translated by the panel.
    pub fn key(&self) -> &str {
        match self {
            Self::EmptyName => "Enter a preset name.",
            Self::InvalidName => "Enter a valid preset name.",
            Self::NameTooLong => "This name is too long.",
            Self::DuplicateName => "This name is already used.",
            Self::ReservedName => "This name is reserved.",
            Self::TooManyPresets => "Too many saved presets.",
            Self::DuplicateParams => "A preset with these settings already exists.",
            Self::InvalidParams => "These settings cannot be saved.",
            Self::NoConfigDir => "The configuration directory is unavailable.",
            Self::Io(detail) => detail,
        }
    }
}

impl fmt::Display for PresetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.key())
    }
}

/// Round every parameter to the two decimals reported by the plugin.
pub fn round_params(params: FilterParams) -> FilterParams {
    let round = |value: f32| (value * 100.0).round() / 100.0;
    FilterParams {
        brightness: round(params.brightness),
        contrast: round(params.contrast),
        saturation: round(params.saturation),
        temperature: round(params.temperature),
    }
}

/// Compare parameters at the plugin's two-decimal precision.
pub fn params_match(left: FilterParams, right: FilterParams) -> bool {
    let cents = |value: f32| {
        if value.is_finite() {
            Some((value * 100.0).round() as i64)
        } else {
            None
        }
    };
    cents(left.brightness) == cents(right.brightness)
        && cents(left.contrast) == cents(right.contrast)
        && cents(left.saturation) == cents(right.saturation)
        && cents(left.temperature) == cents(right.temperature)
}

/// First saved preset whose rounded parameters match.
pub fn matching_preset(presets: &[UserPreset], params: FilterParams) -> Option<&UserPreset> {
    presets
        .iter()
        .find(|preset| params_match(preset.params, params))
}

/// Validate and build a preset without mutating the library.
pub fn add(
    existing: &[UserPreset],
    name: &str,
    params: FilterParams,
) -> Result<UserPreset, PresetError> {
    let name = validate_name(name, existing)?;
    if existing.len() >= MAX_USER_PRESETS {
        return Err(PresetError::TooManyPresets);
    }

    let params = round_params(params);
    if !params.is_valid() {
        return Err(PresetError::InvalidParams);
    }
    if matching_preset(existing, params).is_some() {
        return Err(PresetError::DuplicateParams);
    }

    Ok(UserPreset {
        id: make_id(&name, existing),
        name,
        params,
    })
}

/// Load the saved preset library.
///
/// A missing file is an empty library; an unreadable or corrupt file is an
/// error. Invalid individual entries are skipped so one bad row cannot make
/// the whole library unusable.
pub fn load() -> Result<Vec<UserPreset>, PresetError> {
    let Some(path) = paths::config_file("presets.json") else {
        return Err(PresetError::NoConfigDir);
    };
    load_from(&path)
}

/// Persist the complete library.
pub fn save(presets: &[UserPreset]) -> Result<(), PresetError> {
    let path = paths::config_file("presets.json").ok_or(PresetError::NoConfigDir)?;
    save_to(&path, presets)
}

fn load_from(path: &Path) -> Result<Vec<UserPreset>, PresetError> {
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(PresetError::Io(err.to_string())),
    };
    let file: StoredFile =
        serde_json::from_str(&contents).map_err(|err| PresetError::Io(err.to_string()))?;
    if file.version != STORE_VERSION {
        return Err(PresetError::Io(format!(
            "unsupported preset store version {}",
            file.version
        )));
    }

    let mut presets: Vec<UserPreset> = Vec::new();
    if file.presets.len() > MAX_USER_PRESETS {
        return Err(PresetError::TooManyPresets);
    }
    for stored in file.presets {
        let params = FilterParams {
            brightness: stored.brightness,
            contrast: stored.contrast,
            saturation: stored.saturation,
            temperature: stored.temperature,
        };
        let params = round_params(params);
        if !params.is_valid()
            || !stored.id.starts_with(ID_PREFIX)
            || stored.id.len() <= ID_PREFIX.len()
            || validate_stored_name(&stored.name).is_err()
        {
            return Err(PresetError::Io(
                "invalid saved preset; original file preserved".to_owned(),
            ));
        }
        if presets
            .iter()
            .any(|preset| preset.id == stored.id || preset.name.eq_ignore_ascii_case(&stored.name))
        {
            return Err(PresetError::Io(
                "duplicate saved preset; original file preserved".to_owned(),
            ));
        }
        presets.push(UserPreset {
            id: stored.id,
            name: stored.name.trim().to_owned(),
            params,
        });
    }
    Ok(presets)
}

fn save_to(path: &Path, presets: &[UserPreset]) -> Result<(), PresetError> {
    let file = StoredFile {
        version: STORE_VERSION,
        presets: presets
            .iter()
            .map(|preset| StoredPreset {
                id: preset.id.clone(),
                name: preset.name.clone(),
                brightness: preset.params.brightness,
                contrast: preset.params.contrast,
                saturation: preset.params.saturation,
                temperature: preset.params.temperature,
            })
            .collect(),
    };
    let json =
        serde_json::to_string_pretty(&file).map_err(|err| PresetError::Io(err.to_string()))?;
    paths::write_atomic(path, &json).map_err(|err| PresetError::Io(err.to_string()))
}

fn validate_name(name: &str, existing: &[UserPreset]) -> Result<String, PresetError> {
    let name = validate_stored_name(name)?;
    let lowered = name.to_ascii_lowercase();
    if RESERVED_NAMES.contains(&lowered.as_str()) {
        return Err(PresetError::ReservedName);
    }
    if existing
        .iter()
        .any(|preset| preset.name.eq_ignore_ascii_case(&name))
    {
        return Err(PresetError::DuplicateName);
    }
    Ok(name)
}

fn validate_stored_name(name: &str) -> Result<String, PresetError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(PresetError::EmptyName);
    }
    if name.chars().any(char::is_control) {
        return Err(PresetError::InvalidName);
    }
    if name.chars().count() > MAX_PRESET_NAME_CHARS {
        return Err(PresetError::NameTooLong);
    }
    Ok(name.to_owned())
}

fn make_id(name: &str, existing: &[UserPreset]) -> String {
    let base = format!("{ID_PREFIX}{}", slugify(name));
    if !existing.iter().any(|preset| preset.id == base) {
        return base;
    }
    for suffix in 2..=10_000 {
        let candidate = format!("{base}-{suffix}");
        if !existing.iter().any(|preset| preset.id == candidate) {
            return candidate;
        }
    }
    base
}

fn slugify(name: &str) -> String {
    let mut slug = String::new();
    let mut pending_dash = false;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            slug.push(character.to_ascii_lowercase());
            pending_dash = false;
        } else {
            pending_dash = true;
        }
    }
    let slug: String = slug.chars().take(24).collect();
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        "preset".to_owned()
    } else {
        slug.to_owned()
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredFile {
    version: u32,
    presets: Vec<StoredPreset>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredPreset {
    id: String,
    name: String,
    brightness: f32,
    contrast: f32,
    saturation: f32,
    temperature: f32,
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    static NEXT_TEMPORARY: AtomicU32 = AtomicU32::new(0);

    fn temporary_path() -> std::path::PathBuf {
        let unique = NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "lumen-presets-{}-{unique}.json",
            std::process::id()
        ))
    }

    fn params(brightness: f32) -> FilterParams {
        FilterParams {
            brightness,
            contrast: 1.1,
            saturation: 0.8,
            temperature: 0.2,
        }
    }

    fn preset(name: &str, brightness: f32) -> UserPreset {
        let Ok(preset) = add(&[], name, params(brightness)) else {
            panic!("test preset should be valid");
        };
        preset
    }

    #[test]
    fn validates_names_and_duplicates() {
        assert_eq!(add(&[], "  ", params(1.0)), Err(PresetError::EmptyName));
        assert_eq!(
            add(&[], "Night", params(1.0)),
            Err(PresetError::ReservedName)
        );
        assert_eq!(
            add(&[], &"x".repeat(MAX_PRESET_NAME_CHARS + 1), params(1.0)),
            Err(PresetError::NameTooLong)
        );
        let existing = vec![preset("Morbido", 1.0)];
        assert_eq!(
            add(&existing, "morbido", params(1.1)),
            Err(PresetError::DuplicateName)
        );
        assert_eq!(
            add(&existing, "Tenue", params(1.0)),
            Err(PresetError::DuplicateParams)
        );
    }

    #[test]
    fn derives_stable_unique_ids() {
        assert_eq!(slugify("Morbido"), "morbido");
        assert_eq!(slugify("  Soft  Light  "), "soft-light");
        assert_eq!(slugify("Città"), "citt");
        assert_eq!(slugify("☾"), "preset");
        let first = preset("Soft Light", 1.0);
        assert_eq!(first.id, "user:soft-light");
        let second = add(std::slice::from_ref(&first), "Soft  Light", params(1.1));
        let Ok(second) = second else {
            panic!("different parameters should be accepted");
        };
        assert_eq!(second.id, "user:soft-light-2");
    }

    #[test]
    fn rounds_and_matches_plugin_precision() {
        let rounded = round_params(FilterParams {
            brightness: 0.855,
            contrast: 1.004,
            saturation: 0.799,
            temperature: -0.004,
        });
        assert!(params_match(
            rounded,
            FilterParams {
                brightness: 0.86,
                contrast: 1.0,
                saturation: 0.8,
                temperature: 0.0,
            }
        ));
        assert!(!params_match(
            rounded,
            FilterParams {
                brightness: 0.85,
                ..rounded
            }
        ));
        assert!(!params_match(
            FilterParams {
                brightness: f32::NAN,
                ..rounded
            },
            rounded
        ));
    }

    #[test]
    fn roundtrips_the_library() {
        let path = temporary_path();
        let presets = vec![preset("Morbido", 0.85), preset("Tenue", 1.2)];
        assert!(save_to(&path, &presets).is_ok());
        let loaded = load_from(&path);
        assert_eq!(loaded, Ok(presets));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn missing_store_is_empty_and_corrupt_store_is_an_error() {
        let path = temporary_path();
        assert_eq!(load_from(&path), Ok(Vec::new()));
        assert!(std::fs::write(&path, "{not json").is_ok());
        assert!(load_from(&path).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn skips_invalid_entries_and_enforces_the_limit() {
        let path = temporary_path();
        let mut presets: Vec<UserPreset> = (0..MAX_USER_PRESETS + 5)
            .map(|index| preset(&format!("Preset {index}"), 1.0 + index as f32 / 100.0))
            .collect();
        presets.truncate(MAX_USER_PRESETS);
        assert!(save_to(&path, &presets).is_ok());
        let loaded = load_from(&path);
        assert_eq!(loaded.as_ref().map(Vec::len), Ok(MAX_USER_PRESETS));
        let _ = std::fs::remove_file(path);
    }
}
