//! Windows can rename a running executable on the same volume even when it cannot
//! replace or delete it. Keep the old file outside the plugin tree so discovery
//! and the approved inventory see only the installed package.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tasty_utils::local_path::LocalPathExt as _;

pub fn parking(home: &Path) -> PathBuf {
    home.join_local("plugin-displaced")
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    metadata.is_symlink()
}

fn ordinary_dir(path: &Path) -> io::Result<bool> {
    let metadata = fs::symlink_metadata(path)?;
    Ok(metadata.is_dir() && !is_link(&metadata))
}

fn park(path: &Path, parking: &Path) -> io::Result<PathBuf> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || is_link(&metadata) {
        return Err(ErrorKind::InvalidInput.into());
    }
    fs::create_dir_all(parking)?;
    if !ordinary_dir(parking)? {
        return Err(ErrorKind::InvalidInput.into());
    }
    let mut name = path.file_name().ok_or(ErrorKind::InvalidInput)?.to_owned();
    let pid = std::process::id();
    let nanos = tasty_utils::time::since_epoch(tasty_utils::time::now_system())
        .map(|time| time.as_nanos())
        .unwrap_or_default();
    let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    name.push(format!(".{pid}.{nanos}.{seq}.old"));
    let old = parking.join_local(name);
    fs::rename(path, &old)?;
    Ok(old)
}

fn park_if_denied(
    error: io::Error,
    windows: bool,
    path: &Path,
    parking: &Path,
) -> io::Result<PathBuf> {
    if !windows || error.kind() != ErrorKind::PermissionDenied {
        return Err(error);
    }
    park(path, parking).map_err(|cause| {
        tracing::debug!(%cause, "could not move plugin file aside");
        error
    })
}

pub(crate) fn publish(tmp: &Path, dest: &Path, parking: &Path) -> io::Result<()> {
    publish_with(tmp, dest, parking, cfg!(windows), |a, b| fs::rename(a, b))
}

pub(crate) fn publish_with(
    tmp: &Path,
    dest: &Path,
    parking: &Path,
    windows: bool,
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let Err(error) = rename(tmp, dest) else {
        return Ok(());
    };
    let old = park_if_denied(error, windows, dest, parking)?;
    if let Err(error) = rename(tmp, dest) {
        if let Err(restore) = rename(&old, dest) {
            let name = old.file_name().unwrap_or_default().to_string_lossy();
            return Err(io::Error::new(
                error.kind(),
                format!("{error}; restore {name}: {restore}"),
            ));
        }
        return Err(error);
    }
    Ok(())
}

pub(crate) fn remove_file(path: &Path, parking: &Path) -> io::Result<()> {
    remove_with(
        path,
        parking,
        cfg!(windows),
        tasty_utils::file_replace::remove,
    )
}

pub(crate) fn remove_with(
    path: &Path,
    parking: &Path,
    windows: bool,
    remove: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    remove(path).or_else(|error| park_if_denied(error, windows, path, parking).map(|_| ()))
}

/// Retry a partially removed plugin tree without following directory links.
pub fn remove_dir_all(dir: &Path, parking: &Path) -> io::Result<()> {
    let Err(error) = fs::remove_dir_all(dir) else {
        return Ok(());
    };
    if !cfg!(windows) || error.kind() != ErrorKind::PermissionDenied || !ordinary_dir(dir)? {
        return Err(error);
    }
    let mut pending = vec![dir.to_owned()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            let metadata = fs::symlink_metadata(&path)?;
            if is_link(&metadata) {
                continue;
            }
            if metadata.is_dir() {
                pending.push(path);
            } else if metadata.is_file() {
                remove_file(&path, parking)?;
            }
        }
    }
    fs::remove_dir_all(dir)
}

fn sweep_file(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || is_link(&metadata) {
        return Ok(());
    }
    let result = fs::remove_file(path);
    #[cfg(windows)]
    if let Err(error) = &result
        && error.kind() == ErrorKind::PermissionDenied
        && metadata.permissions().readonly()
    {
        let mut permissions = metadata.permissions();
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "On Windows this clears FILE_ATTRIBUTE_READONLY and leaves the ACL intact."
        )]
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
        return fs::remove_file(path);
    }
    result
}

fn sweep_dir(parking: &Path) -> io::Result<()> {
    if ordinary_dir(parking)? {
        for entry in fs::read_dir(parking)? {
            if let Err(error) = entry.and_then(|entry| sweep_file(&entry.path())) {
                tracing::debug!(%error, "displaced plugin file cleanup deferred");
            }
        }
    }
    Ok(())
}

/// Running helpers can outlive multiple updates. Retry their files on the next check.
pub fn sweep(parking: &Path) {
    if let Err(error) = sweep_dir(parking)
        && error.kind() != ErrorKind::NotFound
    {
        tracing::debug!(%error, "cannot read displaced plugin directory");
    }
}
