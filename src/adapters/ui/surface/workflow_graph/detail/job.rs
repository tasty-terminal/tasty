//! 선택한 job 의 상세. task 상세와 같은 틀에 job 내용을 채운다: 상태, 시작 조건, task 수, job id,
//! 시작하지 않은 이유(막은 선행 job), 아직 활성인 이유(종결하지 않은 task), 필요로 하는 job.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    TagVariant, drawer_body, drawer_mono_row, drawer_row as row, drawer_section as section, tag,
    vspace,
};

use super::super::model::{
    JobData, JobStatus, RunData, WorkflowGraphData, WorkflowStatusText as _, job_key,
};
use super::super::node::status_colors;
use super::{DetailAction, jump_row, note};
use crate::i18n::{t, t_fmt2};

/// job 상세를 `ui` 안에 채운다.
pub fn draw_job_detail(
    ui: &mut egui::Ui,
    theme: &Theme,
    graph: &WorkflowGraphData,
    run: &RunData,
    job: &JobData,
) -> Option<DetailAction> {
    let mut action =
        tasty_ui_widgets::drawer_heading(ui, theme, &job.id, t("workflow.detail.close"))
            .then_some(DetailAction::Close);

    drawer_body(ui, theme, |ui| {
        status_header(ui, theme, job);
        vspace(ui, theme.spacing_sm);
        if job.judgment_pending {
            note(ui, theme, t("workflow.job_detail.judgment_pending_notice"));
            vspace(ui, theme.spacing_sm);
        }

        wrapped_row(
            ui,
            theme,
            t("workflow.job_detail.start_condition"),
            if job.all_finished {
                t("workflow.job_detail.when.all_finished")
            } else {
                t("workflow.job_detail.when.all_succeeded")
            },
        );
        row(
            ui,
            theme,
            t("workflow.job_detail.tasks"),
            &t_fmt2(
                "workflow.job_detail.tasks_value",
                &job.tasks_final.to_string(),
                &job.tasks_total.to_string(),
            ),
        );
        drawer_mono_row(ui, theme, t("workflow.job_detail.job_id"), &job.id);

        if job.status == JobStatus::NotStarted && !job.blocking.is_empty() {
            vspace(ui, theme.spacing_sm);
            section(ui, theme, t("workflow.job_detail.why_not_started"));
            note(ui, theme, t("workflow.job_detail.not_started_body"));
            for (id, status) in &job.blocking {
                if job_row(ui, theme, id, *status) {
                    action = Some(DetailAction::Select(job_key(id)));
                }
            }
        }
        if job.status == JobStatus::Active && !job.waiting_on.is_empty() {
            vspace(ui, theme.spacing_sm);
            section(ui, theme, t("workflow.job_detail.why_active"));
            note(ui, theme, t("workflow.job_detail.why_active_body"));
            for node in job.waiting_on.iter().filter_map(|n| graph.nodes.get(*n)) {
                let (_, _, label_fg) = status_colors(theme, node.status);
                if jump_row(
                    ui,
                    theme,
                    (node.status.glyph(), label_fg),
                    &node.name,
                    node.status.tooltip_label(),
                ) {
                    action = Some(DetailAction::Select(node.id.clone()));
                }
            }
        }

        vspace(ui, theme.spacing_sm);
        if job.needs.is_empty() {
            section(ui, theme, t("workflow.job_detail.needs"));
            ui.add(
                egui::Label::new(
                    egui::RichText::new(t("workflow.job_detail.needs_none"))
                        .size(theme.font_size_caption.value())
                        .color(theme.text_placeholder().to_egui()),
                )
                .wrap(),
            );
        } else {
            section(
                ui,
                theme,
                &format!(
                    "{} \u{b7} {}",
                    t("workflow.job_detail.needs"),
                    job.needs.len()
                ),
            );
            for need in job.needs.iter().filter_map(|n| run.jobs.get(*n)) {
                if job_row(ui, theme, &need.id, need.status) {
                    action = Some(DetailAction::Select(job_key(&need.id)));
                }
            }
        }
    });

    action
}

/// 값이 상세 폭을 넘으면 줄을 바꾸는 행. 시작 조건 문장이 쓴다.
fn wrapped_row(ui: &mut egui::Ui, theme: &Theme, label: &str, value: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new(label)
                .size(theme.font_size_caption.value())
                .color(theme.text_muted().to_egui()),
        );
        ui.add(
            egui::Label::new(
                egui::RichText::new(value)
                    .size(theme.font_size_caption.value())
                    .color(theme.text_primary().to_egui()),
            )
            .wrap(),
        );
    });
}

/// 상태 기호·라벨과 `Job` 태그.
fn status_header(ui: &mut egui::Ui, theme: &Theme, job: &JobData) {
    let (_, _, label_fg) = status_colors(theme, job.status.tone());
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(job.status.glyph())
                .monospace()
                .size(theme.font_size_caption.value())
                .color(label_fg.to_egui()),
        );
        ui.label(
            egui::RichText::new(job.tooltip_label())
                .size(theme.font_size_caption.value())
                .color(label_fg.to_egui()),
        );
        tag(
            ui,
            theme,
            t("workflow.job_detail.kind_tag"),
            TagVariant::Default,
            false,
        );
    });
}

/// job 한 줄: 기호 + 이름 + 상태. 눌리면 `true`.
fn job_row(ui: &mut egui::Ui, theme: &Theme, id: &str, status: JobStatus) -> bool {
    let (_, _, label_fg) = status_colors(theme, status.tone());
    jump_row(
        ui,
        theme,
        (status.glyph(), label_fg),
        id,
        status.tooltip_label(),
    )
}
