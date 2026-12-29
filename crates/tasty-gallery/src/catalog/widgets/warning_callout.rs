//! 조건이 맞을 때만 나오는 경고 상자 예제. 설정 행의 고정 주의는 이 상자가 아니라 경고 도움말이다.
//! 아이콘은 호출자가 전달하고 경고색·여백·글꼴은 Theme에서 읽는다.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::warning_callout;

use crate::catalog::icons;
use crate::catalog::spec::{self, StageVariant, TokenChip};

/// 다른 Tasty 가 예산을 설정해 도는 동안 장비 예산 페이지에 나오는 문구.
fn notice() -> &'static str {
    crate::i18n::t("settings.budget.other_instance")
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Solo, |ui| {
        ui.scope(|ui| {
            ui.set_max_width(theme.measure_md.value());
            warning_callout(ui, theme, notice(), &|ui, rect, c| {
                icons::ALERT_TRIANGLE
                    .image(rect.height(), c)
                    .paint_at(ui, rect);
            });
        });
    });

    spec::meta(
        ui,
        theme,
        &[
            ("lives in", "Settings › Misc › Resource budget"),
            (
                "shown",
                "only while another Tasty on this machine has a budget set",
            ),
            ("leading", "alertTriangle glyph (injected)"),
            ("body", "caption · wraps in the box width"),
            ("border", "1px · accent-warning × tint-border-alpha"),
            ("background", "accent-warning 12% tint"),
        ],
        &[
            TokenChip::new("accent-warning", "border", theme.accent_warning().to_egui()),
            TokenChip::new(
                "accent-warning-raised",
                "glyph",
                theme.accent_warning_raised().to_egui(),
            ),
            TokenChip::new(
                "warning-bg",
                "12% tint fill",
                theme
                    .accent_warning()
                    .to_egui()
                    .gamma_multiply(theme.tint_fill_alpha()),
            ),
            TokenChip::new(
                "text-secondary",
                "caption body",
                theme.text_secondary().to_egui(),
            ),
        ],
    );

    spec::do_(
        ui,
        theme,
        "Reach for a warning callout when a condition on this machine needs attention now. A \
         caution that always holds for one setting is the HelpHint warning tone after its label.",
    );

    spec::note(
        ui,
        theme,
        "The warning widget accepts an IconPainter callback. Both the main app and gallery supply the shared ALERT_TRIANGLE icon. The border and background apply gamma_multiply to the warning color with tint-border-alpha and tint-fill-alpha.",
    );
}
