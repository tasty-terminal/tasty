//! 펼친 사이드바의 변: 패널 자리, 구분선의 x·색, 작업 영역 쪽 툴팁의 WebView 구멍.

use super::*;
use crate::state::tests::test_state;

const SCREEN: egui::Vec2 = egui::vec2(1280.0, 800.0);

fn bars(side: &str, width: &str) -> crate::settings::BarsSettings {
    let mut bars = crate::settings::BarsSettings {
        sidebar: side.to_string(),
        ..Default::default()
    };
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

fn anchors(ctx: &egui::Context) -> Anchors {
    Anchors {
        collapse: tasty_sidebar::SidebarAnchor::Collapse.rect(ctx),
        tools: tasty_sidebar::SidebarAnchor::Tools.rect(ctx),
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
    state.bay_layout = crate::adapters::ui::bay::main_layout(true, &bars(side, "medium"));
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        time: Some(time),
        events: pointer
            .map(|p| vec![egui::Event::PointerMoved(p)])
            .unwrap_or_default(),
        ..Default::default()
    };
    let mut seen = None;
    drop(ctx.run(raw, |ctx| {
        // 이유: 이 시험은 그린 결과(동작·툴팁 구멍)가 아니라 같은 패스의 앵커만 읽는다.
        let _ = draw_full_sidebar(ctx, state, engine, side_of(side), 1.0, 0);
        seen = Some(anchors(ctx));
    }));
    seen.expect("the pass ran")
}

/// Given 오른쪽 변의 사이드바, Then 패널(접기 버튼·도구 버튼)이 창 오른쪽 끝의 폭 안에 선다. 왼쪽이면 왼쪽 끝이다.
#[test]
fn the_panel_stands_on_the_sidebar_edge() {
    let width = crate::theme::theme().sidebar_width_medium().value();
    for side in ["left", "right"] {
        let (mut state, mut session) = test_state();
        let engine = session.borrow_mut();
        let ctx = egui::Context::default();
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
            let left = crate::adapters::ui::bay::main_layout(true, &bars("left", step));
            assert_eq!(
                separator_x(screen, &left, scale, &th),
                Some(px - half),
                "{step} {scale}"
            );
            let right = crate::adapters::ui::bay::main_layout(true, &bars("right", step));
            assert_eq!(
                separator_x(screen, &right, scale, &th),
                Some(SCREEN.x - px + half),
                "{step} {scale}"
            );
            let hidden = crate::adapters::ui::bay::main_layout(false, &bars("right", step));
            assert_eq!(separator_x(screen, &hidden, scale, &th), None);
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
    let ctx = egui::Context::default();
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
    let ctx = egui::Context::default();
    state.sidebar_tooltips = vec![egui::Rect::from_min_size(
        egui::pos2(900.0, 40.0),
        egui::vec2(80.0, 24.0),
    )];
    state.bay_layout = crate::adapters::ui::bay::main_layout(false, &bars("right", "medium"));
    drop(ctx.run(egui::RawInput::default(), |ctx| {
        crate::adapters::ui::draw_ui(ctx, &mut state, &engine.read(), 1.0, 0);
    }));
    assert!(state.sidebar_tooltips.is_empty());
}

/// 알림 팝업은 요약 옆 작업 영역 쪽에 `spacing_xs` 띄워 열린다. 왼쪽 사이드바는 요약 오른쪽, 오른쪽 사이드바는 팝업
/// 오른쪽 끝이 요약 왼쪽에서 `spacing_xs` 떨어진 자리다. 세로 자리는 두 변이 같다.
#[test]
fn the_notifications_popup_opens_toward_the_work_area() {
    let th = crate::theme::theme();
    let gap = th.spacing_xs.value();
    let width = th.notifications_popup_width().value();
    let summary = egui::Rect::from_min_max(egui::pos2(1072.0, 600.0), egui::pos2(1276.0, 640.0));
    let left = crate::adapters::ui::notification::sidebar_popup_pos(summary, BaySide::Left);
    assert_eq!(left.x, summary.right() + gap);
    let right = crate::adapters::ui::notification::sidebar_popup_pos(summary, BaySide::Right);
    assert_eq!(right.x + width, summary.left() - gap);
    assert_eq!(left.y, right.y);
}

/// Given 오른쪽 변의 사이드바, When 포인터가 창 동쪽 가장자리 밴드에 걸친 버튼 위에 있으면, Then 그 패스가 위젯
/// 우선권을 남겨 창이 OS 리사이즈 누름을 양보한다. 빈 배경 위에서는 남기지 않아 리사이즈가 시작된다.
#[test]
fn a_right_sidebar_widget_on_the_east_band_takes_the_press_from_the_os_resize() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = egui::Context::default();
    let tools = frame(&ctx, &mut state, &engine.read(), "right", 0.0, None)
        .tools
        .expect("painted");
    let on_band = egui::pos2(SCREEN.x - 2.0, tools.center().y);
    assert!(tools.contains(on_band), "{tools:?}");
    for _ in 0..2 {
        state.resize_edge_widget_hovered = false;
        frame(
            &ctx,
            &mut state,
            &engine.read(),
            "right",
            0.0,
            Some(on_band),
        );
    }
    assert!(state.resize_edge_widget_hovered);

    let empty = egui::pos2(SCREEN.x - 2.0, tools.top() - 120.0);
    for _ in 0..2 {
        state.resize_edge_widget_hovered = false;
        frame(&ctx, &mut state, &engine.read(), "right", 0.0, Some(empty));
    }
    assert!(!state.resize_edge_widget_hovered);
}

/// 본체 그리기 진입점(`draw_ui`)을 거치면 접기 버튼 위 끝이 다시 여는 탭의 세로 자리로 기록된다. 변과 관계없이 같은
/// 값이다(세로 좌표).
#[test]
fn drawing_the_ui_records_the_collapse_height_on_either_edge() {
    let mut along = Vec::new();
    for side in ["left", "right"] {
        let (mut state, mut session) = test_state();
        let engine = session.borrow_mut();
        let ctx = egui::Context::default();
        state.bay_layout = crate::adapters::ui::bay::main_layout(true, &bars(side, "medium"));
        let mut seen = None;
        for _ in 0..2 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
                ..Default::default()
            };
            drop(ctx.run(raw, |ctx| {
                crate::adapters::ui::draw_ui(ctx, &mut state, &engine.read(), 1.0, 0);
                seen = Some(anchors(ctx));
            }));
        }
        let collapse = seen.and_then(|a| a.collapse).expect("painted");
        let top = crate::adapters::ui::titlebar::top_inset(1.0).to_logical(1.0);
        assert_eq!(
            state.sidebar_reopen_along,
            Some(collapse.top() - top.value()),
            "{side}"
        );
        along.push(state.sidebar_reopen_along);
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
    state.sidebar_reopen_shown = Some(rect(1264.0, 60.0));
    state.sidebar_reopen_tip = Some(rect(1180.0, 60.0));
    state.sidebar_tooltips = vec![rect(900.0, 40.0)];
    let px = |r: &crate::model::PhysicalRect| (r.x.0, r.y.0, r.width.0, r.height.0);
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
            physical(rect(1264.0, 60.0)),
            physical(rect(1180.0, 60.0)),
            physical(rect(900.0, 40.0)),
        ]
    );
}
