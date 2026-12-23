//! 프로필 이름마다 마지막으로 확인한 기기 ID의 기록. 파일로 읽고 쓰는 일은 이 crate가 하지 않는다.
//!
//! 기록과 다른 기기 ID가 와도 연결을 거절하지 않고 기록을 새 값으로 바꾼다. 기기 ID는 같은 머신인지
//! 가리는 식별자일 뿐이고 신뢰 판단에 쓰지 않는다.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peers {
    #[serde(default)]
    peers: BTreeMap<String, String>,
}

impl Peers {
    /// 그 프로필에서 마지막으로 확인한 기기 ID.
    pub fn get(&self, profile: &str) -> Option<&str> {
        self.peers.get(profile).map(String::as_str)
    }

    /// 그 기기 ID가 마지막으로 확인된 프로필. 여럿이면 이름이 앞선 것이다.
    pub fn profile_of(&self, device_id: &str) -> Option<&str> {
        self.peers
            .iter()
            .find(|(_, recorded)| recorded.as_str() == device_id)
            .map(|(profile, _)| profile.as_str())
    }

    /// 확인한 기기 ID를 적는다. 기록이 바뀌었으면 참이다.
    pub fn record(&mut self, profile: &str, device_id: &str) -> bool {
        if self.get(profile) == Some(device_id) {
            return false;
        }
        self.peers
            .insert(profile.to_string(), device_id.to_string());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_different_device_replaces_the_record() {
        let mut peers = Peers::default();
        assert_eq!(peers.get("p"), None);
        assert!(peers.record("p", "aa"));
        assert!(!peers.record("p", "aa"));
        assert!(peers.record("p", "bb"));
        assert_eq!(peers.profile_of("bb"), Some("p"));
        assert_eq!(peers.profile_of("aa"), None);
        let text = serde_json::to_string(&peers).unwrap();
        assert_eq!(text, r#"{"peers":{"p":"bb"}}"#);
        assert_eq!(
            serde_json::from_str::<Peers>(&text).unwrap().get("p"),
            Some("bb")
        );
    }
}
