//! 내보내기와 가져오기 버튼이 있는 진입 화면.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{Button, ButtonVariant, ControlSize};

use crate::adapters::ui::chrome::icons;

use super::paint::glyph_at;

/// 아이콘·제목·설명·버튼과 해당 작업의 실패 안내를 표시한다.
/// 실패 안내의 재시도를 사용하는 동안 기존 버튼은 비활성화한다.
/// `busy`가 있으면 버튼은 라벨과 폭을 유지하고 왼쪽에 진행 표시와 그 문구를 둔다.
// reason: jsx `IeActionRow` 의 prop(glyph · title · desc · action · notice)을 그대로 받는다 —
// 묶으면 두 호출부가 같은 구조체를 채우는 코드만 늘어난다.
#[allow(clippy::too_many_arguments)]
pub(super) fn action_row(
    ui: &mut egui::Ui,
    th: &Theme,
    glyph: icons::Icon,
    title: &str,
    desc: &str,
    button: &str,
    variant: ButtonVariant,
    enabled: bool,
    busy: Option<&str>,
    notice: Option<&mut dyn FnMut(&mut egui::Ui)>,
) -> bool {
    let mut clicked = false;
    egui::Frame::new()
        .fill(th.surface_raised().to_egui())
        .stroke(egui::Stroke::new(
            th.border_width.value(),
            th.border_strong().to_egui(),
        ))
        .corner_radius(th.corner_radius.value())
        .inner_margin(tasty_ui_widgets::margin_all(th.spacing_md))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = th.spacing_sm.value();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = th.spacing_md.value();
                glyph_at(
                    ui,
                    glyph,
                    th.icon_glyph_size_md,
                    th.text_muted_raised().to_egui(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    let response = Button::new(button)
                        .variant(variant)
                        .size(ControlSize::Sm)
                        .enabled(enabled)
                        .show(ui, th);
                    clicked = response.clicked();
                    if let Some(word) = busy {
                        let size = th.icon_glyph_size_sm.value();
                        ui.allocate_ui_with_layout(
                            egui::vec2(
                                tasty_ui_widgets::busy_caption_width(ui, th, word, size),
                                response.rect.height(),
                            ),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                tasty_ui_widgets::busy_caption_in_ink(
                                    ui,
                                    th,
                                    word,
                                    size,
                                    th.text_muted_raised().to_egui(),
                                );
                            },
                        );
                    }
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y =
                            tasty_ui_widgets::tokens::STRUCT_GAP_2.value();
                        ui.label(
                            egui::RichText::new(title)
                                .size(th.font_size_body.value())
                                .color(th.text_primary()),
                        );
                        ui.scope(|ui| {
                            ui.set_max_width(th.measure_md.value());
                            ui.label(
                                egui::RichText::new(desc)
                                    .size(th.font_size_term_sm.value())
                                    .color(th.text_muted_raised()),
                            );
                        });
                    });
                });
            });
            if let Some(notice) = notice {
                notice(ui);
            }
        });
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::painted_test_support::{paint, themes};

    /// 액션 행 카드는 raised 카드라 외곽이 border-strong이다.
    #[test]
    fn the_action_row_card_edges_with_border_strong() {
        let desc = crate::i18n::t("settings.keybindings.ie_export_desc");
        for th in themes() {
            let strong = th.border_strong().to_egui();
            assert_ne!(strong, th.border_default().to_egui());
            let p = paint(|ui| {
                action_row(
                    ui,
                    &th,
                    icons::DOWNLOAD,
                    "Export",
                    desc,
                    "Export…",
                    ButtonVariant::Secondary,
                    true,
                    None,
                    None,
                );
            });
            assert_eq!(p.edge_around(p.text_rect(desc)), strong);
        }
    }
}
