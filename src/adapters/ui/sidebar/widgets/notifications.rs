//! 알림 위젯: 현재 창의 미확인 알림 요약.

use super::super::view::{SidebarFullAction, SidebarFullProps};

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
