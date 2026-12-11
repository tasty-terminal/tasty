//! 입력 대기 블록. 답 입력란은 없고, 누가 무엇을 기다리는지와 답할 명령 한 줄을 보인다.
//! provider 대기(세션 자체의 입력 요청)는 기존 알림이 맡고 여기서는 답 명령이 있는 대기만 그린다.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    Button, ButtonVariant, ControlSize, drawer_mono_row, drawer_prose_block, drawer_section,
    drawer_text_block, margin_all, vspace,
};

use super::super::model::{
    InputWaitData, WaitFrom, WorkflowNodeData, format_clock, format_duration_ms,
};
use crate::i18n::{t, t_fmt, t_fmt2};

/// 열린 대기를 그린다. 선언한 agent 세션을 여는 버튼이 눌리면 그 세션의 surface id.
pub fn input_wait_block(
    ui: &mut egui::Ui,
    theme: &Theme,
    node: &WorkflowNodeData,
    now_ms: u64,
) -> Option<u32> {
    let wait = node.wait.as_ref()?;
    let passed = wait.deadline_passed(now_ms);
    let open = notice_box(ui, theme, wait, passed, now_ms);
    vspace(ui, theme.spacing_sm);

    if !wait.prompt.is_empty() {
        drawer_prose_block(
            ui,
            theme,
            t("workflow.input.prompt"),
            &wait.prompt,
            theme.workflow_detail_log_max_height(),
        );
        vspace(ui, theme.spacing_sm);
    }
    if !wait.choices.is_empty() {
        drawer_section(ui, theme, t("workflow.input.choices"));
        choices(ui, theme, wait);
        vspace(ui, theme.spacing_sm);
    }
    if let Some(deadline) = wait.deadline_ms {
        let at = format_clock(deadline);
        let value = if passed {
            at
        } else {
            format!(
                "{at} \u{b7} {}",
                t_fmt(
                    "workflow.input.time_left",
                    &format_duration_ms(deadline.saturating_sub(now_ms))
                )
            )
        };
        drawer_mono_row(ui, theme, t("workflow.input.deadline"), &value);
        vspace(ui, theme.spacing_sm);
    }
    // 기한이 지난 대기는 답을 받지 않으므로 명령을 보이지 않는다.
    if !passed {
        drawer_text_block(
            ui,
            theme,
            t("workflow.input.answer_with"),
            &wait.answer_command,
            theme.workflow_detail_out_max_height(),
            Some(t("workflow.input.copy_command")),
        );
        vspace(ui, theme.spacing_sm);
    }
    open
}

/// 입력 대기 색의 알림 상자. 선언한 agent 대기는 세션을 여는 버튼을 함께 둔다.
fn notice_box(
    ui: &mut egui::Ui,
    theme: &Theme,
    wait: &InputWaitData,
    passed: bool,
    now_ms: u64,
) -> Option<u32> {
    let waited = format_duration_ms(now_ms.saturating_sub(wait.since));
    let text = match (&wait.from, wait.deadline_ms.filter(|_| passed)) {
        (_, Some(deadline)) => t_fmt(
            "workflow.input.deadline_passed_notice",
            &format_clock(deadline),
        ),
        (WaitFrom::Node, None) => t_fmt("workflow.input.notice_node", &waited),
        (WaitFrom::DeclaredAgent { provider, .. }, None) => {
            t_fmt2("workflow.input.notice_declared_agent", provider, &waited)
        }
        (WaitFrom::DeclaredRun, None) => t_fmt("workflow.input.notice_declared_run", &waited),
    };
    let session = match &wait.from {
        WaitFrom::DeclaredAgent { surface_id, .. } if !passed => *surface_id,
        _ => None,
    };
    let mut open = false;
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
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text)
                        .size(theme.font_size_caption.value())
                        .color(theme.text_primary().to_egui()),
                )
                .wrap(),
            );
            if session.is_some() {
                open = Button::new(t("workflow.detail.open_session"))
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .show(ui, theme)
                    .clicked();
            }
        });
    session.filter(|_| open)
}

/// 선택지 — key(mono) 와 label 의 두 열.
fn choices(ui: &mut egui::Ui, theme: &Theme, wait: &InputWaitData) {
    egui::Grid::new(("workflow_input_choices", &wait.answer_command))
        .num_columns(2)
        .spacing(egui::vec2(
            theme.spacing_md.value(),
            theme.spacing_xs.value(),
        ))
        .show(ui, |ui| {
            for (key, label) in &wait.choices {
                ui.label(
                    egui::RichText::new(key)
                        .monospace()
                        .size(theme.font_size_caption.value())
                        .color(theme.text_primary().to_egui()),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(label.as_deref().unwrap_or_default())
                            .size(theme.font_size_caption.value())
                            .color(theme.text_secondary().to_egui()),
                    )
                    .wrap(),
                );
                ui.end_row();
            }
        });
}
