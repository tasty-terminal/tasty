//! 끝났지만 아직 말이 남은 암호 변경. 되었는지 몰라 새 복구 키와 함께 들고 있는 것과, 되지 않은 것이 확실한 것이다.
//!
//! 목록을 읽을 때마다 하나씩 따로 정한다. 한 번에 하나만 될 수 있으므로, 같은 키 세대에서 출발한 것 가운데 하나가 되었으면
//! 나머지는 되지 않은 것이다. 메모리에만 둔다.

use tasty_hub_account::{
    ChangeFate, KeyTask, Moved, NewKey, PendingChange, Sharing, Snapshot, Tried,
};
use tasty_ui_widgets::{HubConflict, HubHeldKey};

use super::HubAccount;

/// 보낸 순서로 둔다.
#[derive(Default)]
pub(super) struct Attempts(Vec<Attempt>);

pub(super) struct Attempt {
    tried: Tried,
    /// 응답을 잃었다. 거짓이면 되지 않은 것이 확실하다.
    lost: bool,
    /// 보낸 적이 없다. 상태가 그대로여도 되었는지 모른다고 하지 않는다.
    not_sent: bool,
    /// 손상된 칸을 먼저 비웠다.
    cleared: bool,
    /// 늦게 될 수 있는 변경.
    pending: Option<PendingChange>,
    said: Said,
    /// 어떻게 됐는지 정했다. 남긴 말은 볼 때까지 그대로 둔다.
    settled: bool,
    /// 된 것을 이미 확인해 새 복구 키를 보였다. 데이터 키는 칸을 다시 읽을 때까지 `pending`에 있다.
    handed: bool,
}

/// 이 변경에 대해 페이지에 남긴 말.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    /// 목록이 오면 정한다.
    NotYet,
    /// 목록을 읽지 못해 짐작으로 두었다. 목록이 오면 다시 정한다.
    Guess(HubConflict),
    Words(HubConflict),
    /// 사용자가 본 뒤에 지웠다.
    Gone,
}

impl Said {
    fn words(self) -> Option<HubConflict> {
        match self {
            Self::Guess(words) | Self::Words(words) => Some(words),
            Self::NotYet | Self::Gone => None,
        }
    }
}

/// 새로 읽은 상태에서 이 변경이 어떻게 됐는지.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Fate {
    Made(Option<NewKey>),
    /// 상태가 보내기 전 그대로다.
    Same,
    NotMade,
    Replaced,
    /// 앞의 목록으로 이미 정했다.
    Settled,
}

impl Attempt {
    /// Hub가 거절했거나 보내지 않은 변경.
    pub(super) fn refused(tried: Tried, cleared: bool) -> Self {
        Self {
            tried,
            lost: false,
            not_sent: false,
            cleared,
            pending: None,
            said: Said::NotYet,
            settled: false,
            handed: false,
        }
    }

    /// 보내기 전에 그만둔 변경.
    pub(super) fn not_sent(tried: Tried, cleared: bool) -> Self {
        Self {
            not_sent: true,
            ..Self::refused(tried, cleared)
        }
    }

    /// 되었는지 모르는데 확인할 것도 없는 변경.
    pub(super) fn unknown(tried: Tried, cleared: bool) -> Self {
        Self {
            lost: true,
            ..Self::refused(tried, cleared)
        }
    }

    /// 이 컴퓨터에서 한 일이 아니다. `now`에서 다른 곳의 변경을 만나 팝업을 닫았다.
    pub(super) fn untouched(now: &Snapshot) -> Self {
        Self {
            said: Said::Words(HubConflict {
                untouched: true,
                ..HubConflict::default()
            }),
            settled: true,
            ..Self::refused(Tried::on(now), false)
        }
    }

    pub(super) fn pending(change: PendingChange) -> Self {
        Self {
            tried: change.tried(),
            lost: true,
            not_sent: false,
            cleared: change.cleared(),
            pending: Some(change),
            said: Said::NotYet,
            settled: false,
            handed: false,
        }
    }

    /// 되었거나 늦게 될 수 있거나, 손상된 칸을 비웠다.
    pub(super) fn may_have_changed(&self) -> bool {
        self.lost || self.cleared
    }

    fn fate(&self, now: &Snapshot) -> Fate {
        if self.settled {
            return Fate::Settled;
        }
        if let Some(pending) = &self.pending {
            return match pending.fate_in(now) {
                ChangeFate::Made(key) => Fate::Made(key),
                ChangeFate::Replaced => Fate::Replaced,
                ChangeFate::NotMade => Fate::NotMade,
                ChangeFate::Open => Fate::Same,
            };
        }
        match self.tried.moved_in(now) {
            Some(Moved::Nothing) => Fate::Same,
            Some(Moved::Slots) => Fate::NotMade,
            Some(Moved::Keys) | None => Fate::Replaced,
        }
    }
}

/// 새 목록으로 알게 된 것.
#[derive(Default)]
pub(super) struct LearnedKeys {
    /// 되었다고 밝혀진 변경. 새 복구 키를 만들지 않았으면 안의 것이 비어 있다.
    pub(super) made: Option<(KeyTask, Option<NewKey>)>,
    /// 그 키를 앞서 보였다. 사용자가 이미 간직했다고 했을 수 있다.
    pub(super) handed: bool,
    /// 남긴 말이 바뀌었다.
    pub(super) told: bool,
    /// 답을 잃은 변경 가운데 되지 않은 것이 확실한 것 말고도 있었다. 이때 함께 정하는 다른 일을 두고 모두 되지 않았다고 할 수 없다.
    pub(super) unsure: bool,
}

impl Attempts {
    pub(super) fn add(&mut self, attempt: Attempt) {
        self.0.push(attempt);
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    /// 늦게 될 수 있는 변경이 있는지.
    pub(super) fn has_pending(&self) -> bool {
        self.0.iter().any(|attempt| attempt.pending.is_some())
    }

    /// `now`가 들고 있는 변경의 것이고, 그 데이터 키 없이 읽어 잠겨 있다.
    pub(super) fn can_open(&self, now: &Snapshot) -> bool {
        let made =
            |change: &PendingChange| matches!(change.fate_in(now), ChangeFate::Made(Some(_)));
        now.sharing() == Some(Sharing::Locked)
            && self.0.iter().filter_map(|a| a.pending.as_ref()).any(made)
    }

    /// `now`에서 된 것이 확인된 변경의 새 복구 키. 한 번만 준다.
    pub(super) fn hand_key(&mut self, now: &Snapshot) -> Option<NewKey> {
        self.0.iter_mut().find_map(|attempt| {
            let pending = attempt.pending.as_ref().filter(|_| !attempt.handed)?;
            let ChangeFate::Made(Some(key)) = pending.fate_in(now) else {
                return None;
            };
            attempt.handed = true;
            // 된 것을 알았으므로 앞서 모른다고 한 말도, 뒤에 남길 말도 없다.
            attempt.said = Said::Gone;
            Some(key)
        })
    }

    /// 되었는지 아직 모르는 채 들고 있는지. 새 키를 보인 변경은 이미 된 것이다.
    pub(super) fn holds(&self, change: &PendingChange) -> bool {
        let mut open = self.0.iter().filter(|attempt| !attempt.handed);
        open.any(|attempt| attempt.pending.as_ref() == Some(change))
    }

    /// 들고 있던 변경을 확인했다. 보낸 순서는 그대로 둔다.
    pub(super) fn replace(&mut self, change: &PendingChange, now: Attempt) {
        let mut attempts = self.0.iter_mut();
        if let Some(own) = attempts.find(|own| own.pending.as_ref() == Some(change)) {
            *own = now;
        }
    }

    /// 목록을 읽을 때 함께 넘길 변경.
    pub(super) fn pending(&self) -> Vec<PendingChange> {
        let pending = self.0.iter().map(|attempt| &attempt.pending);
        pending.flatten().cloned().collect()
    }

    /// 들고 있는 새 복구 키를 말로 가리키는 법.
    pub(super) fn held_key(&self) -> Option<HubHeldKey> {
        let mut pending = self
            .0
            .iter()
            .rev()
            .filter(|attempt| !attempt.handed)
            .filter_map(|attempt| attempt.pending.as_ref());
        let last = pending.find(|change| !change.can_be_dismissed())?;
        Some(if last.task() == KeyTask::Enable {
            HubHeldKey::First
        } else {
            HubHeldKey::Next
        })
    }

    fn words(&self) -> impl Iterator<Item = HubConflict> {
        self.0.iter().filter_map(|attempt| attempt.said.words())
    }

    pub(super) fn is_guessed(&self) -> bool {
        let mut said = self.0.iter().map(|attempt| attempt.said);
        said.any(|said| matches!(said, Said::Guess(_)))
    }

    /// 사용자가 본 말을 지운다. 되살리지 않는다. 아직 말하지 않은 것은 남는다.
    fn drop_words(&mut self) {
        for attempt in &mut self.0 {
            if attempt.said.words().is_some() {
                attempt.said = Said::Gone;
            }
        }
        self.0
            .retain(|attempt| attempt.pending.is_some() || attempt.said != Said::Gone);
    }

    /// 목록을 읽지 못했다. 되지 않은 것은 확실하므로 그것만 말한다. `unsure`면 모르는 다른 일이 있다. 말이 바뀌었으면 참이다.
    fn guess(&mut self, unsure: bool) -> bool {
        let unsure = unsure || self.has_pending();
        let mut told = false;
        for attempt in &mut self.0 {
            if attempt.said == Said::NotYet && attempt.pending.is_none() {
                attempt.said = Said::Guess(HubConflict {
                    unsure: unsure || attempt.lost,
                    cleared: attempt.cleared,
                    ..HubConflict::default()
                });
                told = true;
            }
        }
        told
    }

    /// 새로 읽은 상태로 하나씩 정한다. `unsure`면 되었는지 모르는 저장이나 비우기가 있었다.
    pub(super) fn learn(&mut self, now: &Snapshot, unsure: bool) -> LearnedKeys {
        if now.block().is_some() {
            return self.learn_blocked(unsure);
        }
        let fates: Vec<Fate> = self.0.iter().map(|attempt| attempt.fate(now)).collect();
        // 보인 키의 변경은 그 뒤에 또 바뀌었어도 된 것이다.
        let made_at = self.0.iter().zip(&fates).position(|(attempt, fate)| {
            matches!(fate, Fate::Made(_)) || attempt.handed && *fate == Fate::Replaced
        });
        let made = made_at.and_then(|at| self.0[at].pending.clone());
        let beside = |attempt: &Attempt| {
            let started_with = |made: &PendingChange| attempt.tried.started_with(made);
            !attempt.settled && made.as_ref().is_some_and(started_with)
        };
        // 되었는지 끝내 모르거나 아직 모르는 변경.
        let unknown: Vec<bool> = self
            .0
            .iter()
            .zip(&fates)
            .map(|(attempt, fate)| {
                let open = matches!(fate, Fate::Same | Fate::Replaced);
                attempt.pending.is_some() && open && !beside(attempt)
            })
            .collect();
        let last_beside = self.0.iter().rposition(beside);
        let mut learned = LearnedKeys {
            unsure: made.is_some() || unknown.contains(&true),
            ..LearnedKeys::default()
        };
        for (at, (attempt, fate)) in self.0.iter_mut().zip(fates).enumerate() {
            let others = unknown.iter().enumerate();
            let unsure = unsure
                || others
                    .into_iter()
                    .any(|(own, unknown)| own != at && *unknown);
            let words = HubConflict {
                unsure,
                cleared: attempt.cleared,
                ..HubConflict::default()
            };
            let was = attempt.said;
            let first = matches!(was, Said::NotYet | Said::Guess(_));
            attempt.said = match fate {
                Fate::Made(key) => {
                    let change = attempt.pending.take();
                    learned.made = change.map(|change| (change.task(), key));
                    learned.handed = attempt.handed;
                    Said::Gone
                }
                Fate::Replaced if attempt.handed => {
                    attempt.pending = None;
                    Said::Gone
                }
                Fate::Settled => was,
                _ if beside(attempt) => {
                    attempt.pending = None;
                    attempt.settled = true;
                    let done = made.as_ref().is_some_and(|made| {
                        // 앞의 것이 되었으면 그 뒤에 하려던 일이 되지 않았다고 말한다. 같은 일이었으면 된 것이다.
                        Some(at) != last_beside
                            || made_at > Some(at)
                            || attempt.tried.wanted_the_same_as(made)
                    });
                    if done { Said::Gone } else { Said::Words(words) }
                }
                Fate::Same if first && attempt.not_sent => {
                    attempt.settled = true;
                    Said::Words(words)
                }
                Fate::Same if first => Said::Words(HubConflict {
                    unsure: true,
                    same: true,
                    ..words
                }),
                Fate::Same => was,
                Fate::NotMade | Fate::Replaced => {
                    attempt.pending = None;
                    attempt.settled = true;
                    if was == Said::Gone {
                        Said::Gone
                    } else {
                        let lost = attempt.lost && fate == Fate::Replaced;
                        let unsure = unsure || lost;
                        Said::Words(HubConflict { unsure, ..words })
                    }
                }
            };
            learned.told |= attempt.said.words().is_some() && attempt.said.words() != was.words();
        }
        self.0
            .retain(|attempt| attempt.pending.is_some() || attempt.said != Said::Gone);
        learned
    }

    /// 막힌 화면이 까닭과 할 일을 말한다. 손상된 칸을 비웠거나 되었는지 모른다는 말만 남기고, 나머지는 이미 정했어도 지운다.
    fn learn_blocked(&mut self, unsure: bool) -> LearnedKeys {
        let mut learned = LearnedKeys {
            unsure: self.has_pending(),
            ..LearnedKeys::default()
        };
        let unsure = unsure || learned.unsure;
        self.0.retain_mut(|attempt| {
            if let Said::Words(words) = attempt.said
                && !words.cleared
                && !words.unsure
            {
                attempt.said = Said::Gone;
                return attempt.pending.is_some();
            }
            let undecided = matches!(attempt.said, Said::NotYet | Said::Guess(_));
            if attempt.pending.is_some() && !attempt.cleared || !undecided {
                return true;
            }
            if !attempt.cleared {
                return false;
            }
            let was = attempt.said.words();
            let words = HubConflict {
                unsure: unsure || attempt.lost,
                cleared: true,
                // 거절한 상태로는 그사이 달라졌는지 알 수 없다. 응답을 잃은 시도는 그렇다고 하지 않는다.
                same: attempt.lost,
                ..HubConflict::default()
            };
            attempt.said = Said::Guess(words);
            learned.told |= was != Some(words);
            true
        });
        learned
    }
}

impl HubAccount {
    /// 새 말을 두기 전에 부른다. 본 앞의 말은 지난 일이다.
    fn before_new_conflict(&mut self) {
        if std::mem::take(&mut self.seen.conflict) {
            self.unsent.words = None;
            self.held.attempts.drop_words();
        }
    }

    /// 저장 칸을 바꾸다 다른 변경을 만났다. 보지 않은 앞의 것이 되었는지 모르는 일이었으면 그 말을 남긴다.
    pub(super) fn show_conflict(&mut self, unsure: bool) {
        self.before_new_conflict();
        let unsure = unsure || self.unsent.words.is_some_and(|words| words.unsure);
        self.unsent.words = Some(HubConflict {
            unsure,
            ..HubConflict::default()
        });
        self.join_conflicts();
    }

    /// 암호 변경에 남긴 말이 바뀌었다.
    pub(super) fn keys_told(&mut self) {
        // 다시 정한 말은 새 글이다. 함께 보이던 다른 말도 다시 보게 한다.
        self.seen.conflict = false;
        self.join_conflicts();
    }

    /// 목록을 읽지 못했다.
    pub(super) fn guess_keys(&mut self) {
        if self.held.attempts.guess(self.held.has_unknown_slots()) {
            self.keys_told();
        }
    }

    pub(super) fn has_guessed_conflict(&self) -> bool {
        self.unsent.is_guessed() || self.held.attempts.is_guessed()
    }

    pub(super) fn drop_seen_conflict(&mut self) {
        if self.seen.conflict {
            self.unsent.words = None;
            self.held.attempts.drop_words();
            self.unsent.conflict_settled();
            self.join_conflicts();
        }
    }

    /// 충돌 알림은 하나다. 어느 하나라도 되었는지 모르거나 손상된 칸을 비웠으면 그 말을 남기고, 그대로라는 제목은 모두 그럴
    /// 때만 쓴다. 아무것도 하지 않은 사이에 달라진 것은 다른 말이 있으면 그 말을 따른다.
    pub(super) fn join_conflicts(&mut self) {
        let words = self.unsent.words.into_iter();
        let joined = words
            .chain(self.held.attempts.words())
            .reduce(|a, b| HubConflict {
                unsure: a.unsure || b.unsure,
                cleared: a.cleared || b.cleared,
                same: a.same && b.same,
                untouched: a.untouched && b.untouched,
                held: None,
            });
        self.state.conflict = joined.map(|words| HubConflict {
            held: self.held.attempts.held_key(),
            ..words
        });
    }
}
