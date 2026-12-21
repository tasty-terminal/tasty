//! Desktop hooks and IPC replies for the shared child request state.
use crate::core::child_parent::ParentKey;
pub(crate) use shared::{Adopted, CALL_REPLY_LIMIT, CallState, ERR_OUTCOME_UNKNOWN, Outgoing};
use std::time::Instant;
use tasty_ipc::agent_child::CallOutcome;
use tasty_remote::agent_child as shared;
type Hooks = std::sync::Arc<std::sync::Mutex<crate::surface_hooks::HookManager>>;
pub(crate) type Call = shared::Call<ParentKey>;
pub(crate) type Client = shared::Client<ParentKey, Hooks>;
#[cfg(test)]
pub(crate) type Child = shared::Child<Hooks>;
#[cfg(test)]
use shared::Session;
use std::sync::{LazyLock, Mutex, MutexGuard};
#[cfg(test)]
use std::time::Duration;

use serde_json::{Value, json};
use tasty_ipc::agent_child::AgentServerMsg;
use tasty_ipc::protocol::JsonRpcResponse;

static CLIENT: LazyLock<Mutex<Client>> = LazyLock::new(|| Mutex::new(Client::default()));

/// client 쪽 원격 자식 상태.
pub(crate) fn client() -> MutexGuard<'static, Client> {
    CLIENT.lock().unwrap_or_else(|poisoned| {
        tracing::warn!("attach agent client state was poisoned; keeping its entries");
        poisoned.into_inner()
    })
}

/// `attach.agent_call` 의 미룬 응답. 아직이면 None 이다. 상한을 넘으면 결과불명으로 답하고, 그 뒤 생긴
/// 자식은 plugin 수신 메서드로 재결합한다.
pub(crate) fn call_reply(
    call_id: u64,
    id: Value,
    now: Instant,
    limit: std::time::Duration,
) -> Option<JsonRpcResponse> {
    let mut client = client();
    let Some(call) = client.calls.get_mut(&call_id) else {
        return Some(JsonRpcResponse::error(
            id,
            ERR_OUTCOME_UNKNOWN,
            format!("remote agent call {call_id} outcome unknown: its record expired"),
        ));
    };
    let unknown = |why: &str| {
        JsonRpcResponse::error(
            id.clone(),
            ERR_OUTCOME_UNKNOWN,
            format!("remote agent call {call_id} outcome unknown: {why}"),
        )
    };
    let response = match (&call.state, &call.outcome) {
        // 등록하지 못한 자식은 성공으로 돌려주지 않는다. late 로 넘겨 plugin 이 그 자식을 닫게 한다.
        (CallState::Done, Some(CallOutcome::Ok { .. })) if !call.unregistered.is_empty() => {
            call.late = true;
            JsonRpcResponse::error(
                id.clone(),
                -32000,
                format!(
                    "remote agent call {call_id}: the remote child could not be registered under its parent here and is being closed"
                ),
            )
        }
        (CallState::Done, Some(CallOutcome::Ok { result })) => JsonRpcResponse::success(
            id.clone(),
            json!({
                "call_id": call_id,
                "result": result,
                "children": call.adopted.iter().map(|a| json!({
                    "surface_id": a.local,
                    "remote_surface_id": a.remote,
                    "index": a.index,
                })).collect::<Vec<_>>(),
            }),
        ),
        (CallState::Done, Some(CallOutcome::Error(e))) => {
            call.late = true;
            JsonRpcResponse::error(id.clone(), e.code, &e.message)
        }
        (CallState::Done, None) => {
            call.late = true;
            unknown("no result")
        }
        (CallState::Unknown(why), _) => {
            call.late = true;
            unknown(why)
        }
        (CallState::Waiting | CallState::Adopting, _)
            if now.duration_since(call.started) > limit =>
        {
            call.late = true;
            unknown("no answer within the time limit")
        }
        _ => return None,
    };
    call.replied = true;
    Some(response)
}

/// client 쪽 요약(조회용).
pub(crate) fn client_summary() -> Value {
    let client = client();
    json!({
        "calls": client.calls.iter().map(|(id, c)| json!({
            "call_id": id,
            "workspace": c.workspace,
            "namespace": c.namespace,
            "state": format!("{:?}", c.state),
            "committed": c.committed,
            "late": c.late,
        })).collect::<Vec<_>>(),
        "children": client.children.iter().map(|(l, c)| json!({
            "surface_id": l,
            "remote_surface_id": c.remote,
            "workspace": c.workspace,
            "namespace": c.namespace,
            "gone": c.gone_at.is_some(),
        })).collect::<Vec<_>>(),
    })
}

/// holder 연결에서 받은 메시지를 세션 pump 로 넘긴다.
pub(crate) fn client_receive(workspace: u32, msg: AgentServerMsg) {
    client().inbox.push((workspace, msg));
}

/// 원격 자식 mirror surface 가 닫힌다. 늦은 종료 통지를 위해 훅을 옮겨 두고 기록을 남긴다.
pub(crate) fn client_surface_closing(
    surface: u32,
    hooks: Vec<(
        crate::surface_hooks::HookEvent,
        crate::surface_hooks::HookBinding,
        bool,
    )>,
) {
    let mut client = client();
    let Some(child) = client.children.get_mut(&surface) else {
        return;
    };
    if child.gone_at.is_some() {
        return;
    }
    child.gone_at = Some(Instant::now());
    let mut manager = crate::surface_hooks::HookManager::new();
    for (event, binding, once) in hooks {
        manager.add_hook(surface, event, binding, once);
    }
    child.hooks = Some(std::sync::Arc::new(Mutex::new(manager)));
}

/// 이 client 에 등록된 원격 자식이면 그 holder 연결이 지금 이어져 있는지. 원격 자식이 아니면 None 이다.
pub(crate) fn remote_child_connected(surface: u32) -> Option<bool> {
    let client = client();
    let child = client.children.get(&surface)?;
    Some(
        child.gone_at.is_none()
            && client
                .sessions
                .get(&child.workspace)
                .is_some_and(|s| s.connected && s.origin.is_some()),
    )
}

pub(crate) fn is_client_child(surface: u32) -> bool {
    client().children.contains_key(&surface)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(ws: u32, parent: Option<ParentKey>) -> Call {
        Call {
            workspace: ws,
            plugin: "p".into(),
            namespace: "p".into(),
            parent,
            role: None,
            nickname: None,
            started: Instant::now(),
            sent: true,
            state: CallState::Waiting,
            outcome: None,
            spawned: Vec::new(),
            adopted: Vec::new(),
            unregistered: Vec::new(),
            replied: false,
            committed: false,
            late: false,
            late_sent: false,
            late_retry_at: None,
            wire: None,
        }
    }

    /// 보내기 전에 거절한 call 은 결과불명이 아니라 실패다. plugin 은 다시 보내지 않고 오류로 끝낸다.
    #[test]
    fn a_call_refused_before_sending_ends_as_a_failure() {
        let mut c = Client::default();
        c.calls.insert(1, call(4, Some(ParentKey::Surface(9))));
        c.refuse_call(1, "inherit_cwd surface 7 is outside the mirror".into());
        let refused = &c.calls[&1];
        assert_eq!(refused.state, CallState::Done);
        assert_eq!(
            refused.outcome,
            Some(CallOutcome::Error(tasty_ipc::agent_child::CallError {
                code: -32602,
                message: "inherit_cwd surface 7 is outside the mirror".into(),
            }))
        );
    }

    #[test]
    fn a_server_restart_ends_waiting_calls_as_unknown_and_a_reconnect_resends_them() {
        let mut c = Client::default();
        c.calls.insert(1, call(4, None));
        c.hello_ack(4, "t".into(), 1, false);
        // 처음 hello 는 재시작이 아니다.
        assert_eq!(c.calls[&1].state, CallState::Waiting);
        assert!(!c.calls[&1].sent);
        c.calls.get_mut(&1).unwrap().sent = true;
        c.hello_ack(4, "t2".into(), 2, false);
        assert!(matches!(c.calls[&1].state, CallState::Unknown(_)));
    }

    #[test]
    fn spawned_children_are_adopted_before_the_call_is_done_and_commit_needs_the_owner() {
        let mut c = Client::default();
        c.calls.insert(1, call(4, Some(ParentKey::Surface(3))));
        c.call_result(
            1,
            CallOutcome::Ok {
                result: serde_json::json!({}),
            },
            vec![9],
        );
        assert_eq!(c.calls[&1].state, CallState::Adopting);
        assert!(c.commit(1, "p").is_err());
        c.adopted(
            1,
            vec![Adopted {
                local: 20,
                remote: 9,
                index: 1,
            }],
            Vec::new(),
        );
        assert_eq!(c.local_of(4, 9), Some(20));
        assert!(c.commit(1, "q").is_err());
        assert_eq!(c.commit(1, "p").unwrap(), vec![9]);
        assert!(matches!(
            c.outgoing.last(),
            Some((4, Outgoing::Commit { call_id: 1, .. }))
        ));
    }

    #[test]
    fn a_closed_session_ends_its_calls_as_unknown_and_marks_its_children_gone() {
        let mut c = Client::default();
        c.calls.insert(1, call(4, None));
        c.calls.insert(2, call(5, None));
        c.children.insert(
            20,
            Child {
                workspace: 4,
                remote: 9,
                plugin: "p".into(),
                namespace: "p".into(),
                gone_at: None,
                hooks: None,
            },
        );
        c.sessions.entry(4).or_default();
        c.forget_session(4, Instant::now());
        assert!(matches!(c.calls[&1].state, CallState::Unknown(_)));
        assert_eq!(c.calls[&2].state, CallState::Waiting);
        assert!(c.children[&20].gone_at.is_some());
        assert!(!c.sessions.contains_key(&4));
    }

    /// 등록하지 못한 자식은 성공으로 돌려주지 않고, plugin 이 원격 kill 로 닫을 수 있게 원격 자식으로 남긴다.
    #[test]
    fn a_child_that_could_not_be_registered_goes_to_the_late_path() {
        // 전역 상태를 쓰므로 다른 시험과 겹치지 않는 번호를 쓴다.
        let id = 9_100_002;
        {
            let mut c = client();
            let mut adopting = call(4, Some(ParentKey::Surface(3)));
            adopting.outcome = Some(CallOutcome::Ok {
                result: serde_json::json!({}),
            });
            adopting.spawned = vec![9];
            c.calls.insert(id, adopting);
            c.adopted(id, Vec::new(), vec![(21, 9)]);
        }
        let reply = call_reply(
            id,
            serde_json::json!(1),
            Instant::now(),
            Duration::from_secs(35),
        )
        .expect("answered");
        let mut c = client();
        let call = c.calls.remove(&id).expect("kept");
        let child = c.children.remove(&21);
        assert_eq!(reply.error.as_ref().map(|e| e.code), Some(-32000));
        assert!(call.late, "the plugin closes it through late_spawn");
        assert_eq!(call.unregistered, vec![(21, 9)]);
        assert_eq!(child.map(|ch| ch.remote), Some(9), "kill can target it");
    }

    #[test]
    fn a_child_that_has_not_appeared_leaves_the_outcome_unknown() {
        // 전역 상태를 쓰므로 다른 시험과 겹치지 않는 번호를 쓴다.
        let id = 9_100_001;
        let mut waiting = call(4, Some(ParentKey::Surface(3)));
        waiting.state = CallState::Adopting;
        waiting.spawned = vec![9];
        waiting.started = tasty_utils::test_wait::ago(Duration::from_secs(40));
        client().calls.insert(id, waiting);
        let reply = call_reply(
            id,
            serde_json::json!(1),
            Instant::now(),
            Duration::from_secs(35),
        )
        .expect("answered");
        let late = client().calls.remove(&id).map(|c| c.late);
        assert_eq!(
            reply.error.as_ref().map(|e| e.code),
            Some(ERR_OUTCOME_UNKNOWN)
        );
        assert_eq!(
            late,
            Some(true),
            "a later appearance is rejoined through late_spawn"
        );
    }

    #[test]
    fn keys_are_seen_once() {
        let mut s = Session::default();
        assert!(s.first_seen("a"));
        assert!(!s.first_seen("a"));
    }
}
