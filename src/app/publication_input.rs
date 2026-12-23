//! Transient event-loop inputs held while authorized resources and their final facts are published.
//! Raw input is never journalled. A resumed event must still address the same View and resource.
use crate::AppEvent;
use std::collections::VecDeque;

const MAX_EVENTS: usize = 256;
const MAX_BYTES: usize = tasty_ipc::admission::QUEUED_BYTES_LIMIT;

pub(crate) enum DeferredEvent {
    App(AppEvent),
    #[cfg(feature = "gui")]
    Window {
        window: winit::window::WindowId,
        event: winit::event::WindowEvent,
        target: Option<InputTarget>,
    },
}

#[cfg(feature = "gui")]
#[derive(Clone)]
pub(crate) struct InputTarget {
    engine: crate::runtime::engine::engine_session::EngineId,
    surface: Option<u32>,
    resource: Option<tasty_terminal::ResourceGeneration>,
    remote: Option<crate::plugin_bridge::host_cmd::SurfaceBinding>,
    revision: Option<u64>,
    activation: Option<u64>,
    host_focus: Option<(Option<tasty_model::popup_kind::PopupId>, Option<egui::Id>)>,
}

#[cfg(feature = "gui")]
impl InputTarget {
    fn same_target(&self, other: &Self) -> bool {
        self.engine == other.engine
            && self.surface == other.surface
            && self.resource == other.resource
            && match (&self.remote, &other.remote) {
                (Some(a), Some(b)) => a.same_instance(b),
                (None, None) => true,
                _ => false,
            }
            && self.revision == other.revision
            && self.activation == other.activation
            && self.host_focus == other.host_focus
    }
}

#[derive(Default)]
pub(crate) struct PublicationInputs {
    events: VecDeque<(DeferredEvent, usize)>,
    bytes: usize,
    pub rejected: usize,
    #[cfg(feature = "gui")]
    targets: std::collections::HashMap<winit::window::WindowId, InputTarget>,
    #[cfg(feature = "gui")]
    rejected_windows: std::collections::HashSet<winit::window::WindowId>,
    #[cfg(feature = "gui")]
    reset_all_gestures: bool,
    #[cfg(feature = "gui")]
    missed_terminal_wake: bool,
    #[cfg(feature = "gui")]
    pause: super::publication_pause::PauseLog,
    /// 보류했던 창 사건을 다시 넘기는 중이다. 버튼이 이미 떨어졌을 수 있어 그 사건으로 OS 창 이동·리사이즈를
    /// 시작하지 않게 한다(Linux 설정창).
    #[cfg(all(feature = "gui", target_os = "linux"))]
    pub replaying: bool,
}

impl PublicationInputs {
    pub fn push(&mut self, event: DeferredEvent) -> Result<(), DeferredEvent> {
        #[cfg(not(feature = "gui"))]
        let event = match event {
            DeferredEvent::App(AppEvent::TerminalOutput(_)) => {
                DeferredEvent::App(AppEvent::TerminalOutput(None))
            }
            event => event,
        };
        #[cfg(feature = "gui")]
        {
            // winit on X11 sends one raw axis event per axis with every pointer motion. Tasty and
            // egui-winit ignore them, so they must not take the slots of real input.
            if event.is_axis_motion() {
                return Ok(());
            }
            if let Some((last, _)) = self.events.back_mut()
                && last.absorb_motion(&event)
            {
                return Ok(());
            }
        }
        // Other than adjacent pointer motion, only wake hints can merge. Never reorder input
        // around a repaint.
        let wake = event.wake_key();
        if let Some(key) = wake
            && let Some((queued, _)) = self
                .events
                .iter_mut()
                .find(|(old, _)| old.wake_key() == Some(key))
        {
            queued.merge_wake(&event);
            return Ok(());
        }
        let weight = weight(&event);
        if self.events.len() >= MAX_EVENTS || self.bytes.saturating_add(weight) > MAX_BYTES {
            // Internal wake hints are logged on overflow, but no user input was lost.
            if wake.is_some() {
                return Err(event);
            }
            self.rejected = self.rejected.saturating_add(1);
            #[cfg(feature = "gui")]
            if let DeferredEvent::Window { window, .. } = &event {
                if self.rejected_windows.len() < MAX_EVENTS {
                    self.rejected_windows.insert(*window);
                } else {
                    self.reset_all_gestures = true;
                }
            }
            return Err(event);
        }
        self.bytes += weight;
        self.events.push_back((event, weight));
        Ok(())
    }
    pub fn pop(&mut self) -> Option<DeferredEvent> {
        let (event, weight) = self.events.pop_front()?;
        self.bytes -= weight;
        Some(event)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WakeKey {
    Global(u8),
    #[cfg(feature = "gui")]
    Repaint(winit::window::WindowId),
    #[cfg(feature = "gui")]
    TimedRepaint(winit::window::WindowId),
    #[cfg(feature = "gui")]
    Redraw(winit::window::WindowId),
}

#[cfg(feature = "gui")]
impl DeferredEvent {
    fn is_axis_motion(&self) -> bool {
        matches!(
            self,
            Self::Window {
                event: winit::event::WindowEvent::AxisMotion { .. },
                ..
            }
        )
    }

    /// Takes over the position of a motion that directly follows this one. A press, key or wake in
    /// between keeps both, so each still runs with the pointer where it was.
    fn absorb_motion(&mut self, next: &Self) -> bool {
        use winit::event::WindowEvent::CursorMoved;
        let (
            Self::Window {
                window,
                event:
                    CursorMoved {
                        device_id,
                        position,
                    },
                target,
            },
            Self::Window {
                window: next_window,
                event:
                    CursorMoved {
                        device_id: next_device,
                        position: next_position,
                    },
                target: next_target,
            },
        ) = (self, next)
        else {
            return false;
        };
        let same_target = match (target, next_target) {
            (Some(a), Some(b)) => a.same_target(b),
            (None, None) => true,
            _ => false,
        };
        if window != next_window || device_id != next_device || !same_target {
            return false;
        }
        *position = *next_position;
        true
    }

    /// Names the event class for the pause log. Input content is never logged.
    fn kind(&self) -> &'static str {
        use winit::event::WindowEvent as E;
        match self {
            Self::App(_) if self.wake_key().is_some() => "wake",
            Self::App(_) => "app",
            Self::Window { event, .. } => match event {
                E::CursorMoved { .. } => "pointer motion",
                E::MouseInput { .. } => "pointer button",
                E::MouseWheel { .. } => "wheel",
                E::KeyboardInput { .. } | E::ModifiersChanged(_) => "key",
                E::Ime(_) => "ime",
                E::RedrawRequested => "wake",
                _ => "window",
            },
        }
    }
}

/// Variant name of a window event for logs. Key and IME events carry typed text, so only the name is
/// taken from their debug output.
#[cfg(feature = "gui")]
pub(crate) fn window_event_name(event: &winit::event::WindowEvent) -> String {
    let mut name = format!("{event:?}");
    let end = name.find(|c: char| !c.is_ascii_alphanumeric());
    name.truncate(end.unwrap_or(name.len()));
    name
}

impl DeferredEvent {
    fn merge_wake(&mut self, _other: &Self) {
        #[cfg(feature = "gui")]
        if let (
            Self::App(AppEvent::EguiRepaintAfter { at: deadline, .. }),
            Self::App(AppEvent::EguiRepaintAfter { at, .. }),
        ) = (self, _other)
        {
            *deadline = (*deadline).min(*at);
        }
    }

    fn wake_key(&self) -> Option<WakeKey> {
        match self {
            #[cfg(feature = "gui")]
            Self::App(AppEvent::EguiRepaint { window_id }) => Some(WakeKey::Repaint(*window_id)),
            #[cfg(feature = "gui")]
            Self::App(AppEvent::EguiRepaintAfter { window_id, .. }) => {
                Some(WakeKey::TimedRepaint(*window_id))
            }
            #[cfg(feature = "gui")]
            Self::Window {
                window,
                event: winit::event::WindowEvent::RedrawRequested,
                ..
            } => Some(WakeKey::Redraw(*window)),
            Self::App(event) => wake_class(event).map(WakeKey::Global),
            #[cfg(feature = "gui")]
            Self::Window { .. } => None,
        }
    }
}

fn wake_class(event: &AppEvent) -> Option<u8> {
    match event {
        #[cfg(not(feature = "gui"))]
        AppEvent::TerminalOutput(_) => Some(0),
        #[cfg(feature = "gui")]
        AppEvent::SessionOutputReady => Some(0),
        AppEvent::IpcReady => Some(1),
        AppEvent::StreamReady => Some(2),
        AppEvent::JournalReady => Some(3),
        #[cfg(feature = "gui")]
        AppEvent::AttachClientData => Some(4),
        #[cfg(feature = "gui")]
        AppEvent::AutoAttachReady => Some(5),
        #[cfg(feature = "gui")]
        AppEvent::TimerTick => Some(6),
        _ => None,
    }
}

fn weight(event: &DeferredEvent) -> usize {
    let base = std::mem::size_of::<DeferredEvent>();
    match event {
        DeferredEvent::App(AppEvent::SettingsImportRecovered(recovery)) => {
            base + recovery.text_bytes()
        }
        #[cfg(feature = "gui")]
        DeferredEvent::App(
            AppEvent::CreateWindow(_, completion) | AppEvent::Display(_, completion),
        ) => {
            base + completion
                .as_ref()
                .map_or(0, crate::app::event::IpcCompletion::retained_bytes)
        }
        #[cfg(feature = "gui")]
        DeferredEvent::App(AppEvent::SubEvent(slot, targets)) => {
            base + slot.key.len()
                + slot.combo.iter().map(String::len).sum::<usize>()
                + std::mem::size_of_val(targets.as_slice())
        }
        #[cfg(feature = "gui")]
        DeferredEvent::App(AppEvent::ReviewPluginUpgrade { body, .. }) => base + body.len(),
        #[cfg(feature = "gui")]
        DeferredEvent::App(AppEvent::RunLuaScript { source, name, .. }) => {
            base + source.len() + name.len()
        }
        #[cfg(feature = "gui")]
        DeferredEvent::App(AppEvent::IdentifyDone {
            target, detector, ..
        }) => base + format!("{target:?}{detector:?}").len(),
        #[cfg(feature = "gui")]
        DeferredEvent::Window { event, .. } => {
            base + match event {
                winit::event::WindowEvent::Ime(
                    winit::event::Ime::Commit(text) | winit::event::Ime::Preedit(text, _),
                ) => text.len(),
                winit::event::WindowEvent::KeyboardInput { event, .. } => {
                    event.text.as_ref().map_or(0, |text| text.len())
                        + match &event.logical_key {
                            winit::keyboard::Key::Character(text) => text.len(),
                            _ => 0,
                        }
                }
                winit::event::WindowEvent::DroppedFile(path)
                | winit::event::WindowEvent::HoveredFile(path) => path.as_os_str().len(),
                _ => 0,
            }
        }
        _ => base,
    }
}

#[cfg(feature = "gui")]
impl crate::app::App {
    pub(crate) fn capture_publication_input(
        &self,
        window: winit::window::WindowId,
        event: &winit::event::WindowEvent,
    ) -> Option<InputTarget> {
        use winit::event::WindowEvent as E;
        // Resize/redraw/close/focus belong to the OS window, not its selected surface.
        if !matches!(
            event,
            E::KeyboardInput { .. }
                | E::Ime(_)
                | E::MouseInput { .. }
                | E::MouseWheel { .. }
                | E::CursorMoved { .. }
                | E::Touch(_)
                | E::DroppedFile(_)
        ) {
            return None;
        }
        self.publication_inputs
            .targets
            .get(&window)
            .cloned()
            .or_else(|| self.live_input_target(window))
    }

    fn live_input_target(&self, window: winit::window::WindowId) -> Option<InputTarget> {
        let engine = self.engines.of_window(window)?;
        let view = self.view.views.get(&window)?.as_main()?;
        let owner = self.engines.get(engine)?;
        let surface = view.state.focused_surface_id(owner.core);
        let resource = surface.and_then(|id| {
            self.journal
                .input_generation(engine, id)
                .unwrap_or_else(|| owner.runtime.terminals.generation(id))
        });
        let remote = surface
            .and_then(|id| owner.find_surface_by_id(id))
            .and_then(|surface| {
                surface
                    .as_any()
                    .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>()
            })
            .map(|surface| surface.handles().binding());
        Some(InputTarget {
            engine,
            surface,
            resource,
            remote,
            revision: owner.core.committed_structure_revision(),
            host_focus: host_keyboard_focus(view),
            activation: surface.and_then(|id| {
                owner
                    .core
                    .find_surface_by_id(id)
                    .and_then(|surface| surface.activation_generation)
            }),
        })
    }

    pub(crate) fn publication_input_is_current(
        &self,
        window: winit::window::WindowId,
        event: &winit::event::WindowEvent,
        target: &InputTarget,
    ) -> bool {
        if self.engines.of_window(window) != Some(target.engine) {
            return false;
        }
        let Some(view) = self.view.views.get(&window).and_then(|view| view.as_main()) else {
            return false;
        };
        let Some(owner) = self.engines.get(target.engine) else {
            return false;
        };
        if matches!(
            event,
            winit::event::WindowEvent::KeyboardInput { .. } | winit::event::WindowEvent::Ime(_)
        ) && target.host_focus.is_some()
        {
            return host_keyboard_focus(view) == target.host_focus;
        }
        if view.state.focused_surface_id(owner.core) != target.surface {
            return false;
        }
        if target
            .surface
            .and_then(|id| owner.runtime.terminals.generation(id))
            != target.resource
        {
            return false;
        }
        if let Some(binding) = &target.remote {
            let Some(remote) = target
                .surface
                .and_then(|id| owner.find_surface_by_id(id))
                .and_then(|surface| {
                    surface
                        .as_any()
                        .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>()
                })
            else {
                return false;
            };
            if !binding.matches(&remote.handles()) {
                return false;
            }
        }
        let geometry = matches!(
            event,
            winit::event::WindowEvent::MouseInput { .. }
                | winit::event::WindowEvent::MouseWheel { .. }
                | winit::event::WindowEvent::CursorMoved { .. }
                | winit::event::WindowEvent::Touch(_)
                | winit::event::WindowEvent::DroppedFile(_)
        );
        if target.surface.and_then(|id| {
            owner
                .core
                .find_surface_by_id(id)
                .and_then(|surface| surface.activation_generation)
        }) != target.activation
        {
            return false;
        }
        if geometry {
            return owner.core.committed_structure_revision() == target.revision;
        }
        true
    }
}

#[cfg(feature = "gui")]
impl crate::app::App {
    pub(crate) fn capture_published_input_targets(&mut self) {
        if self.journal.pauses_observation() {
            return;
        }
        self.publication_inputs.targets = self
            .view
            .views
            .keys()
            .filter_map(|window| {
                self.live_input_target(*window)
                    .map(|target| (*window, target))
            })
            .collect();
    }

    pub(crate) fn should_defer_app_event(&self, event: &AppEvent) -> bool {
        self.journal.pauses_observation()
            && !self.journal.is_halted()
            && !matches!(
                event,
                AppEvent::JournalReady
                    | AppEvent::Shutdown
                    | AppEvent::QuitRequested
                    | AppEvent::CloseWindow(_)
            )
    }

    /// Follows the current pause and logs it once it ends. A halted journal ends it as well.
    pub(crate) fn track_publication_pause(&mut self) {
        let stage = if self.journal.is_halted() {
            None
        } else {
            self.journal.pause_stage()
        };
        if let Some(report) = self
            .publication_inputs
            .pause
            .observe(stage, std::time::Instant::now())
        {
            report.log();
        }
    }

    pub(crate) fn defer_publication_event(&mut self, event: DeferredEvent) {
        self.track_publication_pause();
        if let Err(event) = self.publication_inputs.push(event) {
            let inputs = &mut self.publication_inputs;
            inputs.pause.reject(
                event.kind(),
                inputs.events.iter().map(|(held, _)| held.kind()),
            );
            if matches!(&event, DeferredEvent::App(AppEvent::SessionOutputReady)) {
                self.publication_inputs.missed_terminal_wake = true;
            }
            let (code, refusal) = (
                crate::ipc::protocol::ERR_COMMAND_QUEUE_FULL,
                "publication input queue is full",
            );
            match event {
                DeferredEvent::App(
                    AppEvent::CreateWindow(_, Some(completion))
                    | AppEvent::Display(_, Some(completion)),
                ) => completion.reply_err(code, refusal),
                DeferredEvent::App(AppEvent::IdentifyDone { run, .. }) => {
                    crate::file::dispatch::fail_run(run, refusal);
                }
                DeferredEvent::App(AppEvent::PluginWindow(id)) => {
                    self.refuse_queued_plugin_window(id, code, refusal.into());
                }
                _ => {}
            }
        }
    }

    /// 중단 뒤에는 보류한 입력을 이어서 처리하지 않는다. 답을 기다리는 요청과 요청 도착 알림만 중단 중 이벤트와
    /// 같은 경로로 보내고, 창 입력은 버린다.
    pub(crate) fn refuse_held_publication_events(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
    ) {
        use winit::application::ApplicationHandler;
        while let Some(event) = self.publication_inputs.pop() {
            if let DeferredEvent::App(event) = event {
                self.user_event(event_loop, event);
            }
        }
    }

    pub(crate) fn resume_publication_events(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
    ) {
        use winit::application::ApplicationHandler;
        while !self.journal.pauses_observation()
            && !self.journal.is_halted()
            && self.state.shutdown.is_none()
        {
            let Some(event) = self.publication_inputs.pop() else {
                if std::mem::take(&mut self.publication_inputs.missed_terminal_wake) {
                    self.deliver_terminal_wakes();
                }
                break;
            };
            match event {
                DeferredEvent::App(event) => self.user_event(event_loop, event),
                DeferredEvent::Window {
                    window,
                    event,
                    target,
                } => {
                    if target.as_ref().is_none_or(|target| {
                        self.publication_input_is_current(window, &event, target)
                    }) {
                        #[cfg(target_os = "linux")]
                        {
                            self.publication_inputs.replaying = true;
                        }
                        self.window_event(event_loop, window, event);
                        #[cfg(target_os = "linux")]
                        {
                            self.publication_inputs.replaying = false;
                        }
                    } else {
                        self.cancel_publication_gesture(window);
                        tracing::debug!(
                            "discarding transient input for a retired View or resource binding"
                        );
                    }
                }
            }
        }
        if !self.journal.pauses_observation() {
            self.publication_inputs.targets.clear();
        }
        let rejected = std::mem::take(&mut self.publication_inputs.rejected);
        if rejected > 0 {
            let windows = if std::mem::take(&mut self.publication_inputs.reset_all_gestures) {
                self.view.views.keys().copied().collect()
            } else {
                std::mem::take(&mut self.publication_inputs.rejected_windows)
            };
            for window in windows {
                self.cancel_publication_gesture(window);
            }
            for view in self.view.views.values_mut() {
                // An overflow cannot leave a modifier latched from a discarded release event.
                view.base_mut().state.modifiers = winit::keyboard::ModifiersState::empty();
                if let Some(main) = view.as_main_mut() {
                    main.state.toasts.push_info(
                        crate::i18n::t("toast.input_queue_full").to_string(),
                        tasty_model::toast_kind::ToastScope::Window,
                    );
                }
            }
        }
    }
}

#[cfg(feature = "gui")]
impl crate::app::App {
    fn cancel_publication_gesture(&mut self, window: winit::window::WindowId) {
        let Some(main) = self
            .view
            .views
            .get_mut(&window)
            .and_then(|view| view.as_main_mut())
        else {
            return;
        };
        if let Some(drag) = main.dragging_divider.take() {
            main.state.layout_previews.cancel(drag.sequence);
        }
        main.left_mouse_down = false;
        main.left_select_bypass = false;
        main.state.pointer_grabs.stop_reports();
        main.link_click_consumed = false;
        main.right_link_press = None;
        main.last_mouse_report_cell = None;
        main.hovered_link = None;
        main.state.popups.cancel_pointer_interactions();
        main.state.pending_resize_cursor = None;
        if let Some(selection) = &mut main.presentation.selection.mouse {
            selection.dragging = false;
        }
        if main.presentation.ime_preedit.is_some() {
            crate::view::main::keys::ime::discard_native_preedit(main);
        }
        main.end_composition_event();
        main.presentation.ime_preedit = None;
        main.presentation.ime_cursor_advance = 0;
        main.base.state.dirty = true;
    }
}

#[cfg(feature = "gui")]
fn host_keyboard_focus(
    view: &crate::view::main::MainView,
) -> Option<(Option<tasty_model::popup_kind::PopupId>, Option<egui::Id>)> {
    (view.state.popups.has_focused()
        || view.state.input_dialog_owns_keys()
        || view.state.plugin_popup_owns_keys()
        || view.state.tutorial.keyboard_focus)
        .then(|| {
            (
                view.state
                    .popups
                    .focused_dismissal_target()
                    .map(|(id, _, _)| id),
                view.base.gpu.egui_ctx.memory(|memory| memory.focused()),
            )
        })
}

#[cfg(all(test, feature = "gui"))]
mod tests;
