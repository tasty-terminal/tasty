//! 직접 그리는 메뉴의 하위 메뉴를 창 입력 경로로 확인한다. 키·포인터·바깥 누름·Esc가 하위 상자까지 한 메뉴로 다루는지
//! 본다. 상자의 배치와 포인터 이동의 세부 규칙은 공용 본문(`tasty_ui_widgets::MenuBody`)의 시험이 본다.

use egui::{Id, Key, Pos2, Vec2};

use super::menus::menu_test_support::{AT, BEHIND, Ev, KINDS, Kind, SCREEN, Window, key};
use crate::platform::native_menu::MenuItem;

const MENU: Kind = Kind::Fallback;
/// 하위 메뉴가 열리기를 기다리는 시간(150ms)보다 긴 패스 수. 패스 하나가 1/60초다.
const REST: usize = 12;

fn items() -> Vec<MenuItem> {
    vec![
        MenuItem::new(1, "Rename"),
        MenuItem::submenu(
            "Move to category",
            vec![
                MenuItem::disabled(11, "Here"),
                MenuItem::separator(),
                MenuItem::new(12, "Work"),
                MenuItem::new(13, "Personal"),
            ],
        ),
        MenuItem::submenu("Empty", Vec::new()),
        MenuItem::new(2, "Close"),
    ]
}

/// `at`에서 연 메뉴가 다 나타난 창.
fn opened_at(at: Pos2, screen: Vec2) -> Window {
    let mut w = Window::new(&[]);
    w.screen = screen;
    w.passes(2);
    w.open_items(&items(), at);
    w.passes(REST);
    w
}

fn opened() -> Window {
    opened_at(AT, SCREEN)
}

/// 하위 메뉴를 펼치고 그 첫 실행 가능한 행을 활성으로 둔 창.
fn unfolded() -> Window {
    let mut w = opened();
    w.run([
        key(Key::ArrowDown),
        key(Key::ArrowDown),
        key(Key::ArrowRight),
    ]);
    w.pass();
    assert_eq!(w.submenus(MENU).len(), 1);
    assert_eq!(w.active().as_deref(), Some("Work"));
    w
}

fn choice(w: &Window) -> Option<u32> {
    w.state.dialogs.fallback_menu.as_ref()?.choice
}

#[test]
fn the_keys_go_into_the_submenu_choose_there_and_come_back() {
    let mut w = unfolded();
    // 구분선과 비활성 행은 건너뛰고 하위 메뉴 안에서 돈다.
    for (step, expected) in [
        (Key::ArrowDown, "Personal"),
        (Key::ArrowDown, "Work"),
        (Key::ArrowUp, "Personal"),
    ] {
        w.run([key(step)]);
        w.pass();
        assert_eq!(w.active().as_deref(), Some(expected), "{step:?}");
    }
    w.run([key(Key::ArrowLeft)]);
    w.pass();
    assert_eq!(w.active().as_deref(), Some("Move to category"));
    assert!(w.submenus(MENU).is_empty() && w.menu_open(MENU));
    // Enter도 들어가기만 한다. 하위 항목이 없는 부모는 건너뛴다.
    w.run([key(Key::Enter)]);
    w.pass();
    assert_eq!(choice(&w), None, "the parent is not an action");
    assert_eq!(w.submenus(MENU).len(), 1);
    w.run([key(Key::ArrowLeft), key(Key::ArrowDown)]);
    w.pass();
    assert_eq!(w.active().as_deref(), Some("Close"));
    // 한 묶음으로 온 키도 순서대로 하위 메뉴를 열고 그 안에서 고른다.
    let mut w = opened();
    w.run([
        key(Key::ArrowUp),
        key(Key::ArrowUp),
        key(Key::ArrowRight),
        key(Key::ArrowDown),
        key(Key::Enter),
    ]);
    assert_eq!(choice(&w), Some(13));
    assert!(!w.menu_open(MENU));
}

/// ←·→를 포함한 메뉴의 키는 메뉴 뒤의 위젯에 닿지 않고 egui 포커스를 옮기지 않는다.
#[test]
fn the_submenu_keys_leave_the_focus_and_the_widgets_behind_alone() {
    for focus in [
        None,
        Some(Id::unique(BEHIND[0])),
        Some(Id::unique(BEHIND[1])),
    ] {
        let mut w = Window::new(&[]);
        if let Some(id) = focus {
            w.ctx.memory_mut(|m| m.request_focus(id));
            w.passes(2);
        }
        w.open_items(&items(), AT);
        w.passes(REST);
        w.watch();
        for ev in [
            key(Key::ArrowRight),
            key(Key::ArrowLeft),
            key(Key::Tab),
            key(Key::Tab),
            key(Key::ArrowRight),
            key(Key::Tab),
            key(Key::ArrowLeft),
            key(Key::ArrowLeft),
            key(Key::Enter),
            Ev::Escape,
            Ev::EscapeUp,
        ] {
            w.run([ev]);
            w.passes(2);
        }
        assert!(w.menu_open(MENU) && w.submenus(MENU).is_empty());
        assert_eq!(w.disturbed(focus), None, "{focus:?}");
        assert!(w.commands.is_empty(), "{:?}", w.commands);
    }
}

#[test]
fn the_first_escape_folds_the_submenu_and_the_next_one_closes_the_menu() {
    // 두 Esc 사이에 그렸을 때와 한꺼번에 왔을 때가 같다.
    for drawn in [0, 2] {
        let mut w = unfolded();
        w.run([Ev::Escape]);
        w.passes(drawn);
        assert!(w.menu_open(MENU), "drawn={drawn}");
        assert!(w.submenus(MENU).is_empty(), "drawn={drawn}");
        w.run([Ev::EscapeUp]);
        w.pass();
        assert_eq!(w.active().as_deref(), Some("Move to category"));
        w.run([Ev::Escape]);
        assert!(!w.menu_open(MENU), "drawn={drawn}");
    }
    let mut w = unfolded();
    w.run([Ev::Escape, Ev::EscapeUp, Ev::Escape, Ev::EscapeUp]);
    assert!(!w.menu_open(MENU), "both arrive before a pass");
}

/// 하위 메뉴를 접은 Esc를 누르고 있어도 메뉴는 닫히지 않고 키를 계속 받는다.
#[test]
fn an_escape_held_after_folding_neither_closes_nor_leaves_the_menu() {
    let mut w = unfolded();
    w.run([Ev::Escape]);
    for _ in 0..4 {
        w.run([Ev::EscapeRepeat]);
        w.passes(2);
        assert!(w.menu_open(MENU) && w.submenus(MENU).is_empty());
    }
    w.run([key(Key::ArrowDown)]);
    w.pass();
    assert_eq!(
        w.active().as_deref(),
        Some("Close"),
        "the menu has the keys"
    );
    w.run([Ev::EscapeUp]);
    w.run([Ev::Escape]);
    assert!(!w.menu_open(MENU));
}

#[test]
fn the_pointer_opens_the_submenu_after_a_rest_and_a_click_in_it_chooses() {
    let mut w = opened();
    let parent = w.row_center("Move to category");
    w.input.queue_mut().push(egui::Event::PointerMoved(parent));
    w.passes(2);
    assert!(w.submenus(MENU).is_empty(), "not before the rest");
    w.passes(REST);
    assert_eq!(w.submenus(MENU).len(), 1);
    let at = w.row_center("Personal");
    assert!(!w.popup(MENU).popup_rect().contains(at), "beside the menu");
    w.point(at);
    w.run([Ev::Press(at)]);
    assert!(w.menu_open(MENU), "the press is inside the menu");
    w.run([Ev::Release(at)]);
    assert_eq!(choice(&w), Some(13));
    assert!(!w.menu_open(MENU));
}

/// 부모 행 클릭은 펼치기만 하고, 하위 상자의 비활성 행과 테두리 누름도 메뉴 안이다. 바깥 누름은 전체를 닫는다.
#[test]
fn only_a_press_outside_both_boxes_closes_the_menu() {
    let mut w = opened();
    let parent = w.row_center("Move to category");
    w.point(parent);
    w.run([Ev::Press(parent)]);
    w.run([Ev::Release(parent)]);
    w.pass();
    assert_eq!((w.submenus(MENU).len(), choice(&w)), (1, None));
    let submenu = w.submenus(MENU)[0];
    for at in [
        w.row_center("Here"),
        submenu.right_bottom() - egui::vec2(0.5, 0.5),
    ] {
        w.point(at);
        w.run([Ev::Press(at)]);
        w.run([Ev::Release(at)]);
        w.pass();
        assert!(w.menu_open(MENU), "{at:?}");
        assert_eq!((w.submenus(MENU).len(), choice(&w)), (1, None), "{at:?}");
    }
    let outside = submenu.right_bottom() + egui::vec2(2.0, 2.0);
    w.run([Ev::Press(outside)]);
    assert!(!w.menu_open(MENU));
    assert_eq!(choice(&w), None);
}

/// 하위 메뉴가 열리기를 기다리는 동안 부모가 실행 행이 되면, 기한 앞뒤 어느 때 온 새 Esc든 하나로 메뉴를 닫는다.
// 하위 메뉴의 열림을 debug 빌드에만 있는 debug IPC 답으로 읽는다.
#[cfg(debug_assertions)]
#[test]
fn an_escape_closes_the_menu_when_the_parent_lost_its_submenu_while_waiting() {
    for drawn in 0..=REST + 2 {
        let mut w = opened();
        let parent = w.row_center("Move to category");
        w.input.queue_mut().push(egui::Event::PointerMoved(parent));
        w.pass();
        let mut changed = items();
        changed[1] = MenuItem::new(9, "Move to category");
        let menu = w.state.dialogs.fallback_menu.as_mut().expect("it is open");
        menu.set_items(&changed);
        for _ in 0..drawn {
            w.pass();
        }
        assert!(w.menu_open(MENU) && !w.child_open(MENU), "drawn={drawn}");
        w.run([Ev::Escape]);
        assert!(!w.menu_open(MENU), "drawn={drawn}: one press closes it");
    }
}

/// 두 부모가 있는 우클릭 메뉴. 포인터가 둘째 부모 위에 있고 첫 부모의 하위 메뉴는 키로 열었다.
fn first_parent_open() -> (Window, Pos2) {
    let sub = |id| vec![MenuItem::new(id, "Work")];
    let items = [
        MenuItem::submenu("First", sub(11)),
        MenuItem::submenu("Second", sub(21)),
        MenuItem::new(1, "Close"),
    ];
    let mut w = Window::new(&[]);
    w.open_items(&items, AT);
    w.passes(REST);
    let second = w.row_center("Second");
    w.point(second);
    w.run([key(Key::ArrowUp), key(Key::ArrowRight)]);
    w.pass();
    assert_eq!(w.submenus(MENU).len(), 1);
    (w, second)
}

/// 그린 뒤에 포인터가 하위 메뉴를 접거나 바꿔도, 포인터 영역·레이어 순서·WebView 덮개는 그 패스에 그린 상자를 쓴다.
#[test]
fn every_judgement_uses_the_box_drawn_in_that_pass() {
    for (switch, covered) in [(false, false), (true, false), (false, true), (true, true)] {
        let seen = format!("switch {switch}, covered {covered}");
        let (mut w, second) = first_parent_open();
        // 범위를 덮지 않는 다른 팝업.
        let cover = "notifications";
        if covered {
            let request =
                crate::intent::OpenRequest::new(cover, tasty_model::popup_kind::PopupScope::Window);
            w.open_popup(&request.at(egui::pos2(700.0, 500.0)));
            w.passes(REST);
        }
        let check = |w: &Window, drawn: &[(egui::LayerId, egui::Rect)]| {
            let boxes: Vec<_> = drawn.iter().map(|(_, rect)| *rect).collect();
            assert_eq!(w.submenus(MENU), boxes, "{seen}");
            let menu = w.popup(MENU);
            // 본문의 레이어는 그 팝업의 층에서 하위 상자가 아닌 것이다.
            let body = |z: u64| {
                let mut layers = w.state.popup_layers.iter();
                layers
                    .find(|(at, layer)| *at == z && drawn.iter().all(|sub| sub.0 != *layer))
                    .expect("the popup is drawn")
                    .1
            };
            let order: Vec<_> = w.ctx.memory(|m| m.layer_ids().collect());
            let at = |id| order.iter().position(|seen| *seen == id);
            for (sub, rect) in drawn {
                assert!(menu.takes_pointer_at(&w.ctx, None, rect.center()), "{seen}");
                assert!(
                    w.state.popup_layers.contains(&(menu.z_seq, *sub)),
                    "{seen}: owned by the menu"
                );
                assert!(at(*sub) > at(body(menu.z_seq)), "{seen}: above the menu");
                // 바깥 누름은 다른 팝업을 닫는다.
                if let Some(top) = w.state.popups.entries_of(cover).find(|popup| popup.open) {
                    assert_eq!(
                        at(body(top.z_seq)) > at(*sub),
                        top.z_seq > menu.z_seq,
                        "{seen}: in the order of the two popups"
                    );
                }
            }
        };
        let first = w.drawn_pass();
        assert_eq!(first.len(), 1, "{seen}");
        check(&w, &first);
        if covered {
            let top = w.state.popups.entries_of(cover).find(|popup| popup.open);
            assert!(
                top.expect("it is open").z_seq > w.popup(MENU).z_seq,
                "{seen}"
            );
        }
        if switch {
            w.run([Ev::Press(second)]);
            w.enter(Ev::Release(second));
        } else {
            let close = w.row_center("Close");
            w.input.queue_mut().push(egui::Event::PointerMoved(close));
        }
        let drawn = w.drawn_pass();
        assert_eq!(drawn, first, "{seen}: the pass still drew the first box");
        check(&w, &drawn);
        let next = w.drawn_pass();
        assert_eq!(next.len(), usize::from(switch), "{seen}");
        assert!(next.iter().all(|sub| sub.0 != first[0].0), "{seen}");
        check(&w, &next);
    }
}

/// 창의 어느 모서리에서 열어도 두 상자가 우클릭 메뉴의 여백 안에 있고, 오른쪽에 자리가 없으면 왼쪽에 펼친다.
#[test]
fn both_boxes_stay_in_the_window_in_every_corner_and_in_a_small_window() {
    let th = crate::theme::theme();
    let margin = th.fallback_menu_edge_margin().value();
    for screen in [SCREEN, egui::vec2(420.0, 200.0), egui::vec2(170.0, 130.0)] {
        let mut room = egui::Rect::from_min_size(Pos2::ZERO, screen).shrink(margin);
        room.min.y = th.titlebar_height.value();
        for at in [
            Pos2::ZERO,
            egui::pos2(screen.x, 0.0),
            egui::pos2(0.0, screen.y),
            screen.to_pos2(),
        ] {
            let mut w = opened_at(at, screen);
            w.run([
                key(Key::ArrowDown),
                key(Key::ArrowDown),
                key(Key::ArrowRight),
            ]);
            w.passes(3);
            let menu = w.popup(MENU).popup_rect().expand(th.border_width.value());
            let submenu = w.submenus(MENU)[0];
            let seen = format!("{screen:?} at {at:?}: {menu:?} {submenu:?}");
            for drawn in [menu, submenu] {
                assert!(room.expand(0.01).contains_rect(drawn), "{seen}");
            }
            if screen == SCREEN {
                assert_eq!(submenu.left() < menu.left(), at.x > 0.0, "{seen}");
            }
        }
    }
}

/// 도구 메뉴의 묶음과 같은 항목의 우클릭 메뉴를 열고, 첫 묶음의 하위 메뉴에 키로 들어간 창.
fn group_unfolded(kind: Kind) -> Window {
    let mut w = Window::opened(kind, &["One"]);
    w.run([
        key(Key::ArrowDown),
        key(Key::ArrowDown),
        key(Key::ArrowRight),
    ]);
    w.pass();
    assert_eq!(w.submenus(kind).len(), 1, "{kind:?}");
    assert_eq!(w.active().as_deref(), Some("New display window"));
    w
}

/// 같은 키와 포인터에 두 메뉴의 하위 메뉴가 같게 움직인다.
#[test]
fn the_submenu_behaves_the_same_in_both_menus() {
    let trace = |kind| {
        let mut w = group_unfolded(kind);
        let mut seen = Vec::new();
        for step in [
            Key::ArrowDown,
            Key::Tab,
            Key::ArrowLeft,
            Key::Space,
            Key::ArrowLeft,
            Key::ArrowDown,
            Key::ArrowRight,
        ] {
            w.run([key(step)]);
            w.pass();
            seen.push((w.active(), w.submenus(kind).len()));
        }
        let parent = w.row_center("Display windows");
        w.point(parent);
        w.passes(REST);
        seen.push((w.active(), w.submenus(kind).len()));
        for _ in 0..2 {
            w.run([Ev::Escape]);
            w.run([Ev::EscapeUp]);
            w.pass();
            seen.push((w.active(), usize::from(w.menu_open(kind))));
        }
        seen
    };
    let [tools, fallback] = KINDS.map(trace);
    assert_eq!(tools, fallback);
    let expected = [
        (Some("Display windows…"), 1),
        (Some("New display window"), 1),
        (Some("Display windows"), 0),
        (Some("New display window"), 1),
        (Some("Display windows"), 0),
        (Some("Listening ports…"), 0),
        (Some("Listening ports…"), 0),
        (Some("Display windows"), 1),
        (Some("Display windows"), 1),
        (None, 0),
    ];
    let tools: Vec<_> = tools.iter().map(|(row, n)| (row.as_deref(), *n)).collect();
    assert_eq!(tools, expected);
}

/// 도구 메뉴의 두 하위 항목은 각각 새 디스플레이 윈도우를 요청하고 목록 팝업을 연다. 부모는 둘 다 하지 않는다.
#[test]
fn the_display_window_tools_run_from_the_submenu() {
    let list = crate::adapters::ui::popup::kinds::display_windows::ID;
    let requested = |w: &Window| w.state.dialogs.displays.pending.is_some();
    let listed = |w: &mut Window| {
        std::mem::take(&mut w.state.pending_intents)
            .iter()
            .any(|intent| format!("{intent:?}").contains(list))
    };
    for by_click in [false, true] {
        for (label, expected) in [
            ("New display window", (true, false)),
            ("Display windows…", (false, true)),
        ] {
            let mut w = Window::opened(Kind::Tools, &["One"]);
            let parent = w.row_center("Display windows");
            w.point(parent);
            w.run([Ev::Press(parent)]);
            w.run([Ev::Release(parent)]);
            w.pass();
            assert!(w.menu_open(Kind::Tools), "the parent only opens");
            assert_eq!((requested(&w), listed(&mut w)), (false, false));
            if by_click {
                let at = w.row_center(label);
                w.point(at);
                w.run([Ev::Press(at)]);
                w.run([Ev::Release(at)]);
            } else {
                w.run([key(Key::ArrowRight)]);
                if expected.1 {
                    w.run([key(Key::ArrowDown)]);
                }
                w.run([key(Key::Enter)]);
            }
            assert!(!w.menu_open(Kind::Tools));
            assert_eq!((requested(&w), listed(&mut w)), expected, "{label}");
        }
    }
}

/// 하위 메뉴가 열린 동안 플러그인 도구가 바뀌어도 열린 하위 메뉴와 활성 행이 그대로다.
#[test]
fn a_changed_tool_list_keeps_the_open_submenu() {
    let mut w = group_unfolded(Kind::Tools);
    w.set_tools(&["New", "One", "Two"]);
    w.settle();
    w.pass();
    assert_eq!(w.submenus(Kind::Tools).len(), 1);
    assert_eq!(w.active().as_deref(), Some("New display window"));
}

/// 도구 메뉴의 하위 상자는 창의 네 모서리와 작은 창에서 메뉴가 쓰는 자리(타이틀바 아래 창) 안에 있다.
#[test]
fn the_tools_submenu_stays_in_the_room_of_the_menu() {
    for screen in [SCREEN, egui::vec2(420.0, 200.0), egui::vec2(260.0, 440.0)] {
        for corner in [
            Pos2::ZERO,
            egui::pos2(screen.x, 0.0),
            egui::pos2(0.0, screen.y),
            screen.to_pos2(),
        ] {
            let mut w = Window::new(&["One"]);
            w.screen = screen;
            w.passes(2);
            w.open_at(Kind::Tools, corner);
            w.passes(REST);
            w.run([
                key(Key::ArrowDown),
                key(Key::ArrowDown),
                key(Key::ArrowRight),
            ]);
            w.passes(3);
            let room = super::chrome::sidebar::tools::room(&w.ctx);
            let submenu = w.submenus(Kind::Tools)[0];
            assert!(
                room.expand(0.01).contains_rect(submenu),
                "{screen:?} {corner:?}: {submenu:?} in {room:?}"
            );
            // 열린 채 창이 작아져도 따라간다.
            w.screen = screen * 0.8;
            w.passes(3);
            let room = super::chrome::sidebar::tools::room(&w.ctx);
            let submenu = w.submenus(Kind::Tools)[0];
            assert!(
                room.expand(0.01).contains_rect(submenu),
                "{screen:?} {corner:?} after the resize: {submenu:?} in {room:?}"
            );
        }
    }
}

/// Esc를 누른 채 창이 포커스를 잃거나 모달이 열리면 그 뗌은 오지 않는다. 그 뒤에 새로 누른 Esc 하나가 메뉴를 닫는다.
#[test]
fn an_escape_let_go_outside_the_window_does_not_swallow_the_next_one() {
    for leave in [Window::lose_focus, Window::enter_modal] {
        let mut w = group_unfolded(Kind::Tools);
        w.run([Ev::Escape]);
        assert!(w.menu_open(Kind::Tools) && w.submenus(Kind::Tools).is_empty());
        leave(&mut w);
        assert!(!w.ctx.input(|i| i.key_down(Key::Escape)), "let go");
        w.run([Ev::Escape]);
        assert!(!w.menu_open(Kind::Tools), "a new press");

        // 메뉴를 닫은 Esc를 밖에서 뗐어도 그 뒤에 연 메뉴는 새 Esc로 닫힌다.
        leave(&mut w);
        w.open(Kind::Tools);
        w.passes(REST);
        w.run([Ev::Escape]);
        assert!(!w.menu_open(Kind::Tools), "the next menu");
    }
}

/// 메뉴가 열리기 전부터 터미널에서 누르고 있던 Esc의 반복은 메뉴를 닫지 않는다.
#[test]
fn an_escape_held_since_before_the_menu_opened_does_not_close_it() {
    for kind in KINDS {
        let mut w = Window::new(&["One"]);
        w.run([Ev::Escape, Ev::EscapeRepeat]);
        assert!(!w.input.escape_fed(), "the terminal has it");
        w.open(kind);
        w.passes(REST);
        for _ in 0..3 {
            w.run([Ev::EscapeRepeat]);
            assert!(w.menu_open(kind) && w.menu_has_keys(kind), "{kind:?}");
        }
        w.run([Ev::EscapeUp, Ev::Escape]);
        assert!(!w.menu_open(kind), "{kind:?}: a new press");
    }
}

/// 하위 메뉴가 열린 바로 그 패스까지만 그린 창. 하위 상자는 아직 그리지 않았다.
fn just_opened(kind: Kind, by_click: bool) -> Window {
    let passes = |count: Option<usize>| {
        let mut w = Window::opened(kind, &["One"]);
        let parent = w.row_center("Display windows");
        w.input.queue_mut().push(egui::Event::PointerMoved(parent));
        if by_click {
            w.pass();
            w.enter(Ev::Press(parent));
            w.pass();
            w.enter(Ev::Release(parent));
        }
        let mut drawn = 0;
        while count.map_or(w.submenus(kind).is_empty(), |count| drawn < count) {
            w.pass();
            drawn += 1;
            assert!(drawn < 60, "the submenu opens");
        }
        (w, drawn)
    };
    let (_, first) = passes(None);
    let (w, _) = passes(Some(first - 1));
    assert!(w.submenus(kind).is_empty(), "not drawn yet");
    w
}

/// 하위 메뉴를 연 직후에 온 Esc도 하위 메뉴만 접는다. 반복은 아무 일도 하지 않고 다음 Esc가 메뉴를 닫는다.
#[test]
fn an_escape_right_after_the_submenu_opens_folds_only_the_submenu() {
    for kind in KINDS {
        for how in ["rest", "click", "keys"] {
            let mut w = match how {
                "keys" => {
                    let mut w = Window::opened(kind, &["One"]);
                    w.run([key(Key::ArrowDown), key(Key::ArrowDown)]);
                    w.enter(key(Key::ArrowRight));
                    w
                }
                how => just_opened(kind, how == "click"),
            };
            w.enter(Ev::Escape);
            assert!(w.menu_has_keys(kind), "{kind:?} {how}: before the draw");
            w.settle();
            w.passes(2);
            let seen = format!("{kind:?} {how}");
            assert!(w.menu_open(kind) && w.submenus(kind).is_empty(), "{seen}");
            assert!(w.menu_has_keys(kind), "{seen}: folded");
            assert_eq!(w.active().as_deref(), Some("Display windows"), "{seen}");
            w.run([Ev::EscapeRepeat, Ev::EscapeRepeat]);
            assert!(w.menu_open(kind) && w.menu_has_keys(kind), "{seen}: held");
            w.run([Ev::EscapeUp, Ev::Escape]);
            assert!(!w.menu_open(kind), "{seen}: a new press");
        }
    }
}

/// 사이에 그리지 않고 몰려 온 Esc의 누름·반복·뗌도 도착한 순서대로 하나씩 처리한다.
#[test]
fn escapes_that_arrive_before_a_draw_act_one_by_one() {
    use Ev::{Escape, EscapeRepeat, EscapeUp};
    for kind in KINDS {
        let into = || key(Key::ArrowRight);
        for (events, open) in [
            (vec![Escape, EscapeRepeat, EscapeRepeat], true),
            (vec![Escape, EscapeUp, Escape], false),
            (vec![Escape, EscapeRepeat, EscapeUp, Escape], false),
            (vec![Escape, into(), Escape], true),
            (vec![Escape, EscapeUp, into(), Escape, EscapeRepeat], true),
        ] {
            let seen = format!("{kind:?} {events:?}");
            let mut w = group_unfolded(kind);
            w.run(events);
            w.pass();
            assert_eq!(w.menu_open(kind), open, "{seen}");
            if open {
                assert!(w.submenus(kind).is_empty(), "{seen}");
                assert!(w.menu_has_keys(kind), "{seen}");
                w.run([EscapeUp, Escape]);
                assert!(!w.menu_open(kind), "{seen}: a new press");
            }
        }
    }
}

/// 메뉴가 무시할 반복 Esc가 도착해도, 그리기 전에 관찰한 하위 메뉴의 열림은 그대로다.
// 하위 메뉴의 열림을 debug 빌드에만 있는 debug IPC 답으로 읽는다.
#[cfg(debug_assertions)]
#[test]
fn a_repeated_escape_does_not_report_the_open_submenu_as_closed() {
    for kind in KINDS {
        let mut w = group_unfolded(kind);
        assert!(w.child_open(kind), "{kind:?}");
        w.enter(Ev::EscapeRepeat);
        assert!(w.child_open(kind), "{kind:?}: before the draw");
        w.settle();
        assert!(w.child_open(kind), "{kind:?}: ignored");
        w.run([Ev::EscapeUp, Ev::Escape]);
        assert!(w.menu_open(kind) && !w.child_open(kind), "{kind:?}: folded");
        w.run([Ev::EscapeUp, Ev::Escape]);
        assert!(!w.menu_open(kind), "{kind:?}: closed");
    }
}
