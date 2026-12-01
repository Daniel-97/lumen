//! Panel locale and its persisted language preference.

use std::fs;
use std::io;

use crate::paths;

include!(concat!(env!("OUT_DIR"), "/panel_translations.rs"));

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Language {
    English,
    Italian,
}

impl Language {
    pub const fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Italian => "it",
        }
    }

    pub fn tr(self, source: &str) -> &str {
        match self {
            Self::English => source,
            Self::Italian => italian(source),
        }
    }

    /// Substitute numbered arguments without reinterpreting their contents.
    pub fn format(self, source: &str, args: &[&str]) -> String {
        let mut result = String::new();
        let mut rest = self.tr(source);
        while let Some((before, after)) = rest.split_once('{') {
            result.push_str(before);
            if let Some((index, tail)) = after.split_once('}')
                && let Some(value) = index
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| args.get(index))
            {
                result.push_str(value);
                rest = tail;
            } else {
                result.push('{');
                rest = after;
            }
        }
        result.push_str(rest);
        result
    }

    pub fn decimal(self, value: String) -> String {
        match self {
            Self::English => value,
            Self::Italian => value.replace('.', ","),
        }
    }
}

/// Keep both renderings so existing notices can switch language with the UI.
#[derive(PartialEq, Eq, Clone)]
pub struct Notice([String; 2]);

impl Notice {
    pub fn new(source: &str) -> Self {
        Self::translated(|language| language.tr(source).to_owned())
    }

    pub fn translated(render: impl Fn(Language) -> String) -> Self {
        Self([render(Language::English), render(Language::Italian)])
    }

    pub fn render(&self, language: Language) -> &str {
        match language {
            Language::English => &self.0[0],
            Language::Italian => &self.0[1],
        }
    }
}

#[derive(Clone, Copy, Default)]
pub enum Preference {
    #[default]
    System,
    Italian,
    English,
}

impl Preference {
    pub fn load() -> Self {
        let stored = paths::config_file("language").and_then(|path| fs::read_to_string(path).ok());
        match stored.as_deref().map(str::trim) {
            Some("it") => Self::Italian,
            Some("en") => Self::English,
            _ => Self::System,
        }
    }

    pub fn save(self) -> io::Result<()> {
        let path = paths::config_file("language")
            .ok_or_else(|| io::Error::other("XDG_CONFIG_HOME and HOME are unavailable"))?;
        paths::write_atomic(&path, self.code())
    }

    pub const fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Italian,
            2 => Self::English,
            _ => Self::System,
        }
    }

    pub const fn index(self) -> i32 {
        match self {
            Self::System => 0,
            Self::Italian => 1,
            Self::English => 2,
        }
    }

    pub fn language(self) -> Language {
        match self {
            Self::Italian => Language::Italian,
            Self::English => Language::English,
            Self::System => sys_locale::get_locales()
                .find_map(|locale| language_from_locale(&locale))
                .unwrap_or(Language::English),
        }
    }

    const fn code(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Italian => "it",
            Self::English => "en",
        }
    }
}

fn language_from_locale(locale: &str) -> Option<Language> {
    match locale.split(['-', '_', '.', '@']).next()? {
        "it" => Some(Language::Italian),
        "en" => Some(Language::English),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_regional_locales_and_falls_back_to_english() {
        assert!(language_from_locale("it_IT.UTF-8") == Some(Language::Italian));
        assert!(language_from_locale("it-CH") == Some(Language::Italian));
        assert!(language_from_locale("en_US.UTF-8") == Some(Language::English));
        for locale in ["C", "fr_FR.UTF-8"] {
            assert!(language_from_locale(locale).is_none());
        }
    }

    #[test]
    fn does_not_interpret_braces_in_window_titles() {
        assert_eq!(
            Language::Italian.format("Testing {0} on {1}.", &["Night", "Doc {0}"]),
            "Prova di Night su Doc {0}."
        );
    }
}
