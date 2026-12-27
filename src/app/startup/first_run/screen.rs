mod command_line;
mod draw;
#[cfg(test)]
#[path = "screen/tests/install_progress_tests.rs"]
mod install_progress_tests;

use super::{
    bundle::Bundle,
    wizard::{
        CommitError, CommitOutcome, CommitTicket, ExternalEffect, SettingsOwnerPort, SetupStep,
        SetupWizard, WizardOrigin, WizardSaveResult, copy_theme,
    },
};
use crate::{
    app::{
        plugins::plugin_glue::os_approval,
        services::AppServices,
        settings::settings_change::{self, SettingsOutcome, SettingsPoll, SettingsWait},
    },
    settings::Settings,
    view::hub_themes::{Finished, HubThemes, apply_wizard_theme},
};
use std::ops::ControlFlow;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use tasty_host_plugin::install_approval::{ApprovalReply, AuthResult, Request};
use tasty_i18n::{t, t_fmt};
use tasty_settings::AppearanceSettings;
use tasty_ui_widgets::SetupAction;

type JobResult = Result<(Bundle, Option<ExternalEffect>), String>;

/// 작업 스레드가 보내는 소식. 인증이 거절되면 `Approved` 없이 끝난다.
enum JobEvent {
    Approved,
    Finished(Box<JobResult>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PluginJob {
    Scan,
    /// OS 인증을 기다린다.
    Authorize,
    /// 인증이 끝나 파일을 복사하고 기록을 저장한다.
    Install,
}

pub(crate) struct Screen {
    wizard: SetupWizard,
    /// 고를 수 있는 테마. 테마 폴더가 바뀌면 비우고 다음에 그릴 때 다시 만든다.
    themes: Option<Vec<draw::ThemeChoice>>,
    hub: Option<HubThemes>,
    /// 마법사를 열 때의 테마. 이 테마의 색은 설정이 들고 있다.
    opened_theme: String,
    /// 여는 동안 Hub에서 그 테마를 업데이트했다. 어느 화면에서 시작했든 그릴 때와 완료할 때 파일의 새 색을 쓴다.
    opened_theme_updated: bool,
    reviewing: Option<usize>,
    settings_ui: Option<Box<crate::settings_ui::SettingsUiState>>,
    original_language: &'static str,
    choices: Vec<tasty_i18n::LanguageEntry>,
    pub action: SetupAction,
    /// 완료를 눌렀지만 고른 테마를 제거하는 중이라 끝나기를 기다린다.
    finish_waits: bool,
    /// 직전에 그린 패스에 포인터 버튼이 눌려 있었다. 취소나 뒤로를 누르고 있을 수 있다.
    pointer_held: bool,
    wait: Option<(CommitTicket, SettingsWait)>,
    /// 기다리는 저장의 표시 revision과 그 앞에 제출돼 있던 설정. 저장에 실패하면 이 설정으로 되돌린다.
    submitted: Option<(u64, Option<Settings>)>,
    error: Option<String>,
    bundle: Option<Bundle>,
    loading: Option<(PluginJob, Receiver<JobEvent>)>,
    cli: Option<command_line::Plan>,
}

struct Owner<'a> {
    services: &'a mut AppServices,
    base: Settings,
    wait: Option<SettingsWait>,
    submitted: Option<(u64, Option<Settings>)>,
}
impl SettingsOwnerPort for Owner<'_> {
    fn latest(&self) -> Settings {
        self.services
            .latest_settings()
            .cloned()
            .unwrap_or_else(|| self.base.clone())
    }
    fn submit_wizard(&mut self, settings: Settings) -> Result<u64, String> {
        let before = self.services.latest_settings().cloned();
        let (done, wait) = settings_change::pair(self.services.reply_wake());
        self.services
            .submit_settings_save(settings, None, Some(done));
        self.wait = Some(wait);
        self.submitted = Some((self.services.settings_saves_mut().visible(), before));
        Ok(1)
    }
}

/// 첫 실행이 저장할 테마의 색을 넣는다. 연 때의 테마를 그대로 두었고 업데이트하지 않았으면 설정이 이미 그 색을 갖는다.
/// 읽을 수 없는 테마는 고른 id를 남긴다. 이어지는 부팅이 대체 테마를 쓰고 사용자에게 알린다.
fn put_theme_colors(opened_with: &str, updated: bool, appearance: &mut AppearanceSettings) {
    if appearance.theme == opened_with && !updated {
        return;
    }
    let mut colored = appearance.clone();
    apply_wizard_theme(opened_with, &mut colored);
    if colored.theme == appearance.theme {
        *appearance = colored;
    }
}

impl Screen {
    pub fn new(origin: WizardOrigin, base: Settings) -> Self {
        Self {
            hub: HubThemes::new(&base.appearance.theme),
            opened_theme: base.appearance.theme.clone(),
            opened_theme_updated: false,
            wizard: SetupWizard::new(origin, base),
            themes: None,
            reviewing: None,
            settings_ui: None,
            original_language: tasty_i18n::current_language(),
            choices: tasty_i18n::available_languages()
                .into_iter()
                .filter(|l| tasty_i18n::is_builtin_code(&l.code))
                .collect(),
            action: SetupAction::None,
            finish_waits: false,
            pointer_held: false,
            wait: None,
            submitted: None,
            error: None,
            bundle: None,
            loading: None,
            cli: None,
        }
    }
    pub(crate) fn installed_ids(&self) -> impl Iterator<Item = &String> {
        self.wizard
            .effects()
            .iter()
            .flat_map(|effect| match effect {
                ExternalEffect::PluginsInstalled(ids) => ids.as_slice(),
                _ => &[],
            })
    }
    /// 마법사를 열 때의 테마.
    pub(crate) fn opened_theme(&self) -> &str {
        &self.opened_theme
    }
    pub(crate) fn opened_theme_updated(&self) -> bool {
        self.opened_theme_updated
    }
    /// 제거가 끝나기를 기다리던 완료를 거둔다.
    pub(crate) fn stop_waiting(&mut self) {
        self.finish_waits = false;
    }
    pub fn busy(&self) -> bool {
        self.wizard.is_pending() || self.loading.is_some()
    }
    /// 입력 없이도 바뀌는 진행 상태. 앞뒤로 다르면 화면을 다시 그린다.
    pub fn progress(&self) -> (bool, Option<PluginJob>) {
        (self.busy(), self.loading.as_ref().map(|(job, _)| *job))
    }
    pub fn cancel(&mut self) {
        let out = self.wizard.cancel();
        if out.restore_language.is_some()
            || self.original_language != tasty_i18n::current_language()
        {
            tasty_i18n::preview_language(self.original_language);
        }
    }
    fn start_job(&mut self, wake: std::sync::Arc<dyn Fn() + Send + Sync>, install: bool) {
        self.start_job_with(wake, install, os_approval::authorize_if_required);
        // 개발 빌드는 인증을 기다리지 않으므로 처음부터 설치 중으로 보인다.
        if !os_approval::required()
            && let Some((job @ PluginJob::Authorize, _)) = &mut self.loading
        {
            *job = PluginJob::Install;
        }
    }
    fn start_job_with(
        &mut self,
        wake: std::sync::Arc<dyn Fn() + Send + Sync>,
        install: bool,
        authorize: impl FnOnce(Request) -> ApprovalReply + Send + 'static,
    ) {
        let Some(home) = tasty_utils::path::tasty_home() else {
            self.error = Some("plugin home unavailable".into());
            return;
        };
        let root = tasty_host_plugin::bundle_root();
        let bundle = if install { self.bundle.take() } else { None };

        let job = if bundle.is_some() {
            PluginJob::Authorize
        } else {
            PluginJob::Scan
        };
        let (tx, rx) = mpsc::sync_channel(2);
        let started = std::thread::Builder::new()
            .name("setup-plugins".into())
            .spawn(move || {
                let result = (|| -> anyhow::Result<_> {
                    match bundle {
                        Some(mut bundle) => {
                            let effect = bundle.apply(|request| {
                                let reply = authorize(request.clone());
                                if request.inspect(&reply) == Some(&AuthResult::Approved)
                                    && tx.send(JobEvent::Approved).is_ok()
                                {
                                    wake();
                                }
                                reply
                            })?;
                            Ok((bundle, effect))
                        }
                        None => Ok((Bundle::scan(home, root)?, None)),
                    }
                })()
                .map_err(|e| e.to_string());
                if tx.send(JobEvent::Finished(Box::new(result))).is_ok() {
                    wake();
                }
            });
        match started {
            Ok(_) => self.loading = Some((job, rx)),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn drive(&mut self, services: &mut AppServices) -> Option<Box<Settings>> {
        let wake = services.reply_wake();
        self.advance(Some(services), wake)
    }
    pub fn reopen(ctx: &egui::Context, base: Settings) -> Self {
        ctx.request_repaint();
        Self::new(WizardOrigin::Reopen, base)
    }
    #[cfg(test)]
    pub(crate) fn hub_for_test(&mut self) -> &mut HubThemes {
        self.hub.as_mut().expect("hub area")
    }
    #[cfg(test)]
    pub(crate) fn pick_theme_for_test(&mut self, theme: &str) {
        self.wizard
            .edit(super::wizard::SetupEdit::Theme(theme.into()))
            .expect("the wizard takes edits");
    }
    /// 마지막 단계로 가서 완료를 누른 상태로 만든다. 다음에 그릴 때 완료된다.
    #[cfg(test)]
    pub(crate) fn finish_for_test(&mut self, theme: Option<&str>) {
        if let Some(theme) = theme {
            self.pick_theme_for_test(theme);
        }
        while self.wizard.step() != SetupStep::Done {
            self.wizard.next();
        }
        self.action = SetupAction::Next;
    }
    pub fn advance_reopened(&mut self, ctx: &egui::Context) -> Option<Box<Settings>> {
        let ctx = ctx.clone();
        self.advance(None, std::sync::Arc::new(move || ctx.request_repaint()))
    }
    /// 이번에 처리할 입력. 기다리던 완료는 제거가 끝나 화면이 다시 그려지면 이어진다. 그사이의 다른 입력은 완료를 거둔다.
    /// 포인터를 누르고 있으면 어느 버튼인지 뗄 때 정해지므로 그때까지 완료하지 않는다.
    fn take_action(&mut self) -> SetupAction {
        let action = std::mem::take(&mut self.action);
        if action == SetupAction::None && self.pointer_held {
            return action;
        }
        if std::mem::take(&mut self.finish_waits) && action == SetupAction::None {
            return SetupAction::Next;
        }
        action
    }
    /// 고른 테마를 제거하는 중이다.
    fn removes_picked_theme(&self) -> bool {
        let picked = self.wizard.preview().appearance.theme;
        self.hub
            .as_ref()
            .is_some_and(|hub| hub.is_removing(&picked))
    }
    fn review_valid(&self) -> bool {
        let Some(index) = self.reviewing else {
            return true;
        };
        self.bundle.as_ref().is_some_and(|bundle| {
            bundle.pages.get(index).is_some_and(|(id, _)| {
                bundle.step.settings_drafts().get(id).is_some_and(|draft| {
                    matches!(draft.verdict, super::plugins_step::DraftVerdict::Valid)
                })
            })
        })
    }

    /// 기다리는 저장의 결과를 받는다. 아직 오지 않았거나 저장이 끝나 창을 닫을 때 멈춘다.
    fn poll_save(
        &mut self,
        services: Option<&mut AppServices>,
    ) -> ControlFlow<Option<Box<Settings>>> {
        let Some((ticket, wait)) = &mut self.wait else {
            return ControlFlow::Continue(());
        };
        let result = match wait.poll() {
            SettingsPoll::Pending => return ControlFlow::Break(None),
            SettingsPoll::Ready(SettingsOutcome::Applied { saved: Ok(()), .. }) => {
                WizardSaveResult::Replaced
            }
            SettingsPoll::Ready(SettingsOutcome::Applied { saved: Err(e), .. }) => {
                WizardSaveResult::Failed(e.to_string())
            }
            SettingsPoll::Ready(SettingsOutcome::Rejected(e)) => WizardSaveResult::Failed(e),
            SettingsPoll::Ready(SettingsOutcome::Superseded) => WizardSaveResult::Superseded,
            SettingsPoll::Dropped => WizardSaveResult::Failed("settings worker stopped".into()),
        };
        let result = self.wizard.on_commit_result(*ticket, result);
        self.wait = None;
        let submitted = self.submitted.take();
        match result {
            CommitOutcome::Committed(settings) => return ControlFlow::Break(Some(settings)),
            CommitOutcome::Failed(e) => {
                if let (Some((revision, before)), Some(services)) = (submitted, services) {
                    services.settings_saves_mut().withdraw(revision, before);
                }
                self.error = Some(t_fmt("setup.save_failed", &e));
            }
            CommitOutcome::Stale => {}
        }
        ControlFlow::Continue(())
    }

    fn advance(
        &mut self,
        mut services: Option<&mut AppServices>,
        wake: std::sync::Arc<dyn Fn() + Send + Sync>,
    ) -> Option<Box<Settings>> {
        if let Some((job, rx)) = &mut self.loading {
            let result = loop {
                match rx.try_recv() {
                    Ok(JobEvent::Approved) => *job = PluginJob::Install,
                    Ok(JobEvent::Finished(result)) => break *result,
                    Err(TryRecvError::Empty) => return None,
                    Err(TryRecvError::Disconnected) => break Err("plugin worker stopped".into()),
                }
            };
            self.loading = None;
            match result {
                Ok((bundle, effect)) => {
                    self.bundle = Some(bundle);
                    if let Some(effect) = effect {
                        self.wizard.record_effect(effect);
                        if self.bundle.as_ref().is_some_and(|b| !b.pages.is_empty()) {
                            self.reviewing = Some(0);
                        } else {
                            self.wizard.next();
                        }
                    }
                }
                Err(error) => self.error = Some(error),
            }
        }
        if let ControlFlow::Break(done) = self.poll_save(services.as_deref_mut()) {
            return done;
        }
        let action = self.take_action();
        if action == SetupAction::None {
            return None;
        }
        self.error = None;
        if let Some(index) = self.reviewing {
            match action {
                SetupAction::Back => self.reviewing = index.checked_sub(1),
                // The same frame may edit a setting and activate Next.
                SetupAction::Next if !self.review_valid() => {}
                SetupAction::Next
                    if self
                        .bundle
                        .as_ref()
                        .is_some_and(|b| index + 1 < b.pages.len()) =>
                {
                    self.reviewing = Some(index + 1)
                }
                SetupAction::Next => {
                    self.reviewing = None;
                    self.wizard.next();
                }
                _ => {}
            }
            return None;
        }
        match action {
            SetupAction::Back => {
                if self.wizard.step() == SetupStep::Done {
                    self.reviewing = self
                        .bundle
                        .as_ref()
                        .and_then(|b| b.pages.len().checked_sub(1));
                }
                self.wizard.back();
            }
            SetupAction::Skip => self.wizard.skip(),
            SetupAction::Next => match self.wizard.step() {
                SetupStep::Plugins
                    if self
                        .bundle
                        .as_ref()
                        .is_none_or(|b| !b.step.pending_ids().is_empty()) =>
                {
                    self.start_job(wake, self.bundle.is_some());
                    return None;
                }
                SetupStep::Plugins if self.bundle.as_ref().is_some_and(|b| !b.pages.is_empty()) => {
                    self.reviewing = Some(0);
                }
                // 끝나야 파일이 남는지 안다.
                SetupStep::Done if self.removes_picked_theme() => self.finish_waits = true,
                SetupStep::Done => {
                    let Some(services) = services else {
                        let preview = self.wizard.preview();
                        if let Err(err) = preview.validate_runtime() {
                            self.error = Some(t_fmt("setup.save_failed", &err));
                            return None;
                        }
                        return Some(Box::new(preview));
                    };
                    let mut owner = Owner {
                        services,
                        base: self.wizard.preview(),
                        wait: None,
                        submitted: None,
                    };
                    // 편집은 테마의 id만 덮는다. 마법사가 보인 테마와 색을 넣는다.
                    let mut shown = self.wizard.preview().appearance;
                    put_theme_colors(&self.opened_theme, self.opened_theme_updated, &mut shown);
                    let put_theme = |latest: &mut AppearanceSettings| copy_theme(&shown, latest);
                    match self.wizard.commit(&mut owner, put_theme) {
                        Ok(ticket) => {
                            self.wait = owner.wait.map(|wait| (ticket, wait));
                            self.submitted = owner.submitted;
                        }
                        Err(CommitError::Invalid(reason) | CommitError::Rejected(reason)) => {
                            self.error = Some(t_fmt("setup.save_failed", &reason))
                        }
                        Err(CommitError::Busy) => {}
                    }
                }
                _ => self.wizard.next(),
            },
            _ => {}
        }
        match self.wizard.step() {
            SetupStep::Plugins if self.bundle.is_none() => self.start_job(wake, false),
            SetupStep::CliPath => {
                self.cli = Some(command_line::Plan::detect(
                    &self.wizard.preview().general.shell,
                ))
            }
            _ => {}
        }
        None
    }
}
