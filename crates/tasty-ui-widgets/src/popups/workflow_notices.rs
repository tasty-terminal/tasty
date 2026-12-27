//! workflow 목록 위의 안내 줄. 본체 workflow 목록 popup 과 갤러리가 함께 호출한다.

use tasty_type_appearance::theme::Theme;

use crate::margin_sym;

/// 안내마다 한 문단을 caption 으로 적고 폭에서 줄바꿈한다. 안내 띠의 아래 끝을 돌려준다. 안내가 없으면 자리를
/// 차지하지 않고 `None` 이다.
pub fn workflow_notices(ui: &mut egui::Ui, theme: &Theme, notices: &[String]) -> Option<f32> {
    if notices.is_empty() {
        return None;
    }
    let band = egui::Frame::NONE
        .inner_margin(margin_sym(theme.spacing_md, theme.spacing_xs))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
            for notice in notices {
                let text = egui::RichText::new(notice)
                    .size(theme.font_size_caption.value())
                    .color(theme.text_secondary().to_egui());
                ui.add(egui::Label::new(text).wrap());
            }
        });
    Some(band.response.rect.bottom())
}
