//! 첫 창의 부팅을 단계별로 진행하며 대기 중에도 이벤트 루프에 제어를 돌려준다.
//! 일반 부팅은 첫 로딩 프레임을 그린 뒤 창을 표시한다. shell setup에서 넘어온 창은 이미 보인다.
//! 부팅 중 사용자 입력은 처리하지 않고 AppEvent는 완료 후 순서대로 재생한다.
//! 레이아웃 복원 전에 다른 변경이 끼지 않게 하며 IPC 서버도 완료 단계에서 시작한다.
//! RedrawRequested가 오지 않아도 about_to_wait에서 다음 단계를 진행하도록 예약한다.

pub(in crate::app) mod session;
mod work;
pub(crate) use work::BootWork;

use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

use crate::app::App;
use crate::gpu::GpuState;

/// about_to_wait에서 다음 부팅 단계를 예약하는 간격.
pub(crate) const BOOT_FRAME_INTERVAL: Duration = Duration::from_millis(16);

/// 레이아웃에 필요한 플러그인 kind 등록을 기다리는 상한. 동기 부팅 경로와 공유한다.
/// 기한이 지나도 복원은 진행하며 미등록 kind는 deferred placeholder로 남긴다.
/// 대기를 늘리면 첫 화면의 placeholder를 줄일 수 있지만 부팅도 늦어진다.
/// docs/features/layout-persistence/index.md의 Plugin surface 복원을 따른다.
pub(crate) const PLUGIN_WAIT_DEADLINE: Duration = Duration::from_millis(300);

use crate::app::state::{BootPhase, BootProgress};

pub(crate) struct BootResources {
    pub(crate) window: Arc<Window>,
    /// 준비하지 못했거나 오류로 버렸으면 없다. 부팅은 창 없이 계속하고 `gpu_outage`가 다시 시도한다.
    pub(crate) gpu: Option<GpuState>,
    pub(crate) pending_events: Vec<crate::AppEvent>,
}

/// 이미 준비된 창과 GPU로 엔진 생성 오류를 보여 주며 같은 내용을 로그에도 남긴다.
fn boot_engine_error_info(err: &anyhow::Error) -> crate::gpu::BootErrorInfo {
    let title = crate::i18n::t("boot.engine_error.title").to_string();
    let body = crate::i18n::t_fmt("boot.engine_error.body", &err.to_string());
    let hint = crate::i18n::t("boot.engine_error.hint").to_string();
    tracing::error!("boot engine creation failed: {err:#}\n{title}\n{body}\n{hint}");
    crate::gpu::BootErrorInfo { title, body, hint }
}

/// 첫 workspace가 만들어지지 않은 엔진의 오류. 실패 이유를 알면 함께 보여 준다.
fn first_workspace_error(reason: Option<String>) -> String {
    match reason {
        Some(reason) => format!("the first workspace was not created: {reason}"),
        None => "the first workspace was not created".into(),
    }
}

/// 저널을 열지 못한 첫 엔진이 임시 저장소로 계속할지. 홈 사용 중이면 다른 인스턴스의 원본을
/// 보호하는 정상 제한이라 부팅 오류 화면에 남고, 임시 저장소마저 실패했으면 물러날 곳이 없다.
fn journal_failure_falls_back(home_in_use: bool, ephemeral: bool) -> bool {
    !home_in_use && !ephemeral
}

/// 저널 실패 문구. `home_in_use`는 worker가 "다른 프로세스가 같은 홈을 쓰고 있음"으로 보낸
/// 실패일 때의 홈 경로다. 오류 문자열을 해석하지 않는다.
fn journal_error_info(
    home_in_use: Option<&std::path::Path>,
    err: &anyhow::Error,
) -> crate::gpu::BootErrorInfo {
    match home_in_use {
        Some(home) => {
            tracing::error!("structure journal refused: {err:#}");
            crate::boot::home_in_use::error_info(home)
        }
        None => {
            tracing::error!("structure journal bootstrap failed: {err:#}");
            crate::gpu::BootErrorInfo {
                title: crate::i18n::t("boot.journal_error.title").to_owned(),
                body: crate::i18n::t_fmt("boot.journal_error.body", &err.to_string()),
                hint: crate::i18n::t("boot.journal_error.hint").to_owned(),
            }
        }
    }
}

pub(in crate::app) struct BootTransport {
    #[cfg(target_os = "linux")]
    proxy: winit::event_loop::EventLoopProxy<crate::AppEvent>,
    ipc_waker: crate::ipc::server::IpcWaker,
    stream_ctx: tasty_ipc::stream_hub::StreamContext,
}
impl BootTransport {
    #[cfg(target_os = "linux")]
    fn listen_for_activation(proxy: winit::event_loop::EventLoopProxy<crate::AppEvent>) {
        // Windows 는 이벤트 루프의 메시지 훅으로 받으므로 여기서 여는 경로는 Linux D-Bus 뿐이다.
        if crate::boot::single_instance::service_enabled()
            && let Some(home) = tasty_utils::path::tasty_home()
        {
            crate::boot::single_instance::dbus::start_service(
                &home,
                Box::new(move |evidence| {
                    crate::shortcuts::send_app_event(
                        &proxy,
                        crate::AppEvent::ExternalActivate(
                            crate::boot::single_instance::ExternalActivation {
                                evidence,
                                os_granted: false,
                            },
                        ),
                    );
                }),
            );
        }
    }

    pub(in crate::app) fn start(
        self,
        hub: &mut crate::hub::Hub,
        services: &mut super::super::services::AppServices,
    ) {
        if let Some(injector) = hub.start_ipc(
            self.ipc_waker,
            self.stream_ctx,
            services.connections().clone(),
        ) {
            if let Some(server) = hub.ipc_server.as_ref() {
                services.record_ipc_port(server.port());
                crate::boot::single_instance::instance_file::publish_port(server.port());
                #[cfg(target_os = "linux")]
                Self::listen_for_activation(self.proxy);
            }
            // 리스너가 참조할 훅 레지스트리를 먼저 채운다. 웹훅 시작 실패는 비치명적 경고 알림으로 남긴다.
            crate::hook_handler::install_default_sources();
            crate::completion_strategy::install_default_sources();
            let reservation = hub.webhook.take();
            // 경고는 토스트가 아니라 알림으로 남긴다. 첫 창이 등록된 뒤 그 활성 workspace에 저장된다.
            let _report = services.start_webhooks(reservation, injector.clone());
            services.set_host_ipc_injector(injector);
        }
    }
}

impl App {
    fn emit_startup_complete_event(&mut self) {
        if let Some(mgr) = self.plugin_manager.as_mut() {
            use tasty_plugin_protocol::EventScope;
            use tasty_plugin_protocol::events::payloads::SystemStartupComplete;
            mgr.emit_host_event(
                "system.startup_complete",
                &SystemStartupComplete::default(),
                EventScope::System,
            );
        }
    }

    /// 테마를 적용하고 첫 로딩 프레임을 그린다. hidden으로 만든 창만 표시를 전환한다.
    /// `after_setup`은 첫 실행 마법사를 끝낸 부팅이다. 마법사가 저장한 설정을 다시 저장하지 않고, 동봉 플러그인
    /// 설치와 시작할 때의 플러그인 업데이트 확인을 건너뛴다.
    /// 끝에서 플랫폼 준비(Windows 점프 목록, 트레이)를 시도하므로 두 부팅 진입점이 따로 부르지 않는다.
    pub(crate) fn begin_boot(
        &mut self,
        window: Arc<Window>,
        gpu: Option<GpuState>,
        mut settings: crate::settings::Settings,
        boot_t0: Instant,
        window_hidden: bool,
        after_setup: bool,
    ) {
        tasty_settings::keybindings::apply_mac_alt_key(&settings.general);
        let settings_origin = settings.origin;
        let (db_init_error, invalid_theme_name) = self.init_boot_db_and_theme(&mut settings);

        // 엔진이 슬롯을 읽기 전에 레이아웃 마이그레이션과 전체 슬롯의 scrollback GC를 수행한다.
        crate::core::layout_persistence::migrate_and_gc_on_boot(settings.general.restore_layout);

        let (saved, waiting) =
            crate::app::settings::settings_change::pair(self.services.reply_wake());
        if after_setup && invalid_theme_name.is_none() {
            saved.finish(
                crate::app::settings::settings_change::SettingsOutcome::unchanged(settings.clone()),
            );
        } else {
            self.services
                .submit_settings_save(settings.clone(), None, Some(saved));
        }
        let font = gpu
            .is_none()
            .then(|| crate::gpu::BootFont::for_window(&window, &settings.appearance));
        let layout = crate::adapters::ui::chrome::bay::boot_layout(&settings);
        let (cols, rows) = match (&gpu, &font) {
            (Some(gpu), _) => crate::app::startup::window_lifecycle::boot_grid_size(gpu, &layout),
            (_, Some(font)) => font.grid(&window, &layout),
            _ => unreachable!(),
        };
        let spec = super::super::startup::window_lifecycle::FirstBootEngine {
            setup_finished: after_setup,
            cols,
            rows,
            factory: self.terminal_waker(),
            proxy: self.view.proxy.clone(),
            memory_access: self.services.memory_access().clone(),
            runner_registry: Arc::clone(self.services.tasks.runner_registry()),
            layout_slot: self.claim_free_layout_slot(),
            registries: self.services.registries.clone(),
            settings: settings.clone(),
            #[cfg(debug_assertions)]
            input_simulation_enabled: self.state.input_simulation_enabled,
        };
        let progress = BootProgress {
            setup_finished: after_setup,
            settings,
            settings_origin,
            phase: BootPhase::GpuInit,
            boot_t0,
            db_init_error,
            invalid_theme_name,
            restored_idx: None,
            journal_plugins_waited: false,
        };
        let appearance = progress.settings.appearance.clone();
        let transport = self.bootstrap_transport();
        let hub = std::mem::replace(&mut self.hub, crate::hub::Hub::new(None));
        self.state.boot = Some(BootWork::new(progress, spec, waiting, transport, hub));
        let mut gpu = match gpu {
            Some(gpu) => Some(gpu),
            None => match self.init_boot_gpu(&window, &appearance, font) {
                Ok(gpu) => Some(gpu),
                Err(error) => {
                    tracing::warn!("starting without a window: {error}");
                    self.note_gpu_unavailable(&error);
                    None
                }
            },
        };
        if let Some(gpu) = gpu.as_mut() {
            self.with_native_resources(|_, _| {
                Self::present_first_boot_frame(
                    gpu,
                    &window,
                    &BootPhase::GpuInit,
                    boot_t0,
                    window_hidden,
                )
            });
        }
        self.boot = Some(BootResources {
            window,
            gpu,
            pending_events: Vec::new(),
        });
        self.prepare_platform_at_boot_start();
    }

    /// GPU 없이 부팅하는 창의 GPU를 다시 준비하고 창을 보인다.
    pub(crate) fn reopen_boot_window(&mut self) -> Result<(), String> {
        let Some((appearance, boot_t0)) = self.state.boot.as_ref().map(|work| {
            let progress = &work.progress;
            (progress.settings.appearance.clone(), progress.boot_t0)
        }) else {
            return Ok(());
        };
        let Some(mut boot) = self.boot.take() else {
            return Ok(());
        };
        let mut opened = Ok(());
        if boot.gpu.is_none() {
            match self.init_boot_gpu(&boot.window, &appearance, None) {
                Ok(mut gpu) => {
                    self.with_native_resources(|_, _| {
                        Self::present_first_boot_frame(
                            &mut gpu,
                            &boot.window,
                            &BootPhase::GpuInit,
                            boot_t0,
                            true,
                        )
                    });
                    boot.gpu = Some(gpu);
                }
                Err(error) => opened = Err(error),
            }
        }
        self.boot = Some(boot);
        opened
    }

    /// 첫 로딩 프레임부터 사용자 테마를 쓰도록 적용한다. state.db도 엔진 생성 전에 준비한다.
    fn init_boot_db_and_theme(
        &mut self,
        settings: &mut crate::settings::Settings,
    ) -> (Option<crate::db::DbInitError>, Option<String>) {
        let t_db_theme = Instant::now();
        let db_init_error = self.start_state_db();
        let invalid_theme_name = crate::app::startup::window_lifecycle::boot_apply_theme(settings);
        tracing::info!(
            target: "tasty::boot",
            ms = t_db_theme.elapsed().as_secs_f64() * 1000.0,
            "T2.5 db_theme (state.db init + theme apply)"
        );
        (db_init_error, invalid_theme_name)
    }

    /// state.db를 실행당 한 번 열고 연결을 writer에 넘긴 뒤 공유 핸들을 공개한다. writer를 시작하지
    /// 못한 것도 초기화 실패로 알리며 그때는 공유 핸들을 공개하지 않는다.
    fn start_state_db(&mut self) -> Option<crate::db::DbInitError> {
        let db = match crate::db::init() {
            crate::db::InitOutcome::Opened(db) => db,
            crate::db::InitOutcome::Failed(error) => return Some(error),
            crate::db::InitOutcome::Repeated => return None,
        };
        match crate::db::writer::start(
            db,
            tasty_utils::batch_writer::Limits::default(),
            Arc::new(tasty_utils::batch_writer::SystemClock),
            self.state_db_wake.clone(),
        ) {
            Ok((parts, shared)) => {
                self.services.install_state_writer(parts);
                crate::db::publish(shared);
                None
            }
            Err(error) => {
                tracing::warn!(
                    "state.db writer failed to start: {error} — continuing without recent files and tutorial progress"
                );
                Some(crate::db::DbInitError::Other(format!(
                    "state writer could not start: {error}"
                )))
            }
        }
    }

    /// hidden 창은 RedrawRequested를 못 받을 수 있어 즉시 그린다.
    /// 렌더 실패 시에도 창을 표시하므로 OS 기본 배경이 잠깐 보일 수 있다.
    fn present_first_boot_frame(
        gpu: &mut GpuState,
        window: &Arc<Window>,
        phase: &BootPhase,
        boot_t0: Instant,
        window_hidden: bool,
    ) {
        let phase_key = crate::gpu::loading::boot_phase_text_key(phase);
        if let Err(e) = gpu.render_loading(window, phase_key)
            && e != crate::gpu::SurfaceError::Occluded
        {
            tracing::warn!("boot loading first frame render failed: {e} — showing window anyway");
        }
        if window_hidden {
            gpu.show_first_window(window);
            tracing::info!(
                target: "tasty::boot",
                ms = boot_t0.elapsed().as_secs_f64() * 1000.0,
                "T2.9 window_visible (boot start -> set_visible(true) after first loading frame)"
            );
        }
        window.request_redraw();
    }

    /// boot를 꺼내서 처리하므로 처리 중 다시 호출되면 아무 일도 하지 않는다.
    pub(crate) fn drive_boot_frame(&mut self, event_loop: &ActiveEventLoop) {
        let Some(mut boot) = self.boot.take() else {
            return;
        };
        let mut work = self.state.boot.take().expect("native bootstrap");
        if let Some(gpu) = boot.gpu.as_ref() {
            work.grid(super::super::startup::window_lifecycle::boot_grid_size(
                gpu,
                &crate::adapters::ui::chrome::bay::boot_layout(&work.progress.settings),
            ));
        }
        work.advance(
            &mut self.engines.sessions,
            &mut self.journal,
            &mut self.services,
            &mut self.plugin_manager,
            &mut self.hub.ipc_server,
        );
        self.cascade_plugin_events(std::mem::take(&mut work.events));
        if let Some(error) = work.error {
            self.state.boot_error_info = Some(error);
            self.enter_boot_error_mode(boot.window, boot.gpu);
            return;
        }
        if work.ready {
            self.finish_boot(boot, work.progress, work.effects, event_loop);
            return;
        }
        let key = crate::gpu::loading::boot_phase_text_key(&work.progress.phase);
        self.state.boot = Some(work);
        if let Some(gpu) = boot.gpu.as_mut() {
            self.with_native_resources(|_, _| {
                // 표면을 얻지 못한 까닭의 기록과 복구는 표면의 복구 상태가 맡는다. 아래 다시 그리기
                // 요청이 매 프레임 오더라도 그 상태가 허락할 때만 획득·재생성한다.
                if let Err(error) = gpu.render_loading(&boot.window, key) {
                    tracing::debug!(target: "tasty::gpu::surface", %error, "boot loading frame not shown");
                }
            });
            boot.window.request_redraw();
        }
        self.boot = Some(boot);
    }

    pub(in super::super) fn boot_engine_worker_pending(&self) -> bool {
        self.state
            .boot
            .as_ref()
            .is_some_and(|boot| boot.builder.is_some())
    }

    /// 종료 단계에서 블로킹 없이 결과를 받는다. 대기 기한은 호출자가 관리한다.
    /// Ok(None)은 결과 대기 중이거나 엔진 생성 실패, Err는 채널 단절 또는 회수 대상 부재다.
    pub(in super::super) fn try_recv_boot_engine_worker(
        &mut self,
    ) -> Result<
        Option<(
            crate::runtime::engine::engine_session::EngineSession,
            crate::plugin::PluginManager,
        )>,
        (),
    > {
        let Some(boot) = self.state.boot.as_mut() else {
            return Err(());
        };
        let Some(rx) = boot.builder.as_ref() else {
            return Err(());
        };
        match rx.try_recv() {
            Ok(Ok(payload)) => Ok(Some(payload)),
            Ok(Err(_)) => Ok(None),
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                tracing::warn!("boot engine worker not reclaimed before exit: disconnected");
                Err(())
            }
        }
    }

    /// 창·IPC를 등록하고 시작 이벤트를 알린 뒤 부팅 중 보류한 이벤트를 재생한다.
    fn finish_boot(
        &mut self,
        boot: BootResources,
        progress: BootProgress,
        effects: Vec<(
            crate::runtime::engine::engine_session::EngineId,
            crate::ipc::request_scope::RequestOutputs,
        )>,
        event_loop: &ActiveEventLoop,
    ) {
        let BootResources {
            window,
            gpu,
            pending_events,
        } = boot;
        let BootProgress {
            setup_finished,
            settings,
            settings_origin,
            phase: _,
            boot_t0,
            db_init_error: _,
            invalid_theme_name,
            restored_idx,
            journal_plugins_waited: _,
        } = progress;
        self.state.started = true;
        let assembled = self.assemble_app_state(restored_idx);
        let mut state = match assembled {
            Ok(state) => state,
            Err(error) => {
                // 첫 화면을 만들 수 없으면 계속할 세션이 없다. 준비된 부팅 창에 원인을 보이고,
                // 사용자가 닫으면 실패 코드로 끝낸다(부팅 오류 화면의 종료 경로).
                tracing::error!("cannot register the initial committed engine: {error}");
                let error = anyhow::anyhow!("cannot assemble the first window: {error}");
                self.state.boot_error_info = Some(crate::boot::app_error_info(&error));
                self.enter_boot_error_mode(window, gpu);
                return;
            }
        };
        Self::report_boot_init_errors(&mut state, invalid_theme_name);
        Self::report_boot_notices(&mut state.toasts, &mut self.font_rejections, &settings);
        // 서버가 받는 첫 연결부터 설정값을 쓰도록 IPC를 열기 전에 반영한다.
        crate::view::install_redraw_caps(&settings.performance);
        Self::report_persistence_incidents(settings_origin, &mut state);

        let engine = self
            .engines
            .pending_id()
            .expect("pending engine must be present to register a main window");
        Self::report_missing_permissions(&mut state);
        if let Some(mut gpu) = gpu {
            gpu.surface_taken_over();
            self.register_window(
                gpu,
                state,
                engine,
                window.clone(),
                crate::app::event::WindowRequestOrigin::User,
            );
        } else if self.engines.park_pending(state).is_some() {
            tracing::warn!("started without a window; it opens when a GPU device is ready");
            self.open_window_when_gpu_returns(engine);
        }
        for (engine, effects) in effects {
            if let Some(target) = self.engines_mut().resolve(engine) {
                effects.apply(target.state, target.engine.core);
            }
        }
        self.emit_startup_complete_event();

        tracing::info!(
            target: "tasty::boot",
            ms = boot_t0.elapsed().as_secs_f64() * 1000.0,
            "boot_total (boot start -> Ready; T2.5~T6 + 미계측 잔여 합)"
        );
        crate::boot::trace::mark_resumed_done();

        window.request_redraw();

        // TerminalOutput 이벤트를 보류한 동안 닫혀 있던 wake 중복 방지 상태를 풀 수 있도록
        // 엔진이 views에 등록된 뒤 이벤트를 재생한다.
        for ev in pending_events {
            use winit::application::ApplicationHandler;
            self.user_event(event_loop, ev);
        }

        // Only the first GUI boot reaches this point. The setup wizard already
        // offered its own choice of plugins.
        if !setup_finished {
            self.check_startup_plugin_updates();
        }
    }

    /// 부팅 카드를 쌓는다. 첫 overlay 프레임보다 먼저 쌓이므로 저장된 수명을 여기서 넣는다.
    pub(in super::super) fn report_boot_notices(
        toasts: &mut crate::adapters::ui::ToastManager,
        font_rejections: &mut crate::app::settings::font_rejection::FontRejectionNotices,
        settings: &crate::settings::Settings,
    ) {
        toasts.set_lifetime_ms(settings.overlay.toast_duration_ms);
        Self::report_locale_fallback(toasts);
        for value in font_rejections.at_boot(&settings.appearance) {
            toasts.push(
                crate::i18n::t_fmt_fit("toast.font_rejected", &value),
                crate::adapters::ui::ToastKind::Warning,
                crate::adapters::ui::ToastScope::Window,
            );
        }
    }

    /// 언어팩 폴백을 한 번 알린다. 설정값은 유지하며 로더가 남긴 경고 로그는 반복하지 않는다.
    fn report_locale_fallback(toasts: &mut crate::adapters::ui::ToastManager) {
        if let Some(msg) =
            crate::i18n::load_report().and_then(crate::i18n::LoadReport::user_warning)
        {
            toasts.push(
                msg,
                crate::adapters::ui::ToastKind::Warning,
                crate::adapters::ui::ToastScope::Window,
            );
        }
        // 폰트 실패는 언어 폴백과 별개다. 긴 경로만 줄여 조치 안내가 잘리지 않게 한다.
        if let Some(detail) = crate::boot::locale::font_warning() {
            toasts.push(
                crate::i18n::t_fmt_fit("i18n.warn.font_unresolved", &detail),
                crate::adapters::ui::ToastKind::Warning,
                crate::adapters::ui::ToastScope::Window,
            );
        }
    }

    /// 잘못된 테마 이름을 모달로 알린다. state.db 실패는 engine 알림으로 따로 남긴다.
    fn report_boot_init_errors(
        state: &mut crate::state::MainViewState,
        invalid_theme_name: Option<String>,
    ) {
        if let Some(invalid) = invalid_theme_name {
            crate::adapters::ui::notices::info_modal::show_info_modal(
                state,
                crate::adapters::ui::notices::info_modal::InfoModal {
                    review: None,
                    title: crate::i18n::t("theme_error.title").to_string(),
                    body: crate::i18n::t_fmt("theme_error.body", &invalid),
                    extra_buttons: Vec::new(),
                    style: tasty_ui_widgets::InfoModalStyle::Plain,
                },
            );
        }
    }

    /// macOS에서 확인할 수 있는 권한 중 하나라도 허용되지 않았으면 안내 모달을 띄운다.
    /// 부팅 직후에 권한을 자동으로 요청하지 않으므로, 사용자가 권한 화면을 찾아가는
    /// 경로는 이 안내다. 사용자가 권한을 회수할 수 있어 부팅할 때마다 다시 확인하며,
    /// 안내를 띄웠다는 사실은 저장하지 않는다. 어떤 권한을 보는지와 그 한계는
    /// `crates/tasty-platform/src/macos_permissions.rs`의 `should_show_permission_notice`에
    /// 있다. macOS가 아니면 아무 일도 하지 않는다.
    fn report_missing_permissions(state: &mut crate::state::MainViewState) {
        if !crate::macos_permissions::wants_permission_notice() {
            return;
        }
        crate::adapters::ui::notices::info_modal::show_info_modal(
            state,
            crate::adapters::ui::notices::info_modal::InfoModal {
                review: None,
                title: crate::i18n::t("macos_permissions.notice.title").to_string(),
                body: crate::macos_permissions::permission_notice_body(
                    crate::macos_permissions::notice_inputs(),
                    crate::i18n::t,
                ),
                extra_buttons: permission_notice_buttons(),
                style: tasty_ui_widgets::InfoModalStyle::Emphasis,
            },
        );
    }

    /// 설정·레이아웃을 읽거나 보존하지 못한 사실과 복구에 필요한 정보를 알린다.
    fn report_persistence_incidents(
        settings_origin: tasty_settings::SettingsOrigin,
        state: &mut crate::state::MainViewState,
    ) {
        use crate::adapters::ui::{ToastKind, ToastScope};
        use tasty_settings::SettingsOrigin;

        let mut warn = |msg: String| {
            state
                .toasts
                .push(msg, ToastKind::Warning, ToastScope::Window);
        };
        // 테마 저장으로 파일이 복구됐어도 부팅 때 처음 발견한 문제는 안내해야 한다.
        match settings_origin {
            SettingsOrigin::Clean => {}
            SettingsOrigin::Unparsable => {
                let path = tasty_settings::Settings::config_path().unwrap_or_default();
                let shown = tasty_utils::path::tilde_abbreviate(&path);
                // 파일이 여전히 해석되지 않으면 백업에 성공했다고 안내하지 않는다.
                let key = if tasty_settings::Settings::file_is_unparsable(&path) {
                    "persistence.warn.settings_unparsable_blocked"
                } else {
                    "persistence.warn.settings_unparsable"
                };
                // 경로만 줄여 문장 끝의 조치 안내를 남긴다.
                warn(crate::i18n::t_fmt_fit(key, &shown));
            }
            SettingsOrigin::ProtectedUnreadable => {
                warn(crate::i18n::t("persistence.warn.settings_locked").to_string());
            }
        }
    }

    fn bootstrap_transport(&mut self) -> BootTransport {
        let ipc_proxy = self.view.proxy.clone();
        let owner = Arc::clone(&self.native_owner.wake);
        let ipc_waker: crate::ipc::server::IpcWaker = std::sync::Arc::new(move || {
            owner.ipc_ready();
            crate::shortcuts::send_app_event(&ipc_proxy, crate::AppEvent::IpcReady);
        });
        let stream_proxy = self.view.proxy.clone();
        let stream_waker: crate::ipc::server::IpcWaker = std::sync::Arc::new(move || {
            crate::shortcuts::send_app_event(&stream_proxy, crate::AppEvent::StreamReady);
        });
        let stream_ctx = tasty_ipc::stream_hub::StreamContext {
            hub: self.stream_hub.clone(),
            inbound_tx: self.stream_inbound_tx.clone(),
            waker: self.stream_wake.install(stream_waker),
            heartbeat_timeout: self.services.attach_heartbeat.clone(),
        };
        // Lua 실행 결과도 IPC와 같은 깨우기로 메인 루프에 전달한다.
        if let Some(lua) = self.lua_engine.as_ref() {
            lua.set_outcome_waker(ipc_waker.clone());
        }
        BootTransport {
            #[cfg(target_os = "linux")]
            proxy: self.view.proxy.clone(),
            ipc_waker,
            stream_ctx,
        }
    }

    /// 복원 중 사용자 입력은 소비하되 OS 포커스는 egui에 보존한다.
    pub(crate) fn handle_boot_window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        event: winit::event::WindowEvent,
    ) {
        use winit::event::WindowEvent;
        match event {
            WindowEvent::RedrawRequested => self.drive_boot_frame(event_loop),
            WindowEvent::Resized(size) => {
                if let Some(mut boot) = self.boot.take() {
                    if size.width != 0
                        && size.height != 0
                        && let Some(work) = self.state.boot.as_mut()
                        && let Some(gpu) = boot.gpu.as_ref()
                    {
                        let limit = gpu.surface_size_limit();
                        let accepted = winit::dpi::PhysicalSize::new(
                            size.width.min(limit),
                            size.height.min(limit),
                        );
                        work.grid(super::super::startup::window_lifecycle::boot_grid_for_size(
                            gpu,
                            &crate::adapters::ui::chrome::bay::boot_layout(&work.progress.settings),
                            accepted,
                        ));
                    }
                    if let Some(gpu) = boot.gpu.as_mut() {
                        self.with_native_resources(|_, _| gpu.resize(size));
                    }
                    self.boot = Some(boot);
                }
            }
            WindowEvent::Focused(_) => {
                if let Some(boot) = self.boot.as_mut()
                    && let Some(gpu) = boot.gpu.as_mut()
                {
                    // Focus may arrive while the loading frame is visible, before MainView exists.
                    // Dropping it leaves egui unfocused until the next OS focus transition.
                    gpu.handle_egui_event(&boot.window, &event);
                }
            }
            WindowEvent::CloseRequested => {
                // 종료 상태 머신이 부팅 워커와 플러그인 자식도 회수한다.
                self.begin_shutdown(event_loop);
            }
            _ => {}
        }
    }
}

/// 권한 안내 모달에 붙는 버튼. 시스템 설정이 아니라 Tasty의 권한 화면으로 보낸다.
#[cfg(all(target_os = "macos", feature = "gui"))]
fn permission_notice_buttons() -> Vec<crate::adapters::ui::notices::info_modal::InfoModalButton> {
    vec![crate::adapters::ui::notices::info_modal::InfoModalButton {
        label: crate::i18n::t("macos_permissions.notice.open_settings").to_string(),
        action:
            crate::adapters::ui::notices::info_modal::InfoModalButtonAction::OpenPermissionSettings,
    }]
}

#[cfg(not(all(target_os = "macos", feature = "gui")))]
fn permission_notice_buttons() -> Vec<crate::adapters::ui::notices::info_modal::InfoModalButton> {
    Vec::new()
}

#[cfg(test)]
mod boot_error_tests {
    use super::*;

    /// 번역 초기화 전후 모두 서로 다른 제목·본문·조치 안내를 사용해야 한다.
    #[test]
    fn a_home_in_use_failure_names_the_home_instead_of_the_shell() {
        crate::i18n::init("en");
        let home = std::path::Path::new("/tmp/tasty-home-in-use-example");
        let err = anyhow::anyhow!("another store holds the journal writer lock");
        let info = journal_error_info(Some(home), &err);
        assert_eq!(info.title, crate::i18n::t("boot.home_in_use.title"));
        assert_eq!(info.hint, crate::i18n::t("boot.home_in_use.hint"));
        assert!(info.body.contains(&home.display().to_string()));
        assert_ne!(info.title, crate::i18n::t("boot.engine_error.title"));
        assert_ne!(info.hint, crate::i18n::t("boot.engine_error.hint"));
    }

    #[test]
    fn other_journal_failures_describe_storage_instead_of_the_shell() {
        crate::i18n::init("en");
        // 같은 문자열이어도 종류가 홈 사용 중이 아니면 엔진 오류 문구다(문자열로 판정하지 않는다).
        let err = anyhow::anyhow!("another store holds the journal writer lock");
        let info = journal_error_info(None, &err);
        assert_eq!(info.title, crate::i18n::t("boot.journal_error.title"));
    }

    /// App 생성·첫 화면 조립 실패 문구는 원인을 담고 셸 설정 안내(엔진 오류)와 구별된다.
    #[test]
    fn app_error_info_names_the_cause_and_differs_from_the_shell_hint() {
        crate::i18n::init("en");
        let info = crate::boot::app_error_info(&anyhow::anyhow!("data home unavailable"));
        assert_eq!(info.title, crate::i18n::t("boot.app_error.title"));
        assert!(info.body.contains("data home unavailable"));
        assert_ne!(info.hint, crate::i18n::t("boot.engine_error.hint"));
        assert_ne!(info.title, info.body);
    }

    #[test]
    fn only_a_journal_that_is_not_held_elsewhere_falls_back_once() {
        assert!(journal_failure_falls_back(false, false));
        assert!(!journal_failure_falls_back(true, false), "home in use");
        assert!(
            !journal_failure_falls_back(false, true),
            "already temporary"
        );
    }

    #[test]
    fn engine_error_info_reads_three_distinct_diagnostics() {
        let info = boot_engine_error_info(&anyhow::anyhow!("shell not found: /bad/path"));
        assert!(!info.title.is_empty(), "title must be present");
        assert!(!info.body.is_empty(), "body must be present");
        assert!(!info.hint.is_empty(), "hint must be present");
        assert_ne!(info.title, info.body, "title and body must differ");
        assert_ne!(info.body, info.hint, "body and hint must differ");
        assert_ne!(info.title, info.hint, "title and hint must differ");
    }
}
