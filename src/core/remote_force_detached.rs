//! 자동으로 붙지 않을 저장된 원격 행의 연결 대상을 remote-force-detached.toml에 남긴다. 서버가 강제로 끊은
//! 대상(다른 client에 자리를 양보한 경우 포함)과 다른 client가 점유하고 있어 거절된 대상이다.
//! 이 목록에 있는 행은 클라이언트를 다시 시작해도 자동으로 붙지 않는다. 명시적 연결(연결 버튼·메뉴·
//! `tasty remote connect`)을 시작할 때 지운다. 자동 연결은 이 목록의 행을 시작하지 않으므로 지우지 않는다. 저장 행 ID는 실행마다 바뀔 수 있어
//! 연결 대상(attach 프로필 이름과 원격 workspace id)으로 찾는다.
//! 통지를 받지 못해 이 표지가 없는 경우는 직전 연결([`crate::core::remote_last_links`])을 받은 서버가 거절하고,
//! 그 거절이 표지를 남긴다.
//! 저장은 [`crate::core::shared_list::SharedList`]가 맡는다.

use std::path::PathBuf;
use tasty_utils::local_path::LocalPathExt as _;

use serde::{Deserialize, Serialize};

use tasty_model::RemoteBinding;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForceDetachedRows {
    #[serde(default, rename = "row")]
    pub items: Vec<RemoteBinding>,
    /// 다른 client가 점유하고 있어 거절된 대상. 이 목록을 모르는 이전 버전은 무시하고, 저장할 때 지운다.
    #[serde(default)]
    pub occupied: Vec<RemoteBinding>,
}

impl ForceDetachedRows {
    pub fn config_path() -> Option<PathBuf> {
        tasty_utils::path::tasty_home().map(|dir| dir.join_local("remote-force-detached.toml"))
    }

    pub fn contains(&self, binding: &RemoteBinding) -> bool {
        self.items.contains(binding) || self.occupied.contains(binding)
    }

    pub fn insert(&mut self, binding: RemoteBinding) {
        self.occupied.retain(|item| *item != binding);
        if !self.items.contains(&binding) {
            self.items.push(binding);
        }
    }

    /// 점유 거절을 남긴다. 강제 끊김 표지가 이미 있으면 마지막 이유인 점유 거절로 바꾼다.
    pub fn insert_occupied(&mut self, binding: RemoteBinding) {
        self.items.retain(|item| *item != binding);
        if !self.occupied.contains(&binding) {
            self.occupied.push(binding);
        }
    }

    pub fn remove(&mut self, binding: &RemoteBinding) {
        self.items.retain(|item| item != binding);
        self.occupied.retain(|item| item != binding);
    }
}

impl crate::core::shared_list::PersistedList for ForceDetachedRows {
    const NAME: &'static str = "remote force-detached rows";
    fn config_path() -> Option<PathBuf> {
        Self::config_path()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(profile: &str, remote_workspace: u32) -> RemoteBinding {
        RemoteBinding {
            profile: profile.into(),
            remote_workspace,
        }
    }

    #[test]
    fn a_mark_is_kept_once_and_survives_a_toml_roundtrip() {
        let mut rows = ForceDetachedRows::default();
        rows.insert(binding("host", 7));
        rows.insert(binding("host", 7));
        rows.insert(binding("mac", 3));
        assert_eq!(rows.items.len(), 2);
        let text = toml::to_string_pretty(&rows).unwrap();
        let back: ForceDetachedRows = toml::from_str(&text).unwrap();
        assert_eq!(back, rows);
        rows.remove(&binding("host", 7));
        assert!(!rows.contains(&binding("host", 7)));
        assert!(rows.contains(&binding("mac", 3)));
    }

    #[test]
    fn an_occupied_target_is_marked_until_removed_and_keeps_its_latest_cause() {
        let target = binding("host", 7);
        let mut rows = ForceDetachedRows::default();
        rows.insert_occupied(target.clone());
        rows.insert_occupied(target.clone());
        assert!(rows.contains(&target));
        assert!(!rows.contains(&binding("host", 8)));
        let back: ForceDetachedRows =
            toml::from_str(&toml::to_string_pretty(&rows).unwrap()).unwrap();
        assert_eq!(back, rows);
        rows.insert(target.clone());
        assert_eq!((rows.items.len(), rows.occupied.len()), (1, 0));
        rows.insert_occupied(target.clone());
        assert_eq!((rows.items.len(), rows.occupied.len()), (0, 1));
        rows.remove(&target);
        assert_eq!(rows, ForceDetachedRows::default());
    }

    #[test]
    fn a_file_written_before_occupied_marks_still_reads() {
        let rows: ForceDetachedRows =
            toml::from_str("[[row]]\nprofile = \"host\"\nremote_workspace = 7\n").unwrap();
        assert!(rows.contains(&binding("host", 7)));
        assert!(rows.occupied.is_empty());
    }

    #[test]
    fn a_missing_file_body_reads_as_no_marks() {
        let rows: ForceDetachedRows = toml::from_str("").unwrap();
        assert!(rows.items.is_empty());
    }
}
