//! 전체화면 콘텐츠와 팝업의 진입 버튼 예제. 원래 팝업은 뒤에 열린 채 남는다.
//! 전체화면 셸의 종료 버튼은 공용 IconButton, 팝업 타이틀바 버튼은 painter로 그린다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{ControlSize, IconButton, IconButtonVariant, top_right_inset_square};

use super::super::primitives::glyph;
use crate::catalog::popup_frame::{self, TitleButtons};
use crate::catalog::spec::{self, StageVariant, TokenChip};

/// 무대 셸 데모 크기 — 창 전체를 축소한 비율 무대.
const STAGE_W: LogicalPx = LogicalPx(640.0);
const STAGE_H: LogicalPx = LogicalPx(300.0);

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Solo, |ui| {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(STAGE_W.value(), STAGE_H.value()),
            egui::Sense::hover(),
        );
        let painter = ui.painter_at(rect);

        painter.rect_filled(rect, 0.0, theme.scrim().to_egui());

        let pad = theme.spacing_xl.value();
        painter.text(
            egui::pos2(rect.center().x, rect.top() + pad),
            egui::Align2::CENTER_TOP,
            "Notifications",
            egui::FontId::proportional(theme.font_size_heading.value()),
            theme.text_primary().to_egui(),
        );

        // CSD 타이틀바가 없으므로 셸이 종료 버튼을 제공한다. 위치도 공용 함수를 쓴다.
        let side = ControlSize::Md.height(theme);
        let exit = top_right_inset_square(rect, pad, side);
        ui.scope_builder(egui::UiBuilder::new().max_rect(exit), |ui| {
            IconButton::new()
                .variant(IconButtonVariant::Ghost)
                .size(ControlSize::Md)
                .show(ui, theme, &|ui, rect, c| {
                    glyph::CLOSE.image(rect.height(), c).paint_at(ui, rect)
                });
        });

        let content = egui::Rect::from_min_max(
            egui::pos2(
                rect.left() + pad,
                rect.top() + pad + theme.font_size_heading.value() + theme.spacing_lg.value(),
            ),
            egui::pos2(rect.right() - pad, rect.bottom() - pad),
        );
        painter.rect_filled(
            content,
            theme.corner_radius.value(),
            theme.bg_panel().to_egui(),
        );
        painter.rect_stroke(
            content,
            theme.corner_radius.value(),
            egui::Stroke::new(theme.border_width.value(), theme.border_strong().to_egui()),
            egui::StrokeKind::Inside,
        );
        // 제목과 종료 버튼은 셸이 이미 그리므로 콘텐츠에 타이틀바를 추가하지 않는다.
        ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
            super::super::chrome::notification_panel::content(ui, theme, false, true);
        });
    });

    spec::meta(
        ui,
        theme,
        &[
            ("shell", "scrim + centered title + exit button"),
            ("exit", "shell-owned ghost IconButton (md) · close glyph"),
            ("content", "below the title band, inset by space-xl"),
            ("frame", "surface-raised + 1px border-strong"),
            (
                "title bar",
                "not repeated — the shell already titles the stage",
            ),
        ],
        &[
            TokenChip::new("scrim", "backdrop", theme.scrim().to_egui()),
            TokenChip::new(
                "surface-raised",
                "content frame",
                theme.bg_panel().to_egui(),
            ),
            TokenChip::new(
                "border-strong",
                "frame border",
                theme.border_strong().to_egui(),
            ),
        ],
    );

    spec::note(
        ui,
        theme,
        "The stage is not an enlarged popup — it is a separate instance of the same shape, and \
         the original popup stays open behind it. The stage frame drops the window's own title \
         bar, so the shell always draws the exit button: a stage with no way out would trap the \
         window.",
    );
}

/// popup 타이틀바 — 전체화면 버튼이 붙은 것과 붙지 않은 것.
pub fn draw_titlebar(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Column, |ui| {
        for (title, buttons, label) in [
            (
                "Notifications",
                TitleButtons::FULLSCREEN_AND_CLOSE,
                "declares a stage → fullscreen + close",
            ),
            (
                "Rename workspace",
                TitleButtons::CLOSE,
                "no stage → close only (unchanged)",
            ),
        ] {
            ui.label(
                egui::RichText::new(label)
                    .size(theme.font_size_micro.value())
                    .color(theme.text_muted().to_egui()),
            );
            host_title_bar(ui, theme, title, buttons);
            ui.add_space(theme.spacing_md.value());
        }
    });

    spec::meta(
        ui,
        theme,
        &[
            ("bar", "28px · bg-sidebar · 1px border-strong hairline"),
            (
                "title",
                "centred on the strip · reserve 32 (× only) · 60 (fit + ×) per side",
            ),
            (
                "buttons",
                "IconButton sm 24 · 4px gap · 4px from the right edge · fit glyph",
            ),
            ("hover", "overlay-hover fill + text-primary glyph"),
            ("priority", "buttons sit above the drag handle they overlap"),
        ],
        &[
            TokenChip::new("bg-sidebar", "title bar", theme.bg_sidebar().into()),
            TokenChip::new("text-muted", "glyph rest", theme.text_muted().to_egui()),
            TokenChip::new(
                "overlay-hover",
                "button hover",
                theme.hover_overlay.to_egui_premultiplied(),
            ),
        ],
    );

    spec::note(
        ui,
        theme,
        "The fullscreen button appears only for popups that declare a stage. The close button keeps its position. The title centres on the whole strip with one or two buttons: both sides reserve the same width, so a long title ellipsises inside that band.",
    );
}

/// 본체 `PopupManager` 가 그리는 타이틀바 구조 그대로 — 배경 + hairline + 가운데
/// 제목 + 우측 버튼군. 갤러리 공통 헬퍼 [`popup_frame::draw_title_buttons`] 가 버튼을
/// 그린다(본체와 같은 rect 산술).
fn host_title_bar(ui: &mut egui::Ui, theme: &Theme, title: &str, buttons: TitleButtons) {
    let width = 320.0;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(width, popup_frame::TITLE_BAR_HEIGHT.value()),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    let cr = theme.corner_radius.value() as u8;
    painter.rect_filled(
        rect,
        egui::CornerRadius {
            nw: cr,
            ne: cr,
            sw: 0,
            se: 0,
        },
        theme.bg_sidebar(),
    );
    painter.line_segment(
        [
            egui::pos2(rect.min.x, rect.max.y),
            egui::pos2(rect.max.x, rect.max.y),
        ],
        egui::Stroke::new(theme.border_width.value(), theme.border_strong().to_egui()),
    );
    let buttons_left = popup_frame::draw_title_buttons(ui.ctx(), &painter, theme, rect, buttons);
    let cut_band = popup_frame::draw_title_text(&painter, theme, rect, buttons_left, title);
    popup_frame::title_tooltip(ui, theme, title, cut_band, false);
}
