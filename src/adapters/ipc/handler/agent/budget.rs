//! `agent.budget_*`: 장비 예산 장부의 외부 예약·조회와 예산 설정. 장부 규칙은
//! [`tasty_agent::budget`], runner 게이트는 task runtime 의 dispatch 에 있다.

use serde_json::{Value, json};
use tasty_agent::AgentError;
use tasty_agent::budget::{
    self, Budget, Context, LedgerStore, ReserveOutcome, ReserveRequest, Rounding, SystemProbe,
};
use tasty_agent::platform::process_start;
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_memory::{HOST_OWNER, MemoryStorage};
use tasty_task_runtime::budget::BudgetRuntime;

use super::super::memory::mark_durability;
use super::{now_ms, reply_agent};
use crate::adapters::ipc::handler::pipeline::params;
use crate::app::services::AppServices;

/// 한 번의 판정 입력. writer 본문 안에서 읽어, 저장 실패로 본문이 다시 돌면 그때 값을 다시 읽는다.
#[derive(Clone, Copy)]
struct Snap {
    budget: Budget,
    now_ms: u64,
    pressure: budget::PressureReading,
}

impl Snap {
    fn read(rt: &BudgetRuntime) -> Self {
        let budget = rt.budget();
        Self {
            budget,
            now_ms: now_ms(),
            pressure: rt.pressure(budget),
        }
    }

    fn ctx(&self) -> Context<'static> {
        Context {
            budget: self.budget,
            now_ms: self.now_ms,
            pressure: self.pressure,
            probe: &SystemProbe,
        }
    }
}

fn entry_response(view: Option<budget::EntryView>, id: Value, rid: &str) -> JsonRpcResponse {
    match view.map(serde_json::to_value) {
        Some(Ok(v)) => JsonRpcResponse::success(id, v),
        Some(Err(e)) => JsonRpcResponse::error(id, -32603, format!("serialize: {e}")),
        None => JsonRpcResponse::error_with_data(
            id,
            -32602,
            format!("budget reservation not found: {rid}"),
            json!({"code": "not_found", "id": rid}),
        ),
    }
}

/// 장부를 바꾼 뒤 그 항목의 조회 모양을 돌려준다.
fn view_of(l: &budget::Ledger, rid: &str, snap: &Snap) -> Option<budget::EntryView> {
    let j = budget::judge::judge(
        l,
        budget::JudgeInput {
            budget: snap.budget,
            now_ms: snap.now_ms,
            pressure: snap.pressure,
            requester: None,
        },
    );
    l.get(rid).map(|e| budget::entry_view(e, &j))
}

/// `agent.budget_reserve` 가 읽는 인자. 그 밖의 키(`limit` 등)는 받지 않는다.
const RESERVE_FIELDS: &[&str] = &[
    "cpu",
    "memory",
    "holder",
    "owner_pid",
    "owner_start",
    "ttl_ms",
    "wait",
    "request_key",
];

fn amount_param(params: &Value, id: &Value) -> Result<budget::Amount, JsonRpcResponse> {
    if let Some(other) = params
        .as_object()
        .and_then(|o| o.keys().find(|k| !RESERVE_FIELDS.contains(&k.as_str())))
    {
        return Err(JsonRpcResponse::invalid_params(
            id.clone(),
            format!("unknown field {other:?} (only 'cpu' and 'memory' are reserved)"),
        ));
    }
    let mut obj = serde_json::Map::new();
    for key in ["cpu", "memory"] {
        if let Some(v) = params.get(key).filter(|v| !v.is_null()) {
            obj.insert(key.into(), v.clone());
        }
    }
    budget::units::parse_request(&Value::Object(obj))
        .map_err(|e| JsonRpcResponse::invalid_params(id.clone(), e))
}

/// 예약의 주인 인자 `(owner_pid, owner_start, ttl_ms)`. 주인(`owner_pid` 또는 `ttl_ms`)이 없거나
/// `ttl_ms` 가 0 이면(등록하는 순간 만료) 받지 않는다.
type OwnerParams = (Option<u32>, Option<u64>, Option<u64>);

fn owner_params(params: &Value, id: &Value) -> Result<OwnerParams, JsonRpcResponse> {
    let owner_pid = params::opt_int::<u32>(params, "owner_pid", id)?;
    let given_start = params::opt_int::<u64>(params, "owner_start", id)?;
    let ttl_ms = params::opt_int::<u64>(params, "ttl_ms", id)?;
    if ttl_ms == Some(0) {
        return Err(JsonRpcResponse::invalid_params(
            id.clone(),
            "'ttl_ms' must be positive",
        ));
    }
    if owner_pid.is_none() && ttl_ms.is_none() {
        return Err(JsonRpcResponse::invalid_params(
            id.clone(),
            "a reservation needs an owner: give 'owner_pid' or 'ttl_ms'",
        ));
    }
    Ok((owner_pid, given_start, ttl_ms))
}

/// `{cpu?, memory?, holder, owner_pid?, owner_start?, ttl_ms?, wait?, request_key?}`. 주인
/// (`owner_pid` 또는 `ttl_ms`)이 없는 예약은 받지 않는다. 곧바로 id 와 상태를 돌려준다.
pub fn handle_budget_reserve(core: &AppServices, id: Value, params: &Value) -> JsonRpcResponse {
    let amount = match amount_param(params, &id) {
        Ok(a) => a,
        Err(e) => return e,
    };
    let holder = match params.get("holder").and_then(Value::as_str) {
        Some(h) if !h.is_empty() => h.to_string(),
        _ => return JsonRpcResponse::invalid_params(id, "Missing or empty 'holder'"),
    };
    let (owner_pid, given_start, ttl_ms) = match owner_params(params, &id) {
        Ok(o) => o,
        Err(e) => return e,
    };
    let wait = params.get("wait").and_then(Value::as_bool).unwrap_or(false);
    let request_key = params
        .get("request_key")
        .and_then(Value::as_str)
        .filter(|k| !k.is_empty())
        .map(str::to_string);
    // PID 와 시작 시각은 등록 때 잡는다. 대기 중 PID 가 재사용돼도 승인되지 않는다.
    let owner_start = match owner_pid {
        None => None,
        Some(pid) => match process_start::start_time(pid) {
            Some(start) if given_start.is_none_or(|g| g == start) => Some(start),
            Some(_) => {
                return JsonRpcResponse::invalid_params(
                    id,
                    format!("'owner_start' does not match process {pid}"),
                );
            }
            None if ttl_ms.is_some() => None,
            None => {
                return JsonRpcResponse::invalid_params(
                    id,
                    format!(
                        "the start time of process {pid} cannot be read; give 'ttl_ms' to own the reservation by time"
                    ),
                );
            }
        },
    };
    let owner_pid = owner_pid.filter(|_| owner_start.is_some());
    let rt = core.tasks.budget().clone();
    reply_agent(
        core,
        id,
        params,
        move |mem| {
            let snap = Snap::read(&rt);
            let req = ReserveRequest {
                amount,
                holder: holder.clone(),
                owner_pid,
                owner_start,
                ttl_ms,
                wait,
                request_key: request_key.clone(),
            };
            reserve_body(mem, req, &snap)
        },
        move |core, id, out| match out {
            Ok(Some(view)) => mark_durability(core, entry_response(Some(view), id, "")),
            Ok(None) => JsonRpcResponse::error(id, -32603, "the reservation was not kept"),
            Err(()) => JsonRpcResponse::success(
                id,
                json!({"state": "no_candidate", "reasons": [{"reason": "no_candidate"}]}),
            ),
        },
    )
}

/// 등록 본문. 같은 `request_key` 로 다시 온 등록은 앞서 세운 항목을 돌려준다.
type Reserved = Result<Option<budget::EntryView>, ()>;

fn reserve_body(
    mem: &mut dyn MemoryStorage,
    req: ReserveRequest,
    snap: &Snap,
) -> Result<Reserved, AgentError> {
    LedgerStore::new(mem, HOST_OWNER).transact(|l| {
        match budget::external_reserve(l, req, &snap.ctx()) {
            ReserveOutcome::Entry(rid) => Ok(view_of(l, &rid, snap)),
            ReserveOutcome::NoCandidate => Err(()),
        }
    })
}

/// `{id, heartbeat?}`. heartbeat 면 기한이 지난 항목을 지우고 대기 항목의 heartbeat 를 새로 적은 뒤
/// 판정을 한 번 돌려 저장하고 조회한다. heartbeat 가 없으면 읽고 판정만 하며 장부에 쓰지 않는다.
pub fn handle_budget_get(core: &AppServices, id: Value, params: &Value) -> JsonRpcResponse {
    let Some(rid) = params
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
    else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'id' (reservation id)");
    };
    let heartbeat = params
        .get("heartbeat")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let rt = core.tasks.budget().clone();
    let key = rid.clone();
    reply_agent(
        core,
        id,
        params,
        move |mem| get_body(mem, &key, heartbeat, &Snap::read(&rt)),
        move |core, id, view| {
            let response = entry_response(view, id, &rid);
            if heartbeat {
                mark_durability(core, response)
            } else {
                response
            }
        },
    )
}

/// 조회 본문. heartbeat 가 없으면 장부를 읽기만 한다.
fn get_body(
    mem: &mut dyn MemoryStorage,
    rid: &str,
    heartbeat: bool,
    snap: &Snap,
) -> Result<Option<budget::EntryView>, AgentError> {
    let mut store = LedgerStore::new(mem, HOST_OWNER);
    if heartbeat {
        return store.transact(|l| {
            budget::external_touch(l, rid, true, &snap.ctx());
            view_of(l, rid, snap)
        });
    }
    let mut ledger = store.load()?;
    budget::sweep(&mut ledger, &snap.ctx());
    Ok(view_of(&ledger, rid, snap))
}

/// `{id}`. 예약 id 로만 반환한다. 이미 반환된 id 는 `released: false` 다.
pub fn handle_budget_release(core: &AppServices, id: Value, params: &Value) -> JsonRpcResponse {
    let Some(rid) = params
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
    else {
        return JsonRpcResponse::invalid_params(id, "Missing required 'id' (reservation id)");
    };
    let rt = core.tasks.budget().clone();
    reply_agent(
        core,
        id,
        params,
        move |mem| {
            let snap = Snap::read(&rt);
            LedgerStore::new(mem, HOST_OWNER)
                .transact(|l| budget::external_release(l, &rid, &snap.ctx()))
        },
        move |core, id, released| {
            mark_durability(
                core,
                JsonRpcResponse::success(id, json!({"released": released})),
            )
        },
    )
}

/// 장부 전체와 예산, 대기 사유. 쌓인 세션 알림을 반영하는 것 말고는 장부를 바꾸지 않는다.
pub fn handle_budget_list(core: &AppServices, id: Value, params: &Value) -> JsonRpcResponse {
    let rt = core.tasks.budget().clone();
    let applied = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let confirmed = applied.clone();
    reply_agent(
        core,
        id,
        params,
        move |mem| {
            let snap = Snap::read(&rt);
            // 방금 뜨거나 닫힌 세션이 쌓여 있으면 먼저 장부에 쓴다. runner 가 돌지 않는 장비에서도
            // 조회가 지금 떠 있는 세션을 보인다.
            if rt.has_pending_sessions() {
                let seq = LedgerStore::new(&mut *mem, HOST_OWNER)
                    .transact(|l| rt.apply_sessions(l, &snap.ctx()))?;
                applied.store(seq, std::sync::atomic::Ordering::Relaxed);
            }
            let mut ledger = LedgerStore::new(mem, HOST_OWNER).load()?;
            // 이름 붙인 한도는 지금 설정의 정의로 보인다(읽은 장부에만 적고 저장하지 않는다).
            budget::set_limits(&mut ledger, &rt.limits());
            Ok::<_, AgentError>(budget::view(&ledger, &snap.ctx()))
        },
        move |core, id, view| {
            // 쓰기가 확정된 뒤에만 반영한 알림을 지운다.
            core.tasks
                .budget()
                .confirm_sessions(confirmed.load(std::sync::atomic::Ordering::Relaxed));
            match serde_json::to_value(view) {
                Ok(mut v) => {
                    // 새 세션을 여는 작업을 이 머신에 맡길 수 있는지 판정하는 쪽이 읽는다.
                    let sessions = core.tasks.budget().session_amounts();
                    if !sessions.is_empty() {
                        v["sessions"] = json!(sessions);
                    }
                    // 장부는 인스턴스마다 따로다. 이 장비의 다른 인스턴스도 예산을 나눠 주고 있으면
                    // 두 예산의 합이 장비를 넘을 수 있어 그 사실을 함께 싣는다.
                    let others = crate::app::settings::budget_settings::other_instances();
                    if !others.is_empty() {
                        v["other_instances"] = json!(others);
                    }
                    JsonRpcResponse::success(id, v)
                }
                Err(e) => JsonRpcResponse::error(id, -32603, format!("serialize: {e}")),
            }
        },
    )
}

/// 한 축의 문자열을 단위 값으로 읽는 함수.
type AxisParser = fn(&str, Rounding) -> Result<u32, String>;

/// 세션 종류 이름. provider namespace 와 같은 문자만 받는다.
fn session_kind_ok(kind: &str) -> bool {
    (1..=64).contains(&kind.len())
        && kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// 한 축의 예산 인자. 없으면 그대로 두고, `null` 이면 비운다(제한 없음).
fn axis(
    params: &Value,
    key: &str,
    parse: AxisParser,
    rounding: Rounding,
    id: &Value,
) -> Result<Option<Option<u32>>, JsonRpcResponse> {
    match params.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => parse(s, rounding)
            .map(|v| Some(Some(v)))
            .map_err(|e| JsonRpcResponse::invalid_params(id.clone(), e)),
        Some(Value::Number(n)) if key == "cpu" => parse(&n.to_string(), rounding)
            .map(|v| Some(Some(v)))
            .map_err(|e| JsonRpcResponse::invalid_params(id.clone(), e)),
        Some(_) => Err(JsonRpcResponse::invalid_params(
            id.clone(),
            format!("'{key}' must be a string or null"),
        )),
    }
}

/// `{limits: {"<이름>": <양>|null}}`. 이름 붙인 한도(`agent.budget_limits`)를 고친다. `null` 은 그
/// 이름을 지운다. 다른 인자와 함께 주지 않는다.
fn handle_limits_set(
    core: &AppServices,
    out: &mut crate::ipc::window_port::IntentOutbox,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let Some(given) = params.get("limits").and_then(Value::as_object) else {
        return JsonRpcResponse::invalid_params(
            id,
            "'limits' must be an object like {\"build_run\": 2}",
        );
    };
    if ["cpu", "memory", "clear", "session"]
        .iter()
        .any(|key| params.get(key).is_some_and(|v| !v.is_null()))
    {
        return JsonRpcResponse::invalid_params(id, "'limits' is given on its own");
    }
    if given.is_empty() {
        return JsonRpcResponse::invalid_params(id, "'limits' names at least one limit");
    }
    let mut changes = Vec::new();
    for (name, total) in given {
        if !budget::units::valid_limit_name(name) {
            return JsonRpcResponse::invalid_params(
                id,
                format!(
                    "{name:?} is not a limit name (lowercase letters, digits, '_' and '-', up to \
                     {} characters)",
                    budget::units::MAX_LIMIT_NAME_LEN
                ),
            );
        }
        let total = match total {
            Value::Null => None,
            other => match other
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
            {
                Some(n) => Some(n),
                None => {
                    return JsonRpcResponse::invalid_params(
                        id,
                        format!("limits.{name} must be a whole number above 0, or null to remove"),
                    );
                }
            },
        };
        changes.push((name.clone(), total));
    }
    core.request_settings_change(
        id,
        crate::app::settings::settings_change::SettingsChange::AgentLimits(changes),
        |intent| out.push(intent),
        move |id, _changed, settings| {
            JsonRpcResponse::success(id, json!({ "limits": settings.agent.budget_limits }))
        },
    )
}

/// `{cpu?, memory?, clear?, session?}` 또는 `{limits}`. 설정(`agent.budget_*`)을 고치고 저장한 뒤 응답한다. 설정
/// 창과 같은 설정 변경 경계를 지난다. `session` 이 있으면 예산이 아니라 그 세션 종류 하나가 장부에서
/// 차지하는 양(`agent.budget_sessions.<종류>`)을 고친다. 사용량이라 올림으로 읽는다.
pub fn handle_budget_set(
    core: &AppServices,
    out: &mut crate::ipc::window_port::IntentOutbox,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    if params.get("limits").is_some_and(|v| !v.is_null()) {
        return handle_limits_set(core, out, id, params);
    }
    let clear = params
        .get("clear")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let session = match params.get("session") {
        None | Some(Value::Null) => None,
        Some(Value::String(kind)) if session_kind_ok(kind) => Some(kind.clone()),
        Some(_) => {
            return JsonRpcResponse::invalid_params(
                id,
                "'session' must be a provider namespace: 1 to 64 characters of a-z, 0-9, _ or -",
            );
        }
    };
    // 예산은 내림(모자라게 주지 않는다), 세션 사용량은 올림(모자라게 세지 않는다)으로 읽는다.
    let rounding = if session.is_some() {
        Rounding::Up
    } else {
        Rounding::Down
    };
    let cpu = match axis(params, "cpu", budget::units::parse_cpu, rounding, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let memory = match axis(params, "memory", budget::units::parse_memory, rounding, &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let (cpu, memory) = if clear {
        if cpu.is_some() || memory.is_some() {
            return JsonRpcResponse::invalid_params(id, "'clear' is given on its own");
        }
        (Some(None), Some(None))
    } else {
        (cpu, memory)
    };
    if cpu.is_none() && memory.is_none() {
        return JsonRpcResponse::invalid_params(id, "give 'cpu', 'memory' or 'clear'");
    }
    // 0 이 아닌 값이 내림으로 0 이 되면 양수 요구를 받지 않으므로 알리고 그대로 저장한다.
    let mut warnings = Vec::new();
    let parsers: [(&str, AxisParser); 2] = [
        ("cpu", budget::units::parse_cpu),
        ("memory", budget::units::parse_memory),
    ];
    for (name, parse) in parsers {
        if session.is_some() {
            break;
        }
        let text = match params.get(name) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => continue,
        };
        if parse(&text, Rounding::Down) == Ok(0) && parse(&text, Rounding::Up) != Ok(0) {
            warnings.push(format!(
                "the {name} budget rounds down to 0, so no request with a positive {name} amount fits"
            ));
        }
    }
    core.request_settings_change(
        id,
        crate::app::settings::settings_change::SettingsChange::AgentBudget {
            cpu,
            memory,
            session,
        },
        |intent| out.push(intent),
        move |id, _changed, settings| {
            let budget = crate::app::settings::budget_settings::budget(&settings.agent);
            JsonRpcResponse::success(
                id,
                json!({
                    "budget": budget,
                    "sessions": settings.agent.budget_sessions,
                    "warnings": warnings,
                }),
            )
        },
    )
}

#[cfg(test)]
#[path = "tests/budget_tests.rs"]
mod tests;
