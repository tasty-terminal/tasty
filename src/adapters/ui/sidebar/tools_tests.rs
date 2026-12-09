//! 바에서 연 도구 메뉴의 자리: 연 항목 쪽, room 안, 매 프레임 다시 놓기, 연 바가 사라지면 닫기.

use super::*;
use crate::runtime::engine_read::EngineRead;
use crate::state::tests::test_state;

fn bars(side: &str) -> crate::settings::BarsSettings {
    crate::settings::BarsSettings {
        sidebar: side.to_string(),
        ..Default::default()
    }
}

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
    drop(ctx.run(raw, |ctx| {
        if crate::adapters::ui::bay::sidebar_shown(&state.bay_layout) {
            // 이유: 이 시험은 그린 자리만 읽는다.
            let _ = crate::adapters::ui::sidebar::draw_full_sidebar(
                ctx,
                state,
                engine,
                side_of(side),
                1.0,
                0,
            );
        }
        tools = tasty_sidebar::SidebarAnchor::Tools.rect(ctx);
        follow_tools_anchor(ctx, state);
    }));
    tools
}

/// 메뉴를 연 상태로 만든다. 열기 요청은 본체가 Intent를 처리할 때와 같은 관리자 함수로 반영한다.
fn open(ctx: &egui::Context, state: &mut MainViewState, button: egui::Rect, side: &str) {
    open_tools_menu(ctx, state, button, side_of(side));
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
            crate::adapters::ui::tools_menu::command_item(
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
        let ctx = egui::Context::default();
        state.bay_layout = crate::adapters::ui::bay::main_layout(
            true,
            &crate::adapters::ui::bay::with_bars(&bars(side)),
        );
        let button = pass(&ctx, &mut state, &engine.read(), side, screen).expect("painted");
        open(&ctx, &mut state, button, side);
        assert!(opened_from(&state, side_of(side)));
        let other = if side == "left" {
            BaySide::Right
        } else {
            BaySide::Left
        };
        assert!(!opened_from(&state, other));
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
    let ctx = egui::Context::default();
    state.bay_layout = crate::adapters::ui::bay::main_layout(
        true,
        &crate::adapters::ui::bay::with_bars(&bars("left")),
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
    let ctx = egui::Context::default();
    let screen = egui::vec2(1280.0, 800.0);
    state.bay_layout = crate::adapters::ui::bay::main_layout(
        true,
        &crate::adapters::ui::bay::with_bars(&bars("left")),
    );
    let button = pass(&ctx, &mut state, &engine.read(), "left", screen).expect("painted");
    open(&ctx, &mut state, button, "left");
    state.bay_layout = crate::adapters::ui::bay::main_layout(
        false,
        &crate::adapters::ui::bay::with_bars(&bars("left")),
    );
    pass(&ctx, &mut state, &engine.read(), "left", screen);
    assert!(!state.popups.is_open(TOOLS_MENU));
    assert!(state.tools_menu_anchor.is_none());

    state.bay_layout = crate::adapters::ui::bay::main_layout(
        true,
        &crate::adapters::ui::bay::with_bars(&bars("left")),
    );
    let button = pass(&ctx, &mut state, &engine.read(), "left", screen).expect("painted");
    open(&ctx, &mut state, button, "left");
    state.bay_layout = crate::adapters::ui::bay::main_layout(
        true,
        &crate::adapters::ui::bay::with_bars(&bars("right")),
    );
    pass(&ctx, &mut state, &engine.read(), "right", screen);
    assert!(!state.popups.is_open(TOOLS_MENU));
}
