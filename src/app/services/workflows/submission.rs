//! 제출 — 정의를 검증하고, 쥐고 있는 풀 요소를 확보하고, 엔진에 실행을 만들게 한다. 파일과 엔진을 기다리므로
//! 별도 스레드에서만 부른다.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_agent::pool::HeldRef;
use tasty_memory::writer::MemoryAccess;
use tasty_task_runtime::task_runs::{Admission, HoldRefused};
use tasty_workflow::{
    DefinitionError, Error, Prepared, Refusal, SaveError, SlotState, TaskRuns, Template,
};
use tasty_workflow_runtime::view::WorkflowRun;
use tasty_workflow_runtime::{Submission, WorkflowService, read};

use super::{Undecided, Workflows, wait_engine};
use crate::adapters::ipc::handler::pipeline::deferred::CallerWatch;
use crate::adapters::workflow_task_runs::{CheckOnly, only_tries};
use crate::app::services::AppServices;

/// 받지 못한 실행을 닫고 지우기를 기다리는 시간.
const WITHDRAW_WAIT: Duration = Duration::from_secs(10);
/// 호스트가 끝날 때 접수를 정하던 실행을 거두는 시간. 호스트는 러너와 엔진의 끝을 5초까지 기다린다.
const STOPPING_WAIT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(50);

/// 저장한 task 하나를 실행하는 workflow 의 자리 id.
pub(crate) const SINGLE_SLOT: &str = "task";

pub(crate) enum Outcome<T = Started> {
    Started(T),
    /// 바로 받을 수 있을 때만 받는 실행을 지금은 받지 못한다. 실행은 남지 않는다.
    Busy(String),
    /// 저장에 실패했고 실행이 남았는지 읽지도 못했다. 요청 키로 찾으면 정해진다.
    Unknown(String),
}

pub(crate) struct Started {
    pub run_id: String,
    pub name: Option<String>,
    pub warnings: Vec<String>,
    pub jobs: Value,
}

/// 제출한 쪽.
#[derive(Clone, Default)]
pub(crate) struct Origin {
    pub request_key: Option<String>,
    pub surface: Option<u32>,
    pub caller: CallerWatch,
}

/// 바로 받을 수 있을 때만 받는 실행의 판정.
enum Verdict {
    Admitted,
    Busy(String),
    /// 아직 정해지지 않았다. 요청했으면 그 task 실행이다.
    Pending(Option<String>),
}

/// job 과 그 자리 id.
fn jobs(template: &Template) -> Value {
    let jobs = template.jobs.iter().map(|job| {
        let slots: Vec<&str> = job.slots.iter().map(|s| s.id.as_str()).collect();
        json!({"id": job.id, "slots": slots})
    });
    jobs.collect()
}

fn invalid(message: impl Into<String>, location: &str) -> Error {
    DefinitionError::new(message, location).into()
}

/// 검증만 한다. task 도 실행도 저장하지 않는다.
pub(crate) fn check(own: &Workflows, workflow: &Value, inputs: &Value) -> Result<Value, Error> {
    let tasks = CheckOnly::new(&own.tasks);
    let prepared = Prepared::read(workflow, inputs, &tasks)?;
    only_tries(prepared.template(), &|task| tasks.tries(task))?;
    let missing = prepared
        .unfilled()
        .map(|name| format!("input '{name}' has no value; a submission must give it"));
    let warnings: Vec<String> = prepared.warnings().iter().cloned().chain(missing).collect();
    let jobs = jobs(prepared.template());
    Ok(json!({"valid": true, "warnings": warnings, "jobs": jobs}))
}

#[derive(Clone)]
pub(crate) struct Submitter {
    own: Workflows,
    memory: MemoryAccess,
}

impl Submitter {
    pub(crate) fn new(core: &AppServices) -> Self {
        Self {
            own: core.workflows.clone(),
            memory: core.memory_access().clone(),
        }
    }

    pub(crate) fn submit(
        &self,
        workflow: &Value,
        inputs: &Value,
        origin: Origin,
    ) -> Result<Outcome, Error> {
        let prepared = Prepared::read(workflow, inputs, &self.own.tasks)?;
        let missing: Vec<&str> = prepared.unfilled().collect();
        if !missing.is_empty() {
            let message = format!("workflow inputs have no value: {}", missing.join(", "));
            return Err(invalid(message, "/inputs"));
        }
        let tries = only_tries(prepared.template(), &|task| self.own.tasks.tries(task))?;
        let started = Started {
            run_id: WorkflowService::new_run_id(),
            name: prepared.template().name.clone(),
            warnings: prepared.warnings().to_vec(),
            jobs: jobs(prepared.template()),
        };
        let run_id = started.run_id.clone();
        let held = prepared.held()?.into_iter();
        let held: Vec<HeldRef> = held.map(|(pool, id)| HeldRef { pool, id }).collect();
        // 정할 때까지 이 실행은 요청 키로 찾는 쪽에 아직 모르는 실행이다. 버려지면 정한 것이다.
        let undecided = (tries || !held.is_empty()).then(|| self.undecided(&run_id));
        // 그동안 이 실행의 변화는 네트워크로도 올라가지 않는다.
        let reporting = tries.then(|| {
            let key = origin.request_key.as_deref();
            self.own.reports.undecided(&run_id, key)
        });
        let not_taken = |removed| {
            if let Some(reporting) = reporting {
                reporting.refused(removed);
            }
        };
        if !held.is_empty()
            && let Err(refused) = self.own.tasks.desk().hold(&run_id, &held)
        {
            not_taken(true);
            return refused_hold(refused, tries);
        }
        let submission = Submission {
            run_id: run_id.clone(),
            prepared,
            request_key: origin.request_key,
            created_by_surface: origin.surface,
        };
        let submitted = wait_engine(|done| self.own.engine.submit(submission, done));
        let stored = match submitted {
            Ok(_) => Ok(true),
            // 저장 실패의 답은 기록이 남지 않았다는 뜻이 아니다. 읽어서 정한다.
            Err(Error::Store(why)) => match self.view(&run_id) {
                Ok(Some(_)) => Ok(true),
                Ok(None) => Err(Error::Store(why)),
                Err(_) => Ok(false),
            },
            Err(error) => Err(error),
        };
        // 실행이 남았을 수 있으면 요소를 그대로 둔다. 다시 켤 때 실행이 없으면 풀로 돌아간다.
        if stored.is_err() && !held.is_empty() {
            self.own.tasks.desk().undo_hold(&run_id);
        }
        if !stored? {
            return Ok(Outcome::Unknown(format!(
                "workflow run {run_id} may have been stored; look it up by its request key"
            )));
        }
        if tries && let Some(reason) = self.not_admitted(&run_id, &origin.caller) {
            not_taken(self.withdraw(&run_id));
            return Ok(Outcome::Busy(reason));
        }
        drop(undecided);
        // 정하는 동안 끝난 실행이 쓰지 않은 요소는 남아 있다.
        if !held.is_empty()
            && !self.own.may_be_open(&run_id)
            && let Err(error) = self.own.tasks.desk().end_hold(&run_id)
        {
            tracing::warn!(%run_id, %error, "held pool elements were not returned");
        }
        Ok(Outcome::Started(started))
    }

    fn undecided(&self, run_id: &str) -> Deciding {
        self.own.undecided.begin(run_id);
        Deciding(self.own.undecided.clone(), run_id.to_string())
    }

    pub(crate) fn view(&self, run_id: &str) -> Result<Option<WorkflowRun>, Error> {
        let id = run_id.to_string();
        self.memory
            .run_blocking(0, move |mem| read::run(&*mem, &id))
            .map_err(|e| Error::Store(e.to_string()))?
    }

    /// 자원을 받을 수 있는지 정해질 때까지 기다린다. 받지 못했으면 그 까닭이고, 받았으면 없다. 기다릴 수 없게
    /// 되면 아직 시작하지 않은 실행만 취소하고 그 까닭을 돌려준다. 시작하는 중이면 정해질 때까지 더 본다.
    fn not_admitted(&self, run_id: &str, caller: &CallerWatch) -> Option<String> {
        let mut stopping_until = None;
        loop {
            let task_run = match self.verdict(run_id) {
                Verdict::Admitted => return None,
                Verdict::Busy(reason) => return Some(reason),
                Verdict::Pending(task_run) => task_run,
            };
            let desk = self.own.tasks.desk();
            let stopping = self.own.stopping.load(Ordering::Acquire);
            let leaving = if stopping {
                Some("the host is shutting down")
            } else if caller.left() {
                Some("the caller left before the submission was decided")
            } else {
                None
            };
            match (leaving, task_run) {
                (Some(_), None) => self.cancel_open(run_id),
                (why, Some(task_run)) => {
                    let off = || "the runner of this host is off, so nothing can be admitted";
                    let why = why.or_else(|| (!desk.runner_on()).then(off));
                    if let Some(why) = why
                        && matches!(desk.cancel_unstarted(&task_run), Ok(true))
                    {
                        return Some(why.into());
                    }
                }
                (None, None) => {}
            }
            // 엔진이나 저장소가 답하지 않아도 호스트의 끝을 붙잡지 않는다. 실행은 저장된 채로 남는다.
            if stopping {
                let until = *stopping_until.get_or_insert_with(|| Instant::now() + STOPPING_WAIT);
                if Instant::now() >= until {
                    return None;
                }
            }
            tasty_utils::time::sleep(POLL);
        }
    }

    /// 자리가 하나인 실행의 지금 판정.
    fn verdict(&self, run_id: &str) -> Verdict {
        let slot = match self.view(run_id) {
            Ok(Some(view)) => view.jobs.into_iter().flat_map(|j| j.slots).next(),
            Ok(None) => return Verdict::Admitted,
            Err(_) => return Verdict::Pending(None),
        };
        let Some(slot) = slot else {
            return Verdict::Admitted;
        };
        let Some(task_run) = slot.task_run else {
            return match slot.state {
                SlotState::Cancelled => {
                    Verdict::Busy("the run was cancelled before it started".into())
                }
                state if state.is_terminal() => Verdict::Admitted,
                _ => Verdict::Pending(None),
            };
        };
        match self.own.tasks.desk().admission(&task_run) {
            Ok(Admission::Busy { reason }) => Verdict::Busy(reason),
            Ok(Admission::Admitted) => Verdict::Admitted,
            Ok(Admission::Pending) | Err(_) => Verdict::Pending(Some(task_run)),
        }
    }

    /// 시작하지 않고 끝난 실행을 닫고 지운다. 요소는 원래 쥐던 쪽으로 돌아간다. 지웠으면 참이다.
    fn withdraw(&self, run_id: &str) -> bool {
        self.own.tasks.desk().undo_hold(run_id);
        let stopping = self.own.stopping.load(Ordering::Acquire);
        let until = Instant::now()
            + if stopping {
                STOPPING_WAIT
            } else {
                WITHDRAW_WAIT
            };
        loop {
            match self.delete(run_id, false) {
                Ok(_) => return true,
                Err(Error::Refused {
                    reason: Refusal::RunOpen,
                    ..
                }) if Instant::now() < until => self.cancel_open(run_id),
                Err(Error::Definition(_)) if Instant::now() < until => {}
                Err(error) => {
                    tracing::warn!(%run_id, %error, "a run that was not admitted stays recorded");
                    return false;
                }
            }
            tasty_utils::time::sleep(POLL);
        }
    }

    fn cancel_open(&self, run_id: &str) {
        let Ok(Some(view)) = self.view(run_id) else {
            return;
        };
        let open = view.jobs.into_iter().flat_map(|j| j.slots);
        for slot in open.filter(|s| !s.state.is_terminal()) {
            let engine = &self.own.engine;
            let cancelled =
                wait_engine(|done| engine.cancel_slot(run_id.to_string(), slot.id.clone(), done));
            if let Err(error) = cancelled {
                tracing::debug!(%run_id, slot = %slot.id, %error, "a slot was not cancelled");
            }
        }
    }

    /// 끝난 실행과 하위 실행을 지운다. 프로세스나 요소의 정리가 남았으면 거절한다. 반환: 지운 실행 id.
    pub(crate) fn delete(&self, run_id: &str, dry_run: bool) -> Result<Vec<String>, Error> {
        let delete =
            |dry| wait_engine(|done| self.own.engine.delete_run(run_id.to_string(), dry, done));
        let found = delete(true)?;
        let mut task_runs = Vec::new();
        for id in &found {
            let view = self.view(id)?;
            let slots = view.into_iter().flat_map(|v| v.jobs).flat_map(|j| j.slots);
            task_runs.extend(slots.filter_map(|s| s.task_run));
        }
        let desk = self.own.tasks.desk();
        for task_run in &task_runs {
            if !desk.settled(task_run).map_err(|e| Error::Tasks(e.0))? {
                let why = format!(
                    "task run {task_run} of workflow run {run_id} is still being cleaned up; \
                     delete the run again later"
                );
                return Err(invalid(why, "/run_id"));
            }
        }
        if dry_run {
            return Ok(found);
        }
        let deleted = delete(false)?;
        for task_run in &task_runs {
            // 남은 기록은 오래되면 task 쪽이 지운다.
            if let Err(error) = desk.delete(task_run) {
                tracing::debug!(%task_run, %error, "the record of a task run stays");
            }
        }
        Ok(deleted)
    }

    /// 저장된 task 하나를 실행하는 정의. `task` 는 task id 이거나 내용이고, 내용이면 저장한다.
    pub(crate) fn single(&self, task: &Value) -> Result<Value, Error> {
        let tasks = &self.own.tasks;
        let (id, name) = match task {
            Value::String(id) => (id.clone(), None),
            content => {
                let id = tasks.save(content).map_err(|e| match e {
                    SaveError::Invalid { message, location } => {
                        invalid(message, &format!("/task{location}"))
                    }
                    SaveError::Unavailable(e) => e.into(),
                })?;
                (id, content.get("name").and_then(Value::as_str))
            }
        };
        let pinned = tasks
            .pin(&id)?
            .ok_or_else(|| invalid(format!("no task {id} is stored"), "/task"))?;
        let input = tasks.contract(&pinned)?.input;
        Ok(tasty_workflow::single(&id, &input, name)?)
    }

    /// 자리 하나짜리 실행의 task 실행 id 와 고정한 task.
    pub(crate) fn single_slot(&self, run_id: &str) -> Result<Value, Error> {
        let view = self.view(run_id)?;
        let slots = view.into_iter().flat_map(|v| v.jobs).flat_map(|j| j.slots);
        let slot = slots
            .into_iter()
            .find(|s| s.id == SINGLE_SLOT)
            .ok_or_else(|| Error::RunNotFound(run_id.to_string()))?;
        let tasty_workflow_runtime::view::SlotWork::Task(task) = slot.work else {
            return Err(Error::Unreadable(format!(
                "workflow run {run_id} runs no task"
            )));
        };
        Ok(json!({
            "run_id": run_id, "slot": SINGLE_SLOT, "task_run": slot.task_run,
            "task_id": task.task_id, "task_version": task.version,
        }))
    }
}

/// 접수를 정하는 중이라는 표지. 버려지면 내려간다.
struct Deciding(Undecided, String);

impl Drop for Deciding {
    fn drop(&mut self) {
        self.0.end(&self.1);
    }
}

fn refused_hold(refused: HoldRefused, tries: bool) -> Result<Outcome, Error> {
    let error = match refused {
        HoldRefused::NotHeld { pool, id } => invalid(
            format!("element '{id}' of pool '{pool}' is not held by a terminal"),
            "/inputs",
        ),
        HoldRefused::Unanswered(why) => Error::Tasks(why),
    };
    if tries {
        return Ok(Outcome::Busy(error.to_string()));
    }
    Err(error)
}
