//! 상단바·하단바 본체 래퍼: 사이드바 목록 거르기, 바 사각형·구분선, 접기, 튜토리얼 조회, 접기 높이 기록.

use super::*;
use crate::settings::BarWidgetSettings;
use crate::state::tests::test_state;

const SCREEN: egui::Vec2 = egui::vec2(1280.0, 800.0);

fn widget(kind: &str) -> BarWidgetSettings {
    BarWidgetSettings {
        kind: kind.to_string(),
        length: None,
        n: None,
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

/// 사이드바는 설정의 위젯 목록을 설정 길이 × UI 배율로 쌓는다. 로고 길이를 바꾸면 워크스페이스 자리가 그만큼
/// 옮긴다(설정 → 사이드바 위젯 목록·길이 배선).
#[test]
fn the_sidebar_stacks_the_settings_widgets_at_their_lengths() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = egui::Context::default();
    let top = crate::adapters::ui::titlebar::top_inset(1.0).value();
    for (scale, zoom) in [("small", 0.85_f32), ("medium", 1.0), ("large", 1.2)] {
        engine.runtime.settings.appearance.ui_scale = scale.to_string();
        for logo in [40_i64, 64] {
            engine.runtime.settings.bars.left.widgets[0].length =
                Some(crate::settings::LengthSetting::Px(logo));
            let mut workspaces = None;
            for _ in 0..2 {
                workspaces = frame(&ctx, &mut state, &engine.read(), Vec::new(), |ctx, _| {
                    SidebarAnchor::Workspaces.rect(ctx)
                })
                .0;
            }
            let at = workspaces.expect("drawn").top() - top;
            assert!(
                (at - logo as f32 * zoom).abs() <= 1.0 / 32.0,
                "{scale} {logo}: {at}"
            );
        }
    }
}

/// 머리 행의 접기 버튼: 로고가 있고 Collapse 항목이 없으면 머리 행(기본), Collapse 항목이 있으면 그 항목만,
/// 둘 다 없으면 없다. 다시 여는 탭 높이의 원천이 따라 바뀌고, 원천이 바뀌면 옛 기록을 버린다.
#[test]
fn the_head_collapse_button_gives_way_to_a_collapse_item() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = egui::Context::default();
    let top = crate::adapters::ui::titlebar::top_inset(1.0).value();
    let collapse = |state: &mut MainViewState, engine: &EngineRead<'_>| {
        let mut seen = None;
        for _ in 0..2 {
            seen = frame(&ctx, state, engine, Vec::new(), |ctx, _| {
                SidebarAnchor::Collapse.rect(ctx)
            })
            .0;
        }
        seen
    };

    let head = collapse(&mut state, &engine.read()).expect("head button");
    assert!(head.bottom() <= top + 40.0, "{head:?}");
    assert_eq!(state.sidebar_collapse_source, Some(CollapseSource::Header));
    assert!(state.sidebar_reopen_along.is_some());

    engine
        .runtime
        .settings
        .bars
        .toolbars
        .get_mut("1")
        .expect("toolbar 1")
        .push("collapse".to_string());
    // 네 항목이 다 보이게 도구 모음을 늘린다(기본 92는 세 항목 길이다).
    engine.runtime.settings.bars.left.widgets[3].length =
        Some(crate::settings::LengthSetting::Px(124));
    let item = collapse(&mut state, &engine.read()).expect("collapse item");
    assert!(item.top() > head.bottom() + 100.0, "{item:?}");
    assert_eq!(
        state.sidebar_collapse_source,
        Some(CollapseSource::Item { n: 1, index: 3 })
    );
    let with_item = SidebarWidgets::of(engine.read().settings, BaySide::Left, 0);
    assert_eq!(with_item.specs(1.0, None)[3].items.map(<[_]>::len), Some(4));

    engine
        .runtime
        .settings
        .bars
        .toolbars
        .insert("1".to_string(), vec!["tools".to_string()]);
    engine.runtime.settings.bars.left.widgets.remove(0);
    state.settle_bay_layout(engine.read().settings);
    assert_eq!(state.sidebar_collapse_source, None);
    assert_eq!(state.sidebar_reopen_along, None);
    assert_eq!(collapse(&mut state, &engine.read()), None);
}

/// 사이드바 도구 모음은 `[bars.toolbars]`의 그 번호 목록을 그린다. 빈 목록은 아무 항목도 그리지 않는다. 같은
/// 사이드바의 도구 모음 둘은 각자 항목을 그리고, 앵커는 위젯 자리로 갈린다.
#[test]
fn a_sidebar_toolbar_draws_its_own_items() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = egui::Context::default();
    let bars = &mut engine.runtime.settings.bars;
    bars.left
        .widgets
        .push(crate::settings::BarWidgetSettings::toolbar(
            2,
            crate::settings::WidgetLength::Px(40),
        ));
    bars.toolbars.insert("1".to_string(), Vec::new());
    bars.toolbars.insert(
        "2".to_string(),
        vec!["settings".to_string(), "zoom".to_string()],
    );
    bars.next_toolbar = 3;
    let read = |ctx: &egui::Context, _: &EngineRead<'_>| {
        [3, 4].map(|widget| {
            [SidebarAnchor::Tools, SidebarAnchor::Settings].map(|a| {
                a.bar_rect(ctx, SidebarScope::MAIN, "left", widget)
                    .is_some()
            })
        })
    };
    let mut seen = [[false; 2]; 2];
    for _ in 0..2 {
        seen = frame(&ctx, &mut state, &engine.read(), Vec::new(), read).0;
    }
    assert_eq!(seen, [[false, false], [false, true]]);
}

/// 켜진 상단바는 타이틀바 아래 밴드 사각형에 그려지고, 작업 영역 쪽(아래) 변에 구분선이 선다. 그 바의 도구 모음
/// 항목은 바 안에 있다. 사이드바를 접어도 상단바는 그대로 그린다.
#[test]
fn the_top_bar_stands_below_the_titlebar_with_its_separator_below() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.top.widgets = vec![widget("logo"), widget("toolbar")];
    crate::adapters::ui::bars::place_band_widgets(&mut engine.runtime.settings.bars);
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
    crate::adapters::ui::bars::place_band_widgets(&mut engine.runtime.settings.bars);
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
    crate::adapters::ui::bars::place_band_widgets(&mut engine.runtime.settings.bars);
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
/// 상단바에 Collapse가 있어도 기록하지 않는다.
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
    crate::adapters::ui::bars::place_band_widgets(&mut engine.runtime.settings.bars);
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
    // 머리 행이 빠져 원천이 바뀌었으므로 옛 기록을 버리고, 상단바 Collapse는 기록하지 않는다.
    assert_eq!(state.sidebar_reopen_along, None);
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
    crate::adapters::ui::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    engine.runtime.settings.bars.bottom.widgets = vec![widget("notifications")];
    crate::adapters::ui::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    let th = crate::theme::theme();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
    let ctx = egui::Context::default();
    for (sidebar, top_left) in [("left", "left"), ("left", "top"), ("right", "left")] {
        engine.runtime.settings.bars.left.on = sidebar == "left";
        engine.runtime.settings.bars.right.on = sidebar == "right";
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
    crate::adapters::ui::bars::place_band_widgets(&mut engine.runtime.settings.bars);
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
    crate::adapters::ui::bars::place_band_widgets(&mut engine.runtime.settings.bars);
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

/// 카드 드래그 중 워크스페이스 위젯이 그려지지 않게 되면(설정에서 지움, 사이드바를 접음) 드롭 없이 드래그가 끝난다.
/// 위젯이 그대로 그려지는 동안은 드래그가 남는다.
#[test]
fn a_card_drag_ends_when_its_workspaces_widget_is_not_drawn() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = egui::Context::default();
    let drag = || {
        Some(crate::state::WsDragState {
            ws_idx: 0,
            current_y: 200.0,
        })
    };
    // 포인터를 누른 채로 둔다(뗀 패스에는 위젯이 드롭을 낸다).
    let at = egui::pos2(900.0, 400.0);
    let hold = vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    state.dialogs.ws_drag = drag();
    frame(&ctx, &mut state, &engine.read(), hold, |_, _| ());
    assert!(state.dialogs.ws_drag.is_some());

    state.sidebar_visible = false;
    frame(&ctx, &mut state, &engine.read(), Vec::new(), |_, _| ());
    assert!(state.dialogs.ws_drag.is_none());

    state.sidebar_visible = true;
    state.dialogs.ws_drag = drag();
    engine.runtime.settings.bars.left.widgets.remove(1);
    frame(&ctx, &mut state, &engine.read(), Vec::new(), |_, _| ());
    assert!(state.dialogs.ws_drag.is_none());
}
