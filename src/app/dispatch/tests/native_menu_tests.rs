//! 여는 호출이 닫힐 때까지 돌아오지 않는 네이티브 메뉴(Windows·macOS)가 열려 있는 동안의 요청 처리와,
//! 그 사이 대상이 없어진 메뉴에서 고른 항목. 메뉴 대신 둔 응답이 요청의 회신을 받은 뒤에만 닫히므로
//! 세션 스레드가 domain을 맡지 못하면 회신이 오지 않는다.

use super::closed_workspace_tests::{LIMIT, app, external, run_while_lent, workspace_ids};
use crate::app::App;
use crate::platform::native_menu::MenuOutcome;
use crate::state::PendingNativeMenu;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use winit::window::WindowId;

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

/// 창 하나와 workspace 셋이 있는 App에서 `body`를 돌린다.
fn with_window(body: impl FnOnce(&mut App, WindowId)) {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let mut body = Some(body);
    #[allow(deprecated)] // reason: 시험은 App 을 소유한 채 한 회차만 돌린다
    events.pump_events(Some(Duration::ZERO), |event, active| {
        if !matches!(event, winit::event::Event::Resumed) {
            return;
        }
        let Some(body) = body.take() else { return };
        let window =
            crate::app::attach::auto_attach::test_rig::restore_hidden_window(&mut app, active);
        for _ in 0..2 {
            run_while_lent(&mut app, "workspace.create", json!({}));
        }
        body(&mut app, window);
    });
    assert!(body.is_none(), "the window never opened");
}

/// `menu`를 연다. 열린 동안 `request`가 회신을 받으면 `choice`를 고르고 닫힌다. 회신을 돌려준다.
fn choose_after(
    app: &mut App,
    window: WindowId,
    menu: PendingNativeMenu,
    (method, params): (&str, Value),
    choice: u32,
) -> Value {
    let reply = external(app, method, params);
    let answer = Rc::new(RefCell::new(None));
    let seen = Rc::clone(&answer);
    let main = app
        .view
        .views
        .get_mut(&window)
        .and_then(|view| view.as_main_mut())
        .expect("main window");
    main.state.dialogs.pending_native_menu = Some(menu);
    // 화면을 제출하는 동안에도 요청이 처리된다. 그릴 것이 없는 프레임이면 메뉴가 열린 뒤에만 처리된다.
    main.base.state.dirty = false;
    main.menu_stub = Some(Box::new(move |items| {
        assert!(items.iter().any(|item| item.id == choice), "no such item");
        *seen.borrow_mut() = Some(reply.recv_timeout(LIMIT));
        MenuOutcome::Ready(Some(choice))
    }));
    app.redraw_main_window(window);
    let answer = answer.borrow_mut().take().expect("the menu never opened");
    let response = answer.expect("no reply while the menu was open");
    assert!(response.error.is_none(), "{response:?}");
    // 고른 항목이 낸 명령이 모두 끝날 때까지 돈다. 사용자의 닫기는 화면 갱신을 기다려 큐에 잠시 남는다.
    let settled = tasty_utils::test_wait::holds_by_every(
        std::time::Instant::now() + LIMIT,
        Duration::from_millis(1),
        |_| {
            app.dispatch_pending_intents();
            app.poll_journal_application();
            let main = app.view.views.get(&window).and_then(|view| view.as_main());
            main.expect("main window").state.pending_intents.is_empty()
                && app.journal.pending_requests().is_empty()
        },
    );
    assert!(settled, "the chosen item's command never finished");
    response.result.expect("result")
}

#[test]
fn a_request_is_answered_while_a_native_menu_is_open() {
    alone!("a_request_is_answered_while_a_native_menu_is_open");
    with_window(|app, window| {
        let ids = workspace_ids(app);
        let menu = PendingNativeMenu::SidebarBackground { x: 1.0, y: 1.0 };
        let listed = choose_after(app, window, menu, ("workspace.list", json!({})), 100);
        let rows = listed
            .as_array()
            .or_else(|| listed["workspaces"].as_array());
        assert_eq!(rows.expect("rows").len(), ids.len());
    });
}

/// 가운데 workspace의 메뉴에서 닫기를 고른다. 메뉴가 열린 동안 그 workspace가 닫혔으면 그 자리로 온 다음
/// workspace를 닫지 않는다.
#[test]
fn a_choice_for_a_workspace_closed_under_its_menu_closes_no_other() {
    alone!("a_choice_for_a_workspace_closed_under_its_menu_closes_no_other");
    with_window(|app, window| {
        let ids = workspace_ids(app);
        assert_eq!(ids.len(), 3, "{ids:?}");
        let menu = |ws_idx| PendingNativeMenu::Workspace {
            ws_idx,
            x: 1.0,
            y: 1.0,
        };
        const CLOSE: u32 = 6;
        let close = ("workspace.close", json!({ "id": ids[1] }));
        choose_after(app, window, menu(1), close, CLOSE);
        assert_eq!(workspace_ids(app), [ids[0], ids[2]]);

        // 대상이 남아 있으면 같은 항목이 그 workspace를 닫는다.
        choose_after(app, window, menu(1), ("surface.list", json!({})), CLOSE);
        assert_eq!(workspace_ids(app), [ids[0]]);
    });
}

/// 메뉴가 열린 동안 닫힌 surface의 메뉴에서 고른 항목은 아무것도 하지 않는다.
#[test]
fn a_choice_for_a_surface_closed_under_its_menu_does_nothing() {
    alone!("a_choice_for_a_surface_closed_under_its_menu_does_nothing");
    with_window(|app, window| {
        let ids = workspace_ids(app);
        let surface = {
            let engines = app.engines();
            let (_, _, engine) = engines.window_pairs().next().expect("window");
            engine
                .core
                .workspace_at(1)
                .expect("workspace")
                .all_surface_ids()[0]
        };
        const MOVE: u32 = 10;
        let menu = || PendingNativeMenu::TerminalSurface {
            surface_id: surface,
            x: 1.0,
            y: 1.0,
        };
        choose_after(app, window, menu(), ("surface.list", json!({})), MOVE);
        let slot = app
            .view
            .views
            .get(&window)
            .and_then(|view| view.as_main())
            .expect("main window")
            .state
            .move_slot
            .clone();
        assert!(slot.get().is_some(), "the item marks a live surface");
        slot.set(None);

        let close = ("workspace.close", json!({ "id": ids[1] }));
        choose_after(app, window, menu(), close, MOVE);
        assert!(slot.get().is_none());
    });
}
