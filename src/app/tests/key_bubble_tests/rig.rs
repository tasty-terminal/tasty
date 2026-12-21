//! 앱 입력 하네스. 실제 `App` 과 실제 `MainView`(보이는 native 창, GPU 상태)를 만들고, XTest 로 넣은 X11 키를 winit 이
//! 낸 그대로 `App` 의 창 입구(`ApplicationHandler::window_event`)에 넘긴다. 키 경로(보류 줄 → 출발 노드 → App 단계 plugin
//! 명령 → view 단계 → 같은 사건의 포커스 팝업 적용)는 제품 코드 그대로 지난다.
//!
//! 처리기 호출 기록: 제품 코드를 바꾸지 않고 읽을 수 있는 효과를 사건 묶음마다 꺼낸다.
//! - 창 상태의 intent 대기열(`MainViewState::take_pending_intents`). 사용자 출처 이름(`UserSource::Shortcut`)과 본문이
//!   어느 처리 단계가 무슨 효과를 냈는지 알려 준다(`Step`).
//! - plugin wire 기록(`CallerStub`). 그리기 패스가 plugin 팝업에 보낸 키(`popup.set_context` 의 `raw_input`).
//!
//! 하네스가 하지 않는 것: `App::about_to_wait` 와 사용자 사건(`AppEvent`)은 넘기지 않는다(대기열 처리가 기록을 지우지
//! 않게). 그리기는 시험이 `frame` 으로 부를 때만 한다. 그 앞에 기록을 꺼내 둔다(그리기 입구가 대기열을 처리한다).

use std::sync::Arc;
use std::time::{Duration, Instant};

use tasty_host_plugin::manager::CallerStub;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::window::{Window, WindowId};

use super::xkeys::XKeys;
use crate::app::App;
use crate::app::publication_input::DeferredEvent;
use crate::runtime::engine::engine_session::EngineId;
use crate::state::MainViewState;

const WAIT: Duration = Duration::from_secs(10);

/// 키 사건 하나가 낸 효과 하나(지금 구조의 처리기 호출 기록).
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Step {
    /// 끝 목적지 갈래가 그 surface 에 타이핑 기록을 남겼다(키가 그 surface 의 입력 갈래에 닿았다).
    Typing(u32),
    /// 끝 목적지 터미널이 PTY 전송을 요청했다.
    SurfaceInput(u32),
    /// 그 밖의 사용자 출처 intent. 이름은 낸 단계의 `from_user_shortcut` 이름이다.
    User(&'static str),
    /// 사용자 출처가 아닌 intent.
    Other,
}

/// App 입구를 지난 winit 키 사건 하나와 그 사건이 낸 효과(사건 처리 직후 창 intent 대기열에서 꺼낸 것).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct KeyTrace {
    pub(super) code: winit::keyboard::KeyCode,
    pub(super) pressed: bool,
    pub(super) steps: Vec<Step>,
}

/// 하네스가 본 winit 사건(이 창의 것만).
#[derive(Debug, Clone, PartialEq)]
enum Seen {
    Focused(bool),
    Ime(winit::event::Ime),
    Key(KeyTrace),
}

/// 한 묶음의 키 사건 기록.
pub(super) struct Chord(pub(super) Vec<KeyTrace>);

impl Chord {
    /// `code` 누름 사건의 효과.
    pub(super) fn press(&self, code: winit::keyboard::KeyCode) -> &[Step] {
        let mut found = self.0.iter().filter(|t| t.code == code && t.pressed);
        let trace = found
            .next()
            .unwrap_or_else(|| panic!("no press of {code:?} in {:?}", self.0));
        assert!(found.next().is_none(), "two presses of {code:?}");
        &trace.steps
    }

    /// 이 묶음의 어느 사건이든 surface 끝 목적지(타이핑 기록·PTY 전송)에 닿은 surface.
    pub(super) fn surfaces_reached(&self) -> Vec<u32> {
        self.0
            .iter()
            .flat_map(|t| t.steps.iter())
            .filter_map(Step::surface)
            .collect()
    }
}

impl Step {
    /// 이 효과가 surface 끝 목적지면 그 surface.
    pub(super) fn surface(&self) -> Option<u32> {
        match self {
            Step::Typing(s) | Step::SurfaceInput(s) => Some(*s),
            _ => None,
        }
    }
}

pub(super) struct Rig {
    events: EventLoop<crate::AppEvent>,
    pub(super) app: App,
    pub(super) engine: EngineId,
    pub(super) window: WindowId,
    native: Arc<Window>,
    pub(super) stub: CallerStub,
    x: XKeys,
    seen: Vec<Seen>,
    /// 있으면 온 키를 창에 넘기지 않고 여기 둔다(`held_keys`).
    held: Option<Vec<DeferredEvent>>,
}

impl Rig {
    /// `state`·`session` 을 그 창의 View 로 가진 App 을 만들고, 보이는 창을 열어 키보드 포커스를 준다.
    pub(super) fn open(
        state: MainViewState,
        session: crate::runtime::engine::engine_session::EngineSession,
        mgr: crate::plugin::PluginManager,
        stub: CallerStub,
    ) -> Self {
        let display = std::env::var("DISPLAY").expect("isolated test DISPLAY");
        let declared = std::env::var("TASTY_E2E_DISPLAY").expect("explicit E2E display");
        assert!(
            declared == "inherit" || declared == display,
            "E2E display mismatch"
        );
        let mut events = crate::x11_test_loop::x11_event_loop();
        let mut app = crate::app::preset_shutdown_tests::make_gui(events.create_proxy());
        // `App::new` 이 둔 빈 engine 을 가짜 창에 붙여 아래 parked View 가 첫 복원 대상이 되게 한다.
        if let Some(pending) = app.engines.pending_id() {
            app.engines.attach_window(
                WindowId::from(u64::MAX - 1),
                pending,
                crate::state::focusing::focus_node::WindowFocus::new(),
            );
        }
        let mut state = state;
        let engine = app
            .engines
            .insert_pending(session)
            .unwrap_or_else(|_| panic!("a pending engine is left"));
        let parked = WindowId::from(u64::MAX - 2);
        app.engines
            .attach_window(parked, engine, state.window_focus.clone());
        state
            .popups
            .refresh_layout(state.window_key.get(), &app.engines.read(engine).unwrap());
        assert_eq!(app.engines.park(parked, state), Some(engine));
        app.plugin_manager = Some(mgr);
        assert!(app.boot.is_none() && app.state.shutdown.is_none());
        let mut slot = None;
        let mut seen = Vec::new();
        pump_until(
            &mut events,
            &mut app,
            &mut slot,
            &mut seen,
            &mut None,
            false,
            |slot, _| slot.is_some(),
        );
        let (window, native) = slot.expect("the test window opened");
        assert_eq!(app.engines.of_window(window), Some(engine));
        let x = XKeys::open();
        let xid = x11_window(&native);
        let mut rig = Self {
            events,
            app,
            engine,
            window,
            native,
            stub,
            x,
            seen,
            held: None,
        };
        let deadline = Instant::now() + WAIT;
        while !rig.seen.contains(&Seen::Focused(true)) {
            assert!(
                Instant::now() < deadline,
                "the test window never took the keyboard focus: {:?}",
                rig.seen
            );
            rig.x.focus_if_viewable(xid);
            rig.pump(false);
        }
        rig.take_trace();
        rig
    }

    pub(super) fn park_and_restore(&mut self) {
        let view = self
            .app
            .view
            .views
            .remove(&self.window)
            .expect("live test window");
        let main = crate::view::unbox_main(view).expect("main view");
        self.app.park_main_window(self.window, main);
        assert!(self.app.engines.of_window(self.window).is_none());
        let mut slot = None;
        self.seen.clear();
        pump_until(
            &mut self.events,
            &mut self.app,
            &mut slot,
            &mut self.seen,
            &mut None,
            false,
            |slot, _| slot.is_some(),
        );
        let (window, native) = slot.unwrap();
        assert_ne!(window, self.window);
        assert_eq!(self.app.engines.of_window(window), Some(self.engine));
        self.window = window;
        self.native = native;
        let deadline = Instant::now() + WAIT;
        while !self.seen.contains(&Seen::Focused(true)) {
            assert!(
                Instant::now() < deadline,
                "restored window did not take focus"
            );
            self.x.focus_if_viewable(x11_window(&self.native));
            self.pump(false);
        }
    }

    /// 키 하나를 누르고 뗀다. 앞 이름은 수식키로 먼저 누르고 마지막 이름 뒤에 거꾸로 뗀다(예: `["Control_L", "b"]`).
    /// 모든 누름·뗌의 `KeyboardInput` 이 App 입구를 지날 때까지 돌리고, 그 사건들의 기록을 돌려준다.
    pub(super) fn chord(&mut self, keys: &[&str]) -> Chord {
        // 키 사건이 아닌 사건(포커스·수식키 상태)의 효과는 이 묶음 기록에 넣지 않는다.
        self.take_trace();
        let before = self.keys_seen();
        for key in keys {
            self.x.send(key, true);
        }
        for key in keys.iter().rev() {
            self.x.send(key, false);
        }
        let want = before + 2 * keys.len();
        let deadline = Instant::now() + WAIT;
        while self.keys_seen() < want {
            assert!(
                Instant::now() < deadline,
                "only {} of {} key events of {keys:?} reached the window",
                self.keys_seen() - before,
                2 * keys.len()
            );
            self.pump(false);
        }
        Chord(
            self.seen
                .iter()
                .filter_map(|s| match s {
                    Seen::Key(trace) => Some(trace.clone()),
                    Seen::Focused(_) | Seen::Ime(_) => None,
                })
                .skip(before)
                .collect(),
        )
    }

    pub(super) fn ime_events(&self) -> Vec<&winit::event::Ime> {
        self.seen
            .iter()
            .filter_map(|entry| match entry {
                Seen::Ime(event) => Some(event),
                _ => None,
            })
            .collect()
    }

    pub(super) fn focus_native(&self) {
        self.native.set_ime_allowed(true);
        assert!(self.x.focus_if_viewable(x11_window(&self.native)));
    }

    pub(super) fn type_into_ime(&self, key: &str) {
        self.x.send(key, true);
        self.x.send(key, false);
    }

    /// Wait for the physical key transition before changing focus in a test.
    pub(super) fn key_edge(&mut self, name: &str, pressed: bool) {
        let before = self.keys_seen();
        self.x.send(name, pressed);
        let deadline = Instant::now() + WAIT;
        while self.keys_seen() == before {
            assert!(
                Instant::now() < deadline,
                "missing {name} pressed={pressed}"
            );
            self.pump(false);
        }
    }

    /// 키 하나를 누르고 떼되 창에 넘기지 않는다. 저널 게시를 기다리는 동안 앱이 보류하는 값 그대로, 온 순간의 대상과
    /// 함께 돌려준다.
    pub(super) fn held_key(&mut self, name: &str) -> Vec<DeferredEvent> {
        self.held = Some(Vec::new());
        self.x.send(name, true);
        self.x.send(name, false);
        let deadline = Instant::now() + WAIT;
        while self.held.as_ref().is_some_and(|held| held.len() < 2) {
            assert!(Instant::now() < deadline, "{name} never reached the window");
            self.pump(false);
        }
        self.held.take().expect("the held events")
    }

    /// 보류했던 사건을 넘긴다. 앱이 하는 것처럼 앞에 보류된 다시 그리기가 먼저 돈다.
    pub(super) fn resume_after_a_redraw(&mut self, held: Vec<DeferredEvent>) {
        self.take_trace();
        crate::view::ui::View::mark_dirty(self.main_view());
        self.app.defer_publication_event(DeferredEvent::Window {
            window: self.window,
            event: WindowEvent::RedrawRequested,
            target: None,
        });
        for event in held {
            self.app.defer_publication_event(event);
        }
        self.pump(false);
        assert!(self.app.publication_inputs.pop().is_none());
    }

    /// 지금까지의 효과를 꺼낸다(창 intent 대기열을 비운다).
    pub(super) fn take_trace(&mut self) -> Vec<Step> {
        self.state()
            .take_pending_intents()
            .into_iter()
            .map(|intent| step(&intent))
            .collect()
    }

    /// 그리기 패스 하나를 App 입구로 돌린다. 그 앞의 효과는 버린다(그리기 입구가 대기열을 처리한다) — 필요한 기록은
    /// 부르기 전에 꺼낸다.
    pub(super) fn frame(&mut self) {
        let before = self.state().pending_intents.len();
        assert_eq!(before, 0, "take the trace before drawing");
        crate::view::ui::View::mark_dirty(
            self.app
                .view
                .views
                .get_mut(&self.window)
                .and_then(|view| view.as_main_mut())
                .expect("main view"),
        );
        let ctx = self.app.view.views[&self.window]
            .as_main()
            .unwrap()
            .base
            .gpu
            .egui_ctx
            .clone();
        let before = ctx.cumulative_pass_nr();
        let deadline = Instant::now() + WAIT;
        while ctx.cumulative_pass_nr() == before {
            assert!(Instant::now() < deadline, "no new egui pass");
            self.pump(true);
        }
    }

    /// 이 plugin 팝업 인스턴스가 지금까지 wire 로 받은 키(`popup.set_context` 의 `raw_input` 안 key 사건: 이름과 누름)를
    /// 꺼낸다. 다른 wire 요청도 함께 비운다.
    pub(super) fn popup_keys(&mut self, instance: u64) -> Vec<(String, bool)> {
        self.popup_events(instance)
            .into_iter()
            .filter(|event| event["t"] == "key")
            .map(|event| {
                (
                    event["key"].as_str().unwrap_or_default().to_string(),
                    event["pressed"].as_bool().unwrap_or_default(),
                )
            })
            .collect()
    }

    pub(super) fn popup_events(&mut self, instance: u64) -> Vec<serde_json::Value> {
        self.stub
            .drain_requests()
            .into_iter()
            .filter(|(method, params)| {
                method == tasty_plugin_protocol::METHOD_POPUP_SET_CONTEXT
                    && params["instance_id"] == serde_json::json!(instance)
            })
            .flat_map(|(_, params)| {
                params["raw_input"]["events"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
            .collect()
    }

    /// 이 인스턴스에 `popup.set_context` 가 한 번이라도 갔는지(그 팝업이 그려졌는지). 다른 요청도 비운다.
    pub(super) fn popup_was_drawn(&mut self, instance: u64) -> bool {
        self.stub
            .drain_requests()
            .into_iter()
            .any(|(method, params)| {
                method == tasty_plugin_protocol::METHOD_POPUP_SET_CONTEXT
                    && params["instance_id"] == serde_json::json!(instance)
            })
    }

    /// 창의 View. 창 클립보드·선택처럼 View 가 가진 것을 시험이 바꿀 때 쓴다.
    pub(super) fn main_view(&mut self) -> &mut crate::view::main::MainView {
        self.app
            .view
            .views
            .get_mut(&self.window)
            .and_then(|view| view.as_main_mut())
            .expect("main view")
    }

    pub(super) fn state(&mut self) -> &mut MainViewState {
        &mut self
            .app
            .view
            .views
            .get_mut(&self.window)
            .and_then(|view| view.as_main_mut())
            .expect("main view")
            .state
    }

    /// 창 상태와 그 engine 읽기를 함께 빌린다.
    pub(super) fn with_state<R>(
        &mut self,
        f: impl FnOnce(&mut MainViewState, &crate::runtime::engine::engine_read::EngineRead<'_>) -> R,
    ) -> R {
        let read = self.app.engines.read(self.engine).expect("engine");
        let state = &mut self
            .app
            .view
            .views
            .get_mut(&self.window)
            .and_then(|view| view.as_main_mut())
            .expect("main view")
            .state;
        f(state, &read)
    }

    /// 창의 정규화한 포커스 노드.
    pub(super) fn focus(&mut self) -> crate::state::focusing::focus_node::FocusNode {
        self.with_state(|state, read| {
            state.normalize_focus(read);
            state.focus_node(read)
        })
    }

    fn keys_seen(&self) -> usize {
        self.seen
            .iter()
            .filter(|s| matches!(s, Seen::Key(_)))
            .count()
    }

    /// winit 사건을 한 번 펌프한다. `redraw` 면 그리기 사건 하나를 넣을 때까지 펌프한다.
    fn pump(&mut self, redraw: bool) {
        let mut slot = Some((self.window, self.native.clone()));
        let mut drawn = false;
        pump_until(
            &mut self.events,
            &mut self.app,
            &mut slot,
            &mut self.seen,
            &mut self.held,
            redraw,
            |_, d| {
                drawn |= d;
                !redraw || drawn
            },
        );
        if redraw {
            assert!(drawn, "the frame did not run");
        }
    }
}

/// winit 사건을 한 번 펌프한다. 창이 없으면 `resumed` 에서 parked View 를 보이는 창으로 복원한다. `redraw` 면 사건을
/// 넘긴 뒤 그 창의 그리기 사건 하나를 App 입구로 넣는다. `done(창, 그렸는지)` 가 참일 때까지 되풀이한다.
fn pump_until(
    events: &mut EventLoop<crate::AppEvent>,
    app: &mut App,
    slot: &mut Option<(WindowId, Arc<Window>)>,
    seen: &mut Vec<Seen>,
    held: &mut Option<Vec<DeferredEvent>>,
    redraw: bool,
    mut done: impl FnMut(&Option<(WindowId, Arc<Window>)>, bool) -> bool,
) {
    let deadline = Instant::now() + WAIT;
    loop {
        let mut pump = Pump {
            app: &mut *app,
            slot: &mut *slot,
            seen: &mut *seen,
            held: &mut *held,
            redraw,
            drawn: false,
        };
        events.pump_app_events(Some(Duration::from_millis(20)), &mut pump);
        let drawn = pump.drawn;
        if done(slot, drawn) {
            return;
        }
        assert!(Instant::now() < deadline, "the event loop did not settle");
    }
}

struct Pump<'a> {
    app: &'a mut App,
    slot: &'a mut Option<(WindowId, Arc<Window>)>,
    seen: &'a mut Vec<Seen>,
    held: &'a mut Option<Vec<DeferredEvent>>,
    redraw: bool,
    drawn: bool,
}

impl ApplicationHandler<crate::AppEvent> for Pump<'_> {
    fn resumed(&mut self, active: &ActiveEventLoop) {
        if self.slot.is_none() {
            *self.slot = Some(restore_visible_window(self.app, active));
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, _: crate::AppEvent) {}

    fn window_event(&mut self, active: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.slot.as_ref().map(|(w, _)| *w) != Some(id) {
            return;
        }
        let key = match &event {
            // 그리기는 시험이 정한 때만 한다(`Rig::frame`).
            WindowEvent::RedrawRequested => return,
            WindowEvent::KeyboardInput { event: key, .. } => match key.physical_key {
                winit::keyboard::PhysicalKey::Code(code) => {
                    Some((code, key.state == ElementState::Pressed))
                }
                winit::keyboard::PhysicalKey::Unidentified(_) => None,
            },
            WindowEvent::Ime(ime) => {
                self.seen.push(Seen::Ime(ime.clone()));
                None
            }
            WindowEvent::Focused(focused) => {
                self.seen.push(Seen::Focused(*focused));
                None
            }
            _ => None,
        };
        if key.is_some()
            && let Some(held) = self.held.as_mut()
        {
            let target = self.app.capture_publication_input(id, &event);
            held.push(DeferredEvent::Window {
                window: id,
                event,
                target,
            });
            return;
        }
        <App as ApplicationHandler<crate::AppEvent>>::window_event(self.app, active, id, event);
        if let Some((code, pressed)) = key {
            let steps = self
                .app
                .view
                .views
                .get_mut(&id)
                .and_then(|view| view.as_main_mut())
                .map(|main| main.state.take_pending_intents())
                .unwrap_or_default()
                .iter()
                .map(step)
                .collect();
            self.seen.push(Seen::Key(KeyTrace {
                code,
                pressed,
                steps,
            }));
        }
    }

    fn about_to_wait(&mut self, active: &ActiveEventLoop) {
        if self.slot.is_none() {
            *self.slot = Some(restore_visible_window(self.app, active));
        }
        self.app.resume_publication_events(active);
        if !self.redraw || self.drawn {
            return;
        }
        if let Some((id, _)) = self.slot.as_ref() {
            let id = *id;
            <App as ApplicationHandler<crate::AppEvent>>::window_event(
                self.app,
                active,
                id,
                WindowEvent::RedrawRequested,
            );
            self.drawn = true;
        }
    }
}

/// 첫 parked View 를 보이는 native 창으로 복원한다(`auto_attach::test_rig::restore_hidden_window` 와 같고 창만 보인다.
/// 키보드 포커스를 받으려면 창이 보여야 한다).
fn restore_visible_window(app: &mut App, active: &ActiveEventLoop) -> (WindowId, Arc<Window>) {
    let (engine, state) = app.engines.unpark_first_main().expect("a parked View");
    let window = Arc::new(
        active
            .create_window(
                Window::default_attributes()
                    .with_visible(true)
                    .with_inner_size(winit::dpi::PhysicalSize::new(960, 640)),
            )
            .expect("isolated X11 window"),
    );
    let id = window.id();
    let gpu = app
        .create_gpu_state(
            window.clone(),
            &crate::settings::Settings::default().appearance,
        )
        .expect("test GPU");
    app.register_window(
        gpu,
        state,
        engine,
        window.clone(),
        crate::app::event::WindowRequestOrigin::Agent,
    );
    (id, window)
}

fn x11_window(window: &Window) -> std::os::raw::c_ulong {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().expect("window handle").as_raw() {
        RawWindowHandle::Xlib(handle) => handle.window,
        RawWindowHandle::Xcb(handle) => std::os::raw::c_ulong::from(handle.window.get()),
        other => panic!("not an X11 window: {other:?}"),
    }
}

fn step(intent: &crate::intent::DispatchedIntent) -> Step {
    use crate::core::origin::{IntentOrigin, UserSource};
    use crate::intent::Intent;
    let name = match &intent.origin {
        IntentOrigin::User {
            source: UserSource::Shortcut(name),
        } => *name,
        _ => return Step::Other,
    };
    match &intent.body {
        Intent::Engine(crate::app::engine_action::EngineAction::RecordTyping {
            target, ..
        }) => Step::Typing(target.surface_id()),
        // 붙여넣기도 PTY 전송이지만 원래 키가 닿은 것이 아니다. 붙여넣은 글자는 그 단계 이름으로 남긴다.
        Intent::Domain(crate::app::command::DomainIntent::SendToSurface { .. })
            if name == "paste" =>
        {
            Step::User(name)
        }
        Intent::Domain(crate::app::command::DomainIntent::SendToSurface { surface_id, .. }) => {
            Step::SurfaceInput(*surface_id)
        }
        _ => Step::User(name),
    }
}
