//! workflow 엔진이 바라는 task 쪽([`tasty_workflow::TaskRuns`])을 task 실행 창구로 잇는다. 두 crate 는
//! 서로 모르고, 여기서 타입만 옮긴다.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use tasty_agent::TaskState;
use tasty_agent::pool::{HeldRef, TakeRequest, UnavailablePolicy, removed_gate_reason};
use tasty_agent::task::contract::TaskFailure;
use tasty_agent::task::placed::{self, Placement};
use tasty_agent::task::record_limit::MAX_RECORD_BEFORE_RESULT_BYTES;
use tasty_agent::task::task_run::{self, ElementOrigin, RunDefinition, check_definition};
use tasty_agent::task_def::{self, TaskDefError, files};
use tasty_contract::types::TypeDefs;
use tasty_task_runtime::task_runs::{self, TaskRunDesk, Unanswered};
use tasty_task_runtime::{RunWatcher, TaskService};
use tasty_workflow::{BundleRequest, Place, Prepared, RunState, Template, Work};
use tasty_workflow::{DefinitionError, Error, Failure};
use tasty_workflow::{
    ElementFrom, PinnedTask, Refused, RunRequest, SaveError, SlotReport, TaskContract,
    TaskRunReport, TaskRunState, TaskRuns, Unavailable,
};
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

    /// 저장된 판의 내용.
    pub fn content(&self, task: &PinnedTask) -> Result<Value, Unavailable> {
        self.desk
            .content(&task.task_id, &task.version)
            .map_err(unavailable)?
            .map_err(|why| Unavailable(why.message))
    }

    /// 저장된 판이 바로 받을 수 있을 때만 받기로 한 task(`metadata.workflow_admission: "try"`)인가.
    pub fn tries(&self, task: &PinnedTask) -> bool {
        files::find(&self.definitions, &task.task_id, Some(&task.version))
            .and_then(|stored| files::read(&stored))
            .is_ok_and(|content| placed::wants_immediate_admission(&content["metadata"]))
    }
}

/// 바로 받을 수 있을 때만 받는 task 의 자리. 그런 자리는 실행을 만들자마자 열리는 자리가 그것 하나일 때만 받는다.
/// 함께 열리는 자리가 있거나 나중에 열리면, 자원을 받지 못했다고 답할 때 다른 자리의 명령이 이미 돌았을 수 있다.
/// 하위 workflow 의 자리도 그렇다.
pub fn only_tries(
    prepared: &Prepared,
    tries: &dyn Fn(&PinnedTask) -> bool,
) -> Result<Option<String>, DefinitionError> {
    fn any(template: &Template, tries: &dyn Fn(&PinnedTask) -> bool) -> bool {
        let mut slots = template.jobs.iter().flat_map(|j| &j.slots);
        slots.any(|slot| wants(&slot.work, tries))
    }
    fn wants(work: &Work, tries: &dyn Fn(&PinnedTask) -> bool) -> bool {
        match work {
            Work::Task(task) => tries(task),
            Work::Call(call) => any(&call.template, tries),
            Work::Given(_) => false,
        }
    }
    let opening = prepared.opening();
    let mut found = None;
    for (i, job) in prepared.template().jobs.iter().enumerate() {
        for (j, slot) in job.slots.iter().enumerate() {
            if !wants(&slot.work, tries) {
                continue;
            }
            if matches!(slot.work, Work::Task(_)) && opening == [slot.id.as_str()] {
                found = Some(slot.id.clone());
                continue;
            }
            return Err(DefinitionError::new(
                "a task with metadata.workflow_admission \"try\" must be the only slot that opens \
                 when the workflow is submitted",
                format!("/jobs/{i}/graph/tasks/{j}"),
            ));
        }
    }
    Ok(found)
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
            here: true,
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

/// 끝났거나 나아간 task 실행을 엔진에 알린다.
pub struct ToEngine(pub WorkflowService);

impl RunWatcher for ToEngine {
    fn finished(&self, task_run: &str, done: Box<dyn FnOnce(bool) + Send>) {
        self.0.task_run_finished(task_run.to_string(), done);
    }

    fn progressed(&self, task_run: &str) {
        self.0.task_run_progressed(task_run.to_string());
    }
}

/// 정의를 검증만 한다. 직접 적은 task 를 저장하지 않고 들고 있다.
pub struct CheckOnly<'a> {
    stored: &'a EngineTasks,
    written: RefCell<BTreeMap<String, Arc<Written>>>,
}

/// 정의에 직접 적은 task.
struct Written {
    content: Value,
    read: RunDefinition,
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
            Some(task) => placed::wants_immediate_admission(&task.read.metadata),
            None => self.stored.tries(task),
        }
    }

    /// [`EngineTasks::content`] 와 같다.
    pub fn content(&self, task: &PinnedTask) -> Result<Value, Unavailable> {
        match self.written(&task.task_id) {
            Some(written) => Ok(written.content.clone()),
            None => self.stored.content(task),
        }
    }

    fn written(&self, task_id: &str) -> Option<Arc<Written>> {
        self.written.borrow().get(task_id).cloned()
    }
}

/// 검증은 실행을 묻거나 시작하지 않는다.
fn checking<T>() -> Result<T, Unavailable> {
    Err(Unavailable("a check does not run tasks".into()))
}

impl TaskRuns for CheckOnly<'_> {
    fn save(&self, content: &Value) -> Result<String, SaveError> {
        let written = Written {
            read: checked(content)?,
            content: content.clone(),
        };
        let id = task_def::content_id(content);
        let mut kept = self.written.borrow_mut();
        kept.insert(id.clone(), Arc::new(written));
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
        let Some(written) = self.written(&task.task_id) else {
            return self.stored.contract(task);
        };
        let read = &written.read;
        Ok(TaskContract {
            types: TypeDefs::default(),
            input: read.contract.input_schema(),
            output: read.contract.output_schema(&read.command),
            session: read.session(),
        })
    }

    fn placeable(&self, task: &PinnedTask) -> Result<Result<Place, Refused>, Unavailable> {
        match self.written(&task.task_id) {
            Some(written) => Ok(placeable(&written.content)),
            None => self.stored.placeable(task),
        }
    }

    fn request(&self, _: &RunRequest) -> Result<String, Unavailable> {
        checking()
    }
    fn entrust(&self, _: &BundleRequest) -> Result<String, Unavailable> {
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
    fn processes_ended(&self, _: &str) -> Result<bool, Unavailable> {
        checking()
    }
    fn cancel(&self, _: &str) -> Result<(), Unavailable> {
        checking()
    }
    fn fill(&self, _: &str, _: &Value) -> Result<(), Unavailable> {
        checking()
    }
    fn withdraw(&self, _: &str) -> Result<bool, Unavailable> {
        checking()
    }
    fn cancel_slot(&self, _: &str, _: &str) -> Result<(), Unavailable> {
        checking()
    }
    fn retry(&self, _: &str) -> Result<(), Unavailable> {
        checking()
    }
    fn release(&self, _: &str, _: &str) -> Result<(), Unavailable> {
        checking()
    }
}

/// 정의에 직접 적은 내용을 읽는다. 어느 머신에서 어떤 입력으로 요청해도 실행할 수 없는 내용이면 그 자리와 함께
/// 거절한다. 어느 머신에서 돌지 아직 모르므로 설치 상태는 보지 않는다([`check_installed`]).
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
    let id = task_def::content_id(content);
    check_definition(&id, &read, MAX_RECORD_BEFORE_RESULT_BYTES).map_err(invalid)?;
    Ok(read)
}

/// 이 머신에서 돌릴 정의의 task 가 쓰는 것이 이 머신에 있는지 본다. 다른 머신에 맡길 task 는 맡은 머신이 본다.
pub fn check_installed(
    template: &Template,
    content: &dyn Fn(&PinnedTask) -> Result<Value, Unavailable>,
) -> Result<(), Error> {
    check_tasks(template, "", &|_, task| {
        let read = RunDefinition::read(&content(task)?);
        Ok(read.and_then(|read| read.check_installed()))
    })
}

/// 머신을 골라 맡길 정의의 task 가 맡기는 모양으로도 실행 기록 하나에 드는지 본다. 한 머신에 함께 맡길 task 들은
/// 모두를 실은 모양으로만 본다. 앞 task 의 세션을 이어받는 task 처럼 혼자서는 맡길 수 없는 것이 있다.
pub fn check_placed(
    prepared: &Prepared,
    tasks: &dyn TaskRuns,
    content: &dyn Fn(&PinnedTask) -> Result<Value, Unavailable>,
) -> Result<(), Error> {
    let limit = MAX_RECORD_BEFORE_RESULT_BYTES;
    let together = prepared.planned(tasks)?;
    let inside: BTreeSet<&str> = together
        .iter()
        .flat_map(|planned| &planned.locations)
        .map(String::as_str)
        .collect();
    check_tasks(prepared.template(), "", &|at, task| {
        if inside.contains(at) {
            return Ok(Ok(()));
        }
        let content = content(task)?;
        Ok(task_run::check_placed(&task.task_id, &content, limit))
    })?;
    for planned in &together {
        let request = &planned.request;
        let mut together = BTreeMap::new();
        for (slot, asked) in &request.tasks {
            let task = placed::BundleTask {
                content: content(&asked.task)?,
                values: asked.values.clone(),
                pools: asked.pools.clone(),
                sessions: asked.sessions.clone(),
                opens: asked.opens,
                ended: asked.ended,
            };
            together.insert(slot.clone(), task);
        }
        task_run::check_bundle(&request.definition, &together, limit).map_err(|why| {
            let slots: Vec<&str> = together.keys().map(String::as_str).collect();
            let message = format!(
                "tasks {} run on one machine and are placed together: {}",
                slots.join(", "),
                why.message
            );
            let first = planned.locations.first().cloned();
            DefinitionError::new(message, first.unwrap_or_default())
        })?;
    }
    Ok(())
}

/// task 하나의 판정. 거절이면 그 까닭과 task 안의 위치다.
type Judged = Result<(), TaskFailure>;

/// task 마다 `check` 를 보고 처음 거절된 것을 정의 안의 위치와 함께 준다. 하위 workflow 의 task 도 본다. `check` 는
/// 자리의 위치도 받는다. `base` 는 `template` 의 위치다.
fn check_tasks(
    template: &Template,
    base: &str,
    check: &dyn Fn(&str, &PinnedTask) -> Result<Judged, Unavailable>,
) -> Result<(), Error> {
    for (i, job) in template.jobs.iter().enumerate() {
        for (j, slot) in job.slots.iter().enumerate() {
            let at = format!("{base}/jobs/{i}/graph/tasks/{j}");
            match &slot.work {
                Work::Task(task) => {
                    check(&at, task)?.map_err(|why| {
                        let message = format!("task {}: {}", slot.id, why.message);
                        let location = why.location.unwrap_or_default();
                        DefinitionError::new(message, format!("{at}/task{location}"))
                    })?;
                }
                Work::Call(call) => {
                    check_tasks(&call.template, &format!("{at}/call/definition"), check)?;
                }
                Work::Given(_) => {}
            }
        }
    }
    Ok(())
}

fn placeable(content: &Value) -> Result<Place, Refused> {
    match placed::placeable(content) {
        Ok(Placement::Here) => Ok(Place::Here),
        Ok(Placement::Away { session }) => Ok(Place::Away { session }),
        Err(why) => Err(Refused {
            message: why.message,
            location: why.location.unwrap_or_default(),
        }),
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

/// 맡은 머신이 올린 자리마다의 상태.
fn slots(found: BTreeMap<String, Value>) -> Result<BTreeMap<String, SlotReport>, Unavailable> {
    let read = found.into_iter().map(|(slot, value)| {
        let report = serde_json::from_value(value)
            .map_err(|e| Unavailable(format!("the reported state of task {slot}: {e}")))?;
        Ok((slot, report))
    });
    read.collect()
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

    fn placeable(&self, task: &PinnedTask) -> Result<Result<Place, Refused>, Unavailable> {
        self.content(task).map(|content| placeable(&content))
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
                here: request.here,
            })
            .map_err(unavailable)
    }

    fn entrust(&self, request: &BundleRequest) -> Result<String, Unavailable> {
        let tasks = request.tasks.iter().map(|(slot, asked)| {
            let task = task_runs::BundleTask {
                task_id: asked.task.task_id.clone(),
                version: asked.task.version.clone(),
                values: asked.values.clone(),
                pools: asked.pools.clone(),
                sessions: asked.sessions.clone(),
                opens: asked.opens,
                ended: asked.ended,
            };
            (slot.clone(), task)
        });
        let elements = request.elements.iter();
        self.desk
            .entrust(task_runs::BundleRequest {
                key: request.key.clone(),
                definition: request.definition.clone(),
                tasks: tasks.collect(),
                inputs: request.inputs.clone(),
                elements: elements
                    .map(|(name, from)| (name.clone(), origin(from)))
                    .collect(),
                again: request.again,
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
            exit_code,
            output: found.output,
            session: found.session,
            error: found.error.map(|why| failure(why, exit_code)),
            slots: slots(found.slots)?,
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

    fn processes_ended(&self, task_run: &str) -> Result<bool, Unavailable> {
        self.desk.processes_ended(task_run).map_err(unavailable)
    }

    fn cancel(&self, task_run: &str) -> Result<(), Unavailable> {
        self.desk.cancel(task_run).map_err(unavailable)
    }

    fn fill(&self, task_run: &str, inputs: &Value) -> Result<(), Unavailable> {
        self.desk.fill(task_run, inputs).map_err(unavailable)
    }

    fn withdraw(&self, task_run: &str) -> Result<bool, Unavailable> {
        self.desk.cancel_unplaced(task_run).map_err(unavailable)
    }

    fn cancel_slot(&self, task_run: &str, slot: &str) -> Result<(), Unavailable> {
        self.desk.cancel_slot(task_run, slot).map_err(unavailable)
    }

    fn retry(&self, task_run: &str) -> Result<(), Unavailable> {
        self.desk.retry(task_run).map_err(unavailable)
    }

    fn release(&self, task_run: &str, field: &str) -> Result<(), Unavailable> {
        self.desk.release(task_run, field).map_err(unavailable)
    }
}
