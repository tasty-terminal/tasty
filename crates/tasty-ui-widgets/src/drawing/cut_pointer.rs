//! 범위로 잘린 버튼의 포인터 판정.

use egui::response::Flags;

/// `clip`으로 잘린 변 바깥의 포인터를 이 버튼의 것으로 치지 않는다. egui 는 바로 닿은 위젯이 없으면 가까운 위젯에
/// hover·누름을 주므로, 잘려 안 보이는 자리에서도 버튼이 반응할 수 있다. 잘리지 않은 변은 egui 판정을 그대로 둔다.
///
/// hover 와 눌린 모양은 이번 프레임의 마지막 포인터 자리로 정한다. 왼쪽 클릭은 누름과 그 짝인 뗌 사건의 자리가 모두
/// 안쪽이어야 남고, 뗀 뒤의 이동이나 새 누름은 보지 않는다. 키와 접근성으로 누른 것은 건드리지 않는다.
pub(crate) fn drop_cut_pointer(ui: &egui::Ui, resp: &mut egui::Response, clip: Option<egui::Rect>) {
    let Some(clip) = clip else {
        return;
    };
    let on_shown = |pos: egui::Pos2| {
        let rect = resp.rect;
        (rect.min.x >= clip.min.x || pos.x >= clip.min.x)
            && (rect.min.y >= clip.min.y || pos.y >= clip.min.y)
            && (rect.max.x <= clip.max.x || pos.x <= clip.max.x)
            && (rect.max.y <= clip.max.y || pos.y <= clip.max.y)
    };
    // 아직 떼지 않은 왼쪽 누름의 자리가 안쪽이었는지. 뗄 때까지 프레임을 넘겨 기억한다.
    let key = resp.id.with("pressed_on_shown");
    let mut press: Option<bool> = ui.data(|d| d.get_temp(key)).flatten();
    // 이번 프레임에 왼쪽 버튼을 뗐으면, 누름과 뗌이 모두 안쪽인 짝이 있었는지.
    let mut released: Option<bool> = None;
    let pointer_out = ui.input(|i| {
        for event in &i.raw.events {
            if let egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                ..
            } = event
            {
                if *pressed {
                    press = Some(on_shown(*pos));
                } else {
                    let inside = press.take() == Some(true) && on_shown(*pos);
                    released = Some(inside || released == Some(true));
                }
            }
        }
        i.pointer.interact_pos().is_some_and(|pos| !on_shown(pos))
    });
    ui.data_mut(|d| d.insert_temp(key, press));
    if pointer_out {
        resp.flags.remove(Flags::HOVERED | Flags::CONTAINS_POINTER);
    }
    if pointer_out || press == Some(false) {
        resp.flags
            .remove(Flags::LONG_TOUCHED | Flags::IS_POINTER_BUTTON_DOWN_ON);
    }
    if released == Some(false) {
        resp.flags.remove(Flags::CLICKED);
    }
}
