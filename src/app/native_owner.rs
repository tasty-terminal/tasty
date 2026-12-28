//! The native thread lends the canonical domain to a persistent worker while it presents an
//! owned frame. Wakes are coalesced independently of winit. No engine lock spans native work.
pub(super) mod ipc;
mod plugin;
mod terminal;
mod window_loop;

use super::engine_registry::SessionRoots;
use super::journal::JournalApplication;
use super::journal::window_inputs::JournalWindowInput;
use super::services::AppServices;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{JoinHandle, Thread};
use winit::window::WindowId;

/// 시험이 다음 화면 제출 중에 할 일. 바깥 호출은 domain을 넘기기 전에, 돌려준 것은 넘긴 동안 부른다.
#[cfg(test)]
pub(crate) type DuringPresent = Box<dyn FnOnce(&mut super::App) -> Box<dyn FnOnce()>>;

/// The object has exactly one owner, including during native presentation.
pub(crate) struct DomainField<T>(Option<Box<T>>);

impl<T> From<T> for DomainField<T> {
    fn from(value: T) -> Self {
        Self(Some(Box::new(value)))
    }
}
impl<T> Deref for DomainField<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0.as_deref().expect("domain is on the native thread")
    }
}
impl<T> DerefMut for DomainField<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.0
            .as_deref_mut()
            .expect("domain is on the native thread")
    }
}

#[derive(Default)]
pub(super) struct DomainWake {
    terminal: terminal::TerminalSignals,
    journal: AtomicBool,
    ipc: AtomicBool,
    published: AtomicBool,
    stopping: AtomicBool,
    worker: OnceLock<Thread>,
}
impl DomainWake {
    pub(super) fn journal_ready(&self) {
        self.journal.store(true, Ordering::Release);
        self.unpark();
    }
    pub(super) fn ipc_ready(&self) {
        self.ipc.store(true, Ordering::Release);
        self.unpark();
    }
    fn unpark(&self) {
        if let Some(thread) = self.worker.get() {
            thread.unpark();
        }
    }
}

struct Domain {
    startup: Option<super::startup::boot_machine::BootWork>,
    initial_published: bool,
    terminal: terminal::TerminalDelivery,
    journal: Box<JournalApplication>,
    services: Box<AppServices>,
    sessions: SessionRoots,
    plugins: Option<crate::plugin::PluginManager>,
    inputs: Vec<JournalWindowInput>,
    windows: Vec<WindowId>,
    main_count: usize,
    focus: Option<WindowId>,
    presentations: Vec<ipc::SessionPresentation>,
    resolution: Option<super::journal::commands::session_route::WindowResolution>,
    server: Option<Box<dyn crate::ports::ipc_server::IpcServerPort>>,
    waiting: Option<(
        crate::ipc::server::IpcCommand,
        crate::ipc::handler::pipeline::gate::GateProgress,
    )>,
    gates: super::requests_in::request_gate::GateQueue,
    blocked: bool,
    plugin_calls_resumed: bool,
    tool_registry_dirty: bool,
    window_declarations: super::plugins::plugin_windows::Declarations,
    accepted: plugin::AcceptedChanges,
    window_calls: ipc::WindowCalls,
    effects: Vec<(
        crate::runtime::engine::engine_session::EngineId,
        crate::ipc::request_scope::RequestOutputs,
    )>,
}

impl Domain {
    fn advance_startup(&mut self) -> bool {
        let Some(work) = self.startup.as_mut() else {
            return true;
        };
        work.advance(
            &mut self.sessions,
            &mut self.journal,
            &mut self.services,
            &mut self.plugins,
            &mut self.server,
        );
        if !work.ready {
            return false;
        }
        if !self.initial_published {
            let initial = self
                .sessions
                .initial_session()
                .expect("committed initial engine");
            self.presentations.push(ipc::SessionPresentation {
                links: Default::default(),
                engine: initial.id,
                window: None,
                reports_focus: false,
                draft_selected: false,
                input: crate::ipc::request_scope::RequestPresentation::initial(
                    &initial.core_state,
                    work.progress.restored_idx.as_ref(),
                ),
            });
            self.sessions.publish_initial();
            self.initial_published = true;
        }
        true
    }

    fn deadline(&self) -> Option<std::time::Instant> {
        let observing = !self.journal.pauses_observation();
        // Not `observing`: after a halt a queued request still waits for its record, then is refused.
        let gate = (!self.journal.holds_requests()
            && !self.blocked
            && (self.waiting.is_some() || self.can_advance_gate()))
        .then(|| std::time::Instant::now() + std::time::Duration::from_millis(10));
        // A halt leaves the waiting submits unsent, so their deadline would stay in the past.
        let input = (observing && !self.journal.is_halted())
            .then(|| {
                self.sessions
                    .ordered()
                    .filter_map(|session| session.runtime.input_submit_deadline())
                    .min()
            })
            .flatten();
        super::ticks::timers::min_deadline(
            self.journal.cleanup_poll_deadline(),
            super::ticks::timers::min_deadline(
                observing.then(|| self.window_calls.deadline()).flatten(),
                super::ticks::timers::min_deadline(gate, input),
            ),
        )
    }

    fn poll_journal(&mut self, published: &AtomicBool) {
        if let Err(error) =
            self.journal
                .poll_sessions(&mut self.sessions, &self.inputs, self.plugins.as_mut())
        {
            if self.journal.first_halt_report() {
                tracing::error!("journal publication halted during presentation: {error}");
            }
            // The halted window loop no longer visits the accepted commands, so the errors of the
            // accepted plugin calls leave here, like those of external callers.
            self.journal.deliver_plugin_replies(self.plugins.as_mut());
            return;
        }
        if !self.journal.pauses_observation() && !self.journal.is_halted() {
            self.journal.finish_session_inputs(
                &mut self.sessions,
                &mut self.services,
                self.plugins.as_mut(),
                |id| {
                    self.presentations
                        .iter()
                        .find(|p| p.engine == id)
                        .map(|p| p.input.clone())
                },
                &mut self.effects,
            );
        }
        if published.load(Ordering::Acquire)
            && self.resolution.is_none()
            && !self.journal.pauses_observation()
            && !self.journal.is_halted()
        {
            for (ticket, request) in self.journal.requests_needing_resolution() {
                if !published.load(Ordering::Acquire) {
                    break;
                }
                // Mirror forwards and window defaults resume at the same ticket on return to the
                // window. They remain pending until their actual continuation runs.
                if let Some(continuation) = self.journal.advance_on_sessions(
                    ticket,
                    &request,
                    &mut self.sessions,
                    &self.services,
                    self.windows.iter().copied(),
                    self.main_count,
                    self.focus,
                ) {
                    if let super::journal::commands::session_route::Continuation::Defaults(id) =
                        continuation
                    {
                        let focus = self
                            .presentations
                            .iter()
                            .find(|view| view.engine == id)
                            .and_then(|view| {
                                self.sessions.get(id).map(|session| {
                                    view.input
                                        .journal_targets(&session.core_state, view.draft_selected)
                                })
                            });
                        self.journal.resolve_with_defaults(
                            ticket,
                            &request,
                            id,
                            &mut self.sessions,
                            &self.services,
                            self.windows.iter().copied(),
                            focus,
                        );
                        continue;
                    }
                    self.resolution =
                        Some(super::journal::commands::session_route::WindowResolution {
                            ticket,
                            request,
                            continuation,
                        });
                    break;
                }
            }
        }
    }
}

pub(super) struct NativeOwner {
    terminal: terminal::TerminalDelivery,
    pub(super) wake: Arc<DomainWake>,
    domain: Arc<Mutex<Option<Domain>>>,
    thread: Option<JoinHandle<()>>,
}

impl NativeOwner {
    pub(super) fn start() -> std::io::Result<Self> {
        let wake = Arc::new(DomainWake::default());
        let domain = Arc::new(Mutex::new(None::<Domain>));
        let work = Arc::clone(&domain);
        let signals = Arc::clone(&wake);
        let thread = std::thread::Builder::new()
            .name("tasty-session-owner".into())
            .spawn(move || {
                tasty_utils::loop_thread::mark();
                let mut deadline: Option<std::time::Instant> = None;
                loop {
                    if let Some(at) = deadline {
                        std::thread::park_timeout(
                            at.saturating_duration_since(std::time::Instant::now()),
                        );
                    } else {
                        std::thread::park();
                    }
                    if signals.stopping.load(Ordering::Acquire) {
                        break;
                    }
                    let due = deadline
                        .take()
                        .is_some_and(|at| at <= std::time::Instant::now());
                    if !signals.published.load(Ordering::Acquire) {
                        continue;
                    }
                    let mut slot = work.lock().expect("session worker");
                    if let Some(domain) = slot.as_mut()
                        && signals.published.load(Ordering::Acquire)
                    {
                        if !domain.advance_startup() {
                            deadline = domain.startup.as_ref().and_then(|work| {
                                work.error.is_none().then(|| {
                                    std::time::Instant::now()
                                        + super::startup::boot_machine::BOOT_FRAME_INTERVAL
                                })
                            });
                            continue;
                        }
                        let journal = signals.journal.swap(false, Ordering::AcqRel);
                        if journal || due {
                            domain.poll_journal(&signals.published);
                        }
                        if signals.published.load(Ordering::Acquire)
                            && due
                            && !domain.journal.pauses_observation()
                            && !domain.journal.is_halted()
                        {
                            for session in domain.sessions.ordered_mut() {
                                if !signals.published.load(Ordering::Acquire) {
                                    break;
                                }
                                if session.runtime.input_submit_deadline().is_some() {
                                    session.borrow_mut().poll_input_submissions();
                                }
                            }
                        }
                        if signals.published.load(Ordering::Acquire)
                            && (signals.ipc.swap(false, Ordering::AcqRel) || journal || due)
                            && domain.poll_ipc(&signals.published)
                        {
                            signals.ipc_ready();
                        }
                        if signals.published.load(Ordering::Acquire) {
                            domain.poll_terminal(&signals);
                        }
                        deadline = domain.deadline();
                    }
                }
            })?;
        wake.worker
            .set(thread.thread().clone())
            .expect("new worker");
        Ok(Self {
            terminal: Default::default(),
            wake,
            domain,
            thread: Some(thread),
        })
    }
}

impl Drop for NativeOwner {
    fn drop(&mut self) {
        self.wake.stopping.store(true, Ordering::Release);
        self.wake.unpark();
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("session worker panicked");
        }
    }
}

impl super::App {
    /// native owner가 요청 대상 창을 고를 때 쓰는 값: 창 순서, 작업 공간 창 수(메인·디스플레이 전부), 포커스 창.
    /// 대상 없는 요청은 작업 공간 창이 둘 이상이면 거절된다.
    pub(super) fn native_window_targets(&self) -> (Vec<WindowId>, usize, Option<WindowId>) {
        let windows = self.view.views.keys().copied().collect();
        (
            windows,
            self.workspace_window_count(),
            self.view.focused_view_id,
        )
    }

    /// Moves the app's state into a domain. The session thread does not see it until it is published.
    fn lend_domain(&mut self) -> Domain {
        self.capture_published_input_targets();
        let inputs = self.journal_window_inputs();
        let presentations = self.capture_session_presentations();
        let (windows, main_count, focus) = self.native_window_targets();
        let owner = &mut self.native_owner;
        Domain {
            startup: self.state.boot.take(),
            initial_published: false,
            terminal: std::mem::take(&mut owner.terminal),
            journal: self.journal.0.take().expect("native journal"),
            services: self.services.0.take().expect("native services"),
            sessions: std::mem::take(&mut self.engines.sessions),
            plugins: self.plugin_manager.take(),
            inputs,
            windows,
            main_count,
            focus,
            presentations,
            resolution: None,
            server: self.hub.ipc_server.take(),
            waiting: None,
            gates: std::mem::take(&mut self.gate_queue),
            blocked: false,
            plugin_calls_resumed: false,
            tool_registry_dirty: false,
            window_declarations: std::mem::take(&mut self.plugin_windows.declarations),
            accepted: Vec::new(),
            window_calls: std::mem::take(&mut self.native_calls),
            effects: Vec::new(),
        }
    }

    fn publish_domain(&mut self) {
        let domain = self.lend_domain();
        let owner = &self.native_owner;
        *owner.domain.lock().expect("session worker") = Some(domain);
        owner.wake.published.store(true, Ordering::Release);
        // Always provide a park token. A concurrent signal can otherwise see the old
        // publication at the same time as the publisher reads the old signal.
        owner.wake.unpark();
    }

    /// The session thread's next wake with the current queues. The domain is not published, so the
    /// session thread cannot serve those queues before they are measured.
    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::app) fn session_deadline_for_test(&mut self) -> Option<std::time::Instant> {
        let domain = self.lend_domain();
        let deadline = domain.deadline();
        self.restore_domain(domain);
        deadline
    }

    fn reclaim_domain(&mut self) {
        let owner = &self.native_owner;
        owner.wake.published.store(false, Ordering::Release);
        let domain = owner
            .domain
            .lock()
            .expect("session worker")
            .take()
            .expect("published session");
        self.restore_domain(domain);
    }

    fn restore_domain(&mut self, mut domain: Domain) {
        if domain.initial_published {
            domain.sessions.reclaim_initial();
            domain
                .startup
                .as_mut()
                .expect("initial bootstrap")
                .effects
                .append(&mut domain.effects);
        }
        self.state.boot = domain.startup;
        self.native_owner.terminal = domain.terminal;
        self.engines.sessions = domain.sessions;
        self.plugin_manager = domain.plugins;
        self.services.0 = Some(domain.services);
        self.journal.0 = Some(domain.journal);
        self.hub.ipc_server = domain.server;
        if let Some(resolution) = domain.resolution {
            self.window_resolutions.push(resolution);
            crate::shortcuts::send_app_event(&self.view.proxy, crate::AppEvent::JournalReady);
        }
        self.gate_queue = domain.gates;
        self.plugin_windows.declarations = domain.window_declarations;
        self.receive_domain_results(domain.waiting, domain.window_calls, domain.effects);
        self.plugin_calls_resumed |= domain.plugin_calls_resumed;
        if domain.tool_registry_dirty {
            self.refresh_tool_registry();
        }
        // The caller has not looked at the domain yet, so no window event or request can run
        // before an already acknowledged change.
        for (engine, accepted) in domain.accepted {
            self.apply_accepted_change(engine, accepted);
        }
    }

    pub(super) fn present_owned_frame(
        &mut self,
        window: WindowId,
        frame: crate::gpu::PreparedFrame,
    ) -> bool {
        let mut frame = Some(frame);
        #[cfg(test)]
        let during = self.during_present.take().map(|before| before(self));
        let shown = self.with_native_view(window, |main| {
            #[cfg(test)]
            if let Some(during) = during {
                during();
            }
            frame
                .take()
                .is_some_and(|frame| main.submit_gpu_frame(frame))
        });
        // 준비한 뒤 창이 사라졌다.
        if let Some(frame) = frame {
            frame.discard();
        }
        shown.unwrap_or(false)
    }

    pub(super) fn with_native_view<R>(
        &mut self,
        window: WindowId,
        action: impl FnOnce(&mut crate::view::MainView) -> R,
    ) -> Option<R> {
        self.with_native_resources(|views, _| {
            views
                .views
                .get_mut(&window)
                .and_then(|v| v.as_main_mut())
                .map(action)
        })
    }

    pub(in crate::app) fn with_native_resources<R>(
        &mut self,
        action: impl FnOnce(&mut super::ViewRegistry, &mut crate::gpu::shared_device::SharedGpu) -> R,
    ) -> R {
        self.publish_domain();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            action(&mut self.view, &mut self.shared_gpu)
        }));
        self.reclaim_domain();
        match result {
            Ok(shown) => shown,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }
}
