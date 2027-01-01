use super::{hub_install::HubProgress, os_approval};
use crate::{
    app::{
        App,
        command::{CoreEvent, PluginRegistryChange},
        plugins::plugin_file_lifecycle::Failure,
    },
    plugin,
};
use serde_json::{Value, json};
use tasty_host_plugin::{
    PluginsConfig, displaced, file_persistence::ConfigUpdate, manager::file_config::ConfigChange,
    package_files::PackageFiles,
};
use tasty_utils::local_path::LocalPathExt as _;

struct ReviewedRemoval {
    files: PackageFiles,
    bytes: usize,
}

type Finish = Box<dyn FnOnce(&mut App, Result<Value, Failure>)>;
impl App {
    /// 플러그인 창과 IPC·CLI 요청의 제거. 요청마다 OS 인증을 받는다.
    pub(crate) fn enqueue_plugin_remove(
        &mut self,
        id: String,
        finish: impl FnOnce(&mut App, Result<Value, Failure>) + 'static,
    ) -> Result<(), Failure> {
        self.enqueue_remove(id, None, finish)
    }

    /// Tasty Hub 목록에서 누른 제거. OS 인증이 끝나면 `progress`로도 알린다.
    pub(super) fn enqueue_watched_remove(
        &mut self,
        id: String,
        progress: HubProgress,
        finish: impl FnOnce(&mut App, Result<Value, Failure>) + 'static,
    ) -> Result<(), Failure> {
        self.enqueue_remove(id, Some(progress), finish)
    }

    fn enqueue_remove(
        &mut self,
        id: String,
        progress: Option<HubProgress>,
        finish: impl FnOnce(&mut App, Result<Value, Failure>) + 'static,
    ) -> Result<(), Failure> {
        let root =
            plugin::plugin_root().ok_or_else(|| Failure::before("plugin directory unavailable"))?;
        let home = tasty_utils::path::tasty_home()
            .ok_or_else(|| Failure::before("plugin home unavailable"))?;
        self.plugin_files.enqueue_sized(
            id.len()
                .saturating_add(root.as_os_str().len())
                .saturating_add(home.as_os_str().len()),
            move |app| app.review_plugin_remove(id, (root, home), progress, Box::new(finish)),
        )?;
        (self.services.reply_wake())();
        Ok(())
    }

    fn review_plugin_remove(
        &mut self,
        id: String,
        (root, home): (std::path::PathBuf, std::path::PathBuf),
        progress: Option<HubProgress>,
        finish: Finish,
    ) {
        if !os_approval::required() {
            return self.start_plugin_remove(id, root, home, None, finish);
        }
        let dir = root.join_local(&id);
        let key = id.clone();
        self.run_plugin_file(
            (dir.as_os_str().len() + id.len(), 0),
            move || {
                let authorize = |request| match &progress {
                    Some(progress) => progress.watch(request, os_approval::authorize),
                    None => os_approval::authorize(request),
                };
                approve_remove(&dir, &key, authorize).map_err(Failure::before)
            },
            |result| match result {
                Ok(review) => review.bytes,
                Err(e) => e.message.len(),
            },
            crate::app::plugins::plugin_file_lifecycle::classify_failure,
            move |app, result| match result.and_then(|r| r) {
                Err(err) => finish(app, Err(err)),
                Ok(review) => app.start_plugin_remove(id, root, home, Some(review), finish),
            },
        );
    }

    fn start_plugin_remove(
        &mut self,
        id: String,
        root: std::path::PathBuf,
        home: std::path::PathBuf,
        review: Option<ReviewedRemoval>,
        finish: Finish,
    ) {
        self.start_plugin_config_retained(
            ConfigChange::Enabled {
                id: id.clone(),
                enabled: false,
            },
            review.as_ref().map_or(0, |r| r.bytes),
            move |app, result| match result {
                Err(error) => finish(app, Err(error)),
                Ok(_) => app.after_plugin_retired(id.clone(), move |app, retired| match retired {
                    Ok(()) => app.remove_plugin_files(id, root, home, review, finish),
                    Err(mut error) => {
                        error.saved = Some(false);
                        finish(app, Err(after_disable(error)));
                    }
                }),
            },
        );
    }

    fn remove_plugin_files(
        &mut self,
        id: String,
        root: std::path::PathBuf,
        home: std::path::PathBuf,
        review: Option<ReviewedRemoval>,
        finish: Finish,
    ) {
        let Some(before) = self.plugin_manager.as_ref().map(|mgr| mgr.config.clone()) else {
            finish(
                self,
                Err(after_disable(Failure::before("plugin manager unavailable"))),
            );
            return;
        };
        let bytes = crate::app::files::file_writer::command::value_bytes(&before)
            .saturating_add(id.len())
            .saturating_add(review.as_ref().map_or(0, |r| r.bytes));
        let remove_id = id.clone();
        self.run_plugin_file(
            (bytes, 0),
            move || {
                remove_files(&root.join_local(&remove_id), &home, &remove_id, before, review.as_ref())
            },
            |result| match result {
                Ok(config) => crate::app::files::file_writer::command::value_bytes(config),
                Err(e) => e.message.len().saturating_add(
                    crate::app::files::file_writer::command::value_bytes(&e.details),
                ),
            },
            crate::app::plugins::plugin_file_lifecycle::classify_failure,
            move |app, result| {
                let result = match result {
                    Err(error) => Err(after_disable(error)),
                    Ok(Err(error)) => {
                        if error.applied && let Err(cleanup) = app.apply_removed(id, None) {
                            tracing::warn!(error=%cleanup.message, "partial removal cache refresh failed");
                        }
                        Err(after_disable(error))
                    }
                    Ok(Ok(config)) => app.apply_removed(id, Some(config)),
                };
                finish(app, result);
            },
        );
    }

    fn apply_removed(
        &mut self,
        id: String,
        config: Option<PluginsConfig>,
    ) -> Result<Value, Failure> {
        let mgr = crate::app::plugins::plugin_file_lifecycle::post_commit::manager_after_files(
            &mut self.plugin_manager,
            crate::app::plugins::plugin_file_lifecycle::post_commit::Stage::Removed {
                config_saved: config.is_some(),
            },
        )?;
        if let Some(config) = config {
            mgr.config = config;
        }
        mgr.replace_committed_package(&id, None);
        mgr.command_registry.unregister_plugin(&id);
        self.mark_plugin_removed(&id);
        crate::i18n::unregister_namespace(&id);
        self.services.registries.plugin_hook_events.unregister(&id);
        self.cascade_plugin_events(vec![CoreEvent::PluginRegistryChanged {
            plugin_id: id.clone(),
            change: PluginRegistryChange::Removed,
        }]);
        self.refresh_tool_registry();
        self.refresh_palette_plugin_commands();
        self.refresh_plugin_window_after_file();
        Ok(json!({"removed":id}))
    }
}

fn approve_remove(
    dir: &std::path::Path,
    id: &str,
    authorize: impl FnOnce(
        tasty_host_plugin::install_approval::Request,
    ) -> tasty_host_plugin::install_approval::ApprovalReply,
) -> anyhow::Result<ReviewedRemoval> {
    use tasty_host_plugin::install_approval::{Origin, Request};
    let files = PackageFiles::capture(dir)?;
    let manifest = crate::plugin::Manifest::load(dir)?;
    anyhow::ensure!(
        manifest.id == id && dir.file_name() == Some(std::ffi::OsStr::new(id)),
        "plugin identity changed"
    );
    let home = dir
        .parent()
        .and_then(std::path::Path::parent)
        .ok_or_else(|| anyhow::anyhow!("plugin home unavailable"))?;
    let request = Request::removal(Origin::Host, home, [(manifest.id, manifest.version)].into())?;
    request.require_approved(authorize(request.clone()))?;
    anyhow::ensure!(
        files == PackageFiles::capture(dir)?,
        "plugin changed while awaiting removal approval"
    );
    let bytes = crate::app::files::file_writer::command::value_bytes(&files);
    Ok(ReviewedRemoval { files, bytes })
}

fn remove_files(
    dir: &std::path::Path,
    home: &std::path::Path,
    id: &str,
    before: PluginsConfig,
    review: Option<&ReviewedRemoval>,
) -> Result<PluginsConfig, Failure> {
    let mut removed = false;
    let mut cleanup_started = false;
    let result = (|| {
        // A changed path kind must not redirect recursive deletion through another user's link.
        let metadata = std::fs::symlink_metadata(dir)?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(std::io::Error::other(
                "plugin path is not an owned directory",
            ));
        }
        // Retirement can take time. Keep the commit barrier through record cleanup.
        let _commit = if let Some(review) = review {
            let guard = tasty_host_plugin::install_approval::file_lock(home, true)
                .map_err(std::io::Error::other)?;
            if PackageFiles::capture(dir)? != review.files {
                return Err(std::io::Error::other(
                    "plugin changed after removal approval",
                ));
            }
            Some(guard)
        } else {
            None
        };
        cleanup_started = true;
        displaced::remove_dir_all(dir, &displaced::parking(home))?;
        removed = true;
        tasty_host_plugin::install_approval::record::forget(home, id)?;
        let mut after = before.clone();
        after.enable(id);
        if tasty_host_plugin::builtin::is_builtin_plugin(id) {
            after.mark_builtin_removed(id);
        }
        let update = ConfigUpdate::between(&before, &after)?.with_enabled_intent(id, true);
        let update = if tasty_host_plugin::builtin::is_builtin_plugin(id) {
            update.with_builtin_removed_intent(id, true)
        } else {
            update
        };
        update.execute()
    })();
    result.map_err(|error| {
        let mut details = json!({"removed":removed,"directory_cleanup_started":cleanup_started});
        if cleanup_started && !removed {
            details["directory_outcome"] = json!("unknown");
            details["outcome"] = json!("unknown");
        }
        Failure {
            message: error.to_string(),
            saved: Some(false),
            applied: removed,
            details,
            cause: None,
        }
    })
}

fn after_disable(mut error: Failure) -> Failure {
    error.applied = true;
    if !error.details.is_object() {
        error.details = json!({});
    }
    error.details["disabled"] = json!(true);
    error.details["partial"] = json!(true);
    error
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_host_plugin::install_approval::{AuthResult, Operation};
    fn package(home: &std::path::Path, id: &str) -> std::path::PathBuf {
        let dir = home.join_local(id);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join_local("tasty-plugin.toml"),
            format!(
                r#"manifest_version=1
id="{id}"
version="1.0.0"
name="removal"
api_version="1"
[entry]
type="process"
command="unused""#
            ),
        )
        .unwrap();
        dir
    }

    #[test]
    fn a_declined_or_stale_removal_cannot_start_disabling() {
        let home = tempfile::tempdir().unwrap();
        let id = "org.example.removal";
        let dir = package(home.path(), id);
        for result in [
            AuthResult::Cancelled,
            AuthResult::Unavailable("OS".into()),
            AuthResult::Failed("OS".into()),
        ] {
            assert!(
                approve_remove(&dir, id, |request| {
                    assert_eq!(request.operation(), Operation::Remove);
                    request.finish(result)
                })
                .is_err()
            );
        }
        assert!(
            approve_remove(&dir, id, |request| {
                std::fs::write(dir.join_local("unreviewed"), "new").unwrap();
                request.finish(AuthResult::Approved)
            })
            .is_err()
        );
        assert!(dir.join_local("tasty-plugin.toml").is_file());
        assert!(approve_remove(&dir, id, |request| request.finish(AuthResult::Approved)).is_ok());
    }

    #[test]
    fn retirement_preserves_changed_files_and_refuses_concurrent_writes() {
        let home = tempfile::tempdir().unwrap();
        let id = "org.example.removal";
        let dir = package(home.path(), id);
        let file = dir.join_local("unused");
        std::fs::write(&file, "first").unwrap();
        use tasty_host_plugin::install_approval::{
            Origin,
            record::{Review, Status, check},
        };
        let install = Review::prepare(Operation::Install, Origin::Host, home.path(), [dir.clone()])
            .unwrap()
            .0
            .unwrap();
        let reply = install.request().clone().finish(AuthResult::Approved);
        install
            .complete(reply)
            .unwrap()
            .pop()
            .unwrap()
            .persist(home.path(), &dir)
            .unwrap();
        assert!(matches!(check(home.path(), &dir, id), Status::Approved));
        let review = approve_remove(&dir, id, |r| r.finish(AuthResult::Approved)).unwrap();
        let remove = || {
            remove_files(
                &dir,
                home.path(),
                id,
                PluginsConfig::load_from(home.path().join_local("plugins.toml")),
                Some(&review),
            )
        };
        let lock = tasty_host_plugin::install_approval::file_lock(home.path(), true).unwrap();
        let busy = remove().unwrap_err();
        assert_eq!(busy.details["directory_cleanup_started"], false);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "first");
        drop(lock);
        std::fs::write(&file, "other").unwrap();
        let changed = remove().unwrap_err();
        assert!(changed.message.contains("changed after removal approval"));
        assert_eq!(changed.details["directory_cleanup_started"], false);
        assert_eq!(changed.details["removed"], false);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "other");
        assert_eq!(after_disable(changed).response_data()["disabled"], true);
        assert_eq!(check(home.path(), &dir, id), Status::Changed);
        std::fs::write(&file, "first").unwrap();
        assert!(matches!(check(home.path(), &dir, id), Status::Approved));
        assert!(remove().is_ok());
        assert_eq!(check(home.path(), &dir, id), Status::Missing);
        assert!(!dir.exists());
    }

    #[cfg(unix)]
    #[test]
    fn recursive_cleanup_error_retains_unknown_directory_outcome_and_known_disable() {
        use std::os::unix::fs::PermissionsExt;
        struct Restore(std::path::PathBuf);
        impl Drop for Restore {
            fn drop(&mut self) {
                if self.0.exists()
                    && let Err(error) =
                        std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700))
                {
                    tracing::warn!(%error,"owned fixture mode restore failed");
                }
            }
        }
        let home = tempfile::tempdir().unwrap();
        let directory = home.path().join_local("plugin");
        std::fs::create_dir(&directory).unwrap();
        // One child per level fixes the order: the recursive walk deletes inner/owned,
        // then fails to unlink inner from the read-only parent on every directory order.
        let protected = directory.join_local("protected");
        std::fs::create_dir(&protected).unwrap();
        let inner = protected.join_local("inner");
        std::fs::create_dir(&inner).unwrap();
        std::fs::write(inner.join_local("owned"), "owned").unwrap();
        let _restore = Restore(protected.clone());
        std::fs::set_permissions(&protected, std::fs::Permissions::from_mode(0o500)).unwrap();
        let error = remove_files(
            &directory,
            home.path(),
            "p",
            PluginsConfig::load_from(home.path().join_local("plugins.toml")),
            None,
        )
        .unwrap_err();
        assert!(
            !inner.join_local("owned").exists(),
            "the real recursive operation already removed one owned file"
        );
        assert!(inner.exists(), "the recursive operation stopped partway");
        let disposition = crate::app::plugins::plugin_file_lifecycle::classify_failure(
            &Err::<(), _>(error.clone()),
        );
        assert!(matches!(
            disposition.outcome,
            crate::app::files::file_writer::command::CommandOutcome::Unknown
        ));
        assert!(
            !disposition.partial,
            "do not invent an observed worker mutation count"
        );
        assert_eq!(error.saved, Some(false));
        assert!(!error.applied);
        assert_eq!(error.details["removed"], false);
        assert_eq!(error.details["directory_outcome"], "unknown");
        let response = after_disable(error).response_data();
        assert_eq!(response["saved"], false);
        assert_eq!(response["applied"], true);
        assert_eq!(response["disabled"], true);
        assert_eq!(response["partial"], true);
        assert_eq!(response["outcome"], "unknown");
    }
    #[test]
    fn failed_final_config_reports_known_partial_removal_and_protects_original() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join_local("plugin");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join_local("owned"), "fixture").unwrap();
        let path = home.path().join_local("plugins.toml");
        let before = PluginsConfig::load_from(path.clone());
        std::fs::write(&path, "PRIVATE = [[[\n").unwrap();
        let error = remove_files(&dir, home.path(), "p", before, None).unwrap_err();
        assert!(error.applied);
        assert_eq!(error.saved, Some(false));
        assert_eq!(error.details["removed"], true);
        assert!(!error.message.contains("PRIVATE"));
        assert!(!dir.exists());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "PRIVATE = [[[\n");
    }
    #[cfg(unix)]
    #[test]
    fn changed_remove_path_kind_preserves_link_and_foreign_directory() {
        let home = tempfile::tempdir().unwrap();
        let foreign = home.path().join_local("foreign");
        std::fs::create_dir(&foreign).unwrap();
        std::fs::write(foreign.join_local("keep"), "private").unwrap();
        let dir = home.path().join_local("plugin");
        std::os::unix::fs::symlink(&foreign, &dir).unwrap();
        let error = remove_files(
            &dir,
            home.path(),
            "p",
            PluginsConfig::load_from(home.path().join_local("plugins.toml")),
            None,
        )
        .unwrap_err();
        assert!(!error.applied);
        assert!(
            std::fs::symlink_metadata(&dir)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_to_string(foreign.join_local("keep")).unwrap(),
            "private"
        );
    }
    #[test]
    fn unknown_after_disable_retains_known_effects_and_unknown_file_outcome() {
        let error = after_disable(Failure {
            message: "unknown".into(),
            saved: None,
            applied: false,
            details: Value::Null,
            cause: None,
        });
        assert!(error.applied);
        assert_eq!(error.saved, None);
        assert_eq!(error.details["partial"], true);
        assert_eq!(error.response_data()["outcome"], "unknown");
    }
}

#[cfg(test)]
#[path = "tests/file_remove_displaced_tests.rs"]
mod file_remove_displaced_tests;
