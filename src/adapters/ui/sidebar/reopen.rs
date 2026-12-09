//! 숨긴 사이드바를 다시 여는 탭. 사이드바가 있던 변에 붙고, 누르면 사이드바가 보인다.

use tasty_ui_widgets::{BarReopenEdge, bar_reopen_button, bar_reopen_rect};

use crate::state::MainViewState;

const REOPEN_AREA_ID: &str = "sidebar_reopen_tab";

/// 탭이 그려지는 층. 배너 층의 하위 층으로 묶여 탭 바·상태 바 위에 선다(`enforce_foreground_z_order`).
pub(crate) fn reopen_layer_id() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Foreground, egui::Id::new(REOPEN_AREA_ID))
}

/// 이번 프레임 배치에서 사이드바가 숨었으면 탭을 그린다. 그렸으면 참이다. 배너 카드와 겹치는 프레임에는 그리지 않고 입력도 받지 않는다.
pub(crate) fn draw_reopen_tab(
    ctx: &egui::Context,
    state: &mut MainViewState,
    scale_factor: f32,
) -> bool {
    let was_shown = state.sidebar_reopen_shown.take();
    state.sidebar_reopen_tip = None;
    // 탭이 포인터 아래에서 사라지면 포인터가 움직이지 않아도 창이 리사이즈 커서를 다시 판정한다.
    let recheck_if_gone = |ctx: &egui::Context, state: &mut MainViewState| {
        if was_shown.is_some_and(|rect| {
            ctx.pointer_latest_pos()
                .is_some_and(|pos| rect.contains(pos))
        }) {
            state.recheck_resize_cursor = true;
        }
    };
    if super::super::bay::sidebar_shown(&state.bay_layout) {
        recheck_if_gone(ctx, state);
        return false;
    }
    let th = crate::theme::theme();
    let area = super::super::bay::reopen_area(
        ctx.screen_rect(),
        &state.bay_layout,
        super::super::titlebar::top_inset(scale_factor),
        scale_factor,
    );
    let rect = bar_reopen_rect(&th, area, BarReopenEdge::Left, state.sidebar_reopen_along);
    if state.banners.card_rects().any(|card| card.intersects(rect)) {
        recheck_if_gone(ctx, state);
        return false;
    }
    let label = crate::i18n::t("sidebar.show_button");
    let id = egui::Id::new(REOPEN_AREA_ID);
    // egui는 처음 만드는 Area를 한 패스 동안 보이지 않게 그리며 크기를 잰다. 그 패스의 탭은 보이지 않으므로 창 입력도
    // 탭으로 보지 않는다.
    let sized = ctx.memory(|memory| memory.area_rect(id).is_some());
    let response = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        // 크기를 재는 패스도 탭 크기로 잡고 입력을 받지 않는다. 지정하지 않으면 그 패스가 기본 크기(600×400)의
        // 클릭 사각형을 등록해 다음 패스의 탭 밖 누름을 가로챈다.
        .default_size(rect.size())
        .interactable(sized)
        // 포인터만 받는다. 지정하지 않으면 Area 자체가 키보드 정지점(`Sense::click()`)을 만든다.
        .sense(egui::Sense::CLICK)
        .show(ctx, |ui| {
            bar_reopen_button(ui, &th, rect, BarReopenEdge::Left, label)
        })
        .inner;
    if sized {
        state.sidebar_reopen_shown = Some(rect);
        // 툴팁은 작업 영역 쪽으로 뜨므로 WebView 위에 설 수 있다. 보이는 툴팁의 사각형도 구멍으로 남긴다.
        let tip = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new(response.id));
        state.sidebar_reopen_tip = ctx.memory(|memory| {
            memory
                .areas()
                .is_visible(&tip)
                .then(|| memory.area_rect(tip.id))
                .flatten()
        });
    }
    // 탭은 창 가장자리에 붙어 있다. 탭 위에서는 창 크기 조절보다 탭이 먼저다. 누름의 양보는 창이 egui 전달 전에
    // 탭 사각형과 층으로 판정하고(`pointer_on_reopen_tab`), 여기서는 이번 패스의 포인터로 리사이즈 커서를 거둔다.
    if sized
        && ctx
            .pointer_latest_pos()
            .is_some_and(|pos| rect.contains(pos))
    {
        state.pending_resize_cursor = None;
    }
    if response.clicked() {
        // 배치는 다음 프레임 앞에서 다시 계산한다.
        state.sidebar_visible = true;
        ctx.request_repaint();
    }
    true
}

#[cfg(test)]
#[path = "reopen_tests.rs"]
mod tests;
