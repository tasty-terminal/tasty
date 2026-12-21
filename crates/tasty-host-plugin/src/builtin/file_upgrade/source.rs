//! Bind the signed-manifest scope of the selected plugin across retirement.
use sha2::{Digest, Sha256};
use std::{
    io,
    path::{Path, PathBuf},
};
use tasty_utils::local_path::LocalPathExt as _;

pub(super) struct PreparedSource {
    canonical: PathBuf,
    manifest: [u8; 32],
    signature: Option<[u8; 32]>,
}
impl PreparedSource {
    pub(super) fn capture(source: &Path) -> io::Result<Self> {
        Ok(Self {
            canonical: tasty_utils::path_resolve::canonical_native(source)?,
            manifest: required_digest(&source.join_local("tasty-plugin.toml"))?,
            signature: optional_digest(&source.join_local("tasty-plugin.toml.sig"))?,
        })
    }
    pub(super) fn validate(&self, source: &Path) -> io::Result<()> {
        if tasty_utils::path_resolve::canonical_native(source)? != self.canonical {
            return Err(changed());
        }
        self.validate_manifest(source)
    }
    pub(super) fn validate_manifest(&self, directory: &Path) -> io::Result<()> {
        if required_digest(&directory.join_local("tasty-plugin.toml"))? != self.manifest
            || optional_digest(&directory.join_local("tasty-plugin.toml.sig"))? != self.signature
        {
            return Err(changed());
        }
        Ok(())
    }
    pub(super) fn retained_bytes(&self) -> usize {
        self.canonical
            .as_os_str()
            .len()
            .saturating_add(std::mem::size_of::<Self>())
    }
}
fn changed() -> io::Error {
    io::Error::other("prepared builtin source changed; prepare the upgrade again")
}
fn required_digest(path: &Path) -> io::Result<[u8; 32]> {
    optional_digest(path)?.ok_or_else(|| io::Error::other("prepared builtin manifest unavailable"))
}
fn optional_digest(path: &Path) -> io::Result<Option<[u8; 32]>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(Sha256::digest(bytes).into())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io::Error::new(
            error.kind(),
            "prepared builtin source read failed",
        )),
    }
}
