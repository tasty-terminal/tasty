//! 입력 대기를 열고(`agent.task_await_input`) 읽고(`agent.task_questions`·`agent.task_input_state`)
//! 답한다(`agent.task_answer`).

use serde_json::{Value, json};
use tasty_agent::task::input_wait::Responder;
use tasty_agent::task::{AnswerOutcome, AnswerRefusal, AnswerRequest, InputAnswer};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;

use crate::app::services::AppServices;
use crate::runtime::engine::engine_access::EngineMut;

use super::super::memory::mark_durability;
use super::agent_turn::{required_str, session_surface};
use super::{AGENT_ANSWER_REFUSED, now_ms, reply_task, task_id_param};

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
        move |tx| tx.task_answer(&scope, &task_id, request.clone(), now_ms()),
        move |core, id, outcome| match outcome {
            AnswerOutcome::Accepted { task, answer } => mark_durability(
                core,
                JsonRpcResponse::success(
                    id,
                    json!({
                        "task": task,
                        "wait_id": wait_id,
                        "answer": answer,
                    }),
                ),
            ),
            AnswerOutcome::Refused(refusal) => refused(id, &task_for_reply, &wait_id, refusal),
        },
    )
}

/// 답할 세션이 사용자에게 질문을 넘긴다. 대기와 기한은 유지한다.
pub fn handle_task_handoff(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let task_id = match task_id_param(params, &id) {
        Ok(task) => task,
        Err(e) => return e,
    };
    let wait_id = match required_str(params, "wait_id", &id) {
        Ok(wait) => wait.to_owned(),
        Err(e) => return e,
    };
    let reason = match required_str(params, "reason", &id) {
        Ok(reason) if !reason.trim().is_empty() => reason.to_owned(),
        _ => return JsonRpcResponse::invalid_params(id, "Give a non-empty reason for the handoff"),
    };
    use tasty_task_runtime::HandoffCaller;
    let by = match caller {
        CallerContext::Agent { agent_id, .. } => HandoffCaller::Session(agent_id.clone()),
        _ => HandoffCaller::Trusted(responder(caller).0),
    };
    let scope = engine.task_scope.clone();
    let (task, wait) = (task_id.clone(), wait_id.clone());
    reply_task(
        core,
        id,
        params,
        move |tx| tx.task_hand_over_input(&scope, &task, &wait, by.clone(), &reason, now_ms()),
        move |core, id, outcome| match outcome {
            Ok(handed_over) => mark_durability(
                core,
                JsonRpcResponse::success(
                    id,
                    json!({"id":task_id, "wait_id":wait_id, "handed_over":handed_over}),
                ),
            ),
            Err(reason) => JsonRpcResponse::error_with_data(
                id,
                AGENT_ANSWER_REFUSED,
                format!("Cannot hand over wait {wait_id} of task {task_id}: {reason}"),
                json!({"reason":reason,"task_id":task_id,"wait_id":wait_id}),
            ),
        },
    )
}

/// `agent.task_await_input` — 실행 중인 task 가 지금 회차에 입력 대기를 연다.
/// run task 는 `{address, prompt, choices?, timeout_ms?}`(`address` 는 러너가 자식에게 준
/// `TASTY_TASK_INPUT` 값), agent task 는 `{id, attempt_id, token, prompt, …}`(지시에
/// 실린 회차 id·토큰)로 부른다. 응답은 `wait_id` 와 `opened`(같은 내용의 대기가 이미 열려 있었으면 false)다.
pub fn handle_task_await_input(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    use tasty_agent::task::input_wait::{InputAddress, InputChoice};
    use tasty_agent::task::{DeclareOutcome, DeclareRefusal, DeclareRequest};

    // 회차를 가리키는 두 방식. run task 는 주소 하나로, agent task 는 지시에 실린 회차 id·토큰으로.
    let (task_id, attempt, record_token, agent_turn) = if params.get("address").is_some() {
        match required_str(params, "address", &id).map(InputAddress::parse) {
            Ok(Ok(a)) => (a.task_id, a.attempt, Some(a.token), false),
            Ok(Err(why)) => return JsonRpcResponse::invalid_params(id, why),
            Err(e) => return e,
        }
    } else {
        let task_id = match task_id_param(params, &id) {
            Ok(t) => t,
            Err(e) => return e,
        };
        let (attempt_id, token) = match (
            required_str(params, "attempt_id", &id),
            required_str(params, "token", &id),
        ) {
            (Ok(a), Ok(t)) => (a, t),
            (Err(e), _) | (_, Err(e)) => return e,
        };
        let Some(number) = attempt_id
            .rsplit_once('#')
            .and_then(|(_, n)| n.parse::<u32>().ok())
        else {
            return JsonRpcResponse::invalid_params(id, "'attempt_id' is not <task id>#<number>");
        };
        let submitter = match super::agent_turn::session_writer(caller) {
            Ok(s) => s,
            Err(agent_id) => {
                return JsonRpcResponse::error(
                    id,
                    -32001,
                    format!("agent '{agent_id}' is not a session that can open an input wait"),
                );
            }
        };
        // 회차 토큰은 메모리의 턴 표에 있다. 저장소에 쓰기 전에 여기서 대조한다.
        if let Err(e) = core.tasks.agent_declare_check(
            &task_id,
            tasty_task_runtime::agent_task::AttemptRef {
                id: attempt_id,
                token,
            },
            submitter,
        ) {
            return super::agent_err_to_response(id, e);
        }
        (task_id, number, None, true)
    };
    let prompt = match required_str(params, "prompt", &id) {
        Ok(p) => p.to_string(),
        Err(e) => return e,
    };
    let choices: Option<Vec<InputChoice>> = match params.get("choices") {
        None | Some(Value::Null) => None,
        Some(v) => match serde_json::from_value(v.clone()) {
            Ok(c) => Some(c),
            Err(e) => {
                return JsonRpcResponse::invalid_params(
                    id,
                    format!("'choices' must be a list of {{key, label?}}: {e}"),
                );
            }
        },
    };
    let timeout_ms = match super::super::pipeline::params::opt_int::<u64>(params, "timeout_ms", &id)
    {
        Ok(t) => t,
        Err(e) => return e,
    };
    let request = DeclareRequest {
        attempt,
        token: record_token,
        prompt,
        choices,
        timeout_ms,
    };
    let scope = engine.task_scope.clone();
    let task_for_reply = task_id.clone();
    reply_task(
        core,
        id,
        params,
        move |tx| tx.task_declare_input(&scope, &task_id, request.clone(), now_ms()),
        move |core, id, outcome| match outcome {
            DeclareOutcome::Open { wait_id, opened } => {
                // 이 턴의 종료를 완료로 보지 않도록 턴 표에 적는다. 러너가 답을 본 뒤 다음 턴을 연다.
                if agent_turn {
                    core.tasks
                        .agent_note_declared(&task_for_reply, &wait_id, now_ms());
                }
                mark_durability(
                    core,
                    JsonRpcResponse::success(
                        id,
                        json!({
                            "id": task_for_reply,
                            "wait_id": wait_id,
                            "opened": opened,
                        }),
                    ),
                )
            }
            DeclareOutcome::Refused(refusal) => {
                let mut data = json!({"reason": refusal.as_str(), "task_id": task_for_reply});
                let message = match &refusal {
                    DeclareRefusal::NotRunning => {
                        format!(
                            "task {task_for_reply} is not running; only a running attempt opens an input wait"
                        )
                    }
                    DeclareRefusal::StaleAttempt => {
                        format!(
                            "the address is not for the current attempt of task {task_for_reply}"
                        )
                    }
                    DeclareRefusal::UnsupportedKind => {
                        format!(
                            "task {task_for_reply} cannot open an input wait; agent and run tasks can"
                        )
                    }
                    DeclareRefusal::InputWaitOpen { wait_id } => {
                        data["wait_id"] = json!(wait_id);
                        format!("task {task_for_reply} already has the open input wait {wait_id}")
                    }
                    DeclareRefusal::Invalid(why) => why.clone(),
                };
                JsonRpcResponse::error_with_data(id, AGENT_ANSWER_REFUSED, message, data)
            }
        },
    )
}

/// `agent.task_questions` — `{workspace_id?}`. 이 호스트에서 지금 답을 기다리는 질문을 먼저 열린 것부터 낸다.
pub fn handle_task_questions(
    core: &AppServices,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace =
        match super::super::pipeline::params::opt_int::<u32>(params, "workspace_id", &id) {
            Ok(w) => w,
            Err(e) => return e,
        };
    super::engine_call::reply_read(
        core,
        id,
        params,
        move |mem| {
            let open = crate::runtime::task_questions::read_open(&*mem, workspace, now_ms())?;
            Ok(open)
        },
        |_, id, questions| {
            JsonRpcResponse::success(
                id,
                json!({"total": questions.len(), "questions": questions}),
            )
        },
    )
}

/// `agent.task_input_state` — `{id, wait_id}` 대기의 지금 상태.
/// `status` 는 `open`·`closed`·`superseded` 다. 닫혔으면 `closed`(이유)와, 답으로 닫혔으면
/// `answer`·`by` 를 싣는다. 열려 있으면 기한이 있을 때 `deadline_ms`·`deadline_passed` 를 싣는다.
pub fn handle_task_input_state(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    use tasty_agent::task::{WaitStatus, wait_status};

    let task_id = match task_id_param(params, &id) {
        Ok(t) => t,
        Err(e) => return e,
    };
    let wait_id = match required_str(params, "wait_id", &id) {
        Ok(w) => w.to_string(),
        Err(e) => return e,
    };
    let scope = engine.task_scope.clone();
    let lookup = task_id.clone();
    reply_task(
        core,
        id,
        params,
        move |tx| {
            Ok(tx
                .task_get_with_revision(&scope, &lookup)?
                .map(|(task, _)| task))
        },
        move |_, id, task| {
            let Some(task) = task else {
                return JsonRpcResponse::invalid_params(id, format!("task not found: {task_id}"));
            };
            let mut view = json!({"id": task_id, "wait_id": wait_id});
            match wait_status(&task, &wait_id) {
                WaitStatus::Open => {
                    view["status"] = json!("open");
                    let open = task.attempt.as_ref().and_then(|a| a.input_wait.as_ref());
                    if let Some(deadline) = open.and_then(|w| w.deadline_ms) {
                        view["deadline_ms"] = json!(deadline);
                        view["deadline_passed"] = json!(now_ms() >= deadline);
                    }
                }
                WaitStatus::Closed(closed) => {
                    view["status"] = json!("closed");
                    view["closed"] = json!(closed.closed);
                    if let Some(answer) = closed.answer {
                        view["answer"] = answer;
                        view["by"] = json!(closed.by);
                    }
                }
                WaitStatus::Superseded => view["status"] = json!("superseded"),
            }
            JsonRpcResponse::success(id, view)
        },
    )
}
