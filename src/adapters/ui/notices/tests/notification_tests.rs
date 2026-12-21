//! 단축키·명령으로 연 알림 팝업의 자리: 요약이 보이면 요약을 누른 자리, 보이지 않으면 작업 영역 왼쪽 아래 상태바 위.
//! 자리는 팝업이 열린 첫 패스의 배치로 정하고, 매 프레임 테두리를 포함한 바깥 사각형을 room(타이틀바 아래 창) 안에
//! 둔다.

use tasty_bay_layout::BaySide;

use crate::runtime::engine::engine_access::EngineMut;
use crate::runtime::engine::engine_read::EngineRead;
use crate::settings::BarWidgetSettings;
use crate::state::MainViewState;
use crate::state::tests::test_state;

const SCREEN: egui::Vec2 = egui::vec2(1280.0, 800.0);
const ID: &str = "notifications";

fn widget(kind: &str) -> BarWidgetSettings {
    BarWidgetSettings {
        kind: kind.to_string(),
        length: None,
        n: None,
    }
}

fn border() -> f32 {
    crate::theme::theme().border_width.value()
}

/// 창 한 패스: 배치를 정하고 창 UI, 상태바, 팝업 층을 그린다(앱의 그리기 순서). `screen`은 egui 논리 크기다.
fn pass_in(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    screen: egui::Vec2,
    ppp: f32,
) {
    state.settle_bay_layout(engine.settings);
    let terminal = crate::adapters::ui::chrome::bay::work_area(
        tasty_type_geometry::length::LogicalPx(screen.x).to_physical(ppp),
        tasty_type_geometry::length::LogicalPx(screen.y).to_physical(ppp),
        &state.bay_layout,
        crate::adapters::ui::titlebar::top_inset(ppp),
        crate::adapters::ui::chrome::status_bar::status_bar_bottom_inset(ppp),
        ppp,
    );
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        ..Default::default()
    };
    ctx.run_pass(raw, |ctx| {
        crate::adapters::ui::draw_ui(ctx, state, engine, ppp, 0);
        crate::adapters::ui::draw_status_bar(ctx, state, engine, terminal, ppp);
        crate::adapters::ui::draw_popups(ctx, state, engine, &[], terminal, ppp);
    })
    .textures_delta
    .clear();
}

fn pass(ctx: &egui::Context, state: &mut MainViewState, engine: &EngineRead<'_>) {
    pass_in(ctx, state, engine, SCREEN, 1.0);
}

/// 단축키로 알림 팝업을 토글하고 그 요청을 적용한다. 요청은 자리를 싣지 않고 포커스를 주지 않는다.
fn press_shortcut(state: &mut MainViewState, engine: &mut EngineMut<'_>) {
    use crate::intent::{Intent, PopupPlacement, UiIntent};
    crate::adapters::ui::notices::notification::toggle_from_shortcut(state, "toggle_notifications");
    let intents = state.take_pending_intents();
    assert_eq!(intents.len(), 1);
    let Intent::Ui(UiIntent::TogglePopup(request)) = &intents[0].body else {
        panic!("a popup toggle");
    };
    assert_eq!(request.id, ID);
    assert!(!request.focus, "the shortcut keeps the focus where it was");
    assert!(
        !matches!(request.placement, PopupPlacement::AtPoint(_)),
        "the first pass that shows the popup places it"
    );
    for intent in &intents {
        crate::intent::popup::handle(state, engine, intent);
    }
}

/// 열린 알림 팝업의 본문 사각형.
fn popup(state: &MainViewState) -> egui::Rect {
    state
        .popups
        .instances_of(ID)
        .next()
        .expect("the notifications popup is open")
        .popup_rect()
}

/// 두 패스로 배치를 정한 뒤 단축키를 눌러 다음 패스에 연 팝업의 본문 왼쪽 위.
fn shortcut_pass(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &mut EngineMut<'_>,
) -> egui::Pos2 {
    if state.popups.is_open(ID) {
        state.popups.close(ID);
    }
    for _ in 0..2 {
        pass(ctx, state, &engine.read());
    }
    press_shortcut(state, engine);
    pass(ctx, state, &engine.read());
    assert!(!state.notifications_place_pending);
    popup(state).min
}

/// 요약이 보이지 않을 때 단축키가 여는 본문 왼쪽 위. 크기 토큰은 테두리를 포함한 바깥 크기다. 바깥 사각형이 작업 영역 왼쪽 끝에서
/// `spacing_xs`, 아래 변이 상태바 위 끝에서 `spacing_xs` 위.
fn above_status_bar(state: &MainViewState) -> egui::Pos2 {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
    let top = crate::adapters::ui::titlebar::top_inset(1.0);
    let work = crate::adapters::ui::chrome::bay::reopen_area(screen, &state.bay_layout, top, 1.0);
    let th = crate::theme::theme();
    let gap = th.spacing_xs.value();
    let b = th.border_width.value();
    egui::pos2(
        work.left() + gap + b,
        work.bottom()
            - th.status_bar_height.value()
            - gap
            - th.notifications_popup_height().value()
            + b,
    )
}

/// 그 변의 Bay 사각형.
fn side_rect(state: &MainViewState, side: BaySide) -> egui::Rect {
    crate::adapters::ui::chrome::bay::bay_rect(
        egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN),
        &state.bay_layout,
        side,
        crate::adapters::ui::titlebar::top_inset(1.0),
        1.0,
    )
    .expect("shown")
}

/// 사이드바에 요약이 보이면 단축키는 요약을 누른 자리에 알림 팝업을 연다.
#[test]
fn the_notifications_shortcut_opens_by_a_sidebar_summary() {
    let (mut state, mut session) = test_state();
    let mut engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    let at = shortcut_pass(&ctx, &mut state, &mut engine);
    let (summary, side) = state
        .notifications_summary
        .expect("the sidebar drew the summary");
    assert_eq!(side, BaySide::Left);
    assert!(side_rect(&state, BaySide::Left).contains_rect(summary));
    assert_eq!(at, super::summary_popup_pos(summary, side));
    assert_ne!(at, above_status_bar(&state));
}

/// 요약이 상단바·하단바에 보이면 단축키는 그 바의 요약을 누른 자리(상단바는 요약 아래, 하단바는 요약 위, 바깥
/// 왼쪽을 요약에 맞춤)에 연다.
#[test]
fn the_notifications_shortcut_opens_by_a_bar_summary() {
    let (mut state, mut session) = test_state();
    let mut engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    let th = crate::theme::theme();
    let gap = th.spacing_xs.value();
    let popup_h = th.notifications_popup_height().value();
    let b = border();
    for side in [BaySide::Top, BaySide::Bottom] {
        let bars = &mut engine.runtime.settings.bars;
        bars.top.on = side == BaySide::Top;
        bars.bottom.on = side == BaySide::Bottom;
        let (on, off) = match side {
            BaySide::Top => (&mut bars.top, &mut bars.bottom),
            _ => (&mut bars.bottom, &mut bars.top),
        };
        on.widgets = vec![widget("notifications")];
        off.widgets = Vec::new();
        crate::adapters::ui::chrome::bars::place_band_widgets(bars);
        let at = shortcut_pass(&ctx, &mut state, &mut engine);
        let (summary, drawn_on) = state
            .notifications_summary
            .expect("the bar drew the summary");
        assert_eq!(drawn_on, side);
        assert!(side_rect(&state, side).contains_rect(summary), "{side:?}");
        assert_eq!(at, super::summary_popup_pos(summary, side), "{side:?}");
        assert_eq!(
            at.x - b,
            summary.left(),
            "{side:?}: left-aligned with the summary"
        );
        let expected_y = match side {
            BaySide::Top => summary.bottom() + gap + b,
            _ => summary.top() - gap - popup_h + b,
        };
        assert_eq!(at.y, expected_y, "{side:?}");
    }
}

/// 요약이 어느 바에도 보이지 않으면(요약이 있는 바가 접혔거나 꺼졌거나, 사이드바를 숨겼을 때) 단축키는 작업 영역
/// 왼쪽 아래 상태바 위에 연다. 숨긴 바와 사이드바는 그대로 둔다.
#[test]
fn the_notifications_shortcut_opens_above_the_status_bar_without_a_summary() {
    let (mut state, mut session) = test_state();
    let mut engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    engine.runtime.settings.bars.bottom.on = true;
    engine.runtime.settings.bars.bottom.widgets = vec![widget("notifications")];
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);

    // 요약이 있는 하단바가 접혔다. 단축키는 바를 다시 열지 않는다.
    state.bottom_bar_visible = false;
    let at = shortcut_pass(&ctx, &mut state, &mut engine);
    assert_eq!(state.notifications_summary, None);
    assert_eq!(at, above_status_bar(&state));
    assert!(!state.bottom_bar_visible);
    assert!(!state.bay_layout.is_shown(BaySide::Bottom));

    // 요약이 있는 바를 껐다(배치는 남음).
    state.bottom_bar_visible = true;
    engine.runtime.settings.bars.bottom.on = false;
    let at = shortcut_pass(&ctx, &mut state, &mut engine);
    assert_eq!(state.notifications_summary, None);
    assert_eq!(at, above_status_bar(&state));

    // 요약이 사이드바에 있지만 사이드바를 숨겼다. 단축키는 사이드바를 꺼내지 않는다.
    engine.runtime.settings.bars.bottom.widgets = Vec::new();
    state.sidebar_visible[0] = false;
    let at = shortcut_pass(&ctx, &mut state, &mut engine);
    assert_eq!(state.notifications_summary, None);
    assert_eq!(at, above_status_bar(&state));
    assert!(!state.sidebar_visible[0]);
    assert_eq!(
        at.x,
        crate::theme::theme().spacing_xs.value() + border(),
        "the work area starts at the window edge"
    );
}

/// 요약이 보이는 하단바를 접는 키와 알림 키가 한 입력 처리에 함께 들어오면(사이에 그리기 없음), 팝업은 접힌 바의
/// 요약 옆이 아니라 다음 패스 배치의 '요약이 보이지 않음' 자리에 열린다.
#[test]
fn folding_the_bar_and_opening_notifications_in_one_batch_uses_the_next_layout() {
    let (mut state, mut session) = test_state();
    let mut engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    engine.runtime.settings.bars.bottom.on = true;
    engine.runtime.settings.bars.bottom.widgets = vec![widget("notifications")];
    crate::adapters::ui::chrome::bars::place_band_widgets(&mut engine.runtime.settings.bars);
    for _ in 0..2 {
        pass(&ctx, &mut state, &engine.read());
    }
    let (summary, side) = state
        .notifications_summary
        .expect("the bottom bar drew the summary");
    assert_eq!(side, BaySide::Bottom);

    // 한 입력 처리: 하단바 접기, 알림 열기.
    assert!(state.toggle_bar(engine.read().settings, BaySide::Bottom));
    press_shortcut(&mut state, &mut engine);
    pass(&ctx, &mut state, &engine.read());

    assert!(!state.bottom_bar_visible);
    assert_eq!(state.notifications_summary, None);
    let at = popup(&state).min;
    assert_ne!(at, super::summary_popup_pos(summary, side));
    assert_eq!(at, above_status_bar(&state));
}

/// 첫 그리기 전에 연 알림 팝업도 그 팝업이 처음 보이는 패스의 배치로 자리를 정한다. 그 패스에 상태바를 그리지
/// 않았으면 room(타이틀바 아래 창)의 왼쪽 아래 끝을 상태바 대신 쓴다.
#[test]
fn a_shortcut_before_the_first_draw_places_the_popup_on_the_first_pass() {
    let (mut state, mut session) = test_state();
    let mut engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    assert_eq!(state.status_bar_rect, None);
    press_shortcut(&mut state, &mut engine);
    pass(&ctx, &mut state, &engine.read());
    let (summary, side) = state
        .notifications_summary
        .expect("the sidebar drew the summary");
    assert_eq!(popup(&state).min, super::summary_popup_pos(summary, side));

    // 상태바와 바를 그리지 않는 패스(팝업 층만): room 왼쪽 아래.
    let (mut state, mut session) = test_state();
    let mut engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    press_shortcut(&mut state, &mut engine);
    let terminal = crate::adapters::ui::chrome::bay::work_area(
        tasty_type_geometry::length::PhysicalPx(SCREEN.x),
        tasty_type_geometry::length::PhysicalPx(SCREEN.y),
        &state.bay_layout,
        crate::adapters::ui::titlebar::top_inset(1.0),
        crate::adapters::ui::chrome::status_bar::status_bar_bottom_inset(1.0),
        1.0,
    );
    ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            ..Default::default()
        },
        |ctx| {
            crate::adapters::ui::draw_popups(ctx, &mut state, &engine.read(), &[], terminal, 1.0);
        },
    )
    .textures_delta
    .clear();
    let th = crate::theme::theme();
    let gap = th.spacing_xs.value();
    let b = th.border_width.value();
    let expected = egui::pos2(
        gap + b,
        SCREEN.y - gap - th.notifications_popup_height().value() + b,
    );
    assert_eq!(popup(&state).min, expected);
}

/// 창 높이 480px·배율 1.2(논리 400)에서 팝업 바깥 사각형(테두리 포함)은 room(타이틀바 아래 창) 안에 선다.
/// 팝업보다 낮은 room에서는 room 높이로 줄고, 입력 상자도 room 밖으로 나가지 않는다.
#[test]
fn the_popup_stays_below_the_titlebar_in_a_short_window() {
    let (mut state, mut session) = test_state();
    let mut engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    ctx.set_pixels_per_point(1.2);
    let screen = egui::vec2(800.0, 480.0) / 1.2;
    for _ in 0..2 {
        pass_in(&ctx, &mut state, &engine.read(), screen, 1.2);
    }
    press_shortcut(&mut state, &mut engine);
    for _ in 0..2 {
        pass_in(&ctx, &mut state, &engine.read(), screen, 1.2);
    }
    let titlebar = crate::theme::theme().titlebar_height.value();
    let room = egui::Rect::from_min_max(egui::pos2(0.0, titlebar), screen.to_pos2());
    // 논리 크기 400은 480 / 1.2의 f32 값이라 끝자리 오차를 둔다.
    let near = room.expand(1e-3);
    let p = state.popups.instances_of(ID).next().expect("open");
    let outer = p.popup_rect().expand(border());
    assert!(outer.top() >= room.top(), "{outer:?} {room:?}");
    assert!(near.contains_rect(outer), "{outer:?} {room:?}");
    assert!(
        crate::theme::theme().notifications_popup_height().value() > room.height(),
        "the popup is taller than the room"
    );
    assert!(
        (outer.height() - room.height()).abs() < 1e-3,
        "{outer:?} {room:?}"
    );
    let input = p
        .input_rect(None, egui::Rect::from_min_size(egui::Pos2::ZERO, screen))
        .expect("drawn");
    assert!(near.contains_rect(input), "{input:?} {room:?}");
}

/// 크기 토큰(352×400)은 테두리를 포함한 바깥 크기다(정본 border-box, 갤러리와 같다). 배율 1에서 바깥 사각형이 토큰
/// 크기이고, 높이가 꼭 400인 room에서는 줄지 않는다.
#[test]
fn the_popup_outer_size_is_the_token_size() {
    let (mut state, mut session) = test_state();
    let mut engine = session.borrow_mut();
    let ctx = tasty_egui_theme::new_context();
    let th = crate::theme::theme();
    let token = egui::vec2(
        th.notifications_popup_width().value(),
        th.notifications_popup_height().value(),
    );
    let titlebar = th.titlebar_height.value();
    assert_eq!(token, egui::vec2(352.0, 400.0));
    let screen = egui::vec2(1280.0, titlebar + token.y);
    for _ in 0..2 {
        pass_in(&ctx, &mut state, &engine.read(), screen, 1.0);
    }
    press_shortcut(&mut state, &mut engine);
    for _ in 0..2 {
        pass_in(&ctx, &mut state, &engine.read(), screen, 1.0);
    }
    let room = egui::Rect::from_min_max(egui::pos2(0.0, titlebar), screen.to_pos2());
    let outer = popup(&state).expand(border());
    assert_eq!(outer.size(), token, "{outer:?}");
    assert!(room.contains_rect(outer), "{outer:?} {room:?}");
}

#[test]
fn plugin_warnings_and_failures_identify_the_plugin_without_a_jump_target() {
    use crate::notification::NotificationLevel;
    let (_, mut session) = test_state();
    let mut engine = session.borrow_mut();
    for level in [NotificationLevel::Warning, NotificationLevel::Error] {
        crate::app::plugins::plugin_failure_notice::post_plugin_notice(
            &mut engine,
            "com.example.test".into(),
            level,
            "title".into(),
            "body".into(),
            None,
        );
    }
    let read = engine.read();
    let rows = super::panel_entries(&read);
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert!(row.source.contains("com.example.test"));
        assert!(row.item.source.workspace().is_none());
        assert!(row.item.source.surface().is_none());
    }
}
