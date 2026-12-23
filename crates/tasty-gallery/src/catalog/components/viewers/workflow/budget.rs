//! 디자인 `gallery/workflow/budget-wait.jsx` 의 Budget wait 구획 — 예산 게이트가 미룬 Ready task.
//!
//! task 는 Ready 그대로라 카드가 ready 모양을 유지하고 라벨만 바뀐다. 호버와 상세가 이유를 적는다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use super::detail::{block_label, body_text, caption, draw_docked};
use super::node::sample;
use super::{Graph, Node, Runner, Status};
use crate::catalog::spec::{self, StageVariant, TokenChip};

/// 표본 상세 패널의 높이. 이 구획의 전시 크기다.
const DRAWER_HEIGHT: LogicalPx = LogicalPx(460.0);

/// 기다리는 이유(`BUDGET_WHY`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    InsufficientCpu,
    InsufficientMemory,
    InsufficientBoth,
    ProtectedFor,
    NoCandidate,
    MemoryPressure,
    BlockedByDirect,
}

impl Why {
    pub const ALL: [Why; 7] = [
        Why::InsufficientCpu,
        Why::InsufficientMemory,
        Why::InsufficientBoth,
        Why::ProtectedFor,
        Why::NoCandidate,
        Why::MemoryPressure,
        Why::BlockedByDirect,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Why::InsufficientCpu => "insufficient_cpu",
            Why::InsufficientMemory => "insufficient_memory",
            Why::InsufficientBoth => "insufficient_both",
            Why::ProtectedFor => "protected_for",
            Why::NoCandidate => "no_candidate",
            Why::MemoryPressure => "memory_pressure",
            Why::BlockedByDirect => "blocked_by_direct",
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Why::InsufficientCpu => "Not enough CPU left in the budget",
            Why::InsufficientMemory => "Not enough memory left in the budget",
            Why::InsufficientBoth => "Too little CPU and too little memory left in the budget",
            Why::ProtectedFor => "Reserved for a request that has waited longer",
            Why::NoCandidate => {
                "Waiting for a budget change because the request exceeds the total budget"
            }
            Why::MemoryPressure => "Free system memory below the admission threshold",
            Why::BlockedByDirect => {
                "Capacity reserved for this request in use by sessions you started directly"
            }
        }
    }
}

/// Ready task 의 예산 대기.
#[derive(Clone, Debug)]
pub struct Budget {
    pub whys: Vec<Why>,
    /// 몫이 잡혀 있는 상대 요청의 id(`protected_for`).
    pub held_for: Option<String>,
}

impl Node {
    /// 카드 라벨과 이유를 바꾸는 예산 대기. Ready 가 아니면 없는 것으로 본다.
    pub fn budget_wait(&self) -> Option<&Budget> {
        self.budget
            .as_ref()
            .filter(|_| self.status == Status::Ready)
    }
}

/// 시안 `BudgetWhy` — 이유와, 몫이 잡힌 상대 요청. 이 workflow 의 task 행을 누르면 그 id.
pub fn why_block(ui: &mut egui::Ui, theme: &Theme, graph: &Graph, node: &Node) -> Option<String> {
    let budget = node.budget_wait()?;
    let mut selected = None;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
        block_label(ui, theme, "Reason for waiting");
        for why in &budget.whys {
            body_text(ui, theme, why.text());
        }
        let Some(held) = &budget.held_for else { return };
        ui.add_space(theme.spacing_xs.value());
        block_label(ui, theme, "Reserved for");
        match graph.nodes.iter().find(|n| &n.id == held) {
            Some(task) => {
                if held_task_row(ui, theme, task) {
                    selected = Some(task.id.clone());
                }
            }
            None => {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(held)
                            .monospace()
                            .size(caption(theme))
                            .color(theme.text_secondary().to_egui()),
                    )
                    .wrap_mode(egui::TextWrapMode::Wrap),
                );
            }
        }
    });
    selected
}

/// 줄을 바꾸는 `JumpRow` — 이름 아래 id 를 두고 둘 다 끝까지 읽힌다.
fn held_task_row(ui: &mut egui::Ui, theme: &Theme, task: &Node) -> bool {
    let inner = ui
        .horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
            ui.label(
                egui::RichText::new(task.glyph())
                    .monospace()
                    .size(caption(theme))
                    .color(task.label_fg(theme).to_egui()),
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&task.name)
                            .size(caption(theme))
                            .color(theme.text_secondary().to_egui()),
                    )
                    .wrap()
                    .selectable(false),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&task.id)
                            .monospace()
                            .size(caption(theme))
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
    resp.clicked()
}

const HELD_ID: &str = "t_e2e_full_matrix_linux_x86_64_and_macos_arm64_nightly";
/// 이 workflow 밖의 요청. 자리 표시 값이고, 화면은 받은 id 를 그대로 보인다.
const OUTSIDE_ID: &str = "nightly-ci/hold-20261210-0400";

fn ready(id: &str, name: &str, budget: Option<Budget>) -> Node {
    let mut n = sample(Status::Ready, name, None);
    n.id = id.into();
    n.started = None;
    n.cmd = "cargo test --workspace".into();
    n.budget = budget;
    n
}

fn waiting(why: Why) -> Node {
    let (id, name) = match why {
        Why::InsufficientCpu => ("b_cpu", "build:release"),
        Why::InsufficientMemory => ("b_mem", "test:integration"),
        Why::InsufficientBoth => ("b_both", "bench:full"),
        Why::ProtectedFor => ("b_prot", "lint:clippy"),
        Why::NoCandidate => ("b_none", "train:model"),
        Why::MemoryPressure => ("b_pres", "pack:artifacts"),
        Why::BlockedByDirect => ("b_direct", "docs:build"),
    };
    let held_for = (why == Why::ProtectedFor).then(|| HELD_ID.to_string());
    ready(
        id,
        name,
        Some(Budget {
            whys: vec![why],
            held_for,
        }),
    )
}

fn outside() -> Node {
    ready(
        "b_out",
        "deploy:staging",
        Some(Budget {
            whys: vec![Why::ProtectedFor],
            held_for: Some(OUTSIDE_ID.into()),
        }),
    )
}

/// 이유 여럿이 함께 붙은 task. 장부가 붙인 순서대로 모두 보인다.
fn several() -> Node {
    ready(
        "b_several",
        "test:e2e-smoke",
        Some(Budget {
            whys: vec![Why::MemoryPressure, Why::ProtectedFor],
            held_for: Some(HELD_ID.into()),
        }),
    )
}

/// 이유마다 Ready task 하나, 이유가 여럿인 task, 몫이 잡힌 상대 task, 밖의 요청을 가리키는 task, 대기 없는 task.
pub fn budget_workflow() -> Graph {
    let mut nodes: Vec<Node> = Why::ALL.into_iter().map(waiting).collect();
    nodes.push(ready(
        HELD_ID,
        "test:e2e-full-matrix",
        Some(Budget {
            whys: vec![Why::InsufficientMemory],
            held_for: None,
        }),
    ));
    nodes.push(outside());
    nodes.push(several());
    nodes.push(ready("b_plain", "fmt:check", None));
    Graph {
        id: "budget".into(),
        name: "nightly".into(),
        workspace: "tasty".into(),
        updated: "now".into(),
        nodes,
        runner: Runner {
            running: true,
            crashed: false,
            ready: 11,
            active: 0,
        },
        run: super::run::Run::default(),
    }
    .in_one_job()
}

/// `budget` 섹션 Spec 1 — 이유마다 카드와 툴팁.
pub fn draw_cards(ui: &mut egui::Ui, theme: &Theme) {
    let mut cases: Vec<(Node, &str)> = Why::ALL
        .into_iter()
        .map(|w| (waiting(w), w.key()))
        .collect();
    cases.push((several(), "memory_pressure + protected_for"));
    cases.push((
        ready("b_plain", "fmt:check", None),
        "no budget wait \u{2014} plain Ready",
    ));
    super::input::tip_cases(ui, theme, &cases);
    spec::meta(
        ui,
        theme,
        &[
            (
                "card",
                "ready glyph · ready tone and tokens unchanged · label BUDGET WAIT, in capitals by the card style",
            ),
            (
                "tooltip",
                "name \u{2014} Waiting for room in the budget · Why: {reason}, one line per reason",
            ),
            (
                "reasons",
                "insufficient_cpu · insufficient_memory · insufficient_both · protected_for · no_candidate · memory_pressure · blocked_by_direct",
            ),
            (
                "none",
                "no budget set, or the task requests nothing: plain Ready",
            ),
        ],
        &[TokenChip::new(
            "workflow-status-ready",
            "card edge and glyph, unchanged",
            theme.workflow_status_ready().to_egui(),
        )],
    );
    spec::note(
        ui,
        theme,
        "No new tokens: the card is a Ready card with its own label.",
    );
}

fn panels(ui: &mut egui::Ui, theme: &Theme, graph: &Graph, ids: &[&str]) {
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        egui::ScrollArea::horizontal()
            .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
            .id_salt(("workflow_budget_panels", ids[0]))
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for id in ids {
                        ui.push_id(("workflow_budget_panel", *id), |ui| {
                            draw_docked(
                                ui,
                                theme,
                                graph,
                                id,
                                egui::vec2(
                                    theme.workflow_detail_width().value(),
                                    DRAWER_HEIGHT.value(),
                                ),
                            );
                        });
                    }
                });
            });
    });
}

/// `budget` 섹션 Spec 2 — 상세의 Reason for waiting 과 Reserved for.
pub fn draw_drawer(ui: &mut egui::Ui, theme: &Theme) {
    let graph = budget_workflow();
    panels(ui, theme, &graph, &["b_cpu", "b_mem", "b_both", "b_pres"]);
    panels(
        ui,
        theme,
        &graph,
        &["b_direct", "b_prot", "b_out", "b_none", "b_several"],
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "section",
                "caption text-muted Reason for waiting · one sentence per reason, text-secondary · gap space-xs",
            ),
            (
                "Reserved for",
                "a task here: glyph · name over its mono id, both wrapped, selects it · otherwise the mono id, wrapped, never cut",
            ),
        ],
        &[],
    );
    spec::note(
        ui,
        theme,
        "The outside id is a placeholder: the drawer shows the id it receives as it is. A budget wait is normal queueing, so the reason is not drawn as a warning.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 시안 `nodeLook`·`nodeTitle`: 라벨만 바뀌고, 툴팁은 문장으로 시작해 이유 줄을 붙인다.
    #[test]
    fn a_budget_wait_changes_the_label_and_the_hover_lines() {
        let node = waiting(Why::InsufficientMemory);
        assert_eq!(node.status_label(), "Budget wait");
        assert_eq!(node.glyph(), Status::Ready.glyph());
        assert_eq!(
            node.hover_text(),
            "test:integration \u{2014} Waiting for room in the budget\nWhy: Not enough memory left in the budget"
        );
        let plain = ready("b_plain", "fmt:check", None);
        assert_eq!(plain.status_label(), Status::Ready.label());
        assert_eq!(plain.hover_text(), "fmt:check \u{2014} Ready");
    }

    /// 예산 대기는 Ready task 에만 붙는다.
    #[test]
    fn a_task_that_left_ready_shows_no_budget_wait() {
        let mut node = waiting(Why::InsufficientCpu);
        node.status = Status::Running;
        assert!(node.budget_wait().is_none());
        assert_eq!(node.status_label(), Status::Running.label());
    }
    /// 이유 사이는 상세의 항목 간격 하나다. 본체 상세도 같은 값을 잰다.
    #[test]
    fn two_reasons_are_one_item_gap_apart() {
        let theme = tasty_themes::mocha_fallback();
        let graph = budget_workflow();
        let ctx = tasty_egui_theme::new_context();
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    draw_docked(ui, &theme, &graph, "b_several", egui::vec2(800.0, 900.0));
                })
            });
        });
        out.textures_delta.clear();
        let row = |why: Why| {
            out.shapes
                .iter()
                .find_map(|c| match &c.shape {
                    egui::Shape::Text(s) if s.galley.text() == why.text() => {
                        Some(s.galley.rect.translate(s.pos.to_vec2()))
                    }
                    _ => None,
                })
                .expect("reason row")
        };
        let gap = row(Why::ProtectedFor).top() - row(Why::MemoryPressure).bottom();
        assert!(
            (gap - theme.spacing_xs.value()).abs() < 0.5,
            "gap {gap}, spacing_xs {}",
            theme.spacing_xs.value()
        );
    }
}
