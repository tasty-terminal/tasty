//! `agent.workflow_submit` · `agent.workflow_delete`, 그리고 `agent.workflow_get`·`agent.workflow_list`
//! 의 저장된 workflow 실행(`w:<실행 id>`) 형식.

use serde_json::{Value, json};
use tasty_agent::AgentError;
use tasty_agent::pool::ElementSource;
use tasty_agent::task::RunView;
use tasty_agent::task::binding::{InputBinding, element_inputs};
use tasty_agent::task::workflow::run::WorkflowSpec;
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::{JsonRpcRequest, JsonRpcResponse};
use tasty_task_runtime::pool::{AcquireError, Moved, MovedAll, Owner, PoolManager};
use tasty_task_runtime::script_exec::ScriptStop;

use super::super::memory::mark_durability;
use super::task_graph_view::{workflow_response, workflow_summary_json};
use super::{agent_err_to_response, now_ms, reply_task};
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
    let workspace_id = match super::submit_workspace(core, params, &id) {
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
    // 풀 요소를 입력으로 받는 실행은 접수 전에 요소를 확인하거나 받아야 할 수 있다. 무엇을 받을지는 검증한
    // 계획에서 읽는다. 여기서는 그 길로 보낼지만 거칠게 가린다.
    let touches_elements = raw.to_string().contains("\"pool_element\"");
    if !dry_run {
        // 호스트 러너가 켜져 있으면 workflow workspace 의 러너 스레드가 돌게 한다.
        core.tasks.ensure_runner(&scope, workspace_id);
    }
    if !dry_run && touches_elements {
        return admit_with_elements(core, id, scope, workspace_id, spec);
    }
    reply_task(
        core,
        id,
        params,
        move |tx| tx.workflow_admit(&scope, workspace_id, spec.clone(), dry_run, now_ms()),
        move |core, id, plan| {
            super::with_legacy_notice(core, submit_response(core, id, Admitted::of(plan), dry_run))
        },
    )
}

/// 접수의 결과.
enum Admitted {
    Plan(Box<tasty_agent::task::WorkflowPlan>),
    /// 받을 수 있을 때만 받는 실행을 지금은 받지 못한다. 이유가 있으면 함께 답한다.
    Busy(Option<String>),
}

impl Admitted {
    fn of(plan: Option<tasty_agent::task::WorkflowPlan>) -> Self {
        plan.map_or(Self::Busy(None), |plan| Self::Plan(Box::new(plan)))
    }
}

/// 접수 전에 확보한 요소 하나: 계획 안의 task 자리와 입력 필드, 풀과 요소 id.
#[derive(Clone)]
struct Secured {
    task: usize,
    field: String,
    pool: String,
    element: String,
}

/// 요소를 확보하지 못한 이유.
enum NotSecured {
    /// 풀에서 받지 못했다.
    Pool(AcquireError),
    /// 넘기겠다고 한 요소를 터미널이 쥐고 있지 않다.
    NotHeld(String),
}

impl std::fmt::Display for NotSecured {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotSecured::Pool(error) => error.fmt(f),
            NotSecured::NotHeld(message) => f.write_str(message),
        }
    }
}

static ADMISSION_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// 검증한 계획에서, 접수 전에 확보해야 하는 요소의 출처를 읽는다. 터미널이 받아 둔 요소(`held`)는 어느
/// 실행이든 접수와 함께 task 로 옮긴다. 새로 받는 요소(`take`)는 받을 수 있을 때만 받는 task
/// (`metadata.workflow_admission` 이 `try`)의 것만 미리 받는다. 그 밖의 task 는 실행 차례에 받는다.
fn sources_to_secure(
    plan: &tasty_agent::task::WorkflowPlan,
) -> Result<Vec<(usize, String, ElementSource)>, String> {
    let mut wanted = Vec::new();
    for (index, task) in plan.tasks().enumerate() {
        let Some(contract) = &task.contract else {
            continue;
        };
        let tries = task.metadata["workflow_admission"] == "try";
        for (field, binding) in element_inputs(contract) {
            let source = match binding {
                InputBinding::Take { request } => ElementSource::Take(request.clone()),
                InputBinding::FromInput { source, .. } => {
                    let value = plan.inputs.get(&source.from_input).ok_or_else(|| {
                        format!("workflow input '{}' has no value", source.from_input)
                    })?;
                    ElementSource::from_value(value)?
                }
                _ => continue,
            };
            if tries || matches!(source, ElementSource::Held(_)) {
                wanted.push((index, field.clone(), source));
            }
        }
    }
    Ok(wanted)
}

/// 요소를 확보한다. 받지 못하면 이번에 확보한 것을 모두 되돌리고 그 이유를 돌려준다.
fn secure(
    pools: &PoolManager,
    holder: &Owner,
    wanted: Vec<(usize, String, ElementSource)>,
) -> Result<Vec<Secured>, NotSecured> {
    let stop = std::sync::Arc::new(ScriptStop::new());
    let mut secured: Vec<Secured> = Vec::new();
    for (task, field, source) in wanted {
        let got = match source {
            ElementSource::Take(request) => pools
                .acquire(
                    &request.take,
                    holder,
                    request.input.as_ref(),
                    None,
                    None,
                    &stop,
                )
                .map(|element| (request.take, element.id))
                .map_err(NotSecured::Pool),
            ElementSource::Held(held) => {
                match pools.try_take_from_terminal(&held.pool, &held.id, holder.clone()) {
                    Moved::Done(element) => Ok((held.pool, element.id)),
                    Moved::NotHeld => Err(NotSecured::NotHeld(format!(
                        "element '{}' of pool '{}' is not held by a terminal",
                        held.id, held.pool
                    ))),
                    // 접수 주인에게 옮기는 것은 파일을 바꾸지 않아 여기에 오지 않는다. 와도 요소는 그
                    // 터미널에 그대로 있다.
                    Moved::NotSaved => Err(NotSecured::Pool(AcquireError::Store(format!(
                        "element '{}' of pool '{}' was not taken over, the assignment record \
                         could not be written",
                        held.id, held.pool
                    )))),
                }
            }
        };
        match got {
            Ok((pool, element)) => secured.push(Secured {
                task,
                field,
                pool,
                element,
            }),
            Err(error) => {
                give_back(pools, holder, secured);
                return Err(error);
            }
        }
    }
    Ok(secured)
}

/// 확보한 요소를 되돌린다. 터미널이 쥐고 있던 것은 그 터미널로, 새로 받은 것은 풀로. 그 터미널이 그 사이
/// 사라졌으면(surface 가 닫혔거나 프로세스가 끝났거나 사용 시간이 다했다) 그 요소도 풀로 돌려준다. 배정 표
/// 파일을 쓰지 못하는 동안에도 살아 있는 터미널의 요소는 그 터미널의 것으로 돌아간다.
fn give_back(pools: &PoolManager, holder: &Owner, secured: Vec<Secured>) {
    for s in secured {
        if !pools.return_to_terminal(&s.pool, &s.element, holder) {
            tracing::warn!(
                "pool '{}': element '{}' secured for a workflow submit was not given back",
                s.pool,
                s.element
            );
        }
    }
}

/// 계획이 저장된 뒤에, 확보한 요소를 그 계획의 task 로 옮긴다. 배정 표 파일을 쓰는 일이라 계획을 저장하는
/// 본문 안에서는 하지 않는다(그 본문은 다시 실행될 수 있다). 한 번의 쓰기로 모두 옮기거나 하나도 옮기지
/// 않는다. 옮기지 못했으면 그 까닭을 돌려주고, 요소는 접수 주인이 쥔 그대로다. `tasks` 는 계획의 task id 를
/// 계획의 순서대로 적은 것이다.
fn connect(
    pools: &PoolManager,
    holder: &Owner,
    secured: &[Secured],
    (workspace_id, tasks): (u32, &[&String]),
) -> Result<(), String> {
    let not_connected = |s: &Secured, why: &str| {
        format!(
            "pool: element '{}' of pool '{}' was not connected to its task: {why}",
            s.element, s.pool
        )
    };
    // 옮길 것이 없으면 배정 표를 건드리지 않는다. 표를 쓸 수 없는 동안에도 미리 확보한 요소가 없는 제출은
    // 접수된다(그 task 는 실행할 차례에 대기 정책대로 받는다).
    if secured.is_empty() {
        return Ok(());
    }
    let mut moves = Vec::with_capacity(secured.len());
    for s in secured {
        let Some(task) = tasks.get(s.task) else {
            return Err(not_connected(s, "the plan has no such task"));
        };
        let to = Owner::task(workspace_id, task, &s.field);
        moves.push((s.pool.clone(), s.element.clone(), to));
    }
    match pools.transfer_all(holder, &moves) {
        MovedAll::Done => Ok(()),
        MovedAll::NotSaved => Err(secured.first().map_or_else(
            || "pool: the assignment record could not be written".to_string(),
            |s| not_connected(s, "the assignment record could not be written"),
        )),
        MovedAll::NotHeld(at) => Err(secured.get(at).map_or_else(
            || "pool: an element is no longer held for this submit".to_string(),
            |s| not_connected(s, "it is no longer held for this submit"),
        )),
    }
}

/// 요소를 입력으로 받는 실행의 접수. 계획을 검증해 확보할 요소를 읽고, 확보한 뒤에 접수하고, 계획이 저장된
/// 뒤에 그 task 로 요소를 옮긴다. 받을 수 있을 때만 받는 실행이 요소를 받지 못하면 접수하지 않고 `busy` 로 답한다. 풀
/// 스크립트는 오래 걸릴 수 있어 별도 스레드에서 한다.
fn admit_with_elements(
    core: &AppServices,
    id: Value,
    scope: tasty_task_runtime::TaskScope,
    workspace_id: u32,
    spec: WorkflowSpec,
) -> JsonRpcResponse {
    let (tx, rx) = std::sync::mpsc::channel::<Result<Admitted, AgentError>>();
    let (tasks, wake) = (core.tasks.clone(), core.reply_wake());
    let spawned = std::thread::Builder::new()
        .name("agent-pool-admission".into())
        .spawn(move || {
            let admitted = admit_in_thread(&tasks, scope, workspace_id, spec);
            // 호출자가 떠나 응답이 버려졌어도 접수한 실행과 옮긴 요소는 그대로다.
            if tx.send(admitted).is_err() {
                tracing::debug!("the caller of a workflow submit left before it was admitted");
            }
            wake();
        });
    if let Err(error) = spawned {
        return JsonRpcResponse::internal_error(
            id,
            format!("could not start the pool admission thread: {error}"),
        );
    }
    let reply_id = id.clone();
    core.reply_with_file(
        id,
        move || match rx.try_recv() {
            Ok(admitted) => Some(admitted),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(
                AgentError::InvalidArgument("the pool admission ended without a result".into()),
            )),
        },
        move |core, admitted| match admitted {
            Ok(admitted) => submit_response(core, reply_id, admitted, false),
            Err(error) => agent_err_to_response(reply_id, error),
        },
    )
}

fn admit_in_thread(
    tasks: &tasty_task_runtime::TaskService,
    scope: tasty_task_runtime::TaskScope,
    workspace_id: u32,
    spec: WorkflowSpec,
) -> Result<Admitted, AgentError> {
    let pools = tasks.pools().clone();
    let (dry_scope, dry_spec) = (scope.clone(), spec.clone());
    let checked = tasks.transact(move |tx| {
        tx.workflow_admit(&dry_scope, workspace_id, dry_spec.clone(), true, now_ms())
    })?;
    let Some(checked) = checked else {
        return Ok(Admitted::Busy(None));
    };
    let wanted = sources_to_secure(&checked).map_err(AgentError::InvalidArgument)?;
    let tries = checked
        .tasks()
        .any(|task| task.metadata["workflow_admission"] == "try");
    let holder = Owner::Admission {
        id: ADMISSION_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
    };
    let secured = match secure(&pools, &holder, wanted) {
        Ok(secured) => secured,
        // 받을 수 있을 때만 받는 실행은 거절하지 않고 지금은 받지 못한다고 답한다. 맡기는 쪽이 다른 머신을
        // 보거나, 이 머신에 그 풀이 없다는 것을 다음에 물을 때 안다.
        Err(error) if tries => return Ok(Admitted::Busy(Some(error.to_string()))),
        Err(NotSecured::Pool(AcquireError::Unavailable | AcquireError::TimedOut)) => {
            return Err(AgentError::InvalidArgument(
                "pool: no free element for the task".to_string(),
            ));
        }
        Err(error) => return Err(AgentError::InvalidArgument(format!("pool: {error}"))),
    };
    // 계획이 저장되면 그 task 가 러너에게 보인다. 요소는 저장된 뒤에 잇므로, 그 사이 러너가 요소를 스스로
    // 받으려 들지 않게 표지를 세운다. 요소를 다 잇거나 되돌린 뒤에 내린다. 미리 확보한 요소가 없으면 이을 것도
    // 물릴 것도 없어 표지를 세우지 않는다.
    let gate = (!secured.is_empty()).then(|| pools.admission_gate(workspace_id));
    let withdraw_scope = scope.clone();
    let admitted = tasks
        .transact(move |tx| tx.workflow_admit(&scope, workspace_id, spec.clone(), false, now_ms()));
    let admitted = match admitted {
        Ok(Some(plan)) => {
            let ids: Vec<&String> = plan.tasks().map(|task| &task.id).collect();
            let to = (plan.workspace_id, ids.as_slice());
            match connect(&pools, &holder, &secured, to) {
                Ok(()) => Ok(Admitted::Plan(Box::new(plan))),
                Err(reason) => {
                    // 요소를 잇지 못한 실행은 접수하지 않는다. 요소를 원래 주인(끝났으면 풀)에게 되돌리고, 저장한 실행을
                    // 없던 것으로 한다. 표지가 서 있어 그 사이 이 workspace 의 task 는 시작되지 않았다.
                    give_back(&pools, &holder, secured);
                    withdraw(tasks, &withdraw_scope, plan, reason, tries)
                }
            }
        }
        // 접수하지 못했다. 확보한 것을 모두 돌려준다.
        refused => {
            give_back(&pools, &holder, secured);
            refused.map(|_| Admitted::Busy(None))
        }
    };
    drop(gate);
    admitted
}

/// 요소를 잇지 못한 실행을 없던 것으로 하고 접수하지 못했다고 답한다. 받을 수 있을 때만 받는 실행이면 지금은
/// 받지 못한다는 답이다. 답은 저장소의 실제 상태로 정한다.
///
/// - 지웠으면 접수하지 못했다고 답한다.
/// - 지우는 요청이 실패했거나 결과를 모르면 그 실행이 저장돼 있는지 읽는다. 없으면(지워졌다) 접수하지 못했다고
///   답한다. 있으면 그 실행은 접수된 것이므로 접수했다고 답하고 `warnings` 에 그 사실을 싣는다. 요소는 이미
///   원래 주인(그 터미널의 배정이 끝났으면 풀)에게 돌아갔고, 그 task 는 실행할 차례에 binding 대로 스스로 받는다.
/// - 있는지도 읽지 못하면 어느 쪽으로도 답하지 않고 그 저장 오류로 답한다.
fn withdraw(
    tasks: &tasty_task_runtime::TaskService,
    scope: &tasty_task_runtime::TaskScope,
    mut plan: tasty_agent::task::WorkflowPlan,
    reason: String,
    tries: bool,
) -> Result<Admitted, AgentError> {
    let (in_scope, workspace_id, run_id) = (scope.clone(), plan.workspace_id, plan.run_id.clone());
    let withdrawn = tasks.transact(move |tx| {
        tx.workflow_withdraw(&in_scope, workspace_id, &run_id)
            .map(drop)
    });
    let error = match withdrawn {
        Ok(()) => return not_admitted(reason, tries),
        Err(error) => error,
    };
    let (in_scope, run_id) = (scope.clone(), plan.run_id.clone());
    let stored = tasks.transact(move |tx| tx.workflow_run_stored(&in_scope, workspace_id, &run_id));
    match stored {
        Ok(false) => not_admitted(reason, tries),
        Err(unread) => {
            tracing::warn!(
                "workflow run {}: its elements were not connected ({reason}), the withdrawal \
                 failed ({error}) and the run could not be read: {unread}",
                plan.run_id
            );
            Err(unread)
        }
        Ok(true) => {
            tracing::warn!(
                "workflow run {} stays admitted: its elements were not connected ({reason}) and \
                 the run could not be withdrawn: {error}",
                plan.run_id
            );
            plan.warnings.push(format!(
                "{reason}; the run could not be withdrawn ({error}), its tasks take their \
                 elements when they are dispatched"
            ));
            Ok(Admitted::Plan(Box::new(plan)))
        }
    }
}

fn not_admitted(reason: String, tries: bool) -> Result<Admitted, AgentError> {
    if tries {
        Ok(Admitted::Busy(Some(reason)))
    } else {
        Err(AgentError::InvalidArgument(reason))
    }
}

fn submit_response(
    core: &AppServices,
    id: Value,
    admitted: Admitted,
    dry_run: bool,
) -> JsonRpcResponse {
    let plan = match admitted {
        Admitted::Plan(plan) => plan,
        Admitted::Busy(None) => {
            return JsonRpcResponse::success(id, json!({"admission": "busy"}));
        }
        Admitted::Busy(Some(reason)) => {
            return JsonRpcResponse::success(id, json!({"admission": "busy", "reason": reason}));
        }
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
}

/// 종결된 workflow 실행을 통째로 지운다. `dry_run` 이면 지울 목록만 돌려준다.
pub fn handle_workflow_delete(
    core: &AppServices,
    engine: &mut EngineMut<'_>,
    _caller: &CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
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
        move |tx| {
            // 실행은 id 만으로 찾는다. 지정한 workspace 가 지금 없어도 지울 수 있다.
            // 없는 실행은 저장 단위가 `run_not_found` 로 거절한다. 그때 workspace 는 쓰이지 않는다.
            let workspace_id = tx.run_workspace(&run_id)?.unwrap_or_default();
            tx.workflow_delete(&scope, workspace_id, &run_id, dry_run)
        },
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
    requested: Option<u32>,
    run_id: String,
    format: String,
) -> JsonRpcResponse {
    let scope = engine.task_scope.clone();
    reply_task(
        core,
        id,
        params,
        move |tx| {
            let workspaces = super::designated_workspaces(tx, &scope, requested)?;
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
    /// 요청이 지정한 workspace. 없으면 호스트 전체에서 찾는다.
    pub requested: Option<u32>,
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
        requested,
        key,
        include_tasks,
        created_by,
    } = query;
    let scope = engine.task_scope.clone();
    reply_task(
        core,
        id,
        params,
        move |tx| {
            let workspaces = super::designated_workspaces(tx, &scope, requested)?;
            tx.workflow_run_summaries_by_request_key(&scope, &workspaces, &key)
        },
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
                    "scope": "host",
                }),
            )
        },
    )
}

#[cfg(test)]
#[path = "tests/workflow_admit_elements_tests.rs"]
mod admit_elements_tests;
