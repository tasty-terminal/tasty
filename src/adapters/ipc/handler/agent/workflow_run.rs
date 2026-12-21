//! `agent.workflow_submit` · `agent.workflow_delete`, 그리고 `agent.workflow_get`·`agent.workflow_list`
//! 의 저장된 workflow 실행(`w:<실행 id>`) 형식.

use serde_json::{Value, json};
use tasty_agent::task::RunView;
use tasty_agent::task::workflow::run::WorkflowSpec;
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::{JsonRpcRequest, JsonRpcResponse};

use super::super::memory::mark_durability;
use super::task_graph_view::{workflow_response, workflow_summary_json};
use super::{agent_err_to_response, now_ms, reply_task, workspace_id_param};
use crate::app::services::AppServices;
use crate::runtime::engine::engine_access::EngineMut;

/// workflow 실행을 검증하고 원자 묶음 하나로 접수한다. 검증에 실패하면 아무것도 남지 않는다.
/// job 열기는 접수 뒤의 판정이 한다. 요청의 멱등 키는 실행 머리의 `request_key` 로 남는다.
pub fn handle_workflow_submit(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    _caller: &CallerContext,
    id: Value,
    request: &JsonRpcRequest,
) -> JsonRpcResponse {
    let params = &request.params;
    let workspace_id = match workspace_id_param(params, &id) {
        Ok(w) => w,
        Err(e) => return e,
    };
    let Some(raw) = params.get("workflow") else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'workflow'");
    };
    let task = match params.get("task") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) => Some(name.as_str()),
        Some(_) => return JsonRpcResponse::invalid_params(id, "'task' must be a task name"),
    };
    let mut spec = match WorkflowSpec::from_json_for(raw, task) {
        Ok(spec) => spec,
        Err(e) => return agent_err_to_response(id, e),
    };
    let dry_run = request.method == "agent.workflow_validate";
    spec.created_by_surface = crate::adapters::ipc::handler::caller_surface_id(params);
    spec.request_key = request.idempotency_key.clone();
    spec.input_values = params.get("inputs").cloned();
    let scope = engine.task_scope.clone();
    reply_task(
        core,
        id,
        params,
        move |tx| tx.workflow_admit(&scope, workspace_id, spec.clone(), dry_run, now_ms()),
        move |core, id, plan| {
            let Some(plan) = plan else {
                return JsonRpcResponse::success(id, json!({"admission":"busy"}));
            };
            if dry_run {
                return JsonRpcResponse::success(
                    id,
                    json!({
                        "valid": true, "activated": false, "jobs": plan.jobs.len(),
                        "tasks": plan.tasks().count(), "warnings": plan.warnings,
                    }),
                );
            }
            let jobs: Vec<Value> = plan
                .jobs
                .iter()
                .map(|j| {
                    json!({
                        "id": j.id,
                        "needs": j.needs,
                        "start_when": j.start_when,
                        "graph_id": j.graph.graph_id,
                        "task_ids": j.graph.tasks.iter().map(|t| &t.id).collect::<Vec<_>>(),
                    })
                })
                .collect();
            mark_durability(
                core,
                JsonRpcResponse::success(
                    id,
                    json!({
                        "run_id": plan.run_id,
                        "id": format!("w:{}", plan.run_id),
                        "workspace_id": plan.workspace_id,
                        "name": plan.name,
                        "durability": plan.durability,
                        "request_key": plan.request_key,
                        "jobs": jobs,
                        "warnings": plan.warnings,
                    }),
                ),
            )
        },
    )
}

/// 종결된 workflow 실행을 통째로 지운다. `dry_run` 이면 지울 목록만 돌려준다.
pub fn handle_workflow_delete(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let workspace_id = match workspace_id_param(params, &id) {
        Ok(w) => w,
        Err(e) => return e,
    };
    let Some(run_id) = params.get("run_id").and_then(Value::as_str).map(run_id_of) else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'run_id'");
    };
    // 미리보기 인자는 빠지면 false 다. 다른 타입이면 실제 삭제로 넘기지 않고 거절한다.
    let dry_run = match params.get("dry_run") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return JsonRpcResponse::invalid_params(id, "'dry_run' must be a boolean"),
    };
    let scope = engine.task_scope.clone();
    reply_task(
        core,
        id,
        params,
        move |tx| tx.workflow_delete(&scope, workspace_id, &run_id, dry_run),
        move |core, id, report| {
            mark_durability(
                core,
                JsonRpcResponse::success(
                    id,
                    json!({
                        "run_id": report.run_id,
                        "deleted": report.deleted,
                        "jobs": report.jobs,
                        "dry_run": report.dry_run,
                    }),
                ),
            )
        },
    )
}

/// `w:<실행 id>` 와 실행 id 를 모두 받는다.
fn run_id_of(raw: &str) -> String {
    raw.strip_prefix("w:").unwrap_or(raw).to_string()
}

/// `agent.workflow_get` 의 실행 형식. 도출 그룹 응답에 job 층(`run`)을 더한다.
pub(super) fn reply_run_get(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    id: Value,
    params: &Value,
    workspaces: Vec<u32>,
    run_id: String,
    format: String,
) -> JsonRpcResponse {
    let scope = engine.task_scope.clone();
    reply_task(
        core,
        id,
        params,
        move |tx| {
            Ok(
                match tx.workflow_run_get(&scope, &workspaces, &run_id, now_ms())? {
                    Some((summary, tasks, run)) => {
                        let runner = tx.runner_status(&scope, summary.workspace_id);
                        Ok((summary, tasks, run, runner))
                    }
                    None => Err(run_id.clone()),
                },
            )
        },
        move |_, id, found| match found {
            Err(run_id) => {
                JsonRpcResponse::invalid_params(id, format!("unknown workflow id: w:{run_id}"))
            }
            Ok((summary, tasks, run, runner)) => with_run(
                workflow_response(
                    id,
                    &format,
                    &summary,
                    &tasks,
                    super::task::runner_status_value(&runner),
                ),
                &run,
            ),
        },
    )
}

fn with_run(mut resp: JsonRpcResponse, run: &RunView) -> JsonRpcResponse {
    if let Some(Value::Object(result)) = resp.result.as_mut() {
        result.insert(
            "run".to_string(),
            serde_json::to_value(run).unwrap_or(Value::Null),
        );
    }
    resp
}

/// `agent.workflow_list` 의 `request_key` 조회 조건.
pub(super) struct RunKeyQuery {
    pub workspaces: Vec<u32>,
    pub key: String,
    pub include_tasks: bool,
    /// 주면 그 surface 가 만든 task 가 있는 실행만 낸다(일반 목록과 같은 필터).
    pub created_by: Option<u32>,
}

/// `agent.workflow_list` 의 `request_key` 조회. 그 키로 접수한 실행의 요약만 낸다. 읽지 못해 그 키의 실행인지
/// 모르는 기록은 `unreadable` 에 싣는다. `created_by_surface` 필터는 그 기록에 적용하지 않는다.
pub(super) fn reply_runs_by_key(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    id: Value,
    params: &Value,
    query: RunKeyQuery,
) -> JsonRpcResponse {
    let RunKeyQuery {
        workspaces,
        key,
        include_tasks,
        created_by,
    } = query;
    let scope = engine.task_scope.clone();
    reply_task(
        core,
        id,
        params,
        move |tx| tx.workflow_run_summaries_by_request_key(&scope, &workspaces, &key),
        move |_, id, found: tasty_agent::task::RunsByKey| {
            let runs = match created_by {
                Some(surface) => tasty_agent::workflows_created_by(found.runs, surface),
                None => found.runs,
            };
            let rendered: Vec<Value> = runs
                .iter()
                .map(|s| workflow_summary_json(s, include_tasks))
                .collect();
            JsonRpcResponse::success(
                id,
                json!({
                    "total": rendered.len(),
                    "attention": runs.iter().flat_map(|w| &w.attention).collect::<Vec<_>>(),
                    "workflows": rendered,
                    "unreadable": found.unreadable,
                    "scope": "live_workspaces",
                }),
            )
        },
    )
}
