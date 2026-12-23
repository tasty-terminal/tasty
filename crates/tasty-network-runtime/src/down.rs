//! 마스터가 흐름을 따라 아래로 보내는 요청. 흐름의 첫 노드에 `network.relay`를 보내고, 그 뒤의 노드는
//! `route`에 적는다.

use std::time::Duration;

use serde_json::{Value, json};
use tasty_network_nodes::{RELAY_METHOD, RelayRequest};

use crate::NetworkNodes;
use crate::channels::{CallError, WhenBusy, millis};

impl NetworkNodes {
    /// `route`(마스터 다음 노드부터 대상까지)의 끝 노드가 `method`를 처리하게 한다. `timeout`까지 답을
    /// 기다린다. `key`는 끝 노드가 그 요청의 멱등 키로 쓴다.
    pub(crate) fn send_down(
        &self,
        master: &str,
        route: &[String],
        method: &str,
        params: Value,
        key: Option<&str>,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        let Some((first, rest)) = route.split_first() else {
            return Err(CallError::NotSent("the node has no flow".into()));
        };
        let relay = RelayRequest {
            master: master.to_string(),
            route: rest.to_vec(),
            method: method.to_string(),
            params,
            key: key.map(str::to_string),
            timeout_ms: 0,
        };
        self.call_below(
            first,
            RELAY_METHOD,
            &|left| {
                json!(RelayRequest {
                    timeout_ms: millis(left),
                    ..relay.clone()
                })
            },
            timeout,
            WhenBusy::of(method),
        )
    }
}
