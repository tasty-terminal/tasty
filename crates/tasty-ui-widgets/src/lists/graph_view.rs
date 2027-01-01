//! 데이터 소스와 무관한 공통 그래프 뷰. workflow 그래프와 child 그래프가 같이 쓴다.
//!
//! 계층: 데이터([`GraphData`]) → 레이아웃([`GraphView::layout`], `tasty-dag-layout`) →
//! 캔버스([`draw_graph_canvas`]: 점 격자·꺾인선·화살촉·선택 링·미니맵·줌 클러스터·LOD 칩) →
//! 선택([`GraphView::selected`]) → 상세 자리([`graph_with_drawer`]) → 틀([`GraphFrame`]).
//! 카드 내용·간선 잉크는 [`GraphPainter`]로, 상세 내용은 클로저로 받는다.
//! workflow 카드([`paint_workflow_card`])는 본체 workflow painter와 갤러리 workflow 표본이 같이 부른다.
//! 노드 의미·문구·조회 주기는 호출자가 가진다. 계약은 docs/architecture/ui-widgets-crate.md.

mod canvas;
mod chrome;
mod frame;
mod job_frame;
mod model;
mod state;
mod wait_answer;
mod workflow_card;
pub use wait_answer::{
    WaitAnswer, WaitBlock, WaitDraft, WaitEvent, WaitNotice, WaitPreview, WaitResponse,
};

pub use canvas::{
    EdgeInk, FrameVisual, GraphCanvasProps, GraphNavigation, GraphPainter, NodeVisual, Transform,
    draw_graph_canvas, ellipsize, frame_header_rect, orthogonalize, paint_arrow, paint_edge_line,
    paint_selection_ring, round_corners, text_width,
};
pub use chrome::{
    GRAPH_NARROW_HEADER, GRAPH_POPUP_MINIMUM, GraphChromeAction, GraphChromeLabels, GraphMinimap,
    draw_zoom_cluster, paint_graph_minimap, paint_lod_chip, zoom_cluster_rect, zoom_cluster_size,
};
pub(crate) use frame::drawer_heading_focus;
pub use frame::{
    GraphDrawerSplit, GraphFrame, drawer_body, drawer_heading, drawer_log_block, drawer_mono_row,
    drawer_output_cut, drawer_prose_block, drawer_row, drawer_section, drawer_text_block,
    drop_size, graph_with_drawer, paint_drawer_divider,
};
pub use job_frame::{JobFrameView, paint_job_frame, run_layout_config};
pub use model::{
    EdgeLink, GraphData, GraphEdgeData, GraphNodeData, GraphNodeKind, machine_scoped_id,
};
pub use state::{
    GraphView, Lod, ZOOM_FIT_MAX, ZOOM_MAX, ZOOM_MIN, ZOOM_STEP, orientation_key, shape_key,
};
pub use workflow_card::{
    WorkflowCardView, WorkflowStatus, paint_workflow_card, workflow_card_colors,
    workflow_kind_icon, workflow_status_border, workflow_status_colors,
};
