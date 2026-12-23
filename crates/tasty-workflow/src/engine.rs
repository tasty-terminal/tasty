//! 엔진의 창구 — 제출, 종결 알림, 다시 맞춰 보기, 취소, 재시도, 삭제.
//!
//! 명령 하나는 두 걸음이다. 먼저 판정에 필요한 변경을 메모리에서 모두 계산해 한 묶음으로 쓴다
//! ([`batch`]). 그 다음에 task 쪽을 부르고 답을 다시 한 묶음으로 쓴다([`ask`]). 두 걸음 사이에 꺼지면
//! [`Engine::reconcile`] 이 저장된 요청 키로 다시 묻는다.

mod ask;
mod batch;
mod calls;
mod commands;
mod judge;

use serde_json::Value;

use self::ask::Todo;
use self::batch::Batch;
use crate::definition::Definition;
use crate::error::{DefinitionError, Error, Refusal, Result};
use crate::extract::extract;
use crate::plan::plan;
use crate::ports::{Host, RunStore, Write};
use crate::record::{
    JobState, RUN_FORMAT, RUN_PREFIX, RunRecord, RunState, RunView, SlotState, decode, index_key,
    oversize,
};
use crate::resolve;
use crate::runners::Runners;

pub struct Engine<'a> {
    store: &'a mut dyn RunStore,
    runners: Runners<'a>,
    host: &'a dyn Host,
}

/// 명령 하나가 한 일.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    /// 연 job 의 (실행 id, job id).
    pub opened: Vec<(String, String)>,
    /// 끝난 job 의 (실행 id, job id, 상태).
    pub finished: Vec<(String, String, JobState)>,
    /// 모든 job 이 끝난 실행.
    pub finished_runs: Vec<String>,
    /// 확정한 쓰기 수. 0 이면 바꿀 것이 없었다.
    pub written: usize,
    /// 하지 못한 일. 저장된 기록에 할 일이 남아 있어 다시 맞춰 볼 때 다시 한다.
    pub errors: Vec<SlotError>,
}

#[derive(Debug, PartialEq)]
pub struct SlotError {
    pub run_id: String,
    /// 자리 하나의 일이 아니면 없다.
    pub slot_id: Option<String>,
    pub error: Error,
}

#[derive(Debug, PartialEq)]
pub struct Submitted {
    pub run_id: String,
    pub warnings: Vec<String>,
    pub report: Report,
}

/// 제출 요청의 키로 찾은 실행.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct KeyMatches {
    pub runs: Vec<String>,
    /// 해석하지 못한 실행 기록. 찾는 실행이 이 가운데 있을 수 있다.
    pub unreadable: Vec<String>,
}

impl<'a> Engine<'a> {
    pub fn new(store: &'a mut dyn RunStore, runners: Runners<'a>, host: &'a dyn Host) -> Self {
        Self {
            store,
            runners,
            host,
        }
    }

    /// 정의를 검증해 실행 하나를 만들고 뿌리 job 을 연다. 거절하면 실행 기록이 남지 않는다. 직접 적은
    /// task 는 검증 전에 저장되므로 거절해도 task 는 남는다.
    pub fn submit(
        &mut self,
        definition: &Value,
        inputs: &Value,
        request_key: Option<&str>,
    ) -> Result<Submitted> {
        let tasks = self.runners.definitions();
        let definition = Definition::from_json(&extract(definition, tasks)?)?;
        let plan = plan(&definition, tasks)?;
        let inputs = resolve::run_inputs(&plan.template, inputs)?;
        let mut report = Report::default();
        let mut todo = Todo::default();
        let limit = self.store.entry_max_bytes();
        let run_id = self.write(&mut report, &mut todo, |batch| {
            let mut run = batch.new_run(plan.template, inputs)?;
            run.request_key = request_key.map(str::to_string);
            if let Some(size) = oversize(&run, limit) {
                let message = format!(
                    "the workflow takes {size} bytes to record; one record holds at most {limit}"
                );
                return Err(DefinitionError::new(message, "").into());
            }
            Ok(batch.add_run(run))
        })?;
        self.follow(todo, &mut report);
        Ok(Submitted {
            run_id,
            warnings: plan.warnings,
            report,
        })
    }

    /// task 실행이 끝났다는 알림. 결과는 알림이 아니라 task 쪽에서 직접 읽는다. 같은 알림을 여러 번
    /// 받아도 된다. 오류면 알림을 지우지 말고 다시 전한다.
    pub fn run_finished(&mut self, task_run: &str) -> Result<Report> {
        let mut report = Report::default();
        let Some(owner) = self.owner_of(task_run)? else {
            return Ok(report);
        };
        let mut todo = Todo::default();
        self.sync_slot(&owner, task_run, &mut report, &mut todo)?;
        self.follow(todo, &mut report);
        Ok(report)
    }

    /// 저장된 기록을 task 쪽과 다시 맞춘다. 켜질 때와 주기마다 부른다. 실행 하나의 오류는 다른 실행을
    /// 막지 않는다.
    pub fn reconcile(&mut self) -> Result<Report> {
        let mut report = Report::default();
        for (key, value) in self.store.list(RUN_PREFIX).map_err(Error::Store)? {
            let run_id = key.strip_prefix(RUN_PREFIX).unwrap_or(&key).to_string();
            let open = decode::<RunRecord>(&key, value, Some(RUN_FORMAT))
                .map(|run| run.state == RunState::Open);
            let result = match open {
                Ok(false) => continue,
                Ok(true) => self.reconcile_run(&run_id, &mut report),
                Err(e) => Err(e),
            };
            if let Err(error) = result {
                report.errors.push(SlotError {
                    run_id,
                    slot_id: None,
                    error,
                });
            }
        }
        let releases = self.pending_releases()?;
        self.follow(releases, &mut report);
        Ok(report)
    }

    fn reconcile_run(&mut self, run_id: &str, report: &mut Report) -> Result<()> {
        // 앞선 실행을 맞추면서 이 실행이 이미 바뀌었을 수 있으므로 지금 기록을 읽는다.
        let Some(view) = self.load(run_id)? else {
            return Ok(());
        };
        let mut todo = Todo::of(&view);
        self.write(report, &mut todo, |batch| batch.recheck(&view))?;
        self.follow(todo, report);
        Ok(())
    }

    /// 끝난 실행의 기록을 지운다. task 와 task 실행 기록은 그대로다.
    pub fn delete_run(&mut self, run_id: &str) -> Result<()> {
        let view = self.existing(run_id)?;
        let refuse = |reason, detail: String| Err(Error::Refused { reason, detail });
        if view.run.state != RunState::Finished {
            return refuse(
                Refusal::RunOpen,
                format!("workflow run {run_id} has not finished; cancel its tasks and wait"),
            );
        }
        if self.parent_waits(&view)? {
            return refuse(
                Refusal::ParentWaiting,
                format!("workflow run {run_id} still supplies a parent call"),
            );
        }
        let indexes = view
            .slots
            .values()
            .filter_map(|r| r.task_run.as_deref().map(index_key));
        let writes = view
            .entries()?
            .into_keys()
            .chain(indexes)
            .map(|key| Write::Delete { key })
            .collect();
        self.store.commit(writes).map_err(Error::Store)
    }

    fn parent_waits(&self, view: &RunView) -> Result<bool> {
        let Some(parent) = &view.run.parent else {
            return Ok(false);
        };
        let above = self.load(&parent.run_id)?;
        Ok(above
            .and_then(|v| v.slots.get(&parent.slot_id).cloned())
            .is_some_and(|r| r.state == SlotState::Requested && r.round == parent.round))
    }

    /// 실행 하나의 기록 전체. 그런 실행이 없으면 없다.
    pub fn load(&self, run_id: &str) -> Result<Option<RunView>> {
        RunView::load(&*self.store, run_id)
    }

    fn existing(&self, run_id: &str) -> Result<RunView> {
        self.load(run_id)?
            .ok_or_else(|| Error::RunNotFound(run_id.to_string()))
    }

    /// 제출 요청의 키로 실행을 찾는다.
    pub fn find_by_request_key(&self, request_key: &str) -> Result<KeyMatches> {
        let mut out = KeyMatches::default();
        for (key, value) in self.store.list(RUN_PREFIX).map_err(Error::Store)? {
            let run_id = key.strip_prefix(RUN_PREFIX).unwrap_or(&key).to_string();
            match decode::<RunRecord>(&key, value, Some(RUN_FORMAT)) {
                Ok(run) if run.request_key.as_deref() == Some(request_key) => out.runs.push(run_id),
                Ok(_) => {}
                Err(_) => out.unreadable.push(run_id),
            }
        }
        Ok(out)
    }

    /// 변경을 메모리에서 계산하고 한 묶음으로 쓴다. 바뀐 것이 없으면 쓰지 않는다. 이어서 할 일은
    /// `todo` 에 더한다.
    fn write<T>(
        &mut self,
        report: &mut Report,
        todo: &mut Todo,
        change: impl FnOnce(&mut Batch<'_>) -> Result<T>,
    ) -> Result<T> {
        let mut batch = Batch::new(&*self.store, self.runners, self.host);
        let value = change(&mut batch)?;
        batch.settle()?;
        let done = batch.finish()?;
        let written = done.writes.len();
        if written > 0 {
            self.store.commit(done.writes).map_err(Error::Store)?;
        }
        report.written += written;
        report.opened.extend(done.report.opened);
        report.finished.extend(done.report.finished);
        report.finished_runs.extend(done.report.finished_runs);
        todo.extend(done.todo);
        Ok(value)
    }
}
