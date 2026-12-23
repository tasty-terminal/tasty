//! workflow 엔진이 바라는 task 쪽([`tasty_workflow::TaskRuns`])을 task 실행 창구로 잇는다. 두 crate 는
//! 서로 모르고, 여기서 타입만 옮긴다.

use serde_json::Value;
use tasty_agent::TaskState;
use tasty_agent::pool::{HeldRef, TakeRequest};
use tasty_agent::task::contract::TaskFailure;
use tasty_agent::task::task_run::ElementOrigin;
use tasty_agent::task_def::TaskDefError;
use tasty_contract::types::TypeDefs;
use tasty_task_runtime::task_runs::{self, TaskRunDesk, Unanswered};
use tasty_workflow::Failure;
use tasty_workflow::{
    ElementFrom, PinnedTask, RunRequest, SaveError, TaskContract, TaskRunReport, TaskRunState,
    TaskRuns, Unavailable,
};

/// 창구의 함수는 파일과 저장소를 기다린다. 메인 루프에서 부르지 않는다.
pub struct EngineTasks(pub TaskRunDesk);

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
fn state(state: &TaskState) -> Result<TaskRunState, Unavailable> {
    Ok(match state {
        TaskState::Ready => TaskRunState::Ready,
        TaskState::Running => TaskRunState::Running,
        TaskState::Unknown { .. } => TaskRunState::Unknown,
        TaskState::Succeeded => TaskRunState::Succeeded,
        TaskState::Failed { .. } => TaskRunState::Failed,
        TaskState::Cancelled => TaskRunState::Cancelled,
        other => {
            return Err(Unavailable(format!(
                "a task run cannot be in the state {other:?}"
            )));
        }
    })
}

impl TaskRuns for EngineTasks {
    fn save(&self, content: &Value) -> Result<String, SaveError> {
        self.0.save(content).map_err(|e| match e {
            TaskDefError::Invalid { reason, location } => SaveError::Invalid {
                message: reason.to_string(),
                location,
            },
            other => SaveError::Unavailable(Unavailable(other.to_string())),
        })
    }

    fn pin(&self, task_id: &str) -> Result<Option<PinnedTask>, Unavailable> {
        let version = self.0.current_version(task_id).map_err(unavailable)?;
        Ok(version.map(|version| PinnedTask {
            task_id: task_id.to_string(),
            version,
        }))
    }

    fn contract(&self, task: &PinnedTask) -> Result<TaskContract, Unavailable> {
        let found = self
            .0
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
        self.0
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
        self.0.find(key).map_err(unavailable)
    }

    fn status(&self, task_run: &str) -> Result<TaskRunReport, Unavailable> {
        let found = self.0.status(task_run).map_err(unavailable)?;
        let exit_code = found.exit_code;
        Ok(TaskRunReport {
            state: state(&found.state)?,
            attempt_id: found.attempt_id,
            output: found.output,
            session: found.session,
            error: found.error.map(|why| failure(why, exit_code)),
        })
    }

    fn cancel(&self, task_run: &str) -> Result<(), Unavailable> {
        self.0.cancel(task_run).map_err(unavailable)
    }

    fn retry(&self, task_run: &str) -> Result<(), Unavailable> {
        self.0.retry(task_run).map_err(unavailable)
    }

    fn release(&self, task_run: &str, field: &str) -> Result<(), Unavailable> {
        self.0.release(task_run, field).map_err(unavailable)
    }
}
