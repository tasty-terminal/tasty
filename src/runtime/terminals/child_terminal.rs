//! Engine-local child metadata views backed by ordered shared-writer commands.
mod data;
mod effects;
mod persistence;
mod relations;
#[cfg(test)]
#[path = "child_terminal/tests/test_support.rs"]
mod test_support;
mod transport;

#[cfg(feature = "gui")]
pub(crate) use data::KeepOwners;
pub(crate) use data::ParentKey;
use data::RegistryData;
#[cfg(test)]
use data::read_file;
pub use data::{ChildEntry, ReconcileSummary, now_epoch_ms};
pub(crate) use relations::Relations;
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};
pub(crate) use transport::{Hub, Ticket};

/// `set_nickname`이 값을 바꾸지 않은 이유.
#[derive(Debug, PartialEq)]
pub(crate) enum NicknameRefused {
    /// 확인한 뒤 그 번호가 다른 자식에게 넘어갔거나 관계가 사라졌다.
    ChildChanged,
    /// 저장 명령이 접수되지 않았다.
    NotAdmitted(String),
}

pub struct ChildTerminalRegistry {
    client: Arc<Mutex<transport::Client>>,
    hub: Arc<Hub>,
    effects: std::collections::VecDeque<effects::PendingEffect>,
}
impl Default for ChildTerminalRegistry {
    fn default() -> Self {
        Hub::new(None).client()
    }
}
impl ChildTerminalRegistry {
    #[cfg(all(test, unix, feature = "gui"))]
    pub fn load() -> Self {
        let data = RegistryData::load();
        let hub = Hub::new(data.path.clone());
        hub.test_initial(data);
        hub.client()
    }
    #[cfg(test)]
    pub fn next_index_for(&mut self, parent: u32) -> u32 {
        self.edit(|s| s.next_index_for(parent))
    }
    #[cfg(test)]
    pub(crate) fn reserve_index(&mut self, parent: &ParentKey) -> Result<u32, String> {
        test_support::wait(self.reserve(parent)?)?
            .ok_or_else(|| "child reservation missing index".into())
    }
    pub(crate) fn from_hub(hub: &Arc<Hub>) -> Self {
        hub.client()
    }
    fn read<T>(&self, f: impl FnOnce(&RegistryData) -> T) -> T {
        self.hub.poll();
        f(&self.client.lock().unwrap().visible)
    }
    fn edit<T>(&mut self, f: impl FnOnce(&mut RegistryData) -> T) -> T {
        self.hub.poll();
        f(&mut self.client.lock().unwrap().visible)
    }
    pub(crate) fn submit(&mut self) -> Result<Ticket, String> {
        self.hub.submit(&self.client, persistence::Operation::Merge)
    }
    pub fn save(&mut self) {
        if let Err(error) = self.submit() {
            tracing::warn!(%error, "child registry command not admitted");
        }
    }
    pub(crate) fn spawn_targets(&self, surface: u32) -> Result<Option<Vec<u32>>, String> {
        self.hub.committed_targets(|data| {
            if let Some(e) = &data.load_error {
                return Err(e.clone());
            }
            Ok(data.spawn_targets.get(&surface).cloned())
        })
    }
    pub(crate) fn set_spawn_targets(
        &mut self,
        surface: u32,
        targets: Option<Vec<u32>>,
    ) -> Result<Ticket, String> {
        self.hub.submit(
            &self.client,
            persistence::Operation::SpawnTargets(surface, targets),
        )
    }
    pub(crate) fn check_spawn_target(&self, surface: u32, workspace: u32) -> Result<(), String> {
        self.hub
            .committed_targets(|data| data.check_spawn_target(surface, workspace))
    }
    pub(crate) fn reserve_at(
        &mut self,
        parent: &ParentKey,
        surface: Option<u32>,
        workspace: u32,
    ) -> Result<Ticket, String> {
        match surface {
            None => self.reserve(parent),
            Some(surface) => self.hub.submit(
                &self.client,
                persistence::Operation::ReserveAt(parent.clone(), surface, workspace),
            ),
        }
    }
    pub(crate) fn reserve(&mut self, parent: &ParentKey) -> Result<Ticket, String> {
        self.hub.submit(
            &self.client,
            persistence::Operation::Reserve(parent.clone()),
        )
    }
    pub(crate) fn adopt(&mut self, parent: ParentKey, child: ChildEntry) -> Result<Ticket, String> {
        self.hub
            .submit(&self.client, persistence::Operation::Adopt(parent, child))
    }
    #[cfg(test)]
    pub(crate) fn bind_slot(&mut self, slot: Option<u32>) {
        self.edit(|s| s.bind_slot(slot));
    }
    pub(crate) fn bind_owner(
        &mut self,
        owner: Option<crate::runtime::journaling::layout_stream::LayoutStream>,
    ) {
        self.edit(|s| s.bind_owner(owner));
    }
    #[cfg(feature = "gui")]
    pub(crate) fn reassign(
        &mut self,
        owners: &std::collections::BTreeMap<
            u32,
            crate::runtime::journaling::layout_stream::LayoutStream,
        >,
        persist: bool,
    ) {
        self.edit(|s| s.reassign(owners));
        if persist
            && !owners.is_empty()
            && let Err(error) = self.hub.submit(
                &self.client,
                persistence::Operation::Reassign(owners.clone()),
            )
        {
            tracing::warn!(%error,"child owner update deferred until journal recovery");
        }
    }
    #[cfg(feature = "gui")]
    pub(crate) fn forget_owners_except(&mut self, keep: &KeepOwners) {
        if let Err(error) = self
            .hub
            .submit(&self.client, persistence::Operation::Prune(keep.clone()))
        {
            tracing::warn!(%error, "child registry prune not admitted");
        }
    }
    #[cfg(feature = "gui")]
    pub(crate) fn release_owned(&mut self) {
        self.hub.retire_owned(&self.client);
    }
    pub fn register_child(&mut self, parent: impl Into<ParentKey>, child: ChildEntry) {
        self.edit(|s| s.register_child(parent, child));
    }
    pub fn list_children(&self, parent: &ParentKey) -> Vec<ChildEntry> {
        self.read(|s| s.list_children(parent).to_vec())
    }
    pub fn find_child(&self, parent: &ParentKey, index: u32) -> Option<ChildEntry> {
        self.read(|s| s.find_child(parent, index).cloned())
    }
    pub fn update_child<F: FnOnce(&mut ChildEntry)>(
        &mut self,
        parent: &ParentKey,
        index: u32,
        f: F,
    ) -> bool {
        self.edit(|s| s.update_child(parent, index, f))
    }
    /// 부모·번호의 자식이 아직 `surface`인지 확인하고 nickname 대입 명령을 접수한다. 조회 값은 바꾸지 않는다.
    /// 쓰기가 성공하면 결과 파일로 조회 값을 다시 만들 때(`rebase::complete`) 새 값이 들어오고, 그 뒤에
    /// Ticket이 끝난다. 확정되지 않은 값이 조회 값에 없으므로 다른 저장의 필드 차이에 실리지 않고, 실패해도
    /// 되돌릴 것이 없어 다른 요청이 명시한 값을 지우지 않는다. 명령은 필드 차이가 비어도 값을 쓰고, 파일에서
    /// 그 번호가 다른 자식이면 실패한다.
    pub(crate) fn set_nickname(
        &mut self,
        parent: &ParentKey,
        index: u32,
        surface: u32,
        nickname: Option<String>,
    ) -> Result<Ticket, NicknameRefused> {
        let current = self.read(|s| {
            s.find_child(parent, index)
                .is_some_and(|c| c.child_surface_id == surface)
        });
        if !current {
            return Err(NicknameRefused::ChildChanged);
        }
        let operation = persistence::Operation::SetNickname {
            parent: parent.clone(),
            index,
            surface,
            nickname,
        };
        self.hub
            .submit(&self.client, operation)
            .map_err(NicknameRefused::NotAdmitted)
    }
    pub fn parent_of_child(&self, child: u32) -> Option<ParentKey> {
        self.read(|s| s.parent_of_child(child))
    }
    pub fn remove_child(&mut self, parent: &ParentKey, index: u32) -> Option<ChildEntry> {
        self.edit(|s| s.remove_child(parent, index))
    }
    pub fn unregister_child_by_surface(&mut self, child: u32) -> bool {
        self.hub.unregister(&self.client, child)
    }
    pub fn set_idle(&mut self, child: u32, value: bool) {
        self.edit(|s| s.set_idle(child, value));
    }
    pub fn set_needs_input(&mut self, child: u32, value: bool) {
        self.edit(|s| s.set_needs_input(child, value));
    }
    pub(crate) fn clear_idle_for_new_prompt(&mut self, child: u32) -> bool {
        self.edit(|s| s.clear_idle_for_new_prompt(child))
    }
    pub fn last_state_report_at(&self, child: u32) -> Option<u64> {
        self.read(|s| s.last_state_report_at(child))
    }
    pub fn hook_silence(&self, child: u32, now: u64) -> Option<std::time::Duration> {
        self.read(|s| s.hook_silence(child, now))
    }
    pub fn state_of(&self, child: u32) -> &'static str {
        self.read(|s| s.state_of(child))
    }
    pub fn single_parent(&self, live: &HashSet<u32>) -> Option<u32> {
        self.read(|s| s.single_parent(live))
    }
    pub fn reconcile_with_live_surfaces(&mut self, live: &HashSet<u32>) -> ReconcileSummary {
        self.edit(|s| s.reconcile_with_live_surfaces(live))
    }
}
