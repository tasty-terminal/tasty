//! 저장된 원격 행을 가진 `App` 을 만든다. 행의 상태 전이를 실제 `App` 메서드로 잰다.
//! `App` 을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop` 는 프로세스에 하나뿐이라,
//! 이 도구를 쓰는 시험은 `crate::test_support::rerun_alone` 으로 새 프로세스에서 혼자 돈다.

use crate::app::App;
use std::collections::HashMap;
use tasty_model::RemoteBinding;
use tasty_remote::client_session::SessionState;
use winit::event_loop::EventLoop;
use winit::window::WindowId;

pub(crate) const ROW: u32 = 9_000;

pub(crate) fn event_loop() -> EventLoop<crate::AppEvent> {
    crate::x11_test_loop::x11_event_loop()
}

pub(crate) fn binding() -> RemoteBinding {
    RemoteBinding {
        profile: "rv".to_string(),
        remote_workspace: 3,
    }
}

/// 창이 있는 engine 에 저장된 원격 행 `ROW` 하나를 둔 `App`. `phase` 가 있으면 그 단계의 행 세션도 둔다.
pub(crate) fn app_with_saved_row(
    event_loop: &EventLoop<crate::AppEvent>,
    phase: Option<SessionState>,
) -> App {
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    if let Some(pending) = app.engines.pending_id() {
        app.engines.attach_window(
            WindowId::from(u64::MAX - 1),
            pending,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
    }
    let (_, session) = crate::state::tests::test_state();
    let mut row = tasty_model::Workspace::new_with_terminal_marker(
        ROW,
        "remote".to_string(),
        9_001,
        9_002,
        9_003,
    );
    row.mirror = true;
    row.remote_row = Some(binding());
    let mut session = session;
    session.borrow_mut().push_mirror_workspace(row);
    let id = app
        .engines
        .insert_pending(session)
        .unwrap_or_else(|_| panic!("a pending engine is left"));
    app.engines.attach_window(
        WindowId::from(u64::MAX - 2),
        id,
        crate::state::focusing::focus_node::WindowFocus::new(),
    );
    if let Some(phase) = phase {
        let mut session =
            crate::app::attach::attach_client::tests::test_session(ROW, HashMap::new());
        session.state.saved_row = Some(ROW);
        session.state.phase = phase;
        app.remote.sessions.push(session);
    }
    app
}

/// Restore the first parked View into a drawable, hidden native window on the E2E display.
pub(crate) fn restore_hidden_window(
    app: &mut App,
    active: &winit::event_loop::ActiveEventLoop,
) -> WindowId {
    let (engine, state) = app.engines.unpark_first_main().expect("a parked View");
    let window = std::sync::Arc::new(
        active
            .create_window(
                winit::window::Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(winit::dpi::PhysicalSize::new(128, 128)),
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
        window,
        crate::app::event::WindowRequestOrigin::Agent,
    );
    id
}

/// 숨긴 창 하나를 가진 `App`으로 `body`를 돌린다. 새 프로세스에서 혼자 돌아야 한다.
pub(crate) fn with_window(
    body: impl FnOnce(&mut App, WindowId, &winit::event_loop::ActiveEventLoop),
) {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let _home = crate::test_support::IsolatedHome::new();
    let mut event_loop = crate::x11_test_loop::x11_event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    let (state, session) = crate::state::tests::test_state();
    app.engines.park_for_test(state, session);
    let mut body = Some(body);
    // reason: One Resumed turn's ActiveEventLoop is enough; pump_app_events needs a handler.
    #[allow(deprecated)]
    event_loop.pump_events(Some(std::time::Duration::ZERO), |event, active| {
        if !matches!(event, winit::event::Event::Resumed) {
            return;
        }
        let Some(body) = body.take() else {
            return;
        };
        let id = restore_hidden_window(&mut app, active);
        body(&mut app, id, active);
    });
    assert!(body.is_none(), "the event loop never resumed");
    app.view.views.clear();
}

#[test]
#[ignore = "requires an isolated X11 display and a GPU adapter"]
fn gpu_pixels_follow_the_popup_stack_on_the_window_and_two_webview_pages() {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let display = std::env::var("TASTY_E2E_DISPLAY").expect("isolated test display");
    assert_eq!(std::env::var("DISPLAY").unwrap(), display);
    let _home = crate::test_support::IsolatedHome::new();
    let mut events = crate::app::attach::auto_attach::test_rig::event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(events.create_proxy());
    let mut ran = false;
    #[allow(deprecated)]
    events.pump_events(Some(std::time::Duration::ZERO), |event, active| {
        if !matches!(event, winit::event::Event::Resumed) || ran {
            return;
        }
        let window = active
            .create_window(winit::window::Window::default_attributes().with_visible(false))
            .unwrap();
        let mut gpu = app
            .create_gpu_state(
                std::sync::Arc::new(window),
                &crate::settings::Settings::default().appearance,
            )
            .unwrap();
        gpu.verify_popup_stack_pixels();
        ran = true;
    });
    assert!(ran);
}
