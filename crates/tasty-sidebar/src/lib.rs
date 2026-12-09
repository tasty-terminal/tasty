//! 사이드바 뷰. 앱 상태를 모른 채 props로 받은 것을 그리고 사용자 동작을 돌려준다.
//! 펼친 사이드바는 위젯 목록(`widgets`)으로 조립하고, 상태를 읽어 props를 만드는 일은 호출부가 한다.

mod keycap;
mod loading;
mod view;
mod widgets;

pub use view::{
    CategorySectionView, DragSnapshot, SidebarCollapsedAction, SidebarCollapsedDrawResult,
    SidebarCollapsedProps, SidebarFullAction, SidebarFullDrawResult, SidebarFullProps,
    WorkspaceEntryView, draw_collapsed_sidebar_view, draw_full_sidebar_view,
};

/// Visible widget bounds for guided tours. A clipped or unpainted target has no anchor.
#[derive(Clone, Copy, Hash)]
pub enum SidebarAnchor {
    Workspaces,
    Tools,
    Plugins,
    Settings,
}

impl SidebarAnchor {
    fn id(self) -> egui::Id {
        egui::Id::new(("sidebar-anchor", self))
    }

    pub(crate) fn record(self, ui: &egui::Ui, rect: egui::Rect) {
        let rect = rect.intersect(ui.clip_rect());
        let pass = ui.ctx().cumulative_pass_nr();
        ui.data_mut(|data| data.insert_temp(self.id(), (pass, rect)));
    }

    pub fn rect(self, ctx: &egui::Context) -> Option<egui::Rect> {
        let pass = ctx.cumulative_pass_nr();
        let (painted, rect) = ctx.data(|data| data.get_temp::<(u64, egui::Rect)>(self.id()))?;
        (painted == pass && rect.is_positive()).then_some(rect)
    }
}
