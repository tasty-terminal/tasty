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
