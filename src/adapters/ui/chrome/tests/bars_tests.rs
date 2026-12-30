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
    let mut output = ctx.run_pass(raw, |ctx| {
        crate::adapters::ui::draw_ui(ctx, state, engine, 1.0, 0);
        if let Some(read) = read.take() {
            seen = Some(read(ctx, engine));
        }
    });
    output.textures_delta.clear();
    (seen.expect("ran"), output)
}

fn top_rect(state: &MainViewState) -> egui::Rect {
    crate::adapters::ui::chrome::bay::bay_rect(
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
    let ctx = tasty_egui_theme::new_context();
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
    let ctx = tasty_egui_theme::new_context();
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
    assert_eq!(
        state.sidebar_collapse_source[0],
        Some(CollapseSource::Header)
    );
    assert!(state.sidebar_reopen_along[0].is_some());

    engine
        .runtime
        .settings
        .bars
        .toolbars
        .get_mut("1")
        .expect("toolbar 1")
        .push("collapse".to_string());
    // 다섯 항목이 다 보이게 도구 모음을 늘린다(기본 120은 네 항목 길이다).
    engine.runtime.settings.bars.left.widgets[3].length =
        Some(crate::settings::LengthSetting::Px(152));
    let item = collapse(&mut state, &engine.read()).expect("collapse item");
    assert!(item.top() > head.bottom() + 100.0, "{item:?}");
    assert_eq!(
        state.sidebar_collapse_source[0],
        Some(CollapseSource::Item { n: 1, index: 4 })
    );
    let with_item = SidebarWidgets::of(engine.read().settings, BaySide::Left, 0);
    let items = with_item.items();
    assert_eq!(
        with_item.specs(&items, 1.0, None)[3].items.map(<[_]>::len),
        Some(5)
    );

    engine
        .runtime
        .settings
        .bars
        .toolbars
        .insert("1".to_string(), vec!["tools".to_string()]);
    engine.runtime.settings.bars.left.widgets.remove(0);
    state.settle_bay_layout(engine.read().settings);
    assert_eq!(state.sidebar_collapse_source[0], None);
    assert_eq!(state.sidebar_reopen_along[0], None);
    assert_eq!(collapse(&mut state, &engine.read()), None);
}

/// 사이드바 도구 모음은 `[bars.toolbars]`의 그 번호 목록을 그린다. 빈 목록은 아무 항목도 그리지 않는다. 같은
/// 사이드바의 도구 모음 둘은 각자 항목을 그리고, 앵커는 위젯 자리로 갈린다.
#[test]
fn a_sidebar_toolbar_draws_its_own_items() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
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

/// 상하 바의 설정 버튼을 가리키면 창 가장자리에서 받은 크기 조절 방향보다 버튼이 우선한다.
#[test]
fn horizontal_bar_widgets_keep_their_cursor_on_the_window_edge() {
    use winit::window::ResizeDirection::{East, South};

    for (bar, edge) in [("top", East), ("bottom", South)] {
        let (mut state, mut session) = test_state();
        let engine = session.borrow_mut();
        let bars = &mut engine.runtime.settings.bars;
        let band = if bar == "top" {
            &mut bars.top
        } else {
            &mut bars.bottom
        };
        band.on = true;
        band.widgets = vec![widget("toolbar")];
        crate::adapters::ui::chrome::bars::place_band_widgets(bars);
        let ctx = tasty_egui_theme::new_context();
        let mut events = Vec::new();
        state.pending_resize_cursor = Some(edge);
        for _ in 0..3 {
            state.resize_edge_widget_hovered = false;
            let (item, _) = frame(&ctx, &mut state, &engine.read(), events, |ctx, _| {
                SidebarAnchor::Settings.bar_rect(ctx, SidebarScope::MAIN, bar, 0)
            });
            events = vec![egui::Event::PointerMoved(
                item.expect("settings button").center(),
            )];
        }
        assert!(state.resize_edge_widget_hovered, "{bar}");
        assert_eq!(state.resize_cursor_for_frame(), None, "{bar}");
    }
}

/// 켜진 상단바는 타이틀바 아래 밴드 사각형에 그려지고, 작업 영역 쪽(아래) 변에 구분선이 선다. 그 바의 도구 모음
/// 항목은 바 안에 있다. 사이드바를 접어도 상단바는 그대로 그린다.
#[test]
fn the_top_bar_stands_below_the_titlebar_with_its_separator_below() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.top.widgets = vec![widget("logo"), widget("toolbar")];
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    let ctx = tasty_egui_theme::new_context();
    for sidebar in [true, false] {
        state.sidebar_visible[0] = sidebar;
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
        let stroke = crate::adapters::ui::chrome::sidebar::full::separator_stroke(&th);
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
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    let ctx = tasty_egui_theme::new_context();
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
    assert!(state.sidebar_visible[0]);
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
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    let ctx = tasty_egui_theme::new_context();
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

    state.sidebar_visible[0] = false;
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
    let ctx = tasty_egui_theme::new_context();
    frame(&ctx, &mut state, &engine.read(), Vec::new(), |_, _| ());
    let recorded = state.sidebar_reopen_along[0];
    assert!(recorded.is_some());

    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.top.widgets = vec![widget("logo"), widget("toolbar")];
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    state.sidebar_reopen_along[0] = Some(-1.0);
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
    assert_eq!(state.sidebar_reopen_along[0], None);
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
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    engine.runtime.settings.bars.bottom.widgets = vec![widget("notifications")];
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    let th = crate::theme::theme();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
    let ctx = tasty_egui_theme::new_context();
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
            ctx.run_pass(raw, |ctx| {
                let props = crate::adapters::ui::titlebar::TitlebarProps {
                    theme: &th,
                    active: true,
                    title: None,
                    close_disabled: false,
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
                room = ctx.root_ui(|ui| ui.available_rect_before_wrap());
            })
            .textures_delta
            .clear();
        }
        let work = crate::adapters::ui::chrome::bay::reopen_area(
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
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    let delay = crate::theme::theme().tooltip_delay().to_secs_f64();
    let ctx = tasty_egui_theme::new_context();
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
        ctx.run_pass(raw, |ctx| {
            crate::adapters::ui::draw_ui(ctx, state, &engine.read(), 1.0, 0);
            seen = SidebarAnchor::Settings.bar_rect(ctx, SidebarScope::MAIN, "top", 0);
        })
        .textures_delta
        .clear();
        seen
    };
    for _ in 0..8 {
        item = step(&mut state, item.map(|r| r.center())).or(item);
    }
    let item = item.expect("painted");
    let tip = *state.sidebar_tooltips.first().expect("tooltip shown");
    assert!(tip.top() >= item.bottom(), "{tip:?} {item:?}");
    assert!(
        crate::adapters::ui::chrome::sidebar::full::webview_holes(&state).any(|hole| hole == tip)
    );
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
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    let ctx = tasty_egui_theme::new_context();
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
    let ctx = tasty_egui_theme::new_context();
    let drag = || {
        Some(crate::state::WsDragState {
            workspace_id: engine.read().workspace_at(0).expect("workspace").id,
            current_y: 200.0,
            side: BaySide::Left,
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

    state.sidebar_visible[0] = false;
    frame(&ctx, &mut state, &engine.read(), Vec::new(), |_, _| ());
    assert!(state.dialogs.ws_drag.is_none());

    state.sidebar_visible[0] = true;
    state.dialogs.ws_drag = drag();
    engine.runtime.settings.bars.left.widgets.remove(1);
    frame(&ctx, &mut state, &engine.read(), Vec::new(), |_, _| ());
    assert!(state.dialogs.ws_drag.is_none());
}

/// 왼쪽에서 시작한 카드 드래그 중 워크스페이스 위젯을 켜진 오른쪽 사이드바로 옮기면, 오른쪽 위젯은 드래그를 이어받지
/// 않고 드래그가 드롭 없이 끝난다(순서·카테고리가 바뀌지 않음).
#[test]
fn a_card_drag_does_not_follow_its_workspaces_widget_to_the_other_sidebar() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    engine.runtime.settings.bars.right.on = true;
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
    state.dialogs.ws_drag = Some(crate::state::WsDragState {
        workspace_id: engine.read().workspace_at(0).expect("workspace").id,
        current_y: 200.0,
        side: BaySide::Left,
    });
    frame(&ctx, &mut state, &engine.read(), hold, |_, _| ());
    assert!(state.dialogs.ws_drag.is_some());

    let bars = &mut engine.runtime.settings.bars;
    let row = bars
        .left
        .widgets
        .iter()
        .position(|w| w.kind == "workspaces")
        .expect("the default left sidebar holds the workspaces");
    let moved = bars.left.widgets.remove(row);
    bars.right.widgets.push(moved);
    let order: Vec<_> = engine.read().workspaces().iter().map(|w| w.id).collect();
    // 포인터를 누른 채로 한 프레임: 시작한 변에 워크스페이스 위젯이 없으니 드래그가 여기서 끝난다.
    let still = vec![egui::Event::PointerMoved(at)];
    frame(&ctx, &mut state, &engine.read(), still, |_, _| ());
    assert!(state.dialogs.ws_drag.is_none());
    let release = vec![egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }];
    frame(&ctx, &mut state, &engine.read(), release, |_, _| ());
    assert!(state.dialogs.ws_drag.is_none());
    let after: Vec<_> = engine.read().workspaces().iter().map(|w| w.id).collect();
    assert_eq!(after, order, "no drop reordered the workspaces");
}

/// 카드 드래그 중 시작한 변의 고정 위젯이 길어져 워크스페이스 위젯이 0px를 받으면, 그 패스에 드래그가 드롭 없이 끝난다.
/// 누른 채로 자리를 되돌린 뒤 떼도 드래그는 되살아나지 않고 순서·카테고리가 그대로다.
#[test]
fn a_card_drag_ends_when_its_workspaces_widget_gets_no_room() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    let at = egui::pos2(100.0, 400.0);
    let hold = vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    let still = || vec![egui::Event::PointerMoved(at)];
    state.dialogs.ws_drag = Some(crate::state::WsDragState {
        workspace_id: engine.read().workspace_at(0).expect("workspace").id,
        current_y: 200.0,
        side: BaySide::Left,
    });
    frame(&ctx, &mut state, &engine.read(), hold, |_, _| ());
    assert!(
        state.dialogs.ws_drag.is_some(),
        "the drag lives while the list has room"
    );
    let row = engine
        .runtime
        .settings
        .bars
        .left
        .widgets
        .iter()
        .position(|w| w.kind == "notifications")
        .expect("the default left sidebar holds the notifications");
    let before = engine.runtime.settings.bars.left.widgets[row]
        .length
        .clone();
    let order: Vec<_> = engine.read().workspaces().iter().map(|w| w.id).collect();
    let categories: Vec<_> = engine
        .read()
        .workspaces()
        .iter()
        .map(|w| w.category)
        .collect();
    // 알림이 사이드바 높이를 넘게 길어져 워크스페이스 목록이 0px를 받는다.
    engine.runtime.settings.bars.left.widgets[row].length =
        Some(crate::settings::LengthSetting::Px(8192));
    frame(&ctx, &mut state, &engine.read(), still(), |_, _| ());
    assert!(state.dialogs.ws_drag.is_none(), "no room ends the drag");
    // 누른 채로 자리를 되돌린다.
    engine.runtime.settings.bars.left.widgets[row].length = before;
    frame(&ctx, &mut state, &engine.read(), still(), |_, _| ());
    assert!(
        state.dialogs.ws_drag.is_none(),
        "the drag does not come back"
    );
    let release = vec![egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }];
    frame(&ctx, &mut state, &engine.read(), release, |_, _| ());
    assert!(state.dialogs.ws_drag.is_none());
    let after: Vec<_> = engine.read().workspaces().iter().map(|w| w.id).collect();
    assert_eq!(after, order, "no drop reordered the workspaces");
    let after_categories: Vec<_> = engine
        .read()
        .workspaces()
        .iter()
        .map(|w| w.category)
        .collect();
    assert_eq!(after_categories, categories, "no drop moved a category");
}

/// 두 사이드바를 한 패스에 그린다. 각 사이드바는 `solve`의 그 변 사각형에 서고 구분선은 둘이며, 앵커·알림 요약의
/// 변은 그 사이드바의 범위를 따른다. 다시 여는 탭 높이는 사이드바마다 그 접기 원천(왼쪽은 머리 행 버튼, 오른쪽은
/// Collapse 항목)에서 적고, 오른쪽 Collapse 항목은 오른쪽만 접는다.
#[test]
fn two_sidebars_draw_in_one_pass_and_keep_their_own_anchors_and_actions() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    {
        // 왼쪽: 로고·워크스페이스·도구 모음 1. 오른쪽: 알림·도구 모음 2(Tools·Collapse).
        let bars = &mut engine.runtime.settings.bars;
        let notifications = bars.left.widgets.remove(2);
        bars.right.on = true;
        bars.right.widgets = vec![
            notifications,
            BarWidgetSettings::toolbar(2, crate::settings::WidgetLength::Px(92)),
        ];
        bars.toolbars.insert(
            "2".to_string(),
            vec!["tools".to_string(), "collapse".to_string()],
        );
        bars.next_toolbar = 3;
    }
    let ctx = tasty_egui_theme::new_context();
    let right = RIGHT_SIDEBAR_SCOPE;
    let read = |ctx: &egui::Context, engine: &EngineRead<'_>| {
        (
            [
                tutorial_anchor(ctx, engine.settings, SidebarAnchor::Tools),
                SidebarAnchor::Tools.rect(ctx),
                SidebarAnchor::Collapse.rect(ctx),
                SidebarAnchor::Workspaces.rect(ctx),
            ],
            [
                SidebarAnchor::Tools.rect_in(ctx, right),
                SidebarAnchor::Collapse.rect_in(ctx, right),
                SidebarAnchor::Workspaces.rect_in(ctx, right),
            ],
        )
    };
    let mut seen = Default::default();
    let mut output = None;
    for _ in 0..2 {
        let (s, o) = frame(&ctx, &mut state, &engine.read(), Vec::new(), read);
        seen = s;
        output = Some(o);
    }
    let ([tutorial, left_seen @ ..], right_seen) = seen;
    // 튜토리얼은 두 사이드바 중 왼쪽의 Tools를 가리킨다.
    assert_eq!(tutorial, left_seen[0]);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
    let top = crate::adapters::ui::titlebar::top_inset(1.0);
    let rect_of = |side| {
        crate::adapters::ui::chrome::bay::bay_rect(screen, &state.bay_layout, side, top, 1.0)
            .expect("shown")
    };
    let (left_rect, right_rect) = (rect_of(BaySide::Left), rect_of(BaySide::Right));
    assert!(left_rect.right() < right_rect.left());
    for anchor in &left_seen[..2] {
        let anchor = anchor.expect("left painted");
        assert!(left_rect.contains_rect(anchor), "{anchor:?}");
    }
    assert!(left_seen[2].is_some_and(|r| left_rect.contains_rect(r)));
    for anchor in &right_seen[..2] {
        let anchor = anchor.expect("right painted");
        assert!(right_rect.contains_rect(anchor), "{anchor:?}");
    }
    assert_eq!(
        right_seen[2], None,
        "the workspaces list stands only on the left"
    );
    assert_eq!(
        state.notifications_summary.map(|(_, side)| side),
        Some(BaySide::Right)
    );

    // 구분선 둘: 각각 그 사이드바와 작업 영역이 만나는 변.
    let th = crate::theme::theme();
    let stroke = crate::adapters::ui::chrome::sidebar::full::separator_stroke(&th);
    let lines: Vec<f32> = output
        .expect("ran")
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::LineSegment { points, stroke: s }
                if *s == stroke && points[0].x == points[1].x =>
            {
                Some(points[0].x)
            }
            _ => None,
        })
        .collect();
    for side in [BaySide::Left, BaySide::Right] {
        let x = crate::adapters::ui::chrome::sidebar::full::separator_x(
            screen,
            &state.bay_layout,
            side,
            1.0,
            &th,
        )
        .expect("shown");
        assert!(lines.contains(&x), "{side:?} {x} {lines:?}");
    }

    // 다시 여는 탭 높이: 사이드바마다 그 원천의 위 끝.
    let titlebar = top.to_logical(1.0).value();
    let (head, item) = (
        left_seen[1].expect("head"),
        right_seen[1].expect("collapse item"),
    );
    assert_eq!(
        state.sidebar_collapse_source,
        [
            Some(CollapseSource::Header),
            Some(CollapseSource::Item { n: 2, index: 1 })
        ]
    );
    assert_eq!(
        state.sidebar_reopen_along,
        [Some(head.top() - titlebar), Some(item.top() - titlebar)]
    );

    // 오른쪽 Collapse 항목은 오른쪽만 접는다.
    let at = item.center();
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [
        vec![egui::Event::PointerMoved(at)],
        vec![press(true)],
        vec![press(false)],
    ] {
        frame(&ctx, &mut state, &engine.read(), events, |_, _| ());
    }
    assert_eq!(state.sidebar_visible, [true, false]);
    state.settle_bay_layout(engine.read().settings);
    assert!(state.bay_layout.is_shown(BaySide::Left));
    assert!(!state.bay_layout.is_shown(BaySide::Right));
}

/// 다시 여는 탭 높이는 접기 버튼의 클립 전 위 끝이다. 바를 스크롤해 버튼 윗부분만 가려진 패스는 가려진 경계가 아니라
/// 버튼 위 끝을 적고, 완전히 가려진 패스는 기록을 바꾸지 않아 같은 원천의 마지막 값이 남는다.
#[test]
fn the_reopen_height_keeps_the_collapse_button_top_while_it_scrolls_away() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    {
        // 도구 모음 1(Collapse 하나)을 맨 위에 두고 긴 로고로 바를 스크롤하게 한다.
        let bars = &mut engine.runtime.settings.bars;
        bars.left.widgets = vec![
            BarWidgetSettings::toolbar(1, crate::settings::WidgetLength::Px(92)),
            BarWidgetSettings::new(
                crate::settings::WidgetKind::Logo,
                crate::settings::WidgetLength::Px(1500),
            ),
            BarWidgetSettings::new(
                crate::settings::WidgetKind::Workspaces,
                crate::settings::WidgetLength::Px(40),
            ),
        ];
        bars.toolbars
            .insert("1".to_string(), vec!["collapse".to_string()]);
    }
    let ctx = tasty_egui_theme::new_context();
    let titlebar = crate::adapters::ui::titlebar::top_inset(1.0).value();
    let read = |ctx: &egui::Context, _: &EngineRead<'_>| {
        (
            SidebarAnchor::Collapse.rect(ctx),
            SidebarAnchor::Collapse.unclipped_rect_in(ctx, SidebarScope::MAIN),
        )
    };
    let over_logo = egui::pos2(100.0, 400.0);
    let wheel = || {
        vec![
            egui::Event::PointerMoved(over_logo),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -3.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            },
        ]
    };
    let mut partly = false;
    let mut hidden_from = None;
    for _ in 0..400 {
        let ((clipped, full), _) = frame(&ctx, &mut state, &engine.read(), wheel(), read);
        match (clipped, full) {
            (Some(clipped), Some(full)) => {
                assert_eq!(state.sidebar_reopen_along[0], Some(full.top() - titlebar));
                partly |= clipped.top() > full.top() + 0.5;
            }
            (None, None) => {
                let last = *hidden_from.get_or_insert(state.sidebar_reopen_along[0]);
                assert_eq!(state.sidebar_reopen_along[0], last);
            }
            other => panic!("{other:?}"),
        }
        if partly && hidden_from.is_some() {
            break;
        }
    }
    assert!(partly, "a pass clipped only the top of the button");
    let last = hidden_from.expect("the button scrolled out of sight");
    assert!(last.is_some_and(|along| along < 0.0), "{last:?}");
    assert_eq!(
        state.sidebar_collapse_source[0],
        Some(CollapseSource::Item { n: 1, index: 0 })
    );
}

/// 같은 사이드바에 Tools가 둘이고 앞의 것이 스크롤로 완전히 가려지면, 튜토리얼은 그 변을 건너뛰지 않고 보이는 뒤의
/// Tools를 가리킨다. 앞의 것이 보이는 동안은 앞의 것이다.
#[test]
fn the_tutorial_finds_the_visible_tools_in_list_order() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    {
        // 도구 모음 1·2(Tools 하나씩)를 긴 로고 앞뒤에 둔다.
        let bars = &mut engine.runtime.settings.bars;
        bars.left.widgets = vec![
            BarWidgetSettings::toolbar(1, crate::settings::WidgetLength::Px(92)),
            BarWidgetSettings::new(
                crate::settings::WidgetKind::Logo,
                crate::settings::WidgetLength::Px(1500),
            ),
            BarWidgetSettings::new(
                crate::settings::WidgetKind::Workspaces,
                crate::settings::WidgetLength::Px(40),
            ),
            BarWidgetSettings::toolbar(2, crate::settings::WidgetLength::Px(92)),
        ];
        bars.toolbars
            .insert("1".to_string(), vec!["tools".to_string()]);
        bars.toolbars
            .insert("2".to_string(), vec!["tools".to_string()]);
        bars.next_toolbar = 3;
    }
    let ctx = tasty_egui_theme::new_context();
    let read = |ctx: &egui::Context, engine: &EngineRead<'_>| {
        tutorial_anchor(ctx, engine.settings, SidebarAnchor::Tools)
    };
    frame(&ctx, &mut state, &engine.read(), vec![], read);
    let (first, _) = frame(&ctx, &mut state, &engine.read(), vec![], read);
    let first = first.expect("the first Tools shows before any scroll");
    let over_logo = egui::pos2(100.0, 400.0);
    frame(
        &ctx,
        &mut state,
        &engine.read(),
        vec![
            egui::Event::PointerMoved(over_logo),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -100_000.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            },
        ],
        read,
    );
    let mut last = None;
    for _ in 0..30 {
        last = frame(&ctx, &mut state, &engine.read(), vec![], read).0;
    }
    let second = last.expect("the second Tools stands in for the scrolled-away first");
    assert!(
        second.top() > first.bottom(),
        "the anchor is the later Tools: {first:?} {second:?}"
    );
}
