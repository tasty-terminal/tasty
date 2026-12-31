//! workflow 실행을 만들고 바꾸는 명령 — `agent.workflow_submit`·`validate`·`cancel`·`retry`·`fill`·`delete`.

use serde_json::{Map, Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::{JsonRpcRequest, JsonRpcResponse};
use tasty_network_nodes::submit::FROM_BELOW;
use tasty_workflow::{Answering, CancelCause};

use super::super::memory::mark_durability;
use super::super::pipeline::deferred::CallerWatch;
use super::super::pipeline::idempotency;
use super::super::pipeline::params::read_int;
use super::engine_call::{refused_at, reply_engine, reply_in_thread};
use super::reject_workspace;
use crate::adapters::ipc::handler::caller_surface_id;
use crate::app::services::AppServices;
use crate::app::services::workflows::submission::{Origin, Outcome, Submitter, check};

/// `{workflow, inputs?, durability?, from_below?}`. 요청의 멱등 키는 실행의 `request_key` 로 남는다.
/// 이 호스트가 실행을 맡았고 러너가 꺼져 있으면 `warnings` 에 시작 명령을 안내한다. 마스터가 아래에서
/// 받은 제출은 멱등 키 대신 `from_below` 에 그 요청 키를 싣고, 답에는 `run_id` 만 있다.
pub fn handle_workflow_submit(
    core: &AppServices,
    _caller: &CallerContext,
    id: Value,
    request: &JsonRpcRequest,
) -> JsonRpcResponse {
    let params = &request.params;
    let Some(workflow) = params.get("workflow").cloned() else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'workflow'");
    };
    let answering = match read_answering(request, &id) {
        Ok(value) => value,
        Err(error) => return error,
    };
    let inputs = params.get("inputs").cloned().unwrap_or(Value::Null);
    if request.method == "agent.workflow_validate" {
        let own = core.workflows.clone();
        return reply_in_thread(
            core,
            id,
            "workflow-check",
            move || check(&own, &workflow, &inputs),
            |_, id, checked| JsonRpcResponse::success(id, checked),
        );
    }
    if let Err(refused) = accepts_submission(core, params, &id) {
        return refused;
    }
    match params.get(FROM_BELOW) {
        None => {}
        Some(Value::String(key)) if !key.is_empty() => {
            return take_from_below(core, id, request, key.clone(), workflow, inputs);
        }
        Some(_) => {
            let why = format!("'{FROM_BELOW}' must be the request key of a submission");
            return JsonRpcResponse::invalid_params(id, why);
        }
    }
    let (submitter, mut origin) = (Submitter::new(core), origin(request));
    origin.answering = answering;
    let (request_key, caller) = (origin.request_key.clone(), origin.caller.clone());
    let response = reply_in_thread(
        core,
        id,
        "workflow-submit",
        move || submitter.submit(&workflow, &inputs, origin),
        move |core, id, outcome| {
            submitted(core, id, outcome, |started| {
                json!({
                    "run_id": started.run_id,
                    "name": started.name,
                    "request_key": request_key,
                    "warnings": started.warnings,
                    "jobs": started.jobs,
                })
            })
        },
    );
    core.memory_replies().watch_parked(caller);
    response
}

fn read_answering(
    request: &JsonRpcRequest,
    id: &Value,
) -> Result<Option<Answering>, JsonRpcResponse> {
    let params = &request.params;
    let sessions = params.get("answerers");
    let delay = params.get("answer_handoff_ms");
    if sessions.is_none() && delay.is_none() {
        return Ok(None);
    }
    let invalid = |at: &str, message: String| {
        JsonRpcResponse::error_with_data(id.clone(), -32602, message, json!({"location": at}))
    };
    if request.method == "agent.workflow_validate" || params.get(FROM_BELOW).is_some() {
        return Err(invalid(
            "/answerers",
            "Only a local submission accepts answerer options".into(),
        ));
    }
    let mut answering = Answering::default();
    if let Some(sessions) = sessions {
        let table = sessions
            .as_object()
            .ok_or_else(|| invalid("/answerers", "Expected a role to session map".into()))?;
        for (role, value) in table {
            tasty_workflow::check_answerer(role).map_err(|why| invalid("/answerers", why))?;
            let location = format!("/answerers/{role}");
            if !value.is_object() {
                return Err(invalid(
                    &location,
                    "Expected an object with provider and surface_id".into(),
                ));
            }
            let session = serde_json::from_value(value.clone())
                .map_err(|e| invalid(&location, e.to_string()))?;
            answering.sessions.insert(role.clone(), session);
        }
    }
    if delay.is_some() {
        let Ok(Some(ms @ 1..)) = read_int::<u64>(params, "answer_handoff_ms") else {
            return Err(invalid(
                "/answer_handoff_ms",
                "Expected a positive integer in milliseconds".into(),
            ));
        };
        answering.handoff_after_ms = Some(ms);
    }
    Ok(Some(answering))
}

/// 넘긴 제출을 로컬 실행으로 바꾼 뒤에는, 그 전에 같은 키로 보관한 답(넘겼다는 답이나 거절)이 맞지 않는다. 버려서
/// 제출을 다시 가르게 한다. 실행을 만든 답은 그대로 둔다. 메모리만 읽는다.
pub(in super::super) fn drop_outdated_answer(
    core: &AppServices,
    caller: &CallerContext,
    request: &JsonRpcRequest,
) {
    if request.method != "agent.workflow_submit" {
        return;
    }
    if let Some(key) = &request.idempotency_key
        && matches!(core.submissions.local_run(key), Ok(Some(_)))
    {
        idempotency::drop_answer(caller, key, |answer| {
            let made = answer.result.as_ref().and_then(|r| r.get("run_id"));
            made.is_none()
        });
    }
}

fn take_from_below(
    core: &AppServices,
    id: Value,
    request: &JsonRpcRequest,
    key: String,
    workflow: Value,
    inputs: Value,
) -> JsonRpcResponse {
    let (submitter, caller) = (Submitter::new(core), CallerWatch::of(request));
    let watched = caller.clone();
    let response = reply_in_thread(
        core,
        id,
        "workflow-submit",
        move || submitter.take(key, &workflow, &inputs, caller),
        |core, id, outcome| submitted(core, id, outcome, |run_id| json!({ "run_id": run_id })),
    );
    core.memory_replies().watch_parked(watched);
    response
}

/// 제출의 답. 실행을 만들었으면 `reply` 가 만든 것이고, 넘겼으면 `run_id` 가 없는 `HandedOver` 다.
pub(super) fn submitted<T>(
    core: &AppServices,
    id: Value,
    outcome: Outcome<T>,
    reply: impl FnOnce(T) -> Value,
) -> JsonRpcResponse {
    match outcome {
        Outcome::Started(started) => {
            mark_durability(core, JsonRpcResponse::success(id, reply(started)))
        }
        Outcome::HandedOver(handed) => JsonRpcResponse::success(id, json!(handed)),
        Outcome::Busy(reason) => {
            JsonRpcResponse::success(id, json!({"admission": "busy", "reason": reason}))
        }
        Outcome::Unknown(why) => JsonRpcResponse::error_with_data(
            id,
            -32603,
            why,
            json!({"storage_failure": "other", "outcome": "unknown"}),
        ),
    }
}

pub(super) fn origin(request: &JsonRpcRequest) -> Origin {
    Origin {
        request_key: request.idempotency_key.clone(),
        // 만든 surface 는 기록용 부가 정보다. 없거나 틀린 값이면 기록하지 않고 요청은 받는다.
        surface: caller_surface_id(&request.params),
        caller: CallerWatch::of(request),
        from_below: false,
        taken_here: false,
        answering: None,
    }
}

/// 제출을 받을 수 있는 요청과 저장소인가. `durability` 를 적지 않으면 재시작 뒤에도 남는 저장소를 요구한다.
pub(super) fn accepts_submission(
    core: &AppServices,
    params: &Value,
    id: &Value,
) -> Result<(), JsonRpcResponse> {
    reject_workspace(params, id)?;
    match params.get("durability").map(|v| (v, v.as_str())) {
        None | Some((Value::Null, _) | (_, Some("required"))) => {}
        Some((_, Some("best_effort"))) => return Ok(()),
        Some(_) => {
            return Err(JsonRpcResponse::invalid_params(
                id.clone(),
                "'durability' must be \"required\" or \"best_effort\"",
            ));
        }
    }
    if core.tasks.store_durable() {
        return Ok(());
    }
    let cause = core.tasks.store_fallback();
    Err(JsonRpcResponse::error_with_data(
        id.clone(),
        -32602,
        "the memory store of this host does not survive a restart; submit with durability \
         \"best_effort\" to run anyway"
            .to_string(),
        json!({"location": "/durability", "store_durable": false, "cause": cause}),
    ))
}

fn text(params: &Value, key: &str, id: &Value) -> Result<String, JsonRpcResponse> {
    let found = params.get(key).and_then(Value::as_str).map(str::to_string);
    found.ok_or_else(|| {
        JsonRpcResponse::invalid_params(id.clone(), format!("Missing required '{key}'"))
    })
}

/// 취소와 재시도. `{run_id, slot}` 을 받고 그대로 돌려준다. 취소는 `slot` 이 없으면 실행 전체를 취소하고 `{run_id}` 를
/// 돌려준다. 재시도는 앞 자리 id 마다 그 출력 대신 읽을 값을
/// `outputs` 로 더 받는다. 취소는 맡긴 쪽이 실행을 멈추느라 보낸 것이면 `cause: "stopped"` 를 더 받는다.
pub fn handle_workflow_slot(
    core: &AppServices,
    _caller: &CallerContext,
    id: Value,
    request: &JsonRpcRequest,
) -> JsonRpcResponse {
    let params = &request.params;
    let retry = request.method == "agent.workflow_retry";
    let run_id = match text(params, "run_id", &id) {
        Ok(run_id) => run_id,
        Err(e) => return e,
    };
    let slot = match params.get("slot") {
        None | Some(Value::Null) if !retry => None,
        Some(Value::String(slot)) => Some(slot.clone()),
        None | Some(Value::Null) => {
            return JsonRpcResponse::invalid_params(id, "Missing required 'slot'");
        }
        Some(_) => return JsonRpcResponse::invalid_params(id, "'slot' must be a string"),
    };
    let outputs = match params.get("outputs").filter(|_| retry) {
        None => Map::new(),
        Some(Value::Object(outputs)) => outputs.clone(),
        Some(_) => return JsonRpcResponse::invalid_params(id, "'outputs' must be an object"),
    };
    let cause = match params.get("cause").filter(|_| !retry) {
        None => CancelCause::Requested,
        Some(cause) if cause == "stopped" => CancelCause::Stopped,
        Some(_) => return JsonRpcResponse::invalid_params(id, "'cause' must be \"stopped\""),
    };
    let engine = core.workflows.engine.clone();
    let (run, at) = (run_id.clone(), slot.clone());
    reply_engine(
        core,
        id,
        move |done| match at {
            Some(at) if retry => engine.retry_slot(run, at, outputs, done),
            Some(at) => engine.cancel_slot(run, at, cause, done),
            None => engine.cancel_run(run, cause, done),
        },
        move |core, id, result| match result {
            Ok(()) => {
                let mut reply = json!({ "run_id": run_id });
                if let Some(slot) = slot {
                    reply["slot"] = json!(slot);
                }
                mark_durability(core, JsonRpcResponse::success(id, reply))
            }
            Err(error) => refused_at(core, id, error, &run_id, slot.as_deref()),
        },
    )
}

/// 다른 곳에서 돈 자리가 끝난 모양을 채운다. `{run_id, inputs}` 를 받고 `run_id` 를 돌려준다. 그런 자리는
/// 네트워크가 이 머신에 맡긴 실행에만 있다.
pub fn handle_workflow_fill(
    core: &AppServices,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let run_id = match text(params, "run_id", &id) {
        Ok(run_id) => run_id,
        Err(e) => return e,
    };
    let Some(inputs) = params.get("inputs").cloned() else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'inputs'");
    };
    let engine = core.workflows.engine.clone();
    let run = run_id.clone();
    reply_engine(
        core,
        id,
        move |done| engine.fill(run, inputs, done),
        move |core, id, result| match result {
            Ok(()) => {
                let reply = json!({ "run_id": run_id });
                mark_durability(core, JsonRpcResponse::success(id, reply))
            }
            Err(error) => refused_at(core, id, error, &run_id, None),
        },
    )
}

/// 끝난 실행을 하위 실행과 함께 지운다. `dry_run` 이면 지울 목록만 돌려준다.
pub fn handle_workflow_delete(
    core: &AppServices,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let run_id = match text(params, "run_id", &id) {
        Ok(run_id) => run_id,
        Err(e) => return e,
    };
    // 미리보기 인자는 빠지면 false 다. 다른 타입이면 실제 삭제로 넘기지 않고 거절한다.
    let dry_run = match params.get("dry_run") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return JsonRpcResponse::invalid_params(id, "'dry_run' must be a boolean"),
    };
    let submitter = Submitter::new(core);
    let target = run_id.clone();
    reply_in_thread(
        core,
        id,
        "workflow-delete",
        move || Ok(submitter.delete(&target, dry_run)),
        move |core, id, deleted| match deleted {
            Ok(deleted) => {
                let reply = json!({"run_id": run_id, "deleted": deleted, "dry_run": dry_run});
                mark_durability(core, JsonRpcResponse::success(id, reply))
            }
            Err(error) => refused_at(core, id, error, &run_id, None),
        },
    )
}
