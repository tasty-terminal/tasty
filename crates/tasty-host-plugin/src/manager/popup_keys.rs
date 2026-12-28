//! plugin 팝업 인스턴스의 노드 키와 앱 전역 선언 색인.
//!
//! 인스턴스는 `popup.open` 송신이 받아들여진 직후 노드 키를 하나 받는다. 소유 키는 호스트 View 가
//! [`PluginManager::take_popup_node_key`] 로 한 번 가져가고, 매니저에는 읽기 키만 남는다. 선언 색인
//! `(plugin_id, popup_id)` → 노드 키 하나는 같은 선언 다시 열기의 앱 전역 중복 조회가 읽고, 열린
//! 인스턴스 id 는 키 → id 대응에서 얻는다. 닫기·열기 실패·늦은 응답은 색인이 그 인스턴스의 키를
//! 가리킬 때만 색인을 지운다.

use std::collections::HashMap;

use tasty_model::{NodeKey, OwnedNodeKey};

use super::PluginManager;

/// 인스턴스 한 건의 노드 키. `owned` 는 View 가 가져가기 전까지만 있다.
#[derive(Debug)]
pub(crate) struct PopupKeyEntry {
    key: NodeKey,
    owned: Option<OwnedNodeKey>,
}

/// 열기 요청이 오류로 끝나 매니저가 지운 인스턴스. 호스트는 옛 키로 자기 목록의 그 항목만 걷는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FailedPopupOpen {
    pub instance_id: u64,
    /// 송신 수락 때 받은 키. 키 없이 세운 인스턴스면 `None`.
    pub key: Option<NodeKey>,
}

/// 인스턴스 키, 키 → 인스턴스 대응, 선언 색인.
#[derive(Debug, Default)]
pub(crate) struct PopupKeys {
    by_instance: HashMap<u64, PopupKeyEntry>,
    instance_of: HashMap<NodeKey, u64>,
    by_decl: HashMap<(String, String), NodeKey>,
}

impl PopupKeys {
    /// 새 키를 할당해 인스턴스에 붙이고, 선언 색인이 비어 있으면 이 키로 채운다.
    pub(super) fn assign(&mut self, instance_id: u64, plugin_id: &str, popup_id: &str) -> NodeKey {
        let owned = OwnedNodeKey::allocate();
        let key = owned.get();
        self.by_instance.insert(
            instance_id,
            PopupKeyEntry {
                key,
                owned: Some(owned),
            },
        );
        self.instance_of.insert(key, instance_id);
        self.by_decl
            .entry((plugin_id.to_string(), popup_id.to_string()))
            .or_insert(key);
        key
    }

    pub(super) fn key_of(&self, instance_id: u64) -> Option<NodeKey> {
        self.by_instance.get(&instance_id).map(|e| e.key)
    }

    pub(super) fn take_owned(&mut self, instance_id: u64) -> Option<OwnedNodeKey> {
        self.by_instance.get_mut(&instance_id)?.owned.take()
    }

    pub(super) fn decl_key(&self, plugin_id: &str, popup_id: &str) -> Option<NodeKey> {
        self.by_decl
            .get(&(plugin_id.to_string(), popup_id.to_string()))
            .copied()
    }

    /// 선언 색인의 키가 가리키는 인스턴스 id.
    pub(super) fn decl_instance(&self, plugin_id: &str, popup_id: &str) -> Option<u64> {
        self.instance_of
            .get(&self.decl_key(plugin_id, popup_id)?)
            .copied()
    }

    /// 인스턴스의 키를 떼고 반환한다. 선언 색인은 그 키를 가리킬 때만 지운다.
    pub(super) fn remove(
        &mut self,
        instance_id: u64,
        plugin_id: &str,
        popup_id: &str,
    ) -> Option<NodeKey> {
        let key = self.by_instance.remove(&instance_id)?.key;
        self.instance_of.remove(&key);
        let decl = (plugin_id.to_string(), popup_id.to_string());
        if self.by_decl.get(&decl) == Some(&key) {
            self.by_decl.remove(&decl);
        }
        Some(key)
    }

    /// 시험용: 선언 색인에 항목이 없을 때 남은 같은 선언의 인스턴스로 다시 채운다.
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn reindex(&mut self, plugin_id: &str, popup_id: &str, instance_id: u64) {
        let Some(key) = self.key_of(instance_id) else {
            return;
        };
        self.by_decl
            .entry((plugin_id.to_string(), popup_id.to_string()))
            .or_insert(key);
    }

    #[cfg(test)]
    pub(super) fn decl_len(&self) -> usize {
        self.by_decl.len()
    }

    #[cfg(test)]
    pub(super) fn instance_len(&self) -> usize {
        debug_assert_eq!(self.by_instance.len(), self.instance_of.len());
        self.by_instance.len()
    }
}

impl PluginManager {
    /// 새로 연 인스턴스의 소유 노드 키를 꺼낸다. 송신이 받아들여진 직후 할당되고, 인스턴스마다
    /// 한 번만 `Some` 이다. 같은 선언 다시 열기로 돌려받은 기존 id 에는 새 키가 생기지 않는다.
    pub fn take_popup_node_key(&mut self, instance_id: u64) -> Option<OwnedNodeKey> {
        self.popup_keys.take_owned(instance_id)
    }

    /// 열린 인스턴스의 노드 키. 소유 키를 View 가 가져간 뒤에도 인스턴스가 닫히기 전까지 답한다.
    pub fn popup_node_key(&self, instance_id: u64) -> Option<NodeKey> {
        self.popup_keys.key_of(instance_id)
    }

    /// 선언 색인이 가리키는 열린 인스턴스의 노드 키.
    pub fn popup_decl_node_key(&self, plugin_id: &str, popup_id: &str) -> Option<NodeKey> {
        self.popup_keys.decl_key(plugin_id, popup_id)
    }

    /// 같은 플러그인·팝업의 열린 인스턴스가 있으면 그 id 를 반환한다(앱 전역 선언 색인).
    pub fn find_open_popup_instance(&self, plugin_id: &str, popup_id: &str) -> Option<u64> {
        let existing = self.popup_keys.decl_instance(plugin_id, popup_id)?;
        if !self.popup_instances.contains_key(&existing) {
            return None;
        }
        tracing::debug!(
            "popup.open: '{plugin_id}/{popup_id}' already open (instance {existing}); dedup"
        );
        Some(existing)
    }

    /// 인스턴스를 plugin 에 알리지 않고 지운다. 최근 mesh 프레임과 그 버퍼 매핑도 해제한다.
    /// 호스트가 `popup.closed` 를 보내지 않는 정리 길에서 쓴다.
    pub fn forget_popup_instance(&mut self, instance_id: u64) {
        // 호출자는 지운 값이 필요 없다. 없던 id 면 아무것도 하지 않는다.
        let _ = self.drop_popup_instance(instance_id);
    }

    /// 인스턴스·키·선언 색인·mesh 프레임을 함께 걷는다. 지운 인스턴스와 그 키를 돌려준다.
    pub(super) fn drop_popup_instance(
        &mut self,
        instance_id: u64,
    ) -> Option<(super::PopupInstance, Option<NodeKey>)> {
        let inst = self.popup_instances.remove(&instance_id)?;
        if self.account_page == Some(instance_id) {
            self.account_page = None;
            self.account_page_exit = None;
        }
        let key = self
            .popup_keys
            .remove(instance_id, &inst.plugin_id, &inst.popup_id);
        if let Some(f) = self.popup_mesh_frames.remove(&instance_id) {
            self.release_plugin_buffer(&f.plugin_id, f.buffer_id);
        }
        // 실제 열기는 같은 선언을 하나만 세우므로 다시 채울 것이 없다. 시험 주입만 같은 선언을 여럿 둔다.
        #[cfg(any(test, feature = "test-support"))]
        self.reindex_injected_popup(&inst.plugin_id, &inst.popup_id);
        Some((inst, key))
    }

    /// 시험용: 선언 색인이 비었으면 남은 같은 선언의 주입 인스턴스(가장 작은 id)로 다시 채운다.
    #[cfg(any(test, feature = "test-support"))]
    fn reindex_injected_popup(&mut self, plugin_id: &str, popup_id: &str) {
        if self.popup_keys.decl_key(plugin_id, popup_id).is_some() {
            return;
        }
        if let Some(next) = self
            .popup_instances
            .iter()
            .filter(|(_, other)| other.plugin_id == plugin_id && other.popup_id == popup_id)
            .map(|(id, _)| *id)
            .min()
        {
            self.popup_keys.reindex(plugin_id, popup_id, next);
        }
    }

    /// 열기 요청이 오류로 끝나 지운 인스턴스와 그 옛 키를 꺼낸다. [`Self::take_failed_popup_opens`]
    /// 와 같은 기록을 비운다.
    pub fn take_failed_popup_open_records(&mut self) -> Vec<FailedPopupOpen> {
        std::mem::take(&mut self.failed_popup_opens)
    }
}
