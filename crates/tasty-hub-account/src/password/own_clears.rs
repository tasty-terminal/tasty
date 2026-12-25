//! 이 컴퓨터가 비운 손상된 칸을 다른 곳의 변경과 가린다.

use tasty_account_hub::SlotId;

use super::cleaning::was_cleared;
use crate::snapshot::Snapshot;

/// 이 컴퓨터가 비웠거나 비웠을 수 있는 칸과 그때의 세대. 여러 번 비웠으면 더해 둔다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnClears {
    sent: Vec<(SlotId, u64)>,
    done: bool,
}

impl OwnClears {
    pub(super) fn sent(&mut self, snapshot: &Snapshot, slot: SlotId) {
        self.sent.push((slot, snapshot.content(slot).generation));
    }

    pub(super) fn note_done(&mut self) {
        self.done = true;
    }

    /// 뒤이은 비우기를 더한다.
    pub fn add(&mut self, later: Self) {
        self.sent.extend(later.sent);
        self.done |= later.done;
    }

    /// 비운 것이 확실한 칸이 있는지.
    pub fn any_done(&self) -> bool {
        self.done
    }

    /// `before`에서 `now`까지 달라진 것이 이 비우기뿐인지. 달라진 칸마다 그 세대를 비운 것이어야 하고, 계정 리비전도 그만큼만
    /// 올라야 한다. 달라진 것이 없으면 거짓이다.
    pub fn explain(&self, before: &Snapshot, now: &Snapshot) -> bool {
        let epoch = |snapshot: &Snapshot| snapshot.keys_now().key_epoch;
        if before.account_id() != now.account_id()
            || now.block().is_some()
            || epoch(before) != epoch(now)
        {
            return false;
        }
        let mut cleared = 0;
        for slot in SlotId::ALL {
            let generation = before.content(slot).generation;
            if now.content(slot).generation == generation {
                continue;
            }
            if !self.sent.contains(&(slot, generation)) || !was_cleared(before, now, slot) {
                return false;
            }
            cleared += 1;
        }
        cleared > 0 && now.revision().checked_sub(cleared) == Some(before.revision())
    }
}
