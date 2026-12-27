//! 엔진을 거치지 않고 실행 기록을 읽는다.

use std::collections::{BTreeMap, BTreeSet};

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::{Error, Result};
use crate::plan::{Template, Work};
use crate::ports::RunStore;
use crate::record::{
    BUNDLE_FORMAT, BUNDLE_KEY_PREFIX, JOB_FORMAT, JOB_KEY_PREFIX, RUN_FORMAT, RUN_KEY_PREFIX,
    RunRecord, RunState, RunView, SLOT_FORMAT, SLOT_KEY_PREFIX, TaskRunOwner, decode, get,
    index_key, run_key,
};

/// 저장된 실행 전부.
#[derive(Debug, Default, PartialEq)]
pub struct Records {
    /// 실행 id 순서.
    pub runs: Vec<RunView>,
    /// 해석하지 못한 실행의 id.
    pub unreadable: Vec<String>,
}

/// 실행 id → (딸린 id → 값).
type Grouped = BTreeMap<String, Vec<(String, String, Value)>>;

fn grouped(store: &dyn RunStore, prefix: &str) -> Result<Grouped> {
    let mut out = Grouped::new();
    for (key, value) in store.list(prefix).map_err(Error::Store)? {
        // 실행 id 에는 `.` 이 없다.
        let split = key.strip_prefix(prefix).and_then(|k| k.split_once('.'));
        if let Some((run, id)) = split.map(|(r, i)| (r.to_string(), i.to_string())) {
            out.entry(run).or_default().push((id, key, value));
        }
    }
    Ok(out)
}

fn decoded<T: DeserializeOwned>(
    of_run: Option<Vec<(String, String, Value)>>,
    format: &str,
) -> Result<BTreeMap<String, T>> {
    of_run
        .into_iter()
        .flatten()
        .map(|(id, key, value)| Ok((id, decode(&key, value, Some(format))?)))
        .collect()
}

/// 실행 전부를 읽는다. 저장소를 읽지 못했을 때만 오류다.
pub fn load_all(store: &dyn RunStore) -> Result<Records> {
    let mut jobs = grouped(store, JOB_KEY_PREFIX)?;
    let mut slots = grouped(store, SLOT_KEY_PREFIX)?;
    let mut bundles = grouped(store, BUNDLE_KEY_PREFIX)?;
    let mut out = Records::default();
    for (key, value) in store.list(RUN_KEY_PREFIX).map_err(Error::Store)? {
        let run_id = key.strip_prefix(RUN_KEY_PREFIX).unwrap_or(&key).to_string();
        let view = decode::<RunRecord>(&key, value, Some(RUN_FORMAT)).and_then(|run| {
            let view = RunView {
                run,
                jobs: decoded(jobs.remove(&run_id), JOB_FORMAT)?,
                slots: decoded(slots.remove(&run_id), SLOT_FORMAT)?,
                bundles: decoded(bundles.remove(&run_id), BUNDLE_FORMAT)?,
            };
            view.check_complete().map(|()| view)
        });
        match view {
            Ok(view) => out.runs.push(view),
            Err(_) => out.unreadable.push(run_id),
        }
    }
    Ok(out)
}

/// 저장소를 훑어 찾은 열린 실행.
#[derive(Debug, Default)]
pub struct OpenRuns {
    pub ids: BTreeSet<String>,
    /// 해석하지 못해 열려 있는지 모르는 실행과 그 까닭.
    pub unreadable: Vec<(String, Error)>,
}

/// 열린 실행을 모두 찾는다. 끝난 실행의 기록까지 읽으므로 자주 부르지 않는다.
pub fn open_runs(store: &dyn RunStore) -> Result<OpenRuns> {
    let mut out = OpenRuns::default();
    for (key, value) in store.list(RUN_KEY_PREFIX).map_err(Error::Store)? {
        let run_id = key.strip_prefix(RUN_KEY_PREFIX).unwrap_or(&key).to_string();
        match decode::<RunRecord>(&key, value, Some(RUN_FORMAT)) {
            Ok(run) if run.state == RunState::Open => {
                out.ids.insert(run_id);
            }
            Ok(_) => {}
            Err(error) => out.unreadable.push((run_id, error)),
        }
    }
    Ok(out)
}

/// 제출 요청의 키로 찾은 실행.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct KeyMatches {
    pub runs: Vec<String>,
    /// 해석하지 못한 실행 기록. 찾는 실행이 이 가운데 있을 수 있다.
    pub unreadable: Vec<String>,
}

/// 제출 요청의 키로 실행을 찾는다. 해석하지 못한 기록이라도 다른 키를 적은 것이 분명하면 알리지 않는다.
///
/// Reads only the records the request key index names when the store has an index
/// ([`crate::index_request_keys`]), and every run record otherwise.
pub fn find_by_request_key(store: &dyn RunStore, request_key: &str) -> Result<KeyMatches> {
    let records = match crate::key_index::lookup(store, request_key)? {
        Some(run_ids) => {
            let mut records = Vec::new();
            for run_id in run_ids {
                let key = run_key(&run_id);
                if let Some(value) = store.get(&key).map_err(Error::Store)? {
                    records.push((key, value));
                }
            }
            records
        }
        None => store.list(RUN_KEY_PREFIX).map_err(Error::Store)?,
    };
    let mut out = KeyMatches::default();
    for (key, value) in records {
        let run_id = key.strip_prefix(RUN_KEY_PREFIX).unwrap_or(&key).to_string();
        let other_key = value
            .get("request_key")
            .is_some_and(|written| written.as_str() != Some(request_key));
        match decode::<RunRecord>(&key, value, Some(RUN_FORMAT)) {
            Ok(run) if run.request_key.as_deref() == Some(request_key) => out.runs.push(run_id),
            Err(_) if !other_key => out.unreadable.push(run_id),
            _ => {}
        }
    }
    Ok(out)
}

/// 그 task 실행이 든 (실행 id, 자리 id).
pub fn slot_of(store: &dyn RunStore, task_run: &str) -> Result<Option<(String, String)>> {
    let owner: Option<TaskRunOwner> = get(store, &index_key(task_run), None)?;
    Ok(owner.map(|o| (o.run_id, o.slot_id)))
}

/// 이 task 를 고정한 실행의 id. 아직 열지 않은 하위 호출의 정의 안도 본다. 해석하지 못한 실행이 있으면
/// 가리키지 않는다고 할 수 없으므로 오류다.
pub fn runs_using_task(store: &dyn RunStore, task_id: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for (key, value) in store.list(RUN_KEY_PREFIX).map_err(Error::Store)? {
        let run: RunRecord = decode(&key, value, Some(RUN_FORMAT))?;
        if run
            .jobs
            .iter()
            .flat_map(|j| &j.slots)
            .any(|s| uses(&s.work, task_id))
        {
            out.push(run.run_id);
        }
    }
    Ok(out)
}

fn uses(work: &Work, task_id: &str) -> bool {
    match work {
        Work::Task(pinned) => pinned.task_id == task_id,
        Work::Call(call) => template_uses(&call.template, task_id),
        Work::Given(_) => false,
    }
}

fn template_uses(template: &Template, task_id: &str) -> bool {
    let slots = template.jobs.iter().flat_map(|j| &j.slots);
    slots.into_iter().any(|s| uses(&s.work, task_id))
}
