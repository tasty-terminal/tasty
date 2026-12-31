//! 요청 채널로 온 `network.*` 요청을 가르고, 한 칸 넘기기(`network.relay`)를 처리한다.
//!
//! `route`가 비었으면 받은 노드가 마지막 노드다. 실린 메서드를 자기에게 온 요청으로 처리한다. 아니면
//! `route`의 첫 기기로 가는 하위 채널에 나머지를 넘긴다. 넘기는 것은 자기가 속한 네트워크의 상위가 보낸
//! 것뿐이다. 넘기는 노드가 낸 실패는 오류의 `data.relay`로 마지막 노드의 실패와 구분한다.

use std::time::Duration;

use serde_json::{Value, json};
use tasty_network_nodes::{
    APPLY_METHOD, ApplyRequest, CONFIGURE_METHOD, HOLDS_METHOD, OFFER_METHOD, PULL_METHOD,
    RELAY_METHOD, RELEASE_METHOD, RelayRequest,
};

use crate::channels::{CallError, WhenBusy, millis};
use crate::results::SUBMIT_METHOD;
use crate::{ERR_NETWORK_REFUSED, NetworkNodes, Refusal, TIMEOUT_MS_RANGE};

/// 마지막 노드가 이 crate 밖에서 처리하는 메서드. 이 프로그램의 일반 요청으로 넘긴다.
/// 라벨 재조회와, 마스터가 맡긴 workflow의 제출 · 조회 · 취소에 쓰는 것이다.
pub const HOST_METHODS: &[&str] = &[
    "system.info",
    "agent.budget_list",
    "agent.pool_list",
    SUBMIT_METHOD,
    "agent.workflow_list",
    "agent.workflow_get",
    "agent.workflow_cancel",
    "agent.workflow_fill",
    "agent.workflow_answer",
    "agent.workflow_delete",
    "agent.task_run",
];

/// 답이 한 프레임을 넘었다는 요청 채널의 오류 코드. 넘기는 노드가 그대로 위로 올린다.
const RESPONSE_TOO_LARGE: &str = "net.response_too_large";

/// 마지막 노드에서 [`HOST_METHODS`]의 요청을 처리하는 함수: 메서드, 인자, 멱등 키.
pub type HostCall<'a> = &'a dyn Fn(&str, Value, Option<String>) -> Result<Value, Value>;

fn method_not_found(message: &str) -> Value {
    json!({ "code": tasty_ipc::protocol::METHOD_NOT_FOUND, "message": message })
}

impl NetworkNodes {
    /// 요청 채널로 온 `network.*` 요청 하나의 답. 오류는 JSON-RPC 오류 객체다. `sender`는 handshake가
    /// 확인한 보낸 쪽의 기기 ID다.
    pub fn answer(
        &self,
        sender: &str,
        method: &str,
        params: Value,
        host: HostCall<'_>,
    ) -> Result<Value, Value> {
        match method {
            CONFIGURE_METHOD => self.answer_configure(sender, params),
            APPLY_METHOD => self.answer_apply(sender, params),
            RELEASE_METHOD => self.answer_release(sender, params),
            RELAY_METHOD => self.answer_relay(sender, params, host),
            PULL_METHOD => self.answer_pull(sender, params),
            _ => Err(method_not_found("Method not found on the request channel")),
        }
    }

    fn answer_relay(
        &self,
        sender: &str,
        params: Value,
        host: HostCall<'_>,
    ) -> Result<Value, Value> {
        let relay: RelayRequest = serde_json::from_value(params).map_err(
            |error| json!({ "code": -32602, "message": format!("Invalid relay request: {error}") }),
        )?;
        let Some((next, passed)) = relay.next() else {
            return self.deliver(sender, relay, host);
        };
        let me = self.device_id().map_err(|refusal| refusal.error())?;
        let stopped = |reason: &'static str, sent: bool, message: String| {
            let mut error = Refusal::new(reason, message).error();
            error["data"]["relay"] = json!({ "at": me, "next": next, "sent": sent });
            error
        };
        let membership = self.read_membership().map_err(|refusal| refusal.error())?;
        let Some(membership) = membership.filter(|own| own.from_parent(&relay.master, sender))
        else {
            return Err(stopped(
                "not_member",
                false,
                "this Tasty passes on only what the node above it in its own network sends".into(),
            ));
        };
        if !membership.has_below(&next) {
            return Err(stopped(
                "not_below",
                false,
                "the next node is not below this one in the flow".into(),
            ));
        }
        // 보낸 쪽이 적은 시한을 그대로 믿고 끝없이 기다리지 않는다.
        let timeout = Duration::from_millis(relay.timeout_ms.min(TIMEOUT_MS_RANGE.1));
        tracing::info!(method = %passed.method, %next, left = passed.route.len(), "passing a network request on to the node below");
        // 아래 노드에는 보내는 때에 남은 시간을 적는다. 넘기는 노드마다 시한이 새로 시작되지 않는다.
        let sent = self.call_below(
            &next,
            RELAY_METHOD,
            &|left| {
                json!(RelayRequest {
                    timeout_ms: millis(left),
                    ..passed.clone()
                })
            },
            timeout,
            WhenBusy::of(&passed.method),
        );
        match sent {
            Ok(answer) => {
                if passed.route.is_empty()
                    && passed.method == APPLY_METHOD
                    && let Ok(applied) =
                        serde_json::from_value::<ApplyRequest>(passed.params.clone())
                {
                    self.note_applied_below(&next, &applied.config_id);
                }
                // 같은 마스터가 다시 편입한 노드에 보내려던 옛 해제는 더 보내지 않는다.
                if passed.method == APPLY_METHOD {
                    let target = passed.route.last().unwrap_or(&next);
                    if let Ok(applied) =
                        serde_json::from_value::<ApplyRequest>(passed.params.clone())
                    {
                        self.applied_again(&passed.master, target, &applied.config_id);
                    }
                }
                Ok(answer)
            }
            // 아래에서 난 오류는 고치지 않고 올린다.
            Err(CallError::Remote(error)) => Err(error),
            Err(CallError::TooLarge) => Err(json!({ "code": RESPONSE_TOO_LARGE })),
            Err(error @ CallError::NoProfile) => Err(stopped(
                "relay_not_sent",
                false,
                crate::membership::describe(&error),
            )),
            Err(CallError::NotSent(why)) => Err(stopped("relay_not_sent", false, why)),
            Err(CallError::NoAnswer(why)) => Err(stopped("relay_no_answer", true, why)),
        }
    }

    /// 마지막 노드로서 실린 요청을 처리한다. 받는 메서드는 허용 목록뿐이다. 구성 요청 · 구성 적용 · 해제는
    /// 각자의 받는 조건을 따르고, 그 밖의 메서드는 자기 네트워크의 상위가 보낸 것만 받는다.
    fn deliver(
        &self,
        sender: &str,
        relay: RelayRequest,
        host: HostCall<'_>,
    ) -> Result<Value, Value> {
        match relay.method.as_str() {
            CONFIGURE_METHOD => self.answer_configure(sender, relay.params),
            APPLY_METHOD => self.answer_apply(sender, relay.params),
            RELEASE_METHOD => self.answer_release(sender, relay.params),
            method
                if [OFFER_METHOD, HOLDS_METHOD].contains(&method)
                    || HOST_METHODS.contains(&method) =>
            {
                let membership = self.read_membership().map_err(|refusal| refusal.error())?;
                if !membership.is_some_and(|own| own.from_parent(&relay.master, sender)) {
                    return Err(Refusal::new(
                        "not_member",
                        "this Tasty takes that request only from the node above it in its own network",
                    )
                    .error());
                }
                if method == OFFER_METHOD {
                    return self.answer_offer(&relay.params, host);
                }
                if method == HOLDS_METHOD {
                    return self.answer_holds(&relay.master, &relay.params);
                }
                if method == SUBMIT_METHOD
                    && let Some(key) = relay.key.clone()
                {
                    self.takes_work().map_err(|refusal| refusal.error())?;
                    // 접수되기 전에 적어야 바로 끝난 workflow의 결과도 담긴다.
                    let taking = self
                        .take_on(&key, &relay.master)
                        .map_err(|refusal| refusal.error())?;
                    let answer = host(method, relay.params, relay.key);
                    taking.answered(answer.as_ref().ok());
                    return answer;
                }
                host(method, relay.params, relay.key)
            }
            _ => Err(method_not_found(
                "Method not accepted through network.relay",
            )),
        }
    }
}

/// 넘기는 노드가 낸 실패인가. 마지막 노드가 낸 오류에는 `data.relay`가 없다.
pub(crate) fn failed_on_the_way(error: &Value) -> bool {
    error.pointer("/data/relay").is_some()
}

/// 오류 객체에 적힌 받지 않은 까닭.
pub(crate) fn reason_of(error: &Value) -> Option<&str> {
    if error.get("code").and_then(Value::as_i64) != Some(i64::from(ERR_NETWORK_REFUSED)) {
        return None;
    }
    error.pointer("/data/reason").and_then(Value::as_str)
}
