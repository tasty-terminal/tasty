//! Transferable first-session work. The window drives the same state machine between
//! callbacks that the session thread drives during device initialization and native paint.
use super::{BootPhase, BootProgress, BootTransport, boot_engine_error_info, session::SessionBoot};
use crate::app::command::CoreEvent;
use crate::app::engine_registry::SessionRoots;
use crate::app::services::AppServices;
use crate::app::startup::window_lifecycle::FirstBootEngine;
use crate::app::{journal::JournalApplication, settings::settings_change};
use crate::ipc::request_scope::RequestOutputs;
use crate::runtime::engine::engine_session::{EngineId, EngineSession};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

type Built = anyhow::Result<(EngineSession, crate::plugin::PluginManager)>;

pub(crate) struct BootWork {
    pub(in crate::app) progress: BootProgress,
    spec: FirstBootEngine,
    waiting: Option<settings_change::SettingsWait>,
    pub(super) builder: Option<Receiver<Built>>,
    transport: Option<(BootTransport, crate::hub::Hub)>,
    pub(in crate::app) ready: bool,
    pub(in crate::app) error: Option<crate::gpu::BootErrorInfo>,
    pub(in crate::app) events: Vec<CoreEvent>,
    pub(in crate::app) effects: Vec<(EngineId, RequestOutputs)>,
}

impl BootWork {
    pub(super) fn new(
        progress: BootProgress,
        spec: FirstBootEngine,
        waiting: settings_change::SettingsWait,
        transport: BootTransport,
        hub: crate::hub::Hub,
    ) -> Self {
        Self {
            progress,
            spec,
            waiting: Some(waiting),
            builder: None,
            transport: Some((transport, hub)),
            ready: false,
            error: None,
            events: Vec::new(),
            effects: Vec::new(),
        }
    }
    pub(super) fn grid(&mut self, grid: (usize, usize)) {
        (self.spec.cols, self.spec.rows) = grid;
    }
    /// 부팅 엔진이 받을 그리드(cols, rows).
    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::app) fn boot_grid(&self) -> (usize, usize) {
        (self.spec.cols, self.spec.rows)
    }
    pub(in crate::app) fn advance(
        &mut self,
        sessions: &mut SessionRoots,
        journal: &mut JournalApplication,
        services: &mut AppServices,
        plugins: &mut Option<crate::plugin::PluginManager>,
        server: &mut Option<Box<dyn crate::ports::ipc_server::IpcServerPort>>,
    ) {
        if self.ready || self.error.is_some() {
            return;
        }
        if sessions.initial_session().is_none() {
            if let Some(waiting) = self.waiting.as_mut() {
                services.poll_file_writer();
                // No user or plugin requests are admitted during this first settings save.
                for settled in services.take_settled_settings() {
                    if let Some(done) = settled.reply.done {
                        done.finish(settings_change::SettingsOutcome::Applied {
                            changed: true,
                            saved: settled.saved,
                            settings: settled.reply.settings,
                        });
                    }
                }
                match waiting.poll() {
                    settings_change::SettingsPoll::Pending => return,
                    settings_change::SettingsPoll::Dropped => {
                        tracing::warn!("boot settings save ended without a result")
                    }
                    settings_change::SettingsPoll::Ready(_) => {}
                }
                self.waiting = None;
                self.spec
                    .registries
                    .child_terminals
                    .prepare(!self.spec.settings.general.restore_layout);
                let spec = self.spec.clone();
                let gauges = services.plugin_gauges();
                let (tx, rx) = std::sync::mpsc::channel();
                self.builder = Some(rx);
                if let Err(error) = std::thread::Builder::new()
                    .name("tasty-boot-engine".into())
                    .spawn(move || {
                        spec.registries.child_terminals.wait_bootstrap();
                        #[cfg(debug_assertions)]
                        if let Some(ms) = std::env::var("TASTY_DEBUG_BOOT_ENGINE_DELAY_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
                            tracing::warn!(target:"tasty::boot", ms, "debug delay before building initial engine");
                            tasty_utils::time::sleep(std::time::Duration::from_millis(ms.min(60_000)));
                        }
                        crate::boot::single_instance::instance_file::refresh_started();
                        let built =
                            crate::app::startup::window_lifecycle::build_engine_and_plugins(spec, gauges);
                        if tx.send(built).is_err() {
                            tracing::debug!("boot engine receiver closed");
                        }
                    })
                {
                    tracing::error!("boot engine worker spawn failed: {error}");
                }
                self.progress.phase = BootPhase::WaitingEngine {
                    started: Instant::now(),
                    frames: 0,
                };
                return;
            }
            if let BootPhase::WaitingEngine { frames, .. } = &mut self.progress.phase {
                *frames += 1;
            }
            let result = match self
                .builder
                .as_ref()
                .expect("waiting for boot engine")
                .try_recv()
            {
                Ok(built) => built,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    if !self.spec.registries.child_terminals.ready() {
                        return;
                    }
                    tracing::error!("boot engine worker disconnected; using synchronous fallback");
                    crate::app::startup::window_lifecycle::build_engine_and_plugins(
                        self.spec.clone(),
                        services.plugin_gauges(),
                    )
                }
            };
            self.builder.take();
            let (engine, manager) = match result {
                Ok(pair) => pair,
                Err(error) => {
                    self.error = Some(boot_engine_error_info(&error));
                    return;
                }
            };
            if let BootPhase::WaitingEngine { started, frames } = &self.progress.phase {
                tracing::info!(target:"tasty::boot", ms=started.elapsed().as_secs_f64()*1000., frames, "T2.7 engine_wait");
            }
            sessions.insert_initial(engine);
            *plugins = Some(manager);
        }
        // 부팅 pump 의 hello 등록보다 먼저, 그 밖에서 띄운 기동(부팅 기동)의 저장값을 맞춘다.
        crate::app::plugins::plugin_settings_conform::conform_boot_session(
            plugins.as_mut(),
            sessions.initial_session(),
            services,
        );
        let mut boot = SessionBoot {
            journal,
            session: sessions.initial_session().expect("pending first engine"),
            plugins: plugins.as_mut(),
            services,
        };
        // Building the resource owner opens no PTY. The journal materializes the first
        // terminal below, using the latest geometry observed while the builder was running.
        boot.session.runtime.default_cols = self.spec.cols;
        boot.session.runtime.default_rows = self.spec.rows;
        // 부팅 pump 후반에서 다시 띄운 기동은 그 pump 의 hello 등록 전에 `SessionBoot::pump_plugins` 가 맞춘다.
        let polled = boot.poll(&mut self.progress, &mut self.events);
        match polled {
            Err(error) => {
                self.error = Some(error);
            }
            Ok(false) => {}
            Ok(true) => {
                #[cfg(debug_assertions)]
                if let Some(error) = crate::boot::debug_boot_fault::take(
                    crate::boot::debug_boot_fault::Stage::Assemble,
                ) {
                    self.error = Some(crate::boot::app_error_info(&error));
                    return;
                }
                let session = sessions.initial_session().expect("committed first engine");
                let mut engine = session.borrow_mut();
                if let Some(error) = self.progress.db_init_error.as_ref() {
                    crate::app::notices::storage_notice::report_state_db_unavailable(
                        &mut engine,
                        error,
                    );
                }
                crate::app::notices::storage_notice::report_memory_fallback(
                    &mut engine,
                    services.memory_init_fallback(),
                );
                crate::app::settings::task_report::apply(services, &engine.runtime.settings);
                crate::app::settings::budget_settings::apply_at_boot(
                    services,
                    &engine.runtime.settings,
                    engine.core,
                );
                crate::app::settings::anomaly_settings::apply(services, &engine.runtime.settings);
                services.tasks.purge_stale_agent_state_on_boot(
                    engine.task_scope,
                    &engine
                        .workspaces()
                        .into_iter()
                        .map(|w| w.id)
                        .collect::<Vec<_>>(),
                );
                services.workflows.start(&services.tasks);
                crate::app::attach::attach_heartbeat::apply(services, &self.progress.settings);
                // 자기 마스터를 거부하는 설정이면 앞서 맡은 실행을 잇지 않으므로 설정을 먼저 옮긴다.
                crate::network_nodes::apply(services, &self.progress.settings);
                crate::app::services::workflows::restart::start(services);
                if let Some((launch, mut hub)) = self.transport.take() {
                    engine.remote.set_notifier(launch.stream_ctx.hub.clone());
                    launch.start(&mut hub, services);
                    *server = hub.ipc_server.take();
                }
                self.ready = true;
            }
        }
    }
}

// X11 EventLoop 도우미로 App 을 세우는 시험이라 Linux 에서만 컴파일한다.
#[cfg(all(test, target_os = "linux"))]
#[path = "work/tests/settings_conform_tests.rs"]
mod settings_conform_tests;
