//! 포트 목록과 갤러리에서 함께 쓰는 한 줄 머리.
use crate::{
    ControlSize, IconButton, IconButtonVariant, Input, margin_sym,
    tokens::{STRUCT_GAP_4, TAG_PILL_CORNER_RADIUS},
};
use tasty_icons as icons;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

pub enum PortsHeaderButton {
    Columns,
    Refresh,
    Close,
}

/// accent Tag pill 렌더 (pid 뱃지 패턴 재사용, accent 변형).
fn draw_header_count_tag(ui: &mut egui::Ui, th: &Theme, text: &str) {
    egui::Frame::default()
        .fill(th.accent_primary().into())
        .corner_radius(TAG_PILL_CORNER_RADIUS)
        // structural: 검색줄 control-internal nudge (size-4), spacing 리듬 아님. 높이는 부른 쪽 칸(tag-size)이다.
        .inner_margin(margin_sym(STRUCT_GAP_4, LogicalPx(0.0)))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .color(th.text_on_accent())
                    .size(th.font_size_caption.value()),
            );
        });
}

/// 1줄 헤더: 좌측 포트 아이콘 + heading + accent count Tag, 우측 search +
/// Columns + Refresh + close.
///
/// 오른쪽 묶음은 크기를 지키며 먼저 줄 오른쪽 끝에 자리를 잡고, 왼쪽에서 오른쪽 순서로 만든다(Tab 순서가
/// 화면 순서와 같다). 왼쪽 묶음은 남은 폭에 잘라 그려 좁은 창에서 끝이 잘린다.
pub struct PortsHeader<'a> {
    pub table_controls: bool,
    pub heading: &'a str,
    pub tag: Option<&'a str>,
    pub placeholder: &'a str,
}
impl PortsHeader<'_> {
    /// 열 선택기를 여는 시점에 바로 그려 키보드 탐색 순서를 지킨다.
    pub fn show(
        &self,
        ui: &mut egui::Ui,
        th: &Theme,
        buf: &mut String,
        mut handle: impl FnMut(&mut egui::Ui, PortsHeaderButton, egui::Response),
    ) -> bool {
        let mut changed = false;
        // 헤더 글자 선택이 창 드래그를 막지 않도록 헤더 안에서만 텍스트 선택을 끈다.
        ui.style_mut().interaction.selectable_labels = false;
        let gap = LogicalPx(ui.spacing().item_spacing.x);
        let button_side = LogicalPx(ControlSize::Md.height(th));
        const FILTER_WIDTH: LogicalPx = LogicalPx(200.0);
        let cluster_width = if self.table_controls {
            FILTER_WIDTH + (gap + button_side) * 3.0
        } else {
            button_side * 2.0 + gap
        };
        let row_height = th.input_height().max(button_side);
        let (row, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), row_height.value()),
            egui::Sense::hover(),
        );
        let (left, cluster) = row.split_left_right_at_x(row.right() - cluster_width.value());
        let left = left.with_max_x((cluster.left() - gap.value()).max(row.left()));
        let row_layout = egui::Layout::left_to_right(egui::Align::Center);
        let slot = |rect| egui::UiBuilder::new().max_rect(rect).layout(row_layout);
        ui.scope_builder(slot(cluster), |ui| {
            if self.table_controls {
                let resp = Input::new()
                    .placeholder(self.placeholder)
                    .width(FILTER_WIDTH.value())
                    .icon(&|ui, rect, c| {
                        icons::SEARCH
                            .image(th.icon_glyph_size_row_action.value(), c)
                            .paint_at(ui, rect)
                    })
                    .show(ui, th, buf);
                changed = resp.changed();
            }
            let glyph = th.icon_glyph_size_md.value();
            for (icon, button) in [
                (icons::COLUMNS, PortsHeaderButton::Columns),
                (icons::REFRESH, PortsHeaderButton::Refresh),
                (icons::CLOSE, PortsHeaderButton::Close),
            ] {
                if !self.table_controls && matches!(button, PortsHeaderButton::Columns) {
                    continue;
                }
                let paint = |ui: &mut egui::Ui, rect, c| icon.image(glyph, c).paint_at(ui, rect);
                let resp = IconButton::new()
                    .variant(IconButtonVariant::Ghost)
                    .show(ui, th, &paint);
                handle(ui, button, resp);
            }
        });
        ui.scope_builder(slot(left), |ui| {
            ui.set_clip_rect(left.intersect(ui.clip_rect()));
            ui.add(icons::PORT.image(th.icon_glyph_size_md.value(), th.text_muted().into()));
            ui.label(
                egui::RichText::new(self.heading)
                    .color(th.text_primary())
                    .size(th.font_size_max.value())
                    .strong(),
            );
            if let Some(tag) = self.tag {
                // 가운데 정렬 줄 안의 Frame 은 받은 칸의 높이를 다 채우므로 정본 Tag 높이(tag-size)의 칸에 그린다.
                let size = egui::vec2(ui.available_width(), th.tag_size().value());
                ui.allocate_ui_with_layout(size, row_layout, |ui| {
                    draw_header_count_tag(ui, th, tag)
                });
            }
        });
        changed
    }
}
