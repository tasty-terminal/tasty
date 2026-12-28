//! 사이드바 뷰. 앱 상태를 모른 채 props로 받은 것을 그리고 사용자 동작을 돌려준다.
//! 펼친 사이드바는 위젯 목록(`widgets`)으로 조립하고, 상태를 읽어 props를 만드는 일은 호출부가 한다.

mod bar;
pub mod bars_editor;
mod bay_view;
mod keycap;
mod loading;
mod toolbar_items;
mod view;
mod widgets;

pub use widgets::{BayWidget, DEFAULT_STACK, SidebarWidgetSpec, paint_split, sidebar_bar_name};

pub use bar::{
    BarAction, BarDrawResult, BarProps, BarWidgetKind, BarWidgetSpec, ItemAction, ItemLook,
    ToolbarItemSpec, across_content_length, bar_content_width, bar_slots, draw_bar_view,
};
pub use bay_view::{
    keep_in_room, paint_bay_separator, place_dropdown, place_notifications,
    place_notifications_from_keys, separator_line, show_bay,
};
pub use toolbar_items::{ItemLabels, app_item_spec, toolbar_item_specs, unknown_item_spec};
pub use view::{
    CategorySectionView, DragSnapshot, SidebarFullAction, SidebarFullDrawResult, SidebarFullProps,
    SidebarScope, WorkAreaSide, WorkspaceEntryView, draw_full_sidebar_view,
};

/// Visible widget bounds for guided tours and for the reopen tab. A clipped or unpainted target has no anchor.
#[derive(Clone, Copy, Debug, Hash)]
pub enum SidebarAnchor {
    Workspaces,
    Tools,
    Plugins,
    Accounts,
    Settings,
    /// 머리의 접기 버튼. 숨긴 사이드바를 다시 여는 탭이 이 높이에 선다.
    Collapse,
}

impl SidebarAnchor {
    fn id(self, scope: SidebarScope) -> egui::Id {
        scope.id().with(("sidebar-anchor", self))
    }

    /// `scope`의 사이드바 자리로 적는다. 한 패스에 같은 앵커가 여럿이면(도구 모음 둘의 Tools 등) 목록 순서로 첫
    /// 보이는 것을 지킨다 — 앞의 것이 스크롤로 완전히 가려졌으면 뒤의 보이는 것이 자리를 잇는다. 보임 판정은 클립된
    /// 사각형으로 한다. 클립 전 사각형은 목록 앞의 첫 것만 따로 적는다([`Self::unclipped_rect_in`]).
    pub(crate) fn record(self, ui: &egui::Ui, scope: SidebarScope, rect: egui::Rect) {
        if scope == SidebarScope::PREVIEW {
            return;
        }
        let clipped = rect.intersect(ui.clip_rect());
        let pass = ui.ctx().cumulative_pass_nr();
        let id = self.id(scope);
        ui.data_mut(|data| {
            let this_pass = |got: Option<(u64, egui::Rect)>| got.filter(|(p, _)| *p == pass);
            let first = this_pass(data.get_temp::<(u64, egui::Rect)>(id.with("first")));
            if first.is_none() {
                data.insert_temp(id.with("first"), (pass, clipped));
                data.insert_temp(id.with("unclipped"), rect);
            }
            let shown = this_pass(data.get_temp::<(u64, egui::Rect)>(id))
                .is_some_and(|(_, r)| r.is_positive());
            if first.is_none() || !shown {
                data.insert_temp(id, (pass, clipped));
            }
        });
    }

    /// 본체 사이드바([`SidebarScope::MAIN`])가 이번 패스에 그린 자리.
    pub fn rect(self, ctx: &egui::Context) -> Option<egui::Rect> {
        self.rect_in(ctx, SidebarScope::MAIN)
    }

    /// 바 `bar`(가로 바, 또는 사이드바 변 이름)의 `widget`번째 위젯 안에서 이 앵커를 기록한다. 같은 종류가 여러 바나 한 바의 여러 위젯에
    /// 있어도 덮어쓰지 않는다.
    pub(crate) fn record_in_bar(
        self,
        ui: &egui::Ui,
        scope: SidebarScope,
        bar: &'static str,
        widget: usize,
        rect: egui::Rect,
    ) {
        if scope == SidebarScope::PREVIEW {
            return;
        }
        let rect = rect.intersect(ui.clip_rect());
        let pass = ui.ctx().cumulative_pass_nr();
        ui.data_mut(|data| data.insert_temp(self.bar_id(scope, bar, widget), (pass, rect)));
    }

    fn bar_id(self, scope: SidebarScope, bar: &'static str, widget: usize) -> egui::Id {
        scope.id().with(("bar-anchor", self, bar, widget))
    }

    /// 바 `bar`의 `widget`번째 위젯이 이번 패스에 그린 이 앵커의 자리.
    pub fn bar_rect(
        self,
        ctx: &egui::Context,
        scope: SidebarScope,
        bar: &'static str,
        widget: usize,
    ) -> Option<egui::Rect> {
        let pass = ctx.cumulative_pass_nr();
        let (painted, rect) =
            ctx.data(|data| data.get_temp::<(u64, egui::Rect)>(self.bar_id(scope, bar, widget)))?;
        (painted == pass && rect.is_positive()).then_some(rect)
    }

    /// `scope`로 그린 사이드바가 이번 패스에 그린 자리.
    pub fn rect_in(self, ctx: &egui::Context, scope: SidebarScope) -> Option<egui::Rect> {
        let pass = ctx.cumulative_pass_nr();
        let (painted, rect) =
            ctx.data(|data| data.get_temp::<(u64, egui::Rect)>(self.id(scope)))?;
        (painted == pass && rect.is_positive()).then_some(rect)
    }

    /// `scope`로 그린 사이드바에서 목록 앞의 첫 이 앵커가 이번 패스에 일부라도 보이면 그 클립 전 사각형. 스크롤로
    /// 윗부분만 가려진 접기 버튼의 위 끝처럼 보이는 부분이 아니라 버튼 자체의 자리가 필요할 때 읽는다. 첫 것이
    /// 완전히 가려졌으면(뒤의 같은 앵커가 보여도) `None`이다.
    pub fn unclipped_rect_in(self, ctx: &egui::Context, scope: SidebarScope) -> Option<egui::Rect> {
        let pass = ctx.cumulative_pass_nr();
        let id = self.id(scope);
        let (painted, first) =
            ctx.data(|data| data.get_temp::<(u64, egui::Rect)>(id.with("first")))?;
        if painted != pass || !first.is_positive() {
            return None;
        }
        ctx.data(|data| data.get_temp::<egui::Rect>(id.with("unclipped")))
    }
}

/// 시험용 워크스페이스 ID. 이름이 다르면 ID도 다르다.
#[cfg(test)]
fn test_id(name: &str) -> u32 {
    name.bytes()
        .fold(0, |id: u32, b| id.wrapping_mul(31).wrapping_add(b.into()))
}
