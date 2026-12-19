//! App의 창 셈·닫기·대상 없는 요청 판정이 창 역할을 따르는지 잰다. 디스플레이 윈도우를 여는 제품 경로가 아직
//! 없으므로 실제 MainView를 창으로 열고(`restore_hidden_window`) 디스플레이 몫은 시험 생성자
//! `MainView::with_role`로 역할만 바꾼다. 모달·preset 같은 다른 창은 역할 없는 시험용 View(`OtherWindow`)로 둔다.
//! `App`과 창을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop`는 프로세스에 하나뿐이라 시험마다 새
//! 프로세스에서 혼자 돈다.

use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use crate::app::App;
use crate::view::main::role::{RoleScope, WindowRole};
use crate::view::ui::View;
use crate::view::{ViewAction, ViewBase, ViewCtx};

/// 작업 공간이 없는 창(모달·preset의 자리). 창·GPU가 없어 `base`를 부르는 경로에는 쓰지 않는다.
struct OtherWindow;

impl crate::view::ui::sealed::Sealed for OtherWindow {}

impl View for OtherWindow {
    fn base(&self) -> &ViewBase {
        unreachable!("a stand-in window has no native window")
    }
    fn base_mut(&mut self) -> &mut ViewBase {
        unreachable!("a stand-in window has no native window")
    }
    fn handle_event(
        &mut self,
        _event: winit::event::WindowEvent,
        _ctx: &mut ViewCtx<'_>,
    ) -> ViewAction {
        unreachable!("a stand-in window receives no window event")
    }
    fn render(&mut self) {}
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// `roles` 순서로 실제 MainView 창을 열고(Main이 아니면 시험 생성자로 역할을 바꾼다) 다른 창 `others`개를 더한
/// App으로 `body`를 부른다. `body`는 연 순서대로의 창 ID(다른 창이 뒤)와 이벤트 루프를 받는다.
fn with_windows(
    roles: &[WindowRole],
    others: u64,
    body: impl FnOnce(&mut App, &[WindowId], &ActiveEventLoop),
) {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let _home = crate::test_support::IsolatedHome::new();
    let mut event_loop = crate::x11_test_loop::x11_event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    for _ in roles {
        let (state, session) = crate::state::tests::test_state();
        app.engines.park_for_test(state, session);
    }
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
        let mut ids = Vec::new();
        for role in roles {
            let id = crate::app::auto_attach::test_rig::restore_hidden_window(&mut app, active);
            if *role != WindowRole::Main {
                let view = app.view.views.remove(&id).expect("restored window");
                let view = crate::view::unbox_main(view)
                    .expect("a MainView")
                    .with_role(*role);
                app.view.views.insert(id, view);
            }
            ids.push(id);
        }
        for n in 0..others {
            let id = WindowId::from(u64::MAX / 2 + n);
            app.view.views.insert(id, Box::new(OtherWindow));
            ids.push(id);
        }
        body(&mut app, &ids, active);
    });
    assert!(body.is_none(), "the event loop never resumed");
    app.view.views.clear();
}

fn window_close(app: &mut App, id: WindowId) -> serde_json::Value {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let request: crate::ipc::protocol::JsonRpcRequest = serde_json::from_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "window.close", "params": { "id": u64::from(id) },
    }))
    .unwrap();
    let cmd = crate::ipc::server::IpcCommand::new(request, tx);
    app.ipc_step_app_methods(&cmd, &crate::ipc::caller::CallerContext::local());
    serde_json::to_value(rx.try_recv().expect("window.close answers at once")).unwrap()
}

fn targetless_kill() -> crate::ipc::protocol::JsonRpcRequest {
    serde_json::from_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "terminal.kill", "params": {},
    }))
    .unwrap()
}

const MAIN: WindowRole = WindowRole::Main;
const DISPLAY: WindowRole = WindowRole::Display;

/// 메인 창 하나와 디스플레이 윈도우 하나(둘 다 실제 MainView)와 다른 창 하나. `main_window_count`가 MainView
/// 전부를 세면 2가 나와 실패한다.
#[test]
fn main_window_count_ignores_display_windows() {
    if crate::test_support::rerun_alone(module_path!(), "main_window_count_ignores_display_windows")
    {
        return;
    }
    with_windows(&[MAIN, DISPLAY], 1, |app, ids, _| {
        let [main, display, other] = ids else {
            unreachable!()
        };
        assert_eq!(app.main_window_count(), 1);
        assert_eq!(app.workspace_window_count(), 2);
        let views = &app.view.views;
        assert!(views[main].as_main_window().is_some());
        assert!(views[display].as_main_window().is_none());
        assert!(views[display].main_in(RoleScope::Workspace).is_some());
        assert!(views[other].main_in(RoleScope::Workspace).is_none());
    });
}

#[test]
fn ipc_close_refuses_when_nothing_would_remain() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "ipc_close_refuses_when_nothing_would_remain",
    ) {
        return;
    }
    // 작업 공간 창이 디스플레이 윈도우 하나뿐이면 닫은 뒤 남는 창이 없다. 다른 창은 세지 않는다.
    with_windows(&[DISPLAY], 1, |app, ids, _| {
        let answer = window_close(app, ids[0]);
        assert_eq!(answer["error"]["code"], -32000, "{answer}");
        assert_eq!(app.workspace_window_count(), 1);
    });
}

#[test]
fn ipc_close_of_display_allowed_when_a_window_remains() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "ipc_close_of_display_allowed_when_a_window_remains",
    ) {
        return;
    }
    with_windows(&[MAIN, DISPLAY], 0, |app, ids, _| {
        let [main, display] = ids else { unreachable!() };
        app.view.focused_view_id = Some(*display);
        let answer = window_close(app, *display);
        assert_eq!(answer["result"]["closed"], true, "{answer}");
        assert_eq!(app.workspace_window_count(), 1);
        // 포커스 창이 닫히면 남은 메인 창으로 간다.
        assert_eq!(app.view.focused_view_id, Some(*main));
    });
}

/// 메인 창 하나와 디스플레이 윈도우 하나가 열려 있으면 대상 없는 요청은 포커스로 창을 고르지 않고 대상을 요구한다.
#[test]
fn targetless_ipc_refused_with_main_and_display() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "targetless_ipc_refused_with_main_and_display",
    ) {
        return;
    }
    with_windows(&[MAIN, DISPLAY], 0, |app, ids, _| {
        let refused = app
            .find_request_owner("terminal.kill", &serde_json::json!({}))
            .expect_err("two workspace windows need a target");
        assert!(refused.contains("--surface"), "{refused}");
        // 메인 창 하나만 남으면 지금처럼 포커스 경로로 넘긴다.
        app.close_main_window(ids[1], tasty_plugin_protocol::LifecycleReason::Ipc);
        assert_eq!(
            app.find_request_owner("terminal.kill", &serde_json::json!({})),
            Ok(None)
        );
    });
}

/// native owner가 Domain에 싣는 창 셈(`native_window_targets`)으로 구조 요청의 대상을 고르면, 메인 창 하나와
/// 디스플레이 윈도우 하나에서 대상 없는 요청은 대상을 요구받는다. native owner의 작업 스레드는 App의 journal·
/// services·sessions를 옮겨 가야 떠서, Domain에 넣는 값과 그 값으로 부르는 `structural_target`을 잰다.
#[test]
fn native_owner_targetless_request_refused_with_two_windows() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "native_owner_targetless_request_refused_with_two_windows",
    ) {
        return;
    }
    with_windows(&[MAIN, DISPLAY], 1, |app, ids, _| {
        app.view.focused_view_id = Some(ids[0]);
        let (windows, count, focus) = app.native_window_targets();
        assert_eq!(count, 2);
        let refused = app
            .engines
            .sessions
            .structural_target(
                windows.iter().copied(),
                count,
                focus,
                None,
                &targetless_kill(),
            )
            .expect_err("two workspace windows need a target");
        assert!(refused.contains("--surface"), "{refused}");
        // 메인 창 하나만 남으면 다중 창 거절은 없다.
        app.close_main_window(ids[1], tasty_plugin_protocol::LifecycleReason::Ipc);
        let (windows, count, focus) = app.native_window_targets();
        assert_eq!(count, 1);
        let single = app.engines.sessions.structural_target(
            windows.iter().copied(),
            count,
            focus,
            None,
            &targetless_kill(),
        );
        assert!(
            !matches!(&single, Err(message) if message.contains("--surface")),
            "{single:?}"
        );
    });
}

/// 일반 닫기·halt 중 닫기·IPC 닫기가 같은 "닫은 뒤 남는 창" 판정을 쓴다. 남는 창이 있으면 셋 다 그 창만 닫는다.
/// 남는 창이 없을 때 일반·halt 닫기는 종료 흐름(종료 확인 창)이라 판정 함수와 IPC 거절로 잰다.
#[test]
fn halt_close_uses_the_same_remaining_count() {
    if crate::test_support::rerun_alone(module_path!(), "halt_close_uses_the_same_remaining_count")
    {
        return;
    }
    with_windows(&[MAIN, DISPLAY, DISPLAY], 1, |app, ids, active| {
        let [main, first, second, other] = ids else {
            unreachable!()
        };
        assert_eq!(app.remaining_workspace_windows_after_close(*first), 2);
        // 작업 공간 창이 아닌 대상은 빼지 않는다.
        assert_eq!(app.remaining_workspace_windows_after_close(*other), 3);
        app.request_halted_close(*second, active);
        app.request_close_window(*first, active);
        assert_eq!(app.workspace_window_count(), 1);
        assert!(app.state.shutdown.is_none());
        // 남은 메인 창 하나는 닫으면 남는 창이 없다. IPC는 같은 판정으로 거절한다.
        assert_eq!(app.remaining_workspace_windows_after_close(*main), 0);
        assert!(!app.close_keeps_a_workspace_window(*main));
        let answer = window_close(app, *main);
        assert_eq!(answer["error"]["code"], -32000, "{answer}");
    });
}

/// 메인 창 A·B에서 A를 닫은 뒤 A의 닫기 요청이 늦게 오면 일반·halt 닫기 모두 아무 일도 하지 않는다. B가 남고 종료
/// 흐름(종료 확인 창·종료)에 들어가지 않으며, `window.closed`는 처음 닫기의 한 번뿐이다. 시험 App은 journal을 halt
/// 상태로 만들 수 없어 halt 경로는 그 입구 `request_halted_close`를 바로 부르고, 이벤트 큐를 거치는 앞단 분기
/// (`AppEvent::CloseWindow`·`CloseRequested`)는 이 두 입구로만 이어지므로 입구 판정 함수로 잰다.
#[test]
fn late_close_of_a_closed_window_does_nothing() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "late_close_of_a_closed_window_does_nothing",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN], 0, |app, ids, active| {
        let [a, b] = ids else { unreachable!() };
        app.plugin_manager = Some(crate::plugin::PluginManager::with_registries(
            std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            app.services.registries.file_format.clone(),
            app.services.registries.file_handler.clone(),
        ));
        let closed_notices = |app: &App| {
            let manager = app.plugin_manager.as_ref().expect("plugin manager");
            manager
                .event_bus
                .fetch(0, 64, Some("window.closed"))
                .events
                .len()
        };
        app.request_close_window(*a, active);
        assert_eq!(closed_notices(app), 1);
        assert!(!app.close_request_targets_an_open_window(*a));
        assert!(app.close_request_targets_an_open_window(*b));
        app.request_close_window(*a, active);
        app.request_halted_close(*a, active);
        assert!(app.view.views.contains_key(b));
        assert_eq!(app.workspace_window_count(), 1);
        assert!(app.state.shutdown.is_none());
        assert!(app.view.active_modal_id().is_none(), "no quit confirmation");
        assert_eq!(closed_notices(app), 1);
        // 입구를 거치지 않고 닫기를 다시 불러도 통지는 다시 나지 않는다.
        app.close_main_window(*a, tasty_plugin_protocol::LifecycleReason::User);
        assert_eq!(closed_notices(app), 1);
        assert!(app.view.views.contains_key(b));
    });
}

#[test]
fn attached_displays_follow_main_close_and_cannot_be_reassigned() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "attached_displays_follow_main_close_and_cannot_be_reassigned",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN, DISPLAY, DISPLAY], 0, |app, ids, _| {
        let [a, b, d, e] = ids else { unreachable!() };
        assert!(app.set_display_link(*a, Some(*b)).is_err());
        assert!(app.set_display_link(*d, Some(*e)).is_err());
        app.set_display_link(*d, Some(*a)).unwrap();
        assert!(app.set_display_link(*d, Some(*b)).is_err());
        app.set_display_link(*d, None).unwrap();
        app.set_display_link(*d, Some(*b)).unwrap();
        app.set_display_link(*e, Some(*b)).unwrap();
        assert_eq!(app.remaining_workspace_windows_after_close(*b), 1);
        assert_eq!(app.remaining_workspace_windows_after_close(*d), 3);
        let response = window_close(app, *b);
        assert_eq!(response["result"]["closed"], true);
        assert_eq!(app.workspace_window_count(), 1);
        assert!(app.view.views.contains_key(a));
    });
}
#[test]
fn last_group_refuses_ipc_close() {
    if crate::test_support::rerun_alone(module_path!(), "last_group_refuses_ipc_close") {
        return;
    }
    with_windows(&[MAIN, DISPLAY], 0, |app, ids, _| {
        let [m, d] = ids else { unreachable!() };
        app.set_display_link(*d, Some(*m)).unwrap();
        assert_eq!(app.remaining_workspace_windows_after_close(*m), 0);
        assert!(window_close(app, *m).get("error").is_some());
        assert_eq!(app.workspace_window_count(), 2);
    });
}

/// 대상이 주인인 플러그인 창은 함께 닫히므로 남는 창이 아니다. 주인이 없는 플러그인 창과 다른 창이 주인인
/// 플러그인 창은 남는다.
#[test]
fn owned_plugin_windows_do_not_keep_the_app_open() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "owned_plugin_windows_do_not_keep_the_app_open",
    ) {
        return;
    }
    with_windows(&[MAIN, DISPLAY, MAIN, MAIN], 0, |app, ids, _| {
        let [main, display, viewer, nested] = ids else {
            unreachable!()
        };
        app.set_display_link(*display, Some(*main)).unwrap();
        app.plugin_windows.own_for_test(*viewer, Some(*main));
        app.plugin_windows.own_for_test(*nested, Some(*viewer));
        assert_eq!(app.remaining_workspace_windows_after_close(*main), 0);
        assert_eq!(app.remaining_workspace_windows_after_close(*viewer), 2);
        let refused = window_close(app, *main);
        assert_eq!(refused["error"]["code"], -32000, "{refused}");
        assert_eq!(app.workspace_window_count(), 4);
        // 연결된 디스플레이 창이 주인인 플러그인 창도 함께 닫힌다.
        app.plugin_windows.own_for_test(*viewer, Some(*display));
        assert_eq!(app.remaining_workspace_windows_after_close(*main), 0);
        // 주인이 없는 플러그인 창은 메인 창을 닫아도 남는다.
        app.plugin_windows.own_for_test(*viewer, None);
        assert_eq!(app.remaining_workspace_windows_after_close(*main), 2);
    });
}

fn start_plugin_manager(app: &mut App) {
    app.plugin_manager = Some(crate::plugin::PluginManager::with_registries(
        std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        app.services.registries.file_format.clone(),
        app.services.registries.file_handler.clone(),
    ));
}

/// 지금까지 나간 `window.closed`의 창 ID와 사유. 순서는 보지 않는다.
fn closed_notices(app: &App) -> Vec<(u64, String)> {
    let manager = app.plugin_manager.as_ref().expect("plugin manager");
    let mut notices: Vec<_> = manager
        .event_bus
        .fetch(0, 64, Some("window.closed"))
        .events
        .iter()
        .map(|(_, event)| {
            let payload = &event.payload;
            (
                payload["window_id"].as_u64().unwrap(),
                payload["reason"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    notices.sort();
    notices
}

/// 만드는 중인 창이 정리될 때까지 이벤트 루프가 하던 대로 journal과 창 생성을 진행한다.
fn settle_pending_window(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    assert!(
        tasty_utils::test_wait::holds_by(deadline, || {
            app.poll_journal_application();
            app.poll_pending_window();
            app.pending_window.is_none()
        }),
        "the pending window never settled"
    );
}

/// `window.created`가 나간 창 ID.
fn created_windows(app: &App) -> Vec<u64> {
    let manager = app.plugin_manager.as_ref().expect("plugin manager");
    manager
        .event_bus
        .fetch(0, 64, Some("window.created"))
        .events
        .iter()
        .map(|(_, event)| event.payload["window_id"].as_u64().unwrap())
        .collect()
}

/// 만드는 중인 플러그인 창은 `window.open`이 이미 ID로 성공을 답했다. 주인 창이 먼저 닫혀 취소되면 그 ID의 닫힘을 한
/// 번 알리고, 첫 surface 준비가 성공해도 창을 열지 않는다. 취소하지 않은 같은 종류의 창은 열린다.
#[test]
fn a_cancelled_plugin_window_stays_closed_when_its_surface_becomes_ready() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_cancelled_plugin_window_stays_closed_when_its_surface_becomes_ready",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN], 0, |app, ids, active| {
        let [owner, other] = ids else { unreachable!() };
        start_plugin_manager(app);

        let opened = app.begin_plugin_window_for_test(active, Some(*other));
        settle_pending_window(app);
        assert!(app.view.views.contains_key(&opened), "the surface is ready");
        assert_eq!(created_windows(app), [u64::from(opened)]);

        let cancelled = app.begin_plugin_window_for_test(active, Some(*owner));
        assert!(app.pending_window.is_some());
        app.close_main_window(*owner, tasty_plugin_protocol::LifecycleReason::User);
        let mut expected = vec![
            (u64::from(*owner), "user".to_owned()),
            (u64::from(cancelled), "owner_closed".to_owned()),
        ];
        expected.sort();
        assert_eq!(closed_notices(app), expected);
        settle_pending_window(app);
        assert!(!app.view.views.contains_key(&cancelled), "it opened");
        assert!(app.engines.of_window(cancelled).is_none());
        assert!(!app.plugin_windows.contains(cancelled));
        assert_eq!(created_windows(app), [u64::from(opened)]);
        assert_eq!(closed_notices(app), expected);
    });
}

/// 취소한 창의 만들기가 실패로 끝나도 닫힘을 다시 알리지 않는다. 첫 surface 준비의 실패와 저장 기록에 묶이기 전의
/// 실패를 각각 일으킨다.
#[test]
fn a_failure_after_the_cancel_does_not_report_the_close_again() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_failure_after_the_cancel_does_not_report_the_close_again",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN, MAIN], 0, |app, ids, active| {
        let [first, second, _] = ids else {
            unreachable!()
        };
        start_plugin_manager(app);
        let mut expected = Vec::new();
        let finish: [(_, fn(&mut App)); 2] = [
            (first, settle_pending_window),
            (second, |app| {
                app.fail_unbound_pending_window("the test fails this window".into())
            }),
        ];
        for (owner, finish) in finish {
            // 아무도 등록하지 않은 종류라 첫 surface 준비가 실패한다.
            let pending = app.begin_plugin_window_of_kind_for_test(active, "viewer", Some(*owner));
            app.close_main_window(*owner, tasty_plugin_protocol::LifecycleReason::User);
            expected.extend([
                (u64::from(*owner), "user".to_owned()),
                (u64::from(pending), "owner_closed".to_owned()),
            ]);
            expected.sort();
            assert_eq!(closed_notices(app), expected);
            finish(app);
            assert!(app.pending_window.is_none());
            assert!(!app.view.views.contains_key(&pending));
            assert_eq!(closed_notices(app), expected);
        }
    });
}

/// 모든 창을 park하면 플러그인 창은 park하지 않고 닫는다. 등록과 주인 관계가 남지 않고, parked engine은 메인 창의
/// 것뿐이라 새 창이 이어받는 engine이 늘 메인 창의 것이다. 닫힘 통지는 창마다 한 번이다.
#[test]
fn parking_all_windows_closes_plugin_windows_and_keeps_only_the_main_engine() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "parking_all_windows_closes_plugin_windows_and_keeps_only_the_main_engine",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN, MAIN, MAIN], 0, |app, ids, _| {
        let [viewer, nested, free, main] = ids else {
            unreachable!()
        };
        start_plugin_manager(app);
        let main_engine = app.engines.of_window(*main).expect("main engine");
        app.plugin_windows.own_for_test(*viewer, Some(*main));
        app.plugin_windows.own_for_test(*nested, Some(*viewer));
        app.plugin_windows.own_for_test(*free, None);
        app.view.focused_view_id = Some(*viewer);

        app.park_all_windows();

        assert!(app.view.views.is_empty());
        assert_eq!(app.view.focused_view_id, None);
        for id in [viewer, nested, free] {
            assert!(!app.plugin_windows.contains(*id), "registration left");
        }
        assert_eq!(app.plugin_windows.owned_by(*main).count(), 0);
        assert_eq!(app.engines().parked_count(), 1);
        let (restored, _state) = app.engines_mut().unpark_first_main().expect("parked main");
        assert_eq!(restored, main_engine);
        let mut expected = vec![
            (u64::from(*viewer), "owner_closed".to_owned()),
            (u64::from(*nested), "owner_closed".to_owned()),
            (u64::from(*free), "user".to_owned()),
        ];
        expected.sort();
        assert_eq!(closed_notices(app), expected);
    });
}

/// 최소화는 플러그인 창을 닫지만 디스플레이 창은 어느 창에 연결됐든 닫지 않는다. 플러그인 창에 걸린 연결만 풀고,
/// 메인 창에 걸린 연결은 복귀할 때 함께 열리도록 남긴다.
#[test]
fn parking_all_windows_keeps_displays_linked_to_plugin_windows() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "parking_all_windows_keeps_displays_linked_to_plugin_windows",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN, DISPLAY, DISPLAY], 0, |app, ids, _| {
        let [main, viewer, on_main, on_viewer] = ids else {
            unreachable!()
        };
        start_plugin_manager(app);
        app.set_display_link(*on_main, Some(*main)).unwrap();
        app.set_display_link(*on_viewer, Some(*viewer)).unwrap();
        app.plugin_windows.own_for_test(*viewer, Some(*main));
        let engine = |app: &App, id: &WindowId| app.engines.of_window(*id).expect("window engine");
        let main_engine = engine(app, main);
        let (linked, unlinked) = (engine(app, on_main), engine(app, on_viewer));
        let mut kept = vec![main_engine, linked, unlinked];

        app.park_all_windows();

        assert!(app.view.views.is_empty());
        let mut parked: Vec<_> = app.engines.parked_engines().map(|(id, _)| id).collect();
        kept.sort();
        parked.sort();
        assert_eq!(parked, kept);
        assert_eq!(
            closed_notices(app),
            [(u64::from(*viewer), "owner_closed".to_owned())]
        );
        assert_eq!(app.display_relations.parent(linked), Some(main_engine));
        assert_eq!(app.display_relations.parent(unlinked), None);
    });
}

/// 최소화로 취소된 만드는 중인 창도 열린 창과 같은 기준의 사유로 한 번 알린다.
#[test]
fn parking_all_windows_reports_the_close_of_a_window_being_created() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "parking_all_windows_reports_the_close_of_a_window_being_created",
    ) {
        return;
    }
    with_windows(&[MAIN], 0, |app, ids, active| {
        start_plugin_manager(app);
        let mut expected = Vec::new();
        for (owner, reason) in [(Some(ids[0]), "owner_closed"), (None, "user")] {
            let pending = app.begin_plugin_window_for_test(active, owner);
            app.park_all_windows();
            assert!(!app.plugin_windows.contains(pending));
            expected.push((u64::from(pending), reason.to_owned()));
            expected.sort();
            assert_eq!(closed_notices(app), expected);
            settle_pending_window(app);
            assert!(app.view.views.is_empty());
            assert_eq!(closed_notices(app), expected);
            assert_eq!(app.engines().parked_count(), 1);
        }
    });
}
