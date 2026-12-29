//! 플러그인 창이 Tasty Hub의 공식 플러그인을 찾고 설치·업데이트·제거하는 상태. Tasty Hub 탭과 Installed 탭이 함께 쓴다.
//!
//! 네트워크와 풀기는 작업 스레드에서 하고 결과는 그리기 전에 거둔다. 사용자가 찾기나 업데이트 확인을 누르기 전에는
//! 접속하지 않는다. 설치된 파일을 바꾸는 일은 App이 맡으므로 [`PluginsAction`]으로 넘긴다. 작업은 한 번에 하나다.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use tasty_host_plugin::install_approval::AuthResult;
use tasty_hub::{HubError, PluginPage, PluginSummary};
use tasty_i18n::{t, t_fmt, t_fmt2};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    HubListAction, HubListContent, HubListLabels, HubPager, HubPluginJob, HubPluginRow,
    HubPluginUninstall, HubPluginsAction, HubPluginsLabels, HubPluginsView, PluginStatus,
    PluginUpdateCheckView, StatusTone, VersionWarningView, hub_plugins,
};

use super::hub_themes::{run, stopped, take, wake};
use crate::app::plugins::plugin_glue::hub_fetch::{
    FetchError, HubPackage, OfficialHub, PluginHub, list_all, list_page, newer,
};
use crate::app::plugins::plugin_glue::hub_install::{HubInstall, HubProgress};
use crate::plugins_ui::PluginsAction;

/// 목록이 지금 보이는 것.
#[derive(Default)]
enum Listing {
    /// 아직 찾지 않았다.
    #[default]
    Closed,
    Loading,
    Ready(PluginPage),
    Failed(FetchError),
}

/// 도는 목록 읽기. 요청한 쪽은 [`HubPlugins::page`]에 있다.
struct Loading {
    result: Receiver<Result<PluginPage, HubError>>,
    /// 앞쪽부터 찾는다.
    back: bool,
}

/// 인증된 공식 플러그인이 있을 수 있는 쪽의 처음과 끝. 그 밖의 쪽은 읽어 보니 비어 있었다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    first: u32,
    last: u32,
}

impl Span {
    /// 아직 아무 쪽도 비었다고 알지 못한다.
    const ALL: Self = Self {
        first: 1,
        last: u32::MAX,
    };

    /// `asked`쪽을 요청한 [`list_page`]가 `read`를 돌려준 것으로 알게 된 빈 쪽을 뺀다.
    fn learn(&mut self, asked: u32, back: bool, read: &PluginPage) {
        let found = read.page;
        if read.plugins.is_empty() {
            // 모든 쪽을 읽었다.
            (self.first, self.last) = (found, found);
        } else if found > asked && (back || asked <= self.first) {
            self.first = found;
        } else if found < asked && !back {
            self.last = found;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    Install,
    Update,
    Uninstall,
}

enum Step {
    /// 받아서 푸는 중이다.
    Downloading(Receiver<Result<HubPackage, FetchError>>),
    /// 받은 플러그인이 다른 Tasty 버전용이다. 계속할지 묻는다.
    Warning {
        package: Arc<HubPackage>,
        title: &'static str,
        body: String,
        focus: bool,
    },
    /// 제거할지 묻는다. 인증이 거절되면 그 결과를 단 채 다시 묻는다.
    Confirm {
        refused: Option<AuthResult>,
        focus: bool,
    },
    /// App이 OS 인증을 받고 파일을 바꾸는 중이다.
    Running(HubProgress),
    Refused(AuthResult),
    /// 되지 않았다. 화면에 보일 한 줄이다.
    Failed(String),
}

/// 마지막으로 누른 작업. 되지 않은 것은 다음 작업이나 새 목록이 지운다.
struct Job {
    change: Change,
    plugin_id: String,
    name: String,
    /// 시작할 때 설치돼 있던 버전. 업데이트는 받은 것이 이보다 높을 때만 한다.
    installed: Option<String>,
    /// 작업이 도는 동안 시작한 자리가 가려졌다. 그 뒤에 물을 것이나 인증 거절, 실패는 보이지 않고 버린다.
    hidden: bool,
    step: Step,
}

/// 업데이트 확인.
#[derive(Default)]
enum Check {
    #[default]
    Rest,
    Running(Receiver<Result<Vec<PluginSummary>, HubError>>),
    Done,
    Failed(FetchError),
}

pub(crate) struct HubPlugins {
    hub: Arc<dyn PluginHub>,
    /// 검색 칸의 글자. 찾기를 누를 때 `searched`로 옮긴다.
    query: String,
    searched: String,
    page: u32,
    /// 마지막으로 읽은 쪽 수. 다른 쪽을 읽는 동안에도 쪽 이동이 자리를 지키게 남긴다.
    pages: u32,
    /// 이 목록에서 쪽 이동이 갈 수 있는 범위.
    span: Span,
    listing: Listing,
    loading: Option<Loading>,
    job: Option<Job>,
    check: Check,
    /// 마지막으로 성공한 확인이 읽은 hub의 플러그인. 다시 확인하는 동안과 실패한 뒤에도 남는다.
    latest: Option<BTreeMap<String, PluginSummary>>,
}

impl Default for HubPlugins {
    fn default() -> Self {
        Self::with_hub(Arc::new(OfficialHub::new()))
    }
}

impl std::fmt::Debug for HubPlugins {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubPlugins")
            .field("page", &self.page)
            .field("job", &self.job.as_ref().map(|job| &job.plugin_id))
            .finish_non_exhaustive()
    }
}

/// 설치된 플러그인의 id와 버전.
pub(crate) type InstalledVersions<'a> = BTreeMap<&'a str, &'a str>;

impl HubPlugins {
    pub(crate) fn with_hub(hub: Arc<dyn PluginHub>) -> Self {
        Self {
            hub,
            query: String::new(),
            searched: String::new(),
            page: 1,
            pages: 1,
            span: Span::ALL,
            listing: Listing::default(),
            loading: None,
            job: None,
            check: Check::default(),
            latest: None,
        }
    }

    /// 끝난 읽기와 받기를 거둔다. 창을 그릴 때마다 어느 탭에서든 부른다.
    pub(crate) fn poll(&mut self, actions: &mut Vec<PluginsAction>, ctx: &egui::Context) {
        if let Some(loading) = &self.loading
            && let Some(result) = take(&loading.result)
        {
            let back = loading.back;
            self.loading = None;
            self.listing = match result.unwrap_or_else(|| Err(stopped())) {
                Ok(page) => {
                    self.span.learn(self.page, back, &page);
                    self.page = page.page;
                    self.pages = page.pages;
                    Listing::Ready(page)
                }
                Err(error) => Listing::Failed(log_read(&error)),
            };
        }
        if let Check::Running(rx) = &self.check
            && let Some(result) = take(rx)
        {
            self.check = match result.unwrap_or_else(|| Err(stopped())) {
                Ok(found) => {
                    let by_id = found.into_iter().map(|it| (it.plugin_id.clone(), it));
                    self.latest = Some(by_id.collect());
                    Check::Done
                }
                Err(error) => Check::Failed(log_read(&error)),
            };
        }
        self.poll_download(actions, ctx);
    }

    fn poll_download(&mut self, actions: &mut Vec<PluginsAction>, ctx: &egui::Context) {
        let Some(job) = &mut self.job else {
            return;
        };
        let Step::Downloading(rx) = &job.step else {
            return;
        };
        let Some(result) = take(rx) else {
            return;
        };
        match result.unwrap_or(Err(FetchError::Write)) {
            Err(error) => job.step = Step::Failed(failure_line(job.change, error)),
            // 목록을 읽은 뒤 hub의 최신 버전이 바뀌었다.
            Ok(package) if !job.moves_up(&package) => {
                tracing::warn!(
                    "the hub answered with {} {}, which is not newer than the installed one",
                    package.id(),
                    package.version()
                );
                job.step = Step::Failed(failure_line(job.change, FetchError::Server));
            }
            Ok(package) => {
                let package = Arc::new(package);
                match package.other_tasty() {
                    None => job.hand_over(package, false, actions, ctx),
                    Some((target, current)) => {
                        job.step = Step::Warning {
                            package,
                            title: t("hub.plugins.version_warn_title"),
                            body: t_fmt2("hub.plugins.version_warn_body", &target, &current),
                            focus: true,
                        };
                    }
                }
            }
        }
        if job.hidden && !matches!(job.step, Step::Running(_)) {
            tracing::warn!(
                plugin = %job.plugin_id,
                "the download needs an answer or failed after its row was hidden; it is dropped"
            );
            self.job = None;
        }
        ctx.request_repaint();
    }

    /// App이 맡은 작업이 끝났다. 토스트로 알릴 것이 있으면 문장과 성공 여부를 돌려준다. `error`는 App의 원문이다.
    pub(crate) fn finish_job(&mut self, error: Option<String>) -> Option<(String, bool)> {
        let job = self.job.as_mut()?;
        let Step::Running(progress) = &job.step else {
            return None;
        };
        let Some(error) = error else {
            let key = match job.change {
                Change::Install => Some("hub.plugins.installed_toast"),
                Change::Update => Some("hub.plugins.updated_toast"),
                Change::Uninstall => None,
            };
            let message = key.map(|key| (t_fmt(key, &job.name), true));
            self.job = None;
            return message;
        };
        let refused = progress
            .answer()
            .filter(|answer| **answer != AuthResult::Approved)
            .cloned();
        job.step = match (job.change, refused) {
            (Change::Uninstall, refused @ Some(_)) => Step::Confirm {
                refused,
                focus: false,
            },
            (_, Some(refused)) => Step::Refused(refused),
            // 확인 줄에는 제거 실패를 적는 문구가 없어 Installed 탭의 제거처럼 토스트로 알린다.
            (Change::Uninstall, None) => {
                self.job = None;
                return Some((error, false));
            }
            // 인증 뒤에 되지 않은 것은 이 컴퓨터의 파일을 바꾸지 못한 것이다.
            (change, None) => Step::Failed(failure_line(change, FetchError::Write)),
        };
        if job.hidden {
            tracing::warn!(
                plugin = %job.plugin_id,
                "the job was refused or failed after its row was hidden; it is dropped"
            );
            self.job = None;
        }
        None
    }

    /// 작업을 시작한 자리가 가려질 때 답하지 않은 질문이나 되지 않은 결과를 닫는다. 시작한 작업은 계속하지만, 받거나
    /// App이 끝낸 뒤에 물을 것이나 실패가 생기면 그때 버린다.
    pub(crate) fn drop_idle_job(&mut self) {
        self.dismiss();
        if let Some(job) = &mut self.job {
            job.hidden = true;
        }
    }

    /// Esc로 질문이나 되지 않은 결과를 닫는다. 자리는 그대로 보이므로 도는 작업에는 아무것도 하지 않는다.
    pub(crate) fn dismiss(&mut self) {
        if !self.busy() {
            self.job = None;
        }
    }

    /// 질문이 열렸거나 작업이 돌아 Esc를 가져간다.
    pub(crate) fn takes_escape(&self) -> bool {
        matches!(
            self.job.as_ref().map(|job| &job.step),
            Some(
                Step::Warning { .. }
                    | Step::Confirm { .. }
                    | Step::Downloading(_)
                    | Step::Running(_)
            )
        )
    }

    /// 받거나 바꾸는 중이다.
    pub(crate) fn busy(&self) -> bool {
        matches!(
            self.job.as_ref().map(|job| &job.step),
            Some(Step::Downloading(_) | Step::Running(_))
        )
    }

    /// `installed`가 있으면 그 버전을 업데이트하고, 없으면 새로 설치한다.
    fn start(&mut self, item: &PluginSummary, installed: Option<&str>, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        let change = if installed.is_some() {
            Change::Update
        } else {
            Change::Install
        };
        let (hub, id, plugin_id) = (self.hub.clone(), item.id.clone(), item.plugin_id.clone());
        let work = move || hub.fetch(&id, &plugin_id);
        let step = match run("hub-plugin-download", wake(ctx), work) {
            Ok(result) => Step::Downloading(result),
            Err(error) => Step::Failed(failure_line(change, FetchError::from(&error))),
        };
        self.job = Some(Job {
            change,
            plugin_id: item.plugin_id.clone(),
            name: item.name.clone(),
            installed: installed.map(str::to_owned),
            hidden: false,
            step,
        });
    }

    /// 경고를 보고도 계속한다.
    pub(crate) fn proceed(&mut self, actions: &mut Vec<PluginsAction>, ctx: &egui::Context) {
        if let Some(job) = &mut self.job
            && let Step::Warning { package, .. } = &job.step
        {
            let package = package.clone();
            job.hand_over(package, true, actions, ctx);
        }
    }

    // ── Tasty Hub 탭 ─────────────────────────────────────────

    /// 영역을 그리고 누른 것을 시작한다.
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        theme: &Theme,
        installed: &InstalledVersions<'_>,
        actions: &mut Vec<PluginsAction>,
    ) {
        let ctx = ui.ctx().clone();
        let Some(action) = self.draw(ui, theme, installed) else {
            return;
        };
        match action {
            HubPluginsAction::List(HubListAction::Find | HubListAction::Search) => {
                self.search(&ctx);
            }
            HubPluginsAction::List(HubListAction::Page(page)) => self.load(page, &ctx),
            HubPluginsAction::List(HubListAction::Retry) => {
                self.span = Span::ALL;
                self.load(self.page, &ctx);
            }
            HubPluginsAction::Go(id) => {
                if let Some(item) = self.listed(&id) {
                    let version = installed.get(item.plugin_id.as_str()).copied();
                    self.start(&item, version, &ctx);
                }
            }
            HubPluginsAction::Proceed(_) => self.proceed(actions, &ctx),
            HubPluginsAction::AskUninstall(id) => {
                if let Some(item) = self.listed(&id).filter(|_| !self.busy()) {
                    self.job = Some(Job {
                        change: Change::Uninstall,
                        plugin_id: item.plugin_id,
                        name: item.name,
                        installed: None,
                        hidden: false,
                        step: Step::Confirm {
                            refused: None,
                            focus: true,
                        },
                    });
                }
            }
            HubPluginsAction::Uninstall(_) => {
                if let Some(job) = &mut self.job
                    && matches!(job.step, Step::Confirm { .. })
                {
                    let progress = HubProgress::new(wake(&ctx));
                    job.step = Step::Running(progress.clone());
                    actions.push(PluginsAction::HubUninstall {
                        id: job.plugin_id.clone(),
                        progress,
                    });
                }
            }
            HubPluginsAction::Cancel(_) => self.drop_idle_job(),
        }
        ctx.request_repaint();
    }

    fn listed(&self, id: &str) -> Option<PluginSummary> {
        match &self.listing {
            Listing::Ready(page) => page.plugins.iter().find(|it| it.id == id).cloned(),
            _ => None,
        }
    }

    /// 검색 칸의 글자로 첫 쪽을 읽는다.
    fn search(&mut self, ctx: &egui::Context) {
        self.searched = self.query.trim().to_owned();
        self.pages = 1;
        self.span = Span::ALL;
        self.load(1, ctx);
    }

    fn pager(&self) -> HubPager {
        HubPager {
            page: self.page,
            pages: self.pages,
            previous: self.page > self.span.first,
            next: self.page < self.span.last.min(self.pages),
        }
    }

    /// 보이는 검색어의 `page`쪽을 읽는다. 그 쪽에 보일 것이 없으면 [`list_page`]가 다른 쪽을 준다. 앞서 읽던 것과 답하지 않은 질문, 되지 않은 결과는 버린다.
    fn load(&mut self, page: u32, ctx: &egui::Context) {
        let back = page < self.page;
        self.page = page;
        self.listing = Listing::Loading;
        self.drop_idle_job();
        let (hub, query) = (self.hub.clone(), self.searched.clone());
        let work = move || list_page(&*hub, &query, page, back);
        match run("hub-plugin-list", wake(ctx), work) {
            Ok(result) => self.loading = Some(Loading { result, back }),
            Err(error) => self.listing = Listing::Failed(FetchError::from(&error)),
        }
    }

    fn draw(
        &mut self,
        ui: &mut egui::Ui,
        theme: &Theme,
        installed: &InstalledVersions<'_>,
    ) -> Option<HubPluginsAction> {
        let locked = self.busy();
        let job_text = self.job.as_ref().map(Job::text);
        let confirm_title = self
            .job
            .as_ref()
            .map(|job| t_fmt("plugins.uninstall_confirm_title", &job.name))
            .unwrap_or_default();
        let focus = self.job.as_mut().is_some_and(Job::take_focus);
        let mut rows = Vec::new();
        let content = match &self.listing {
            Listing::Closed => None,
            Listing::Loading => Some(HubListContent::Loading),
            Listing::Failed(error) => Some(HubListContent::Failed {
                reason: error.reason(),
                note: Some(t("hub.plugins.offline_note")),
            }),
            Listing::Ready(page) if page.plugins.is_empty() => Some(if self.searched.is_empty() {
                HubListContent::Empty
            } else {
                HubListContent::NoMatch
            }),
            Listing::Ready(page) => {
                rows.extend(page.plugins.iter().map(|item| {
                    let version = installed.get(item.plugin_id.as_str()).copied();
                    let job = self
                        .job
                        .as_ref()
                        .filter(|job| job.plugin_id == item.plugin_id)
                        .zip(job_text.as_ref());
                    HubPluginRow {
                        id: &item.id,
                        name: &item.name,
                        summary: &item.summary,
                        author: &item.owner,
                        version: &item.version,
                        certified: item.certified,
                        installed: version,
                        update: version.is_some_and(|version| newer(&item.version, version)),
                        job: job.map(|(job, text)| row_job(job, text, &confirm_title, focus)),
                    }
                }));
                Some(HubListContent::List)
            }
        };
        let view = HubPluginsView {
            heading: egui::RichText::new(t("hub.plugins.title").to_uppercase())
                .size(theme.font_size_micro.value())
                .color(theme.text_muted().to_egui()),
            labels: labels(),
            content,
            rows: &rows,
            pager: self.pager(),
            locked,
        };
        hub_plugins(ui, theme, view, &mut self.query)
    }

    // ── Installed 탭 ─────────────────────────────────────────

    /// 마지막으로 성공한 확인에서 이 플러그인의 hub 버전이 더 높으면 그 버전.
    pub(crate) fn update_for(&self, plugin_id: &str, installed: &str) -> Option<&str> {
        let item = self.latest.as_ref()?.get(plugin_id)?;
        newer(&item.version, installed).then_some(item.version.as_str())
    }

    pub(crate) fn start_update(&mut self, plugin_id: &str, installed: &str, ctx: &egui::Context) {
        let item = self.latest.as_ref().and_then(|it| it.get(plugin_id));
        if let Some(item) = item.cloned() {
            self.start(&item, Some(installed), ctx);
        }
    }

    /// 이 플러그인에 도는 업데이트나 그 결과. 설치와 제거는 Tasty Hub 탭의 행만 보인다.
    pub(crate) fn job_for(&mut self, plugin_id: &str) -> Option<BarJob> {
        let job = self
            .job
            .as_mut()
            .filter(|job| job.plugin_id == plugin_id && job.change == Change::Update)?;
        let focus = job.take_focus();
        let warning = match &job.step {
            Step::Warning { title, body, .. } => Some((*title, body.clone())),
            _ => None,
        };
        Some(BarJob {
            text: job.text(),
            warning,
            focus,
        })
    }

    /// hub의 모든 플러그인을 읽는다.
    pub(crate) fn check_updates(&mut self, ctx: &egui::Context) {
        if matches!(self.check, Check::Running(_)) {
            return;
        }
        let hub = self.hub.clone();
        self.check = match run("hub-plugin-check", wake(ctx), move || list_all(&*hub)) {
            Ok(result) => Check::Running(result),
            Err(error) => Check::Failed(FetchError::from(&error)),
        };
    }

    /// 업데이트 확인 띠에 놓을 문구.
    pub(crate) fn check_line(&self, installed: &InstalledVersions<'_>) -> CheckLine {
        let (tone, text) = match &self.check {
            Check::Rest => (None, String::new()),
            Check::Running(_) => (None, t("hub.plugins.checking").to_owned()),
            Check::Failed(error) => (
                Some(StatusTone::Danger),
                t_fmt("hub.plugins.check_failed", error.reason()),
            ),
            Check::Done => {
                let found = installed
                    .iter()
                    .filter(|(id, version)| self.update_for(id, version).is_some())
                    .count();
                if found == 0 {
                    (
                        Some(StatusTone::Success),
                        t("hub.plugins.up_to_date").to_owned(),
                    )
                } else {
                    (
                        Some(StatusTone::Info),
                        t_fmt("hub.plugins.updates_found", &found.to_string()),
                    )
                }
            }
        };
        CheckLine {
            tone,
            text,
            button: t(if matches!(self.check, Check::Failed(_)) {
                "hub.plugins.try_again"
            } else {
                "hub.plugins.check_updates"
            }),
            enabled: !installed.is_empty()
                && !self.busy()
                && !matches!(self.check, Check::Running(_)),
        }
    }
}

/// 업데이트 확인 띠의 문구와 버튼.
pub(crate) struct CheckLine {
    /// 없으면 `text`가 진행 중인 확인이거나, 비었으면 아직 확인하지 않았다.
    tone: Option<StatusTone>,
    text: String,
    button: &'static str,
    enabled: bool,
}

impl CheckLine {
    pub(crate) fn view(&self) -> PluginUpdateCheckView<'_> {
        PluginUpdateCheckView {
            status: match self.tone {
                Some(tone) => Some(PluginStatus::Line {
                    tone,
                    text: &self.text,
                }),
                None => (!self.text.is_empty()).then_some(PluginStatus::Progress(&self.text)),
            },
            button: self.button,
            enabled: self.enabled,
        }
    }
}

/// Installed 탭의 액션 바가 그릴 작업.
pub(crate) struct BarJob {
    text: JobText,
    warning: Option<(&'static str, String)>,
    focus: bool,
}

impl BarJob {
    pub(crate) fn status(&self) -> Option<PluginStatus<'_>> {
        self.text.status()
    }

    /// 버전 경고를 묻는 중이면 바의 내용을 대신한다.
    pub(crate) fn warning(&self) -> Option<VersionWarningView<'_>> {
        let (title, body) = self.warning.as_ref()?;
        Some(warning_view(Change::Update, title, body, self.focus))
    }
}

impl Job {
    /// 업데이트이면 받은 것이 설치된 것보다 높은지. 새 설치는 언제나 참이다.
    fn moves_up(&self, package: &HubPackage) -> bool {
        self.installed
            .as_ref()
            .is_none_or(|installed| newer(package.version(), installed))
    }

    /// 받은 것을 App에 넘긴다. `accepted`는 다른 Tasty 버전용이라는 경고를 보고 계속했는지다.
    fn hand_over(
        &mut self,
        package: Arc<HubPackage>,
        accepted: bool,
        actions: &mut Vec<PluginsAction>,
        ctx: &egui::Context,
    ) {
        let progress = HubProgress::new(wake(ctx));
        self.step = Step::Running(progress.clone());
        let install = HubInstall {
            any_tasty: package.any_tasty(accepted),
            package,
            progress,
        };
        actions.push(match self.change {
            Change::Update => PluginsAction::HubUpdate(install),
            Change::Install | Change::Uninstall => PluginsAction::HubInstall(install),
        });
    }

    /// 질문이 막 열렸으면 취소 버튼으로 포커스를 한 번 옮긴다.
    fn take_focus(&mut self) -> bool {
        match &mut self.step {
            Step::Warning { focus, .. } | Step::Confirm { focus, .. } => std::mem::take(focus),
            _ => false,
        }
    }

    fn text(&self) -> JobText {
        match &self.step {
            Step::Downloading(_) => JobText::Downloading,
            Step::Warning { .. } | Step::Confirm { refused: None, .. } => JobText::None,
            Step::Confirm {
                refused: Some(refused),
                ..
            }
            | Step::Refused(refused) => {
                let (tone, line) = refused_line(refused);
                let nothing = t(if self.change == Change::Uninstall {
                    "plugin_auth.nothing_removed"
                } else {
                    "plugin_auth.nothing_installed"
                });
                JobText::Line(tone, format!("{line} {nothing}"))
            }
            Step::Running(progress) => match progress.answer() {
                None => JobText::Waiting,
                Some(_) => JobText::Working(t(match self.change {
                    Change::Install | Change::Update => "plugin_auth.installing",
                    Change::Uninstall => "plugin_auth.uninstalling",
                })),
            },
            Step::Failed(line) => JobText::Line(StatusTone::Danger, line.clone()),
        }
    }
}

/// 작업의 지금 단계나 결과를 적은 문구.
enum JobText {
    None,
    Downloading,
    Waiting,
    Working(&'static str),
    Line(StatusTone, String),
}

impl JobText {
    fn status(&self) -> Option<PluginStatus<'_>> {
        Some(match self {
            Self::None => return None,
            Self::Downloading => PluginStatus::Progress(t("hub.plugins.downloading")),
            Self::Waiting => PluginStatus::Waiting {
                text: t("plugin_auth.waiting"),
                note: t("plugin_auth.waiting_note"),
            },
            Self::Working(text) => PluginStatus::Working(text),
            Self::Line(tone, text) => PluginStatus::Line { tone: *tone, text },
        })
    }
}

/// OS 인증이 승인으로 끝나지 않았을 때의 색과 문장. 첫 실행 마법사도 쓴다.
pub(crate) fn refused_line(result: &AuthResult) -> (StatusTone, String) {
    match result {
        AuthResult::Approved | AuthResult::Cancelled => {
            (StatusTone::Info, t("plugin_auth.canceled").to_owned())
        }
        AuthResult::Failed(reason) => (StatusTone::Danger, t_fmt("plugin_auth.failed", reason)),
        AuthResult::Unavailable(reason) => (
            StatusTone::Warning,
            t_fmt("plugin_auth.unavailable", reason),
        ),
    }
}

fn warning_view<'a>(
    change: Change,
    title: &'a str,
    body: &'a str,
    focus_cancel: bool,
) -> VersionWarningView<'a> {
    VersionWarningView {
        title,
        body,
        cancel: t("button.cancel"),
        go: t(if change == Change::Update {
            "hub.plugins.update_anyway"
        } else {
            "hub.plugins.install_anyway"
        }),
        plain: false,
        focus_cancel,
    }
}

fn row_job<'a>(
    job: &'a Job,
    text: &'a JobText,
    confirm_title: &'a str,
    focus_cancel: bool,
) -> HubPluginJob<'a> {
    let running = matches!(job.step, Step::Downloading(_) | Step::Running(_));
    if let Step::Warning { title, body, .. } = &job.step {
        return HubPluginJob::Warning(warning_view(job.change, title, body, focus_cancel));
    }
    if job.change == Change::Uninstall {
        return HubPluginJob::Uninstall(HubPluginUninstall {
            title: confirm_title,
            note: t(if crate::plugin::is_builtin_plugin(&job.plugin_id) {
                "plugins.uninstall_builtin_note"
            } else {
                "plugins.uninstall_note"
            }),
            needs_confirm: t("plugin_auth.needs_confirm"),
            status: text.status(),
            running,
            focus_cancel,
        });
    }
    HubPluginJob::Status {
        status: text
            .status()
            .unwrap_or(PluginStatus::Progress(t("hub.plugins.downloading"))),
        running,
    }
}

fn failure_line(change: Change, error: FetchError) -> String {
    let key = match change {
        Change::Install => "hub.plugins.install_failed",
        Change::Update | Change::Uninstall => "hub.plugins.update_failed",
    };
    t_fmt(key, error.reason())
}

fn log_read(error: &HubError) -> FetchError {
    tracing::warn!("cannot read the plugins of the hub: {error}");
    FetchError::from(error)
}

fn labels() -> HubPluginsLabels<'static> {
    HubPluginsLabels {
        list: HubListLabels {
            intro: t("hub.plugins.intro"),
            find: t("hub.plugins.find"),
            search_placeholder: t("hub.plugins.search_placeholder"),
            loading: t("hub.plugins.loading"),
            no_match_title: t("hub.plugins.no_match_title"),
            no_match_hint: t("hub.plugins.no_match_hint"),
            empty_title: t("hub.plugins.empty_title"),
            load_failed: t("hub.plugins.load_failed"),
            try_again: t("hub.plugins.try_again"),
            previous_page: t("hub.plugins.previous_page"),
            next_page: t("hub.plugins.next_page"),
        },
        install: t("hub.plugins.install"),
        update: t("hub.plugins.update"),
        uninstall: t("plugins.uninstall"),
        cancel: t("button.cancel"),
        certified: t("setup.plugin_certified"),
        installed: t("hub.plugins.installed"),
        update_available: t("hub.plugins.update_available"),
    }
}

#[cfg(test)]
#[path = "tests/hub_plugins_tests.rs"]
mod tests;
