//! Hub 페이지의 조각이 함께 쓰는 배치.

use egui::{Align, Color32, Layout, Rect, UiBuilder, pos2, vec2};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::settings::settings_share::parts::{Face, text};
use crate::{Button, ControlSize, HelpHint, ShareTone};

/// 세로로 쌓은 한 조각. 줄 사이는 `gap`이다.
pub(super) fn block<R>(
    ui: &mut egui::Ui,
    gap: LogicalPx,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = gap.value();
        content(ui)
    })
    .inner
}

/// 폭이 `width`를 넘지 않는 글.
pub(super) fn measured(
    ui: &mut egui::Ui,
    theme: &Theme,
    words: &str,
    face: Face,
    color: Color32,
    width: LogicalPx,
) {
    let width = ui.available_width().min(width.value());
    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
        text(ui, theme, words, face, color);
    });
}

/// 조각의 제목 줄. 오른쪽에 버튼 하나를 둘 수 있고, 누르면 참이다.
pub(super) fn head(
    ui: &mut egui::Ui,
    theme: &Theme,
    title: &str,
    button: Option<Button<'_>>,
) -> bool {
    let title = head_text(theme, title);
    let line = vec2(ui.available_width(), theme.button_height_sm().value());
    ui.allocate_ui_with_layout(line, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
        let clicked = button.is_some_and(|button| button.show(ui, theme).clicked());
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add(egui::Label::new(title).selectable(false).truncate());
        });
        clicked
    })
    .inner
}

/// 칸 하나의 라벨을 겸하는 제목 줄. 그 칸의 설명은 제목 뒤 도움말에 둔다.
pub(super) fn head_with_hint(ui: &mut egui::Ui, theme: &Theme, title: &str, hint: HelpHint<'_>) {
    let line = vec2(ui.available_width(), theme.button_height_sm().value());
    ui.allocate_ui_with_layout(line, Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = theme.help_hint_gap().value();
        ui.add(egui::Label::new(head_text(theme, title)).selectable(false));
        hint.show(ui, theme);
    });
}

fn head_text(theme: &Theme, title: &str) -> egui::RichText {
    let size = theme.font_size_micro;
    egui::RichText::new(title.to_uppercase())
        .size(size.value())
        .family(crate::label_font_family())
        .extra_letter_spacing(theme.letter_spacing_caps(size).value())
        .color(theme.text_muted().to_egui())
}

/// 왼쪽은 남은 폭을 쓰고 오른쪽 버튼은 제 폭만 쓰는 한 줄. 둘 다 세로 가운데에 놓는다. `height`와 `width`는 왼쪽 내용의
/// 높이와 오른쪽 버튼들의 폭이다.
pub(super) fn beside<R>(
    ui: &mut egui::Ui,
    theme: &Theme,
    height: f32,
    width: f32,
    left: impl FnOnce(&mut egui::Ui),
    right: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let button = ControlSize::Sm.height(theme);
    let size = vec2(ui.available_width(), height.max(button));
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let edge = rect.right() - width;
    let words = Rect::from_min_max(
        pos2(rect.left(), rect.center().y - height * 0.5),
        pos2(
            (edge - theme.spacing_md.value()).max(rect.left()),
            rect.bottom(),
        ),
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt("left")
            .max_rect(words)
            .layout(Layout::top_down(Align::Min)),
    );
    left(&mut child);
    let buttons = Rect::from_min_max(
        pos2(edge, rect.center().y - button * 0.5),
        pos2(rect.right(), rect.center().y + button * 0.5),
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt("right")
            .max_rect(buttons)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.spacing_mut().item_spacing.x = theme.spacing_xs.value();
    right(&mut child)
}

/// 글리프와 caption 한 줄. 줄바꿈하면 글리프는 첫 줄에 남는다. 안내는 오류가 아니므로 본문 색이다.
pub(super) fn status_line(ui: &mut egui::Ui, theme: &Theme, tone: ShareTone, words: &str) {
    let (glyph, ink) = match tone {
        ShareTone::Danger => (tasty_icons::ALERT_CIRCLE, theme.accent_danger_raised()),
        ShareTone::Warning => (tasty_icons::ALERT_TRIANGLE, theme.accent_warning_raised()),
        ShareTone::Info => (tasty_icons::INFO, theme.text_secondary()),
    };
    let ink = ink.to_egui();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();
        let side = theme.icon_glyph_size_sm.value();
        // 글리프를 글줄의 가운데로 내리는 만큼이며 값은 이름과 설명 사이의 간격과 같다.
        let top = theme.label_detail_gap.value();
        let (rect, _) = ui.allocate_exact_size(vec2(side, side + top), egui::Sense::hover());
        let rect = Rect::from_min_max(pos2(rect.left(), rect.top() + top), rect.max);
        glyph.image(side, ink).paint_at(ui, rect);
        text(ui, theme, words, Face::Caption, ink);
    });
}
