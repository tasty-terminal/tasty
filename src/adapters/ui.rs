pub(crate) mod chrome;
mod draw;
pub(crate) mod egui_panels;
mod file_view;
pub(crate) mod fonts;
pub(crate) mod menus;
pub(crate) mod notices;
pub(crate) mod overlays;
pub(crate) mod titlebar;

pub mod layout_context;
#[cfg(all(test, feature = "gui"))]
#[path = "ui/tests/menu_parity_tests.rs"]
mod menu_parity_tests;
#[cfg(all(test, feature = "gui"))]
#[path = "ui/tests/menu_submenu_tests.rs"]
mod menu_submenu_tests;
#[cfg(all(test, feature = "gui"))]
#[path = "ui/tests/menu_window_tests.rs"]
mod menu_window_tests;
pub mod popup;
pub mod preset;
pub mod surface;
pub mod terminal_link;
pub(crate) mod tutorial;

pub mod input;
#[cfg(test)]
pub(crate) use egui_panels::find_fields_seen;

pub use chrome::divider::{draw_pane_dividers, draw_surface_highlights};
pub use chrome::status_bar::{draw_status_bar, status_bar_bottom_inset};
pub use chrome::tab_bar::draw_pane_tab_bars;
pub use draw::draw_ui;
pub(crate) use egui_panels::apply_explorer_action;
pub use egui_panels::draw_egui_panels;
pub use layout_context::LayoutContext;
pub use notices::banner::{BannerManager, BannerScope, BannerState, PluginBannerMeshSlot};
pub use notices::toast::{ToastKind, ToastManager, ToastScope};
pub use popup::{PopupAction, PopupManager};

/// 번역이 없으면 빈 라벨 대신 키를 보여준다. 도구 메뉴와 명령 팔레트가 함께 쓴다.
pub(crate) fn label_or_raw_key(key: &str) -> String {
    let translated = tasty_i18n::t(key);
    if translated == key {
        key.to_string()
    } else {
        translated.to_string()
    }
}

/// Theme에서 아직 배율을 적용하지 않은 고정 치수를 UI 배율로 조정한다.
/// Theme.zoomed와 같은 반올림을 쓰며 토큰이 생기면 해당 Theme 접근자로 옮긴다.
#[inline]
pub(crate) fn zoomed_px(
    theme: &tasty_type_appearance::theme::Theme,
    px: tasty_type_geometry::length::LogicalPx,
) -> tasty_type_geometry::length::LogicalPx {
    tasty_type_geometry::length::LogicalPx((px.value() * theme.ui_zoom).round())
}

/// 일반 프레임과 별도로 전체화면 무대만 그린다. 이 프레임에는 호스트 UI나 팝업을 그리지 않는다.
pub fn draw_fullscreen_stage(
    ctx: &egui::Context,
    state: &mut crate::state::RequestContext,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) {
    overlays::fullscreen::draw_fullscreen_stage(ctx, state, engine);
}

/// 팝업 뒤에 오버레이를 그린다. 같은 프레임의 플러그인 팝업도 소속 범위를 공유하도록 LayoutContext를 반환한다.
#[cfg(test)]
pub fn draw_popups(
    ctx: &egui::Context,
    state: &mut crate::state::RequestContext,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    pane_rects: &[(u32, tasty_model::PhysicalRect)],
    terminal_rect: tasty_model::PhysicalRect,
    scale_factor: f32,
) -> LayoutContext {
    let draw_ctx = layout_context::build_layout_context(
        state,
        engine,
        pane_rects,
        terminal_rect,
        scale_factor,
    );

    draw_popups_in_layout(ctx, state, engine, &draw_ctx, terminal_rect, scale_factor);
    draw_ctx
}

pub(crate) fn draw_popups_in_layout(
    ctx: &egui::Context,
    state: &mut crate::state::RequestContext,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    draw_ctx: &LayoutContext,
    terminal_rect: tasty_model::PhysicalRect,
    scale_factor: f32,
) {
    // 닫힌 다음 프레임에는 무대 그리기가 실행되지 않아 일반 경로에서도 닫기 훅을 처리한다.
    overlays::fullscreen::drain_on_close_hooks(ctx, state, engine);

    // 안내 열은 같은 프레임의 창 범위 배너와 범위 위쪽에 붙은 팝업(직전 프레임 자리) 아래에서 시작한다.
    let column = notice_column_now(state, terminal_rect, scale_factor);
    state.popups.set_notice_column(Some(column));

    popup::frame::draw_popup_layer(ctx, state, engine, draw_ctx);
    // 열 아래에 잇는 attach 대기 칩은 이번 프레임에 그린 자리(처음 띄우거나 옮긴 검색 막대 포함)로 열을 다시 잰다.
    state.restore_notices.column_top = Some(tasty_model::LogicalPx(
        notice_column_now(state, terminal_rect, scale_factor)
            .rect
            .top(),
    ));
    overlays::overlay::draw_overlays(ctx, state, engine, draw_ctx, terminal_rect, scale_factor);
}

/// 지금 창 범위 배너와 범위 위쪽에 붙은 팝업의 자리로 정한 안내 열.
fn notice_column_now(
    state: &crate::state::RequestContext,
    terminal_rect: tasty_model::PhysicalRect,
    scale_factor: f32,
) -> popup::NoticeColumn {
    let mut obstacles = state.banners.window_scope_rects();
    obstacles.extend(state.popups.reserved_top_bands());
    notices::restore_notice::notice_column(
        terminal_rect,
        state.tab_bar_height,
        scale_factor,
        &obstacles,
    )
}

/// PhysicalRect의 변환을 사용해 egui 논리 좌표를 만든다.
/// egui API가 f32를 받는 이 경계에서만 길이 타입의 값을 꺼낸다.
pub(crate) fn to_egui_rect(rect: tasty_model::PhysicalRect, scale_factor: f32) -> egui::Rect {
    let logical = rect.to_logical(scale_factor);
    egui::Rect::from_min_size(
        egui::pos2(logical.x.value(), logical.y.value()),
        egui::vec2(logical.width.value(), logical.height.value()),
    )
}
