//! 앱이 보내지 않고 멈췄거나, Hub가 거절했는데 이어서 읽지 못한 비우기. 비우지 않은 것은 확실하고, 목록을 다시 읽어야 무엇을
//! 알릴지 정해진다.

use tasty_account_hub::SlotId;
use tasty_hub_account::{SlotChange, Snapshot, SnapshotMark};
use tasty_ui_widgets::{HubConflict, HubReason, HubResultKind, HubResultSlot};

use super::{HubAccount, HubEvent};

/// 맡긴 비우기.
#[derive(Clone, Copy)]
pub(super) struct Clearing {
    pub(super) slot: SlotId,
    pub(super) n: u8,
    /// 사용자가 보고 확인한 상태.
    pub(super) shown: SnapshotMark,
}

/// 목록을 기다리는 비우기.
struct Waiting {
    clearing: Clearing,
    /// 보냈고 Hub가 거절했다.
    refused: bool,
    /// 달라진 것으로 이미 알렸다.
    told: bool,
}

/// 비우지 않은 것이 확실한 비우기들.
#[derive(Default)]
pub(super) struct Unsent {
    clears: Vec<Waiting>,
    /// 저장 칸을 바꾸다 만난 충돌의 말.
    pub(super) words: Option<HubConflict>,
    /// 그 말은 목록을 읽지 못해 짐작으로 둔 것이다. 목록이 오면 다시 정한다.
    guessed: bool,
}

impl Unsent {
    pub(super) fn add(&mut self, clearing: Clearing, refused: bool) {
        self.clears.push(Waiting {
            clearing,
            refused,
            told: false,
        });
    }

    pub(super) fn is_guessed(&self) -> bool {
        self.guessed
    }

    /// 짐작으로 둔 충돌 알림이 사라졌거나, 확실한 충돌이 되었다. 이미 알린 비우기는 다시 알리지 않는다.
    pub(super) fn conflict_settled(&mut self) {
        self.guessed = false;
        self.clears.retain(|waiting| !waiting.told);
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

impl HubAccount {
    /// 목록을 읽지 못했다. 그사이 달라진 것으로 알리고, 목록이 오면 다시 정한다.
    pub(super) fn tell_unsent(&mut self) {
        let mut untold = 0;
        for waiting in self.unsent.clears.iter_mut().filter(|w| !w.told) {
            waiting.told = true;
            untold += 1;
        }
        if untold == 0 {
            return;
        }
        if self.unsent.guessed || self.unsent.words.is_none() || self.seen.conflict {
            self.unsent.guessed = true;
        }
        self.show_conflict(self.held.has_unknown());
        self.events
            .extend(std::iter::repeat_n(HubEvent::Conflict, untold));
    }

    /// 새로 읽은 상태를 누를 때의 것과 견주어 알린다. 같아 보여도 스스로 다시 보내지 않는다. 앞의 비우기가 뒤늦게 비운 칸
    /// (`cleared`)이면 이 비우기는 따로 말하지 않는다. `unsure`면 되었는지 모르는 앞의 변경이 있었다.
    pub(super) fn choose_unsent(&mut self, now: &Snapshot, cleared: &[SlotId], unsure: bool) {
        let clears = std::mem::take(&mut self.unsent.clears);
        let guessed = std::mem::take(&mut self.unsent.guessed);
        let mut moved = false;
        for Waiting {
            clearing: Clearing { slot, n, shown },
            refused,
            told,
        } in clears
        {
            if cleared.contains(&slot) {
                continue;
            }
            let event = match shown.change_to(now, slot) {
                None => continue,
                // 거절된 까닭을 알 수 없다. 막힌 화면은 그것을 말하지 않는다.
                Some(SlotChange::Blocked | SlotChange::Same) if refused => {
                    self.add_clear_failure(n, HubReason::Server);
                    HubEvent::ClearFailed(HubReason::Server)
                }
                // 새로 보이는 화면이나 그 행이 까닭을 말한다.
                Some(SlotChange::Blocked) => HubEvent::ClearNotSent { unsure: true },
                Some(SlotChange::Same) => {
                    let unsure = self.held.is_unknown(slot);
                    let slot = HubResultSlot { n, name: None };
                    self.add_result(Some(slot), HubResultKind::ClearNotSent { unsure });
                    HubEvent::ClearNotSent { unsure }
                }
                Some(SlotChange::Keys | SlotChange::Emptied | SlotChange::Changed) => {
                    moved = true;
                    if !told {
                        self.show_conflict(unsure);
                    }
                    HubEvent::Conflict
                }
            };
            if !told {
                self.events.push(event);
            }
        }
        if guessed {
            let words = moved.then(|| HubConflict {
                unsure,
                ..HubConflict::default()
            });
            // 달라진 말은 새 글이다.
            self.seen.conflict &= words.is_none() || words == self.unsent.words;
            self.unsent.words = words;
            self.join_conflicts();
        }
        // 막힌 화면이 할 일을 말한다. 되었는지 모르는 일만 따로 남긴다.
        if now.block().is_some() && self.unsent.words.is_some_and(|words| !words.unsure) {
            self.unsent.words = None;
            self.join_conflicts();
        }
    }
}
