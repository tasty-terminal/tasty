//! 첫 실행 마법사의 창(디자인 `gallery/loading/setup-wizard.jsx`의 `setup-wizard-frame`). 창의 내용은 패널 하나이고
//! 창 테두리 1px과 모서리는 패널 바깥에 있다. Linux의 제목 줄은 설정창과 같은 줄에 창 이름을 더한 것이다.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    SetupPanel, label_font_family, label_font_family_for, setup_choice, setup_wizard_panel,
    setup_wizard_size,
};

use super::settings_titlebar_linux::{Bar, Close, bar, palette};
use super::setup_plugins::{installing_step, saving_step};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::{t, t_lang, translated_languages};

const STEPS: [&str; 7] = [
    "setup.step_language",
    "setup.step_appearance",
    "setup.step_keybindings",
    "setup.step_shell",
    "setup.step_cli",
    "setup.step_plugins",
    "setup.step_finish",
];

/// 창 하나. `titlebar`가 있으면 Linux에서 Tasty가 그리는 제목 줄을 얹고 그만큼 창이 높다.
fn window(
    ui: &mut egui::Ui,
    th: &Theme,
    titlebar: Option<&Bar<'_>>,
    add: impl FnOnce(&mut egui::Ui),
) {
    let bw = th.border_width.value();
    let mut size = setup_wizard_size(th);
    if titlebar.is_some() {
        size.y += th.titlebar_height.value();
    }
    let (outer, _) =
        ui.allocate_exact_size(size + egui::Vec2::splat(bw * 2.0), egui::Sense::hover());
    let radius = th.corner_radius.value();
    ui.painter()
        .rect_filled(outer, radius, th.bg_panel().to_egui());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(outer.shrink(bw))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.spacing_mut().item_spacing = egui::Vec2::ZERO;
    if let Some(titlebar) = titlebar {
        bar(&mut child, th, titlebar);
    }
    let panel = child.available_rect_before_wrap();
    let mut panel = child.new_child(
        egui::UiBuilder::new()
            .max_rect(panel)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    // 본체는 창 전체의 글자색이 이 테마다. 갤러리 창의 테마와 다른 칸에서도 같게 한다.
    panel.style_mut().spacing = ui.style().spacing.clone();
    panel.visuals_mut().override_text_color = Some(th.text_primary().to_egui());
    add(&mut panel);
    ui.painter().rect_stroke(
        outer,
        radius,
        egui::Stroke::new(bw, th.border_frame().to_egui()),
        egui::StrokeKind::Inside,
    );
}

/// 창에 마법사 패널을 그린다. 단계별 표본도 쓴다.
pub(super) fn wizard(
    ui: &mut egui::Ui,
    th: &Theme,
    titlebar: Option<&Bar<'_>>,
    view: &SetupPanel<'_>,
    body: impl FnOnce(&mut egui::Ui),
) {
    window(ui, th, titlebar, |ui| {
        setup_wizard_panel(ui, th, view, body);
    });
}

fn language_step(ui: &mut egui::Ui, th: &Theme, titlebar: Option<&Bar<'_>>) {
    language_step_in(ui, th, titlebar, tasty_i18n::current_language(), t);
}

/// 언어 단계를 `text`가 주는 문구로 그리고 `selected` 언어의 행을 고른 상태로 둔다.
fn language_step_in(
    ui: &mut egui::Ui,
    th: &Theme,
    titlebar: Option<&Bar<'_>>,
    selected: &str,
    text: impl Fn(&'static str) -> &'static str,
) {
    let view = SetupPanel {
        steps: STEPS.map(&text),
        step: 0,
        title: text("setup.language_title"),
        subtitle: text("setup.language_sub"),
        quit: text("setup.quit"),
        back: text("setup.back"),
        primary: text("setup.next"),
        skip: None,
        primary_locks: false,
        retry: None,
        pinned: None,
        busy: false,
        can_advance: true,
    };
    wizard(ui, th, titlebar, &view, |ui| {
        ui.spacing_mut().item_spacing.y = th.spacing_xs.value();
        for lang in tasty_i18n::available_languages() {
            setup_choice(ui, th, lang.label(), lang.code == selected);
        }
    });
}

/// 창 테두리 안쪽의 모서리 반경.
fn inner_corner(th: &Theme) -> u8 {
    (th.corner_radius.value() - th.border_width.value()).max(0.0) as u8
}

/// 정본 `setup-window-titles`의 한 칸. 제목 줄과 언어 단계를 `lang`의 문구로 그리고 Close 툴팁을 열어 둔다.
fn titled_window(ui: &mut egui::Ui, th: &Theme, lang: &str) {
    let titlebar = Bar {
        title: Some(t_lang(lang, "setup.window_title")),
        title_family: label_font_family_for(lang),
        active: true,
        close: Close::Hover,
        close_label: t_lang(lang, "titlebar.close"),
        tip: lang,
        corner: inner_corner(th),
    };
    language_step_in(ui, th, Some(&titlebar), lang, |key| t_lang(lang, key));
}

/// 칸 하나. 라벨 아래에 창을 그린다.
fn labelled(ui: &mut egui::Ui, theme: &Theme, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    spec::wrap_item(ui, |ui| {
        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new(label)
                    .size(theme.font_size_caption.value())
                    .color(theme.text_muted().to_egui()),
            );
            ui.push_id(("setup-wizard-frame", label), add);
        });
    });
}

struct Sample {
    label: &'static str,
    /// 제목 줄의 활성 여부와 닫기 버튼의 상태. 없으면 OS가 제목 줄을 그린다.
    bar: Option<(bool, Close)>,
    step: fn(&mut egui::Ui, &Theme, Option<&Bar<'_>>),
}

const SAMPLES: [Sample; 7] = [
    Sample {
        label: "Windows and macOS \u{b7} the OS draws the title bar",
        bar: None,
        step: language_step,
    },
    Sample {
        label: "Linux \u{b7} active",
        bar: Some((true, Close::Rest)),
        step: language_step,
    },
    Sample {
        label: "Linux \u{b7} inactive",
        bar: Some((false, Close::Rest)),
        step: language_step,
    },
    Sample {
        label: "Linux \u{b7} close under hover and press",
        bar: Some((true, Close::Hover)),
        step: language_step,
    },
    Sample {
        label: "Linux \u{b7} close with keyboard focus",
        bar: Some((true, Close::Focus)),
        step: language_step,
    },
    Sample {
        label: "Linux \u{b7} installing plugins, every button is disabled",
        bar: Some((true, Close::Disabled)),
        step: installing_step,
    },
    Sample {
        label: "Linux \u{b7} saving, every button is disabled",
        bar: Some((true, Close::Disabled)),
        step: saving_step,
    },
];

/// Spec `setup-wizard-frame`.
pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    let themes = [
        (
            "Mocha",
            palette(&tasty_themes::mocha_fallback(), theme.ui_zoom),
        ),
        (
            "Latte",
            palette(&crate::host_shell::latte_theme(), theme.ui_zoom),
        ),
    ];
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for sample in &SAMPLES {
            for (name, th) in &themes {
                let label = format!("{name} \u{b7} {}", sample.label);
                let titlebar = sample.bar.map(|(active, close)| Bar {
                    title: Some(t("setup.window_title")),
                    title_family: label_font_family(),
                    active,
                    close,
                    close_label: t("titlebar.close"),
                    tip: &label,
                    corner: inner_corner(th),
                });
                labelled(ui, theme, &label, |ui| {
                    (sample.step)(ui, th, titlebar.as_ref());
                });
            }
        }
        for lang in translated_languages() {
            labelled(ui, theme, lang, |ui| titled_window(ui, theme, lang));
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "content",
                "setup-wizard-width × setup-wizard-height · times the UI scale, rounded",
            ),
            (
                "window",
                "fixed size · nothing outside the panel · no main window behind it",
            ),
            (
                "edge",
                "border-width border-frame · corner-radius · outside the panel · no shadow",
            ),
            (
                "title bar, Linux",
                "titlebar-height, not times the UI scale · the window is that much taller",
            ),
            (
                "title",
                "setup.window_title · centered in the window · font-size-body · one line, ellipsis",
            ),
            (
                "while busy",
                "close: state-disabled-fg, no fill, tooltip or focus, same place",
            ),
        ],
        &[
            TokenChip::new("bg-panel", "window ground", theme.bg_panel().to_egui()),
            TokenChip::new(
                "border-frame",
                "window edge",
                theme.border_frame().to_egui(),
            ),
            TokenChip::new(
                "titlebar-fg",
                "title and close glyph, active",
                theme.titlebar_fg().to_egui(),
            ),
            TokenChip::new(
                "titlebar-fg-inactive",
                "title and close glyph, inactive",
                theme.titlebar_fg_inactive().to_egui(),
            ),
            TokenChip::new(
                "state-disabled-fg",
                "close glyph while busy",
                theme.state_disabled_fg().to_egui(),
            ),
        ],
    );
    spec::note(
        ui,
        theme,
        "The first run opens this window by itself. The last step closes it and opens the main window. The whole window, title bar included, follows the theme picked on the Appearance step. When the compositor forces its own decorations the row is not drawn.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 창의 테두리는 패널 바깥에 있어 패널은 UI 배율을 곱한 크기 그대로고, 제목 줄은 배율을 받지 않는다.
    #[test]
    fn the_edge_and_the_title_bar_lie_outside_the_scaled_panel() {
        for zoom in [0.85, 1.0, 1.2] {
            let th = palette(&tasty_themes::mocha_fallback(), zoom);
            for titlebar in [false, true] {
                let ctx = tasty_egui_theme::new_context();
                let mut found = None;
                let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let bar = Bar {
                                title: Some(t("setup.window_title")),
                                title_family: label_font_family(),
                                active: true,
                                close: Close::Rest,
                                close_label: t("titlebar.close"),
                                tip: "test",
                                corner: 3,
                            };
                            let before = ui.cursor().min;
                            let titlebar = titlebar.then_some(&bar);
                            window(ui, &th, titlebar, |ui| {
                                found = Some((ui.max_rect(), before));
                            });
                        })
                    });
                });
                out.textures_delta.clear();
                let (panel, origin) = found.expect("the window is drawn");
                assert_eq!(panel.size(), setup_wizard_size(&th), "zoom {zoom}");
                let top = if titlebar { 1.0 + 36.0 } else { 1.0 };
                assert_eq!(panel.min - origin, egui::vec2(1.0, top), "zoom {zoom}");
            }
        }
    }
    /// 언어별 칸은 창 이름, 단계 문구, 열린 툴팁이 모두 그 언어이고 창 이름은 잘리지 않는다.
    #[test]
    fn each_titled_window_speaks_its_own_language() {
        assert!(translated_languages().eq(["ko", "ja", "zh-Hans"]));
        let th = palette(&tasty_themes::mocha_fallback(), 1.0);
        for lang in translated_languages() {
            let ctx = tasty_egui_theme::new_context();
            let mut texts = Vec::new();
            // 툴팁은 첫 패스에 크기만 재므로 두 번째 패스의 도형을 본다.
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    ..Default::default()
                };
                let mut out = ctx.run_pass(input, |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .show(root_ui, |ui| titled_window(ui, &th, lang))
                    });
                });
                out.textures_delta.clear();
                texts = out
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(text) => {
                            Some((text.galley.text().to_owned(), text.galley.elided))
                        }
                        _ => None,
                    })
                    .collect();
            }
            for key in [
                "setup.window_title",
                "titlebar.close",
                "setup.step_finish",
                "setup.language_title",
                "setup.language_sub",
                "setup.quit",
                "setup.next",
            ] {
                let wanted = (t_lang(lang, key).to_owned(), false);
                assert!(texts.contains(&wanted), "{lang} {key}: {texts:?}");
            }
        }
    }
}
