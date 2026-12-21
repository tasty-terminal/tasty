//! Shared first-run and reopened setup panel. The host owns edits, I/O and translations.
use crate::{Button, ButtonVariant, ControlSize};
use egui::{Align, Align2, FontId, Layout, Rect, Sense, Ui, UiBuilder, pos2, vec2};
use tasty_type_appearance::theme::Theme;

pub struct Panel<'a> {
    pub steps: [&'a str; 7],
    pub step: usize,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub quit: &'a str,
    pub back: &'a str,
    pub primary: &'a str,
    pub skip: Option<&'a str>,
    pub status: Option<&'a str>,
    pub busy: bool,
    pub can_advance: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Action {
    #[default]
    None,
    Quit,
    Back,
    Skip,
    Next,
}

pub fn size(t: &Theme) -> egui::Vec2 {
    vec2(
        t.setup_wizard_width().value(),
        t.setup_wizard_height().value(),
    )
}

fn highlight(ui: &Ui, t: &Theme, r: Rect) {
    ui.painter()
        .rect_filled(r, t.corner_radius.value(), t.surface_active().to_egui());
    ui.painter().rect_filled(
        Rect::from_min_size(r.min, vec2(t.selection_edge_width.value(), r.height())),
        0.0,
        t.accent_primary_on_active().to_egui(),
    );
}

fn rail(ui: &Ui, t: &Theme, p: &Panel<'_>, area: Rect) {
    let gap = t.setup_gap().value();
    let glyph = t.icon_glyph_size_sm.value();
    let h = ControlSize::Md.height(t);
    let pad = t.setup_pad().value();
    let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    for (i, name) in p.steps.iter().enumerate() {
        let y = area.top() + pad + i as f32 * (h + t.spacing_xs.value());
        let row = Rect::from_min_size(
            pos2(area.left() + gap, y),
            vec2(area.width() - gap * 2.0, h),
        );
        let fg = if i == p.step {
            highlight(ui, t, row);
            t.text_on_active()
        } else if i < p.step {
            tasty_icons::CHECK
                .image(glyph, t.accent_success_raised().to_egui())
                .paint_at(
                    ui,
                    Rect::from_center_size(
                        pos2(row.left() + gap + glyph * 0.5, row.center().y),
                        vec2(glyph, glyph),
                    ),
                );
            t.text_secondary()
        } else {
            t.text_muted()
        };
        painter.text(
            pos2(row.left() + gap * 2.0 + glyph, row.center().y),
            Align2::LEFT_CENTER,
            *name,
            FontId::proportional(t.font_size_body.value()),
            fg.to_egui(),
        );
    }
}

pub fn choice(ui: &mut Ui, t: &Theme, name: &str, on: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), ControlSize::Md.height(t)),
        Sense::click(),
    );
    let pad = t.setup_gap().value();
    let fg = if on {
        highlight(ui, t, rect);
        let glyph = t.icon_glyph_size_sm.value();
        tasty_icons::CHECK
            .image(glyph, t.text_on_active().to_egui())
            .paint_at(
                ui,
                Rect::from_center_size(
                    pos2(rect.right() - pad - glyph * 0.5, rect.center().y),
                    vec2(glyph, glyph),
                ),
            );
        t.text_on_active()
    } else {
        if response.hovered() || response.has_focus() {
            ui.painter()
                .rect_filled(rect, t.corner_radius.value(), t.surface_hover().to_egui());
        }
        t.text_secondary()
    };
    // 체크 표시 자리를 남기고 한 줄에 넣는다. 설치한 테마의 이름은 길이를 알 수 없다.
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        FontId::proportional(t.font_size_body.value()),
        fg.to_egui(),
    );
    let check = t.icon_glyph_size_sm.value() + pad;
    job.wrap =
        egui::text::TextWrapping::truncate_at_width((rect.width() - pad * 2.0 - check).max(0.0));
    let galley = ui.painter().layout_job(job);
    let elided = galley.elided;
    ui.painter().galley(
        pos2(rect.left() + pad, rect.center().y - galley.size().y * 0.5),
        galley,
        fg.to_egui(),
    );
    let response = if elided {
        response.on_hover_text(name)
    } else {
        response
    };
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), on, name)
    });
    response
}

/// 테마 하나를 그 테마의 색으로 그린 표본과 이름. 표본이나 이름을 누르면 참이다.
pub fn theme_card(ui: &mut Ui, t: &Theme, name: &str, sample: &Theme, on: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), t.setup_gap().value() * 5.0),
        Sense::click(),
    );
    ui.painter()
        .rect_filled(rect, t.corner_radius.value(), sample.bg_app().to_egui());
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "~ $",
        FontId::monospace(t.font_size_caption.value()),
        sample.text_primary().to_egui(),
    );
    choice(ui, t, name, on).clicked() || response.clicked()
}

pub fn draw(ui: &mut Ui, t: &Theme, p: &Panel<'_>, body: impl FnOnce(&mut Ui)) -> Action {
    let (area, _) = ui.allocate_exact_size(size(t).min(ui.available_size()), Sense::hover());
    let pad = t.setup_pad().value();
    let gap = t.setup_gap().value();
    let row = ControlSize::Md.height(t);
    let y = area.bottom() - row - t.setup_footer_pad_y().value() * 2.0;
    let x = area.left() + t.setup_rail_width().value();
    let stroke = egui::Stroke::new(t.border_width.value(), t.separator.to_egui_premultiplied());
    ui.painter().hline(area.x_range(), y, stroke);
    ui.painter().vline(x, area.top()..=y, stroke);
    rail(ui, t, p, Rect::from_min_max(area.min, pos2(x, y)));
    let mut end = y;
    if let Some(line) = p.status {
        end -= row + gap * 2.0;
        ui.painter().hline(x..=area.right(), end, stroke);
        let r = Rect::from_min_max(pos2(x + pad, end + gap), pos2(area.right() - pad, y - gap));
        let mut status = ui.new_child(UiBuilder::new().max_rect(r));
        status.set_clip_rect(r.intersect(ui.clip_rect()));
        status.label(
            egui::RichText::new(line)
                .color(t.text_secondary().to_egui())
                .size(t.font_size_caption.value()),
        );
    }
    // 스크롤 막대가 내용을 덮지 않게 오른쪽 여백까지 스크롤 영역에 넣고 내용 폭에서 그만큼 뺀다.
    let content = Rect::from_min_max(
        pos2(x + pad, area.top() + pad),
        pos2(area.right(), end - pad),
    );
    let mut column = ui.new_child(
        UiBuilder::new()
            .max_rect(content)
            .layout(Layout::top_down(Align::Min)),
    );
    column.set_clip_rect(content.intersect(ui.clip_rect()));
    egui::ScrollArea::vertical()
        .auto_shrink([false, true])
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
        .id_salt(("setup", p.step))
        .show(&mut column, |ui| {
            ui.set_width(ui.available_width() - pad);
            ui.spacing_mut().item_spacing.y = gap;
            ui.horizontal_top(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    ui.label(
                        egui::RichText::new(format!("{} / {}", p.step + 1, p.steps.len()))
                            .monospace()
                            .size(t.font_size_caption.value())
                            .color(t.text_muted().to_egui()),
                    );
                    ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                        ui.label(
                            egui::RichText::new(p.title)
                                .size(t.font_size_max.value())
                                .color(t.text_primary().to_egui()),
                        );
                    });
                });
            });
            if !p.subtitle.is_empty() {
                ui.label(
                    egui::RichText::new(p.subtitle)
                        .size(t.font_size_body.value())
                        .color(t.text_muted().to_egui()),
                );
            }
            ui.add_space(t.spacing_xs.value());
            ui.add_enabled_ui(!p.busy, body);
        });
    let mut action = Action::None;
    let r = Rect::from_min_size(
        pos2(area.left() + pad, y + t.setup_footer_pad_y().value()),
        vec2(area.width() - pad * 2.0, row),
    );
    let mut buttons = ui.new_child(
        UiBuilder::new()
            .max_rect(r)
            .layout(Layout::left_to_right(Align::Center)),
    );
    buttons.spacing_mut().item_spacing.x = gap;
    let button = |ui: &mut Ui, text: &str, variant, enabled| {
        Button::new(text)
            .variant(variant)
            .size(ControlSize::Md)
            .enabled(enabled && !p.busy)
            .show(ui, t)
            .clicked()
    };
    if button(&mut buttons, p.quit, ButtonVariant::Ghost, true) {
        action = Action::Quit;
    }
    buttons.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if button(ui, p.primary, ButtonVariant::Primary, p.can_advance) {
            action = Action::Next;
        }
        if let Some(text) = p.skip
            && button(ui, text, ButtonVariant::Ghost, true)
        {
            action = Action::Skip;
        }
        if p.step > 0 && button(ui, p.back, ButtonVariant::Secondary, true) {
            action = Action::Back;
        }
    });
    action
}
