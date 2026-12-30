//! 다른 머신에서 이미 끝난 실행의 기록을 옮긴다. 돈 머신이 기록을 묶고([`FinishedRun::of`]), 받는 머신이 실행 없이
//! 끝난 실행 하나를 만든다([`keep_finished`]).
//!
//! 옮기는 것은 최상위 실행의 job 결과와 자리의 상태·출력이다. task 실행의 기록과 하위 실행은 돈 머신에 있고 그
//! 번호는 다른 머신에서 뜻이 없으므로 싣지 않는다. 구조는 받는 머신이 정의를 다시 검증해 만든다.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::error::{DefinitionError, Error, Result};
use crate::ports::{RunStore, Write};
use crate::prepare::Prepared;
use crate::record::{
    HeldBy, JOB_FORMAT, JobRecord, RUN_FORMAT, RUN_KEY_PREFIX, RunRecord, RunState, RunView,
    SLOT_FORMAT, SlotRecord, decode, run_key,
};
use crate::result::bytes_of;

/// 다른 머신에서 돌고 그 기록만 옮겨 온 실행의 흔적.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RanOn {
    /// 돈 머신의 기기 ID.
    pub device_id: String,
    /// 돈 머신에서 기록을 넣은 시각.
    pub recorded_at: u64,
    /// 이 머신이 기록을 받은 시각.
    pub received_at: u64,
}

/// 끝난 실행에서 옮기는 것.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinishedRun {
    pub created_at: u64,
    pub finished_at: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancelled: bool,
    /// job id → 기록.
    pub jobs: BTreeMap<String, JobRecord>,
    /// 자리 id → 기록.
    pub slots: BTreeMap<String, SlotRecord>,
}

/// 옮겨 온 실행을 만들 때 정하는 것.
#[derive(Debug, Clone, PartialEq)]
pub struct KeepOptions {
    pub run_id: String,
    pub request_key: String,
    /// 그 키로 온 제출의 해시([`RunRecord::request_digest`]).
    pub request_digest: String,
    pub ran_on: RanOn,
}

impl FinishedRun {
    /// 끝난 실행의 기록을 묶는다. 끝나지 않았으면 없다.
    pub fn of(view: &RunView) -> Option<Self> {
        if view.run.state != RunState::Finished {
            return None;
        }
        let slots = view.slots.iter().map(|(id, slot)| {
            let kept = SlotRecord {
                round: slot.round,
                exit_code: slot.exit_code,
                output: slot.output.clone(),
                route: slot.route.clone(),
                skip: slot.skip.clone(),
                error: slot.error.clone(),
                cancel_cause: slot.cancel_cause,
                finished_at: slot.finished_at,
                state: slot.state,
                ..SlotRecord::pending(&slot.run_id, &slot.slot_id)
            };
            (id.clone(), kept)
        });
        Some(Self {
            created_at: view.run.created_at,
            finished_at: view.run.finished_at.unwrap_or(view.run.created_at),
            cancelled: view.run.cancelled,
            jobs: view.jobs.clone(),
            slots: slots.collect(),
        })
    }
}

fn refuse<T>(message: impl Into<String>) -> Result<T> {
    Err(DefinitionError::new(message, "/run").into())
}

/// 옮겨 온 기록으로 끝난 실행 하나를 저장한다. task 를 요청하지 않는다. 기록이 정의의 job 과 자리에 맞지 않거나
/// 끝나지 않은 것이 있으면 거절한다.
pub fn keep_finished(
    store: &mut dyn RunStore,
    prepared: Prepared,
    finished: FinishedRun,
    options: KeepOptions,
) -> Result<()> {
    let run_id = options.run_id;
    let taken = store.get(&run_key(&run_id)).map_err(Error::Store)?;
    if taken.is_some() {
        return refuse(format!("workflow run {run_id} already exists"));
    }
    let Prepared {
        template, inputs, ..
    } = prepared;
    let run = RunRecord {
        record_format: RUN_FORMAT.to_string(),
        run_id: run_id.clone(),
        name: template.name,
        version: template.version,
        created_at: finished.created_at,
        request_key: Some(options.request_key),
        request_digest: Some(options.request_digest),
        created_by_surface: None,
        inputs: inputs.values,
        unfilled: inputs.unfilled,
        local: false,
        answerer: None,
        answering: Default::default(),
        held_by: HeldBy::ThisMachine,
        state: RunState::Finished,
        finished_at: Some(finished.finished_at),
        cancelled: finished.cancelled,
        jobs: template.jobs,
        parent: None,
        children: Vec::new(),
        ran_on: Some(options.ran_on),
        // 이 머신이 맡긴 것이 없으므로 함께 맡긴 기록도 없다.
        bundles: Vec::new(),
    };
    let expected_jobs: BTreeSet<&String> = run.jobs.iter().map(|job| &job.id).collect();
    let slots = run.jobs.iter().flat_map(|job| &job.slots);
    let expected_slots: BTreeSet<&String> = slots.map(|slot| &slot.id).collect();
    if finished.jobs.keys().collect::<BTreeSet<_>>() != expected_jobs
        || finished.slots.keys().collect::<BTreeSet<_>>() != expected_slots
    {
        return refuse("the record does not have the jobs and tasks of its definition");
    }
    let open_job = finished.jobs.values().any(|job| !job.state.is_terminal());
    if open_job || finished.slots.values().any(|s| !s.state.is_terminal()) {
        return refuse("the record has a job or a task that has not finished");
    }
    let jobs = finished.jobs.into_iter().map(|(id, job)| {
        let job = JobRecord {
            record_format: JOB_FORMAT.to_string(),
            run_id: run_id.clone(),
            job_id: id.clone(),
            ..job
        };
        (id, job)
    });
    let slots = finished.slots.into_iter().map(|(id, slot)| {
        let slot = SlotRecord {
            record_format: SLOT_FORMAT.to_string(),
            run_id: run_id.clone(),
            slot_id: id.clone(),
            // 이 머신에는 task 실행이 없다.
            task_run: None,
            attempt_id: None,
            request_key: None,
            input: None,
            session: None,
            elements: Vec::new(),
            ..slot
        };
        (id, slot)
    });
    let view = RunView {
        jobs: jobs.collect(),
        slots: slots.collect(),
        bundles: BTreeMap::new(),
        run,
    };
    let limit = store.entry_max_bytes();
    let entries = view.entries()?;
    if let Some((key, size)) = entries
        .iter()
        .map(|(key, value)| (key, bytes_of(value)))
        .find(|(_, size)| *size > limit)
    {
        return refuse(format!(
            "{key} takes {size} bytes to record; one record holds at most {limit}"
        ));
    }
    let mut keys = crate::key_index::Changes::default();
    if let Some(request_key) = &view.run.request_key {
        keys.add(&*store, request_key, &view.run.run_id)?;
    }
    let writes = entries.into_iter();
    let mut writes: Vec<Write> = writes
        .map(|(key, value)| Write::Put { key, value })
        .collect();
    writes.extend(keys.writes()?);
    store.commit(writes).map_err(Error::Store)
}

/// 옮겨 온 실행 가운데 `cutoff_ms` 뒤에 받은 것의 요청 키. 끝난 지 오래됐어도 받은 지 얼마 안 됐으면 지우지 않는 데
/// 쓴다. 읽지 못하는 기록은 건너뛴다.
pub fn received_since(store: &dyn RunStore, cutoff_ms: u64) -> Result<BTreeSet<String>> {
    let found = store.list(RUN_KEY_PREFIX).map_err(Error::Store)?;
    Ok(found
        .into_iter()
        .filter_map(|(key, value)| decode::<RunRecord>(&key, value, Some(RUN_FORMAT)).ok())
        .filter(|run| {
            run.ran_on
                .as_ref()
                .is_some_and(|on| on.received_at > cutoff_ms)
        })
        .filter_map(|run| run.request_key)
        .collect())
}
