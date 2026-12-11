//! `agent.task_answer` — 입력 대기에 답한다.

use serde_json::{Value, json};
use tasty_agent::task::input_wait::Responder;
use tasty_agent::task::{AnswerOutcome, AnswerRefusal, AnswerRequest, InputAnswer};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;

use crate::app::services::AppServices;
use crate::runtime::engine_access::EngineMut;

use super::super::memory::mark_durability;
use super::agent_turn::{required_str, session_surface};
use super::{AGENT_ANSWER_REFUSED, now_ms, reply_task, task_id_param, workspace_id_param};

/// 답하는 쪽과, 세션 토큰의 agent 면 그 세션 surface.
fn responder(caller: &CallerContext) -> (Responder, Option<u32>) {
    match caller {
        CallerContext::Local { .. } => (Responder::User, None),
        CallerContext::Plugin { plugin_id } => (
            Responder::Agent {
                id: format!("plugin:{plugin_id}"),
            },
            None,
        ),
        CallerContext::Agent { agent_id, .. } => (
            Responder::Agent {
                id: agent_id.clone(),
            },
            session_surface(agent_id),
        ),
    }
}

fn optional_str(params: &Value, key: &str, id: &Value) -> Result<Option<String>, JsonRpcResponse> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(JsonRpcResponse::invalid_params(
            id.clone(),
            format!("'{key}' must be a string"),
        )),
    }
}

/// 거절 응답. 사유는 `data.reason`, 닫힌 이유는 `data.closed`, 이미 기록된 답은 `data.answer`·`data.by` 다.
fn refused(id: Value, task_id: &str, wait_id: &str, refusal: AnswerRefusal) -> JsonRpcResponse {
    let reason = refusal.as_str();
    let mut data = json!({"reason": reason, "task_id": task_id, "wait_id": wait_id});
    let message = match refusal {
        AnswerRefusal::NotWaiting => {
            format!("task {task_id} has no input wait {wait_id}; read the open wait with task-get")
        }
        AnswerRefusal::AlreadyAnswered { answer, by } => {
            data["answer"] = answer.unwrap_or(Value::Null);
            data["by"] = json!(by);
            format!("input wait {wait_id} of task {task_id} was already answered")
        }
        AnswerRefusal::WaitClosed { reason, .. } => {
            data["closed"] = json!(reason);
            format!(
                "input wait {wait_id} of task {task_id} is closed ({})",
                reason.as_str()
            )
        }
        AnswerRefusal::SelfAnswer => {
            format!(
                "input wait {wait_id} of task {task_id} was opened by this session; someone else answers it"
            )
        }
        AnswerRefusal::InvalidAnswer(why) => why,
    };
    JsonRpcResponse::error_with_data(id, AGENT_ANSWER_REFUSED, message, data)
}

/// `{workspace_id, id, wait_id, answer | choice, comment?}`. 선택지가 있는 대기는 `choice`, 없는
/// 대기는 `answer` 를 받는다.
pub fn handle_task_answer(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match workspace_id_param(params, &id) {
        Ok(w) => w,
        Err(e) => return e,
    };
    let task_id = match task_id_param(params, &id) {
        Ok(t) => t,
        Err(e) => return e,
    };
    let wait_id = match required_str(params, "wait_id", &id) {
        Ok(w) => w.to_string(),
        Err(e) => return e,
    };
    let (choice, comment) = match (
        optional_str(params, "choice", &id),
        optional_str(params, "comment", &id),
    ) {
        (Ok(choice), Ok(comment)) => (choice, comment),
        (Err(e), _) | (_, Err(e)) => return e,
    };
    let answer = params.get("answer").cloned();
    if answer.is_some() == choice.is_some() {
        return JsonRpcResponse::invalid_params(id, "Give exactly one of 'answer' and 'choice'");
    }
    let (by, caller_surface) = responder(caller);
    let request = AnswerRequest {
        wait_id: wait_id.clone(),
        answer: InputAnswer {
            answer,
            choice,
            comment,
        },
        by,
        caller_surface,
    };
    let scope = engine.task_scope.clone();
    let task_for_reply = task_id.clone();
    reply_task(
        core,
        id,
        params,
        move |tx| tx.task_answer(&scope, workspace_id, &task_id, request.clone(), now_ms()),
        move |core, id, outcome| match outcome {
            AnswerOutcome::Accepted {
                task,
                transitioned,
                answer,
            } => mark_durability(
                core,
                JsonRpcResponse::success(
                    id,
                    json!({
                        "task": task,
                        "transitioned": transitioned,
                        "wait_id": wait_id,
                        "answer": answer,
                    }),
                ),
            ),
            AnswerOutcome::Refused(refusal) => refused(id, &task_for_reply, &wait_id, refusal),
        },
    )
}
