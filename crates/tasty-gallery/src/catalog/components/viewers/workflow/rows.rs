//! workflow 목록 행의 조치 필요 수, 요약 상태, 완료 job 수 예제.

use tasty_icons as icons;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    ListCtrl, ListCtrlItem, WorkflowRowNeeds, WorkflowRowSummaryView, draw_workflow_row_summary,
};

use super::{Graph, Node, Rel, Skip, Status};
use crate::catalog::spec::{self, StageVariant, TokenChip};

/// 목록 한 줄이 표현하는 workflow — 그래프 + 집계.
pub struct Entry {
    pub graph: Graph,
    /// 사람의 입력을 기다리는 task 수(시안 `WORKFLOW_LIST.awaiting`). rollup 은 running 그대로다.
    pub awaiting: usize,
    /// 실행 자신의 취소 표시(시안 `cancelled`). task 상태에서 계산하지 않는다.
    pub cancelled: bool,
}

impl Entry {
    /// 시안 `workflowRollup` — 진행이 먼저, 그다음 결과다. running → ready → 실행할 수 있는 waiting →
    /// cancelled → partially_failed | failed → succeeded | skipped.
    pub fn rollup(&self) -> Status {
        let nodes = &self.graph.nodes;
        let not_selected = |n: &Node| matches!(n.skip, Some(Skip::BranchNotSelected));
        // 폴백 task 가 성공해 대신한 실패는 복구된 것으로 본다.
        let recovered = |n: &Node| {
            nodes.iter().any(|f| {
                f.status == Status::Succeeded
                    && f.deps
                        .iter()
                        .any(|(from, r)| *from == n.id && *r == Rel::Fallback)
            })
        };
        let dead = |n: &Node| match n.status {
            Status::Failed => !recovered(n),
            Status::Cancelled | Status::Unknown => true,
            Status::Skipped => !not_selected(n),
            _ => false,
        };
        let can_run = |n: &Node| {
            n.deps.iter().all(|(from, r)| {
                *r == Rel::Fallback || self.graph.node(from).is_none_or(|f| !dead(f))
            })
        };
        let has = |s: Status| nodes.iter().any(|n| n.status == s);
        if has(Status::Running) {
            return Status::Running;
        }
        if has(Status::Ready) {
            return Status::Ready;
        }
        if nodes
            .iter()
            .any(|n| n.status == Status::Waiting && can_run(n))
        {
            return Status::Waiting;
        }
        if self.cancelled {
            return Status::Cancelled;
        }
        // 끝 task = 하류가 없는 task. 경로가 선택되지 않은 skip 은 하류로 세지 않는다.
        let has_downstream = |id: &str| {
            nodes.iter().any(|n| {
                !not_selected(n)
                    && n.deps
                        .iter()
                        .any(|(from, r)| from == id && *r != Rel::Fallback)
            })
        };
        if nodes
            .iter()
            .any(|n| n.status == Status::Failed && !recovered(n))
        {
            let end_ok = nodes.iter().any(|n| {
                !has_downstream(&n.id)
                    && (n.status == Status::Succeeded
                        || (n.status == Status::Failed && recovered(n)))
            });
            return if end_ok {
                Status::PartiallyFailed
            } else {
                Status::Failed
            };
        }
        if has(Status::Succeeded) {
            Status::Succeeded
        } else {
            Status::Skipped
        }
    }
}

/// 디자인 `WORKFLOW_LIST` — 이 갤러리가 가진 그래프를 목록 항목으로 접은 것.
pub fn entries() -> Vec<Entry> {
    vec![
        Entry {
            graph: super::build_workflow(),
            awaiting: 0,
            cancelled: false,
        },
        Entry {
            graph: super::index_workflow(),
            awaiting: 0,
            cancelled: false,
        },
        Entry {
            graph: super::input::checks_graph(),
            awaiting: 4,
            cancelled: false,
        },
        Entry {
            graph: super::dense_workflow(),
            awaiting: 0,
            cancelled: false,
        },
        Entry {
            graph: super::cancelled_workflow(),
            awaiting: 0,
            cancelled: true,
        },
        Entry {
            graph: super::partial_workflow(),
            awaiting: 0,
            cancelled: false,
        },
        // 집계는 job 을 센다. 닫힌 실행은 상태 값이 closed 다.
        Entry {
            graph: super::run::run_workflow(),
            awaiting: 1,
            cancelled: false,
        },
        Entry {
            graph: super::run::closed_run_workflow(),
            awaiting: 0,
            cancelled: false,
        },
    ]
}

/// 행 끝 요약 — 조치 필요 · 상태 · 카운터. 본체와 같은 공용 위젯이 그린다.
pub fn trailing(ui: &mut egui::Ui, theme: &Theme, entry: &Entry) {
    let needs_text = match entry.awaiting {
        1 => "1 needs input".to_owned(),
        n => format!("{n} need input"),
    };
    let status = entry.rollup();
    draw_workflow_row_summary(
        ui,
        theme,
        &WorkflowRowSummaryView {
            needs: (entry.awaiting > 0).then_some(WorkflowRowNeeds {
                count: entry.awaiting,
                text: &needs_text,
            }),
            rollup_glyph: status.glyph(),
            rollup_word: status.label(),
            rollup_fg: status.label_fg(theme),
            // job 을 세고 실행의 상태 값을 뒤에 적는다.
            count: &entry.graph.run.row_count(),
            tail: &entry.graph.run.count_suffix(),
        },
    );
}

/// 목록 본문 — 주어진 폭 안에 행을 쌓는다. popup specimen 이 그대로 재사용한다.
/// 클릭된 행 인덱스를 돌려준다.
pub fn list(
    ui: &mut egui::Ui,
    theme: &Theme,
    entries: &[Entry],
    width: f32,
    salt: &str,
) -> Option<usize> {
    let metas: Vec<String> = entries
        .iter()
        .map(|e| format!("{} \u{b7} {}", e.graph.workspace, e.graph.updated))
        .collect();
    let icon = |ui: &mut egui::Ui, rect: egui::Rect, color: egui::Color32| {
        icons::GIT_TREE
            .image(rect.height(), color)
            .paint_at(ui, rect);
    };
    type Trailing<'a> = Box<dyn Fn(&mut egui::Ui, &Theme) + 'a>;
    let trailings: Vec<Trailing<'_>> = entries
        .iter()
        .map(|e| -> Trailing<'_> { Box::new(move |ui, theme| trailing(ui, theme, e)) })
        .collect();
    let items: Vec<ListCtrlItem<'_>> = entries
        .iter()
        .zip(&metas)
        .zip(&trailings)
        .map(|((e, meta), tr)| {
            ListCtrlItem::new(&e.graph.name)
                .description(meta)
                .icon(&icon)
                .trailing(&**tr)
        })
        .collect();
    let mut hit = None;
    ui.push_id(salt, |ui| {
        hit = ListCtrl::new()
            .width(width)
            .text_min_width(theme.workflow_row_name_min_width())
            .show(ui, theme, &items, None)
            .clicked;
    });
    hit
}

/// `rows` 섹션 Spec — 목록 행.
pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    let entries = entries();
    spec::stage(ui, theme, StageVariant::Column, |ui| {
        let w = ui.available_width();
        list(ui, theme, &entries, w, "workflow_rows_spec");
    });
    spec::meta(
        ui,
        theme,
        &[
            ("row height", "36 · listctrl-row-min-height"),
            ("leading", "gitTree icon + name"),
            ("label", "13 — workflow name"),
            ("description", "11 — workspace · last update"),
            (
                "trailing",
                "needs input when > 0 · rollup · {done}/{total} jobs · no kind tag",
            ),
            ("counter", "mono, never a progress bar"),
            ("scope", "all workspaces, filterable"),
        ],
        &[
            TokenChip::new(
                "workflow-row-count-fg",
                "jobs done/total",
                theme.workflow_row_count_fg().to_egui(),
            ),
            TokenChip::without_color("listctrl-row-bg-hover", "hover"),
            TokenChip::without_color("workflow-row-summary-gap", "trailing gap"),
            TokenChip::without_color("workflow-row-height", "36 row"),
            TokenChip::new(
                "workflow-phase-awaiting-label",
                "! n needs input",
                theme.workflow_phase_awaiting_label().to_egui(),
            ),
            TokenChip::new(
                "workflow-status-partially-failed",
                "◒ rollup",
                theme.workflow_status_partially_failed().to_egui(),
            ),
        ],
    );
    spec::note(
        ui,
        theme,
        "The workspace name is part of the description line, not a separate column — the \
         popup lists every workspace, and a column would waste the width the workflow name needs.",
    );
    spec::note(
        ui,
        theme,
        "Rollup: eight values, in filter order: waiting · ready · running · succeeded · \
         partially_failed · failed · cancelled · skipped. partially_failed (◒, peach \
         workflow-status-partially-failed) = no more progress, an unrecovered failure, and at least \
         one branch succeeded to its end. Precedence is progress first: running → ready → \
         waiting-that-can-run → cancelled → partially_failed | failed → succeeded | skipped. A failure is \
         recovered when its fallback succeeded; an end task has no downstream task, and a \
         not-selected skip does not count as downstream. \
         The gallery folds each sample graph with the same rule; docs-publish is partially_failed.",
    );
    spec::note(
        ui,
        theme,
        "Cancelled run: a cancelled run reads − Cancelled, the word, glyph and \
         workflow-status-cancelled-label a cancelled task or job has, never Skipped (migrate-store \
         above). The mark is the run's own value, shown as given and never worked out from the task \
         states. While a task can still make progress, the row shows that progress first. It is a \
         filter option between failed and skipped.",
    );
}

/// 좁은 행 표본의 틀 폭과 시안 라벨. 라벨은 release #42 행에서 빠진 조각을 적는다.
const NARROW_ROWS: [(LogicalPx, &str); 5] = [
    (LogicalPx(560.0), "560 — whole"),
    (LogicalPx(440.0), "440 — without the counter's tail"),
    (LogicalPx(360.0), "360 — and without the counter"),
    (LogicalPx(320.0), "320 — and without the rollup's word"),
    (LogicalPx(240.0), "240 — and without the needs-input word"),
];

/// 좁은 행 표본이 보이는 두 행 — 요약이 짧은 취소한 실행과 요약이 긴 실행.
fn narrow_entries() -> Vec<Entry> {
    vec![
        Entry {
            graph: super::cancelled_workflow(),
            awaiting: 0,
            cancelled: true,
        },
        Entry {
            graph: super::run::run_workflow(),
            awaiting: 1,
            cancelled: false,
        },
    ]
}

/// `rows` 섹션 Spec 2 — 좁은 행: 이름은 120px 를 지키고 요약이 조각째 빠진다.
pub fn draw_narrow(ui: &mut egui::Ui, theme: &Theme) {
    let entries = narrow_entries();
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (width, label) in NARROW_ROWS {
            spec::cluster(ui, theme, label, |ui| {
                // 시안 틀은 테두리를 포함한 폭이다.
                let border = theme.border_width.value();
                egui::Frame::NONE
                    .stroke(egui::Stroke::new(border, theme.border_default().to_egui()))
                    .corner_radius(theme.corner_radius.value())
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            let inner = width.value() - border * 2.0;
                            list(ui, theme, &entries, inner, label);
                        });
                    });
            });
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            ("name", "at least 120 · ellipsis past its column"),
            (
                "drops 1st",
                "the counter's tail: · n not started · open / closed",
            ),
            ("drops 2nd", "the counter: n/total jobs"),
            ("drops 3rd", "the rollup's word, its glyph stays"),
            ("drops 4th", "the needs-input word, “! n” stays"),
            ("never drops", "rollup glyph · ! n · chevron"),
            ("a part", "whole or gone, never ellipsized"),
            ("tooltip", "the summary's full text, at every width"),
            ("description", "ellipsis in the name's column"),
        ],
        &[
            TokenChip::without_color("workflow-row-name-min-width", "120 name floor"),
            TokenChip::without_color("workflow-row-summary-gap", "8 between parts"),
        ],
    );
    spec::note(
        ui,
        theme,
        "The name goes below 120 only where 120 and the parts that never drop do not fit in the row \
         together.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rollup_of(graph: Graph) -> Status {
        Entry {
            graph,
            awaiting: 0,
            cancelled: false,
        }
        .rollup()
    }

    /// 취소는 실행의 표시로만 정하고, 진행 다음이며 실패보다 먼저다.
    #[test]
    fn the_cancelled_mark_comes_after_progress_and_before_failure() {
        let marked = |graph| {
            Entry {
                graph,
                awaiting: 0,
                cancelled: true,
            }
            .rollup()
        };
        use super::super::{cancelled_workflow, index_workflow, partial_workflow};
        assert_eq!(marked(cancelled_workflow()), Status::Cancelled);
        assert_eq!(marked(partial_workflow()), Status::Cancelled);
        assert_eq!(marked(index_workflow()), Status::Running);
        assert_eq!(rollup_of(cancelled_workflow()), Status::Succeeded);
    }

    /// 한 갈래가 끝까지 성공하고 다른 갈래가 실패하면 부분 실패다.
    #[test]
    fn a_failure_next_to_a_finished_branch_is_partially_failed() {
        assert_eq!(
            rollup_of(super::super::partial_workflow()),
            Status::PartiallyFailed
        );
    }

    /// 끝까지 성공한 갈래가 없으면 실패다.
    #[test]
    fn a_failure_without_a_finished_branch_is_failed() {
        let mut graph = super::super::partial_workflow();
        graph
            .nodes
            .retain(|n| !matches!(n.id.as_str(), "docs" | "upload"));
        assert_eq!(rollup_of(graph), Status::Failed);
    }

    /// 진행 중인 task 가 있으면 결과보다 진행이 먼저다.
    #[test]
    fn progress_comes_before_the_outcome() {
        assert_eq!(rollup_of(super::super::index_workflow()), Status::Running);
    }
}
