//! `tasty agent ...` CLI → JsonRpcRequest 매핑.

mod workflow;

use crate::commands::{AgentCommands, ReportCommands};
use crate::format::graph_table::ipc_format;
use workflow::{Source, text_inputs, workflow_submit};
pub(crate) use workflow::{read_json_file, workflow_submit_key};

pub(super) fn agent_command_to_method_params(
    command: &AgentCommands,
) -> (&'static str, serde_json::Value) {
    use AgentCommands::*;
    match command {
        TaskCreate {
            name,
            command: cmd_spec,
            depends_on,
            on_failure,
            metadata,
            reserved_for_fallback,
        } => build_task_create_params(
            name,
            cmd_spec,
            depends_on,
            on_failure,
            metadata.as_deref(),
            *reserved_for_fallback,
        ),
        TaskGraphSubmit { graph, dry_run } => build_task_graph_params(graph, *dry_run),
        TaskList {
            workspace_id,
            state,
            ..
        } => {
            let mut p = serde_json::json!({});
            if let Some(w) = workspace_id {
                p["workspace_id"] = serde_json::Value::from(*w);
            }
            // 구 호스트와의 단일값 호환을 위해 하나면 문자열, 여러 개면 배열로 보낸다.
            // 배열을 모르는 구 호스트는 다중값 필터를 적용하지 않고 전체를 반환한다.
            match state.len() {
                0 => {}
                1 => p["state"] = serde_json::Value::String(state[0].clone()),
                _ => {
                    p["state"] = serde_json::Value::Array(
                        state
                            .iter()
                            .map(|s| serde_json::Value::String(s.clone()))
                            .collect(),
                    );
                }
            }
            ("agent.task_list", p)
        }
        TaskGet { id, .. } => ("agent.task_get", serde_json::json!({ "id": id })),
        TaskAwait { id, timeout_ms } => {
            let mut p = serde_json::json!({ "id": id });
            if let Some(t) = timeout_ms {
                p["timeout_ms"] = serde_json::Value::from(*t);
            }
            ("agent.task_await", p)
        }
        TaskCancel { id } => ("agent.task_cancel", serde_json::json!({ "id": id })),
        TaskRetry {
            id,
            reset_downstream,
        } => (
            "agent.task_retry",
            serde_json::json!({
                "id": id,
                "reset_downstream": *reset_downstream,
            }),
        ),
        TaskGraph {
            workspace_id,
            format,
        } => {
            let mut p = serde_json::json!({ "format": ipc_format(format) });
            if let Some(w) = workspace_id {
                p["workspace_id"] = serde_json::Value::from(*w);
            }
            ("agent.task_graph", p)
        }
        WorkflowList {
            workspace_id,
            include_tasks,
            request_key,
        } => {
            let mut p = serde_json::json!({ "include_tasks": *include_tasks });
            if let Some(w) = workspace_id {
                p["workspace_id"] = serde_json::Value::from(*w);
            }
            if let Some(k) = request_key {
                p["request_key"] = serde_json::Value::from(k.as_str());
            }
            ("agent.workflow_list", p)
        }
        WorkflowSubmit {
            dry_run,
            file,
            inputs,
            json_inputs,
            file_inputs,
            pool_inputs,
            element_inputs,
            task,
            ..
        } => workflow_submit(
            *dry_run,
            Source::File(file),
            &text_inputs(inputs, file_inputs),
            &with_element_inputs(json_inputs, pool_inputs, element_inputs),
            task.as_deref(),
        ),
        WorkflowRun {
            dry_run,
            definition,
            inputs,
            json_inputs,
            file_inputs,
            pool_inputs,
            element_inputs,
            task,
            ..
        } => workflow_submit(
            *dry_run,
            Source::Stored(definition),
            &text_inputs(inputs, file_inputs),
            &with_element_inputs(json_inputs, pool_inputs, element_inputs),
            task.as_deref(),
        ),
        WorkflowDefSave { .. } | WorkflowDefList | WorkflowDefDelete { .. } => {
            unreachable!("workflow-def commands run locally")
        }
        TaskDefSave { .. } | TaskDefList | TaskDefGet { .. } | TaskDefDelete { .. } => {
            unreachable!("task-def commands run locally")
        }
        WorkflowDelete { run_id, dry_run } => (
            "agent.workflow_delete",
            serde_json::json!({
                "run_id": run_id,
                "dry_run": *dry_run,
            }),
        ),
        WorkflowGet {
            id,
            workspace_id,
            format,
        } => {
            let mut p = serde_json::json!({ "id": id, "format": ipc_format(format) });
            if let Some(w) = workspace_id {
                p["workspace_id"] = serde_json::Value::from(*w);
            }
            ("agent.workflow_get", p)
        }
        WorkflowReport {
            workflow,
            workspace_id,
            task,
            attempt,
            include_raw,
        } => workflow_report_params(
            workflow,
            *workspace_id,
            task.as_deref(),
            *attempt,
            *include_raw,
        ),
        Report { command } => report_params(command),
        TaskRun { action } => (
            "agent.task_run",
            serde_json::json!({ "action": action.as_str() }),
        ),
        TaskSetResult {
            id,
            state,
            output,
            error,
            exit_code,
            attempt_id,
        } => (
            "agent.task_set_result",
            task_set_result_params(
                id,
                state,
                output.as_deref(),
                error.as_deref(),
                *exit_code,
                attempt_id.as_deref(),
            ),
        ),
        TaskSubmit {
            workspace_id,
            id,
            attempt_id,
            token,
            output,
        } => (
            "agent.task_submit_result",
            serde_json::json!({
                "workspace_id": *workspace_id,
                "id": id,
                "attempt_id": attempt_id,
                "token": token,
                "output": parse_inline_or_file_json(output, "--output"),
            }),
        ),
        TaskAnswer {
            id,
            wait_id,
            choice,
            comment,
            answer,
            text,
        } => (
            "agent.task_answer",
            task_answer_params(
                id,
                wait_id,
                choice.as_deref().zip(Some(comment.as_deref())),
                answer.as_deref(),
                text.as_deref(),
            ),
        ),
        TaskAwaitInput {
            address,
            workspace_id,
            id,
            attempt_id,
            token,
            prompt,
            choices,
            timeout_ms,
            ..
        } => {
            let mut p = match (workspace_id, id, attempt_id, token) {
                (Some(workspace_id), Some(id), Some(attempt_id), Some(token)) => {
                    serde_json::json!({
                        "workspace_id": *workspace_id,
                        "id": id,
                        "attempt_id": attempt_id,
                        "token": token,
                    })
                }
                _ => task_input_address_params(address.as_deref()),
            };
            task_input_question(&mut p, prompt, choices, *timeout_ms);
            ("agent.task_await_input", p)
        }
        TaskDelete { id, cascade, force } => (
            "agent.task_delete",
            serde_json::json!({
                "id": id,
                "cascade": *cascade,
                "force": *force,
            }),
        ),
        TaskPurge {
            workspace_id,
            states,
            older_than_ms,
            dry_run,
        } => {
            if states.is_empty() && older_than_ms.is_none() {
                crate::out::errln!("{}", tasty_i18n::t("cli.agent.purge_filter_required"));
                std::process::exit(1);
            }
            let mut p = serde_json::json!({
                "workspace_id": *workspace_id,
                "dry_run": *dry_run,
            });
            if !states.is_empty() {
                p["states"] = serde_json::Value::Array(
                    states
                        .iter()
                        .map(|s| serde_json::Value::String(s.clone()))
                        .collect(),
                );
            }
            if let Some(t) = older_than_ms {
                p["older_than_ms"] = serde_json::Value::from(*t);
            }
            ("agent.task_purge", p)
        }
        BarrierCreate {
            name,
            count_required,
            timeout_ms,
        } => {
            let mut p = serde_json::json!({
                "name": name,
                "count_required": *count_required,
            });
            if let Some(t) = timeout_ms {
                p["timeout_ms"] = serde_json::Value::from(*t);
            }
            ("agent.barrier_create", p)
        }
        BarrierSignal { name } => ("agent.barrier_signal", serde_json::json!({ "name": name })),
        BarrierAwait { name } => ("agent.barrier_await", serde_json::json!({ "name": name })),
        BarrierState { name } => ("agent.barrier_state", serde_json::json!({ "name": name })),
        BarrierList => ("agent.barrier_list", serde_json::json!({})),
        BarrierDelete { name } => ("agent.barrier_delete", serde_json::json!({ "name": name })),
        BudgetReserve { .. }
        | BudgetGet { .. }
        | BudgetRelease { .. }
        | BudgetList
        | BudgetSet { .. } => budget_command_params(command),
        PoolDefSave { .. } | PoolDefList | PoolDefDelete { .. } => {
            unreachable!("pool-def commands run locally")
        }
        PoolList { .. } | PoolAcquire { .. } | PoolRelease { .. } | PoolClearFault { .. } => {
            pool_command_params(command)
        }
        TaskReduce {
            workspace_id,
            inputs,
            strategy,
            extract_path,
        } => {
            if inputs.is_empty() {
                crate::out::errln!("{}", tasty_i18n::t("cli.agent.inputs_empty"));
                std::process::exit(1);
            }
            let strategy_val = parse_reducer_strategy(strategy);
            let mut params = serde_json::json!({
                "workspace_id": *workspace_id,
                "inputs": inputs,
                "strategy": strategy_val,
            });
            if let Some(path) = extract_path {
                params["extract_path"] = serde_json::json!(path);
            }
            ("agent.task_reduce", params)
        }
        RateLimitSet {
            agent,
            metric,
            limit,
            per_ms,
            burst,
        } => {
            let mut p = serde_json::json!({
                "agent": agent,
                "metric": metric,
                "limit": *limit,
                "per_ms": *per_ms,
            });
            if let Some(b) = burst {
                p["burst"] = serde_json::json!(*b);
            }
            ("agent.rate_limit_set", p)
        }
        RateLimitList => ("agent.rate_limit_list", serde_json::json!({})),
        RateLimitRemove { id } => ("agent.rate_limit_remove", serde_json::json!({ "id": id })),
        RateLimitStatus { agent, metric } => {
            let mut p = serde_json::json!({});
            if let Some(a) = agent {
                p["agent"] = serde_json::json!(a);
            }
            if let Some(m) = metric {
                p["metric"] = serde_json::json!(m);
            }
            ("agent.rate_limit_status", p)
        }
    }
}

#[allow(clippy::too_many_arguments)] // reason: CLI 인자 하나당 파라미터 하나 — 묶으면 오히려 추적이 어려워짐
fn build_task_create_params(
    name: &str,
    cmd_spec: &str,
    depends_on: &[String],
    on_failure: &str,
    metadata: Option<&str>,
    reserved_for_fallback: bool,
) -> (&'static str, serde_json::Value) {
    let command_val = parse_inline_or_file_json(cmd_spec, "--command");
    let metadata_val = metadata
        .map(|s| parse_inline_or_file_json(s, "--metadata"))
        .unwrap_or(serde_json::Value::Null);
    let on_failure_val = parse_on_failure(on_failure);

    let mut p = serde_json::json!({
        "name": name,
        "command": command_val,
    });
    if !depends_on.is_empty() {
        p["depends_on"] = serde_json::Value::Array(
            depends_on
                .iter()
                .map(|s| serde_json::Value::String(s.clone()))
                .collect(),
        );
    }
    p["on_failure"] = on_failure_val;
    if !metadata_val.is_null() {
        p["metadata"] = metadata_val;
    }
    if reserved_for_fallback {
        p["reserved_for_fallback"] = serde_json::Value::Bool(true);
    }
    put_caller_surface(&mut p);
    ("agent.task_create", p)
}

/// 작업을 만든 surface 로 기록되도록 호출한 surface(`TASTY_SURFACE_ID`)를 싣는다. 없으면 싣지 않는다.
fn put_caller_surface(p: &mut serde_json::Value) {
    if let Some(sid) = super::resolve_surface_id(None) {
        p["caller_surface_id"] = serde_json::Value::from(sid);
    }
}

/// 그래프를 읽어 제출이나 검증 요청으로 만든다.
fn build_task_graph_params(graph: &str, dry_run: bool) -> (&'static str, serde_json::Value) {
    let graph_val = parse_inline_or_file_json(graph, "--graph");
    let mut p = serde_json::json!({ "graph": graph_val });
    put_caller_surface(&mut p);
    let method = if dry_run {
        "agent.task_graph_validate"
    } else {
        "agent.task_graph_submit"
    };
    (method, p)
}

/// `--strategy` 파싱:
/// - `first_success` / `all` / `merge_json` / `concat_text` → `{ "kind": "<x>" }`
/// - `custom:<command>` → `{ "kind": "custom", "command": "<command>" }`
fn parse_reducer_strategy(s: &str) -> serde_json::Value {
    if let Some(cmd) = s.strip_prefix("custom:") {
        serde_json::json!({ "kind": "custom", "command": cmd })
    } else {
        serde_json::json!({ "kind": s })
    }
}

/// `--command` 같은 인자: 인라인 JSON 또는 `@path/to/file.json`.
pub(crate) fn parse_inline_or_file_json(s: &str, flag: &str) -> serde_json::Value {
    let json_text = if let Some(path) = s.strip_prefix('@') {
        match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                crate::out::errln!(
                    "{}",
                    tasty_i18n::t_args(
                        "cli.agent.flag_file_read_failed",
                        &[path, flag, &e.to_string()]
                    )
                );
                std::process::exit(1);
            }
        }
    } else {
        s.to_string()
    };
    match serde_json::from_str(&json_text) {
        Ok(v) => v,
        Err(e) => {
            crate::out::errln!(
                "{}",
                tasty_i18n::t_fmt2("cli.agent.flag_not_json", flag, &e.to_string())
            );
            std::process::exit(1);
        }
    }
}

/// 받은 요소를 묶을 터미널. `--pid` 가 먼저다. Tasty 터미널 안이면 그 surface 이고, 밖이면 이 명령을 부른 셸
/// 프로세스다.
fn pool_owner(pid: Option<u32>) -> serde_json::Value {
    if let Some(pid) = pid {
        return serde_json::json!({ "pid": pid });
    }
    let surface = std::env::var("TASTY_SURFACE_ID")
        .ok()
        .and_then(|id| id.parse::<u32>().ok());
    if let Some(surface) = surface {
        return serde_json::json!({ "surface_id": surface });
    }
    match tasty_agent::platform::parent::parent_pid() {
        Some(parent) => serde_json::json!({
            "pid": parent,
            "started_at": tasty_agent::platform::process_start::start_time(parent),
        }),
        None => serde_json::json!({}),
    }
}

/// `--input-pool` 과 `--input-element` 를 요소 타입 입력의 값(요소의 출처)으로 바꿔 JSON 입력에 더한다.
fn with_element_inputs(
    json_inputs: &[(String, serde_json::Value)],
    pool_inputs: &[(String, String)],
    element_inputs: &[(String, serde_json::Value)],
) -> Vec<(String, serde_json::Value)> {
    let takes = pool_inputs
        .iter()
        .map(|(name, pool)| (name.clone(), serde_json::json!({ "take": pool })));
    json_inputs
        .iter()
        .cloned()
        .chain(takes)
        .chain(element_inputs.iter().cloned())
        .collect()
}

/// 선택 인자는 준 것만 싣는다.
fn task_set_result_params(
    id: &str,
    state: &str,
    output: Option<&str>,
    error: Option<&str>,
    exit_code: Option<i32>,
    attempt_id: Option<&str>,
) -> serde_json::Value {
    let mut p = serde_json::json!({
        "id": id,
        "state": state,
    });
    if let Some(o) = output {
        p["output"] = parse_inline_or_file_json(o, "--output");
    }
    if let Some(e) = error {
        p["error"] = serde_json::json!(e);
    }
    if let Some(c) = exit_code {
        p["exit_code"] = serde_json::json!(c);
    }
    if let Some(a) = attempt_id {
        p["attempt_id"] = serde_json::json!(a);
    }
    p
}

/// `--on-failure` 인자 파싱:
/// - `abort` → `{ "kind": "abort" }`
/// - `continue_downstream` → `{ "kind": "continue_downstream" }`
/// - `fallback:<task_id>` → `{ "kind": "fallback", "task": "<task_id>" }`
fn parse_on_failure(s: &str) -> serde_json::Value {
    if let Some(task) = s.strip_prefix("fallback:") {
        serde_json::json!({ "kind": "fallback", "task": task })
    } else {
        serde_json::json!({ "kind": s })
    }
}

fn workflow_report_params(
    workflow: &str,
    workspace_id: Option<u32>,
    task: Option<&str>,
    attempt: Option<u32>,
    include_raw: bool,
) -> (&'static str, serde_json::Value) {
    let mut p = serde_json::json!({ "id": workflow, "include_raw": include_raw });
    if let Some(w) = workspace_id {
        p["workspace_id"] = serde_json::Value::from(w);
    }
    if let Some(t) = task {
        p["task"] = serde_json::Value::from(t);
    }
    if let Some(a) = attempt {
        p["attempt"] = serde_json::Value::from(a);
    }
    ("agent.workflow_report", p)
}

/// `report append` 는 주소가 없거나 틀리면 통신 전에 끝낸다. `usage` 는 `dispatch.rs` 가 통신 없이 처리한다.
fn report_params(command: &ReportCommands) -> (&'static str, serde_json::Value) {
    let ReportCommands::Append { address, text } = command else {
        return ("report.noop", serde_json::json!({}));
    };
    let address = match address {
        Some(a) => a.clone(),
        None => std::env::var(tasty_agent::task::report::REPORT_ENV).unwrap_or_else(|_| {
            crate::out::errln!("{}", tasty_i18n::t("cli.agent.report_address_missing"));
            std::process::exit(1);
        }),
    };
    if let Err(e) = tasty_agent::task::report::ReportAddress::parse(&address) {
        crate::out::errln!(
            "{}",
            tasty_i18n::t_fmt("cli.agent.report_address_invalid", &e)
        );
        std::process::exit(1);
    }
    (
        "agent.report_append",
        serde_json::json!({ "address": address, "text": text }),
    )
}

/// 자원 풀 명령의 IPC 메서드와 인자.
fn pool_command_params(command: &AgentCommands) -> (&'static str, serde_json::Value) {
    use AgentCommands::*;
    match command {
        PoolList { pool } => {
            let mut p = serde_json::json!({});
            if let Some(pool) = pool {
                p["pool"] = serde_json::Value::from(pool.as_str());
            }
            ("agent.pool_list", p)
        }
        PoolAcquire {
            pool,
            wait,
            timeout,
            for_secs,
            pid,
            input,
        } => {
            let mut p = serde_json::json!({ "pool": pool, "owner": pool_owner(*pid) });
            if *wait {
                p["wait"] = serde_json::Value::Bool(true);
                // 기다리는 동안 이 명령이 끝나면 호스트가 기다리기를 그만둔다.
                let me = std::process::id();
                p["requester"] = serde_json::json!({
                    "pid": me,
                    "started_at": tasty_agent::platform::process_start::start_time(me),
                });
            }
            if let Some(secs) = timeout {
                p["timeout_ms"] = serde_json::Value::from(secs.saturating_mul(1000));
            }
            if let Some(secs) = for_secs {
                p["for_ms"] = serde_json::Value::from(secs.saturating_mul(1000));
            }
            if let Some(input) = input {
                p["input"] = parse_inline_or_file_json(input, "--input");
            }
            ("agent.pool_acquire", p)
        }
        PoolRelease { pool, element } => (
            "agent.pool_release",
            serde_json::json!({ "pool": pool, "element": element }),
        ),
        PoolClearFault { pool, element } => {
            let mut p = serde_json::json!({ "pool": pool });
            if let Some(element) = element {
                p["element"] = serde_json::Value::from(element.as_str());
            }
            ("agent.pool_clear_fault", p)
        }
        _ => unreachable!("not a pool command"),
    }
}

/// `budget-*` 명령의 IPC 이름과 인자.
fn budget_command_params(command: &AgentCommands) -> (&'static str, serde_json::Value) {
    use AgentCommands::*;
    match command {
        BudgetReserve {
            cpu,
            memory,
            holder,
            owner_pid,
            ttl_ms,
            wait,
        } => (
            "agent.budget_reserve",
            budget_reserve_params(
                cpu.as_deref(),
                memory.as_deref(),
                holder,
                owner_pid.or_else(tasty_agent::platform::parent::parent_pid),
                *ttl_ms,
                *wait,
            ),
        ),
        BudgetGet { id } => ("agent.budget_get", serde_json::json!({ "id": id })),
        BudgetRelease { id } => ("agent.budget_release", serde_json::json!({ "id": id })),
        BudgetList => ("agent.budget_list", serde_json::json!({})),
        BudgetSet {
            cpu,
            memory,
            clear_cpu,
            clear_memory,
            clear,
            session,
            limits,
            clear_limits,
        } => {
            let mut p = serde_json::Map::new();
            if !limits.is_empty() || !clear_limits.is_empty() {
                let mut map = serde_json::Map::new();
                for name in clear_limits {
                    map.insert(name.clone(), serde_json::Value::Null);
                }
                for (name, amount) in limits {
                    map.insert(name.clone(), serde_json::Value::from(*amount));
                }
                p.insert("limits".into(), serde_json::Value::Object(map));
            }
            if let Some(kind) = session {
                p.insert("session".into(), serde_json::Value::from(kind.as_str()));
            }
            if *clear {
                p.insert("clear".into(), serde_json::Value::Bool(true));
            }
            for (key, value, cleared) in
                [("cpu", cpu, *clear_cpu), ("memory", memory, *clear_memory)]
            {
                if let Some(v) = value {
                    p.insert(key.into(), serde_json::Value::from(v.as_str()));
                } else if cleared {
                    p.insert(key.into(), serde_json::Value::Null);
                }
            }
            ("agent.budget_set", serde_json::Value::Object(p))
        }
        _ => unreachable!("budget_command_params gets only budget-* commands"),
    }
}

/// `budget-reserve` 의 IPC 인자. 주인 PID 의 시작 시각은 호스트가 등록 때 다시 읽어 확인한다.
pub(crate) fn budget_reserve_params(
    cpu: Option<&str>,
    memory: Option<&str>,
    holder: &str,
    owner_pid: Option<u32>,
    ttl_ms: Option<u64>,
    wait: bool,
) -> serde_json::Value {
    // 실행마다 한 번 만드는 키. CLI 는 결과를 모르는 등록을 이 키를 멱등 키로 실어 다시 보내고
    // (`local::budget_wait`), 호스트는 같은 키에 같은 항목을 돌려준다.
    let nanos = tasty_utils::time::since_epoch(tasty_utils::time::now_system())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut p = serde_json::json!({
        "holder": holder,
        "wait": wait,
        "request_key": format!("cli-{}-{nanos}", std::process::id()),
    });
    if let Some(c) = cpu {
        p["cpu"] = serde_json::Value::from(c);
    }
    if let Some(m) = memory {
        p["memory"] = serde_json::Value::from(m);
    }
    if let Some(pid) = owner_pid {
        p["owner_pid"] = serde_json::Value::from(pid);
        if let Some(start) = tasty_agent::platform::process_start::start_time(pid) {
            p["owner_start"] = serde_json::Value::from(start);
        }
    }
    if let Some(t) = ttl_ms {
        p["ttl_ms"] = serde_json::Value::from(t);
    }
    p
}

/// `agent.task_answer` 의 params. `choice` 는 (key, 설명)이고, `answer` 는 JSON(`@path` 포함),
/// `text` 는 그대로 JSON 문자열이 된다.
fn task_answer_params(
    id: &str,
    wait_id: &str,
    choice: Option<(&str, Option<&str>)>,
    answer: Option<&str>,
    text: Option<&str>,
) -> serde_json::Value {
    let mut p = serde_json::json!({"id": id, "wait_id": wait_id});
    if let Some((key, comment)) = choice {
        p["choice"] = serde_json::Value::from(key);
        if let Some(comment) = comment {
            p["comment"] = serde_json::Value::from(comment);
        }
    }
    if let Some(answer) = answer {
        p["answer"] = parse_inline_or_file_json(answer, "--answer");
    }
    if let Some(text) = text {
        p["answer"] = serde_json::Value::from(text);
    }
    p
}

/// `agent.task_await_input` 의 run task 주소 params. 주소가 없거나 틀리면 통신 전에 끝낸다. 주소의
/// workspace 를 `workspace_id` 로도 실어 요청이 그 workspace 를 가진 창으로 가게 한다.
fn task_input_address_params(address: Option<&str>) -> serde_json::Value {
    use tasty_agent::task::input_wait::{INPUT_ENV, InputAddress};
    let address = match address {
        Some(a) => a.to_string(),
        None => std::env::var(INPUT_ENV).unwrap_or_else(|_| {
            crate::out::errln!("{}", tasty_i18n::t("cli.agent.input_address_missing"));
            std::process::exit(1);
        }),
    };
    let parsed = InputAddress::parse(&address).unwrap_or_else(|e| {
        crate::out::errln!(
            "{}",
            tasty_i18n::t_fmt("cli.agent.report_address_invalid", &e)
        );
        std::process::exit(1);
    });
    serde_json::json!({"workspace_id": parsed.workspace_id, "address": address})
}

/// 선언의 내용(prompt·선택지·기한)을 params 에 싣는다. 선택지는 `KEY` 나 `KEY=LABEL` 이다.
fn task_input_question(
    p: &mut serde_json::Value,
    prompt: &str,
    choices: &[String],
    timeout_ms: Option<u64>,
) {
    p["prompt"] = serde_json::Value::from(prompt);
    if !choices.is_empty() {
        let list: Vec<serde_json::Value> = choices
            .iter()
            .map(|c| match c.split_once('=') {
                Some((key, label)) => serde_json::json!({"key": key, "label": label}),
                None => serde_json::json!({"key": c}),
            })
            .collect();
        p["choices"] = serde_json::Value::from(list);
    }
    if let Some(t) = timeout_ms {
        p["timeout_ms"] = serde_json::Value::from(t);
    }
}
