//! workflow 실행의 job 틀. job 은 자기 색이 없고 task 상태 하나의 모양을 빌린다.
//! 틀 몸통은 비워 점 격자와 카드가 보이고, 머리 띠가 job 이름과 상태 기호·라벨을 싣는다.
//! 본체 workflow painter 와 갤러리 표본이 같이 부른다. 문구는 호출자가 [`JobFrameView`] 로 넘긴다.

use tasty_dag_layout::RunLayoutConfig;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use super::canvas::{FrameVisual, ellipsize, frame_header_rect, text_width};
use super::workflow_card::{WorkflowStatus, workflow_status_border, workflow_status_colors};

/// 틀 하나에 그릴 내용.
pub struct JobFrameView<'a> {
    pub name: &'a str,
    /// job 상태가 빌리는 task 상태 모양.
    pub tone: WorkflowStatus,
    pub glyph: &'a str,
    /// 상태 라벨. 머리 띠가 대문자로 그린다.
    pub label: &'a str,
}

/// 틀과 job 선의 치수를 토큰에서 읽는다.
pub fn run_layout_config(theme: &Theme) -> RunLayoutConfig {
    RunLayoutConfig {
        job_padding: theme.workflow_job_padding(),
        job_head_height: theme.workflow_job_head_height(),
        lane_needs: theme.workflow_edge_lane_needs(),
        lane_from_job: theme.workflow_edge_lane_from_job(),
        port_gap: theme.workflow_edge_port_gap(),
        frame_gap: theme.workflow_edge_frame_gap(),
        lane_step: theme.workflow_edge_lane_step(),
    }
}

/// 화면 좌표의 틀을 그린다. 머리 띠는 모든 배율에서 남는다. job 의 표지는 머리 띠뿐이다.
pub fn paint_job_frame(
    painter: &egui::Painter,
    theme: &Theme,
    rect: egui::Rect,
    view: &JobFrameView<'_>,
    vis: &FrameVisual,
) {
    let zoom = vis.zoom;
    let (_, wash, label_fg) = workflow_status_colors(theme, view.tone);
    let edge = workflow_status_border(theme, view.tone).to_egui();
    let stroke = egui::Stroke::new(theme.border_width.value(), edge);
    let corner = (theme.workflow_node_radius().value() * zoom).round();
    let r = corner.clamp(0.0, u8::MAX as f32) as u8;

    let head = frame_header_rect(theme, rect, zoom);
    let wash = wash.to_egui();
    let top = egui::CornerRadius {
        nw: r,
        ne: r,
        sw: 0,
        se: 0,
    };
    painter.rect_filled(head, top, wash);
    if vis.hovered {
        painter.rect_filled(
            head,
            top,
            theme.workflow_node_hover_bg().to_egui_premultiplied(),
        );
    }
    painter.line_segment([head.left_bottom(), head.right_bottom()], stroke);
    painter.rect_stroke(rect, corner, stroke, egui::StrokeKind::Inside);

    let pad = theme.workflow_node_padding_x().value() * zoom;
    let gap = theme.workflow_node_gap().value() * zoom;
    let inner = head.shrink2(egui::vec2(pad, 0.0));
    if inner.width() <= 0.0 {
        return;
    }
    let name_font = egui::FontId::proportional(theme.workflow_node_name_font_size().value() * zoom);
    let meta_font = crate::label_font(theme.workflow_node_meta_font_size().value() * zoom);
    let glyph_font = egui::FontId::monospace(meta_font.size);
    let y = head.center().y;

    // 라벨은 띠의 절반까지만 쓰고 나머지는 이름이 쓴다.
    let label = ellipsize(
        painter,
        &view.label.to_uppercase(),
        &meta_font,
        LogicalPx(inner.width() / 2.0),
    );
    let label_w = text_width(painter, &label, &meta_font).value();
    let glyph_w = text_width(painter, view.glyph, &glyph_font).value();
    let label_x = inner.max.x - label_w;
    let glyph_x = label_x - gap - glyph_w;
    painter.text(
        egui::pos2(label_x, y),
        egui::Align2::LEFT_CENTER,
        label,
        meta_font,
        label_fg.to_egui(),
    );
    painter.text(
        egui::pos2(glyph_x, y),
        egui::Align2::LEFT_CENTER,
        view.glyph,
        glyph_font,
        label_fg.to_egui(),
    );
    let name_w = glyph_x - gap - inner.min.x;
    if name_w > 0.0 {
        painter.text(
            egui::pos2(inner.min.x, y),
            egui::Align2::LEFT_CENTER,
            ellipsize(painter, view.name, &name_font, LogicalPx(name_w)),
            name_font,
            theme.text_on_active().to_egui(),
        );
    }
}
