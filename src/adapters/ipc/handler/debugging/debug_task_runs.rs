//! workflow 엔진이 쓸 task 실행 창구를 손으로 부른다. 엔진이 제품에 이어지기 전에 요청·조회·취소·재시작 복구를
//! 띄운 호스트에서 보는 용도다.

#![cfg(debug_assertions)]

use std::collections::BTreeMap;
use std::sync::mpsc::TryRecvError;

use serde::Deserialize;
use serde_json::{Value, json};
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_task_runtime::task_runs::TaskRunDesk;
use tasty_workflow::{ElementFrom, PinnedTask, RunRequest, SaveError, TaskRuns, Unavailable};

use crate::adapters::workflow_task_runs::EngineTasks;
use crate::app::services::AppServices;

/// 창구의 함수 하나와 그 인자.
#[derive(Deserialize)]
#[serde(tag = "call", rename_all = "snake_case", deny_unknown_fields)]
enum Call {
    Save {
        content: Value,
    },
    Pin {
        task_id: String,
    },
    Contract {
        task: PinnedTask,
    },
    Request {
        key: String,
        task: PinnedTask,
        #[serde(default)]
        input: Value,
        #[serde(default)]
        elements: BTreeMap<String, ElementFrom>,
        #[serde(default)]
        keep: Vec<String>,
    },
    Find {
        key: String,
    },
    Status {
        task_run: String,
    },
    Cancel {
        task_run: String,
    },
    Retry {
        task_run: String,
    },
    Release {
        task_run: String,
        field: String,
    },
}

fn answer(tasks: &dyn TaskRuns, call: Call) -> Result<Value, SaveError> {
    let answered: Result<Value, Unavailable> = match call {
        Call::Save { content } => return tasks.save(&content).map(|id| json!({"task_id": id})),
        Call::Pin { task_id } => tasks.pin(&task_id).map(|task| json!({"task": task})),
        Call::Contract { task } => tasks.contract(&task).map(
            |found| json!({"input": found.input, "output": found.output, "session": found.session}),
        ),
        Call::Request {
            key,
            task,
            input,
            elements,
            keep,
        } => tasks
            .request(&RunRequest {
                key,
                task,
                input,
                elements,
                keep,
            })
            .map(|run| json!({"task_run": run})),
        Call::Find { key } => tasks.find(&key).map(|run| json!({"task_run": run})),
        Call::Status { task_run } => tasks.status(&task_run).map(|found| {
            json!({
                "state": format!("{:?}", found.state).to_lowercase(),
                "attempt_id": found.attempt_id,
                "has_output": found.output.is_some(),
                "output": found.output,
                "session": found.session,
                "error": found.error,
            })
        }),
        Call::Cancel { task_run } => tasks.cancel(&task_run).map(|()| json!({})),
        Call::Retry { task_run } => tasks.retry(&task_run).map(|()| json!({})),
        Call::Release { task_run, field } => tasks.release(&task_run, &field).map(|()| json!({})),
    };
    answered.map_err(SaveError::Unavailable)
}

/// `debug.task_runs` — `{ call, … }`. 창구는 파일과 저장소를 기다리므로 별도 스레드에서 부르고 그 답을 전한다.
pub(in super::super) fn handle_task_runs(
    core: &AppServices,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let call = match Call::deserialize(params) {
        Ok(call) => call,
        Err(e) => return JsonRpcResponse::invalid_params(id, e.to_string()),
    };
    let Some(definitions) = tasty_agent::task_def::files::tasks_dir() else {
        return JsonRpcResponse::internal_error(id, "no data home for task definitions");
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let (tasks, wake) = (core.tasks.clone(), core.reply_wake());
    let spawned = std::thread::Builder::new()
        .name("debug-task-runs".into())
        .spawn(move || {
            let desk = EngineTasks(TaskRunDesk::new(tasks, definitions));
            if tx.send(answer(&desk, call)).is_err() {
                tracing::debug!("the caller of a task run call left before its answer");
            }
            wake();
        });
    if let Err(e) = spawned {
        return JsonRpcResponse::internal_error(id, format!("no thread for the call: {e}"));
    }
    let reply_id = id.clone();
    core.reply_with_file(
        id,
        move || match rx.try_recv() {
            Ok(answered) => Some(answered),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(SaveError::Unavailable(Unavailable(
                "the call ended without an answer".into(),
            )))),
        },
        move |_, answered| match answered {
            Ok(value) => JsonRpcResponse::success(reply_id, value),
            Err(SaveError::Invalid { message, location }) => {
                JsonRpcResponse::invalid_params(reply_id, format!("{message} (at {location})"))
            }
            Err(SaveError::Unavailable(Unavailable(why))) => {
                JsonRpcResponse::internal_error(reply_id, why)
            }
        },
    )
}
