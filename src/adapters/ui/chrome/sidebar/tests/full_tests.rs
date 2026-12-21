//! 펼친 사이드바의 변: 패널 자리, 구분선의 x·색, 작업 영역 쪽 툴팁의 WebView 구멍.

use super::*;
use crate::state::tests::test_state;

const SCREEN: egui::Vec2 = egui::vec2(1280.0, 800.0);

fn bars(side: &str, width: &str) -> crate::settings::BarsSettings {
    let mut bars = crate::adapters::ui::chrome::bars::sidebar_on(side);
    bars.left.width = width.to_string();
    bars.right.width = width.to_string();
    bars
}

fn side_of(name: &str) -> BaySide {
    if name == "right" {
        BaySide::Right
    } else {
        BaySide::Left
    }
}

/// 그린 패스에서 읽은 사이드바 앵커. 앵커는 그 패스 안에서만 읽힌다.
#[derive(Debug, Clone, Copy)]
struct Anchors {
    collapse: Option<egui::Rect>,
    tools: Option<egui::Rect>,
}

/// `side` 사이드바의 범위로 읽는다(왼쪽은 [`tasty_sidebar::SidebarScope::MAIN`], 오른쪽은 따로).
fn anchors(ctx: &egui::Context, side: BaySide) -> Anchors {
    let scope = crate::adapters::ui::chrome::bars::bar_scope(side);
    Anchors {
        collapse: tasty_sidebar::SidebarAnchor::Collapse.rect_in(ctx, scope),
        tools: tasty_sidebar::SidebarAnchor::Tools.rect_in(ctx, scope),
    }
}

/// 한 패스: 프레임 앞에서 배치를 확정하고 사이드바를 그린다.
fn frame(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    side: &str,
    time: f64,
    pointer: Option<egui::Pos2>,
) -> Anchors {
    let settings = crate::adapters::ui::chrome::bay::with_bars(&bars(side, "medium"));
    state.bay_layout = crate::adapters::ui::chrome::bay::main_layout(true, &settings);
    // 사이드바는 그 변의 설정 위젯을 그린다. 시험이 고른 변의 설정으로 읽는다.
    let mut engine: EngineRead<'_> = engine.clone();
    engine.settings = &settings;
    let engine = &engine;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        time: Some(time),
        events: pointer
            .map(|p| vec![egui::Event::PointerMoved(p)])
            .unwrap_or_default(),
        ..Default::default()
    };
    let mut seen = None;
    // 창 그리기(`draw_ui`)처럼 패스마다 사이드바 툴팁 사각형을 비우고 다시 모은다.
    state.sidebar_tooltips.clear();
    ctx.run_pass(raw, |ctx| {
        // 이유: 이 시험은 그린 결과(동작·툴팁 구멍)가 아니라 같은 패스의 앵커만 읽는다.
        let _ = draw_full_sidebar(ctx, state, engine, side_of(side), 1.0, 0);
        seen = Some(anchors(ctx, side_of(side)));
    })
    .textures_delta
    .clear();
    seen.expect("the pass ran")
}

/// Given 오른쪽 변의 사이드바, Then 패널(접기 버튼·도구 버튼)이 창 오른쪽 끝의 폭 안에 선다. 왼쪽이면 왼쪽 끝이다.
#[test]
fn the_panel_stands_on_the_sidebar_edge() {
    let width = crate::theme::theme().sidebar_width_medium().value();
    for side in ["left", "right"] {
        let (mut state, mut session) = test_state();
        let engine = session.borrow_mut();
        let ctx = tasty_egui_theme::new_context();
        frame(&ctx, &mut state, &engine.read(), side, 0.0, None);
        let seen = frame(&ctx, &mut state, &engine.read(), side, 0.0, None);
        for rect in [seen.collapse, seen.tools] {
            let rect = rect.expect("painted");
            let (lo, hi) = match side {
                "right" => (SCREEN.x - width, SCREEN.x),
                _ => (0.0, width),
            };
            assert!(rect.left() >= lo && rect.right() <= hi, "{side} {rect:?}");
        }
    }
}

/// 구분선은 작업 영역과 만나는 변에 서고, 선 굵기의 절반만큼 사이드바 안쪽이다. 배율이 1.5여도 폭 단계 px 그대로다.
#[test]
fn the_separator_stands_on_the_edge_toward_the_work_area() {
    let th = crate::theme::theme();
    let half = th.border_width.value() / 2.0;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
    for scale in [1.0, 1.5] {
        for (step, px) in [
            ("narrow", th.sidebar_width_narrow().value()),
            ("medium", th.sidebar_width_medium().value()),
            ("wide", th.sidebar_width_wide().value()),
        ] {
            let left = crate::adapters::ui::chrome::bay::main_layout(
                true,
                &crate::adapters::ui::chrome::bay::with_bars(&bars("left", step)),
            );
            assert_eq!(
                separator_x(screen, &left, BaySide::Left, scale, &th),
                Some(px - half),
                "{step} {scale}"
            );
            let right = crate::adapters::ui::chrome::bay::main_layout(
                true,
                &crate::adapters::ui::chrome::bay::with_bars(&bars("right", step)),
            );
            assert_eq!(
                separator_x(screen, &right, BaySide::Right, scale, &th),
                Some(SCREEN.x - px + half),
                "{step} {scale}"
            );
            let hidden = crate::adapters::ui::chrome::bay::main_layout(
                false,
                &crate::adapters::ui::chrome::bay::with_bars(&bars("right", step)),
            );
            assert_eq!(
                separator_x(screen, &hidden, BaySide::Right, scale, &th),
                None
            );
        }
    }
}

/// 구분선은 양쪽 변 모두 `separator` 색, `border_width` 굵기다.
#[test]
fn the_separator_takes_the_separator_token() {
    let th = crate::theme::theme();
    let stroke = separator_stroke(&th);
    assert_eq!(stroke.color, th.separator.to_egui_premultiplied());
    assert_eq!(stroke.width, th.border_width.value());
    assert_ne!(stroke.color, th.border_default().to_egui());
}

/// Given 오른쪽 변의 사이드바, When 접기 버튼 위에 대기 시간 넘게 머물면, Then 버튼 왼쪽에 뜬 툴팁 사각형이 창 상태에
/// 남아 WebView 구멍에 든다. 포인터가 떠나 툴팁이 사라지면 구멍에서도 빠진다.
#[test]
fn a_tooltip_toward_the_work_area_leaves_a_webview_hole_while_shown() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    let delay = crate::theme::theme().tooltip_delay().to_secs_f64();
    let button = frame(&ctx, &mut state, &engine.read(), "right", 0.0, None)
        .collapse
        .expect("painted");
    for step in 1..8 {
        frame(
            &ctx,
            &mut state,
            &engine.read(),
            "right",
            f64::from(step) * delay,
            Some(button.center()),
        );
    }
    assert_eq!(
        state.sidebar_tooltips.len(),
        1,
        "{:?}",
        state.sidebar_tooltips
    );
    let tip = state.sidebar_tooltips[0];
    assert!(tip.right() <= button.left(), "{tip:?} {button:?}");
    assert!(webview_holes(&state).any(|hole| hole == tip));

    for step in 8..12 {
        frame(
            &ctx,
            &mut state,
            &engine.read(),
            "right",
            f64::from(step) * delay,
            Some(egui::pos2(400.0, 400.0)),
        );
    }
    assert!(state.sidebar_tooltips.is_empty());
    assert_eq!(webview_holes(&state).count(), 0);
}

/// Given 툴팁 사각형이 남은 창, When 사이드바를 숨긴 배치로 그리면, Then 사이드바 툴팁 구멍이 비워진다.
#[test]
fn hiding_the_sidebar_clears_its_tooltip_holes() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    state.sidebar_tooltips = vec![egui::Rect::from_min_size(
        egui::pos2(900.0, 40.0),
        egui::vec2(80.0, 24.0),
    )];
    state.bay_layout = crate::adapters::ui::chrome::bay::main_layout(
        false,
        &crate::adapters::ui::chrome::bay::with_bars(&bars("right", "medium")),
    );
    ctx.run_pass(egui::RawInput::default(), |ctx| {
        crate::adapters::ui::draw_ui(ctx, &mut state, &engine.read(), 1.0, 0);
    })
    .textures_delta
    .clear();
    assert!(state.sidebar_tooltips.is_empty());
}

/// 알림 팝업은 요약에서 작업 영역 쪽으로 `spacing_xs` 띄워 열린다(정본 키트 `placeNotifications`). 간격은 테두리를
/// 포함한 바깥 사각형으로 잰다(렌더러는 본문 사각형 바깥에 테두리를 긋는다). 왼쪽 사이드바는 요약 오른쪽, 오른쪽
/// 사이드바는 바깥 오른쪽 끝이 요약 왼쪽에서 `spacing_xs` 떨어진 자리이고 둘 다 바깥 아래 변이 요약 아래 변이다.
/// 상단바는 요약 아래, 하단바는 요약 위이며 바깥 왼쪽을 요약에 맞춘다.
#[test]
fn the_notifications_popup_opens_toward_the_work_area() {
    let th = crate::theme::theme();
    let gap = th.spacing_xs.value();
    let b = th.border_width.value();
    // 크기 토큰은 테두리를 포함한 바깥 크기다. 본문은 양쪽 테두리 폭만큼 작다.
    let size = egui::vec2(
        th.notifications_popup_width().value(),
        th.notifications_popup_height().value(),
    ) - egui::Vec2::splat(2.0 * b);
    let summary = || egui::Rect::from_min_max(egui::pos2(1072.0, 600.0), egui::pos2(1276.0, 640.0));
    let outer = |side| {
        egui::Rect::from_min_size(
            crate::adapters::ui::notices::notification::summary_popup_pos(summary(), side),
            size,
        )
        .expand(b)
    };
    let s = summary();
    let left = outer(BaySide::Left);
    assert_eq!(left.left(), s.right() + gap);
    let right = outer(BaySide::Right);
    assert_eq!(right.right(), s.left() - gap);
    assert_eq!(left.bottom(), s.bottom());
    assert_eq!(right.bottom(), s.bottom());
    // 상단바는 요약 아래, 하단바는 요약 위. 둘 다 왼쪽을 요약 왼쪽에 맞춘다.
    let top = outer(BaySide::Top);
    assert_eq!(top.min, egui::pos2(s.left(), s.bottom() + gap));
    let bottom = outer(BaySide::Bottom);
    assert_eq!(bottom.left(), s.left());
    assert_eq!(bottom.bottom(), s.top() - gap);
}

/// 양쪽 가장자리에서 버튼은 누름과 커서를 모두 받고 빈 배경은 창 크기 조절에 양보한다.
#[test]
fn sidebar_widgets_take_the_press_and_cursor_from_the_os_resize() {
    use winit::window::ResizeDirection::{East, West};

    for (side, x, direction) in [("left", 2.0, West), ("right", SCREEN.x - 2.0, East)] {
        let (mut state, mut session) = test_state();
        let engine = session.borrow_mut();
        let ctx = tasty_egui_theme::new_context();
        let tools = frame(&ctx, &mut state, &engine.read(), side, 0.0, None)
            .tools
            .expect("painted");
        let on_band = egui::pos2(x, tools.center().y);
        assert!(tools.contains(on_band), "{side}: {tools:?}");
        state.pending_resize_cursor = Some(direction);
        let empty = egui::pos2(x, tools.top() - 120.0);
        for (at, hovered, cursor) in [(on_band, true, None), (empty, false, Some(direction))] {
            for _ in 0..2 {
                state.resize_edge_widget_hovered = false;
                frame(&ctx, &mut state, &engine.read(), side, 0.0, Some(at));
            }
            assert_eq!(state.resize_edge_widget_hovered, hovered, "{side}");
            assert_eq!(state.resize_cursor_for_frame(), cursor, "{side}");
        }
    }
}

/// 본체 그리기 진입점(`draw_ui`)을 거치면 접기 버튼 위 끝이 다시 여는 탭의 세로 자리로 기록된다. 변과 관계없이 같은
/// 값이다(세로 좌표).
#[test]
fn drawing_the_ui_records_the_collapse_height_on_either_edge() {
    let mut along = Vec::new();
    for side in ["left", "right"] {
        let (mut state, mut session) = test_state();
        let engine = session.borrow_mut();
        engine.runtime.settings.bars = bars(side, "medium");
        let ctx = tasty_egui_theme::new_context();
        state.bay_layout = crate::adapters::ui::chrome::bay::main_layout(
            true,
            &crate::adapters::ui::chrome::bay::with_bars(&bars(side, "medium")),
        );
        let mut seen = None;
        for _ in 0..2 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
                ..Default::default()
            };
            ctx.run_pass(raw, |ctx| {
                crate::adapters::ui::draw_ui(ctx, &mut state, &engine.read(), 1.0, 0);
                seen = Some(anchors(ctx, side_of(side)));
            })
            .textures_delta
            .clear();
        }
        let collapse = seen.and_then(|a| a.collapse).expect("painted");
        let top = crate::adapters::ui::titlebar::top_inset(1.0).to_logical(1.0);
        let slot = crate::adapters::ui::chrome::bay::sidebar_slot(side_of(side));
        assert_eq!(
            state.sidebar_reopen_along[slot],
            Some(collapse.top() - top.value()),
            "{side}"
        );
        assert_eq!(state.sidebar_reopen_along[1 - slot], None, "{side}");
        along.push(state.sidebar_reopen_along[slot]);
    }
    assert_eq!(along[0], along[1]);
}

/// WebView 동기화가 구멍을 내는 안내 사각형 목록(`webview_notice_cards`)에 다시 여는 탭·그 툴팁·사이드바 툴팁이 물리
/// px로 들어간다. 사이드바 쪽 사각형이 없으면 목록도 비어 있다.
#[test]
fn the_webview_notice_cards_carry_the_sidebar_holes_in_physical_px() {
    let (mut state, _session) = test_state();
    assert!(webview_notice_cards(&state, 2.0).is_empty());
    let rect = |x: f32, y: f32| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(30.0, 20.0));
    state.sidebar_reopen_shown = [Some(rect(0.0, 60.0)), Some(rect(1264.0, 60.0))];
    state.sidebar_reopen_tip = [None, Some(rect(1180.0, 60.0))];
    state.sidebar_tooltips = vec![rect(900.0, 40.0)];
    state.banners.place_card_for_test(rect(32.0, 72.0));
    let px = |r: &tasty_model::PhysicalRect| (r.x.0, r.y.0, r.width.0, r.height.0);
    let physical = |r: egui::Rect| {
        (
            r.min.x * 2.0,
            r.min.y * 2.0,
            r.width() * 2.0,
            r.height() * 2.0,
        )
    };
    assert_eq!(
        webview_notice_cards(&state, 2.0)
            .iter()
            .map(px)
            .collect::<Vec<_>>(),
        vec![
            physical(rect(0.0, 60.0)),
            physical(rect(1264.0, 60.0)),
            physical(rect(1180.0, 60.0)),
            physical(rect(900.0, 40.0)),
            physical(rect(32.0, 72.0)),
        ]
    );
}

/// 안쪽 UI가 보고하는 값: id, 스크롤 영역 id, 사각형, 첫 패스에 보이게 그리는지.
#[derive(Debug, Clone, Copy, PartialEq)]
struct InnerUi {
    id: egui::Id,
    scroll: egui::Id,
    rect: egui::Rect,
    clip: egui::Rect,
    painted: bool,
}

fn inner_ui(ui: &egui::Ui) -> InnerUi {
    InnerUi {
        id: ui.scope_id(),
        scroll: ui.make_persistent_id("sidebar_bay_scroll"),
        rect: ui.max_rect(),
        clip: ui.clip_rect(),
        painted: ui.is_visible() && !ui.is_sizing_pass(),
    }
}

/// 사이드바 Bay UI는 egui `Panel::{left,right}`로 그린 것과 같은 사각형·자르기를 갖고, 새 창의 첫 패스부터 보이게
/// 그린다. 안쪽 스크롤 상태와 위젯 자식 id는 그 변의 루트 id(왼쪽은 지금 값 `"workspace_sidebar"`)에서 나오므로
/// 왼쪽 사이드바는 그대로 이어지고, 오른쪽은 왼쪽과 섞이지 않는다. egui `Panel`의 id는 부모 UI 아래에서 나와 이
/// id와 다르다.
#[test]
fn the_sidebar_bay_keeps_the_panel_ids_and_paints_from_the_first_pass() {
    assert_eq!(sidebar_root_id(BaySide::Left), "workspace_sidebar");
    assert_ne!(
        sidebar_root_id(BaySide::Right),
        sidebar_root_id(BaySide::Left)
    );
    let width = crate::theme::theme().sidebar_width_medium().value();
    let fill = crate::theme::theme().bg_sidebar().to_egui();
    for side in [BaySide::Left, BaySide::Right] {
        let raw = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            ..Default::default()
        };
        let panel_ctx = tasty_egui_theme::new_context();
        let mut panel = None;
        panel_ctx
            .run_pass(raw(), |ctx| {
                let panel_widget = match side {
                    BaySide::Right => egui::Panel::right(sidebar_root_id(side)),
                    _ => egui::Panel::left(sidebar_root_id(side)),
                };
                panel = Some(ctx.root_ui(|root_ui| {
                    panel_widget
                        .exact_size(width)
                        .resizable(false)
                        .show_separator_line(false)
                        .frame(egui::Frame::new().fill(fill))
                        .show(root_ui, |ui| inner_ui(ui))
                        .inner
                }));
            })
            .textures_delta
            .clear();
        let rect = match side {
            BaySide::Right => egui::Rect::from_min_max(
                egui::pos2(SCREEN.x - width, 0.0),
                egui::pos2(SCREEN.x, SCREEN.y),
            ),
            _ => egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, SCREEN.y)),
        };
        let bay_ctx = tasty_egui_theme::new_context();
        let mut bay = None;
        bay_ctx
            .run_pass(raw(), |ctx| {
                bay = Some(show_sidebar_bay(ctx, side, rect, fill, |ui| inner_ui(ui)));
            })
            .textures_delta
            .clear();
        let (panel, bay) = (panel.expect("ran"), bay.expect("ran"));
        let id = egui::Id::unique(sidebar_root_id(side));
        let child = id
            .with(egui::IdSalt::new(id))
            .with(egui::IdSalt::new("child"));
        let expected = InnerUi {
            id: child,
            scroll: child.with("sidebar_bay_scroll"),
            ..panel
        };
        assert_eq!(bay, expected, "{side:?}");
        assert!(bay.painted, "{side:?}");
    }
}

/// 사이드바는 타이틀바 아래 배치 사각형에 서고 위젯이 그 안에 그려진다. 구분선은 그 사각형의 작업 영역 쪽
/// 변 전체 길이다(배율 1·1.5).
#[test]
fn the_sidebar_and_its_separator_stand_in_the_layout_rect() {
    let th = crate::theme::theme();
    for scale in [1.0_f32, 1.5] {
        for side in ["left", "right"] {
            let (mut state, mut session) = test_state();
            let engine = session.borrow_mut();
            engine.runtime.settings.bars = bars(side, "medium");
            let ctx = tasty_egui_theme::new_context();
            state.bay_layout = crate::adapters::ui::chrome::bay::main_layout(
                true,
                &crate::adapters::ui::chrome::bay::with_bars(&bars(side, "medium")),
            );
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
            let top = crate::adapters::ui::titlebar::top_inset(scale);
            let rect = crate::adapters::ui::chrome::bay::bay_rect(
                screen,
                &state.bay_layout,
                side_of(side),
                top,
                scale,
            )
            .expect("shown");
            assert_eq!(rect.top(), top.to_logical(scale).value(), "{side} {scale}");
            assert_eq!(rect.bottom(), SCREEN.y, "{side} {scale}");
            let mut output = None;
            let mut seen = None;
            for _ in 0..2 {
                let raw = egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                output = Some({
                    let mut output = ctx.run_pass(raw, |ctx| {
                        // 이유: 이 시험은 그린 자리만 읽는다.
                        let _ = draw_full_sidebar(
                            ctx,
                            &mut state,
                            &engine.read(),
                            side_of(side),
                            scale,
                            0,
                        );
                        seen = Some(anchors(ctx, side_of(side)));
                    });
                    output.textures_delta.clear();
                    output
                });
            }
            let seen = seen.expect("ran");
            for anchor in [seen.collapse, seen.tools] {
                let anchor = anchor.expect("painted");
                assert!(
                    rect.contains_rect(anchor),
                    "{side} {scale} {anchor:?} {rect:?}"
                );
            }
            let output = output.expect("ran");
            let stroke = separator_stroke(&th);
            let line = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::LineSegment { points, stroke: s }
                        if *s == stroke && points[0].x == points[1].x =>
                    {
                        Some(*points)
                    }
                    _ => None,
                })
                .expect("separator painted");
            let x =
                separator_x(screen, &state.bay_layout, side_of(side), scale, &th).expect("shown");
            assert_eq!(line[0], egui::pos2(x, rect.top()), "{side} {scale}");
            assert_eq!(line[1], egui::pos2(x, rect.bottom()), "{side} {scale}");
        }
    }
}

/// 빈 바탕을 우클릭하면 사이드바 바탕 메뉴를 연다. 구분선 바로 바깥 작업 영역의 누름은 사이드바가 갖지 않는다.
#[test]
fn a_right_click_on_the_empty_sidebar_opens_its_menu_and_the_work_area_stays_free() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    let tools = frame(&ctx, &mut state, &engine.read(), "left", 0.0, None)
        .tools
        .expect("painted");
    let empty = egui::pos2(tools.center().x, tools.top() - 120.0);
    let press =
        |pos: egui::Pos2, button: egui::PointerButton, pressed: bool| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
    let run = |state: &mut MainViewState, events: Vec<egui::Event>, time: f64| {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut taken = false;
        ctx.run_pass(raw, |ctx| {
            // 이유: 동작은 창 상태로 확인한다.
            let _ = draw_full_sidebar(ctx, state, &engine.read(), BaySide::Left, 1.0, 0);
            taken = ctx.is_pointer_over_egui() || ctx.egui_wants_pointer_input();
        })
        .textures_delta
        .clear();
        taken
    };
    // 사이드바 위 포인터는 egui 위다(egui-winit이 그 누름을 소비한다).
    assert!(run(&mut state, vec![egui::Event::PointerMoved(empty)], 0.1));
    run(
        &mut state,
        vec![
            press(empty, egui::PointerButton::Secondary, true),
            press(empty, egui::PointerButton::Secondary, false),
        ],
        0.2,
    );
    assert!(
        matches!(
            state.dialogs.pending_native_menu,
            Some(crate::state::PendingNativeMenu::SidebarBackground { .. })
        ),
        "{:?}",
        state.dialogs.pending_native_menu.is_some()
    );

    // egui는 위젯이 없는 점에서 `interact_radius` 안의 가장 가까운 위젯을 고르므로, 그 반경 바깥의 첫 점을 본다.
    let width =
        crate::adapters::ui::chrome::bay::sidebar_width(&state.bay_layout, BaySide::Left).value();
    let radius = ctx.global_style().interaction.interact_radius;
    let outside = egui::pos2(width + radius + 1.0, empty.y);
    run(&mut state, vec![egui::Event::PointerMoved(outside)], 0.3);
    let taken = run(
        &mut state,
        vec![press(outside, egui::PointerButton::Primary, true)],
        0.4,
    );
    assert!(!taken);
}
