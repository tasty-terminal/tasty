//! `App`은 winit 이벤트 처리, 창·모달·플러그인, 창 없이 보존하는 세션 상태를 관리한다.

pub(crate) mod approval;
pub(crate) mod attach;
pub(crate) mod command;
pub(crate) mod creation_intent;
#[cfg(all(debug_assertions, feature = "gui"))]
pub(crate) mod debug_info;
#[cfg(feature = "gui")]
pub(crate) mod dispatch;
#[cfg(feature = "gui")]
pub(crate) mod dispatch_domain;
pub(crate) mod display;
#[cfg(feature = "gui")]
pub(crate) mod engine_registry;
pub(crate) mod event;
#[cfg(feature = "gui")]
pub(crate) mod event_handler;
pub(crate) mod files;
pub(crate) mod frame;
#[cfg(feature = "gui")]
pub(crate) mod gpu_outage;
#[cfg(feature = "gui")]
pub(crate) mod hub_account;
pub(crate) mod journal;
pub(crate) mod notices;
pub(crate) mod plugins;
pub(crate) mod preset;
pub(crate) mod remote;
pub(crate) mod requests_in;
pub(crate) mod screenshot;
pub(crate) mod settings;
pub(crate) mod shutdown;
pub(crate) mod startup;
pub(crate) mod ticks;
pub(crate) mod webview;
#[cfg(feature = "gui")]
pub(crate) mod workflow_reads;
// 실제 X11 키를 App 입구로 넣는 앱 입력 하네스 시험. winit X11 이벤트 루프가 필요하다.
#[cfg(all(test, target_os = "linux", feature = "gui"))]
#[path = "app/tests/key_bubble_tests.rs"]
mod key_bubble_tests;
#[cfg(all(debug_assertions, feature = "gui"))]
pub(crate) mod loop_measurement;
#[cfg(feature = "gui")]
mod main_window_switch;
#[cfg(feature = "gui")]
pub(crate) mod modal;
#[cfg(feature = "gui")]
mod native_owner;
pub(crate) mod persistence;
pub(crate) mod publication_input;
#[cfg(feature = "gui")]
mod publication_pause;
pub(crate) mod services;
pub(crate) mod state;
#[cfg(feature = "gui")]
pub(crate) mod tutorial_progress;
#[cfg(feature = "gui")]
pub(crate) mod window_access;

#[cfg(feature = "gui")]
use std::sync::Arc;

#[cfg(feature = "gui")]
use winit::event_loop::EventLoopProxy;
#[cfg(feature = "gui")]
use winit::window::{Window, WindowId};

use crate::app::services::AppServices;
#[cfg(feature = "gui")]
use crate::gpu::GpuState;
use crate::hub::Hub;
#[cfg(not(feature = "gui"))]
use crate::plugin;
#[cfg(feature = "gui")]
use crate::view::ViewRegistry;
#[cfg(feature = "gui")]
use crate::{AppEvent, plugin};

/// GPU 어댑터를 찾지 못한 오류.
#[cfg(feature = "gui")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NoGpuAdapter;

#[cfg(feature = "gui")]
impl std::fmt::Display for NoGpuAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "no compatible GPU adapter found (hardware or software fallback)"
        )
    }
}

#[cfg(feature = "gui")]
impl std::error::Error for NoGpuAdapter {}

pub(crate) struct App {
    #[cfg(feature = "gui")]
    native_owner: native_owner::NativeOwner,
    #[cfg(feature = "gui")]
    native_calls: native_owner::ipc::WindowCalls,
    #[cfg(feature = "gui")]
    window_resolutions: Vec<journal::commands::session_route::WindowResolution>,
    #[cfg(feature = "gui")]
    pub(crate) journal: native_owner::DomainField<journal::JournalApplication>,
    #[cfg(not(feature = "gui"))]
    pub(crate) journal: journal::JournalApplication,
    pub(crate) preset_io: preset::preset_capture::PendingPresetFiles,
    #[cfg(feature = "gui")]
    pub(crate) remote_io: remote::remote_tool_files::Pending,
    #[cfg(feature = "gui")]
    pub(crate) settings_edit_owner: Option<settings::settings_edit::SettingsEditOwner>,
    /// 계정 창에서 마지막으로 보던 페이지. 다시 열 때 고른다. 파일에 남기지 않는다.
    #[cfg(feature = "gui")]
    pub(crate) last_account_page: Option<crate::view::accounts::ui::AccountPageKey>,
    #[cfg(feature = "gui")]
    pub(crate) port_scans: remote::port_scans::PortScans,
    /// 플러그인 입력칸에 보낸 편집 키의 창별 보류.
    #[cfg(feature = "gui")]
    pub(crate) plugin_edit_holds: plugins::plugin_edit_holds::PluginEditHolds,
    #[cfg(feature = "gui")]
    pub(crate) explorer_files: files::explorer_files::ExplorerFiles,
    #[cfg(feature = "gui")]
    pub(crate) local_reads: files::local_reads::LocalReads,
    #[cfg(feature = "gui")]
    pub(crate) os_opens: files::os_open::OsOpens,
    #[cfg(feature = "gui")]
    pub(crate) workflow_reads: workflow_reads::WorkflowReads,
    #[cfg(feature = "gui")]
    pub(crate) tutorial_progress: tutorial_progress::TutorialProgress,
    /// state.db writer가 결과를 냈을 때 메인 루프를 깨운다. 부팅이 writer를 시작할 때 넘긴다.
    #[cfg(feature = "gui")]
    pub(crate) state_db_wake: Arc<dyn Fn() + Send + Sync>,
    pub(crate) pending_server_attaches: Vec<attach::attach_activation::PendingAttach>,
    /// 받을 workspace가 아직 없어 전달을 미룬 복원·저장 알림.
    #[cfg(feature = "gui")]
    pub(crate) pending_recovery_notices: Vec<journal::notices::RecoveryNotice>,
    /// 사용자에게 알린 거절된 글꼴 값. 프로세스 수명 동안 유지한다.
    #[cfg(feature = "gui")]
    pub(crate) font_rejections: settings::font_rejection::FontRejectionNotices,
    /// 마지막으로 띄운 오른쪽 위 복원 안내 id.
    #[cfg(feature = "gui")]
    pub(crate) next_restore_notice_id: u64,
    pub(crate) publication_inputs: publication_input::PublicationInputs,
    /// 요청 게이트의 저장 결과를 기다리는 IPC 명령·plugin 호출. 접수 순서대로 하나씩 진행한다.
    pub(crate) gate_queue: requests_in::request_gate::GateQueue,
    #[cfg(all(test, feature = "gui"))]
    pub(crate) during_present: Option<native_owner::DuringPresent>,
    /// 연결되지 않은 저장된 원격 행을 쓰려는 요청. 연결되거나 상한이 지나면 진행한다.
    #[cfg(feature = "gui")]
    pub(crate) row_waits: attach::auto_attach::row_use::RowWaits,
    /// 요청 게이트나 원격 행 연결을 기다리다 IPC 회차에서 재개한 플러그인 호출이 있었다.
    /// 같은 회차의 플러그인 처리 뒤 redraw 판단이 가져간다.
    #[cfg(feature = "gui")]
    pub(crate) plugin_calls_resumed: bool,
    #[cfg(feature = "gui")]
    pub(crate) services: native_owner::DomainField<AppServices>,
    #[cfg(not(feature = "gui"))]
    pub(crate) services: AppServices,
    pub(crate) state: state::AppState,
    pub(crate) hub: Hub,
    /// IPC 연결 스레드가 수신자를 등록하고 메인 루프가 출력을 전송한다.
    pub(crate) stream_hub: tasty_ipc::stream_hub::StreamHub,
    /// Sender cloned into each stream connection so its read thread can route
    /// inbound frames to the main loop.
    pub(crate) stream_inbound_tx: std::sync::mpsc::Sender<tasty_ipc::stream_hub::StreamInbound>,
    /// Receiver drained by the main loop on `AppEvent::StreamReady`.
    pub(crate) stream_inbound_rx: std::sync::mpsc::Receiver<tasty_ipc::stream_hub::StreamInbound>,
    /// 처리 전인 StreamReady를 하나로 합친다. 메인 루프가 스트림 회차를 열 때 표시를 내린다.
    pub(crate) stream_wake: tasty_ipc::stream_hub::StreamWakeGate,
    /// task가 연 질문마다 남긴 알림.
    pub(crate) task_questions: ticks::task_questions::QuestionNotices,
    /// attach holder 가 요청한 원격 explorer 파일 작업. 연결마다 하나씩 실행한다.
    pub(crate) remote_file_jobs: files::file_jobs::remote::RemoteJobs,
    /// attach client의 조회와 파일 전송을 메인 루프 밖에서 실행하는 줄.
    pub(crate) host_jobs: crate::remote::host_jobs::HostJobs,
    #[cfg(feature = "gui")]
    pub(crate) view: ViewRegistry,
    /// 모든 engine과 창·parked·임시 관계. 창을 모두 닫아도 engine과 PTY는 여기 남는다.
    /// `view` 바로 뒤에 두어 종료 때 모든 창 View가 먼저, 그 뒤 engine이 drop된다.
    #[cfg(feature = "gui")]
    pub(crate) engines: engine_registry::EngineRegistry,
    /// 첫 창의 부팅 중에만 보유한다. 완료 시 상태를 MainView로 옮긴다.
    #[cfg(feature = "gui")]
    pub(crate) boot: Option<startup::boot_machine::BootResources>,
    #[cfg(feature = "gui")]
    pub(crate) move_slot: crate::state::PendingMoveSlot,
    #[cfg(feature = "gui")]
    pub(crate) display_relations: display::relations::Relations,
    #[cfg(feature = "gui")]
    pub(crate) display_queue: std::collections::HashMap<
        crate::runtime::journaling::layout_stream::DisplayId,
        display::Request,
    >,
    #[cfg(feature = "gui")]
    plugin_windows: plugins::plugin_windows::Book,
    #[cfg(feature = "gui")]
    pub(crate) pending_window: Option<startup::window_lifecycle::PendingWindow>,
    /// workflow workspace 를 담는 engine 을 여는 단계.
    #[cfg(feature = "gui")]
    pub(crate) workflow_engine: display::workflow_engine::WorkflowEngine,
    #[cfg(feature = "gui")]
    pub(crate) setup_probe: Option<startup::first_run::probe::FirstRunProbe>,
    #[cfg(feature = "gui")]
    pub(crate) setup_window: Option<startup::setup_window::SetupWizardWindow>,
    /// 닫은 마법사 창. 이 창으로 늦게 온 사건은 버린다.
    #[cfg(feature = "gui")]
    pub(crate) closed_setup_window: Option<winit::window::WindowId>,
    #[cfg(feature = "gui")]
    pub(crate) shell_setup_gpu: Option<GpuState>,
    #[cfg(feature = "gui")]
    pub(crate) shell_setup_window: Option<Arc<Window>>,
    #[cfg(feature = "gui")]
    pub(crate) boot_error_gpu: Option<GpuState>,
    #[cfg(feature = "gui")]
    pub(crate) boot_error_window: Option<Arc<Window>>,
    /// The clipboard of the setup wizard, shell setup or boot error screen shown now. Its copies go through the
    /// copy door (`App::copy_boot_screen_text`).
    #[cfg(feature = "gui")]
    pub(crate) boot_screen_clipboard: Option<crate::clipboard::terminal::TerminalClipboard>,
    /// The toast stack of the setup wizard, shell setup or boot error screen shown now, made anew on entering a
    /// screen (`App::reset_boot_screen_feedback`).
    #[cfg(feature = "gui")]
    pub(crate) boot_screen_toasts: crate::adapters::ui::ToastManager,
    /// System tray / status item. Must be kept alive for the tray to remain visible.
    /// `None` until a tray has been created: before the attempt, when boot skipped it, or when creation
    /// failed (graceful degradation, docs/design/policies/system-tray.md, docs/architecture/shutdown-sequence.md).
    #[cfg(all(
        any(windows, target_os = "macos", target_os = "linux"),
        feature = "gui"
    ))]
    pub(crate) tray_icon: Option<tray_icon::TrayIcon>,
    #[cfg(all(
        any(windows, target_os = "macos", target_os = "linux"),
        feature = "gui"
    ))]
    pub(crate) tray_menu_ids: Option<crate::system_tray::TrayMenuIds>,
    #[cfg(feature = "gui")]
    pub(crate) modal_shake: Option<ModalShake>,
    pub(crate) plugin_manager: Option<plugin::PluginManager>,
    pub(crate) plugin_files: plugins::plugin_file_lifecycle::PluginFiles,
    pub(crate) settings_import: settings::settings_import::Imports,
    /// VM은 전용 워커 스레드가 소유한다. 초기화 실패 시 None.
    pub(crate) lua_engine: Option<tasty_lua::LuaEngine>,
    /// 자동실행 스크립트가 일으킨 이벤트로 같은 스크립트를 다시 실행하지 않게 한다.
    /// `about_to_wait` 시작 시 [`checkpoint`](crate::hooks::autofire::AutofireGuard::checkpoint)로 회차를 갱신한다.
    pub(crate) lua_autofire: crate::hooks::autofire::AutofireGuard,
    /// 결과를 기다리는 Lua 실행의 시작 경로. 단축키 결과는 원 창 토스트, 자동실행 결과는 알림으로 보낸다.
    pub(crate) lua_runs: crate::hooks::lua_runs::LuaRuns,
    #[cfg(feature = "gui")]
    pub(crate) scripts_after_save: Vec<(
        winit::window::WindowId,
        crate::app::settings::settings_change::SettingsWait,
        String,
        String,
    )>,
    /// GUI와 헤드리스의 주기 작업을 예약한다. docs/dev-guide/timer-hub.md 참조.
    pub(crate) timers: tasty_timer::TimerHub<ticks::timers::Tick>,
    /// 창이 없거나 최소화되어도 send_event로 타이머 처리를 깨운다.
    #[cfg(feature = "gui")]
    pub(crate) timer_waker: tasty_timer::TimerWakerHandle,
    /// IPC 회차 사이에 대기 시간을 두어 타이머·사용자 이벤트 처리가 계속되게 한다.
    #[cfg(feature = "gui")]
    pub(crate) ipc_pacer: crate::app::requests_in::ipc::IpcPacer,
    /// 스트림 회차 사이에도 같은 간격을 두어 입력·렌더·IPC가 차례를 받게 한다.
    #[cfg(feature = "gui")]
    pub(crate) stream_pacer: crate::app::ticks::stream_round::StreamPacer,
    /// mirror 연결의 읽기 스레드가 공유하는 깨움 표시. 처리 전인 AttachClientData를 하나로 합친다.
    #[cfg(feature = "gui")]
    pub(crate) attach_client_wake: tasty_ipc::stream_hub::StreamWakeGate,
    #[cfg(feature = "gui")]
    pub(crate) attach_client_pacer: crate::app::ticks::stream_round::StreamPacer,
    /// 첫 Focused 이벤트 뒤 X11 초기 포커스 힌트를 지울 에이전트 창.
    /// 그 전에 닫힌 창은 닫기 경로에서 제거한다.
    #[cfg(feature = "gui")]
    pub(crate) pending_focus_hint_clear: std::collections::HashSet<WindowId>,
    /// 다음에 만드는 창에 넣을 실행기 활성화 토큰(외부 활성화가 새 창을 실제로 만들 때).
    #[cfg(feature = "gui")]
    pub(crate) next_window_activation:
        Option<crate::boot::single_instance::evidence::LaunchEvidence>,
    /// 만드는 중인 창이 등록되면 OS 활성화를 요청할 외부 요청.
    #[cfg(feature = "gui")]
    pub(crate) pending_external_activation:
        Option<crate::boot::single_instance::ExternalActivation>,
    #[cfg(feature = "gui")]
    pub(crate) remote: tasty_remote::outbound::Remote,
    /// attach mirror가 받는 원격 프로그램의 OSC 52 쓰기 진행. mirror surface별이다.
    #[cfg(feature = "gui")]
    pub(crate) attach_copies: crate::remote::copy_progress::CopyProgress,
    /// 스크린샷→클립보드 캡처 워커 스레드 → 메인 루프 결과 채널.
    #[cfg(feature = "gui")]
    pub(crate) screenshot_workers: screenshot::screenshot_capture::ScreenshotWorkers,
    #[cfg(feature = "gui")]
    pub(crate) screenshot_capture_tx:
        std::sync::mpsc::Sender<screenshot::screenshot_capture::ScreenshotCaptureOutcome>,
    #[cfg(feature = "gui")]
    pub(crate) screenshot_capture_rx:
        std::sync::mpsc::Receiver<screenshot::screenshot_capture::ScreenshotCaptureOutcome>,
    /// 연속 캡처 대기열과 히스토리. 앱 전체에 하나이고 프로세스 수명이다.
    #[cfg(feature = "gui")]
    pub(crate) screenshot_queue: screenshot::screenshot_queue::ScreenshotQueue,
    /// 이미지 파일 저장처럼 이벤트 루프를 멈추는 작업을 실행하는 worker.
    #[cfg(feature = "gui")]
    pub(crate) image_jobs: files::image_jobs::ImageWorker<files::image_jobs::paste::SavedPaste>,
    /// mirror 이미지 paste 업로드 워커 스레드 → 메인 루프 결과 채널.
    #[cfg(feature = "gui")]
    pub(crate) image_upload_tx: std::sync::mpsc::Sender<attach::image_upload::ImageUploadOutcome>,
    #[cfg(feature = "gui")]
    pub(crate) image_upload_rx: std::sync::mpsc::Receiver<attach::image_upload::ImageUploadOutcome>,
    /// 업로드 워커의 진행 정보를 메인 루프로 전달한다.
    #[cfg(feature = "gui")]
    pub(crate) transfer_progress_tx:
        std::sync::mpsc::Sender<attach::image_upload::TransferProgressMsg>,
    #[cfg(feature = "gui")]
    pub(crate) transfer_progress_rx:
        std::sync::mpsc::Receiver<attach::image_upload::TransferProgressMsg>,
    /// 창마다 Instance를 만들지 않도록 공유한다. 모든 surface보다 오래 유지한다.
    #[cfg(feature = "gui")]
    pub(crate) gpu_instance: Arc<std::sync::OnceLock<wgpu::Instance>>,
    /// 첫 창의 surface로 선택한 어댑터와 열린 창들의 device를 다른 창에서도 재사용한다.
    #[cfg(feature = "gui")]
    pub(crate) shared_gpu: crate::gpu::shared_device::SharedGpu,
    /// GPU 장치를 쓸 수 없어 닫은 창과 다시 열 일정.
    #[cfg(feature = "gui")]
    pub(crate) gpu_outage: gpu_outage::GpuOutage,
    /// 다른 윈도우에 마지막으로 알린 공용 목록 원본 리비전(Explorer 즐겨찾기, 포트 즐겨찾기).
    #[cfg(feature = "gui")]
    pub(crate) shared_lists_announced: [u64; 2],
}

#[cfg(feature = "gui")]
pub(crate) struct ModalShake {
    pub(crate) start: std::time::Instant,
    /// Original window position before shake began.
    pub(crate) origin: winit::dpi::PhysicalPosition<i32>,
}

impl App {
    #[cfg(feature = "gui")]
    pub(crate) fn new(
        proxy: EventLoopProxy<AppEvent>,
        port_file: Option<String>,
        memory: Option<std::sync::Arc<std::sync::Mutex<tasty_memory::MemoryStore>>>,
        journal_writer_lock: Option<tasty_event_store::WriterLock>,
        #[cfg(debug_assertions)] input_simulation_enabled: bool,
    ) -> anyhow::Result<Self> {
        let (stream_inbound_tx, stream_inbound_rx) = std::sync::mpsc::channel();
        let (screenshot_capture_tx, screenshot_capture_rx) = std::sync::mpsc::channel();
        // 홈 쓰기 잠금을 얻은 프로세스만 이전 프로세스가 남긴 대기열 파일을 지운다.
        let screenshot_queue = screenshot::screenshot_queue::ScreenshotQueue::open(
            screenshot::screenshot_queue::ScreenshotQueue::default_root(),
            journal_writer_lock.is_some(),
        );
        let (image_upload_tx, image_upload_rx) = std::sync::mpsc::channel();
        let (transfer_progress_tx, transfer_progress_rx) = std::sync::mpsc::channel();
        let mut timers = tasty_timer::TimerHub::new();
        ticks::timers::register_steady_state(&mut timers, std::time::Instant::now());
        let timer_waker = tasty_timer::spawn_timer_waker({
            let proxy = proxy.clone();
            move || proxy.send_event(AppEvent::TimerTick).is_ok()
        });
        let native_owner = native_owner::NativeOwner::start()?;
        let memory_wake = Arc::clone(&native_owner.wake);
        let journal = journal::JournalApplication::new_with_writer_lock(
            {
                let proxy = proxy.clone();
                let wake = Arc::clone(&native_owner.wake);
                Arc::new(move || {
                    wake.journal_ready();
                    if proxy.send_event(AppEvent::JournalReady).is_err() {
                        tracing::trace!("journal wake after GUI shutdown");
                    }
                })
            },
            journal_writer_lock,
        )?;
        let journal_metrics = journal.metrics_handle();
        let mut app = Self {
            native_owner,
            native_calls: Default::default(),
            window_resolutions: Vec::new(),
            journal: journal.into(),
            pending_server_attaches: Vec::new(),
            preset_io: Default::default(),
            remote_io: Default::default(),
            pending_recovery_notices: Vec::new(),
            #[cfg(feature = "gui")]
            font_rejections: Default::default(),
            #[cfg(feature = "gui")]
            next_restore_notice_id: 0,
            settings_edit_owner: None,
            last_account_page: None,
            port_scans: Default::default(),
            plugin_edit_holds: Default::default(),
            #[cfg(feature = "gui")]
            explorer_files: Default::default(),
            tutorial_progress: Default::default(),
            state_db_wake: {
                let proxy = proxy.clone();
                Arc::new(move || {
                    if proxy.send_event(AppEvent::TimerTick).is_err() {
                        tracing::debug!("state writer wake after shutdown");
                    }
                })
            },
            workflow_reads: workflow_reads::WorkflowReads::new({
                let proxy = proxy.clone();
                Arc::new(move || {
                    if proxy.send_event(AppEvent::TimerTick).is_err() {
                        tracing::debug!("Workflow read wake after shutdown");
                    }
                })
            }),
            os_opens: files::os_open::OsOpens::new({
                let proxy = proxy.clone();
                Arc::new(move || {
                    if proxy.send_event(AppEvent::TimerTick).is_err() {
                        tracing::debug!("OS open wake after shutdown");
                    }
                })
            }),
            local_reads: files::local_reads::LocalReads::new({
                let proxy = proxy.clone();
                Arc::new(move || {
                    if proxy.send_event(AppEvent::TimerTick).is_err() {
                        tracing::debug!("local read wake after shutdown");
                    }
                })
            }),
            publication_inputs: Default::default(),
            gate_queue: Default::default(),
            #[cfg(all(test, feature = "gui"))]
            during_present: None,
            #[cfg(feature = "gui")]
            row_waits: Default::default(),
            #[cfg(feature = "gui")]
            plugin_calls_resumed: false,
            services: crate::boot::wiring::build_production_core(memory, {
                let proxy = proxy.clone();
                Arc::new(move || {
                    memory_wake.ipc_ready();
                    if proxy.send_event(AppEvent::TimerTick).is_err() {
                        tracing::debug!("memory writer wake after shutdown");
                    }
                })
            })?
            .with_journal_metrics(journal_metrics)
            .into(),
            state: state::AppState {
                #[cfg(debug_assertions)]
                input_simulation_enabled,
                ..Default::default()
            },
            hub: Hub::new(port_file),
            stream_hub: tasty_ipc::stream_hub::StreamHub::new(),
            stream_inbound_tx,
            stream_inbound_rx,
            stream_wake: Default::default(),
            task_questions: Default::default(),
            remote_file_jobs: Default::default(),
            host_jobs: Default::default(),
            view: ViewRegistry::new(proxy.clone()),
            engines: engine_registry::EngineRegistry::default(),
            boot: None,
            move_slot: Default::default(),
            display_relations: Default::default(),
            display_queue: Default::default(),
            plugin_windows: Default::default(),
            pending_window: None,
            #[cfg(feature = "gui")]
            workflow_engine: Default::default(),
            setup_probe: None,
            setup_window: None,
            #[cfg(feature = "gui")]
            closed_setup_window: None,
            shell_setup_gpu: None,
            shell_setup_window: None,
            boot_error_gpu: None,
            boot_error_window: None,
            boot_screen_clipboard: None,
            boot_screen_toasts: crate::adapters::ui::ToastManager::new(),
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            tray_icon: None,
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            tray_menu_ids: None,
            modal_shake: None,
            plugin_manager: None,
            plugin_files: Default::default(),
            settings_import: settings::settings_import::Imports::announcing({
                let proxy = proxy.clone();
                std::sync::Arc::new(move |recovery| {
                    let event = AppEvent::SettingsImportRecovered(recovery);
                    crate::shortcuts::send_app_event(&proxy, event);
                })
            }),
            lua_engine: crate::hooks::lua::init_engine(),
            lua_autofire: crate::hooks::autofire::AutofireGuard::new(),
            lua_runs: crate::hooks::lua_runs::LuaRuns::default(),
            #[cfg(feature = "gui")]
            scripts_after_save: Vec::new(),
            timers,
            timer_waker,
            ipc_pacer: crate::app::requests_in::ipc::IpcPacer::new({
                let proxy = proxy.clone();
                Box::new(move || {
                    crate::shortcuts::send_app_event(&proxy, AppEvent::IpcReady);
                })
            }),
            stream_pacer: Default::default(),
            attach_client_wake: {
                let gate = tasty_ipc::stream_hub::StreamWakeGate::new();
                let proxy = proxy.clone();
                gate.connect(std::sync::Arc::new(move || {
                    if let Err(error) = proxy.send_event(AppEvent::AttachClientData) {
                        tracing::debug!("remote wake after event loop closed: {error}");
                    }
                }));
                gate
            },
            attach_client_pacer: Default::default(),
            pending_focus_hint_clear: std::collections::HashSet::new(),
            next_window_activation: None,
            pending_external_activation: None,
            remote: tasty_remote::outbound::Remote::new(),
            attach_copies: Default::default(),
            screenshot_workers: Default::default(),
            screenshot_capture_tx,
            screenshot_capture_rx,
            screenshot_queue,
            image_jobs: files::image_jobs::ImageWorker::new({
                let proxy = proxy.clone();
                Arc::new(move || {
                    if proxy.send_event(AppEvent::TimerTick).is_err() {
                        tracing::debug!("image job wake after shutdown");
                    }
                })
            }),
            image_upload_tx,
            image_upload_rx,
            transfer_progress_tx,
            transfer_progress_rx,
            gpu_instance: Default::default(),
            shared_gpu: Default::default(),
            gpu_outage: Default::default(),
            shared_lists_announced: [0, 0],
        };
        app.hold_marked_targets();
        crate::remote::file_download::client::client().set_wake({
            let proxy = app.view.proxy.clone();
            Arc::new(move || {
                if proxy.send_event(AppEvent::TimerTick).is_err() {
                    tracing::debug!("download write wake after shutdown");
                }
            })
        });
        Ok(app)
    }

    /// GUI 자원 없이 mpsc waker로 시작한다. `writer_lock`은 부팅 첫머리에서 선점한 저널 writer 잠금이다.
    #[cfg(not(feature = "gui"))]
    pub(crate) fn new_headless(
        journal_wake: std::sync::Arc<dyn Fn() + Send + Sync>,
        port_file: Option<String>,
        memory: Option<std::sync::Arc<std::sync::Mutex<tasty_memory::MemoryStore>>>,
        writer_lock: Option<tasty_event_store::WriterLock>,
    ) -> anyhow::Result<Self> {
        let (stream_inbound_tx, stream_inbound_rx) = std::sync::mpsc::channel();
        let mut timers = tasty_timer::TimerHub::new();
        ticks::timers::register_steady_state(&mut timers, std::time::Instant::now());
        let journal =
            journal::JournalApplication::new_with_writer_lock(journal_wake.clone(), writer_lock)?;
        let journal_metrics = journal.metrics_handle();
        Ok(Self {
            journal,
            pending_server_attaches: Vec::new(),
            preset_io: Default::default(),
            publication_inputs: Default::default(),
            gate_queue: Default::default(),
            #[cfg(all(test, feature = "gui"))]
            during_present: None,
            #[cfg(feature = "gui")]
            row_waits: Default::default(),
            #[cfg(feature = "gui")]
            plugin_calls_resumed: false,
            services: crate::boot::wiring::build_production_core_headless(memory, journal_wake)?
                .with_journal_metrics(journal_metrics),
            state: state::AppState::default(),
            hub: Hub::new(port_file),
            stream_hub: tasty_ipc::stream_hub::StreamHub::new(),
            stream_inbound_tx,
            stream_inbound_rx,
            stream_wake: Default::default(),
            task_questions: Default::default(),
            remote_file_jobs: Default::default(),
            host_jobs: Default::default(),
            plugin_manager: None,
            plugin_files: Default::default(),
            settings_import: Default::default(),
            lua_engine: crate::hooks::lua::init_engine(),
            lua_autofire: crate::hooks::autofire::AutofireGuard::new(),
            lua_runs: crate::hooks::lua_runs::LuaRuns::default(),
            #[cfg(feature = "gui")]
            scripts_after_save: Vec::new(),
            timers,
        })
    }

    /// 자동실행은 CoreState 초기화 전에도 호출될 수 있어 그때는 빈 레지스트리를 반환한다.
    #[cfg(feature = "gui")]
    pub(crate) fn autofire_scripts(&self) -> tasty_settings::ScriptRegistry {
        let engines = self.engines();
        engines
            .primary()
            .or_else(|| engines.parked().next())
            .map(|e| e.runtime.settings.scripts.clone())
            .unwrap_or_default()
    }

    /// The clipboard a window's copies go through (`crate::clipboard::copy`). On a native Wayland
    /// start it shares the connection's selection owner with the window's GPU state.
    #[cfg(feature = "gui")]
    pub(crate) fn window_clipboard(
        &self,
        window: &Window,
    ) -> crate::clipboard::terminal::TerminalClipboard {
        crate::clipboard::terminal::TerminalClipboard::new(window, self.view.display_owner.clone())
    }

    /// 창별 GPU 상태를 만들되 instance, 첫 창에서 선택한 adapter, 열린 창의 device는 공유한다.
    #[cfg(feature = "gui")]
    pub(crate) fn create_gpu_state(
        &mut self,
        window: Arc<Window>,
        appearance: &crate::settings::AppearanceSettings,
    ) -> anyhow::Result<GpuState> {
        self.create_gpu_with_font(window, appearance, None)
    }

    /// 전역 테마를 바꾸지 않고 만든다. `appearance`는 글꼴에만 쓴다.
    #[cfg(feature = "gui")]
    pub(crate) fn create_gpu_keeping_theme(
        &mut self,
        window: Arc<Window>,
        appearance: &crate::settings::AppearanceSettings,
    ) -> anyhow::Result<GpuState> {
        self.build_gpu(window, appearance, None, None)
    }

    #[cfg(feature = "gui")]
    pub(crate) fn create_gpu_with_font(
        &mut self,
        window: Arc<Window>,
        appearance: &crate::settings::AppearanceSettings,
        font: Option<crate::gpu::BootFont>,
    ) -> anyhow::Result<GpuState> {
        // 모달의 CoreState가 아직 없을 수 있으므로 배율은 이 창의 appearance를 사용한다.
        let theme_runtime = tasty_themes::ThemeRuntime {
            ui_zoom: appearance.ui_scale_factor(),
            ..self
                .engines()
                .primary()
                .map(|cs| cs.runtime.settings.theme_runtime())
                .unwrap_or_default()
        };
        self.build_gpu(window, appearance, font, Some(theme_runtime))
    }

    #[cfg(feature = "gui")]
    fn build_gpu(
        &mut self,
        window: Arc<Window>,
        appearance: &crate::settings::AppearanceSettings,
        font: Option<crate::gpu::BootFont>,
        theme_runtime: Option<tasty_themes::ThemeRuntime>,
    ) -> anyhow::Result<GpuState> {
        #[cfg(test)]
        if let Some(before) = self.during_present.take() {
            before(self)();
        }
        #[cfg(debug_assertions)]
        crate::gpu::debug_surface::debug_fail_init()?;
        let instance = Arc::clone(&self.gpu_instance);
        // 첫 창은 CoreState보다 먼저 만들어질 수 있어 없으면 기본 휠 거리를 사용한다.
        let wheel_line_scroll = self
            .engines()
            .primary()
            .map(|cs| cs.runtime.settings.general.wheel_line_scroll)
            .unwrap_or(tasty_settings::DEFAULT_WHEEL_LINE_SCROLL);
        let proxy = self.view.proxy.clone();
        let display_owner = self.view.display_owner.clone();
        let window_for_clipboard = window.clone();
        let build = |shared: &mut crate::gpu::shared_device::SharedGpu| {
            let devices = shared.device.clone();
            let mut gpu = pollster::block_on(async move {
                if shared.adapter.is_none() {
                    #[cfg(debug_assertions)]
                    if let Some(ms) = std::env::var("TASTY_DEBUG_INITIAL_DEVICE_STALL_MS")
                        .ok()
                        .and_then(|v| v.parse::<u64>().ok())
                        .filter(|&ms| ms > 0)
                    {
                        tracing::warn!(target: "tasty::stall", ms, "debug stall injected before initial device");
                        let release = std::env::var_os("TASTY_DEBUG_INITIAL_DEVICE_STALL_RELEASE")
                            .map(std::path::PathBuf::from);
                        let released = crate::stall_watchdog::hold_until_released(
                            std::time::Duration::from_millis(ms.min(60_000)),
                            release.as_deref(),
                        );
                        tracing::warn!(target: "tasty::stall", released, "debug stall ended before initial device");
                    }
                    let adapter =
                        select_gpu_adapter(instance.get_or_init(new_gpu_instance), &window).await?;
                    shared.adapter = Some(Arc::new(adapter));
                }
                let adapter = Arc::clone(
                    shared
                        .adapter
                        .as_ref()
                        .expect("adapter set above when None"),
                );
                GpuState::new_with_font(
                    instance.get().expect("selected GPU has an instance"),
                    &adapter,
                    &shared.device,
                    window,
                    appearance,
                    theme_runtime,
                    wheel_line_scroll,
                    proxy,
                    font,
                )
                .await
            })?;
            // 만드는 동안 보고된 오류는 결과로 돌아오지 않는다. 그 device로 그리는 창은 열지 않는다.
            devices.check()?;
            gpu.attach_text_selection(&window_for_clipboard, display_owner);
            Ok(gpu)
        };
        if self.hub.ipc_server.is_some() || self.state.boot.is_some() {
            self.with_native_resources(|_, shared| build(shared))
        } else {
            build(&mut self.shared_gpu)
        }
    }
}

/// 모든 창이 공유하는 wgpu instance를 만든다.
#[cfg(feature = "gui")]
pub(crate) fn new_gpu_instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::all(),
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    })
}

/// 창에 맞는 GPU adapter를 고른다. 하드웨어 선택에 실패하면 소프트웨어 adapter도 시도하고,
/// 그것도 없으면 [`NoGpuAdapter`]로 실패한다.
#[cfg(feature = "gui")]
pub(crate) async fn select_gpu_adapter(
    instance: &wgpu::Instance,
    window: &Arc<Window>,
) -> anyhow::Result<wgpu::Adapter> {
    // 어댑터 선택용 surface는 실제 surface를 만들기 전에 해제한다.
    let probe = instance.create_surface(window.clone())?;
    let opts = wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::default(),
        compatible_surface: Some(&probe),
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    };
    match instance.request_adapter(&opts).await {
        Ok(adapter) => Ok(adapter),
        Err(_) => instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..opts
            })
            .await
            .map_err(|_| anyhow::Error::new(NoGpuAdapter)),
    }
}

pub(crate) mod task_completion;

#[cfg(feature = "gui")]
pub(crate) mod engine_action;

#[cfg(feature = "gui")]
pub(crate) use frame::view_mesh::MeshBootstrap;

pub(crate) mod telemetry;

#[cfg(all(test, target_os = "linux"))]
pub(crate) use preset::preset_capture::shutdown_tests as preset_shutdown_tests;

impl App {
    /// Reap only workers whose stop has been requested; never wait for a running thread here.
    pub(crate) fn runner_stop_poll_deadline(&self) -> Option<std::time::Instant> {
        (self.services.tasks.poll_runner_stops() != 0)
            .then(|| std::time::Instant::now() + std::time::Duration::from_millis(10))
    }
}
