//! 이 로그인이 Hub의 답에서 본 계정의 마지막 상태.
//!
//! 요청의 답은 모두 [`Work`](crate::work::Work) 한 곳에서 여기에 견준다. 답에 담긴 키 상태나 칸의 세대가 알던 것과 다르면
//! 번호가 오르고, 그 앞의 번호로 만든 [`Snapshot`](crate::Snapshot)으로는 어떤 쓰기도 나가지 않는다. 뒤의 답이 처음 상태로
//! 돌아와도 번호는 내려가지 않는다. 되돌림을 판정한 것이 아니므로 기기의 기록은 올리지 않는다.
//!
//! 자기 쓰기가 바꾼 칸은 번호를 올리지 않고 세대만 바꾼다. 그래서 같은 [`Snapshot`](crate::Snapshot)으로 다른 칸을 이어서
//! 비울 수 있고, 바꾼 그 칸에는 다시 쓸 수 없다.

use serde_json::Value;
use tasty_account_hub::{
    ClearOutcome, KeyStateOutcome, SaveOutcome, SettingsOverview, SlotContent, SlotId,
};

use crate::standing::at;

/// 쓰기 하나가 바꾸는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    Slot(SlotId),
    /// 키 상태와 세 칸.
    Account,
}

/// 앞의 상태로 만든 쓰기라 보내지 않았다. 무엇이 달라졌는지는 부른 쪽이 새로 읽어 비교한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Outdated;

/// 쓰기의 바탕이 된 상태. 그것을 읽었을 때의 번호와 칸의 세대다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Basis {
    version: u64,
    generations: [u64; 3],
}

/// 앱이 보낸 쓰기 가운데 답을 읽을 때 자기 것으로 볼 것.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Own {
    /// 이 답을 준 쓰기가 바꾸는 칸.
    pub slot: Option<SlotId>,
    /// 비우기를 보낸 칸과 그것이 만들 세대. 결과를 모를 때 읽은 목록에서 알아본다.
    pub clearing: Option<(SlotId, u64)>,
}

#[derive(Debug, Default)]
pub(crate) struct Shown {
    state: Option<State>,
    /// 자기 쓰기가 아닌 변경을 볼 때마다 오른다.
    version: u64,
}

struct State {
    key_value: Option<Value>,
    key_epoch: u64,
    slots: [Slot; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    generation: u64,
    empty: bool,
}

/// 키 상태는 뺀다.
impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State")
            .field("key_epoch", &self.key_epoch)
            .field("slots", &self.slots)
            .finish_non_exhaustive()
    }
}

impl Shown {
    /// `basis`를 읽은 뒤 남의 변경을 본 적이 없는지.
    pub(crate) fn is_at(&self, basis: &Basis) -> bool {
        basis.version == self.version
    }

    /// 방금 읽은 상태를 바탕으로 삼는다.
    pub(crate) fn basis(&self) -> Basis {
        let slots = self.state.as_ref().map(|state| state.slots);
        Basis {
            version: self.version,
            generations: slots.map_or([0; 3], |slots| slots.map(|slot| slot.generation)),
        }
    }

    /// `basis`로 만든 쓰기를 보내면 안 되는지.
    pub(crate) fn is_outdated(&self, basis: &Basis, scope: Scope) -> bool {
        let differs = |slot: SlotId| {
            let known = self.state.as_ref().map(|state| state.slots[at(slot)]);
            known.is_some_and(|known| known.generation != basis.generations[at(slot)])
        };
        let changed = match scope {
            Scope::Slot(slot) => differs(slot),
            Scope::Account => SlotId::ALL.into_iter().any(differs),
        };
        changed || !self.is_at(basis)
    }

    fn see_overview(&mut self, overview: &SettingsOverview, own: Own) {
        let key_epoch = overview.key_epoch();
        let slots = overview.slots.each_ref().map(|summary| Slot {
            generation: summary.generation,
            empty: summary.empty,
        });
        let Some(state) = &mut self.state else {
            self.state = Some(State {
                key_value: overview.key_state.clone(),
                key_epoch,
                slots,
            });
            return;
        };
        let keys_changed = state.key_value != overview.key_state;
        if keys_changed {
            state.key_value.clone_from(&overview.key_state);
            state.key_epoch = key_epoch;
        }
        let changed = SlotId::ALL.into_iter().any(|slot| {
            let (known, now) = (state.slots[at(slot)], slots[at(slot)]);
            let cleared = now.empty && own.clearing == Some((slot, now.generation));
            known.generation != now.generation && !cleared
        });
        state.slots = slots;
        self.raise(changed || keys_changed);
    }

    /// 칸 하나만 온 답에는 키 상태가 없고 키 세대만 있다.
    fn see_slot(&mut self, content: &SlotContent) {
        let Some(state) = &mut self.state else {
            return;
        };
        let known = &mut state.slots[at(content.slot)];
        let changed = known.generation != content.generation;
        *known = Slot {
            generation: content.generation,
            empty: content.payload.is_none(),
        };
        let keys_changed = state.key_epoch != content.key_epoch;
        state.key_epoch = content.key_epoch;
        self.raise(changed || keys_changed);
    }

    /// 자기 쓰기가 칸을 바꿨다.
    fn wrote(&mut self, slot: Option<SlotId>, generation: u64, empty: bool) {
        if let (Some(state), Some(slot)) = (&mut self.state, slot) {
            state.slots[at(slot)] = Slot { generation, empty };
        }
    }

    /// 자기 쓰기가 키 상태를 바꿨고 그 뒤의 상태를 받지 못했다. 다음에 읽는 것이 새 상태다.
    fn replaced(&mut self) {
        self.state = None;
        self.raise(true);
    }

    fn raise(&mut self, changed: bool) {
        if changed {
            self.version += 1;
        }
    }
}

/// 답에 담긴 Hub의 상태를 [`Shown`]에 견준다. 요청의 답이 되는 형은 모두 이것이 있어야 한다.
pub(crate) trait Shows {
    fn show(&self, shown: &mut Shown, own: Own);
}

impl Shows for SettingsOverview {
    fn show(&self, shown: &mut Shown, own: Own) {
        shown.see_overview(self, own);
    }
}

impl Shows for SlotContent {
    fn show(&self, shown: &mut Shown, _own: Own) {
        shown.see_slot(self);
    }
}

impl Shows for SaveOutcome {
    fn show(&self, shown: &mut Shown, own: Own) {
        match self {
            Self::Saved {
                generation,
                observed,
            } => {
                shown.wrote(own.slot, *generation, false);
                if let Some(content) = observed {
                    shown.see_slot(content);
                }
            }
            Self::SlotChanged { current } => shown.see_slot(current),
            Self::KeyStateChanged { current } => shown.see_overview(current, own),
        }
    }
}

impl Shows for ClearOutcome {
    fn show(&self, shown: &mut Shown, own: Own) {
        match self {
            Self::Cleared {
                generation,
                observed,
            } => {
                shown.wrote(own.slot, *generation, true);
                if let Some(overview) = observed {
                    shown.see_overview(overview, own);
                }
            }
            Self::Changed { current, .. } => shown.see_overview(current, own),
        }
    }
}

impl Shows for KeyStateOutcome {
    fn show(&self, shown: &mut Shown, own: Own) {
        match self {
            Self::Committed { observed: None, .. } => shown.replaced(),
            Self::Committed {
                observed: Some(current),
                ..
            }
            | Self::Superseded { current, .. } => shown.see_overview(current, own),
        }
    }
}
