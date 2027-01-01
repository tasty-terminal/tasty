//! 네트워크의 머신 하나에 보내는 요청과, 그 답이 무엇을 뜻하는지의 판정.
//!
//! 오류 코드의 뜻은 `docs/dev-guide/api-conventions.md` 의 표를 따른다. 맡기기·이어받기·기다리기·회수가
//! 모두 [`meaning`] 하나로 판정한다.

use serde_json::Value;
use tasty_agent::task::placed;
use tasty_ipc::protocol::{
    ERR_COMMAND_QUEUE_FULL, ERR_CONNECTION_LIMIT_REACHED, ERR_EXPIRED_BEFORE_RUN,
    ERR_FIRST_LINE_IDLE, ERR_IDEMPOTENCY_KEY_CONFLICT, ERR_IDEMPOTENT_RESULT_DISCARDED,
    ERR_REQUEST_LINE_TOO_LONG,
};
use tasty_network_nodes::placement::{Failure, Found, Stop, Submitted};

use super::{Network, Placed, Resend, Target};

/// 요청의 인자를 받지 않았다.
const INVALID_PARAMS: i64 = -32602;
const INTERNAL: i64 = -32603;
/// workflow 실행이 요청을 받지 않았다. 사유는 `data.reason` 에 있다.
const WORKFLOW_REFUSED: i64 = -32023;
/// 저장소의 용량·크기 상한. 같은 코드를 권한 정책의 거절(cap_blocked)도 쓰므로 메시지로 가른다.
const STORE_LIMIT: i64 = -32007;
const STORE_LIMIT_MESSAGES: [&str; 2] = ["quota_exceeded", "value_too_large"];

/// 맡길 네트워크의 머신 하나.
pub(super) struct Node {
    pub(super) network: Network,
    pub(super) device_id: String,
}

impl Node {
    pub(super) fn open(device_id: &str, network: Option<&Network>) -> Result<Self, String> {
        let network = network.ok_or("this Tasty runs without network nodes")?;
        Ok(Self {
            network: network.clone(),
            device_id: device_id.to_string(),
        })
    }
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
    /// 인자가 가리키는 실행이 없다.
    Absent,
    /// 그 밖의 거절.
    Refused,
}

pub(super) fn meaning(error: &Failure) -> Meaning {
    let (code, data, message) = match error {
        Failure::NotSent(_) => return Meaning::NotTaken,
        Failure::NoAnswer(_) => return Meaning::Unknown,
        Failure::Answered {
            code,
            data,
            message,
        } => (code, data, message),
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
        // 종료 중인 writer, 시작하지 못한 트랜잭션, 저장소의 거절, 본문 panic).
        INTERNAL => Meaning::NotStored,
        STORE_LIMIT if STORE_LIMIT_MESSAGES.iter().any(|m| message.starts_with(m)) => {
            Meaning::NotStored
        }
        _ if one_of(&[ERR_IDEMPOTENT_RESULT_DISCARDED]) => Meaning::Ran,
        _ if one_of(&[ERR_IDEMPOTENCY_KEY_CONFLICT]) => Meaning::KeyTaken,
        INVALID_PARAMS => Meaning::Refused,
        WORKFLOW_REFUSED if says("reason", "run_not_found") => Meaning::Absent,
        WORKFLOW_REFUSED => Meaning::Refused,
        _ if one_of(&[ERR_REQUEST_LINE_TOO_LONG]) => Meaning::Refused,
        _ => Meaning::Unknown,
    }
}

/// 러너를 켠다. 이미 켜져 있으면 바뀌는 것이 없다.
pub(super) fn start_runner(node: &Node) -> Result<(), Failure> {
    node.network.nodes.start_runner(&node.device_id)
}

/// 그 머신에서 지금 답하는 호스트의 id. 호스트가 다시 시작하면 바뀐다.
pub(super) fn instance(node: &Node) -> Result<Option<String>, Failure> {
    node.network.nodes.instance(&node.device_id)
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

/// `sent` 에 적은 키로 제출한다. 같은 `sent` 로 다시 부르면 같은 요청이라, 앞의 제출이
/// 닿았어도 그 머신은 한 번만 실행한다.
pub(super) fn submit(node: &Node, sent: &Target, params: &Value) -> Handed {
    let request = match placed::submission(params) {
        Ok(request) => request,
        Err(message) => return Handed::Refused(message),
    };
    let nodes = &node.network.nodes;
    match nodes.submit(&node.device_id, &sent.key, &request) {
        Ok(Submitted::Accepted) => Handed::Accepted(sent.accepted()),
        Ok(Submitted::Busy) => Handed::Busy("busy".into()),
        Err(error) => {
            let why = error.to_string();
            match meaning(&error) {
                Meaning::NotTaken => Handed::NotTaken(why),
                Meaning::NotStored => Handed::Busy(why),
                // 같은 키의 실행이 조회되면 저장된 것이고, 조회에 없으면 저장하지 못한 것이다.
                Meaning::MaybeStored => match find_run(node, sent) {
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

/// 이 키로 접수한 실행을 제출한 곳에서 찾는다.
pub(super) fn find_run(node: &Node, sent: &Target) -> Result<Lookup, Failure> {
    let found = node.network.nodes.find(&node.device_id, &sent.key)?;
    Ok(match found {
        Found::Here => Lookup::Found(sent.accepted()),
        Found::Absent => Lookup::Absent,
        Found::Unreadable(why) => Lookup::Unreadable(why),
    })
}

/// 맡긴 실행의 지금 상태. 그 머신에 그 실행이 없으면 `None` 이다.
pub(super) fn read_run(node: &Node, at: &Placed) -> Result<Option<Value>, Failure> {
    node.network.nodes.read(&node.device_id, &at.key)
}

/// 맡긴 실행의 취소를 시작한다. 이미 끝난 실행이면 거절한다.
pub(super) fn cancel_run(node: &Node, at: &Placed, why: Stop) -> Result<(), Failure> {
    node.network.nodes.cancel(&node.device_id, &at.key, why)
}

/// 그 머신에서 이 키의 실행이 모두 끝나고 그 프로세스까지 정리됐는가. 그 가운데 하나가 끝난 것을 확인한 뒤에만 부른다.
pub(super) fn settled(node: &Node, at: &Placed) -> Result<bool, Failure> {
    node.network.nodes.settled(&node.device_id, &at.key)
}

/// 제출의 멱등 키를 먼저 차지한 결과.
pub(super) enum Occupied {
    /// 이 키를 차지했다. 뒤늦게 닿는 제출은 같은 키의 다른 요청이라 거절된다.
    Ours,
    /// 그 머신이 이 키의 제출을 이미 안다.
    ByTheSubmission,
}

/// 아직 닿지 않은 제출이 뒤늦게 실행되지 않도록 그 키를 먼저 차지한다.
pub(super) fn occupy_key(node: &Node, sent: &Target) -> Result<Occupied, Failure> {
    let ours = node.network.nodes.hold_key(&node.device_id, &sent.key)?;
    Ok(if ours {
        Occupied::Ours
    } else {
        Occupied::ByTheSubmission
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn refused(code: i64, data: Option<Value>) -> Failure {
        says(code, "", data)
    }

    fn says(code: i64, message: &str, data: Option<Value>) -> Failure {
        Failure::Answered {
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
        assert_eq!(meaning(&Failure::NoAnswer("eof".into())), Unknown);
        for (code, message, expected) in [
            (
                -32007,
                "quota_exceeded (regular): used 9, limit 8",
                NotStored,
            ),
            (-32007, "value_too_large: 9 bytes > 8", NotStored),
            (-32007, "policy 'ops' blocks cap 'workspace.write'", Unknown),
        ] {
            let error = says(code, message, None);
            assert_eq!(meaning(&error), expected, "{error:?}");
        }
    }
}
