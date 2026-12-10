//! 빈 서피스의 타입 선택 버튼 예제. 바탕과 버튼은 본체와 같은 `tasty_ui_widgets::empty_surface`로 그린다.
//! 빈 자리가 된 사유가 있는 화면은 Layouts › Dividers & surfaces의 `empty-surface-reason` 표본이 그린다.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{Button, ButtonVariant, EmptySurfaceView, empty_surface};

use crate::catalog::spec::{self, StageVariant, TokenChip};

/// surface 무대 1칸 — 본체의 pane 본문에 대응. 그린 rect를 돌려준다.
pub(crate) fn surface_body(ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    surface_body_on(ui, theme, theme.bg_app().to_egui())
}

/// 본체와 같은 그리기로 사유 없는 빈 surface 한 칸을 그린다.
fn shared_body(ui: &mut egui::Ui, theme: &Theme, focused: bool) {
    let size = egui::vec2(theme.measure_md.value(), theme.measure_sm.value() * 0.6);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    empty_surface(
        ui,
        theme,
        rect,
        &EmptySurfaceView {
            focused,
            button_label: crate::i18n::t("convert_popup.title"),
            reason: None,
        },
    );
}

fn surface_body_on(ui: &mut egui::Ui, theme: &Theme, bed: egui::Color32) -> egui::Rect {
    let size = egui::vec2(theme.measure_md.value(), theme.measure_sm.value() * 0.6);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());

    ui.painter().rect_filled(rect, 0.0, bed);

    // 상위 레이아웃과 무관하게 세로 간격을 적용하려고 방향을 명시한다.
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let btn_h = theme.item_height_interactive.value();
    child.add_space(((rect.height() - btn_h) * 0.5).max(0.0));
    child.vertical_centered(|ui| {
        Button::new("Surface Type")
            .variant(ButtonVariant::Secondary)
            .show(ui, theme);
    });
    rect
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        spec::cluster(ui, theme, "Empty surface, focused", |ui| {
            shared_body(ui, theme, true);
        });
        spec::cluster(ui, theme, "Empty surface, unfocused", |ui| {
            shared_body(ui, theme, false);
        });
    });

    spec::meta(
        ui,
        theme,
        &[
            (
                "background",
                "surface-bed-focused · surface-bed-unfocused, 전면 · radius 0",
            ),
            ("button", "item-height-interactive(28) · 세로 중앙"),
            ("action", "convert popup 을 이 surface 대상으로 연다"),
        ],
        &[
            TokenChip::new(
                "surface-bed-focused",
                "surface body, focused",
                theme.surface_bed_focused().to_egui(),
            ),
            TokenChip::new(
                "surface-bed-unfocused",
                "surface body, unfocused",
                theme.surface_bed_unfocused().to_egui(),
            ),
            TokenChip::new(
                "text-primary",
                "button label",
                theme.text_primary().to_egui(),
            ),
        ],
    );

    spec::note(
        ui,
        theme,
        "빈 서피스에는 타입 선택 버튼을 표시한다. 분할로 새로 만든 서피스와 타입을 비운 \
         서피스가 같은 화면을 사용한다.",
    );
}
