//! Tasty Hub 연결 설정.

use serde::{Deserialize, Serialize};

/// 공식 Tasty Hub.
pub const DEFAULT_HUB_ADDRESS: &str = "https://hub.tasty.zilhak.org";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubSettings {
    /// hub의 주소. https이거나 이 컴퓨터의 http(`http://localhost:4321` 등)여야 한다. 비우면 hub를
    /// 쓰는 화면이 나오지 않고, 쓸 수 없는 주소도 같게 다룬다. 사용자가 hub를 쓰는 동작을 할 때만 접속한다.
    pub address: String,
}

impl Default for HubSettings {
    fn default() -> Self {
        Self {
            address: DEFAULT_HUB_ADDRESS.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{DEFAULT_HUB_ADDRESS, Settings};

    #[test]
    fn a_missing_address_is_the_official_hub_and_an_empty_one_stays_empty() {
        for text in ["", "[hub]"] {
            let parsed: Settings = toml::from_str(text).unwrap();
            assert_eq!(parsed.hub.address, DEFAULT_HUB_ADDRESS, "{text:?}");
        }
        let parsed: Settings = toml::from_str("[hub]\naddress = \"\"\n").unwrap();
        assert_eq!(parsed.hub.address, "");
    }
}
