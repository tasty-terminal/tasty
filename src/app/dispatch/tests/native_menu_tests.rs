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
    with_event_loop(|app, _, window| body(app, window));
}

/// [`with_window`]와 같고, 창 사건을 App의 입구로 보낼 수 있게 이벤트 루프도 넘긴다.
fn with_event_loop(body: impl FnOnce(&mut App, &winit::event_loop::ActiveEventLoop, WindowId)) {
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
        body(&mut app, active, window);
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
    settle(app, window);
    response.result.expect("result")
}

/// 고른 항목이 낸 명령이 모두 끝날 때까지 돈다.
fn settle(app: &mut App, window: WindowId) {
    // 사용자의 닫기는 화면 갱신을 기다려 큐에 잠시 남는다.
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
        let menu = || PendingNativeMenu::Workspace {
            workspace_id: ids[1],
            x: 1.0,
            y: 1.0,
        };
        const CLOSE: u32 = 6;
        let close = ("workspace.close", json!({ "id": ids[1] }));
        choose_after(app, window, menu(), close, CLOSE);
        assert_eq!(workspace_ids(app), [ids[0], ids[2]]);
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

fn main_view(app: &mut App, window: WindowId) -> &mut crate::view::MainView {
    let view = app.view.views.get_mut(&window).expect("window");
    view.as_main_mut().expect("main window")
}

/// 사이드바와 탭 바가 모두 보이는 크기로 키운다.
fn enlarge(app: &mut App, window: WindowId) {
    let size = winit::dpi::PhysicalSize::new(1000, 700);
    let resized = tasty_utils::test_wait::holds_by_every(
        std::time::Instant::now() + LIMIT,
        Duration::from_millis(5),
        |_| {
            let winit = &main_view(app, window).base.winit;
            // 이유: 바로 바뀐 크기를 돌려주기도 하지만 여기서는 실제 창 크기만 본다.
            let _ = winit.request_inner_size(size);
            winit.inner_size() == size
        },
    );
    assert!(resized, "the window never took its size");
    app.resize_main_surface(window);
}

/// `done`이 될 때까지 다시 그린다. 제출하지 않고 건너뛰는 프레임이 있어 횟수로 세지 않는다.
fn draw_until(app: &mut App, window: WindowId, mut done: impl FnMut(&mut App) -> bool) {
    use crate::view::ui::View as _;
    let drawn = tasty_utils::test_wait::holds_by_every(
        std::time::Instant::now() + LIMIT,
        Duration::from_millis(5),
        |_| {
            main_view(app, window).mark_dirty();
            app.redraw_main_window(window);
            done(app)
        },
    );
    assert!(drawn, "the window was never drawn");
}

/// `widget` 위에 포인터를 올리고 그 자리를 돌려준다.
fn hover(app: &mut App, window: WindowId, widget: egui::Id) -> egui::Pos2 {
    enlarge(app, window);
    // 앞선 요청으로 자리가 옮겨지는 중일 수 있어 올라갈 때까지 지금 자리를 따라간다.
    let mut at = egui::Pos2::ZERO;
    draw_until(app, window, |app| {
        let ctx = &main_view(app, window).base.gpu.egui_ctx;
        let Some(drawn) = ctx.read_response(widget) else {
            return false;
        };
        let here = drawn.rect.center();
        if drawn.hovered() && here == at {
            return true;
        }
        at = here;
        push(app, window, egui::Event::PointerMoved(at));
        false
    });
    at
}

fn push(app: &mut App, window: WindowId, event: egui::Event) {
    let main = main_view(app, window);
    main.base.gpu.egui_input_events_mut().push(event);
}

/// 버튼을 누르거나 떼고, 그것을 받은 화면이 제출될 때까지 그린다.
fn set_button(
    app: &mut App,
    window: WindowId,
    pos: egui::Pos2,
    button: egui::PointerButton,
    pressed: bool,
) {
    push(
        app,
        window,
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    );
    present(app, window);
    let ctx = &main_view(app, window).base.gpu.egui_ctx;
    assert_eq!(ctx.input(|i| i.pointer.button_down(button)), pressed);
}

/// 화면 하나를 새로 그려 제출한다.
fn present(app: &mut App, window: WindowId) {
    let presented = Rc::new(std::cell::Cell::new(false));
    let seen = Rc::clone(&presented);
    app.during_present = Some(Box::new(move |_| {
        seen.set(true);
        Box::new(|| {})
    }));
    draw_until(app, window, |_| presented.get());
}

/// `widget`을 누른 채로 요청 하나가 끝나고 화면이 다시 그려진 뒤 뗀다. 메뉴가 열리면 `choice`를 고른다.
/// 메뉴가 열렸는지 돌려준다.
fn click_across(
    app: &mut App,
    window: WindowId,
    widget: egui::Id,
    button: egui::PointerButton,
    (method, params): (&str, Value),
    choice: Option<u32>,
) -> bool {
    let at = hover(app, window, widget);
    // 느린 컴퓨터에서도 오래 누른 것으로 보지 않게 한다.
    main_view(app, window)
        .base
        .gpu
        .egui_ctx
        .options_mut(|o| o.input_options.max_click_duration = f64::INFINITY);
    set_button(app, window, at, button, true);
    run_while_lent(app, method, params);
    present(app, window);
    let opened = Rc::new(std::cell::Cell::new(false));
    let seen = Rc::clone(&opened);
    main_view(app, window).menu_stub = Some(Box::new(move |_| {
        seen.set(true);
        MenuOutcome::Ready(choice)
    }));
    set_button(app, window, at, button, false);
    settle(app, window);
    main_view(app, window).menu_stub = None;
    opened.get()
}

/// `widget`을 `by`만큼 끄는 동안 요청 하나가 끝나고 화면이 다시 그려진 뒤 놓는다.
fn drag_across(
    app: &mut App,
    window: WindowId,
    widget: egui::Id,
    by: egui::Vec2,
    (method, params): (&str, Value),
) {
    let at = hover(app, window, widget);
    set_button(app, window, at, egui::PointerButton::Primary, true);
    for step in [0.5, 1.0] {
        push(app, window, egui::Event::PointerMoved(at + by * step));
        present(app, window);
    }
    let dialogs = &main_view(app, window).state.dialogs;
    assert!(dialogs.tab_drag.is_some() || dialogs.ws_drag.is_some());
    run_while_lent(app, method, params);
    present(app, window);
    set_button(app, window, at + by, egui::PointerButton::Primary, false);
    settle(app, window);
    let dialogs = &main_view(app, window).state.dialogs;
    assert!(dialogs.tab_drag.is_none() && dialogs.ws_drag.is_none());
}

/// `widget`을 우클릭한다. 그 클릭을 받은 화면을 제출하는 동안 요청 하나가 끝난다. 메뉴가 열리면 `choice`를
/// 고른다. 메뉴가 열렸는지 돌려준다.
fn right_click_while(
    app: &mut App,
    window: WindowId,
    widget: egui::Id,
    (method, params): (&'static str, Value),
    choice: Option<u32>,
) -> bool {
    let at = hover(app, window, widget);
    let presented = Rc::new(std::cell::Cell::new(false));
    let seen = Rc::clone(&presented);
    app.during_present = Some(Box::new(move |app| {
        let reply = external(app, method, params);
        Box::new(move || {
            let response = reply
                .recv_timeout(LIMIT)
                .expect("no reply while presenting");
            assert!(response.error.is_none(), "{method}: {response:?}");
            seen.set(true);
        })
    }));
    let opened = Rc::new(std::cell::Cell::new(false));
    let seen = Rc::clone(&opened);
    let main = main_view(app, window);
    main.menu_stub = Some(Box::new(move |items| {
        let offered = |id| items.iter().any(|item| item.id == id);
        assert!(choice.is_none_or(offered), "no such item");
        seen.set(true);
        MenuOutcome::Ready(choice)
    }));
    for pressed in [true, false] {
        let events = main.base.gpu.egui_input_events_mut();
        events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    draw_until(app, window, |_| presented.get());
    settle(app, window);
    opened.get()
}

/// 가운데 workspace를 우클릭한 화면을 제출하는 동안 앞 workspace가 닫혀도 메뉴는 우클릭한 workspace의 것이다.
#[test]
fn a_workspace_menu_keeps_its_target_when_an_earlier_one_closes_before_it_opens() {
    alone!("a_workspace_menu_keeps_its_target_when_an_earlier_one_closes_before_it_opens");
    with_window(|app, window| {
        let ids = workspace_ids(app);
        let close = ("workspace.close", json!({ "id": ids[0] }));
        assert!(right_click_while(
            app,
            window,
            workspace_card(ids[1]),
            close,
            Some(6)
        ));
        assert_eq!(workspace_ids(app), [ids[2]]);
    });
}

/// 우클릭한 workspace가 그 화면을 제출하는 동안 닫히면 메뉴를 열지 않는다.
#[test]
fn a_workspace_menu_does_not_open_when_its_target_closed_first() {
    alone!("a_workspace_menu_does_not_open_when_its_target_closed_first");
    with_window(|app, window| {
        let ids = workspace_ids(app);
        let close = ("workspace.close", json!({ "id": ids[1] }));
        // 대상이 남아 있으면 같은 클릭이 메뉴를 연다.
        let other = ("surface.list", json!({}));
        assert!(right_click_while(
            app,
            window,
            workspace_card(ids[1]),
            other,
            None
        ));
        assert!(!right_click_while(
            app,
            window,
            workspace_card(ids[1]),
            close,
            Some(6)
        ));
        assert_eq!(workspace_ids(app), [ids[0], ids[2]]);
    });
}

fn workspace_card(id: u32) -> egui::Id {
    crate::adapters::ui::chrome::bars::bar_scope(tasty_bay_layout::BaySide::Left).card_id(id)
}

/// 보이는 pane과 그 탭들의 ID.
fn shown_tabs(app: &App) -> (u32, Vec<u32>) {
    let engines = app.engines();
    let (_, _, engine) = engines.window_pairs().next().expect("window");
    let surface = engine
        .core
        .workspace_at(0)
        .expect("workspace")
        .all_surface_ids()[0];
    let pane = engine.core.find_pane_for_surface(surface).expect("pane");
    let pane = engine.core.find_pane_by_id(pane).expect("pane");
    (pane.id, pane.tabs.iter().map(|tab| tab.id).collect())
}

fn with_three_tabs(body: impl FnOnce(&mut App, WindowId, Vec<u32>)) {
    with_window(|app, window| {
        let (pane, _) = shown_tabs(app);
        for _ in 0..2 {
            run_while_lent(app, "tab.create", json!({ "pane_id": pane }));
        }
        let (_, tabs) = shown_tabs(app);
        assert_eq!(tabs.len(), 3, "{tabs:?}");
        body(app, window, tabs);
    });
}

fn tab_widget(id: u32) -> egui::Id {
    use crate::adapters::ui::chrome::tab_bar::{TabKey, tab_widget_id};
    tab_widget_id(TabKey::Committed(id))
}

/// 가운데 탭을 우클릭한 화면을 제출하는 동안 앞 탭이 닫혀도 메뉴는 우클릭한 탭의 것이다.
#[test]
fn a_tab_menu_keeps_its_target_when_an_earlier_one_closes_before_it_opens() {
    alone!("a_tab_menu_keeps_its_target_when_an_earlier_one_closes_before_it_opens");
    with_three_tabs(|app, window, tabs| {
        let close = ("tab.close", json!({ "tab_id": tabs[0] }));
        assert!(right_click_while(
            app,
            window,
            tab_widget(tabs[1]),
            close,
            Some(2)
        ));
        assert_eq!(shown_tabs(app).1, [tabs[2]]);
    });
}

/// 우클릭한 탭이 그 화면을 제출하는 동안 닫히면 메뉴를 열지 않는다.
#[test]
fn a_tab_menu_does_not_open_when_its_target_closed_first() {
    alone!("a_tab_menu_does_not_open_when_its_target_closed_first");
    with_three_tabs(|app, window, tabs| {
        let close = ("tab.close", json!({ "tab_id": tabs[1] }));
        // 대상이 남아 있으면 같은 클릭이 메뉴를 연다.
        let other = ("surface.list", json!({}));
        assert!(right_click_while(
            app,
            window,
            tab_widget(tabs[1]),
            other,
            None
        ));
        assert!(!right_click_while(
            app,
            window,
            tab_widget(tabs[1]),
            close,
            Some(2)
        ));
        assert_eq!(shown_tabs(app).1, [tabs[0], tabs[2]]);
    });
}

fn active_workspace(app: &mut App, window: WindowId) -> u32 {
    let index = {
        let engines = app.engines();
        let (_, _, engine) = engines.window_pairs().next().expect("window");
        let main = app.view.views.get(&window).and_then(|view| view.as_main());
        let state = &main.expect("main window").state;
        state.active_workspace_index(&engine.read())
    };
    workspace_ids(app)[index]
}

/// 누른 채로 앞 workspace가 닫히고 화면이 다시 그려져도 우클릭은 누른 workspace의 메뉴를 연다.
#[test]
fn a_workspace_press_keeps_its_target_when_an_earlier_one_closes() {
    alone!("a_workspace_press_keeps_its_target_when_an_earlier_one_closes");
    with_window(|app, window| {
        let ids = workspace_ids(app);
        let close = ("workspace.close", json!({ "id": ids[0] }));
        let right = egui::PointerButton::Secondary;
        let card = workspace_card(ids[1]);
        assert!(click_across(app, window, card, right, close, Some(6)));
        assert_eq!(workspace_ids(app), [ids[2]]);
    });
}

/// 누른 채로 그 workspace가 닫히면 떼어도 옆 workspace의 메뉴를 열지 않는다.
#[test]
fn a_workspace_press_opens_no_menu_when_its_target_closed() {
    alone!("a_workspace_press_opens_no_menu_when_its_target_closed");
    with_window(|app, window| {
        let ids = workspace_ids(app);
        let right = egui::PointerButton::Secondary;
        let card = workspace_card(ids[1]);
        // 대상이 남아 있으면 같은 클릭이 메뉴를 연다.
        let other = ("surface.list", json!({}));
        assert!(click_across(app, window, card, right, other, None));
        let close = ("workspace.close", json!({ "id": ids[1] }));
        assert!(!click_across(app, window, card, right, close, Some(6)));
        assert_eq!(workspace_ids(app), [ids[0], ids[2]]);
    });
}

/// 왼쪽 클릭도 누른 workspace로 전환한다.
#[test]
fn a_workspace_click_switches_to_the_pressed_one() {
    alone!("a_workspace_click_switches_to_the_pressed_one");
    with_window(|app, window| {
        let ids = workspace_ids(app);
        let close = ("workspace.close", json!({ "id": ids[0] }));
        let left = egui::PointerButton::Primary;
        click_across(app, window, workspace_card(ids[1]), left, close, None);
        assert_eq!(active_workspace(app, window), ids[1]);
    });
}

/// 끄는 동안 앞 workspace가 닫혀도 끌던 workspace가 옮겨진다.
#[test]
fn a_workspace_drag_keeps_its_target_when_an_earlier_one_closes() {
    alone!("a_workspace_drag_keeps_its_target_when_an_earlier_one_closes");
    with_window(|app, window| {
        let ids = workspace_ids(app);
        let close = ("workspace.close", json!({ "id": ids[0] }));
        let down = egui::vec2(0.0, 200.0);
        drag_across(app, window, workspace_card(ids[1]), down, close);
        assert_eq!(workspace_ids(app), [ids[2], ids[1]]);
    });
}

/// 누른 채로 앞 탭이 닫히고 화면이 다시 그려져도 우클릭은 누른 탭의 메뉴를 연다.
#[test]
fn a_tab_press_keeps_its_target_when_an_earlier_one_closes() {
    alone!("a_tab_press_keeps_its_target_when_an_earlier_one_closes");
    with_three_tabs(|app, window, tabs| {
        let close = ("tab.close", json!({ "tab_id": tabs[0] }));
        let right = egui::PointerButton::Secondary;
        let tab = tab_widget(tabs[1]);
        assert!(click_across(app, window, tab, right, close, Some(2)));
        assert_eq!(shown_tabs(app).1, [tabs[2]]);
    });
}

/// 누른 채로 그 탭이 닫히면 떼어도 옆 탭의 메뉴를 열지 않는다.
#[test]
fn a_tab_press_opens_no_menu_when_its_target_closed() {
    alone!("a_tab_press_opens_no_menu_when_its_target_closed");
    with_three_tabs(|app, window, tabs| {
        let right = egui::PointerButton::Secondary;
        let tab = tab_widget(tabs[1]);
        // 대상이 남아 있으면 같은 클릭이 메뉴를 연다.
        let other = ("surface.list", json!({}));
        assert!(click_across(app, window, tab, right, other, None));
        let close = ("tab.close", json!({ "tab_id": tabs[1] }));
        assert!(!click_across(app, window, tab, right, close, Some(2)));
        assert_eq!(shown_tabs(app).1, [tabs[0], tabs[2]]);
    });
}

/// 활성 탭의 닫기 버튼을 누른 사이 그 탭이 먼저 닫히면 떼어도 그 자리로 온 탭을 닫지 않는다.
#[test]
fn a_tab_close_press_closes_no_other_tab() {
    alone!("a_tab_close_press_closes_no_other_tab");
    with_three_tabs(|app, window, tabs| {
        let left = egui::PointerButton::Primary;
        let other = || ("surface.list", json!({}));
        let activate = |app: &mut App, id| {
            click_across(app, window, tab_widget(id), left, other(), None);
        };
        activate(app, tabs[1]);
        let button = tab_widget(tabs[1]).with("close");
        let close = ("tab.close", json!({ "tab_id": tabs[1] }));
        click_across(app, window, button, left, close, None);
        assert_eq!(shown_tabs(app).1, [tabs[0], tabs[2]]);
        // 대상이 남아 있으면 같은 클릭이 그 탭을 닫는다.
        activate(app, tabs[2]);
        let button = tab_widget(tabs[2]).with("close");
        click_across(app, window, button, left, other(), None);
        assert_eq!(shown_tabs(app).1, [tabs[0]]);
    });
}

/// 비활성 탭에 포인터를 올려 닫기 버튼을 누르면 그 탭이 닫히고 활성 탭은 그대로다.
#[test]
fn an_inactive_tabs_close_button_closes_it() {
    alone!("an_inactive_tabs_close_button_closes_it");
    with_three_tabs(|app, window, tabs| {
        let left = egui::PointerButton::Primary;
        let other = || ("surface.list", json!({}));
        click_across(app, window, tab_widget(tabs[0]), left, other(), None);
        // 닫기 버튼은 포인터가 탭 위에 있을 때 보인다.
        hover(app, window, tab_widget(tabs[1]));
        let button = tab_widget(tabs[1]).with("close");
        click_across(app, window, button, left, other(), None);
        assert_eq!(shown_tabs(app).1, [tabs[0], tabs[2]]);
    });
}

/// 끄는 동안 앞 탭이 닫혀도 끌던 탭이 옮겨지고, 끌던 탭이 닫히면 순서를 바꾸지 않고 끝난다.
#[test]
fn a_tab_drag_keeps_its_target_when_another_closes() {
    alone!("a_tab_drag_keeps_its_target_when_another_closes");
    with_three_tabs(|app, window, tabs| {
        let far = egui::vec2(500.0, 0.0);
        let close = ("tab.close", json!({ "tab_id": tabs[0] }));
        drag_across(app, window, tab_widget(tabs[1]), far, close);
        assert_eq!(shown_tabs(app).1, [tabs[2], tabs[1]]);
        let close = ("tab.close", json!({ "tab_id": tabs[2] }));
        drag_across(app, window, tab_widget(tabs[2]), far, close);
        assert_eq!(shown_tabs(app).1, [tabs[1]]);
    });
}

#[path = "menu_reopen_tests.rs"]
mod menu_reopen_tests;
