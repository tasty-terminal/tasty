//! workflow 카드·엣지를 공통 그래프 캔버스에 주입하는 painter.
//! 캔버스 자체(이동·배율·선택·꺾인선·미니맵)는 `tasty_ui_widgets::draw_graph_canvas`가 그린다.

use tasty_dag_layout::FrameEdgeTarget;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    EdgeInk, GraphFrameVisual, GraphNodeVisual, GraphPainter, JobFrameView, paint_job_frame,
};

use super::model::{
    EdgeSelection, RunData, WorkflowEdgeData, WorkflowGraphData, WorkflowNodeData, WorkflowRelation,
};
use super::node::paint_node;

/// 한 프레임의 workflow painter. 사이클 노드와 시각은 프레임마다 정한다.
pub struct WorkflowPainter<'a> {
    /// duration 계산 기준 시각(epoch ms).
    now_ms: u64,
    cycle: std::collections::HashSet<String>,
    /// 실행의 job 층. 틀과 job 선이 읽는다.
    run: Option<&'a RunData>,
}

impl<'a> WorkflowPainter<'a> {
    pub fn new(graph: &'a WorkflowGraphData, now_ms: u64) -> Self {
        Self {
            now_ms,
            cycle: cycle_set(graph),
            run: graph.run.as_ref(),
        }
    }
}

impl GraphPainter<WorkflowGraphData> for WorkflowPainter<'_> {
    fn dimmed_nodes(&self, graph: &WorkflowGraphData) -> Vec<bool> {
        dead_path(graph)
    }

    fn edge_dimmed(&self, _graph: &WorkflowGraphData, edge: &WorkflowEdgeData) -> bool {
        edge.selection.is_some_and(EdgeSelection::is_dimmed)
    }

    fn edge_ink(
        &self,
        theme: &Theme,
        edge: &WorkflowEdgeData,
        dim: bool,
        highlight: bool,
    ) -> EdgeInk {
        // 선택된 전이 경로만 굵게 그린다.
        let width = if edge.selection == Some(EdgeSelection::Selected) {
            theme.workflow_edge_selected_width()
        } else {
            theme.workflow_edge_width()
        };
        EdgeInk {
            color: edge_ink(theme, edge.relation, dim, highlight).to_egui(),
            width,
            dash: edge.relation.dash(),
        }
    }

    fn paint_node(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        theme: &Theme,
        rect: egui::Rect,
        node: &WorkflowNodeData,
        vis: &GraphNodeVisual,
    ) {
        let in_cycle = self.cycle.contains(&node.id);
        paint_node(ui, painter, theme, rect, node, vis, self.now_ms, in_cycle);
    }

    fn hover_text(&self, node: &WorkflowNodeData) -> String {
        node.hover_text(self.now_ms)
    }

    fn minimap_color(&self, theme: &Theme, node: &WorkflowNodeData) -> egui::Color32 {
        if node.status.is_dimmed() {
            theme.workflow_minimap_node_dim()
        } else {
            super::node::node_colors(theme, node).0
        }
        .to_egui()
    }

    fn frame_edge_ink(
        &self,
        theme: &Theme,
        graph: &WorkflowGraphData,
        from: usize,
        to: FrameEdgeTarget,
        highlight: bool,
    ) -> EdgeInk {
        // needs 는 job 이 job 을 기다리는 선이라 depends_on 모양이고, 결과를 읽는 선은 FromJob 이다.
        let (relation, dim) = match to {
            FrameEdgeTarget::Frame(job) => (
                WorkflowRelation::DependsOn,
                self.run.is_some_and(|run| run.needs_blocked(from, job)),
            ),
            // 실패한 job 의 결과도 읽으므로, 읽는 task 가 돌지 않을 때만 흐리다.
            FrameEdgeTarget::Node(node) => (
                WorkflowRelation::FromJob,
                graph.nodes.get(node).is_some_and(|n| n.status.is_dimmed()),
            ),
        };
        EdgeInk {
            color: edge_ink(theme, relation, dim, highlight).to_egui(),
            width: theme.workflow_edge_width(),
            dash: relation.dash(),
        }
    }

    fn paint_frame(
        &self,
        painter: &egui::Painter,
        theme: &Theme,
        rect: egui::Rect,
        frame: usize,
        vis: &GraphFrameVisual,
    ) {
        let Some(job) = self.run.and_then(|run| run.jobs.get(frame)) else {
            return;
        };
        let label = job.status_label();
        let view = JobFrameView {
            name: &job.id,
            tone: job.status.tone(),
            glyph: job.status.glyph(),
            label: &label,
        };
        paint_job_frame(painter, theme, rect, &view, vis);
    }

    fn frame_hover_text(&self, frame: usize) -> String {
        self.run
            .map(|run| run.hover_text(frame))
            .unwrap_or_default()
    }
}

/// 엣지 잉크. 선택 노드의 강조색이 가장 앞서고, 쓸 수 없는 경로는 관계 색을 버린 `workflow-edge-dim` 실선 잉크다.
/// 관계는 그대로 그리는 파선 무늬가 알린다.
fn edge_ink(
    theme: &Theme,
    relation: WorkflowRelation,
    dim: bool,
    highlight: bool,
) -> tasty_type_appearance::color::HexColor {
    if highlight {
        return theme.workflow_edge_highlight();
    }
    if dim {
        return theme.workflow_edge_dim();
    }
    match relation {
        WorkflowRelation::DependsOn => theme.workflow_edge_depends(),
        WorkflowRelation::Fallback => theme.workflow_edge_fallback(),
        WorkflowRelation::Reduce => theme.workflow_edge_reduce(),
        WorkflowRelation::Binding => theme.workflow_edge_binding(),
        WorkflowRelation::Transition => theme.workflow_edge_transition(),
        WorkflowRelation::FromJob => theme.workflow_edge_from_job(),
    }
}

/// 실패·취소·스킵 노드의 하류 중 흐리게 표시할 노드를 고른다.
/// fallback 연결과 종료된 노드는 제외하며, 실제 실행 가능 여부를 판정하는 함수는 아니다.
fn dead_path(graph: &WorkflowGraphData) -> Vec<bool> {
    let mut dead = vec![false; graph.nodes.len()];
    for (i, n) in graph.nodes.iter().enumerate() {
        if n.status.kills_outgoing() {
            dead[i] = true;
        }
    }
    // 반복 횟수를 노드 수로 제한해 순환 관계에서도 종료한다.
    for _ in 0..graph.nodes.len() {
        let mut changed = false;
        for e in &graph.edges {
            if e.relation == WorkflowRelation::Fallback {
                continue;
            }
            if dead[e.from] && !dead[e.to] && !graph.nodes[e.to].status.is_terminal() {
                dead[e.to] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for (i, n) in graph.nodes.iter().enumerate() {
        if n.status.is_terminal() {
            dead[i] = false;
        }
    }
    dead
}

fn cycle_set(graph: &WorkflowGraphData) -> std::collections::HashSet<String> {
    graph
        .cycle
        .as_ref()
        .map(|ids| ids.iter().cloned().collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selected_node_highlight_wins_over_the_dead_path_ink() {
        let th = tasty_themes::mocha_fallback();
        let t = WorkflowRelation::Transition;
        assert_eq!(edge_ink(&th, t, true, true), th.workflow_edge_highlight());
        assert_eq!(edge_ink(&th, t, true, false), th.workflow_edge_dim());
        assert_eq!(
            edge_ink(&th, t, false, false),
            th.workflow_edge_transition()
        );
    }
}
