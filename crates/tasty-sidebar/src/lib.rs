//! 사이드바 뷰. 앱 상태를 모른 채 props로 받은 것을 그리고 사용자 동작을 돌려준다.
//! 펼친 사이드바는 위젯 목록(`widgets`)으로 조립하고, 상태를 읽어 props를 만드는 일은 호출부가 한다.

mod bay_view;
mod keycap;
mod loading;
mod view;
mod widgets;

pub use bay_view::{keep_in_room, paint_bay_separator, place_dropdown, separator_line, show_bay};
pub use view::{
    CategorySectionView, DragSnapshot, SidebarFullAction, SidebarFullDrawResult, SidebarFullProps,
    SidebarScope, WorkAreaSide, WorkspaceEntryView, draw_full_sidebar_view,
};

/// Visible widget bounds for guided tours and for the reopen tab. A clipped or unpainted target has no anchor.
#[derive(Clone, Copy, Hash)]
pub enum SidebarAnchor {
    Workspaces,
    Tools,
    Plugins,
    Settings,
    /// 머리의 접기 버튼. 숨긴 사이드바를 다시 여는 탭이 이 높이에 선다.
    Collapse,
}

impl SidebarAnchor {
    fn id(self, scope: SidebarScope) -> egui::Id {
        scope.id().with(("sidebar-anchor", self))
    }

    pub(crate) fn record(self, ui: &egui::Ui, scope: SidebarScope, rect: egui::Rect) {
        let rect = rect.intersect(ui.clip_rect());
        let pass = ui.ctx().cumulative_pass_nr();
        ui.data_mut(|data| data.insert_temp(self.id(scope), (pass, rect)));
    }

    /// 본체 사이드바([`SidebarScope::MAIN`])가 이번 패스에 그린 자리.
    pub fn rect(self, ctx: &egui::Context) -> Option<egui::Rect> {
        self.rect_in(ctx, SidebarScope::MAIN)
    }

    /// `scope`로 그린 사이드바가 이번 패스에 그린 자리.
    pub fn rect_in(self, ctx: &egui::Context, scope: SidebarScope) -> Option<egui::Rect> {
        let pass = ctx.cumulative_pass_nr();
        let (painted, rect) =
            ctx.data(|data| data.get_temp::<(u64, egui::Rect)>(self.id(scope)))?;
        (painted == pass && rect.is_positive()).then_some(rect)
    }
}
