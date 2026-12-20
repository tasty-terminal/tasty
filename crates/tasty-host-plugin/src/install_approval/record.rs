//! A staged package can produce an install record only after its own prompt succeeds.
//! The caller owns the directory swap. Persist after the swap, before enabling the plugin.
//!
//! The record lists the approved files but is written with the user's own rights. What makes
//! it an approval is the anchor the prompt wrote: the digest of the same package in the
//! administrator-owned store ([`super::anchor`]).
use super::{ApprovalReply, Operation, Origin, Request, anchor};
use crate::package_files::PackageFiles;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};
use tasty_plugin_manifest::Manifest;
use tasty_utils::file_replace;
use tasty_utils::local_path::LocalPathExt as _;

const FORMAT: u32 = 1;
const TARGET: &str = env!("TASTY_ARTIFACT_TARGET");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Install,
    Update,
}

#[derive(Serialize, Deserialize)]
struct Record {
    format: u32,
    action: Action,
    plugin_id: String,
    version: String,
    target: String,
    approved_unix_seconds: u64,
    files: PackageFiles,
}

/// The file name is independent of the filesystem's case folding and path rules.
fn location(home: &Path, id: &str) -> PathBuf {
    home.join_local("plugin-approvals").join_local(format!(
        "{}.json",
        hex::encode(Sha256::digest(id.as_bytes()))
    ))
}

/// The value an anchor holds for a package: its identity, version, build target and every file.
/// The approval time and the install/update distinction are not part of it.
fn seal(id: &str, version: &str, files: &PackageFiles) -> Result<String> {
    let bytes = serde_json::to_vec(&(FORMAT, id, version, TARGET, files))?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

#[derive(Clone)]
struct Staged {
    dir: PathBuf,
    version: String,
    files: PackageFiles,
}

pub struct Review {
    request: Request,
    action: Action,
    home: PathBuf,
    staged: BTreeMap<String, Staged>,
}

/// One anchor per package of `request`, in the request's own order.
fn bind(request: &Request, home: &Path, staged: &BTreeMap<String, Staged>) -> Result<()> {
    let changes = request
        .packages()
        .keys()
        .map(|id| {
            let item = staged
                .get(id)
                .context("package is outside the reviewed set")?;
            Ok(anchor::Change::set(
                anchor::scope(home, id)?,
                seal(id, &item.version, &item.files)?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    request.bind(changes)
}

/// An item excluded before the prompt, with its staging path and diagnostic.
#[derive(Debug)]
pub struct Refusal {
    pub dir: PathBuf,
    pub reason: String,
}

impl Staged {
    fn read(dir: &Path) -> Result<(String, Self)> {
        let files = PackageFiles::capture(dir)?;
        let manifest = Manifest::load_for_host(dir)?;
        crate::official::admit_plugin_id(&manifest.id)?;
        if let crate::trust_verdict::TrustVerdict::Mismatch(reason) =
            crate::trust_verdict::judge_signature_with(
                dir,
                &crate::known_plugins::KnownPlugins::default(),
            )
        {
            anyhow::bail!("{reason}");
        }
        ensure!(
            files == PackageFiles::capture(dir)?,
            "files changed during review"
        );
        Ok((
            manifest.id,
            Self {
                dir: dir.to_owned(),
                version: manifest.version,
                files,
            },
        ))
    }
}

impl Review {
    /// Empty batches never yield a prompt. Rejected packages are reported individually.
    /// `home` is the data folder the packages are installed under; it must already exist.
    pub fn prepare(
        operation: Operation,
        origin: Origin,
        home: &Path,
        dirs: impl IntoIterator<Item = PathBuf>,
    ) -> Result<(Option<Self>, Vec<Refusal>)> {
        let action = match operation {
            Operation::Install => Action::Install,
            Operation::Update => Action::Update,
            Operation::Remove => anyhow::bail!("removal cannot produce an installation record"),
        };
        let mut staged = BTreeMap::new();
        let mut refused = Vec::new();
        for dir in dirs {
            match Staged::read(&dir) {
                Ok((id, item)) => {
                    ensure!(
                        staged.insert(id.clone(), item).is_none(),
                        "duplicate plugin ID: {id}"
                    );
                }
                Err(err) => refused.push(Refusal {
                    dir,
                    reason: format!("{err:#}"),
                }),
            }
        }
        if staged.is_empty() {
            return Ok((None, refused));
        }
        let packages = staged
            .iter()
            .map(|(id, item)| (id.clone(), item.version.clone()))
            .collect();
        let request = Request::new(operation, origin, packages);
        bind(&request, home, &staged)?;
        Ok((
            Some(Self {
                request,
                action,
                home: home.to_owned(),
                staged,
            }),
            refused,
        ))
    }

    /// Keep only the user-selected entries. Never substitute another version or refresh
    /// the file inventory between the displayed review and the OS prompt.
    pub fn select(&self, request: Request) -> Result<Self> {
        ensure!(
            request.operation() == self.request.operation()
                && request.origin() == self.request.origin()
                && !request.packages().is_empty(),
            "invalid package selection"
        );
        for (id, version) in request.packages() {
            let item = self
                .staged
                .get(id)
                .context("selection is outside the reviewed set")?;
            ensure!(
                item.version == *version && PackageFiles::capture(&item.dir)? == item.files,
                "{id} changed after review"
            );
        }
        let staged = self
            .staged
            .iter()
            .filter(|(id, _)| request.packages().contains_key(*id))
            .map(|(id, item)| (id.clone(), item.clone()))
            .collect();
        bind(&request, &self.home, &staged)?;
        Ok(Self {
            request,
            action: self.action,
            home: self.home.clone(),
            staged,
        })
    }

    pub fn request(&self) -> &Request {
        &self.request
    }

    /// Consume this review. A retry must start with a new capture and a new OS prompt.
    pub fn complete(self, reply: ApprovalReply) -> Result<Vec<Approved>> {
        self.request.require_approved(reply)?;
        let approved_unix_seconds =
            tasty_utils::time::since_epoch(tasty_utils::time::now_system())?.as_secs();
        self.staged
            .into_iter()
            .map(|(id, item)| {
                ensure!(
                    PackageFiles::capture(&item.dir)? == item.files,
                    "plugin {id} changed after review"
                );
                Ok(Approved {
                    staged: item.dir,
                    record: Record {
                        format: FORMAT,
                        action: self.action,
                        plugin_id: id,
                        version: item.version,
                        target: TARGET.into(),
                        approved_unix_seconds,
                        files: item.files,
                    },
                })
            })
            .collect()
    }
}

pub struct Approved {
    staged: PathBuf,
    record: Record,
}

impl Approved {
    pub fn verify_staged(&self) -> Result<()> {
        ensure!(
            PackageFiles::capture(&self.staged)? == self.record.files,
            "approved staging directory changed"
        );
        Ok(())
    }

    pub fn retained_bytes(&self) -> usize {
        self.staged
            .as_os_str()
            .len()
            .saturating_add(serde_json::to_vec(&self.record).map_or(usize::MAX, |v| v.len()))
    }

    pub fn id(&self) -> &str {
        &self.record.plugin_id
    }
    pub fn staged(&self) -> &Path {
        &self.staged
    }
    /// Never replace a previous approval with the bytes of an unreviewed copy.
    pub fn persist(self, home: &Path, installed: &Path) -> Result<()> {
        let path = location(home, self.id());
        fs::create_dir_all(path.parent().context("approval directory unavailable")?)?;
        let _guard = file_replace::lock(&path)?;
        self.write_locked(&path, installed)
    }

    fn write_locked(&self, path: &Path, installed: &Path) -> Result<()> {
        ensure!(
            PackageFiles::capture(installed)? == self.record.files,
            "installed files differ from approved package"
        );
        file_replace::replace_with(
            path,
            &serde_json::to_vec(&self.record)?,
            file_replace::Options {
                new_mode: Some(0o600),
                sync: true,
            },
        )?;
        Ok(())
    }
}

/// Publish the records of a fresh bundle while the caller holds the profile write lock.
/// A missing install directory does not imply that its old record is missing too.
pub fn persist_bundle(home: &Path, mut items: Vec<Approved>) -> Result<()> {
    items.sort_by(|a, b| a.id().cmp(b.id()));
    ensure!(
        items.windows(2).all(|pair| pair[0].id() != pair[1].id()),
        "duplicate bundle item"
    );
    let mut undo = Vec::new();
    let result = (|| -> Result<()> {
        for item in items {
            let path = location(home, item.id());
            fs::create_dir_all(path.parent().context("approval directory unavailable")?)?;
            let guard = file_replace::lock(&path)?;
            let old = match fs::read(&path) {
                Ok(bytes) => Some(bytes),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            };
            item.write_locked(&path, &home.join_local("plugins").join_local(item.id()))?;
            undo.push((path, old, guard));
        }
        Ok(())
    })();
    if let Err(mut error) = result {
        for (path, old, _guard) in undo.into_iter().rev() {
            let restored = match old {
                Some(bytes) => file_replace::replace_with(
                    &path,
                    &bytes,
                    file_replace::Options {
                        new_mode: Some(0o600),
                        sync: true,
                    },
                ),
                None => file_replace::remove(&path),
            };
            if let Err(e) = restored {
                error = anyhow::anyhow!("{error}; failed to restore {}: {e}", path.display());
            }
        }
        return Err(error);
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Missing,
    Damaged,
    Changed,
    Approved,
}

/// A missing or malformed record is never reconstructed from the files it would approve.
pub fn check(home: &Path, dir: &Path, id: &str) -> Status {
    check_against(home, dir, id, anchor::enforced().then_some(&anchor::lookup))
}

/// With `lookup`, the record counts only if the administrator-owned store holds its seal.
fn check_against(
    home: &Path,
    dir: &Path,
    id: &str,
    lookup: Option<&dyn Fn(&str) -> anchor::Lookup>,
) -> Status {
    let path = location(home, id);
    let bytes = match fs::read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Status::Missing,
        Err(_) => return Status::Damaged,
        Ok(data) => data,
    };
    let Ok(record) = serde_json::from_slice::<Record>(&bytes) else {
        return Status::Damaged;
    };
    if record.format != FORMAT
        || record.plugin_id != id
        || record.target != TARGET
        || record.approved_unix_seconds == 0
    {
        return Status::Damaged;
    }
    let Ok(manifest) = Manifest::load(dir) else {
        return Status::Changed;
    };
    if manifest.id != id {
        return Status::Damaged;
    }
    if record.version != manifest.version
        || !PackageFiles::capture(dir).is_ok_and(|files| files == record.files)
    {
        return Status::Changed;
    }
    let Some(lookup) = lookup else {
        return Status::Approved;
    };
    let (Ok(scope), Ok(seal)) = (
        anchor::scope(home, id),
        seal(id, &record.version, &record.files),
    ) else {
        return Status::Damaged;
    };
    match lookup(&scope) {
        anchor::Lookup::Present(anchored) if anchored == seal => Status::Approved,
        // The files and the record agree with each other but not with what was approved.
        anchor::Lookup::Present(_) => Status::Changed,
        anchor::Lookup::Absent => Status::Missing,
        anchor::Lookup::Untrusted => Status::Damaged,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Missing,
    Changed,
    Damaged,
}
impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Changed => "plugin files differ from the approved installation",
            Self::Missing => "plugin approval record missing",
            Self::Damaged => "plugin approval record invalid",
        })
    }
}
impl std::error::Error for Problem {}

/// Check at discovery and immediately before spawning, including retries.
pub fn require_current(dir: &Path, id: &str) -> Result<(), Problem> {
    if cfg!(debug_assertions) {
        return Ok(());
    }
    let home = dir
        .parent()
        .filter(|p| p.file_name() == Some(std::ffi::OsStr::new("plugins")))
        .and_then(Path::parent)
        .ok_or(Problem::Damaged)?;
    match check(home, dir, id) {
        Status::Approved => Ok(()),
        Status::Missing => Err(Problem::Missing),
        Status::Changed => Err(Problem::Changed),
        Status::Damaged => Err(Problem::Damaged),
    }
}

pub(crate) fn revision(home: &Path, id: &str) -> io::Result<[u8; 32]> {
    Ok(Sha256::digest(fs::read(location(home, id))?).into())
}

pub fn forget(home: &Path, id: &str) -> io::Result<()> {
    let path = location(home, id);
    if !path.try_exists()? {
        return Ok(());
    }
    let _guard = file_replace::lock(&path)?;
    file_replace::remove(&path)
}

#[cfg(test)]
mod tests;
