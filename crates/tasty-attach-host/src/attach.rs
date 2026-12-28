//! surface·workspace의 hard attach 점유를 관리한다.
//! 상태는 저장하지 않으며 재시작하면 비어 있다. 인증은 이 레지스트리 밖에서 처리한다.
//! 값 변경은 전송을 수행하지 않는다. App/Remote 실행 경계가 반환된 holder에게 통지한다.

mod publication;
mod takeover;

pub use publication::WorkspaceInputGrant;
pub use takeover::YieldedHolder;

use std::collections::HashMap;

type SurfaceId = u32;
type WorkspaceId = u32;

/// StreamClientId와 같은 연결 식별자.
pub type AttachClientId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttachLock {
    pub ready: bool,
    pub holder: AttachClientId,
    pub granted_seq: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AttachError {
    SoftOccupied,
    AlreadyAttached { holder: AttachClientId },
    NotHolder { holder: AttachClientId },
    NotAttached,
}

#[derive(Default)]
pub struct OccupancyRegistry {
    surface_locks: HashMap<SurfaceId, AttachLock>,
    /// workspace 터미널은 surface_locks에도 등록해 단일 surface 입력 검사를 공유한다.
    workspace_locks: HashMap<WorkspaceId, AttachLock>,
    shared_structure: HashMap<WorkspaceId, u64>,
    readonly_views: HashMap<SurfaceId, u64>,
    yields: takeover::Yields,
    /// 비터미널까지 포함한 멤버의 역매핑. holder 조회와 workspace 단위 정리에 사용한다.
    surface_to_workspace: HashMap<SurfaceId, WorkspaceId>,
    next_seq: u64,
    workspace_publications: HashMap<WorkspaceId, std::sync::Arc<()>>,
    member_publications: HashMap<SurfaceId, std::sync::Arc<()>>,
    /// 이번 배치에서 끊김을 확인한 client. 점유 정리는 뒤에서 하되 새 acquire가 이를 구별할 수 있게 한다.
    dead_clients: std::collections::HashSet<AttachClientId>,
}

impl OccupancyRegistry {
    /// Desktop markers share the grant counter to prevent stale releases.
    pub fn reserve_sequence(&mut self) -> u64 {
        self.next_seq += 1;
        self.next_seq
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// hard 점유만 확인한다. soft 표시는 입력 차단으로 해석하지 않는다.
    pub fn is_hard_occupied(&self, surface_id: SurfaceId) -> bool {
        self.effective_lock(surface_id).is_some()
    }

    // Inherited occupancy must not mint a direct PTY stream grant.
    pub fn effective_lock(&self, surface: SurfaceId) -> Option<AttachLock> {
        self.surface_to_workspace
            .get(&surface)
            .and_then(|ws| self.workspace_locks.get(ws))
            .or_else(|| self.surface_locks.get(&surface))
            .copied()
    }

    /// 터미널 surface 의 hard lock holder. 원본 터미널 읽기(`crate::remote::terminal_read`)의 대상 검사다.
    pub fn holder(&self, surface_id: SurfaceId) -> Option<AttachClientId> {
        self.surface_locks.get(&surface_id).map(|l| l.holder)
    }

    /// surface의 hard lock 전체(holder·grant·준비 여부).
    pub fn surface_lock(&self, surface_id: SurfaceId) -> Option<AttachLock> {
        self.surface_locks.get(&surface_id).copied()
    }

    /// 같은 client면 기존 lock을 반환한다. 다른 holder가 있으면 끊김 표시를 확인해 회수하거나 거절한다.
    pub fn acquire(
        &mut self,
        surface_id: SurfaceId,
        client_id: AttachClientId,
    ) -> Result<AttachLock, AttachError> {
        if let Some(existing) = self.effective_lock(surface_id) {
            if existing.holder == client_id {
                return Ok(existing);
            }
            if !self.evict_if_dead(existing.holder) {
                return Err(AttachError::AlreadyAttached {
                    holder: existing.holder,
                });
            }
        }
        let seq = self.reserve_sequence();
        let lock = AttachLock {
            ready: true,
            holder: client_id,
            granted_seq: seq,
        };
        self.surface_locks.insert(surface_id, lock);
        Ok(lock)
    }

    /// 실제 holder만 해제할 수 있다.
    pub fn release(
        &mut self,
        surface_id: SurfaceId,
        client_id: AttachClientId,
    ) -> Result<(), AttachError> {
        match self.surface_locks.get(&surface_id) {
            None => Err(AttachError::NotAttached),
            Some(l) if l.holder != client_id => Err(AttachError::NotHolder { holder: l.holder }),
            Some(_) => {
                self.readonly_views.remove(&surface_id);
                self.surface_locks.remove(&surface_id);
                Ok(())
            }
        }
    }

    /// holder 확인 없이 surface 점유를 해제하고 통지 대상 holder를 반환한다.
    /// workspace 멤버 여부는 호출자(`EngineMut::force_detach`)가 먼저 가린다.
    pub fn force_detach(&mut self, surface_id: SurfaceId) -> Option<AttachClientId> {
        self.readonly_views.remove(&surface_id);
        let lock = self.surface_locks.remove(&surface_id)?;
        Some(lock.holder)
    }

    /// 배치 끝까지 잔여 입력을 처리하되, 끊긴 holder가 같은 배치의 재attach를 막지 않도록 표시한다.
    /// 경쟁 acquire가 없으면 점유를 유지하고 release_all_for_client에서 표시까지 지운다.
    pub fn mark_clients_disconnected(&mut self, clients: &[AttachClientId]) {
        self.dead_clients.extend(clients.iter().copied());
        self.retire_dead_publications(clients);
    }

    fn is_dead(&self, client_id: AttachClientId) -> bool {
        self.dead_clients.contains(&client_id)
    }

    /// 새 acquire와 충돌할 때만 끊긴 holder를 회수한다. 경쟁이 없으면 잔여 입력 뒤 정리한다.
    pub fn evict_if_dead(&mut self, holder: AttachClientId) -> bool {
        if !self.is_dead(holder) {
            return false;
        }
        self.release_all_for_client(holder);
        true
    }

    /// 연결의 workspace·surface 점유와 멤버 역매핑을 지운다. 이미 끊긴 연결에는 통지하지 않는다.
    pub fn release_all_for_client(&mut self, client_id: AttachClientId) -> Vec<SurfaceId> {
        let mut released: Vec<SurfaceId> = Vec::new();
        let ws_held: Vec<WorkspaceId> = self
            .workspace_locks
            .iter()
            .filter(|(_, l)| l.holder == client_id)
            .map(|(&w, _)| w)
            .collect();
        for ws in &ws_held {
            self.workspace_locks.remove(ws);
            self.shared_structure.remove(ws);
            self.yields.forget(*ws);
            self.workspace_publications.remove(ws);
            let members: Vec<SurfaceId> = self
                .surface_to_workspace
                .iter()
                .filter(|(_, w)| **w == *ws)
                .map(|(&s, _)| s)
                .collect();
            for s in &members {
                self.readonly_views.remove(s);
                self.surface_locks.remove(s);
                self.surface_to_workspace.remove(s);
                self.member_publications.remove(s);
                released.push(*s);
            }
        }
        let surf_held: Vec<SurfaceId> = self
            .surface_locks
            .iter()
            .filter(|(_, l)| l.holder == client_id)
            .map(|(&sid, _)| sid)
            .collect();
        for sid in &surf_held {
            self.readonly_views.remove(sid);
            self.surface_locks.remove(sid);
            released.push(*sid);
        }
        // ID가 재사용됐을 때 새 연결을 끊긴 것으로 오인하지 않도록 표시도 지운다.
        self.dead_clients.remove(&client_id);
        released
    }

    /// 사라진 surface만 지우고 같은 workspace의 다른 멤버 점유는 유지한다.
    /// holder는 구조 delta로 닫힘을 알게 하며 workspace 전체가 분리된 것처럼 통지하지 않는다.
    pub fn forget_closed_surface(&mut self, surface_id: SurfaceId) -> bool {
        self.readonly_views.remove(&surface_id);
        let had_lock = self.surface_locks.remove(&surface_id).is_some();
        let member_of = self.surface_to_workspace.remove(&surface_id);
        self.member_publications.remove(&surface_id);
        let had_member = member_of.is_some();
        had_lock || had_member
    }

    /// client가 점유한 workspace 하나를 반환한다. 여러 항목이면 HashMap에서 먼저 찾은 항목이다.
    pub fn workspace_held_by(&self, client_id: AttachClientId) -> Option<WorkspaceId> {
        self.workspace_locks
            .iter()
            .find(|(_, l)| l.holder == client_id)
            .map(|(&w, _)| w)
    }

    pub fn locks_snapshot(&self) -> Vec<(SurfaceId, AttachLock)> {
        self.surface_locks.iter().map(|(&s, &l)| (s, l)).collect()
    }

    /// 준비된 surface lock만. 준비 전 점유의 client는 attach descriptor를 아직 받지 않아서
    /// 그보다 먼저 상태 Control을 받으면 attach가 실패한다.
    pub fn ready_locks_snapshot(&self) -> Vec<(SurfaceId, AttachLock)> {
        self.surface_locks
            .iter()
            .filter(|(_, l)| l.ready)
            .map(|(&s, &l)| (s, l))
            .collect()
    }

    /// client가 점유한 surface 하나를 반환한다. 여러 항목이면 순서는 보장하지 않는다.
    pub fn surface_held_by(&self, client_id: AttachClientId) -> Option<SurfaceId> {
        self.surface_locks
            .iter()
            .find(|(_, l)| l.holder == client_id)
            .map(|(&s, _)| s)
    }

    /// 모든 멤버의 다른 hard holder를 확인한 뒤 점유를 등록한다.
    /// 살아 있는 holder가 양보를 밝혔어도 넘기지 않는다. 넘기는 길은 [`Self::take_over_workspace`]뿐이다.
    /// 끊긴 holder 회수는 검사 도중에도 일어날 수 있다. 같은 client의 재호출은 기존 lock을 반환한다.
    /// 비터미널을 포함한 members는 역매핑에, terminals는 surface lock에도 등록한다.
    pub fn acquire_workspace(
        &mut self,
        workspace_id: WorkspaceId,
        terminals: &[SurfaceId],
        members: &[SurfaceId],
        client_id: AttachClientId,
    ) -> Result<AttachLock, AttachError> {
        if let Some(existing) = self.workspace_locks.get(&workspace_id).copied() {
            if existing.holder == client_id {
                return Ok(existing);
            }
            if !self.evict_if_dead(existing.holder) {
                return Err(AttachError::AlreadyAttached {
                    holder: existing.holder,
                });
            }
        }
        for s in members.iter().chain(terminals) {
            if let Some(l) = self.effective_lock(*s)
                && l.holder != client_id
                && !self.evict_if_dead(l.holder)
            {
                return Err(AttachError::AlreadyAttached { holder: l.holder });
            }
        }
        let seq = self.reserve_sequence();
        let lock = AttachLock {
            ready: true,
            holder: client_id,
            granted_seq: seq,
        };
        self.workspace_locks.insert(workspace_id, lock);
        self.workspace_publications
            .insert(workspace_id, std::sync::Arc::new(()));
        for s in terminals {
            self.surface_locks.entry(*s).or_insert(lock);
        }
        for s in members {
            self.surface_to_workspace.insert(*s, workspace_id);
            self.member_publications.insert(*s, std::sync::Arc::new(()));
        }
        Ok(lock)
    }

    /// Remove only inherited authority when a surface leaves its workspace.
    /// Direct grants keep their original lifetime.
    pub fn remove_departed_members(
        &mut self,
        workspace: WorkspaceId,
        current: &std::collections::HashSet<SurfaceId>,
    ) -> Vec<SurfaceId> {
        let departed: Vec<_> = self
            .surface_to_workspace
            .iter()
            .filter_map(|(&id, &ws)| (ws == workspace && !current.contains(&id)).then_some(id))
            .collect();
        for id in &departed {
            self.readonly_views.remove(id);
            self.surface_to_workspace.remove(id);
            self.member_publications.remove(id);
            if self
                .surface_locks
                .get(id)
                .is_some_and(|lock| Some(lock) == self.workspace_locks.get(&workspace))
            {
                self.surface_locks.remove(id);
            }
        }
        departed
    }

    /// A workspace can add a new member, never take one from another grant.
    pub fn add_workspace_member(
        &mut self,
        workspace_id: WorkspaceId,
        surface_id: SurfaceId,
        is_terminal: bool,
    ) -> bool {
        let Some(&lock) = self.workspace_locks.get(&workspace_id) else {
            return false;
        };
        if self.workspace_of_surface(surface_id) != Some(workspace_id)
            && self.is_hard_occupied(surface_id)
        {
            return false;
        }
        if is_terminal {
            self.surface_locks.entry(surface_id).or_insert(lock);
        }
        if self.surface_to_workspace.get(&surface_id) != Some(&workspace_id) {
            self.member_publications
                .insert(surface_id, std::sync::Arc::new(()));
        }
        self.surface_to_workspace.insert(surface_id, workspace_id);
        true
    }

    pub fn shows_readonly(&self, id: SurfaceId) -> bool {
        self.effective_lock(id)
            .is_some_and(|l| self.readonly_views.get(&id) == Some(&l.granted_seq))
    }
    pub fn set_readonly_view(&mut self, id: SurfaceId, grant: u64, show: bool) {
        if self
            .effective_lock(id)
            .is_some_and(|l| l.granted_seq == grant)
        {
            if show {
                self.readonly_views.insert(id, grant);
            } else {
                self.readonly_views.remove(&id);
            }
        }
    }

    /// hard surface lock 또는 점유 workspace의 멤버인지 확인하는 렌더용 판정.
    pub fn is_content_hidden(&self, surface_id: SurfaceId) -> bool {
        self.surface_locks.contains_key(&surface_id)
            || self.surface_to_workspace.contains_key(&surface_id)
    }

    /// Publication readiness belongs to the original grant, independently from connection IDs.
    pub fn set_attachment_ready(&mut self, client: AttachClientId, grant: u64, ready: bool) {
        self.set_publication_ready(client, grant, ready);
        for lock in self
            .surface_locks
            .values_mut()
            .chain(self.workspace_locks.values_mut())
        {
            if lock.holder == client && lock.granted_seq == grant {
                lock.ready = ready;
            }
        }
    }
    pub fn workspace_attachment_ready(&self, workspace: WorkspaceId) -> bool {
        self.workspace_locks
            .get(&workspace)
            .is_some_and(|lock| lock.ready)
    }
    pub fn surface_attachment_ready(&self, surface: SurfaceId) -> bool {
        self.surface_locks
            .get(&surface)
            .is_some_and(|lock| lock.ready)
    }

    pub fn set_shared_structure(
        &mut self,
        workspace: WorkspaceId,
        sequence: u64,
        shared: bool,
    ) -> bool {
        let Some(lock) = self.workspace_locks.get(&workspace) else {
            return false;
        };
        if lock.granted_seq != sequence || !lock.ready || self.is_dead(lock.holder) {
            return false;
        }
        if shared {
            self.shared_structure.insert(workspace, sequence);
        } else {
            self.shared_structure.remove(&workspace);
        }
        true
    }

    pub fn blocks_structure(&self, workspace: WorkspaceId) -> bool {
        self.workspace_locks.get(&workspace).is_some_and(|l| {
            !l.ready
                || self.is_dead(l.holder)
                || self.shared_structure.get(&workspace) != Some(&l.granted_seq)
        })
    }

    pub fn blocks_surface_structure(&self, surface: SurfaceId) -> bool {
        self.workspace_of_surface(surface).map_or_else(
            || self.is_hard_occupied(surface),
            |w| self.blocks_structure(w),
        )
    }

    pub fn workspace_holder(&self, workspace_id: WorkspaceId) -> Option<AttachClientId> {
        self.workspace_locks.get(&workspace_id).map(|l| l.holder)
    }

    pub fn workspace_of_surface(&self, surface_id: SurfaceId) -> Option<WorkspaceId> {
        self.surface_to_workspace.get(&surface_id).copied()
    }

    /// 비터미널 멤버는 surface lock이 없어 workspace 역매핑으로 holder를 찾는다.
    #[cfg(test)]
    pub fn workspace_holder_of(&self, surface_id: SurfaceId) -> Option<AttachClientId> {
        self.workspace_of_surface(surface_id)
            .and_then(|ws| self.workspace_holder(ws))
    }

    pub fn client_holds_workspace(&self, client_id: AttachClientId) -> bool {
        self.workspace_locks.values().any(|l| l.holder == client_id)
    }

    /// descriptor를 받은 workspace 점유 client를 중복 없이 정렬한다. 준비 전 점유의 client는
    /// `attached_workspace`를 아직 받지 않아서 그보다 먼저 다른 Control을 받으면 attach가 실패한다.
    /// 서버가 먼저 보내는 통지의 수신자는 이 집합에서 고른다.
    pub fn ready_workspace_holders(&self) -> Vec<AttachClientId> {
        let mut holders: Vec<AttachClientId> = self
            .workspace_locks
            .values()
            .filter(|l| l.ready)
            .map(|l| l.holder)
            .collect();
        holders.sort_unstable();
        holders.dedup();
        holders
    }

    /// [`Self::workspace_holder`] 중 descriptor를 받은 client만.
    pub fn ready_workspace_holder(&self, workspace_id: WorkspaceId) -> Option<AttachClientId> {
        self.workspace_locks
            .get(&workspace_id)
            .filter(|l| l.ready)
            .map(|l| l.holder)
    }

    /// workspace와 멤버 점유를 지우고 통지 대상 holder를 반환한다.
    pub fn force_detach_workspace(&mut self, workspace_id: WorkspaceId) -> Option<AttachClientId> {
        let lock = self.workspace_locks.remove(&workspace_id)?;
        self.shared_structure.remove(&workspace_id);
        self.yields.forget(workspace_id);
        self.workspace_publications.remove(&workspace_id);
        self.clear_workspace_members(workspace_id);
        tracing::debug!(
            "attach: force_detach_workspace workspace={workspace_id:?} holder={:?}",
            lock.holder
        );
        Some(lock.holder)
    }

    pub fn workspaces_snapshot(&self) -> Vec<(WorkspaceId, AttachLock)> {
        self.workspace_locks.iter().map(|(&w, &l)| (w, l)).collect()
    }

    fn clear_workspace_members(&mut self, workspace_id: WorkspaceId) {
        let members: Vec<SurfaceId> = self
            .surface_to_workspace
            .iter()
            .filter(|(_, w)| **w == workspace_id)
            .map(|(&s, _)| s)
            .collect();
        for s in &members {
            self.readonly_views.remove(s);
            self.surface_locks.remove(s);
            self.surface_to_workspace.remove(s);
            self.member_publications.remove(s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acquire_free_succeeds() {
        let mut reg = OccupancyRegistry::new();
        let lock = reg.acquire(10, 1).unwrap();
        assert_eq!(lock.holder, 1);
        assert_eq!(lock.granted_seq, 1);
        assert!(reg.is_hard_occupied(10));
        assert_eq!(reg.holder(10), Some(1));
    }

    #[test]
    fn acquire_already_attached_rejected() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire(10, 1).unwrap();
        let err = reg.acquire(10, 2).unwrap_err();
        assert_eq!(err, AttachError::AlreadyAttached { holder: 1 });
        assert_eq!(reg.holder(10), Some(1));
    }

    #[test]
    fn acquire_same_client_idempotent() {
        let mut reg = OccupancyRegistry::new();
        let a = reg.acquire(10, 1).unwrap();
        let b = reg.acquire(10, 1).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn release_by_holder() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire(10, 1).unwrap();
        reg.release(10, 1).unwrap();
        assert!(!reg.is_hard_occupied(10));
    }

    #[test]
    fn release_non_holder_rejected() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire(10, 1).unwrap();
        let err = reg.release(10, 2).unwrap_err();
        assert_eq!(err, AttachError::NotHolder { holder: 1 });
        assert!(reg.is_hard_occupied(10));
    }

    #[test]
    fn release_not_attached() {
        let mut reg = OccupancyRegistry::new();
        assert_eq!(reg.release(10, 1).unwrap_err(), AttachError::NotAttached);
    }

    #[test]
    fn force_detach_frees_and_returns_holder() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire(10, 7).unwrap();
        assert_eq!(reg.force_detach(10), Some(7));
        assert!(!reg.is_hard_occupied(10));
    }

    #[test]
    fn force_detach_idempotent_when_free() {
        let mut reg = OccupancyRegistry::new();
        assert_eq!(reg.force_detach(10), None);
    }

    #[test]
    fn release_all_for_client() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire(10, 1).unwrap();
        reg.acquire(11, 1).unwrap();
        reg.acquire(12, 2).unwrap();
        let mut released = reg.release_all_for_client(1);
        released.sort_unstable();
        assert_eq!(released, vec![10, 11]);
        assert!(!reg.is_hard_occupied(10));
        assert!(!reg.is_hard_occupied(11));
        assert!(reg.is_hard_occupied(12));
    }

    #[test]
    fn granted_seq_monotonic() {
        let mut reg = OccupancyRegistry::new();
        let a = reg.acquire(10, 1).unwrap();
        let b = reg.acquire(11, 2).unwrap();
        assert!(b.granted_seq > a.granted_seq);
    }

    #[test]
    fn readonly_view_expires_on_departure_and_reconnect() {
        let mut reg = OccupancyRegistry::new();
        let grant = reg
            .acquire_workspace(100, &[10], &[10, 12], 1)
            .unwrap()
            .granted_seq;
        for id in [10, 12] {
            reg.set_readonly_view(id, grant, true);
            assert!(reg.shows_readonly(id));
            assert!(reg.is_hard_occupied(id));
        }
        reg.remove_departed_members(100, &[10].into());
        assert!(reg.add_workspace_member(100, 12, false));
        assert!(!reg.shows_readonly(12));
        assert!(reg.shows_readonly(10));
        reg.release_all_for_client(1);
        assert!(reg.readonly_views.is_empty());
        reg.acquire_workspace(100, &[10], &[10, 12], 1).unwrap();
        reg.set_readonly_view(10, grant, true);
        assert!(!reg.shows_readonly(10));
    }

    /// 준비 전 점유는 점유로는 세지만 서버가 먼저 보내는 통지의 수신자는 아니다.
    #[test]
    fn a_holder_is_notified_only_once_its_attachment_is_ready() {
        let mut reg = OccupancyRegistry::new();
        let grant = reg
            .acquire_workspace(100, &[10], &[10], 1)
            .unwrap()
            .granted_seq;
        reg.acquire_workspace(200, &[20], &[20], 2).unwrap();
        reg.acquire_workspace(300, &[30], &[30], 2).unwrap();
        assert_eq!(reg.ready_workspace_holders(), [1, 2]);
        reg.set_attachment_ready(1, grant, false);
        assert_eq!(reg.workspace_holder(100), Some(1));
        assert_eq!(reg.ready_workspace_holder(100), None);
        assert_eq!(reg.ready_workspace_holders(), [2]);
        reg.set_attachment_ready(1, grant, true);
        assert_eq!(reg.ready_workspace_holder(100), Some(1));
        assert_eq!(reg.ready_workspace_holders(), [1, 2]);
    }

    #[test]
    fn acquire_workspace_locks_terminals_and_members() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_workspace(100, &[10, 11], &[10, 11, 12], 1)
            .unwrap();
        assert!(reg.is_hard_occupied(10));
        assert!(reg.is_hard_occupied(11));
        assert!(reg.is_hard_occupied(12));
        assert!(reg.is_content_hidden(10));
        assert!(reg.is_content_hidden(12));
        assert_eq!(reg.workspace_holder(100), Some(1));
        assert_eq!(reg.workspace_of_surface(12), Some(100));
        assert_eq!(reg.workspace_holder_of(12), Some(1));
        assert!(reg.client_holds_workspace(1));
    }

    #[test]
    fn acquire_workspace_already_attached_rejected() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_workspace(100, &[10], &[10], 1).unwrap();
        let err = reg.acquire_workspace(100, &[10], &[10], 2).unwrap_err();
        assert_eq!(err, AttachError::AlreadyAttached { holder: 1 });
    }

    #[test]
    fn shared_layout_never_releases_input_or_survives_reconnect() {
        let mut r = OccupancyRegistry::new();
        let first = r.acquire_workspace(7, &[1], &[1, 2], 41).unwrap();
        assert!(r.blocks_structure(7));
        assert!(r.set_shared_structure(7, first.granted_seq, true));
        for id in [1, 2] {
            assert!(!r.blocks_surface_structure(id));
            assert!(r.is_hard_occupied(id));
            assert!(r.acquire(id, 42).is_err());
        }
        assert!(r.add_workspace_member(7, 3, false));
        assert!(!r.blocks_surface_structure(3));
        r.release_all_for_client(41);
        let second = r.acquire_workspace(7, &[1], &[1, 2], 41).unwrap();
        assert!(!r.set_shared_structure(7, first.granted_seq, true));
        assert!(r.blocks_surface_structure(1));
        assert!(r.set_shared_structure(7, second.granted_seq, true));
        r.force_detach_workspace(7);
        assert!(!r.blocks_structure(7));
    }

    #[test]
    fn acquire_workspace_idempotent_same_client() {
        let mut reg = OccupancyRegistry::new();
        let a = reg.acquire_workspace(100, &[10], &[10], 1).unwrap();
        let b = reg.acquire_workspace(100, &[10], &[10], 1).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn acquire_workspace_partial_conflict_rejected() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire(11, 2).unwrap();
        let err = reg
            .acquire_workspace(100, &[10, 11], &[10, 11], 1)
            .unwrap_err();
        assert_eq!(err, AttachError::AlreadyAttached { holder: 2 });
        assert!(!reg.workspace_locks.contains_key(&100));
        assert!(!reg.is_hard_occupied(10));
    }

    #[test]
    fn force_detach_workspace_clears_members() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_workspace(100, &[10, 11], &[10, 11, 12], 7)
            .unwrap();
        assert_eq!(reg.force_detach_workspace(100), Some(7));
        assert!(!reg.is_hard_occupied(10));
        assert!(!reg.is_hard_occupied(11));
        assert!(!reg.is_content_hidden(12));
        assert_eq!(reg.workspace_holder(100), None);
        assert!(reg.workspaces_snapshot().is_empty());
    }

    #[test]
    fn force_detach_workspace_idempotent_when_free() {
        let mut reg = OccupancyRegistry::new();
        assert_eq!(reg.force_detach_workspace(100), None);
    }

    #[test]
    fn release_all_for_client_clears_workspace_and_surface() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_workspace(100, &[10, 11], &[10, 11, 12], 1)
            .unwrap();
        reg.acquire(20, 1).unwrap();
        reg.acquire_workspace(200, &[30], &[30], 2).unwrap();
        let mut released = reg.release_all_for_client(1);
        released.sort_unstable();
        assert_eq!(released, vec![10, 11, 12, 20]);
        assert!(!reg.is_content_hidden(10));
        assert!(!reg.is_content_hidden(12));
        assert!(!reg.is_hard_occupied(20));
        assert_eq!(reg.workspace_holder(200), Some(2));
        assert!(reg.is_hard_occupied(30));
    }

    #[test]
    fn a_dead_holder_does_not_block_a_workspace_reattach_in_the_same_batch() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_workspace(100, &[10, 11], &[10, 11, 12], 1)
            .unwrap();

        reg.mark_clients_disconnected(&[1]);

        let lock = reg
            .acquire_workspace(100, &[10, 11], &[10, 11, 12], 2)
            .expect("끊긴 holder 는 재attach 를 막지 못한다");
        assert_eq!(lock.holder, 2);
        assert_eq!(
            reg.holder(10),
            Some(2),
            "surface 10 의 holder 도 넘어와야 한다"
        );
        assert_eq!(
            reg.holder(11),
            Some(2),
            "surface 11 의 holder 도 넘어와야 한다"
        );
        assert_eq!(reg.workspace_holder_of(12), Some(2));
    }

    #[test]
    fn a_dead_holder_does_not_block_a_surface_reattach_in_the_same_batch() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire(10, 1).unwrap();
        reg.mark_clients_disconnected(&[1]);
        assert_eq!(
            reg.acquire(10, 2)
                .expect("끊긴 holder 는 막지 못한다")
                .holder,
            2
        );
    }

    #[test]
    fn a_live_holder_still_blocks_a_reattach() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_workspace(100, &[10], &[10], 1).unwrap();
        reg.acquire(20, 3).unwrap();
        reg.mark_clients_disconnected(&[9]);
        assert_eq!(
            reg.acquire_workspace(100, &[10], &[10], 2).unwrap_err(),
            AttachError::AlreadyAttached { holder: 1 }
        );
        assert_eq!(
            reg.acquire(20, 4).unwrap_err(),
            AttachError::AlreadyAttached { holder: 3 }
        );
    }

    #[test]
    fn the_batch_end_cleanup_does_not_evict_the_new_holder() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire_workspace(100, &[10], &[10, 12], 1).unwrap();
        reg.mark_clients_disconnected(&[1]);
        reg.acquire_workspace(100, &[10], &[10, 12], 2).unwrap();

        reg.release_all_for_client(1);

        assert_eq!(reg.holder(10), Some(2), "새 holder 가 살아 있어야 한다");
        assert_eq!(reg.workspace_holder_of(12), Some(2));
    }

    #[test]
    fn the_dead_mark_does_not_outlive_its_batch() {
        let mut reg = OccupancyRegistry::new();
        reg.acquire(10, 1).unwrap();
        reg.mark_clients_disconnected(&[1]);
        reg.release_all_for_client(1);

        reg.acquire(10, 1).unwrap();
        assert_eq!(
            reg.acquire(10, 2).unwrap_err(),
            AttachError::AlreadyAttached { holder: 1 },
            "표시가 남아 있으면 살아 있는 holder 가 죽은 것으로 취급된다"
        );
    }
}
