//! 노드 사이를 오가는 구성 요청과 응답.

use serde::{Deserialize, Serialize};

/// 요청 채널에서 구성 요청이 쓰는 메서드 이름.
pub const CONFIGURE_METHOD: &str = "network.configure";
/// 요청 채널에서 구성 적용이 쓰는 메서드 이름.
pub const APPLY_METHOD: &str = "network.apply";
/// 요청 채널에서 소속 해제가 쓰는 메서드 이름.
pub const RELEASE_METHOD: &str = "network.release";
/// 요청 채널에서 한 칸 넘기기가 쓰는 메서드 이름.
pub const RELAY_METHOD: &str = "network.relay";
/// 구성 한 번의 응답 대기 시한 기본값.
pub const DEFAULT_TIMEOUT_MS: u64 = 10_000;
/// 구성 응답 하나의 크기 제한 기본값.
pub const DEFAULT_MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
/// 크기 제한으로 받는 가장 작은 값.
pub const MIN_MAX_RESPONSE_BYTES: u64 = 64 * 1024;
/// 크기 제한으로 받는 가장 큰 값. 요청 채널의 한 프레임이 실을 수 있는 크기다.
pub const MAX_MAX_RESPONSE_BYTES: u64 = 1024 * 1024;

pub const ROLE_MASTER: &str = "master";
pub const ROLE_HUB: &str = "hub";
pub const ROLE_LEAF: &str = "leaf";

/// 구성 요청이 싣는 값.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigureRequest {
    /// 이번 구성 한 번의 식별자.
    pub config_id: String,
    /// 구성을 시작한 마스터의 기기 ID.
    pub master: String,
    /// 마스터부터 이 요청이 지나온 기기 ID 목록.
    pub path: Vec<String>,
    /// 받은 노드가 아래로 더 내려갈 수 있는 칸 수.
    pub depth: u32,
    /// 마스터의 제외 목록.
    #[serde(default)]
    pub exclude: Vec<String>,
    /// 받은 노드가 응답을 내보내야 하는 때까지 남은 시간.
    pub remaining_ms: u64,
    /// 응답 하나의 크기 제한.
    pub max_response_bytes: u64,
    /// 받은 허브가 자기 머신 목록에서 이 이름의 머신에만 다시 보낸다. 그 머신의 연결에 다른 기기가
    /// 나타났을 때 마스터가 그 연결 하나만 다시 구성하는 데 쓴다. 아래로는 넘기지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<String>,
}

/// 다시 보내지 않고 멈춘 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    /// 받은 머신이 다른 마스터다.
    OtherMaster,
    /// 요청의 `path`에 받은 머신이 이미 있다.
    AlreadyVisited,
    /// 받은 머신이 이미 다른 마스터의 네트워크에 속해 있다.
    OtherNetwork,
    /// 받은 머신이 이 마스터를 거부한다.
    Rejected,
}

/// 응답을 낸 노드 자신의 정보.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeInfo {
    /// 그 노드가 적은 기기 ID. 받은 쪽은 이 값이 아니라 handshake가 확인한 값을 쓴다.
    pub device_id: String,
    pub role: String,
    /// 평소의 답에만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// 평소의 답에만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    /// 멈춘 답에만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<Stop>,
}

/// 구성 요청 하나의 응답: 자기 노드 정보와 자기 머신 목록의 머신마다의 연결선.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigureResponse {
    pub node: NodeInfo,
    /// 올릴 응답이 크기 제한을 넘어, 제한 안에 드는 만큼만 실은 실패 응답이다.
    #[serde(default, skip_serializing_if = "is_false")]
    pub too_large: bool,
    /// 자기 머신 목록을 읽지 못해 아래를 모른다. `links`가 빈 것은 목록이 비어서가 아니다. 받은 쪽은 이
    /// 노드에서 나가던 연결선을 앞 그래프의 값으로 둔다.
    #[serde(default, skip_serializing_if = "is_false")]
    pub links_unread: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkReport>,
}

// 이유: serde의 `skip_serializing_if`는 참조를 받는 함수를 부른다.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_false(value: &bool) -> bool {
    !*value
}

/// 연결선 하나로 보낸 구성 요청이 어떻게 됐는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkResult {
    /// 평소의 답을 받았다.
    Reached,
    /// 접속하지 못했다.
    Unreachable,
    /// 시한 안에 답이 오지 않았다.
    NoResponse,
    /// 요청 채널은 열렸지만 상대가 구성 요청을 모른다.
    OldVersion,
    /// 제외 목록에 있어 구성 요청을 보내지 않았다.
    Excluded,
    /// 상대가 다른 마스터다.
    OtherMaster,
    /// 상대가 이 요청이 이미 지나온 노드다.
    AlreadyVisited,
    /// 상대가 올릴 응답이 크기 제한을 넘었다.
    TooLarge,
    /// 상대가 이미 다른 마스터의 네트워크에 속해 있다.
    OtherNetwork,
    /// 상대가 이 마스터를 거부한다.
    Rejected,
}

impl LinkResult {
    /// 받은 응답으로 정한 결과.
    pub fn of_answer(response: &ConfigureResponse) -> Self {
        if response.too_large {
            return Self::TooLarge;
        }
        match response.node.stop {
            None => Self::Reached,
            Some(Stop::OtherMaster) => Self::OtherMaster,
            Some(Stop::AlreadyVisited) => Self::AlreadyVisited,
            Some(Stop::OtherNetwork) => Self::OtherNetwork,
            Some(Stop::Rejected) => Self::Rejected,
        }
    }
}

/// 지정한 쪽이 자기 머신 목록의 머신 하나에 대해 적는 것.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkReport {
    /// 지정한 쪽의 목록에서의 머신 이름.
    pub machine: String,
    pub result: LinkResult,
    /// 지정된 쪽의 기기 ID. handshake가 확인한 값이거나, 접속하지 못했을 때는 그 프로필의 마지막 기록이다.
    /// 기록도 없으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// 실패한 까닭을 사람이 읽는 글.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// 지정된 쪽이 낸 응답. 고치지 않고 그대로 올린다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<ConfigureResponse>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_answer_carries_the_version_and_labels_and_no_stop() {
        let node = NodeInfo {
            device_id: "a".into(),
            role: ROLE_LEAF.into(),
            version: Some("1.2.3".into()),
            labels: Some(vec!["os.linux".into()]),
            stop: None,
        };
        let response = ConfigureResponse {
            node,
            too_large: false,
            links_unread: false,
            links: Vec::new(),
        };
        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"node": {"device_id": "a", "role": "leaf", "version": "1.2.3", "labels": ["os.linux"]}})
        );
        assert_eq!(LinkResult::of_answer(&response), LinkResult::Reached);
    }

    #[test]
    fn a_stopped_answer_names_the_reason() {
        let node: NodeInfo = serde_json::from_value(
            serde_json::json!({"device_id": "b", "role": "master", "stop": "other_master"}),
        )
        .unwrap();
        assert_eq!(node.stop, Some(Stop::OtherMaster));
        let mut response = ConfigureResponse {
            node,
            too_large: false,
            links_unread: false,
            links: Vec::new(),
        };
        assert_eq!(LinkResult::of_answer(&response), LinkResult::OtherMaster);
        // 크기 제한을 넘은 응답은 멈춘 까닭보다 먼저다.
        response.too_large = true;
        assert_eq!(LinkResult::of_answer(&response), LinkResult::TooLarge);
        assert_eq!(serde_json::to_value(&response).unwrap()["too_large"], true);
        assert_eq!(
            serde_json::to_value(LinkResult::AlreadyVisited).unwrap(),
            "already_visited"
        );
    }

    #[test]
    fn a_request_roundtrips() {
        let request = ConfigureRequest {
            config_id: "c1".into(),
            master: "m".into(),
            path: vec!["m".into()],
            depth: 4,
            exclude: vec!["x".into()],
            remaining_ms: 9_000,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            only: None,
        };
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json.get("only"), None);
        assert_eq!(
            serde_json::from_value::<ConfigureRequest>(json).unwrap(),
            request
        );
    }
}
