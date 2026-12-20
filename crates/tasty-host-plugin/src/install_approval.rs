//! Process-local handoff between a plugin operation and its OS prompt.
//! A reply is meaningful only to the request that created it. These types
//! deliberately have no wire or persistence representation.
//!
//! The prompt is not a question with a yes or no answer. It is the privileged write of the
//! request's anchors ([`anchor`]), which the OS allows only after authentication. A request
//! without anchors cannot be approved.
pub mod anchor;
pub mod os;
pub mod record;

use anyhow::Context as _;
use tasty_utils::local_path::LocalPathExt as _;

/// Holds a plugin lock file until it is dropped.
#[derive(Debug)]
#[must_use = "dropping the guard releases the plugin lock"]
pub struct FileLock {
    _file: std::fs::File,
}

// On Unix a child started by another thread holds a duplicate of the descriptor until exec.
// Closing ours alone would leave the lock held for that moment, and the next nonblocking
// attempt would fail although nobody holds the lock.
#[cfg(unix)]
impl Drop for FileLock {
    fn drop(&mut self) {
        if let Err(error) = self._file.unlock() {
            tracing::warn!(%error, "could not release a plugin lock before close");
        }
    }
}

/// A short, nonblocking commit barrier. A prompt never holds the server's launch path.
pub fn file_lock(home: &std::path::Path, writing: bool) -> anyhow::Result<FileLock> {
    let file = open_lock(home, "plugin-files.lock")?;
    if writing {
        file.try_lock()?;
    } else {
        file.try_lock_shared()?;
    }
    Ok(FileLock { _file: file })
}

/// Lets one terminal change plugins at a time. Nonblocking, and held through its prompts.
pub fn terminal_lock(home: &std::path::Path) -> anyhow::Result<FileLock> {
    let file = open_lock(home, "plugin-terminal.lock")?;
    file.try_lock()
        .context("another plugin operation is in progress")?;
    Ok(FileLock { _file: file })
}

fn open_lock(home: &std::path::Path, name: &str) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join_local(name))
}

use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Install,
    Update,
    Remove,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Host,
    CliTerminal,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthResult {
    Approved,
    Cancelled,
    Failed(String),
    Unavailable(String),
}

#[derive(Debug, Clone)]
pub struct Request(Arc<Batch>);

#[derive(Debug)]
struct Batch {
    operation: Operation,
    origin: Origin,
    packages: BTreeMap<String, String>,
    /// What the prompt writes. Set once by whoever knows the data folder and the packages.
    anchors: OnceLock<Vec<anchor::Change>>,
}

#[derive(Debug)]
pub struct ApprovalReply {
    batch: Arc<Batch>,
    result: AuthResult,
}

impl Request {
    pub fn new(operation: Operation, origin: Origin, packages: BTreeMap<String, String>) -> Self {
        Self(Arc::new(Batch {
            operation,
            origin,
            packages,
            anchors: OnceLock::new(),
        }))
    }

    /// A removal clears the anchor of every package it names under `home`.
    pub fn removal(
        origin: Origin,
        home: &std::path::Path,
        packages: BTreeMap<String, String>,
    ) -> anyhow::Result<Self> {
        let request = Self::new(Operation::Remove, origin, packages);
        let changes = request
            .packages()
            .keys()
            .map(|id| Ok(anchor::Change::clear(anchor::scope(home, id)?)))
            .collect::<std::io::Result<Vec<_>>>()?;
        request.bind(changes)?;
        Ok(request)
    }

    /// Attach the anchors this request's prompt writes. They cannot be replaced afterwards.
    pub(crate) fn bind(&self, changes: Vec<anchor::Change>) -> anyhow::Result<()> {
        anyhow::ensure!(
            changes.len() == self.0.packages.len(),
            "approval anchors do not match the request"
        );
        self.0
            .anchors
            .set(changes)
            .map_err(|_| anyhow::anyhow!("approval request is already bound"))
    }

    /// The anchors to write, one per package. `None` until the request is bound.
    pub fn anchors(&self) -> Option<&[anchor::Change]> {
        self.0.anchors.get().map(Vec::as_slice)
    }

    pub fn operation(&self) -> Operation {
        self.0.operation
    }
    pub fn origin(&self) -> Origin {
        self.0.origin
    }
    pub fn packages(&self) -> &BTreeMap<String, String> {
        &self.0.packages
    }

    /// Keep whole id/version pairs and flag omissions within the prompt's
    /// byte budget. The complete batch is still available to the review UI.
    pub fn summary(&self, limit: usize) -> String {
        let mut text = String::new();
        let mut previous = 0;
        for (id, version) in self.packages() {
            let separator = if text.is_empty() { "" } else { ", " };
            let extra = separator.len() + id.len() + 1 + version.len();
            if text.len() + extra > limit {
                let mark = "…";
                if limit < mark.len() {
                    return ".".repeat(limit);
                }
                if text.len() + mark.len() > limit {
                    text.truncate(previous);
                }
                text.push_str(mark);
                break;
            }
            previous = text.len();
            text.push_str(separator);
            text.push_str(id);
            text.push(' ');
            text.push_str(version);
        }
        text
    }

    pub fn finish(self, result: AuthResult) -> ApprovalReply {
        ApprovalReply {
            batch: self.0,
            result,
        }
    }

    pub fn inspect<'a>(&self, reply: &'a ApprovalReply) -> Option<&'a AuthResult> {
        Arc::ptr_eq(&self.0, &reply.batch).then_some(&reply.result)
    }

    pub fn require_approved(&self, reply: ApprovalReply) -> anyhow::Result<()> {
        match self.accept(reply) {
            Some(AuthResult::Approved) => Ok(()),
            Some(AuthResult::Failed(reason)) => {
                anyhow::bail!("{}", tasty_i18n::t_fmt("plugin_auth.failed", &reason))
            }
            Some(AuthResult::Unavailable(reason)) => {
                anyhow::bail!("{}", tasty_i18n::t_fmt("plugin_auth.unavailable", &reason))
            }
            Some(AuthResult::Cancelled) => {
                anyhow::bail!("{}", tasty_i18n::t("plugin_auth.canceled"))
            }
            None => anyhow::bail!("approval belongs to another request"),
        }
    }

    pub fn accept(&self, reply: ApprovalReply) -> Option<AuthResult> {
        Arc::ptr_eq(&self.0, &reply.batch).then_some(reply.result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request() -> Request {
        Request::new(
            Operation::Update,
            Origin::CliTerminal,
            BTreeMap::from([
                ("alpha".into(), "1".into()),
                ("beta".into(), "2".into()),
                ("한글".into(), "3".into()),
            ]),
        )
    }
    /// A duplicated descriptor stands in for the copy a child process holds between fork and exec.
    #[cfg(unix)]
    #[test]
    fn a_dropped_lock_is_free_while_a_child_still_holds_the_descriptor() {
        let home = tempfile::tempdir().unwrap();
        for writing in [false, true] {
            let lock = file_lock(home.path(), writing).unwrap();
            let inherited = lock._file.try_clone().unwrap();
            assert!(file_lock(home.path(), true).is_err(), "writing={writing}");
            drop(lock);
            let next = file_lock(home.path(), true);
            assert!(next.is_ok(), "writing={writing}: {next:?}");
            drop(inherited);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_dropped_terminal_lock_is_free_while_a_child_still_holds_the_descriptor() {
        let home = tempfile::tempdir().unwrap();
        let lock = terminal_lock(home.path()).unwrap();
        let inherited = lock._file.try_clone().unwrap();
        let refused = terminal_lock(home.path()).unwrap_err();
        assert_eq!(
            refused.to_string(),
            "another plugin operation is in progress"
        );
        drop(lock);
        let next = terminal_lock(home.path());
        assert!(next.is_ok(), "{next:?}");
        drop(inherited);
    }

    #[test]
    fn a_prompt_is_bounded_without_splitting_an_entry() {
        let req = request();
        let full = req.summary(256);
        assert_eq!(full, "alpha 1, beta 2, 한글 3");
        for limit in 0..full.len() {
            let text = req.summary(limit);
            assert!(text.len() <= limit);
            if limit >= 3 {
                assert!(text.ends_with('…'));
            }
        }
        assert_eq!(req.summary(10), "alpha 1…");
        assert_eq!(req.packages().len(), 3);
    }

    #[test]
    fn identical_batches_still_require_independent_replies() {
        let first = request();
        let second = request();
        assert_eq!(second.accept(first.finish(AuthResult::Approved)), None);
        assert_eq!(
            second.accept(second.clone().finish(AuthResult::Cancelled)),
            Some(AuthResult::Cancelled)
        );
    }
}
