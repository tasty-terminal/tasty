//! Desktop markers and hard grants are checked together before any acquisition.
mod soft_workspace;
use crate::core::child_parent::ParentKey;
use std::collections::HashMap;
use tasty_attach_host::attach::OccupancyRegistry as HardGrants;
pub use tasty_attach_host::attach::{
    AttachClientId, AttachError, AttachLock, WorkspaceInputGrant, YieldedHolder,
};
use tasty_model::{SurfaceId, WorkspaceId};
/// soft는 표시만 하고 hard는 attach의 입력 제한에 사용한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OccupancyTier {
    Soft,
    Hard,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holder {
    StreamClient(AttachClientId),
    Subject { label: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occupancy {
    pub tier: OccupancyTier,
    pub holder: Holder,
    /// soft 주체의 부모. hard는 연결 수명으로 정리하므로 None이다.
    pub parent: Option<ParentKey>,
    pub granted_seq: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum OccupancyError {
    HardOccupied { holder: AttachClientId },
    WorkspaceOccupied,
    AlreadyOccupied { parent: ParentKey },
    NotHolder { parent: ParentKey },
    NotOccupied,
}

/// hard와 별도로 저장해 soft 표시가 입력 제한·연결 종료 처리에 섞이지 않게 한다.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SoftEntry {
    parent: ParentKey,
    label: Option<String>,
    granted_seq: u64,
}

#[derive(Default)]
pub struct OccupancyRegistry {
    hard: HardGrants,
    soft: HashMap<SurfaceId, SoftEntry>,
    soft_workspaces: soft_workspace::SoftWorkspaces,
}

// Only shared access is forwarded. All mutations must pass the desktop checks.
impl std::ops::Deref for OccupancyRegistry {
    type Target = HardGrants;
    fn deref(&self) -> &Self::Target {
        &self.hard
    }
}

impl OccupancyRegistry {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::default()
    }
    /// hard가 있으면 그것을 먼저 반환하고 없으면 soft를 조회한다.
    pub fn occupancy_of(&self, surface_id: SurfaceId) -> Option<Occupancy> {
        if let Some(lock) = self.effective_lock(surface_id) {
            return Some(Occupancy {
                tier: OccupancyTier::Hard,
                holder: Holder::StreamClient(lock.holder),
                parent: None,
                granted_seq: lock.granted_seq,
            });
        }
        if let Some(scope) = self.soft_workspaces.get(surface_id) {
            return Some(scope);
        }
        self.soft.get(&surface_id).map(|e| Occupancy {
            tier: OccupancyTier::Soft,
            holder: Holder::Subject {
                label: e.label.clone(),
            },
            parent: Some(e.parent.clone()),
            granted_seq: e.granted_seq,
        })
    }

    /// 다른 parent의 soft 점유는 거절한다. 같은 parent도 라벨과 부여 순번을 새로 기록한다.
    pub fn acquire_soft(
        &mut self,
        surface_id: SurfaceId,
        parent: ParentKey,
        label: Option<String>,
    ) -> Result<(), OccupancyError> {
        if let Some(lock) = self.effective_lock(surface_id)
            && !self.hard.evict_if_dead(lock.holder)
        {
            return Err(OccupancyError::HardOccupied {
                holder: lock.holder,
            });
        }
        if self.soft_workspaces.contains(surface_id) {
            return Err(OccupancyError::WorkspaceOccupied);
        }
        if let Some(existing) = self.soft.get(&surface_id)
            && existing.parent != parent
        {
            return Err(OccupancyError::AlreadyOccupied {
                parent: existing.parent.clone(),
            });
        }
        let sequence = self.hard.reserve_sequence();
        self.soft.insert(
            surface_id,
            SoftEntry {
                parent,
                label,
                granted_seq: sequence,
            },
        );
        Ok(())
    }

    /// parent가 일치할 때만 soft 점유를 해제한다.
    pub fn release_soft(
        &mut self,
        surface_id: SurfaceId,
        parent: &ParentKey,
    ) -> Result<(), OccupancyError> {
        match self.soft.get(&surface_id) {
            None => Err(OccupancyError::NotOccupied),
            Some(e) if &e.parent != parent => Err(OccupancyError::NotHolder {
                parent: e.parent.clone(),
            }),
            Some(_) => {
                self.soft.remove(&surface_id);
                Ok(())
            }
        }
    }

    pub fn surface_markers(&self) -> impl Iterator<Item = (SurfaceId, u64)> + '_ {
        self.soft.iter().map(|(&id, entry)| (id, entry.granted_seq))
    }

    pub fn release_marker(&mut self, surface: SurfaceId, sequence: u64) -> bool {
        if self
            .soft
            .get(&surface)
            .is_none_or(|marker| marker.granted_seq != sequence)
        {
            return false;
        }
        self.soft.remove(&surface).is_some()
    }

    /// 주체 확인 없이 soft 표시만 지운다. 연결 통지는 보내지 않는다.
    #[cfg(any(feature = "gui", test))]
    pub fn clear_soft(&mut self, surface_id: SurfaceId) -> bool {
        self.soft_workspaces.clear_member_scope(surface_id)
            || self.soft.remove(&surface_id).is_some()
    }

    pub fn acquire(
        &mut self,
        surface_id: SurfaceId,
        client_id: AttachClientId,
    ) -> Result<AttachLock, AttachError> {
        if self.soft.contains_key(&surface_id) || self.soft_workspaces.contains(surface_id) {
            return Err(AttachError::SoftOccupied);
        }
        self.hard.acquire(surface_id, client_id)
    }

    pub fn release(
        &mut self,
        surface_id: SurfaceId,
        client_id: AttachClientId,
    ) -> Result<(), AttachError> {
        self.hard.release(surface_id, client_id)
    }

    pub fn force_detach(&mut self, surface_id: SurfaceId) -> Option<AttachClientId> {
        self.hard.force_detach(surface_id)
    }

    pub fn mark_clients_disconnected(&mut self, clients: &[AttachClientId]) {
        self.hard.mark_clients_disconnected(clients)
    }

    pub fn release_all_for_client(&mut self, client_id: AttachClientId) -> Vec<SurfaceId> {
        self.hard.release_all_for_client(client_id)
    }

    pub fn forget_closed_surface(&mut self, surface_id: SurfaceId) -> bool {
        self.soft_workspaces.forget(surface_id);
        let marker = self.soft.remove(&surface_id).is_some();
        self.hard.forget_closed_surface(surface_id) || marker
    }

    pub fn acquire_workspace(
        &mut self,
        workspace_id: WorkspaceId,
        terminals: &[SurfaceId],
        members: &[SurfaceId],
        client_id: AttachClientId,
    ) -> Result<AttachLock, AttachError> {
        self.check_soft_workspace(workspace_id, terminals, members)?;
        self.hard
            .acquire_workspace(workspace_id, terminals, members, client_id)
    }

    /// soft 점유가 하나라도 있으면 양보를 밝힌 holder의 자리도 넘기지 않는다.
    pub fn take_over_workspace(
        &mut self,
        workspace_id: WorkspaceId,
        terminals: &[SurfaceId],
        members: &[SurfaceId],
        client_id: AttachClientId,
        own_previous: Option<AttachClientId>,
    ) -> Result<(AttachLock, Option<YieldedHolder>), AttachError> {
        self.check_soft_workspace(workspace_id, terminals, members)?;
        self.hard
            .take_over_workspace(workspace_id, terminals, members, client_id, own_previous)
    }

    fn check_soft_workspace(
        &self,
        workspace_id: WorkspaceId,
        terminals: &[SurfaceId],
        members: &[SurfaceId],
    ) -> Result<(), AttachError> {
        let marked = self
            .soft_workspace_grants()
            .any(|(id, _, _)| id == workspace_id)
            || members
                .iter()
                .chain(terminals)
                .any(|id| self.soft.contains_key(id) || self.soft_workspaces.contains(*id));
        if marked {
            return Err(AttachError::SoftOccupied);
        }
        Ok(())
    }

    pub fn set_workspace_yield(&mut self, workspace: WorkspaceId, sequence: u64, yields: bool) {
        self.hard.set_workspace_yield(workspace, sequence, yields)
    }

    pub fn remember_refused_resume(&mut self, client: AttachClientId) {
        self.hard.remember_refused_resume(client)
    }

    pub fn remove_departed_members(
        &mut self,
        workspace: WorkspaceId,
        current: &std::collections::HashSet<SurfaceId>,
    ) -> Vec<SurfaceId> {
        self.hard.remove_departed_members(workspace, current)
    }

    pub fn add_workspace_member(
        &mut self,
        workspace_id: WorkspaceId,
        surface_id: SurfaceId,
        is_terminal: bool,
    ) -> bool {
        if self.conflicts_on_entry(workspace_id, &[surface_id]) {
            return false;
        }
        self.hard
            .add_workspace_member(workspace_id, surface_id, is_terminal)
    }
    #[cfg(feature = "gui")]
    pub fn set_readonly_view(&mut self, id: SurfaceId, grant: u64, show: bool) {
        self.hard.set_readonly_view(id, grant, show)
    }

    pub fn set_attachment_ready(&mut self, client: AttachClientId, grant: u64, ready: bool) {
        self.hard.set_attachment_ready(client, grant, ready)
    }

    pub fn set_shared_structure(
        &mut self,
        workspace: WorkspaceId,
        sequence: u64,
        shared: bool,
    ) -> bool {
        self.hard.set_shared_structure(workspace, sequence, shared)
    }

    pub fn force_detach_workspace(&mut self, workspace_id: WorkspaceId) -> Option<AttachClientId> {
        self.hard.force_detach_workspace(workspace_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn soft_occupancy_does_not_set_hard_predicate() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_soft(10, /*parent*/ 99.into(), None).unwrap();
        assert!(!reg.is_hard_occupied(10));
        assert_eq!(
            reg.occupancy_of(10).map(|o| o.tier),
            Some(OccupancyTier::Soft)
        );
        reg.acquire(11, 1).unwrap();
        assert!(reg.is_hard_occupied(11));
    }

    #[test]
    fn soft_occupancy_records_parent_and_label() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_soft(10, 99.into(), Some("agent".into()))
            .unwrap();
        let occ = reg.occupancy_of(10).unwrap();
        assert_eq!(occ.tier, OccupancyTier::Soft);
        assert_eq!(occ.parent, Some(99.into()));
        assert_eq!(
            occ.holder,
            Holder::Subject {
                label: Some("agent".into())
            }
        );
    }

    #[test]
    fn soft_acquire_same_parent_idempotent_updates_label() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_soft(10, 99.into(), None).unwrap();
        reg.acquire_soft(10, 99.into(), Some("x".into())).unwrap();
        assert_eq!(
            reg.occupancy_of(10).unwrap().holder,
            Holder::Subject {
                label: Some("x".into())
            }
        );
    }

    #[test]
    fn soft_acquire_other_subject_rejected() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_soft(10, 99.into(), None).unwrap();
        let err = reg.acquire_soft(10, 77.into(), None).unwrap_err();
        assert_eq!(err, OccupancyError::AlreadyOccupied { parent: 99.into() });
    }

    #[test]
    fn soft_release_by_subject() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_soft(10, 99.into(), None).unwrap();
        reg.release_soft(10, &99.into()).unwrap();
        assert!(reg.occupancy_of(10).is_none());
    }

    #[test]
    fn soft_release_non_holder_rejected() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_soft(10, 99.into(), None).unwrap();
        assert_eq!(
            reg.release_soft(10, &77.into()).unwrap_err(),
            OccupancyError::NotHolder { parent: 99.into() }
        );
        assert!(reg.occupancy_of(10).is_some());
    }

    #[test]
    fn soft_release_not_occupied() {
        let mut reg = OccupancyRegistry::new();
        assert_eq!(
            reg.release_soft(10, &99.into()).unwrap_err(),
            OccupancyError::NotOccupied
        );
    }

    #[test]
    fn clear_soft_removes_unconditionally() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_soft(10, 99.into(), None).unwrap();
        assert!(reg.clear_soft(10));
        assert!(reg.occupancy_of(10).is_none());
        assert!(!reg.clear_soft(10));
    }

    #[test]
    fn soft_occupancy_blocks_direct_and_workspace_acquisition_atomically() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_soft(12, 99.into(), None).unwrap();
        assert_eq!(reg.acquire(12, 1), Err(AttachError::SoftOccupied));
        assert_eq!(
            reg.acquire_workspace(100, &[10], &[10, 12], 1),
            Err(AttachError::SoftOccupied)
        );
        assert!(!reg.is_hard_occupied(10));
        assert_eq!(reg.workspace_holder(100), None);
        assert_eq!(reg.occupancy_of(12).unwrap().tier, OccupancyTier::Soft);
    }

    /// 양보를 밝힌 holder가 있어도 멤버에 soft 점유가 있으면 넘기지 않고 옛 점유도 그대로다.
    #[test]
    fn a_soft_marker_blocks_a_takeover_and_keeps_the_yielding_holder() {
        let mut reg = OccupancyRegistry::new();
        let grant = reg.acquire_workspace(100, &[10], &[10, 12], 1).unwrap();
        reg.set_workspace_yield(100, grant.granted_seq, true);
        // 점유한 뒤 멤버가 아닌 채로 표시된 surface가 workspace에 있는 경우다.
        reg.acquire_soft(13, 99.into(), None).unwrap();
        assert_eq!(
            reg.take_over_workspace(100, &[10], &[10, 12, 13], 2, None),
            Err(AttachError::SoftOccupied)
        );
        assert_eq!(reg.workspace_holder(100), Some(1));
        assert!(!reg.was_yielded(1));
        assert!(reg.clear_soft(13));
        let (_, previous) = reg
            .take_over_workspace(100, &[10], &[10, 12, 13], 2, None)
            .unwrap();
        assert_eq!(previous.map(|previous| previous.holder), Some(1));
        assert_eq!(reg.workspace_holder(100), Some(2));
    }

    #[test]
    fn inherited_nonterminal_grant_rejects_a_second_holder_without_a_pty_lock() {
        let mut reg = OccupancyRegistry::new();
        let grant = reg.acquire_workspace(100, &[10], &[10, 12], 1).unwrap();
        assert_eq!(reg.occupancy_of(12).unwrap().granted_seq, grant.granted_seq);
        assert!(reg.surface_lock(12).is_none());
        assert_eq!(
            reg.acquire_soft(12, 99.into(), None),
            Err(OccupancyError::HardOccupied { holder: 1 })
        );
        assert_eq!(
            reg.acquire(12, 2),
            Err(AttachError::AlreadyAttached { holder: 1 })
        );
        assert_eq!(
            reg.acquire_workspace(200, &[], &[12], 2),
            Err(AttachError::AlreadyAttached { holder: 1 })
        );
        assert_eq!(reg.workspace_of_surface(12), Some(100));
        reg.release_all_for_client(1);
        reg.acquire_soft(12, 99.into(), None).unwrap();
    }

    #[test]
    fn membership_precedes_activation_and_move_revokes_only_inherited_input() {
        let mut r = OccupancyRegistry::default();
        r.acquire_workspace(7, &[], &[], 1).unwrap();
        r.acquire_workspace(8, &[], &[], 2).unwrap();
        r.acquire_soft(12, 77.into(), None).unwrap();
        r.acquire(13, 42).unwrap();
        assert!(!r.add_workspace_member(7, 12, false));
        assert!(!r.add_workspace_member(7, 13, true));
        assert_eq!(r.workspace_of_surface(12), None);
        assert_eq!(r.surface_lock(13).unwrap().holder, 42);
        assert!(r.add_workspace_member(7, 14, false));
        assert!(r.is_hard_occupied(14));
        assert!(r.surface_lock(14).is_none());
        assert!(r.add_workspace_member(7, 14, true));
        let mut grant = r.child_input_grant(7, 1).unwrap();
        assert!(grant.allows(&r, 14));
        assert_eq!(r.remove_departed_members(7, &Default::default()), vec![14]);
        assert!(!grant.allows(&r, 14));
        assert!(r.surface_lock(14).is_none());
        assert!(r.add_workspace_member(8, 14, true));
        assert_eq!(r.surface_lock(14).unwrap().holder, 2);
    }

    #[test]
    fn force_detach_pushes_to_notifier() {
        use tasty_ipc::stream::StreamTag;
        let hub = tasty_attach_host::stream_hub::StreamHub::new();
        let holder = hub.alloc_id();
        let rx = hub.register(holder);
        let mut session = crate::state::tests::test_state().1;
        let mut engine = session.borrow_mut();
        engine.remote.set_notifier(hub);
        engine.live.occupancy.acquire(10, holder).unwrap();
        assert_eq!(engine.force_detach(10).map(|d| d.holder), Some(holder));
        let f1 = rx.recv().unwrap();
        assert_eq!(f1.tag, StreamTag::Control);
        assert!(String::from_utf8_lossy(&f1.payload).contains("force_detached"));
        let f2 = rx.recv().unwrap();
        assert_eq!(f2.tag, StreamTag::Detach);
    }

    /// GUI 점유 테두리 버튼과 IPC가 같이 쓰는 `force_detach`는 workspace 멤버면 workspace 점유 전체를 푼다.
    #[test]
    fn force_detach_on_a_workspace_member_releases_the_whole_workspace() {
        let hub = tasty_attach_host::stream_hub::StreamHub::new();
        let holder = hub.alloc_id();
        let rx = hub.register(holder);
        let mut session = crate::state::tests::test_state().1;
        let mut engine = session.borrow_mut();
        engine.remote.set_notifier(hub);
        engine
            .live
            .occupancy
            .acquire_workspace(100, &[10, 11], &[10, 11, 12], holder)
            .unwrap();
        let detached = engine.force_detach(11).expect("member is held");
        assert_eq!(detached.holder, holder);
        assert_eq!(detached.workspace_id, Some(100));
        assert!(detached.notified);
        assert_eq!(engine.live.occupancy.workspace_holder(100), None);
        for s in [10, 11, 12] {
            assert_eq!(engine.live.occupancy.workspace_of_surface(s), None);
            assert!(!engine.live.occupancy.is_hard_occupied(s));
        }
        let notice = rx.recv().unwrap();
        assert!(String::from_utf8_lossy(&notice.payload).contains("force_detach_workspace"));
    }

    /// soft 점유는 stream client가 아니라 IPC 강제 끊기의 대상이 아니다.
    #[test]
    fn force_detach_leaves_a_soft_occupancy_alone() {
        let mut session = crate::state::tests::test_state().1;
        let mut engine = session.borrow_mut();
        engine.occupy_soft(5000, 99, Some("agent".into())).unwrap();
        assert_eq!(engine.force_detach(5000), None);
        assert!(engine.live.occupancy.occupancy_of(5000).is_some());
    }

    /// 큐가 차서 통지를 넣지 못하면 연결을 닫고 `notified: false`로 알린다.
    /// 통지는 넣었지만 Detach가 밀렸으면 통지 뒤 연결을 닫는다.
    /// 이 시험은 허브의 큐와 채널 종료만 본다. 실제 writer 의 binding 검사와 소켓 종료는
    /// `tcp_ipc_server/stream_bytes_tests.rs` 의 강제 끊김 시험이 잰다.
    #[test]
    fn a_full_queue_closes_the_connection_and_reports_whether_the_notice_went_in() {
        use tasty_attach_host::stream_hub::PushResult;
        use tasty_ipc::stream::{StreamFrame, StreamTag};
        for (fill_to_leave, notified) in [(0usize, false), (1, true)] {
            let hub = tasty_attach_host::stream_hub::StreamHub::new();
            let holder = hub.alloc_id();
            let rx = hub.register(holder);
            let mut filled = 0usize;
            while hub.push(holder, StreamFrame::new(StreamTag::Data, vec![0])) == PushResult::Sent {
                filled += 1;
            }
            // 가득 찬 큐에서 하나를 꺼내 자리를 하나 남기는 경우를 만든다.
            for _ in 0..fill_to_leave {
                rx.recv().unwrap();
                filled -= 1;
            }
            let mut session = crate::state::tests::test_state().1;
            let mut engine = session.borrow_mut();
            engine.remote.set_notifier(hub);
            engine.live.occupancy.acquire(10, holder).unwrap();
            let detached = engine.force_detach(10).expect("held");
            assert_eq!(detached.notified, notified);
            let mut tags = Vec::new();
            while let Ok(frame) = rx.recv() {
                tags.push(frame.tag);
            }
            // sink를 지웠으므로 남은 프레임을 다 꺼내면 채널이 끊긴다.
            let controls = tags.iter().filter(|t| **t == StreamTag::Control).count();
            assert_eq!(tags.len(), filled + controls);
            assert_eq!(controls == 1, notified);
            assert!(!tags.contains(&StreamTag::Detach));
        }
    }
    // 소켓 없이 같은 배치의 끊김 표시 → 재attach → 정리 순서를 재현한다.

    #[test]
    fn both_pumps_use_the_shared_host_router() {
        for source in [
            include_str!("../boot/headless_stream.rs"),
            include_str!("../app/event_handler.rs"),
        ] {
            assert!(source.contains("tasty_attach_host::router::apply("));
        }
    }
}
