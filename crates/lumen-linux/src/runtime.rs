//! Private runtime files and process ownership shared by the CLI and panel.
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

/// Private per-user runtime directory. Never falls back to shared `/tmp` files.
pub fn directory() -> io::Result<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| {
            io::Error::other("XDG_RUNTIME_DIR must name a private absolute directory")
        })?;
    let uid = rustix::process::getuid().as_raw();
    let check = |path: &std::path::Path| -> io::Result<()> {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_dir() || metadata.uid() != uid || metadata.mode() & 0o077 != 0 {
            return Err(io::Error::other(
                "runtime directory must be owned by this user with mode 0700",
            ));
        }
        Ok(())
    };
    check(&base)?;
    let path = base.join("lumen");
    match fs::DirBuilder::new().mode(0o700).create(&path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    check(&path)?;
    Ok(path)
}

/// Exclusive OS lock, automatically released even after a crash.
pub fn lock(name: &str) -> io::Result<File> {
    let path = directory()?.join(name);
    lock_file(&path)
}

/// Lock a file in a directory whose ownership has already been checked.
pub fn lock_file(path: &std::path::Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)?;
    file.try_lock().map_err(io::Error::other)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_one_owner_can_hold_a_runtime_lock() {
        let directory =
            std::env::temp_dir().join(format!("lumen-lock-test-{}", std::process::id()));
        assert!(fs::DirBuilder::new().mode(0o700).create(&directory).is_ok());
        let path = directory.join("owner.lock");
        let first = lock_file(&path);
        assert!(first.is_ok());
        assert!(lock_file(&path).is_err());
        drop(first);
        assert!(lock_file(&path).is_ok());
        let _ = fs::remove_file(path);
        let _ = fs::remove_dir(directory);
    }
}
