//! 머리 위젯: 워드마크와 접기 버튼 한 줄.

use super::super::view::{SidebarFullAction, SidebarFullProps};
use crate::adapters::ui::{brand, icons};
use crate::theme::Theme;
use tasty_ui_widgets::{ControlSize, IconButton, hspace, vspace};

pub(in crate::adapters::ui::sidebar) fn draw(
    ui: &mut egui::Ui,
    props: &SidebarFullProps<'_>,
    actions: &mut Vec<SidebarFullAction>,
    resize_priority_hovered: &mut bool,
) {
    let th = props.theme;
    vspace(ui, th.spacing_md);
    let (collapsed, hovered) = draw_sidebar_header(ui, th, props.collapse_label);
    *resize_priority_hovered |= hovered;
    if collapsed {
        actions.push(SidebarFullAction::Collapse);
    }
    vspace(ui, th.spacing_xs);
}

/// ui_kit 사이드바 헤더 — 워드마크 `tasty.` (`.` = 브랜드색) + 접기(«).
/// collapse 클릭 여부 반환.
/// 헤더의 접기(«) 버튼 hover 여부를 두 번째 값으로 함께 보고한다 — 호출부가
/// `resize_priority_hovered`(서쪽 가장자리 리사이즈 우선권)에 합성한다.
fn draw_sidebar_header(ui: &mut egui::Ui, th: &Theme, collapse_hover: &str) -> (bool, bool) {
    let mut collapse = false;
    let mut hovered = false;
    ui.horizontal(|ui| {
        hspace(ui, th.spacing_md);
        brand::draw_wordmark(
            ui,
            th,
            th.sidebar_logo_size,
            th.sidebar_wordmark_font_size,
            th.sidebar_wordmark_tracking(th.sidebar_wordmark_font_size),
        );

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            hspace(ui, th.spacing_md);
            // 시안 사이드바 머리의 접기 버튼은 IconButton sm(chevrons)이다.
            let resp = IconButton::new()
                .size(ControlSize::Sm)
                .show(ui, th, &|ui, rect, c| {
                    icons::CHEVRONS_LEFT
                        .image(rect.width(), c)
                        .paint_at(ui, rect);
                });
            hovered = resp.hovered();
            resp.clone().on_hover_text(collapse_hover);
            collapse = resp.clicked();
        });
    });
    (collapse, hovered)
}
