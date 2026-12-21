//! Exercise the real popup draw lifecycle, including its temporarily moved manager.
use super::*;
use crate::state::tests::test_state;
use tasty_model::{PhysicalPx, PhysicalRect};

#[test]
fn search_input_focus_text_and_invalid_edge_survive_popup_draw() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    state.popups.open_at_focused(
        SEARCH_BAR_POPUP_ID,
        tasty_model::popup_kind::PopupScope::Window,
        egui::pos2(100.0, 100.0),
    );
    let frame = |state: &mut MainViewState, events, modifiers| {
        let mut output = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                events: {
                    let mut with_modifiers = vec![egui::Event::ModifiersChanged(modifiers)];
                    with_modifiers.extend(events);
                    with_modifiers
                },
                ..Default::default()
            },
            |ctx| {
                crate::adapters::ui::draw_popups(
                    ctx,
                    state,
                    &engine.read(),
                    &[],
                    PhysicalRect {
                        x: PhysicalPx(0.0),
                        y: PhysicalPx(0.0),
                        width: PhysicalPx(1280.0),
                        height: PhysicalPx(720.0),
                    },
                    1.0,
                );
            },
        );
        output.textures_delta.clear();
        output
    };
    for _ in 0..20 {
        drop(frame(&mut state, vec![], egui::Modifiers::NONE));
    }
    assert!(
        ctx.memory(|m| m.focused().is_some()),
        "open requests text focus without a click"
    );
    drop(frame(
        &mut state,
        vec![egui::Event::Text("needle".into())],
        egui::Modifiers::NONE,
    ));
    assert_eq!(state.search.query, "needle");
    state.search.last_error = Some("invalid regex".into());
    let focused = frame(&mut state, vec![], egui::Modifiers::NONE);
    let red = crate::theme::theme().input_border_invalid().to_egui();
    fn count_red(shape: &egui::Shape, red: egui::Color32) -> usize {
        match shape {
            egui::Shape::Rect(r) if r.stroke.color == red => 1,
            egui::Shape::Vec(children) => children.iter().map(|s| count_red(s, red)).sum(),
            _ => 0,
        }
    }
    let red_boxes = |out: &egui::FullOutput| {
        out.shapes
            .iter()
            .map(|s| count_red(&s.shape, red))
            .sum::<usize>()
    };
    assert_eq!(red_boxes(&focused), 2, "invalid focused edge and ring");
    let ctrl = egui::Modifiers {
        ctrl: true,
        ..Default::default()
    };
    // 창 키 경로가 find 를 포커스된 검색창에 묶는다.
    bind_to_the_bar(&mut state);
    drop(frame(
        &mut state,
        vec![egui::Event::Key {
            key: egui::Key::F,
            physical_key: Some(egui::Key::F),
            pressed: true,
            repeat: false,
            modifiers: ctrl,
        }],
        ctrl,
    ));
    assert!(state.popups.is_open(SEARCH_BAR_POPUP_ID));
    assert!(
        !state.popups.is_focused(SEARCH_BAR_POPUP_ID),
        "find releases the restored manager's focus"
    );
    let blurred = frame(&mut state, vec![], egui::Modifiers::NONE);
    assert!(ctx.memory(|m| m.focused().is_none()));
    assert_eq!(state.search.query, "needle");
    assert_eq!(
        red_boxes(&blurred),
        1,
        "invalid edge remains without a ring"
    );
}

#[test]
fn search_input_has_canonical_height_and_unclipped_ring_in_the_sized_shell() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    state.popups.open_at_focused(
        SEARCH_BAR_POPUP_ID,
        tasty_model::popup_kind::PopupScope::Window,
        egui::pos2(100.0, 100.0),
    );
    // An undersized stale instance must be repaired by the registered per-frame sizer.
    state.popups.get_mut(SEARCH_BAR_POPUP_ID).unwrap().size.y = 1.0;
    let mut last = None;
    for _ in 0..20 {
        last = Some({
            let mut output = ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280.0, 720.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    crate::adapters::ui::draw_popups(
                        ctx,
                        &mut state,
                        &engine.read(),
                        &[],
                        PhysicalRect {
                            x: PhysicalPx(0.0),
                            y: PhysicalPx(0.0),
                            width: PhysicalPx(1280.0),
                            height: PhysicalPx(720.0),
                        },
                        1.0,
                    );
                },
            );
            output.textures_delta.clear();
            output
        });
    }
    let theme = crate::theme::theme();
    let out = last.unwrap();
    let (input, clip) = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Rect(rect) if rect.fill == theme.input_raised_bg().to_egui() => {
                Some((rect.rect, s.clip_rect))
            }
            _ => None,
        })
        .expect("actual search Input fill");
    let popup = state.popups.get_mut(SEARCH_BAR_POPUP_ID).unwrap();
    let margin = crate::adapters::ui::popup::content_margin().value();
    assert_eq!(input.height(), theme.input_height().value());
    assert_eq!(popup.size.y - 2.0 * margin, theme.input_height().value());
    // Input's focus ring uses an expanded rect and an outside stroke, both one border token.
    assert!(clip.contains_rect(input.expand(2.0 * theme.border_width.value())));
}

/// Runs one egui frame through the real popup draw path used by the app.
fn escape_frame(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    events: Vec<egui::Event>,
) {
    ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            crate::adapters::ui::draw_popups(
                ctx,
                state,
                engine,
                &[],
                PhysicalRect {
                    x: PhysicalPx(0.0),
                    y: PhysicalPx(0.0),
                    width: PhysicalPx(1280.0),
                    height: PhysicalPx(720.0),
                },
                1.0,
            );
        },
    )
    .textures_delta
    .clear();
}

fn escape_event() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Opens the bar with keyboard focus on its input and types a query.
fn open_with_query(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) {
    state.popups.open_at_focused(
        SEARCH_BAR_POPUP_ID,
        tasty_model::popup_kind::PopupScope::Window,
        egui::pos2(100.0, 100.0),
    );
    for _ in 0..20 {
        escape_frame(ctx, state, engine, vec![]);
    }
    assert!(ctx.memory(|m| m.focused().is_some()), "input took focus");
    escape_frame(ctx, state, engine, vec![egui::Event::Text("needle".into())]);
    assert_eq!(state.search.query, "needle");
}

#[test]
fn escape_closes_the_bar_after_the_winit_stage_released_its_popup_focus() {
    let (mut state, mut session) = test_state();
    let session = session.borrow_mut();
    let engine = session.read();
    let ctx = tasty_egui_theme::new_context();
    open_with_query(&ctx, &mut state, &engine);
    // The window's Escape gate runs before the frame that carries the same Escape.
    assert_eq!(
        state
            .popups
            .focused_dismissal_target()
            .map(|(id, _, closes)| (id, closes)),
        Some((SEARCH_BAR_POPUP_ID, false)),
        "the search bar is the only focused popup"
    );
    let mut events = vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }];
    assert!(
        crate::adapters::ui::popup::key_input::window_input_test_support::window_escape_step(
            &mut state,
            &engine,
            &mut events,
            false
        ),
        "the window handles it"
    );
    assert!(
        events.is_empty(),
        "the window takes the Escape out of egui input"
    );
    assert!(!state.popups.is_focused(SEARCH_BAR_POPUP_ID));
    assert!(
        state.popups.is_open(SEARCH_BAR_POPUP_ID),
        "the winit stage does not close"
    );
    // The popup layer hands that Escape back to the bound bar while its input still has focus.
    escape_frame(&ctx, &mut state, &engine, events);
    assert!(
        !state.popups.is_open(SEARCH_BAR_POPUP_ID),
        "Escape handed to the focused input closes the bar"
    );
    assert!(state.search.query.is_empty(), "highlights are cleared");
}

#[test]
fn escape_closes_the_bar_while_its_popup_keeps_focus() {
    let (mut state, mut session) = test_state();
    let session = session.borrow_mut();
    let engine = session.read();
    let ctx = tasty_egui_theme::new_context();
    open_with_query(&ctx, &mut state, &engine);
    // 창이 그 Esc 를 판정해 키 주인 바에 넘긴다. 바 본문은 Esc 를 읽지 않고 중앙 단계가 선언대로 닫는다.
    let mut events = vec![escape_event()];
    assert!(
        crate::adapters::ui::popup::key_input::window_input_test_support::window_escape_step(
            &mut state,
            &engine,
            &mut events,
            false
        )
    );
    escape_frame(&ctx, &mut state, &engine, events);
    assert!(!state.popups.is_open(SEARCH_BAR_POPUP_ID));
    assert!(state.search.query.is_empty());
}

#[test]
fn escape_after_a_terminal_click_keeps_the_bar_open() {
    let (mut state, mut session) = test_state();
    let session = session.borrow_mut();
    let engine = session.read();
    let ctx = tasty_egui_theme::new_context();
    open_with_query(&ctx, &mut state, &engine);
    let outside = egui::pos2(900.0, 600.0);
    let button = |pressed| egui::Event::PointerButton {
        pos: outside,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    escape_frame(
        &ctx,
        &mut state,
        &engine,
        vec![egui::Event::PointerMoved(outside), button(true)],
    );
    assert!(!state.popups.is_focused(SEARCH_BAR_POPUP_ID));
    // The press moves the focus node before the popup layer decides the key owner, so the click
    // frame already hands the input's egui focus over.
    assert!(
        ctx.memory(|m| m.focused().is_none()),
        "the click frame surrenders the input's focus"
    );
    escape_frame(&ctx, &mut state, &engine, vec![button(false)]);
    assert!(ctx.memory(|m| m.focused().is_none()));
    escape_frame(&ctx, &mut state, &engine, vec![escape_event()]);
    assert!(state.popups.is_open(SEARCH_BAR_POPUP_ID));
    assert_eq!(state.search.query, "needle");
}

#[test]
fn escape_after_the_find_shortcut_keeps_the_bar_open() {
    let (mut state, mut session) = test_state();
    let session = session.borrow_mut();
    let engine = session.read();
    let ctx = tasty_egui_theme::new_context();
    open_with_query(&ctx, &mut state, &engine);
    let ctrl = egui::Modifiers {
        ctrl: true,
        ..Default::default()
    };
    // 창 키 경로가 find 를 포커스된 검색창에 묶는다.
    bind_to_the_bar(&mut state);
    ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            events: vec![
                egui::Event::ModifiersChanged(ctrl),
                egui::Event::Key {
                    key: egui::Key::F,
                    physical_key: Some(egui::Key::F),
                    pressed: true,
                    repeat: false,
                    modifiers: ctrl,
                },
            ],
            ..Default::default()
        },
        |ctx| {
            crate::adapters::ui::draw_popups(
                ctx,
                &mut state,
                &engine,
                &[],
                PhysicalRect {
                    x: PhysicalPx(0.0),
                    y: PhysicalPx(0.0),
                    width: PhysicalPx(1280.0),
                    height: PhysicalPx(720.0),
                },
                1.0,
            );
        },
    )
    .textures_delta
    .clear();
    assert!(!state.popups.is_focused(SEARCH_BAR_POPUP_ID));
    escape_frame(&ctx, &mut state, &engine, vec![]);
    escape_frame(&ctx, &mut state, &engine, vec![escape_event()]);
    assert!(state.popups.is_open(SEARCH_BAR_POPUP_ID));
    assert_eq!(state.search.query, "needle");
}

/// 다른 surface에서 find를 누르면 하나뿐인 검색창이 그 surface로 옮겨 간다. 옛 검색은 비우고,
/// 닫기 훅은 돌지 않아 옮긴 뒤에 채운 검색이 남는다.
#[test]
fn find_on_another_surface_moves_the_one_bar_without_its_close_hook() {
    let (mut state, mut session) = test_state();
    open_or_focus_for(&mut state, Some(1), "find");
    crate::intent::popup::apply_pending(&mut state, &mut session);
    state.search.query = "needle".into();

    open_or_focus_for(&mut state, Some(2), "find");
    assert!(state.search.query.is_empty());
    assert_eq!(state.search.surface_id, 2);
    state.search.query = "typed".into();
    crate::intent::popup::apply_pending(&mut state, &mut session);

    let bars: Vec<(PopupScope, Option<u32>)> = state
        .popups
        .instances_of(SEARCH_BAR_POPUP_ID)
        .map(|p| (p.scope().clone(), search_target(&p.payload)))
        .collect();
    assert_eq!(bars, vec![(PopupScope::Surface(2), Some(2))]);
    assert!(state.popups.take_closed_ids().is_empty());
    assert_eq!(state.search.query, "typed");
}

fn search_target(payload: &crate::adapters::ui::popup::PopupPayload) -> Option<u32> {
    match payload {
        crate::adapters::ui::popup::PopupPayload::Search { surface_id } => Some(*surface_id),
        _ => None,
    }
}

/// Given 검색창 인스턴스의 대상이 포커스된 터미널과 다른 surface일 때, When 검색어를 입력하면,
/// Then 검색은 포커스된 터미널이 아니라 인스턴스의 대상 surface에 걸린다.
#[test]
fn typing_searches_the_instance_target_not_the_focused_terminal() {
    const TARGET: u32 = 4_242;
    let (mut state, mut session) = test_state();
    let session = session.borrow_mut();
    let engine = session.read();
    assert_ne!(state.focused_surface_id(&engine), Some(TARGET));
    let ctx = tasty_egui_theme::new_context();
    state.popups.open_request(
        &crate::intent::OpenRequest::new(
            SEARCH_BAR_POPUP_ID,
            tasty_model::popup_kind::PopupScope::Window,
        )
        .at(egui::pos2(100.0, 100.0))
        .focused()
        .with_payload(crate::adapters::ui::popup::PopupPayload::Search { surface_id: TARGET }),
        true,
    );
    for _ in 0..20 {
        escape_frame(&ctx, &mut state, &engine, vec![]);
    }
    escape_frame(
        &ctx,
        &mut state,
        &engine,
        vec![egui::Event::Text("needle".into())],
    );
    assert_eq!(state.search.query, "needle");
    assert_eq!(state.search.surface_id, TARGET);
}

/// 검색어를 넣고 결과 셋 가운데 둘째를 현재로 둔 검색창.
fn bar_on_the_second_of_three(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) {
    open_with_query(ctx, state, engine);
    let at = |row| tasty_terminal::search::SearchMatch {
        row,
        col_start: 0,
        col_end: 6,
    };
    state.search.matches = vec![at(0), at(1), at(2)];
    state.search.current_index = 1;
}

/// 패스 수식키 `modifiers` 로 `events` 한 프레임을 그리고 현재 결과 번호를 돌려준다.
fn index_after(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    events: Vec<egui::Event>,
    modifiers: egui::Modifiers,
) -> usize {
    ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            events: {
                let mut with_modifiers = vec![egui::Event::ModifiersChanged(modifiers)];
                with_modifiers.extend(events);
                with_modifiers
            },
            ..Default::default()
        },
        |ctx| {
            crate::adapters::ui::draw_popups(
                ctx,
                state,
                engine,
                &[],
                PhysicalRect {
                    x: PhysicalPx(0.0),
                    y: PhysicalPx(0.0),
                    width: PhysicalPx(1280.0),
                    height: PhysicalPx(720.0),
                },
                1.0,
            );
        },
    )
    .textures_delta
    .clear();
    state.search.current_index
}

/// 결과 셋 가운데 둘째에 선 검색창에 패스 수식키 `modifiers` 로 `events` 를 넣은 뒤 현재 결과 번호.
fn search_step(
    events: impl FnOnce(&egui::Context) -> Vec<egui::Event>,
    modifiers: egui::Modifiers,
) -> usize {
    let (mut state, mut session) = test_state();
    let session = session.borrow_mut();
    let engine = session.read();
    let ctx = tasty_egui_theme::new_context();
    bar_on_the_second_of_three(&ctx, &mut state, &engine);
    let events = events(&ctx);
    index_after(&ctx, &mut state, &engine, events, modifiers)
}

use crate::adapters::ui::popup::key_input::window_input_test_support::{Held, held_press};

/// T-9a-s1: Given 결과 셋 가운데 둘째, When Enter 를 누르면, Then 다음 결과로 간다.
#[test]
fn enter_goes_to_the_next_match() {
    let at = search_step(
        |ctx| vec![held_press(ctx, egui::Key::Enter, None)],
        egui::Modifiers::NONE,
    );
    assert_eq!(at, 2);
}

/// T-9a-s2: Given 결과 셋 가운데 둘째, When Shift+Enter 를 누르면, Then 이전 결과로 간다.
#[test]
fn shift_enter_goes_to_the_previous_match() {
    let at = search_step(
        |ctx| vec![held_press(ctx, egui::Key::Enter, Some(Held::Shift))],
        egui::Modifiers::SHIFT,
    );
    assert_eq!(at, 0);
}

/// T-9a-s3: Given 결과 셋 가운데 둘째, When 한 배치에 Shift+Enter 누름과 Shift 뗌이 와서 패스 수식키가 없으면,
/// Then 그 누름의 수식키로 이전 결과로 한 번 간다.
#[test]
fn shift_enter_uses_its_own_modifiers_after_shift_is_released() {
    let at = search_step(
        |ctx| vec![held_press(ctx, egui::Key::Enter, Some(Held::Shift))],
        egui::Modifiers::NONE,
    );
    assert_eq!(at, 0);
}

/// T-9a-s4: Given 결과 셋 가운데 둘째, When 한 배치에 Enter 둘이 오면, Then 다음 결과로 한 번 간다.
#[test]
fn two_enters_move_once() {
    let at = search_step(
        |ctx| {
            vec![
                held_press(ctx, egui::Key::Enter, None),
                held_press(ctx, egui::Key::Enter, None),
            ]
        },
        egui::Modifiers::NONE,
    );
    assert_eq!(at, 2);
}

/// T-9a-s5: Given 결과 셋 가운데 둘째, When 한 패스에 Enter 와 Shift+Enter 가 오면, Then 이전 결과로 한 번 간다.
#[test]
fn enter_and_shift_enter_in_one_pass_move_back_once() {
    let at = search_step(
        |ctx| {
            vec![
                held_press(ctx, egui::Key::Enter, None),
                held_press(ctx, egui::Key::Enter, Some(Held::Shift)),
            ]
        },
        egui::Modifiers::SHIFT,
    );
    assert_eq!(at, 0);
}

/// T-9a: Given 결과 셋 가운데 둘째, When 수식키 없는 ↑·↓ 를 누르면, Then 이전·다음 결과로 간다.
#[test]
fn bare_arrows_move_between_matches() {
    let up = search_step(
        |ctx| vec![held_press(ctx, egui::Key::ArrowUp, None)],
        egui::Modifiers::NONE,
    );
    let down = search_step(
        |ctx| vec![held_press(ctx, egui::Key::ArrowDown, None)],
        egui::Modifiers::NONE,
    );
    assert_eq!((up, down), (0, 2));
}

/// T-9a: Given 결과 셋 가운데 둘째, When Ctrl·Alt·Cmd(비-macOS Super)+Enter 나 Shift·Ctrl·Alt·Cmd+↑·↓ 를 누르면,
/// Then 결과가 그대로다.
#[test]
fn modified_enter_and_arrows_are_ignored_by_the_search_bar() {
    for held in Held::ALL {
        for key in [egui::Key::Enter, egui::Key::ArrowUp, egui::Key::ArrowDown] {
            if key == egui::Key::Enter && held == Held::Shift {
                continue;
            }
            let at = search_step(
                |ctx| vec![held_press(ctx, key, Some(held))],
                egui::Modifiers::NONE,
            );
            assert_eq!(at, 1, "{held:?} {key:?}");
        }
    }
}

/// `event` 한 프레임을 팝업 층으로 그리고, 그린 뒤 그 누름이 입력에 남았는지 돌려준다.
fn find_frame(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    event: egui::Event,
) -> bool {
    let egui::Event::Key { key, .. } = event else {
        panic!("a key press");
    };
    let mut left = false;
    ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            events: vec![event],
            ..Default::default()
        },
        |ctx| {
            crate::adapters::ui::draw_popups(
                ctx,
                state,
                engine,
                &[],
                PhysicalRect {
                    x: PhysicalPx(0.0),
                    y: PhysicalPx(0.0),
                    width: PhysicalPx(1280.0),
                    height: PhysicalPx(720.0),
                },
                1.0,
            );
            left = ctx.input(|i| {
                i.events.iter().any(
                    |e| matches!(e, egui::Event::Key { key: k, pressed: true, .. } if *k == key),
                )
            });
        },
    )
    .textures_delta
    .clear();
    left
}

fn ctrl_f() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::F,
        physical_key: Some(egui::Key::F),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::CTRL,
    }
}

/// 창 키 경로가 이번 몫의 키를 검색창에 묶는다(`MainViewState::window_feeds_key` 의 결속).
fn bind_to_the_bar(state: &mut MainViewState) {
    let node = state.popup_focus().expect("검색창이 포커스다");
    state.popups.bind_input_key_owner(node);
}

/// T-9b-6: Given 입력칸에 포커스가 있는 검색창, When 창이 검색창에 묶은 find(Ctrl+F)를 누르면, Then 그 누름을 쓰고
/// 포커스를 터미널로 돌린다.
#[test]
fn find_returns_focus_to_the_terminal() {
    let (mut state, mut session) = test_state();
    let session = session.borrow_mut();
    let engine = session.read();
    let ctx = tasty_egui_theme::new_context();
    open_with_query(&ctx, &mut state, &engine);
    assert!(state.popups.is_focused(SEARCH_BAR_POPUP_ID));
    bind_to_the_bar(&mut state);
    assert!(
        !find_frame(&ctx, &mut state, &engine, ctrl_f()),
        "find 를 썼다"
    );
    assert!(!state.popups.is_focused(SEARCH_BAR_POPUP_ID));
}

/// T-9b-7: Given 막 연 검색창(입력칸이 아직 포커스를 요청하기 전), When 첫 프레임에 find 를 누르면, Then 검색창은 그
/// 누름을 쓰지 않는다.
#[test]
fn find_before_the_field_has_focus_is_not_taken() {
    let (mut state, mut session) = test_state();
    let session = session.borrow_mut();
    let engine = session.read();
    let ctx = tasty_egui_theme::new_context();
    state.popups.open_at_focused(
        SEARCH_BAR_POPUP_ID,
        tasty_model::popup_kind::PopupScope::Window,
        egui::pos2(100.0, 100.0),
    );
    assert!(
        find_frame(&ctx, &mut state, &engine, ctrl_f()),
        "누름이 남는다"
    );
    assert!(state.popups.is_open(SEARCH_BAR_POPUP_ID));
}

/// Given 막 연 검색창(입력칸이 아직 egui 포커스를 얻기 전)이고 창이 이번 몫을 검색창에 묶었을
/// 때(팔레트로 연 뒤 첫 띠 패스), When find(Ctrl+F)를 누르면, Then 결속된 몫의 find 라 검색창이 읽어 쓰고 포커스를
/// 터미널로 돌린다. 결속되지 않은 첫 몫의 find 는 넘긴다(T-9b-7).
#[test]
fn a_find_in_the_first_band_pass_after_a_palette_open_is_read() {
    let (mut state, mut session) = test_state();
    let session = session.borrow_mut();
    let engine = session.read();
    let ctx = tasty_egui_theme::new_context();
    state.popups.open_at_focused(
        SEARCH_BAR_POPUP_ID,
        tasty_model::popup_kind::PopupScope::Window,
        egui::pos2(100.0, 100.0),
    );
    assert!(
        ctx.memory(|m| m.focused().is_none()),
        "입력칸은 아직 egui 포커스가 없다"
    );
    bind_to_the_bar(&mut state);
    assert!(
        !find_frame(&ctx, &mut state, &engine, ctrl_f()),
        "결속된 find 를 검색창이 쓴다"
    );
    assert!(
        !state.popups.is_focused(SEARCH_BAR_POPUP_ID),
        "포커스를 터미널로 돌린다"
    );
}

/// T-9b-8: Given find 바인딩 [F2, Ctrl+F, Alt+F], When 검색창이 없을 때·입력칸에 포커스가 있을 때·다른 surface 를
/// 대상으로 열렸을 때 각 바인딩을 누르면, Then 검색창이 없으면 아무도 쓰지 않고, 있으면 검색창이 그 누름을 쓰고
/// 포커스를 터미널로 돌린다.
#[test]
fn find_bindings_keep_their_meaning() {
    const OTHER: u32 = 4_242;
    let press = |key, modifiers| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    };
    // 저장 토큰 alt 는 macOS 에서 Command(egui mac_cmd)이고 다른 OS 에서 Alt 다(tasty_key_match::token_axes_egui).
    // egui Alt 는 macOS 에서 Option 이라 "alt+f" 에 맞지 않는다.
    let alt_token = if cfg!(target_os = "macos") {
        egui::Modifiers {
            mac_cmd: true,
            command: true,
            ..egui::Modifiers::NONE
        }
    } else {
        egui::Modifiers::ALT
    };
    let combos = [
        (egui::Key::F2, egui::Modifiers::NONE),
        (egui::Key::F, egui::Modifiers::CTRL),
        (egui::Key::F, alt_token),
    ];
    for (key, modifiers) in combos {
        for case in ["none", "focused", "other"] {
            let (mut state, mut session) = test_state();
            let session = session.borrow_mut();
            session.runtime.settings.keybindings.find =
                vec!["f2".into(), "ctrl+f".into(), "alt+f".into()];
            let engine = session.read();
            let ctx = tasty_egui_theme::new_context();
            match case {
                "focused" => open_with_query(&ctx, &mut state, &engine),
                "other" => {
                    state.popups.open_request(
                        &crate::intent::OpenRequest::new(
                            SEARCH_BAR_POPUP_ID,
                            tasty_model::popup_kind::PopupScope::Window,
                        )
                        .at(egui::pos2(100.0, 100.0))
                        .focused()
                        .with_payload(
                            crate::adapters::ui::popup::PopupPayload::Search { surface_id: OTHER },
                        ),
                        true,
                    );
                    for _ in 0..20 {
                        escape_frame(&ctx, &mut state, &engine, vec![]);
                    }
                }
                _ => {}
            }
            if case != "none" {
                // 창 키 경로가 find 를 포커스된 검색창에 묶는다.
                bind_to_the_bar(&mut state);
            }
            let left = find_frame(&ctx, &mut state, &engine, press(key, modifiers));
            let bar = case != "none";
            assert_eq!(left, !bar, "{case} {key:?} {modifiers:?}");
            assert!(
                !state.popups.is_focused(SEARCH_BAR_POPUP_ID),
                "{case} {key:?} {modifiers:?}"
            );
        }
    }
}

/// 검색 띠 키맵 수신 판정은 본문 읽기(`consume_binding_egui`)가 지우는 누름과 같다. 물리 Alt+F 바인딩은 그
/// 누름의 저장 토큰으로 둔다(`tasty_key_match::token_axes`: macOS 는 `extra`, 다른 OS 는 `alt`). 그 바인딩이
/// 이 누름에 실제로 맞는지 시험이 먼저 확인한다.
#[test]
fn the_find_keymap_receives_what_the_body_consumes() {
    let alt_f = if cfg!(target_os = "macos") {
        "extra+f"
    } else {
        "alt+f"
    };
    assert!(
        tasty_key_match::binding_matches_egui(
            &[alt_f.to_string()],
            egui::Key::F,
            egui::Modifiers::ALT,
            false,
        ),
        "`{alt_f}` 가 물리 Alt+F 에 맞는다"
    );
    let find = vec!["ctrl+f".to_string(), alt_f.to_string(), "f3".to_string()];
    let mods = [
        egui::Modifiers::NONE,
        egui::Modifiers::SHIFT,
        egui::Modifiers::ALT,
        egui::Modifiers::CTRL,
        egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
    ];
    let mut hits = 0;
    for key in egui::Key::ALL {
        for m in mods {
            let ctx = tasty_egui_theme::new_context();
            let raw = egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(m),
                    egui::Event::Key {
                        key: *key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: m,
                    },
                ],
                ..Default::default()
            };
            ctx.begin_pass(raw);
            let body = ctx.input_mut(|i| tasty_key_match::consume_binding_egui(&find, i, false));
            ctx.end_pass().textures_delta.clear();
            assert_eq!(
                find_keymap_receives(&find, *key, m, false),
                body,
                "{m:?}+{key:?}"
            );
            hits += usize::from(body);
        }
    }
    assert_eq!(hits, 3);
}

/// 토글과 닫기 사이 세로 구분선은 raised 바 위 선이라 border-strong으로 그린다.
#[test]
fn the_divider_before_close_is_border_strong() {
    for theme in crate::painted_test_support::themes() {
        let mut theme = theme;
        theme.item_height_tab = tasty_type_geometry::length::LogicalPx(44.0);
        let strong = theme.border_strong().to_egui();
        assert_ne!(strong, theme.separator.to_egui_premultiplied());
        let p = crate::painted_test_support::paint(|ui| draw_divider(ui, &theme));
        let lines = p.segments();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0].2, strong);
        assert_eq!((lines[0].0.y - lines[0].1.y).abs(), 16.0);
    }
}

/// 검색 막대 한 패스의 관측: 셸 바깥 테두리, 필드 상자(Inside 획) 검출과 그 색·Outside 링, egui 포커스 위젯.
struct BarPass {
    label: &'static str,
    outline: Option<egui::Color32>,
    field: Option<egui::Rect>,
    field_edge: Option<egui::Color32>,
    field_ring: bool,
    focused: Option<egui::Id>,
    bar_focused: bool,
}

/// 실제 surface 범위 검색 막대를 열고 패스마다 `begin_pass`/`end_pass`로 따로 그려 관측을 모은다. 위젯 표지 행은
/// 기록만 하고(앱이 지금 그리는 대로), 셸 테두리는 포커스 쌍을 단언한다. 단언은 모든 관측을 모은 뒤 한 번에 한다.
#[test]
fn the_bar_border_follows_key_focus_on_every_pass_it_takes_or_loses_keys() {
    crate::i18n::init("en");
    let (mut state, mut session) = test_state();
    let sid = state
        .focused_surface_id(&session.core_state)
        .expect("a focused surface");
    open_or_focus_for(&mut state, Some(sid), "find");
    crate::intent::popup::apply_pending(&mut state, &mut session);
    let engine = session.borrow_mut();
    let read = engine.read();
    let screen = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(1280.0),
        height: PhysicalPx(720.0),
    };
    let ws = read
        .workspace_at(state.active_workspace_index(&read))
        .expect("workspace");
    let panes = state.pane_rects(&read, ws, screen, 1.0);
    let th = crate::theme::theme();
    let ctx = tasty_egui_theme::new_context();
    let query_id = |ctx: &egui::Context| ctx.memory(|m| m.focused());
    let mut rows: Vec<BarPass> = Vec::new();
    let mut pass = |state: &mut MainViewState,
                    label: &'static str,
                    events: Vec<egui::Event>,
                    modifiers: egui::Modifiers| {
        ctx.begin_pass(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            events: {
                let mut with_modifiers = vec![egui::Event::ModifiersChanged(modifiers)];
                with_modifiers.extend(events);
                with_modifiers
            },
            ..Default::default()
        });
        crate::adapters::ui::draw_popups(&ctx, state, &read, &panes, screen, 1.0);
        let mut out = ctx.end_pass();
        out.textures_delta.clear();
        state.close_input_pass(&ctx);
        let bar = state
            .popups
            .instances_of(SEARCH_BAR_POPUP_ID)
            .find(|p| p.open)
            .and_then(|p| p.box_rect());
        let painted = crate::painted_test_support::Painted::from_output(&out);
        let outline = bar.and_then(|b| {
            painted
                .strokes_on(b)
                .into_iter()
                .find(|(k, _)| *k == egui::StrokeKind::Outside)
                .map(|(_, c)| c)
        });
        // 필드는 막대 상자 안에서 Inside 획을 가진 유일한 사각형이다.
        let inside: Vec<(egui::Rect, egui::Color32)> = painted
            .shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r)
                    if r.stroke.width > 0.0
                        && r.stroke_kind == egui::StrokeKind::Inside
                        && bar.is_some_and(|b| b.contains_rect(r.rect)) =>
                {
                    Some((r.rect, r.stroke.color))
                }
                _ => None,
            })
            .collect();
        let field = (inside.len() == 1).then(|| inside[0].0);
        let field_edge = (inside.len() == 1).then(|| inside[0].1);
        let focus = th.input_border_focus().to_egui();
        let field_ring = field.is_some_and(|f| {
            painted.shapes.iter().any(|s| match s {
                egui::Shape::Rect(r) => {
                    r.stroke.width > 0.0
                        && r.stroke_kind == egui::StrokeKind::Outside
                        && r.stroke.color == focus
                        && r.rect.contains_rect(f)
                        && Some(r.rect) != bar
                }
                _ => false,
            })
        });
        rows.push(BarPass {
            label,
            outline,
            field,
            field_edge,
            field_ring,
            focused: query_id(&ctx),
            bar_focused: state.popups.is_focused(SEARCH_BAR_POPUP_ID),
        });
        painted
    };
    let none = egui::Modifiers::NONE;
    pass(&mut state, "a-cold-first", vec![], none);
    pass(&mut state, "b-first-visible", vec![], none);
    for _ in 0..3 {
        pass(&mut state, "settle", vec![], none);
    }
    // 이미 보이는 막대가 키를 놓았다가 다시 받는다.
    state.popups.set_focused(SEARCH_BAR_POPUP_ID, false);
    pass(&mut state, "c-released", vec![], none);
    state.popups.set_focused(SEARCH_BAR_POPUP_ID, true);
    pass(&mut state, "c-retaken", vec![], none);
    pass(&mut state, "c-retaken-next", vec![], none);
    let tab = egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: Some(egui::Key::Tab),
        pressed: true,
        repeat: false,
        modifiers: none,
    };
    pass(&mut state, "d-tab", vec![tab], none);
    let painted = pass(&mut state, "d-tab-next", vec![], none);
    // 늘 활성인 토글(Aa)을 누르고 뗀다. 누름·뗌 패스의 egui 포커스를 따로 적는다.
    let toggle = painted.text_rect("Aa").center();
    pass(
        &mut state,
        "e-toggle-press",
        vec![
            egui::Event::PointerMoved(toggle),
            egui::Event::PointerButton {
                pos: toggle,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: none,
            },
        ],
        none,
    );
    pass(
        &mut state,
        "e-toggle-release",
        vec![egui::Event::PointerButton {
            pos: toggle,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: none,
        }],
        none,
    );
    // 다른 자리(막대 밖) 누름: 바깥 누름은 막대를 연 채 포커스를 놓는다(`outside_click: Unfocus`).
    let outside = egui::pos2(20.0, 700.0);
    pass(
        &mut state,
        "f1-outside-press",
        vec![
            egui::Event::PointerMoved(outside),
            egui::Event::PointerButton {
                pos: outside,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: none,
            },
        ],
        none,
    );
    pass(
        &mut state,
        "f1-outside-release",
        vec![egui::Event::PointerButton {
            pos: outside,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: none,
        }],
        none,
    );
    pass(&mut state, "f1-stable", vec![], none);
    // 다시 키를 주고 find 로 놓는다.
    state.popups.set_focused(SEARCH_BAR_POPUP_ID, true);
    pass(&mut state, "f2-refocus", vec![], none);
    pass(&mut state, "f2-refocus-next", vec![], none);
    bind_to_the_bar(&mut state);
    let ctrl = egui::Modifiers {
        ctrl: true,
        ..Default::default()
    };
    pass(
        &mut state,
        "f2-find",
        vec![egui::Event::Key {
            key: egui::Key::F,
            physical_key: Some(egui::Key::F),
            pressed: true,
            repeat: false,
            modifiers: ctrl,
        }],
        ctrl,
    );
    pass(&mut state, "f2-after-find", vec![], none);
    // 행마다 관측을 먼저 모아 모든 단언 메시지에 싣는다(앞 단언이 실패해도 뒤 행 관측이 남는다).
    let record: String = rows
        .iter()
        .map(|r| {
            format!(
                "\n{} outline={:?} field={:?} field_edge={:?} field_ring={} focused={:?} bar_focused={}",
                r.label, r.outline, r.field, r.field_edge, r.field_ring, r.focused, r.bar_focused
            )
        })
        .collect();
    let row = |label: &str| {
        rows.iter()
            .find(|r| r.label == label)
            .unwrap_or_else(|| panic!("{label} recorded"))
    };
    let focused = Some(th.popup_border_focused().to_egui());
    let unfocused = Some(th.popup_border_unfocused().to_egui());
    let checks = [
        ("a-cold-first", focused),
        ("b-first-visible", focused),
        ("c-released", unfocused),
        ("c-retaken", focused),
        ("f1-stable", unfocused),
        ("f2-refocus-next", focused),
        // find 가 들어온 패스의 셸은 그리기 시작 때의 표시 소유(막대)로 그린다. 키는 그 패스 안에서 놓는다.
        ("f2-find", focused),
        ("f2-after-find", unfocused),
    ];
    let wrong: Vec<String> = checks
        .iter()
        .filter(|(label, want)| row(label).outline != *want)
        .map(|(label, want)| format!("{label}: {:?} != {want:?}", row(label).outline))
        .collect();
    assert!(wrong.is_empty(), "bar outline: {wrong:?}{record}");
    assert!(
        row("b-first-visible").field.is_some(),
        "the field box is painted on the first visible pass{record}"
    );
    assert!(
        !row("f1-stable").bar_focused
            && row("f1-stable").field_edge != Some(th.input_border_focus().to_egui())
            && !row("f1-stable").field_ring,
        "no field focus mark once the bar has no keys{record}"
    );
    assert!(
        !row("f2-find").bar_focused,
        "find hands the keys back within the pass it arrives in{record}"
    );
    assert!(
        !row("f2-after-find").bar_focused
            && row("f2-after-find").field_edge != Some(th.input_border_focus().to_egui())
            && !row("f2-after-find").field_ring,
        "no field focus mark after find hands the keys back{record}"
    );
}

/// 획 색이 불투명 토큰에 알파만 곱한 색인지. 팝업 Area의 첫 등장 페이드가 premultiplied 바이트에 알파를 곱하므로 같은
/// 비율로 견준다(선형 공간을 거치는 `to_srgba_unmultiplied`는 낮은 알파에서 색이 틀어진다).
fn same_ink(color: egui::Color32, token: egui::Color32) -> bool {
    let a = f32::from(color.a());
    let near = |c: u8, t: u8| (f32::from(c) - f32::from(t) * a / 255.0).abs() <= 2.0;
    color.a() > 0
        && near(color.r(), token.r())
        && near(color.g(), token.g())
        && near(color.b(), token.b())
}

/// 검색 막대 한 패스의 포커스 표지: 셸 바깥선이 포커스 쌍인지, 필드 포커스 테두리와 그 바깥 링(필드를 찾지 못하면
/// None), 링을 두른 토글 라벨(아이콘 버튼이면 "?"), 패스 끝 egui 포커스와 막대 키 소유.
struct MarkPass {
    label: &'static str,
    outline_focused: Option<bool>,
    field_border: Option<bool>,
    field_ring: Option<bool>,
    button_rings: Vec<&'static str>,
    focused: Option<egui::Id>,
    bar_focused: bool,
}

impl MarkPass {
    /// 필드 테두리·링과 버튼 링이 바깥선의 키 소유와 어긋난 곳. 필드를 찾지 못한 행도 어긋남으로 적는다.
    fn off_the_outline(&self) -> Vec<String> {
        let label = self.label;
        let (Some(border), Some(ring)) = (self.field_border, self.field_ring) else {
            return vec![format!("{label}: the field box was not found")];
        };
        let keys = self.outline_focused == Some(true);
        let field = keys && self.button_rings.is_empty();
        let mut wrong = Vec::new();
        if border != field {
            wrong.push(format!(
                "{label}: field border {border} differs from the bar outline"
            ));
        }
        if ring != field {
            wrong.push(format!(
                "{label}: field ring {ring} differs from the bar outline"
            ));
        }
        if !keys && !self.button_rings.is_empty() {
            wrong.push(format!("{label}: a button ring without the bar keys"));
        }
        if self.button_rings.len() > 1 {
            wrong.push(format!("{label}: more than one button ring"));
        }
        wrong
    }
}

/// 막대 표지는 같은 패스의 키 소유를 따른다: 필드 표지와 버튼 링은 셸 바깥선이 포커스 쌍인 패스에만 있고, 키를 받은
/// 패스부터 보이며 놓은 패스에 사라진다. Tab으로 간 버튼은 링을 두르고 필드가 포커스를 되찾지 않는다. 마우스 누름은
/// 링을 만들지 않는다.
#[test]
fn field_and_button_focus_marks_follow_the_bar_keys_on_the_same_pass() {
    crate::i18n::init("en");
    let (mut state, mut session) = test_state();
    let sid = state
        .focused_surface_id(&session.core_state)
        .expect("a focused surface");
    open_or_focus_for(&mut state, Some(sid), "find");
    crate::intent::popup::apply_pending(&mut state, &mut session);
    let engine = session.borrow_mut();
    let read = engine.read();
    let screen = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(1280.0),
        height: PhysicalPx(720.0),
    };
    let ws = read
        .workspace_at(state.active_workspace_index(&read))
        .expect("workspace");
    let panes = state.pane_rects(&read, ws, screen, 1.0);
    let th = crate::theme::theme();
    let ctx = tasty_egui_theme::new_context();
    let mut rows: Vec<MarkPass> = Vec::new();
    let mut pass = |state: &mut MainViewState,
                    label: &'static str,
                    events: Vec<egui::Event>,
                    modifiers: egui::Modifiers| {
        ctx.begin_pass(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            events: {
                let mut with_modifiers = vec![egui::Event::ModifiersChanged(modifiers)];
                with_modifiers.extend(events);
                with_modifiers
            },
            ..Default::default()
        });
        crate::adapters::ui::draw_popups(&ctx, state, &read, &panes, screen, 1.0);
        let mut out = ctx.end_pass();
        out.textures_delta.clear();
        state.close_input_pass(&ctx);
        let bar = state
            .popups
            .instances_of(SEARCH_BAR_POPUP_ID)
            .find(|p| p.open)
            .and_then(|p| p.box_rect());
        let painted = crate::painted_test_support::Painted::from_output(&out);
        let outline_focused = bar.and_then(|b| {
            painted
                .strokes_on(b)
                .into_iter()
                .find(|(k, _)| *k == egui::StrokeKind::Outside)
                .map(|(_, c)| c == th.popup_border_focused().to_egui())
        });
        let rects: Vec<&egui::epaint::RectShape> = painted
            .shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r) if r.stroke.width > 0.0 => Some(r),
                _ => None,
            })
            .collect();
        // 필드는 막대 상자 안에서 Inside 획을 가진 유일한 사각형이다.
        let inside: Vec<&&egui::epaint::RectShape> = rects
            .iter()
            .filter(|r| {
                r.stroke_kind == egui::StrokeKind::Inside
                    && bar.is_some_and(|b| b.contains_rect(r.rect))
            })
            .collect();
        let field = (inside.len() == 1).then(|| inside[0]);
        let focus = th.input_border_focus().to_egui();
        let field_border = field.map(|f| same_ink(f.stroke.color, focus));
        let field_ring = field.map(|f| {
            rects.iter().any(|r| {
                r.rect == f.rect
                    && r.stroke_kind == egui::StrokeKind::Outside
                    && same_ink(r.stroke.color, focus)
            })
        });
        let ring = th.border_focus().to_egui();
        let labels: Vec<(&'static str, egui::Rect)> = ["Aa", ".*", "ab"]
            .into_iter()
            .filter_map(|l| {
                painted
                    .shapes
                    .iter()
                    .find_map(|s| match s {
                        egui::Shape::Text(t) if t.galley.text() == l => {
                            Some(t.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .map(|r| (l, r))
            })
            .collect();
        let button_rings = rects
            .iter()
            .filter(|r| {
                r.stroke_kind == egui::StrokeKind::Outside
                    && r.stroke.width == th.focus_ring_width.value()
                    && same_ink(r.stroke.color, ring)
                    && Some(r.rect) != bar
                    && field.is_none_or(|f| r.rect != f.rect)
                    && bar.is_some_and(|b| {
                        b.expand(th.popup_content_margin().value())
                            .contains_rect(r.rect)
                    })
            })
            .map(|r| {
                labels
                    .iter()
                    .find(|(_, t)| r.rect.contains_rect(*t))
                    .map_or("?", |(l, _)| *l)
            })
            .collect();
        rows.push(MarkPass {
            label,
            outline_focused,
            field_border,
            field_ring,
            button_rings,
            focused: ctx.memory(|m| m.focused()),
            bar_focused: state.popups.is_focused(SEARCH_BAR_POPUP_ID),
        });
        painted
    };
    let none = egui::Modifiers::NONE;
    let tab_key = |modifiers| egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: Some(egui::Key::Tab),
        pressed: true,
        repeat: false,
        modifiers,
    };
    let tab = || tab_key(none);
    let find = || egui::Event::Key {
        key: egui::Key::F,
        physical_key: Some(egui::Key::F),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::CTRL,
    };
    pass(&mut state, "a-cold-first", vec![], none);
    pass(&mut state, "b-first-visible", vec![], none);
    for _ in 0..3 {
        pass(&mut state, "settle", vec![], none);
    }
    // 보이는 막대가 키를 놓았다가 다시 받는다.
    state.popups.set_focused(SEARCH_BAR_POPUP_ID, false);
    pass(&mut state, "c-released", vec![], none);
    state.popups.set_focused(SEARCH_BAR_POPUP_ID, true);
    pass(&mut state, "c-retaken", vec![], none);
    let painted = pass(&mut state, "c-retaken-next", vec![], none);
    let press_at = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    // 막대 밖 누름은 막대를 연 채 키를 놓는다(`outside_click: Unfocus`).
    let outside = egui::pos2(20.0, 700.0);
    pass(
        &mut state,
        "f1-outside-press",
        vec![egui::Event::PointerMoved(outside), press_at(outside, true)],
        none,
    );
    pass(
        &mut state,
        "f1-outside-release",
        vec![press_at(outside, false)],
        none,
    );
    pass(&mut state, "f1-stable", vec![], none);
    state.popups.set_focused(SEARCH_BAR_POPUP_ID, true);
    pass(&mut state, "f1-refocus", vec![], none);
    pass(&mut state, "f1-refocus-next", vec![], none);
    // 늘 활성인 토글(Aa)을 마우스로 누르고 뗀다.
    let toggle = painted.text_rect("Aa").center();
    let regex = painted.text_rect(".*").center();
    pass(
        &mut state,
        "e-press",
        vec![egui::Event::PointerMoved(toggle), press_at(toggle, true)],
        none,
    );
    pass(&mut state, "e-release", vec![press_at(toggle, false)], none);
    pass(&mut state, "e-after", vec![], none);
    // Tab은 필드에서 첫 활성 버튼(검색어가 없어 이전·다음이 꺼져 있으니 Aa)으로 간다.
    pass(&mut state, "d-tab", vec![tab()], none);
    pass(&mut state, "d-tab-next", vec![], none);
    pass(&mut state, "d-tab-stable", vec![], none);
    // 버튼이 키를 가진 채 막대가 키를 놓았다가 다시 받는다.
    state.popups.set_focused(SEARCH_BAR_POPUP_ID, false);
    pass(&mut state, "g-released", vec![], none);
    state.popups.set_focused(SEARCH_BAR_POPUP_ID, true);
    pass(&mut state, "g-retaken", vec![], none);
    // 버튼에서 find 로 키를 놓는다.
    pass(&mut state, "h-tab", vec![tab()], none);
    bind_to_the_bar(&mut state);
    pass(&mut state, "h-find", vec![find()], egui::Modifiers::CTRL);
    pass(&mut state, "h-after-find", vec![], none);
    // 필드에서 find 로 키를 놓는다.
    state.popups.set_focused(SEARCH_BAR_POPUP_ID, true);
    pass(&mut state, "f-refocus", vec![], none);
    bind_to_the_bar(&mut state);
    pass(&mut state, "f-find", vec![find()], egui::Modifiers::CTRL);
    pass(&mut state, "f-after-find", vec![], none);
    // Tab으로 Aa에 키를 준 뒤 같은 막대의 다른 토글(.*)을 마우스로 누른다.
    state.popups.set_focused(SEARCH_BAR_POPUP_ID, true);
    pass(&mut state, "i-refocus", vec![], none);
    pass(&mut state, "i-tab", vec![tab()], none);
    pass(&mut state, "i-tab-next", vec![], none);
    pass(
        &mut state,
        "i-press-other",
        vec![egui::Event::PointerMoved(regex), press_at(regex, true)],
        none,
    );
    pass(
        &mut state,
        "i-release-other",
        vec![press_at(regex, false)],
        none,
    );
    pass(&mut state, "i-after", vec![], none);
    // Tab으로 Aa에 키를 준 뒤 Aa 자신을 마우스로 누르고 뗀다.
    pass(&mut state, "k-tab", vec![tab()], none);
    pass(
        &mut state,
        "k-press-self",
        vec![egui::Event::PointerMoved(toggle), press_at(toggle, true)],
        none,
    );
    pass(
        &mut state,
        "k-release-self",
        vec![press_at(toggle, false)],
        none,
    );
    pass(&mut state, "k-after", vec![], none);
    // 필드에서 Tab으로 마지막 버튼(닫기)까지 가고, 거기서 한 번 더 Tab을 누른다.
    state.popups.set_focused(SEARCH_BAR_POPUP_ID, false);
    pass(&mut state, "j-released", vec![], none);
    state.popups.set_focused(SEARCH_BAR_POPUP_ID, true);
    pass(&mut state, "j-retaken", vec![], none);
    for label in ["j-tab-1", "j-tab-2", "j-tab-3", "j-tab-4"] {
        pass(&mut state, label, vec![tab()], none);
    }
    pass(&mut state, "j-tab-last", vec![tab()], none);
    pass(&mut state, "j-tab-last-next", vec![], none);
    pass(&mut state, "j-tab-last-stable", vec![], none);
    let reverse = tab_key(egui::Modifiers::SHIFT);
    pass(&mut state, "reverse", vec![reverse], egui::Modifiers::SHIFT);
    pass(&mut state, "reverse-next", vec![], none);

    let record: String = rows
        .iter()
        .map(|r| {
            format!(
                "\n{} outline_focused={:?} field_border={:?} field_ring={:?} button_rings={:?} focused={:?} bar_focused={}",
                r.label,
                r.outline_focused,
                r.field_border,
                r.field_ring,
                r.button_rings,
                r.focused,
                r.bar_focused
            )
        })
        .collect();
    let row = |label: &str| {
        rows.iter()
            .find(|r| r.label == label)
            .unwrap_or_else(|| panic!("{label} recorded"))
    };
    // 첫 가시 패스부터 모든 행: 필드를 찾고, 테두리와 링이 각각 바깥선의 키 소유를 따른다.
    let mut wrong: Vec<String> = rows
        .iter()
        .skip(1)
        .flat_map(MarkPass::off_the_outline)
        .collect();
    let field_id = row("b-first-visible").focused;
    let expect = |wrong: &mut Vec<String>, label: &str, mark: bool, rings: &[&str]| {
        let r = row(label);
        if r.field_border != Some(mark) || r.field_ring != Some(mark) || r.button_rings != rings {
            wrong.push(format!(
                "{label}: field_border={:?} field_ring={:?} button_rings={:?}, want {mark} {rings:?}",
                r.field_border, r.field_ring, r.button_rings
            ));
        }
    };
    expect(&mut wrong, "b-first-visible", true, &[]);
    expect(&mut wrong, "c-released", false, &[]);
    expect(&mut wrong, "c-retaken", true, &[]);
    for label in ["f1-outside-press", "f1-outside-release", "f1-stable"] {
        expect(&mut wrong, label, false, &[]);
    }
    expect(&mut wrong, "f1-refocus", true, &[]);
    for label in ["e-press", "e-release", "e-after"] {
        expect(&mut wrong, label, true, &[]);
        if row(label).focused != field_id {
            wrong.push(format!("{label}: a mouse press moved the egui focus"));
        }
    }
    for label in ["d-tab", "d-tab-next", "d-tab-stable"] {
        expect(&mut wrong, label, false, &["Aa"]);
        if row(label).focused == field_id {
            wrong.push(format!(
                "{label}: the field took the focus back from the button"
            ));
        }
    }
    expect(&mut wrong, "g-released", false, &[]);
    expect(&mut wrong, "g-retaken", true, &[]);
    expect(&mut wrong, "h-tab", false, &["Aa"]);
    expect(&mut wrong, "h-after-find", false, &[]);
    expect(&mut wrong, "f-refocus", true, &[]);
    expect(&mut wrong, "f-after-find", false, &[]);
    for label in ["h-find", "f-find", "h-after-find", "f-after-find"] {
        if row(label).bar_focused {
            wrong.push(format!("{label}: find kept the keys in the bar"));
        }
    }
    expect(&mut wrong, "i-tab", false, &["Aa"]);
    // 다른 토글을 누르면 Aa는 그 패스에 포커스를 잃는다. 막대는 키를 지키고 필드가 같은 패스에 받는다.
    for label in ["i-press-other", "i-release-other", "i-after"] {
        expect(&mut wrong, label, true, &[]);
        if row(label).focused != field_id || !row(label).bar_focused {
            wrong.push(format!(
                "{label}: the field did not take the keys back from the button"
            ));
        }
    }
    // 포커스를 가진 버튼 자신을 누르면 egui가 그 버튼의 포커스를 지키므로 링이 남고 필드는 받지 않는다.
    let toggle_id = row("i-tab").focused;
    for label in ["k-tab", "k-press-self", "k-release-self", "k-after"] {
        expect(&mut wrong, label, false, &["Aa"]);
        if row(label).focused != toggle_id || toggle_id == field_id {
            wrong.push(format!(
                "{label}: a press on the focused button moved its focus"
            ));
        }
    }
    for (label, ring) in [
        ("j-tab-1", "Aa"),
        ("j-tab-2", ".*"),
        ("j-tab-3", "ab"),
        ("j-tab-4", "?"),
    ] {
        expect(&mut wrong, label, false, &[ring]);
    }
    for label in ["reverse", "reverse-next"] {
        expect(&mut wrong, label, false, &["?"]);
        assert_eq!(row(label).focused, row("j-tab-4").focused);
    }
    for label in ["j-tab-last", "j-tab-last-next", "j-tab-last-stable"] {
        expect(&mut wrong, label, true, &[]);
        if row(label).focused != field_id {
            wrong.push(format!("{label}: the field did not take the focus back"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}{record}");
}
