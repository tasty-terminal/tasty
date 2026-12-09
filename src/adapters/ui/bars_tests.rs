//! 상단바·하단바 본체 래퍼: 사이드바 목록 거르기, 바 사각형·구분선, 접기, 튜토리얼 조회, 접기 높이 기록.

use super::*;
use crate::settings::BandWidgetSettings;
use crate::state::tests::test_state;

const SCREEN: egui::Vec2 = egui::vec2(1280.0, 800.0);

fn widget(kind: &str) -> BandWidgetSettings {
    BandWidgetSettings {
        kind: kind.to_string(),
        length: None,
    }
}

/// 한 패스: 설정과 창 상태로 배치를 정하고 창 전체 UI(`draw_ui`)를 그린 뒤 `read`로 같은 패스의 컨텍스트를 읽는다.
fn frame<T>(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    events: Vec<egui::Event>,
    read: impl FnOnce(&egui::Context, &EngineRead<'_>) -> T,
) -> (T, egui::FullOutput) {
    state.settle_bay_layout(engine.settings);
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        events,
        ..Default::default()
    };
    let mut read = Some(read);
    let mut seen = None;
    let output = ctx.run(raw, |ctx| {
        crate::adapters::ui::draw_ui(ctx, state, engine, 1.0, 0);
        if let Some(read) = read.take() {
            seen = Some(read(ctx, engine));
        }
    });
    (seen.expect("ran"), output)
}

fn top_rect(state: &MainViewState) -> egui::Rect {
    crate::adapters::ui::bay::bay_rect(
        egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN),
        &state.bay_layout,
        BaySide::Top,
        crate::adapters::ui::titlebar::top_inset(1.0),
        1.0,
    )
    .expect("shown")
}

/// 상·하 바(꺼진 바 포함)에 놓인 로고와 알림은 사이드바 목록에서 빠진다. 없으면 기본 목록 그대로다.
#[test]
fn a_widget_placed_on_a_top_or_bottom_bar_leaves_the_sidebar() {
    let mut settings = Settings::default();
    assert_eq!(
        sidebar_widgets(&settings),
        tasty_sidebar::DEFAULT_STACK.to_vec()
    );
    settings.bars.top.widgets = vec![widget("logo")];
    settings.bars.bottom.on = true;
    settings.bars.bottom.widgets = vec![widget("notifications"), widget("toolbar")];
    assert_eq!(
        sidebar_widgets(&settings),
        vec![BayWidget::Workspaces, BayWidget::Toolbar]
    );
    assert_eq!(
        widget_list(&settings, BaySide::Bottom),
        vec![("notifications", Some(232)), ("toolbar", Some(272))]
    );
}

/// 켜진 상단바는 타이틀바 아래 밴드 사각형에 그려지고, 작업 영역 쪽(아래) 변에 구분선이 선다. 그 바의 도구 모음
/// 항목은 바 안에 있다. 사이드바를 접어도 상단바는 그대로 그린다.
#[test]
fn the_top_bar_stands_below_the_titlebar_with_its_separator_below() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.top.widgets = vec![widget("logo"), widget("toolbar")];
    let ctx = egui::Context::default();
    for sidebar in [true, false] {
        state.sidebar_visible = sidebar;
        let mut tools = None;
        for _ in 0..2 {
            tools = frame(&ctx, &mut state, &engine.read(), Vec::new(), |ctx, _| {
                SidebarAnchor::Tools.bar_rect(ctx, SidebarScope::MAIN, "top", 1)
            })
            .0;
        }
        let rect = top_rect(&state);
        let th = crate::theme::theme();
        assert_eq!(rect.height(), th.band_height().value());
        assert_eq!(
            rect.top(),
            crate::adapters::ui::titlebar::top_inset(1.0).value()
        );
        let tools = tools.expect("painted");
        assert!(rect.contains_rect(tools), "{tools:?} {rect:?}");
        let (_, output) = frame(&ctx, &mut state, &engine.read(), Vec::new(), |_, _| ());
        let stroke = crate::adapters::ui::sidebar::full::separator_stroke(&th);
        let y = rect.bottom() - stroke.width / 2.0;
        assert!(
            output.shapes.iter().any(|clipped| matches!(
                &clipped.shape,
                egui::Shape::LineSegment { points, stroke: s }
                    if *s == stroke && points[0].y == y && points[1].y == y
            )),
            "sidebar {sidebar}"
        );
    }
}

/// 상단바 Collapse 항목을 누르면 그 바만 접힌다(다음 프레임 배치에서 자리를 내준다).
#[test]
fn the_collapse_item_folds_its_own_bar() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.bottom.on = true;
    engine.runtime.settings.bars.top.widgets = vec![widget("toolbar")];
    let ctx = egui::Context::default();
    let mut collapse = None;
    for _ in 0..2 {
        collapse = frame(&ctx, &mut state, &engine.read(), Vec::new(), |ctx, _| {
            SidebarAnchor::Collapse.bar_rect(ctx, SidebarScope::MAIN, "top", 0)
        })
        .0;
    }
    let at = collapse.expect("painted").center();
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &ctx,
        &mut state,
        &engine.read(),
        vec![egui::Event::PointerMoved(at)],
        |_, _| (),
    );
    frame(
        &ctx,
        &mut state,
        &engine.read(),
        vec![press(true)],
        |_, _| (),
    );
    frame(
        &ctx,
        &mut state,
        &engine.read(),
        vec![press(false)],
        |_, _| (),
    );
    assert!(!state.top_bar_visible);
    assert!(state.bottom_bar_visible);
    assert!(state.sidebar_visible);
    state.settle_bay_layout(engine.read().settings);
    assert!(!state.bay_layout.is_shown(BaySide::Top));
}

/// 튜토리얼은 사이드바 후보를 먼저 읽고, 사이드바가 접히면 상단바의 첫 도구 모음 후보를 읽는다.
#[test]
fn the_tutorial_reads_the_sidebar_first_then_the_first_toolbar_across() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.top.widgets = vec![widget("toolbar"), widget("toolbar")];
    let ctx = egui::Context::default();
    let read = |ctx: &egui::Context, engine: &EngineRead<'_>| {
        (
            tutorial_anchor(ctx, engine.settings, SidebarAnchor::Plugins),
            SidebarAnchor::Plugins.rect(ctx),
            SidebarAnchor::Plugins.bar_rect(ctx, SidebarScope::MAIN, "top", 0),
        )
    };
    let mut seen = (None, None, None);
    for _ in 0..2 {
        seen = frame(&ctx, &mut state, &engine.read(), Vec::new(), read).0;
    }
    assert!(seen.1.is_some());
    assert_eq!(seen.0, seen.1);

    state.sidebar_visible = false;
    for _ in 0..2 {
        seen = frame(&ctx, &mut state, &engine.read(), Vec::new(), read).0;
    }
    assert!(seen.1.is_none());
    assert!(seen.2.is_some());
    assert_eq!(seen.0, seen.2);
    // 강조가 바 버튼일 수 있으므로 본문은 사이드바를 지목하지 않는다.
    let body = t("tutorial.step_plugin_manager_body").to_lowercase();
    assert!(!body.contains("sidebar"), "{body}");
}

/// 다시 여는 탭의 높이 기록은 사이드바 Collapse만 읽는다. 로고를 상단바로 옮겨 사이드바에 머리 행이 없으면
/// 상단바에 Collapse가 있어도 기록이 바뀌지 않는다.
#[test]
fn the_reopen_height_reads_only_the_sidebar_collapse() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = egui::Context::default();
    frame(&ctx, &mut state, &engine.read(), Vec::new(), |_, _| ());
    let recorded = state.sidebar_reopen_along;
    assert!(recorded.is_some());

    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.top.widgets = vec![widget("logo"), widget("toolbar")];
    state.sidebar_reopen_along = Some(-1.0);
    for _ in 0..2 {
        let (top_collapse, _) = frame(&ctx, &mut state, &engine.read(), Vec::new(), |ctx, _| {
            (
                SidebarAnchor::Collapse.bar_rect(ctx, SidebarScope::MAIN, "top", 1),
                SidebarAnchor::Collapse.rect(ctx),
            )
        })
        .0;
        assert!(top_collapse.is_some());
    }
    assert_eq!(state.sidebar_reopen_along, Some(-1.0));
}

/// 실제 타이틀바 패널을 먼저 그린 패스에서, 바·사이드바가 잡은 빈 패널을 뺀 egui의 남은 자리는 배치(`solve`)의
/// 작업 영역과 같다. 타이틀바 높이를 두 번 빼면 상단바 아래 터미널 줄이 egui 크롬으로 읽힌다.
#[test]
fn the_egui_room_left_by_the_bars_is_the_solved_work_area() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.bottom.on = true;
    engine.runtime.settings.bars.top.widgets = vec![widget("logo"), widget("toolbar")];
    engine.runtime.settings.bars.bottom.widgets = vec![widget("notifications")];
    let th = crate::theme::theme();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
    let ctx = egui::Context::default();
    for (sidebar, top_left) in [("left", "left"), ("left", "top"), ("right", "left")] {
        engine.runtime.settings.bars.sidebar = sidebar.to_string();
        engine.runtime.settings.bars.corners.top_left = top_left.to_string();
        let mut room = egui::Rect::NOTHING;
        for _ in 0..2 {
            state.settle_bay_layout(engine.read().settings);
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            drop(ctx.run(raw, |ctx| {
                let props = crate::adapters::ui::titlebar::TitlebarProps {
                    theme: &th,
                    active: true,
                    height: crate::adapters::ui::titlebar::top_inset(1.0).value(),
                    left_inset: 0.0,
                    controls: None,
                    maximized: false,
                    keyboard_focus: false,
                    primary_drag_only: false,
                    popup_owns_keys: false,
                };
                drop(crate::adapters::ui::titlebar::draw_titlebar_view(
                    ctx, &props,
                ));
                crate::adapters::ui::draw_ui(ctx, &mut state, &engine.read(), 1.0, 0);
                room = ctx.available_rect();
            }));
        }
        let work = crate::adapters::ui::bay::reopen_area(
            screen,
            &state.bay_layout,
            crate::adapters::ui::titlebar::top_inset(1.0),
            1.0,
        );
        assert_eq!(room, work, "{sidebar} {top_left}");
    }
}

/// 상단바 도구 모음의 라벨 항목(Settings) 툴팁은 바 아래에 뜨고 WebView 구멍에 들어간다. 포인터가 떠나면 구멍도
/// 빠진다.
#[test]
fn a_bar_item_tooltip_opens_below_and_cuts_a_webview_hole_while_shown() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.top.widgets = vec![widget("toolbar")];
    let delay = crate::theme::theme().tooltip_delay().to_secs_f64();
    let ctx = egui::Context::default();
    let mut item: Option<egui::Rect> = None;
    let mut time = 0.0;
    let mut step = |state: &mut MainViewState, at: Option<egui::Pos2>| {
        state.settle_bay_layout(engine.read().settings);
        time += delay;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            time: Some(time),
            events: at
                .map(|p| vec![egui::Event::PointerMoved(p)])
                .unwrap_or_default(),
            ..Default::default()
        };
        let mut seen = None;
        drop(ctx.run(raw, |ctx| {
            crate::adapters::ui::draw_ui(ctx, state, &engine.read(), 1.0, 0);
            seen = SidebarAnchor::Settings.bar_rect(ctx, SidebarScope::MAIN, "top", 0);
        }));
        seen
    };
    for _ in 0..8 {
        item = step(&mut state, item.map(|r| r.center())).or(item);
    }
    let item = item.expect("painted");
    let tip = *state.sidebar_tooltips.first().expect("tooltip shown");
    assert!(tip.top() >= item.bottom(), "{tip:?} {item:?}");
    assert!(crate::adapters::ui::sidebar::full::webview_holes(&state).any(|hole| hole == tip));
    step(&mut state, Some(egui::pos2(640.0, 500.0)));
    assert!(
        state.sidebar_tooltips.is_empty(),
        "{:?}",
        state.sidebar_tooltips
    );
}

/// 상단바의 알림 요약을 누르면 바깥 사각형이 요약 아래(`spacing_xs`), 왼쪽을 요약에 맞춘 자리에 팝업을 포커스와
/// 함께 연다.
#[test]
fn a_press_on_a_top_bar_summary_opens_the_popup_below_it() {
    use crate::intent::{Intent, PopupPlacement, UiIntent};
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.top.widgets = vec![widget("notifications")];
    let ctx = egui::Context::default();
    for _ in 0..2 {
        frame(&ctx, &mut state, &engine.read(), Vec::new(), |_, _| ());
    }
    let (summary, side) = state
        .notifications_summary
        .expect("the top bar drew the summary");
    assert_eq!(side, BaySide::Top);
    let at = summary.center();
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &ctx,
        &mut state,
        &engine.read(),
        vec![egui::Event::PointerMoved(at)],
        |_, _| (),
    );
    frame(
        &ctx,
        &mut state,
        &engine.read(),
        vec![press(true)],
        |_, _| (),
    );
    drop(state.take_pending_intents());
    frame(
        &ctx,
        &mut state,
        &engine.read(),
        vec![press(false)],
        |_, _| (),
    );
    let toggles: Vec<_> = state
        .take_pending_intents()
        .into_iter()
        .filter_map(|intent| match intent.body {
            Intent::Ui(UiIntent::TogglePopup(request)) => Some(request),
            _ => None,
        })
        .collect();
    assert_eq!(toggles.len(), 1);
    assert_eq!(toggles[0].id, "notifications");
    assert!(toggles[0].focus);
    let gap = crate::theme::theme().spacing_xs.value();
    let border = crate::theme::theme().border_width.value();
    match toggles[0].placement {
        // 팝업 본문 바깥에 테두리를 긋는다. 간격과 왼쪽 맞춤은 테두리를 포함한 바깥 사각형으로 잰다.
        PopupPlacement::AtPoint(pos) => {
            assert_eq!(
                pos,
                egui::pos2(summary.left(), summary.bottom() + gap) + egui::Vec2::splat(border)
            );
        }
        _ => panic!("the press places the popup"),
    }
}
