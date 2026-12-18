//! Private secret replacement. The ordinary helper deliberately preserves wide old modes.
use anyhow::{Context, Result, bail};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use tasty_utils::file_replace::{self, Fingerprint};
use tasty_utils::local_path::LocalPathExt as _;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn write(dir: &Path, name: &str, secret: &str) -> Result<PathBuf> {
    if !crate::is_valid_passkey_name(name) {
        bail!("invalid passkey name");
    }
    fs::create_dir_all(dir)?;
    reject_link(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    let path = dir.join_local(name);
    reject_link(&path)?;
    let _guard = file_replace::lock(&path)?;
    reject_link(&path)?;
    let observed = Fingerprint::read(&path)?;
    if path.exists() {
        OpenOptions::new().write(true).open(&path)?;
    }
    let attempt = file_replace::observe_replacement(secret.len());
    let result = (|| -> Result<()> {
        let (temp, mut file) = create(dir, name)?;
        let result = (|| -> Result<()> {
            secure(&temp, &file)?;
            file.write_all(secret.as_bytes())
                .context("write private secret")?;
            file.sync_all()?;
            drop(file);
            reject_link(&path)?;
            if Fingerprint::read(&path)? != observed {
                bail!("secret file changed during mutation");
            }
            fs::rename(&temp, &path).context("replace private secret")?;
            Ok(())
        })();
        if result.is_err()
            && let Err(e) = fs::remove_file(&temp)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(error=%e, "could not clean private temporary file");
        }
        result
    })();
    attempt.finish(result.as_ref().copied().map_err(|error| {
        error
            .downcast_ref::<std::io::Error>()
            .map_or(std::io::ErrorKind::Other, std::io::Error::kind)
    }));
    result?;
    Ok(path)
}
fn reject_link(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => {
            bail!("managed secret symlink refused; original preserved")
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
fn create(dir: &Path, name: &str) -> Result<(PathBuf, File)> {
    loop {
        let n = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temp = dir.join_local(format!(".{name}.tmp-{}-{n}", std::process::id()));
        #[cfg(windows)]
        let opened = tasty_utils::windows_private_file::create_private(&temp);
        #[cfg(not(windows))]
        let opened = {
            let mut options = OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            options.open(&temp)
        };
        match opened {
            Ok(file) => return Ok((temp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
}
#[cfg(unix)]
fn secure(_path: &Path, file: &File) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    // Also remove any inherited ACL's effective group permissions before payload write.
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(())
}
#[cfg(windows)]
fn secure(_path: &Path, file: &File) -> Result<()> {
    if !tasty_utils::windows_private_file::is_owned_and_private(file)? {
        bail!("private secret ACL verification failed before write");
    }
    Ok(())
}
#[cfg(not(any(unix, windows)))]
fn secure(_path: &Path, _file: &File) -> Result<()> {
    bail!("private secret files unsupported on this platform")
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn wide_acl_is_replaced_with_verified_private_acl_and_no_temp_remains() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("key");
        fs::write(&path, "old fixture").unwrap();
        let wide = std::process::Command::new("icacls.exe")
            .arg(&path)
            .args(["/grant", "*S-1-1-0:(F)"])
            .output()
            .unwrap();
        assert!(wide.status.success());
        // write() verifies the actual protected ACL before the first payload byte.
        write(dir.path(), "key", "new fixture").unwrap();
        assert!(
            tasty_utils::windows_private_file::is_owned_and_private(&File::open(&path).unwrap())
                .unwrap()
        );
        assert_eq!(fs::read_to_string(path).unwrap(), "new fixture");
        assert!(
            !fs::read_dir(dir.path()).unwrap().any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".tmp-"))
        );
    }
}
