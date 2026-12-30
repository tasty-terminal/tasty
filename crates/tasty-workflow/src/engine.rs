//! 엔진의 창구 — 제출, 종결 알림, 다시 맞춰 보기, 취소, 재시도, 삭제.
//!
//! 명령 하나는 두 걸음이다. 먼저 판정에 필요한 변경을 메모리에서 모두 계산해 한 묶음으로 쓴다
//! ([`batch`]). 그 다음에 task 쪽을 부르고 답을 다시 한 묶음으로 쓴다([`ask`]). 두 걸음 사이에 꺼지면
//! [`Engine::reconcile`] 이 저장된 요청 키로 다시 묻는다.

mod ask;
mod batch;
mod bundle;
mod calls;
mod commands;
mod delete;
mod fill;
mod judge;
mod rewind;

use std::collections::BTreeSet;

use serde_json::Value;

use self::ask::Todo;
use self::batch::Batch;
pub use self::commands::Cancel;
use crate::error::{DefinitionError, Error, Result};
use crate::ports::{Host, RunStore};
use crate::prepare::Prepared;
use crate::read::{KeyMatches, OpenRuns, find_by_request_key, open_runs};
use crate::record::{JobState, RunView, oversize};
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
    /// 자리의 기록이 바뀐, 요청 키가 있는 최상위 실행.
    pub moved_runs: BTreeSet<String>,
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

/// 실행을 만들 때 부르는 쪽이 정하는 것.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StartOptions {
    /// 실행 id. 없으면 엔진이 정한다. 저장 키에 쓰므로 `[a-z0-9_-]` 여야 한다.
    pub run_id: Option<String>,
    pub request_key: Option<String>,
    /// 요청 키와 함께 남기는 요청의 해시([`crate::record::RunRecord::request_digest`]).
    pub request_digest: Option<String>,
    pub created_by_surface: Option<u32>,
    /// 정의가 선언하지 않았어도 이 머신에서만 돌린다.
    pub local: bool,
    pub answering: crate::Answering,
}

#[derive(Debug, PartialEq)]
pub struct Submitted {
    pub run_id: String,
    pub warnings: Vec<String>,
    pub report: Report,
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
        let prepared = Prepared::read(definition, inputs, self.runners.definitions())?;
        let options = StartOptions {
            request_key: request_key.map(str::to_string),
            ..Default::default()
        };
        self.start(prepared, options)
    }

    /// 검증해 둔 제출로 실행 하나를 만들고 뿌리 job 을 연다.
    pub fn start(&mut self, prepared: Prepared, options: StartOptions) -> Result<Submitted> {
        let Prepared {
            template,
            inputs,
            given,
            warnings,
        } = prepared;
        let mut report = Report::default();
        let mut todo = Todo::default();
        let limit = self.store.entry_max_bytes();
        let run_id = self.write(&mut report, &mut todo, |batch| {
            let local = template.local || options.local;
            let mut run = batch.new_run(template, inputs, local)?;
            if let Some(id) = options.run_id {
                if batch.has_run(&id)? {
                    let message = format!("workflow run {id} already exists");
                    return Err(DefinitionError::new(message, "").into());
                }
                run.run_id = id;
            }
            run.answering = options.answering;
            run.request_key = options.request_key;
            run.request_digest = options.request_digest;
            run.created_by_surface = options.created_by_surface;
            if let Some(size) = oversize(&run, limit) {
                let message = format!(
                    "the workflow takes {size} bytes to record; one record holds at most {limit}"
                );
                return Err(DefinitionError::new(message, "").into());
            }
            let run_id = batch.add_run(run);
            for (slot, outcome) in given {
                batch.give(&run_id, &slot, outcome)?;
            }
            Ok(run_id)
        })?;
        self.follow(todo, &mut report);
        Ok(Submitted {
            run_id,
            warnings,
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

    /// 저장된 기록을 task 쪽과 다시 맞춘다. 열린 실행을 저장소에서 찾는다.
    pub fn reconcile(&mut self) -> Result<Report> {
        let found = open_runs(&*self.store)?;
        self.reconcile_found(found)
    }

    /// 찾아 둔 열린 실행을 맞추고, 읽지 못한 실행은 오류로 알린다.
    pub fn reconcile_found(&mut self, found: OpenRuns) -> Result<Report> {
        let mut report = self.reconcile_runs(&found.ids)?;
        let unreadable = found.unreadable.into_iter();
        report
            .errors
            .extend(unreadable.map(|(run_id, error)| SlotError {
                run_id,
                slot_id: None,
                error,
            }));
        Ok(report)
    }

    /// 적은 실행만 다시 맞춘다. 실행 하나의 오류는 다른 실행을 막지 않는다. 그 사이 끝났거나 지워진 실행이
    /// 있어도 된다.
    pub fn reconcile_runs(&mut self, runs: &BTreeSet<String>) -> Result<Report> {
        let mut report = Report::default();
        for run_id in runs {
            if let Err(error) = self.reconcile_run(run_id, &mut report) {
                report.errors.push(SlotError {
                    run_id: run_id.clone(),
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
        find_by_request_key(&*self.store, request_key)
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
        report.moved_runs.extend(done.report.moved_runs);
        todo.extend(done.todo);
        Ok(value)
    }
}
