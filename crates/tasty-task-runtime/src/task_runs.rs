//! 저장된 task 정의를 입력 값과 함께 실행해 달라는 요청을 받는 창구.
//!
//! 요청은 뜻 없는 키를 함께 낸다. 같은 키의 요청은 실행 하나라서, 답을 잃은 쪽이 다시 물어도 두 번 돌지
//! 않는다. 누가 왜 요청했는지는 받지 않고 적지 않는다.
//!
//! 오류([`Unanswered`])는 지금 답하지 못한다는 뜻뿐이다. 정의가 없거나 틀려서 실행할 수 없으면 실행을
//! 만들고 그 까닭으로 실패시킨다. 함수는 파일과 저장소를 기다리므로 메인 루프가 아닌 스레드에서 부른다.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tasty_agent::pool::HeldRef;
use tasty_agent::task::agent::{closes_session, session_value};
use tasty_agent::task::contract::{FailureCode, FailureStage, TaskContract, TaskFailure};
use tasty_agent::task::placed;
use tasty_agent::task::task_run::{ElementOrigin, RunDefinition, RunOrigin, new_run};
use tasty_agent::task::types::TypeSchema;
use tasty_agent::task_def::{TaskDefError, files};
use tasty_agent::{AgentError, Task, TaskCommand, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage};

use crate::pool::{MovedAll, NotReleased, Owner, PoolManager};
use crate::{TaskScope, TaskService};

/// 지금 답하지 못한다. 같은 물음을 다시 해도 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unanswered(pub String);

impl std::fmt::Display for Unanswered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<AgentError> for Unanswered {
    fn from(e: AgentError) -> Self {
        Self(e.to_string())
    }
}

/// 실행 요청.
#[derive(Debug, Clone, PartialEq)]
pub struct RunRequest {
    pub key: String,
    pub task_id: String,
    pub version: String,
    /// 요소 타입 필드를 뺀 입력.
    pub input: Value,
    pub elements: BTreeMap<String, ElementOrigin>,
    /// 성공해도 풀에 돌려주지 않을 요소 필드.
    pub keep: Vec<String>,
    /// 이 머신에서 돌린다. 아니면 머신을 골라 맡길 수 있다.
    pub here: bool,
}

/// 정의의 입력·출력 타입.
#[derive(Debug, Clone, PartialEq)]
pub struct DefinitionTypes {
    pub input: TypeSchema,
    pub output: TypeSchema,
    pub session: Option<TypeSchema>,
}

/// 실행의 지금 상태와 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct RunStatus {
    pub state: TaskState,
    pub attempt_id: Option<String>,
    /// 확정된 출력. unit 출력은 `Some(null)` 이고 int64 는 JSON 숫자다.
    pub output: Option<Value>,
    pub session: Option<Value>,
    pub error: Option<TaskFailure>,
    pub exit_code: Option<i32>,
}

/// 풀 요소를 실행에 앞서 확보하지 못한 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HoldRefused {
    /// 터미널이 쥔 요소가 아니다(없거나, 비었거나, 다른 쪽이 쥐었다).
    NotHeld { pool: String, id: String },
    /// 지금 답하지 못한다.
    Unanswered(String),
}

/// 바로 받을 수 있을 때만 받기로 한 실행(`metadata.workflow_admission: "try"`)의 접수 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// 러너가 아직 판정하지 않았다.
    Pending,
    /// 자원을 받았거나 이미 끝났다. 그런 표지가 없는 실행도 이것이다.
    Admitted,
    /// 자원이 없어 시작하지 않고 실패로 끝냈다.
    Busy { reason: String },
}

/// 요청 창구.
#[derive(Clone)]
pub struct TaskRunDesk {
    tasks: TaskService,
    scope: TaskScope,
    definitions: PathBuf,
}

fn now_ms() -> u64 {
    tasty_utils::time::unix_millis(tasty_utils::time::now_system()).unwrap_or(0) as u64
}

/// 정의의 폴더를 읽을 수 있는가. 없는 폴더는 정의가 없는 것이고, 읽지 못한 것은 답하지 못하는 것이다.
fn readable(folder: &Path) -> Result<(), Unanswered> {
    match std::fs::read_dir(folder) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Unanswered(format!("{}: {e}", folder.display()))),
    }
}

fn refused(message: impl Into<String>, location: &str) -> TaskFailure {
    TaskFailure {
        location: Some(location.to_string()),
        ..TaskFailure::new(FailureStage::Input, message)
    }
}

/// 이 머신의 러너가 돌릴 내용. `here` 가 아니면 `run` 과 `agent` 는 배치를 맡기는 실행으로 바꾼다.
fn runnable(
    content: &Value,
    origin: &mut RunOrigin,
    here: bool,
) -> Result<RunDefinition, TaskFailure> {
    let definition = RunDefinition::read(content)?;
    crate::runner_host::check_pool_requests(&definition.metadata)
        .map_err(|why| refused(why, "/metadata"))?;
    match placed::rewrite(content, origin, here)? {
        Some(placed) => RunDefinition::read_runnable(&placed),
        None => Ok(definition),
    }
}

impl TaskRunDesk {
    /// `definitions` 는 task 정의가 저장된 폴더다.
    pub fn new(tasks: TaskService, definitions: PathBuf) -> Self {
        let scope = tasks.host_scope();
        Self {
            tasks,
            scope,
            definitions,
        }
    }

    /// 내용을 저장하고 그 task id 를 돌려준다. 같은 내용이면 같은 id 다.
    pub fn save(&self, content: &Value) -> Result<String, TaskDefError> {
        files::save(&self.definitions, None, content).map(|stored| stored.id)
    }

    /// task 의 지금 판. 그런 task 가 없으면 없다.
    pub fn current_version(&self, task_id: &str) -> Result<Option<String>, Unanswered> {
        match files::find(&self.definitions, task_id, None) {
            Ok(stored) => Ok(Some(stored.version)),
            Err(TaskDefError::BadId(_)) => Ok(None),
            Err(TaskDefError::NotFound(_)) => {
                self.definition_folder_readable(task_id).map(|()| None)
            }
            Err(e) => Err(Unanswered(e.to_string())),
        }
    }

    fn definition_folder_readable(&self, task_id: &str) -> Result<(), Unanswered> {
        use tasty_utils::local_path::LocalPathExt as _;
        readable(&self.definitions)?;
        readable(&self.definitions.join_local(task_id))
    }

    /// 저장된 판의 내용. 안쪽 오류는 기다려도 낫지 않는 것(없음, 바뀐 파일)이다.
    pub fn content(
        &self,
        task_id: &str,
        version: &str,
    ) -> Result<Result<Value, TaskFailure>, Unanswered> {
        let read = files::find(&self.definitions, task_id, Some(version))
            .and_then(|stored| files::read(&stored));
        match read {
            Ok(content) => Ok(Ok(content)),
            Err(TaskDefError::Io(e)) => Err(Unanswered(e)),
            Err(TaskDefError::NotFound(_)) => {
                self.definition_folder_readable(task_id)?;
                let why = format!("task {task_id}@{version} is not stored");
                Ok(Err(refused(why, "")))
            }
            Err(e) => Ok(Err(refused(e.to_string(), ""))),
        }
    }

    pub fn types(&self, task_id: &str, version: &str) -> Result<DefinitionTypes, Unanswered> {
        let definition = self
            .content(task_id, version)?
            .and_then(|content| RunDefinition::read_runnable(&content))
            .map_err(|why| Unanswered(why.message))?;
        let contract: &TaskContract = &definition.contract;
        Ok(DefinitionTypes {
            input: contract.input_schema(),
            output: contract.output_schema(&definition.command),
            session: definition.session(),
        })
    }

    fn read<R: Send + 'static>(
        &self,
        body: impl Fn(&TaskStore<'_>) -> tasty_agent::Result<R> + Send + Sync + 'static,
    ) -> Result<R, Unanswered> {
        self.tasks
            .with_memory(move |mem: &mut dyn MemoryStorage| body(&TaskStore::new(mem, HOST_OWNER)))
            .map_err(Unanswered::from)
    }

    /// 그 키로 만든 실행. 만든 적이 없을 때만 없다.
    pub fn find(&self, key: &str) -> Result<Option<String>, Unanswered> {
        let key = key.to_string();
        self.read(move |store| store.run_by_key(&key))
    }

    /// 실행을 요청하고 그 id 를 받는다. 같은 키로 만든 실행이 있으면 그것을 돌려준다.
    pub fn request(&self, request: RunRequest) -> Result<String, Unanswered> {
        if let Some(existing) = self.find(&request.key)? {
            // 앞 요청이 기록만 남기고 답을 잃었을 수 있다. 러너가 그 실행을 돌리고 있게 한다.
            self.start(self.run(&existing)?.workspace_id);
            return Ok(existing);
        }
        let workspace_id = self
            .tasks
            .workflow_workspace_for_submission()
            .ok_or_else(|| Unanswered("the workflow workspace is not ready".into()))?;
        let content = self.content(&request.task_id, &request.version)?;
        let mut origin = RunOrigin {
            key: request.key,
            task_id: request.task_id,
            version: request.version,
            input: request.input,
            elements: request.elements,
            keep: request.keep,
            refused: None,
            retried: false,
        };
        let definition = content.and_then(|content| runnable(&content, &mut origin, request.here));
        // 앞의 조회와 이 쓰기 사이에 같은 키가 들어왔어도 저장소가 한 묶음 안에서 다시 본다.
        let id = self.tasks.transact({
            let scope = self.scope.clone();
            move |tx| {
                tx.task_run_create(&scope, |limit| {
                    new_run(
                        workspace_id,
                        origin.clone(),
                        definition.clone(),
                        now_ms(),
                        limit,
                    )
                })
            }
        })?;
        self.start(workspace_id);
        Ok(id)
    }

    fn start(&self, workspace_id: u32) {
        self.tasks.ensure_runner(&self.scope, workspace_id);
        self.scope.waker_hub().wake_runner(workspace_id);
    }

    fn run(&self, task_run: &str) -> Result<Task, Unanswered> {
        let id = task_run.to_string();
        self.tasks
            .with_memory(move |mem| TaskStore::locate(&*mem, &id))?
            .map(|(task, _)| task)
            .ok_or_else(|| Unanswered(format!("no task run {task_run}")))
    }

    pub fn status(&self, task_run: &str) -> Result<RunStatus, Unanswered> {
        let task = self.run(task_run)?;
        // 끝나면 닫는 세션은 다른 실행이 쓸 수 없다.
        let session = (!closes_session(&task))
            .then(|| session_value(&task))
            .flatten();
        let typed = task.typed_result.as_ref();
        let error = typed
            .and_then(|r| r.error.clone())
            .or_else(|| match &task.state {
                TaskState::Failed { error } => {
                    Some(TaskFailure::new(FailureStage::Execution, error.clone()))
                }
                TaskState::Unknown {
                    reason: Some(reason),
                } => Some(TaskFailure::new(FailureStage::Execution, reason.clone())),
                _ => None,
            });
        Ok(RunStatus {
            attempt_id: task.attempt.as_ref().map(|a| a.id.clone()),
            output: typed
                .filter(|r| r.has_output && task.state == TaskState::Succeeded)
                .map(|r| r.output.to_internal()),
            session,
            exit_code: typed
                .and_then(|r| r.raw.exit_code)
                .filter(|_| matches!(task.command, TaskCommand::Run { .. })),
            error,
            state: task.state,
        })
    }

    /// 이미 끝난 실행이면 아무 일도 하지 않는다.
    pub fn cancel(&self, task_run: &str) -> Result<(), Unanswered> {
        let task = self.run(task_run)?;
        if task.state.is_terminal() {
            return Ok(());
        }
        match self.tasks.task_cancel(&self.scope, &task.id, now_ms()) {
            Ok(_) | Err(AgentError::AlreadyTerminal(_)) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// 성공하지 못하고 끝났거나 결과를 알 수 없는 실행에 새 회차를 연다. 이미 열려 있는 실행과 성공한
    /// 실행은 그대로 둔다. 답을 잃고 다시 부른 쪽이 끝난 일을 한 번 더 돌리지 않는다.
    pub fn retry(&self, task_run: &str) -> Result<(), Unanswered> {
        let task = self.run(task_run)?;
        let ws = task.workspace_id;
        match self.tasks.task_retry(&self.scope, &task.id, now_ms()) {
            Ok(_) => {
                self.start(ws);
                Ok(())
            }
            Err(AgentError::InvalidTransition { .. }) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// 성공한 실행이 `field` 로 쥐고 있는 요소를 풀에 돌려준다. 배정 표에 적힌 뒤에만 성공이다. 적지 못했거나
    /// 다른 실행이 넘겨받는 중이면 오류이고, 다시 부르면 된다. 이미 돌려줬거나 다른 실행이 넘겨받았으면 아무
    /// 일도 하지 않는다. 성공하지 못하고 끝난 실행의 요소는 러너가 프로세스의 종료를 확인하고 돌려주므로 여기서
    /// 건드리지 않는다.
    pub fn release(&self, task_run: &str, field: &str) -> Result<(), Unanswered> {
        let task = self.run(task_run)?;
        if !task.state.is_terminal() {
            return Err(Unanswered(format!("task run {task_run} has not ended")));
        }
        if task.state != TaskState::Succeeded {
            return Ok(());
        }
        let pools = self.readable_pools()?;
        let ws = task.workspace_id;
        let owner = Owner::task(ws, task_run, field);
        for held in pools.held_by_tasks(Some((ws, task_run))) {
            if held.slot != field {
                continue;
            }
            match pools.release_saved(&held.pool, &held.element.id, &owner) {
                Ok(()) => {}
                Err(NotReleased::NotHeld) => {
                    tracing::debug!(task_run, field, "the element left this task run meanwhile");
                }
                Err(NotReleased::NotSaved) => {
                    return Err(Unanswered(format!(
                        "the return of element '{}' of pool '{}' is not recorded yet",
                        held.element.id, held.pool
                    )));
                }
            }
        }
        Ok(())
    }

    /// 터미널이 쥔 요소들을 `holder` 의 이름으로 옮긴다. 하나라도 옮기지 못하면 모두 되돌린다. 옮긴
    /// 요소는 [`ElementOrigin::Held`] 로 요청한 실행이 받아 간다. `holder` 는 뜻 없는 이름이고 배정 표에
    /// 저장된다.
    pub fn hold(&self, holder: &str, elements: &[HeldRef]) -> Result<(), HoldRefused> {
        if let Some(fault) = self.tasks.pools().store_fault() {
            return Err(HoldRefused::Unanswered(fault));
        }
        match self.tasks.pools().hold(holder, elements) {
            MovedAll::Done => Ok(()),
            MovedAll::NotHeld(at) => Err(HoldRefused::NotHeld {
                pool: elements[at].pool.clone(),
                id: elements[at].id.clone(),
            }),
            MovedAll::NotSaved => Err(HoldRefused::Unanswered(
                "the pool assignment record was not written".into(),
            )),
        }
    }

    /// 확보한 것을 쓰지 않게 됐다. 아직 받아 가지 않은 요소를 원래 쥐던 터미널에 돌려준다.
    pub fn undo_hold(&self, holder: &str) {
        self.tasks.pools().undo_hold(holder);
    }

    /// `holder` 의 이름으로 남은 요소를 풀에 돌려준다. 없으면 아무 일도 하지 않는다.
    pub fn end_hold(&self, holder: &str) -> Result<(), Unanswered> {
        self.readable_pools()?.end_hold(holder).map_err(|_| {
            Unanswered(format!(
                "the return of the elements held by '{holder}' is not recorded yet"
            ))
        })
    }

    /// 확보한 채 남은 이름 전부.
    pub fn holders(&self) -> Result<Vec<String>, Unanswered> {
        self.readable_pools().map(PoolManager::holders)
    }

    /// 배정 표를 읽은 풀 관리자. 읽지 못했으면 누가 무엇을 쥐었는지 답하지 못한다.
    fn readable_pools(&self) -> Result<&PoolManager, Unanswered> {
        let pools = self.tasks.pools();
        match pools.store_fault() {
            Some(fault) => Err(Unanswered(fault)),
            None => Ok(pools),
        }
    }

    pub fn admission(&self, task_run: &str) -> Result<Admission, Unanswered> {
        self.recorded_admission(task_run)?
            .ok_or_else(|| Unanswered(format!("no task run {task_run}")))
    }

    /// [`Self::admission`] 과 같다. 실행의 기록이 없으면 없다.
    pub fn recorded_admission(&self, task_run: &str) -> Result<Option<Admission>, Unanswered> {
        let id = task_run.to_string();
        let read = self
            .tasks
            .with_memory(move |mem| -> tasty_agent::Result<_> {
                let started = crate::runner_host::has_stored_handle(&*mem, &id);
                Ok(TaskStore::locate(&*mem, &id)?.map(|(task, _)| (task, started)))
            })?;
        let Some((task, started)) = read else {
            return Ok(None);
        };
        if !placed::wants_immediate_admission(&task.metadata) {
            return Ok(Some(Admission::Admitted));
        }
        Ok(Some(match &task.state {
            TaskState::Ready => Admission::Pending,
            // 자원을 받지 못한 회차도 실패로 끝나기 전에 잠깐 이 상태를 지난다. handle 은 시작한 회차에만 있다.
            TaskState::Running if !started => Admission::Pending,
            TaskState::Failed { error }
                if FailureCode::parse_message(error) == Some(FailureCode::AdmissionBusy) =>
            {
                Admission::Busy {
                    reason: error.clone(),
                }
            }
            _ => Admission::Admitted,
        }))
    }

    /// 러너가 아직 시작하지 않은 실행을 취소한다. 참이면 이 실행은 명령을 띄운 적이 없고 앞으로도 띄우지 않는다.
    /// 시작하는 중이거나 시작했거나 끝난 실행이면 그대로 두고 거짓이다. 러너는 시작한다고 표시한 뒤에 상태를
    /// 읽으므로, 표시가 없는 것을 본 그 단위에서 취소하면 러너가 취소를 놓치지 않는다.
    pub fn cancel_unstarted(&self, task_run: &str) -> Result<bool, Unanswered> {
        let (id, scope) = (task_run.to_string(), self.scope.clone());
        let hub = self.scope.waker_hub().clone();
        let cancelled = self.tasks.transact(move |tx| {
            let Some((task, _)) = tx.task_get_with_revision(&scope, &id)? else {
                return Err(AgentError::TaskNotFound(id.clone()));
            };
            let waiting = task.state == TaskState::Ready
                && !hub.is_starting(task.workspace_id, &id)
                && !tx.has_stored_handle(&id);
            if waiting {
                tx.task_cancel(&scope, &id, now_ms())?;
            }
            Ok(waiting)
        })?;
        Ok(cancelled)
    }

    /// 러너가 켜져 있는가. 꺼져 있으면 아직 시작하지 않은 실행은 정해지지 않는다.
    pub fn runner_on(&self) -> bool {
        self.tasks.host_runner_on()
    }

    /// 실행이 끝났고 띄운 프로세스와 쥔 요소의 정리도 끝났는가. 없는 실행이면 참이다.
    pub fn settled(&self, task_run: &str) -> Result<bool, Unanswered> {
        let held = self.readable_pools()?.held_by_tasks(None);
        if held.iter().any(|held| held.task_id == task_run) {
            return Ok(false);
        }
        let id = task_run.to_string();
        let hub = self.scope.waker_hub().clone();
        let settled = self
            .tasks
            .with_memory(move |mem| -> tasty_agent::Result<bool> {
                if crate::runner_host::has_stored_handle(&*mem, &id) {
                    return Ok(false);
                }
                Ok(match TaskStore::locate(&*mem, &id)? {
                    None => true,
                    Some((task, _)) => {
                        task.state.is_terminal() && !hub.is_starting(task.workspace_id, &id)
                    }
                })
            })?;
        Ok(settled)
    }

    /// 끝난 실행의 기록을 지운다. 요소나 handle 을 쥔 실행이면 답하지 못한다. 없는 실행이면 아무 일도
    /// 하지 않는다.
    pub fn delete(&self, task_run: &str) -> Result<(), Unanswered> {
        let pools = self.readable_pools()?;
        if pools
            .held_by_tasks(None)
            .iter()
            .any(|held| held.task_id == task_run)
        {
            return Err(Unanswered(format!(
                "task run {task_run} still holds a pool element"
            )));
        }
        let id = task_run.to_string();
        let hub = self.scope.waker_hub().clone();
        self.tasks
            .with_memory(move |mem| -> tasty_agent::Result<Result<(), Unanswered>> {
                let Some((task, _)) = TaskStore::locate(&*mem, &id)? else {
                    return Ok(Ok(()));
                };
                if !task.state.is_terminal() {
                    return Ok(Err(Unanswered(format!("task run {id} has not ended"))));
                }
                let ws = task.workspace_id;
                if hub.is_starting(ws, &id) || crate::runner_host::has_stored_handle(&*mem, &id) {
                    return Ok(Err(Unanswered(format!(
                        "the processes of task run {id} have not been confirmed ended"
                    ))));
                }
                TaskStore::new(&mut *mem, HOST_OWNER).delete(ws, &id)?;
                crate::runner_host::evict_task_side_keys_in(mem, ws, &id);
                Ok(Ok(()))
            })?
    }
}

#[cfg(test)]
#[path = "tests/task_runs_tests.rs"]
mod tests;
