//! 설정 행 도움말의 열린 말풍선 견본(시안 `HelpViews`). 가리키지 않아도 행마다 설명 전체와 줄바꿈이 보인다.
//! 견본 페이지들이 자기 행의 설명을 이 함수로 붙인다. 문구는 본체가 쓰는 번역 키에서 읽는다.

use super::settings_frame_rate::{case, themes, wrap_row};
use crate::catalog::spec::{self, StageVariant};
use crate::catalog::widgets::dialog as kit;
use crate::i18n::t_lang;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{HelpHint, HelpHintTone, TooltipPlacement};

/// 라벨 아래 말풍선 자리(size-160). 긴 글은 [`TALL_ROOM`]이다.
const ROOM: LogicalPx = LogicalPx(160.0);
/// 가장 긴 글의 말풍선 자리(size-240).
const TALL_ROOM: LogicalPx = LogicalPx(240.0);

/// 말풍선 하나를 연 견본.
pub(super) struct HelpView {
    lang: &'static str,
    label: String,
    hint: String,
    second: Option<&'static str>,
    tone: HelpHintTone,
    raised: bool,
    tall: bool,
}

impl HelpView {
    /// 번역 키의 라벨과 설명. 말풍선 글은 강조 없는 문장이라 본체처럼 `**` 표시를 뺀다.
    pub(super) fn of(lang: &'static str, label: &'static str, hint: &'static str) -> Self {
        Self::text(
            lang,
            t_lang(lang, label),
            &t_lang(lang, hint).replace("**", ""),
        )
    }

    pub(super) fn text(lang: &'static str, label: &str, hint: &str) -> Self {
        Self {
            lang,
            label: label.to_owned(),
            hint: hint.to_owned(),
            second: None,
            tone: HelpHintTone::Default,
            raised: false,
            tall: false,
        }
    }

    /// 켜면 위험이 따르는 설정. 두 테마로 그린다.
    pub(super) fn warning(mut self) -> Self {
        self.tone = HelpHintTone::Warning;
        self
    }

    /// 둘째 문단의 번역 키.
    pub(super) fn second(mut self, key: &'static str) -> Self {
        self.second = Some(t_lang(self.lang, key));
        self
    }

    /// 카드(surface-raised) 위의 칸.
    pub(super) fn raised(mut self) -> Self {
        self.raised = true;
        self
    }

    pub(super) fn tall(mut self) -> Self {
        self.tall = true;
        self
    }

    fn show(&self, ui: &mut egui::Ui, th: &Theme, id: impl std::hash::Hash + std::fmt::Debug) {
        let (fill, ink) = if self.raised {
            (
                th.surface_raised().to_egui(),
                th.file_handler_form_label_fg().to_egui(),
            )
        } else {
            (kit::panel_fill(th), th.text_secondary().to_egui())
        };
        // 가운데 맞춘 말풍선이 라벨 길이와 관계없이 틀 안에 들도록 양옆에 말풍선 반 폭을 둔다.
        let side = (th.tooltip_max_width() / 2.0).value() as i8;
        egui::Frame::new()
            .fill(fill)
            .stroke(egui::Stroke::new(
                th.border_width.value(),
                th.border_frame().to_egui(),
            ))
            .corner_radius(th.corner_radius.value())
            .inner_margin(egui::Margin {
                left: side,
                right: side,
                top: th.spacing_md.value() as i8,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = th.help_hint_gap().value();
                        let label = egui::RichText::new(&self.label)
                            .size(th.font_size_body.value())
                            .color(ink);
                        ui.add(egui::Label::new(label).extend());
                        let mut hint = HelpHint::new(&self.hint);
                        if let Some(second) = self.second {
                            hint = hint.paragraph(second);
                        }
                        hint.tone(self.tone)
                            .placement(TooltipPlacement::Bottom)
                            .open(true)
                            .id_source(id)
                            .show(ui, th);
                    });
                    ui.add_space(if self.tall { TALL_ROOM } else { ROOM }.value());
                });
            });
    }
}

/// 견본들을 줄바꿈 줄로 그린다. `salt`는 한 페이지의 다른 견본과 말풍선 ID가 겹치지 않게 가른다.
pub(super) fn help_views(ui: &mut egui::Ui, theme: &Theme, salt: &str, views: &[HelpView]) {
    let pair = themes(theme);
    spec::stage(ui, theme, StageVariant::Solo, |ui| {
        wrap_row(ui, theme, |ui| {
            for (i, view) in views.iter().enumerate() {
                if view.tone == HelpHintTone::Warning {
                    for (name, th) in &pair {
                        let title = format!("{} · {name}", view.lang);
                        case(ui, theme, &title, |ui| view.show(ui, th, (salt, i, *name)));
                    }
                } else {
                    case(ui, theme, view.lang, |ui| view.show(ui, theme, (salt, i)));
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::components::primitives::painted::{mocha_latte, paint};

    /// 견본의 말풍선이 설명 전체를 그린다.
    #[test]
    fn a_view_paints_its_whole_help_text() {
        for (name, th) in mocha_latte() {
            let view = HelpView::of(
                "ko",
                "settings.general.webhook_allow_external_label",
                "settings.general.webhook_allow_external_notice",
            )
            .warning();
            let painted = paint(|ui| view.show(ui, &th, "probe"));
            let texts: Vec<&str> = painted.texts.iter().map(|t| t.text.as_str()).collect();
            assert!(
                texts.iter().any(|t| **t == *view.hint),
                "{name}: {:?} in {texts:?}",
                view.hint
            );
        }
    }
}
