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
pub(in crate::app) fn with_windows(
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
            let id =
                crate::app::attach::auto_attach::test_rig::restore_hidden_window(&mut app, active);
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
fn linked_displays_restack_immediately_on_x11() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "linked_displays_restack_immediately_on_x11",
    ) {
        return;
    }
    with_windows(&[MAIN, DISPLAY, DISPLAY, MAIN], 0, |app, ids, _| {
        let [main, first, second, other] = ids else {
            unreachable!()
        };
        app.set_display_link(*first, Some(*main)).unwrap();
        app.set_display_link(*second, Some(*main)).unwrap();
        app.restack_linked_displays(*second);
        app.restack_linked_displays(*other);
        assert!(app.display_relations.restack_requests.is_empty());

        // 이벤트 루프를 다시 돌리기 전에 재배치 요청과 최근 포커스 순서를 확인한다.
        app.restack_linked_displays(*main);
        assert_eq!(
            app.display_relations.restack_requests,
            [(*second, *main), (*first, *main)]
        );
    });
}

#[test]
fn display_restore_restacks_only_current_links_below_their_main() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "display_restore_restacks_only_current_links_below_their_main",
    ) {
        return;
    }
    with_windows(&[MAIN, DISPLAY, DISPLAY, MAIN], 0, |app, ids, _| {
        let &[main, first, second, other] = ids else {
            unreachable!()
        };
        app.set_display_link(first, Some(main)).unwrap();
        app.set_display_link(second, Some(main)).unwrap();
        app.minimize_group(other, true);
        app.minimize_group(other, false);
        assert!(app.display_relations.restack_requests.is_empty());

        app.minimize_group(main, true);
        assert!(app.display_relations.restack_requests.is_empty());
        app.view.focused_view_id = Some(other);
        app.restack_linked_displays(other);
        app.minimize_group(main, false);
        assert_eq!(app.view.focused_view_id, Some(other));
        assert_eq!(
            std::mem::take(&mut app.display_relations.restack_requests),
            [(first, main), (second, main)]
        );

        app.minimize_group(main, true);
        app.set_display_link(first, None).unwrap();
        app.minimize_group(main, false);
        assert_eq!(
            std::mem::take(&mut app.display_relations.restack_requests),
            [(second, main)]
        );

        app.minimize_group(main, true);
        app.set_display_link(second, None).unwrap();
        app.minimize_group(main, false);
        assert!(app.display_relations.restack_requests.is_empty());

        app.minimize_group(main, true);
        app.set_display_link(first, Some(main)).unwrap();
        app.minimize_group(main, false);
        assert_eq!(app.display_relations.restack_requests, [(first, main)]);
    });
}

#[test]
fn display_restore_preserves_user_focus_order_across_program_focus() {
    use crate::app::display::relay::Origin;

    if crate::test_support::rerun_alone(
        module_path!(),
        "display_restore_preserves_user_focus_order_across_program_focus",
    ) {
        return;
    }
    with_windows(&[MAIN, DISPLAY, DISPLAY, MAIN], 0, |app, ids, _| {
        let &[main, first, second, other] = ids else {
            unreachable!()
        };
        for display in [first, second] {
            app.set_display_link(display, Some(main)).unwrap();
            app.relay_focus(display);
            app.restack_linked_displays(display);
        }
        app.mark_program_focus(first, Origin::Reaction);
        app.restack_linked_displays(first);
        app.relay_focus(first);
        app.minimize_group(main, true);
        app.minimize_group(main, false);
        assert_eq!(
            std::mem::take(&mut app.display_relations.restack_requests),
            [(first, main), (second, main)]
        );

        // 두 번째 창이 복원으로 포커스를 받아도 선택 순서는 유지된다.
        app.relay_focus(other);
        app.restack_linked_displays(second);
        app.relay_focus(second);
        app.restack_linked_displays(main);
        assert_eq!(
            std::mem::take(&mut app.display_relations.restack_requests),
            [(first, main), (second, main)]
        );

        // 이후 사용자가 두 번째 창을 직접 선택하면 순서가 바뀐다.
        app.relay_blur(second);
        app.restack_linked_displays(second);
        app.minimize_group(main, true);
        app.minimize_group(main, false);
        assert_eq!(
            app.display_relations.restack_requests,
            [(second, main), (first, main)]
        );
    });
}

#[test]
fn display_restore_only_returns_focus_to_an_available_main() {
    use crate::app::display::relations::should_return_focus;

    assert!(should_return_focus(true, false, true, false));
    assert!(!should_return_focus(false, false, true, false));
    assert!(!should_return_focus(true, true, true, false));
    assert!(!should_return_focus(true, false, false, false));
    assert!(!should_return_focus(true, false, true, true));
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

/// 만들기에 실패한 플러그인 창은 `window.open`이 이미 ID로 성공을 답했으므로 그 ID의 닫힘을 한 번 알린다. 첫 surface
/// 준비의 실패와 저장 기록에 묶이기 전의 실패를 각각 일으킨다.
#[test]
fn a_plugin_window_that_fails_to_open_reports_its_close_once() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_plugin_window_that_fails_to_open_reports_its_close_once",
    ) {
        return;
    }
    with_windows(&[MAIN], 0, |app, ids, active| {
        start_plugin_manager(app);
        let mut expected = Vec::new();
        let finish: [fn(&mut App); 2] = [settle_pending_window, |app| {
            app.fail_unbound_pending_window("the test fails this window".into())
        }];
        for finish in finish {
            let pending = app.begin_plugin_window_of_kind_for_test(active, "viewer", Some(ids[0]));
            assert_eq!(closed_notices(app), expected);
            finish(app);
            assert!(app.pending_window.is_none());
            assert!(!app.plugin_windows.contains(pending));
            expected.push((u64::from(pending), "crash".to_owned()));
            expected.sort();
            assert_eq!(closed_notices(app), expected);
        }
    });
}

/// 스스로 닫기를 요청한 플러그인 창은 버튼으로 닫을 때처럼 등록을 지우고 알린다. 메인 창이면 그 창이 주인인 플러그인
/// 창도 닫는다.
#[test]
fn a_window_that_closes_itself_ends_its_plugin_windows() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_window_that_closes_itself_ends_its_plugin_windows",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN, MAIN, MAIN], 0, |app, ids, _| {
        let [main, _, viewer, owned] = ids else {
            unreachable!()
        };
        start_plugin_manager(app);
        app.plugin_windows.own_for_test(*viewer, None);
        app.plugin_windows.own_for_test(*owned, Some(*main));

        app.close_self_requesting_window(*viewer);
        assert!(!app.plugin_windows.contains(*viewer));
        assert!(!app.view.views.contains_key(viewer));
        let mut expected = vec![(u64::from(*viewer), "user".to_owned())];
        assert_eq!(closed_notices(app), expected);

        app.close_self_requesting_window(*main);
        assert!(!app.plugin_windows.contains(*owned));
        assert!(!app.view.views.contains_key(owned));
        expected.push((u64::from(*owned), "owner_closed".to_owned()));
        expected.sort();
        assert_eq!(closed_notices(app), expected);
        assert_eq!(app.workspace_window_count(), 1);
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

/// 구독자에게 나간 이벤트를 나간 순서대로 돌려준다. `shown`에 적은 이벤트의 그 필드만 본다.
fn told(app: &App, shown: &[(&str, &str)]) -> Vec<(String, u64)> {
    let manager = app.plugin_manager.as_ref().expect("plugin manager");
    let fetched = manager.event_bus.fetch(0, 256, None);
    assert!(!fetched.truncated);
    fetched
        .events
        .iter()
        .filter_map(|(_, event)| {
            let (_, field) = shown.iter().find(|(key, _)| *key == event.key)?;
            let value = event.payload[*field].as_u64().unwrap_or_default();
            Some((event.key.clone(), value))
        })
        .collect()
}

/// 이 시험이 쌓거나 일으킨 이벤트. 값은 이벤트가 가리키는 surface·창·탭이다.
fn told_around_close(app: &App) -> Vec<(String, u64)> {
    told(
        app,
        &[
            ("ime.composition_start", "surface_id"),
            ("ime.composition_end", "surface_id"),
            ("surface.closed", "surface_id"),
            ("surface.resized", "surface_id"),
            ("window.closed", "window_id"),
            ("tab.renamed", "tab_id"),
            ("tool.invoked", "tool_id"),
        ],
    )
}

/// 창을 닫을 때 engine이 가는 길.
#[derive(Clone, Copy, PartialEq, Debug)]
enum CloseRoute {
    /// 저장 기록을 은퇴시킨다.
    Retire,
    /// 레이아웃을 남긴다.
    Preserve,
    /// 저장 기록에 묶이지 않아 바로 해제한다.
    Release,
}

impl CloseRoute {
    /// 이 창의 engine이 닫을 때 이 길로 가게 한다.
    fn take(
        self,
        session: &mut crate::runtime::engine::engine_session::EngineSession,
        stream: &str,
    ) {
        session.runtime.settings.general.restore_layout = self == Self::Preserve;
        session.journal_binding = (self != Self::Release).then(|| {
            crate::runtime::journaling::journal_product::EngineBinding {
                journal_id: "journal".into(),
                stream: stream.into(),
                incarnation: 1,
                runtime_epoch: 1,
                published_cut: Some(1),
                revision: Some(1),
            }
        });
    }
}

/// 조합 중인 창을 `route`로 닫는다. 창 상태는 바로 버려지지만 조합의 끝은 한 번 나가야 한다. engine과 창에 쌓여 있던
/// 이벤트, 조합의 시작과 끝, 창의 닫힘 순서로 나간다. 시작이 먼저 나간 창과 시작도 아직 나가지 않은 창을 차례로
/// 닫는다.
fn close_composing_windows(route: CloseRoute) {
    with_windows(&[MAIN, MAIN, MAIN], 0, |app, ids, active| {
        start_plugin_manager(app);
        let mut expected = Vec::new();
        for (id, start_told) in [(ids[0], true), (ids[1], false)] {
            let engine = app.engines.of_window(id).expect("window engine");
            let session = app.engines.session_mut(engine).expect("session");
            route.take(session, &format!("slot-{start_told}"));
            let workspace = session.core_state.workspace_at(0).unwrap();
            let surface = workspace.all_surface_ids()[0];
            let main = app
                .view
                .views
                .get_mut(&id)
                .and_then(|view| view.main_in_mut(RoleScope::Workspace))
                .expect("a MainView");
            crate::view::main::keys::ime_events::tests::compose(
                &mut main.state,
                &session.borrow_mut().read(),
                crate::state::focusing::input_destination::InputDestination::Terminal(surface),
            );
            let start = ("ime.composition_start".to_owned(), u64::from(surface));
            if start_told {
                app.dispatch_pending_host_events();
                expected.push(start.clone());
            }
            assert_eq!(told_around_close(app), expected);
            let earlier = crate::state::PendingHostEvent::TabRenamed {
                tab_id: surface + 1_000,
                title: "renamed".into(),
                user_direct: false,
            };
            let session = app.engines.session_mut(engine).expect("session");
            session.borrow_mut().enqueue_host_event(earlier);
            let closed = crate::core::host_event::PendingSurfaceClosed {
                surface_id: surface + 2_000,
                kind: None,
                is_user_close: true,
            };
            session.runtime.pending_lifecycle_events.push(closed);
            let tool = crate::state::PendingHostEvent::ToolInvoked {
                tool_id: "setup".into(),
                plugin_id: None,
            };
            let view = app.view.views.get_mut(&id).expect("the window");
            let main = view.main_in_mut(RoleScope::Workspace).expect("a MainView");
            main.state.pending_host_events.push(tool);
            expected.push(("surface.closed".into(), u64::from(surface) + 2_000));
            expected.push(("tab.renamed".into(), u64::from(surface) + 1_000));
            if !start_told {
                expected.push(start);
            }
            expected.extend([
                ("tool.invoked".to_owned(), 0),
                ("ime.composition_end".to_owned(), u64::from(surface)),
                ("window.closed".to_owned(), u64::from(id)),
            ]);

            app.request_close_window(id, active);
            assert!(!app.view.views.contains_key(&id));
            assert_eq!(told_around_close(app), expected);
            assert!(app.engines.is_retiring_display(engine));
            let preserved = app.engines.preserved_closes();
            assert_eq!(
                preserved.iter().any(|(kept, ..)| *kept == engine),
                route == CloseRoute::Preserve
            );
            assert_eq!(
                app.engines.releasing_ids().contains(&engine),
                route == CloseRoute::Release
            );
            app.dispatch_pending_host_events();
            app.dispatch_pending_host_events();
            assert_eq!(told_around_close(app), expected);
        }
    });
}

#[test]
fn closing_a_window_that_retires_ends_its_composition_once() {
    if !crate::test_support::rerun_alone(
        module_path!(),
        "closing_a_window_that_retires_ends_its_composition_once",
    ) {
        close_composing_windows(CloseRoute::Retire);
    }
}

#[test]
fn closing_a_window_that_keeps_its_layout_ends_its_composition_once() {
    if !crate::test_support::rerun_alone(
        module_path!(),
        "closing_a_window_that_keeps_its_layout_ends_its_composition_once",
    ) {
        close_composing_windows(CloseRoute::Preserve);
    }
}

#[test]
fn closing_an_unbound_window_ends_its_composition_once() {
    if !crate::test_support::rerun_alone(
        module_path!(),
        "closing_an_unbound_window_ends_its_composition_once",
    ) {
        close_composing_windows(CloseRoute::Release);
    }
}

/// 창을 닫으며 먼저 내는 발행은 다른 창의 조합을 확인하지 않는다. 다른 창이 아직 보지 못한 기록은 다음 발행까지
/// 남아 그 조합을 끝내고, 그 뒤에는 쌓이지 않는다.
#[test]
fn closing_a_window_keeps_what_other_windows_have_not_seen() {
    use crate::state::focusing::input_destination::InputDestination;
    if crate::test_support::rerun_alone(
        module_path!(),
        "closing_a_window_keeps_what_other_windows_have_not_seen",
    ) {
        return;
    }
    const GONE: u32 = 9_999;
    with_windows(&[MAIN, MAIN, MAIN], 0, |app, ids, active| {
        start_plugin_manager(app);
        let compose = |app: &mut App, id: WindowId, gone: bool| {
            let engine = app.engines.of_window(id).expect("window engine");
            let session = app.engines.session_mut(engine).expect("session");
            let workspace = session.core_state.workspace_at(0).unwrap();
            let surface = if gone {
                GONE
            } else {
                workspace.all_surface_ids()[0]
            };
            let view = app.view.views.get_mut(&id).expect("the window");
            let main = view.main_in_mut(RoleScope::Workspace).expect("a MainView");
            crate::view::main::keys::ime_events::tests::compose(
                &mut main.state,
                &session.borrow_mut().read(),
                InputDestination::Terminal(surface),
            );
            if gone {
                session.runtime.departed_surfaces.push(surface);
            } else {
                session.runtime.input_target_changes.note(surface);
            }
            (engine, surface)
        };
        let (changed_engine, changed) = compose(app, ids[1], false);
        let (gone_engine, _) = compose(app, ids[2], true);
        app.request_close_window(ids[0], active);
        app.dispatch_pending_host_events();
        let mut told = told_around_close(app);
        assert_eq!(told.remove(0), ("window.closed".into(), u64::from(ids[0])));
        told.sort();
        let mut expected = Vec::new();
        for key in ["ime.composition_end", "ime.composition_start"] {
            let surfaces = [changed, GONE].map(|surface| (key.to_owned(), u64::from(surface)));
            expected.extend(surfaces);
        }
        assert_eq!(told, expected);
        let session = app.engines.session_mut(changed_engine).expect("session");
        assert!(!session.runtime.input_target_changes.since(changed, 0));
        let session = app.engines.session_mut(gone_engine).expect("session");
        assert_eq!(session.runtime.departed_surfaces, Vec::<u32>::new());
    });
}

/// 창의 첫 surface와 그 engine.
fn first_surface(
    app: &App,
    id: WindowId,
) -> (crate::runtime::engine::engine_session::EngineId, u32) {
    let engine = app.engines.of_window(id).expect("window engine");
    let core = app.engines.get(engine).expect("session").core;
    let workspace = core.workspace_at(0).expect("workspace");
    (engine, workspace.all_surface_ids()[0])
}

fn renamed(tab_id: u32) -> crate::state::PendingHostEvent {
    crate::state::PendingHostEvent::TabRenamed {
        tab_id,
        title: "renamed".into(),
        user_direct: false,
    }
}

/// 닫힌 surface의 알림을 빼면 닫는 창의 이벤트만 먼저 나간다. 다른 창은 일부 이벤트가 아직 창의 큐에 있으므로, 그
/// engine의 큐와 기한이 된 크기를 앞당기면 그 창 안의 순서가 바뀐다. 앱 전체 큐도 정규 발행에서 나간다. 닫는 창이
/// 앞선 engine이든 뒤선 engine이든 같다.
#[test]
fn closing_a_window_keeps_the_order_of_other_windows() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "closing_a_window_keeps_the_order_of_other_windows",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN, MAIN, MAIN], 0, |app, ids, active| {
        start_plugin_manager(app);
        app.dispatch_pending_host_events();
        let mut expected = told_around_close(app);
        assert!(expected.is_empty(), "{expected:?}");
        for (stays, closes) in [(ids[1], ids[0]), (ids[2], ids[3])] {
            let mut tabs = Vec::new();
            for (id, tab) in [(stays, 1_000), (closes, 2_000)] {
                let (engine, surface) = first_surface(app, id);
                let session = app.engines.session_mut(engine).expect("session");
                session.borrow_mut().enqueue_host_event(renamed(tab));
                let closed = crate::core::host_event::PendingSurfaceClosed {
                    surface_id: tab,
                    kind: None,
                    is_user_close: true,
                };
                session.runtime.pending_lifecycle_events.push(closed);
                let view = app.view.views.get_mut(&id).expect("the window");
                let main = view.main_in_mut(RoleScope::Workspace).expect("a MainView");
                crate::view::main::keys::ime_events::tests::compose(
                    &mut main.state,
                    &session.borrow_mut().read(),
                    crate::state::focusing::input_destination::InputDestination::Terminal(surface),
                );
                tabs.push((engine, surface));
            }
            let [(engine, surface), (closing, closing_surface)] = tabs[..] else {
                unreachable!()
            };
            // 간격이 이미 지난, 알리지 않은 크기.
            let before = std::time::Instant::now() - std::time::Duration::from_secs(1);
            let session = app.engines.session_mut(engine).expect("session");
            let sizes = &mut session.runtime.surface_sizes;
            for width in [800, 700, 600] {
                drop(sizes.observe(surface, (width, 600), before));
            }
            assert!(sizes.next_due().is_some());
            app.state.pending_host_events.push(renamed(3_000));

            app.request_close_window(closes, active);
            // 닫힌 surface의 알림은 engine 순서로 나간다. 정규 발행에서도 다른 이벤트보다 먼저다.
            let mut closed = [(engine, 1_000), (closing, 2_000)];
            closed.sort();
            expected.extend(closed.map(|(_, id)| ("surface.closed".to_owned(), id)));
            expected.extend([
                ("tab.renamed".to_owned(), 2_000),
                ("ime.composition_start".to_owned(), closing_surface.into()),
                ("ime.composition_end".to_owned(), closing_surface.into()),
                ("window.closed".to_owned(), closes.into()),
            ]);
            assert_eq!(told_around_close(app), expected);

            app.dispatch_pending_host_events();
            expected.extend([
                ("tab.renamed".to_owned(), 3_000),
                ("tab.renamed".to_owned(), 1_000),
                ("ime.composition_start".to_owned(), surface.into()),
                ("surface.resized".to_owned(), surface.into()),
            ]);
            assert_eq!(told_around_close(app), expected);
            app.dispatch_pending_host_events();
            assert_eq!(told_around_close(app), expected);
        }
    });
}

/// 간격 안에 크기를 두 번 바꾼 창을 바로 닫으면 마지막 크기가 닫기 통지보다 먼저 한 번 나간다. 쌓인 다른 이벤트가 없어
/// engine을 바로 해제할 수 있는 길에서도 같다. 닫힌 surface의 크기는 내지 않는다.
fn close_resized_window(route: CloseRoute) {
    with_windows(&[MAIN, MAIN], 0, |app, ids, active| {
        start_plugin_manager(app);
        let (engine, surface) = first_surface(app, ids[0]);
        let session = app.engines.session_mut(engine).expect("session");
        route.take(session, "slot");
        let now = std::time::Instant::now();
        for width in [800, 700, 600] {
            for id in [surface, 9_999] {
                let sizes = &mut session.runtime.surface_sizes;
                if let Some(event) = sizes.observe(id, (width, 600), now) {
                    session.borrow_mut().enqueue_host_event(event);
                }
            }
        }
        let shown = [
            ("surface.resized", "width_px"),
            ("window.closed", "window_id"),
        ];
        // 먼저 알린 크기만 내보내고, 마지막 크기는 간격을 기다리게 둔다.
        let events =
            crate::app::dispatch::host_events::take_current_host_events(&mut session.borrow_mut());
        assert!(events.iter().any(|event| matches!(
            event,
            crate::state::PendingHostEvent::SurfaceResized { width_px: 700, .. }
        )));
        assert!(session.runtime.surface_sizes.next_due().is_some());

        app.request_close_window(ids[0], active);
        let expected = [
            ("surface.resized".to_owned(), 600),
            ("window.closed".to_owned(), u64::from(ids[0])),
        ];
        assert_eq!(told(app, &shown), expected);
        app.dispatch_pending_host_events();
        assert_eq!(told(app, &shown), expected);
    });
}

#[test]
fn closing_a_window_that_retires_tells_its_last_size_first() {
    if !crate::test_support::rerun_alone(
        module_path!(),
        "closing_a_window_that_retires_tells_its_last_size_first",
    ) {
        close_resized_window(CloseRoute::Retire);
    }
}

#[test]
fn closing_a_window_that_keeps_its_layout_tells_its_last_size_first() {
    if !crate::test_support::rerun_alone(
        module_path!(),
        "closing_a_window_that_keeps_its_layout_tells_its_last_size_first",
    ) {
        close_resized_window(CloseRoute::Preserve);
    }
}

#[test]
fn closing_an_unbound_window_tells_its_last_size_first() {
    if !crate::test_support::rerun_alone(
        module_path!(),
        "closing_an_unbound_window_tells_its_last_size_first",
    ) {
        close_resized_window(CloseRoute::Release);
    }
}

/// 다른 창에서 옮겨 온 surface의 생성 알림이 아직 그 창의 engine 큐에 있으면, 창을 닫아도 프로세스의 시작과 종료를
/// 먼저 내지 않는다. 정규 발행에서 생성 뒤에 나간다.
#[test]
fn closing_a_window_holds_a_process_whose_creation_waits_elsewhere() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "closing_a_window_holds_a_process_whose_creation_waits_elsewhere",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN, MAIN, MAIN], 0, |app, ids, active| {
        use crate::state::PendingHostEvent as E;
        start_plugin_manager(app);
        app.dispatch_pending_host_events();
        let shown = [
            ("surface.created", "surface_id"),
            ("process.started", "surface_id"),
            ("process.exited", "surface_id"),
            ("window.closed", "window_id"),
        ];
        let mut expected = told(app, &shown);
        for (made, closes) in [(ids[1], ids[0]), (ids[2], ids[3])] {
            let (maker, _) = first_surface(app, made);
            let (engine, surface) = first_surface(app, closes);
            let session = app.engines.session_mut(maker).expect("session");
            session.borrow_mut().enqueue_host_event(E::SurfaceCreated {
                surface_id: surface,
                kind: "terminal",
                tab_id: 1,
                pane_id: 1,
                workspace_id: 1,
                created_by_plugin: None,
            });
            let session = app.engines.session_mut(engine).expect("session");
            let generation = session.runtime.terminals.generation(surface).expect("live");
            for event in [
                E::ProcessStarted {
                    surface_id: surface,
                    generation,
                    pid: 1,
                    command: crate::core::host_event::Unlogged("/bin/sh".into()),
                },
                E::ProcessExited {
                    surface_id: surface,
                    exit_code: Some(1),
                },
            ] {
                session.borrow_mut().enqueue_host_event(event);
            }

            app.request_close_window(closes, active);
            expected.push(("window.closed".to_owned(), closes.into()));
            assert_eq!(told(app, &shown), expected);
            app.dispatch_pending_host_events();
            for key in ["surface.created", "process.started", "process.exited"] {
                expected.push((key.to_owned(), surface.into()));
            }
            assert_eq!(told(app, &shown), expected);
        }
    });
}

/// 조합 중인 surface가 다른 engine으로 옮겨 간 직후 그 창을 닫아도, 쌓인 시작과 끝이 닫기 통지보다 먼저 나간다.
#[test]
fn closing_a_window_tells_a_composition_whose_surface_moved_away() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "closing_a_window_tells_a_composition_whose_surface_moved_away",
    ) {
        return;
    }
    with_windows(&[MAIN, MAIN], 0, |app, ids, active| {
        start_plugin_manager(app);
        const MOVED: u32 = 201;
        let (state, session) = crate::state::tests::two_pane_fixture();
        assert!(session.core_state.has_surface(MOVED));
        app.engines.park_for_test(state, session);
        let (engine, _) = first_surface(app, ids[0]);
        let session = app.engines.session_mut(engine).expect("session");
        assert!(!session.core_state.has_surface(MOVED));
        let view = app.view.views.get_mut(&ids[0]).expect("the window");
        let main = view.main_in_mut(RoleScope::Workspace).expect("a MainView");
        crate::view::main::keys::ime_events::tests::compose(
            &mut main.state,
            &session.borrow_mut().read(),
            crate::state::focusing::input_destination::InputDestination::Terminal(MOVED),
        );
        app.request_close_window(ids[0], active);
        let expected = [
            ("ime.composition_start".to_owned(), u64::from(MOVED)),
            ("ime.composition_end".to_owned(), u64::from(MOVED)),
            ("window.closed".to_owned(), u64::from(ids[0])),
        ];
        assert_eq!(told_around_close(app), expected);
        app.dispatch_pending_host_events();
        assert_eq!(told_around_close(app), expected);
    });
}

/// 새 창을 여는 `window.open`은 없는 폴더를 `cwd`로 받으면 오류를 한 번 답하고 창을 만들지 않는다. 이미 열린 단일
/// 인스턴스 창은 새로 만들지 않으므로 같은 인자로도 그 창의 ID를 답한다.
#[test]
fn a_missing_cwd_refuses_a_new_plugin_window_but_not_the_open_one() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_missing_cwd_refuses_a_new_plugin_window_but_not_the_open_one",
    ) {
        return;
    }
    use tasty_utils::local_path::LocalPathExt;
    const PLUGIN: &str = "com.example.viewer";
    with_windows(&[MAIN, MAIN], 0, |app, ids, active| {
        start_plugin_manager(app);
        let manager = app.plugin_manager.as_mut().expect("plugin manager");
        let manifest = toml::from_str(&format!(
            "manifest_version = 1\nid = \"{PLUGIN}\"\nname = \"Viewer\"\nversion = \"1.0.0\"\n\
             api_version = \"{}\"\n[entry]\ntype = \"process\"\ncommand = \"echo\"\n\
             [[surface_kinds]]\nkind = \"viewer\"\ndisplay_name_i18n_key = \"surface.kind.viewer\"\n",
            crate::plugin::manifest::HOST_API_VERSION
        ))
        .expect("manifest");
        manager.install_packages_for_test(vec![tasty_host_plugin::PluginPackage {
            dir: std::path::PathBuf::from("/nonexistent/viewer"),
            manifest,
        }]);
        let stub = manager.attach_caller_stub_for_test(PLUGIN);
        let mut kind = crate::runtime::surfaces::surface_registry::test_definition("viewer");
        kind.source = crate::runtime::surfaces::surface_registry::KindSource::Plugin(PLUGIN.into());
        let (engine, _) = first_surface(app, ids[0]);
        let session = app.engines.session_mut(engine).expect("session");
        session.borrow_mut().runtime.surface_registry.register(kind);

        let call = |app: &mut App, id, method: &str, params| {
            let manager = app.plugin_manager.as_mut().expect("plugin manager");
            manager.queue_plugin_call_for_test(PLUGIN, id, method, params);
            for call in manager.take_pending_plugin_calls() {
                app.plugin_window_request(call);
            }
            app.open_queued_plugin_windows_for_test(active);
            stub.drain_requests()
                .into_iter()
                .filter(|(method, _)| method == "ipc.result")
                .map(|(_, reply)| reply)
                .collect::<Vec<_>>()
        };
        let declaration = serde_json::json!({
            "id": "document", "kind": "viewer", "title_i18n_key": "viewer.document",
        });
        let declared = call(app, 1, "window.declare", declaration);
        assert_eq!(declared.len(), 1);
        assert_eq!(declared[0]["result"], serde_json::json!({}), "{declared:?}");

        let folder = tempfile::tempdir().expect("temporary folder");
        let missing = folder.path().join_local("missing");
        let open = serde_json::json!({"id": "document", "params": {"cwd": missing}});
        let refused = call(app, 2, "window.open", open.clone());
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert_eq!(refused[0]["call_id"], 2);
        assert_eq!(
            refused[0]["error"],
            format!("cwd does not exist: {}", missing.display())
        );
        assert!(app.plugin_windows.creating.is_none());
        assert!(app.pending_window.is_none());
        assert_eq!(app.view.views.len(), 2);

        app.plugin_windows.own_for_test(ids[1], None);
        let reused = call(app, 3, "window.open", open);
        assert_eq!(reused.len(), 1, "{reused:?}");
        assert_eq!(
            reused[0]["result"],
            serde_json::json!({"window_id": u64::from(ids[1])}),
            "{reused:?}"
        );
        assert!(app.pending_window.is_none());
        assert_eq!(app.view.views.len(), 2);
    });
}

/// 밀린 입력을 버리며 분할선 끌기를 취소하면 되돌린 크기를 바로 내고 다시 그린다. 끌고 있지 않으면 아무것도 하지 않는다.
#[test]
fn cancelling_a_divider_drag_sends_the_restored_size_at_once() {
    use crate::app::frame::frame_effect::{FrameEffect, GeometryEffect};

    if crate::test_support::rerun_alone(
        module_path!(),
        "cancelling_a_divider_drag_sends_the_restored_size_at_once",
    ) {
        return;
    }
    with_windows(&[MAIN], 0, |app, ids, _| {
        let main = app
            .view
            .views
            .get_mut(&ids[0])
            .and_then(|view| view.as_main_mut())
            .expect("main window");
        let boundaries = |main: &mut crate::view::main::MainView| {
            main.state
                .take_pending_intents()
                .into_iter()
                .filter(|intent| {
                    matches!(
                        intent.body,
                        crate::intent::Intent::Frame(FrameEffect::Geometry(
                            GeometryEffect::DragBoundary
                        ))
                    )
                })
                .count()
        };
        main.state.take_pending_intents();
        main.base.state.dirty = false;
        main.cancel_divider_drag();
        assert_eq!(boundaries(main), 0);
        assert!(!main.base.state.dirty);

        let zero = tasty_model::PhysicalPx(0.0);
        main.dragging_divider = Some(crate::view::main::pointer::divider_drag::DividerDrag {
            info: tasty_model::DividerInfo {
                direction: tasty_model::SplitDirection::Vertical,
                split_rect: tasty_model::PhysicalRect {
                    x: zero,
                    y: zero,
                    width: zero,
                    height: zero,
                },
            },
            sequence: 1,
        });
        main.cancel_divider_drag();
        assert!(main.dragging_divider.is_none());
        assert_eq!(boundaries(main), 1);
        assert!(main.base.state.dirty);
    });
}
