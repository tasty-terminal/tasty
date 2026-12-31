//! The IPC and GUI entry points both write through TaskTx::task_answer.
use serde_json::Value;
use tasty_agent::task::input_wait::Responder;
use tasty_agent::task::{AnswerRequest, InputAnswer};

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

#[cfg(feature = "gui")]
pub(crate) fn submit(
    core: &super::AppServices,
    scope: &tasty_task_runtime::TaskScope,
    task_id: String,
    request: AnswerRequest,
    reply: std::sync::mpsc::Sender<Result<(), tasty_agent::task::AnswerRefusal>>,
) {
    use tasty_agent::task::AnswerOutcome;
    let scope = scope.clone();
    let bytes = request.answer.choice.as_ref().map_or(0, String::len)
        + request.answer.comment.as_ref().map_or(0, String::len)
        + request
            .answer
            .answer
            .as_ref()
            .and_then(Value::as_str)
            .map_or(0, str::len);
    let (unit, recovery) = core.tasks.unit_request_with_recovery(bytes, move |tx| {
        let now = tasty_utils::time::unix_millis(tasty_utils::time::now_system())
            .unwrap_or_default() as u64;
        tx.task_answer(&scope, &task_id, request.clone(), now)
    });
    let memory = core.tasks.memory_access();
    memory.submit_detached(
        unit,
        "workflow task answer",
        Some(Box::new(move |out| {
            let Some((result, effects)) = out.into_value::<(
                tasty_agent::Result<AnswerOutcome>,
                tasty_task_runtime::TaskEffects,
            )>() else {
                tracing::error!("unexpected task answer response type");
                return;
            };
            effects.apply();
            let result = match result {
                Ok(AnswerOutcome::Accepted { .. }) => Ok(()),
                Ok(AnswerOutcome::Refused(reason)) => Err(reason),
                Err(error) => {
                    tracing::warn!(%error,"could not save workflow task answer");
                    return;
                }
            };
            if reply.send(result).is_err() {
                tracing::debug!("workflow drawer closed before the task answer arrived");
            }
        })),
    );
    recovery.schedule(memory);
}
