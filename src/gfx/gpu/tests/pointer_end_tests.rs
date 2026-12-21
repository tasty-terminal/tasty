use super::end_pointer;
use crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput;
use crate::adapters::ui::popup::{PopupManager, key_input::frame_keys::InputCuts};

/// 위젯이 입력을 받는 화면. `Area`의 첫 패스는 크기만 재고, 누름은 앞 패스의 위젯 자리로 판정하므로 먼저 두 번 그린다.
fn ready() -> egui::Context {
    let ctx = tasty_egui_theme::new_context();
    pass(&ctx, vec![]);
    pass(&ctx, vec![]);
    ctx
}

/// 한 패스에서 위젯이 본 것. `Response`의 클릭은 부를 때의 입력을 읽으므로 그 패스 안에서 적는다.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Seen {
    clicked: bool,
    dragged: bool,
    drag_stopped: bool,
}

/// 한 위젯이 있는 화면의 한 패스. 위젯이 본 것과 패스의 커서를 돌려준다.
fn pass(ctx: &egui::Context, events: Vec<egui::Event>) -> (Seen, egui::CursorIcon) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(200.0, 200.0),
        )),
        events,
        ..Default::default()
    };
    let mut seen = Seen::default();
    let mut output = ctx.run_pass(raw, |ctx| {
        egui::Area::new(egui::Id::unique("end_pointer"))
            .fixed_pos(egui::pos2(20.0, 20.0))
            .show(ctx, |ui| {
                let (_, r) =
                    ui.allocate_exact_size(egui::vec2(80.0, 80.0), egui::Sense::click_and_drag());
                let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
                seen = Seen {
                    clicked: r.clicked(),
                    dragged: r.dragged(),
                    drag_stopped: r.drag_stopped(),
                };
            });
    });
    output.textures_delta.clear();
    (seen, output.platform_output.cursor_icon)
}

fn button(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn press(pos: egui::Pos2) -> egui::Event {
    button(pos, egui::PointerButton::Primary, true)
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// 창이 사건 사이에서 끊은 큐. 몫마다 패스 하나로 그린다.
fn queue(segments: &[&[egui::Event]]) -> (Vec<egui::Event>, InputCuts) {
    let (mut events, mut cuts) = (Vec::new(), InputCuts::default());
    for (n, segment) in segments.iter().enumerate() {
        if n > 0 {
            cuts.cut_at(events.len());
        }
        events.extend_from_slice(segment);
    }
    (events, cuts)
}

const ON: egui::Pos2 = egui::pos2(50.0, 50.0);

/// 끊은 자리도 키도 없는 큐에서 포인터를 끝낸다.
fn end_alone(ctx: &egui::Context, events: &mut Vec<egui::Event>) {
    let (mut cuts, mut popups) = (InputCuts::default(), PopupManager::new());
    end_pointer(ctx, events, &mut cuts, &mut popups);
}

/// Given 위젯 위에 올린 포인터, When 포인터를 끝내면, Then 커서가 기본으로 돌아가고 다음 이동에서 다시 정해진다.
#[test]
fn ending_the_pointer_returns_the_cursor_to_the_default() {
    let ctx = ready();
    pass(&ctx, vec![egui::Event::PointerMoved(ON)]);
    assert_eq!(pass(&ctx, vec![]).1, egui::CursorIcon::PointingHand);

    let mut events = Vec::new();
    end_alone(&ctx, &mut events);
    pass(&ctx, events);
    assert_eq!(pass(&ctx, vec![]).1, egui::CursorIcon::Default);

    pass(&ctx, vec![egui::Event::PointerMoved(ON)]);
    assert_eq!(pass(&ctx, vec![]).1, egui::CursorIcon::PointingHand);
}

/// Given 위젯을 누른 버튼(지난 패스에 들어갔거나 아직 기다리는 누름), When 포인터를 끝내면, Then 버튼이 풀리고 클릭도
/// 끌기 끝도 생기지 않는다.
#[test]
fn ending_the_pointer_releases_a_held_button_without_a_click() {
    for waiting in [false, true] {
        let ctx = ready();
        pass(&ctx, vec![egui::Event::PointerMoved(ON)]);
        let mut events = vec![press(ON)];
        if !waiting {
            pass(&ctx, std::mem::take(&mut events));
            assert!(ctx.input(|i| i.pointer.primary_down()));
        }
        end_alone(&ctx, &mut events);
        let ended = pass(&ctx, events).0;
        let after = pass(&ctx, vec![]).0;
        assert!(!ctx.input(|i| i.pointer.any_down()), "waiting={waiting}");
        assert_eq!([ended, after], [Seen::default(); 2], "waiting={waiting}");
    }
}

/// Given 위젯을 끄는 중, When 포인터를 끝내면, Then 끌기 끝을 알리지 않고 멈춘다.
#[test]
fn ending_the_pointer_drops_a_drag_without_finishing_it() {
    let ctx = ready();
    pass(&ctx, vec![egui::Event::PointerMoved(ON)]);
    pass(&ctx, vec![press(ON)]);
    pass(
        &ctx,
        vec![egui::Event::PointerMoved(ON + egui::vec2(20.0, 0.0))],
    );
    assert!(pass(&ctx, vec![]).0.dragged);

    let mut events = Vec::new();
    end_alone(&ctx, &mut events);
    let ended = pass(&ctx, events).0;
    assert_eq!(ended, Seen::default());
}

/// Given 위젯을 누르고 끌기로 셀 만큼 움직인 사건이 아직 그리지 않은 앞 몫에 있고 그 뒤에서 키가 큐를 끊었다,
/// When 포인터를 끝내고 몫마다 그리면, Then 어느 패스에서도 클릭·끌기·끌기 끝이 생기지 않고 키의 순서와 몫의 수는
/// 그대로다.
#[test]
fn ending_the_pointer_covers_a_press_waiting_before_a_cut() {
    let moved = egui::Event::PointerMoved(ON + egui::vec2(20.0, 0.0));
    for segments in [
        vec![vec![press(ON), moved.clone()], vec![key(egui::Key::A)]],
        vec![
            vec![press(ON)],
            vec![key(egui::Key::A), moved],
            vec![key(egui::Key::B)],
        ],
    ] {
        let ctx = ready();
        pass(&ctx, vec![egui::Event::PointerMoved(ON)]);
        let parts: Vec<&[egui::Event]> = segments.iter().map(Vec::as_slice).collect();
        let (mut events, mut cuts) = queue(&parts);
        end_pointer(&ctx, &mut events, &mut cuts, &mut PopupManager::new());
        let (mut seen, mut keys) = (Vec::new(), Vec::new());
        WindowInput::queued(events, cuts).drain(|events| {
            keys.push(
                events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Key { key, .. } => Some(*key),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
            );
            seen.push(pass(&ctx, events).0);
        });
        seen.push(pass(&ctx, vec![]).0);
        assert_eq!(seen, vec![Seen::default(); segments.len() + 1]);
        assert!(!ctx.input(|i| i.pointer.any_down()));
        let want = [vec![], vec![egui::Key::A], vec![egui::Key::B]];
        assert_eq!(keys, want[..segments.len()]);
    }
}

/// Given 지난 패스에 누른 버튼을 끄는 이동이 앞 몫에 남은 채 키가 큐를 끊었다, When 포인터를 끝내고 몫마다 그리면,
/// Then 앞 몫에서 끌기를 다시 시작하지 않는다.
#[test]
fn ending_the_pointer_covers_a_drag_continued_before_a_cut() {
    let ctx = ready();
    pass(&ctx, vec![egui::Event::PointerMoved(ON)]);
    pass(&ctx, vec![press(ON)]);
    let moved = |x: f32| egui::Event::PointerMoved(ON + egui::vec2(x, 0.0));
    pass(&ctx, vec![moved(20.0)]);
    let (mut events, mut cuts) = queue(&[&[moved(25.0)], &[key(egui::Key::A), moved(30.0)]]);
    end_pointer(&ctx, &mut events, &mut cuts, &mut PopupManager::new());
    let mut seen = Vec::new();
    WindowInput::queued(events, cuts).drain(|events| seen.push(pass(&ctx, events).0));
    assert_eq!(seen, vec![Seen::default(); 2]);
}

/// `time`에 그린 한 패스의 원시 클릭 횟수(없으면 0). 버튼을 뗄 때 egui가 적는 값이라 위젯과 무관하다.
fn clicks_at(ctx: &egui::Context, time: f64, events: Vec<egui::Event>) -> u32 {
    let raw = egui::RawInput {
        time: Some(time),
        events,
        ..Default::default()
    };
    let mut clicks = 0;
    ctx.run_pass(raw, |ctx| {
        clicks = ctx.input(|i| {
            use egui::PointerButton::{Primary, Secondary};
            if i.pointer.button_triple_clicked(Primary) {
                3
            } else if i.pointer.button_double_clicked(Primary) {
                2
            } else {
                u32::from(i.pointer.button_clicked(Primary) || i.pointer.button_clicked(Secondary))
            }
        });
    })
    .textures_delta
    .clear();
    clicks
}

/// Given 주 버튼을 누른 채 다른 버튼을 눌렀다 떼어 egui에 누른 자리가 없다, When 남은 버튼 하나나 둘을 누른 채
/// 포인터를 끝내면, Then 그 뗌이 클릭으로 기록되지 않고 바로 이어지는 클릭도 더블클릭이 아니다.
#[test]
fn ending_the_pointer_records_no_click_after_another_button_was_released() {
    use egui::PointerButton::{Middle, Primary, Secondary};
    for held in [vec![Primary], vec![Primary, Secondary]] {
        let ctx = tasty_egui_theme::new_context();
        for b in &held {
            clicks_at(&ctx, 1.0, vec![button(ON, *b, true)]);
        }
        clicks_at(&ctx, 1.1, vec![button(ON, Middle, true)]);
        clicks_at(&ctx, 1.2, vec![button(ON, Middle, false)]);
        assert_eq!(ctx.input(|i| i.pointer.press_origin()), None);

        let mut events = Vec::new();
        end_alone(&ctx, &mut events);
        assert_eq!(clicks_at(&ctx, 3.0, events), 0, "{held:?}");
        assert!(!ctx.input(|i| i.pointer.any_down()), "{held:?}");
        let click = vec![button(ON, Primary, true), button(ON, Primary, false)];
        assert_eq!(clicks_at(&ctx, 3.1, click), 1, "{held:?}");
    }
}

/// Given 아직 그리지 않은 한 몫에 두 버튼의 누름과 먼저 누른 버튼의 뗌이 있다, When 포인터를 끝내면, Then 이미 끝난
/// 클릭은 남고 누른 채인 버튼은 클릭 없이 풀린다.
#[test]
fn ending_the_pointer_keeps_a_click_finished_while_another_button_is_held() {
    use egui::PointerButton::{Primary, Secondary};
    for (done, held) in [(Primary, Secondary), (Secondary, Primary)] {
        let ctx = tasty_egui_theme::new_context();
        clicks_at(&ctx, 1.0, vec![egui::Event::PointerMoved(ON)]);
        let mut events = vec![
            button(ON, done, true),
            button(ON, held, true),
            button(ON, done, false),
        ];
        end_alone(&ctx, &mut events);
        let raw = egui::RawInput {
            time: Some(1.1),
            events,
            ..Default::default()
        };
        let mut clicked = [false; 2];
        ctx.run_pass(raw, |ctx| {
            clicked = ctx.input(|i| [done, held].map(|b| i.pointer.button_clicked(b)));
        })
        .textures_delta
        .clear();
        assert_eq!(clicked, [true, false], "{done:?} then {held:?}");
        assert!(!ctx.input(|i| i.pointer.any_down()), "{done:?}");
    }
}

/// Given 맞닿은 위젯 A와 B가 있고, 한 몫에서 A를 누르고 클릭 거리 안의 B 쪽에서 다른 버튼을 누른 뒤 A에서 먼저 누른
/// 버튼을 뗐다, When 포인터를 끝내면, Then 클릭은 A에 가고 B에는 가지 않는다.
#[test]
fn ending_the_pointer_leaves_a_finished_click_on_its_own_widget() {
    use egui::PointerButton::{Primary, Secondary};
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 50.0));
    let (a, b) = screen.split_left_right_at_x(50.0);
    let (on_a, on_b) = (egui::pos2(48.0, 25.0), egui::pos2(52.0, 25.0));
    for (done, held) in [(Primary, Secondary), (Secondary, Primary)] {
        let ctx = tasty_egui_theme::new_context();
        let draw = |events| {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut seen = [[false; 2]; 2];
            ctx.run_pass(raw, |ctx| {
                let frame = egui::Frame::NONE;
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default()
                        .frame(frame)
                        .show(root_ui, |ui| {
                            seen = [a, b].map(|rect| {
                                let id = ui.scope_id().with(rect.left() as i32);
                                let r = ui.interact(rect, id, egui::Sense::click());
                                [done, held].map(|button| r.clicked_by(button))
                            });
                        })
                });
            })
            .textures_delta
            .clear();
            seen
        };
        draw(vec![]);
        let mut events = vec![
            button(on_a, done, true),
            egui::Event::PointerMoved(on_b),
            button(on_b, held, true),
            egui::Event::PointerMoved(on_a),
            button(on_a, done, false),
        ];
        end_alone(&ctx, &mut events);
        let seen = draw(events);
        assert_eq!(seen, [[true, false], [false; 2]], "{done:?} then {held:?}");
        assert!(!ctx.input(|i| i.pointer.any_down()), "{done:?}");
    }
}

/// Given 먼저 누른 버튼의 뗌이 다음 몫에 있다, When 포인터를 끝내면, Then 누른 채인 버튼은 자기 몫 안에서 풀린다.
#[test]
fn ending_the_pointer_releases_a_press_inside_its_own_segment() {
    use egui::PointerButton::{Primary, Secondary};
    let ctx = tasty_egui_theme::new_context();
    clicks_at(&ctx, 1.0, vec![egui::Event::PointerMoved(ON)]);
    let first = [button(ON, Primary, true), button(ON, Secondary, true)];
    let (mut events, mut cuts) = queue(&[&first, &[button(ON, Primary, false)]]);
    end_pointer(&ctx, &mut events, &mut cuts, &mut PopupManager::new());
    let rest = events.split_off(cuts.end_of_segment(0, events.len()));
    assert!(!rest.is_empty());
    clicks_at(&ctx, 1.1, events);
    let down = [Primary, Secondary].map(|b| ctx.input(|i| i.pointer.button_down(b)));
    assert_eq!(down, [true, false]);
    clicks_at(&ctx, 1.2, rest);
    assert!(!ctx.input(|i| i.pointer.any_down()));
}

/// Given 포인터를 끝낸 뒤, When 막힘이 풀려 그 누름의 실제 뗌이 오면, Then 클릭으로 기록되지 않는다.
#[test]
fn a_late_release_after_the_pointer_ended_is_not_a_click() {
    let ctx = tasty_egui_theme::new_context();
    clicks_at(&ctx, 1.0, vec![press(ON)]);
    let mut events = Vec::new();
    end_alone(&ctx, &mut events);
    assert_eq!(clicks_at(&ctx, 1.1, events), 0);
    let late = vec![
        egui::Event::PointerMoved(ON),
        button(ON, egui::PointerButton::Primary, false),
    ];
    assert_eq!(clicks_at(&ctx, 1.2, late), 0);
}

/// Given 원격 도구 팝업의 왼쪽 테두리나 제목 줄을 누르고 움직인 사건이 아직 그리지 않은 몫들에 나뉘어 있다, When
/// 창이 하듯 팝업의 동작과 포인터를 끝내고 몫마다 그리면, Then 크기 조절도 이동도 시작하지 않는다.
#[test]
fn ending_the_pointer_keeps_a_popup_from_resizing_in_a_waiting_segment() {
    use crate::adapters::ui::popup::{defs, kinds::remote_tool::REMOTE_TOOL_POPUP_ID};
    use tasty_model::{PhysicalPx, PhysicalRect, popup_kind::PopupScope};
    crate::i18n::init("en");
    let size = egui::vec2(1600.0, 900.0);
    let term = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(size.x),
        height: PhysicalPx(size.y),
    };
    for title in [false, true] {
        let (mut state, mut session) = crate::state::tests::test_state();
        let engine = session.borrow_mut();
        let read = engine.read();
        let ctx = tasty_egui_theme::new_context();
        let draw = |state: &mut crate::state::MainViewState, events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            ctx.run_pass(raw, |ctx| {
                crate::adapters::ui::draw_popups(ctx, state, &read, &[], term, 1.0);
            })
            .textures_delta
            .clear();
            state.press_snapshot = None;
            state
                .popups
                .visible_rect(REMOTE_TOOL_POPUP_ID)
                .expect("열린 팝업")
        };
        for def in defs::all_defs() {
            state.popups.register_def(def, 1.0);
        }
        state
            .popups
            .open_request(
                &crate::intent::OpenRequest::new(REMOTE_TOOL_POPUP_ID, PopupScope::Window)
                    .at(egui::pos2(300.0, 120.0))
                    .focused(),
                true,
            )
            .expect("열린다");
        for _ in 0..3 {
            draw(&mut state, vec![]);
        }
        let rect = draw(&mut state, vec![]);
        let at = if title {
            rect.min + egui::vec2(60.0, 14.0)
        } else {
            egui::pos2(rect.min.x + 3.0, rect.center().y)
        };
        draw(&mut state, vec![egui::Event::PointerMoved(at)]);
        let moved = |x: f32| egui::Event::PointerMoved(at + egui::vec2(x, 0.0));
        let (mut events, mut cuts) = queue(&[
            &[press(at)],
            &[key(egui::Key::F13), moved(-30.0)],
            &[key(egui::Key::F14)],
        ]);
        state.popups.cancel_pointer_interactions();
        end_pointer(&ctx, &mut events, &mut cuts, &mut state.popups);
        let mut rects = Vec::new();
        WindowInput::queued(events, cuts).drain(|events| rects.push(draw(&mut state, events)));
        rects.push(draw(&mut state, vec![moved(-60.0)]));
        assert_eq!(rects, vec![rect; 4], "title={title}");
    }
}

/// 큐가 남은 채 포인터를 끝내는 순서.
#[derive(Clone, Copy, Debug)]
enum Waiting {
    /// 지난 패스에 누른 버튼, 첫 몫의 Esc.
    EscapeInFirst,
    /// 앞 몫에서 기다리는 누름, 뒤 몫들의 글자와 Esc.
    EscapeAfterPress,
    /// 지난 패스에 누른 버튼, 글자 몫과 누름 몫. 끝낸 뒤 누름이 또 온다.
    PressResumed,
    /// 지난 패스에 누른 버튼, 글자 몫과 누름 몫. 끝내고 한 패스를 그린 뒤 글자·이동·Esc가 온다.
    KeysResumed,
}

/// 키 관리자를 지나는 입력 한 벌을 몫마다 그려 패스별로 키 주인이 본 사건을 적는다. `end`면 도중에 포인터를 끝낸다.
/// 끼운 사건은 적지 않으므로 끝내지 않은 대조와 같아야 한다. 패스마다 두 끊은 자리 목록도 비교한다.
fn keyed_passes(waiting: Waiting, end: bool) -> Vec<Vec<String>> {
    use crate::adapters::ui::popup::{
        defs, key_input::body_keys, kinds::remote_tool::REMOTE_TOOL_POPUP_ID,
    };
    use tasty_model::{PhysicalPx, PhysicalRect, popup_kind::PopupScope};
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    let raw = |events| egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1600.0, 900.0),
        )),
        events,
        ..Default::default()
    };
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    state
        .popups
        .open_request(
            &crate::intent::OpenRequest::new(REMOTE_TOOL_POPUP_ID, PopupScope::Window)
                .at(egui::pos2(300.0, 120.0))
                .focused(),
            true,
        )
        .expect("열린다");
    let term = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(1600.0),
        height: PhysicalPx(900.0),
    };
    let held = !matches!(waiting, Waiting::EscapeAfterPress);
    let down = button(ON, egui::PointerButton::Secondary, true);
    for events in [vec![], vec![], if held { vec![down] } else { vec![] }] {
        state.popups.begin_key_pass(false);
        ctx.run_pass(raw(events), |ctx| {
            crate::adapters::ui::draw_popups(ctx, &mut state, &read, &[], term, 1.0);
        })
        .textures_delta
        .clear();
        state.close_input_pass(&ctx);
    }
    let rect = state.popups.visible_rect(REMOTE_TOOL_POPUP_ID);
    let inside = rect.expect("열린 팝업").center();

    let mut input = WindowInput::default();
    let mut passes = Vec::new();
    let mut draw = |state: &mut crate::state::MainViewState, input: &mut WindowInput| {
        let events = input.take_pass(state, &ctx);
        let mut seen = Vec::new();
        ctx.run_pass(raw(events), |ctx| {
            state.popups.decide_frame_keys(None);
            body_keys::hand_escape(ctx, &state.popups.take_handed_escape());
            seen = ctx.input(|i| i.events.iter().filter_map(label).collect());
        })
        .textures_delta
        .clear();
        state.close_input_pass(&ctx);
        passes.push(seen);
        assert_eq!(
            format!("InputCuts({:?})", state.popups.cut_ats()),
            input.cuts_text(),
            "{waiting:?} end={end}"
        );
    };
    let text = |t: &str| egui::Event::Text(t.into());
    let moved = |x: f32| egui::Event::PointerMoved(egui::pos2(x, 0.0));
    match waiting {
        Waiting::EscapeInFirst => {
            input.queue_mut().push(moved(1.0));
            assert!(input.escape(&ctx, &mut state, &read, true));
            input.queue_mut().push(moved(2.0));
        }
        Waiting::EscapeAfterPress => {
            input.press(&mut state, &read, inside);
            input.queue_mut().push(moved(1.0));
            input.key(&mut state, &read, false, text("a"));
            assert!(input.escape(&ctx, &mut state, &read, true));
            input.queue_mut().push(moved(2.0));
        }
        Waiting::PressResumed | Waiting::KeysResumed => {
            input.key(&mut state, &read, false, text("a"));
            input.press(&mut state, &read, inside);
        }
    }
    if end {
        let (events, cuts) = input.queue_and_cuts();
        end_pointer(&ctx, events, cuts, &mut state.popups);
    }
    match waiting {
        Waiting::EscapeInFirst | Waiting::EscapeAfterPress => {}
        Waiting::PressResumed => input.press(&mut state, &read, inside),
        Waiting::KeysResumed => {
            input.key(&mut state, &read, false, text("b"));
            draw(&mut state, &mut input);
            input.queue_mut().push(moved(1.0));
            assert!(input.escape(&ctx, &mut state, &read, true));
            input.queue_mut().push(moved(2.0));
        }
    }
    while !input.is_empty() || state.popups.has_undrawn_handed_escape() {
        draw(&mut state, &mut input);
    }
    passes
}

/// 사건의 이름. 포인터를 끝낼 때 끼우는 사건(뗌, 이탈, 시험이 넣지 않은 자리로의 이동)은 이름이 없다.
fn label(event: &egui::Event) -> Option<String> {
    match event {
        egui::Event::Text(t) => Some(t.clone()),
        egui::Event::Key { key, .. } => Some(format!("{key:?}")),
        egui::Event::PointerMoved(p) if p.y == 0.0 => Some(format!("move {}", p.x)),
        egui::Event::PointerButton { pressed: true, .. } => Some("press".into()),
        _ => None,
    }
}

/// Given 누른 버튼과 키가 큐의 여러 몫에 남아 있다, When 포인터를 끝내고 몫마다 그리면, Then 패스의 수와 키 주인이 보는
/// Esc·글자·이동·누름의 순서가 끝내지 않은 대조와 같다.
#[test]
fn ending_the_pointer_keeps_the_keys_in_their_place() {
    for waiting in [
        Waiting::EscapeInFirst,
        Waiting::EscapeAfterPress,
        Waiting::PressResumed,
        Waiting::KeysResumed,
    ] {
        let want = keyed_passes(waiting, false);
        assert_eq!(keyed_passes(waiting, true), want, "{waiting:?}");
    }
}
