//! 입력 대기 예제. task 가 사람을 기다리는 길은 넷이다: human_input task 자체(`node`), agent 세션이나
//! run 명령이 선언한 대기(`declared`), 세션 자체의 입력 요청(`provider`, 기존 알림).
mod samples;
use crate::i18n::{t, t_args, t_fmt, t_fmt2};
pub use samples::node_wait;
use samples::*;

use std::time::{Duration, Instant};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{WaitAnswer, WaitBlock, WaitDraft, WaitEvent, WaitNotice, WaitPreview};

use super::detail::{caption, draw_docked};
use super::node::{NodeVis, node_box, sample};
use super::phase::{Phase, single};
use super::{Kind, Node, Status};
use crate::catalog::spec::{self, StageVariant, TokenChip};

/// 표본 상세 패널의 높이. 이 구획의 전시 크기다.
const SOURCES_HEIGHT: LogicalPx = LogicalPx(620.0);
const CLOSED_HEIGHT: LogicalPx = LogicalPx(460.0);

/// 대기를 연 쪽.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// human_input task 자체.
    Node,
    /// agent task 의 세션이나 run task 의 명령이 선언했다. 어느 쪽인지는 task 종류가 정한다.
    Declared,
}

/// 열려 있는 대기(`node.wait`).
#[derive(Debug, Clone)]
pub struct Wait {
    pub source: Source,
    pub since: &'static str,
    pub prompt: &'static str,
    pub choices: Vec<(&'static str, &'static str)>,
    /// 기한 시각과 남은 시간.
    pub deadline: Option<(&'static str, &'static str)>,
    pub deadline_passed: bool,
    pub owner: Owner,
    pub handoff: Option<(&'static str, &'static str, &'static str)>,
    pub remote: bool,
    pub answered: bool,
    pub answer: Answer,
    pub answer_command: &'static str,
}

/// 답 없이 닫힌 대기의 이유(`node.waitClosed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    InputTimeout,
    Cancelled,
    HostRestart,
    AttemptEnded,
}

impl Closed {
    pub fn text(self) -> &'static str {
        match self {
            Closed::InputTimeout => t("workflow.input.closed.input_timeout"),
            Closed::Cancelled => t("workflow.input.closed.cancelled"),
            Closed::HostRestart => t("workflow.input.closed.host_restart"),
            Closed::AttemptEnded => t("workflow.input.closed.attempt_ended"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Owner {
    User,
    Agent {
        role: &'static str,
        provider: &'static str,
        surface: u32,
    },
}
const REVIEW: Owner = Owner::Agent {
    role: "review",
    provider: "Claude",
    surface: 7,
};

#[derive(Default, Debug, Clone)]
pub struct Answer {
    draft: WaitDraft,
    state: WaitAnswer<'static>,
    preview: WaitPreview,
    started: Option<Instant>,
}

impl Wait {
    pub(super) fn role(&self) -> Option<&'static str> {
        match self.owner {
            Owner::Agent { role, .. } if self.handoff.is_none() => Some(role),
            _ => None,
        }
    }
}
impl Node {
    pub fn open_wait(&self) -> Option<&Wait> {
        self.wait
            .as_ref()
            .filter(|w| self.status == Status::Running && !w.answered && !w.answer.state.finished())
    }
    fn provider(&self) -> &str {
        match &self.phase {
            Some(Phase::AwaitingInput { provider, .. }) => provider,
            _ => "Claude",
        }
    }
    pub fn wait_why(&self) -> Option<String> {
        let w = self.open_wait()?;
        Some(if w.deadline_passed {
            t_fmt(
                "workflow.why.deadline_passed",
                w.deadline.map_or("", |d| d.0),
            )
        } else if let Some(role) = w.role() {
            t_fmt2("workflow.input.owner_agent", role, w.since)
        } else {
            match (w.source, self.kind) {
                (Source::Node, _) => t_fmt("workflow.why.input_node", w.since),
                (Source::Declared, Kind::Agent) => t_fmt2(
                    "workflow.why.input_declared_agent",
                    self.provider(),
                    w.since,
                ),
                _ => t_fmt("workflow.why.input_declared_run", w.since),
            }
        })
    }
}

type CopyFn = fn(&'static str) -> &'static str;
fn block<'a>(node: &Node, w: &'a Wait, state: WaitAnswer<'a>, copy: CopyFn) -> WaitBlock<'a> {
    let assigned = w.role().is_some();
    let declared = w.source == Source::Declared && node.kind == Kind::Agent;
    let mut notice = WaitNotice::default();
    if let Some(role) = w.role() {
        notice
            .lines
            .push(t_fmt2("workflow.input.owner_agent", role, w.since));
    } else if !w.deadline_passed {
        notice.lines.push(if declared {
            t_fmt2(
                "workflow.input.notice_declared_agent",
                node.provider(),
                w.since,
            )
        } else {
            tasty_i18n::fill_args(
                copy(if w.source == Source::Node {
                    "workflow.input.notice_node"
                } else {
                    "workflow.input.notice_declared_run"
                }),
                &[w.since],
            )
        });
    }
    if w.deadline_passed {
        notice.lines.push(t_fmt(
            "workflow.input.deadline_passed_notice",
            w.deadline.map_or("", |d| d.0),
        ));
    } else if assigned || declared {
        notice.session = Some(if assigned {
            copy("workflow.input.owner_agent_session")
        } else {
            copy("workflow.detail.open_session")
        });
    }
    if let Some((reason, role, note)) = w.handoff {
        notice.caption = Some((
            copy("workflow.input.handoff_caption"),
            t_args(
                match reason {
                    "timeout" => "task_question_notice.timeout",
                    "no_session" => "task_question_notice.no_session",
                    _ => "task_question_notice.handed_over",
                },
                &[role, note],
            ),
        ));
    }
    WaitBlock {
        t: copy,
        prompt: w.prompt,
        choices: w.choices.clone(),
        deadline: w.deadline.map(|(at, left)| {
            if w.deadline_passed {
                at.to_string()
            } else {
                format!(
                    "{at} · {}",
                    tasty_i18n::fill_args(copy("workflow.input.time_left"), &[left])
                )
            }
        }),
        command: w.answer_command,
        notice,
        assigned,
        passed: w.deadline_passed,
        remote: w.remote,
        declared_agent: declared,
        answer: state,
        preview: w.answer.preview,
    }
}

pub fn wait_block(ui: &mut egui::Ui, theme: &Theme, node: &Node) {
    if let Some(w) = &node.wait
        && (node.status == Status::Running || w.answer.state.finished())
    {
        if w.answered {
            ui.label(
                egui::RichText::new(t("workflow.input.answered_note"))
                    .size(caption(theme))
                    .color(theme.text_secondary().to_egui()),
            );
        } else {
            show(ui, theme, node, w, t);
        }
    }
}

fn show(ui: &mut egui::Ui, theme: &Theme, node: &Node, w: &Wait, copy: CopyFn) {
    let key = ui.make_persistent_id(("answer", &node.id));
    let mut a = ui
        .data(|d| d.get_temp::<Answer>(key))
        .unwrap_or_else(|| w.answer.clone());
    if let Some(started) = a.started {
        let elapsed = started.elapsed();
        if elapsed >= Duration::from_secs(1) {
            a.state = WaitAnswer::Sent;
            a.started = None;
        } else {
            a.state = WaitAnswer::Sending(elapsed);
        }
    }
    let by;
    let state = if let WaitAnswer::AlreadyAnswered(id) = a.state {
        by = tasty_i18n::fill_args(copy("workflow.input.rejected.already_answered"), &[id]);
        WaitAnswer::AlreadyAnswered(&by)
    } else {
        a.state
    };
    match block(node, w, state, copy)
        .show(ui, theme, &mut a.draft)
        .event
    {
        WaitEvent::Edited => a.state = WaitAnswer::Editing,
        WaitEvent::Send => {
            a.started = Some(Instant::now());
            ui.ctx().request_repaint();
        }
        _ => {}
    }
    ui.data_mut(|d| d.insert_temp(key, a));
}

/// 상세 본문 여럿을 나란히. 시안의 `Panels`.
pub(super) fn panels(ui: &mut egui::Ui, theme: &Theme, nodes: Vec<Node>, height: f32) {
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        egui::ScrollArea::horizontal()
            .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
            .id_salt(("workflow_input_panels", nodes[0].id.as_str()))
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for node in nodes {
                        let id = node.id.clone();
                        draw_docked(
                            ui,
                            theme,
                            &single(node),
                            &id,
                            egui::vec2(theme.workflow_detail_width().value(), height),
                        );
                    }
                });
            });
    });
}

/// 카드와 그 아래 펼친 툴팁. 캡처에서는 호버를 만들 수 없다.
pub(super) fn tip_cases(ui: &mut egui::Ui, theme: &Theme, cases: &[(Node, &str)]) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        let width = theme.workflow_detail_width().value();
        for (node, caption_text) in cases {
            ui.allocate_ui_with_layout(
                egui::vec2(width, ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
                    let vis = NodeVis {
                        dimmed: node.status.is_dim(),
                        ..NodeVis::default()
                    };
                    node_box(ui, theme, node, vis, caption_text);
                    egui::Frame::NONE
                        .fill(theme.surface_raised().to_egui())
                        .stroke(egui::Stroke::new(
                            theme.border_width.value(),
                            theme.border_strong().to_egui(),
                        ))
                        .corner_radius(theme.corner_radius_sm.value())
                        .inner_margin(theme.spacing_sm.value())
                        .show(ui, |ui| {
                            ui.set_width(width - theme.spacing_sm.value() * 2.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(node.hover_text())
                                        .size(caption(theme))
                                        .color(theme.text_primary().to_egui()),
                                )
                                .wrap(),
                            );
                        });
                },
            );
        }
    });
}

/// `input` 섹션 Spec 1 — 네 출처의 상세.
pub fn draw_sources(ui: &mut egui::Ui, theme: &Theme) {
    panels(
        ui,
        theme,
        vec![
            node_wait(),
            agent_wait(),
            run_wait(),
            provider_wait(),
            answered_agent(),
        ],
        SOURCES_HEIGHT.value(),
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "notice",
                "awaiting box (the existing notice's wash and edge) · text-primary caption · node: Waiting for your answer · declared agent: The {provider} session requested an answer · declared run: The command requested an answer · + the time waited",
            ),
            (
                t("workflow.detail.open_session"),
                "declared agent, assigned role or provider · secondary sm",
            ),
            (
                t("workflow.input.prompt"),
                "caption · prose box on the log bed, pre-wrap, max 160, scrolls",
            ),
            (
                t("workflow.input.choices"),
                "Radio rows for a local reply. Read-only rows show the key and label.",
            ),
            (
                "Reply",
                "Select or type, then send. Provider prompts offer only Open session.",
            ),
            (
                t("workflow.input.deadline"),
                "row · {time} · {left} left · only when the wait has one",
            ),
            (
                t("workflow.input.answer_with"),
                "caption + copy IconButton (Copy answer command) · mono box on the log bed, break-all, never truncated · the string as received (the command's form is the CLI's)",
            ),
            (
                "human input",
                "kind tag Human input · keyboard glyph · no Command or Output block",
            ),
            (
                "answered",
                "declared agent only · plain running card · one secondary line, no box",
            ),
        ],
        &[
            TokenChip::new(
                "workflow-phase-awaiting-bg",
                "notice wash",
                theme.workflow_phase_awaiting_bg().to_egui(),
            ),
            TokenChip::new(
                "workflow-detail-log-bg",
                "question and command bed",
                theme.workflow_detail_log_bg().to_egui(),
            ),
            TokenChip::without_color("workflow-detail-log-max-height", "160 question"),
        ],
    );
    spec::note(
        ui,
        theme,
        "The sample commands are placeholders: the app shows the one line it receives, and where a choice key goes in it is the command's own form.",
    );
}

/// `input` 섹션 Spec 2 — 기한이 지난 대기와 닫힌 대기.
pub fn draw_deadline_and_closed(ui: &mut egui::Ui, theme: &Theme) {
    let [timeout, cancelled, restart] = closed_waits();
    tip_cases(
        ui,
        theme,
        &[
            (passed_wait(), "open · deadline passed"),
            (timeout.clone(), "failed · input_timeout"),
            (cancelled.clone(), "cancelled while waiting"),
            (restart.clone(), "failed · host_restart"),
        ],
    );
    panels(
        ui,
        theme,
        vec![
            passed_wait(),
            case("expired_role"),
            timeout,
            cancelled,
            restart,
        ],
        CLOSED_HEIGHT.value(),
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "deadline passed",
                "needs-input card · ! · DEADLINE PASSED (workflow.phase.deadline_passed) · notice names the time · no form, command or session action",
            ),
            (
                "closed",
                "failed or cancelled card, unchanged · caption Why the wait closed + the reason · tooltip Why: {reason}",
            ),
            (
                "reasons",
                "input_timeout · cancelled · attempt_ended · host_restart (workflow.input.closed.*)",
            ),
        ],
        &[],
    );
}

/// `input` 섹션 Spec 3 — 출처마다의 호버 이유 줄.
pub fn draw_hover(ui: &mut egui::Ui, theme: &Theme) {
    tip_cases(
        ui,
        theme,
        &[
            (node_wait(), "node"),
            (agent_wait(), "declared · agent"),
            (run_wait(), "declared · run"),
            (provider_wait(), "provider (unchanged)"),
            (passed_wait(), "deadline passed"),
        ],
    );
}

pub(super) fn checks_graph() -> super::Graph {
    let mut g = single(node_wait());
    g.id = "preflight".into();
    g.name = "release-preflight".into();
    g.updated = "8s ago".into();
    g.runner.active = 4;
    g.nodes = checks();
    g.in_one_job()
}

fn views(ui: &mut egui::Ui, theme: &Theme, cases: &[&str]) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for name in cases {
            let label = match *name {
                "choose" => "Choose and send",
                "write" => "Write and send",
                "remote" => "Remote workflow · read only",
                "choice-idle" => "Choices · idle",
                "choice-hover" => "Choices · hover",
                "choice-focus" => "Choices · focus",
                "choice-ready" => "Choices · ready with a comment",
                "text-idle" => "Text · idle",
                "text-ready" => "Text · ready",
                "sending" => "Sending · after the busy delay",
                "sent-node" => "Sent · human input",
                "sent-agent" => "Sent · declared by an agent",
                "already-answered" => "Already answered · recorded choice",
                "wait-closed" => "Wait closed · attempt ended",
                "invalid-choice" => "Invalid choice",
                "invalid-text" => "Invalid text",
                "user" => t("remote_tool.field_user"),
                "agent" => "Agent role · read only",
                "timeout" => "Handoff · timeout",
                "no_session" => "Handoff · no_session",
                "handed_over" => "Handoff · handed_over",
                _ => name,
            };
            spec::cluster(ui, theme, label, |ui| {
                ui.push_id(name, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(theme.workflow_detail_width().value());
                        let n = case(name);
                        show(ui, theme, &n, n.wait.as_ref().unwrap(), t);
                    });
                });
            });
        }
    });
}

pub fn draw_form(ui: &mut egui::Ui, theme: &Theme) {
    views(ui, theme, &["choose", "write", "remote"]);
    views(
        ui,
        theme,
        &[
            "choice-idle",
            "choice-hover",
            "choice-focus",
            "choice-ready",
            "text-idle",
            "text-ready",
            "sending",
        ],
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                crate::i18n::t("workflow.input.choices"),
                "One radio group. Arrow keys move and select. The selected row has an active fill, a left edge and a check.",
            ),
            (
                "Choice states",
                "Hover uses an overlay-hover fill and text-primary ink. Keyboard focus adds a border-focus ring.",
            ),
            (
                t("settings.terminal.input"),
                "Single line. A comment alone or blank text leaves Send disabled.",
            ),
            (
                crate::i18n::t("workflow.input.send"),
                "Primary small button. While sending, disable the form and replace Send with PendingIndicator after 200ms.",
            ),
            (
                crate::i18n::t("workflow.input.answer_with"),
                "Keep the command below the form. Remote workflows show the command and read-only choices.",
            ),
        ],
        &[],
    );
}

pub fn draw_result(ui: &mut egui::Ui, theme: &Theme) {
    views(
        ui,
        theme,
        &[
            "sent-node",
            "sent-agent",
            "already-answered",
            "wait-closed",
            "invalid-choice",
            "invalid-text",
        ],
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "sent",
                "Show the key and label with any comment, or the submitted text. A declared agent reads the answer on its next turn.",
            ),
            (
                "already_answered",
                "Info notice and recorded answer. Hide the form and command.",
            ),
            (
                "wait_closed",
                "Warning notice with the closure reason. Hide the form and command.",
            ),
            (
                "invalid_answer",
                "Danger text below the group or invalid field. Editing clears the error and enables Send for a complete answer.",
            ),
        ],
        &[],
    );
}
pub fn draw_owner(ui: &mut egui::Ui, theme: &Theme) {
    views(
        ui,
        theme,
        &["user", "agent", "timeout", "no_session", "handed_over"],
    );
    spec::meta(
        ui,
        theme,
        &[
            ("user", "Local answer form and copyable command."),
            (
                "agent",
                "Keep the question, choices and deadline read only. Open session targets the role assigned to answer.",
            ),
            (
                "handoff",
                "A timeout or unavailable session explains the transfer. A deliberate handoff includes the agent’s own words.",
            ),
        ],
        &[],
    );
}
pub fn draw_session(ui: &mut egui::Ui, theme: &Theme) {
    ui.push_id("provider-session", |ui| {
        panels(ui, theme, vec![provider_wait()], LogicalPx(420.).value())
    });
    spec::meta(
        ui,
        theme,
        &[(
            "provider",
            "Show the provider and elapsed time. Open session is the only answer action. No form or command.",
        )],
        &[],
    );
}

pub(super) fn languages(ui: &mut egui::Ui, theme: &Theme) {
    use crate::i18n::t_lang;
    let langs: [(&str, CopyFn); 3] = [
        ("ko", |k| t_lang("ko", k)),
        ("ja", |k| t_lang("ja", k)),
        ("zh-Hans", |k| t_lang("zh-Hans", k)),
    ];
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for name in ["choice-idle", "already-answered"] {
            for (lang, copy) in langs {
                spec::cluster(ui, theme, &format!("{lang} — {name}"), |ui| {
                    ui.push_id((lang, name), |ui| {
                        ui.set_width(theme.workflow_detail_width().value());
                        let n = case(name);
                        show(ui, theme, &n, n.wait.as_ref().unwrap(), copy);
                    });
                });
            }
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_user_questions_have_a_form() {
        for (name, form, command) in [
            ("choice-idle", true, true),
            ("agent", false, false),
            ("remote", false, true),
            ("expired_role", false, false),
            ("sent-agent", false, false),
            ("already-answered", false, false),
            ("wait-closed", false, false),
            ("invalid-choice", true, true),
            ("timeout", true, true),
        ] {
            let n = case(name);
            let w = n.wait.as_ref().unwrap();
            let b = block(&n, w, w.answer.state, t);
            assert_eq!((b.form(), b.open()), (form, command), "{name}");
        }
        assert_eq!(
            case("agent").wait_why().unwrap(),
            t_fmt2("workflow.input.owner_agent", "review", "3m 10s")
        );
    }

    /// 시안 `nodeTitle`·`waitWhy` 와 같은 문구.
    #[test]
    fn hover_lines_follow_the_wait_source() {
        assert_eq!(
            node_wait().hover_text(),
            "approve:release \u{2014} Needs input\nWaiting for your answer \u{b7} 3m 10s"
        );
        assert_eq!(
            agent_wait().hover_text(),
            "agent:migrate-store \u{2014} Needs input\nThe Codex session requested an answer \u{b7} 1m 12s"
        );
        assert_eq!(
            run_wait().hover_text(),
            "deploy:prod \u{2014} Needs input\nThe command requested an answer \u{b7} 45s"
        );
        assert_eq!(
            passed_wait().hover_text(),
            "approve:hotfix \u{2014} Deadline passed\nThe answer deadline passed at 10:30:00"
        );
        assert_eq!(passed_wait().glyph(), "!");
        let [timeout, _, _] = closed_waits();
        assert_eq!(
            timeout.hover_text(),
            "approve:hotfix \u{2014} Failed\nWhy: No answer received before the deadline"
        );
    }
}
