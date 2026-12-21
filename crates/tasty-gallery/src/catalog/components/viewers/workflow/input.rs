//! 입력 대기 예제. task 가 사람을 기다리는 길은 넷이다: human_input task 자체(`node`), agent 세션이나
//! run 명령이 선언한 대기(`declared`), 세션 자체의 입력 요청(`provider`, 기존 알림).
//! 화면에는 답 입력란이 없다. 상세가 누가 무엇을 기다리는지와 답할 명령 한 줄을 보인다.

use tasty_icons as icons;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{Button, ButtonVariant, ControlSize, IconButton};

use super::detail::{block_label, caption, code_block, draw_docked};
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
    pub answer_command: &'static str,
}

/// 답 없이 닫힌 대기의 이유(`node.waitClosed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    InputTimeout,
    Cancelled,
    HostRestart,
}

impl Closed {
    pub fn text(self) -> &'static str {
        match self {
            Closed::InputTimeout => "No answer received before the deadline",
            Closed::Cancelled => "Cancelled while waiting for an answer",
            Closed::HostRestart => {
                "Tasty restarted during the wait, so the session that requested the answer is unavailable"
            }
        }
    }
}

impl Node {
    /// 카드를 입력 대기로 바꾸는 대기.
    pub fn open_wait(&self) -> Option<&Wait> {
        self.wait
            .as_ref()
            .filter(|_| self.status == Status::Running)
    }

    fn provider(&self) -> &str {
        match &self.phase {
            Some(Phase::AwaitingInput { provider, .. }) => provider,
            _ => "Claude",
        }
    }

    /// 시안 `waitWhy` — 출처마다 있는 것만 적는 이유 줄.
    pub fn wait_why(&self) -> Option<String> {
        let wait = self.open_wait()?;
        Some(match (wait.deadline_passed, wait.source, self.kind) {
            (true, _, _) => format!(
                "The answer deadline passed at {}",
                wait.deadline.map_or("", |d| d.0)
            ),
            (false, Source::Node, _) => format!("Waiting for your answer \u{b7} {}", wait.since),
            (false, Source::Declared, Kind::Agent) => format!(
                "The {} session requested an answer \u{b7} {}",
                self.provider(),
                wait.since
            ),
            (false, Source::Declared, _) => {
                format!("The command requested an answer \u{b7} {}", wait.since)
            }
        })
    }

    fn wait_notice(&self, wait: &Wait) -> String {
        const TAIL: &str = "The graph continues after you answer with the command below.";
        match (wait.deadline_passed, wait.source, self.kind) {
            (true, _, _) => format!(
                "The deadline passed at {}. Answers are no longer accepted. The wait closes when \
                 the runner resumes.",
                wait.deadline.map_or("", |d| d.0)
            ),
            (false, Source::Node, _) => {
                format!("Waiting for your answer \u{b7} {}. {TAIL}", wait.since)
            }
            (false, Source::Declared, Kind::Agent) => format!(
                "The {} session requested an answer \u{b7} {}. {TAIL}",
                self.provider(),
                wait.since
            ),
            (false, Source::Declared, _) => {
                format!(
                    "The command requested an answer \u{b7} {}. {TAIL}",
                    wait.since
                )
            }
        }
    }
}

/// 시안 `InputWaitBlock` — 알림 상자, 질문, 선택지, 기한, 답 명령.
pub fn wait_block(ui: &mut egui::Ui, theme: &Theme, node: &Node) {
    let Some(wait) = node
        .wait
        .as_ref()
        .filter(|_| node.status == Status::Running)
    else {
        return;
    };
    let agent = wait.source == Source::Declared && node.kind == Kind::Agent;
    egui::Frame::NONE
        .fill(theme.workflow_phase_awaiting_bg().to_egui())
        .stroke(egui::Stroke::new(
            theme.border_width.value(),
            theme.workflow_phase_awaiting().to_egui(),
        ))
        .corner_radius(theme.corner_radius_sm.value())
        .inner_margin(theme.spacing_sm.value())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
            ui.add(
                egui::Label::new(
                    egui::RichText::new(node.wait_notice(wait))
                        .size(caption(theme))
                        .color(theme.text_primary().to_egui()),
                )
                .wrap(),
            );
            if agent && !wait.deadline_passed {
                Button::new("Open session")
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .show(ui, theme);
            }
        });
    let id = node.id.as_str();
    if !wait.prompt.is_empty() {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
            block_label(ui, theme, "Question");
            prose_block(ui, theme, id, wait.prompt);
        });
    }
    if !wait.choices.is_empty() {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
            block_label(ui, theme, "Choices");
            egui::Grid::new(("workflow_input_choices", id))
                .num_columns(2)
                .spacing(egui::vec2(
                    theme.spacing_md.value(),
                    theme.spacing_xs.value(),
                ))
                .show(ui, |ui| {
                    for (key, label) in &wait.choices {
                        ui.label(
                            egui::RichText::new(*key)
                                .size(caption(theme))
                                .monospace()
                                .color(theme.text_primary().to_egui()),
                        );
                        ui.label(
                            egui::RichText::new(*label)
                                .size(caption(theme))
                                .color(theme.text_secondary().to_egui()),
                        );
                        ui.end_row();
                    }
                });
        });
    }
    if let Some((at, left)) = wait.deadline {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_md.value();
            ui.label(
                egui::RichText::new("Deadline")
                    .size(caption(theme))
                    .color(theme.text_muted().to_egui()),
            );
            let value = if wait.deadline_passed {
                at.to_owned()
            } else {
                format!("{at} \u{b7} {left} left")
            };
            ui.label(
                egui::RichText::new(value)
                    .size(caption(theme))
                    .monospace()
                    .color(theme.text_secondary().to_egui()),
            );
        });
    }
    // 기한이 지난 대기는 답을 받지 않으므로 명령을 보이지 않는다.
    if !wait.deadline_passed {
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
                block_label(ui, theme, "Answer with");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    IconButton::new()
                        .size(ControlSize::Sm)
                        .show(ui, theme, &|ui, rect, c| {
                            icons::COPY.image(rect.height(), c).paint_at(ui, rect);
                        })
                        .on_hover_text("Copy answer command");
                });
            });
            ui.add_space(theme.spacing_xs.value());
            code_block(
                ui,
                theme,
                ("workflow_input_cmd", id),
                wait.answer_command,
                None,
            );
        });
    }
}

/// 질문 상자 — 로그 바탕 위의 산문. 줄바꿈은 그대로 두고 160 을 넘으면 스크롤한다.
fn prose_block(ui: &mut egui::Ui, theme: &Theme, id: &str, text: &str) {
    egui::Frame::new()
        .fill(theme.workflow_detail_log_bg().to_egui())
        .stroke(egui::Stroke::new(
            theme.border_width.value(),
            theme.border_default().to_egui(),
        ))
        .corner_radius(theme.corner_radius_sm.value())
        .inner_margin(egui::Margin::same(theme.spacing_sm.value() as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt(("workflow_input_prompt", id))
                .max_height(theme.workflow_detail_log_max_height().value())
                .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .size(caption(theme))
                                .color(theme.text_secondary().to_egui()),
                        )
                        .wrap(),
                    );
                });
        });
}

fn wait(source: Source, since: &'static str, prompt: &'static str, cmd: &'static str) -> Wait {
    Wait {
        source,
        since,
        prompt,
        choices: Vec::new(),
        deadline: None,
        deadline_passed: false,
        answer_command: cmd,
    }
}

fn running(id: &str, name: &str, kind: Kind, dur: &str, cmd: &str) -> Node {
    let mut n = sample(Status::Running, name, Some(dur));
    n.id = id.into();
    n.kind = kind;
    n.cmd = cmd.into();
    n
}

/// human_input task 의 대기. 실행 표본의 review job 이 이 task 를 가진다.
pub fn node_wait() -> Node {
    let mut n = running(
        "r_check",
        "approve:release",
        Kind::HumanInput,
        "3m 10s",
        "human_input",
    );
    n.wait = Some(Wait {
        choices: vec![("ship", "Ship to stable"), ("hold", "Hold for another day")],
        deadline: Some(("11:44:00", "59m")),
        ..wait(
            Source::Node,
            "3m 10s",
            "Release 1.8.0 is built and signed. Ship it to the stable channel?\nThe changelog and \
             the artifact list are in the build job's result.",
            "tasty agent task-answer --workspace 3 --task r_check --wait w_7f3a --choice <key>",
        )
    });
    n
}

fn agent_wait() -> Node {
    let mut n = running(
        "a_migrate",
        "agent:migrate-store",
        Kind::Agent,
        "1m 12s",
        "codex: migrate the store schema",
    );
    n.phase = Some(Phase::AwaitingInput {
        provider: "Codex".into(),
        since: "1m 12s".into(),
    });
    n.wait = Some(Wait {
        choices: vec![("one", "One transaction"), ("separate", "Apply separately")],
        ..wait(
            Source::Declared,
            "1m 12s",
            "Two migrations touch the sessions table. Run them in one transaction, or apply them \
             separately so the first can ship today?",
            "tasty agent task-answer --workspace 3 --task a_migrate --wait w_19c2 --choice <key>",
        )
    });
    n
}

fn run_wait() -> Node {
    let mut n = running(
        "deploy_prod",
        "deploy:prod",
        Kind::Run,
        "45s",
        "./deploy.sh prod",
    );
    n.wait = Some(Wait {
        deadline: Some(("10:58:00", "14m")),
        ..wait(
            Source::Declared,
            "45s",
            "Deploy to production now? The canary has been healthy for 30 minutes.",
            "tasty agent task-answer --workspace 3 --task deploy_prod --wait w_2b81 --answer <text>",
        )
    });
    n
}

fn provider_wait() -> Node {
    let mut n = running(
        "p_review",
        "agent:review",
        Kind::Agent,
        "2m 4s",
        "claude: review the diff",
    );
    n.phase = Some(Phase::AwaitingInput {
        provider: "Claude".into(),
        since: "2m 4s".into(),
    });
    n
}

fn passed_wait() -> Node {
    let mut n = running(
        "h_passed",
        "approve:hotfix",
        Kind::HumanInput,
        "1h 2m",
        "human_input",
    );
    n.wait = Some(Wait {
        choices: vec![("apply", "Apply"), ("skip", "Skip")],
        deadline: Some(("10:30:00", "")),
        deadline_passed: true,
        ..wait(
            Source::Node,
            "1h 2m",
            "Apply the hotfix to the 1.7 branch?",
            "tasty agent task-answer --workspace 3 --task h_passed --wait w_0d44 --choice <key>",
        )
    });
    n
}

fn closed(id: &str, name: &str, kind: Kind, status: Status, why: Closed, cmd: &str) -> Node {
    let mut n = sample(status, name, Some("1h"));
    n.id = id.into();
    n.kind = kind;
    n.cmd = cmd.into();
    n.wait_closed = Some(why);
    n
}

fn closed_waits() -> [Node; 3] {
    let mut timeout = closed(
        "h_timeout",
        "approve:hotfix",
        Kind::HumanInput,
        Status::Failed,
        Closed::InputTimeout,
        "human_input",
    );
    timeout.err = Some("code: input_timeout".into());
    let cancelled = closed(
        "h_cancel",
        "approve:rollout",
        Kind::HumanInput,
        Status::Cancelled,
        Closed::Cancelled,
        "human_input",
    );
    let mut restart = closed(
        "a_restart",
        "agent:triage",
        Kind::Agent,
        Status::Failed,
        Closed::HostRestart,
        "claude: triage the crash reports",
    );
    restart.err = Some("code: agent_unavailable".into());
    [timeout, cancelled, restart]
}

/// 상세 본문 여럿을 나란히. 시안의 `Panels`.
fn panels(ui: &mut egui::Ui, theme: &Theme, nodes: Vec<Node>, height: f32) {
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
        vec![node_wait(), agent_wait(), run_wait(), provider_wait()],
        SOURCES_HEIGHT.value(),
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "notice",
                "awaiting box · text-primary caption · who asked + the time waited",
            ),
            (
                "Open session",
                "declared agent only (and provider, as before) · secondary sm",
            ),
            (
                "Question",
                "caption · prose box on the log bed, max 160, scrolls",
            ),
            (
                "Choices",
                "key mono text-primary · label text-secondary · only when present",
            ),
            (
                "Deadline",
                "{time} · {left} left · only when the wait has one",
            ),
            (
                "Answer with",
                "caption + copy button · mono box on the log bed, wrapped, never cut · the string as received",
            ),
            (
                "human input",
                "kind tag Human input · keyboard glyph · no Command or Output block",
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
        "This screen has no answer field: the user answers with the command, shown whole with a \
         copy button. The sample commands are placeholders; the app shows the one line it receives.",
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
        vec![passed_wait(), timeout, cancelled, restart],
        CLOSED_HEIGHT.value(),
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "deadline passed",
                "needs-input card · ! · DEADLINE PASSED · notice names the time · no command, no Open session",
            ),
            (
                "closed",
                "failed or cancelled card, unchanged · caption Why the wait closed + the reason · tooltip Why: {reason}",
            ),
            ("reasons", "input_timeout · cancelled · host_restart"),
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

#[cfg(test)]
mod tests {
    use super::*;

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
