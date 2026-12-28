//! 양보를 밝힌 workspace 점유를 다른 client가 이어받는 규칙. 양보 의사는 그 연결의 grant에 묶는다.
//! 단일 surface 점유는 대상이 아니다.
use super::*;
use std::collections::BTreeMap;

const WORDS: usize = 16;
const CHUNK_BITS: u32 = WORDS as u32 * u64::BITS;

/// 연결 번호의 비트 집합. 넣은 번호만 참이다. 번호는 서버 실행마다 1부터 차례로 발급하므로 구간별로 모이고, 넣은
/// 번호가 없는 구간은 할당하지 않는다. 할당한 구간은 번호당 1비트를 쓴다.
#[derive(Default)]
struct ClientSet {
    chunks: BTreeMap<u32, Box<[u64; WORDS]>>,
}

impl ClientSet {
    /// 구간 번호, 구간 안의 칸, 칸 안의 비트.
    fn locate(client: AttachClientId) -> (u32, usize, u64) {
        let bit = client % CHUNK_BITS;
        (
            client / CHUNK_BITS,
            (bit / u64::BITS) as usize,
            1 << (bit % u64::BITS),
        )
    }

    fn insert(&mut self, client: AttachClientId) {
        let (chunk, word, mask) = Self::locate(client);
        self.chunks.entry(chunk).or_default()[word] |= mask;
    }

    fn contains(&self, client: AttachClientId) -> bool {
        let (chunk, word, mask) = Self::locate(client);
        self.chunks
            .get(&chunk)
            .is_some_and(|words| words[word] & mask != 0)
    }
}

#[derive(Default)]
pub(super) struct Yields {
    /// 양보를 밝힌 점유의 grant 순번.
    grants: HashMap<WorkspaceId, u64>,
    /// 자리를 넘기고 끊긴 연결과, 그 연결을 이으려다 거절된 연결. 통지나 거절을 받지 못한 client가 장애로
    /// 알고 다시 붙는 요청을 가려낸다. 잊으면 그 client가 새 점유자를 도로 끊으므로 서버가 끝날 때까지 지우지
    /// 않는다.
    clients: ClientSet,
}

impl Yields {
    pub(super) fn forget(&mut self, workspace: WorkspaceId) {
        self.grants.remove(&workspace);
    }

    fn remember(&mut self, client: AttachClientId) {
        self.clients.insert(client);
    }

    fn contains(&self, client: AttachClientId) -> bool {
        self.clients.contains(client)
    }
}

/// 자리를 넘기고 끊긴 점유자. 호출자가 통지한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct YieldedHolder {
    pub holder: AttachClientId,
    /// 그 연결이 첫 Control을 받았는지([`AttachLock::ready`]).
    pub ready: bool,
}

impl OccupancyRegistry {
    /// 지금 grant의 점유자가 양보하는지 적는다. 다른 grant의 순번이면 바꾸지 않는다.
    pub fn set_workspace_yield(&mut self, workspace: WorkspaceId, sequence: u64, yields: bool) {
        if self
            .workspace_locks
            .get(&workspace)
            .is_none_or(|lock| lock.granted_seq != sequence)
        {
            return;
        }
        if yields {
            self.yields.grants.insert(workspace, sequence);
        } else {
            self.yields.forget(workspace);
        }
    }

    /// 살아 있는 점유자가 다른 client의 attach에 자리를 내준다고 밝혔는지.
    pub fn workspace_yields(&self, workspace: WorkspaceId) -> bool {
        self.workspace_locks.get(&workspace).is_some_and(|lock| {
            !self.is_dead(lock.holder)
                && self.yields.grants.get(&workspace) == Some(&lock.granted_seq)
        })
    }

    /// 양보로 끊긴 연결을 스스로 이으려다 거절된 연결도 양보로 끊긴 것으로 기억한다. 그 거절까지 받지 못한
    /// client는 이 번호를 직전 연결로 밝히고 다시 온다.
    pub fn remember_refused_resume(&mut self, client: AttachClientId) {
        self.yields.remember(client);
    }

    /// 이 연결이 다른 client에게 자리를 넘기고 끊겼거나, 그런 연결을 이으려다 거절됐는지. 기록한
    /// 번호만 참이다.
    pub fn was_yielded(&self, client: AttachClientId) -> bool {
        self.yields.contains(client)
    }

    /// [`Self::acquire_workspace`]와 같되, 살아 있는 점유자가 양보를 밝혔으면 그 점유를 풀고 이어받는다.
    /// `own_previous`는 요청자의 직전 연결이다. 그 연결이 아직 점유자면 정리가 늦은 것이라 넘기지 않고 거절한다.
    /// 멤버에 이 workspace 점유가 아닌 다른 점유가 있으면 옛 점유를 풀기 전에 거절한다.
    pub fn take_over_workspace(
        &mut self,
        workspace: WorkspaceId,
        terminals: &[SurfaceId],
        members: &[SurfaceId],
        client: AttachClientId,
        own_previous: Option<AttachClientId>,
    ) -> Result<(AttachLock, Option<YieldedHolder>), AttachError> {
        let yielding = self
            .workspace_locks
            .get(&workspace)
            .copied()
            .filter(|lock| lock.holder != client && own_previous != Some(lock.holder))
            .filter(|_| self.workspace_yields(workspace));
        if let Some(old) = yielding {
            for &surface in members.iter().chain(terminals) {
                if self.workspace_of_surface(surface) != Some(workspace)
                    && let Some(lock) = self.effective_lock(surface)
                    && lock.holder != client
                    && !self.is_dead(lock.holder)
                {
                    return Err(AttachError::AlreadyAttached {
                        holder: lock.holder,
                    });
                }
            }
            self.force_detach_workspace(workspace);
            self.yields.remember(old.holder);
        }
        let lock = self.acquire_workspace(workspace, terminals, members, client)?;
        Ok((
            lock,
            yielding.map(|old| YieldedHolder {
                holder: old.holder,
                ready: old.ready,
            }),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WS: WorkspaceId = 100;

    fn held(yields: bool) -> (OccupancyRegistry, AttachLock) {
        let mut reg = OccupancyRegistry::new();
        let lock = reg.acquire_workspace(WS, &[10], &[10, 12], 1).unwrap();
        reg.set_workspace_yield(WS, lock.granted_seq, yields);
        (reg, lock)
    }

    fn take(
        reg: &mut OccupancyRegistry,
        client: AttachClientId,
        own_previous: Option<AttachClientId>,
    ) -> Result<(AttachLock, Option<YieldedHolder>), AttachError> {
        reg.take_over_workspace(WS, &[10], &[10, 12], client, own_previous)
    }

    #[test]
    fn only_a_yielding_holder_is_taken_over() {
        let (mut reg, _) = held(false);
        assert_eq!(
            take(&mut reg, 2, None),
            Err(AttachError::AlreadyAttached { holder: 1 })
        );
        assert_eq!(reg.workspace_holder(WS), Some(1));
        assert!(!reg.was_yielded(1));

        let (mut reg, old) = held(true);
        assert!(reg.workspace_yields(WS));
        let (lock, previous) = take(&mut reg, 2, None).unwrap();
        assert_eq!(
            previous,
            Some(YieldedHolder {
                holder: 1,
                ready: true
            })
        );
        assert!(lock.granted_seq > old.granted_seq);
        assert_eq!(reg.workspace_holder(WS), Some(2));
        assert_eq!(reg.holder(10), Some(2));
        assert!(reg.was_yielded(1));
        // 새 점유자는 스스로 밝히기 전까지 양보하지 않는다.
        assert!(!reg.workspace_yields(WS));
        assert_eq!(
            take(&mut reg, 3, None),
            Err(AttachError::AlreadyAttached { holder: 2 })
        );
    }

    #[test]
    fn a_free_or_dead_occupancy_is_acquired_without_a_yielded_holder() {
        let mut reg = OccupancyRegistry::new();
        assert_eq!(take(&mut reg, 1, None).unwrap().1, None);
        let (mut reg, _) = held(true);
        reg.mark_clients_disconnected(&[1]);
        assert!(!reg.workspace_yields(WS));
        assert_eq!(take(&mut reg, 2, None).unwrap().1, None);
        assert!(!reg.was_yielded(1), "a lost holder did not yield");
    }

    #[test]
    fn the_requesters_own_previous_link_is_not_taken_over() {
        let (mut reg, _) = held(true);
        assert_eq!(
            take(&mut reg, 2, Some(1)),
            Err(AttachError::AlreadyAttached { holder: 1 })
        );
        assert_eq!(reg.workspace_holder(WS), Some(1));
        assert!(!reg.was_yielded(1));
    }

    #[test]
    fn a_third_holder_on_a_member_keeps_the_old_occupancy() {
        let (mut reg, _) = held(true);
        reg.acquire(13, 7).unwrap();
        assert_eq!(
            reg.take_over_workspace(WS, &[10, 13], &[10, 12, 13], 2, None),
            Err(AttachError::AlreadyAttached { holder: 7 })
        );
        assert_eq!(reg.workspace_holder(WS), Some(1));
        assert!(reg.workspace_yields(WS));
        assert!(!reg.was_yielded(1));
        assert_eq!(reg.holder(13), Some(7));
    }

    #[test]
    fn the_old_link_cannot_touch_the_new_occupancy() {
        let (mut reg, old) = held(true);
        let (new, _) = take(&mut reg, 2, None).unwrap();
        assert!(!reg.set_shared_structure(WS, old.granted_seq, true));
        reg.set_readonly_view(10, old.granted_seq, true);
        reg.set_workspace_yield(WS, old.granted_seq, true);
        reg.set_attachment_ready(1, old.granted_seq, false);
        assert!(reg.release_all_for_client(1).is_empty());
        assert!(!reg.shows_readonly(10));
        assert!(!reg.workspace_yields(WS));
        assert!(reg.blocks_structure(WS));
        assert_eq!(reg.workspaces_snapshot(), [(WS, new)]);
        assert_eq!(reg.surface_lock(10), Some(new));
    }

    #[test]
    fn a_holder_that_is_not_ready_yet_is_taken_over() {
        let (mut reg, lock) = held(true);
        reg.set_attachment_ready(1, lock.granted_seq, false);
        let (_, previous) = take(&mut reg, 2, None).unwrap();
        assert_eq!(
            previous,
            Some(YieldedHolder {
                holder: 1,
                ready: false
            })
        );
    }

    #[test]
    fn a_declaration_does_not_outlive_its_grant() {
        for release in [
            |reg: &mut OccupancyRegistry| {
                reg.release_all_for_client(1);
            },
            |reg: &mut OccupancyRegistry| {
                reg.force_detach_workspace(WS);
            },
        ] {
            let (mut reg, _) = held(true);
            release(&mut reg);
            assert!(!reg.was_yielded(1), "a plain release is not a yield");
            reg.acquire_workspace(WS, &[10], &[10, 12], 1).unwrap();
            assert!(!reg.workspace_yields(WS));
        }
    }

    #[test]
    fn a_single_surface_holder_is_never_taken_over() {
        let mut reg = OccupancyRegistry::new();
        let lock = reg.acquire(10, 1).unwrap();
        reg.set_workspace_yield(WS, lock.granted_seq, true);
        assert_eq!(
            take(&mut reg, 2, None),
            Err(AttachError::AlreadyAttached { holder: 1 })
        );
        assert_eq!(reg.holder(10), Some(1));
    }

    #[test]
    fn a_refused_resume_counts_as_yielded_and_leaves_the_holder_alone() {
        let (mut reg, _) = held(true);
        let (lock, _) = take(&mut reg, 2, None).unwrap();
        assert!(!reg.was_yielded(3));
        reg.remember_refused_resume(3);
        assert!(reg.was_yielded(1));
        assert!(reg.was_yielded(3));
        assert!(!reg.was_yielded(2));
        assert_eq!(reg.workspaces_snapshot(), [(WS, lock)]);
    }

    #[test]
    fn only_the_recorded_links_are_yielded_however_many_there_are() {
        let mut yields = Yields::default();
        // 짝수 번호만 양보로 끊긴다.
        let last = 2 * (65_536 + 300);
        for (count, client) in (2..=last).step_by(2).enumerate() {
            assert!(!yields.contains(client), "{client}");
            yields.remember(client);
            // 256건과 65,536건의 앞뒤에서도 처음 기록과 그 옆 번호의 답이 그대로다.
            if [255, 256, 257, 65_535, 65_536, 65_537].contains(&(count + 1)) {
                assert!(yields.contains(2) && yields.contains(client));
                assert!(!yields.contains(1) && !yields.contains(client - 1));
            }
        }
        for client in 0..=last + 2 {
            let recorded = client != 0 && client <= last && client % 2 == 0;
            assert_eq!(yields.contains(client), recorded, "{client}");
        }
    }

    #[test]
    fn the_yielded_links_only_allocate_the_ranges_they_fall_in() {
        let mut clients = ClientSet::default();
        assert!(!clients.contains(1));
        assert!(clients.chunks.is_empty(), "a lookup allocates nothing");
        let recorded = [1, CHUNK_BITS - 1, CHUNK_BITS, 1 << 30, u32::MAX];
        for client in recorded {
            clients.insert(client);
            clients.insert(client);
        }
        assert_eq!(clients.chunks.len(), 4);
        for client in recorded {
            assert!(clients.contains(client), "{client}");
        }
        for client in [0, 2, CHUNK_BITS + 1, (1 << 30) + 1, u32::MAX - 1] {
            assert!(!clients.contains(client), "{client}");
        }
        let bits: u32 = clients
            .chunks
            .values()
            .flat_map(|words| words.iter())
            .map(|word| word.count_ones())
            .sum();
        assert_eq!(bits, 5, "a repeated number changes nothing");
    }
}
