//! 알림 위젯: 현재 창의 미확인 알림 요약.

use super::super::view::{DrawSink, SidebarFullAction, SidebarFullProps};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

/// 알림 위젯의 길이. 미리보기 줄까지 그린 두 줄 블록의 높이이며 알림 상태와 관계없다.
pub(crate) fn length(theme: &Theme) -> LogicalPx {
    LogicalPx(tasty_ui_widgets::notification_summary_block_height(theme))
}

/// 요약을 자리의 위에 그린다. 미리보기 줄이 없으면 그 아래는 사이드바 바탕이다.
/// 툴팁은 작업 영역 쪽에 띄우고 보인 사각형을 `sink`에 남긴다. 요약이 보이면 그 사각형도 남긴다.
pub(crate) fn draw(ui: &mut egui::Ui, props: &SidebarFullProps<'_>, sink: &mut DrawSink) {
    let (response, tip) = tasty_ui_widgets::notification_summary_toward(
        ui,
        props.theme,
        props.notifications,
        props.work_area.tooltip_placement(),
    );
    sink.tooltips.extend(tip);
    sink.resize_priority_hovered |= response.hovered();
    if ui.is_rect_visible(response.rect) {
        sink.notifications = Some(response.rect);
    }
    if response.clicked() {
        sink.actions
            .push(SidebarFullAction::NotificationsClicked(response.rect));
    }
}
