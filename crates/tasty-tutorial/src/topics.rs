//! Tutorial topic picker drawn inside the host popup.
use crate::{TutorialRuntime, all_topics};
use tasty_i18n::t;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::tokens::{STRUCT_GAP_2, TUTORIAL_STEP_GAP_X};
use tasty_ui_widgets::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, margin_all,
};

/// 기본 크기(360 × 헤더+리스트+푸터). 리스트는 내부 스크롤(max 200).
pub fn tutorial_topics_default_size() -> egui::Vec2 {
    egui::vec2(360.0, 360.0)
}

pub struct TopicKeys {
    pub down: bool,
    pub up: bool,
    pub confirm: bool,
}

/// Returns true when the host should close the picker.
pub fn draw_topics(
    ui: &mut egui::Ui,
    th: &Theme,
    tutorial: &mut TutorialRuntime,
    keys: TopicKeys,
) -> bool {
    let mut close = false;
    if keys.down {
        tutorial.popup_selected = (tutorial.popup_selected + 1).min(all_topics().len() - 1);
    }
    if keys.up {
        tutorial.popup_selected = tutorial.popup_selected.saturating_sub(1);
    }

    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    let width = ui.available_width();

    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: th.spacing_lg.value() as i8,
            right: th.spacing_lg.value() as i8,
            top: th.spacing_md.value() as i8,
            bottom: th.spacing_md.value() as i8,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(t("tutorial.popup_title"))
                        .size(th.font_size_body.value())
                        .strong()
                        .color(th.text_primary().to_egui()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if IconButton::new()
                        .variant(IconButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .show(ui, th, &|ui, rect, c| {
                            tasty_icons::CLOSE
                                .image(rect.height(), c)
                                .paint_at(ui, rect)
                        })
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
        });
    hsep(ui, th, width);

    egui::Frame::new()
        .inner_margin(egui::Margin::same(th.spacing_sm.value() as i8))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(th.tutorial_topic_body_max_height().value())
                .auto_shrink([false, true])
                .drag_to_scroll(false)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = th.spacing_xs.value();
                    for (i, topic) in all_topics().iter().enumerate() {
                        let sel = tutorial.popup_selected == i;
                        let status = if tutorial.progress[i].completed {
                            t("tutorial.status_done")
                        } else if tutorial.progress[i].started {
                            t("tutorial.status_progress")
                        } else {
                            t("tutorial.status_new")
                        };
                        let description = format!("{} · {}", t(topic.desc_key), status);
                        if ui
                            .push_id(topic.id, |ui| {
                                topic_row(ui, th, i + 1, t(topic.title_key), &description, sel)
                            })
                            .inner
                        {
                            tutorial.popup_selected = i;
                        }
                    }
                });
        });
    hsep(ui, th, width);

    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: th.spacing_lg.value() as i8,
            right: th.spacing_lg.value() as i8,
            top: th.spacing_md.value() as i8,
            bottom: th.spacing_md.value() as i8,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(t("tutorial.esc_hint"))
                        .family(tasty_ui_widgets::label_font_family())
                        .size(th.font_size_micro.value())
                        .color(th.text_muted().to_egui()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let selected = tutorial.popup_selected;
                    let resume = tutorial.progress[selected].resume > 0
                        || (tutorial.progress[selected].started
                            && !tutorial.progress[selected].completed);
                    if resume
                        && Button::new(t("tutorial.btn_restart"))
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Sm)
                            .show(ui, th)
                            .clicked()
                    {
                        tutorial.progress[selected].resume = 0;
                        tutorial.request_start(selected);
                        close = true;
                    }
                    if Button::new(t(if resume {
                        "tutorial.btn_resume"
                    } else if tutorial.progress[selected].completed {
                        "tutorial.btn_replay"
                    } else {
                        "tutorial.btn_start"
                    }))
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .show(ui, th)
                    .clicked()
                    {
                        tutorial.request_start(tutorial.popup_selected);
                        close = true;
                    }
                });
            });
        });

    if keys.confirm {
        tutorial.request_start(tutorial.popup_selected);
        close = true;
    }
    if tutorial.save_error {
        ui.label(t("tutorial.save_error"));
    }
    close
}

/// 주제 행 — 인덱스 캡 + 제목/설명. 클릭되면 `true`(선택). 선택 시 surface-active
/// + accent 캡 + `tutorial-topic-selected-border` 보더.
fn topic_row(
    ui: &mut egui::Ui,
    th: &tasty_type_appearance::theme::Theme,
    n: usize,
    title: &str,
    desc: &str,
    sel: bool,
) -> bool {
    let border = if sel {
        th.tutorial_topic_selected_border().to_egui()
    } else {
        egui::Color32::TRANSPARENT
    };
    let fill = if sel {
        th.surface_active().to_egui()
    } else {
        egui::Color32::TRANSPARENT
    };
    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(th.border_width.value(), border))
        .corner_radius(th.corner_radius.value())
        .inner_margin(margin_all(th.spacing_xs * 2.5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = TUTORIAL_STEP_GAP_X;
                let (cap, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
                let (cap_bg, cap_fg) = if sel {
                    (th.accent_primary().to_egui(), th.text_on_accent().to_egui())
                } else {
                    (
                        th.surface_raised().to_egui(),
                        th.text_muted_raised().to_egui(),
                    )
                };
                ui.painter()
                    .rect_filled(cap, th.corner_radius_sm.value(), cap_bg);
                ui.painter().text(
                    cap.center(),
                    egui::Align2::CENTER_CENTER,
                    n.to_string(),
                    egui::FontId::monospace(th.font_size_micro.value()),
                    cap_fg,
                );
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = STRUCT_GAP_2.value();
                    let (title_fg, desc_fg) = if sel {
                        (th.text_on_active(), th.text_on_active())
                    } else {
                        (th.text_primary(), th.text_muted())
                    };
                    ui.label(
                        egui::RichText::new(title)
                            .size(th.font_size_body.value())
                            .color(title_fg.to_egui()),
                    );
                    ui.label(
                        egui::RichText::new(desc)
                            .size(th.font_size_caption.value())
                            .color(desc_fg.to_egui()),
                    );
                });
            });
        });
    ui.interact(resp.response.rect, resp.response.id, egui::Sense::click())
        .clicked()
}

fn hsep(ui: &mut egui::Ui, th: &tasty_type_appearance::theme::Theme, width: f32) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(width, th.border_width.value()),
        egui::Sense::hover(),
    );
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        egui::Stroke::new(
            th.border_width.value(),
            th.separator.to_egui_premultiplied(),
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 선택한 주제 행(surface-active 채움)의 테두리가 정본 토큰 색인지 그린 도형으로 본다. 반투명 accent
    /// 테마도 그려, 불투명에서는 같은 값이 되는 고정 알파와 갈리게 한다.
    #[test]
    fn selected_topic_row_border_paints_the_design_token() {
        fn flatten(shape: &egui::Shape, out: &mut Vec<egui::epaint::RectShape>) {
            match shape {
                egui::Shape::Rect(r) => out.push(r.clone()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| flatten(s, out)),
                _ => {}
            }
        }
        // 반투명 accent 의 알파. 정본 식은 accent 알파에 비율을 곱한다.
        const TRANSLUCENT_ACCENT_ALPHA: u8 = 128;
        let mut colors = tasty_themes::mocha_fallback_colors();
        colors.blue = colors.blue.with_alpha(TRANSLUCENT_ACCENT_ALPHA);
        let translucent =
            tasty_type_appearance::theme::Theme::with_colors_and_zoom(colors, false, 1.0);
        assert_eq!(translucent.accent_primary().a(), TRANSLUCENT_ACCENT_ALPHA);
        for (name, th) in [
            ("mocha", tasty_themes::mocha_fallback()),
            ("translucent accent", translucent),
        ] {
            let ctx = egui::Context::default();
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    topic_row(ui, &th, 1, "T", "D", true);
                });
            });
            let mut rects = Vec::new();
            out.shapes
                .iter()
                .for_each(|c| flatten(&c.shape, &mut rects));
            let active = th.surface_active().to_egui();
            let borders: Vec<egui::Color32> = rects
                .iter()
                .filter(|r| r.fill == active && r.stroke.width > 0.0)
                .map(|r| r.stroke.color)
                .collect();
            assert_eq!(
                borders,
                vec![th.tutorial_topic_selected_border().to_egui()],
                "{name}: 선택 행 테두리"
            );
        }
    }
}
