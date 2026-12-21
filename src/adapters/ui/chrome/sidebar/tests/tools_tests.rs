//! 바에서 연 도구 메뉴의 자리: 연 항목 쪽, room 안, 매 프레임 다시 놓기, 연 바가 사라지면 닫기.

use super::*;
use crate::runtime::engine::engine_read::EngineRead;
use crate::state::tests::test_state;

fn bars(side: &str) -> crate::settings::BarsSettings {
    crate::adapters::ui::chrome::bars::sidebar_on(side)
}

/// 기본 사이드바 목록에서 도구 모음의 자리.
const SIDEBAR_TOOLBAR: usize = 3;

fn side_of(name: &str) -> BaySide {
    if name == "right" {
        BaySide::Right
    } else {
        BaySide::Left
    }
}

/// 한 패스: 사이드바를 그리고, 도구 메뉴를 이번 항목 자리로 놓는다. 그 패스의 Tools 항목 사각형을 돌려준다.
fn pass(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    side: &str,
    screen: egui::Vec2,
) -> Option<egui::Rect> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        ..Default::default()
    };
    let mut tools = None;
    ctx.run_pass(raw, |ctx| {
        if crate::adapters::ui::chrome::bay::sidebar_shown(&state.bay_layout, side_of(side)) {
            // 이유: 이 시험은 그린 자리만 읽는다.
            let _ = crate::adapters::ui::chrome::sidebar::draw_full_sidebar(
                ctx,
                state,
                engine,
                side_of(side),
                1.0,
                0,
            );
        }
        tools = tasty_sidebar::SidebarAnchor::Tools.rect_in(
            ctx,
            crate::adapters::ui::chrome::bars::bar_scope(side_of(side)),
        );
        follow_tools_anchor(ctx, state, engine.settings);
    })
    .textures_delta
    .clear();
    tools
}

/// 사이드바에서 메뉴를 연 상태로 만든다.
fn open(ctx: &egui::Context, state: &mut MainViewState, button: egui::Rect, side: &str) {
    let list = crate::adapters::ui::chrome::bars::widget_list(
        &crate::adapters::ui::chrome::bay::with_bars(&bars(side)),
        side_of(side),
    );
    // 이 도우미는 이미 연 메뉴의 자리만 본다. 실제 누름 경로는 `a_real_press_*` 시험이 본다.
    open_tools_menu(ctx, state, button, side_of(side), SIDEBAR_TOOLBAR, list);
    take_open(state);
}

/// 열기 요청을 본체가 Intent를 처리할 때와 같은 관리자 함수로 반영한다.
fn take_open(state: &mut MainViewState) {
    for intent in state.take_pending_intents() {
        if let crate::intent::Intent::Ui(crate::intent::UiIntent::OpenPopup(request)) = intent.body
        {
            state.popups.open_request(&request, true);
        }
    }
    assert!(state.popups.is_open(TOOLS_MENU));
}

fn menu(state: &mut MainViewState) -> egui::Rect {
    let popup = state
        .popups
        .entries_of_mut(TOOLS_MENU)
        .next()
        .expect("open");
    egui::Rect::from_min_size(popup.pos, popup.size)
}

fn border() -> f32 {
    crate::theme::theme().border_width.value()
}

fn add_plugin_items(state: &mut MainViewState, count: usize) {
    let items = (0..count)
        .map(|i| {
            crate::adapters::ui::menus::tools_menu::command_item(
                "com.example.tools",
                &format!("item{i}"),
                crate::plugin::manifest::ToolAction::OpenSurface {
                    surface_kind: "explorer".into(),
                },
            )
        })
        .collect();
    state.tool_registry.set_plugin_items(items);
}

/// 왼쪽 사이드바는 항목 왼쪽 끝, 오른쪽 사이드바는 항목 오른쪽 끝에 맞춰 항목 위에 연다. 맞춤과 간격은 테두리를
/// 포함한 바깥 사각형으로 잰다. 연 항목만 열린 모양이다.
#[test]
fn the_menu_opens_above_its_item_lined_up_on_the_bar_side() {
    let screen = egui::vec2(1280.0, 800.0);
    for side in ["left", "right"] {
        let (mut state, mut session) = test_state();
        let engine = session.borrow_mut();
        engine.runtime.settings.bars = bars(side);
        let ctx = tasty_egui_theme::new_context();
        state.bay_layout = crate::adapters::ui::chrome::bay::main_layout(
            true,
            &crate::adapters::ui::chrome::bay::with_bars(&bars(side)),
        );
        let button = pass(&ctx, &mut state, &engine.read(), side, screen).expect("painted");
        open(&ctx, &mut state, button, side);
        assert_eq!(opened_from(&state, side_of(side)), Some(SIDEBAR_TOOLBAR));
        let other = if side == "left" {
            BaySide::Right
        } else {
            BaySide::Left
        };
        assert_eq!(opened_from(&state, other), None);
        pass(&ctx, &mut state, &engine.read(), side, screen);
        let outer = menu(&mut state).expand(border());
        assert_eq!(outer.bottom(), button.top(), "{side}");
        match side {
            "right" => assert_eq!(outer.right(), button.right()),
            _ => assert_eq!(outer.left(), button.left()),
        }
    }
}

/// 연 뒤 플러그인 항목이 늘어도 위로 연 메뉴의 아래 끝은 항목 위 끝에 붙어 있고 타이틀바와 겹치지 않는다. 창을
/// 낮추면 메뉴는 room 높이로 줄고 room 안에 남는다.
#[test]
fn the_menu_follows_its_item_as_it_grows_and_the_window_shrinks() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    state.bay_layout = crate::adapters::ui::chrome::bay::main_layout(
        true,
        &crate::adapters::ui::chrome::bay::with_bars(&bars("left")),
    );
    let screen = egui::vec2(1280.0, 800.0);
    let button = pass(&ctx, &mut state, &engine.read(), "left", screen).expect("painted");
    open(&ctx, &mut state, button, "left");
    pass(&ctx, &mut state, &engine.read(), "left", screen);
    let before = menu(&mut state);

    add_plugin_items(&mut state, 4);
    pass(&ctx, &mut state, &engine.read(), "left", screen);
    let grown = menu(&mut state);
    assert!(grown.height() > before.height(), "{before:?} {grown:?}");
    assert_eq!(grown.expand(border()).bottom(), button.top());
    let titlebar = crate::theme::theme().titlebar_height.value();
    assert!(grown.expand(border()).top() >= titlebar, "{grown:?}");

    add_plugin_items(&mut state, 40);
    let low = egui::vec2(640.0, 480.0);
    let button = pass(&ctx, &mut state, &engine.read(), "left", low).expect("painted");
    pass(&ctx, &mut state, &engine.read(), "left", low);
    let outer = menu(&mut state).expand(border());
    let room = egui::Rect::from_min_max(egui::pos2(0.0, titlebar), low.to_pos2());
    assert!(room.contains_rect(outer), "{outer:?} {room:?}");
    assert_eq!(outer.height(), room.height());
    assert!(button.bottom() <= low.y);
}

/// 메뉴를 연 사이드바를 숨기거나 다른 변으로 옮기면 메뉴가 닫힌다.
#[test]
fn hiding_the_bar_that_opened_the_menu_closes_it() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    let screen = egui::vec2(1280.0, 800.0);
    state.bay_layout = crate::adapters::ui::chrome::bay::main_layout(
        true,
        &crate::adapters::ui::chrome::bay::with_bars(&bars("left")),
    );
    let button = pass(&ctx, &mut state, &engine.read(), "left", screen).expect("painted");
    open(&ctx, &mut state, button, "left");
    state.bay_layout = crate::adapters::ui::chrome::bay::main_layout(
        false,
        &crate::adapters::ui::chrome::bay::with_bars(&bars("left")),
    );
    pass(&ctx, &mut state, &engine.read(), "left", screen);
    assert!(!state.popups.is_open(TOOLS_MENU));
    assert!(state.tools_menu_anchor.is_none());

    state.bay_layout = crate::adapters::ui::chrome::bay::main_layout(
        true,
        &crate::adapters::ui::chrome::bay::with_bars(&bars("left")),
    );
    let button = pass(&ctx, &mut state, &engine.read(), "left", screen).expect("painted");
    open(&ctx, &mut state, button, "left");
    state.bay_layout = crate::adapters::ui::chrome::bay::main_layout(
        true,
        &crate::adapters::ui::chrome::bay::with_bars(&bars("right")),
    );
    pass(&ctx, &mut state, &engine.read(), "right", screen);
    assert!(!state.popups.is_open(TOOLS_MENU));
}

/// 한 패스: 배치를 설정에서 정하고 상·하 바를 그린 뒤 도구 메뉴를 이번 항목 자리로 놓는다. `bar`의 `widget`번째
/// 도구 모음이 그린 Tools 항목 사각형을 돌려준다.
fn bar_pass(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    side: BaySide,
    widget: usize,
    screen: egui::Vec2,
) -> Option<egui::Rect> {
    bar_pass_with(ctx, state, engine, side, widget, screen, Vec::new())
}

/// [`bar_pass`]에 입력 이벤트를 싣는다.
fn bar_pass_with(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    side: BaySide,
    widget: usize,
    screen: egui::Vec2,
    events: Vec<egui::Event>,
) -> Option<egui::Rect> {
    state.settle_bay_layout(engine.settings);
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        events,
        ..Default::default()
    };
    let mut tools = None;
    ctx.run_pass(raw, |ctx| {
        crate::adapters::ui::chrome::bars::draw_bars(ctx, state, engine, 1.0, 0);
        tools = tasty_sidebar::SidebarAnchor::Tools.bar_rect(
            ctx,
            tasty_sidebar::SidebarScope::MAIN,
            crate::adapters::ui::chrome::bars::bar_name(side),
            widget,
        );
        follow_tools_anchor(ctx, state, engine.settings);
    })
    .textures_delta
    .clear();
    tools
}

fn toolbar(length: Option<i64>) -> crate::settings::BarWidgetSettings {
    crate::settings::BarWidgetSettings {
        kind: "toolbar".to_string(),
        length: length.map(crate::settings::LengthSetting::Px),
        n: None,
    }
}

/// 상단바 도구 모음의 Tools는 항목 아래 끝에 메뉴 위 끝을 붙여 왼쪽 맞춤으로 열고, 하단바는 위로 연다. 같은 바에
/// 도구 모음이 둘이면 연 그 도구 모음만 열린 모양이다.
#[test]
fn a_bar_opens_the_menu_toward_the_work_area() {
    let screen = egui::vec2(1280.0, 800.0);
    for side in [BaySide::Top, BaySide::Bottom] {
        let (mut state, mut session) = test_state();
        let engine = session.borrow_mut();
        let bars = &mut engine.runtime.settings.bars;
        let band = if side == BaySide::Top {
            &mut bars.top
        } else {
            &mut bars.bottom
        };
        band.on = true;
        band.widgets = vec![toolbar(None), toolbar(None)];
        crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
        let ctx = tasty_egui_theme::new_context();
        let button = bar_pass(&ctx, &mut state, &engine.read(), side, 1, screen).expect("painted");
        let list = crate::adapters::ui::chrome::bars::widget_list(engine.read().settings, side);
        open_tools_menu(&ctx, &mut state, button, side, 1, list);
        take_open(&mut state);
        assert_eq!(opened_from(&state, side), Some(1));
        assert_eq!(opened_from(&state, BaySide::Left), None);
        bar_pass(&ctx, &mut state, &engine.read(), side, 1, screen);
        let outer = menu(&mut state).expand(border());
        assert_eq!(outer.left(), button.left(), "{side:?}");
        match side {
            BaySide::Top => assert_eq!(outer.top(), button.bottom()),
            _ => assert_eq!(outer.bottom(), button.top()),
        }
    }
}

/// 메뉴를 연 바의 유효 위젯 목록이 바뀌거나 그 바를 접으면 메뉴가 닫힌다. 목록이 같으면 열린 채 따라간다.
#[test]
fn changing_or_collapsing_the_bar_that_opened_the_menu_closes_it() {
    let screen = egui::vec2(1280.0, 800.0);
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.top.widgets = vec![toolbar(None), toolbar(None)];
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    let ctx = tasty_egui_theme::new_context();
    let button =
        bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 1, screen).expect("painted");
    let list = crate::adapters::ui::chrome::bars::widget_list(engine.read().settings, BaySide::Top);
    open_tools_menu(&ctx, &mut state, button, BaySide::Top, 1, list);
    take_open(&mut state);
    bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 1, screen);
    assert!(state.popups.is_open(TOOLS_MENU));

    // 앞 도구 모음을 지우면 위치 1이 다른 위젯을 가리킬 수 있으므로 닫는다.
    engine.runtime.settings.bars.top.widgets = vec![toolbar(None)];
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 0, screen);
    assert!(!state.popups.is_open(TOOLS_MENU));
    assert!(state.tools_menu_anchor.is_none());

    engine.runtime.settings.bars.top.widgets = vec![toolbar(None), toolbar(None)];
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    let button =
        bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 1, screen).expect("painted");
    let list = crate::adapters::ui::chrome::bars::widget_list(engine.read().settings, BaySide::Top);
    open_tools_menu(&ctx, &mut state, button, BaySide::Top, 1, list);
    take_open(&mut state);
    bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 1, screen);
    assert!(state.popups.is_open(TOOLS_MENU));
    state.top_bar_visible = false;
    bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 1, screen);
    assert!(!state.popups.is_open(TOOLS_MENU));
}

/// 실제 누름: 상단바 Tools를 누른 패스에 열기 요청이 큐에 들고, 같은 패스의 다시 놓기는 아직 닫힌 메뉴를 보고도
/// 출처를 지우지 않는다. Intent를 반영한 다음 패스에 메뉴는 그 도구 모음에 붙어 열린 모양이고, 그 바를 접으면 닫힌다.
#[test]
fn a_real_press_on_a_bar_tools_item_keeps_its_anchor_until_the_menu_opens() {
    let screen = egui::vec2(1280.0, 800.0);
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.top.widgets = vec![toolbar(None)];
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    let ctx = tasty_egui_theme::new_context();
    let mut button = None;
    for _ in 0..2 {
        button = bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 0, screen);
    }
    let button = button.expect("painted");
    let at = button.center();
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
        bar_pass_with(
            &ctx,
            &mut state,
            &engine.read(),
            BaySide::Top,
            0,
            screen,
            events,
        );
    }
    assert!(!state.popups.is_open(TOOLS_MENU));
    assert!(
        state.tools_menu_anchor.is_some(),
        "the press pass keeps the anchor"
    );
    take_open(&mut state);
    bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 0, screen);
    assert_eq!(opened_from(&state, BaySide::Top), Some(0));
    assert_eq!(
        state
            .tools_menu_anchor
            .as_ref()
            .and_then(|a| a.requested_pass),
        None
    );
    let outer = menu(&mut state).expand(border());
    assert_eq!(outer.top(), button.bottom());
    assert_eq!(outer.left(), button.left());

    state.top_bar_visible = false;
    bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 0, screen);
    assert!(!state.popups.is_open(TOOLS_MENU));
}

/// 길이가 다른 같은 종류의 도구 모음 둘의 순서를 바꾸면 연 위치가 다른 인스턴스를 가리키므로 메뉴를 닫는다. 길이는
/// `f32`로 구분되지 않는 큰 정수도 다르게 본다.
#[test]
fn swapping_two_toolbars_of_different_lengths_closes_the_menu() {
    let screen = egui::vec2(1280.0, 800.0);
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.top.widgets = vec![toolbar(Some(180)), toolbar(Some(272))];
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    let ctx = tasty_egui_theme::new_context();
    let button =
        bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 1, screen).expect("painted");
    let list = crate::adapters::ui::chrome::bars::widget_list(engine.read().settings, BaySide::Top);
    open_tools_menu(&ctx, &mut state, button, BaySide::Top, 1, list);
    take_open(&mut state);
    bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 1, screen);
    assert!(state.popups.is_open(TOOLS_MENU));

    engine.runtime.settings.bars.top.widgets = vec![toolbar(Some(272)), toolbar(Some(180))];
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 1, screen);
    assert!(!state.popups.is_open(TOOLS_MENU));

    // 종류·길이·번호가 같아도 그 도구 모음의 항목이 바뀌면 다른 목록이다(연 Tools를 옮기거나 지움).
    let mut settings =
        crate::adapters::ui::chrome::bay::with_bars(&engine.read().settings.bars.clone());
    let before = crate::adapters::ui::chrome::bars::widget_list(&settings, BaySide::Top);
    let n = before[1].n.expect("numbered").to_string();
    settings.bars.toolbars.get_mut(&n).expect("items").reverse();
    assert_ne!(
        crate::adapters::ui::chrome::bars::widget_list(&settings, BaySide::Top),
        before
    );
}

/// 창을 줄여 메뉴를 연 Tools 항목이 다 잘린 패스에도 메뉴는 room(타이틀바 아래 창) 안에 남는다.
#[test]
fn the_menu_stays_in_the_room_when_its_item_is_clipped_away() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    engine.runtime.settings.bars.top.on = true;
    engine.runtime.settings.bars.top.widgets = vec![
        crate::settings::BarWidgetSettings {
            kind: "logo".to_string(),
            length: None,
            n: None,
        },
        toolbar(None),
    ];
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    let ctx = tasty_egui_theme::new_context();
    let wide = egui::vec2(1280.0, 800.0);
    let button =
        bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 1, wide).expect("painted");
    let list = crate::adapters::ui::chrome::bars::widget_list(engine.read().settings, BaySide::Top);
    open_tools_menu(&ctx, &mut state, button, BaySide::Top, 1, list);
    take_open(&mut state);
    bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 1, wide);

    // 사이드바(212) 오른쪽에서 시작하는 상단바에 로고(100)가 먼저 서므로, 폭 300 창에서는 도구 모음이 보이지 않는다.
    // 항목이 많아 메뉴 필요 높이가 room(타이틀바 아래)보다 크다. 창 전체를 경계로 쓰면 메뉴가 타이틀바를 덮는다.
    add_plugin_items(&mut state, 40);
    let narrow = egui::vec2(300.0, 400.0);
    let clipped = bar_pass(&ctx, &mut state, &engine.read(), BaySide::Top, 1, narrow);
    assert!(clipped.is_none(), "{clipped:?}");
    assert!(state.popups.is_open(TOOLS_MENU));
    let outer = menu(&mut state).expand(border());
    let titlebar = crate::theme::theme().titlebar_height.value();
    let room = egui::Rect::from_min_max(egui::pos2(0.0, titlebar), narrow.to_pos2());
    let payload = crate::adapters::ui::menus::tools_menu::measure_on_open(&ctx, &state);
    let needed = crate::adapters::ui::menus::tools_menu::tools_menu_size(&state, &payload).y
        + 2.0 * border();
    assert!(needed > room.height(), "{needed} {room:?}");
    assert!(room.contains_rect(outer), "{outer:?} {room:?}");
    assert_eq!(outer.top(), room.top());
    assert_eq!(outer.height(), room.height());
}

/// 팝업 층만 그리는 한 패스(실제 팝업 누름 경로). `events`를 그 패스 입력으로 싣는다.
fn popup_pass(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    screen: egui::Vec2,
    events: Vec<egui::Event>,
) {
    let terminal = crate::adapters::ui::chrome::bay::work_area(
        tasty_type_geometry::length::PhysicalPx(screen.x),
        tasty_type_geometry::length::PhysicalPx(screen.y),
        &state.bay_layout,
        crate::adapters::ui::titlebar::top_inset(1.0),
        crate::adapters::ui::chrome::status_bar::status_bar_bottom_inset(1.0),
        1.0,
    );
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        events,
        ..Default::default()
    };
    // 창의 패스처럼 누름 기록은 패스마다 새로 잡는다.
    state.press_snapshot = None;
    ctx.run_pass(raw, |ctx| {
        crate::adapters::ui::draw_popups(ctx, state, engine, &[], terminal, 1.0);
    })
    .textures_delta
    .clear();
}

/// 실제 누름: 포인터 이동, 누름, 뗌을 패스마다 하나씩 보낸 뒤 한 패스를 더 그린다.
fn click(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    screen: egui::Vec2,
    pos: egui::Pos2,
) -> Vec<bool> {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    [
        vec![egui::Event::PointerMoved(pos)],
        vec![button(true)],
        vec![button(false)],
        Vec::new(),
    ]
    .into_iter()
    .map(|events| {
        popup_pass(ctx, state, engine, screen, events);
        state.popups.is_open(TOOLS_MENU)
    })
    .collect()
}

/// 메뉴의 입력 상자는 본문 바깥에 그린 테두리까지다. 실제 팝업 누름 경로에서 테두리 위 누름은 메뉴 안이라 메뉴가
/// 열린 채 남고, 테두리 바깥 누름은 메뉴 밖 누름이라 메뉴가 닫힌다.
#[test]
fn the_menu_takes_presses_on_its_border() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    state.bay_layout = crate::adapters::ui::chrome::bay::main_layout(
        true,
        &crate::adapters::ui::chrome::bay::with_bars(&bars("left")),
    );
    let screen = egui::vec2(1280.0, 800.0);
    let button = pass(&ctx, &mut state, &engine.read(), "left", screen).expect("painted");
    open(&ctx, &mut state, button, "left");
    pass(&ctx, &mut state, &engine.read(), "left", screen);
    popup_pass(&ctx, &mut state, &engine.read(), screen, Vec::new());
    let inner = menu(&mut state);
    let on_border = egui::pos2(inner.left() - border() / 2.0, inner.center().y);
    let outside = egui::pos2(inner.left() - border() - 1.0, inner.center().y);

    assert!(state.popups.is_open(TOOLS_MENU));
    // egui는 위젯을 `interact_radius`만큼 넓혀 누름을 잡는다. 테두리 옆 항목 행이 이 누름을 가져가 실행하지 않게 끈다.
    ctx.global_style_mut(|s| s.interaction.interact_radius = 0.0);
    let steps = click(&ctx, &mut state, &engine.read(), screen, on_border);
    assert_eq!(steps, [true; 4], "a press on the border is inside");

    click(&ctx, &mut state, &engine.read(), screen, outside);
    assert!(
        !state.popups.is_open(TOOLS_MENU),
        "a press past the border is outside"
    );
}

/// 같은 사이드바의 도구 모음 둘(각각 Tools): 뒤 도구 모음의 Tools를 실제로 누르면 그 위젯 자리에서 메뉴가 열리고
/// 그 위젯만 연 쪽이다. 두 도구 모음을 서로 바꾸면 위치 키가 다른 인스턴스를 가리키므로 메뉴가 닫힌다.
#[test]
fn two_toolbars_in_one_sidebar_keep_their_own_tools_menu() {
    let screen = egui::vec2(1280.0, 800.0);
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    {
        let bars = &mut engine.runtime.settings.bars;
        bars.left
            .widgets
            .push(crate::settings::BarWidgetSettings::toolbar(
                2,
                crate::settings::WidgetLength::Px(92),
            ));
        bars.toolbars.insert(
            "2".to_string(),
            ["tools", "plugins", "settings"]
                .map(str::to_string)
                .to_vec(),
        );
        bars.next_toolbar = 3;
    }
    let ctx = tasty_egui_theme::new_context();
    let run = |state: &mut MainViewState, engine: &EngineRead<'_>, events: Vec<egui::Event>| {
        state.settle_bay_layout(engine.settings);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
            events,
            ..Default::default()
        };
        let mut seen = None;
        ctx.run_pass(raw, |ctx| {
            crate::adapters::ui::draw_ui(ctx, state, engine, 1.0, 0);
            seen = Some([3, 4].map(|widget| {
                tasty_sidebar::SidebarAnchor::Tools.bar_rect(
                    ctx,
                    tasty_sidebar::SidebarScope::MAIN,
                    "left",
                    widget,
                )
            }));
            follow_tools_anchor(ctx, state, engine.settings);
        })
        .textures_delta
        .clear();
        seen.expect("ran")
    };
    run(&mut state, &engine.read(), Vec::new());
    let tools = run(&mut state, &engine.read(), Vec::new());
    assert!(tools[0].is_some(), "{tools:?}");
    let at = tools[1].expect("the second toolbar's tools").center();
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
        run(&mut state, &engine.read(), events);
    }
    take_open(&mut state);
    run(&mut state, &engine.read(), Vec::new());
    assert!(state.popups.is_open(TOOLS_MENU));
    assert_eq!(opened_from(&state, BaySide::Left), Some(4));

    engine.runtime.settings.bars.left.widgets.swap(3, 4);
    run(&mut state, &engine.read(), Vec::new());
    assert!(!state.popups.is_open(TOOLS_MENU));
}
