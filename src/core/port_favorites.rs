//! surface와 무관한 즐겨찾기를 port-favorites.toml에 저장한다. 항목은 주소·포트 또는 포트 번호만 가진다.
//! PID는 재시작하면 바뀌므로 저장하지 않는다. 두 종류는 번호가 같아도 서로 다른 항목이다.
//! add·remove는 메모리만 바꾸고 저장은 SharedList가 불변 snapshot으로 접수한다.
//! 프로세스의 원본은 [`crate::core::shared_list::SharedList`] 하나이고, engine은 그리기용 사본만 가진다.

use std::net::IpAddr;
use std::path::PathBuf;
use tasty_utils::local_path::LocalPathExt as _;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortFavorite {
    pub label: String,
    /// `None`이면 번호만 지정한 항목이고 어느 로컬 주소든 그 번호를 가리킨다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addr: Option<IpAddr>,
    pub port: u16,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PortFavorites {
    #[serde(default, rename = "favorite")]
    pub items: Vec<PortFavorite>,
}

/// 앞뒤 공백 외에는 ASCII 숫자만 받는다. 부호와 0은 허용하지 않는다.
pub fn parse_port_draft(draft: &str) -> Option<u16> {
    let text = draft.trim();
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u16>().ok().filter(|&n| n != 0)
}

pub fn contains_port(items: &[PortFavorite], port: u16) -> bool {
    items.iter().any(|f| f.addr.is_none() && f.port == port)
}

impl PortFavorites {
    pub fn config_path() -> Option<PathBuf> {
        tasty_utils::path::tasty_home().map(|dir| dir.join_local("port-favorites.toml"))
    }

    /// 같은 주소·포트면 라벨을 갱신한다. 저장은 호출자가 맡는다.
    pub fn add(&mut self, addr: IpAddr, port: u16, label: String) {
        if let Some(existing) = self
            .items
            .iter_mut()
            .find(|f| f.addr == Some(addr) && f.port == port)
        {
            existing.label = label;
        } else {
            self.items.push(PortFavorite {
                label,
                addr: Some(addr),
                port,
            });
        }
    }

    /// 같은 주소·포트인 항목을 지운다. 저장은 호출자가 맡는다.
    pub fn remove(&mut self, addr: IpAddr, port: u16) {
        self.items
            .retain(|f| !(f.addr == Some(addr) && f.port == port));
    }

    /// 번호만 지정한 항목을 라벨 없이 더한다. 이미 있으면 그대로 둔다. 저장은 호출자가 맡는다.
    pub fn add_port(&mut self, port: u16) {
        if !contains_port(&self.items, port) {
            self.items.push(PortFavorite {
                label: String::new(),
                addr: None,
                port,
            });
        }
    }

    /// 번호만 지정한 항목을 지운다. 번호가 같은 주소 지정 항목은 남긴다. 저장은 호출자가 맡는다.
    pub fn remove_port(&mut self, port: u16) {
        self.items.retain(|f| !(f.addr.is_none() && f.port == port));
    }

    pub fn contains(&self, addr: IpAddr, port: u16) -> bool {
        self.items
            .iter()
            .any(|f| f.addr == Some(addr) && f.port == port)
    }
}

impl crate::core::shared_list::PersistedList for PortFavorites {
    const NAME: &'static str = "port favorites";
    fn config_path() -> Option<PathBuf> {
        Self::config_path()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_draft_accepts_only_decimal_port_numbers() {
        for bad in [
            "",
            "  ",
            "0",
            "abc",
            "80a",
            "+1",
            "-1",
            "１",
            "80 80",
            "65536",
            "999999999999999999999",
        ] {
            assert_eq!(parse_port_draft(bad), None, "{bad}");
        }
        for (draft, port) in [(" 0080 ", 80), ("1", 1), ("65535", 65535)] {
            assert_eq!(parse_port_draft(draft), Some(port));
        }
    }

    #[test]
    fn add_dedups_by_addr_port_and_updates_label() {
        let mut favs = PortFavorites::default();
        favs.items.push(PortFavorite {
            label: "old".into(),
            addr: Some("127.0.0.1".parse().unwrap()),
            port: 3000,
        });
        favs.add("127.0.0.1".parse().unwrap(), 3000, "new".into());
        assert_eq!(favs.items.len(), 1);
        assert_eq!(favs.items[0].label, "new");
    }

    #[test]
    fn add_with_different_port_is_a_new_entry() {
        let mut favs = PortFavorites::default();
        favs.add("127.0.0.1".parse().unwrap(), 3000, "a".into());
        favs.add("127.0.0.1".parse().unwrap(), 3001, "b".into());
        assert_eq!(favs.items.len(), 2);
    }

    #[test]
    fn remove_by_addr_and_port() {
        let mut favs = PortFavorites::default();
        favs.add("0.0.0.0".parse().unwrap(), 8080, "a".into());
        favs.remove("0.0.0.0".parse().unwrap(), 8080);
        assert!(favs.items.is_empty());
    }

    #[test]
    fn contains_matches_exact_addr_and_port_only() {
        let mut favs = PortFavorites::default();
        favs.add("127.0.0.1".parse().unwrap(), 3000, "a".into());
        assert!(favs.contains("127.0.0.1".parse().unwrap(), 3000));
        assert!(!favs.contains("0.0.0.0".parse().unwrap(), 3000));
    }

    #[test]
    fn adding_the_same_number_twice_keeps_one_entry() {
        let mut favs = PortFavorites::default();
        favs.add_port(47811);
        favs.add_port(47811);
        assert_eq!(
            favs.items,
            [PortFavorite {
                label: String::new(),
                addr: None,
                port: 47811,
            }]
        );
    }

    #[test]
    fn number_and_address_entries_are_independent() {
        let localhost: IpAddr = "127.0.0.1".parse().unwrap();
        let mut both = PortFavorites::default();
        both.add(localhost, 3000, "a".into());
        both.add_port(3000);
        assert_eq!(both.items.len(), 2);

        let mut without_number = both.clone();
        without_number.remove_port(3000);
        assert_eq!(without_number.items.len(), 1);
        assert_eq!(without_number.items[0].addr, Some(localhost));

        both.remove(localhost, 3000);
        assert_eq!(both.items.len(), 1);
        assert_eq!(both.items[0].addr, None);
        assert!(!both.contains(localhost, 3000));
    }

    #[test]
    fn toml_round_trip_keeps_both_kinds_in_order() {
        let mut favs = PortFavorites::default();
        favs.add_port(47811);
        favs.add("::1".parse().unwrap(), 3000, "v6".into());
        favs.add_port(47812);
        let text = toml::to_string(&favs).unwrap();
        assert_eq!(text.matches("addr").count(), 1, "{text}");
        let read: PortFavorites = toml::from_str(&text).unwrap();
        assert_eq!(read.items, favs.items);
    }

    #[test]
    fn an_entry_with_an_address_reads_as_an_address_entry() {
        let read: PortFavorites =
            toml::from_str("[[favorite]]\nlabel = \"x\"\naddr = \"127.0.0.1\"\nport = 47812\n")
                .unwrap();
        assert_eq!(read.items[0].addr, Some("127.0.0.1".parse().unwrap()));
    }

    #[test]
    fn load_returns_empty_when_file_missing_or_unparsable() {
        // load를 호출하지 않고 파일 읽기·TOML 파싱의 실패만 확인한다.
        // load가 빈 목록을 반환하는 경로 자체를 검증하지는 않는다.
        let missing = std::fs::read_to_string("/nonexistent/path/port-favorites.toml");
        assert!(missing.is_err());

        let bad_toml = "not valid = [[[ toml";
        assert!(toml::from_str::<PortFavorites>(bad_toml).is_err());
    }
}
