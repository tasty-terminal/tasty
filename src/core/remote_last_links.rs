//! 저장된 원격 행의 직전 연결을 연결 대상마다 remote-last-links.toml에 남긴다. 다시 시작한 뒤의 첫 연결이 이
//! 값을 요청의 `resume`에 실어야, 자리를 양보하고 통지를 받지 못한 클라이언트를 서버가 알아보고 거절한다.
//! 저장 행 ID는 실행마다 바뀔 수 있어 연결 대상(attach 프로필 이름과 원격 workspace id)으로 찾는다.
//! 사용자가 직접 요청한 연결인지(`explicit`)는 저장하지 않는다. 다시 시작한 뒤의 연결이 새로 정한다.
//! 저장은 [`crate::core::shared_list::SharedList`]가 맡는다.

use std::path::PathBuf;
use tasty_utils::local_path::LocalPathExt as _;

use serde::{Deserialize, Serialize};

use tasty_ipc::remote_link::{ResumeClaim, parse_instance_id};
use tasty_model::RemoteBinding;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct SavedLink {
    profile: String,
    remote_workspace: u32,
    client: u32,
    /// 번호를 발급한 서버의 인스턴스 ID. 16진수 32자리다.
    instance: String,
}

impl SavedLink {
    fn is_for(&self, target: &RemoteBinding) -> bool {
        self.profile == target.profile && self.remote_workspace == target.remote_workspace
    }

    /// 인스턴스 ID를 읽을 수 없는 항목은 이을 연결이 없는 것으로 본다.
    fn claim(&self) -> Option<ResumeClaim> {
        Some(ResumeClaim {
            client: self.client,
            instance: parse_instance_id(&self.instance)?,
            explicit: false,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastLinks {
    #[serde(default, rename = "link")]
    items: Vec<SavedLink>,
}

impl LastLinks {
    pub fn config_path() -> Option<PathBuf> {
        tasty_utils::path::tasty_home().map(|dir| dir.join_local("remote-last-links.toml"))
    }

    /// 대상의 직전 연결. `explicit`은 늘 false다.
    pub fn get(&self, target: &RemoteBinding) -> Option<ResumeClaim> {
        self.items.iter().find(|item| item.is_for(target))?.claim()
    }

    pub fn contains(&self, target: &RemoteBinding) -> bool {
        self.items.iter().any(|item| item.is_for(target))
    }

    pub fn iter(&self) -> impl Iterator<Item = (RemoteBinding, ResumeClaim)> + '_ {
        self.items.iter().filter_map(|item| {
            let target = RemoteBinding {
                profile: item.profile.clone(),
                remote_workspace: item.remote_workspace,
            };
            Some((target, item.claim()?))
        })
    }

    pub fn set(&mut self, target: RemoteBinding, link: ResumeClaim) {
        self.remove(&target);
        self.items.push(SavedLink {
            profile: target.profile,
            remote_workspace: target.remote_workspace,
            client: link.client,
            instance: format!("{:032x}", link.instance),
        });
    }

    pub fn remove(&mut self, target: &RemoteBinding) {
        self.items.retain(|item| !item.is_for(target));
    }
}

impl crate::core::shared_list::PersistedList for LastLinks {
    const NAME: &'static str = "remote last links";
    fn config_path() -> Option<PathBuf> {
        Self::config_path()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(profile: &str, remote_workspace: u32) -> RemoteBinding {
        RemoteBinding {
            profile: profile.into(),
            remote_workspace,
        }
    }

    fn link(client: u32, instance: u128, explicit: bool) -> ResumeClaim {
        ResumeClaim {
            client,
            instance,
            explicit,
        }
    }

    #[test]
    fn the_latest_link_of_a_target_survives_a_toml_roundtrip_without_its_origin() {
        let mut links = LastLinks::default();
        links.set(target("host", 7), link(3, 0xa, false));
        links.set(target("host", 7), link(4, 0xb, true));
        links.set(target("mac", 7), link(5, u128::MAX, false));
        let text = toml::to_string_pretty(&links).unwrap();
        assert!(
            text.contains("instance = \"0000000000000000000000000000000b\""),
            "{text}"
        );
        let mut back: LastLinks = toml::from_str(&text).unwrap();
        assert_eq!(back, links);
        assert_eq!(back.iter().count(), 2);
        assert_eq!(back.get(&target("host", 7)), Some(link(4, 0xb, false)));
        assert_eq!(back.get(&target("mac", 7)), Some(link(5, u128::MAX, false)));
        back.remove(&target("host", 7));
        assert!(!back.contains(&target("host", 7)));
        assert!(back.contains(&target("mac", 7)));
    }

    #[test]
    fn an_empty_file_and_missing_keys_read_as_defaults() {
        let empty: LastLinks = toml::from_str("").unwrap();
        assert_eq!(empty, LastLinks::default());
        let partial: LastLinks = toml::from_str(
            "[[link]]\nprofile = \"host\"\nremote_workspace = 7\n\n\
             [[link]]\nprofile = \"mac\"\nremote_workspace = 3\n\
             instance = \"0000000000000000000000000000000a\"\n",
        )
        .unwrap();
        assert_eq!(partial.get(&target("host", 7)), None);
        assert_eq!(partial.get(&target("mac", 3)), Some(link(0, 0xa, false)));
        assert_eq!(partial.iter().count(), 1);
    }
}
