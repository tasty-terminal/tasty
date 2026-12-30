//! 선택 노드의 상세 내용. 위치·구분선·바탕 틀은 공통 그래프 뷰의 상세 자리가 정한다.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    Button, ButtonVariant, ControlSize, TagVariant, drawer_body, drawer_log_block, drawer_mono_row,
    drawer_row as row, drawer_section as section, drawer_text_block, drop_size, margin_all, tag,
    vspace,
};
use tasty_workflow_runtime::view::FailurePolicy;

use super::model::{
    NodeSkip, WorkflowGraphData, WorkflowNodeData, WorkflowRelation, WorkflowStatus, format_clock,
    format_duration_ms, job_key, kind_label, node_duration,
};
use super::node::{node_colors, status_colors};
use crate::i18n::{t, t_fmt, t_fmt2};

mod budget;
mod input;
mod job;

pub use job::draw_job_detail;

/// 상세 패널에서 나온 사용자 조작.
pub enum DetailAction {
    /// 의존성 행을 눌러 그 노드나 job 으로 선택을 옮긴다.
    Select(String),
    /// 닫기 — 선택을 풀어 패널 자체를 접는다.
    Close,
    /// 입력을 기다리는 agent 세션의 surface 를 사용자 앞으로 가져온다. 사용자 조작 전용이다.
    OpenSession(u32),
}

/// 상세 콘텐츠를 `ui` 안에 채운다.
pub fn draw_detail(
    ui: &mut egui::Ui,
    theme: &Theme,
    graph: &WorkflowGraphData,
    node: &WorkflowNodeData,
    now_ms: u64,
) -> Option<DetailAction> {
    let mut action =
        tasty_ui_widgets::drawer_heading(ui, theme, &node.name, t("workflow.detail.close"))
            .then_some(DetailAction::Close);

    drawer_body(ui, theme, |ui| {
        status_header(ui, theme, node, now_ms);
        vspace(ui, theme.spacing_sm);
        job_note(ui, theme, node);
        if let Some(surface) = awaiting_notice(ui, theme, node, now_ms) {
            action = Some(DetailAction::OpenSession(surface));
        }
        if let Some(surface) = input::input_wait_block(ui, theme, node, now_ms) {
            action = Some(DetailAction::OpenSession(surface));
        }
        if let Some(closed) = node.wait_closed {
            section(ui, theme, t("workflow.detail.wait_closed"));
            note(ui, theme, closed.text());
            vspace(ui, theme.spacing_sm);
        }
        if let Some(id) = budget::budget_why(ui, theme, graph, node) {
            action = Some(DetailAction::Select(id));
        }
        unknown_reason(ui, theme, node);

        row(ui, theme, t("workflow.detail.job"), &node.job.name);
        row(
            ui,
            theme,
            t("workflow.detail.on_failure"),
            on_failure_label(node.on_failure),
        );
        if let Some(started) = node.started_at {
            row(
                ui,
                theme,
                t("workflow.detail.started"),
                &format_clock(started),
            );
        }
        if let Some(activity) = &node.activity {
            let timing = activity.timing(now_ms);
            row(
                ui,
                theme,
                t("workflow.detail.duration"),
                &format_duration_ms(timing.elapsed_ms),
            );
            row(
                ui,
                theme,
                t("workflow.detail.waiting"),
                &format_duration_ms(timing.waiting_ms),
            );
            row(
                ui,
                theme,
                t("workflow.detail.executing"),
                &format_duration_ms(timing.executing_ms),
            );
            if timing.unmeasured_ms > 0 {
                row(
                    ui,
                    theme,
                    t("workflow.detail.unmeasured"),
                    &format_duration_ms(timing.unmeasured_ms),
                );
            }
        } else if let Some(d) = node_duration(node, now_ms) {
            row(ui, theme, t("workflow.detail.duration"), &d);
        }
        if let Some(code) = node.exit_code {
            row(ui, theme, t("workflow.detail.exit_code"), &code.to_string());
        }
        if let Some(task_run) = &node.task_run {
            drawer_mono_row(ui, theme, t("workflow.detail.task_run"), task_run);
        }

        // human_input task 는 프로세스도 세션도 없어 명령과 출력 블록이 없다.
        if node.command_kind.as_deref() != Some("human_input")
            && let Some(command) = &node.command_text
        {
            vspace(ui, theme.spacing_sm);
            drawer_text_block(
                ui,
                theme,
                t("workflow.detail.command"),
                command,
                theme.workflow_detail_out_max_height(),
                None,
            );
        }

        let from_jobs = from_job_sources(graph, node);
        if !node.incoming.is_empty() || !from_jobs.is_empty() {
            vspace(ui, theme.spacing_sm);
            section(
                ui,
                theme,
                &format!(
                    "{label} \u{b7} {count}",
                    label = t("workflow.detail.dependencies"),
                    count = node.incoming.len() + from_jobs.len()
                ),
            );
            for job in from_jobs {
                let (_, _, label_fg) = status_colors(theme, job.status.tone());
                if jump_row(
                    ui,
                    theme,
                    (job.status.glyph(), label_fg),
                    &job.id,
                    WorkflowRelation::FromJob.label(),
                ) {
                    action = Some(DetailAction::Select(job_key(&job.id)));
                }
            }
            for (idx, rel) in &node.incoming {
                let Some(dep) = graph.nodes.get(*idx) else {
                    continue;
                };
                if dependency_row(ui, theme, dep, rel.label()) {
                    action = Some(DetailAction::Select(dep.id.clone()));
                }
            }
        }

        if let Some(err) = &node.error_tail {
            vspace(ui, theme.spacing_sm);
            drawer_text_block(
                ui,
                theme,
                t("workflow.detail.error"),
                err,
                theme.workflow_detail_log_max_height(),
                Some(t("workflow.detail.copy")),
            );
        }
        if node.output_tail.is_some() || node.output_dropped.is_some() {
            let cut = node.output_dropped.map(|bytes| {
                let amount = drop_size(bytes);
                if node.output_tail.is_some() {
                    t_fmt("workflow.detail.output_truncated", &amount)
                } else {
                    t_fmt("workflow.detail.output_emptied", &amount)
                }
            });
            vspace(ui, theme.spacing_sm);
            drawer_log_block(
                ui,
                theme,
                t("workflow.detail.output"),
                node.output_tail.as_deref(),
                cut.as_deref(),
                theme.workflow_detail_out_max_height(),
                Some(t("workflow.detail.copy")),
            );
        }
    });

    action
}

/// 이 task 의 입력으로 결과를 주는 job 들.
fn from_job_sources<'a>(
    graph: &'a WorkflowGraphData,
    node: &WorkflowNodeData,
) -> Vec<&'a super::model::JobData> {
    let run = &graph.run;
    let Some(index) = graph.nodes.iter().position(|n| n.id == node.id) else {
        return Vec::new();
    };
    run.shape
        .from_job
        .iter()
        .filter(|(_, to)| *to == index)
        .filter_map(|(job, _)| run.jobs.get(*job))
        .collect()
}

/// 아직 열리지 않은 job 의 task, job 이 시작하지 않아 건너뛴 task 의 한 줄 안내.
fn job_note(ui: &mut egui::Ui, theme: &Theme, node: &WorkflowNodeData) {
    let job = &node.job;
    let text = if node.waits_for_its_job() {
        t_fmt("workflow.detail.job_pending_note", &job.name)
    } else if node.status == WorkflowStatus::Skipped && node.skip == Some(NodeSkip::JobNotStarted) {
        t_fmt("workflow.detail.job_not_started_note", &job.name)
    } else {
        return;
    };
    note(ui, theme, &text);
    vspace(ui, theme.spacing_sm);
}

/// 상세 안의 설명 한 문단. 폭에 맞춰 줄을 바꾼다.
fn note(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .size(theme.font_size_caption.value())
                .color(theme.text_secondary().to_egui()),
        )
        .wrap(),
    );
}

/// 선택을 옮기는 한 줄: 기호 + 이름 + 오른쪽 꼬리말. 눌리면 `true`.
fn jump_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    glyph: (&str, tasty_type_appearance::color::HexColor),
    name: &str,
    tail: &str,
) -> bool {
    let resp = ui
        .horizontal(|ui| {
            let r = ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("{}  {name}", glyph.0))
                        .size(theme.font_size_caption.value())
                        .color(glyph.1.to_egui()),
                )
                .sense(egui::Sense::click()),
            );
            ui.label(
                egui::RichText::new(tail)
                    .size(theme.font_size_micro.value())
                    .color(theme.text_muted().to_egui()),
            );
            r
        })
        .inner;
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(t_fmt("workflow.detail.jump_hint", name))
        .clicked()
}

/// 이름·상태·종류·ID와 닫기 버튼.
fn status_header(ui: &mut egui::Ui, theme: &Theme, node: &WorkflowNodeData, now_ms: u64) {
    let (bar, _, label_fg) = node_colors(theme, node);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(node.glyph())
                .monospace()
                .size(theme.font_size_caption.value())
                .color(bar.to_egui()),
        );
        ui.label(
            egui::RichText::new(node.status_label(now_ms))
                .size(theme.font_size_caption.value())
                .color(label_fg.to_egui()),
        );
        if let Some(kind) = &node.command_kind {
            tag(ui, theme, kind_label(kind), TagVariant::Default, false);
        }
    });
}

/// 입력 대기 알림 — 누가 무엇을 기다리는지와 그 세션을 여는 버튼. 눌리면 세션 surface id.
fn awaiting_notice(
    ui: &mut egui::Ui,
    theme: &Theme,
    node: &WorkflowNodeData,
    now_ms: u64,
) -> Option<u32> {
    let (provider, surface, since) = node.awaiting()?;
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
                    egui::RichText::new(t_fmt2(
                        "workflow.detail.awaiting_notice",
                        provider,
                        &format_duration_ms(now_ms.saturating_sub(since)),
                    ))
                    .size(theme.font_size_caption.value())
                    .color(theme.text_primary().to_egui()),
                )
                .wrap(),
            );
            if surface.is_some() {
                open = Button::new(t("workflow.detail.open_session"))
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .show(ui, theme)
                    .clicked();
            }
        });
    vspace(ui, theme.spacing_sm);
    surface.filter(|_| open)
}

/// 알 수 없음의 이유와 그래프를 잇는 방법.
fn unknown_reason(ui: &mut egui::Ui, theme: &Theme, node: &WorkflowNodeData) {
    if node.status != WorkflowStatus::Unknown {
        return;
    }
    let Some(reason) = &node.unknown_reason else {
        return;
    };
    section(ui, theme, t("workflow.detail.why_unknown"));
    ui.add(
        egui::Label::new(
            egui::RichText::new(reason)
                .size(theme.font_size_caption.value())
                .color(theme.text_secondary().to_egui()),
        )
        .wrap(),
    );
    ui.add(
        egui::Label::new(
            egui::RichText::new(t("workflow.why.retry_or_cancel"))
                .size(theme.font_size_caption.value())
                .color(theme.text_muted().to_egui()),
        )
        .wrap(),
    );
    vspace(ui, theme.spacing_sm);
}

/// 의존성 한 줄. 눌리면 `true`.
fn dependency_row(ui: &mut egui::Ui, theme: &Theme, dep: &WorkflowNodeData, rel: &str) -> bool {
    let (bar, _, _) = status_colors(theme, dep.status);
    jump_row(ui, theme, (dep.status.glyph(), bar), &dep.name, rel)
}

fn on_failure_label(policy: FailurePolicy) -> &'static str {
    match policy {
        FailurePolicy::Abort => t("workflow.on_failure.abort"),
        FailurePolicy::ContinueDownstream => t("workflow.on_failure.continue_downstream"),
        FailurePolicy::Fallback => t("workflow.on_failure.fallback"),
    }
}
