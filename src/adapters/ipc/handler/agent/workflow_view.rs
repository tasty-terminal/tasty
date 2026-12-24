//! workflow 실행의 조회 — `agent.workflow_list`·`get`·`report` 와 `agent.task_references`.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_task_runtime::TaskTx;
use tasty_workflow::Error;
use tasty_workflow_runtime::read;
use tasty_workflow_runtime::view::WorkflowRun;

use super::engine_call::{not_seen, reply_read};
use super::now_ms;
use super::task::runner_status_value;
use crate::adapters::ipc::handler::pipeline::params::optional_u32;
use crate::adapters::workflow_reports;
use crate::app::services::AppServices;
use crate::runtime::engine::engine_access::EngineMut;

fn task_runs<'a>(runs: impl IntoIterator<Item = &'a WorkflowRun>) -> BTreeSet<String> {
    let slots = runs
        .into_iter()
        .flat_map(|r| &r.jobs)
        .flat_map(|j| &j.slots);
    slots.filter_map(|s| s.task_run.clone()).collect()
}

/// `{request_key?, created_by_surface?, include_tasks?}`. 이 호스트의 실행 전부를 낸다.
pub fn handle_workflow_list(
    core: &AppServices,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let include_tasks = params
        .get("include_tasks")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let surface = match optional_u32(params, "created_by_surface", &id) {
        Ok(s) => s,
        Err(e) => return e,
    };
    // 문자열이 아닌 값을 무시하면 거르지 않은 목록이 나가므로 거절한다.
    let request_key = match params.get("request_key") {
        None | Some(Value::Null) => None,
        Some(Value::String(key)) => Some(key.clone()),
        Some(_) => return JsonRpcResponse::invalid_params(id, "'request_key' must be a string"),
    };
    let cards = core.tasks.cards();
    let undecided = core.workflows.undecided.clone();
    let by_key = request_key.is_some();
    reply_read(
        core,
        id,
        params,
        move |mem| {
            let mut found = match &request_key {
                Some(key) => {
                    // 접수를 정하는 중인 실행은 곧 거둬질 수 있어 있다고도 없다고도 하지 않는다. 읽는 사이에 정해져도
                    // 모르는 것으로 둔다.
                    let before = undecided.ids();
                    let mut found = read::by_request_key(&*mem, key)?;
                    let after = undecided.ids();
                    let open = |id: &String| before.contains(id) || after.contains(id);
                    let ids = found.runs.iter().map(|r| r.run_id.clone());
                    found.unreadable.extend(ids.filter(open));
                    found.runs.retain(|r| !open(&r.run_id));
                    found
                }
                None => read::list(&*mem)?,
            };
            if surface.is_some() {
                found.runs.retain(|r| r.created_by_surface == surface);
            }
            let tasks = if include_tasks {
                Some(cards.read(mem, &task_runs(&found.runs), now_ms())?)
            } else {
                None
            };
            Ok((found, tasks))
        },
        move |core, id, (mut found, tasks)| {
            // 한 제출의 실행을 찾는 물음이다. 없다는 답을 보고 부르는 쪽이 다시 제출할 수 있다.
            if by_key
                && found.runs.is_empty()
                && let Err(unknown) = not_seen(core, &id)
            {
                return unknown;
            }
            if tasks.is_none() {
                for run in &mut found.runs {
                    run.inputs = Value::Null;
                    run.jobs.iter_mut().for_each(|j| j.result = None);
                }
            }
            let mut reply = json!({
                "total": found.runs.len(),
                "workflows": found.runs,
                "unreadable": found.unreadable,
            });
            if let Some(tasks) = tasks {
                reply["task_runs"] = json!(tasks);
            }
            JsonRpcResponse::success(id, reply)
        },
    )
}

fn run_id_param(params: &Value, id: &Value) -> Result<String, JsonRpcResponse> {
    let found = params.get("run_id").and_then(Value::as_str);
    found
        .map(str::to_string)
        .ok_or_else(|| JsonRpcResponse::invalid_params(id.clone(), "Missing required 'run_id'"))
}

/// `{run_id, report?}`. `report` 가 참이면 위로 올리는 것과 같은 모양의 상태만 낸다.
pub fn handle_workflow_get(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let run_id = match run_id_param(params, &id) {
        Ok(run_id) => run_id,
        Err(e) => return e,
    };
    let as_report = match params.get("report") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(asked)) => *asked,
        Some(_) => return JsonRpcResponse::invalid_params(id, "'report' must be a boolean"),
    };
    if as_report {
        return reply_read(
            core,
            id,
            params,
            move |mem| {
                let change = read::change(&*mem, &run_id)?;
                let change = change.ok_or_else(|| Error::RunNotFound(run_id.clone()))?;
                let streams = workflow_reports::streams(&*mem, &change);
                Ok((change, streams))
            },
            |_, id, (change, streams)| {
                let report = workflow_reports::asked(change, streams);
                JsonRpcResponse::success(id, json!({ "report": report }))
            },
        );
    }
    let (tasks, scope) = (core.tasks.clone(), engine.task_scope.clone());
    reply_read(
        core,
        id,
        params,
        move |mem| {
            let run = read::run(&*mem, &run_id)?;
            let run = run.ok_or_else(|| Error::RunNotFound(run_id.clone()))?;
            let cards = tasks.cards().read(mem, &task_runs([&run]), now_ms())?;
            let runner = TaskTx::new(mem, &tasks).host_runner_status(&scope);
            Ok((run, cards, runner))
        },
        |_, id, (run, cards, runner)| {
            JsonRpcResponse::success(
                id,
                json!({
                    "workflow": run,
                    "task_runs": cards,
                    "runner": runner_status_value(&runner),
                }),
            )
        },
    )
}

/// `{run_id, slot?, attempt?, include_raw?}`. 자리마다 task 실행의 report 를 낸다.
pub fn handle_workflow_report(
    core: &AppServices,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let run_id = match run_id_param(params, &id) {
        Ok(run_id) => run_id,
        Err(e) => return e,
    };
    let attempt = match optional_u32(params, "attempt", &id) {
        Ok(a) => a,
        Err(e) => return e,
    };
    let slot = params
        .get("slot")
        .and_then(Value::as_str)
        .map(str::to_string);
    if attempt.is_some() && slot.is_none() {
        return JsonRpcResponse::invalid_params(id, "'attempt' needs 'slot'");
    }
    let include_raw = params
        .get("include_raw")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cards = core.tasks.cards();
    reply_read(
        core,
        id,
        params,
        move |mem| {
            let run = read::run(&*mem, &run_id)?;
            let run = run.ok_or_else(|| Error::RunNotFound(run_id.clone()))?;
            let mut known = false;
            let mut tasks = Vec::new();
            for job in &run.jobs {
                for at in &job.slots {
                    if slot.as_ref().is_some_and(|only| *only != at.id) {
                        continue;
                    }
                    known = true;
                    let Some(task_run) = &at.task_run else {
                        continue;
                    };
                    let report =
                        cards.report(mem, task_run, &at.id, attempt, include_raw, now_ms())?;
                    if let Some(Value::Object(mut report)) = report {
                        report.insert("slot".into(), json!(at.id));
                        report.insert("job".into(), json!(job.id));
                        tasks.push(Value::Object(report));
                    }
                }
            }
            if let Some(slot_id) = slot.clone().filter(|_| !known) {
                let run_id = run_id.clone();
                return Err(Error::SlotNotFound { run_id, slot_id }.into());
            }
            Ok((run, tasks))
        },
        |_, id, (run, tasks)| {
            JsonRpcResponse::success(id, json!({"workflow": run, "tasks": tasks}))
        },
    )
}

/// `{task_id}`. 그 task 정의를 고정한 실행. 정의를 지워도 되는지 보는 데 쓴다.
pub fn handle_task_references(
    core: &AppServices,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let Some(task_id) = params.get("task_id").and_then(Value::as_str) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'task_id'");
    };
    let task_id = task_id.to_string();
    reply_read(
        core,
        id,
        params,
        move |mem| Ok(read::runs_using_task(&*mem, &task_id)?),
        |_, id, runs| JsonRpcResponse::success(id, json!({ "runs": runs })),
    )
}
