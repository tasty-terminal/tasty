//! 저장된 원격 행을 연결하지 못한 이유를 알리는 사이드바 행 표지.
//! 툴팁 문자열은 호출자가 주입한다.

use tasty_type_appearance::theme::Theme;

use crate::controls::tooltip::{Tooltip, tooltip_hover_delay_elapsed};

/// 워크스페이스 행 끝 칸의 거절 표지 한 변 길이.
pub fn attach_refusal_mark_size(theme: &Theme) -> f32 {
    theme.icon_glyph_size_sm.value()
}

/// 워크스페이스 행 끝 칸에 경고 글리프를 놓고 hover 때 `tooltip`(대상과 이유)을 보인다.
/// 클릭은 받지 않는다. 행이 활성이든 아니든 같은 모양이다.
pub fn attach_refusal_mark(ui: &mut egui::Ui, theme: &Theme, tooltip: &str) -> egui::Response {
    let resp = paint_attach_refusal_mark(ui, theme);
    let rect = resp.rect;
    if tooltip_hover_delay_elapsed(ui.ctx(), theme, resp.id, resp.hovered()) {
        Tooltip::new(tooltip)
            .above_end(ui.ctx(), theme, rect)
            .id_source(resp.id)
            .show(ui, theme, rect);
    }
    resp
}

/// 클릭 가능한 카드 안에서는 카드 등록 뒤에 이 영역의 툴팁을 붙인다.
pub fn paint_attach_refusal_mark(ui: &mut egui::Ui, theme: &Theme) -> egui::Response {
    let size = attach_refusal_mark_size(theme);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    tasty_icons::ALERT_TRIANGLE
        .image(size, theme.attach_refusal_glyph().to_egui())
        .paint_at(ui, rect);
    resp
}
