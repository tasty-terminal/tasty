//! 남는 눌림(`state::held_keys`). egui 에 실은 누름의 뗌은 포커스가 옮겨도 egui 로 가고, OS 포커스 상실과 모달
//! 진입은 그 자리에서 눌림을 푼다. 입력은 창과 같은 끊기·게이트(`WindowInput`), 패스는 egui 패스와 같은 분할로
//! 밟고 눌림은 창 egui 의 `keys_down` 으로 본다.

use egui::{Event, Key, Modifiers};

use super::press_cut::{Scene, drain, open_scene};
use crate::adapters::ui::chrome::search_bar::SEARCH_BAR_POPUP_ID;
use crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput;
use crate::state::focusing::focus_node::FocusNode;

fn key_a(pressed: bool) -> Event {
    Event::Key {
        key: Key::A,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

/// 창이 받은 A 누름·뗌 하나(`WindowInput::key`). egui 게이트 결과다.
fn send_a(s: &mut Scene, input: &mut WindowInput, pressed: bool) -> Option<bool> {
    let engine = s.session.borrow_mut();
    input.key(&mut s.state, &engine.read(), false, key_a(pressed))
}

fn a_held(s: &Scene) -> bool {
    s.ctx.input(|i| i.keys_down.contains(&Key::A))
}

/// 검색창(`Text`) 포커스에서 A 를 눌러 그린 장면. egui 는 A 를 눌린 채로 안다.
fn held_in_search(s: &mut Scene, input: &mut WindowInput) {
    assert!(send_a(s, input, true).is_some(), "검색창이 받는다");
    drain(s, input);
    assert!(a_held(s));
}

/// 단축키가 검색창을 닫아 포커스 노드가 터미널로 옮긴다.
fn close_search_by_shortcut(s: &mut Scene) {
    s.state.popups.close(SEARCH_BAR_POPUP_ID);
    let engine = s.session.borrow_mut();
    s.state.normalize_focus(&engine.read());
    assert!(matches!(
        s.state.focus_node(&engine.read()),
        FocusNode::Surface(_)
    ));
}

/// 검색창에서 누른 키의 뗌은 단축키가 포커스를 터미널로 옮긴 뒤에도 egui 로 가 눌림을 푼다.
#[test]
fn a_release_after_a_focus_moving_shortcut_reaches_the_press_receiver() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    held_in_search(&mut s, &mut input);
    close_search_by_shortcut(&mut s);
    assert!(
        send_a(&mut s, &mut input, false).is_some(),
        "짝 누름의 수신자"
    );
    drain(&mut s, &mut input);
    assert!(!a_held(&s));
}

/// 같은 수신자의 뗌은 지금처럼 egui 로 간다.
#[test]
fn a_release_on_the_same_receiver_is_unchanged() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    held_in_search(&mut s, &mut input);
    assert!(send_a(&mut s, &mut input, false).is_some());
    drain(&mut s, &mut input);
    assert!(!a_held(&s));
}

/// egui 에 싣지 않은 누름(터미널)의 뗌은 그 뒤 팝업이 포커스여도 egui 로 가지 않는다.
#[test]
fn a_release_of_a_terminal_press_stays_off_egui() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    close_search_by_shortcut(&mut s);
    assert_eq!(send_a(&mut s, &mut input, true), None, "터미널이 받는다");
    s.state
        .popups
        .open_request(
            &crate::intent::OpenRequest::new(
                SEARCH_BAR_POPUP_ID,
                crate::adapters::ui::popup::PopupScope::Surface(super::SURFACE_R),
            )
            .focused(),
            true,
        )
        .expect("검색창이 다시 열린다");
    {
        let engine = s.session.borrow_mut();
        s.state.normalize_focus(&engine.read());
    }
    assert_eq!(send_a(&mut s, &mut input, false), None);
}

/// 창이 OS 포커스를 잃었다가 되찾는다(`MainView` 의 `Focused` 처리). 푸는 뗌은 창 egui 입력에 넣는다.
fn window_focus(s: &mut Scene, input: &mut WindowInput, focused: bool) {
    let releases = s.state.release_on_window_focus(focused);
    input.queue_mut().extend(releases);
    drain(s, input);
}

/// OS 포커스 상실은 합성 짝뗌을 기다리지 않고 egui 의 눌림을 푼다.
#[test]
fn a_window_focus_loss_leaves_no_held_key_in_the_receiver() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    held_in_search(&mut s, &mut input);
    window_focus(&mut s, &mut input, false);
    assert!(!a_held(&s));
}

/// 포커스를 되찾은 뒤 첫 누름은 검색창이 받고 그 뗌도 짝을 찾는다.
#[test]
fn the_first_press_after_focus_returns_is_handled() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    held_in_search(&mut s, &mut input);
    window_focus(&mut s, &mut input, false);
    window_focus(&mut s, &mut input, true);
    assert!(send_a(&mut s, &mut input, true).is_some());
    drain(&mut s, &mut input);
    assert!(a_held(&s));
    assert!(send_a(&mut s, &mut input, false).is_some());
    drain(&mut s, &mut input);
    assert!(!a_held(&s));
}

/// 모달이 열린다(`App::open_modal`). 푸는 뗌은 창 egui 입력에 넣는다.
fn modal_entry(s: &mut Scene, input: &mut WindowInput) {
    let releases = s.state.release_on_modal_entry();
    input.queue_mut().extend(releases);
    drain(s, input);
}

/// 모달이 열리기 전에 누른 키는 모달 진입 때 풀린다(모달 중 뗌은 막힌다).
#[test]
fn a_key_held_before_a_modal_opens_is_released_on_entry() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    held_in_search(&mut s, &mut input);
    modal_entry(&mut s, &mut input);
    assert!(!a_held(&s));
}

/// 모달이 닫힌 뒤 첫 누름은 검색창이 받고 그 뗌도 짝을 찾는다.
#[test]
fn the_first_press_after_the_modal_closes_is_handled() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    held_in_search(&mut s, &mut input);
    modal_entry(&mut s, &mut input);
    assert!(send_a(&mut s, &mut input, true).is_some());
    drain(&mut s, &mut input);
    assert!(a_held(&s));
    assert!(send_a(&mut s, &mut input, false).is_some());
    drain(&mut s, &mut input);
    assert!(!a_held(&s));
}

/// Given egui 에 실은 A 누름(plugin 팝업이 받았든 아니든), When 게이트가 egui 로 보내지 않는 자리에서 A 를 떼면, Then 그
/// 뗌은 egui 입력에 실려 egui 의 눌림 기록을 푼다. 누름을 받은 plugin 팝업에 뗌을 보내는 일은 wire 수집이 한다
/// (`plugin_bridge::PluginKeyBindings`). 포커스 상실은 남은 눌림 하나를 푸는 뗌 하나다.
#[test]
fn a_release_of_a_loaded_press_is_loaded_in_order() {
    let mut s = open_scene(|_| {});
    let fed = s.state.pair_key_release(Some((Key::A, true)), Some(true));
    assert_eq!(fed, Some(true));
    assert_eq!(
        s.state.pair_key_release(Some((Key::A, false)), None),
        Some(false),
        "the release goes into egui's input"
    );
    s.state.pair_key_release(Some((Key::B, true)), Some(true));
    assert_eq!(s.state.release_on_window_focus(false).len(), 1);
    assert!(
        s.state.release_on_window_focus(false).is_empty(),
        "released once"
    );
}

/// egui 에 실은 Esc 누름도 포커스 상실과 모달 진입 때 뗌 하나로 풀린다. 터미널로 간 Esc 와 이미 뗀 Esc 는 풀 것이 없다.
#[test]
fn an_escape_pressed_in_egui_is_released_when_the_window_stops_seeing_it() {
    let mut s = open_scene(|_| {});
    for leave in [
        |s: &mut Scene| s.state.release_on_window_focus(false),
        |s: &mut Scene| s.state.release_on_modal_entry(),
    ] {
        for (pressed, fed, count) in [
            (&[true][..], Some(true), 1),
            (&[true, true][..], Some(true), 1),
            (&[true][..], None, 0),
            (&[true, false][..], Some(true), 0),
        ] {
            for pressed in pressed {
                let passed = s.state.pair_key_release(Some((Key::Escape, *pressed)), fed);
                assert_eq!(passed, fed, "the gate's answer for Escape stands");
            }
            let releases = leave(&mut s);
            assert_eq!(releases.len(), count, "{pressed:?} {fed:?}");
            assert!(releases.iter().all(|event| matches!(
                event,
                Event::Key {
                    key: Key::Escape,
                    pressed: false,
                    ..
                }
            )));
            assert!(leave(&mut s).is_empty(), "released once");
        }
    }
}

/// Given host 팝업이 받은 A 누름이 남아 있다, When 키 주인이 바뀐 뒤 A 를 떼면, Then 뗌은 egui 로 간다.
#[test]
fn a_host_press_release_still_goes_to_egui() {
    let mut s = open_scene(|_| {});
    s.state.pair_key_release(Some((Key::A, true)), Some(true));
    let fed = s.state.pair_key_release(Some((Key::A, false)), None);
    assert_eq!(fed, Some(false));
}

/// 자동 반복 A 누름 하나(`repeat`). 창처럼 단계 4 직후 누름 표가 판정을 바꾼다(`state::held_keys`).
fn send_a_repeat(s: &mut Scene, input: &mut WindowInput) -> Option<bool> {
    let engine = s.session.borrow_mut();
    let repeat = Event::Key {
        key: Key::A,
        physical_key: None,
        pressed: true,
        repeat: true,
        modifiers: Modifiers::NONE,
    };
    input.key(&mut s.state, &engine.read(), false, repeat)
}

/// 마지막 키 사건의 단계 4 수신자.
fn last_receiver(
    input: &WindowInput,
) -> Option<crate::adapters::ui::input::key_route::KeyReceiver> {
    match input.last_decision() {
        crate::adapters::ui::input::key_nodes::KeyDecision::Path(routed) => Some(routed.receiver),
        crate::adapters::ui::input::key_nodes::KeyDecision::Current => None,
    }
}

/// 창의 끝 목적지 단계가 터미널로 보낸 A 누름 하나(`MainView::handle_keyboard_input` 이 그 surface 를 누름 노드로
/// 적는다).
fn press_a_into_terminal(s: &mut Scene, input: &mut WindowInput, sid: u32) {
    assert_eq!(send_a(s, input, true), None, "터미널이 받는다");
    let engine = s.session.borrow_mut();
    s.state.note_press_node(
        &engine.read(),
        Some((Key::A, crate::state::focusing::held_keys::KeyPhase::Press)),
        crate::adapters::ui::input::key_route::KeyReceiver::Surface(sid),
    );
}

/// 창 범위 덮개를 열고 포커스를 맞춘다.
fn open_window_cover(s: &mut Scene, input: &mut WindowInput) {
    let mut p = crate::adapters::ui::popup::PopupState::new(
        "held_key_cover",
        "cover".to_string(),
        egui::vec2(120.0, 60.0),
        crate::adapters::ui::popup::PopupScope::Window,
    );
    p.look = p.look.covering(true);
    p.declared_look = p.look;
    s.state.popups.register(p);
    s.state
        .popups
        .open_request(
            &crate::intent::OpenRequest::new(
                "held_key_cover",
                crate::adapters::ui::popup::PopupScope::Window,
            )
            .centered()
            .focused(),
            true,
        )
        .expect("덮개가 열린다");
    drain(s, input);
    let engine = s.session.borrow_mut();
    s.state.normalize_focus(&engine.read());
}

/// D6 (가): Given 검색창이 A 누름을 받았다, When 단축키가 검색창을 닫아 포커스가 R 터미널로 간 뒤 A 의 자동 반복이
/// 오면, Then 누름 노드가 없어졌으므로 반복은 버려지고 R 터미널에 가지 않는다(부록 RS-MHID-4 와 같은 꼴). 뗌은 짝
/// 누름 기록을 따라 egui 로 간다.
#[test]
fn a_repeat_after_the_press_node_closes_is_dropped() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    held_in_search(&mut s, &mut input);
    close_search_by_shortcut(&mut s);
    assert_eq!(send_a_repeat(&mut s, &mut input), None);
    assert_eq!(
        input.last_held_route(),
        crate::state::focusing::held_keys::HeldRoute::Dropped
    );
    assert_eq!(
        last_receiver(&input),
        Some(crate::adapters::ui::input::key_route::KeyReceiver::Drop),
        "끝 목적지 단계(터미널)도 받지 않는다"
    );
    assert!(send_a(&mut s, &mut input, false).is_some());
    drain(&mut s, &mut input);
    assert!(!a_held(&s));
}

/// D6 (가): Given R 검색창이 A 누름을 받았다, When L 을 눌러 포커스가 L 터미널로 가고 검색창은 보이는 채 남은 뒤 A 의
/// 자동 반복이 오면, Then 반복은 L 터미널이 아니라 누름 노드인 검색창으로 간다(egui 에 실려 검색창에 묶인다). plugin
/// 팝업의 같은 장면은 `plugin_bridge::popup_render` `a_repeat_after_a_focus_move_stays_with_the_popup_that_took_the_press`.
#[test]
fn a_repeat_after_a_click_moves_focus_away_from_a_visible_press_node_reaches_the_press_node() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    held_in_search(&mut s, &mut input);
    super::press_cut::activate(&mut s, super::PANE_L);
    {
        let engine = s.session.borrow_mut();
        assert!(s.state.popups.is_open(SEARCH_BAR_POPUP_ID));
        assert!(matches!(
            s.state.focus_node(&engine.read()),
            FocusNode::Surface(_)
        ));
    }
    assert!(
        send_a_repeat(&mut s, &mut input).is_some(),
        "egui 에 싣는다"
    );
    assert_eq!(
        input.last_held_route(),
        crate::state::focusing::held_keys::HeldRoute::Owned
    );
    assert_eq!(
        last_receiver(&input),
        Some(crate::adapters::ui::input::key_route::KeyReceiver::Popup(
            s.search
        ))
    );
    assert!(
        send_a(&mut s, &mut input, false).is_some(),
        "뗌은 짝 누름의 수신자"
    );
    drain(&mut s, &mut input);
    assert!(!a_held(&s));
}

/// Given 검색창이 A 누름을 받았다, When 포커스를 옮기지 않고 반복이 오면, Then 반복은 검색창으로 간다(전과 같다).
#[test]
fn a_repeat_without_a_focus_move_reaches_the_press_node() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    held_in_search(&mut s, &mut input);
    assert!(send_a_repeat(&mut s, &mut input).is_some());
    assert_eq!(
        last_receiver(&input),
        Some(crate::adapters::ui::input::key_route::KeyReceiver::Popup(
            s.search
        ))
    );
}

/// D6 (가): Given 검색창이 A 누름을 받았다, When 검색창 범위가 숨은(작업 공간·탭 전환) 뒤 반복이 오면, Then 반복은
/// 버려진다.
#[test]
fn a_repeat_after_the_press_node_is_hidden_is_dropped() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    held_in_search(&mut s, &mut input);
    s.state
        .popups
        .instance_mut(s.search)
        .expect("검색창")
        .scope_visible = false;
    assert_eq!(send_a_repeat(&mut s, &mut input), None);
    assert_eq!(
        input.last_held_route(),
        crate::state::focusing::held_keys::HeldRoute::Dropped
    );
}

/// D6 (가): Given R 터미널이 A 누름을 받았다, When 덮지 않는 검색창이 열려 포커스를 가져간 뒤 반복이 오면, Then 반복은
/// 검색창이 아니라 누름 노드인 R 터미널로 간다(egui 에 싣지 않는다).
#[test]
fn a_terminal_repeat_after_a_popup_takes_the_focus_reaches_the_terminal() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    close_search_by_shortcut(&mut s);
    press_a_into_terminal(&mut s, &mut input, super::SURFACE_R);
    s.state
        .popups
        .open_request(
            &crate::intent::OpenRequest::new(
                SEARCH_BAR_POPUP_ID,
                crate::adapters::ui::popup::PopupScope::Surface(super::SURFACE_R),
            )
            .focused(),
            true,
        )
        .expect("검색창이 다시 열린다");
    {
        let engine = s.session.borrow_mut();
        s.state.normalize_focus(&engine.read());
        assert!(matches!(
            s.state.focus_node(&engine.read()),
            FocusNode::Popup(_)
        ));
    }
    assert_eq!(
        send_a_repeat(&mut s, &mut input),
        None,
        "egui 에 싣지 않는다"
    );
    assert_eq!(
        input.last_held_route(),
        crate::state::focusing::held_keys::HeldRoute::Owned
    );
    assert_eq!(
        last_receiver(&input),
        Some(crate::adapters::ui::input::key_route::KeyReceiver::Surface(
            super::SURFACE_R
        ))
    );
    assert_eq!(
        send_a(&mut s, &mut input, false),
        None,
        "터미널 누름의 뗌은 egui 로 가지 않는다"
    );
    assert_eq!(
        s.state.held_presses.node_of(Key::A),
        None,
        "뗌이 기록을 지운다"
    );
}

/// D6 (가): Given R 터미널이 A 누름을 받았다, When 창 범위 덮개가 열린 뒤 반복이 오면, Then 누름 노드가 가려졌으므로
/// 반복은 버려진다.
#[test]
fn a_terminal_repeat_under_a_cover_is_dropped() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    close_search_by_shortcut(&mut s);
    press_a_into_terminal(&mut s, &mut input, super::SURFACE_R);
    open_window_cover(&mut s, &mut input);
    assert_eq!(send_a_repeat(&mut s, &mut input), None);
    assert_eq!(
        input.last_held_route(),
        crate::state::focusing::held_keys::HeldRoute::Dropped
    );
}

/// Given 누름 노드가 적히지 않은 키(단축키가 가져간 누름처럼), When 반복이 오면, Then 표는 판정을 바꾸지 않는다(보통
/// 창 키 규칙).
#[test]
fn a_repeat_without_a_press_node_keeps_the_window_rule() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    close_search_by_shortcut(&mut s);
    assert_eq!(send_a(&mut s, &mut input, true), None);
    assert_eq!(send_a_repeat(&mut s, &mut input), None);
    assert_eq!(
        input.last_held_route(),
        crate::state::focusing::held_keys::HeldRoute::Fresh
    );
}

/// Given 누름 노드가 적힌 키, When 같은 키의 새 누름(반복 아님)이 오면, Then 앞 누름의 노드를 지우고 새 누름이 다시
/// 적는다. 뗌 뒤 새 누름의 반복은 새 누름 노드를 따른다.
#[test]
fn a_fresh_press_replaces_the_press_node() {
    let mut s = open_scene(|_| {});
    let mut input = WindowInput::default();
    held_in_search(&mut s, &mut input);
    assert!(matches!(
        s.state.held_presses.node_of(Key::A),
        Some(crate::state::focusing::held_keys::PressNode::Popup { .. })
    ));
    assert!(send_a(&mut s, &mut input, false).is_some());
    drain(&mut s, &mut input);
    close_search_by_shortcut(&mut s);
    press_a_into_terminal(&mut s, &mut input, super::SURFACE_R);
    assert!(matches!(
        s.state.held_presses.node_of(Key::A),
        Some(crate::state::focusing::held_keys::PressNode::Surface {
            sid: super::SURFACE_R,
            ..
        })
    ));
}
