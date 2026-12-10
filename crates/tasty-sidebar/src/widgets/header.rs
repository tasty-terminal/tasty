//! 머리 위젯: 워드마크와 접기 버튼 한 줄.

use super::super::view::{DrawSink, SidebarFullAction, SidebarFullProps};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::brand;
use tasty_ui_widgets::{ControlSize, IconButton, hspace, vspace};

/// 머리 위젯의 길이: 위 여백, 머리 줄, 줄 뒤의 기본 세로 간격, 아래 여백.
///
/// 머리 줄의 높이는 egui 가로 줄의 최소 높이, 워드마크, 접기 버튼 중 가장 큰 값이다.
pub(crate) fn length(ui: &egui::Ui, th: &Theme) -> LogicalPx {
    let wordmark = brand::wordmark_size(
        ui,
        th,
        th.sidebar_logo_size,
        th.sidebar_wordmark_font_size,
        th.sidebar_wordmark_tracking(th.sidebar_wordmark_font_size),
    );
    let row = ui
        .spacing()
        .interact_size
        .y
        .max(wordmark.y)
        .max(ControlSize::Sm.height(th));
    LogicalPx(th.spacing_md.value() + row + ui.spacing().item_spacing.y + th.spacing_xs.value())
}

/// 머리 행을 그린다. `collapse`가 거짓이면(그 사이드바의 도구 모음에 Collapse 항목이 있음) 접기 버튼 없이 로고만
/// 그린다.
pub(crate) fn draw(
    ui: &mut egui::Ui,
    props: &SidebarFullProps<'_>,
    collapse: bool,
    sink: &mut DrawSink,
) {
    let th = props.theme;
    vspace(ui, th.spacing_md);
    let (collapsed, hovered) = draw_sidebar_header(ui, props, collapse, sink);
    sink.resize_priority_hovered |= hovered;
    if collapsed {
        sink.actions.push(SidebarFullAction::Collapse);
    }
    vspace(ui, th.spacing_xs);
}

/// ui_kit 사이드바 헤더 — 워드마크 `tasty.` (`.` = 브랜드색) + 접기 버튼(작업 영역 쪽을 가리키는 chevrons).
/// collapse 클릭 여부 반환.
/// 헤더의 접기 버튼 hover 여부를 두 번째 값으로 함께 보고한다 — 호출부가
/// `resize_priority_hovered`(사이드바가 붙은 창 가장자리의 리사이즈 우선권)에 합성한다.
fn draw_sidebar_header(
    ui: &mut egui::Ui,
    props: &SidebarFullProps<'_>,
    with_collapse: bool,
    sink: &mut DrawSink,
) -> (bool, bool) {
    let collapse_hover = props.collapse_label;
    let th = props.theme;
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

        if !with_collapse {
            return;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            hspace(ui, th.spacing_md);
            // 시안 사이드바 머리의 접기 버튼은 IconButton sm(chevrons)이다.
            let glyph = props.work_area.collapse_glyph();
            let resp = IconButton::new()
                .size(ControlSize::Sm)
                .show(ui, th, &|ui, rect, c| {
                    glyph.image(rect.width(), c).paint_at(ui, rect);
                });
            crate::SidebarAnchor::Collapse.record(ui, props.scope, resp.rect);
            hovered = resp.hovered();
            sink.tooltips.extend(tasty_ui_widgets::hover_tooltip_toward(
                ui,
                th,
                &resp,
                collapse_hover,
                props.work_area.tooltip_placement(),
            ));
            collapse = resp.clicked();
        });
    });
    (collapse, hovered)
}
