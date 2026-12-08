//! 알림 위젯: 현재 창의 미확인 알림 요약.

use super::super::view::{SidebarFullAction, SidebarFullProps};
use tasty_type_geometry::length::LogicalPx;

/// 알림 위젯의 길이. 요약이 없으면 0이고, 있으면 요약이 그리는 높이와 같다.
pub(in crate::adapters::ui::sidebar) fn length(props: &SidebarFullProps<'_>) -> LogicalPx {
    LogicalPx(props.notifications.map_or(0.0, |summary| {
        tasty_ui_widgets::notification_summary_height(props.theme, summary)
    }))
}

pub(in crate::adapters::ui::sidebar) fn draw(
    ui: &mut egui::Ui,
    props: &SidebarFullProps<'_>,
    actions: &mut Vec<SidebarFullAction>,
    resize_priority_hovered: &mut bool,
) {
    if let Some(summary) = props.notifications {
        let response = tasty_ui_widgets::notification_summary(ui, props.theme, summary, false);
        *resize_priority_hovered |= response.hovered();
        if response.clicked() {
            actions.push(SidebarFullAction::NotificationsClicked(response.rect));
        }
    }
}
