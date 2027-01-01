//! 창 생성·등록과 engine 초기화·복원을 담당한다.
//! 첫 창과 추가 창 모두 journal 완료를 기다리는 동안 이벤트 루프에 제어를 돌려준다.

mod pending;

use std::sync::Arc;

use winit::window::Window;

use crate::app::App;
use crate::app::event::WindowRequestOrigin;
use crate::gpu::GpuState;
use crate::{plugin, window};
pub(crate) use pending::PendingWindow;

fn warn_on_theme_err<T, E: std::fmt::Display>(step: &str, result: Result<T, E>) {
    if let Err(e) = result {
        tracing::warn!("{step} failed: {e}");
    }
}

/// 적용 과정에서 테마 ID가 바뀌면 사용자 안내를 위해 원래 요청한 ID를 반환한다.
pub(in super::super) fn boot_apply_theme(
    settings: &mut tasty_settings::Settings,
) -> Option<String> {
    warn_on_theme_err("themes first_run_init", tasty_themes::first_run_init());
    warn_on_theme_err("sync_builtin_themes", tasty_themes::sync_builtin_themes());
    warn_on_theme_err("themes rescan", tasty_themes::rescan());
    apply_cached_theme(settings)
}

/// Applies the saved theme from the catalog or the embedded fallback, without file repair.
/// The theme stays the same, so the colors the user edited stay too.
fn apply_cached_theme(settings: &mut tasty_settings::Settings) -> Option<String> {
    let appearance = &mut settings.appearance;
    let requested = appearance.theme.clone();
    tasty_themes::reapply_theme(appearance);
    tasty_themes::install_global_with_runtime(&settings.appearance, settings.theme_runtime());
    if settings.appearance.theme != requested {
        Some(requested)
    } else {
        None
    }
}

/// 이번 실행에서 마지막으로 제출한 설정으로 새 창을 열 때 테마를 설치한다. 전역 테마는 모든 창이 함께 쓰므로 `settings`에 든
/// 색을 그대로 쓴다. 테마 목록의 색은 설정 창에서 업데이트하고 아직 저장하지 않은 파일의 것일 수 있다. 목록에 없는
/// 테마만 대체한다.
fn install_submitted_theme(settings: &mut tasty_settings::Settings) -> Option<String> {
    let listed = tasty_themes::scan_themes()
        .iter()
        .any(|entry| entry.id == settings.appearance.theme);
    if !listed {
        return apply_cached_theme(settings);
    }
    tasty_themes::install_global_with_runtime(&settings.appearance, settings.theme_runtime());
    None
}

/// GPU의 cell 크기가 필요하므로 메인 스레드에서 계산한 뒤 부팅 워커에 정수 크기를 넘긴다.
pub(in super::super) fn boot_grid_size(
    gpu: &GpuState,
    layout: &tasty_bay_layout::BayLayout,
) -> (usize, usize) {
    boot_grid_for_size(gpu, layout, gpu.size())
}

pub(in super::super) fn boot_grid_for_size(
    gpu: &GpuState,
    layout: &tasty_bay_layout::BayLayout,
    size: winit::dpi::PhysicalSize<u32>,
) -> (usize, usize) {
    let terminal_rect = crate::adapters::ui::chrome::bay::initial_terminal_area(
        tasty_type_geometry::length::PhysicalPx(size.width as f32),
        tasty_type_geometry::length::PhysicalPx(size.height as f32),
        layout,
        gpu.scale_factor(),
    );
    gpu.grid_size_for_rect(&terminal_rect)
}

/// Plugin kinds needed by the committed startup tree. A plugin held for its startup update
/// registers nothing until the review ends, so its kinds are not waited for.
pub(in crate::app) fn boot_plugin_kinds(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    plugins: Option<&plugin::PluginManager>,
) -> Vec<String> {
    let held = plugins.map_or_else(Default::default, |mgr| mgr.held_surface_kinds());
    engine
        .local_workspaces()
        .iter()
        .flat_map(|workspace| workspace.all_surface_ids())
        .filter_map(|id| {
            engine
                .find_surface_by_id(id)
                .and_then(|surface| {
                    surface
                        .as_any()
                        .downcast_ref::<crate::runtime::surfaces::surface_restorer::JournalPlaceholder>()
                })
                .filter(|surface| {
                    surface.kind != "terminal"
                        && !held.contains(&surface.kind)
                        && engine
                            .runtime
                            .surface_registry
                            .get_live(&surface.kind)
                            .is_none()
                })
                .map(|surface| surface.kind.clone())
        })
        .collect()
}

/// 첫 부팅에서 engine을 세우는 데 함께 옮기는 자원 묶음.
#[derive(Clone)]
pub(in super::super) struct FirstBootEngine {
    pub(in super::super) setup_finished: bool,
    pub(in super::super) cols: usize,
    pub(in super::super) rows: usize,
    pub(in super::super) factory: crate::waker::SharedWakerFactory,
    pub(in super::super) proxy: winit::event_loop::EventLoopProxy<crate::AppEvent>,
    pub(in super::super) memory_access: tasty_memory::writer::MemoryAccess,
    pub(in super::super) runner_registry: Arc<tasty_task_runtime::RunnerRegistry>,
    pub(in super::super) layout_slot: crate::core::layout_persistence::LayoutSlotId,
    pub(in super::super) registries: crate::runtime::engine::registries::RuntimeRegistries,
    /// `begin_boot`가 테마까지 정한 최종 설정. 첫 실행 마법사가 이미 저장한 값이면 다시 저장하지 않는다.
    /// 저장 여부·결과와 관계없이 engine은 이 값으로 시작한다.
    pub(in super::super) settings: crate::settings::Settings,
    #[cfg(debug_assertions)]
    pub(in super::super) input_simulation_enabled: bool,
}

/// App 없이 첫 engine과 플러그인 매니저를 만들어 부팅 워커에서도 사용할 수 있다.
/// engine 생성 오류는 호출자에게 전달하며 첫 부팅과 새 창의 실패 처리는 호출자가 정한다.
pub(in super::super) fn build_engine_and_plugins(
    boot: FirstBootEngine,
    gauges: crate::app::services::PluginGauges,
) -> anyhow::Result<(
    crate::runtime::engine::engine_session::EngineSession,
    plugin::PluginManager,
)> {
    // 엔진이 첫 셸을 만들기 전에 활성 플러그인의 상속 환경변수 제거 규칙을 반영한다.
    let mut mgr = prepare_plugin_manager(
        boot.factory.clone(),
        &boot.registries,
        gauges,
        boot.setup_finished,
    );
    // 검토(`check_startup_plugin_updates`)를 여는 부팅과 같은 조건이다. 검토가 끝나야 미룬 기동이 풀린다.
    let root = (!boot.setup_finished && crate::app::plugins::plugin_glue::os_approval::required())
        .then(plugin::plugin_root)
        .flatten();
    let config = &mgr.config;
    let (engine, held) = std::thread::scope(|scope| {
        let probe = root.as_deref().map(|root| {
            let compare = move || startup_update_targets(root, config);
            std::thread::Builder::new()
                .name("tasty-boot-plugin-probe".into())
                .spawn_scoped(scope, compare)
                .map_err(|error| {
                    tracing::error!(%error, "no plugin update probe thread; comparing later");
                    compare
                })
        });
        let engine = build_core_state_first_boot(boot);
        let held = match probe {
            None => Vec::new(),
            Some(Ok(thread)) => thread.join().unwrap_or_else(|_| {
                tracing::error!("plugin update probe panicked; starting the installed plugins");
                Vec::new()
            }),
            // 대상을 모른 채 넘어가면 옛 판이 먼저 뜬다. 엔진이 실패했으면 띄울 것이 없어 비교하지 않는다.
            Some(Err(compare)) if engine.is_ok() => compare(),
            Some(Err(_)) => Vec::new(),
        };
        (engine, held)
    });
    let engine = engine?;
    mgr.hold_for_startup_update(held);
    start_plugin_manager(&mut mgr);
    Ok((engine, mgr))
}

/// 시작할 때의 업데이트 검토가 바꿀 설치본. 검토가 정해질 때까지 띄우지 않는다.
fn startup_update_targets(
    root: &std::path::Path,
    config: &tasty_host_plugin::PluginsConfig,
) -> Vec<String> {
    let started = std::time::Instant::now();
    let targets = tasty_host_plugin::builtin::file_upgrade::startup_replace_targets(
        root,
        tasty_host_plugin::builtin::bundle_root().as_deref(),
        config,
    );
    tracing::info!(
        target: "tasty::boot",
        ms = started.elapsed().as_secs_f64() * 1000.0,
        held = targets.len(),
        "T3a2 plugin_update_probe (installed plugins vs bundle)"
    );
    targets
}

fn build_core_state_first_boot(
    boot: FirstBootEngine,
) -> anyhow::Result<crate::runtime::engine::engine_session::EngineSession> {
    let FirstBootEngine {
        setup_finished: _,
        memory_access,
        cols,
        rows,
        factory,
        proxy,
        runner_registry,
        layout_slot,
        registries,
        settings,
        #[cfg(debug_assertions)]
        input_simulation_enabled,
    } = boot;
    // 실행 owner 준비만 잰다. journal 선택·복원은 포함하지 않는다. scrollback GC는 창마다 하지 않고 부팅 때 전체 슬롯을 대상으로 한다.
    let t_engine = std::time::Instant::now();
    let waker: crate::terminal::Waker = factory.make_default_waker();
    let mut engine = crate::runtime::engine::engine_session::EngineSession::new_with_ids(
        crate::runtime::engine::engine_session::EngineSessionSpec {
            cols,
            rows,
            waker,
            shared_ids: None,
            layout_slot: Some(layout_slot),
            memory: memory_access,
            runner_registry,
        },
        settings,
        registries,
    )?;
    engine.runtime.waker_factory = Some(factory);
    engine.runtime.identify_worker = Some(Arc::new(crate::identify_worker::IdentifyWorker::new(
        engine.runtime.file_format.clone(),
        proxy,
    )));
    #[cfg(debug_assertions)]
    {
        engine.runtime.input_simulation_enabled = input_simulation_enabled;
    }
    tracing::info!(
        target: "tasty::boot",
        ms = t_engine.elapsed().as_secs_f64() * 1000.0,
        "T2.6 engine_init (EngineSession owner setup)"
    );
    Ok(engine)
}

/// 설치 목록까지만 준비하고 프로세스는 실행하지 않는다. 엔진이 첫 셸을 만들기 전에 불러
/// 활성 플러그인의 상속 환경변수 제거 규칙을 그 셸부터 적용한다.
fn prepare_plugin_manager(
    factory: crate::waker::SharedWakerFactory,
    registries: &crate::runtime::engine::registries::RuntimeRegistries,
    gauges: crate::app::services::PluginGauges,
    setup_finished: bool,
) -> plugin::PluginManager {
    let mut mgr = plugin::PluginManager::with_registries(
        factory,
        registries.file_format.clone(),
        registries.file_handler.clone(),
    );
    // 호스트와 같은 게이지를 써야 플러그인 대기 시간도 원래 요청의 pressure 기록에 연결된다.
    mgr.set_plugin_wait(gauges.plugin_wait);
    mgr.set_slow_requests(gauges.slow_requests);
    mgr.set_surface_registry(registries.surface_registry.clone());
    mgr.set_i18n_registrar(std::sync::Arc::new(crate::i18n::BinI18nRegistrar));
    mgr.set_hook_handler_registry(std::sync::Arc::new(
        crate::hook_handler::HostHookHandlerPort,
    ));
    mgr.set_completion_strategy_registry(std::sync::Arc::new(
        crate::completion_strategy::HostCompletionStrategyPort,
    ));
    let t3 = std::time::Instant::now();
    // 번들 갱신을 먼저 마쳐야 갱신된 매니페스트의 선언이 첫 셸에 적용된다.
    if !setup_finished {
        plugin::install_builtins_if_needed(&mut mgr);
    }
    // namespace 해석에 같은 공유 표를 넘긴다. 이후 refresh_packages가 이 표를 갱신한다.
    mgr.install_namespace_table_once();
    mgr.refresh_packages();
    mgr.recompute_extensions();
    mgr.publish_shared_tables();
    tracing::info!(
        target: "tasty::boot",
        ms = t3.elapsed().as_secs_f64() * 1000.0,
        "T3a plugin_discovery (install_builtins + refresh_packages)"
    );
    mgr
}

/// 준비한 매니저의 활성 플러그인 프로세스를 실행한다.
fn start_plugin_manager(mgr: &mut plugin::PluginManager) {
    let t3b = std::time::Instant::now();
    mgr.discover_and_start();
    tracing::info!(
        target: "tasty::boot",
        ms = t3b.elapsed().as_secs_f64() * 1000.0,
        "T3b plugin_spawn (discover_and_start)"
    );
}

/// 실패한 창 종류에 맞게 안내한다. 종료 확인 창의 실패는 별도로 종료를 계속한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowCreationTarget {
    NewWindow,
    Settings,
    SetupWizard,
    Plugins,
    Accounts,
    Network,
}

impl WindowCreationTarget {
    fn title_key(self) -> &'static str {
        match self {
            Self::NewWindow => "window_error.new_window.title",
            Self::Settings => "window_error.settings.title",
            Self::SetupWizard => "window_error.setup_wizard.title",
            Self::Plugins => "window_error.plugins.title",
            Self::Accounts => "window_error.accounts.title",
            Self::Network => "window_error.network.title",
        }
    }

    fn body_key(self) -> &'static str {
        match self {
            Self::NewWindow => "window_error.new_window.body",
            Self::Settings => "window_error.settings.body",
            Self::SetupWizard => "window_error.setup_wizard.body",
            Self::Plugins => "window_error.plugins.body",
            Self::Accounts => "window_error.accounts.body",
            Self::Network => "window_error.network.body",
        }
    }
}

impl App {
    /// 없는 engine·매니저만 초기화하며 새 engine은 기존 engine의 공용 상태를 공유한다.
    /// 새 engine은 `settings`로 시작한다. 같은 창의 GPU 생성과 같은 값을 넘긴다.
    pub(in super::super) fn ensure_engine_and_plugins(
        &mut self,
        (cols, rows): (usize, usize),
        settings: &crate::settings::Settings,
        display: Option<crate::runtime::journaling::layout_stream::DisplayId>,
    ) -> anyhow::Result<()> {
        let factory: crate::waker::SharedWakerFactory = self.terminal_waker();
        let layout_slot = display.is_none().then(|| self.claim_free_layout_slot());

        let prepared_plugins = self.plugin_manager.is_none().then(|| {
            prepare_plugin_manager(
                factory.clone(),
                &self.services.registries,
                self.services.plugin_gauges(),
                false,
            )
        });

        if self.engines.pending_id().is_none() {
            // 플러그인이 등록한 kind·파일 처리기와 ID 발급기를 창마다 새로 만들지 않는다.
            let shared = self.any_main_engine().map(|src| {
                (
                    src.runtime.identify_worker.clone(),
                    self.services.tasks.host_scope(),
                    src.runtime.counters.clone(),
                )
            });

            let engine = if let Some((identify_worker, task_scope, next_ids)) = shared {
                // 전체 슬롯 scrollback GC는 부팅 때만 실행한다. 여기서는 실행 owner만 준비하고 슬롯을 읽지 않는다.
                let t_engine = std::time::Instant::now();
                // 기본 workspace 생성부터 ID를 발급하므로 기존 발급기를 생성 전에 주입한다.
                let waker: crate::terminal::Waker = factory.make_default_waker();
                let mut engine = crate::runtime::engine::engine_session::EngineSession::for_window(
                    crate::runtime::engine::engine_session::EngineSessionSpec {
                        cols,
                        rows,
                        waker,
                        shared_ids: Some(next_ids),
                        layout_slot,
                        memory: self.services.memory_access().clone(),
                        runner_registry: Arc::clone(self.services.tasks.runner_registry()),
                    },
                    settings.clone(),
                    self.services.registries.clone(),
                    display,
                )?;
                engine.runtime.waker_factory = Some(factory.clone());
                engine.runtime.identify_worker = identify_worker;
                engine.task_scope = task_scope;
                #[cfg(debug_assertions)]
                {
                    engine.runtime.input_simulation_enabled = self.state.input_simulation_enabled;
                }
                tracing::info!(
                    target: "tasty::boot",
                    ms = t_engine.elapsed().as_secs_f64() * 1000.0,
                    "T2.6 engine_init (EngineSession owner setup)"
                );
                engine
            } else {
                build_core_state_first_boot(FirstBootEngine {
                    setup_finished: false,
                    cols,
                    rows,
                    factory: factory.clone(),
                    proxy: self.view.proxy.clone(),
                    memory_access: self.services.memory_access().clone(),
                    runner_registry: Arc::clone(self.services.tasks.runner_registry()),
                    layout_slot: layout_slot
                        .ok_or_else(|| anyhow::anyhow!("display needs a running engine"))?,
                    registries: self.services.registries.clone(),
                    settings: settings.clone(),
                    #[cfg(debug_assertions)]
                    input_simulation_enabled: self.state.input_simulation_enabled,
                })?
            };
            self.install_pending_engine(engine);
        }

        if let Some(mut mgr) = prepared_plugins {
            start_plugin_manager(&mut mgr);
            self.plugin_manager = Some(mgr);
        }
        Ok(())
    }

    pub(in super::super) fn assemble_app_state(
        &mut self,
        restored_idx_after_layout: Option<tasty_model::RestoredPresentation>,
    ) -> Result<crate::state::MainViewState, String> {
        let engine = self
            .engines
            .pending_mut()
            .ok_or("no pending engine is available to assemble the View")?;
        let mut state = self.services.window_state(&engine.read());
        if let Some(restored_idx) = restored_idx_after_layout {
            state
                .navigation
                .restore(&engine.workspaces(), &restored_idx);
        }
        if let Some(mgr) = self.plugin_manager.as_ref() {
            state
                .tool_registry
                .set_plugin_items(mgr.plugin_tool_items());
            state
                .tool_registry
                .set_surface_popups(mgr.plugin_surface_popup_ids());
            // 이후 목록 갱신을 기다리지 않고 첫 화면부터 플러그인 명령을 표시한다.
            state.dialogs.surface_menus = crate::view::main::menus::plugin_menu::catalog(mgr);
            state.palette_plugin_commands = mgr.plugin_palette_commands();
            state.tutorial.set_plugin_guides(
                &super::super::plugins::plugin_glue::palette_commands::tutorial_guides(mgr),
            );
        }
        Ok(state)
    }

    pub(in super::super) fn boot_required_plugin_kinds(&self) -> Vec<String> {
        self.engines.pending().map_or_else(Vec::new, |engine| {
            boot_plugin_kinds(&engine, self.plugin_manager.as_ref())
        })
    }

    pub(in super::super) fn boot_pump_step_plugins_registered(
        &mut self,
        needed: &[String],
    ) -> bool {
        let hello_pairs = self.pump_plugin_manager(std::time::Instant::now());
        self.finalize_plugin_hello(hello_pairs);
        let Some(engine) = self.engines.pending() else {
            return false;
        };
        needed
            .iter()
            .all(|k| engine.runtime.surface_registry.get_live(k).is_some())
    }

    /// 새 engine을 창에 배정하기 전 임시 관계로 둔다. 임시 engine은 하나뿐이다.
    pub(crate) fn install_pending_engine(
        &mut self,
        engine: crate::runtime::engine::engine_session::EngineSession,
    ) {
        if self.engines.insert_pending(engine).is_err() {
            tracing::error!("pending engine already present; dropping the new engine");
        }
    }

    /// 창 관계를 parked로 바꾸고 View 복원 자료만 남긴다. engine은 registry에 그대로 있다.
    pub(crate) fn park_main_window(
        &mut self,
        wid: winit::window::WindowId,
        main: Box<crate::view::main::MainView>,
    ) {
        if let Some(engine) = self.engines.window_engine_mut(wid) {
            engine.runtime.http_viewer_available = false;
        }
        let crate::view::main::MainView { mut state, .. } = *main;
        state.banners.retain_instances(|_| false);
        self.forget_remote_tool_secrets(&mut state);
        if self.engines_mut().park(wid, state).is_none() {
            tracing::error!("parking window {wid:?} without an engine relation");
        }
    }

    /// macOS 최소화와 GPU 오류: 플러그인 창을 닫고, 나머지 창을 모두 없애며 MainView 상태만 park한다. 모달 View는
    /// park하지 않고 버린다. 설정 마법사는 버리기 전에 취소한다.
    pub(crate) fn park_all_windows(&mut self) {
        // 플러그인 창은 복원하지 않으므로 park하지 않는다. 먼저 닫아야 등록·주인 관계가 남지 않고, 새 창이
        // 이어받을 parked engine에 플러그인 engine이 섞이지 않는다.
        self.close_plugin_windows_before_parking();
        // 버리는 계정 창의 페이지도 플러그인에 닫힘을 알린다.
        if let Some(pages) = self
            .accounts_view_mut()
            .map(|accounts| accounts.take_pages())
        {
            self.close_account_pages(pages);
        }
        self.cancel_setup_wizard();
        let drained: Vec<_> = self.view.views.drain().collect();
        for (wid, w) in drained {
            self.view.forget_closed_window(wid);
            if let Some(main_box) = crate::view::unbox_main(w) {
                self.park_main_window(wid, main_box);
            }
        }
        self.view.focused_view_id = None;
        self.view.take_active_modal();
    }

    /// 창 관계를 끊고 레이아웃 복원 설정에 따라 저장하거나 슬롯 파일을 지운 뒤 View, engine 순서로 버린다.
    pub(crate) fn retire_main_window(
        &mut self,
        wid: winit::window::WindowId,
        mut main: Box<crate::view::main::MainView>,
    ) {
        // 아래 세 갈래 모두 이 MainViewState를 버린다. 버리기 전에 그 창에 결속한 plugin 팝업과
        // 그 자식 파일 피커를 이 state에서 바로 닫는다.
        // 마지막 창은 park_main_window가 state를 보관하므로 여기로 오지 않고 결속도 남는다.
        self.close_retired_window_popups(&mut main.state);
        main.end_composition_event();
        // workflow workspace 의 engine 은 창을 닫아도 은퇴하지 않고 보관으로 돌아간다. 터미널과 task 가
        // 계속 돈다.
        if self
            .engines
            .of_window(wid)
            .and_then(|id| self.engines.get(id))
            .is_some_and(|engine| engine.persistence.is_workflow())
        {
            self.park_main_window(wid, main);
            return;
        }
        if let Some(id) = self.engines.of_window(wid)
            && let Some(session) = self.engines.session_mut(id)
        {
            // 창 상태에 쌓인 이벤트는 engine이 이어받는다. engine은 이 큐가 나간 뒤에 해제된다.
            session
                .runtime
                .pending_host_events
                .append(&mut main.state.pending_host_events);
            // 미룬 크기는 아래에서 engine을 바로 해제할 수 있으므로 지금 쌓는다.
            session
                .borrow_mut()
                .enqueue_waiting_surface_sizes(std::time::Instant::now());
            crate::app::attach::attach_activation::cancel_engine(
                &mut self.pending_server_attaches,
                id,
                &mut session.borrow_mut(),
                &self.stream_hub,
            );
        }
        if !self.journal.is_halted() {
            let retiring = self.engines.of_window(wid).and_then(|id| {
                let session = self.engines.session_mut(id)?;
                (if session.persistence.display.is_some() {
                    session.core_state.workspaces().is_empty()
                } else {
                    session.first_plugin_surface.is_some()
                        || !session.runtime.settings.general.restore_layout
                })
                .then(|| (id, session.journal_binding.clone()))
                .and_then(|(id, binding)| binding.map(|binding| (id, binding)))
            });
            if let Some((id, binding)) = retiring {
                // 슬롯을 다시 열지 않으므로 이 창이 가진 자식 관계(빈 부모 목록·다음 번호 포함)를 지운다.
                if let Some(session) = self.engines.session_mut(id) {
                    session.runtime.child_terminals.release_owned();
                }
                self.engines.begin_retiring_window(wid);
                self.journal.retire_engine(id, binding, true);
                drop(main);
                return;
            }
        }
        if !self.journal.is_halted()
            && let Some(id) = self.engines.of_window(wid)
            && let Some(engine) = self.engines.get(id)
            && (engine.persistence.display.is_some()
                || engine.runtime.settings.general.restore_layout)
        {
            self.engines
                .preserve_closed_view(wid, main.state.navigation.clone());
            drop(main);
            self.poll_preserved_window_closes();
            return;
        }
        // A halted publication cannot become a new restore checkpoint. Preserve all exact
        // physical/private owners in the registry until their release receipts are observed.
        let Some(id) = self.engines.begin_retiring_window(wid) else {
            tracing::error!("retiring window {wid:?} without an engine relation");
            return;
        };
        self.engines.mark_retiring_release(id);
        drop(main);
        self.poll_retiring_engine_owners();
    }

    /// 사용자 요청 창은 포커스를 옮기고, 에이전트 요청은 기존 포커스를 유지한다.
    pub(crate) fn register_window(
        &mut self,
        gpu: GpuState,
        mut state: crate::state::MainViewState,
        engine: crate::runtime::engine::engine_session::EngineId,
        window: Arc<Window>,
        origin: WindowRequestOrigin,
    ) {
        let window_id = window.id();
        if let Some(engine) = self.engines.get_mut(engine) {
            engine.runtime.http_viewer_available =
                crate::webview::http_viewer_available(window.as_ref());
            tracing::info!(
                available = engine.runtime.http_viewer_available,
                "remote HTTP viewer availability"
            );
        }
        if self
            .engines
            .get(engine)
            .is_some_and(|e| e.persistence.display.is_some())
        {
            state.display_window = true;
            state.modifier_hint.keys.display = true;
            state.bay_layout = Default::default();
            state.sidebar_visible = [false; 2];
            state.top_bar_visible = false;
            state.bottom_bar_visible = false;
        }
        // 보관하기 전의 창 목록은 쓰지 않는다. 다음 회차가 채운다.
        state.window_switch.roster = None;
        state.window_switch.number = self.restored_window_number(state.window_switch.number);
        state.move_slot = self.move_slot.clone();
        state.tutorial_history.client = self.tutorial_progress.client();
        let focus = state.window_focus.clone();
        let parked_view = state.webview_identity.clone();
        let main = window::main::MainView::new(
            gpu,
            state,
            window,
            self.view.proxy.clone(),
            self.view.display_owner.clone(),
        );
        // 모달이 열린 동안 만든 창도 native 편집 키를 막는다.
        main.webview_key_bridge
            .set_modal_open(self.view.is_modal_active());
        let role = crate::view::main::role::WindowRole::for_display(
            self.engines
                .get_mut(engine)
                .and_then(|e| e.persistence.display),
        );
        self.view
            .views
            .insert(window_id, Box::new(main).with_role(role));
        self.engines.attach_window(window_id, engine, focus);
        self.resume_view_requests(&parked_view, window_id);
        self.refresh_sub_targets();
        self.mark_program_focus(window_id, crate::app::display::relay::Origin::Reaction);
        self.view.focus_registered(window_id, origin);
        let scripts = self.autofire_scripts();
        if let Some(mgr) = self.plugin_manager.as_mut() {
            use tasty_plugin_protocol::EventScope;
            use tasty_plugin_protocol::events::payloads::{WindowCreated, WindowModality};
            let payload = WindowCreated {
                window_id: u64::from(window_id),
                kind: role.as_str().to_string(),
                modality: WindowModality::Modeless,
            };
            mgr.emit_host_event("window.created", &payload, EventScope::System);
            crate::hooks::lua::fire(
                crate::app::dispatch::lua_commands::lua_send!(self).as_ref(),
                crate::hooks::lua::AutofireCtx {
                    scripts: &scripts,
                    guard: &mut self.lua_autofire,
                    runs: &mut self.lua_runs,
                },
                "window.create.post",
                &payload,
            );
        }
    }

    pub(in super::super) fn focused_main_winit(&self) -> Option<Arc<Window>> {
        let id = self.view.focused_view_id?;
        let view = self.view.views.get(&id)?;
        view.as_main().map(|_| view.base().winit.clone())
    }

    /// 창 생성 결과를 IPC에 돌려준다. 창·GPU·engine 생성 실패는 새 창만 취소하고 사용자 요청이면 기존 창에 알린다.
    pub(crate) fn create_new_window(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        origin: WindowRequestOrigin,
    ) -> Result<winit::window::WindowId, String> {
        self.create_workspace_window(event_loop, origin, None, None)
    }

    pub(crate) fn create_workspace_window(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        origin: WindowRequestOrigin,
        display: Option<(
            crate::runtime::journaling::layout_stream::DisplayId,
            bool,
            Option<crate::runtime::engine::engine_session::EngineId>,
        )>,
        pop: Option<tasty_core::EntityId>,
    ) -> Result<winit::window::WindowId, String> {
        self.prepare_gpu_for_requested_window();
        self.create_window_for(event_loop, origin, display, pop, None)
    }

    /// GPU 오류로 닫은 창을 보관한 `engine`으로 다시 연다. 포커스는 가져가지 않으며, 실패해도 안내하지 않고 이유만
    /// 돌려준다.
    pub(in crate::app) fn open_parked_window(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        engine: crate::runtime::engine::engine_session::EngineId,
        display: Option<crate::runtime::journaling::layout_stream::DisplayId>,
    ) -> Result<winit::window::WindowId, String> {
        let display = display.map(|id| (id, true, Some(engine)));
        let origin = WindowRequestOrigin::Agent;
        self.create_window_for(event_loop, origin, display, None, Some(engine))
    }

    /// `reopen`이 있으면 보관한 그 engine의 창을 연다.
    fn create_window_for(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        origin: WindowRequestOrigin,
        display: Option<(
            crate::runtime::journaling::layout_stream::DisplayId,
            bool,
            Option<crate::runtime::engine::engine_session::EngineId>,
        )>,
        pop: Option<tasty_core::EntityId>,
        reopen: Option<crate::runtime::engine::engine_session::EngineId>,
    ) -> Result<winit::window::WindowId, String> {
        if self.shows_preboot_screen() {
            tracing::info!("new window refused: a screen before boot is up");
            return Err("Tasty has not finished starting".into());
        }
        if self.pending_window.is_some() {
            return Err("another window is waiting for its committed engine".into());
        }
        if self.workflow_engine.is_opening() {
            return Err("the workflow workspace is still being prepared".into());
        }

        let plugin = self.plugin_windows.creating.clone();
        let mut attrs = new_window_attributes(origin);
        if pop.is_some() {
            attrs.visible = false;
        }
        if let Some(request) = &plugin {
            attrs = request.attributes(attrs);
        }
        if let Some(evidence) = self.next_window_activation.take() {
            attrs = crate::boot::single_instance::with_activation_token(
                attrs,
                &evidence,
                crate::boot::single_instance::is_wayland(event_loop),
            );
        }

        let window = match self.with_native_resources(|_, _| event_loop.create_window(attrs)) {
            Ok(w) => Arc::new(w),
            Err(e) if reopen.is_some() => return Err(e.to_string()),
            Err(e) => {
                return Err(self.notify_window_creation_failed(
                    WindowCreationTarget::NewWindow,
                    origin,
                    "failed to create new window",
                    e,
                ));
            }
        };
        window.set_ime_allowed(true);

        // Windows 절전 복귀 통지를 받을 창을 남기도록 각 창에 훅을 설치한다.
        #[cfg(windows)]
        {
            let proxy = self.view.proxy.clone();
            crate::platform::power_windows::install_resume_hook(
                &window,
                Box::new(move || {
                    crate::shortcuts::send_app_event(&proxy, crate::AppEvent::SystemResumed);
                }),
            );
        }

        let (settings, invalid_theme_name) = self.new_window_settings();
        let gpu = match self.create_gpu_state(window.clone(), &settings.appearance) {
            Ok(g) => g,
            Err(e) if reopen.is_some() => return Err(e.to_string()),
            Err(e) => {
                return Err(self.notify_window_creation_failed(
                    WindowCreationTarget::NewWindow,
                    origin,
                    "failed to initialize GPU for new window",
                    e,
                ));
            }
        };
        // GPU를 만드는 동안 접수한 설정 변경은 이미 적용됐다. 앞서 읽은 사본으로 engine을 만들면 그 변경이 빠진다.
        let (settings, invalid_again) = self.new_window_settings();
        let invalid_theme_name = invalid_theme_name.or(invalid_again);

        let parked = match display {
            None if plugin.is_some() => None,
            None => match reopen {
                Some(engine) => Some(
                    self.engines
                        .unpark_engine(engine)
                        .ok_or("the engine is not parked")?,
                ),
                None => self.engines_mut().unpark_first_main(),
            },
            Some((_, _, Some(engine))) => Some(
                self.engines
                    .unpark_engine(engine)
                    .ok_or("display is not parked")?,
            ),
            Some(_) => None,
        };
        let (mut state, engine) = if let Some((engine, state)) = parked {
            tracing::info!(
                "restoring parked state, {} remaining",
                self.engines().parked_count()
            );
            (state, engine)
        } else {
            let layout = if display.is_some() {
                Default::default()
            } else {
                crate::adapters::ui::chrome::bay::boot_layout(&settings)
            };
            self.ensure_engine_and_plugins(
                boot_grid_size(&gpu, &layout),
                &settings,
                display.map(|(id, _, _)| id),
            )
            .map_err(|error| error.to_string())?;
            let engine = self
                .engines
                .pending_id()
                .ok_or("new pending engine is unavailable")?;
            let session = self
                .engines
                .session_mut(engine)
                .ok_or("pending engine is unavailable")?;
            use crate::runtime::journaling::journal_product::EngineSelection;
            let selection = if let Some(request) = plugin {
                session.first_plugin_surface = Some((request.decl.kind, request.params));
                EngineSelection::Slotless
            } else if let Some((id, resume, _)) = display {
                EngineSelection::Display { id, resume }
            } else {
                EngineSelection::Slot {
                    slot: session
                        .persistence
                        .slot
                        .ok_or("pending GUI engine has no layout slot")?,
                    resume: session.runtime.settings.general.restore_layout,
                }
            };
            if let Some(root) = pop {
                self.journal.admit_popout(engine, root);
            } else if let Err(error) = self.journal.begin_engine(session, selection) {
                if self.engines.begin_retiring_pending(engine) {
                    self.engines.mark_retiring_release(engine);
                }
                return Err(error);
            }
            let id = window.id();
            self.pending_window = Some(PendingWindow {
                pop_out: pop.is_some(),
                window,
                gpu: Some(gpu),
                engine,
                origin,
                invalid_theme_name,
                completion: None,
                plugin_deadline: None,
            });
            return Ok(id);
        };

        if let Some(invalid) = invalid_theme_name {
            crate::adapters::ui::notices::info_modal::show_info_modal(
                &mut state,
                build_theme_fallback_modal(&invalid),
            );
        }

        let window_id = window.id();
        // 등록 전에 사용자가 보던 창을 기억해 에이전트 창을 그 뒤에 표시한다.
        let behind = matches!(origin, WindowRequestOrigin::Agent)
            .then(|| (window.clone(), self.focused_main_winit()));
        self.register_window(gpu, state, engine, window, origin);
        self.note_window_reopened(engine);
        self.restore_parked_displays(engine);
        if let Some((window, anchor)) = behind {
            show_agent_window(&window, anchor.as_deref());
            self.pending_focus_hint_clear.insert(window_id);
        }
        self.apply_pending_external_activation(window_id);
        tracing::info!("created new window {window_id:?} ({origin:?})");
        Ok(window_id)
    }

    /// 새 창에 쓸 설정과, 테마를 찾지 못해 바꿨으면 그 테마 이름. 바꾼 값은 저장한다.
    fn new_window_settings(&mut self) -> (crate::settings::Settings, Option<String>) {
        let latest = self.services.latest_settings();
        let submitted = latest.is_some();
        let settings = settings_for_new_engine(latest, crate::settings::Settings::load);
        let (settings, invalid_theme_name, changed) =
            normalize_window_settings(settings, submitted);
        if changed {
            self.services
                .submit_settings_save(settings.clone(), None, None);
        }
        // 새 창이 설치하는 테마는 모든 창에 적용된다. 앞서 연 창의 설정에 없어진 테마를 남기면 그 창의 설정을 저장하거나
        // 적용할 때 화면과 다른 테마로 돌아간다.
        if invalid_theme_name.is_some() {
            for session in self.engines.all_sessions_mut() {
                crate::app::startup::first_run::wizard::copy_theme(
                    &settings.appearance,
                    &mut session.runtime.settings.appearance,
                );
            }
        }
        (settings, invalid_theme_name)
    }

    /// 사용자 요청 실패는 기존 MainView에 알리고, 에이전트 요청 실패는 반환 문자열로만 돌려준다.
    /// 안내할 창이 없으면 로그만 남긴다.
    pub(in super::super) fn notify_window_creation_failed(
        &mut self,
        target: WindowCreationTarget,
        origin: crate::app::event::WindowRequestOrigin,
        context: &str,
        err: impl std::fmt::Display,
    ) -> String {
        use crate::app::event::WindowRequestOrigin;

        tracing::error!("{context}: {err}");
        let body = crate::i18n::t_fmt(target.body_key(), &err.to_string());

        if matches!(origin, WindowRequestOrigin::Agent) {
            return body;
        }

        if let Some(view) = self.notice_window_mut() {
            let modal = crate::adapters::ui::notices::info_modal::InfoModal {
                review: None,
                title: crate::i18n::t(target.title_key()).to_string(),
                body: body.clone(),
                extra_buttons: Vec::new(),
                style: tasty_ui_widgets::InfoModalStyle::Plain,
            };
            crate::adapters::ui::notices::info_modal::show_info_modal(&mut view.state, modal);
        } else {
            tracing::error!(
                "no main window to surface the window-creation failure notice ({context})"
            );
        }
        body
    }
}

/// 새 창의 GPU와 engine이 함께 쓸 설정. 이번 실행에서 제출한 snapshot이 있으면 저장이 실패했거나
/// 아직 쓰이지 않았어도 그 값을 쓰고, 제출 이력이 없을 때만 파일을 읽는다.
fn settings_for_new_engine(
    latest: Option<&crate::settings::Settings>,
    load: impl FnOnce() -> crate::settings::Settings,
) -> crate::settings::Settings {
    latest.cloned().unwrap_or_else(load)
}

/// `submitted`는 `settings`가 이번 실행에서 제출한 값인지다. 파일에서 읽은 값이면 앱을 시작할 때처럼 정규화한 뒤 테마
/// 파일의 색을 병합한다.
fn normalize_window_settings(
    mut settings: crate::settings::Settings,
    submitted: bool,
) -> (crate::settings::Settings, Option<String>, bool) {
    let normalize_report = settings.normalize();
    let invalid_theme_name = if submitted {
        install_submitted_theme(&mut settings)
    } else {
        apply_cached_theme(&mut settings)
    };
    let changed = invalid_theme_name.is_some() || normalize_report.changed;
    (settings, invalid_theme_name, changed)
}

pub(in super::super) fn build_theme_fallback_modal(
    invalid_theme_name: &str,
) -> crate::adapters::ui::notices::info_modal::InfoModal {
    crate::adapters::ui::notices::info_modal::InfoModal {
        review: None,
        title: crate::i18n::t("theme_error.title").to_string(),
        body: crate::i18n::t_fmt("theme_error.body", invalid_theme_name),
        extra_buttons: Vec::new(),
        style: tasty_ui_widgets::InfoModalStyle::Plain,
    }
}

/// 사용자 요청은 새 창으로 옮기고 에이전트 요청은 기존 포커스를 유지한다.
/// 에이전트 요청도 기존 포커스가 None이면 새 창을 사용한다.
pub(crate) fn focus_after_register(
    current: Option<winit::window::WindowId>,
    registered: winit::window::WindowId,
    origin: WindowRequestOrigin,
) -> Option<winit::window::WindowId> {
    match origin {
        WindowRequestOrigin::User => Some(registered),
        WindowRequestOrigin::Agent => current.or(Some(registered)),
    }
}

/// 에이전트 창은 활성화하지 않고 숨겨 만든 뒤 등록 후 표시한다.
pub(crate) fn origin_window_attributes(
    attrs: winit::window::WindowAttributes,
    origin: WindowRequestOrigin,
) -> winit::window::WindowAttributes {
    match origin {
        WindowRequestOrigin::User => attrs.with_active(true),
        WindowRequestOrigin::Agent => attrs.with_active(false).with_visible(false),
    }
}

/// 에이전트 창을 사용자 창 뒤에 표시한다. 네이티브 호출 실패 시 경고하고 일반 표시로 대체한다.
fn show_agent_window(window: &Window, anchor: Option<&Window>) {
    if let Err(e) = crate::platform::window_stacking::show_behind(window, anchor) {
        tracing::warn!(
            "agent window: showing behind the user's window failed ({e}) — showing it the default way"
        );
        window.set_visible(true);
    }
    window.request_redraw();
}

fn new_window_attributes(origin: WindowRequestOrigin) -> winit::window::WindowAttributes {
    use winit::window::WindowAttributes;
    let title = if cfg!(debug_assertions) {
        "Tasty (Debug)"
    } else {
        "Tasty"
    };
    let mut attrs = WindowAttributes::default()
        .with_title(title)
        .with_inner_size(winit::dpi::LogicalSize::new(1280, 720))
        .with_min_inner_size(winit::dpi::LogicalSize::new(
            crate::adapters::ui::chrome::bay::MIN_WINDOW_SIZE.0,
            crate::adapters::ui::chrome::bay::MIN_WINDOW_SIZE.1,
        ));
    if let Some(icon) = crate::app_icon::winit_window_icon() {
        attrs = attrs.with_window_icon(Some(icon));
    }
    attrs = crate::platform::window_chrome::apply_csd_attributes(attrs);
    attrs = origin_window_attributes(attrs, origin);
    main_view_class(attrs)
}

/// Windows MainView 창은 전용 클래스 이름을 쓴다. 두 번째 프로세스가 이 이름으로 활성화 메시지를 보낼 창을 찾는다.
pub(crate) fn main_view_class(
    attrs: winit::window::WindowAttributes,
) -> winit::window::WindowAttributes {
    #[cfg(windows)]
    {
        use winit::platform::windows::WindowAttributesExtWindows;
        // WebView2 영역을 열기 전부터 부모 표면에 카드가 그려져 있어야 한다.
        // WS_CLIPCHILDREN이 있으면 그 부분에 한 프레임 동안 빈 배경이 보인다.
        attrs
            .with_clip_children(false)
            .with_class_name(crate::platform::single_instance_windows::MAIN_VIEW_CLASS)
    }
    #[cfg(not(windows))]
    {
        attrs
    }
}

#[cfg(test)]
#[path = "window_lifecycle/tests/new_engine_settings_tests.rs"]
mod new_engine_settings_tests;

#[cfg(test)]
#[path = "window_lifecycle/tests/register_focus_tests.rs"]
mod register_focus_tests;
#[cfg(test)]
#[path = "window_lifecycle/tests/theme_overrides_tests.rs"]
mod theme_overrides_tests;
// X11 EventLoop 도우미로 App 을 세우는 시험이라 Linux 에서만 컴파일한다.
#[cfg(all(test, target_os = "linux"))]
#[path = "window_lifecycle/tests/settings_conform_tests.rs"]
mod settings_conform_tests;
#[cfg(all(test, target_os = "linux"))]
#[path = "window_lifecycle/tests/unsaved_theme_tests.rs"]
mod unsaved_theme_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_task_runtime::{TaskScope, TaskService};

    #[test]
    fn every_window_scope_is_the_one_host_scope() {
        let memory: Arc<std::sync::Mutex<dyn tasty_memory::MemoryStorage>> = Arc::new(
            std::sync::Mutex::new(tasty_memory::MemoryStore::open_in_memory().expect("memory")),
        );
        let tasks = TaskService::new(
            tasty_memory::writer::MemoryAccess::inline(memory),
            Arc::new(std::sync::OnceLock::new()),
            Arc::new(crate::app::task_completion::AppCompletionResolver),
        );
        let first = TaskScope::new(Arc::clone(tasks.runner_registry()));

        let added = tasks.host_scope();

        assert!(Arc::ptr_eq(
            added.runner_registry(),
            tasks.runner_registry()
        ));
        assert!(Arc::ptr_eq(added.waker_hub(), first.waker_hub()));
        assert!(Arc::ptr_eq(added.event_queue(), first.event_queue()));
    }
}
