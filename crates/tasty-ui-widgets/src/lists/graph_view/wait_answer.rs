//! Task questions in a workflow drawer. The caller owns drafts and submits answers.

use crate::settings::settings_share::notice_box;
use crate::{
    Button, ButtonVariant, ControlSize, Input, PendingIndicator, ShareTone, drawer_mono_row,
    drawer_prose_block, drawer_section, drawer_text_block, margin_all, paint_control_ring,
};
use egui::{Color32, RichText, Ui, vec2};
use std::time::Duration;
use tasty_design_tokens::generated::semantic::{FONT_WEIGHT_SEMIBOLD, MOTION_BUSY_DELAY};
use tasty_egui_theme::app_fonts::ui_family_for_weight;
use tasty_type_appearance::theme::Theme;

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct WaitDraft {
    pub choice: Option<String>,
    /// Optional comment for a choice, required answer otherwise.
    pub text: String,
}

impl WaitDraft {
    pub fn ready(&self, choices: bool) -> bool {
        if choices {
            self.choice.is_some()
        } else {
            !self.text.trim().is_empty()
        }
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitAnswer<'a> {
    #[default]
    Editing,
    Sending(Duration),
    Invalid,
    Failed(&'a str),
    Sent,
    AlreadyAnswered(&'a str),
    Closed(Option<&'a str>),
}

impl WaitAnswer<'_> {
    pub fn finished(self) -> bool {
        matches!(
            self,
            Self::Sent | Self::AlreadyAnswered(_) | Self::Closed(_)
        )
    }
    fn can_send(self, draft: &WaitDraft, choices: bool) -> bool {
        matches!(self, Self::Editing | Self::Failed(_)) && draft.ready(choices)
    }
}

#[derive(Default, Debug, Clone, Copy)]
pub enum WaitPreview {
    #[default]
    Live,
    Hover(usize),
    Focus(usize),
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitEvent {
    #[default]
    None,
    Edited,
    Send,
    Session,
}

#[derive(Default)]
pub struct WaitResponse {
    pub event: WaitEvent,
    pub text_input_active: bool,
}

#[derive(Default)]
pub struct WaitNotice<'a> {
    pub lines: Vec<String>,
    pub caption: Option<(&'a str, String)>,
    pub session: Option<&'a str>,
}

fn bold(ui: &Ui, theme: &Theme, text: &str) -> RichText {
    RichText::new(text)
        .size(theme.font_size_caption.value())
        .family(ui_family_for_weight(ui.ctx(), FONT_WEIGHT_SEMIBOLD))
        .color(theme.text_primary().to_egui())
}

impl WaitNotice<'_> {
    pub fn show(self, ui: &mut Ui, theme: &Theme) -> bool {
        egui::Frame::NONE
            .fill(theme.workflow_phase_awaiting_bg().to_egui())
            .stroke(egui::Stroke::new(
                theme.border_width.value(),
                theme.workflow_phase_awaiting().to_egui(),
            ))
            .corner_radius(theme.corner_radius_sm.value())
            .inner_margin(margin_all(theme.spacing_sm))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
                for line in self.lines {
                    ui.add(
                        egui::Label::new(
                            RichText::new(line)
                                .size(theme.font_size_caption.value())
                                .color(theme.text_primary().to_egui()),
                        )
                        .wrap(),
                    );
                }
                if let Some((caption, rest)) = self.caption {
                    let mut job = egui::text::LayoutJob::default();
                    let style = egui::TextFormat::simple(
                        egui::FontId::proportional(theme.font_size_caption.value()),
                        theme.text_primary().to_egui(),
                    );
                    let mut strong = style.clone();
                    strong.font_id.family = ui_family_for_weight(ui.ctx(), FONT_WEIGHT_SEMIBOLD);
                    job.append(caption, 0., strong);
                    if !rest.is_empty() {
                        job.append(&format!(" · {rest}"), 0., style);
                    }
                    ui.add(egui::Label::new(job).wrap());
                }
                self.session.is_some_and(|label| {
                    Button::new(label)
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                        .show(ui, theme)
                        .clicked()
                })
            })
            .inner
    }
}

pub struct WaitBlock<'a> {
    pub t: fn(&'static str) -> &'static str,
    pub prompt: &'a str,
    pub choices: Vec<(&'a str, &'a str)>,
    pub deadline: Option<String>,
    pub command: &'a str,
    pub notice: WaitNotice<'a>,
    pub assigned: bool,
    pub passed: bool,
    pub remote: bool,
    pub declared_agent: bool,
    pub answer: WaitAnswer<'a>,
    pub preview: WaitPreview,
}

impl WaitBlock<'_> {
    pub fn open(&self) -> bool {
        !self.answer.finished() && !self.assigned && !self.passed
    }
    pub fn form(&self) -> bool {
        self.open() && !self.remote
    }
    pub fn show(mut self, ui: &mut Ui, theme: &Theme, draft: &mut WaitDraft) -> WaitResponse {
        let t = self.t;
        let mut response = WaitResponse::default();
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = theme.spacing_md.value();
            if !self.answer.finished() && std::mem::take(&mut self.notice).show(ui, theme) {
                response.event = WaitEvent::Session;
            }
            if !self.prompt.is_empty() {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
                    drawer_prose_block(
                        ui,
                        theme,
                        t("workflow.input.prompt"),
                        self.prompt,
                        theme.workflow_detail_log_max_height(),
                    );
                });
            }
            if self.answer.finished() {
                self.result(ui, theme, draft);
                return;
            }
            let mut edited = false;
            if !self.choices.is_empty() {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
                    drawer_section(ui, theme, t("workflow.input.choices"));
                    if self.form() {
                        edited = self.radio(ui, theme, draft);
                        if !edited {
                            self.error(ui, theme);
                        }
                    } else {
                        self.read_only(ui, theme);
                    }
                });
            }
            if let Some(at) = &self.deadline {
                drawer_mono_row(ui, theme, t("workflow.input.deadline"), at);
            }
            if self.form() {
                let change = self.field(ui, theme, draft, edited);
                response.text_input_active = change.text_input_active;
                if change.event != WaitEvent::None {
                    response.event = change.event;
                }
            }
            if self.open() && !self.command.is_empty() {
                drawer_text_block(
                    ui,
                    theme,
                    t("workflow.input.answer_with"),
                    self.command,
                    theme.workflow_detail_out_max_height(),
                    Some(t("workflow.input.copy_command")),
                );
            }
        });
        response
    }

    fn error(&self, ui: &mut Ui, theme: &Theme) {
        let message = match self.answer {
            WaitAnswer::Invalid => (self.t)("workflow.input.rejected.invalid_answer"),
            WaitAnswer::Failed(reason) => reason,
            _ => return,
        };
        ui.label(
            RichText::new(message)
                .size(theme.font_size_caption.value())
                .color(theme.accent_danger_raised().to_egui()),
        );
    }

    fn field(
        &self,
        ui: &mut Ui,
        theme: &Theme,
        draft: &mut WaitDraft,
        mut edited: bool,
    ) -> WaitResponse {
        let t = self.t;
        let choice = !self.choices.is_empty();
        let sending = matches!(self.answer, WaitAnswer::Sending(_));
        let field = ui
            .vertical(|ui| {
                ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
                drawer_section(
                    ui,
                    theme,
                    if choice {
                        t("workflow.input.comment")
                    } else {
                        t("workflow.input.answer")
                    },
                );
                let field = Input::new()
                    .id(ui.make_persistent_id("reply"))
                    .width(ui.available_width())
                    .enabled(!sending)
                    .invalid(!choice && self.answer == WaitAnswer::Invalid)
                    .placeholder(if choice {
                        t("workflow.input.comment_placeholder")
                    } else {
                        t("workflow.input.answer_placeholder")
                    })
                    .show(ui, theme, &mut draft.text);
                edited |= field.changed();
                if !choice && !edited {
                    self.error(ui, theme);
                }
                field
            })
            .inner;
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let state = if edited {
            WaitAnswer::Editing
        } else {
            self.answer
        };
        let enabled = state.can_send(draft, choice);
        let clicked = ui
            .allocate_ui_with_layout(
                vec2(ui.available_width(), ControlSize::Sm.height(theme)),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if let WaitAnswer::Sending(elapsed) = state {
                        ui.ctx().request_repaint_after(Duration::from_millis(16));
                        if elapsed >= Duration::from_millis(MOTION_BUSY_DELAY as u64) {
                            PendingIndicator {
                                label: t("workflow.input.sending"),
                                time: "",
                                compact: false,
                                details: "",
                                open: false,
                            }
                            .show(ui, theme);
                            return false;
                        }
                    }
                    Button::new(t("workflow.input.send"))
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .enabled(enabled)
                        .show(ui, theme)
                        .clicked()
                },
            )
            .inner;
        let event = if enabled && (enter || clicked) {
            WaitEvent::Send
        } else if edited {
            WaitEvent::Edited
        } else {
            WaitEvent::None
        };
        WaitResponse {
            event,
            text_input_active: field.has_focus(),
        }
    }

    fn result(&self, ui: &mut Ui, theme: &Theme, draft: &WaitDraft) {
        let t = self.t;
        ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
        match self.answer {
            WaitAnswer::Closed(reason) => {
                notice_box(
                    ui,
                    theme,
                    ShareTone::Warning,
                    t("workflow.input.rejected.wait_closed"),
                    None,
                    &reason.map(str::to_owned).into_iter().collect::<Vec<_>>(),
                    None,
                );
                return;
            }
            WaitAnswer::AlreadyAnswered(message) => {
                notice_box(
                    ui,
                    theme,
                    ShareTone::Info,
                    "",
                    None,
                    &[message.to_owned()],
                    None,
                );
                drawer_section(ui, theme, t("workflow.input.recorded_answer"));
            }
            _ => {
                ui.label(bold(
                    ui,
                    theme,
                    &format!(
                        "{} · {}",
                        t("workflow.input.sent"),
                        t("workflow.input.sent_by_you")
                    ),
                ));
            }
        }
        let body = |text: &str| {
            RichText::new(text)
                .size(theme.font_size_caption.value())
                .color(theme.text_secondary().to_egui())
        };
        if let Some(key) = &draft.choice {
            ui.horizontal_wrapped(|ui| {
                ui.label(body(key).monospace());
                if let Some((_, label)) = self.choices.iter().find(|(k, _)| *k == key)
                    && !label.is_empty()
                {
                    ui.label(body(&format!("· {label}")));
                }
            });
        }
        if !draft.text.is_empty() {
            ui.add(egui::Label::new(body(&draft.text)).wrap());
        }
        if self.declared_agent && self.answer == WaitAnswer::Sent {
            ui.label(body(t("workflow.input.answered_note")));
        }
    }

    fn read_only(&self, ui: &mut Ui, theme: &Theme) {
        let size = theme.font_size_caption.value();
        let width = ui.available_width();
        let key_w = self
            .choices
            .iter()
            .map(|(k, _)| {
                ui.painter()
                    .layout_no_wrap(
                        k.to_string(),
                        egui::FontId::monospace(size),
                        Color32::PLACEHOLDER,
                    )
                    .size()
                    .x
            })
            .fold(0., f32::max)
            .min(width * 0.4);
        for &(key, label) in &self.choices {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = theme.spacing_md.value();
                ui.add_sized(
                    vec2(key_w, 0.),
                    egui::Label::new(
                        RichText::new(key)
                            .monospace()
                            .size(size)
                            .color(theme.text_primary().to_egui()),
                    )
                    .wrap(),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(label)
                            .size(size)
                            .color(theme.text_secondary().to_egui()),
                    )
                    .wrap(),
                );
            });
        }
    }

    fn radio(&self, ui: &mut Ui, theme: &Theme, draft: &mut WaitDraft) -> bool {
        let disabled = matches!(self.answer, WaitAnswer::Sending(_));
        let mut picked = None;
        for (i, &(key, label)) in self.choices.iter().enumerate() {
            let checked = draft.choice.as_deref() == Some(key);
            let resp = choice_row(ui, theme, (key, label), checked, disabled, i, self.preview);
            if disabled {
                continue;
            }
            if resp.clicked() {
                picked = Some(i);
                resp.request_focus();
            }
            if resp.has_focus() {
                ui.memory_mut(|m| {
                    m.set_focus_lock_filter(
                        resp.id,
                        egui::EventFilter {
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            ..Default::default()
                        },
                    )
                });
                use egui::Key::*;
                let n = self.choices.len();
                for (arrow, step) in [
                    (ArrowUp, n - 1),
                    (ArrowLeft, n - 1),
                    (ArrowRight, 1),
                    (ArrowDown, 1),
                ] {
                    if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, arrow)) {
                        let next = (i + step) % n;
                        picked = Some(next);
                        ui.memory_mut(|m| m.request_focus(ui.make_persistent_id(("choice", next))));
                    }
                }
            }
        }
        if let Some(i) = picked {
            draft.choice = Some(self.choices[i].0.to_owned());
        }
        picked.is_some()
    }
}

fn colors(theme: &Theme, disabled: bool, checked: bool, hover: bool) -> (Color32, Color32) {
    if disabled {
        (
            theme.state_disabled_fill().to_egui(),
            theme.state_disabled_fg().to_egui(),
        )
    } else if checked {
        (
            theme.surface_active().to_egui(),
            theme.text_on_active().to_egui(),
        )
    } else if hover {
        (
            theme.overlay_hover().to_egui_premultiplied(),
            theme.text_primary().to_egui(),
        )
    } else {
        (Color32::TRANSPARENT, theme.text_secondary().to_egui())
    }
}

fn choice_row(
    ui: &mut Ui,
    theme: &Theme,
    (key, label): (&str, &str),
    checked: bool,
    disabled: bool,
    index: usize,
    preview: WaitPreview,
) -> egui::Response {
    let gap = theme.spacing_sm.value();
    let glyph = theme.icon_glyph_size_sm.value();
    let size = theme.font_size_caption.value();
    let available = ui.available_width();
    let w = (available - gap * 3. - if checked { glyph + gap } else { 0. }).max(1.);
    let k = ui.painter().layout(
        key.into(),
        egui::FontId::monospace(size),
        Color32::PLACEHOLDER,
        w * 0.4,
    );
    let l = ui.painter().layout(
        label.into(),
        egui::FontId::proportional(size),
        Color32::PLACEHOLDER,
        w - k.size().x,
    );
    let h = ControlSize::Md
        .height(theme)
        .max(k.size().y.max(l.size().y) + 2. * theme.spacing_xs.value());
    let (_, rect) = ui.allocate_space(vec2(available, h));
    let resp = ui.interact(
        rect,
        ui.make_persistent_id(("choice", index)),
        if disabled {
            egui::Sense::hover()
        } else {
            egui::Sense::click()
        },
    );
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::RadioButton,
            !disabled,
            checked,
            format!("{key} {label}"),
        )
    });
    let (bg, fg) = colors(
        theme,
        disabled,
        checked,
        resp.hovered() || matches!(preview,WaitPreview::Hover(i) if i==index),
    );
    let r = theme.corner_radius.value();
    let p = ui.painter();
    p.rect_filled(rect, r, bg);
    let y = rect.center().y;
    let x = rect.left() + gap;
    p.galley(egui::pos2(x + gap + k.size().x, y - l.size().y / 2.), l, fg);
    p.galley(egui::pos2(x, y - k.size().y / 2.), k, fg);
    if checked {
        if !disabled {
            p.rect_filled(
                egui::Rect::from_min_size(rect.min, vec2(theme.selection_edge_width.value(), h)),
                0.,
                theme.accent_primary().to_egui(),
            );
        }
        tasty_icons::CHECK.image(glyph, fg).paint_at(
            ui,
            egui::Rect::from_center_size(
                egui::pos2(rect.right() - gap - glyph / 2., y),
                vec2(glyph, glyph),
            ),
        );
    }
    if !disabled && (resp.has_focus() || matches!(preview,WaitPreview::Focus(i) if i==index)) {
        paint_control_ring(
            p,
            theme,
            rect,
            r,
            theme.focus_ring_offset,
            theme.border_focus().to_egui(),
        );
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn choice_state_precedence() {
        let t = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.);
        assert_eq!(
            colors(&t, false, false, false).1,
            t.text_secondary().to_egui()
        );
        assert_eq!(colors(&t, false, false, true).1, t.text_primary().to_egui());
        assert_eq!(
            colors(&t, false, true, true).0,
            t.surface_active().to_egui()
        );
        assert_eq!(
            colors(&t, true, true, true).0,
            t.state_disabled_fill().to_egui()
        );
    }
    #[test]
    fn send_requires_an_editable_ready_draft() {
        let mut d = WaitDraft::default();
        assert!(!WaitAnswer::Editing.can_send(&d, false));
        d.text = "comment".into();
        assert!(!WaitAnswer::Editing.can_send(&d, true));
        assert!(WaitAnswer::Editing.can_send(&d, false));
        assert!(!WaitAnswer::Invalid.can_send(&d, false));
        assert!(!WaitAnswer::Sending(Duration::ZERO).can_send(&d, false));
    }
}
