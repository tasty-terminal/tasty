//! Process-local handoff between a plugin operation and its OS prompt.
//! A reply is meaningful only to the request that created it. These types
//! deliberately have no wire or persistence representation.
pub mod os;
pub mod record;
pub mod window;

use tasty_utils::local_path::LocalPathExt as _;

/// Holds the plugin file lock until it is dropped.
#[derive(Debug)]
#[must_use = "dropping the guard releases the plugin file lock"]
pub struct FileLock {
    _file: std::fs::File,
}

// On Unix a child started by another thread holds a duplicate of the descriptor until exec.
// Closing ours alone would leave the lock held for that moment, and the next nonblocking
// attempt would fail although nobody is changing plugin files.
#[cfg(unix)]
impl Drop for FileLock {
    fn drop(&mut self) {
        if let Err(error) = self._file.unlock() {
            tracing::warn!(%error, "could not release the plugin file lock before close");
        }
    }
}

/// A short, nonblocking commit barrier. A prompt never holds the server's launch path.
pub fn file_lock(home: &std::path::Path, writing: bool) -> anyhow::Result<FileLock> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join_local("plugin-files.lock"))?;
    if writing {
        file.try_lock()?;
    } else {
        file.try_lock_shared()?;
    }
    Ok(FileLock { _file: file })
}

use std::{collections::BTreeMap, sync::Arc};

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
        }))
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
