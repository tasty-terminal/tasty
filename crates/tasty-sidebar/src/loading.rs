//! 사이드바 항목 위의 로딩 overlay.

/// 지연 시간을 넘겨 로딩 중인 사이드바 항목에 overlay를 그린다. 아직이면 그 시각에 다시 그리게 한다.
/// 오버레이를 그렸으면 `true`다. 호출자는 이 값으로 툴팁 둘째 줄을 정한다.
/// `row_fill`은 카드가 이미 칠한 현재 행 채움이다. 시안 받침은 사이드바 배경 위에 그 채움을 겹친 색이라
/// 사이드바 배경을 먼저 깔고 같은 채움을 받침으로 넘긴다. 레일은 받침이 없어 무시된다.
pub(crate) fn paint_sidebar_loading(
    ui: &mut egui::Ui,
    theme: &tasty_type_appearance::theme::Theme,
    since: Option<std::time::Instant>,
    rect: egui::Rect,
    placement: tasty_ui_widgets::LoadingPlacement,
    row_fill: egui::Color32,
) -> bool {
    let visible = loading_visible(ui, theme, since);
    if visible {
        if matches!(placement, tasty_ui_widgets::LoadingPlacement::Lnb) {
            ui.painter()
                .rect_filled(rect, 0.0, theme.bg_sidebar().to_egui());
        }
        tasty_ui_widgets::paint_loading_overlay(ui, theme, rect, placement, row_fill);
    }
    visible
}

fn loading_visible(
    ui: &egui::Ui,
    theme: &tasty_type_appearance::theme::Theme,
    since: Option<std::time::Instant>,
) -> bool {
    let Some(since) = since else {
        return false;
    };
    let elapsed = since.elapsed();
    let delay = std::time::Duration::from_secs_f64(theme.loading_overlay_delay().to_secs_f64());
    if elapsed < delay {
        ui.ctx().request_repaint_after(delay - elapsed);
        false
    } else {
        true
    }
}
