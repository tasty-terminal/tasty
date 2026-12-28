//! 실행 기록 읽기. 모두 memory 요청의 본문 안에서 부른다. 엔진 스레드를 거치지 않는다.

use tasty_memory::MemoryStorage;
use tasty_workflow::{Error, FinishedRun, RunView};

use crate::service::RunChange;
use crate::store::Reading;
use crate::view::WorkflowRun;

type Result<T> = std::result::Result<T, Error>;

/// 읽은 실행과 읽지 못한 기록.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Listing {
    /// 만든 시각, 실행 id 순서.
    pub runs: Vec<WorkflowRun>,
    /// 해석하지 못한 실행의 id.
    pub unreadable: Vec<String>,
}

impl Listing {
    /// 요청 키로 찾은 실행과, 읽지 못한 기록이 있으면 그 오류. 오류가 있으면 읽은 실행이 그 키의 전부라고 할 수 없다.
    pub fn known(self) -> (Vec<WorkflowRun>, Option<Error>) {
        let unread = (!self.unreadable.is_empty()).then(|| may_hold_the_key(&self.unreadable));
        (self.runs, unread)
    }
}

/// task 실행이 들어 있는 자리.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotAddress {
    pub run_id: String,
    pub slot_id: String,
}

fn sorted(mut runs: Vec<RunView>) -> Vec<WorkflowRun> {
    runs.sort_by(|a, b| {
        let key = |v: &RunView| (v.run.created_at, v.run.run_id.clone());
        key(a).cmp(&key(b))
    });
    runs.iter().map(WorkflowRun::of).collect()
}

/// 이 호스트의 실행 전부. 하위 실행도 든다([`WorkflowRun::parent`]).
pub fn list(mem: &dyn MemoryStorage) -> Result<Listing> {
    let found = tasty_workflow::load_all(&Reading(mem))?;
    Ok(Listing {
        runs: sorted(found.runs),
        unreadable: found.unreadable,
    })
}

/// 실행 하나. 없으면 없다.
pub fn run(mem: &dyn MemoryStorage, run_id: &str) -> Result<Option<WorkflowRun>> {
    let found = RunView::load(&Reading(mem), run_id)?;
    Ok(found.as_ref().map(WorkflowRun::of))
}

/// 그 키의 실행 기록과 읽지 못한 실행의 id.
fn matches(mem: &dyn MemoryStorage, key: &str) -> Result<(Vec<RunView>, Vec<String>)> {
    let store = Reading(mem);
    let found = tasty_workflow::find_by_request_key(&store, key)?;
    let (mut runs, mut unreadable) = (Vec::new(), found.unreadable);
    for run_id in found.runs {
        match RunView::load(&store, &run_id) {
            Ok(view) => runs.extend(view),
            Err(Error::Unreadable(_)) => unreadable.push(run_id),
            Err(e) => return Err(e),
        }
    }
    Ok((runs, unreadable))
}

/// 그 요청 키로 만든 실행. 키를 읽지 못한 기록은 `unreadable` 에 든다.
pub fn by_request_key(mem: &dyn MemoryStorage, key: &str) -> Result<Listing> {
    let (runs, unreadable) = matches(mem, key)?;
    Ok(Listing {
        runs: sorted(runs),
        unreadable,
    })
}

/// 그 요청 키로 온 제출의 실행.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Made {
    /// 같은 요청이 이미 이 실행이 됐다.
    Run(String),
    /// 다른 요청이 그 키를 썼다. 그 실행의 id 다.
    Other(String),
    No,
}

/// 요청 키가 `key` 이고 요청의 해시가 `digest` 인 제출이 실행이 됐는가. 읽지 못한 기록이 있어 아니라고 할 수
/// 없으면 오류다.
pub fn made_from(mem: &dyn MemoryStorage, key: &str, digest: &str) -> Result<Made> {
    let (runs, unreadable) = matches(mem, key)?;
    let same = |v: &&RunView| v.run.request_digest.as_deref() == Some(digest);
    if let Some(view) = runs.iter().find(same) {
        return Ok(Made::Run(view.run.run_id.clone()));
    }
    if !unreadable.is_empty() {
        return Err(may_hold_the_key(&unreadable));
    }
    Ok(match runs.first() {
        Some(view) => Made::Other(view.run.run_id.clone()),
        None => Made::No,
    })
}

fn may_hold_the_key(unreadable: &[String]) -> Error {
    Error::Unreadable(format!(
        "workflow runs that cannot be read may hold the request key: {}",
        unreadable.join(", ")
    ))
}

/// 실행 하나를 [`crate::RunObserver`] 가 받는 모양으로 읽는다. 없으면 없다.
pub fn change(mem: &dyn MemoryStorage, run_id: &str) -> Result<Option<RunChange>> {
    let found = RunView::load(&Reading(mem), run_id)?;
    Ok(found.as_ref().map(RunChange::of))
}

/// 그 요청 키의 실행을 [`crate::RunObserver`] 가 받는 모양으로 읽는다. 켠 뒤 놓친 알림을 채우는 데 쓴다.
/// 같은 키의 실행이 여럿이면 마지막에 만든 것이다. 읽지 못한 기록이 있어 없다고 할 수 없으면 오류다.
pub fn change_by_request_key(mem: &dyn MemoryStorage, key: &str) -> Result<Option<RunChange>> {
    let (runs, unreadable) = matches(mem, key)?;
    let last = runs.iter().max_by_key(|v| v.run.created_at);
    match last {
        Some(view) => Ok(Some(RunChange::of(view))),
        None if unreadable.is_empty() => Ok(None),
        None => Err(may_hold_the_key(&unreadable)),
    }
}

/// 다른 머신으로 옮길 끝난 실행의 기록. 끝나지 않았으면 안쪽이 없다.
pub fn finished(mem: &dyn MemoryStorage, run_id: &str) -> Result<Option<Option<FinishedRun>>> {
    let found = RunView::load(&Reading(mem), run_id)?;
    Ok(found.as_ref().map(FinishedRun::of))
}

/// 그 task 실행이 든 자리. task 실행 id 를 받는 명령이 자리를 찾는 데 쓴다.
pub fn slot_of(mem: &dyn MemoryStorage, task_run: &str) -> Result<Option<SlotAddress>> {
    let found = tasty_workflow::slot_of(&Reading(mem), task_run)?;
    Ok(found.map(|(run_id, slot_id)| SlotAddress { run_id, slot_id }))
}

/// 이 task 를 고정한 실행의 id. task 정의를 지워도 되는지 보는 데 쓴다. 읽지 못한 실행이 있으면 오류다.
pub fn runs_using_task(mem: &dyn MemoryStorage, task_id: &str) -> Result<Vec<String>> {
    tasty_workflow::runs_using_task(&Reading(mem), task_id)
}
