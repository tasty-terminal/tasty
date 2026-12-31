//! 상세의 예산 대기 구역 — 기다리는 이유와, 몫이 잡혀 있는 상대 요청.

use tasty_agent::budget::HeldFor;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::drawer_section as section;

use super::super::model::{WorkflowGraphData, WorkflowNodeData};
use super::super::node::node_colors;
use super::{note, vspace};
use crate::i18n::{t, t_fmt};

/// 예산 게이트가 미룬 Ready task 의 이유 모두. 몫이 잡힌 상대가 이 workflow 의 task 이고 그 행을 누르면
/// 그 노드의 id 를 돌려준다.
pub fn budget_why(
    ui: &mut egui::Ui,
    theme: &Theme,
    graph: &WorkflowGraphData,
    node: &WorkflowNodeData,
) -> Option<String> {
    let budget = node.budget.as_ref()?;
    let mut selected = None;
    section(ui, theme, t("workflow.budget.why_caption"));
    for text in budget.why_texts() {
        note(ui, theme, text);
    }
    if let Some(held) = &budget.held_for {
        vspace(ui, theme.spacing_xs);
        section(ui, theme, t("workflow.budget.held_for"));
        let (HeldFor::Task(id) | HeldFor::Request(id)) = held;
        let here = match held {
            HeldFor::Task(_) => graph.nodes.iter().find(|n| n.task_run.as_ref() == Some(id)),
            HeldFor::Request(_) => None,
        };
        match here {
            Some(task) => {
                if held_task_row(ui, theme, task, id) {
                    selected = Some(task.id.clone());
                }
            }
            None => request_id(ui, theme, id),
        }
    }
    vspace(ui, theme.spacing_sm);
    selected
}

/// 이 workflow 의 task 로 가는 행. 이름 아래 task 실행 id 를 두고 둘 다 줄을 바꿔 끝까지 읽힌다.
fn held_task_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    task: &WorkflowNodeData,
    task_run: &str,
) -> bool {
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
                        egui::RichText::new(task_run)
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
        ui.scope_id().with(("workflow_budget_held", &task.id)),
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

#[cfg(test)]
mod tests {
    use tasty_agent::TaskState;
    use tasty_agent::budget::{HeldFor, TaskWait, TaskWaitWhy};

    use super::super::super::model::build_graph;
    use crate::i18n::t;

    /// 이유 사이는 상세의 항목 간격 하나다. 갤러리 표본도 같은 값을 잰다.
    #[test]
    fn two_reasons_are_one_item_gap_apart() {
        use crate::runtime::workflow_query::TaskDefs;
        use crate::runtime::workflow_query::fixtures::{card, cards, run, slot};
        let mut held = card("tr-1", TaskState::Ready);
        held.budget_wait = Some(TaskWait {
            task_id: "tr-1".into(),
            whys: vec![TaskWaitWhy::MemoryPressure, TaskWaitWhy::ProtectedFor],
            held_for: Some(HeldFor::Request("r9".into())),
        });
        let graph = build_graph(
            &run("r1", vec![("build", vec![slot("held", Some("tr-1"))])]),
            &cards(vec![held]),
            &TaskDefs::new(),
        );
        let theme = crate::theme::theme();
        let ctx = tasty_egui_theme::new_context();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 900.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_pass(input, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    super::super::draw_detail(
                        ui,
                        &theme,
                        &graph,
                        &graph.nodes[0],
                        0,
                        &mut Default::default(),
                        false,
                    );
                })
            });
        });
        out.textures_delta.clear();
        let row = |text: &str| {
            out.shapes
                .iter()
                .find_map(|c| match &c.shape {
                    egui::Shape::Text(s) if s.galley.text() == text => {
                        Some(s.galley.rect.translate(s.pos.to_vec2()))
                    }
                    _ => None,
                })
                .expect("reason row")
        };
        let gap = row(t("workflow.budget.why.protected_for")).top()
            - row(t("workflow.budget.why.memory_pressure")).bottom();
        assert!(
            (gap - theme.spacing_xs.value()).abs() < 0.5,
            "gap {gap}, spacing_xs {}",
            theme.spacing_xs.value()
        );
    }
}
