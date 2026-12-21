//! 창을 없앴다가 다시 여는 동안 끝난 요청의 결과가 보관한 창 상태와 새 창에 닿는지 잰다. macOS 최소화와 같은
//! `park_all_windows`로 실제 X11 창을 없애고 `restore_hidden_window`로 다시 연다. winit `EventLoop`는 프로세스에
//! 하나뿐이라 시험마다 새 프로세스에서 혼자 돈다. 다시 연 창의 포커스 표시도 같은 방법으로 잰다.

use std::time::Instant;

use tasty_utils::test_wait::holds_by;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use crate::adapters::ui::popup::kinds::port_scanner::{PortScanState, ScanScope, ScanSnapshot};
use crate::adapters::ui::popup::{kinds::remote_attach, kinds::remote_tool};
use crate::app::App;
use crate::app::attach::auto_attach::test_rig::restore_hidden_window;
use crate::app::files::file_writer::settle::HANG_LIMIT;
use crate::state::MainViewState;

fn with_window(body: impl FnOnce(&mut App, WindowId, &ActiveEventLoop)) {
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

fn window_state(app: &mut App, id: WindowId) -> &mut MainViewState {
    let view = app.view.views.get_mut(&id).expect("an open window");
    &mut view.as_main_mut().expect("a main window").state
}

fn parked_state(app: &mut App) -> &mut MainViewState {
    let state = app.engines.parked_popup_views_mut().next();
    state.expect("a parked window state")
}

/// 원격 조회 결과는 창이 없는 동안에는 보관한 상태가, 다시 연 뒤에는 새 창이 받는다.
#[test]
fn a_remote_browse_reaches_the_parked_state_and_the_reopened_window() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_remote_browse_reaches_the_parked_state_and_the_reopened_window",
    ) {
        return;
    }
    with_window(|app, id, active| {
        remote_attach::open_connecting_for_test(window_state(app, id), 7);
        app.own_browser_for_test(7, id);
        app.park_all_windows();
        app.poll_remote_browsers();
        app.fail_browser_for_test(7, "while parked");
        assert_eq!(
            remote_attach::shown_for_test(parked_state(app)),
            (Some("host".into()), Some("while parked".into()))
        );
        let id = restore_hidden_window(app, active);
        app.own_browser_for_test(7, id);
        app.park_all_windows();
        let id = restore_hidden_window(app, active);
        app.poll_remote_browsers();
        app.fail_browser_for_test(7, "after reopening");
        assert_eq!(
            remote_attach::shown_for_test(window_state(app, id)),
            (Some("host".into()), Some("after reopening".into()))
        );
    });
}

/// 조회 7이 끝나 팝업에 실패가 보일 때까지 기다린다. 시험 홈에는 프로필 `host`가 없어 조회는 실패한다.
fn browse_fails(app: &mut App, state: impl Fn(&mut App) -> &mut MainViewState) {
    assert!(app.state.remote_browsers.contains_key(&7), "not started");
    let done = holds_by(Instant::now() + HANG_LIMIT, || {
        app.poll_remote_browsers();
        remote_attach::shown_for_test(state(app)).1.is_some()
    });
    assert!(done, "the popup kept waiting for the browse");
    assert!(app.state.remote_browsers.is_empty());
}

/// 프로필을 고른 요청을 처리하기 전에 창이 사라져도, 창이 없는 동안 처리하면 조회가 시작되고 결과가 닿는다.
#[test]
fn a_queued_browse_starts_while_its_window_is_parked() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_queued_browse_starts_while_its_window_is_parked",
    ) {
        return;
    }
    with_window(|app, id, _| {
        let state = window_state(app, id);
        remote_attach::queue_browse_for_test(state, 7, state.webview_identity.clone());
        app.park_all_windows();
        app.dispatch_pending_intents();
        browse_fails(app, parked_state);
    });
}

/// 창을 다시 연 뒤에 처리해도 요청이 새 창의 것으로 시작된다.
#[test]
fn a_browse_queued_before_parking_starts_in_the_reopened_window() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_browse_queued_before_parking_starts_in_the_reopened_window",
    ) {
        return;
    }
    with_window(|app, id, active| {
        let state = window_state(app, id);
        remote_attach::queue_browse_for_test(state, 7, state.webview_identity.clone());
        app.park_all_windows();
        let id = restore_hidden_window(app, active);
        app.dispatch_pending_intents();
        browse_fails(app, move |app| window_state(app, id));
    });
}

/// 주인을 찾지 못한 조회는 시작하지 않고, 그 조회를 기다리는 팝업에 실패를 보인다.
#[test]
fn a_browse_without_its_owner_fails_in_the_waiting_popup() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_browse_without_its_owner_fails_in_the_waiting_popup",
    ) {
        return;
    }
    with_window(|app, id, _| {
        remote_attach::queue_browse_for_test(window_state(app, id), 7, Default::default());
        app.dispatch_pending_intents();
        assert!(app.state.remote_browsers.is_empty());
        let shown = remote_attach::shown_for_test(window_state(app, id));
        let message = crate::i18n::t("remote_attach.owner_not_found");
        assert_eq!(shown.1.as_deref(), Some(message));
    });
}

/// 창을 없애기 전에 시작한 포트 스캔은 다시 연 창에서 끝난다. 대기 표시에 멈추지 않는다.
#[test]
fn a_port_scan_started_before_parking_finishes_in_the_reopened_window() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_port_scan_started_before_parking_finishes_in_the_reopened_window",
    ) {
        return;
    }
    with_window(|app, id, active| {
        window_state(app, id).port_scan = PortScanState::Loading {
            ticket: Default::default(),
            request: Some(ScanSnapshot {
                surfaces: Vec::new(),
                show_all_system: false,
            }),
            scope: ScanScope::Tasty,
        };
        app.poll_port_scans();
        app.park_all_windows();
        let id = restore_hidden_window(app, active);
        assert!(matches!(
            window_state(app, id).port_scan,
            PortScanState::Loading { .. }
        ));
        let done = holds_by(Instant::now() + HANG_LIMIT, || {
            app.poll_port_scans();
            matches!(window_state(app, id).port_scan, PortScanState::Ready { .. })
        });
        assert!(done, "the scan result never reached the reopened window");
    });
}

/// 창을 없애기 전에 요청한 프로필 저장이 끝나면 다시 연 창의 양식이 그 결과를 받는다.
#[test]
fn a_profile_save_started_before_parking_settles_in_the_reopened_window() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_profile_save_started_before_parking_settles_in_the_reopened_window",
    ) {
        return;
    }
    with_window(|app, id, active| {
        let main = app.view.views.get_mut(&id).and_then(|w| w.as_main_mut());
        let main = main.expect("a main window");
        let ctx = main.base.gpu.egui_ctx.clone();
        remote_tool::save_profile_for_test(&ctx, &mut main.state, "kept");
        app.process_remote_tool_requests(id);
        app.park_all_windows();
        assert_eq!(
            remote_tool::profile_form_for_test(parked_state(app)).as_deref(),
            Some("kept")
        );
        let id = restore_hidden_window(app, active);
        let done = holds_by(Instant::now() + HANG_LIMIT, || {
            app.services.poll_file_writer();
            app.finish_remote_files();
            remote_tool::profile_form_for_test(window_state(app, id)).is_none()
        });
        assert!(done, "the save result never reached the reopened window");
    });
}

/// 창이 없을 때 에이전트가 다시 연 창은 요청 대상이지만, OS가 포커스를 주기 전에는 작업 스레드에 싣는 창 목록
/// 자료도 포커스로 알리지 않는다.
#[test]
fn a_window_reopened_by_an_agent_is_published_unfocused_until_the_os_focuses_it() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_window_reopened_by_an_agent_is_published_unfocused_until_the_os_focuses_it",
    ) {
        return;
    }
    with_window(|app, _, active| {
        app.park_all_windows();
        let id = restore_hidden_window(app, active);
        assert_eq!(app.native_window_targets().2, Some(id));
        assert_eq!(app.published_focus_for_test(), [(id, false)]);
        app.view.note_os_focus(id);
        assert_eq!(app.published_focus_for_test(), [(id, true)]);
    });
}

/// 에이전트가 A, B를 차례로 열고 A가 닫히면 B가 요청 대상이 된다. OS가 B에 포커스를 주기 전에는 포커스로 알리지
/// 않는다.
#[test]
fn a_second_agent_window_is_not_reported_focused_when_the_first_closes() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_second_agent_window_is_not_reported_focused_when_the_first_closes",
    ) {
        return;
    }
    with_window(|app, first, active| {
        let (state, session) = crate::state::tests::test_state();
        app.engines.park_for_test(state, session);
        let second = restore_hidden_window(app, active);
        app.close_main_window(first, tasty_plugin_protocol::LifecycleReason::Ipc);
        assert_eq!(app.native_window_targets().2, Some(second));
        assert!(!app.view.reports_focus(second));
        assert_eq!(app.published_focus_for_test(), [(second, false)]);
        app.view.note_os_focus(second);
        assert!(app.view.reports_focus(second));
        assert_eq!(app.published_focus_for_test(), [(second, true)]);
    });
}
