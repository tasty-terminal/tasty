//! Sidebar 의 tools 버튼 핸들러 — popup 열기.

use crate::state::MainViewState;

/// 버튼 위로 연다. 위치는 열 때 정해지므로 현재 플러그인 항목까지 포함한 메뉴 크기를 받는다.
pub(crate) fn open_tools_menu(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &crate::runtime::engine_read::EngineRead<'_>,
    btn_rect: egui::Rect,
    side: tasty_bay_layout::BaySide,
) {
    let payload = crate::adapters::ui::tools_menu::measure_on_open(ctx, state);
    let menu_size =
        crate::adapters::ui::tools_menu::tools_menu_current_size(state, engine, &payload);
    let pos = tools_menu_pos(btn_rect, menu_size, side);
    state.dispatch_intent(
        crate::intent::UiIntent::OpenPopup(
            crate::intent::OpenRequest::new(
                "tools_menu",
                crate::model::popup_kind::PopupScope::Window,
            )
            .at(pos)
            .focused()
            .with_payload(payload),
        )
        .from_user_menu("tools_button"),
    );
}

/// 도구 메뉴의 왼쪽 위. 메뉴 아래 끝이 버튼 위 끝에 닿는다. 왼쪽 변의 사이드바는 버튼 왼쪽 끝에, 오른쪽 변의 사이드바는
/// 버튼 오른쪽 끝에 맞춰 메뉴가 창 안쪽으로 열린다.
pub(crate) fn tools_menu_pos(
    btn_rect: egui::Rect,
    menu_size: egui::Vec2,
    side: tasty_bay_layout::BaySide,
) -> egui::Pos2 {
    let x = match side {
        tasty_bay_layout::BaySide::Right => btn_rect.max.x - menu_size.x,
        _ => btn_rect.min.x,
    };
    egui::pos2(x, btn_rect.min.y - menu_size.y)
}

#[cfg(test)]
mod tests {
    use tasty_bay_layout::BaySide;

    use super::tools_menu_pos;

    /// 왼쪽 사이드바는 버튼 왼쪽 끝, 오른쪽 사이드바는 버튼 오른쪽 끝에 맞춘다. 두 경우 모두 메뉴 아래 끝이 버튼 위 끝이다.
    #[test]
    fn the_tools_menu_lines_up_with_the_button_edge_toward_the_window() {
        let btn = egui::Rect::from_min_max(egui::pos2(1068.0, 600.0), egui::pos2(1268.0, 628.0));
        let menu = egui::vec2(240.0, 180.0);
        assert_eq!(
            tools_menu_pos(btn, menu, BaySide::Left),
            egui::pos2(1068.0, 420.0)
        );
        let right = tools_menu_pos(btn, menu, BaySide::Right);
        assert_eq!(right, egui::pos2(1028.0, 420.0));
        assert_eq!(right.x + menu.x, btn.max.x);
    }
}
