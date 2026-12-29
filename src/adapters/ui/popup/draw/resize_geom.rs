//! 팝업 테두리 리사이즈의 기하: 잡은 변 판정, 테두리 띠, 커서, 접힘 경계 멈춤.

use super::super::{PopupInstanceId, PopupManager, PopupResizeHandle, ResizeEdges};

impl PopupManager {
    /// 팝업을 이동하거나 크기를 조절하는 중인지.
    pub(crate) fn pointer_interaction_active(&self) -> bool {
        self.popups
            .iter()
            .any(|p| p.dragging || p.resizing.is_some())
    }

    /// 포인터가 잡을 수 있는 크기 조절 자리가 그립인지. 테두리로 크기를 바꾸는 팝업과 이미 닫힌 팝업은 거짓이다.
    pub(super) fn is_grip_only(&self, hovered: Option<(PopupInstanceId, ResizeEdges)>) -> bool {
        hovered
            .and_then(|(iid, _)| self.instance(iid))
            .is_some_and(|p| matches!(p.arrange.resize_handle, PopupResizeHandle::Grip { .. }))
    }
}

/// 포인터가 있는 테두리를 반환한다. 계산은 egui 좌표를 사용한다.
pub(in super::super) fn resize_edges_at(
    rect: egui::Rect,
    pos: egui::Pos2,
    band: f32,
) -> Option<ResizeEdges> {
    let left = pos.x <= rect.min.x + band;
    let right = pos.x >= rect.max.x - band;
    let top = pos.y <= rect.min.y + band;
    let bottom = pos.y >= rect.max.y - band;
    if left || right || top || bottom {
        Some(ResizeEdges {
            left,
            right,
            top,
            bottom,
        })
    } else {
        None
    }
}

/// 사각형 안쪽 네 변의 `band` 폭 띠. 모서리는 두 띠가 겹친다.
pub(super) fn resize_bands(rect: egui::Rect, band: f32) -> [egui::Rect; 4] {
    let (min, max) = (rect.min, rect.max);
    [
        egui::Rect::from_min_max(min, egui::pos2(max.x, min.y + band)),
        egui::Rect::from_min_max(egui::pos2(min.x, max.y - band), max),
        egui::Rect::from_min_max(min, egui::pos2(min.x + band, max.y)),
        egui::Rect::from_min_max(egui::pos2(max.x - band, min.y), max),
    ]
}

fn edge_band_id(popup_iid: PopupInstanceId, side: usize) -> egui::Id {
    egui::Id::unique("popup.resize_edge")
        .with(popup_iid)
        .with(side)
}

pub(super) fn grip_id(popup_iid: PopupInstanceId) -> egui::Id {
    egui::Id::unique("popup.resize_grip").with(popup_iid)
}

/// 지금 포인터 자리를 누르면 이 팝업의 크기 조절이 시작되는지. 누름을 시작할 때와 같은 기준이다: 손잡이가 드래그를
/// 갖고 그 자리의 클릭을 가진 콘텐츠 위젯이 없거나, 누름을 가질 위젯이 아예 없다. 그립은 클릭 위젯과 겹쳐도 이긴다.
pub(super) fn press_would_resize(ctx: &egui::Context, popup_iid: PopupInstanceId) -> bool {
    let (click, drag) =
        ctx.viewport(|vp| (vp.hits.click.is_some(), vp.hits.drag.as_ref().map(|w| w.id)));
    match drag {
        Some(id) if id == grip_id(popup_iid) => true,
        Some(id) => !click && (0..4).any(|side| id == edge_band_id(popup_iid, side)),
        None => !click,
    }
}

/// 테두리 띠를 위젯으로 등록하고, 그중 하나가 누름을 가졌는지 돌려준다. 띠는 콘텐츠 여백 바깥까지 닿으므로
/// 팝업 사각형으로 자른다. 클릭만 감지하는 콘텐츠 위젯(버튼)이 포인터 바로 아래에 있으면 egui는 클릭을 그
/// 위젯에, 드래그를 띠에 함께 준다. 그 누름은 버튼 것이라 띠의 누름으로 세지 않는다.
pub(super) fn interact_edge_bands(
    ui: &mut egui::Ui,
    bands: &[egui::Rect; 4],
    popup_rect: egui::Rect,
    popup_iid: PopupInstanceId,
) -> bool {
    ui.set_clip_rect(popup_rect);
    let mut pressed = false;
    for (i, band) in bands.iter().enumerate() {
        pressed |= ui
            .interact(*band, edge_band_id(popup_iid, i), egui::Sense::drag())
            .is_pointer_button_down_on();
    }
    let click_taken = ui.ctx().viewport(|vp| vp.hits.click.is_some());
    pressed && !click_taken
}

/// 잡은 변만 `most` 크기를 넘지 않게 멈춘다. 잡지 않은 변은 그 자리에 남는다.
pub(super) fn stop_grabbed_edges(
    min: &mut egui::Pos2,
    max: &mut egui::Pos2,
    edges: ResizeEdges,
    most: egui::Vec2,
) {
    if edges.left {
        min.x = min.x.max(max.x - most.x);
    }
    if edges.right {
        max.x = max.x.min(min.x + most.x);
    }
    if edges.top {
        min.y = min.y.max(max.y - most.y);
    }
    if edges.bottom {
        max.y = max.y.min(min.y + most.y);
    }
}

/// 잡은 엣지 조합 → 리사이즈 커서. 모서리는 대각선, 단일 엣지는 수평/수직.
pub(super) fn resize_cursor(e: ResizeEdges) -> egui::CursorIcon {
    use egui::CursorIcon as C;
    match (e.left, e.right, e.top, e.bottom) {
        (true, _, true, _) => C::ResizeNwSe, // top-left
        (_, true, _, true) => C::ResizeNwSe, // bottom-right
        (_, true, true, _) => C::ResizeNeSw, // top-right
        (true, _, _, true) => C::ResizeNeSw, // bottom-left
        (true, _, _, _) | (_, true, _, _) => C::ResizeHorizontal,
        (_, _, true, _) | (_, _, _, true) => C::ResizeVertical,
        _ => C::Default,
    }
}
