//! 다른 머신이 요청 채널로 보낸 구성 요청에 답한다.

use std::time::Instant;

use serde_json::{Value, json};
use tasty_network_nodes::{ConfigureRequest, ConfigureResponse, NodeInfo, Stop, size};
use tasty_settings::NetworkRole;

use crate::{MAX_RESPONSE_BYTES_RANGE, NetworkNodes, TIMEOUT_MS_RANGE};

/// JSON-RPC 2.0 "Invalid params".
const INVALID_PARAMS: i32 = -32602;

fn invalid(message: &str) -> Value {
    json!({ "code": INVALID_PARAMS, "message": format!("Invalid configure request: {message}") })
}

impl NetworkNodes {
    /// 구성 요청 하나의 답. 오류는 JSON-RPC 오류 객체다. `sender`는 handshake가 확인한 보낸 쪽의 기기
    /// ID다. 요청의 `path`는 보낸 쪽에서 끝나야 한다.
    ///
    /// leaf와 멈춘 노드(이미 지나온 노드, 다른 마스터, 거부함, 다른 네트워크 소속)는 자기 정보만 답한다. 허브는 자기 머신 목록의
    /// 머신에 요청을 다시 보내고 그 답을 기다리므로, 이 호출은 요청의 `remaining_ms`까지 걸릴 수 있다.
    /// 올릴 응답이 요청의 크기 제한을 넘으면 제한 안에 드는 만큼만 실은 실패 응답을 낸다.
    pub fn answer_configure(&self, sender: &str, params: Value) -> Result<Value, Value> {
        let received = Instant::now();
        let mut request: ConfigureRequest =
            serde_json::from_value(params).map_err(|error| invalid(&error.to_string()))?;
        if request.path.first() != Some(&request.master)
            || request.path.last().map(String::as_str) != Some(sender)
        {
            return Err(invalid(
                "'path' must start at the master and end at the sender",
            ));
        }
        let (lo, hi) = MAX_RESPONSE_BYTES_RANGE;
        if !(lo..=hi).contains(&request.max_response_bytes) {
            return Err(invalid(&format!(
                "'max_response_bytes' must be from {lo} to {hi}"
            )));
        }
        // 보낸 쪽이 적은 시한을 그대로 믿고 끝없이 기다리지 않는다.
        request.remaining_ms = request.remaining_ms.min(TIMEOUT_MS_RANGE.1);
        let device_id = self.device_id().map_err(|refusal| refusal.error())?;
        let role = self.settings().role;
        let member_of = self
            .read_membership()
            .map_err(|refusal| refusal.error())?
            .map(|own| own.master);
        let node = self.node_for(&request, role, member_of.as_deref(), device_id.clone());
        let forwarded = if node.stop.is_none() && role == NetworkRole::Hub {
            self.forward(&request, &device_id, received)
        } else {
            Some(Vec::new())
        };
        let links_unread = forwarded.is_none();
        let links = forwarded.unwrap_or_default();
        let response = size::fit(
            ConfigureResponse {
                node,
                too_large: false,
                links_unread,
                links,
            },
            request.max_response_bytes,
        );
        serde_json::to_value(response).map_err(|error| {
            json!({ "code": -32603, "message": format!("the configure answer could not be encoded: {error}") })
        })
    }

    /// 요청을 받은 이 노드의 정보. 이미 지나온 노드, 다른 마스터, 거부함, 다른 네트워크 소속은 멈춘
    /// 답이다. `member_of`는 이 노드가 속한 네트워크의 마스터다. 다른 마스터인지는 거부와 소속보다 먼저
    /// 본다.
    fn node_for(
        &self,
        request: &ConfigureRequest,
        role: NetworkRole,
        member_of: Option<&str>,
        device_id: String,
    ) -> NodeInfo {
        let stop = if request.path.contains(&device_id) {
            Some(Stop::AlreadyVisited)
        } else if role == NetworkRole::Master && request.master != device_id {
            Some(Stop::OtherMaster)
        } else if self.rejects(&request.master) {
            Some(Stop::Rejected)
        } else if member_of.is_some_and(|master| master != request.master) {
            Some(Stop::OtherNetwork)
        } else {
            None
        };
        match stop {
            None => self.self_info(device_id),
            Some(_) => NodeInfo {
                device_id,
                role: role.as_str().to_string(),
                version: None,
                labels: None,
                stop,
            },
        }
    }
}
