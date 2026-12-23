//! 자원 풀 IPC(`agent.pool_*`). 터미널이 요소를 받고, 돌려주고, 누가 무엇을 쥐었는지 본다.
//!
//! 받은 요소의 주인은 요청이 적은 터미널이다: Tasty 의 surface 이거나 Tasty 밖의 셸 프로세스(PID 와 시작
//! 시각)다. surface 가 닫히거나 그 프로세스가 끝나거나 사용 시간이 다하면 호스트가 돌려준다. IPC 연결에는
//! 묶지 않으므로, 받은 명령이 끝난 뒤에도 요소는 그 터미널의 것이다. 받는 중에 surface 가 닫히면 그 요청을
//! 그만둔다. 사용 시간은 배정이 끝난 때부터 센다.
//!
//! 풀 스크립트는 오래 걸릴 수 있고 반납은 배정 표 파일을 쓰므로, 받기·반납·목록은 작업 스레드에서 실행하고
//! 응답은 그 뒤에 보낸다. 받기와 반납의 순서는 요청이 도착한 차례에 정한다: 반납은 그 자리에서 배정을 반납하는
//! 중으로 표시하고, 받기는 먼저 도착한 반납이 끝난 뒤에 고른다.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_ipc::protocol::JsonRpcResponse;
use tasty_task_runtime::pool::{AcquireError, NotReleased, Owner, PoolManager, TerminalOwner};
use tasty_task_runtime::script_exec::ScriptStop;

use crate::app::services::AppServices;

/// 대상(풀 정의)이 없다.
const NOT_FOUND: i32 = -32004;
/// 터미널이 쥔 요소가 아니다.
const NOT_HELD: i32 = -32009;
/// 정의를 읽을 수 없거나 풀 스크립트가 실패했다.
const POOL_FAILED: i32 = -32012;

fn pool_param(params: &Value) -> Result<String, String> {
    let name = params
        .get("pool")
        .and_then(Value::as_str)
        .ok_or("Missing required 'pool'")?;
    if !tasty_agent::pool::valid_pool_name(name) {
        return Err(format!("'{name}' is not a valid pool name"));
    }
    Ok(name.to_string())
}

fn opt_element(params: &Value) -> Result<Option<String>, String> {
    match params.get("element") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) if !id.is_empty() => Ok(Some(id.clone())),
        Some(_) => Err("'element' must be a non-empty string (an element id)".to_string()),
    }
}

fn opt_u64(params: &Value, key: &str) -> Result<Option<u64>, String> {
    crate::core::param_bag::read_int::<u64>(params, key)
}

fn opt_pid(params: &Value, key: &str) -> Result<Option<u32>, String> {
    crate::core::param_bag::read_int::<u32>(params, key)
}

/// 받은 요소를 묶을 터미널. surface 는 열려 있어야 하고, 프로세스는 시작 시각을 읽을 수 있어야 한다.
fn terminal_owner(
    params: &Value,
    surface_open: &dyn Fn(u32) -> bool,
) -> Result<TerminalOwner, String> {
    let owner = params.get("owner").unwrap_or(&Value::Null);
    let surface_id = opt_pid(owner, "surface_id")?;
    let pid = opt_pid(owner, "pid")?;
    let for_ms = opt_u64(params, "for_ms")?;
    if let Some(surface) = surface_id
        && !surface_open(surface)
    {
        return Err(format!("surface {surface} is not open"));
    }
    let started_at = match pid {
        None => None,
        Some(pid) => {
            let found = tasty_agent::platform::process_start::start_time(pid);
            let given = opt_u64(owner, "started_at")?;
            match (found, given) {
                (Some(found), Some(given)) if found != given => {
                    return Err(format!("'owner.started_at' does not match process {pid}"));
                }
                (Some(found), _) => Some(found),
                (None, _) => {
                    return Err(format!("the start time of process {pid} cannot be read"));
                }
            }
        }
    };
    if surface_id.is_none() && pid.is_none() {
        return Err(
            "an element is held by a terminal: give 'owner.surface_id' or 'owner.pid'".to_string(),
        );
    }
    Ok(TerminalOwner {
        surface_id,
        pid,
        started_at,
        expires_at_ms: None,
        for_ms,
    })
}

fn acquire_failed(id: Value, error: &AcquireError) -> JsonRpcResponse {
    use tasty_agent::pool::PoolDefError;
    let code = match error {
        AcquireError::Definition(PoolDefError::NotFound(_)) => NOT_FOUND,
        _ => POOL_FAILED,
    };
    JsonRpcResponse::error(id, code, error.to_string())
}

/// 줄에 선 자리. 요청을 실행하지 못하고 버려져도(작업 스레드를 띄우지 못한 경우) 줄에서 빠진다.
struct Spot {
    pools: PoolManager,
    pool: String,
    ticket: u64,
}

impl Drop for Spot {
    fn drop(&mut self) {
        self.pools.leave(&self.pool, self.ticket);
    }
}

/// 멱등 키로 다시 온 `agent.pool_acquire` 에 저장된 답을 그대로 돌려줘도 되는가를 본다. 그 답이 요소를
/// 받았다는 것이면, 그때의 배정이 지금도 살아 있을 때만 돌려준다. 그 사이 반납됐거나(반납을 파일에
/// 쓰는 중이어도) surface 가 닫혔거나 사용 시간이 다했거나
/// task 로 넘어갔으면 받았다고 답하지 않는다. 같은 터미널이 같은 요소를 다시 받았어도 그것은 다른 배정이다:
/// 배정마다 다른 시각(`since_ms`)으로 가른다.
pub(crate) fn checked_replay(
    core: &AppServices,
    method: &str,
    answer: JsonRpcResponse,
) -> JsonRpcResponse {
    if method != "agent.pool_acquire" || !answer.idempotent_replay {
        return answer;
    }
    let Some(result) = answer.result.as_ref().filter(|r| r["acquired"] == true) else {
        return answer;
    };
    let (pool, element) = (result["pool"].as_str(), result["element"]["id"].as_str());
    let held = match (pool, element) {
        (Some(pool), Some(element)) => core.tasks.pools().lasting_grant(pool, element),
        _ => None,
    };
    if held.is_some_and(|grant| same_grant(&grant, result, now_ms())) {
        return answer;
    }
    JsonRpcResponse::error(
        answer.id.clone(),
        NOT_HELD,
        format!(
            "the element this idempotency key acquired ('{}' of pool '{}') is no longer held by \
             that terminal; acquire again with a new key",
            element.unwrap_or_default(),
            pool.unwrap_or_default()
        ),
    )
}

fn now_ms() -> u64 {
    super::now_ms()
}

/// 지금의 배정이 저장된 답 `result` 가 말하는 그 배정이고 사용 시간이 남았는가.
fn same_grant((owner, since_ms): &(Owner, u64), result: &Value, now_ms: u64) -> bool {
    let expired =
        matches!(owner, Owner::Terminal(t) if t.expires_at_ms.is_some_and(|at| at <= now_ms));
    !expired && owner.view() == result["owner"] && result["since_ms"] == json!(since_ms)
}

/// 작업 스레드에서 `work` 를 실행하고 그 결과로 응답한다.
fn reply_later(
    core: &AppServices,
    id: Value,
    name: &str,
    work: impl FnOnce(Value) -> JsonRpcResponse + Send + 'static,
) -> JsonRpcResponse {
    let (tx, rx) = mpsc::channel::<JsonRpcResponse>();
    let wake = core.reply_wake();
    let reply_id = id.clone();
    let spawned = std::thread::Builder::new()
        .name(name.to_string())
        .spawn(move || {
            // 호출자가 떠났으면 받을 곳이 없다. 받은 요소는 터미널에 묶여 있어 그대로 남는다.
            if tx.send(work(reply_id)).is_err() {
                tracing::debug!("the caller of a pool request left before the reply");
            }
            wake();
        });
    if let Err(error) = spawned {
        return JsonRpcResponse::internal_error(
            id,
            format!("could not start a pool call thread: {error}"),
        );
    }
    let lost_id = id.clone();
    core.reply_with_file(
        id,
        move || match rx.try_recv() {
            Ok(response) => Some(response),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(JsonRpcResponse::internal_error(
                lost_id.clone(),
                "the pool call ended without a result",
            )),
        },
        |_, response| response,
    )
}

/// `{pool, owner: {surface_id? | pid?, started_at?}, input?, wait?, timeout_ms?, for_ms?, requester?}`.
/// 요소 하나를 받아 그 터미널에 묶는다. `wait` 면 자리가 날 때까지 온 순서대로 기다리고, `timeout_ms` 가
/// 지나면 그만둔다. `requester` (`{pid, started_at?}`)는 기다리는 명령의 프로세스다. 그 프로세스가 끝나면
/// 기다리기를 그만둔다.
pub(crate) fn handle_acquire(
    core: &AppServices,
    id: Value,
    params: &Value,
    surface_open: &dyn Fn(u32) -> bool,
) -> JsonRpcResponse {
    let parsed = (|| {
        let pool = pool_param(params)?;
        let wait = match params.get("wait") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(wait)) => *wait,
            Some(_) => return Err("'wait' must be a boolean".to_string()),
        };
        let timeout = opt_u64(params, "timeout_ms")?.map(Duration::from_millis);
        let requester = params.get("requester").unwrap_or(&Value::Null);
        let waiter = opt_pid(requester, "pid")?
            .map(|pid| opt_u64(requester, "started_at").map(|at| (pid, at)))
            .transpose()?;
        let owner = terminal_owner(params, surface_open)?;
        Ok((pool, wait, timeout, waiter, owner))
    })();
    let (pool, wait, timeout, waiter, owner) = match parsed {
        Ok(parsed) => parsed,
        Err(message) => return JsonRpcResponse::invalid_params(id, message),
    };
    let input = params.get("input").filter(|v| !v.is_null()).cloned();
    let pools: PoolManager = core.tasks.pools().clone();
    let stop = Arc::new(ScriptStop::new());
    if let Some((pid, started_at)) = waiter {
        pools.cancel_when_gone(&stop, pid, started_at);
    }
    // surface 가 열려 있는 것을 확인한 이 차례에 건다. 받는 동안 닫히면 요청을 그만둔다.
    if let Some(surface) = owner.surface_id {
        pools.cancel_when_closed(&stop, surface);
    }
    // 줄은 요청이 도착한 여기서 선다. 작업 스레드가 뜨는 순서와 상관없이 온 순서대로 받는다.
    let spot = wait.then(|| Spot {
        pools: pools.clone(),
        pool: pool.clone(),
        ticket: pools.enqueue(&pool),
    });
    let arrived = pools.arrived();
    let deadline = timeout.map(|limit| Instant::now() + limit);
    reply_later(core, id, "agent-pool-acquire", move |id| {
        let owner = Owner::Terminal(owner);
        let ticket = spot.as_ref().map(|spot| spot.ticket);
        // 시한은 기다리는 요청에만 있다.
        let limit = deadline.filter(|_| wait);
        // 답은 확정한 그 배정의 값·주인·시각만 싣는다. 확정 뒤에 표를 다시 읽지 않는다.
        let granted = pools
            .wait_returns(&pool, arrived, limit, &stop)
            .and_then(|()| {
                pools.acquire_grant(&pool, &owner, input.as_ref(), ticket, deadline, &stop)
            });
        match granted {
            Ok(grant) => JsonRpcResponse::success(
                id,
                json!({
                    "acquired": true, "pool": pool, "element": grant.element,
                    "owner": grant.owner, "since_ms": grant.since_ms,
                }),
            ),
            Err(AcquireError::Unavailable) => JsonRpcResponse::success(
                id,
                json!({"acquired": false, "pool": pool, "reason": "unavailable"}),
            ),
            Err(AcquireError::TimedOut) => JsonRpcResponse::success(
                id,
                json!({"acquired": false, "pool": pool, "reason": "timed_out"}),
            ),
            Err(error) => acquire_failed(id, &error),
        }
    })
}

/// `{pool, element}`. 터미널이 쥔 요소를 돌려준다. task 에 이어진 요소는 task 가 끝나야 돌아온다.
pub(crate) fn handle_release(core: &AppServices, id: Value, params: &Value) -> JsonRpcResponse {
    let parsed = pool_param(params).and_then(|pool| {
        let element = opt_element(params)?.ok_or("Missing required 'element'")?;
        Ok((pool, element))
    });
    let (pool, element) = match parsed {
        Ok(parsed) => parsed,
        Err(message) => return JsonRpcResponse::invalid_params(id, message),
    };
    // 반납할 배정은 요청이 도착한 여기서 정한다. 파일은 작업 스레드에서 쓴다.
    let begun = match core.tasks.pools().begin_release(&pool, &element) {
        Ok(begun) => begun,
        Err(reason) => return not_released(id, &pool, &element, reason),
    };
    reply_later(core, id, "agent-pool-release", move |id| {
        match begun.finish() {
            Ok(()) => JsonRpcResponse::success(id, json!({"released": true})),
            Err(reason) => not_released(id, &pool, &element, reason),
        }
    })
}

fn not_released(id: Value, pool: &str, element: &str, reason: NotReleased) -> JsonRpcResponse {
    match reason {
        // 배정 표에서 지우지 못한 반납은 성공으로 답하지 않는다. 답한 뒤 호스트가 다시 뜨면 그 배정이 되살아날 수
        // 있다. 쓰는 동안 그 터미널의 surface 가 닫힌 반납은 지우지 못했어도 풀로 돌아가 `Ok` 로 온다.
        NotReleased::NotSaved => JsonRpcResponse::error(
            id,
            POOL_FAILED,
            format!(
                "element '{element}' of pool '{pool}' was not released: the assignment record \
                 could not be written; the terminal still holds it, release it again"
            ),
        ),
        NotReleased::NotHeld => JsonRpcResponse::error(
            id,
            NOT_HELD,
            format!("element '{element}' of pool '{pool}' is not held by a terminal"),
        ),
    }
}

/// `{pool?}`. 풀마다 요소와 그 상태, 쥔 주인과 받은 시각을 보인다. 읽기 스크립트를 실행한다.
pub(crate) fn handle_list(core: &AppServices, id: Value, params: &Value) -> JsonRpcResponse {
    let only = match params.get("pool") {
        None | Some(Value::Null) => None,
        Some(_) => match pool_param(params) {
            Ok(pool) => Some(pool),
            Err(message) => return JsonRpcResponse::invalid_params(id, message),
        },
    };
    let pools = core.tasks.pools().clone();
    reply_later(core, id, "agent-pool-list", move |id| {
        match pools.list(only.as_deref()) {
            Ok(views) => JsonRpcResponse::success(id, json!({"pools": views})),
            Err(error) => JsonRpcResponse::error(id, POOL_FAILED, error.to_string()),
        }
    })
}

/// `{pool, element?}`. 갱신·삭제가 실패해 배정에서 빠진 요소의 표시를 지운다.
pub(crate) fn handle_clear_fault(core: &AppServices, id: Value, params: &Value) -> JsonRpcResponse {
    let parsed = pool_param(params).and_then(|pool| Ok((pool, opt_element(params)?)));
    match parsed {
        Ok((pool, element)) => JsonRpcResponse::success(
            id,
            json!({"cleared": core.tasks.pools().clear_fault(&pool, element.as_deref())}),
        ),
        Err(message) => JsonRpcResponse::invalid_params(id, message),
    }
}

#[path = "tests/pool_ipc_tests.rs"]
#[cfg(test)]
mod tests;
