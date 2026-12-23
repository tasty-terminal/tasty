//! workflow 엔진이 바라는 task 쪽([`tasty_workflow::TaskRuns`])을 task 실행 창구로 잇는다. 두 crate 는
//! 서로 모르고, 여기서 타입만 옮긴다.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use tasty_agent::TaskState;
use tasty_agent::pool::{HeldRef, TakeRequest, UnavailablePolicy, removed_gate_reason};
use tasty_agent::task::contract::TaskFailure;
use tasty_agent::task::placed;
use tasty_agent::task::record_limit::MAX_RECORD_BEFORE_RESULT_BYTES;
use tasty_agent::task::task_run::{ElementOrigin, RunDefinition, RunOrigin, new_run};
use tasty_agent::task_def::{self, TaskDefError, files};
use tasty_contract::types::TypeDefs;
use tasty_task_runtime::task_runs::{self, TaskRunDesk, Unanswered};
use tasty_task_runtime::{RunWatcher, TaskService};
use tasty_workflow::{DefinitionError, Failure};
use tasty_workflow::{
    ElementFrom, PinnedTask, RunRequest, SaveError, TaskContract, TaskRunReport, TaskRunState,
    TaskRuns, Unavailable,
};
use tasty_workflow::{RunState, Template, Work};
use tasty_workflow_runtime::{RunChange, RunObserver, WorkflowService};

use crate::app::services::workflows::Undecided;

/// 창구의 함수는 파일과 저장소를 기다린다. 메인 루프에서 부르지 않는다.
#[derive(Clone)]
pub struct EngineTasks {
    desk: TaskRunDesk,
    tasks: TaskService,
    /// task 정의가 저장된 폴더.
    definitions: PathBuf,
}

impl EngineTasks {
    pub fn new(tasks: TaskService, definitions: PathBuf) -> Self {
        Self {
            desk: TaskRunDesk::new(tasks.clone(), definitions.clone()),
            tasks,
            definitions,
        }
    }

    pub fn desk(&self) -> &TaskRunDesk {
        &self.desk
    }

    /// 저장된 판이 바로 받을 수 있을 때만 받기로 한 task(`metadata.workflow_admission: "try"`)인가.
    pub fn tries(&self, task: &PinnedTask) -> bool {
        files::find(&self.definitions, &task.task_id, Some(&task.version))
            .and_then(|stored| files::read(&stored))
            .is_ok_and(|content| placed::wants_immediate_admission(&content["metadata"]))
    }
}

/// 바로 받을 수 있을 때만 받는 실행인가. 그런 task 는 자리가 하나인 workflow 에서만 받는다. 자리가 더 있으면 한
/// 자리의 자원을 받지 못했다고 답할 때 다른 자리의 명령이 이미 돌았을 수 있다. 하위 workflow 의 자리도 센다.
pub fn only_tries(
    template: &Template,
    tries: &dyn Fn(&PinnedTask) -> bool,
) -> Result<bool, DefinitionError> {
    fn any(template: &Template, tries: &dyn Fn(&PinnedTask) -> bool) -> bool {
        let mut slots = template.jobs.iter().flat_map(|j| &j.slots);
        slots.any(|slot| wants(&slot.work, tries))
    }
    fn wants(work: &Work, tries: &dyn Fn(&PinnedTask) -> bool) -> bool {
        match work {
            Work::Task(task) => tries(task),
            Work::Call(call) => any(&call.template, tries),
        }
    }
    let alone = match template.jobs.as_slice() {
        [job] => matches!(job.slots.as_slice(), [slot] if matches!(slot.work, Work::Task(_))),
        _ => false,
    };
    for (i, job) in template.jobs.iter().enumerate() {
        for (j, slot) in job.slots.iter().enumerate() {
            if !wants(&slot.work, tries) {
                continue;
            }
            if alone {
                return Ok(true);
            }
            return Err(DefinitionError::new(
                "a task with metadata.workflow_admission \"try\" must be the only slot of the \
                 submitted workflow",
                format!("/jobs/{i}/graph/tasks/{j}"),
            ));
        }
    }
    Ok(false)
}

#[cfg(test)]
impl EngineTasks {
    /// 입력이 없는 task 하나를 workflow 없이 요청하고 그 실행 id 를 돌려준다.
    pub(crate) fn requested_for_test(&self, content: &Value) -> String {
        let task_id = self.save(content).expect("a stored task");
        let task = self.pin(&task_id).expect("pin").expect("a version");
        let request = RunRequest {
            key: WorkflowService::new_run_id(),
            task,
            input: Value::Null,
            elements: BTreeMap::new(),
            keep: Vec::new(),
        };
        self.request(&request).expect("a task run")
    }
}

/// 끝난 실행이 쓰지 않은 채 확보해 둔 요소를 풀에 돌려준다.
pub struct EndHolds {
    pub desk: TaskRunDesk,
    pub undecided: Undecided,
}

impl RunObserver for EndHolds {
    fn changed(&self, change: RunChange) {
        // 접수를 정하지 않은 실행의 요소는 제출하는 쪽이 돌려준다.
        if change.state != RunState::Finished || self.undecided.contains(&change.run_id) {
            return;
        }
        // 돌려주지 못하면 다음에 켤 때 돌려준다.
        if let Err(error) = self.desk.end_hold(&change.run_id) {
            tracing::warn!(run = %change.run_id, %error, "held pool elements were not returned");
        }
    }
}

/// 끝난 task 실행을 엔진에 알린다.
pub struct ToEngine(pub WorkflowService);

impl RunWatcher for ToEngine {
    fn finished(&self, task_run: &str, done: Box<dyn FnOnce(bool) + Send>) {
        self.0.task_run_finished(task_run.to_string(), done);
    }
}

/// 정의를 검증만 한다. 직접 적은 task 를 저장하지 않고 들고 있다.
pub struct CheckOnly<'a> {
    stored: &'a EngineTasks,
    written: RefCell<BTreeMap<String, Arc<RunDefinition>>>,
}

impl<'a> CheckOnly<'a> {
    pub fn new(stored: &'a EngineTasks) -> Self {
        Self {
            stored,
            written: RefCell::default(),
        }
    }

    /// [`EngineTasks::tries`] 와 같다. 직접 적은 task 는 들고 있는 내용에서 본다.
    pub fn tries(&self, task: &PinnedTask) -> bool {
        match self.written(&task.task_id) {
            Some(read) => placed::wants_immediate_admission(&read.metadata),
            None => self.stored.tries(task),
        }
    }

    fn written(&self, task_id: &str) -> Option<Arc<RunDefinition>> {
        self.written.borrow().get(task_id).cloned()
    }
}

/// 검증은 실행을 묻거나 시작하지 않는다.
fn checking<T>() -> Result<T, Unavailable> {
    Err(Unavailable("a check does not run tasks".into()))
}

impl TaskRuns for CheckOnly<'_> {
    fn save(&self, content: &Value) -> Result<String, SaveError> {
        let read = checked(content)?;
        let id = task_def::content_id(content);
        self.written.borrow_mut().insert(id.clone(), Arc::new(read));
        Ok(id)
    }

    fn pin(&self, task_id: &str) -> Result<Option<PinnedTask>, Unavailable> {
        if self.written(task_id).is_none() {
            return self.stored.pin(task_id);
        }
        // 내용에서 만든 id 라 판을 따로 볼 것이 없다.
        Ok(Some(PinnedTask {
            task_id: task_id.to_string(),
            version: String::new(),
        }))
    }

    fn contract(&self, task: &PinnedTask) -> Result<TaskContract, Unavailable> {
        let Some(read) = self.written(&task.task_id) else {
            return self.stored.contract(task);
        };
        Ok(TaskContract {
            types: TypeDefs::default(),
            input: read.contract.input_schema(),
            output: read.contract.output_schema(&read.command),
            session: read.session(),
        })
    }

    fn request(&self, _: &RunRequest) -> Result<String, Unavailable> {
        checking()
    }
    fn find(&self, _: &str) -> Result<Option<String>, Unavailable> {
        checking()
    }
    fn status(&self, _: &str) -> Result<TaskRunReport, Unavailable> {
        checking()
    }
    fn exists(&self, _: &str) -> Result<bool, Unavailable> {
        checking()
    }
    fn cancel(&self, _: &str) -> Result<(), Unavailable> {
        checking()
    }
    fn retry(&self, _: &str) -> Result<(), Unavailable> {
        checking()
    }
    fn release(&self, _: &str, _: &str) -> Result<(), Unavailable> {
        checking()
    }
}

/// 정의에 직접 적은 내용을 읽는다. 어떤 입력으로 요청해도 실행할 수 없는 내용이면 그 자리와 함께 거절한다.
fn checked(content: &Value) -> Result<RunDefinition, SaveError> {
    task_def::check(content).map_err(save_error)?;
    let read = RunDefinition::read(content).map_err(invalid)?;
    let metadata = |message: String| SaveError::Invalid {
        message,
        location: "/metadata".into(),
    };
    if let Some(why) = removed_gate_reason(&read.metadata) {
        return Err(metadata(why));
    }
    UnavailablePolicy::from_metadata(&read.metadata).map_err(metadata)?;
    let mut origin = RunOrigin {
        key: String::new(),
        task_id: task_def::content_id(content),
        version: String::new(),
        input: Value::Null,
        elements: BTreeMap::new(),
        keep: Vec::new(),
        refused: None,
        retried: false,
    };
    // 다른 머신에 맡기는 내용은 맡기는 실행으로 바꿔 본다. 원래 명령은 맡은 머신이 검사한다.
    let runs_here = match placed::rewrite(content, &mut origin).map_err(invalid)? {
        Some(placed) => RunDefinition::read(&placed).map_err(invalid)?,
        None => read.clone(),
    };
    let limit = MAX_RECORD_BEFORE_RESULT_BYTES;
    match new_run(0, origin, Ok(runs_here), 0, limit).run.refused {
        Some(why) => Err(invalid(why)),
        None => Ok(read),
    }
}

fn invalid(why: TaskFailure) -> SaveError {
    SaveError::Invalid {
        message: why.message,
        location: why.location.unwrap_or_default(),
    }
}

fn save_error(e: TaskDefError) -> SaveError {
    match e {
        TaskDefError::Invalid { reason, location } => SaveError::Invalid {
            message: reason.to_string(),
            location,
        },
        other => SaveError::Unavailable(Unavailable(other.to_string())),
    }
}

fn unavailable(why: Unanswered) -> Unavailable {
    Unavailable(why.0)
}

fn origin(from: &ElementFrom) -> ElementOrigin {
    match from.clone() {
        ElementFrom::Take { pool, input } => ElementOrigin::Take(TakeRequest { take: pool, input }),
        ElementFrom::Held { pool, id } => ElementOrigin::Held(HeldRef { pool, id }),
        ElementFrom::Handover { task_run, field } => ElementOrigin::Handover { task_run, field },
    }
}

/// serde 로 쓰는 이름 하나.
fn name(value: impl serde::Serialize) -> Option<Value> {
    serde_json::to_value(value).ok().filter(|v| !v.is_null())
}

fn failure(why: TaskFailure, exit_code: Option<i32>) -> Failure {
    let stage = match name(why.stage) {
        Some(Value::String(stage)) => stage,
        _ => "execution".into(),
    };
    Failure {
        location: why.location,
        code: name(why.code),
        exit_code,
        ..Failure::new(stage, why.message)
    }
}

/// 실행 기록은 `ready` 에서 시작하고 다른 task 를 기다리지 않는다.
fn state(state: &TaskState) -> TaskRunState {
    match state {
        TaskState::Ready => TaskRunState::Ready,
        TaskState::Running => TaskRunState::Running,
        TaskState::Unknown { .. } => TaskRunState::Unknown,
        TaskState::Succeeded => TaskRunState::Succeeded,
        TaskState::Failed { .. } => TaskRunState::Failed,
        TaskState::Cancelled => TaskRunState::Cancelled,
    }
}

impl TaskRuns for EngineTasks {
    fn save(&self, content: &Value) -> Result<String, SaveError> {
        checked(content)?;
        self.desk.save(content).map_err(save_error)
    }

    fn pin(&self, task_id: &str) -> Result<Option<PinnedTask>, Unavailable> {
        let version = self.desk.current_version(task_id).map_err(unavailable)?;
        Ok(version.map(|version| PinnedTask {
            task_id: task_id.to_string(),
            version,
        }))
    }

    fn contract(&self, task: &PinnedTask) -> Result<TaskContract, Unavailable> {
        let found = self
            .desk
            .types(&task.task_id, &task.version)
            .map_err(unavailable)?;
        Ok(TaskContract {
            // 저장된 정의는 이름 있는 타입을 풀어 적은 것이다.
            types: TypeDefs::default(),
            input: found.input,
            output: found.output,
            session: found.session,
        })
    }

    fn request(&self, request: &RunRequest) -> Result<String, Unavailable> {
        let elements = &request.elements;
        self.desk
            .request(task_runs::RunRequest {
                key: request.key.clone(),
                task_id: request.task.task_id.clone(),
                version: request.task.version.clone(),
                input: request.input.clone(),
                elements: elements
                    .iter()
                    .map(|(field, from)| (field.clone(), origin(from)))
                    .collect(),
                keep: request.keep.clone(),
            })
            .map_err(unavailable)
    }

    fn find(&self, key: &str) -> Result<Option<String>, Unavailable> {
        self.desk.find(key).map_err(unavailable)
    }

    fn status(&self, task_run: &str) -> Result<TaskRunReport, Unavailable> {
        let found = self.desk.status(task_run).map_err(unavailable)?;
        let exit_code = found.exit_code;
        Ok(TaskRunReport {
            state: state(&found.state),
            attempt_id: found.attempt_id,
            output: found.output,
            session: found.session,
            error: found.error.map(|why| failure(why, exit_code)),
        })
    }

    fn exists(&self, task_run: &str) -> Result<bool, Unavailable> {
        let (id, scope) = (task_run.to_string(), self.tasks.host_scope());
        let found = self
            .tasks
            .transact(move |tx| tx.task_get_with_revision(&scope, &id));
        found
            .map(|run| run.is_some())
            .map_err(|e| Unavailable(e.to_string()))
    }

    fn cancel(&self, task_run: &str) -> Result<(), Unavailable> {
        self.desk.cancel(task_run).map_err(unavailable)
    }

    fn retry(&self, task_run: &str) -> Result<(), Unavailable> {
        self.desk.retry(task_run).map_err(unavailable)
    }

    fn release(&self, task_run: &str, field: &str) -> Result<(), Unavailable> {
        self.desk.release(task_run, field).map_err(unavailable)
    }
}
