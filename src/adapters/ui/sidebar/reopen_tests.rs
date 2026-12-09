//! 숨긴 사이드바를 다시 여는 탭: 프레임 배치를 따르는 표시, 접기 버튼 높이의 자리, 누름, 리사이즈 커서, 배너 카드.

use super::*;
use crate::state::tests::test_state;

const SCREEN: egui::Vec2 = egui::vec2(1280.0, 800.0);

enum Pointer {
    Idle,
    MoveTo(egui::Pos2),
    Press(egui::Pos2),
    Release(egui::Pos2),
}

/// `side` 변에 사이드바를 두는 바 설정.
fn bars(side: &str) -> crate::settings::BarsSettings {
    crate::settings::BarsSettings {
        sidebar: side.to_string(),
        ..Default::default()
    }
}

/// 한 패스를 돈다: 프레임 앞에서 배치를 확정하고(`prepare_redraw`와 같다) 탭을 그린다. 그렸는지를 돌려준다.
fn frame(ctx: &egui::Context, state: &mut MainViewState, pointer: Pointer) -> bool {
    frame_on(ctx, state, pointer, "left")
}

/// `side` 변의 사이드바로 한 패스를 돈다.
fn frame_on(ctx: &egui::Context, state: &mut MainViewState, pointer: Pointer, side: &str) -> bool {
    state.bay_layout = crate::adapters::ui::bay::main_layout(
        state.sidebar_visible,
        &crate::adapters::ui::bay::with_bars(&bars(side)),
    );
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        ..Default::default()
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    match pointer {
        Pointer::Idle => {}
        Pointer::MoveTo(pos) => raw.events.push(egui::Event::PointerMoved(pos)),
        Pointer::Press(pos) => {
            raw.events.push(egui::Event::PointerMoved(pos));
            raw.events.push(button(pos, true));
        }
        Pointer::Release(pos) => {
            raw.events.push(egui::Event::PointerMoved(pos));
            raw.events.push(button(pos, false));
        }
    }
    let mut drawn = false;
    drop(ctx.run(raw, |ctx| drawn = draw_reopen_tab(ctx, state, 1.0)));
    drawn
}

/// 숨긴 상태의 탭 자리. 작업 영역은 타이틀바 아래 창 전체다(사이드바가 숨었고 상태 바 줄을 포함한다).
fn expected_rect(along: Option<f32>) -> egui::Rect {
    expected_rect_on(along, BarReopenEdge::Left)
}

fn expected_rect_on(along: Option<f32>, edge: BarReopenEdge) -> egui::Rect {
    let th = crate::theme::theme();
    let area = egui::Rect::from_min_max(
        egui::pos2(0.0, th.titlebar_height.value()),
        SCREEN.to_pos2(),
    );
    bar_reopen_rect(&th, area, edge, along)
}

fn click(ctx: &egui::Context, state: &mut MainViewState, pos: egui::Pos2) {
    frame(ctx, state, Pointer::MoveTo(pos));
    frame(ctx, state, Pointer::Press(pos));
    frame(ctx, state, Pointer::Release(pos));
}

/// Given 보이는 사이드바, Then 탭이 없다. When 숨기면 Then 탭이 탭 층에 선다. 사이드바를 그린 적이 없으면 작업 영역
/// 위 끝에서 `bar-reopen-edge-inset` 안이다.
#[test]
fn the_tab_stands_only_while_the_frame_layout_hides_the_sidebar() {
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    assert!(state.sidebar_visible);
    assert!(!frame(&ctx, &mut state, Pointer::Idle));

    state.sidebar_visible = false;
    assert!(frame(&ctx, &mut state, Pointer::Idle));
    // 처음 만드는 Area는 egui가 보이지 않게 그리며 크기를 잰다. 그 패스의 탭은 창 입력이 탭으로 보지 않는다.
    assert_eq!(state.sidebar_reopen_shown, None);
    assert!(frame(&ctx, &mut state, Pointer::Idle));
    let rect = expected_rect(None);
    assert_eq!(state.sidebar_reopen_shown, Some(rect));
    assert_eq!(ctx.layer_id_at(rect.center()), Some(reopen_layer_id()));

    state.sidebar_visible = true;
    assert!(!frame(&ctx, &mut state, Pointer::Idle));
    assert_eq!(state.sidebar_reopen_shown, None);
}

/// 한 프레임은 프레임 앞에서 확정한 배치를 읽는다. 그 프레임 안에서 `sidebar_visible`이 바뀌어도 탭은 그 배치대로다.
#[test]
fn the_tab_follows_the_layout_fixed_before_the_frame() {
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    state.bay_layout =
        crate::adapters::ui::bay::main_layout(false, &crate::settings::Settings::default());
    state.sidebar_visible = true;
    let mut drawn = false;
    drop(ctx.run(egui::RawInput::default(), |ctx| {
        drawn = draw_reopen_tab(ctx, &mut state, 1.0);
    }));
    assert!(drawn, "the hidden layout of this frame draws the tab");
}

/// 탭은 마지막으로 그린 접기 버튼 높이(`sidebar_reopen_along`)에 서고, 변보다 낮은 값은 양 끝 inset 안으로 잡는다.
#[test]
fn the_tab_stands_where_the_collapse_button_was() {
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    state.sidebar_visible = false;
    state.sidebar_reopen_along = Some(120.0);
    // 첫 패스는 egui가 탭 크기를 재는 패스라 입력을 받지 않는 층이다. 다음 패스부터 탭 층이 그 자리에 선다.
    frame(&ctx, &mut state, Pointer::Idle);
    frame(&ctx, &mut state, Pointer::Idle);
    let rect = expected_rect(Some(120.0));
    let th = crate::theme::theme();
    assert_eq!(rect.top(), th.titlebar_height.value() + 120.0);
    assert_eq!(rect.left(), 0.0);
    assert_eq!(ctx.layer_id_at(rect.center()), Some(reopen_layer_id()));

    // 창보다 먼 기록도 변 안에 잡는다. 저장값은 그대로다.
    state.sidebar_reopen_along = Some(10_000.0);
    frame(&ctx, &mut state, Pointer::Idle);
    let held = expected_rect(Some(10_000.0));
    assert_eq!(held.bottom(), SCREEN.y - th.bar_reopen_edge_inset().value());
    assert_eq!(ctx.layer_id_at(held.center()), Some(reopen_layer_id()));
    assert_eq!(state.sidebar_reopen_along, Some(10_000.0));
}

/// When 탭을 누르고 떼면, Then 사이드바가 보이고 다음 프레임에는 탭이 없다.
#[test]
fn clicking_the_tab_shows_the_sidebar() {
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    state.sidebar_visible = false;
    frame(&ctx, &mut state, Pointer::Idle);
    click(&ctx, &mut state, expected_rect(None).center());
    assert!(state.sidebar_visible);
    assert!(!frame(&ctx, &mut state, Pointer::Idle));
}

/// 탭 위에 포인터가 있으면 그 패스가 리사이즈 커서를 거둔다. 탭 밖 가장자리의 커서는 둔다.
#[test]
fn the_tab_clears_the_resize_cursor_over_it() {
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    state.sidebar_visible = false;
    let rect = expected_rect(None);
    frame(&ctx, &mut state, Pointer::Idle);

    state.pending_resize_cursor = Some(winit::window::ResizeDirection::West);
    frame(&ctx, &mut state, Pointer::MoveTo(rect.center()));
    assert_eq!(state.pending_resize_cursor, None);

    let below = egui::pos2(rect.left() + 1.0, rect.bottom() + 40.0);
    state.pending_resize_cursor = Some(winit::window::ResizeDirection::West);
    frame(&ctx, &mut state, Pointer::MoveTo(below));
    assert_eq!(
        state.pending_resize_cursor,
        Some(winit::window::ResizeDirection::West)
    );
}

/// Given 탭 자리를 덮는 배너 카드, Then 탭을 그리지 않고 탭 층이 없다. When 그 자리를 눌러도 Then 사이드바가 열리지
/// 않는다. 카드가 비키면 탭이 돌아온다.
#[test]
fn a_banner_card_over_the_tab_hides_it_and_its_click() {
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    state.sidebar_visible = false;
    let rect = expected_rect(None);
    state.banners.place_card_for_test(rect.expand(2.0));

    assert!(!frame(&ctx, &mut state, Pointer::Idle));
    assert_eq!(state.sidebar_reopen_shown, None);
    assert_ne!(ctx.layer_id_at(rect.center()), Some(reopen_layer_id()));
    click(&ctx, &mut state, rect.center());
    assert!(!state.sidebar_visible);

    state.banners = crate::adapters::ui::BannerManager::new();
    assert!(frame(&ctx, &mut state, Pointer::Idle));
}

/// 다시 여는 탭은 키보드 정지점이 아니다. 탭 키로 포커스가 탭에 오지 않는다.
#[test]
fn the_tab_takes_no_keyboard_focus() {
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    state.sidebar_visible = false;
    frame(&ctx, &mut state, Pointer::Idle);
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        ..Default::default()
    };
    raw.events.push(egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    drop(ctx.run(raw, |ctx| {
        draw_reopen_tab(ctx, &mut state, 1.0);
    }));
    assert_eq!(ctx.memory(|m| m.focused()), None);
}

/// 탭과 그 아래의 버튼을 한 패스에 그린다. 버튼이 이 패스에 눌렸는지를 돌려준다.
fn frame_over_button(
    ctx: &egui::Context,
    state: &mut MainViewState,
    events: Vec<egui::Event>,
    button: egui::Rect,
) -> bool {
    frame_over_button_on(ctx, state, events, button, "left")
}

fn frame_over_button_on(
    ctx: &egui::Context,
    state: &mut MainViewState,
    events: Vec<egui::Event>,
    button: egui::Rect,
    side: &str,
) -> bool {
    state.bay_layout = crate::adapters::ui::bay::main_layout(
        state.sidebar_visible,
        &crate::adapters::ui::bay::with_bars(&bars(side)),
    );
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        events,
        ..Default::default()
    };
    let mut clicked = false;
    drop(ctx.run(raw, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            clicked = ui.allocate_rect(button, egui::Sense::CLICK).clicked();
        });
        draw_reopen_tab(ctx, state, 1.0);
    }));
    clicked
}

/// Given 탭이 처음 서서 egui가 크기를 재는 패스, When 바로 다음 패스에 탭 밖 컨트롤을 누르고 떼면, Then 그 컨트롤이
/// 누름을 받는다. 크기를 재는 패스가 기본 크기(600×400)의 클릭 사각형을 등록하면 그 누름을 탭 층이 가로챈다.
#[test]
fn the_sizing_pass_of_the_tab_takes_no_press_outside_it() {
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    let button = egui::Rect::from_min_size(egui::pos2(200.0, 150.0), egui::vec2(80.0, 24.0));
    let at = button.center();
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame_over_button(&ctx, &mut state, vec![], button);
    state.sidebar_visible = false;
    frame_over_button(
        &ctx,
        &mut state,
        vec![egui::Event::PointerMoved(at)],
        button,
    );
    assert_eq!(state.sidebar_reopen_shown, None, "this pass sized the tab");
    frame_over_button(&ctx, &mut state, vec![press(true)], button);
    assert!(frame_over_button(
        &ctx,
        &mut state,
        vec![press(false)],
        button
    ));
    assert!(!state.sidebar_visible);
}

/// Given 포인터가 탭 위에 멈춘 채, When 단축키로 사이드바를 열어 탭이 사라지면, Then 그 패스가 창에 리사이즈 커서를
/// 다시 판정하라고 남긴다. 포인터가 탭 밖이면 남기지 않는다.
#[test]
fn a_tab_that_leaves_from_under_a_still_pointer_asks_for_the_resize_cursor_again() {
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    let rect = expected_rect(None);
    state.sidebar_visible = false;
    frame(&ctx, &mut state, Pointer::Idle);
    frame(&ctx, &mut state, Pointer::MoveTo(rect.center()));
    assert_eq!(state.sidebar_reopen_shown, Some(rect));
    state.sidebar_visible = true;
    assert!(!frame(&ctx, &mut state, Pointer::Idle));
    assert!(state.recheck_resize_cursor);

    state.recheck_resize_cursor = false;
    state.sidebar_visible = false;
    frame(&ctx, &mut state, Pointer::MoveTo(egui::pos2(400.0, 300.0)));
    frame(&ctx, &mut state, Pointer::Idle);
    state.sidebar_visible = true;
    frame(&ctx, &mut state, Pointer::Idle);
    assert!(!state.recheck_resize_cursor);
}

/// When 포인터가 탭 위에 대기 시간 넘게 머물면, Then 툴팁이 탭의 작업 영역 쪽(오른쪽)에 서고 그 사각형이 WebView
/// 구멍으로 남는다. 탭이 사라지면 함께 비운다.
#[test]
fn the_tab_tooltip_leaves_its_rect_for_the_webview_holes() {
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    let rect = expected_rect(None);
    state.sidebar_visible = false;
    let delay = crate::theme::theme().tooltip_delay().to_secs_f64();
    for step in 0..6 {
        state.bay_layout = crate::adapters::ui::bay::main_layout(
            state.sidebar_visible,
            &crate::adapters::ui::bay::with_bars(&bars("left")),
        );
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            time: Some(f64::from(step) * delay),
            events: vec![egui::Event::PointerMoved(rect.center())],
            ..Default::default()
        };
        drop(ctx.run(raw, |ctx| {
            draw_reopen_tab(ctx, &mut state, 1.0);
        }));
    }
    let tip = state.sidebar_reopen_tip.expect("the tooltip is shown");
    assert!(tip.left() >= rect.right(), "{tip:?} beside {rect:?}");

    state.sidebar_visible = true;
    frame(&ctx, &mut state, Pointer::Idle);
    assert_eq!(state.sidebar_reopen_tip, None);
}

// ── 오른쪽 변 ──

/// Given 오른쪽 변의 사이드바를 숨긴 창, Then 탭이 작업 영역 오른쪽 변에 서고 툴팁은 탭 왼쪽(작업 영역 쪽)에 서며 그
/// 사각형이 WebView 구멍으로 남는다.
#[test]
fn a_right_sidebar_reopens_from_the_right_edge_with_its_tooltip_on_the_left() {
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    let rect = expected_rect_on(None, BarReopenEdge::Right);
    assert_eq!(rect.right(), SCREEN.x);
    state.sidebar_visible = false;
    let delay = crate::theme::theme().tooltip_delay().to_secs_f64();
    for step in 0..6 {
        state.bay_layout = crate::adapters::ui::bay::main_layout(
            false,
            &crate::adapters::ui::bay::with_bars(&bars("right")),
        );
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            time: Some(f64::from(step) * delay),
            events: vec![egui::Event::PointerMoved(rect.center())],
            ..Default::default()
        };
        drop(ctx.run(raw, |ctx| {
            draw_reopen_tab(ctx, &mut state, 1.0);
        }));
    }
    assert_eq!(state.sidebar_reopen_shown, Some(rect));
    assert_eq!(ctx.layer_id_at(rect.center()), Some(reopen_layer_id()));
    let tip = state.sidebar_reopen_tip.expect("the tooltip is shown");
    assert!(tip.right() <= rect.left(), "{tip:?} beside {rect:?}");
}

/// Given 오른쪽 탭 자리 아래에 작업 영역의 컨트롤(탭 줄 끝 빈 칸 등), When 탭을 누르고 떼면, Then 탭이 누름을 받아
/// 사이드바가 보이고 아래 컨트롤은 누름을 받지 않는다.
#[test]
fn the_right_tab_takes_the_press_over_the_work_area_beneath_it() {
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    let rect = expected_rect_on(None, BarReopenEdge::Right);
    let under = rect.expand(4.0);
    let at = rect.center();
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    state.sidebar_visible = false;
    frame_over_button_on(&ctx, &mut state, vec![], under, "right");
    frame_over_button_on(
        &ctx,
        &mut state,
        vec![egui::Event::PointerMoved(at)],
        under,
        "right",
    );
    assert_eq!(state.sidebar_reopen_shown, Some(rect));
    frame_over_button_on(&ctx, &mut state, vec![press(true)], under, "right");
    let under_clicked = frame_over_button_on(&ctx, &mut state, vec![press(false)], under, "right");
    assert!(!under_clicked);
    assert!(state.sidebar_visible);
}

/// Given 포인터가 숨긴 사이드바의 탭 위에 멈춘 채, When 숨긴 그대로 사이드바 변을 바꿔 탭이 반대편으로 옮기면, Then
/// 그 패스가 창에 리사이즈 커서를 다시 판정하라고 남긴다(좌 → 우, 우 → 좌).
#[test]
fn a_tab_that_moves_to_the_other_edge_asks_for_the_resize_cursor_again() {
    for (from, to, edge) in [
        ("left", "right", BarReopenEdge::Left),
        ("right", "left", BarReopenEdge::Right),
    ] {
        let (mut state, _session) = test_state();
        let ctx = egui::Context::default();
        let rect = expected_rect_on(None, edge);
        state.sidebar_visible = false;
        frame_on(&ctx, &mut state, Pointer::Idle, from);
        frame_on(&ctx, &mut state, Pointer::MoveTo(rect.center()), from);
        assert_eq!(state.sidebar_reopen_shown, Some(rect));
        assert!(!state.recheck_resize_cursor);
        assert!(frame_on(&ctx, &mut state, Pointer::Idle, to));
        assert!(state.recheck_resize_cursor, "{from} -> {to}");
        assert_ne!(state.sidebar_reopen_shown, Some(rect));
    }
}

/// Given 오른쪽 변의 사이드바, When 단축키로 숨기면, Then 탭은 왼쪽에서와 같은 높이(마지막 접기 버튼 높이)에 선다.
#[test]
fn the_right_tab_stands_at_the_same_height_as_the_left_one() {
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    state.sidebar_reopen_along = Some(96.0);
    state.sidebar_visible = false;
    frame_on(&ctx, &mut state, Pointer::Idle, "right");
    frame_on(&ctx, &mut state, Pointer::Idle, "right");
    let right = state.sidebar_reopen_shown.expect("drawn");
    assert_eq!(right.top(), expected_rect(Some(96.0)).top());
    assert_eq!(right, expected_rect_on(Some(96.0), BarReopenEdge::Right));
}

/// Given 오른쪽 사이드바를 숨기고 맨 오른쪽 pane 탭 줄이 넘쳐 스크롤 화살표가 나온 창(실제 탭 줄 그리기), Then 다시
/// 여는 탭은 탭 줄 오른쪽 끝 빈 칸(`tab-strip-action-slot`)의 마지막 16px을 덮고 오른쪽 화살표 칸은 덮지 않는다.
/// When 탭과 탭 줄이 겹친 자리를 누르고 떼면, Then 탭이 누름을 받아 사이드바가 보이고 탭 줄은 동작을 내지 않는다.
#[test]
fn the_right_tab_covers_the_end_slot_of_an_overflowing_strip_and_takes_its_press() {
    use crate::adapters::ui::tab_bar::{
        PaneTabBarView, PaneTabBarsProps, TabBarAction, draw_pane_tab_bars_view,
    };
    use crate::model::{PhysicalPx, PhysicalRect};
    let (mut state, _session) = test_state();
    let ctx = egui::Context::default();
    let th = crate::theme::theme();
    let kb = crate::settings::KeybindingSettings::default();
    state.sidebar_visible = false;
    let top = th.titlebar_height.value();
    let names: Vec<String> = (0..30).map(|i| format!("tab-{i}")).collect();
    let n = names.len();
    let pane = PaneTabBarView {
        draft_pane: None,
        draft_tabs: Vec::new(),
        loading: Vec::new(),
        pane_id: 1,
        rect: PhysicalRect {
            x: PhysicalPx(0.0),
            y: PhysicalPx(top),
            width: PhysicalPx(SCREEN.x),
            height: PhysicalPx(SCREEN.y - top),
        },
        tab_names: names,
        tab_icons: vec![crate::adapters::ui::icons::TERM; n],
        tab_attention_kind: vec![None; n],
        tab_is_busy: vec![false; n],
        active_tab: 0,
        is_focused: true,
        scroll_offset: 0.0,
        move_mark: None,
        tab_html_script_marker: vec![None; n],
    };
    let panes = [pane];
    let frame = |state: &mut MainViewState, events: Vec<egui::Event>| {
        state.bay_layout = crate::adapters::ui::bay::main_layout(
            false,
            &crate::adapters::ui::bay::with_bars(&bars("right")),
        );
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            events,
            ..Default::default()
        };
        let mut actions = Vec::new();
        drop(ctx.run(raw, |ctx| {
            let props = PaneTabBarsProps {
                theme: &th,
                kb: &kb,
                panes: &panes,
                scale_factor: 1.0,
                tab_width: 160.0,
                tab_font_size: 12.0,
                active_tab_indicator: crate::settings::ActiveTabIndicator::default(),
                drag: None,
                switch_overlay_pane: None,
                native_content: &[],
            };
            actions = draw_pane_tab_bars_view(ctx, &props).actions;
            if draw_reopen_tab(ctx, state, 1.0) {
                // 창은 그린 뒤 탭 층을 탭 줄 층 위로 올린다(`enforce_foreground_z_order`).
                ctx.move_to_top(reopen_layer_id());
            }
        }));
        actions
    };
    frame(&mut state, vec![]);
    frame(&mut state, vec![]);
    let tab = state.sidebar_reopen_shown.expect("the tab stands");
    let strip_h = th.tab_bar_height.value();
    let strip = egui::Rect::from_min_size(egui::pos2(0.0, top), egui::vec2(SCREEN.x, strip_h));
    // 탭 줄 오른쪽 끝 빈 칸 두 개(28 × 2)와 그 왼쪽의 정사각 화살표 칸.
    let slot = egui::Rect::from_min_max(
        egui::pos2(SCREEN.x - 56.0, top),
        egui::pos2(SCREEN.x, top + strip_h),
    );
    let arrow = egui::Rect::from_min_max(
        egui::pos2(slot.left() - strip_h, top),
        egui::pos2(slot.left(), top + strip_h),
    );
    let overlap = tab.intersect(strip);
    assert!(overlap.is_positive(), "{tab:?} {strip:?}");
    assert_eq!(overlap.right(), SCREEN.x);
    assert!(slot.contains_rect(overlap), "{overlap:?} {slot:?}");
    assert!(!tab.intersects(arrow), "{tab:?} {arrow:?}");

    let at = overlap.center();
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut actions = frame(&mut state, vec![egui::Event::PointerMoved(at)]);
    actions.extend(frame(&mut state, vec![button(true)]));
    actions.extend(frame(&mut state, vec![button(false)]));
    assert!(state.sidebar_visible);
    assert!(
        !actions.iter().any(|a| matches!(
            a,
            TabBarAction::FocusPane { .. }
                | TabBarAction::ScrollRight { .. }
                | TabBarAction::OpenPaneContextMenu { .. }
        )),
        "{actions:?}"
    );
}
