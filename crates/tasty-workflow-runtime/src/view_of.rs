//! 저장된 기록에서 보기를 만든다.

use std::collections::BTreeSet;

use tasty_workflow::{
    InputBinding, Job, JobState, OnFailure, RunView, SkipReason, Slot, SlotRecord, SlotState, Work,
};

use crate::view::{
    EdgeFrom, EdgeKind, EdgeView, FailurePolicy, JobView, Selection, SlotView, SlotWork,
    WorkflowRun,
};

impl WorkflowRun {
    pub(crate) fn of(view: &RunView) -> Self {
        let run = &view.run;
        let stuck = Stuck::of(view);
        Self {
            run_id: run.run_id.clone(),
            name: run.name.clone(),
            version: run.version.clone(),
            state: run.state,
            answerer: run.answerer.clone(),
            answering: run.answering.clone(),
            created_at: run.created_at,
            finished_at: run.finished_at,
            request_key: run.request_key.clone(),
            created_by_surface: run.created_by_surface,
            inputs: run.inputs.clone(),
            jobs: run.jobs.iter().map(|j| job(view, j, &stuck)).collect(),
            edges: edges(view),
            parent: run.parent.clone(),
            children: run.children.clone(),
            ran_on: run.ran_on.clone(),
        }
    }
}

fn job(view: &RunView, job: &Job, stuck: &Stuck<'_>) -> JobView {
    // 기록이 빠진 실행은 읽을 때 거른다.
    let record = &view.jobs[&job.id];
    JobView {
        id: job.id.clone(),
        needs: job.needs.clone(),
        start_when: job.start_when,
        state: record.state,
        opened_at: record.opened_at,
        finished_at: record.finished_at,
        not_started: record.not_started.clone(),
        result: record.result.clone(),
        slots: job.slots.iter().map(|s| slot(view, s, stuck)).collect(),
    }
}

fn slot(view: &RunView, slot: &Slot, stuck: &Stuck<'_>) -> SlotView {
    let record = &view.slots[&slot.id];
    SlotView {
        id: slot.id.clone(),
        work: match &slot.work {
            Work::Task(pinned) => SlotWork::Task(pinned.clone()),
            Work::Call(call) => SlotWork::Call {
                job: call.job.clone(),
            },
            Work::Given(_) => SlotWork::Given,
        },
        on_failure: match slot.on_failure {
            OnFailure::Abort => FailurePolicy::Abort,
            OnFailure::ContinueDownstream => FailurePolicy::ContinueDownstream,
            OnFailure::Fallback { .. } => FailurePolicy::Fallback,
        },
        state: record.state,
        task_run: record.task_run.clone(),
        attempt_id: record.attempt_id.clone(),
        exit_code: record.exit_code,
        skip: record.skip.clone(),
        error: record.error.clone(),
        cancel_cause: record.cancel_cause,
        finished_at: record.finished_at,
        output: view.run.ran_on.as_ref().and(record.output.clone()),
        recovered: view.recovered(&slot.id),
        blocked: record.state == SlotState::Pending && stuck.slots.contains(slot.id.as_str()),
    }
}

/// 결과를 알 수 없는 자리와, 그것이 정해지기를 기다리는 자리와 job.
struct Stuck<'a> {
    slots: BTreeSet<&'a str>,
    jobs: BTreeSet<&'a str>,
}

impl<'a> Stuck<'a> {
    fn of(view: &'a RunView) -> Self {
        let unknown = view.slots.iter();
        let mut out = Self {
            slots: unknown
                .filter(|(_, r)| r.state == SlotState::Unknown)
                .map(|(id, _)| id.as_str())
                .collect(),
            jobs: BTreeSet::new(),
        };
        while !out.slots.is_empty() && out.grow(view) {}
        out
    }

    /// 하나라도 더 찾았는가.
    fn grow(&mut self, view: &'a RunView) -> bool {
        let before = self.slots.len() + self.jobs.len();
        for job in &view.run.jobs {
            let closed = view.jobs[&job.id].state == JobState::Pending;
            let waits = closed && job.needs.iter().any(|n| self.jobs.contains(n.as_str()));
            for slot in &job.slots {
                let pending = view.slots[&slot.id].state == SlotState::Pending;
                if pending && (waits || self.holds(view, job, slot)) {
                    self.slots.insert(&slot.id);
                }
            }
            if job.slots.iter().any(|s| self.slots.contains(s.id.as_str())) {
                self.jobs.insert(&job.id);
            }
        }
        self.slots.len() + self.jobs.len() > before
    }

    /// 자리가 기다리는 앞 자리 가운데 막힌 것이 있는가.
    fn holds(&self, view: &RunView, job: &Job, slot: &Slot) -> bool {
        let stuck = |id: &str| self.slots.contains(id);
        let ordered = slot.depends_on.iter().any(|dep| {
            // 실패한 자리는 대신할 자리가 끝나야 넘어간다.
            let failed = view.slots.get(dep).map(|r| r.state) == Some(SlotState::Failed);
            let main = job.slots.iter().find(|s| s.id == *dep);
            let fallback = main.and_then(fallback_of).filter(|_| failed);
            stuck(dep) || fallback.is_some_and(stuck)
        });
        let read = slot.bindings.values().flat_map(InputBinding::slots);
        let mut chosen_by = job
            .slots
            .iter()
            .filter(|s| s.selects().contains(&slot.id) || fallback_of(s) == Some(&slot.id));
        ordered || read.into_iter().any(stuck) || chosen_by.any(|s| stuck(&s.id))
    }
}

fn fallback_of(slot: &Slot) -> Option<&str> {
    match &slot.on_failure {
        OnFailure::Fallback { task } => Some(task),
        _ => None,
    }
}

fn edges(view: &RunView) -> Vec<EdgeView> {
    let mut out: Vec<EdgeView> = Vec::new();
    let mut add = |from: EdgeFrom, to: &str, kind, selection| {
        let edge = EdgeView {
            from,
            to: to.to_string(),
            kind,
            selection,
        };
        if !out.contains(&edge) {
            out.push(edge);
        }
    };
    let from_slot = |id: &str| EdgeFrom::Slot(id.to_string());
    for slot in view.run.jobs.iter().flat_map(|j| &j.slots) {
        for dep in &slot.depends_on {
            add(from_slot(dep), &slot.id, EdgeKind::DependsOn, None);
        }
        for binding in slot.bindings.values() {
            let kind = match binding {
                InputBinding::RecordsOf { .. } => EdgeKind::Reduce,
                _ => EdgeKind::Binding,
            };
            for source in binding.slots() {
                add(from_slot(source), &slot.id, kind, None);
            }
            if let InputBinding::FromJob { source, .. } = binding {
                let from = EdgeFrom::Job(source.from_job.clone());
                add(from, &slot.id, EdgeKind::FromJob, None);
            }
        }
        if let Some(fallback) = fallback_of(slot) {
            add(from_slot(&slot.id), fallback, EdgeKind::Fallback, None);
        }
        for target in slot.selects() {
            let chosen = Some(selection(&view.slots[&slot.id], &target));
            add(from_slot(&slot.id), &target, EdgeKind::Transition, chosen);
        }
    }
    out
}

fn selection(source: &SlotRecord, target: &str) -> Selection {
    match source.state {
        SlotState::Succeeded => {
            let route = source.route.as_ref();
            if route.is_some_and(|r| r.selected.iter().any(|id| id == target)) {
                Selection::Selected
            } else {
                Selection::NotSelected
            }
        }
        SlotState::Skipped if source.skip == Some(SkipReason::BranchNotSelected) => {
            Selection::NotSelected
        }
        state if state.is_terminal() => Selection::Unavailable,
        _ => Selection::Pending,
    }
}
