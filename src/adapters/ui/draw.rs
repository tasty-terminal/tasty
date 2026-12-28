//! UI 전체 진입점 — 보이는 바를 각각 그린다. 숨긴 바를 다시 여는 탭은 `sidebar::reopen`이 그린다.

use crate::runtime::engine::engine_read::EngineRead;
use crate::state::MainViewState;

use super::chrome::sidebar;

/// 보이는 바를 각각 그린다. 바 툴팁 목록은 프레임마다 한 번 비우고, 바마다 실제로 보인 툴팁을 더한다.
pub fn draw_ui(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    scale_factor: f32,
    plugin_alert: usize,
) {
    state.sidebar_tooltips.clear();
    state.notifications_summary = None;
    draw_sidebars(ctx, state, engine, scale_factor, plugin_alert);
    super::chrome::bars::draw_bars(ctx, state, engine, scale_factor, plugin_alert);
}

/// 보이는 사이드바를 각각 그리고(왼쪽, 오른쪽 순), 접기 버튼의 세로 자리를 그 사이드바의 다시 여는 탭 몫으로 적어 둔다.
fn draw_sidebars(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    scale_factor: f32,
    plugin_alert: usize,
) {
    let shown: Vec<tasty_bay_layout::BaySide> =
        super::chrome::bay::sidebar_sides(&state.bay_layout)
            .filter(|side| super::chrome::bay::sidebar_shown(&state.bay_layout, *side))
            .collect();
    // 카드 드래그를 시작한 변의 워크스페이스 위젯이 이번 프레임에 그려지지 않으면(지움·다른 변으로 옮김·바를 끔·
    // 접음) 드롭 없이 드래그를 끝낸다. 해제 액션은 그 위젯만 보낸다. 다른 변으로 옮긴 위젯은 드래그를 이어받지 않는다.
    let drag_side_drawn = state.dialogs.ws_drag.as_ref().is_some_and(|drag| {
        shown.contains(&drag.side)
            && super::chrome::bars::bar_widgets(engine.settings, drag.side)
                .iter()
                .any(|w| w.kind == crate::settings::WidgetKind::Workspaces)
    });
    if !drag_side_drawn {
        state.dialogs.ws_drag = None;
    }
    for side in shown {
        draw_sidebar(ctx, state, engine, side, scale_factor, plugin_alert);
    }
}

/// 사이드바 하나를 그리고 그 동작을 처리한다.
fn draw_sidebar(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    side: tasty_bay_layout::BaySide,
    scale_factor: f32,
    plugin_alert: usize,
) {
    let slot = super::chrome::bay::sidebar_slot(side);
    let r = sidebar::draw_full_sidebar(ctx, state, engine, side, scale_factor, plugin_alert);

    // 다시 여는 탭은 숨기기 직전 접기 버튼과 같은 높이에 선다. 타이틀바 아래 끝에서 잰 거리로 적는다. 버튼이 일부라도
    // 보이면 클립 전 위 끝을 적고, 완전히 가려진 패스에는 마지막 기록을 지킨다.
    if let Some(collapse) = tasty_sidebar::SidebarAnchor::Collapse
        .unclipped_rect_in(ctx, super::chrome::bars::bar_scope(side))
    {
        let top = super::titlebar::top_inset(scale_factor).to_logical(scale_factor);
        state.sidebar_reopen_along[slot] =
            Some(collapse.top() - ctx.viewport_rect().top() - top.value());
    }
    if r.collapse_clicked {
        // 그 사이드바만 접는다. 배치는 다음 프레임 앞에서 다시 계산한다.
        state.sidebar_visible[slot] = false;
        ctx.request_repaint();
    }
    if r.plugins_clicked {
        state.plugins_open = true;
    }
    if r.accounts_clicked {
        state.accounts_open = true;
    }
    if r.settings_clicked {
        state.settings_open_requested = true;
    }
    if let Some((btn_rect, widget)) = r.tools_rect {
        let list = super::chrome::bars::widget_list(engine.settings, side);
        sidebar::tools::open_tools_menu(ctx, state, btn_rect, side, widget, list);
    }
}
