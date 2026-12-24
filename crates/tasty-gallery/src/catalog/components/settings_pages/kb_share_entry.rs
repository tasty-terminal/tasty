//! 설정 › 단축키 › 가져오기 / 내보내기(디자인 `gallery/overlays-windows/settings-share.jsx`의 `KbShareEntrySpec`). 본체와
//! 같은 공용 `share_shortcuts_entry`를 그린다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::share_shortcuts_entry;

use super::settings_control_metrics::keybindings_share_window;
use super::settings_share::{pair, screen, themes, with_copy};
use crate::catalog::spec::{self, StageVariant, TokenChip};

const HEIGHT: LogicalPx = LogicalPx(240.0);

fn entry(ui: &mut egui::Ui, th: &Theme, lang: &str) {
    with_copy(lang, |copy| share_shortcuts_entry(ui, th, copy));
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (_, th) in themes(theme).into_iter().take(1) {
            let width = ui.available_width();
            keybindings_share_window(ui, &th, width, |ui| entry(ui, &th, "en"));
        }
        pair(ui, theme, "entry", HEIGHT, |ui, th| entry(ui, th, "en"));
        let [(_, mocha), _] = themes(theme);
        for lang in ["ko", "ja", "zh-Hans"] {
            spec::wrap_item(ui, |ui| {
                ui.push_id(lang, |ui| {
                    screen(ui, &mocha, lang, HEIGHT, |ui| entry(ui, &mocha, lang));
                });
            });
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "place",
                "Keybindings L2 \u{b7} last \u{b7} separator above (macOS: above Alt key)",
            ),
            (
                "rows",
                "the action rows of General \u{203a} Import / Export, buttons secondary sm",
            ),
            (
                "Export shortcuts\u{2026}",
                "General \u{203a} Import / Export \u{203a} Export settings, Keyboard shortcuts the only section selected",
            ),
            ("Open", "General \u{203a} Import / Export"),
        ],
        &[
            TokenChip::without_color("settings-content-max-width", "column 620"),
            TokenChip::without_color("separator", "L2 separator + row rules"),
        ],
    );
    spec::note(
        ui,
        theme,
        "This section has no import or export of its own. Both buttons lead to General \u{203a} Import / Export.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::components::primitives::painted::paint;

    /// 창 표본의 L2 끝 항목이 골라져 있고 옆에 두 행이 보인다.
    #[test]
    fn the_window_shows_the_entry_beside_its_section() {
        let theme = tasty_themes::mocha_fallback();
        let p = paint(|ui| {
            keybindings_share_window(ui, &theme, 1100.0, |ui| entry(ui, &theme, "en"));
        });
        let section = p.text(crate::i18n::t("settings.keybindings.subtab.import_export"));
        assert_eq!(section.color, theme.text_on_active().to_egui());
        for key in [
            "settings.share.kb_export_button",
            "settings.share.kb_import_button",
        ] {
            let button = p.text(crate::i18n::t(key));
            assert!(button.rect.left() > section.rect.right(), "{key}");
        }
    }
}
