//! Persisted appearance preference; system theme detection stays in Slint.

use std::{fs, io};

use crate::paths;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThemePreference {
    #[default]
    Auto,
    Light,
    Dark,
}

impl ThemePreference {
    pub fn load() -> Self {
        let stored = paths::config_file("theme").and_then(|path| fs::read_to_string(path).ok());
        Self::parse(stored.as_deref().unwrap_or(""))
    }

    fn parse(value: &str) -> Self {
        match value.trim() {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::Auto,
        }
    }

    pub fn save(self) -> io::Result<()> {
        let path = paths::config_file("theme")
            .ok_or_else(|| io::Error::other("XDG_CONFIG_HOME and HOME are unavailable"))?;
        paths::write_atomic(&path, self.code())
    }

    pub const fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Light,
            2 => Self::Dark,
            _ => Self::Auto,
        }
    }

    pub const fn index(self) -> i32 {
        match self {
            Self::Auto => 0,
            Self::Light => 1,
            Self::Dark => 2,
        }
    }

    const fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preference_roundtrips_and_unknown_values_follow_the_system() {
        for preference in [
            ThemePreference::Auto,
            ThemePreference::Light,
            ThemePreference::Dark,
        ] {
            assert_eq!(ThemePreference::parse(preference.code()), preference);
            assert_eq!(ThemePreference::from_index(preference.index()), preference);
        }
        assert_eq!(ThemePreference::parse(" light\n"), ThemePreference::Light);
        assert_eq!(ThemePreference::parse("invalid"), ThemePreference::Auto);
        assert_eq!(ThemePreference::from_index(-1), ThemePreference::Auto);
    }
}
