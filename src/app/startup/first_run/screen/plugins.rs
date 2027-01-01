//! 6단계의 흐름. 동봉 플러그인은 목록과 상관없이 모두 설치하고, Hub에서 고르거나 GitHub에서 모두 받을 것을 차례로 받아 같은 묶음에
//! 넣는다. OS 인증은 묶음마다 한 번이다. 읽기·받기·설치는 작업 스레드에서 돌고 결과는 [`Screen::advance`]가 거둔다.
//! 서버가 답하지 않아도 동봉 설치와 다음 단계는 막지 않는다.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use tasty_host_plugin::install_approval::{ApprovalReply, AuthResult, Request};
use tasty_host_plugin::official::OFFICIAL_PLUGIN_IDS;
use tasty_hub::{HubError, PluginSummary, ReleasePlugin};
use tasty_i18n::{t, t_fmt};
use tasty_ui_widgets::{SetupAction, SetupNotInstalled};

use super::super::{
    bundle::{Bundle, Label, Received},
    plugins_step::AuthState,
    wizard::{ExternalEffect, SetupStep},
};
use super::{JobEvent, PluginJob, Screen};
use crate::app::plugins::plugin_glue::{
    hub_fetch::{FetchError, HubPackage, PluginHub, list_all},
    os_approval,
    release_fetch::{OfficialPlugins, wanted},
};
use crate::view::hub_plugins::refused_line;
use crate::view::hub_themes::{Wake, run, stopped, take};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Hub,
    Release,
}

impl Source {
    pub(super) fn reason(self, error: FetchError) -> &'static str {
        match self {
            Self::Hub => error.reason(),
            Self::Release => error.release_reason(),
        }
    }
}

pub(super) enum Listed {
    Hub(Vec<PluginSummary>),
    Release(String, Vec<ReleasePlugin>),
}

pub(super) struct PluginItem {
    pub(super) plugin_id: String,
    /// Hub 항목의 id 또는 릴리스 파일 이름.
    key: String,
    pub(super) name: String,
    pub(super) id_only: bool,
    pub(super) summary: String,
    pub(super) version: String,
    pub(super) certified: bool,
}

impl PluginItem {
    /// 받은 패키지의 이름과 설명을 행에 옮긴다.
    fn copy_text_from(&mut self, package: &HubPackage) {
        self.id_only = false;
        package.name().clone_into(&mut self.name);
        package.summary().clone_into(&mut self.summary);
    }
}

impl From<PluginSummary> for PluginItem {
    fn from(item: PluginSummary) -> Self {
        Self {
            plugin_id: item.plugin_id,
            key: item.id,
            name: item.name,
            id_only: false,
            summary: item.summary,
            version: item.version,
            certified: item.certified,
        }
    }
}

impl From<ReleasePlugin> for PluginItem {
    fn from(item: ReleasePlugin) -> Self {
        Self {
            name: item.id.clone(),
            id_only: true,
            plugin_id: item.id,
            key: item.file,
            summary: String::new(),
            version: item.version,
            certified: false,
        }
    }
}

#[derive(Default)]
pub(super) enum HubList {
    #[default]
    Closed,
    Loading(Receiver<Result<Listed, HubError>>),
    Ready(Vec<PluginItem>),
    Failed(FetchError),
    NothingToGet,
}

/// 고른 것을 차례로 받는 중이다.
pub(super) struct Fetch {
    /// 받을 플러그인의 id. 이 순서로 받는다.
    pub(super) ids: Vec<String>,
    pub(super) done: usize,
    results: Receiver<Result<HubPackage, FetchError>>,
}

/// 고른 것에 일어나는 일. 설치하는 동안에는 [`Screen::loading`]이 이어받는다.
#[derive(Default)]
pub(super) enum Run {
    #[default]
    Rest,
    Fetching(Fetch),
    /// 다른 Tasty 버전용이 섞여 있어 계속할지 묻는다. 막 물었으면 `focus`가 참이다.
    Warning {
        focus: bool,
    },
    /// 끝났다. 무엇이 되고 안 됐는지 보인다.
    Ended,
}

/// 설치가 끝난 뒤.
#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    /// 결과를 보이고 사용자가 넘어간다.
    Show,
    /// 바로 넘어간다.
    Leave,
}

/// 작업 스레드가 [`Bundle`]과 받은 것을 가져간 동안 목록을 그대로 그릴 값.
pub(super) struct Moved {
    /// 마법사 전에 설치돼 있던 플러그인의 id와 버전. [`Bundle::before`]와 같다.
    pub(super) before: BTreeMap<String, Option<String>>,
    /// 이 마법사에서 설치한 플러그인의 id.
    pub(super) installed: BTreeSet<String>,
    /// 동봉 후보의 id와 버전.
    pub(super) candidates: BTreeMap<String, String>,
    pub(super) labels: BTreeMap<String, Label>,
    pub(super) received: BTreeMap<String, MovedPackage>,
}

/// 작업 스레드가 가져간 [`HubPackage`]에서 행이 보이는 것.
pub(super) struct MovedPackage {
    pub(super) version: String,
    /// 다른 Tasty 버전용이면 그 버전과 실행 중인 버전.
    pub(super) other_tasty: Option<(String, String)>,
}

impl Moved {
    fn new(bundle: &Bundle, received: &BTreeMap<String, Received>) -> Self {
        Self {
            before: bundle.before.clone(),
            installed: bundle.step.installed().iter().cloned().collect(),
            candidates: bundle.step.candidates().clone(),
            labels: bundle.labels.clone(),
            received: received
                .iter()
                .map(|(id, item)| {
                    let package = MovedPackage {
                        version: item.package.version().to_owned(),
                        other_tasty: item.package.other_tasty(),
                    };
                    (id.clone(), package)
                })
                .collect(),
        }
    }
}

type Authorize = Arc<dyn Fn(Request) -> ApprovalReply + Send + Sync>;

pub(super) struct HubStep {
    hub: Arc<dyn PluginHub>,
    pub(super) release: Arc<dyn OfficialPlugins>,
    pub(super) source: Source,
    /// 지금 보이는 목록의 태그. 받지 못한 파일을 다시 받을 때도 같은 릴리스를 쓴다.
    tag: Option<String>,
    /// OS 인증. 시험은 대역을 넣는다.
    pub(super) authorize: Authorize,
    pub(super) list: HubList,
    /// 고른 플러그인의 id.
    pub(super) selected: BTreeSet<String>,
    pub(super) run: Run,
    /// 받아서 풀어 둔 것. 설치하거나 다시 고르면 버린다.
    pub(super) received: BTreeMap<String, Received>,
    /// 받아서 설치까지 한 것의 id와 받은 버전.
    pub(super) installed: BTreeMap<String, String>,
    /// 설치하는 동안에만 있다.
    pub(super) moved: Option<Moved>,
    /// OS 인증 전에 빠진 것과 이유.
    pub(super) left_out: BTreeMap<String, FetchError>,
    /// 마지막 OS 인증이 물은 것.
    asked: Vec<String>,
    after: After,
    /// 화면을 다시 그려야 하는 변화를 센다.
    pub(super) revision: u32,
}

impl HubStep {
    pub(super) fn new(hub: Arc<dyn PluginHub>) -> Self {
        Self {
            hub,
            release: default_release(),
            source: Source::Hub,
            tag: None,
            authorize: Arc::new(os_approval::authorize_if_required),
            list: HubList::default(),
            selected: BTreeSet::new(),
            run: Run::default(),
            received: BTreeMap::new(),
            installed: BTreeMap::new(),
            moved: None,
            left_out: BTreeMap::new(),
            asked: Vec::new(),
            after: After::Show,
            revision: 0,
        }
    }

    /// 목록이 준 플러그인. 아직 없으면 비었다.
    pub(super) fn items(&self) -> &[PluginItem] {
        match &self.list {
            HubList::Ready(items) => items,
            _ => &[],
        }
    }
}

impl Screen {
    pub(super) fn enter_plugins(&mut self, wake: Wake) {
        if self.bundle.is_none() && self.loading.is_none() && self.error.is_none() {
            self.scan_bundle(wake);
        }
        if matches!(self.official.list, HubList::Failed(_)) {
            self.official.list = HubList::Closed;
        }
    }

    fn skip_download(&self, id: &str) -> bool {
        self.bundle.as_ref().is_none_or(|bundle| {
            bundle.before.contains_key(id)
                || bundle.step.candidates().contains_key(id)
                || bundle
                    .step
                    .installed()
                    .iter()
                    .any(|installed| installed == id)
        })
    }

    pub(super) fn release_shown(&self) -> bool {
        self.official.source == Source::Release && !matches!(self.official.list, HubList::Closed)
    }

    pub(super) fn can_get_all(&self) -> bool {
        tasty_hub::current_platform().is_some()
            && OFFICIAL_PLUGIN_IDS.iter().any(|id| !self.skip_download(id))
    }

    pub(super) fn load_plugins(&mut self, source: Source, wake: Wake) {
        let hub = self.official.hub.clone();
        let release = self.official.release.clone();
        self.official.source = source;
        self.official.tag = None;
        let read = move || match source {
            Source::Hub => list_all(&*hub).map(Listed::Hub),
            Source::Release => release
                .list()
                .map(|(tag, items)| Listed::Release(tag, items)),
        };
        self.official.list = match run("setup-plugin-list", wake, read) {
            Ok(result) => HubList::Loading(result),
            Err(error) => HubList::Failed(FetchError::from(&error)),
        };
        self.official.revision += 1;
    }

    fn poll_list(&mut self, wake: &Wake) {
        let HubList::Loading(rx) = &self.official.list else {
            return;
        };
        // advance는 버튼을 처리하기 전에 결과를 거둔다. 떠나는 프레임에는 자동 받기를 시작하지 않는다.
        if self.official.source == Source::Release
            && (!self.on_plugins()
                || matches!(
                    self.action,
                    SetupAction::Next | SetupAction::Skip | SetupAction::Back | SetupAction::Quit
                ))
        {
            self.official.list = HubList::Closed;
            self.official.revision += 1;
            return;
        }
        let Some(result) = take(rx) else {
            return;
        };
        self.official.revision += 1;
        match result.unwrap_or_else(|| Err(stopped())) {
            Ok(Listed::Hub(items)) => {
                self.official.list =
                    HubList::Ready(items.into_iter().map(PluginItem::from).collect());
            }
            Ok(Listed::Release(tag, items)) => {
                let items = wanted(items, |id| self.skip_download(id));
                if items.is_empty() {
                    self.official.list = HubList::NothingToGet;
                    return;
                }
                let ids: Vec<_> = items.iter().map(|item| item.id.clone()).collect();
                self.official.tag = Some(tag);
                self.official.selected = ids.iter().cloned().collect();
                self.official.list =
                    HubList::Ready(items.into_iter().map(PluginItem::from).collect());
                self.fetch(ids, wake.clone());
            }
            Err(error) => {
                tracing::warn!("cannot read the official plugin list: {error}");
                self.official.list = HubList::Failed(FetchError::from(&error));
            }
        }
    }

    /// 읽은 목록과 받은 플러그인을 거둔다.
    pub(super) fn poll_plugins(&mut self, wake: &Wake) {
        self.poll_list(wake);
        let Run::Fetching(fetch) = &mut self.official.run else {
            return;
        };
        while fetch.done < fetch.ids.len() {
            let result = match fetch.results.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err(FetchError::Write),
            };
            let id = fetch.ids[fetch.done].clone();
            fetch.done += 1;
            self.official.revision += 1;
            match result {
                Ok(package) => {
                    // 설치 스레드에 패키지를 넘긴 동안과 설치가 끝난 뒤에도 행의 이름과 설명을 유지한다.
                    if self.official.source == Source::Release
                        && let HubList::Ready(items) = &mut self.official.list
                        && let Some(item) = items.iter_mut().find(|it| it.plugin_id == id)
                    {
                        item.copy_text_from(&package);
                    }
                    let received = Received {
                        package: Arc::new(package),
                        accepted: false,
                    };
                    self.official.received.insert(id, received);
                }
                Err(error) => {
                    self.official.left_out.insert(id, error);
                }
            }
        }
        self.warn_or_install(wake.clone());
    }

    /// 6단계에서 누른 것을 처리한다.
    pub(super) fn plugins_action(&mut self, action: SetupAction, wake: Wake) {
        match action {
            SetupAction::WarningCancel => self.cancel_warning(),
            SetupAction::WarningGo if self.warns() => {
                for item in self.official.received.values_mut() {
                    // 동의는 경고에 이름이 나온 것에만 준다.
                    item.accepted = item.package.other_tasty().is_some();
                }
                self.install(wake);
            }
            _ if self.plugins_locked() => {}
            SetupAction::Next if self.bundle.is_none() => self.scan_bundle(wake),
            SetupAction::Skip if self.bundle.is_none() => self.forward(),
            SetupAction::Next if self.next_installs() => {
                let ids = self.official.selected.iter().cloned().collect();
                self.fetch(ids, wake);
            }
            SetupAction::Retry => {
                let ids = self.official.left_out.keys().cloned().collect();
                self.fetch(ids, wake);
            }
            SetupAction::Next | SetupAction::Skip => self.leave(wake),
            _ => {}
        }
    }

    pub(super) fn cancel_warning(&mut self) {
        if self.warns() {
            self.official.run = Run::Rest;
            self.official.received.clear();
            self.official.left_out.clear();
            self.official.revision += 1;
        }
    }

    /// 받거나 묻는 중이라 버튼 줄과 목록을 끈다.
    pub(super) fn plugins_locked(&self) -> bool {
        self.loading.is_some() || self.warns() || matches!(self.official.run, Run::Fetching(_))
    }

    // 아래 두 도우미를 부르는 App 시험은 Linux에서만 컴파일한다.
    /// 6단계에서 버전 경고가 떠 있는 상태로 만든다.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn warn_for_test(&mut self) {
        while self.wizard.step() != SetupStep::Plugins {
            self.wizard.next();
        }
        self.official.run = Run::Warning { focus: true };
    }

    /// 6단계에서 플러그인 하나를 내려받는 상태로 만든다. 돌려준 함수를 부르면 받지 못하고 끝난다.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn fetch_for_test(&mut self) -> Box<dyn FnOnce()> {
        while self.wizard.step() != SetupStep::Plugins {
            self.wizard.next();
        }
        let (tx, results) = mpsc::channel();
        self.official.run = Run::Fetching(Fetch {
            ids: vec!["com.tasty.test".into()],
            done: 0,
            results,
        });
        Box::new(move || drop(tx))
    }

    /// 설치하지 않은 동봉 플러그인이 있다.
    pub(super) fn bundled_pending(&self) -> usize {
        self.bundle.as_ref().map_or(0, |b| b.step.pending().len())
    }

    /// 마지막 묶음이 설치되지 않은 이유. 승인됐거나 아직 묻지 않았으면 `None`이다.
    pub(super) fn refusal(&self) -> Option<Refusal<'_>> {
        let step = &self.bundle.as_ref()?.step;
        match (step.install_error(), step.auth()) {
            (Some(error), _) => Some(Refusal::Install(error)),
            (None, AuthState::Done(result)) if *result != AuthResult::Approved => {
                Some(Refusal::Auth(result))
            }
            _ => None,
        }
    }

    /// 주 버튼이 설치인지. 아니면 다음 단계로 간다.
    pub(super) fn next_installs(&self) -> bool {
        if self.bundle.is_none() || matches!(self.official.run, Run::Ended) {
            return false;
        }
        self.refusal().is_some()
            || (!self.official.items().is_empty()
                && (self.bundled_pending() > 0 || !self.official.selected.is_empty()))
    }

    /// `ids`를 차례로 받은 뒤 설치한다. 앞에서 받아 둔 것은 다시 받지 않는다.
    fn fetch(&mut self, ids: Vec<String>, wake: Wake) {
        self.official.after = if self.official.items().is_empty() {
            After::Leave
        } else {
            After::Show
        };
        self.official.left_out.clear();
        self.official.received.retain(|id, _| ids.contains(id));
        let queue: Vec<_> = self
            .official
            .items()
            .iter()
            .filter(|item| {
                ids.contains(&item.plugin_id)
                    && !self.official.received.contains_key(&item.plugin_id)
            })
            .map(|item| (item.plugin_id.clone(), item.key.clone()))
            .collect();
        self.official.revision += 1;
        if queue.is_empty() {
            self.warn_or_install(wake);
            return;
        }
        let ids = queue.iter().map(|(id, _)| id.clone()).collect();
        let hub = self.official.hub.clone();
        let release = self.official.release.clone();
        let tag = self.official.tag.clone();
        let (tx, results) = mpsc::channel();
        let started = std::thread::Builder::new()
            .name("setup-plugin-download".into())
            .spawn(move || {
                for (id, item) in queue {
                    // 마법사를 닫았으면 나머지는 받지 않는다.
                    let result = match &tag {
                        Some(tag) => release.fetch(tag, &item, &id),
                        None => hub.fetch(&item, &id),
                    };
                    if tx.send(result).is_err() {
                        return;
                    }
                    wake();
                }
            });
        match started {
            Ok(_) => {
                self.official.run = Run::Fetching(Fetch {
                    ids,
                    done: 0,
                    results,
                });
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn warn_or_install(&mut self, wake: Wake) {
        let asks = self
            .official
            .received
            .values()
            .any(|item| !item.accepted && item.package.other_tasty().is_some());
        if asks {
            self.official.run = Run::Warning { focus: true };
            self.official.revision += 1;
        } else {
            self.install(wake);
        }
    }

    fn install(&mut self, wake: Wake) {
        if self.official.received.is_empty() && self.bundled_pending() == 0 {
            self.official.run = Run::Ended;
            self.official.revision += 1;
            return;
        }
        self.official.run = Run::Rest;
        let authorize = self.official.authorize.clone();
        self.start_install(wake, move |request| authorize(request));
        // 개발 빌드는 인증을 기다리지 않으므로 처음부터 설치 중으로 보인다.
        if !os_approval::required()
            && let Some((job @ PluginJob::Authorize, _)) = &mut self.loading
        {
            *job = PluginJob::Install;
        }
    }

    /// 고르지 않고 지나간다. 동봉 플러그인은 그래도 설치한 뒤 넘어간다.
    fn leave(&mut self, wake: Wake) {
        let settled = matches!(self.official.run, Run::Ended) || self.refusal().is_some();
        if settled || self.bundled_pending() == 0 {
            self.forward();
            return;
        }
        self.official.received.clear();
        self.official.left_out.clear();
        self.official.after = After::Leave;
        self.install(wake);
    }

    /// 설치한 플러그인의 설정을 확인하거나 다음 단계로 간다.
    fn forward(&mut self) {
        self.official.run = Run::Rest;
        self.official.received.clear();
        if self.bundle.as_ref().is_some_and(|b| !b.pages.is_empty()) {
            self.reviewing = Some(0);
        } else {
            self.wizard.next();
        }
    }

    fn scan_bundle(&mut self, wake: Wake) {
        let Some(home) = tasty_utils::path::tasty_home() else {
            self.error = Some("plugin home unavailable".into());
            return;
        };
        let root = tasty_host_plugin::bundle_root();
        self.start_job(PluginJob::Scan, wake, move |_| {
            Ok((Bundle::scan(home, root)?, None, BTreeMap::new()))
        });
    }

    /// 동봉 플러그인과 받아 둔 것을 한 번의 `authorize`로 설치한다.
    pub(super) fn start_install(
        &mut self,
        wake: Wake,
        authorize: impl FnOnce(Request) -> ApprovalReply + Send + 'static,
    ) {
        let Some(mut bundle) = self.bundle.take() else {
            return;
        };
        let mut received = std::mem::take(&mut self.official.received);
        self.official.moved = Some(Moved::new(&bundle, &received));
        self.official.asked = bundle
            .step
            .pending()
            .into_keys()
            .chain(received.keys().cloned())
            .collect();
        self.start_job(PluginJob::Authorize, wake, move |approved| {
            let packages: Vec<_> = received.values().cloned().collect();
            let effect = bundle.apply(&packages, |request| {
                let reply = authorize(request.clone());
                if request.inspect(&reply) == Some(&AuthResult::Approved) {
                    approved();
                }
                reply
            })?;
            drop(packages);
            if effect.is_some() {
                received.clear();
            }
            Ok((bundle, effect, received))
        });
    }

    /// `work`를 작업 스레드에서 돌린다. `work`는 OS가 승인하면 받은 함수를 부른다.
    fn start_job(
        &mut self,
        job: PluginJob,
        wake: Wake,
        work: impl FnOnce(&dyn Fn()) -> anyhow::Result<super::JobOutput> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::sync_channel(2);
        let started = std::thread::Builder::new()
            .name("setup-plugins".into())
            .spawn(move || {
                let result = work(&|| {
                    if tx.send(JobEvent::Approved).is_ok() {
                        wake();
                    }
                })
                .map_err(|error| error.to_string());
                if tx.send(JobEvent::Finished(Box::new(result))).is_ok() {
                    wake();
                }
            });
        match started {
            Ok(_) => self.loading = Some((job, rx)),
            Err(e) => {
                self.official.moved = None;
                self.error = Some(e.to_string());
            }
        }
    }

    /// 끝난 스캔이나 설치를 반영한다.
    pub(super) fn finish_job(
        &mut self,
        job: PluginJob,
        (mut bundle, effect, received): super::JobOutput,
        moved: Option<Moved>,
    ) {
        let refused = std::mem::take(&mut bundle.refused);
        self.bundle = Some(bundle);
        if job == PluginJob::Scan {
            return;
        }
        self.official.received = received;
        for id in refused {
            // 받은 뒤 설치 검토에서 제외된 플러그인이다.
            self.official.received.remove(&id);
            self.official.left_out.insert(id, FetchError::Server);
        }
        if let Some(effect) = effect {
            if let ExternalEffect::PluginsInstalled(ids) = &effect {
                self.official.selected.retain(|id| !ids.contains(id));
                let taken = moved.into_iter().flat_map(|moved| moved.received);
                self.official.installed.extend(
                    taken
                        .filter(|(id, _)| ids.contains(id))
                        .map(|(id, package)| (id, package.version)),
                );
            }
            self.wizard.record_effect(effect);
            self.official.run = Run::Ended;
            if self.official.after == After::Leave {
                self.forward();
            }
        } else if self.refusal().is_none() {
            self.official.run = Run::Ended;
        }
    }

    /// 설치하려 했지만 되지 않은 플러그인의 이름과 이유.
    pub(super) fn not_installed(&self) -> Vec<SetupNotInstalled> {
        let entry = |id: &str, reason| {
            let (name, id_only) = self.plugin_label(id);
            SetupNotInstalled {
                name,
                reason,
                id_only,
            }
        };
        let left_out = &self.official.left_out;
        let mut items: Vec<_> = left_out
            .iter()
            .map(|(id, error)| entry(id, left_out_reason(self.official.source, *error)))
            .collect();
        if let Some(refusal) = self.refusal() {
            let (_, reason) = refusal.line();
            let asked = self.official.asked.iter();
            items.extend(
                asked
                    .filter(|id| !left_out.contains_key(*id))
                    .map(|id| entry(id, reason.clone())),
            );
        }
        items
    }

    pub(super) fn plugin_name(&self, id: &str) -> String {
        self.plugin_label(id).0
    }

    fn plugin_label(&self, id: &str) -> (String, bool) {
        if let Some(item) = self.official.items().iter().find(|it| it.plugin_id == id) {
            return (item.name.clone(), item.id_only);
        }
        let name = self
            .labels()
            .and_then(|labels| labels.get(id))
            .map(|label| label.name.clone())
            .unwrap_or_else(|| id.to_owned());
        (name, false)
    }

    /// Esc는 버전 경고에서는 취소이고, 받는 동안에는 아무것도 닫지 않는다. 그 밖에는 마법사를 닫는다.
    pub(crate) fn escape(&mut self) {
        match self.official.run {
            Run::Warning { .. } => self.action = SetupAction::WarningCancel,
            Run::Fetching(_) => {}
            _ if self.busy() => {}
            _ => self.action = SetupAction::Quit,
        }
    }

    /// 6단계를 그리고 있다. 설정 확인 화면은 아니다.
    pub(super) fn on_plugins(&self) -> bool {
        self.wizard.step() == SetupStep::Plugins && self.reviewing.is_none()
    }
}

/// 묶음이 설치되지 않은 이유.
pub(super) enum Refusal<'a> {
    Auth(&'a AuthResult),
    /// 인증 뒤에 파일을 두지 못했다.
    Install(&'a str),
}

impl Refusal<'_> {
    pub(super) fn line(&self) -> (tasty_ui_widgets::StatusTone, String) {
        match self {
            Self::Auth(result) => refused_line(result),
            Self::Install(error) => (
                tasty_ui_widgets::StatusTone::Danger,
                t_fmt("hub.plugins.install_failed", error),
            ),
        }
    }
}

/// 받지 못했거나 받은 파일이 다른 플러그인의 이유.
pub(super) fn left_out_reason(source: Source, error: FetchError) -> String {
    if source == Source::Hub && error == FetchError::Mismatch {
        t("setup.plugin_excluded_mismatch").to_owned()
    } else {
        t_fmt("setup.plugin_download_failed", source.reason(error))
    }
}

/// 실제 Tasty Hub. 시험은 접속하지 않고, 필요하면 대역을 넣는다.
pub(super) fn default_hub() -> Arc<dyn PluginHub> {
    #[cfg(not(test))]
    return Arc::new(crate::app::plugins::plugin_glue::hub_fetch::OfficialHub::new());
    #[cfg(test)]
    return Arc::new(crate::app::plugins::plugin_glue::hub_fetch::tests::FakeHub::default());
}

fn default_release() -> Arc<dyn OfficialPlugins> {
    #[cfg(not(test))]
    return Arc::new(tasty_hub::OfficialRelease::github(env!(
        "CARGO_PKG_VERSION"
    )));
    #[cfg(test)]
    return Arc::new(
        crate::app::plugins::plugin_glue::release_fetch::tests::FakeRelease::default(),
    );
}
