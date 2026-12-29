//! 플러그인 창이 Tasty Hub에서 받은 플러그인을 설치하고 업데이트하고, 그 목록에서 누른 제거를 실행한다.
//! 받기와 풀기는 창의 작업 스레드가 먼저 끝낸다([`super::hub_fetch`]).

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use tasty_host_plugin::install_approval::{
    self, ApprovalReply, AuthResult, Operation, Origin, Request,
    record::{Approved, Package, Review},
};
use tasty_host_plugin::manager::FileSwap;
use tasty_host_plugin::package_files::PackageFiles;
use tasty_utils::local_path::LocalPathExt as _;

use super::hub_fetch::{HubPackage, newer};
use super::{file_install, os_approval};
use crate::app::App;
use crate::app::command::{CoreEvent, PluginRegistryChange};
use crate::app::plugins::plugin_file_lifecycle::{Failure, classify_failure};
use crate::plugin::{Manifest, PluginPackage};
use crate::window;

/// 작업 하나의 OS 인증이 어떻게 끝났는지 창에 알린다.
#[derive(Clone)]
pub struct HubProgress {
    answer: Arc<OnceLock<AuthResult>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl std::fmt::Debug for HubProgress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("HubProgress").field(&self.answer).finish()
    }
}

impl HubProgress {
    pub(crate) fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            answer: Arc::default(),
            wake,
        }
    }

    /// OS의 답. 아직 답하지 않았으면 `None`이다.
    pub(crate) fn answer(&self) -> Option<&AuthResult> {
        self.answer.get()
    }

    pub(crate) fn answered(&self, result: AuthResult) {
        // 작업 하나는 한 번만 묻는다. 먼저 온 답을 둔다.
        self.answer.get_or_init(|| result);
        (self.wake)();
    }

    /// `authorize`로 인증을 받고 그 답을 창에도 남긴다. 작업 스레드에서 부른다.
    pub(super) fn watch(
        &self,
        request: Request,
        authorize: impl FnOnce(Request) -> ApprovalReply,
    ) -> ApprovalReply {
        let reply = authorize(request.clone());
        if let Some(result) = request.inspect(&reply) {
            self.answered(result.clone());
        }
        reply
    }

    /// 개발 빌드는 인증을 받지 않으므로 처음부터 승인된 것으로 보인다.
    fn skip_unless_required(&self) {
        if !os_approval::required() {
            self.answered(AuthResult::Approved);
        }
    }
}

/// 받아서 푼 플러그인 하나의 설치나 업데이트.
#[derive(Debug, Clone)]
pub struct HubInstall {
    /// 끝날 때까지 들고 있어야 푼 폴더가 남는다.
    pub(crate) package: Arc<HubPackage>,
    /// 최소 Tasty 버전으로 거절하지 않는다([`HubPackage::any_tasty`]).
    pub(crate) any_tasty: bool,
    pub(crate) progress: HubProgress,
}

/// 인증을 받아 바꿀 준비가 끝난 업데이트.
struct Update {
    manifest: Manifest,
    dir: PathBuf,
    home: PathBuf,
    prior: PackageFiles,
    approved: Approved,
    /// 승인한 폴더가 이 안에 있다.
    package: Arc<HubPackage>,
}

impl Update {
    /// 새 파일을 검사하고 OS 인증을 받는다. 설치된 파일은 아직 바꾸지 않는다. 받는 동안 설치본이 바뀌어 받은 것이
    /// 더 높지 않으면 묻지 않고 끝낸다.
    fn prepare(
        home: PathBuf,
        hub: &HubInstall,
        authorize: impl FnOnce(Request) -> ApprovalReply,
    ) -> anyhow::Result<Self> {
        let source = hub.package.dir();
        let id = hub.package.id();
        let dir = home.join_local("plugins").join_local(id);
        let prior = PackageFiles::capture(&dir)?;
        let manifest = Manifest::load(&source)?;
        anyhow::ensure!(manifest.id == id, "plugin identity changed");
        let installed = Manifest::load(&dir)?;
        anyhow::ensure!(installed.id == id, "installed plugin identity changed");
        anyhow::ensure!(
            newer(&manifest.version, &installed.version),
            "{} is not newer than the installed {}",
            manifest.version,
            installed.version
        );
        crate::plugin_bridge::manifest_validate::validate_bin_extras(&manifest)?;
        let package = Package {
            dir: source,
            any_tasty: hub.any_tasty,
            expected: Some(hub.package.files().clone()),
        };
        let (review, refused) = Review::prepare(Operation::Update, Origin::Host, &home, [package])?;
        if let Some(item) = refused.first() {
            anyhow::bail!("{}", item.reason);
        }
        let review = review.ok_or_else(|| anyhow::anyhow!("no package to approve"))?;
        let reply = hub.progress.watch(review.request().clone(), authorize);
        let approved = review
            .complete(reply)?
            .pop()
            .ok_or_else(|| anyhow::anyhow!("no approved package"))?;
        Ok(Self {
            manifest,
            dir,
            home,
            prior,
            approved,
            package: hub.package.clone(),
        })
    }

    fn retained_bytes(&self) -> usize {
        format!("{:?}", self.manifest)
            .len()
            .saturating_add(self.approved.retained_bytes())
            .saturating_add(self.dir.as_os_str().len())
            .saturating_add(self.home.as_os_str().len())
    }

    /// 옛 폴더를 새 폴더로 바꾼다. 실패하면 옛 폴더가 제자리에 있다.
    fn replace_files(self) -> anyhow::Result<PluginPackage> {
        let _commit = install_approval::file_lock(&self.home, true)?;
        file_install::replace_reviewed(&self.home, &self.dir, &self.prior, self.approved)?;
        drop(self.package);
        Ok(PluginPackage {
            dir: self.dir,
            manifest: self.manifest,
        })
    }
}

type Finish = Box<dyn FnOnce(&mut App, Result<(), Failure>)>;

impl App {
    pub(super) fn handle_hub_install(&mut self, hub: HubInstall) {
        hub.progress.skip_unless_required();
        let modal = self.view.active_modal_id();
        let admitted = self.enqueue_hub_install(hub, move |app, result| {
            app.finish_hub_job(modal, result.map(drop));
        });
        if let Err(error) = admitted {
            self.finish_hub_job(modal, Err(error));
        }
    }

    pub(super) fn handle_hub_update(&mut self, hub: HubInstall) {
        hub.progress.skip_unless_required();
        let modal = self.view.active_modal_id();
        let finish = move |app: &mut App, result| app.finish_hub_job(modal, result);
        if let Err(error) = self.enqueue_hub_update(hub, Box::new(finish)) {
            self.finish_hub_job(modal, Err(error));
        }
    }

    pub(super) fn handle_hub_uninstall(&mut self, id: String, progress: HubProgress) {
        progress.skip_unless_required();
        let modal = self.view.active_modal_id();
        let admitted = self.enqueue_watched_remove(id, progress, move |app, result| {
            app.finish_hub_job(modal, result.map(drop));
        });
        if let Err(error) = admitted {
            self.finish_hub_job(modal, Err(error));
        }
    }

    /// 창이 열려 있으면 그 창이 결과를 보인다. 닫혔으면 실패만 메인 창에 알린다.
    fn finish_hub_job(
        &mut self,
        modal: Option<winit::window::WindowId>,
        result: Result<(), Failure>,
    ) {
        if let Err(error) = &result {
            tracing::warn!(error = %error.message, "a plugin job from the hub list failed");
        }
        if let Some(modal) = modal.and_then(|id| self.view.views.get_mut(&id))
            && let Some(view) = modal.as_any_mut().downcast_mut::<window::PluginsView>()
        {
            view.finish_hub_job(result.err().map(|error| error.message));
        } else if let Err(error) = result {
            self.toast_settings_result(error.message, crate::adapters::ui::ToastKind::Error);
        }
    }

    fn enqueue_hub_update(&mut self, hub: HubInstall, finish: Finish) -> Result<(), Failure> {
        let home = tasty_utils::path::tasty_home()
            .ok_or_else(|| Failure::before("plugin home unavailable"))?;
        let bytes = home
            .as_os_str()
            .len()
            .saturating_add(hub.package.dir().as_os_str().len());
        self.plugin_files.enqueue_sized(bytes, move |app| {
            if app.plugin_manager.is_none() {
                finish(app, Err(Failure::before("plugin manager unavailable")));
                return;
            }
            app.run_plugin_file(
                (bytes, 0),
                move || {
                    Update::prepare(home, &hub, os_approval::authorize_if_required)
                        .map_err(file_install::failure)
                },
                |result| match result {
                    Ok(update) => update.retained_bytes(),
                    Err(error) => error.message.len(),
                },
                classify_failure,
                move |app, result| match result.and_then(|result| result) {
                    Err(error) => finish(app, Err(error)),
                    Ok(update) => app.swap_hub_update(update, finish),
                },
            );
        })?;
        (self.services.reply_wake())();
        Ok(())
    }

    /// 도는 프로세스를 멈추고 파일을 바꾼 뒤 다시 띄운다.
    fn swap_hub_update(&mut self, update: Update, finish: Finish) {
        let Some(mgr) = self.plugin_manager.as_mut() else {
            finish(self, Err(Failure::before("plugin manager unavailable")));
            return;
        };
        let id = update.manifest.id.clone();
        let swap = mgr.begin_file_swap(&id, true);
        self.after_plugin_retired(id.clone(), move |app, retired| {
            if let Err(mut error) = retired {
                error.saved = Some(false);
                app.resume_after_hub_update(&id, swap, false, error.outcome_unknown());
                finish(app, Err(error));
                return;
            }
            app.run_plugin_file(
                (update.retained_bytes(), 0),
                move || update.replace_files().map_err(file_install::failure),
                |result| match result {
                    Ok(package) => format!("{:?}", package.manifest)
                        .len()
                        .saturating_add(package.dir.as_os_str().len()),
                    Err(error) => error.message.len(),
                },
                classify_failure,
                move |app, result| {
                    let result = result.and_then(|result| result);
                    let updated = result.is_ok();
                    let uncertain = result.as_ref().is_err_and(Failure::outcome_unknown);
                    let version = result.map(|package| app.adopt_hub_update(package));
                    app.resume_after_hub_update(&id, swap, updated, uncertain);
                    if let Ok(version) = &version {
                        app.cascade_plugin_events(vec![CoreEvent::PluginRegistryChanged {
                            plugin_id: id,
                            change: PluginRegistryChange::Installed {
                                version: version.clone(),
                            },
                        }]);
                    }
                    app.refresh_tool_registry();
                    app.refresh_palette_plugin_commands();
                    app.refresh_plugin_window_after_file();
                    finish(app, version.map(drop));
                },
            );
        });
    }

    /// 바뀐 파일의 선언을 등록하고 새 버전을 돌려준다.
    fn adopt_hub_update(&mut self, package: PluginPackage) -> String {
        let manifest = package.manifest.clone();
        crate::i18n::register_namespace(&manifest.id, &package.dir.join_local(&manifest.lang_dir));
        if let Some(mgr) = self.plugin_manager.as_mut() {
            mgr.replace_committed_package(&manifest.id, Some(package));
            mgr.command_registry.register_plugin(&manifest);
        }
        manifest.version
    }

    /// 업데이트가 멈춘 프로세스를 다시 띄운다. 파일이 어떻게 됐는지 모르면 띄우지 않는다.
    fn resume_after_hub_update(
        &mut self,
        id: &str,
        swap: FileSwap,
        updated: bool,
        uncertain: bool,
    ) {
        if self.plugin_files.stopping() || uncertain {
            return;
        }
        let Some(mgr) = self.plugin_manager.as_mut() else {
            return;
        };
        if !updated && let Some(retry) = swap.retry {
            mgr.restore_respawn_retry(id, retry);
        } else if (swap.swapping || swap.restart)
            && let Err(error) = mgr.finish_file_swap(id)
        {
            tracing::warn!(plugin = id, %error, "plugin restart after an update failed");
        }
    }
}

#[cfg(test)]
#[path = "tests/hub_install_tests.rs"]
mod tests;
