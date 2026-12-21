//! 아이콘과 줄바꿈 본문을 경고색 상자로 묶는다. 아이콘은 호출자가 전달한다.
//! 배경은 공통 tint_fill_alpha, 테두리는 공통 tint_border_alpha를 경고색에 곱한다.

use tasty_type_appearance::theme::Theme;

use crate::controls::icon_button::IconPainter;

/// bordered warning callout — leading 경고 삼각 아이콘 + wrapping caption 본문.
///
/// `paint_icon` 은 위젯이 계산한 정사각 `rect` 와 warning 색을 받아 글리프를 그린다
/// (본체: `|ui, rect, c| icons::ALERT_TRIANGLE.image(rect.height(), c).paint_at(ui, rect)`).
pub fn warning_callout(
    ui: &mut egui::Ui,
    theme: &Theme,
    text: &str,
    paint_icon: IconPainter<'_>,
) -> egui::Response {
    let warning = theme.accent_warning().to_egui();
    let bg = warning.gamma_multiply(theme.tint_fill_alpha());
    let border = warning.gamma_multiply(theme.tint_border_alpha());
    let glyph = theme.icon_glyph_size_sm.value();
    egui::Frame::new()
        .fill(bg)
        .stroke(egui::Stroke::new(theme.border_width.value(), border))
        .corner_radius(theme.corner_radius.value())
        .inner_margin(egui::Margin::symmetric(
            theme.spacing_md.value() as i8,
            theme.spacing_sm.value() as i8,
        ))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(glyph, glyph), egui::Sense::hover());
                paint_icon(ui, rect, theme.accent_warning_raised().to_egui());
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(text)
                            .size(theme.font_size_caption.value())
                            .color(theme.text_secondary().to_egui()),
                    )
                    .wrap(),
                );
            });
        })
        .response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn latte() -> Theme {
        let file = tasty_themes::ThemeFile::parse(tasty_themes::LATTE_TOML_TEXT).expect("latte");
        let (partial, is_light) = file.to_partial();
        let mut colors = tasty_themes::mocha_fallback_colors();
        colors.apply_partial(&partial);
        Theme::with_colors(colors, is_light.unwrap_or(true))
    }

    fn flatten(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| flatten(s, out)),
            other => out.push(other.clone()),
        }
    }

    /// 그린 callout 상자의 테두리 색. 채움(accent-warning × tint-fill-alpha)으로 상자를 찾는다.
    fn painted_callout_border(theme: &Theme) -> egui::Color32 {
        let ctx = tasty_egui_theme::new_context();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(480.0, 320.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    warning_callout(ui, theme, "notice", &|_, _, _| {});
                })
            });
        });
        out.textures_delta.clear();
        let mut shapes = Vec::new();
        for clipped in out.shapes {
            flatten(&clipped.shape, &mut shapes);
        }
        let fill = theme
            .accent_warning()
            .to_egui()
            .gamma_multiply(theme.tint_fill_alpha());
        let borders: Vec<egui::Color32> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r) if r.fill == fill && r.stroke.width > 0.0 => {
                    Some(r.stroke.color)
                }
                _ => None,
            })
            .collect();
        assert_eq!(borders.len(), 1, "one callout box is painted");
        borders[0]
    }

    /// 경고 callout 테두리는 정본 `tint-border-alpha`를 accent-warning에 곱한다.
    #[test]
    fn painted_callout_border_reads_tint_border_alpha() {
        for theme in [tasty_themes::mocha_fallback(), latte()] {
            assert_eq!(
                painted_callout_border(&theme),
                theme
                    .accent_warning()
                    .to_egui()
                    .gamma_multiply(theme.tint_border_alpha()),
            );
        }
    }

    /// 아이콘 클로저가 받은 색과 실제로 그려진 본문 글자 색.
    fn painted_callout_inks(theme: &Theme) -> (egui::Color32, egui::Color32) {
        let icon = std::cell::Cell::new(None);
        let ctx = tasty_egui_theme::new_context();
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    warning_callout(ui, theme, "notice", &|_, _, color| icon.set(Some(color)));
                })
            });
        });
        out.textures_delta.clear();
        let mut shapes = Vec::new();
        for clipped in out.shapes {
            flatten(&clipped.shape, &mut shapes);
        }
        let bodies: Vec<egui::Color32> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == "notice" => {
                    assert_eq!(t.override_text_color, None, "body ink is not overridden");
                    Some(t.galley.job.sections[0].format.color)
                }
                _ => None,
            })
            .collect();
        assert_eq!(bodies.len(), 1, "one callout body is painted");
        (icon.get().expect("icon is painted"), bodies[0])
    }

    /// 아이콘은 accent-warning-raised, 본문은 text-secondary로 그린다.
    /// mocha에서는 경고 글리프 색들이 같으므로 아이콘 토큰은 latte가 구별한다.
    #[test]
    fn painted_callout_inks_read_raised_warning_and_secondary_text() {
        let latte = latte();
        assert_ne!(latte.accent_warning_raised(), latte.accent_warning_glyph());
        for theme in [tasty_themes::mocha_fallback(), latte] {
            assert_ne!(theme.text_secondary(), theme.text_primary());
            let (icon, body) = painted_callout_inks(&theme);
            assert_eq!(
                (icon, body),
                (
                    theme.accent_warning_raised().to_egui(),
                    theme.text_secondary().to_egui(),
                ),
                "is_light={}",
                theme.is_light,
            );
        }
    }
}
