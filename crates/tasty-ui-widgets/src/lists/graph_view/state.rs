//! 그래프 뷰 하나의 이동·배율·선택과 레이아웃 캐시.
//! 레이아웃 캐시는 식별자·간선·방향·치수를 비교하며 노드 상태만 바뀌면 좌표를 유지한다.
//! 조회 주기와 데이터 소스는 호출자가 가진다. 이 상태는 시간을 모른다.

use std::hash::{Hash as _, Hasher as _};
use std::sync::Arc;

use tasty_dag_layout::{GraphLayout, LayoutConfig, Orientation};
use tasty_type_geometry::length::LogicalPx;

use super::model::{GraphData, GraphEdgeData as _, GraphNodeData as _};

/// 줌 범위와 단위. 길이가 아니라 배율이라 `LogicalPx` 대상이 아니다.
pub const ZOOM_MIN: f32 = 0.2;
pub const ZOOM_MAX: f32 = 1.5;
pub const ZOOM_STEP: f32 = 0.1;
/// `fit` 의 상한 — 작은 그래프를 확대하지 않는다.
pub const ZOOM_FIT_MAX: f32 = 1.0;

/// 노드 LOD 3단계. 박스 크기는 tier 와 무관하게 고정이고 **내용만** 바뀐다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lod {
    /// 이름 + 상태 라벨 + duration.
    Full,
    /// 글리프 + 이름.
    Compact,
    /// 상태 채움만.
    Block,
}

impl Lod {
    pub fn of(zoom: f32) -> Self {
        if zoom >= 0.7 {
            Lod::Full
        } else if zoom >= 0.4 {
            Lod::Compact
        } else {
            Lod::Block
        }
    }
}

/// 방향 이름. 캐시 키와 자동 맞춤 키에 들어간다.
pub fn orientation_key(orientation: Orientation) -> &'static str {
    match orientation {
        Orientation::LeftRight => "left_right",
        Orientation::TopDown => "top_down",
    }
}

/// 캐시된 좌표를 읽으며 뷰 상태도 바꿀 수 있도록 Arc로 공유한다.
#[derive(Clone)]
struct CachedLayout {
    key: u64,
    layout: Arc<GraphLayout>,
}

/// 그래프 뷰 하나의 휘발성 상태. surface와 팝업이 같은 상태를 쓴다.
#[derive(Clone)]
pub struct GraphView {
    pub zoom: f32,
    /// 그래프 원점의 화면 오프셋(캔버스 좌상단 기준, logical px).
    pub offset: egui::Vec2,
    /// 선택된 노드 식별자.
    pub selected: Option<String>,
    /// 자동 맞춤을 적용한 그래프·방향·뷰포트 조합.
    fit_key: Option<String>,
    layout: Option<CachedLayout>,
    revealed: Option<String>,
    pending: Option<String>,
    pub(super) stop: Option<String>,
    pub(super) focus_card: bool,
    /// 한 노치에 못 미친 줌 휠 양(포인트). 고해상도 휠의 작은 입력을 모은다.
    wheel_zoom_rest: f32,
}

impl Default for GraphView {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            offset: egui::Vec2::ZERO,
            selected: None,
            fit_key: None,
            layout: None,
            revealed: None,
            pending: None,
            stop: None,
            focus_card: false,
            wheel_zoom_rest: 0.0,
        }
    }
}

impl GraphView {
    /// 현재 데이터에 대한 레이아웃. 그래프 **모양**이 그대로면 캐시를 돌려준다.
    pub fn layout<G: GraphData>(
        &mut self,
        graph: Option<&G>,
        cfg: &LayoutConfig,
    ) -> Arc<GraphLayout> {
        let key = shape_key(graph, cfg);
        if self.layout.as_ref().is_none_or(|c| c.key != key) {
            let layout = Arc::new(compute_layout(graph, cfg));
            self.layout = Some(CachedLayout { key, layout });
        }
        Arc::clone(
            &self
                .layout
                .as_ref()
                .expect("layout cache filled above")
                .layout,
        )
    }

    /// 같은 그래프·방향·32px 단위 뷰포트에서는 자동 맞춤을 한 번만 수행한다.
    pub fn take_fit(
        &mut self,
        graph_key: &str,
        orientation: Orientation,
        viewport: egui::Vec2,
    ) -> bool {
        let key = format!(
            "{graph_key}:{}:{}:{}",
            orientation_key(orientation),
            (viewport.x / 32.0).round() as i32,
            (viewport.y / 32.0).round() as i32
        );
        if self.fit_key.as_deref() == Some(key.as_str()) {
            return false;
        }
        self.fit_key = Some(key);
        true
    }

    /// 줌을 한 단계 바꾸되 `anchor`(캔버스 로컬 좌표) 아래의 그래프 점을 고정한다.
    pub fn zoom_by(&mut self, steps: f32, anchor: egui::Vec2) {
        let next = (self.zoom + steps * ZOOM_STEP).clamp(ZOOM_MIN, ZOOM_MAX);
        // 부동소수 누적으로 88.00001% 같은 값이 되지 않게 10% 격자에 맞춘다.
        let next = (next * 10.0).round() / 10.0;
        if (next - self.zoom).abs() < f32::EPSILON {
            return;
        }
        self.offset = anchor - (anchor - self.offset) / self.zoom * next;
        self.zoom = next;
    }

    /// 줌 휠 양(포인트)을 모아 `notch`마다 [`Self::zoom_by`]를 한 단계씩 부른다. 방향이 바뀌면 남은 양을 버린다.
    pub fn zoom_by_wheel(&mut self, points: f32, notch: f32, anchor: egui::Vec2) {
        if points == 0.0 || notch <= 0.0 {
            return;
        }
        if self.wheel_zoom_rest * points < 0.0 {
            self.wheel_zoom_rest = 0.0;
        }
        self.wheel_zoom_rest += points;
        let steps = (self.wheel_zoom_rest / notch).trunc();
        if steps != 0.0 {
            self.wheel_zoom_rest -= steps * notch;
            self.zoom_by(steps, anchor);
        }
    }

    /// 포인터가 캔버스를 떠나면 모으던 줌 휠 양을 버린다.
    pub fn reset_wheel_zoom(&mut self) {
        self.wheel_zoom_rest = 0.0;
    }

    /// Bounds of the cards and of the frames around them. Edge channels may extend beyond them.
    pub fn node_bounds(layout: &GraphLayout, size: egui::Vec2) -> egui::Rect {
        let cards = layout.nodes.iter().fold(egui::Rect::NOTHING, |r, n| {
            r.union(egui::Rect::from_min_size(
                egui::pos2(n.x.value(), n.y.value()),
                size,
            ))
        });
        layout.frames.iter().fold(cards, |r, f| {
            r.union(egui::Rect::from_min_size(
                egui::pos2(f.x.value(), f.y.value()),
                egui::vec2(f.w.value(), f.h.value()),
            ))
        })
    }

    pub fn fit_nodes(&mut self, bounds: egui::Rect, viewport: egui::Vec2, pad: LogicalPx) {
        if bounds.is_positive() {
            self.fit(bounds.size(), viewport, pad);
            self.offset -= bounds.min.to_vec2() * self.zoom;
        }
    }

    /// 카드가 보이도록 딱 한 번 이동한다. 선택과 확대율은 바꾸지 않는다.
    pub fn reveal_node(&mut self, id: &str) {
        self.pending = Some(id.to_owned());
        self.stop = Some(id.to_owned());
    }
    pub fn focus_node(&mut self, id: &str) {
        self.reveal_node(id);
        self.focus_card = true;
    }
    pub(super) fn pan_to_card(
        &mut self,
        layout: &GraphLayout,
        size: egui::Vec2,
        mut viewport: egui::Vec2,
        drawer_width: Option<LogicalPx>,
        margin: LogicalPx,
    ) {
        let Some(id) = self.pending.take() else {
            return;
        };
        let Some(n) = layout.nodes.iter().find(|n| n.id == id) else {
            return;
        };
        // 요청을 한 번만 처리하므로 애니메이션이 끝난 뒤의 폭을 쓴다.
        if self.selected.is_some()
            && let Some(width) = drawer_width
        {
            viewport.x -= width.value();
        }
        let pos = self.offset + egui::vec2(n.x.value(), n.y.value()) * self.zoom;
        for i in 0..2 {
            let lo = margin.value();
            let hi = (viewport[i] - lo - size[i] * self.zoom).max(lo);
            self.offset[i] += pos[i].clamp(lo, hi) - pos[i];
        }
    }

    /// Reveal only on selection or fit. Panning afterwards stays under user control.
    pub(super) fn reveal(&mut self, layout: &GraphLayout, card_width: f32, limit: Option<f32>) {
        let Some((id, right_limit)) = self.selected.as_deref().zip(limit) else {
            self.revealed = None;
            return;
        };
        if self.revealed.as_deref() == Some(id) {
            return;
        }
        if let Some(node) = layout.nodes.iter().find(|n| n.id == id) {
            let right = self.offset.x + (node.x.value() + card_width) * self.zoom;
            self.offset.x -= (right - right_limit).max(0.0);
            self.revealed = Some(id.to_owned());
        }
    }

    /// 그래프 전체가 들어오도록 줌/오프셋을 맞춘다.
    pub fn fit(&mut self, graph_size: egui::Vec2, viewport: egui::Vec2, padding: LogicalPx) {
        if graph_size.x <= 0.0 || graph_size.y <= 0.0 {
            return;
        }
        let padding = padding.value();
        let usable = viewport - egui::vec2(padding * 2.0, padding * 2.0);
        let k = (usable.x / graph_size.x)
            .min(usable.y / graph_size.y)
            .clamp(ZOOM_MIN, ZOOM_FIT_MAX);
        self.revealed = None;
        self.zoom = k;
        self.offset = egui::vec2(
            ((viewport.x - graph_size.x * k) / 2.0).max(padding),
            ((viewport.y - graph_size.y * k) / 2.0).max(padding),
        );
    }
}

fn compute_layout<G: GraphData>(graph: Option<&G>, cfg: &LayoutConfig) -> GraphLayout {
    let Some(graph) = graph else {
        return GraphLayout::default();
    };
    if let Some(layout) = graph.own_layout(cfg) {
        return layout;
    }
    let ids: Vec<String> = graph
        .nodes()
        .iter()
        .map(|n| n.node_id().to_string())
        .collect();
    let edges: Vec<(usize, usize)> = graph.edges().iter().map(|e| e.ends()).collect();
    match graph.run_shape() {
        Some(shape) => tasty_dag_layout::layout_run(&ids, &edges, shape, cfg),
        None => G::compute_layout(&ids, &edges, cfg),
    }
}

/// 상태를 제외한 레이아웃 캐시 키.
pub fn shape_key<G: GraphData>(graph: Option<&G>, cfg: &LayoutConfig) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::any::type_name::<G>().hash(&mut h);
    orientation_key(cfg.orientation).hash(&mut h);
    for px in [
        cfg.node_size.0,
        cfg.node_size.1,
        cfg.layer_gap,
        cfg.sibling_gap,
        cfg.component_gap,
        cfg.run.job_padding,
        cfg.run.job_head_height,
        cfg.run.lane_needs,
        cfg.run.lane_from_job,
        cfg.run.port_gap,
        cfg.run.frame_gap,
        cfg.run.lane_step,
    ] {
        px.value().to_bits().hash(&mut h);
    }
    if let Some(graph) = graph {
        graph.hash_shape(&mut h);
        graph.graph_key().hash(&mut h);
        for n in graph.nodes() {
            n.node_id().hash(&mut h);
        }
        for e in graph.edges() {
            let (from, to) = e.ends();
            from.hash(&mut h);
            to.hash(&mut h);
        }
        graph.run_shape().hash(&mut h);
    }
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lod_tiers_follow_zoom_thresholds() {
        assert_eq!(Lod::of(1.0), Lod::Full);
        assert_eq!(Lod::of(0.7), Lod::Full);
        assert_eq!(Lod::of(0.69), Lod::Compact);
        assert_eq!(Lod::of(0.4), Lod::Compact);
        assert_eq!(Lod::of(0.39), Lod::Block);
    }

    #[test]
    fn zoom_snaps_to_ten_percent_steps_and_clamps() {
        let mut v = GraphView::default();
        v.zoom_by(-1.0, egui::Vec2::ZERO);
        assert!((v.zoom - 0.9).abs() < 1e-6, "{}", v.zoom);
        for _ in 0..50 {
            v.zoom_by(-1.0, egui::Vec2::ZERO);
        }
        assert!((v.zoom - ZOOM_MIN).abs() < 1e-6, "{}", v.zoom);
        for _ in 0..50 {
            v.zoom_by(1.0, egui::Vec2::ZERO);
        }
        assert!((v.zoom - ZOOM_MAX).abs() < 1e-6, "{}", v.zoom);
    }

    #[test]
    fn zoom_keeps_the_anchor_point_fixed() {
        let mut v = GraphView {
            offset: egui::vec2(10.0, 20.0),
            ..GraphView::default()
        };
        let anchor = egui::vec2(100.0, 50.0);
        let before = (anchor - v.offset) / v.zoom;
        v.zoom_by(2.0, anchor);
        let after = (anchor - v.offset) / v.zoom;
        assert!((before - after).length() < 1e-3, "{before:?} vs {after:?}");
    }

    #[test]
    fn fit_never_magnifies_beyond_one_hundred_percent() {
        let mut v = GraphView::default();
        v.fit(
            egui::vec2(50.0, 20.0),
            egui::vec2(800.0, 600.0),
            LogicalPx(16.0),
        );
        assert!(v.zoom <= ZOOM_FIT_MAX + 1e-6, "{}", v.zoom);
    }

    #[test]
    fn fit_runs_once_per_workflow_direction_and_viewport_bucket() {
        let mut v = GraphView::default();
        let vp = egui::vec2(800.0, 600.0);
        let (lr, td) = (Orientation::LeftRight, Orientation::TopDown);
        assert!(v.take_fit("d:a", lr, vp));
        assert!(!v.take_fit("d:a", lr, vp));
        assert!(!v.take_fit("d:a", lr, vp + egui::vec2(1.0, 0.0)));
        assert!(v.take_fit("d:a", td, vp));
        assert!(v.take_fit("d:b", td, vp));
        assert!(v.take_fit("d:b", td, vp + egui::vec2(200.0, 0.0)));
    }
}

#[cfg(test)]
mod reveal_tests {
    use super::*;

    #[test]
    fn opening_a_drawer_pans_only_the_occluded_distance_once() {
        let layout =
            tasty_dag_layout::layout_dag(&["node".to_owned()], &[], &LayoutConfig::default());
        let mut view = GraphView {
            selected: Some("node".into()),
            zoom: 0.8,
            offset: egui::vec2(400.0, 15.0),
            ..GraphView::default()
        };
        let right = view.offset.x + (layout.nodes[0].x.value() + 168.0) * view.zoom;
        view.reveal(&layout, 168.0, Some(right - 48.0));
        assert_eq!(view.offset, egui::vec2(352.0, 15.0));
        view.offset.x += 20.0;
        view.reveal(&layout, 168.0, Some(right - 48.0));
        assert_eq!(view.offset.x, 372.0);
        assert_eq!(view.zoom, 0.8);
    }
    #[test]
    fn reveal_node_pans_both_axes_once_without_zoom() {
        let mut view = GraphView {
            zoom: 0.5,
            ..Default::default()
        };
        let mut layout = GraphLayout::default();
        layout.nodes.push(tasty_dag_layout::NodePosition {
            id: "a".into(),
            layer: 0,
            x: LogicalPx(400.),
            y: LogicalPx(200.),
        });
        let pan = |v: &mut GraphView| {
            v.pan_to_card(
                &layout,
                egui::vec2(100., 40.),
                egui::vec2(200., 100.),
                Some(LogicalPx(30.)),
                LogicalPx(8.),
            )
        };
        view.reveal_node("a");
        pan(&mut view);
        assert_eq!(view.offset, egui::vec2(-58., -28.));
        assert_eq!(view.zoom, 0.5);
        view.offset = egui::Vec2::ZERO;
        pan(&mut view);
        assert_eq!(view.offset, egui::Vec2::ZERO);
        view.selected = Some("a".into());
        view.reveal_node("a");
        pan(&mut view);
        assert_eq!(view.offset, egui::vec2(-88., -28.));
        assert_eq!(view.zoom, 0.5);
    }
}
