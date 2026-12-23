//! workflow 노드를 공통 workflow 카드(`tasty_ui_widgets::paint_workflow_card`)로 그린다.
//! 상태 라벨·소요 시간 같은 문구는 여기서 번역해 넘긴다.

use tasty_type_appearance::color::HexColor;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    GraphLod, GraphNodeVisual, WorkflowCardView, paint_workflow_card, workflow_card_colors,
};

pub use tasty_ui_widgets::workflow_status_colors as status_colors;

use super::model::{WorkflowNodeData, node_duration};

/// 노드 한 장의 (바 색, 배경, 라벨 색). 입력 대기는 상태 대신 needs-input 색 전체를 쓴다.
pub fn node_colors(theme: &Theme, node: &WorkflowNodeData) -> (HexColor, HexColor, HexColor) {
    workflow_card_colors(theme, node.status, node.needs_input())
}

/// 화면 좌표의 카드에 내용을 그린다. Ui는 아이콘 텍스처에, painter는 나머지에 사용한다.
/// `now_ms`는 duration 계산 기준 시각(epoch ms)다.
pub fn paint_node(
    ui: &egui::Ui,
    painter: &egui::Painter,
    theme: &Theme,
    rect: egui::Rect,
    node: &WorkflowNodeData,
    vis: &GraphNodeVisual,
    now_ms: u64,
) {
    // 상태 문구와 시간은 가장 자세한 단계에서만 카드에 실린다.
    let full = vis.lod == GraphLod::Full;
    let status_label = if full {
        node.status_label(now_ms)
    } else {
        String::new()
    };
    let duration = if full {
        node_duration(node, now_ms)
    } else {
        None
    };
    let card = WorkflowCardView {
        name: &node.name,
        status: node.status,
        awaiting: node.needs_input(),
        command_kind: node.command_kind.as_deref().unwrap_or_default(),
        glyph: node.glyph(),
        status_label: &status_label,
        duration: duration.as_deref(),
    };
    paint_workflow_card(ui, painter, theme, rect, &card, vis);
}
