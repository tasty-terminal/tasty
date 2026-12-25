//! 로그인이 만료돼도 남기는 것. 아직 보지 않은 변경, 되었는지 모르는 변경, 저장 칸이나 암호를 바꾸다 만난 충돌 가운데 보지 않은
//! 것, 저장 칸에서 한 일의 결과, 새 복구 키다.
//!
//! 같은 계정으로 다시 로그인해 목록을 읽으면 이어지고, 로그아웃하거나 다른 계정으로 로그인하면 버린다.

use std::collections::BTreeMap;

use tasty_account_hub::{SlotId, Uuid};
use tasty_hub_account::{Login, SlotChange, Snapshot, SnapshotMark};

use super::attempts::Attempts;
use super::{HubAccount, save_end};

#[derive(Default)]
pub(super) struct Held {
    /// 마지막으로 로그인한 계정. 로그아웃하면 없다.
    account: Option<Uuid>,
    /// 이 컴퓨터가 바꿨거나 바꿨을 수 있는 칸과, 그때까지 보인 마지막 목록의 번호. 그 뒤의 목록에서 그 칸을 보면 지운다.
    unseen: BTreeMap<u8, u64>,
    /// 답을 잃어 되었는지 모르고, 아직 될 수도 있는 변경. 칸을 보는 것만으로는 지우지 않는다.
    unknown: Vec<Unknown>,
    /// 말이 남은 암호 변경.
    pub(super) attempts: Attempts,
    /// 마지막으로 보인 목록의 번호.
    list: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Change {
    Save,
    Clear,
}

struct Unknown {
    change: Change,
    slot: SlotId,
    /// 보낼 때의 바탕. 칸이 여기서 달라졌으면 더는 될 수 없다.
    sent: SnapshotMark,
}

/// 새로 읽은 목록으로 알게 된, 모르던 변경의 결말.
pub(super) struct Learned {
    /// 비우기가 뒤늦게 적용된 칸.
    pub(super) cleared: Vec<SlotId>,
    /// 되었는지 끝내 알 수 없거나 아직 모르는 저장이나 비우기가 있었다.
    pub(super) unsure: bool,
}

impl Held {
    /// 마지막으로 로그인한 계정인지. 로그아웃했으면 아니다.
    pub(super) fn is_of(&self, account: Uuid) -> bool {
        self.account == Some(account)
    }

    pub(super) fn list_shown(&mut self, number: u64) {
        self.list = number;
    }

    /// 칸을 바꿨다. 같은 바탕에서 먼저 보낸 것은 더는 될 수 없다.
    pub(super) fn changed(&mut self, slot: SlotId) {
        self.unseen.insert(slot.get(), self.list);
        self.unknown.retain(|unknown| unknown.slot != slot);
    }

    /// 세 칸이 모두 바뀌었을 수 있다.
    pub(super) fn all_not_seen(&mut self) {
        for slot in SlotId::ALL {
            self.unseen.insert(slot.get(), self.list);
        }
    }

    /// `sent`를 바탕으로 칸을 바꾸려 했는데 되었는지 모른다.
    pub(super) fn not_known(&mut self, change: Change, slot: SlotId, sent: SnapshotMark) {
        self.unseen.insert(slot.get(), self.list);
        self.unknown.push(Unknown { change, slot, sent });
    }

    /// 이 칸을 바꾸려 한 일이 되었는지 아직 모른다. 암호 변경은 세 칸을 모두 바꾼다.
    pub(super) fn is_unknown(&self, slot: SlotId) -> bool {
        self.attempts.has_pending() || self.unknown.iter().any(|unknown| unknown.slot == slot)
    }

    pub(super) fn unknown_in(&self, slot: SlotId) -> save_end::Unknown {
        let save = |unknown: &Unknown| unknown.slot == slot && unknown.change == Change::Save;
        if self.unknown.iter().any(save) {
            save_end::Unknown::Save
        } else if self.is_unknown(slot) {
            save_end::Unknown::Other
        } else {
            save_end::Unknown::None
        }
    }

    pub(super) fn has_unknown(&self) -> bool {
        self.has_unknown_slots() || self.attempts.has_pending()
    }

    /// 되었는지 모르는 저장이나 비우기가 있다.
    pub(super) fn has_unknown_slots(&self) -> bool {
        !self.unknown.is_empty()
    }

    /// 모르던 저장과 비우기를 새로 읽은 목록과 견준다. 더는 될 수 없는 것은 지운다.
    pub(super) fn learn(&mut self, now: &Snapshot) -> Learned {
        let applied = |unknown: &Unknown| {
            unknown.change == Change::Clear && unknown.sent.is_cleared_in(now, unknown.slot)
        };
        let mut cleared: Vec<SlotId> = Vec::new();
        for unknown in self.unknown.iter().filter(|unknown| applied(unknown)) {
            if !cleared.contains(&unknown.slot) {
                cleared.push(unknown.slot);
            }
        }
        self.unknown
            .retain(|unknown| !cleared.contains(&unknown.slot));
        let unsure = self.has_unknown_slots();
        self.unknown.retain(|unknown| {
            let change = unknown.sent.change_to(now, unknown.slot);
            matches!(change, Some(SlotChange::Same | SlotChange::Blocked))
        });
        Learned { cleared, unsure }
    }

    /// 사용자가 `list`번 목록에서 이 칸의 지금 내용을 보았다.
    pub(super) fn row_seen(&mut self, list: u64, n: u8) {
        if self.unseen.get(&n).is_some_and(|last| list > *last) {
            self.unseen.remove(&n);
        }
    }

    pub(super) fn has_unseen(&self) -> bool {
        !self.unseen.is_empty()
    }
}

impl HubAccount {
    pub(super) fn use_login(&mut self, login: Login) {
        let account = login.account();
        if self.held.account != Some(account) {
            self.drop_held();
            self.held.account = Some(account);
        }
        self.login = Some(login);
    }

    pub(super) fn drop_held(&mut self) {
        self.held.account = None;
        self.held.unseen.clear();
        self.held.unknown.clear();
        self.held.attempts.clear();
        self.drop_keys();
        self.unsent.clear();
        self.forget_later_saves();
        self.state.conflict = None;
        self.state.returning = false;
        self.leave_results();
    }
}
