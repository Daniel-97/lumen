//! XDG configuration paths and atomic file writes.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Lumen's configuration directory, if a home or XDG base is available.
pub fn config_dir() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(config.join("lumen"))
}

/// One file inside Lumen's configuration directory.
pub fn config_file(name: &str) -> Option<PathBuf> {
    config_dir().map(|directory| directory.join(name))
}

/// Replace `path` atomically so a failed write never leaves a partial file.
pub fn write_atomic(path: &Path, contents: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&temporary, contents)?;
    let result = fs::rename(&temporary, path);
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
