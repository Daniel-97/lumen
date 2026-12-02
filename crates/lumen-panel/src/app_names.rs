//! Resolves compositor app ids to human-readable application names.
//!
//! Desktops report reverse-DNS app ids such as `com.mitchell.ghostty`.
//! Desktop entries carry the user-facing `Name=`, so we index the standard XDG
//! application directories once and fall back to a cleaned-up last segment.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Maximum desktop files indexed across all directories.
const MAX_DESKTOP_ENTRIES: usize = 4096;
/// Maximum directory depth below an `applications` directory.
const MAX_DIR_DEPTH: usize = 2;

#[derive(Clone)]
struct DesktopEntry {
    id: String,
    wm_class: String,
    name: String,
    icon: Option<String>,
}

/// Cached app-id resolver backed by `.desktop` files.
#[derive(Clone)]
pub struct AppNames {
    entries: std::sync::Arc<Vec<DesktopEntry>>,
    cache: HashMap<String, Option<String>>,
    icon_cache: HashMap<String, Option<PathBuf>>,
}

impl AppNames {
    /// Scans the standard XDG application directories.
    pub fn new() -> Self {
        let mut entries = Vec::new();
        for dir in desktop_dirs() {
            scan_dir(&dir, 0, &mut entries);
            if entries.len() >= MAX_DESKTOP_ENTRIES {
                break;
            }
        }
        Self {
            entries: entries.into(),
            cache: HashMap::new(),
            icon_cache: HashMap::new(),
        }
    }

    /// Returns the user-facing name for `app_id`, or a cleaned-up fallback.
    pub fn resolve(&mut self, app_id: &str) -> String {
        if app_id.is_empty() {
            return String::new();
        }
        if let Some(cached) = self.cache.get(app_id) {
            return cached.clone().unwrap_or_else(|| fallback_name(app_id));
        }

        let needle = app_id.to_ascii_lowercase();
        let resolved = self.find(&needle).map(|entry| entry.name.clone());
        self.cache.insert(app_id.to_owned(), resolved.clone());
        resolved.unwrap_or_else(|| fallback_name(app_id))
    }

    /// Returns the best icon file for `app_id`, if one exists.
    pub fn resolve_icon(&mut self, app_id: &str) -> Option<PathBuf> {
        if app_id.is_empty() {
            return None;
        }
        if let Some(cached) = self.icon_cache.get(app_id) {
            return cached.clone();
        }

        let needle = app_id.to_ascii_lowercase();
        let icon_name = self.find(&needle).and_then(|entry| entry.icon.as_deref());
        let resolved = icon_name.and_then(find_icon_file);
        self.icon_cache.insert(app_id.to_owned(), resolved.clone());
        resolved
    }

    fn find(&self, app_id: &str) -> Option<&DesktopEntry> {
        self.entries
            .iter()
            .find(|entry| entry.id == app_id)
            .or_else(|| {
                self.entries
                    .iter()
                    .find(|entry| !entry.wm_class.is_empty() && entry.wm_class == app_id)
            })
            .or_else(|| {
                let last = last_segment(app_id)?;
                if last.len() < 3 {
                    return None;
                }
                self.entries
                    .iter()
                    .filter(|entry| last_segment(&entry.id) == Some(last))
                    .max_by_key(|entry| common_prefix_len(&entry.id, app_id))
            })
            .or_else(|| {
                let mut matches = self
                    .entries
                    .iter()
                    .filter(|entry| entry.name.eq_ignore_ascii_case(app_id));
                let entry = matches.next()?;
                matches.next().is_none().then_some(entry)
            })
    }
}

fn desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(data_home) = env::var_os("XDG_DATA_HOME") {
        dirs.push(PathBuf::from(data_home).join("applications"));
    } else if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }

    if let Some(data_dirs) = env::var_os("XDG_DATA_DIRS") {
        for dir in env::split_paths(&data_dirs) {
            dirs.push(dir.join("applications"));
        }
    } else {
        dirs.push(PathBuf::from("/usr/local/share/applications"));
        dirs.push(PathBuf::from("/usr/share/applications"));
    }

    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/flatpak/exports/share/applications"));
    }
    dirs.push(PathBuf::from("/var/lib/snapd/desktop/applications"));

    let mut unique = Vec::new();
    for dir in dirs {
        if !unique.contains(&dir) {
            unique.push(dir);
        }
    }
    unique
}

fn icon_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(data_home) = env::var_os("XDG_DATA_HOME") {
        dirs.push(PathBuf::from(data_home).join("icons"));
    } else if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/icons"));
    }
    if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".icons"));
    }
    if let Some(data_dirs) = env::var_os("XDG_DATA_DIRS") {
        for dir in env::split_paths(&data_dirs) {
            dirs.push(dir.join("icons"));
        }
    } else {
        dirs.push(PathBuf::from("/usr/local/share/icons"));
        dirs.push(PathBuf::from("/usr/share/icons"));
    }
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/icons"));
    if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/flatpak/exports/share/icons"));
    }
    dirs.push(PathBuf::from("/var/lib/snapd/desktop/icons"));

    let mut unique = Vec::new();
    for dir in dirs {
        if !unique.contains(&dir) {
            unique.push(dir);
        }
    }
    unique
}

fn find_icon_file(icon: &str) -> Option<PathBuf> {
    let path = Path::new(icon);
    if path.is_file() {
        return Some(path.to_path_buf());
    }

    let name = icon
        .strip_suffix(".png")
        .or_else(|| icon.strip_suffix(".svg"))
        .or_else(|| icon.strip_suffix(".svgz"))
        .unwrap_or(icon);
    let roots = icon_dirs();
    let sizes = [
        "64x64", "128x128", "48x48", "256x256", "32x32", "24x24", "16x16", "512x512",
    ];

    for root in &roots {
        for theme in ["hicolor", "Adwaita", "Papirus", "breeze"] {
            for size in sizes {
                for extension in ["png", "svg"] {
                    let candidate = root
                        .join(theme)
                        .join(size)
                        .join("apps")
                        .join(format!("{name}.{extension}"));
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
            let scalable = root
                .join(theme)
                .join("scalable")
                .join("apps")
                .join(format!("{name}.svg"));
            if scalable.is_file() {
                return Some(scalable);
            }
        }
    }

    for extension in ["png", "svg"] {
        let candidate = Path::new("/usr/share/pixmaps").join(format!("{name}.{extension}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    let mut visited = 0_usize;
    for root in &roots {
        if let Some(found) = find_icon_recursive(root, name, 0, &mut visited) {
            return Some(found);
        }
    }
    None
}

fn find_icon_recursive(
    dir: &Path,
    name: &str,
    depth: usize,
    visited: &mut usize,
) -> Option<PathBuf> {
    const MAX_ICON_DEPTH: usize = 5;
    const MAX_ICON_SCAN_ENTRIES: usize = 8_192;
    if depth > MAX_ICON_DEPTH || *visited >= MAX_ICON_SCAN_ENTRIES {
        return None;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return None;
    };
    for entry in read_dir.flatten() {
        *visited = visited.saturating_add(1);
        if *visited >= MAX_ICON_SCAN_ENTRIES {
            return None;
        }
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_icon_recursive(&path, name, depth.saturating_add(1), visited)
            {
                return Some(found);
            }
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if file_name.eq_ignore_ascii_case(&format!("{name}.png"))
            || file_name.eq_ignore_ascii_case(&format!("{name}.svg"))
        {
            return Some(path);
        }
    }
    None
}

fn scan_dir(dir: &Path, depth: usize, entries: &mut Vec<DesktopEntry>) {
    if depth > MAX_DIR_DEPTH || entries.len() >= MAX_DESKTOP_ENTRIES {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        if entries.len() >= MAX_DESKTOP_ENTRIES {
            return;
        }
        // Follow symlinks: Flatpak exports `.desktop` files as symlinks.
        let path = entry.path();
        if path.is_dir() {
            scan_dir(&path, depth.saturating_add(1), entries);
            continue;
        }
        if !path.is_file() || path.extension().and_then(|ext| ext.to_str()) != Some("desktop") {
            continue;
        }
        if let Some(entry) = load_entry(&path) {
            entries.push(entry);
        }
    }
}

fn load_entry(path: &Path) -> Option<DesktopEntry> {
    let content = fs::read_to_string(path).ok()?;
    let id = path.file_stem()?.to_string_lossy().to_ascii_lowercase();
    let mut name = None;
    let mut localized_name = None;
    let mut icon = None;
    let mut wm_class = String::new();
    let mut hidden = false;
    let mut no_display = false;
    let mut in_main_group = false;

    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main_group = line == "[Desktop Entry]";
            continue;
        }
        if !in_main_group {
            continue;
        }
        if let Some(value) = line.strip_prefix("Name=") {
            name = Some(value.to_owned());
        } else if let Some(value) = line.strip_prefix("Name[it_IT]=") {
            localized_name = Some(value.to_owned());
        } else if let Some(value) = line.strip_prefix("Name[it]=") {
            localized_name = Some(value.to_owned());
        } else if let Some(value) = line.strip_prefix("Icon=") {
            icon = Some(value.to_owned());
        } else if let Some(value) = line.strip_prefix("StartupWMClass=") {
            wm_class = value.to_ascii_lowercase();
        } else if line == "Hidden=true" {
            hidden = true;
        } else if line == "NoDisplay=true" {
            no_display = true;
        }
    }

    if hidden || no_display {
        return None;
    }
    let name = localized_name.or(name)?;
    Some(DesktopEntry {
        id,
        wm_class,
        name,
        icon,
    })
}

fn last_segment(value: &str) -> Option<&str> {
    value.rsplit(['.', '-', '_']).next()
}

fn common_prefix_len(left: &str, right: &str) -> usize {
    left.chars()
        .zip(right.chars())
        .take_while(|(a, b)| a == b)
        .count()
}

fn fallback_name(app_id: &str) -> String {
    let Some(last) = last_segment(app_id) else {
        return app_id.to_owned();
    };
    let mut chars = last.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => app_id.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_uses_last_segment() {
        assert_eq!(fallback_name("com.mitchell.ghostty"), "Ghostty");
        assert_eq!(fallback_name("org.gnome.Nautilus"), "Nautilus");
        assert_eq!(fallback_name(""), "");
    }

    #[test]
    fn resolves_unique_app_names_without_guessing_between_duplicates() {
        let entry = DesktopEntry {
            id: "info.portfolio_performance.portfolioperformance".to_owned(),
            wm_class: String::new(),
            name: "Portfolio Performance".to_owned(),
            icon: Some("info.portfolio_performance.PortfolioPerformance".to_owned()),
        };
        let names = AppNames {
            entries: vec![entry.clone()].into(),
            cache: HashMap::new(),
            icon_cache: HashMap::new(),
        };
        assert_eq!(
            names
                .find("portfolio performance")
                .and_then(|entry| entry.icon.as_deref()),
            Some("info.portfolio_performance.PortfolioPerformance")
        );
        assert!(names.find("Portfolio Performance").is_some());
        assert!(names.find("portfolio").is_none());
        assert!(names.find("performance").is_none());

        let names = AppNames {
            entries: vec![
                entry.clone(),
                DesktopEntry {
                    id: "another.app".to_owned(),
                    ..entry.clone()
                },
            ]
            .into(),
            ..names
        };
        assert!(names.find("portfolio performance").is_none());
        assert!(names.find(&entry.id).is_some());
    }

    #[test]
    fn finds_exact_id_and_wm_class() {
        let names = AppNames {
            entries: vec![
                DesktopEntry {
                    id: "org.signal.signal".to_owned(),
                    wm_class: "signal".to_owned(),
                    name: "Signal".to_owned(),
                    icon: Some("org.signal.Signal".to_owned()),
                },
                DesktopEntry {
                    id: "com.mitchellh.ghostty".to_owned(),
                    wm_class: "com.mitchellh.ghostty".to_owned(),
                    name: "Ghostty".to_owned(),
                    icon: Some("com.mitchellh.ghostty".to_owned()),
                },
            ]
            .into(),
            cache: HashMap::new(),
            icon_cache: HashMap::new(),
        };
        assert_eq!(
            names
                .find("org.signal.signal")
                .map(|entry| entry.name.as_str()),
            Some("Signal")
        );
        assert_eq!(
            names.find("signal").map(|entry| entry.name.as_str()),
            Some("Signal")
        );
        assert_eq!(
            names
                .find("com.mitchell.ghostty")
                .map(|entry| entry.name.as_str()),
            Some("Ghostty")
        );
    }
}
