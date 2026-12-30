//! 에이전트·plugin 설정 변경 요청의 실행 시점 적용과 완료 결과.
//!
//! 요청은 바꿀 값만 담고, 실행 시점의 최신 설정 사본에 적용한다. 결과는 원 요청에 한 번 돌아간다.
//! 접수(intent를 넣음)·메모리 적용·파일 저장을 구분하며 계약은 docs/architecture/data-flows.md의
//! "에이전트·plugin 설정 변경 요청의 완료 의미" 절에 있다.

pub(crate) mod plugin_changes;

use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

use tasty_settings::Settings;
use tasty_utils::save_error::SaveError;

/// 실행 시점 설정에 적용할 변경.
#[derive(Debug, Clone)]
pub(crate) enum SettingsChange {
    #[cfg(feature = "gui")]
    HubScript {
        name: String,
        path: std::path::PathBuf,
        sha256: String,
    },
    /// 지정한 필드만 바꾼다.
    RemoteTransfer {
        dir: Option<String>,
        max_mb: Option<u64>,
    },
    InputRule {
        op: InputRuleOp,
        /// 기본값을 처음 넣는 호출자. `Initialize` 만 쓴다.
        owner: String,
        app: String,
        newline: bool,
    },
    WebhookAllowExternal(bool),
    /// 장비 예산(`agent.budget_*`). 바깥 `None` 은 그 축을 그대로 두고, 안쪽 `None` 은 비운다.
    /// `session` 이 있으면 예산이 아니라 그 세션 종류의 사용량 값(`agent.budget_sessions.<종류>`)을
    /// 고친다. 그때 비운 축은 0 이다.
    AgentBudget {
        cpu: Option<Option<u32>>,
        memory: Option<Option<u32>>,
        session: Option<String>,
    },
    /// 이름 붙인 한도(`agent.budget_limits`). 값이 `None` 인 이름은 지운다.
    AgentLimits(Vec<(String, Option<u32>)>),
    /// 이 머신의 네트워크 역할(`network.role`).
    NetworkRole(tasty_settings::NetworkRole),
    /// 이 머신의 라벨(`network.labels`). 목록 전체를 바꾼다.
    NetworkLabels(Vec<String>),
    /// 마스터의 제외 목록(`network.exclude`)에 기기 ID 하나를 넣거나(`add`) 뺀다.
    NetworkExclude {
        device_id: String,
        add: bool,
    },
    /// 거부 목록(`network.reject_masters`)에 마스터의 기기 ID 하나를 넣거나(`add`) 뺀다.
    NetworkReject {
        device_id: String,
        add: bool,
    },
    /// debug 전용 전체 교체. 호출자가 이미 합친 설정이다.
    #[cfg(debug_assertions)]
    Replace(Box<Settings>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputRuleOp {
    Set,
    Remove,
    Initialize,
}

impl SettingsChange {
    /// `settings`에 적용하고 바뀐 것이 있는지 돌려준다. `false`면 저장하지 않는다.
    pub(crate) fn apply(&self, settings: &mut Settings) -> Result<bool, String> {
        match self {
            #[cfg(feature = "gui")]
            Self::HubScript { name, path, sha256 } => {
                let old = settings
                    .scripts
                    .iter()
                    .find(|s| s.path == *path)
                    .map(|s| s.id.clone());
                if let Some(id) = old {
                    settings.scripts.rename(&id, name.clone());
                    settings.scripts.update_hash(&id, sha256.clone());
                    return Ok(true);
                }
                settings
                    .scripts
                    .add(name.clone(), path.clone(), sha256.clone());
                Ok(true)
            }
            Self::RemoteTransfer { dir, max_mb } => {
                if let Some(dir) = dir {
                    settings.remote_transfer.dir = dir.clone();
                }
                if let Some(max_mb) = max_mb {
                    settings.remote_transfer.max_mb = *max_mb;
                }
                Ok(true)
            }
            Self::InputRule {
                op,
                owner,
                app,
                newline,
            } => {
                let input = &mut settings.terminal_input;
                match op {
                    InputRuleOp::Remove => {
                        input.remove_rule(app);
                        Ok(true)
                    }
                    InputRuleOp::Set => input.set_rule(app, *newline).map(|()| true),
                    InputRuleOp::Initialize => input.initialize_rule(owner, app, *newline),
                }
            }
            Self::WebhookAllowExternal(allow) => {
                settings.webhook.allow_external = *allow;
                Ok(true)
            }
            Self::AgentBudget {
                cpu,
                memory,
                session: None,
            } => {
                let agent = &mut settings.agent;
                let before = agent.clone();
                if let Some(cpu) = cpu {
                    agent.budget_cpu_millicores = *cpu;
                }
                if let Some(memory) = memory {
                    agent.budget_memory_mib = *memory;
                }
                Ok(*agent != before)
            }
            // 세션 종류 하나의 사용량 값. 비운 축은 0 이고, 두 축이 모두 0 이면 그 종류를 지운다.
            Self::AgentBudget {
                cpu,
                memory,
                session: Some(kind),
            } => {
                let agent = &mut settings.agent;
                let before = agent.clone();
                let mut value = agent.budget_sessions.get(kind).copied().unwrap_or_default();
                if let Some(cpu) = cpu {
                    value.cpu_millicores = cpu.unwrap_or(0);
                }
                if let Some(memory) = memory {
                    value.memory_mib = memory.unwrap_or(0);
                }
                if value.is_zero() {
                    agent.budget_sessions.remove(kind);
                } else {
                    agent.budget_sessions.insert(kind.clone(), value);
                }
                Ok(*agent != before)
            }
            Self::AgentLimits(changes) => {
                let limits = &mut settings.agent.budget_limits;
                let before = limits.clone();
                for (name, total) in changes {
                    match total {
                        Some(total) => limits.insert(name.clone(), *total),
                        None => limits.remove(name),
                    };
                }
                Ok(*limits != before)
            }
            Self::NetworkRole(role) => {
                let changed = settings.network.role != *role;
                settings.network.role = *role;
                Ok(changed)
            }
            Self::NetworkLabels(labels) => {
                let mut network = settings.network.clone();
                network.labels.clone_from(labels);
                network.validate()?;
                let changed = settings.network != network;
                settings.network = network;
                Ok(changed)
            }
            Self::NetworkExclude { device_id, add } => {
                let mut network = settings.network.clone();
                network.exclude.retain(|id| id != device_id);
                if *add {
                    network.exclude.push(device_id.clone());
                    network.exclude.sort();
                }
                network.validate()?;
                let changed = settings.network != network;
                settings.network = network;
                Ok(changed)
            }
            Self::NetworkReject { device_id, add } => {
                let mut network = settings.network.clone();
                network.reject_masters.retain(|id| id != device_id);
                if *add {
                    network.reject_masters.push(device_id.clone());
                    network.reject_masters.sort();
                }
                network.validate()?;
                let changed = settings.network != network;
                settings.network = network;
                Ok(changed)
            }
            #[cfg(debug_assertions)]
            Self::Replace(new) => {
                let observation = settings.file_observation.clone();
                *settings = (**new).clone();
                settings.file_observation = observation;
                Ok(true)
            }
        }
    }
}

/// 설정 변경 요청의 결과.
#[derive(Debug, Clone)]
pub(crate) enum SettingsOutcome {
    /// 메모리에 적용됐다. `changed`가 거짓이면 바꿀 것이 없어 저장도 하지 않았다.
    /// `saved`가 오류면 이번 실행에만 적용되고 파일에는 남지 않았다. `settings`는 적용 뒤의 설정이다.
    Applied {
        changed: bool,
        saved: Result<(), SaveError>,
        settings: Box<Settings>,
    },
    /// 검사·admission·category 초기화 실패. 설정은 바뀌지 않았다.
    Rejected(String),
    /// 끝나기 전에 더 새 설정 변경이 들어와 이 결과는 적용하지 않고 버렸다.
    // reason: 결과를 미루는 category 초기화 경로가 GUI에만 있다.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    Superseded,
}

impl SettingsOutcome {
    pub(crate) fn unchanged(settings: Settings) -> Self {
        Self::Applied {
            changed: false,
            saved: Ok(()),
            settings: Box::new(settings),
        }
    }
}

/// 결과를 넣는 쪽. 처음 넣은 결과만 유효하다. 결과 없이 모든 사본이 버려지면 받는 쪽은 그 사실을 안다.
#[derive(Clone)]
pub(crate) struct SettingsDone {
    #[cfg(feature = "gui")]
    installed_plugins: Vec<String>,
    tx: SyncSender<SettingsOutcome>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// 원 요청에 이미 답한 접수의 결과. 받는 쪽이 없으므로 자체 로그 없이 끝나는 결과를 여기서 남긴다.
    detached: Option<Arc<DetachedResult>>,
}

/// 받는 쪽 없는 결과의 기록. 모든 사본이 결과 없이 버려지면 경고를 남긴다.
struct DetachedResult {
    what: &'static str,
    finished: std::sync::atomic::AtomicBool,
}

impl Drop for DetachedResult {
    fn drop(&mut self) {
        if !self.finished.load(std::sync::atomic::Ordering::SeqCst) {
            tracing::warn!("{} was dropped without being applied", self.what);
        }
    }
}

impl std::fmt::Debug for SettingsDone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SettingsDone")
    }
}

impl SettingsDone {
    #[cfg(feature = "gui")]
    pub(crate) fn for_setup(ids: Vec<String>) -> Option<Self> {
        if ids.is_empty() {
            return None;
        }
        Some(Self::detached("reopened plugin setup").with_setup(ids))
    }

    /// 저장이 끝나면 다시 연 마법사에서 설치한 플러그인도 등록한다.
    #[cfg(feature = "gui")]
    pub(crate) fn with_setup(mut self, ids: Vec<String>) -> Self {
        self.installed_plugins = ids;
        self
    }

    /// 이미 접수 응답을 보낸 변경의 결과 자리. 결과를 받는 쪽이 없다. `what`은 경고에 쓰는 변경 이름이다.
    pub(crate) fn detached(what: &'static str) -> Self {
        let (tx, _rx) = sync_channel(1);
        Self {
            tx,
            #[cfg(feature = "gui")]
            installed_plugins: Vec::new(),
            wake: Arc::new(|| {}),
            detached: Some(Arc::new(DetachedResult {
                what,
                finished: std::sync::atomic::AtomicBool::new(false),
            })),
        }
    }

    pub(crate) fn finish(self, outcome: SettingsOutcome) {
        if let Some(detached) = &self.detached {
            detached
                .finished
                .store(true, std::sync::atomic::Ordering::SeqCst);
            // 적용 거절은 적용 지점([`Self::note_rejected`])이, admission 실패는 그 자리의 오류 로그가,
            // 저장 실패는 file writer 가 남긴다. 밀려 버려진 결과만 여기서 남긴다.
            if matches!(outcome, SettingsOutcome::Superseded) {
                tracing::warn!("{} was superseded before it was applied", detached.what);
            }
            return;
        }
        if self.tx.try_send(outcome).is_ok() {
            (self.wake)();
        }
    }

    /// 실행하지 않기로 한 접수 결과를 조용히 끝낸다. 회신을 큐에 넣지 못해 버리는 변경에 쓴다 — 그
    /// 실패는 회신 쪽이 이미 경고 한 줄로 남겼다. 받는 쪽이 있는 결과에는 아무것도 하지 않는다.
    pub(crate) fn withdraw(self) {
        if let Some(detached) = &self.detached {
            detached
                .finished
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// 실행 설정 검사에서 거절된 변경을 알린다. 받는 쪽이 없는 결과만 경고를 남긴다 — 받는 쪽이 있으면
    /// 그 요청의 오류 응답이 사유를 전한다.
    pub(crate) fn note_rejected(&self, reason: &str) {
        if let Some(detached) = &self.detached {
            tracing::warn!("{} was not applied: {reason}", detached.what);
        }
    }
}

/// 결과를 기다리는 쪽.
pub(crate) struct SettingsWait {
    rx: Receiver<SettingsOutcome>,
}

/// 기다림의 상태.
pub(crate) enum SettingsPoll {
    Pending,
    Ready(SettingsOutcome),
    /// 결과 없이 요청이 버려졌다.
    Dropped,
}

impl SettingsWait {
    pub(crate) fn poll(&mut self) -> SettingsPoll {
        match self.rx.try_recv() {
            Ok(outcome) => SettingsPoll::Ready(outcome),
            Err(TryRecvError::Empty) => SettingsPoll::Pending,
            Err(TryRecvError::Disconnected) => SettingsPoll::Dropped,
        }
    }
}

/// `wake`는 결과를 넣은 뒤 메인 루프가 응답을 거두도록 깨운다.
pub(crate) fn pair(wake: Arc<dyn Fn() + Send + Sync>) -> (SettingsDone, SettingsWait) {
    let (tx, rx) = sync_channel(1);
    (
        SettingsDone {
            tx,
            #[cfg(feature = "gui")]
            installed_plugins: Vec::new(),
            wake,
            detached: None,
        },
        SettingsWait { rx },
    )
}

#[cfg(feature = "gui")]
impl crate::app::App {
    /// 메모리에 적용한 설정의 저장 결과를 기다리는 요청에 돌려주고, 사용자 출처면 저장 실패를 알린다.
    pub(crate) fn settle_settings(
        &mut self,
        origin: &crate::intent::IntentOrigin,
        done: Option<SettingsDone>,
        settings: Settings,
        saved: Result<(), SaveError>,
    ) {
        if let Err(error) = &saved
            && origin.is_user()
        {
            self.toast_settings_not_saved(&error.to_string());
        }
        if let Some(done) = done {
            if saved.is_ok() {
                for id in &done.installed_plugins {
                    self.register_setup_install(id.clone());
                }
            }
            done.finish(SettingsOutcome::Applied {
                changed: true,
                saved,
                settings: Box::new(settings),
            });
        }
    }

    /// 끝난 설정 저장을 거두어 원 요청과 사용자 출처에 알린다. 메인 루프 회차마다 부른다.
    /// 출처가 없는 저장(종료 전 재저장)은 file writer가 로그로 남긴다.
    pub(crate) fn settle_settings_saves(&mut self) {
        for settled in self.services.take_settled_settings() {
            let crate::app::files::file_writer::SaveReply {
                origin,
                done,
                settings,
            } = settled.reply;
            if let Some(origin) = origin {
                self.settle_settings(&origin, done, *settings, settled.saved);
            } else if let Some(done) = done {
                done.finish(SettingsOutcome::Applied {
                    changed: true,
                    saved: settled.saved,
                    settings,
                });
            }
        }
        // 먼저 저장하고 적용하는 창의 저장이 있으면 플러그인에 알리기 전에 적용한다.
        self.finish_window_saves();
        plugin_changes::announce_written_plugin_settings(
            self.services.settings_saves_mut(),
            self.plugin_manager.as_mut(),
        );
    }

    pub(in super::super) fn settle_settings_rejected(
        &mut self,
        origin: &crate::intent::IntentOrigin,
        done: Option<SettingsDone>,
        reason: String,
    ) {
        if origin.is_user() {
            self.toast_settings_result(
                crate::i18n::t_fmt_fit("toast.settings_not_applied", &reason),
                crate::adapters::ui::ToastKind::Error,
            );
        }
        if let Some(done) = done {
            done.finish(SettingsOutcome::Rejected(reason));
        }
    }

    /// 적용한 글꼴 값을 판정해 처음 거절된 값을 값마다 카드 한 장으로 알린다.
    pub(crate) fn report_rejected_fonts(
        &mut self,
        origin: &crate::intent::IntentOrigin,
        prev: Option<&crate::settings::AppearanceSettings>,
        next: &crate::settings::AppearanceSettings,
    ) {
        for value in self.font_rejections.after_apply(origin, prev, next) {
            self.toast_settings_result(
                crate::i18n::t_fmt_fit("toast.font_rejected", &value),
                crate::adapters::ui::ToastKind::Warning,
            );
        }
    }

    /// 이번 실행에 적용했지만 저장하지 못한 것을 알린다.
    pub(in super::super) fn toast_settings_not_saved(&mut self, error: &str) {
        self.toast_settings_result(
            crate::i18n::t_fmt_fit("toast.settings_not_saved", error),
            crate::adapters::ui::ToastKind::Warning,
        );
    }

    /// 설정 결과 토스트는 포커스된 작업 공간 창에, 없으면 첫 메인 창에 띄운다.
    pub(in super::super) fn toast_settings_result(
        &mut self,
        message: String,
        kind: crate::adapters::ui::ToastKind,
    ) {
        let main = crate::view::main::role::focused_or_first_main(
            self.view.focused_view_id,
            &self.window_roles(),
        );
        let Some(main) = main.and_then(|id| self.view.views.get_mut(&id)) else {
            tracing::warn!("settings result without a main window: {message}");
            return;
        };
        if let Some(main) = main.as_main_mut() {
            main.state
                .toasts
                .push(message, kind, crate::adapters::ui::ToastScope::Window);
            crate::view::ui::View::mark_dirty(main);
        }
    }
}

#[cfg(feature = "gui")]
/// webview 페이지에 넣은 조합은 plugin이 문서를 다시 만들어야 바뀐다.
pub(in super::super) fn announce_shortcut_change(
    mgr: &mut crate::plugin::PluginManager,
    prev: Option<&crate::settings::KeybindingSettings>,
    mapping_changed: bool,
    next: &crate::settings::KeybindingSettings,
) -> bool {
    let changed = prev
        .map(|prev| {
            crate::adapters::ipc::handler::keybinding::changed_actions(prev, next, mapping_changed)
        })
        .unwrap_or_default();
    if !changed.is_empty() {
        mgr.emit_host_event(
            "command.host_shortcut_changed",
            &serde_json::json!({ "action_ids": changed }),
            tasty_plugin_protocol::EventScope::System,
        );
    }
    !changed.is_empty()
}

/// 시험이 설정 변경을 실행 설정에 적용하기 직전의 상태를 보려고 거는 관측점. 두 빌드의 적용 경로가 모두
/// [`crate::app::services::AppServices::apply_live`]를 지나므로 그 첫머리에서 부른다. 스레드마다 따로 건다.
#[cfg(test)]
pub(crate) mod apply_probe {
    use std::cell::RefCell;

    thread_local! {
        static PROBE: RefCell<Option<Box<dyn FnMut()>>> = RefCell::new(None);
    }

    /// 이 스레드의 관측점을 건다. 돌려받은 값을 놓으면 풀린다. 쓰는 진입 시험(GUI는 linux, headless)과
    /// 같은 조건에서만 빌드한다.
    #[cfg(any(target_os = "linux", not(feature = "gui")))]
    pub(crate) fn set(probe: impl FnMut() + 'static) -> Guard {
        PROBE.with(|p| *p.borrow_mut() = Some(Box::new(probe)));
        Guard
    }

    pub(crate) fn fire() {
        PROBE.with(|p| {
            if let Some(probe) = p.borrow_mut().as_mut() {
                probe();
            }
        });
    }

    #[cfg(any(target_os = "linux", not(feature = "gui")))]
    pub(crate) struct Guard;

    #[cfg(any(target_os = "linux", not(feature = "gui")))]
    impl Drop for Guard {
        fn drop(&mut self) {
            PROBE.with(|p| *p.borrow_mut() = None);
        }
    }
}

/// 핸들러 시험이 요청을 headless 적용 경로로 끝까지 실행할 때 쓴다.
#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tasty_settings::{Settings, SettingsStorage};

    /// 이 스레드에서 `f`가 남긴 로그를 모은다. 경고 줄 수를 재는 시험이 쓴다.
    pub(crate) fn capture_logs(f: impl FnOnce()) -> String {
        use std::sync::Mutex;
        #[derive(Clone)]
        struct Buf(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Buf {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let buf = Buf(Arc::new(Mutex::new(Vec::new())));
        let sink = buf.clone();
        let sub = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || sink.clone())
            .finish();
        tracing::subscriber::with_default(sub, || {
            tracing::callsite::rebuild_interest_cache();
            f()
        });
        String::from_utf8(buf.0.lock().unwrap().clone()).unwrap()
    }

    /// 저장 횟수를 세고, `fail`이면 저장을 실패시킨다.
    #[derive(Default)]
    pub(crate) struct ProbeStorage {
        pub(crate) saves: AtomicUsize,
        pub(crate) fail: bool,
    }

    impl SettingsStorage for ProbeStorage {
        fn load(&self) -> Settings {
            Settings::default()
        }

        fn save(&self, _settings: &Settings) -> anyhow::Result<()> {
            self.saves.fetch_add(1, Ordering::SeqCst);
            if self.fail {
                anyhow::bail!("config.toml is not writable");
            }
            Ok(())
        }
    }

    pub(crate) fn core_with(storage: Arc<ProbeStorage>) -> crate::app::services::AppServices {
        crate::ipc::handler::cli_entry_tests::test_core_builder()
            .with_settings_storage(storage)
            .build()
            .expect("test AppServices")
    }

    /// 핸들러가 넣은 intent를 headless 경로로 적용하고 미뤄 둔 응답을 만든다.
    pub(crate) fn settle(
        core: &mut crate::app::services::AppServices,
        state: &mut crate::state::RequestContext,
        engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
        intents: Vec<crate::intent::DispatchedIntent>,
    ) -> tasty_ipc::protocol::JsonRpcResponse {
        for intent in intents {
            crate::intent::headless::apply_one_for_test(core, state, engine, intent);
        }
        core.answer_parked_for_test()
    }
}

/// 저장이 막혀 있는 동안 결과는 대기이고, 저장이 끝나면 원 결과가 한 번 나오는지 실제 적용 경로로 본다.
#[cfg(test)]
mod boundary_tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, Sender, channel};

    /// `save`에 들어오면 알리고, 풀어 줄 때까지 기다린다.
    struct GatedStorage {
        entered: Mutex<Sender<Settings>>,
        release: Mutex<Receiver<()>>,
        fail: bool,
        files: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl tasty_settings::SettingsStorage for GatedStorage {
        fn load(&self) -> Settings {
            Settings::default()
        }

        fn save(&self, settings: &Settings) -> anyhow::Result<()> {
            self.entered
                .lock()
                .unwrap()
                .send(settings.clone())
                .expect("observer alive");
            self.release
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("released");
            if self.fail {
                anyhow::bail!("config.toml is not writable");
            }
            self.files.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }

    fn run(fail: bool) {
        use std::sync::atomic::Ordering;
        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel();
        let files = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let storage = Arc::new(GatedStorage {
            entered: Mutex::new(entered_tx),
            release: Mutex::new(release_rx),
            fail,
            files: files.clone(),
        });
        let writer = crate::app::files::file_writer::start(
            storage.clone(),
            tasty_utils::batch_writer::Limits::default(),
            Arc::new(tasty_utils::batch_writer::SystemClock),
            Arc::new(|| {}),
        )
        .expect("file writer");
        let mut core = crate::ipc::handler::cli_entry_tests::test_core_builder()
            .with_file_writer(writer)
            .with_settings_storage(storage)
            .build()
            .expect("test AppServices");
        let (mut state, mut engine_session) = crate::state::tests::test_state();
        let mut engine = engine_session.borrow_mut();
        let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = wakes.clone();
        let (done, wait) = pair(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }));
        let intent = crate::app::command::DomainIntent::ChangeSettings {
            change: SettingsChange::RemoteTransfer {
                dir: None,
                max_mb: Some(4242),
            },
            done,
        }
        .from_agent_ipc();

        // The applying thread returns while the real file worker is still blocked.
        crate::intent::headless::apply_one_for_test(&mut core, &mut state, &mut engine, intent);
        let saving = entered_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("save entered");
        assert_eq!(saving.remote_transfer.max_mb, 4242);
        let mut wait = wait;
        assert!(matches!(wait.poll(), SettingsPoll::Pending));
        assert_eq!(files.load(Ordering::SeqCst), 0);
        core.poll_file_writer(); // Another event-loop turn can run before storage is released.
        release_tx.send(()).expect("storage waits");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        assert!(
            tasty_utils::test_wait::holds_by(deadline, || {
                let stats = core.file_writer_stats().unwrap().1;
                stats.replaced + stats.failed != 0
            }),
            "writer did not finish"
        );
        // settle_settings_saves 는 끝난 저장 영수증을 거둘 뿐 새 저장을 만들지 않는다.
        let mut settled = None;
        assert!(
            tasty_utils::test_wait::holds_by(deadline, || {
                crate::intent::headless::settle_settings_saves(&mut core);
                match wait.poll() {
                    SettingsPoll::Ready(outcome) => {
                        settled = Some(outcome);
                        true
                    }
                    _ => false,
                }
            }),
            "receipt did not settle"
        );
        let outcome = settled.expect("the wait held");

        assert_eq!(
            engine.runtime.settings.remote_transfer.max_mb, 4242,
            "applied to memory whether or not the save succeeded"
        );
        let response = crate::ipc::handler::pipeline::deferred::settings_outcome_response(
            serde_json::json!(1),
            Some(outcome),
            |id, changed, settings| {
                tasty_ipc::protocol::JsonRpcResponse::success(
                    id,
                    serde_json::json!({ "changed": changed, "max_mb": settings.remote_transfer.max_mb }),
                )
            },
        );
        if fail {
            let error = response.error.expect("a failed save is not a success");
            assert_eq!(
                error.data.unwrap(),
                serde_json::json!({ "applied": true, "saved": false })
            );
            assert_eq!(files.load(Ordering::SeqCst), 0);
        } else {
            assert_eq!(
                response.result.unwrap(),
                serde_json::json!({ "changed": true, "max_mb": 4242 })
            );
            assert_eq!(files.load(Ordering::SeqCst), 1);
        }
        assert_eq!(wakes.load(Ordering::SeqCst), 1, "woken once");
        assert!(
            matches!(wait.poll(), SettingsPoll::Dropped),
            "answered once"
        );
    }

    #[test]
    fn a_held_save_keeps_the_answer_pending_then_reports_success_once() {
        run(false);
    }

    #[test]
    fn a_held_save_keeps_the_answer_pending_then_reports_the_failure_once() {
        run(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet() -> (SettingsDone, SettingsWait) {
        pair(Arc::new(|| {}))
    }

    #[test]
    fn first_outcome_wins_and_wakes_once() {
        let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = wakes.clone();
        let (done, mut wait) = pair(Arc::new(move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        let second = done.clone();
        done.finish(SettingsOutcome::Rejected("first".into()));
        second.finish(SettingsOutcome::Superseded);
        assert!(matches!(
            wait.poll(),
            SettingsPoll::Ready(SettingsOutcome::Rejected(reason)) if reason == "first"
        ));
        assert_eq!(wakes.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn dropping_every_sender_without_an_outcome_is_visible() {
        let (done, mut wait) = quiet();
        assert!(matches!(wait.poll(), SettingsPoll::Pending));
        drop(done);
        assert!(matches!(wait.poll(), SettingsPoll::Dropped));
    }

    #[test]
    fn initializing_an_already_seeded_rule_changes_nothing() {
        let mut settings = Settings::default();
        let change = |owner: &str| SettingsChange::InputRule {
            op: InputRuleOp::Initialize,
            owner: owner.into(),
            app: "claude".into(),
            newline: true,
        };
        assert_eq!(change("plugin.a").apply(&mut settings), Ok(true));
        assert_eq!(change("plugin.a").apply(&mut settings), Ok(false));
    }

    #[test]
    fn remote_transfer_keeps_the_field_it_was_not_given() {
        let mut settings = Settings::default();
        settings.remote_transfer.dir = "/latest".into();
        let change = SettingsChange::RemoteTransfer {
            dir: None,
            max_mb: Some(7),
        };
        assert_eq!(change.apply(&mut settings), Ok(true));
        assert_eq!(settings.remote_transfer.dir, "/latest");
        assert_eq!(settings.remote_transfer.max_mb, 7);
    }
}
