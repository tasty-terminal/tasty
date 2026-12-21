//! 카테고리 생성·이름 변경·삭제 확인의 정적 예제.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{Button, ButtonVariant};

use crate::catalog::icons::TRASH;
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;

const DELETE_WIDTH: LogicalPx = LogicalPx(380.0);

/// 생성/이름변경 다이얼로그 — `error` 가 `Some` 이면 검증 에러 상태(확인 비활성).
/// 카테고리 만들기·이름 변경 팝업. 본체와 같은 공용 rename view 다.
fn edit_dialog(ui: &mut egui::Ui, theme: &Theme, value: &str, error: Option<&str>) {
    super::super::popups::rename_popup::card(
        ui,
        theme,
        super::super::popups::rename_popup::Card {
            layout: tasty_ui_widgets::RenamePopupLayout::Dialog,
            title: crate::i18n::t("rename_dialog.new_category_heading"),
            save: crate::i18n::t("button.save"),
            name: value,
            error,
            waiting: None,
        },
    );
}

fn delete_confirm(ui: &mut egui::Ui, theme: &Theme) {
    kit::frame_card(ui, theme, DELETE_WIDTH, kit::panel_fill(theme), |ui| {
        kit::region_sym(ui, theme.spacing_md, theme.spacing_md, |ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
            ui.horizontal(|ui| {
                kit::icon(
                    ui,
                    TRASH,
                    theme.icon_glyph_size_md,
                    theme.accent_danger().to_egui(),
                );
                kit::title(ui, theme, "Delete category?");
            });
            kit::body(
                ui,
                theme,
                "Delete Services? Its 3 workspaces aren't deleted — they move back to Workspaces.",
            );
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    Button::new("Delete category")
                        .variant(ButtonVariant::Danger)
                        .show(ui, theme);
                    Button::new("Cancel")
                        .variant(ButtonVariant::Ghost)
                        .show(ui, theme);
                });
            });
        });
    });
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        spec::cluster(ui, theme, "Create / rename", |ui| {
            edit_dialog(ui, theme, "Services", None)
        });
        spec::cluster(ui, theme, "Validation error", |ui| {
            edit_dialog(
                ui,
                theme,
                "normal",
                Some(crate::i18n::t("workspace_category.error.reserved")),
            )
        });
        spec::cluster(ui, theme, "Delete confirm", |ui| delete_confirm(ui, theme));
    });

    spec::meta(
        ui,
        theme,
        &[
            (
                "edit",
                "shared rename view · 360 × ui scale · inline validation",
            ),
            ("delete", "380px · destructive · trash glyph"),
            (
                "error",
                "reserved / duplicate / empty → danger line + disabled",
            ),
        ],
        &[
            TokenChip::new("dialog-bg", "edit frame", theme.dialog_bg().to_egui()),
            TokenChip::new("bg-panel", "delete frame", theme.bg_panel().to_egui()),
            TokenChip::new(
                "accent-danger",
                "delete + error",
                theme.accent_danger().to_egui(),
            ),
            TokenChip::without_color("shadow-popover", "lift"),
        ],
    );

    spec::note(
        ui,
        theme,
        "생성/이름변경은 360px 단일필드 다이얼로그를 재사용하고 확인 시 백엔드와 동일 규칙 \
         (빈/예약어 normal/중복) 으로 라이브 검증한다. 삭제는 destructive confirm 을 한 번 \
         거치며 본문이 안전한 결과(워크스페이스는 normal 로 이동)를 안내한다.",
    );
}
