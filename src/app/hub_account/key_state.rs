//! 공유 암호의 작업에서 설정 창이 보는 상태와 창이 누른 것. 암호와 복구 키는 `Debug`에 나오지 않는다.

use tasty_hub_account::{
    KeyTask, Moved, NewKey, NewPassword, Password, PendingChange, RecoveryKey, Sharing, SlotShape,
    Snapshot, Storage, Tried,
};
use tasty_ui_widgets::{HubHeldKey, HubReason};

use super::state::{Listed, PrivateText};

/// 팝업에서 누른 작업과 그 입력.
#[derive(Debug)]
pub(crate) enum KeyInput {
    /// 이 컴퓨터에서 칸을 연다. 키 상태는 바꾸지 않는다.
    Enter(Password),
    Enable(NewPassword),
    Change {
        current: Password,
        new: NewPassword,
    },
    Renew(Password),
    Disable(Password),
    /// 복구 키로 열고 새 암호를 정한다.
    Recover {
        recovery_key: RecoveryKey,
        new: NewPassword,
    },
    /// 세 칸을 비우고 암호를 끈다. 사용자의 확인을 받은 뒤다.
    StartOver,
}

impl KeyInput {
    pub(super) fn work(&self) -> KeyWork {
        KeyWork::Task(match self {
            Self::Enter(_) => return KeyWork::Enter,
            Self::Enable(_) => KeyTask::Enable,
            Self::Change { .. } => KeyTask::Change,
            Self::Renew(_) => KeyTask::Renew,
            Self::Disable(_) => KeyTask::Disable,
            Self::Recover { .. } => KeyTask::Recover,
            Self::StartOver => KeyTask::StartOver,
        })
    }
}

/// 이 목록을 보고 누른 작업.
#[derive(Debug)]
pub(crate) struct KeyAsk {
    pub(crate) listed: Listed,
    pub(crate) input: KeyInput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyWork {
    Enter,
    Task(KeyTask),
}

/// 팝업을 연 채 새 목록이 왔을 때 그 팝업이 어떻게 되는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyPopupFate {
    /// 할 수 있는 일이 그대로다. 적은 것도 남는다.
    Stays,
    /// 페이지나 다음 팝업이 까닭을 말한다.
    Ends,
    /// 다른 곳에서 암호가 바뀌었다. 페이지에 그 말을 남긴다.
    Moved,
}

impl KeyWork {
    /// `asked`를 보고 연 이 작업의 팝업이 `now`에서 어떻게 되는지. `made_in`은 이 컴퓨터가 앞서 보낸 변경이 적용된 것을 안
    /// 목록의 번호다.
    pub(crate) fn popup_fate(self, asked: &Listed, now: &Listed, made_in: u64) -> KeyPopupFate {
        if self == Self::Task(KeyTask::StartOver) {
            return start_over_fate(self.stands_on(asked, now), asked, now, made_in);
        }
        let Some(sharing) = now.snapshot.sharing() else {
            return KeyPopupFate::Ends;
        };
        let moved = keys_moved(asked, now);
        let can = match self {
            Self::Enter => sharing == Sharing::Locked,
            Self::Task(KeyTask::Enable) => matches!(sharing, Sharing::Unused | Sharing::Plain),
            Self::Task(KeyTask::Change | KeyTask::Renew | KeyTask::Disable) => {
                sharing == Sharing::Encrypted && !moved
            }
            // 복구 키는 키 상태에만 묶이고, 이 컴퓨터에 키가 없어도 된다.
            Self::Task(KeyTask::Recover) => {
                matches!(sharing, Sharing::Encrypted | Sharing::Locked) && !moved
            }
            Self::Task(KeyTask::StartOver) => false,
        };
        let opened = self == Self::Enter && sharing == Sharing::Encrypted;
        // 암호 입력 말고는 모든 칸의 내용이 있어야 한다.
        if can && (self == Self::Enter || !has_older(&now.snapshot)) {
            KeyPopupFate::Stays
        } else if can || !moved || opened || made_in > asked.number {
            KeyPopupFate::Ends
        } else {
            KeyPopupFate::Moved
        }
    }

    /// `asked`를 보고 누른 이 작업을 `now`에서 해도 되는지. 암호 입력은 키 상태에만 묶이고, 나머지는 저장 칸까지 같아야 한다.
    pub(crate) fn stands_on(self, asked: &Listed, now: &Listed) -> bool {
        let (asked, now) = (&asked.snapshot, &now.snapshot);
        match self {
            Self::Enter => {
                now.to_unlock().is_some() && Tried::on(asked).moved_in(now) != Some(Moved::Keys)
            }
            Self::Task(_) => asked.mark() == now.mark(),
        }
    }
}

/// 비운다는 동의는 물은 때의 세 칸에만 묶인다. 칸 하나만 달라져도 닫고, 페이지가 까닭을 말하지 않으면 바뀌었다고 알린다.
fn start_over_fate(same: bool, asked: &Listed, now: &Listed, made_in: u64) -> KeyPopupFate {
    let told_by_page = now.snapshot.sharing().is_none() || has_older(&now.snapshot);
    if same {
        KeyPopupFate::Stays
    } else if told_by_page || made_in > asked.number {
        KeyPopupFate::Ends
    } else {
        KeyPopupFate::Moved
    }
}

/// 그사이 키 상태가 바뀌었는지.
pub(crate) fn keys_moved(asked: &Listed, now: &Listed) -> bool {
    Tried::on(&asked.snapshot).moved_in(&now.snapshot) == Some(Moved::Keys)
}

fn has_older(now: &Snapshot) -> bool {
    let mut slots = now.slots().into_iter().flatten();
    slots.any(|slot| matches!(slot.shape, SlotShape::Older))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct KeysState {
    pub(crate) step: KeyStep,
    /// 사용자가 간직했다고 할 때까지 보이는 새 복구 키. 창을 닫거나 로그인이 만료돼도 남는다.
    pub(crate) new_key: Option<ShownKey>,
    /// 지금 키 상태의 복구 키를 이 컴퓨터가 만들었는데 보이지 못한 채 잃었다.
    pub(crate) gone: bool,
    /// 앞서 보낸 변경이 뒤늦게 적용된 것을 안 목록의 번호.
    pub(crate) made_in: u64,
    /// 이 컴퓨터가 가진 데이터 키를 둔 곳. 로그인하지 않았거나 가진 키가 없으면 없다. [`Storage::System`]이 아니면 Tasty를 끈 뒤에
    /// 암호를 다시 물어야 한다. 로그인을 둔 곳은 [`LoginState::SignedIn`](super::LoginState::SignedIn)에 따로 있다.
    pub(crate) storage: Option<Storage>,
}

impl KeysState {
    pub(crate) fn is_working(&self) -> bool {
        matches!(self.step, KeyStep::Working { .. })
    }

    /// 되었는지 확인해야 하는 변경.
    pub(crate) fn unsure(&self) -> Option<&UnsureChange> {
        match &self.step {
            KeyStep::Unsure(unsure) => Some(unsure),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShownKey {
    pub(crate) key: NewKey,
    /// 파일에 쓰는 중이다.
    pub(crate) saving: bool,
    /// 파일에 쓰지 못했다. 다시 쓰기 시작하면 사라진다.
    pub(crate) save_failed: bool,
}

/// 누른 작업이 지금 어디까지 갔는지. `number`는 누를 때마다 다르다.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum KeyStep {
    /// 팝업에 남길 말이 없다. 하던 작업이 있었으면 끝났거나 페이지의 알림이 말한다.
    #[default]
    Idle,
    Working {
        number: u64,
        work: KeyWork,
    },
    /// 팝업에 머물러 다시 누를 수 있다. 다시 누르면 `listed`를 바탕으로 한다.
    Told {
        number: u64,
        work: KeyWork,
        told: KeyTold,
        listed: Listed,
    },
    /// 열리지 않는 칸을 비울지 물어야 이어진다.
    Damaged {
        number: u64,
        work: KeyWork,
        /// 비울 칸. 비웠는데 다시 읽지 못했으면 비어 있을 수 있다.
        slots: Vec<DamagedSlot>,
        /// 확인받은 칸을 비우다 멈춘 까닭.
        failure: Option<HubReason>,
    },
    /// 되었는지 확인하지 못했다. 다시 확인하거나 목록을 새로 읽으면 정한다. 로그인이 만료돼도 남는다.
    Unsure(UnsureChange),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DamagedSlot {
    pub(crate) n: u8,
    /// 서버가 준 저장한 때.
    pub(crate) saved_at: PrivateText,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnsureChange {
    pub(crate) change: PendingChange,
    /// 이 변경이나 앞의 변경이 만들어 들고 있는 새 복구 키. 있으면 확인하지 않고 닫을 수 없다.
    pub(crate) held: Option<HubHeldKey>,
    pub(crate) checking: bool,
}

/// 확실히 바뀌지 않은 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KeyTold {
    Wrong,
    /// 암호를 넣어 보기 전에 키가 바뀐 것을 알았다. 여전히 잠겨 있어 바뀐 암호로 다시 누를 수 있다.
    OtherKey,
    /// 까닭을 모르면 비어 있다. `cleared`면 손상된 칸은 이미 비웠다.
    Failed {
        reason: Option<HubReason>,
        cleared: bool,
    },
    /// 이 버전이 모르는 새 판의 칸이 있다.
    Newer {
        slots: Vec<u8>,
        cleared: bool,
    },
}

impl KeyTold {
    pub(super) fn cleared(&self) -> bool {
        match self {
            Self::Wrong | Self::OtherKey => false,
            Self::Failed { cleared, .. } | Self::Newer { cleared, .. } => *cleared,
        }
    }
}
