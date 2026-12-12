//! 상세의 예산 대기 구역 — 기다리는 이유와, 몫이 잡혀 있는 상대 요청.

use tasty_agent::budget::HeldFor;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::drawer_section as section;

use super::super::model::{WorkflowGraphData, WorkflowNodeData};
use super::super::node::node_colors;
use super::{note, vspace};
use crate::i18n::{t, t_fmt};

/// 예산 게이트가 미룬 Ready task 의 이유. 몫이 잡힌 상대가 이 workflow 의 task 이고 그 행을 누르면
/// 그 task 의 id 를 돌려준다.
pub fn budget_why(
    ui: &mut egui::Ui,
    theme: &Theme,
    graph: &WorkflowGraphData,
    node: &WorkflowNodeData,
) -> Option<String> {
    let budget = node.budget.as_ref()?;
    let mut selected = None;
    section(ui, theme, t("workflow.budget.why_caption"));
    note(ui, theme, budget.why_text());
    if let Some(held) = &budget.held_for {
        vspace(ui, theme.spacing_xs);
        section(ui, theme, t("workflow.budget.held_for"));
        let here = match held {
            HeldFor::Task(id) => graph.nodes.iter().find(|n| &n.id == id),
            HeldFor::Request(_) => None,
        };
        match (here, held) {
            (Some(task), _) => {
                if held_task_row(ui, theme, task) {
                    selected = Some(task.id.clone());
                }
            }
            (None, HeldFor::Task(id) | HeldFor::Request(id)) => request_id(ui, theme, id),
        }
    }
    vspace(ui, theme.spacing_sm);
    selected
}

/// 이 workflow 의 task 로 가는 행. 이름 아래 id 를 두고 둘 다 줄을 바꿔 끝까지 읽힌다.
fn held_task_row(ui: &mut egui::Ui, theme: &Theme, task: &WorkflowNodeData) -> bool {
    let (bar, _, _) = node_colors(theme, task);
    let inner = ui
        .horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
            ui.label(
                egui::RichText::new(task.glyph())
                    .monospace()
                    .size(theme.font_size_caption.value())
                    .color(bar.to_egui()),
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&task.name)
                            .size(theme.font_size_caption.value())
                            .color(theme.text_secondary().to_egui()),
                    )
                    .wrap()
                    .selectable(false),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&task.id)
                            .monospace()
                            .size(theme.font_size_caption.value())
                            .color(theme.text_muted().to_egui()),
                    )
                    .wrap_mode(egui::TextWrapMode::Wrap)
                    .selectable(false),
                );
            });
        })
        .response;
    let resp = ui.interact(
        inner.rect,
        ui.id().with(("workflow_budget_held", &task.id)),
        egui::Sense::click(),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(t_fmt("workflow.detail.jump_hint", &task.name))
        .clicked()
}

/// 이 workflow 밖의 요청. 받은 id 를 그대로 보이고 자르지 않는다.
fn request_id(ui: &mut egui::Ui, theme: &Theme, id: &str) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(id)
                .monospace()
                .size(theme.font_size_caption.value())
                .color(theme.text_secondary().to_egui()),
        )
        .wrap_mode(egui::TextWrapMode::Wrap),
    );
}
