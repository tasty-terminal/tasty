//! task 실행 하나에 대한 명령과 조회. `id` 는 모두 task 실행 id 다.

use std::collections::BTreeSet;

use crate::adapters::ipc::handler::pipeline::params::{self, p_try};
use crate::runtime::engine::engine_access::EngineMut;
use serde_json::{Map, Value, json};

use crate::app::services::AppServices;
use crate::app::services::workflows::submission::{Outcome, Submitter};
use crate::app::services::workflows::wait_engine;
use tasty_agent::task::agent::{closes_session, session_value};
use tasty_agent::task::{Completion, CompletionOutcome};
use tasty_agent::{AgentError, TaskResult, TaskState};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::{JsonRpcRequest, JsonRpcResponse};
use tasty_memory::MemoryStorage;
use tasty_task_runtime::TaskTx;
use tasty_task_runtime::run_card::TaskRunCard;
use tasty_workflow::{CancelCause, Error};
use tasty_workflow_runtime::read;

use super::super::memory::mark_durability;
use super::engine_call::{ReadError, refused_at, reply_in_thread, reply_read};
use super::workflow_run::{accepts_submission, origin, submitted};
use super::{now_ms, reply_task, task_id_param};

/// `{task: {내용} | <task id>, inputs?, durability?}`. 그 task 하나만 실행하는 workflow 를 제출한다.
pub fn handle_task_create(
    core: &AppServices,
    _caller: &CallerContext,
    id: Value,
    request: &JsonRpcRequest,
) -> JsonRpcResponse {
    let params = &request.params;
    if let Err(refused) = accepts_submission(core, params, &id) {
        return refused;
    }
    let task = match params.get("task") {
        Some(task @ (Value::String(_) | Value::Object(_))) => task.clone(),
        _ => {
            return JsonRpcResponse::invalid_params(
                id,
                "'task' must be the id of a stored task or the content of one",
            );
        }
    };
    let inputs = params.get("inputs").cloned().unwrap_or(Value::Null);
    let (submitter, origin) = (Submitter::new(core), origin(request));
    let caller = origin.caller.clone();
    let response = reply_in_thread(
        core,
        id,
        "task-create",
        move || {
            let workflow = submitter.single(&task)?;
            Ok(match submitter.submit(&workflow, &inputs, origin)? {
                Outcome::Started(run) => Outcome::Started(submitter.single_slot(&run.run_id)?),
                Outcome::HandedOver(handed) => Outcome::HandedOver(handed),
                Outcome::Busy(reason) => Outcome::Busy(reason),
                Outcome::Unknown(why) => Outcome::Unknown(why),
            })
        },
        |core, id, created| submitted(core, id, created, |created| created),
    );
    core.memory_replies().watch_parked(caller);
    response
}

/// 이 호스트의 task 실행 전부를 만든 순서로 낸다.
pub fn handle_task_list(
    core: &AppServices,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let cards = core.tasks.cards();
    reply_read(
        core,
        id,
        params,
        move |mem| Ok(cards.read_all(mem, now_ms())?),
        |_, id, cards| {
            let mut tasks: Vec<TaskRunCard> = cards.into_values().collect();
            tasks.sort_by(|a, b| (a.created_at, &a.run_id).cmp(&(b.created_at, &b.run_id)));
            JsonRpcResponse::success(id, json!({"total": tasks.len(), "tasks": tasks}))
        },
    )
}

/// 러너가 꺼져 있어도 저장소를 조회해 실제 작업 수를 반환한다.
/// 조회 실패 시 카운트는 0이 아니라 null이며 store_error에 원인이 담긴다.
/// list_failures는 러너의 연속 조회 실패 횟수다. 스레드가 살아 있어도 작업이 진행되지 않을 수 있다.
pub(super) fn runner_status_value(status: &tasty_task_runtime::RunnerStatus) -> Value {
    json!({
        "running": status.running,
        "crashed": status.crashed,
        "state": status.state(),
        "ready_count": status.ready_count,
        "running_count": status.running_count,
        "store_error": status.store_error,
        "list_failures": status.list_failures,
    })
}

/// `{id}`. 실행의 보기, 그 실행이 든 workflow 의 자리, 확정된 출력과 세션.
pub fn handle_task_get(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let task_run = match task_id_param(params, &id) {
        Ok(t) => t,
        Err(e) => return e,
    };
    let (tasks, scope) = (core.tasks.clone(), engine.task_scope.clone());
    reply_read(
        core,
        id,
        params,
        move |mem| {
            let missing = || ReadError::Task(AgentError::TaskNotFound(task_run.clone()));
            let ids = BTreeSet::from([task_run.clone()]);
            let card = tasks.cards().read(mem, &ids, now_ms())?.remove(&task_run);
            let card = card.ok_or_else(missing)?;
            let slot = read::slot_of(&*mem, &task_run)?;
            let found = TaskTx::new(mem, &tasks).task_get_with_revision(&scope, &task_run)?;
            let (task, revision) = found.ok_or_else(missing)?;
            let output = task
                .typed_result
                .as_ref()
                .filter(|r| r.has_output && task.state == TaskState::Succeeded)
                // int64 를 문자열로 낸다. 숫자를 f64 로 읽는 쪽에서도 값이 바뀌지 않는다.
                .map(|r| r.output.to_wire());
            // 끝나면 닫는 세션은 다른 실행이 쓸 수 없다.
            let session = (!closes_session(&task))
                .then(|| session_value(&task))
                .flatten();
            let mut reply = json!({
                "task": card,
                "workflow": slot.map(|s| json!({"run_id": s.run_id, "slot": s.slot_id})),
                "revision": revision,
                "output": output,
                "session": session,
            });
            if let Some(wait) = tasty_agent::task::input_wait::awaiting_view(&task, now_ms()) {
                reply["task"]["awaiting_input"] = wait;
            }
            Ok(reply)
        },
        |_, id, reply| JsonRpcResponse::success(id, reply),
    )
}

/// 그 자리의 지금 task 실행. 아직 요청하지 않았으면 없다.
pub(super) fn task_run_at(
    mem: &dyn MemoryStorage,
    at: &read::SlotAddress,
) -> Result<Option<String>, Error> {
    let run = read::run(mem, &at.run_id)?;
    let mut slots = run.into_iter().flat_map(|r| r.jobs).flat_map(|j| j.slots);
    Ok(slots.find(|s| s.id == at.slot_id).and_then(|s| s.task_run))
}

/// 그 task 실행이 든 자리에 명령하고, 명령한 뒤의 보기로 답한다. 재시도는 자리에서 그 실행을 떼고 새로
/// 요청할 수 있으므로 자리의 지금 실행을 보인다.
fn command_slot(core: &AppServices, id: Value, params: &Value, retry: bool) -> JsonRpcResponse {
    let task_run = match task_id_param(params, &id) {
        Ok(t) => t,
        Err(e) => return e,
    };
    let (memory, tasks) = (core.memory_access().clone(), core.tasks.clone());
    let engine = core.workflows.engine.clone();
    let not_found = task_run.clone();
    reply_in_thread(
        core,
        id,
        "task-command",
        move || {
            let lost = |e: tasty_memory::writer::Blocked| Error::Store(e.to_string());
            let asked = task_run.clone();
            let slot = memory
                .run_blocking(0, move |mem| read::slot_of(&*mem, &asked))
                .map_err(lost)??;
            let Some(slot) = slot else {
                return Ok(None);
            };
            let (run_id, slot_id) = (slot.run_id.clone(), slot.slot_id.clone());
            let done = wait_engine(|done| {
                if retry {
                    engine.retry_slot(run_id, slot_id, Map::new(), done);
                } else {
                    engine.cancel_slot(run_id, slot_id, CancelCause::Requested, done);
                }
            });
            if let Err(error) = done {
                return Ok(Some(Err((error, slot))));
            }
            let at = slot.clone();
            let card = memory
                .run_blocking(0, move |mem| {
                    let shown = if retry {
                        task_run_at(&*mem, &at)?
                    } else {
                        Some(task_run.clone())
                    };
                    let Some(shown) = shown else {
                        return Ok(None);
                    };
                    let ids = BTreeSet::from([shown.clone()]);
                    let cards = tasks.cards().read(mem, &ids, now_ms());
                    let mut cards = cards.map_err(|e| Error::Tasks(e.to_string()))?;
                    Ok::<_, Error>(cards.remove(&shown))
                })
                .map_err(lost)??;
            let reply = json!({"task": card, "run_id": slot.run_id, "slot": slot.slot_id});
            Ok(Some(Ok(reply)))
        },
        move |core, id, done| match done {
            Some(Ok(reply)) => mark_durability(core, JsonRpcResponse::success(id, reply)),
            Some(Err((error, at))) => refused_at(core, id, error, &at.run_id, Some(&at.slot_id)),
            None => super::agent_err_to_response(id, AgentError::TaskNotFound(not_found)),
        },
    )
}

pub fn handle_task_cancel(
    core: &AppServices,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    command_slot(core, id, params, false)
}

pub fn handle_task_retry(
    core: &AppServices,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    command_slot(core, id, params, true)
}

/// 생략 시 기본 대기 시간은 10분이다. 측정으로 정한 값은 아니므로 사용 경험에 따라 재검토한다.
/// timeout_ms를 명시적으로 0으로 지정하면 무한 대기한다.
pub const DEFAULT_TASK_AWAIT_TIMEOUT_MS: u64 = 600_000;

pub fn await_task_blocking(
    awaiter: &tasty_task_runtime::TaskAwaiter,
    rpc_id: Value,
    params: &Value,
) -> JsonRpcResponse {
    use tasty_task_runtime::task_waker::AwaitOutcome;

    let task_id = match task_id_param(params, &rpc_id) {
        Ok(t) => t,
        Err(e) => return e,
    };
    let timeout_ms = Some(
        p_try!(params::opt_int::<u64>(params, "timeout_ms", &rpc_id))
            .unwrap_or(DEFAULT_TASK_AWAIT_TIMEOUT_MS),
    );
    let outcome = awaiter.await_terminal(&task_id, timeout_ms);
    match outcome {
        AwaitOutcome::Terminal(snap) => {
            let mut resp = json!({
                "outcome": "terminal",
                "state": snap.state.name(),
            });
            if let Some(r) = snap.result {
                resp["result"] = serde_json::to_value(r).unwrap_or(Value::Null);
            }
            if let Some(attempt_id) = snap.attempt_id {
                resp["attempt_id"] = Value::from(attempt_id);
            }
            if let Some(revision) = snap.revision {
                resp["revision"] = Value::from(revision);
            }
            JsonRpcResponse::success(rpc_id, resp)
        }
        AwaitOutcome::TimedOut => {
            JsonRpcResponse::success(rpc_id, json!({ "outcome": "timed_out" }))
        }
        AwaitOutcome::NotFound => {
            JsonRpcResponse::success(rpc_id, json!({ "outcome": "not_found" }))
        }
    }
}

/// 메인 루프를 막지 않도록 워커에서 완료를 기다린다.
/// 호출자가 호스트 작업 범위의 대기 계약을 넘긴다.
pub(crate) fn spawn_task_await(
    awaiter: tasty_task_runtime::TaskAwaiter,
    rpc_id: Value,
    params: Value,
    response_tx: &std::sync::mpsc::SyncSender<JsonRpcResponse>,
) {
    let response_tx = response_tx.clone();
    std::thread::spawn(move || {
        let resp = await_task_blocking(&awaiter, rpc_id, &params);
        tasty_ipc::server::send_response(&response_tx, resp);
    });
}

/// 호스트 러너를 시작·중지하거나 상태를 조회한다. 러너는 호스트에 하나이고 workspace 를 받지 않는다.
/// 이미 시작/중지된 경우는 그대로 둔다.
/// stop 은 정지를 요청하고 바로 응답한다. 러너가 아직 끝나지 않았으면 `state` 가 `stopping` 이다.
/// 상태 조회 실패 시 카운트는 null이고 store_error에 원인을 담는다.
pub fn handle_task_run(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let action = params
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("status");
    match action {
        // 켜는 일은 요청을 받은 자리에서 끝낸다. 그래야 답이 오기 전에 온 제출이 러너를 얻고, 답이 오기 전에
        // 온 stop 이 뒤늦은 시작에 덮이지 않는다.
        "start" => {
            core.tasks.host_runner_start(engine.task_scope);
        }
        "stop" => {
            // 메인 스레드에서 러너 join 을 기다리지 않는다. 러너 tick 은 Custom dispatch 마다 메인 스레드의
            // 응답을 기다리므로, 여기서 기다리면 서로를 기다린다. poll 은 끝난 worker 만 join 하는
            // 비차단 확인이라, 이미 끝난 worker(crash 포함)는 여기서 회수되어 응답이 stopped 가 된다.
            // 아직 도는 worker 는 끝날 때까지 state "stopping" 이고 메인 루프의 poll_runner_stops 가 회수한다.
            core.tasks.host_runner_stop(engine.task_scope).poll();
        }
        "status" => {}
        other => {
            return JsonRpcResponse::invalid_params(
                id,
                format!("invalid 'action': {other} (expected start|stop|status)"),
            );
        }
    }
    let scope = engine.task_scope.clone();
    reply_task(
        core,
        id,
        params,
        move |tx| Ok(tx.host_runner_status(&scope)),
        |_, id, status| JsonRpcResponse::success(id, runner_status_value(&status)),
    )
}

/// 외부에서 작업 결과를 보고하는 진입점. 러너도 같은 완료 경로([`TaskStore::complete`])를 쓴다.
/// 결과와 종결을 한 번에 기록하므로 인자가 틀리면 아무것도 쓰지 않는다. 같은 회차에 같은 보고를
/// 다시 내면 `duplicate: true` 로 같은 응답을 돌려준다.
///
/// [`TaskStore::complete`]: tasty_agent::TaskStore::complete
pub fn handle_task_set_result(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let task_id = match task_id_param(params, &id) {
        Ok(t) => t,
        Err(e) => return e,
    };
    let state_str = match params.get("state").and_then(|v| v.as_str()) {
        Some(s) => s.to_string(),
        None => {
            return JsonRpcResponse::invalid_params(id, "Missing 'state' ('succeeded' | 'failed')");
        }
    };
    let exit_code = p_try!(
        params::read_signed::<i32>(params, "exit_code")
            .map_err(|msg| JsonRpcResponse::invalid_params(id.clone(), msg))
    );
    let output = params.get("output").cloned();
    let error = params
        .get("error")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let attempt_id = match params.get("attempt_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(a)) => Some(a.clone()),
        Some(_) => return JsonRpcResponse::invalid_params(id, "'attempt_id' must be a string"),
    };
    let outcome = match state_str.as_str() {
        "succeeded" => CompletionOutcome::Succeeded,
        "failed" => CompletionOutcome::Failed {
            error: error.clone().unwrap_or_else(|| "(unspecified)".to_string()),
        },
        other => {
            return JsonRpcResponse::invalid_params(
                id,
                format!("invalid 'state': {other} (expected 'succeeded' or 'failed')"),
            );
        }
    };
    let completion = Completion {
        attempt_id,
        result: TaskResult {
            exit_code,
            output,
            error,
        },
        outcome,
        // 외부 보고는 본 작업의 결과다. 후처리가 있으면 이 보고 뒤에 후처리가 실행된다.
        postprocess: None,
        main_copy_dropped: false,
    };

    let scope = engine.task_scope.clone();
    reply_task(
        core,
        id,
        params,
        move |tx| tx.task_complete(&scope, &task_id, completion.clone(), now_ms()),
        |core, id, receipt| {
            mark_durability(
                core,
                JsonRpcResponse::success(
                    id,
                    json!({
                        "task": receipt.task,
                        "duplicate": receipt.duplicate,
                    }),
                ),
            )
        },
    )
}
