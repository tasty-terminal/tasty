//! 창 입력 경로를 지나는 메뉴 시험. 키와 누름은 보류 줄을 거치고, 다음 패스는 요청이 있을 때만 그린다.

use egui::{Id, Key};

use super::menu_test_support::{AFTER, BACK_TAB, BEHIND, Ev, KINDS, Kind, SCREEN, Window, key};
use crate::intent::OpenRequest;
use crate::model::popup_kind::PopupScope;

const TOOLS: [&str; 3] = ["One", "Two", "Three"];

/// 메뉴를 연 뒤 첫 키가 Tab이나 Shift+Tab이어도 한 번만 옮기고, 이어진 키도 메뉴가 받는다. 창 위젯에 포커스가 있던
/// 채 열어도 같다. `drawn`은 첫 키 전에 메뉴를 그린 패스 수다.
#[test]
fn the_first_tab_after_opening_moves_the_mark_once_and_the_menu_keeps_the_keys() {
    let mut failed = Vec::new();
    for kind in KINDS {
        for (first, expected) in [(key(Key::Tab), 0), (BACK_TAB, 13)] {
            for drawn in 0..3 {
                for focus in [None, Some(BEHIND[0]), Some(BEHIND[1])] {
                    let mut w = Window::new(&TOOLS);
                    let focus = focus.map(Id::new);
                    if let Some(id) = focus {
                        w.ctx.memory_mut(|m| m.request_focus(id));
                        w.passes(2);
                    }
                    w.open(kind);
                    w.passes(drawn);
                    w.watch();
                    w.run([first.clone()]);
                    w.passes(10);
                    let all: Vec<_> = w.rows().into_iter().map(|row| row.0).collect();
                    let marked = |w: &Window| {
                        let label = w.active()?;
                        all.iter().position(|row| *row == label)
                    };
                    let after_first = marked(&w);
                    w.run([key(Key::ArrowDown)]);
                    w.passes(1);
                    let after_next = marked(&w);
                    let next = (expected + 1) % all.len();
                    let disturbed = w.disturbed(focus);
                    if disturbed.is_some()
                        || after_first != Some(expected)
                        || after_next != Some(next)
                    {
                        failed.push(format!(
                            "{kind:?} {first:?} drawn={drawn} focus={focus:?}: {disturbed:?} \
                             rows={after_first:?},{after_next:?} expected {expected},{next}"
                        ));
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// 묶음으로 온 Tab과 뒤의 키가 순서대로 메뉴에 간다.
#[test]
fn keys_right_behind_a_tab_reach_the_menu_in_order() {
    for kind in KINDS {
        let mut w = Window::opened(kind, &TOOLS);
        w.run([BACK_TAB, BACK_TAB, key(Key::ArrowDown), key(Key::Enter)]);
        assert_eq!(w.chosen(kind), ["Three"], "{kind:?}");
        let mut w = Window::opened(kind, &TOOLS);
        w.run([key(Key::Tab), Ev::Escape]);
        assert!(
            !w.menu_open(kind),
            "{kind:?} closes on the Escape behind a Tab"
        );
    }
}

/// 여는 요청과 함께 온 [Tab, Enter]는 창의 다른 버튼을 누르지 않는다.
#[test]
fn keys_that_come_with_the_opening_press_no_button_of_the_window() {
    let mut failed = Vec::new();
    for kind in KINDS {
        for drawn in 0..3 {
            for (first, chosen) in [(key(Key::Tab), None), (BACK_TAB, Some("Three"))] {
                let mut w = Window::new(&TOOLS);
                w.open(kind);
                w.passes(drawn);
                w.watch();
                w.run([
                    first.clone(),
                    key(if chosen.is_some() { Key::Enter } else { Key::Q }),
                ]);
                let got = w.chosen(kind);
                let disturbed = w.disturbed(None);
                if disturbed.is_some() || got != Vec::from_iter(chosen) {
                    failed.push(format!("{kind:?} {first:?} {drawn}: {disturbed:?} {got:?}"));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// 메뉴가 열린 동안 egui 포커스는 열기 전의 값에서 바뀌지 않는다. egui가 패스를 다시 돌려도, 포커스가 없거나 메뉴보다
/// 먼저·나중에 그리는 위젯에 있어도 같고, 메뉴가 받는 키는 그 위젯을 누르지 않는다.
#[test]
fn an_open_menu_leaves_the_focus_where_it_was_in_every_pass() {
    let mut failed = Vec::new();
    for kind in KINDS {
        for rerun in [false, true] {
            for focus in [None, Some(BEHIND[0]), Some(BEHIND[1]), Some(AFTER)] {
                let mut w = Window::new(&TOOLS);
                let focus = focus.map(Id::new);
                if let Some(id) = focus {
                    w.ctx.memory_mut(|m| m.request_focus(id));
                    w.passes(2);
                }
                w.rerun = rerun;
                w.open(kind);
                w.watch();
                w.passes(5);
                for ev in [
                    key(Key::Tab),
                    BACK_TAB,
                    key(Key::ArrowDown),
                    key(Key::ArrowLeft),
                    Ev::Key(Key::Enter, egui::Modifiers::SHIFT),
                    Ev::Char('q'),
                ] {
                    w.run([ev]);
                    w.passes(2);
                }
                assert!(w.menu_open(kind));
                w.run([key(Key::ArrowUp), key(Key::Enter)]);
                w.passes(2);
                assert!(!w.menu_open(kind));
                if let Some(seen) = w.disturbed(focus) {
                    failed.push(format!("{kind:?} rerun={rerun} {focus:?}: {seen}"));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// 메뉴를 닫는 방법.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Close {
    Escape,
    ClickOutside,
    RunARow,
}

impl Close {
    /// 창에 들어오는 사건. `outside`는 메뉴 밖의 자리다.
    fn events(self, outside: egui::Pos2) -> Vec<Ev> {
        match self {
            Self::Escape => vec![Ev::Escape],
            Self::ClickOutside => vec![Ev::Press(outside), Ev::Release(outside)],
            Self::RunARow => vec![key(Key::ArrowUp), key(Key::Enter)],
        }
    }

    /// 메뉴를 연 적이 없는 창에 들어오는 같은 사건. Esc와 실행 키는 메뉴가 쓰므로 없다.
    fn without_menu(self, outside: egui::Pos2) -> Vec<Ev> {
        match self {
            Self::ClickOutside => self.events(outside),
            Self::Escape | Self::RunARow => Vec::new(),
        }
    }
}

/// 메뉴가 닫힌 뒤 첫 키를 받는 곳.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Next {
    /// 포커스를 가진 창의 버튼.
    Button,
    /// 포커스 위젯이 없는 탐색기.
    Files,
    /// 탐색기의 Find 입력칸.
    Find,
    /// 메뉴 아래에 열려 있던 모달.
    Palette,
    RemoteTool,
}

impl Next {
    fn modal(self) -> Option<&'static str> {
        match self {
            Self::Palette => Some("command_palette"),
            Self::RemoteTool => Some("remote_tool"),
            Self::Button | Self::Files | Self::Find => None,
        }
    }

    /// 첫 키. 모두 이 수신자에서 눈에 보이는 일을 한다.
    fn keys(self) -> Vec<Ev> {
        let left = key(Key::ArrowLeft);
        let down = key(Key::ArrowDown);
        match self {
            Self::Button => vec![key(Key::Tab), left, key(Key::Enter)],
            Self::Files => vec![key(Key::Tab), BACK_TAB, down, Ev::Char('b')],
            Self::Find => vec![key(Key::Tab), left, Ev::Char('b')],
            Self::Palette => vec![down, Ev::Char('b')],
            Self::RemoteTool => vec![key(Key::Tab)],
        }
    }
}

/// 첫 키가 할 수 있는 일.
#[derive(Clone, Debug, PartialEq)]
struct Done {
    /// 포커스를 가진 위젯의 자리. 위젯 id에는 창마다 다른 값이 든다.
    focus: Option<egui::Rect>,
    /// egui가 아니라 창의 명령으로 간 키와 그 수신자.
    commands: Vec<String>,
    clicked: Vec<&'static str>,
    file: Option<&'static str>,
    find: Option<(String, Option<usize>)>,
    palette: Option<String>,
}

fn done(w: &Window) -> Done {
    Done {
        focus: w
            .focused()
            .map(|id| w.ctx.read_response(id).expect("a drawn widget").rect),
        commands: w.commands.clone(),
        clicked: w.clicked.clone(),
        file: w.selected_file(),
        find: w.find_text(),
        palette: w
            .state
            .popups
            .entries_of("command_palette")
            .filter(|popup| popup.open)
            .find_map(|popup| match &popup.payload {
                crate::adapters::ui::popup::PopupPayload::CommandPalette(input) => {
                    Some(format!("{input:?}"))
                }
                _ => None,
            }),
    }
}

fn modal(id: &'static str) -> OpenRequest {
    OpenRequest::new(id, PopupScope::Window)
        .centered()
        .focused()
}

/// `next`가 첫 키를 받을 준비가 된 탐색기 창.
fn window_for(next: Next, dir: &std::path::Path) -> Window {
    let mut w = Window::explorer(dir, &TOOLS);
    match next {
        Next::Button => w.ctx.memory_mut(|m| m.request_focus(Id::new(BEHIND[0]))),
        Next::Files => {}
        Next::Find => {
            w.open_find();
            w.run([Ev::Char('a'), Ev::Char('n')]);
        }
        Next::Palette | Next::RemoteTool => {
            w.open_popup(&modal(next.modal().expect("a modal")));
        }
    }
    w.passes(12);
    w.watch();
    w
}

/// 메뉴를 닫은 직후의 첫 키는 다음 수신자가 받아, 메뉴를 연 적이 없는 창에서와 같은 일을 한다. 닫는 사건과 첫 키는 같은
/// 창 입구로 들어온다. `drawn`은 그 사이에 그린 패스 수다.
#[test]
fn the_first_key_after_a_menu_closes_does_what_it_does_without_the_menu() {
    let dir = tempfile::tempdir().expect("a folder");
    let outside = egui::pos2(700.0, 600.0);
    let mut failed = Vec::new();
    let mut check = |close: Close, next: Next, first: &Ev, drawn: usize| {
        // 같은 패스의 뒤 키는 그 패스가 닫은 메뉴의 몫이다.
        if close == Close::RunARow && drawn == 0 {
            return;
        }
        let act = |w: &mut Window, events: Vec<Ev>| {
            for ev in events {
                w.enter(ev);
            }
            w.passes(drawn);
            w.run([first.clone()]);
            w.passes(2);
            done(w)
        };
        let mut plain = window_for(next, dir.path());
        let mut idle = window_for(next, dir.path());
        idle.run(close.without_menu(outside));
        idle.passes(2);
        let idle = done(&idle);
        let expected = act(&mut plain, close.without_menu(outside));
        if expected == idle {
            failed.push(format!(
                "{close:?} {next:?} {first:?}: the key does nothing without the menu: {idle:?}"
            ));
        }
        for kind in KINDS {
            let mut w = window_for(next, dir.path());
            w.open(kind);
            w.passes(12);
            let got = act(&mut w, close.events(outside));
            if w.menu_open(kind) || got != expected {
                failed.push(format!(
                    "{kind:?} {close:?} {next:?} {first:?} drawn={drawn}: {got:?}\n    != {expected:?}"
                ));
            }
        }
    };
    for next in [
        Next::Button,
        Next::Files,
        Next::Find,
        Next::Palette,
        Next::RemoteTool,
    ] {
        for first in next.keys() {
            for close in [Close::Escape, Close::ClickOutside, Close::RunARow] {
                // 메뉴 밖을 누르면 모달도 그 누름을 받아 닫힌다.
                if next.modal().is_some() && close == Close::ClickOutside {
                    continue;
                }
                for drawn in 0..2 {
                    check(close, next, &first, drawn);
                }
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// 메뉴 위에 열린 모달이 첫 키부터 받아, 메뉴를 연 적이 없는 창에서와 같은 일을 한다.
#[test]
fn a_modal_over_the_menu_does_with_its_first_key_what_it_does_without_the_menu() {
    let dir = tempfile::tempdir().expect("a folder");
    let mut failed = Vec::new();
    for next in [Next::Palette, Next::RemoteTool] {
        let id = next.modal().expect("a modal");
        for first in next.keys() {
            for drawn in 0..2 {
                let open = |w: &mut Window, keys: &[Ev]| {
                    w.open_popup(&modal(id));
                    w.passes(drawn);
                    w.run(keys.iter().cloned());
                    w.passes(3);
                    assert!(w.state.popups.is_open(id));
                    done(w)
                };
                let plain = || window_for(Next::Files, dir.path());
                let idle = open(&mut plain(), &[]);
                let expected = open(&mut plain(), std::slice::from_ref(&first));
                if idle == expected {
                    failed.push(format!("{id} {first:?}: the key does nothing: {idle:?}"));
                }
                for kind in KINDS {
                    let mut w = plain();
                    w.open(kind);
                    w.passes(12);
                    w.run([key(Key::ArrowDown)]);
                    let got = open(&mut w, std::slice::from_ref(&first));
                    if got != expected {
                        failed.push(format!(
                            "{id} {first:?} drawn={drawn} over {kind:?}: {got:?}\n    != {expected:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// 목록이 바뀌는 시점. 활성 행을 고른 뒤 패스를 그리고 키를 주거나, 바뀐 바로 그 패스에 키가 온다.
fn change_tools(then_pass: bool, after: &[&str]) -> (Option<String>, Vec<String>) {
    let mut w = Window::opened(Kind::Tools, &TOOLS);
    w.run([key(Key::ArrowUp), key(Key::ArrowUp)]);
    w.passes(1);
    assert_eq!(w.active().as_deref(), Some("Two"));
    w.set_tools(after);
    if then_pass {
        w.passes(1);
    }
    let active = w.active();
    w.run([key(Key::Enter)]);
    (active, w.chosen(Kind::Tools))
}

#[test]
fn the_marked_tool_stays_marked_when_the_tools_around_it_change() {
    for after in [
        &["New", "One", "Two", "Three"][..],
        &["Two", "Three"],
        &["Three", "Two"],
    ] {
        assert_eq!(
            change_tools(true, after),
            (Some("Two".to_owned()), vec!["Two".to_owned()]),
            "{after:?}"
        );
        assert_eq!(
            change_tools(false, after).1,
            ["Two"],
            "the key comes with the change: {after:?}"
        );
    }
}

#[test]
fn another_tool_in_the_place_of_the_marked_one_is_not_marked_or_run() {
    let after = ["One", "Other", "Three"];
    assert_eq!(change_tools(true, &after), (None, Vec::new()));
    assert_eq!(change_tools(false, &after).1, [""; 0]);
}

/// 고른 도구가 사라지면 다음 이동은 새로 연 메뉴처럼 양 끝에서 시작한다.
#[test]
fn the_keys_start_over_after_the_marked_tool_is_gone() {
    for (step, expected) in [
        (Key::ArrowUp, "Three"),
        (Key::ArrowDown, "Command palette…"),
    ] {
        let mut w = Window::opened(Kind::Tools, &TOOLS);
        w.run([key(Key::ArrowUp), key(Key::ArrowUp)]);
        w.set_tools(&["One", "Other", "Three"]);
        w.run([key(step)]);
        w.passes(1);
        assert_eq!(w.active().as_deref(), Some(expected), "{step:?}");
    }
}

/// 누름과 뗌 사이나 누른 그 패스에 목록이 바뀌어도 화면에서 누른 도구만 실행된다.
#[test]
fn a_click_runs_only_the_tool_it_was_pressed_on() {
    let after = ["New", "One", "Two", "Three"];
    let hovered = || {
        let mut w = Window::opened(Kind::Tools, &TOOLS);
        let at = w.row_center("Two");
        w.point(at);
        (w, at)
    };
    let (mut w, at) = hovered();
    w.run([Ev::Press(at)]);
    w.run([Ev::Release(at)]);
    assert_eq!(w.chosen(Kind::Tools), ["Two"], "the list stays");
    let pressed = |drawn_between: bool, released_on: &str| {
        let (mut w, at) = hovered();
        w.run([Ev::Press(at)]);
        w.set_tools(&after);
        w.passes(usize::from(drawn_between));
        let at = if drawn_between {
            w.row_center(released_on)
        } else {
            at
        };
        w.run([Ev::Release(at)]);
        w.chosen(Kind::Tools)
    };
    assert_eq!(pressed(true, "One"), ["Two"], "One slid under the pointer");
    assert_eq!(
        pressed(true, "Two"),
        ["Two"],
        "Two is where the pointer went"
    );
    assert_eq!(pressed(false, ""), ["Two"], "the old list is on screen");
    let (mut w, at) = hovered();
    w.set_tools(&after);
    w.run([Ev::Press(at), Ev::Release(at)]);
    assert_eq!(
        w.chosen(Kind::Tools),
        ["Two"],
        "one pass takes the click and the new list"
    );
}

/// 그린 우클릭 메뉴의 테두리까지 창 가장자리 여백을 지키고, 여백에 막히지 않으면 누른 자리가 바깥 상자의 모서리다.
/// 위쪽은 모든 팝업처럼 타이틀바 아래다.
#[test]
fn a_context_menu_keeps_the_edge_margin_outside_its_border() {
    let th = crate::theme::theme();
    let margin = th.fallback_menu_edge_margin().value();
    let top = th.titlebar_height.value();
    let mut room = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN).shrink(margin);
    room.min.y = top;
    let drawn = |at| {
        let mut w = Window::new(&[]);
        w.open_at(Kind::Fallback, at);
        w.passes(12);
        w.menu_box()
    };
    let free = drawn(egui::pos2(400.0, 100.0));
    assert_eq!(free.min, egui::pos2(400.0, 100.0));
    let size = free.size();
    for (at, corner) in [
        (egui::Pos2::ZERO, room.min),
        (room.max, room.max - size),
        (SCREEN.to_pos2(), room.max - size),
        (room.max - size, room.max - size),
        (
            room.max - size + egui::vec2(1.0, 1.0),
            room.max - size * 2.0 + egui::vec2(1.0, 1.0),
        ),
    ] {
        let outer = drawn(at);
        assert!(
            (outer.min - corner).length() < 0.01 && room.expand(0.01).contains_rect(outer),
            "click at {at:?}: {outer:?}, expected at {corner:?} in {room:?}"
        );
    }
}

/// 창보다 긴 우클릭 메뉴는 그린 바깥 상자가 타이틀바 아래에서 창 아래쪽 여백까지다. 좁은 창에서도 좌우 여백을 지킨다.
#[test]
fn a_context_menu_longer_than_the_window_keeps_the_margins_when_drawn() {
    let th = crate::theme::theme();
    let margin = th.fallback_menu_edge_margin().value();
    let top = th.titlebar_height.value();
    let labels: Vec<String> = (0..30).map(|i| format!("Remote tool {i}")).collect();
    let tools: Vec<&str> = labels.iter().map(String::as_str).collect();
    for screen in [
        egui::vec2(1280.0, 200.0),
        egui::vec2(1280.0, 400.0),
        egui::vec2(170.0, 400.0),
    ] {
        for at in [egui::Pos2::ZERO, (screen * 0.5).to_pos2(), screen.to_pos2()] {
            let mut w = Window::new(&tools);
            w.screen = screen;
            w.passes(2);
            w.open_at(Kind::Fallback, at);
            w.passes(12);
            let outer = w.menu_box();
            let seen = format!("{screen:?} click at {at:?}: {outer:?}");
            assert!((outer.top() - top).abs() < 0.01, "{seen}");
            assert!((screen.y - outer.bottom() - margin).abs() < 0.01, "{seen}");
            assert!(outer.left() >= margin - 0.01, "{seen}");
            assert!(outer.right() <= screen.x - margin + 0.01, "{seen}");
            if at == screen.to_pos2() {
                assert!((screen.x - outer.right() - margin).abs() < 0.01, "{seen}");
            }
        }
    }
}

/// 창보다 긴 도구 메뉴는 잰 자리 그대로 타이틀바 아래를 채운다. 그리기가 자리와 크기를 다시 바꾸지 않는다.
#[test]
fn a_tools_menu_longer_than_the_window_is_drawn_in_the_room_it_was_measured_for() {
    let mut w = Window::new(&["One"]);
    w.screen = egui::vec2(1280.0, 200.0);
    w.passes(2);
    w.open(Kind::Tools);
    w.passes(12);
    let room = crate::adapters::ui::sidebar::tools::room(&w.ctx);
    let outer = w.menu_box();
    assert!(
        (outer.top() - room.top()).abs() < 0.01,
        "{outer:?} in {room:?}"
    );
    assert!(
        (outer.bottom() - room.bottom()).abs() < 0.01,
        "{outer:?} in {room:?}"
    );
}
