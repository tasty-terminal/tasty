use super::{
    install_trust::{self, InstallChoice, UnverifiedRefused},
    lifecycle, os_approval,
};
use crate::{
    app::{
        App,
        command::{CoreEvent, PluginRegistryChange},
        plugin_file_lifecycle::Failure,
    },
    plugin::{Manifest, PluginPackage},
};
use serde_json::{Value, json};
use std::path::PathBuf;
use tasty_host_plugin::install_approval::{
    self, Operation, Origin,
    record::{Approved, Review},
    window::WindowGrant,
};
use tasty_host_plugin::known_plugins::KnownPlugins;
use tasty_utils::local_path::LocalPathExt as _;

struct Installed {
    manifest: Manifest,
    dir: PathBuf,
}

#[derive(Debug)]
struct RestoreFailed(String);
impl std::fmt::Display for RestoreFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for RestoreFailed {}

fn read_setup_install(home: &std::path::Path, id: &str) -> anyhow::Result<Installed> {
    use install_approval::record::{Status, check};
    let _guard = install_approval::file_lock(home, false)?;
    let dir = home.join_local("plugins").join_local(id);
    anyhow::ensure!(
        matches!(check(home, &dir, id), Status::Approved),
        "setup installation requires review: {id}"
    );
    let manifest = Manifest::load_for_host(&dir)?;
    anyhow::ensure!(manifest.id == id, "setup plugin identity changed");
    crate::plugin_bridge::manifest_validate::validate_bin_extras(&manifest)?;
    Ok(Installed { manifest, dir })
}

fn failure(error: anyhow::Error) -> Failure {
    if error.is::<RestoreFailed>() {
        return Failure {
            message: error.to_string(),
            saved: None,
            applied: false,
            details: json!({"rollback_failed": true}),
        };
    }
    let reserved = error.downcast_ref::<tasty_host_plugin::official::ReservedIdError>();
    let details = error
        .downcast_ref::<UnverifiedRefused>()
        .map(|e| json!({"unverified":e.cause.token(),"plugin_id":e.plugin_id}))
        .or_else(|| reserved.map(|e| json!({"reserved_id":e.id,"plugin_id":e.id})))
        .unwrap_or_else(|| json!({}));
    Failure {
        message: error.to_string(),
        saved: Some(false),
        applied: false,
        details,
    }
}

/// 등록 확정 직전의 마지막 예약 id 판정. 설치 관문을 거친 뒤라 닿지 않아야 한다.
/// 닿으면 명령·번역 등록 전에 멈춘다. 파일·신뢰 DB는 이미 커밋됐으므로
/// 관리자 부재 실패(`post_commit::Stage::Registration`)와 같이 저장됨·부분 완료로 보고한다.
fn admit_after_files(id: &str) -> Result<(), Failure> {
    tasty_host_plugin::official::admit_plugin_id(id).map_err(|e| Failure {
        message: e.to_string(),
        saved: Some(true),
        applied: false,
        details: json!({
            "files_committed": true,
            "registered": false,
            "partial": true,
            "reserved_id": e.id,
            "plugin_id": e.id,
        }),
    })
}

struct Recovery {
    id: String,
    previous: String,
    dir: PathBuf,
}

struct InstallRequest {
    recovery: Option<Recovery>,
    source: PathBuf,
    root: PathBuf,
    known: PathBuf,
    choice: InstallChoice,
    reviewed: Option<String>,
    copy: bool,
    window: Option<WindowGrant>,
}

/// 창에서 확인한 폴더와 그때의 매니페스트 해시.
pub(super) struct ReviewedSource {
    pub(super) source: PathBuf,
    pub(super) choice: InstallChoice,
    pub(super) manifest_sha256: String,
}

struct InstallTarget {
    source: PathBuf,
    choice: InstallChoice,
    reviewed: Option<String>,
    copy: bool,
    recovery: Option<Recovery>,
    window: Option<WindowGrant>,
}
#[derive(Default)]
struct Cleanup {
    undo: Option<tasty_host_plugin::trust_verdict::TrustRecordUndo>,
    owned: Option<PathBuf>,
}
impl Cleanup {
    fn failed(self, mut error: Failure) -> Failure {
        if let Some(undo) = self.undo
            && let Err(rollback) = undo.restore()
        {
            error.saved = None;
            error.details["rollback_failed"] = json!(true);
            error.message = format!("{}; trust rollback failed: {rollback}", error.message);
        }
        if let Some(dir) = self.owned {
            let cleanup = (|| {
                let metadata = std::fs::symlink_metadata(&dir)?;
                if !metadata.is_dir() || metadata.file_type().is_symlink() {
                    return Err(std::io::Error::other("install cleanup path changed kind"));
                }
                std::fs::remove_dir_all(dir)
            })();
            if let Err(cleanup) = cleanup {
                error.applied = true;
                error.details["cleanup_failed"] = json!(true);
                error.message = format!("{}; install cleanup failed: {cleanup}", error.message);
            }
        }
        error
    }
}
impl InstallRequest {
    fn execute(self) -> Result<Installed, Failure> {
        let mut cleanup = Cleanup::default();
        self.prepare(&mut cleanup)
            .map_err(|error| cleanup.failed(failure(error)))
    }
    fn prepare(&self, cleanup: &mut Cleanup) -> anyhow::Result<Installed> {
        use tasty_host_plugin::package_files::PackageFiles;
        let files = PackageFiles::capture(&self.source)?;
        let digest = lifecycle::manifest_digest(&self.source)?;
        if self
            .reviewed
            .as_ref()
            .is_some_and(|reviewed| reviewed != &digest)
        {
            anyhow::bail!(
                "the manifest changed after it was reviewed; verify the folder again. Nothing was installed"
            );
        }
        // 최소 Tasty 버전은 선언 검사·서명 판정보다 먼저 보고, 폴더·신뢰 DB를 쓰기 전에 거절한다.
        Manifest::admit_host_tasty(&self.source)
            .map_err(|e| anyhow::anyhow!("{}", tasty_host_plugin::manifest_error::describe(&e)))?;
        let manifest =
            Manifest::load(&self.source).map_err(|_| anyhow::anyhow!("invalid plugin manifest"))?;
        crate::plugin_bridge::manifest_validate::validate_bin_extras(&manifest)?;
        tasty_host_plugin::official::admit_plugin_id(&manifest.id)?;
        let prior = if let Some(recovery) = &self.recovery {
            anyhow::ensure!(
                self.copy
                    && manifest.id == recovery.id
                    && recovery.dir.parent() == Some(self.root.as_path()),
                "invalid recovery destination"
            );
            let canonical = tasty_utils::path_resolve::canonical_native(&recovery.dir)?;
            let original = tasty_utils::path_resolve::canonical_native(&self.source)?;
            anyhow::ensure!(
                !original.starts_with(&canonical) && !canonical.starts_with(&original),
                "choose a separate copy of this plugin"
            );
            let before = PackageFiles::capture(&recovery.dir)?;
            anyhow::ensure!(
                lifecycle::manifest_digest(&recovery.dir)? == recovery.previous
                    && Manifest::load(&recovery.dir)?.id == manifest.id,
                "installed plugin changed after review"
            );
            Some(before)
        } else {
            None
        };
        let dir = if let Some(recovery) = &self.recovery {
            recovery.dir.clone()
        } else if self.copy {
            self.root.join_local(&manifest.id)
        } else {
            self.source.clone()
        };
        if self.copy && prior.is_none() && dir.try_exists()? {
            anyhow::bail!("plugin destination unavailable: already installed");
        }
        let home = self
            .root
            .parent()
            .ok_or_else(|| anyhow::anyhow!("plugin home unavailable"))?;
        if self.copy {
            anyhow::ensure!(
                !tasty_utils::path_resolve::canonical_native(home)?
                    .starts_with(tasty_utils::path_resolve::canonical_native(&self.source)?),
                "the plugin source cannot contain the Tasty home directory"
            );
        }
        let staging = if self.copy && os_approval::required() {
            let stage = tempfile::Builder::new()
                .prefix("plugin-stage-")
                .tempdir_in(home)?;
            lifecycle::copy_dir_recursive(&self.source, stage.path())?;
            anyhow::ensure!(
                PackageFiles::capture(stage.path())? == files,
                "plugin changed during staging"
            );
            Some(stage)
        } else {
            None
        };
        let source = staging
            .as_ref()
            .map_or(self.source.as_path(), |stage| stage.path());
        let approval = if !os_approval::required() {
            cleanup.undo = install_trust::authorize_in(
                self.known.clone(),
                source,
                &manifest.id,
                &self.choice,
            )?;
            None
        } else {
            Some(self.approve(source, &manifest.id, |request| {
                os_approval::authorize(self.window.as_ref(), request)
            })?)
        };
        let _commit = if approval.is_some() {
            Some(install_approval::file_lock(home, true)?)
        } else {
            None
        };
        if let Some(prior) = prior {
            let approved =
                approval.ok_or_else(|| anyhow::anyhow!("reinstall needs system approval"))?;
            replace_reviewed(home, &dir, &prior, approved)?;
            return Ok(Installed { manifest, dir });
        }
        if self.copy {
            std::fs::create_dir_all(&self.root)?;
            std::fs::create_dir(&dir)
                .map_err(|e| anyhow::anyhow!("plugin destination unavailable: {e}"))?;
            cleanup.owned = Some(dir.clone());
            lifecycle::copy_dir_recursive(source, &dir)?;
        }
        if PackageFiles::capture(&dir)? != files {
            anyhow::bail!("plugin files changed while installing; verify the folder again");
        }
        if lifecycle::manifest_digest(&dir)? != digest {
            anyhow::bail!("plugin manifest changed while installing; verify the folder again");
        }
        if let Some(approved) = approval {
            approved.persist(home, &dir)?;
            return Ok(Installed { manifest, dir });
        }
        let db = KnownPlugins::load_from(self.known.clone())?;
        if !matches!(
            tasty_host_plugin::trust_verdict::judge_with(&dir, &db),
            tasty_host_plugin::trust_verdict::TrustVerdict::Trusted
                | tasty_host_plugin::trust_verdict::TrustVerdict::AcceptedUnverified
        ) {
            anyhow::bail!("plugin did not pass discovery after its trust record was saved");
        }
        Ok(Installed { manifest, dir })
    }
    fn approve(
        &self,
        source: &std::path::Path,
        id: &str,
        authorize: impl FnOnce(install_approval::Request) -> install_approval::ApprovalReply,
    ) -> anyhow::Result<Approved> {
        let (review, refused) =
            Review::prepare(Operation::Install, Origin::Host, [source.to_owned()])?;
        if let Some(item) = refused.first() {
            anyhow::bail!("{}", item.reason);
        }
        let review = review.ok_or_else(|| anyhow::anyhow!("no package to approve"))?;
        anyhow::ensure!(
            review.request().packages().contains_key(id),
            "plugin identity changed during review"
        );
        if matches!(self.choice, InstallChoice::VerifiedOnly) {
            return Err(UnverifiedRefused {
                plugin_id: id.into(),
                cause: tasty_host_plugin::trust_verdict::UnverifiedCause::Uncertified,
            }
            .into());
        }
        let reply = authorize(review.request().clone());
        review
            .complete(reply)?
            .pop()
            .ok_or_else(|| anyhow::anyhow!("no approved package"))
    }
}

/// Move the previous folder aside only after approval. Restore it before returning any
/// ordinary commit failure. A failed rollback must never delete the only remaining copy.
fn replace_reviewed(
    home: &std::path::Path,
    dir: &std::path::Path,
    prior: &tasty_host_plugin::package_files::PackageFiles,
    approved: Approved,
) -> anyhow::Result<()> {
    use std::fs;
    use tasty_host_plugin::package_files::PackageFiles;
    approved.verify_staged()?;
    anyhow::ensure!(
        PackageFiles::capture(dir)? == *prior,
        "installed files changed during approval"
    );
    let backup = tempfile::Builder::new()
        .prefix("plugin-previous-")
        .tempdir_in(home)?;
    let previous = backup.path().join_local("previous");
    fs::rename(dir, &previous)?;
    let stage = approved.staged().to_owned();
    let mut published = false;
    let result = (|| -> anyhow::Result<()> {
        fs::rename(&stage, dir)?;
        published = true;
        approved.persist(home, dir)
    })();
    if let Err(error) = result {
        let restore = (|| -> std::io::Result<()> {
            if published {
                fs::rename(dir, &stage)?;
            }
            fs::rename(&previous, dir)
        })();
        if let Err(undo) = restore {
            // 이유: 복원 실패 시 원본의 유일한 사본이다. 사용자에게 보관 경로를 알리고 수동 복구가 끝난 뒤에만 정리한다.
            let retained = backup.keep();
            return Err(RestoreFailed(format!(
                "{error}; restore failed: {undo}; original retained in {}",
                retained.display()
            ))
            .into());
        }
        return Err(error);
    }
    Ok(())
}

impl App {
    /// 창이 없는 요청(IPC·CLI)의 설치. 열려 있는 창의 OS 인증을 쓰지 않는다.
    pub(crate) fn enqueue_plugin_install(
        &mut self,
        source: PathBuf,
        choice: InstallChoice,
        reviewed: Option<String>,
        copy: bool,
        finish: impl FnOnce(&mut App, Result<Value, Failure>) + 'static,
    ) -> Result<(), Failure> {
        self.enqueue_install_target(
            InstallTarget {
                source,
                choice,
                reviewed,
                copy,
                recovery: None,
                window: None,
            },
            finish,
        )
    }
    /// 플러그인 창에서 누른 설치와 현재 파일 승인.
    pub(super) fn enqueue_window_install(
        &mut self,
        files: ReviewedSource,
        copy: bool,
        window: WindowGrant,
        finish: impl FnOnce(&mut App, Result<Value, Failure>) + 'static,
    ) -> Result<(), Failure> {
        self.enqueue_install_target(
            InstallTarget {
                source: files.source,
                choice: files.choice,
                reviewed: Some(files.manifest_sha256),
                copy,
                recovery: None,
                window: Some(window),
            },
            finish,
        )
    }
    pub(super) fn enqueue_reinstall(
        &mut self,
        files: ReviewedSource,
        id: String,
        previous: String,
        window: WindowGrant,
        finish: impl FnOnce(&mut App, Result<Value, Failure>) + 'static,
    ) -> Result<(), Failure> {
        let mgr = self
            .plugin_manager
            .as_ref()
            .ok_or_else(|| Failure::before("plugin manager unavailable"))?;
        let old = mgr
            .rejected
            .iter()
            .find(|p| p.id == id && p.manifest_sha256 == previous)
            .filter(|_| !mgr.packages().iter().any(|p| p.manifest.id == id) && !mgr.is_running(&id))
            .ok_or_else(|| Failure::before("plugin is no longer waiting for recovery"))?;
        let recovery = Recovery {
            id,
            previous,
            dir: old.dir.clone(),
        };
        self.enqueue_install_target(
            InstallTarget {
                source: files.source,
                choice: files.choice,
                reviewed: Some(files.manifest_sha256),
                copy: true,
                recovery: Some(recovery),
                window: Some(window),
            },
            finish,
        )
    }
    fn enqueue_install_target(
        &mut self,
        target: InstallTarget,
        finish: impl FnOnce(&mut App, Result<Value, Failure>) + 'static,
    ) -> Result<(), Failure> {
        let InstallTarget {
            source,
            choice,
            reviewed,
            copy,
            recovery,
            window,
        } = target;
        let root = crate::plugin::plugin_root()
            .ok_or_else(|| Failure::before("plugin directory unavailable"))?;
        let known = KnownPlugins::path()
            .ok_or_else(|| Failure::before("known-plugins.toml path unavailable"))?;
        let choice_bytes = match &choice {
            InstallChoice::TrustKey { pubkey_b64 } => pubkey_b64.len(),
            _ => 0,
        };
        let recovery_bytes = recovery.as_ref().map_or(0, |r| {
            r.id.len() + r.previous.len() + r.dir.as_os_str().len()
        });
        let input_bytes = source
            .as_os_str()
            .len()
            .saturating_add(root.as_os_str().len())
            .saturating_add(known.as_os_str().len())
            .saturating_add(reviewed.as_ref().map_or(0, String::len))
            .saturating_add(choice_bytes)
            .saturating_add(recovery_bytes);
        self.plugin_files.enqueue_sized(input_bytes, move |app| {
            if app.plugin_manager.is_none() {
                finish(app, Err(Failure::before("plugin manager not initialized")));
                return;
            }
            let bytes = recovery_bytes
                + source.as_os_str().len()
                + reviewed.as_ref().map_or(0, String::len);
            app.finish_install_on_worker(
                bytes,
                move || {
                    InstallRequest {
                        recovery,
                        source,
                        root,
                        known,
                        choice,
                        reviewed,
                        copy,
                        window,
                    }
                    .execute()
                },
                finish,
            );
        })?;
        (self.services.reply_wake())();
        Ok(())
    }

    fn finish_install_on_worker(
        &mut self,
        bytes: usize,
        work: impl FnOnce() -> Result<Installed, Failure> + Send + 'static,
        finish: impl FnOnce(&mut App, Result<Value, Failure>) + 'static,
    ) {
        self.run_plugin_file(
            (bytes, 0),
            work,
            |result| match result {
                Ok(ready) => format!("{:?}", ready.manifest).len() + ready.dir.as_os_str().len(),
                Err(e) => e
                    .message
                    .len()
                    .saturating_add(crate::app::file_writer::command::value_bytes(&e.details)),
            },
            crate::app::plugin_file_lifecycle::classify_failure,
            move |app, result| match result.and_then(|result| result) {
                Err(error) => finish(app, Err(error)),
                Ok(ready) => {
                    app.after_plugin_retired(ready.manifest.id.clone(), move |app, retired| {
                        let result = retired
                            .map_err(Failure::after_file_receipt)
                            .and_then(|()| app.apply_installed(ready));
                        finish(app, result);
                    })
                }
            },
        );
    }

    /// The reopened wizard already installed these files. Only a successful settings
    /// save reaches this path. Do not adopt a stale or unapproved installation.
    pub(crate) fn register_setup_install(&mut self, id: String) {
        let Some(home) = tasty_utils::path::tasty_home() else {
            self.toast_settings_result(
                "plugin home unavailable".into(),
                crate::adapters::ui::ToastKind::Error,
            );
            return;
        };
        let bytes = id.len().saturating_add(home.as_os_str().len());
        let result = self.plugin_files.enqueue_sized(bytes, move |app| {
            if app
                .plugin_manager
                .as_ref()
                .is_some_and(|mgr| mgr.is_running(&id))
            {
                return;
            }
            app.finish_install_on_worker(
                bytes,
                move || read_setup_install(&home, &id).map_err(Failure::before),
                |app, result| {
                    if let Err(error) = result {
                        app.toast_settings_result(
                            error.message,
                            crate::adapters::ui::ToastKind::Error,
                        );
                    }
                },
            );
        });
        if let Err(error) = result {
            self.toast_settings_result(error.message, crate::adapters::ui::ToastKind::Error);
        } else {
            (self.services.reply_wake())();
        }
    }

    fn apply_installed(&mut self, ready: Installed) -> Result<Value, Failure> {
        let Installed { manifest, dir } = ready;
        admit_after_files(&manifest.id)?;
        let mgr = crate::app::plugin_file_lifecycle::post_commit::manager_after_files(
            &mut self.plugin_manager,
            crate::app::plugin_file_lifecycle::post_commit::Stage::Registration,
        )?;
        mgr.replace_committed_package(
            &manifest.id,
            Some(PluginPackage {
                dir: dir.clone(),
                manifest: manifest.clone(),
            }),
        );
        mgr.command_registry.register_plugin(&manifest);
        crate::i18n::register_namespace(&manifest.id, &dir.join_local(&manifest.lang_dir));
        let mut events = vec![CoreEvent::PluginRegistryChanged {
            plugin_id: manifest.id.clone(),
            change: PluginRegistryChange::Installed {
                version: manifest.version.clone(),
            },
        }];
        if !self.plugin_files.stopping() && !mgr.config.is_disabled(&manifest.id) {
            mgr.enable_committed(&manifest.id).map_err(|e| Failure {
                message: e.to_string(),
                saved: Some(true),
                applied: false,
                details: Value::Null,
            })?;
            events.push(CoreEvent::PluginEnableToggled {
                plugin_id: manifest.id.clone(),
                enabled: true,
            });
        }
        self.cascade_plugin_events(events);
        self.refresh_tool_registry();
        self.refresh_palette_plugin_commands();
        self.refresh_plugin_window_after_file();
        Ok(json!({"installed":manifest.id}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(home: &std::path::Path, choice: InstallChoice) -> InstallRequest {
        let source = home.join_local("source");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(
            source.join_local("tasty-plugin.toml"),
            r#"
manifest_version=1
id="com.example.worker-install"
name="owned test"
version="1.0.0"
api_version="1"
[entry]
type="process"
command="unused"
"#,
        )
        .unwrap();
        InstallRequest {
            source,
            root: home.join_local("plugins"),
            known: home.join_local("known-plugins.toml"),
            choice,
            reviewed: None,
            copy: true,
            recovery: None,
            window: None,
        }
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn setup_activation_waits_for_save_and_preserves_disabled_state() {
        use crate::app::{
            plugin_settings_conform::test_support::{self as fixture, ID, gui},
            settings_change::SettingsDone,
        };
        if crate::test_support::rerun_alone(
            module_path!(),
            "setup_activation_waits_for_save_and_preserves_disabled_state",
        ) {
            return;
        }
        let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
        for enabled in [false, true] {
            let _home = crate::test_support::IsolatedHome::new();
            let home = fixture::current_home();
            let dir = fixture::install_in_home(&home, 10, enabled);
            let mut app = gui::app(&event_loop, &home);
            app.plugin_manager = Some(gui::manager(&app));
            assert!(read_setup_install(&home, ID).is_err());
            let review = Review::prepare(Operation::Install, Origin::Host, [dir.clone()])
                .unwrap()
                .0
                .unwrap();
            let reply = review
                .request()
                .clone()
                .finish(install_approval::AuthResult::Approved);
            install_approval::record::persist_bundle(&home, review.complete(reply).unwrap())
                .unwrap();
            let extra = dir.join_local("unreviewed");
            std::fs::write(&extra, "changed").unwrap();
            assert!(read_setup_install(&home, ID).is_err());
            std::fs::remove_file(extra).unwrap();
            let save = |app: &mut App, saved| {
                app.settle_settings(
                    &crate::intent::IntentOrigin::System,
                    SettingsDone::for_setup(vec![ID.into()]),
                    crate::settings::Settings::default(),
                    saved,
                )
            };
            save(&mut app, Err("storage unavailable".into()));
            assert_eq!(app.plugin_files_pending(), 0);
            assert!(fixture::started_pids(&dir).is_empty());
            save(&mut app, Ok(()));
            gui::tick_until(&mut app, "setup registration", |app| {
                app.plugin_files_pending() == 0
                    && app
                        .plugin_manager
                        .as_ref()
                        .unwrap()
                        .packages()
                        .iter()
                        .any(|p| p.manifest.id == ID)
            });
            assert_eq!(
                app.plugin_manager.as_ref().unwrap().config.is_disabled(ID),
                !enabled
            );
            if enabled {
                assert_eq!(fixture::wait_started_pids(&dir, 1).len(), 1);
            } else {
                assert!(fixture::started_pids(&dir).is_empty());
            }
            gui::shut_down(&mut app);
        }
    }

    #[test]
    fn recovery_keeps_the_original_on_stale_input_and_record_write_failure() {
        use std::fs;
        use tasty_host_plugin::package_files::PackageFiles;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let req = request(home, InstallChoice::AllowUnverified);
        let id = "com.example.worker-install";
        let dest = req.root.join_local(id);
        lifecycle::copy_dir_recursive(&req.source, &dest).unwrap();
        fs::write(dest.join_local("unused"), "original").unwrap();
        fs::write(req.source.join_local("unused"), "restored").unwrap();
        let prior = PackageFiles::capture(&dest).unwrap();
        let approve = || {
            req.approve(&req.source, id, |r| {
                r.finish(install_approval::AuthResult::Approved)
            })
            .unwrap()
        };
        let reviewed = approve();
        fs::write(dest.join_local("unused"), "modified").unwrap();
        assert!(replace_reviewed(home, &dest, &prior, reviewed).is_err());
        assert_eq!(fs::read(dest.join_local("unused")).unwrap(), b"modified");
        fs::write(dest.join_local("unused"), "original").unwrap();
        fs::write(home.join_local("plugin-approvals"), "blocked").unwrap();
        assert!(replace_reviewed(home, &dest, &prior, approve()).is_err());
        assert_eq!(PackageFiles::capture(&dest).unwrap(), prior);
        fs::remove_file(home.join_local("plugin-approvals")).unwrap();
        replace_reviewed(home, &dest, &prior, approve()).unwrap();
        assert_eq!(fs::read(dest.join_local("unused")).unwrap(), b"restored");
        assert!(matches!(
            install_approval::record::check(home, &dest, id),
            install_approval::record::Status::Approved
        ));
    }

    #[test]
    fn release_install_requires_a_review_before_the_os_and_rechecks_after_it() {
        use install_approval::AuthResult;
        let home = tempfile::tempdir().unwrap();
        let mut req = request(home.path(), InstallChoice::VerifiedOnly);
        let id = "com.example.worker-install";
        assert!(
            req.approve(&req.source, id, |_| panic!("missing explicit review"))
                .is_err()
        );
        req.choice = InstallChoice::AllowUnverified;
        assert!(
            req.approve(&req.source, id, |r| r.finish(AuthResult::Cancelled))
                .is_err()
        );
        assert!(
            req.approve(&req.source, id, |r| {
                std::fs::write(req.source.join_local("extra"), "after review").unwrap();
                r.finish(AuthResult::Approved)
            })
            .is_err()
        );
        assert!(!req.root.exists());
        assert!(!req.known.exists());
        let approved = req
            .approve(&req.source, id, |r| r.finish(AuthResult::Approved))
            .unwrap();
        approved.persist(home.path(), &req.source).unwrap();
        assert!(matches!(
            install_approval::record::check(home.path(), &req.source, id),
            install_approval::record::Status::Approved
        ));
    }

    #[test]
    fn a_kept_window_approval_still_refuses_files_changed_after_the_review() {
        use install_approval::{AuthResult, Request, window::WindowAuth};
        let home = tempfile::tempdir().unwrap();
        let req = request(home.path(), InstallChoice::AllowUnverified);
        let id = "com.example.worker-install";
        let window = WindowAuth::default();
        let earlier = Request::new(
            Operation::Remove,
            Origin::Host,
            [("a".into(), "1".into())].into(),
        );
        window
            .grant()
            .authorize(earlier, |r| r.finish(AuthResult::Approved));
        let kept = |r| window.grant().authorize(r, |_| panic!("asked again"));
        let extra = req.source.join_local("extra");
        assert!(
            req.approve(&req.source, id, |r| {
                std::fs::write(&extra, "after review").unwrap();
                kept(r)
            })
            .is_err()
        );
        assert!(!home.path().join_local("plugin-approvals").exists());
        std::fs::remove_file(&extra).unwrap();
        assert!(req.approve(&req.source, id, kept).is_ok());
    }

    #[test]
    fn install_worker_records_trust_and_leaves_plugins_toml_untouched() {
        let home = tempfile::tempdir().unwrap();
        let request = request(home.path(), InstallChoice::AllowUnverified);
        let original = "# external\n[foreign]\nvalue='keep'\n";
        std::fs::write(home.path().join_local("plugins.toml"), original).unwrap();
        let installed = std::thread::spawn(move || request.execute())
            .join()
            .unwrap()
            .unwrap();
        assert!(installed.dir.is_dir());
        let known = KnownPlugins::load_from(home.path().join_local("known-plugins.toml")).unwrap();
        assert!(known.unverified_choice(&installed.manifest.id).is_some());
        let text = std::fs::read_to_string(home.path().join_local("plugins.toml")).unwrap();
        assert_eq!(text, original);
    }
    #[test]
    fn a_broken_manifest_signature_is_refused_even_if_the_user_accepts_unsigned_plugins() {
        let home = tempfile::tempdir().unwrap();
        let req = request(home.path(), InstallChoice::AllowUnverified);
        std::fs::write(req.source.join_local("tasty-plugin.toml.sig"), b"invalid").unwrap();
        let error = req.execute().err().expect("reject broken signature");
        assert!(error.message.contains("signature mismatch"), "{error:?}");
        assert!(error.details.get("unverified").is_none());
        assert!(
            !home
                .path()
                .join_local("plugins/com.example.worker-install")
                .exists()
        );
        assert!(!home.path().join_local("known-plugins.toml").exists());
    }
    #[test]
    fn refused_unverified_install_leaves_no_owned_directory_or_trust_approval() {
        let home = tempfile::tempdir().unwrap();
        let request = request(home.path(), InstallChoice::VerifiedOnly);
        let error = request.execute().err().unwrap();
        assert_eq!(error.details["unverified"], "unsigned");
        assert_eq!(error.saved, Some(false));
        assert!(!error.applied);
        assert!(
            !home
                .path()
                .join_local("plugins/com.example.worker-install")
                .exists()
        );
        assert!(!home.path().join_local("known-plugins.toml").exists());
    }
    #[test]
    fn an_unknown_reserved_id_is_refused_before_anything_is_written() {
        let home = tempfile::tempdir().unwrap();
        let request = request(home.path(), InstallChoice::AllowUnverified);
        let manifest = request.source.join_local("tasty-plugin.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(
            &manifest,
            text.replace("com.example.worker-install", "com.tasty.fake"),
        )
        .unwrap();
        let error = request.execute().err().unwrap();
        assert_eq!(error.details["reserved_id"], "com.tasty.fake");
        assert!(
            error.message.contains("reserved com.tasty. prefix"),
            "{}",
            error.message
        );
        assert_eq!(error.saved, Some(false));
        assert!(!error.applied);
        assert!(!home.path().join_local("plugins").exists());
        assert!(!home.path().join_local("known-plugins.toml").exists());
        assert!(!home.path().join_local("plugins.toml").exists());
    }
    /// 서명 없는 폴더(VerifiedOnly)여도 버전 사유가 서명·선언 검사보다 먼저 나오고 아무것도 쓰지 않는다.
    #[test]
    fn a_plugin_requiring_a_newer_tasty_is_refused_with_both_versions_before_anything_is_written() {
        tasty_plugin_manifest::set_host_tasty_version(
            "1.0.0",
            tasty_plugin_manifest::VersionShortfall::Refuse,
        )
        .expect("every test in this binary sets the same host version");
        let home = tempfile::tempdir().unwrap();
        let request = request(home.path(), InstallChoice::VerifiedOnly);
        let manifest = request.source.join_local("tasty-plugin.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        // 이 판이 모르는 entry type도 함께 넣는다. 버전 사유가 먼저여야 한다.
        let text = text.replace(
            "api_version=\"1\"",
            "api_version=\"1\"\nmin_tasty_version=\"1.0.1\"",
        );
        std::fs::write(&manifest, text.replace("type=\"process\"", "type=\"wasm\"")).unwrap();
        let error = request.execute().err().unwrap();
        assert!(
            error.message.contains("1.0.1") && error.message.contains("1.0.0"),
            "{}",
            error.message
        );
        assert!(
            error.details.get("unverified").is_none(),
            "{:?}",
            error.details
        );
        assert_eq!(error.saved, Some(false));
        assert!(!error.applied);
        assert!(!home.path().join_local("plugins").exists());
        assert!(!home.path().join_local("known-plugins.toml").exists());
    }
    #[test]
    fn the_registration_guard_reports_committed_files_and_the_reserved_id() {
        let error = admit_after_files("com.tasty.fake").expect_err("reserved id is refused");
        assert_eq!(error.saved, Some(true));
        assert!(!error.applied);
        let data = error.response_data();
        assert_eq!(data["files_committed"], true);
        assert_eq!(data["registered"], false);
        assert_eq!(data["partial"], true);
        assert_eq!(data["reserved_id"], "com.tasty.fake");
        assert_eq!(data["saved"], true);
        assert!(admit_after_files("com.tasty.markdown").is_ok());
        assert!(admit_after_files("com.example.x").is_ok());
    }
    /// 신뢰 기록을 남긴 뒤 복사가 실패하면 기록과 만든 사본을 되돌리고 원본은 그대로 둔다.
    /// 원본의 깨진 링크가 복사를 실패시킨다.
    #[cfg(unix)]
    #[test]
    fn failed_copy_restores_owned_trust_and_copy_without_touching_the_source() {
        let home = tempfile::tempdir().unwrap();
        let request = request(home.path(), InstallChoice::AllowUnverified);
        std::os::unix::fs::symlink(
            home.path().join_local("missing"),
            request.source.join_local("dangling"),
        )
        .unwrap();
        let error = request.execute().err().unwrap();
        assert_eq!(error.saved, Some(false));
        assert!(!error.applied);
        assert!(
            !home
                .path()
                .join_local("plugins/com.example.worker-install")
                .exists()
        );
        assert!(home.path().join_local("source/tasty-plugin.toml").exists());
        assert!(
            std::fs::symlink_metadata(home.path().join_local("source/dangling"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(
            KnownPlugins::load_from(home.path().join_local("known-plugins.toml"))
                .unwrap()
                .unverified_choice("com.example.worker-install")
                .is_none()
        );
    }
    #[test]
    fn an_existing_destination_and_reviewed_manifest_change_are_never_cleaned_up() {
        let home = tempfile::tempdir().unwrap();
        let mut request = request(home.path(), InstallChoice::AllowUnverified);
        let dir = request.root.join_local("com.example.worker-install");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join_local("keep"), "foreign").unwrap();
        request.reviewed = Some("different".into());
        assert!(request.execute().is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join_local("keep")).unwrap(),
            "foreign"
        );
        let home = tempfile::tempdir().unwrap();
        let request = super::tests::request(home.path(), InstallChoice::AllowUnverified);
        let dir = request.root.join_local("com.example.worker-install");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join_local("keep"), "foreign").unwrap();
        assert!(request.execute().is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join_local("keep")).unwrap(),
            "foreign"
        );
        assert!(!home.path().join_local("known-plugins.toml").exists());
    }
}
