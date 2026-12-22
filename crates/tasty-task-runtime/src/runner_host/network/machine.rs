//! 머신 하나에 보내는 요청과, 그 답이 무엇을 뜻하는지의 판정.
//!
//! 오류 코드의 뜻은 `docs/dev-guide/api-conventions.md` 의 표를 따른다. 맡기기·이어받기·기다리기·회수가
//! 모두 [`meaning`] 하나로 판정한다.

use std::time::Duration;

use serde_json::{Value, json};
use tasty_agent::task::workflow::placed;
use tasty_ipc::host_call::{HostIpcInjector, InjectError};
use tasty_ipc::protocol::{
    ERR_COMMAND_QUEUE_FULL, ERR_CONNECTION_LIMIT_REACHED, ERR_EXPIRED_BEFORE_RUN,
    ERR_FIRST_LINE_IDLE, ERR_IDEMPOTENCY_KEY_CONFLICT, ERR_IDEMPOTENT_RESULT_DISCARDED,
    ERR_REQUEST_LINE_TOO_LONG,
};
use tasty_machines::{CallError, Capacity, Link, Machine, Machines};

use super::{Placed, REMOTE_WORKSPACE, Resend, Target};

/// 이 머신 자신에게 보내는 요청 하나를 기다리는 상한.
const HERE_TIMEOUT: Duration = Duration::from_secs(30);
/// 요청의 인자를 받지 않았다. 실행이나 workspace 가 없다는 답도 같은 코드라 메시지로 가른다.
const INVALID_PARAMS: i64 = -32602;
const INTERNAL: i64 = -32603;
/// workflow 실행이 요청을 받지 않았다. 사유는 `data.reason` 에 있다.
const WORKFLOW_REFUSED: i64 = -32023;
/// 저장소의 용량·크기 상한. 같은 코드를 권한 정책의 거절(cap_blocked)도 쓰므로 메시지로 가른다.
const STORE_LIMIT: i64 = -32007;
const STORE_LIMIT_MESSAGES: [&str; 2] = ["quota_exceeded", "value_too_large"];

/// 머신 하나의 Tasty 에 닿는 길. 다른 머신은 프로필이 정한 통로로, 이 머신 자신은 이 프로세스의 IPC
/// 큐로 닿는다(자기 포트를 찾아 다시 접속하지 않는다).
pub(super) enum Reach {
    Link(Box<Link>),
    Here(HostIpcInjector),
}

impl std::fmt::Debug for Reach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Link(link) => link.fmt(f),
            Self::Here(_) => f.write_str("Here"),
        }
    }
}

impl Reach {
    pub(super) fn to(machine: &Machine, here: Option<&HostIpcInjector>) -> Result<Self, String> {
        if machine.this_machine {
            here.cloned()
                .map(Self::Here)
                .ok_or_else(|| "this machine's IPC is not ready".to_string())
        } else {
            Link::open(&machine.profile)
                .map(|link| Self::Link(Box::new(link)))
                .map_err(|e| format!("{e:#}"))
        }
    }

    pub(super) fn request(
        &self,
        method: &str,
        params: Value,
        key: Option<&str>,
    ) -> Result<Value, CallError> {
        match self {
            Self::Link(link) => link.request(method, params, key),
            Self::Here(host) => host
                .dispatch_keyed(method, params, HERE_TIMEOUT, key)
                .map_err(here_error),
        }
    }

    /// 그 머신의 예산과 쓰는 양, 그리고 조회 응답 전체(이름 붙인 한도를 읽는다).
    pub(super) fn capacity(&self) -> Result<(Capacity, Value), String> {
        let view = self
            .request("agent.budget_list", json!({}), None)
            .map_err(|e| e.to_string())?;
        let capacity =
            serde_json::from_value(view.clone()).map_err(|e| format!("agent.budget_list: {e}"))?;
        Ok((capacity, view))
    }

    /// 그 머신이 이름 붙인 한도와 자원 풀로 이 task 를 받을 수 있는가. 고르는 쪽은 받을 수 있는지만 묻고,
    /// 요소의 배정은 맡은 머신이 한다.
    pub(super) fn offers(&self, budget: &Value, needs: &Needs) -> Offer {
        for (name, want) in &needs.limits {
            let limit = &budget["limits"][name];
            let (Some(total), Some(used)) = (limit["total"].as_u64(), limit["used"].as_u64())
            else {
                return Offer::Never(format!("limit '{name}' is not defined"));
            };
            if u64::from(*want) > total {
                return Offer::Never(format!(
                    "limit '{name}' is {total}, the task asks for {want}"
                ));
            }
            if used + u64::from(*want) > total {
                return Offer::Busy(format!("limit '{name}' is in use"));
            }
        }
        for pool in &needs.pools {
            let listed = match self.request("agent.pool_list", json!({ "pool": pool }), None) {
                Ok(listed) => listed,
                Err(CallError::Refused { message, .. }) => {
                    return Offer::Never(format!("pool '{pool}': {message}"));
                }
                Err(e) => return Offer::Busy(format!("pool '{pool}': {e}")),
            };
            let Some(view) = listed["pools"].get(0) else {
                return Offer::Never(format!("pool '{pool}' is not defined"));
            };
            if let Some(error) = view["error"].as_str() {
                return Offer::Never(format!("pool '{pool}': {error}"));
            }
            let free = view["elements"]
                .as_array()
                .is_some_and(|all| all.iter().any(|e| e["state"] == "free"));
            let creates = view["scripts"]
                .as_array()
                .is_some_and(|scripts| scripts.iter().any(|s| s == "create"));
            if !free && !creates {
                return Offer::Busy(format!("pool '{pool}' has no free element"));
            }
        }
        Offer::Now
    }
}

/// 맡길 task 가 그 머신에 요구하는 것 가운데 예산 말고의 것.
#[derive(Debug, Default)]
pub(super) struct Needs {
    /// 이름 붙인 한도와 쓰는 양.
    pub(super) limits: tasty_agent::budget::Limits,
    /// 그 머신에서 요소를 받을 풀.
    pub(super) pools: Vec<String>,
}

/// 후보가 task 를 받을 수 있는가.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Offer {
    Now,
    /// 지금은 자리가 없다. 기다리면 받을 수 있다.
    Busy(String),
    /// 그 머신에는 정의가 없어 기다려도 받을 수 없다.
    Never(String),
}

/// 이 머신의 IPC 큐가 낸 실패를, 다른 머신이 같은 사실에 쓰는 답으로 옮긴다.
fn here_error(error: InjectError) -> CallError {
    let message = error.to_string();
    let refused = |code: i32| CallError::Refused {
        code: i64::from(code),
        message: message.clone(),
        data: None,
    };
    match error {
        InjectError::Rpc {
            code,
            message,
            data,
        } => CallError::Refused {
            code: i64::from(code),
            message,
            data,
        },
        InjectError::Refused(_) => refused(ERR_COMMAND_QUEUE_FULL),
        InjectError::Expired(_) => refused(ERR_EXPIRED_BEFORE_RUN),
        InjectError::Send(_) | InjectError::Timeout(_) | InjectError::Disconnected => {
            CallError::Unreachable(message)
        }
    }
}

/// 목록에 있는 머신으로 길을 연다.
pub(super) fn open(machine: &str, here: Option<&HostIpcInjector>) -> Result<Reach, String> {
    let list = Machines::path()
        .and_then(|path| Machines::load_from(&path))
        .map_err(|e| e.to_string())?;
    let entry = list
        .get(machine)
        .ok_or_else(|| format!("machine {machine} is no longer registered"))?;
    Reach::to(entry, here)
}

/// 요청 하나의 실패가 뜻하는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Meaning {
    /// 요청을 받지 않았다. 아무것도 실행하지 않았고 그대로 다시 보내면 된다.
    NotTaken,
    /// 요청을 받았지만 저장하지 못했다. 아무것도 남지 않았다.
    NotStored,
    /// 그 멱등 키의 같은 요청이 이미 실행됐고 답은 남지 않았다.
    Ran,
    /// 그 멱등 키를 다른 요청이 쓰고 있다. 이번 요청은 실행되지 않았다.
    KeyTaken,
    /// 그 머신의 처리는 저장 실패로 끝났고, 저장했는지만 모른다. 지금 조회하면 정해진다.
    MaybeStored,
    /// 실행됐는지 알 수 없다. 아직 처리 중일 수 있다.
    Unknown,
    /// 인자가 가리키는 실행이나 workspace 가 없다.
    Absent,
    /// 그 밖의 거절.
    Refused,
}

pub(super) fn meaning(error: &CallError) -> Meaning {
    let CallError::Refused {
        code,
        data,
        message,
    } = error
    else {
        return Meaning::Unknown;
    };
    let says = |key: &str, value: &str| {
        data.as_ref()
            .and_then(|data| data.get(key))
            .and_then(Value::as_str)
            == Some(value)
    };
    // 코드와 관계없이 결과를 모른다고 밝힌 답이 먼저다. 저장 실패가 함께 있으면 writer 가 그 요청을 끝낸
    // 뒤의 답이다. writer 가 사라졌다는 답도 실행을 마쳤거나 시작하지 않고 버린 뒤에만 나온다.
    if says("outcome", "unknown") {
        let ended = *code == INTERNAL
            && data
                .as_ref()
                .is_some_and(|data| data["storage_failure"].is_string());
        return if ended {
            Meaning::MaybeStored
        } else {
            Meaning::Unknown
        };
    }
    let possibly_active = data
        .as_ref()
        .is_some_and(|data| data["possibly_active"] == json!(true));
    let one_of = |codes: &[i32]| codes.iter().any(|known| i64::from(*known) == *code);
    match *code {
        _ if one_of(&[
            ERR_CONNECTION_LIMIT_REACHED,
            ERR_COMMAND_QUEUE_FULL,
            ERR_FIRST_LINE_IDLE,
            ERR_EXPIRED_BEFORE_RUN,
        ]) =>
        {
            Meaning::NotTaken
        }
        // 결과를 모르는 저장 실패는 위에서 걸렀다. 남은 것은 확정하지 않았다고 정해진 실패다(큐 포화,
        // 종료 중인 writer, 시작하지 못한 트랜잭션, 저장소의 거절, 본문 panic). 일부만 반영했다고 밝힌
        // 답은 제외한다.
        INTERNAL if !possibly_active => Meaning::NotStored,
        STORE_LIMIT if STORE_LIMIT_MESSAGES.iter().any(|m| message.starts_with(m)) => {
            Meaning::NotStored
        }
        _ if one_of(&[ERR_IDEMPOTENT_RESULT_DISCARDED]) => Meaning::Ran,
        _ if one_of(&[ERR_IDEMPOTENCY_KEY_CONFLICT]) => Meaning::KeyTaken,
        INVALID_PARAMS if placed::says_absent(message) => Meaning::Absent,
        INVALID_PARAMS => Meaning::Refused,
        WORKFLOW_REFUSED if says("reason", "run_not_found") => Meaning::Absent,
        WORKFLOW_REFUSED => Meaning::Refused,
        _ if one_of(&[ERR_REQUEST_LINE_TOO_LONG]) => Meaning::Refused,
        _ => Meaning::Unknown,
    }
}

/// task 를 돌릴 workspace 의 id. 그 이름의 workspace 가 없으면 만든다.
pub(super) fn workspace(link: &Reach) -> Result<u32, CallError> {
    let list = link.request("workspace.list", json!({}), None)?;
    let found = list.as_array().into_iter().flatten().find_map(|row| {
        (row.get("name")?.as_str()? == REMOTE_WORKSPACE)
            .then(|| row.get("id")?.as_u64())
            .flatten()
    });
    let id = match found {
        Some(id) => id,
        None => link
            .request("workspace.create", json!({"name": REMOTE_WORKSPACE}), None)?
            .get("id")
            .and_then(Value::as_u64)
            .ok_or_else(|| CallError::Unreachable("workspace.create answered no id".into()))?,
    };
    u32::try_from(id).map_err(|_| CallError::Unreachable("workspace id out of range".into()))
}

/// 러너를 켠다. 이미 켜져 있으면 바뀌는 것이 없다. 앞의 러너가 아직 멈추는 중이거나 스레드를 만들지
/// 못하면 그 머신은 오류 없이 `running: false` 로 답한다. 그것은 켜지 못한 것으로 본다.
pub(super) fn start_runner(link: &Reach, workspace_id: u32) -> Result<(), CallError> {
    let status = link.request(
        "agent.task_run",
        json!({"workspace_id": workspace_id, "action": "start"}),
        None,
    )?;
    match status.get("running") {
        None | Some(Value::Bool(true)) => Ok(()),
        Some(_) => Err(CallError::Unreachable(format!(
            "the runner did not start, its state is {}",
            status["state"]
        ))),
    }
}

/// 그 머신에서 지금 답하는 호스트의 id. 호스트가 다시 시작하면 바뀐다. 주지 않는 호스트면 `None` 이다.
pub(super) fn instance(link: &Reach) -> Result<Option<String>, CallError> {
    let info = link.request("system.info", json!({}), None)?;
    Ok(info
        .get("instance_id")
        .and_then(Value::as_str)
        .map(str::to_string))
}

/// 제출 하나의 결과.
pub(super) enum Handed {
    Accepted(Placed),
    /// 그 머신이 제출을 받아 보고 접수하지 않았거나 저장하지 못했다. 남은 실행이 없고, 같은 키의 제출이 뒤늦게
    /// 닿아도 같은 답을 받는다.
    Busy(String),
    /// 그 머신이 제출을 받지 않았다. 이번 제출은 실행되지 않았다.
    NotTaken(String),
    /// 정의를 받지 않았다. 다시 보내도 같다.
    Refused(String),
    /// 같은 제출을 다시 보내지 말라는 답이다. 실행이 있는지는 조회로만 확인한다.
    LookUp(Resend, String),
    /// 접수했는지 모른다.
    Unknown(String),
    /// 저장에 실패했다는 답을 받았고, 그 머신이 읽지 못한 실행 기록이 있어 남은 실행이 없다고 확인하지 못했다.
    Unreadable(String),
}

/// `sent` 에 적은 workspace 와 키로 제출한다. 같은 `sent` 로 다시 부르면 같은 요청이라, 앞의 제출이
/// 닿았어도 그 머신은 한 번만 실행한다.
pub(super) fn submit(link: &Reach, sent: &Target, params: &Value) -> Handed {
    let request = match placed::submission(params, sent.workspace_id) {
        Ok(request) => request,
        Err(message) => return Handed::Refused(message),
    };
    match link.request("agent.workflow_submit", request, Some(&sent.key)) {
        Ok(answer) if answer.get("admission") == Some(&json!("busy")) => {
            Handed::Busy("busy".into())
        }
        Ok(answer) => match answer.get("id").and_then(Value::as_str) {
            Some(id) => Handed::Accepted(sent.accepted_as(id)),
            None => Handed::Unknown("workflow_submit answered no id".into()),
        },
        Err(error) => {
            let why = error.to_string();
            match meaning(&error) {
                Meaning::NotTaken => Handed::NotTaken(why),
                Meaning::NotStored => Handed::Busy(why),
                // 같은 키의 실행이 조회되면 저장된 것이고, 조회에 없으면 저장하지 못한 것이다.
                Meaning::MaybeStored => match find_run(link, sent) {
                    Ok(Lookup::Found(at)) => Handed::Accepted(at),
                    Ok(Lookup::Absent) => Handed::Busy(why),
                    Ok(Lookup::Unreadable(unread)) => {
                        Handed::Unreadable(format!("{why}; {unread}"))
                    }
                    Err(error) => Handed::Unknown(format!("{why}; {error}")),
                },
                Meaning::Ran => Handed::LookUp(Resend::Ran, why),
                Meaning::KeyTaken => Handed::LookUp(Resend::KeyTaken, why),
                Meaning::Unknown => Handed::Unknown(why),
                Meaning::Absent | Meaning::Refused => Handed::Refused(why),
            }
        }
    }
}

/// 멱등 키로 실행을 찾은 결과.
pub(super) enum Lookup {
    Found(Placed),
    Absent,
    /// 나온 실행은 없지만 그 머신이 읽지 못한 실행 기록이 있다. 그 기록이 이 키의 실행일 수 있다.
    Unreadable(String),
}

/// 이 키로 접수한 실행을 제출한 곳에서 찾는다. workspace 를 지정해야 그 머신이 다시 시작해 workspace 가
/// 목록에서 사라졌어도 남은 실행 기록을 찾는다. 읽지 못한 기록을 알리지 않는 머신(0.17.3 까지)에서는 그런
/// 기록이 있어도 [`Lookup::Absent`] 다.
pub(super) fn find_run(link: &Reach, sent: &Target) -> Result<Lookup, CallError> {
    let list = link.request(
        "agent.workflow_list",
        json!({"workspace_id": sent.workspace_id, "request_key": sent.key}),
        None,
    )?;
    let runs = list
        .get("workflows")
        .and_then(Value::as_array)
        .ok_or_else(|| CallError::Unreachable("workflow_list answered no workflows".into()))?;
    let Some(run) = runs.first() else {
        let unread = list["unreadable"].as_array().into_iter().flatten().next();
        return Ok(unread.map_or(Lookup::Absent, |record| {
            Lookup::Unreadable(format!(
                "a workflow run record on the machine cannot be read: {record}"
            ))
        }));
    };
    match run.get("id").and_then(Value::as_str) {
        Some(id) => Ok(Lookup::Found(sent.accepted_as(id))),
        None => Err(CallError::Unreachable(
            "workflow_list answered a run without its id".into(),
        )),
    }
}

/// 그 머신이 끝난 실행의 프로세스까지 정리했는가. 실행 삭제의 미리보기로 묻는다: 그 머신은 프로세스가
/// 끝난 것을 확인하지 못한 task 가 있으면 삭제를 거절한다. 미리보기는 아무것도 지우지 않는다.
/// 실행이 끝난 것을 조회로 확인한 뒤에만 부른다.
pub(super) fn settled(link: &Reach, at: &Placed) -> Result<bool, CallError> {
    match preview_delete(link, at.workspace_id, &at.run_id, None) {
        Ok(()) => Ok(true),
        // 방금 조회한 실행이므로 인자 오류는 정리 중이라는 거절이다.
        Err(CallError::Refused {
            code: INVALID_PARAMS,
            ..
        }) => Ok(false),
        Err(error) if meaning(&error) == Meaning::Absent => Ok(true),
        Err(error) => Err(error),
    }
}

/// 제출의 멱등 키를 먼저 차지한 결과.
pub(super) enum Occupied {
    /// 이 키를 차지했다. 뒤늦게 닿는 제출은 같은 키의 다른 요청이라 거절된다.
    Ours,
    /// 그 머신이 이 키의 제출을 이미 안다.
    ByTheSubmission,
}

/// 아직 닿지 않은 제출이 뒤늦게 실행되지 않도록 그 키를 다른 요청으로 차지한다. 요청은 있을 수 없는
/// 실행의 삭제 미리보기라 그 머신에서 아무것도 바꾸지 않는다.
pub(super) fn occupy_key(link: &Reach, sent: &Target) -> Result<Occupied, CallError> {
    match preview_delete(link, sent.workspace_id, "withdrawn", Some(&sent.key)) {
        Err(error) if meaning(&error) == Meaning::KeyTaken => Ok(Occupied::ByTheSubmission),
        Err(CallError::Refused {
            code: WORKFLOW_REFUSED,
            ..
        }) => Ok(Occupied::Ours),
        Ok(()) => Err(CallError::Unreachable(
            "the preview named a run that cannot exist".into(),
        )),
        Err(error) => Err(error),
    }
}

fn preview_delete(
    link: &Reach,
    workspace_id: u32,
    run_id: &str,
    key: Option<&str>,
) -> Result<(), CallError> {
    link.request(
        "agent.workflow_delete",
        json!({"workspace_id": workspace_id, "run_id": run_id, "dry_run": true}),
        key,
    )
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(code: i64, data: Option<Value>) -> CallError {
        says(code, "", data)
    }

    fn says(code: i64, message: &str, data: Option<Value>) -> CallError {
        CallError::Refused {
            code,
            message: message.into(),
            data,
        }
    }

    #[test]
    fn each_answer_means_what_the_error_contract_says() {
        use Meaning::*;
        let busy = json!({"storage_failure": "busy", "writer": "saturated"});
        let closed = json!({"storage_failure": "other", "writer": "closed"});
        // 트랜잭션을 시작하지 못한 실패에는 outcome 이 없다.
        let before = |failure: &str| json!({ "storage_failure": failure });
        let lost = |failure: &str| json!({"storage_failure": failure, "outcome": "unknown"});
        for (code, data, expected) in [
            (-32062, None, NotTaken),
            (-32065, None, NotTaken),
            (-32066, None, NotTaken),
            (-32067, None, NotTaken),
            (-32061, None, Unknown),
            (-32063, None, KeyTaken),
            (-32064, None, Ran),
            (-32603, None, NotStored),
            (-32603, Some(before("io")), NotStored),
            (-32603, Some(before("busy")), NotStored),
            (-32603, Some(before("other")), NotStored),
            (
                -32603,
                Some(json!({"graph_id": "g", "possibly_active": true})),
                Unknown,
            ),
            (-32603, Some(busy), NotStored),
            (-32603, Some(closed), NotStored),
            (-32603, Some(lost("disk_full")), MaybeStored),
            (-32603, Some(lost("io")), MaybeStored),
            (-32603, Some(lost("busy")), MaybeStored),
            (-32603, Some(lost("other")), MaybeStored),
            (-32603, Some(json!({"outcome": "unknown"})), Unknown),
            (-32061, Some(lost("io")), Unknown),
            (-32602, None, Refused),
            (-32023, Some(json!({"reason": "run_not_found"})), Absent),
            (
                -32023,
                Some(json!({"reason": "workflow_not_finished"})),
                Refused,
            ),
            (-32060, None, Refused),
            (-32000, None, Unknown),
        ] {
            let error = refused(code, data);
            assert_eq!(meaning(&error), expected, "{error:?}");
        }
        assert_eq!(meaning(&CallError::Unreachable("eof".into())), Unknown);
        let no_workspace =
            tasty_utils::target::unowned_target_message("workspace", 4, "agent.workflow_get");
        for (code, message, expected) in [
            (
                -32007,
                "quota_exceeded (regular): used 9, limit 8",
                NotStored,
            ),
            (-32007, "value_too_large: 9 bytes > 8", NotStored),
            (-32007, "policy 'ops' blocks cap 'workspace.write'", Unknown),
            (-32602, "unknown workflow id: w:w-1-000999", Absent),
            (-32602, no_workspace.as_str(), Absent),
            // 0.17.3 까지의 머신이 해석하지 못한 기록에 내는 답.
            (-32602, "workflow_run is not json", Refused),
            (
                -32602,
                "workflow_job has unsupported record_format \"x\"",
                Refused,
            ),
        ] {
            let error = says(code, message, None);
            assert_eq!(meaning(&error), expected, "{error:?}");
        }
    }

    #[test]
    fn a_failure_of_this_machines_queue_says_whether_the_request_ran() {
        let wait = Duration::from_secs(1);
        let of = |error| meaning(&here_error(error));
        assert_eq!(of(InjectError::Expired(wait)), Meaning::NotTaken);
        assert_eq!(of(InjectError::Timeout(wait)), Meaning::Unknown);
        assert_eq!(of(InjectError::Disconnected), Meaning::Unknown);
    }
}
