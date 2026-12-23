//! 소속: 노드가 어느 마스터의 네트워크에 속해 있는지와, 구성 적용 · 해제를 받았을 때의 판정.
//!
//! 노드는 소속 정보에 적힌 상위의 채널로 온 것만 받는다. 한 머신은 한 네트워크에만 속하므로 다른 마스터의
//! 구성 적용은 거절한다. 해제는 끝내려는 소속의 `config_id`가 지금 소속의 것과 같을 때만 듣는다.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 구성 적용(`network.apply`)이 싣는 값.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyRequest {
    /// 네트워크의 마스터의 기기 ID.
    pub master: String,
    /// 이 소속을 만드는 구성 적용의 식별자.
    pub config_id: String,
    /// 받는 노드의 상위의 기기 ID.
    pub parent: String,
    /// 받는 노드의 `depth`.
    pub depth: u32,
    /// 받는 노드의 흐름상 하위의 기기 ID.
    #[serde(default)]
    pub below: Vec<String>,
}

/// 소속 해제(`network.release`)가 싣는 값.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseRequest {
    pub master: String,
    /// 끝내려는 소속의 `config_id`.
    pub config_id: String,
    /// 받은 노드 다음에 거쳐 갈 기기 ID. 마지막이 해제 대상이다. 비었으면 받은 노드가 대상이다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub route: Vec<String>,
}

/// 한 칸 넘기기(`network.relay`)가 싣는 값.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayRequest {
    pub master: String,
    /// 받은 노드 다음에 거쳐 갈 기기 ID. 비었으면 받은 노드가 마지막 노드다.
    #[serde(default)]
    pub route: Vec<String>,
    /// 마지막 노드가 처리할 메서드와 인자.
    pub method: String,
    #[serde(default)]
    pub params: Value,
    /// 마지막 노드가 그 요청의 멱등 키로 쓰는 값. 중간 노드는 해석하지 않고 넘긴다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// 답을 기다리는 시간.
    pub timeout_ms: u64,
}

impl RelayRequest {
    /// 다음 노드에 넘길 요청과 그 노드의 기기 ID. `route`가 비었으면 없다.
    pub fn next(&self) -> Option<(String, Self)> {
        let (next, rest) = self.route.split_first()?;
        let passed = Self {
            route: rest.to_vec(),
            ..self.clone()
        };
        Some((next.clone(), passed))
    }
}

/// 흐름상 하위 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Child {
    pub device_id: String,
    /// 이 노드를 거쳐 그 하위에 마지막으로 적용된 `config_id`. 해제를 전파할 때 싣는다. 모르면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_id: Option<String>,
}

/// 저장하는 소속 정보. 상위로 가는 연결 방법은 없다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Membership {
    pub master: String,
    pub parent: String,
    pub depth: u32,
    /// 이 소속을 만든 구성 적용의 `config_id`.
    pub config_id: String,
    #[serde(default)]
    pub below: Vec<Child>,
}

impl Membership {
    /// 이 네트워크의 상위가 보낸 것인가.
    pub fn from_parent(&self, master: &str, sender: &str) -> bool {
        self.master == master && self.parent == sender
    }

    /// 그 기기가 흐름상 하위인가.
    pub fn has_below(&self, device_id: &str) -> bool {
        self.below.iter().any(|child| child.device_id == device_id)
    }

    /// 하위에 적용된 `config_id`를 적는다. 바뀌었으면 참이다.
    pub fn note_below(&mut self, device_id: &str, config_id: &str) -> bool {
        let Some(child) = self
            .below
            .iter_mut()
            .find(|child| child.device_id == device_id)
        else {
            return false;
        };
        if child.config_id.as_deref() == Some(config_id) {
            return false;
        }
        child.config_id = Some(config_id.to_string());
        true
    }
}

/// 구성 적용을 받았을 때의 판정.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    /// 이 소속을 저장한다.
    Store(Membership),
    /// 이미 다른 마스터의 네트워크에 속해 있어 거절한다.
    OtherNetwork,
    /// 요청에 적힌 상위가 보낸 것이 아니다.
    NotFromParent,
}

/// `sender`가 보낸 구성 적용을 지금 소속(`current`)에서 판정한다. 같은 마스터가 다시 적용하면 새 값으로
/// 바뀐다. 하위에 적용된 `config_id`는 남아 있는 하위에 한해 옮겨 온다.
pub fn apply(current: Option<&Membership>, request: &ApplyRequest, sender: &str) -> Applied {
    if request.parent != sender {
        return Applied::NotFromParent;
    }
    if current.is_some_and(|current| current.master != request.master) {
        return Applied::OtherNetwork;
    }
    let kept = |device_id: &str| {
        current
            .and_then(|current| current.below.iter().find(|c| c.device_id == device_id))
            .and_then(|child| child.config_id.clone())
    };
    Applied::Store(Membership {
        master: request.master.clone(),
        parent: request.parent.clone(),
        depth: request.depth,
        config_id: request.config_id.clone(),
        below: request
            .below
            .iter()
            .map(|device_id| Child {
                config_id: kept(device_id),
                device_id: device_id.clone(),
            })
            .collect(),
    })
}

/// 해제를 받았을 때의 판정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Released {
    /// 소속을 지운다.
    Release,
    /// 소속이 없다.
    NoMembership,
    /// 지금 소속은 그 `config_id`의 것이 아니다. 아무것도 하지 않는다.
    OtherConfig,
    /// 소속 정보에 적힌 상위가 보낸 것이 아니다.
    NotFromParent,
}

/// `sender`가 보낸 해제를 지금 소속에서 판정한다.
pub fn release(current: Option<&Membership>, request: &ReleaseRequest, sender: &str) -> Released {
    let Some(current) = current else {
        return Released::NoMembership;
    };
    if current.parent != sender {
        Released::NotFromParent
    } else if current.master != request.master || current.config_id != request.config_id {
        Released::OtherConfig
    } else {
        Released::Release
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(master: &str, parent: &str, config_id: &str, below: &[&str]) -> ApplyRequest {
        ApplyRequest {
            master: master.into(),
            config_id: config_id.into(),
            parent: parent.into(),
            depth: 2,
            below: below.iter().map(|id| (*id).to_string()).collect(),
        }
    }

    fn stored(applied: Applied) -> Membership {
        match applied {
            Applied::Store(membership) => membership,
            other => panic!("not stored: {other:?}"),
        }
    }

    #[test]
    fn a_node_with_no_membership_stores_what_its_parent_applies() {
        let membership = stored(apply(None, &request("m", "h", "c1", &["x"]), "h"));
        assert_eq!(
            (membership.master.as_str(), membership.parent.as_str()),
            ("m", "h")
        );
        assert_eq!((membership.depth, membership.config_id.as_str()), (2, "c1"));
        assert!(membership.has_below("x") && !membership.has_below("y"));
        assert!(membership.from_parent("m", "h"));
        assert!(!membership.from_parent("m", "x") && !membership.from_parent("n", "h"));
    }

    #[test]
    fn an_apply_that_does_not_come_from_the_named_parent_is_not_taken() {
        assert_eq!(
            apply(None, &request("m", "h", "c1", &[]), "x"),
            Applied::NotFromParent
        );
    }

    #[test]
    fn a_member_of_another_network_refuses_and_the_same_master_replaces() {
        let mut current = stored(apply(None, &request("m", "h", "c1", &["x", "y"]), "h"));
        assert_eq!(
            apply(Some(&current), &request("n", "h", "c2", &[]), "h"),
            Applied::OtherNetwork
        );
        // 같은 마스터는 상위가 바뀌어도 받는다. 남은 하위에 적용된 config_id는 옮겨 온다.
        assert!(current.note_below("x", "c1"));
        assert!(!current.note_below("x", "c1") && !current.note_below("z", "c1"));
        let next = stored(apply(Some(&current), &request("m", "g", "c3", &["x"]), "g"));
        assert_eq!((next.parent.as_str(), next.config_id.as_str()), ("g", "c3"));
        assert_eq!(
            next.below,
            [Child {
                device_id: "x".into(),
                config_id: Some("c1".into())
            }]
        );
    }

    #[test]
    fn a_release_ends_only_the_membership_it_names_and_only_from_the_parent() {
        let current = stored(apply(None, &request("m", "h", "c2", &[]), "h"));
        let ask = |master: &str, config_id: &str| ReleaseRequest {
            master: master.into(),
            config_id: config_id.into(),
            route: Vec::new(),
        };
        assert_eq!(release(None, &ask("m", "c2"), "h"), Released::NoMembership);
        assert_eq!(
            release(Some(&current), &ask("m", "c2"), "x"),
            Released::NotFromParent
        );
        // 같은 상위로 다시 편입된 뒤에 도착한 옛 해제는 새 소속을 지우지 못한다.
        assert_eq!(
            release(Some(&current), &ask("m", "c1"), "h"),
            Released::OtherConfig
        );
        assert_eq!(
            release(Some(&current), &ask("n", "c2"), "h"),
            Released::OtherConfig
        );
        assert_eq!(
            release(Some(&current), &ask("m", "c2"), "h"),
            Released::Release
        );
    }

    #[test]
    fn a_relay_hands_the_rest_of_the_route_to_the_next_node() {
        let relay = RelayRequest {
            master: "m".into(),
            route: vec!["a".into(), "b".into()],
            method: "network.apply".into(),
            params: serde_json::json!({"x": 1}),
            key: Some("k".into()),
            timeout_ms: 500,
        };
        let (next, passed) = relay.next().expect("next");
        assert_eq!(
            (next.as_str(), passed.route.as_slice()),
            ("a", &["b".to_string()][..])
        );
        assert_eq!((passed.key.as_deref(), passed.timeout_ms), (Some("k"), 500));
        let (last, end) = passed.next().expect("last");
        assert_eq!((last.as_str(), end.route.is_empty()), ("b", true));
        assert_eq!(end.next(), None);
    }
}
