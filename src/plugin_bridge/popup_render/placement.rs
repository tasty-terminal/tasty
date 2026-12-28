//! 플러그인 팝업을 소속 범위와 창에 배치한다.

use egui::{Pos2, Rect, Vec2};

use super::{MeshSnap, SnapDisplay};
use crate::adapters::ui::LayoutContext;
use crate::adapters::ui::popup::{self, PopupManager, PopupScope, display};
use crate::plugin::manifest::PopupAnchor;

/// 표시 상태를 정하고 배치한다. 논리 범위가 숨으면 펼친 팝업도 그리지 않는다. 펼친 팝업은 배치 범위가
/// 창이고 창 가운데에 둔다. 창보다 크면 프레임을 창에 맞추고 내용은 필요 크기를 유지한다(`place_expanded`). 범위가 선언 크기보다 작으면 범위 안 보기 버튼
/// 프레임으로 접는다. `frames`는 라벨·아이콘 버튼 프레임 크기다.
pub(super) fn place_visible(
    snaps: Vec<MeshSnap>,
    layout: Option<&LayoutContext>,
    screen_rect: Rect,
    pointer_pos: Option<Pos2>,
    is_expanded: impl Fn(u64) -> bool,
    frames: (Vec2, Vec2),
) -> Vec<(MeshSnap, Rect)> {
    snaps
        .into_iter()
        .filter_map(|mut snap| {
            if !PopupManager::is_scope_visible(&snap.logical_scope, layout) {
                return None;
            }
            if is_expanded(snap.instance_id) {
                snap.scope = PopupScope::Window;
                snap.display = SnapDisplay::Expanded;
                // 프레임은 창에 맞추고 내용은 필요 크기를 유지한다(host 펼침과 같은 공용 함수).
                let size = snap.size + Vec2::new(0.0, popup::title_bar_height().value());
                let centered = Rect::from_center_size(screen_rect.center(), size).min;
                let placed = tasty_ui_widgets::place_expanded(screen_rect, centered, size);
                return Some((snap, placed.frame));
            }
            let scope_rect = (snap.scope != PopupScope::Window)
                .then(|| PopupManager::scope_rect(&snap.scope, layout))
                .flatten();
            let input = display::FitInput {
                scope_rect,
                fit: snap.layout.fit,
                scope_inset: snap.layout.scope_inset,
                needed: snap.size,
                anchor: (snap.anchor == PopupAnchor::Cursor)
                    .then_some(pointer_pos)
                    .flatten(),
            };
            let inset_cap = crate::theme::theme().spacing_sm.value();
            if let Some(frame) = display::collapse_placement(input, inset_cap, frames) {
                // 범위보다 큰 프레임은 범위 안에서만 그리므로 포인터 상자도 그 부분이다.
                let shown = scope_rect.map_or(frame.rect, |scope| frame.rect.intersect(scope));
                snap.display = SnapDisplay::Collapsed(frame);
                return Some((snap, shown));
            }
            let rect = place_popup(
                snap.anchor,
                &snap.scope,
                snap.size,
                layout,
                screen_rect,
                pointer_pos,
            )?;
            Some((snap, rect))
        })
        .collect()
}

/// 범위가 보이지 않으면 None을 반환한다. 경계는 호스트 팝업과 같은 scope_bounds를 쓰며
/// surface 안쪽 여백은 spacing_sm으로 정한다.
fn place_popup(
    anchor: PopupAnchor,
    scope: &PopupScope,
    size: Vec2,
    layout: Option<&LayoutContext>,
    screen_rect: Rect,
    pointer_pos: Option<Pos2>,
) -> Option<Rect> {
    if !PopupManager::is_scope_visible(scope, layout) {
        return None;
    }
    let bounds = PopupManager::scope_bounds(
        scope,
        layout,
        screen_rect,
        crate::theme::theme().spacing_sm.value(),
    );
    // GPU에서 합성하는 콘텐츠는 egui layer clip만으로 잘리지 않으므로 크기도 경계 안으로 줄인다.
    let size = Vec2::new(size.x.min(bounds.width()), size.y.min(bounds.height()));
    let pos = clamp_to_bounds(anchor_pos(anchor, size, bounds, pointer_pos), size, bounds);
    Some(Rect::from_min_size(pos, size))
}

fn clamp_to_bounds(pos: Pos2, size: Vec2, bounds: Rect) -> Pos2 {
    egui::pos2(
        pos.x
            .clamp(bounds.min.x, (bounds.max.x - size.x).max(bounds.min.x)),
        pos.y
            .clamp(bounds.min.y, (bounds.max.y - size.y).max(bounds.min.y)),
    )
}

// 가운데 정렬은 화면이 아닌 소속 범위를 기준으로 한다.
fn anchor_pos(anchor: PopupAnchor, size: Vec2, bounds: Rect, pointer_pos: Option<Pos2>) -> Pos2 {
    let centered = egui::pos2(
        bounds.center().x - size.x / 2.0,
        bounds.center().y - size.y / 2.0,
    );
    match anchor {
        PopupAnchor::ScreenCenter => centered,
        PopupAnchor::Cursor => pointer_pos.unwrap_or(centered),
        // 대상을 다시 찾지 않고 바인딩된 scope의 중앙을 사용한다.
        PopupAnchor::ActiveSurfaceCenter => centered,
    }
}
