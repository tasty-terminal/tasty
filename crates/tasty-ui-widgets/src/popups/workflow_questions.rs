//! The open questions above the workflow rows share the list scroll area.
use crate::{Button, ButtonVariant, ListCtrl, ListCtrlItem, tag_truncated, tag_width};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

#[derive(Default, Debug)]
pub struct WorkflowQuestion {
    pub label: String,
    pub meta: String,
    pub role: Option<String>,
    pub session: Option<String>,
    pub deadline: Option<String>,
    pub passed: bool,
}

impl WorkflowQuestion {
    pub fn matches(
        &self,
        query: &str,
        prompt: &str,
        task: &str,
        workflow: &str,
        workspace: &str,
    ) -> bool {
        let needle = query.trim().to_lowercase();
        needle.is_empty()
            || [
                prompt,
                &self.label,
                task,
                workflow,
                workspace,
                self.role.as_deref().unwrap_or_default(),
                self.session.as_deref().unwrap_or_default(),
            ]
            .join(" ")
            .to_lowercase()
            .contains(&needle)
    }
    fn trailing(&self, ui: &mut egui::Ui, theme: &Theme) {
        let font = egui::FontId::proportional(theme.font_size_caption.value());
        let line = self.session.as_ref().or(self.deadline.as_ref());
        let text_w = line.map_or(0., |s| {
            ui.painter()
                .layout_no_wrap(s.clone(), font.clone(), egui::Color32::PLACEHOLDER)
                .size()
                .x
        });
        let w = self
            .role
            .as_ref()
            .map_or(0., |s| tag_width(ui, theme, s))
            .max(text_w)
            .min(ui.available_width());
        if w <= 0. {
            return;
        }
        ui.allocate_ui_with_layout(
            egui::vec2(w, 0.),
            egui::Layout::top_down(egui::Align::Max),
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                if let Some(role) = &self.role {
                    tag_truncated(ui, theme, role, LogicalPx(w)).on_hover_text(role);
                }
                if let Some(text) = line {
                    let ink = if self.passed {
                        theme.workflow_phase_awaiting_label()
                    } else {
                        theme.text_muted()
                    };
                    ui.add(
                        egui::Label::new(egui::RichText::new(text).font(font).color(ink.to_egui()))
                            .wrap()
                            .selectable(false),
                    );
                }
            },
        );
    }
}

pub fn workflow_questions(
    ui: &mut egui::Ui,
    theme: &Theme,
    heading: &str,
    collapsed: &mut bool,
    rows: &[&WorkflowQuestion],
) -> Option<usize> {
    if rows.is_empty() {
        return None;
    }
    ui.push_id("open_questions", |ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        let icon = if *collapsed {
            tasty_icons::CHEVRON_RIGHT
        } else {
            tasty_icons::CHEVRON_DOWN
        };
        if Button::new(heading)
            .block(true)
            .align_start()
            .variant(ButtonVariant::Ghost)
            .leading_icon_size(theme.icon_glyph_size_sm)
            .leading_icon(&|ui, rect, ink| icon.image(rect.height(), ink).paint_at(ui, rect))
            .show(ui, theme)
            .clicked()
        {
            *collapsed = !*collapsed;
        }
        let mut clicked = None;
        if !*collapsed {
            let trailing: Vec<_> = rows
                .iter()
                .map(|q| move |ui: &mut egui::Ui, theme: &Theme| q.trailing(ui, theme))
                .collect();
            let items: Vec<_> = rows
                .iter()
                .zip(&trailing)
                .map(|(q, tr)| {
                    ListCtrlItem::new(&q.label)
                        .description(&q.meta)
                        .trailing(tr)
                })
                .collect();
            clicked = ListCtrl::new()
                .text_min_width(theme.workflow_row_name_min_width())
                .show(ui, theme, &items, None)
                .clicked;
        }
        let (_, rect) =
            ui.allocate_space(egui::vec2(ui.available_width(), theme.border_width.value()));
        ui.painter()
            .rect_filled(rect, 0., theme.separator.to_egui_premultiplied());
        clicked
    })
    .inner
}
