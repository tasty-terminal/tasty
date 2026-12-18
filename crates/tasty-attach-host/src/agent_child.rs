//! attach holder 연결로 원격 자식 에이전트를 만들고 관리하며, 그 완료를 부모 쪽으로 돌려보내는 제어 메시지.
//!
//! 부모(Claude/Codex 대화 또는 터미널)는 client 인스턴스에 있고 자식 프로세스는 서버 인스턴스에서 돈다.
//! client는 자기 mirror surface ID로 요청하고 서버는 자기 plugin으로 실행한다. 자식의 훅은 서버에서 처리되고
//! 그 결과는 [`AgentServerMsg::ChildNotice`]로 holder 연결을 거쳐 client에 간다. client는 자기 child
//! registry로 부모를 정해 기존 종점(완료 로그 훅)에 적용하고, plugin 고유 결과는 같은 namespace 의
//! 수신 메서드에 그대로 넘긴다. host 는 그 본문을 해석하지 않는다.
//!
//! 출처는 서버가 발급한 비공개 토큰([`AgentServerMsg::AgentHelloAck`])으로 정한다. 공개 값인 `instance_id`나
//! 재연결마다 바뀌는 연결 ID는 쓰지 않는다. 토큰은 holder 연결로만 오간다.
//!
//! 구 서버는 이 event 를 모르고 버린다. client 는 attach descriptor 에 [`CAPABILITY`] 가 있는 연결에만 보낸다.

use serde::{Deserialize, Serialize};

// 이름은 tasty-attach-protocol이 정의하고 이 경로로 다시 내보낸다.
pub use tasty_attach_protocol::AGENT_CHILDREN_CAPABILITY as CAPABILITY;
/// [`CAPABILITY`] 의 버전.
pub const VERSION: u32 = 1;

// 실행할 수 있는 plugin 과 메서드는 이 파일이 정하지 않는다. 각 plugin 매니페스트의
// `contributes.remote_attach` 선언(자기 namespace 메서드 이름)을 서버 host 가 읽어 정한다.
// host 는 메서드의 의미나 provider 별 훅 이름을 해석하지 않는다.

/// 원격 자식의 프로세스 종료. host 가 PTY 종료에서 만든다.
pub const PROCESS_EXIT: &str = "process-exit";

/// host 가 확인한 새 자식 cwd 상속 원본을 싣는 plugin 인자 이름. 값은 [`crate::stream::InheritCwd`] 의
/// wire 형태다. plugin 은 이 값을 host `terminal.spawn` 에 그대로 넘긴다. client 가 `params` 에 같은 이름을
/// 넣어도 서버가 지운다.
pub const INHERIT_CWD_PARAM: &str = "inherit_cwd";
/// 원격 holder call 문맥을 host 가 넣는 plugin 인자 이름. 일반 namespace 요청은 이 이름을 쓸 수 없다.
pub const CONTEXT_PARAM: &str = "attach_context";
/// host 가 확인한 원격 자식 surface 를 싣는 plugin 인자 이름.
pub const TARGET_PARAM: &str = "attach_target_surface";

/// 일반 namespace 요청(공개 IPC·CLI·다른 plugin)에 실려 오면 안 되는 원격 출처 표지. 있으면 그 이름이다.
/// 원격 holder 의 call 만 host 가 이 표지를 넣는다. 호출자 plugin ID 만으로 원격 출처로 보지 않는다.
pub fn reserved_marker(params: &serde_json::Value) -> Option<&'static str> {
    let map = params.as_object()?;
    if map.contains_key(CONTEXT_PARAM) {
        return Some(CONTEXT_PARAM);
    }
    if map.contains_key(TARGET_PARAM) {
        return Some(TARGET_PARAM);
    }
    map.get("parent_external")
        .and_then(serde_json::Value::as_str)
        .filter(|key| key.starts_with("attach:"))
        .map(|_| "parent_external")
}

/// 서버 child registry 에서 원격 출처 자식의 부모 키 접두사. 뒤에 출처 번호가 붙는다(`attach:o3`).
/// 비공개 토큰이 아니라 공개 순번이므로 registry·응답에 실어도 된다.
pub const PARENT_PREFIX: &str = "attach:o";

/// 서버가 원격 출처 부모 키를 만든다.
pub fn parent_key(origin: u64) -> String {
    format!("{PARENT_PREFIX}{origin}")
}

/// 원격 출처 부모 키인지. 서버 로컬 호출이 이 접두사로 부모를 지어내지 못하게 막는 데 쓴다.
pub fn is_attach_parent(key: &str) -> bool {
    key.starts_with("attach:")
}

/// client → 서버.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum AgentClientMsg {
    /// 이 연결의 출처를 정한다. 처음이면 `None`, 재연결이면 전에 받은 토큰을 보낸다.
    AgentHello {
        #[serde(default)]
        origin_token: Option<String>,
    },
    /// 서버 plugin 메서드 하나를 holder 권한으로 실행한다. anchor 는 대상 pane 의 원격 surface 다.
    /// 같은 출처가 같은 `call_id` 로 다시 보내면 서버는 다시 실행하지 않고 보관한 결과를 돌려준다
    /// (결과를 받지 못하고 끊긴 client 의 재조회).
    ///
    /// `namespace` 는 plugin IPC 접두사(`claude`)이고 `method` 는 접두사 없는 이름이다. 부모·위치·대상은
    /// host 가 정한다. 서버는 `params` 의 같은 이름 필드를 지우고 출처 부모 키·workspace·pane 과, 확인한
    /// `target_surface_id` 를 넣어 넘긴다. client 는 자기 쪽 문맥 키(`_tasty_context`·surface·parent)를 보내지 않는다.
    AgentCallRequest {
        call_id: u64,
        namespace: String,
        method: String,
        /// 대상 pane 에 있는 원격 surface. 실행 위치(workspace·pane)를 정한다.
        anchor_surface_id: u32,
        /// 다룰 기존 자식(원격 surface). 서버는 이 출처의 자식일 때만 넘긴다.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_surface_id: Option<u32>,
        #[serde(default)]
        params: serde_json::Value,
        /// 새 자식 터미널의 cwd 상속 원본(원격 surface 또는 상속 안 함). 생략하면 서버가 자기 View
        /// 선택과 자기 설정을 쓴다. 서버는 이 값을 확인해 host 예약 인자로 넘긴다.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inherit_cwd: Option<crate::stream::InheritCwd>,
    },
    /// 이 call 로 생긴 자식의 부모 경로를 client 가 다 준비했다. 서버는 그 전까지 그 자식의 통지를
    /// 보관만 하고 보내지 않는다. 준비 전에 온 완료가 수신처 없이 버려지지 않게 한다.
    AgentCallCommit {
        call_id: u64,
        remote_surface_ids: Vec<u32>,
    },
    /// 받은 통지의 처리 결과.
    ChildNoticeAck { key: String, outcome: AckOutcome },
}

pub use tasty_attach_protocol::agent_child::{
    AckOutcome, AgentServerMsg, CallError, CallOutcome, Notice,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_attach_markers_are_reserved() {
        use serde_json::json;
        assert_eq!(
            reserved_marker(&json!({ "attach_context": "x" })),
            Some(CONTEXT_PARAM)
        );
        assert_eq!(
            reserved_marker(&json!({ "attach_target_surface": 3 })),
            Some(TARGET_PARAM)
        );
        assert_eq!(
            reserved_marker(&json!({ "parent_external": "attach:o1" })),
            Some("parent_external")
        );
        assert_eq!(
            reserved_marker(&json!({ "parent_external": "codex:abc" })),
            None
        );
        assert_eq!(
            reserved_marker(&json!({ "prompt": "attach_context" })),
            None
        );
    }
    use serde_json::json;

    #[test]
    fn messages_round_trip_with_their_event_tags() {
        let hello = AgentClientMsg::AgentHello { origin_token: None };
        assert_eq!(
            serde_json::to_value(&hello).unwrap(),
            json!({"event": "agent_hello", "origin_token": null})
        );
        let notice = AgentServerMsg::ChildNotice {
            key: "s:1".into(),
            seq: 1,
            remote_surface_id: 9,
            notice: Notice::Event {
                name: "claude-idle".into(),
            },
        };
        let v = serde_json::to_value(&notice).unwrap();
        assert_eq!(v["event"], "child_notice");
        assert_eq!(v["notice"], json!({"kind": "event", "name": "claude-idle"}));
        assert_eq!(serde_json::from_value::<AgentServerMsg>(v).unwrap(), notice);
        let ack = AgentClientMsg::ChildNoticeAck {
            key: "s:1".into(),
            outcome: AckOutcome::Rejected { reason: "x".into() },
        };
        let v = serde_json::to_value(&ack).unwrap();
        assert_eq!(v["outcome"], json!({"outcome": "rejected", "reason": "x"}));
        assert_eq!(serde_json::from_value::<AgentClientMsg>(v).unwrap(), ack);
    }

    /// 다른 기능의 raw event 와 섞여도 서로의 파서가 가져가지 않는다.
    #[test]
    fn other_raw_events_do_not_parse_as_agent_messages() {
        let other = json!({"event": "explorer_op_request", "op_id": 1, "op": {}});
        assert!(serde_json::from_value::<AgentClientMsg>(other.clone()).is_err());
        assert!(serde_json::from_value::<AgentServerMsg>(other).is_err());
    }

    #[test]
    fn only_retry_later_keeps_a_notice() {
        assert!(AckOutcome::Recorded.settles());
        assert!(AckOutcome::Duplicate.settles());
        assert!(AckOutcome::Rejected { reason: "r".into() }.settles());
        assert!(!AckOutcome::RetryLater.settles());
    }

    #[test]
    fn the_parent_key_is_public_and_recognizable() {
        assert_eq!(parent_key(3), "attach:o3");
        assert!(is_attach_parent("attach:o3"));
        assert!(!is_attach_parent("codex:t1"));
    }

    /// 원격 자식 요청도 같은 값 형태를 쓰고, 모르는 값이 메시지 전체를 깨지 않는다.
    #[test]
    fn agent_calls_read_the_same_shapes() {
        use serde_json::json;
        let call = |inherit_cwd: serde_json::Value| {
            let mut msg = json!({
                "event": "agent_call_request", "call_id": 1, "namespace": "claude",
                "method": "spawn", "anchor_surface_id": 3, "params": {},
            });
            if !inherit_cwd.is_null() {
                msg["inherit_cwd"] = inherit_cwd;
            }
            match serde_json::from_value::<AgentClientMsg>(msg).expect("call") {
                AgentClientMsg::AgentCallRequest { inherit_cwd, .. } => inherit_cwd,
                other => panic!("not a call: {other:?}"),
            }
        };
        assert_eq!(call(serde_json::Value::Null), None);
        assert_eq!(
            call(json!({"surface": 5})),
            Some(crate::stream::InheritCwd::Surface(5))
        );
        assert_eq!(
            call(json!("none")),
            Some(crate::stream::InheritCwd::NoInherit)
        );
        assert_eq!(
            call(json!(1)),
            Some(crate::stream::InheritCwd::Unknown(json!(1)))
        );
    }
}
