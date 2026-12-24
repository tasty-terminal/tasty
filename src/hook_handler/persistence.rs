//! The process hook registry owns the original file observation and disk revisions.
#[cfg(test)]
#[path = "tests/persistence_tests.rs"]
mod tests;

use std::path::{Path, PathBuf};

#[cfg(feature = "gui")]
use super::{HookHandlerContribution, HookHandlerId, HookHandlerOwner};
use super::{HookHandlerRegistry, parse_user_handler_section};
use crate::core::file_snapshot::{
    Document, Submit,
    tracker::{Ticket, Tracker},
};

pub(super) struct UserFile {
    path: PathBuf,
    original: toml::Table,
    tracker: Tracker,
}

/// What [`HookHandlerRegistry::user_config_snapshot`] took.
#[cfg(feature = "gui")]
pub(crate) struct UserConfigSnapshot(Vec<(HookHandlerId, HookHandlerContribution)>);

/// A reload that has not read the file yet.
pub(crate) struct Reload {
    path: PathBuf,
    revision: u64,
}
pub(crate) struct ReloadedFile {
    reload: Reload,
    original: toml::Table,
    decls: Vec<super::UserHookHandlerSettingsDecl>,
    document: std::sync::Arc<Document>,
    exists: bool,
    bytes: usize,
}
impl ReloadedFile {
    pub(crate) fn found(&self) -> bool {
        self.exists
    }
    pub(crate) fn weight(&self) -> usize {
        self.bytes.saturating_add(std::mem::size_of::<Self>())
    }
}
impl Reload {
    pub(crate) fn read(self) -> ReloadedFile {
        tasty_utils::loop_thread::assert_may_wait("hook handler file read");
        let mut exists = false;
        let mut bytes = 0;
        let ((original, decls), document) = Document::load_with(self.path.clone(), |text| {
            exists = text.is_some();
            let text = text.unwrap_or("");
            let original = toml::from_str::<toml::Table>(text).map_err(|e| e.to_string())?;
            let decls = parse_user_handler_section(text).map_err(|e| e.to_string())?;
            bytes = text.len();
            Ok((original, decls))
        });
        ReloadedFile {
            reload: self,
            original,
            decls,
            document,
            exists,
            bytes,
        }
    }
}

impl HookHandlerRegistry {
    pub(super) fn load_file(&self, path: &Path) {
        let (original, document) = Document::load_with(path.to_owned(), |text| {
            let text = text.unwrap_or("");
            let original = toml::from_str::<toml::Table>(text).map_err(|e| e.to_string())?;
            let decls = parse_user_handler_section(text).map_err(|e| e.to_string())?;
            let mut inner = self.lock_write();
            for decl in decls {
                super::install_user(&mut inner, decl);
            }
            inner.dirty = true;
            Ok(original)
        });
        document.report_load_error("hook-handlers.toml");
        *self.file.lock().unwrap() = Some(UserFile {
            path: path.to_owned(),
            original,
            tracker: Tracker::new("hook-handlers", document),
        });
    }

    pub(crate) fn submit_file(
        &self,
        sink: Option<Submit>,
        notify: bool,
    ) -> Result<(PathBuf, Ticket), String> {
        let file = self.file.lock().unwrap();
        let file = file
            .as_ref()
            .ok_or("hook handler file was not initialized")?;
        file.tracker.replace_sink(sink);
        let bytes = self.try_export_user_config().and_then(|text| {
            let mut original = file.original.clone();
            let exported = toml::from_str::<toml::Table>(&text).map_err(|e| e.to_string())?;
            original.remove("handler");
            original.extend(exported);
            toml::to_string_pretty(&original)
                .map(String::into_bytes)
                .map_err(|e| e.to_string())
        });
        Ok((
            file.path.clone(),
            file.tracker.update_with_receipt(bytes, notify),
        ))
    }

    /// The user handlers as they are in memory. A handler that has no file text is kept too.
    #[cfg(feature = "gui")]
    pub(crate) fn user_config_snapshot(&self) -> UserConfigSnapshot {
        let inner = self.lock_read();
        let users = inner.contributions.iter().filter_map(|(id, contribs)| {
            let user = contribs
                .iter()
                .find(|c| matches!(c.owner, HookHandlerOwner::User))?;
            Some((id.clone(), user.clone()))
        });
        UserConfigSnapshot(users.collect())
    }

    /// Puts back only the user handlers; host and plugin handlers stay as they are now.
    #[cfg(feature = "gui")]
    pub(crate) fn restore_user_config(&self, snapshot: UserConfigSnapshot) {
        let mut inner = self.lock_write();
        Self::purge_user_owned(&mut inner);
        for (id, user) in snapshot.0 {
            super::push_contribution(&mut inner, id, user);
        }
        inner.dirty = true;
    }

    pub(crate) fn poll_file(&self) -> Vec<String> {
        self.file
            .lock()
            .unwrap()
            .as_ref()
            .map(|f| f.tracker.poll())
            .unwrap_or_default()
    }
    pub(crate) fn file_status(&self) -> Option<(u64, u64, usize)> {
        self.file
            .lock()
            .unwrap()
            .as_ref()
            .map(|f| f.tracker.status())
    }
    pub(crate) fn file_dirty_age_us(&self) -> Option<u64> {
        self.file
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|file| file.tracker.dirty_age_us())
    }
    pub(crate) fn before_file_shutdown(&self) {
        if let Some(file) = self.file.lock().unwrap().as_ref() {
            file.tracker.retry_latest_before_shutdown();
        }
    }
    pub(crate) fn finish_file_shutdown(&self) -> Option<(u64, u64)> {
        self.file
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|f| f.tracker.finish_shutdown())
    }
    /// The file to read for a reload, refused while a save of it is pending. Reading it takes no
    /// registry lock, so [`Reload::read`] can run on a worker and [`Self::finish_reload`] on the
    /// main loop.
    pub(crate) fn begin_reload(&self) -> Result<Reload, String> {
        let file = self.file.lock().unwrap();
        let (revision, path) = Self::reloadable(file.as_ref())?;
        Ok(Reload {
            path: path.to_owned(),
            revision,
        })
    }

    #[cfg(test)]
    pub(crate) fn reload_file(&self) -> Result<PathBuf, String> {
        self.finish_reload(self.begin_reload()?.read())
    }

    pub(crate) fn finish_reload(&self, read: ReloadedFile) -> Result<PathBuf, String> {
        let ReloadedFile {
            reload: Reload { path, revision },
            original,
            decls,
            document,
            ..
        } = read;
        if let Some(error) = document.load_error() {
            return Err(error);
        }
        let mut file = self.file.lock().unwrap();
        // A save accepted during the read would be lost under the older contents.
        if Self::reloadable(file.as_ref())?.0 != revision {
            return Err("hook handlers changed during the reload; retry".into());
        }
        self.replace_user_decls(decls);
        *file = Some(UserFile {
            path: path.clone(),
            original,
            tracker: Tracker::loaded("hook-handlers", document, revision + 1),
        });
        Ok(path)
    }

    fn reloadable(file: Option<&UserFile>) -> Result<(u64, &Path), String> {
        let file = file.ok_or("hook handler file was not initialized")?;
        let (revision, _, pending) = file.tracker.status();
        if pending != 0 {
            return Err("hook handler saves are pending; retry reload after completion".into());
        }
        Ok((revision, &file.path))
    }
}
