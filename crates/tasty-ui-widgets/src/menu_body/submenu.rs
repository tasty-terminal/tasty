//! 하위 메뉴 상자의 자리와 그리기.

use tasty_egui_theme::overlay_edge;
use tasty_type_appearance::theme::Theme;

/// 하위 상자를 놓을 자리.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuRoom {
    /// 테두리를 포함한 상자가 들어갈 자리. 메뉴가 쓰는 자리와 같다.
    pub rect: egui::Rect,
    /// 상자와 그림자를 자르는 범위.
    pub clip: egui::Rect,
}

/// 하위 상자의 왼쪽 위. `parent`는 부모 상자의 바깥 사각형, `row_top`은 부모 행의 위쪽이다. 첫 행이 부모 행과 나란하고,
/// 두 상자는 테두리 하나만큼 겹친다. 오른쪽에 들지 않으면 왼쪽에 놓고, 어느 쪽에도 들지 않으면 넓은 쪽에서 `room` 안으로
/// 옮긴다.
pub(super) fn place(
    parent: egui::Rect,
    row_top: f32,
    size: egui::Vec2,
    room: egui::Rect,
    ring: f32,
    border: f32,
) -> egui::Pos2 {
    let right = parent.right() - border;
    let left = parent.left() + border - size.x;
    let takes_right = right + size.x <= room.right()
        || (left < room.left() && room.right() - right >= parent.left() + border - room.left());
    let x = if takes_right { right } else { left };
    egui::pos2(
        x.min(room.right() - size.x).max(room.left()),
        (row_top - ring - border)
            .min(room.bottom() - size.y)
            .max(room.top()),
    )
}

/// `at`이 `from`과 하위 상자 `sub`의 가까운 두 모서리가 이루는 삼각형 안에 있는지. 하위 상자가 `own`의 어느 쪽에 있는지는
/// 두 상자의 가운데로 정한다. 떠난 자리가 하위 상자의 가까운 변과 한 세로선에 있으면 삼각형은 그 선의 한 토막이다.
pub(super) fn heads_for(
    at: egui::Pos2,
    from: egui::Pos2,
    own: egui::Rect,
    sub: egui::Rect,
) -> bool {
    let x = if sub.center().x >= own.center().x {
        sub.left()
    } else {
        sub.right()
    };
    let corners = [from, egui::pos2(x, sub.top()), egui::pos2(x, sub.bottom())];
    let side =
        |a: egui::Pos2, b: egui::Pos2| (at.x - b.x) * (a.y - b.y) - (a.x - b.x) * (at.y - b.y);
    let sides = [
        side(corners[0], corners[1]),
        side(corners[1], corners[2]),
        side(corners[2], corners[0]),
    ];
    if sides.iter().all(|side| *side == 0.0) {
        let (top, bottom) = (sub.top().min(from.y), sub.bottom().max(from.y));
        return (top..=bottom).contains(&at.y);
    }
    !(sides.iter().any(|s| *s < 0.0) && sides.iter().any(|s| *s > 0.0))
}

/// 바깥 사각형이 `rect`인 메뉴 상자의 배경·테두리·그림자를 그린다.
pub fn paint_menu_box(
    painter: &egui::Painter,
    th: &Theme,
    rect: egui::Rect,
    edge: overlay_edge::BoxEdge,
) {
    let border = th.border_width.value();
    let body = rect.shrink(border);
    let radius = edge.radius(th, th.menu_radius()).value();
    let shadow = edge.shadow(th, th.shadow_popover()).to_egui();
    painter.add(shadow.as_shape(body, radius));
    painter.rect_filled(body, radius, th.menu_bg().to_egui());
    painter.rect_stroke(
        body,
        radius,
        egui::Stroke::new(border, th.menu_border().to_egui()),
        egui::StrokeKind::Outside,
    );
}

/// 바깥 사각형이 `rect`인 하위 상자를 자기 레이어에 그리고, 안쪽 여백을 뺀 자리에서 `add`를 부른다. 바로 나타난다.
pub(super) fn show<R>(
    ctx: &egui::Context,
    th: &Theme,
    id: egui::Id,
    parent: egui::LayerId,
    rect: egui::Rect,
    clip: egui::Rect,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> (egui::LayerId, R) {
    let area = || {
        egui::Area::new(id)
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .default_size(rect.size())
            .movable(false)
            .sense(egui::Sense::hover())
            .constrain_to(clip)
            .constrain(false)
            .fade_in(false)
    };
    // 새 Area의 첫 그리기는 크기만 재는 보이지 않는 그리기다. 크기를 먼저 등록해 연 패스부터 보인다.
    if egui::AreaState::load(ctx, id).is_none_or(|state| state.size.is_none()) {
        area()
            .interactable(false)
            .show(ctx, |ui| ui.set_min_size(rect.size()));
    }
    let edge = overlay_edge::edge_for(
        rect,
        overlay_edge::opaque_parent(ctx),
        &overlay_edge::opaque_pages(ctx),
    );
    let drawn = area().interactable(true).show(ctx, |ui| {
        ui.set_min_size(rect.size());
        paint_menu_box(ui.painter(), th, rect, edge);
        let body = rect.shrink(th.border_width.value());
        let mut inner = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("menu_body")
                .max_rect(body.shrink(th.popup_content_margin().value()))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        tasty_egui_theme::apply_raised_scrollbar(th, inner.visuals_mut());
        inner.set_clip_rect(body.intersect(ui.clip_rect()));
        add(&mut inner)
    });
    let layer = drawn.response.layer_id;
    overlay_edge::record_menu_box(ctx, parent, layer, edge);
    (layer, drawn.inner)
}
