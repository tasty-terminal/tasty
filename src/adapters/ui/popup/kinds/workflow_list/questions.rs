//! Workflow row filters do not change who is waiting for an answer.
use super::{DrillDownView, HostRef, WorkflowListState};
use crate::adapters::ui::surface::workflow_graph::model::{
    WorkflowNodeData, build_graph, format_duration_ms,
};
use crate::i18n::{t, t_args, t_fmt, t_fmt2};
use crate::runtime::workflow_query::HostWorkflows;
use tasty_agent::task::placed::placed_task_run;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::WorkflowQuestion;

pub(super) struct QuestionRow {
    workflow: String,
    node: String,
    task_run: String,
    since: u64,
    prompt: String,
    task: String,
    name: String,
    workspace: String,
    view: WorkflowQuestion,
}

impl QuestionRow {
    fn new(
        workflow: &str,
        name: &str,
        workspace: &str,
        node: &WorkflowNodeData,
        now: u64,
    ) -> Option<Self> {
        let since = node.input_since()?;
        let waited = format_duration_ms(now.saturating_sub(since));
        let mut view = WorkflowQuestion {
            meta: t_args("workflow_list.question_meta", &[&node.name, name, &waited]),
            ..Default::default()
        };
        let mut prompt = String::new();
        if let Some(w) = &node.wait {
            prompt.clone_from(&w.prompt);
            view.label = prompt.lines().next().unwrap_or_default().into();
            view.role = w
                .owner
                .role()
                .map(|r| t_fmt("workflow_list.question_role", r));
            view.passed = w.deadline_passed(now);
            view.deadline = w.deadline_ms.map(|ms| {
                if view.passed {
                    t("workflow.phase.deadline_passed").to_uppercase()
                } else {
                    t_fmt(
                        "workflow.input.time_left",
                        &format_duration_ms(ms.saturating_sub(now)),
                    )
                }
            });
        } else {
            let (provider, _, _) = node.awaiting()?;
            view.label = t_fmt2("workflow.detail.awaiting_notice", provider, &waited);
            view.session = Some(t("workflow.input.answer_in_session").into());
        }
        Some(Self {
            workflow: workflow.into(),
            node: node.id.clone(),
            task_run: node.task_run.clone()?,
            since,
            prompt,
            task: node.name.clone(),
            name: name.into(),
            workspace: workspace.into(),
            view,
        })
    }
    pub(super) fn matches(&self, query: &str) -> bool {
        self.view
            .matches(query, &self.prompt, &self.task, &self.name, &self.workspace)
    }
}

pub(super) fn rows(host: &HostWorkflows, workspace: &str, now: u64) -> Vec<QuestionRow> {
    let waiting: std::collections::HashSet<_> = host
        .rows
        .iter()
        .filter(|r| r.awaiting > 0)
        .map(|r| r.run_id.as_str())
        .collect();
    let mut rows = Vec::new();
    for run in host
        .runs
        .iter()
        .filter(|r| waiting.contains(r.run_id.as_str()))
    {
        if run
            .request_key
            .as_deref()
            .and_then(placed_task_run)
            .is_some_and(|id| host.task_runs.contains_key(id))
        {
            continue;
        }
        let graph = build_graph(run, &host.task_runs, &host.task_defs);
        for node in graph.nodes.iter().filter(|n| n.needs_input()) {
            if let Some(row) = QuestionRow::new(&run.run_id, &graph.name, workspace, node, now) {
                rows.push(row);
            }
        }
    }
    rows.sort_by(|a, b| (a.since, &a.task_run, &a.node).cmp(&(b.since, &b.task_run, &b.node)));
    let mut seen = std::collections::HashSet::new();
    rows.retain(|row| seen.insert(row.task_run.clone()));
    rows
}

impl WorkflowListState {
    fn select_question(&mut self, i: usize) {
        let row = &self.questions[i];
        self.open_host = Some(HostRef::Local);
        self.open_workflow = Some(row.workflow.clone());
        self.graph = Default::default();
        self.graph.canvas.selected = Some(row.node.clone());
        self.view = DrillDownView::Detail;
    }
    pub(super) fn visible_questions(&self) -> Vec<usize> {
        self.questions
            .iter()
            .enumerate()
            .filter_map(|(i, row)| row.matches(&self.query).then_some(i))
            .collect()
    }
    pub(super) fn draw_questions(&mut self, ui: &mut egui::Ui, theme: &Theme, indices: &[usize]) {
        let rows: Vec<_> = indices.iter().map(|&i| &self.questions[i].view).collect();
        let title = t_fmt("workflow_list.questions_count", &rows.len().to_string());
        if let Some(hit) = tasty_ui_widgets::workflow_questions(
            ui,
            theme,
            &title,
            &mut self.questions_collapsed,
            &rows,
        ) {
            self.select_question(indices[hit]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::workflow_query::fixtures::{activity, card, host, run, slot};
    use tasty_agent::task::input_wait::{InputWait, WaitSource};

    #[test]
    fn a_self_placement_shows_one_question_even_if_a_failure_keeps_both_rows() {
        use crate::runtime::workflow_query::fixtures::slot_in;
        use tasty_agent::task::placed::submission_key;
        crate::i18n::init("en");
        let asking = |id: &str| {
            let mut c = card(id, tasty_agent::TaskState::Running);
            c.activity = activity("awaiting_input");
            c.input_wait = Some(
                serde_json::from_value(serde_json::json!({
                    "wait_id": if id == "master" { "1:1.1" } else { "1.1" },
                    "source":"declared", "prompt":"Ship?", "opened_at":10
                }))
                .unwrap(),
            );
            c
        };
        let master = run(
            "original",
            vec![("main", vec![slot("build", Some("master"))])],
        );
        let mut leaf = run("placed", vec![("main", vec![slot("task", Some("leaf"))])]);
        leaf.request_key = Some(submission_key("master#1", 7));
        let snapshot = |leaf| {
            host(
                vec![master.clone(), leaf],
                vec![asking("master"), asking("leaf")],
            )
        };
        let h = snapshot(leaf.clone());
        assert_eq!(h.rows.len(), 1);
        assert_eq!(h.rows[0].run_id, "original");
        leaf.jobs[0]
            .slots
            .push(slot_in("failed", tasty_workflow::SlotState::Failed));
        let h = snapshot(leaf.clone());
        assert_eq!(h.rows.len(), 2);
        let questions = rows(&h, "Laptop", 20);
        assert_eq!(questions.len(), 1);
        assert_eq!(questions[0].task_run, "master");
        let away = host(vec![leaf], vec![asking("leaf")]);
        assert_eq!(rows(&away, "Laptop", 20)[0].task_run, "leaf");
    }

    #[test]
    fn questions_are_local_workflow_tasks_sorted_by_time_then_run_and_only_text_filters_them() {
        crate::i18n::init("en");
        let ask = |id: &str, since| {
            let mut c = card(id, tasty_agent::TaskState::Running);
            c.activity = activity("awaiting_input");
            c.input_wait = Some(InputWait {
                wait_id: "1.1".into(),
                source: WaitSource::Node,
                prompt: format!("Ship?\nMore about {id}"),
                choices: None,
                opened_at: since,
                deadline_ms: None,
                handoff: None,
            });
            c
        };
        let mut provider = ask("p", 10);
        provider.input_wait = None;
        provider.provider = Some("codex".into());
        provider.awaiting_input_since = Some(10);
        let mut run = run(
            "release",
            vec![(
                "main",
                vec![
                    slot("late", Some("z")),
                    slot("beta", Some("b")),
                    slot("alpha", Some("a")),
                    slot("provider", Some("p")),
                ],
            )],
        );
        run.answerer = Some("review".into());
        run.answering.sessions.insert(
            "review".into(),
            tasty_workflow::AnswerSession {
                provider: "codex".into(),
                surface_id: 7,
            },
        );
        let h = host(
            vec![run],
            vec![
                ask("z", 9),
                ask("b", 3),
                ask("a", 3),
                provider,
                ask("standalone", 1),
            ],
        );
        let graph = build_graph(&h.runs[0], &h.task_runs, &h.task_defs);
        assert!(graph.nodes[0].hover_text(20).contains("review"));
        let mut s = WorkflowListState {
            questions: rows(&h, "Laptop", 20),
            attention_only: true,
            ..Default::default()
        };
        s.status_filter[0] = true;
        assert_eq!(s.visible_questions(), [0, 1, 2, 3]);
        assert_eq!(
            s.questions
                .iter()
                .map(|q| q.node.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "beta", "late", "provider"]
        );
        for (query, expected) in [
            ("ABOUT B", vec![1]),
            ("REVIEW", vec![0, 1, 2]),
            ("laptop", vec![0, 1, 2, 3]),
            ("answer in the session", vec![3]),
            ("absent", vec![]),
        ] {
            s.query = query.into();
            assert_eq!(s.visible_questions(), expected);
        }
        s.select_question(1);
        assert!(s.view.is_detail());
        assert_eq!(s.open_host, Some(HostRef::Local));
        assert_eq!(s.open_workflow.as_deref(), Some("release"));
        assert_eq!(s.graph.canvas.selected.as_deref(), Some("beta"));
    }
}
