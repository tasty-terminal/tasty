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
use tasty_agent::task::agent::{closes_session, session_value};
use tasty_agent::task::contract::{FailureStage, TaskContract, TaskFailure};
use tasty_agent::task::task_run::{ElementOrigin, RunDefinition, RunOrigin, new_run};
use tasty_agent::task::types::TypeSchema;
use tasty_agent::task_def::{TaskDefError, files};
use tasty_agent::{AgentError, Task, TaskCommand, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage};

use crate::pool::{NotReleased, Owner};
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

/// 이 창구로 돌릴 수 없는 정의인 까닭.
fn unrunnable(content: &Value, definition: &RunDefinition) -> Option<TaskFailure> {
    let placement = content.get("placement").and_then(Value::as_str);
    if placement.is_some_and(|at| at != "local") {
        let message = "a task run always runs on this machine; its placement is not \"local\"";
        return Some(refused(message, "/placement"));
    }
    match crate::task_output_ref::referenced_tasks(&definition.command) {
        Ok(ids) if ids.is_empty() => None,
        Ok(_) => Some(refused(
            "output placeholders (${task.<id>.output}) name other tasks",
            "/command",
        )),
        Err(e) => Some(refused(e.0, "/command")),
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
    fn content(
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
            .and_then(|content| RunDefinition::read(&content))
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
        let seq = self.scope.agent_seq().clone();
        self.tasks
            .with_memory(move |mem: &mut dyn MemoryStorage| {
                body(&TaskStore::new(mem, HOST_OWNER, seq.as_ref()))
            })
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
        let definition = self
            .content(&request.task_id, &request.version)?
            .and_then(|content| {
                let read = RunDefinition::read(&content)?;
                match unrunnable(&content, &read) {
                    Some(why) => Err(why),
                    None => Ok(read),
                }
            });
        let origin = RunOrigin {
            key: request.key,
            task_id: request.task_id,
            version: request.version,
            input: request.input,
            elements: request.elements,
            keep: request.keep,
            refused: None,
            retried: false,
        };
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
        let missing = || Unanswered(format!("no task run {task_run}"));
        self.read(move |store| store.task_run(&id))?
            .ok_or_else(missing)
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
        let ws = task.workspace_id;
        match self.tasks.task_cancel(&self.scope, ws, &task.id, now_ms()) {
            Ok(_) | Err(AgentError::AlreadyTerminal(_)) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// 성공하지 못하고 끝났거나 결과를 알 수 없는 실행에 새 회차를 연다. 이미 열려 있는 실행과 성공한
    /// 실행은 그대로 둔다. 답을 잃고 다시 부른 쪽이 끝난 일을 한 번 더 돌리지 않는다.
    pub fn retry(&self, task_run: &str) -> Result<(), Unanswered> {
        let task = self.run(task_run)?;
        let ws = task.workspace_id;
        match self
            .tasks
            .task_retry(&self.scope, ws, &task.id, false, now_ms())
        {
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
        let pools = self.tasks.pools();
        if let Some(fault) = pools.store_fault() {
            return Err(Unanswered(fault));
        }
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
}

#[cfg(test)]
#[path = "tests/task_runs_tests.rs"]
mod tests;
