//! UI 전체 진입점 — 보이는 사이드바를 그린다. 숨긴 사이드바를 다시 여는 탭은 `sidebar::reopen`이 그린다.

use crate::runtime::engine_read::EngineRead;
use crate::state::MainViewState;

use super::sidebar;

/// 사이드바가 보이면 그리고, 접기 버튼의 세로 자리를 다시 여는 탭 몫으로 적어 둔다.
pub fn draw_ui(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    scale_factor: f32,
    plugin_alert: usize,
) {
    state.sidebar_tooltips.clear();
    let Some(side) = super::bay::sidebar_side(&state.bay_layout)
        .filter(|_| super::bay::sidebar_shown(&state.bay_layout))
    else {
        return;
    };
    let r = sidebar::draw_full_sidebar(ctx, state, engine, side, scale_factor, plugin_alert);

    // 다시 여는 탭은 숨기기 직전 접기 버튼과 같은 높이에 선다. 작업 영역 위 끝에서 잰 거리로 적는다.
    if let Some(collapse) = tasty_sidebar::SidebarAnchor::Collapse.rect(ctx) {
        let top = super::titlebar::top_inset(scale_factor).to_logical(scale_factor);
        state.sidebar_reopen_along = Some(collapse.top() - ctx.screen_rect().top() - top.value());
    }
    if r.collapse_clicked {
        // 배치는 다음 프레임 앞에서 다시 계산한다.
        state.sidebar_visible = false;
        ctx.request_repaint();
    }
    if r.plugins_clicked {
        state.plugins_open = true;
    }
    if r.settings_clicked {
        state.settings_open_requested = true;
    }
    if let Some(btn_rect) = r.tools_rect {
        sidebar::tools::open_tools_menu(ctx, state, engine, btn_rect, side);
    }
}
