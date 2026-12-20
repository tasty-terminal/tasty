//! The administrator-owned half of an installation approval.
//!
//! The record next to the plugin files is written with the user's own rights, so by itself it
//! proves nothing. An anchor is one short value per plugin in a place only an administrator can
//! write: the digest of the approved package. Writing or clearing it is the step that needs the
//! OS prompt. No Tasty code runs elevated; the OS's own tools do the write from fixed arguments.
//!
//! - Unix: an empty directory `<base>/<scope>/<digest>` owned by root.
//! - Windows: a string value `<scope>` under one `HKEY_LOCAL_MACHINE` key.
use sha2::{Digest, Sha256};
use std::path::Path;

/// Value that marks a cleared anchor where the store cannot delete an entry.
pub(crate) const CLEARED: &str = "-";

/// One anchor to set or clear. Both fields are lowercase hex, so they are safe as arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    scope: String,
    digest: Option<String>,
}

impl Change {
    pub(crate) fn set(scope: String, digest: String) -> Self {
        debug_assert!(is_hex(&scope) && is_hex(&digest));
        Self {
            scope,
            digest: Some(digest),
        }
    }
    pub(crate) fn clear(scope: String) -> Self {
        debug_assert!(is_hex(&scope));
        Self {
            scope,
            digest: None,
        }
    }
    pub(crate) fn scope(&self) -> &str {
        &self.scope
    }
    /// The digest, or [`CLEARED`].
    pub(crate) fn value(&self) -> &str {
        self.digest.as_deref().unwrap_or(CLEARED)
    }
}

pub(crate) fn is_hex(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Names the anchor of one plugin in one data folder. The folder must exist, so that every
/// later spelling of its path resolves to the same name.
pub fn scope(home: &Path, id: &str) -> std::io::Result<String> {
    let home = tasty_utils::path_resolve::canonical_native(home)?;
    let mut hash = Sha256::new();
    hash.update(b"tasty plugin approval\0");
    hash.update(home.as_os_str().as_encoded_bytes());
    hash.update(b"\0");
    hash.update(id.as_bytes());
    Ok(hex::encode(hash.finalize()))
}

/// What the administrator-owned store holds for a scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Lookup {
    Absent,
    Present(String),
    /// The entry exists but is malformed or not protected by an administrator.
    Untrusted,
}

/// Debug builds skip installation approval, so they do not consult the store either.
/// Tests cannot write the administrator-owned store and exercise the check directly instead.
pub(crate) fn enforced() -> bool {
    !cfg!(debug_assertions) && !cfg!(any(test, feature = "test-support"))
}

pub(crate) fn lookup(scope: &str) -> Lookup {
    #[cfg(unix)]
    return unix::lookup_in(Path::new(unix::BASE), 0, scope);
    #[cfg(windows)]
    return windows::lookup(scope);
    #[cfg(not(any(unix, windows)))]
    {
        // No administrator-owned store exists on this platform, so the scope is unused.
        let _ = scope;
        Lookup::Untrusted
    }
}

#[cfg(unix)]
pub(crate) mod unix {
    use super::{Change, Lookup, is_hex};
    use std::ffi::OsString;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;
    use tasty_utils::local_path::LocalPathExt as _;

    #[cfg(target_os = "macos")]
    pub(crate) const BASE: &str = "/Library/Application Support/Tasty/plugin-approvals";
    #[cfg(not(target_os = "macos"))]
    pub(crate) const BASE: &str = "/var/lib/tasty/plugin-approvals";

    /// Run by `/bin/sh` as root. `$1` is the base folder, then scope and value pairs.
    /// It contains no single quote, so one pair of single quotes carries it through another shell.
    pub(crate) const SCRIPT: &str = "set -eu; umask 022; base=$1; shift; /bin/mkdir -p -- \"$base\"; \
        while [ \"$#\" -ge 2 ]; do /bin/rm -rf -- \"$base/$1\"; \
        [ \"$2\" = - ] || /bin/mkdir -p -- \"$base/$1/$2\"; shift 2; done";

    /// Arguments after the interpreter: `-c`, the script, a name for `$0`, and the data.
    pub(crate) fn arguments(base: &Path, changes: &[Change]) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec![
            "-c".into(),
            SCRIPT.into(),
            "tasty-plugin-approval".into(),
            base.into(),
        ];
        for change in changes {
            args.push(change.scope().into());
            args.push(change.value().into());
        }
        args
    }

    /// A real directory that only `owner` can change.
    fn protected(path: &Path, owner: u32) -> std::io::Result<bool> {
        let meta = std::fs::symlink_metadata(path)?;
        Ok(meta.is_dir() && meta.uid() == owner && meta.mode() & 0o022 == 0)
    }

    /// `owner` is root outside tests. The base folder and its parent are created by the same
    /// privileged write, so they are checked like the entry itself.
    pub(crate) fn lookup_in(base: &Path, owner: u32, scope: &str) -> Lookup {
        if !is_hex(scope) {
            return Lookup::Untrusted;
        }
        let entry = base.join_local(scope);
        match std::fs::symlink_metadata(&entry) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Lookup::Absent,
            Err(_) => return Lookup::Untrusted,
            Ok(_) => {}
        }
        let parent = base.parent().unwrap_or(base);
        for dir in [parent, base, entry.as_path()] {
            if !protected(dir, owner).unwrap_or(false) {
                return Lookup::Untrusted;
            }
        }
        let Ok(children) = std::fs::read_dir(&entry) else {
            return Lookup::Untrusted;
        };
        let mut found = None;
        for child in children {
            let Ok(child) = child else {
                return Lookup::Untrusted;
            };
            let Some(name) = child.file_name().to_str().map(str::to_owned) else {
                return Lookup::Untrusted;
            };
            if found.is_some()
                || !is_hex(&name)
                || !protected(&child.path(), owner).unwrap_or(false)
            {
                return Lookup::Untrusted;
            }
            found = Some(name);
        }
        found.map_or(Lookup::Absent, Lookup::Present)
    }
}

#[cfg(windows)]
pub(crate) mod windows {
    use super::{CLEARED, Change, Lookup, is_hex};
    use windows_sys::Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{
            HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
        },
    };

    /// Under `HKEY_LOCAL_MACHINE`. Only administrators can create or change keys there.
    pub(crate) const KEY: &str = r"SOFTWARE\Tasty\PluginApprovals";
    /// `cmd.exe` refuses longer command lines.
    const COMMAND_LIMIT: usize = 8000;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub(crate) fn lookup(scope: &str) -> Lookup {
        if !is_hex(scope) {
            return Lookup::Untrusted;
        }
        let (key, name) = (wide(KEY), wide(scope));
        // 64 hex digits and a terminator fit; anything longer is not an anchor.
        let mut buffer = [0u16; 80];
        let mut bytes = std::mem::size_of_val(&buffer) as u32;
        // SAFETY: both names are NUL-terminated and the buffer is writable for `bytes` bytes.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Lookup::Absent;
        }
        if status != ERROR_SUCCESS {
            return Lookup::Untrusted;
        }
        let length = (bytes as usize / 2).min(buffer.len());
        let text = String::from_utf16_lossy(&buffer[..length]);
        let text = text.trim_end_matches('\0');
        if text == CLEARED {
            Lookup::Absent
        } else if is_hex(text) {
            Lookup::Present(text.to_owned())
        } else {
            Lookup::Untrusted
        }
    }

    /// The parameters for `cmd.exe`. `reg` is named by its full path, because an elevated
    /// shell would otherwise search the current folder and the user's `PATH` first.
    pub(crate) fn parameters(system: &str, changes: &[Change]) -> Result<String, String> {
        let mut chain = String::new();
        for change in changes {
            if !chain.is_empty() {
                chain.push_str(" && ");
            }
            chain.push_str(&format!(
                "\"{system}\\reg.exe\" add \"HKLM\\{KEY}\" /v {} /t REG_SZ /d {} /f /reg:64 >nul",
                change.scope(),
                change.value()
            ));
        }
        let parameters = format!("/d /s /c \"{chain}\"");
        if parameters.len() > COMMAND_LIMIT {
            return Err("too many plugins for one approval".into());
        }
        Ok(parameters)
    }
}

#[cfg(test)]
mod tests;
