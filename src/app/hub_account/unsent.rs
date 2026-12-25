//! 앱이 보내지 않고 멈춘 비우기. 목록을 다시 읽어야 무엇을 알릴지 정해진다.

use tasty_account_hub::SlotId;
use tasty_hub_account::{SlotChange, Snapshot, SnapshotMark};
use tasty_ui_widgets::{HubConflict, HubResultKind, HubResultSlot};

use super::{HubAccount, HubEvent};

/// 맡긴 비우기.
#[derive(Clone, Copy)]
pub(super) struct Clearing {
    pub(super) slot: SlotId,
    pub(super) n: u8,
    /// 사용자가 보고 확인한 상태.
    pub(super) shown: SnapshotMark,
}

/// 보내지 않은 비우기들.
#[derive(Default)]
pub(super) struct Unsent {
    clears: Vec<(Clearing, bool)>,
    /// 지금의 충돌 알림은 목록을 읽지 못해 짐작으로 둔 것이다. 목록이 오면 다시 정한다.
    guessed: bool,
}

impl Unsent {
    pub(super) fn add(&mut self, clearing: Clearing) {
        self.clears.push((clearing, false));
    }

    pub(super) fn is_guessed(&self) -> bool {
        self.guessed
    }

    /// 짐작으로 둔 충돌 알림이 사라졌거나, 확실한 충돌이 되었다. 이미 알린 비우기는 다시 알리지 않는다.
    pub(super) fn conflict_settled(&mut self) {
        self.guessed = false;
        self.clears.retain(|(_, told)| !told);
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

impl HubAccount {
    /// 목록을 읽지 못했다. 그사이 달라진 것으로 알리고, 목록이 오면 다시 정한다.
    pub(super) fn tell_unsent(&mut self) {
        let mut waiting = self.unsent.clears.iter_mut().filter(|(_, told)| !told);
        let mut untold = 0;
        for (_, told) in &mut waiting {
            *told = true;
            untold += 1;
        }
        if untold == 0 {
            return;
        }
        if self.unsent.guessed || self.state.conflict.is_none() || self.seen.conflict {
            self.unsent.guessed = true;
        }
        self.show_conflict(false);
        self.events
            .extend(std::iter::repeat_n(HubEvent::Conflict, untold));
    }

    /// 새로 읽은 상태를 누를 때의 것과 견주어 알린다. 같아 보여도 스스로 다시 보내지 않는다.
    pub(super) fn choose_unsent(&mut self, now: &Snapshot) {
        let Unsent { clears, guessed } = std::mem::take(&mut self.unsent);
        let mut moved = false;
        for (Clearing { slot, n, shown }, told) in clears {
            let event = match shown.change_to(now, slot) {
                None => continue,
                // 새로 보이는 화면이나 그 행이 까닭을 말한다.
                Some(SlotChange::Blocked) => HubEvent::ClearNotSent { unsure: true },
                Some(SlotChange::Same) => {
                    let unsure = self.held.is_unsure(n);
                    let slot = HubResultSlot { n, name: None };
                    self.add_result(Some(slot), HubResultKind::ClearNotSent { unsure });
                    HubEvent::ClearNotSent { unsure }
                }
                Some(SlotChange::Keys | SlotChange::Emptied | SlotChange::Changed) => {
                    moved = true;
                    if !told {
                        self.show_conflict(false);
                    }
                    HubEvent::Conflict
                }
            };
            if !told {
                self.events.push(event);
            }
        }
        if guessed && !moved {
            self.state.conflict = None;
        }
    }

    /// 충돌 알림은 하나다. 보지 않은 앞의 것이 되었는지 모르는 일이었으면 그 말을 남긴다.
    pub(super) fn show_conflict(&mut self, unsure: bool) {
        let untold = self.state.conflict.filter(|_| !self.seen.conflict);
        self.state.conflict = Some(HubConflict {
            unsure: unsure || untold.is_some_and(|conflict| conflict.unsure),
        });
        self.seen.conflict = false;
    }
}
