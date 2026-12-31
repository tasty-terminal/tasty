//! The IPC and GUI entry points both write through TaskTx::task_answer.
use serde_json::Value;
use tasty_agent::task::input_wait::{Responder, leaf_wait_id};
use tasty_agent::task::{AnswerOutcome, AnswerRefusal, AnswerRequest, InputAnswer, placed};
use tasty_network_nodes::{WorkflowNodes, placement::Failure};
use tasty_network_runtime::NetworkNodes;
use tasty_task_runtime::{TaskScope, TaskService};

pub(crate) fn request(
    wait_id: String,
    choice: Option<String>,
    comment: Option<String>,
    answer: Option<Value>,
    by: Responder,
    caller_surface: Option<u32>,
) -> AnswerRequest {
    AnswerRequest {
        wait_id,
        answer: InputAnswer {
            choice,
            comment,
            answer,
        },
        by,
        caller_surface,
    }
}

pub(crate) enum Error {
    Store(tasty_agent::AgentError),
    Network(Failure),
}

impl From<tasty_agent::AgentError> for Error {
    fn from(error: tasty_agent::AgentError) -> Self {
        Self::Store(error)
    }
}

pub(crate) struct Service {
    tasks: TaskService,
    scope: TaskScope,
    nodes: NetworkNodes,
}

fn now_ms() -> u64 {
    tasty_utils::time::unix_millis(tasty_utils::time::now_system()).unwrap_or_default() as u64
}

impl Service {
    pub(crate) fn new(core: &super::AppServices, scope: &TaskScope) -> Self {
        Self {
            tasks: core.tasks.clone(),
            scope: scope.clone(),
            nodes: core.network.clone(),
        }
    }

    /// 작업 스레드에서만 부른다. 리프의 응답을 기다리는 동안 writer를 잡지 않는다.
    pub(crate) fn answer(self, id: String, request: AnswerRequest) -> Result<AnswerOutcome, Error> {
        let task = self
            .tasks
            .task_get_with_revision(&self.scope, &id)?
            .ok_or_else(|| tasty_agent::AgentError::TaskNotFound(id.clone()))?
            .0;
        let Some(params) = placed::params_of(&task.command) else {
            return Ok(self.tasks.transact(move |tx| {
                tx.task_answer(&self.scope, &id, request.clone(), now_ms())
            })?);
        };
        // 답을 받은 직후의 재전송과 기한이 지난 답도 같은 리프의 닫힌 기록으로 판정한다.
        let status = task
            .accepted
            .as_ref()
            .or_else(|| task.typed_result.as_ref()?.raw.accepted.as_ref())
            .and_then(|a| a.response.as_ref());
        let target = status
            .filter(|s| s["accepted"] == true)
            .and_then(|s| Some((s["device_id"].as_str()?, s["request_key"].as_str()?)));
        let refused = || Ok(AnswerOutcome::Refused(AnswerRefusal::NotWaiting));
        let (Some((node, key)), Some(attempt)) = (target, task.attempt) else {
            return refused();
        };
        let wait_id = request.wait_id;
        let Some((slot, wait)) = leaf_wait_id(attempt.number, placed::is_bundle(params), &wait_id)
        else {
            return refused();
        };
        let mut answer = serde_json::json!({"by": request.by, "wait_id": wait});
        if let Some(value) = request.answer.answer {
            answer["answer"] = value;
        }
        if let Some(choice) = request.answer.choice {
            answer["choice"] = Value::String(choice);
        }
        if let Some(comment) = request.answer.comment {
            answer["comment"] = Value::String(comment);
        }
        let result = self
            .nodes
            .answer_slot(node, key, slot, &answer)
            .map_err(|failure| Error::Network(for_master(failure, &id, &wait_id)))?;
        let answer = result
            .get("answer")
            .cloned()
            .ok_or_else(|| Error::Network(Failure::NoAnswer("missing workflow answer".into())))?;
        let task = self.tasks.transact(move |tx| {
            tx.clear_remote_wait(&self.scope, &id, &attempt.id, &wait_id, now_ms())
        })?;
        Ok(AnswerOutcome::Accepted {
            task: Box::new(task),
            answer,
        })
    }
}

pub(crate) fn for_master(mut failure: Failure, task: &str, wait: &str) -> Failure {
    if let Failure::Answered {
        data: Some(Value::Object(data)),
        ..
    } = &mut failure
    {
        data.insert("task_id".into(), Value::String(task.into()));
        data.insert("wait_id".into(), Value::String(wait.into()));
    }
    failure
}

#[cfg(feature = "gui")]
#[derive(Debug)]
pub(crate) enum SendError {
    Refused(AnswerRefusal),
    Failed(String),
}

#[cfg(feature = "gui")]
impl From<Error> for SendError {
    fn from(error: Error) -> Self {
        let failure = match error {
            Error::Store(e) => return Self::Failed(e.to_string()),
            Error::Network(f) => f,
        };
        if let Failure::Answered {
            data: Some(data),
            message,
            ..
        } = &failure
        {
            let reason = match data["reason"].as_str() {
                Some("already_answered") => AnswerRefusal::AlreadyAnswered {
                    answer: data.get("answer").cloned(),
                    by: serde_json::from_value(data["by"].clone()).ok(),
                },
                Some("wait_closed") => match serde_json::from_value(data["closed"].clone()) {
                    Ok(reason) => AnswerRefusal::WaitClosed {
                        reason,
                        settled: None,
                    },
                    Err(_) => return Self::Failed(message.clone()),
                },
                Some("not_waiting") => AnswerRefusal::NotWaiting,
                Some("self_answer") => AnswerRefusal::SelfAnswer,
                Some("invalid_answer") => AnswerRefusal::InvalidAnswer(message.clone()),
                _ => return Self::Failed(message.clone()),
            };
            return Self::Refused(reason);
        }
        Self::Failed(failure.to_string())
    }
}

#[cfg(feature = "gui")]
pub(crate) fn submit(
    core: &super::AppServices,
    scope: &TaskScope,
    task_id: String,
    request: AnswerRequest,
    reply: std::sync::mpsc::Sender<Result<(), SendError>>,
) {
    let service = Service::new(core, scope);
    let wake = core.reply_wake();
    let spawned = std::thread::Builder::new()
        .name("workflow-answer".into())
        .spawn(move || {
            let result = match service.answer(task_id, request) {
                Ok(AnswerOutcome::Accepted { .. }) => Ok(()),
                Ok(AnswerOutcome::Refused(reason)) => Err(SendError::Refused(reason)),
                Err(error) => Err(error.into()),
            };
            if reply.send(result).is_err() {
                tracing::debug!("workflow drawer closed before the task answer arrived");
            }
            wake();
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not start task answer worker");
    }
}
