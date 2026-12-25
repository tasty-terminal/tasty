//! 저장 칸을 비우고 받고, 이 컴퓨터의 계정 기록을 지우고, 그 결과를 볼 때까지 둔다.
//!
//! 결과는 방향마다 최신이 위인 목록이다. 저장과 비우기가 먼저, 받기가 다음이다. 같은 방향의 새 일이나 창 닫힘은 본 것만 지운다.

use tasty_account_hub::SlotId;
use tasty_hub_account::{
    ClearEnd, FetchEnd, Finished, ForgetAccountEnd, Login, ReadError, Reason, Slot, SlotChange,
    SlotShape, Snapshot, SnapshotMark,
};
use tasty_ui_widgets::{HubMoved, HubReason, HubResult, HubResultKind, HubResultSlot};

use super::held::Change;
use super::state::{
    HubAsks, Listed, LoginState, SignOutStep, SlotDocument, SlotOrigin, SlotsState,
};
use super::unsent::Clearing;
use super::{Answer, HubAccount, HubEvent, Wake};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Direction {
    /// Hub의 칸을 바꾼다.
    Out,
    /// 칸에서 이 컴퓨터로 온다.
    In,
}

fn direction(kind: &HubResultKind) -> Direction {
    match kind {
        HubResultKind::Saved { .. }
        | HubResultKind::NotSaved(_)
        | HubResultKind::SaveUnsure(_)
        | HubResultKind::SaveMoved(_)
        | HubResultKind::TooLarge(_)
        | HubResultKind::ClearUnsure(_)
        | HubResultKind::ClearNotSent { .. } => Direction::Out,
        HubResultKind::GetFailed(_)
        | HubResultKind::GetMoved(_)
        | HubResultKind::ImportFailed(_)
        | HubResultKind::NotApplied(_) => Direction::In,
    }
}

/// 시작한 받기.
pub(super) struct Getting {
    /// 몇 번째로 받으려 한 것인지.
    pub(super) number: u64,
    pub(super) origin: SlotOrigin,
    pub(super) slot: SlotId,
    /// 누를 때 보이던 상태.
    pub(super) shown: SnapshotMark,
}

impl Getting {
    /// 받으려던 칸이 `now`에서 달라져 있다고 알릴 말. 새로 보이는 화면이나 그 행이 까닭을 말하면 없다.
    fn moved(&self, now: &Snapshot) -> Option<HubResultKind> {
        let change = self.shown.change_to(now, self.slot)?;
        let moved = match (change, &slot_in(now, self.slot)?.shape) {
            (SlotChange::Blocked, _) => return None,
            (SlotChange::Keys, shape) => HubMoved::Keys {
                emptied: matches!(shape, SlotShape::Empty),
            },
            (SlotChange::Emptied, _) => HubMoved::Emptied,
            (SlotChange::Changed, _) => HubMoved::Changed,
            // 앞뒤가 맞지 않는 답이다.
            (SlotChange::Same, SlotShape::Open(_)) => {
                return Some(HubResultKind::GetFailed(HubReason::Server));
            }
            (SlotChange::Same, _) => HubMoved::Same,
        };
        Some(HubResultKind::GetMoved(moved))
    }
}

pub(super) fn slot_in(snapshot: &Snapshot, id: SlotId) -> Option<&Slot> {
    snapshot.slots()?.iter().find(|slot| slot.id == id)
}

/// 저장 칸에서 한 일의 결과인지. 이 컴퓨터에 적용한 가져오기의 결과는 아니다.
pub(crate) fn is_about_slots(kind: &HubResultKind) -> bool {
    match kind {
        HubResultKind::Saved { .. }
        | HubResultKind::NotSaved(_)
        | HubResultKind::SaveUnsure(_)
        | HubResultKind::SaveMoved(_)
        | HubResultKind::TooLarge(_)
        | HubResultKind::ClearUnsure(_)
        | HubResultKind::ClearNotSent { .. }
        | HubResultKind::GetFailed(_)
        | HubResultKind::GetMoved(_) => true,
        HubResultKind::ImportFailed(_) | HubResultKind::NotApplied(_) => false,
    }
}

pub(crate) fn hub_reason(reason: Reason) -> HubReason {
    match reason {
        Reason::Busy => HubReason::Busy,
        Reason::Unreachable => HubReason::Unreachable,
        Reason::Memory => HubReason::Memory,
        Reason::Server => HubReason::Server,
    }
}

impl HubAccount {
    /// 보인 목록의 칸에 부탁한 일을 시작하거나 그만둔다.
    pub(super) fn serve_slots(&mut self, asks: &HubAsks, wake: &Wake) {
        if let Some((listed, n)) = &asks.clear {
            self.clear_slot(listed, *n, wake);
        }
        if let Some(listed) = &asks.forget_account {
            self.forget_account(listed, wake);
        }
        if asks.leave_get {
            self.leave_get();
        }
        if let Some((listed, n)) = &asks.get {
            self.get_slot(listed, *n, wake);
        }
        if asks.importing {
            self.import_started();
        }
    }

    /// 저장 칸의 일을 새로 받을 수 있는 로그인.
    pub(super) fn working_login(&self) -> Option<Login> {
        let signed_in = matches!(self.state.login, LoginState::SignedIn { .. });
        let free = signed_in && self.state.sign_out != SignOutStep::Working;
        self.login.clone().filter(|_| free)
    }

    /// 사용자가 `listed`를 보고 확인한 칸을 비운다. 그 뒤에 바뀐 칸이면 Hub가 거절한다.
    fn clear_slot(&mut self, listed: &Listed, n: u8, wake: &Wake) {
        let Ok(slot) = SlotId::new(n) else {
            return;
        };
        let target = listed.snapshot.to_clear(slot);
        let (Some(login), Some(target)) = (self.working_login(), target) else {
            return;
        };
        let busy = self.state.clearing.contains(&n) || self.state.saving.contains(&n);
        if busy || self.state.keys.unsure().is_some() {
            return;
        }
        self.start_out_work();
        self.state.clearing.push(n);
        let session = self.state.session;
        let shown = listed.snapshot.mark();
        let clearing = Clearing { slot, n, shown };
        login.clear(
            target,
            self.answer(wake, move |end| Answer::Cleared(session, clearing, end)),
        );
    }

    pub(super) fn cleared(
        &mut self,
        session: u64,
        clearing: Clearing,
        finished: Finished<ClearEnd>,
        wake: &Wake,
    ) {
        if session != self.state.session {
            return;
        }
        let Clearing { slot, n, shown } = clearing;
        self.state.clearing.retain(|own| *own != n);
        if !matches!(finished.end, ClearEnd::Failed { unsure: false, .. }) {
            self.saves.stale = true;
        }
        // 까닭 없이 읽지 말라고 하는 것은 Hub가 기다리라고 했을 때뿐이다.
        let unread = match finished.end {
            ClearEnd::Refused { reason, .. } => reason,
            _ => Reason::Busy,
        };
        let refused = matches!(
            finished.end,
            ClearEnd::Conflict
                | ClearEnd::ConflictUnsure
                | ClearEnd::Blocked
                | ClearEnd::NotSent
                | ClearEnd::Refused { .. }
        );
        match finished.end {
            ClearEnd::Cleared { record } => {
                // 비운 칸이 보이기 전에 로그인이 끝나면 저장 칸이 그대로라고 할 수 없다.
                self.held.changed(slot);
                self.note_record(record);
                // 기록을 다시 썼으면 토큰을 둔 곳도 달라졌을 수 있다.
                self.settle(wake);
                self.events.push(HubEvent::Cleared(n));
            }
            ClearEnd::Failed {
                reason,
                unsure,
                login_ended,
            } => {
                if unsure {
                    self.held.not_known(Change::Clear, slot, shown);
                }
                let reason = hub_reason(reason);
                self.add_clear_failure(n, reason);
                if login_ended {
                    self.events.push(HubEvent::ClearExpired);
                    return self.expire(wake);
                }
                self.events.push(HubEvent::ClearFailed(reason));
                self.settle(wake);
            }
            // 앞의 비우기가 뒤늦게 적용돼 거절된 것일 수 있다. 읽은 목록이 정한다.
            ClearEnd::Conflict if self.held.is_unknown(slot) => {
                self.unsent.add(clearing, true);
                self.settle(wake);
            }
            ClearEnd::Conflict => self.conflicted(self.held.has_unknown(), wake),
            ClearEnd::ConflictUnsure => {
                self.held.not_known(Change::Clear, slot, shown);
                self.conflicted(true, wake);
            }
            ClearEnd::NotSent => {
                self.unsent.add(clearing, false);
                self.settle(wake);
            }
            ClearEnd::Refused { login_ended, .. } => {
                self.unsent.add(clearing, true);
                if login_ended {
                    return self.expire(wake);
                }
                self.settle(wake);
            }
            ClearEnd::LoginEnded => {
                self.events.push(HubEvent::ClearExpired);
                return self.expire(wake);
            }
            // 로그아웃하느라 버린 것일 수 있다. 로그아웃이 끝나면 어느 것인지 안다.
            ClearEnd::Dropped if self.state.sign_out == SignOutStep::Working => {
                self.dropped_clears.push(clearing);
            }
            ClearEnd::Blocked | ClearEnd::Dropped => {
                self.clear_not_known(clearing);
                self.settle(wake);
            }
        }
        if finished.read_again {
            self.read_slots(wake);
        } else if refused && self.state.slots != SlotsState::Loading {
            self.cannot_read_now(unread, wake);
        }
    }

    pub(super) fn add_clear_failure(&mut self, n: u8, reason: HubReason) {
        let slot = HubResultSlot { n, name: None };
        self.add_result(Some(slot), HubResultKind::ClearUnsure(reason));
    }

    /// 까닭 없이 끝난 비우기.
    fn clear_not_known(&mut self, clearing: Clearing) {
        let Clearing { slot, n, shown } = clearing;
        self.held.not_known(Change::Clear, slot, shown);
        self.add_clear_failure(n, HubReason::Server);
        self.events.push(HubEvent::ClearFailed(HubReason::Server));
    }

    /// 로그아웃하지 못했다. 그동안 버려진 비우기를 알린다.
    pub(super) fn tell_dropped_clears(&mut self) {
        for clearing in std::mem::take(&mut self.dropped_clears) {
            self.clear_not_known(clearing);
        }
    }

    /// 되었는지 모르던 비우기가 된 것으로 읽혔다.
    pub(super) fn cleared_late(&mut self, n: u8) {
        self.state.results.retain(|result| {
            let clear = matches!(
                result.kind,
                HubResultKind::ClearUnsure(_) | HubResultKind::ClearNotSent { .. }
            );
            !(clear && result.slot.as_ref().is_some_and(|slot| slot.n == n))
        });
        self.events.push(HubEvent::Cleared(n));
    }

    fn conflicted(&mut self, unsure: bool, wake: &Wake) {
        self.show_conflict(unsure);
        self.unsent.conflict_settled();
        self.events.push(HubEvent::Conflict);
        self.settle(wake);
    }

    /// 이 컴퓨터가 기억하는 이 계정의 기록을 지우고 Hub의 지금 상태를 받아들인다. 사용자가 `listed`를 보고 확인한 뒤다.
    fn forget_account(&mut self, listed: &Listed, wake: &Wake) {
        let (Some(login), Some(target)) = (self.working_login(), listed.snapshot.to_forget())
        else {
            return;
        };
        if self.state.keys.unsure().is_some() {
            return;
        }
        self.reads += 1;
        self.state.slots = SlotsState::Loading;
        let (session, number) = (self.state.session, self.reads);
        login.forget_account(
            target,
            self.held.attempts.pending(),
            self.answer(wake, move |end| {
                Answer::AccountForgotten(session, number, end)
            }),
        );
    }

    pub(super) fn account_forgotten(
        &mut self,
        session: u64,
        number: u64,
        end: ForgetAccountEnd,
        wake: &Wake,
    ) {
        if session != self.state.session {
            return;
        }
        let read = match end {
            ForgetAccountEnd::Forgotten { record, read } => {
                self.note_record(record);
                self.events.push(HubEvent::Forgotten);
                read
            }
            // 기록은 그대로다. 키 저장소를 다시 쓸 수 있을 때 다시 읽으면 같은 안내로 돌아온다.
            ForgetAccountEnd::KeyKept(error) => Err(ReadError::KeyStore(error)),
            ForgetAccountEnd::Dropped => Err(ReadError::Dropped),
        };
        self.slots_read(number, read, wake);
    }

    /// 누른 칸을 다시 읽어 문서를 받는다. 여러 칸을 누르면 마지막 것만 연다.
    fn get_slot(&mut self, listed: &Listed, n: u8, wake: &Wake) {
        let shown = &listed.snapshot;
        let Ok(slot) = SlotId::new(n) else {
            return;
        };
        let (Some(login), Some(target)) = (self.working_login(), shown.to_fetch(slot)) else {
            return;
        };
        let name = match slot_in(shown, slot).map(|slot| &slot.shape) {
            Some(SlotShape::Open(document)) => document.header().slot_name.clone(),
            _ => None,
        };
        let origin = SlotOrigin {
            session: self.state.session,
            dropped: self.state.dropped,
            slot: HubResultSlot { n, name },
        };
        self.drop_seen_results(Some(Direction::In));
        self.gets += 1;
        self.document = None;
        self.state.getting = Some(n);
        let getting = Getting {
            number: self.gets,
            origin,
            slot,
            shown: shown.mark(),
        };
        login.fetch(
            target,
            self.answer(wake, move |end| Answer::Got(getting, end)),
        );
    }

    /// 받은 것을 볼 화면을 떠났다. 문서는 받아도 버리고, 받지 못한 까닭만 알린다.
    pub(super) fn leave_get(&mut self) {
        self.gets += 1;
        self.state.getting = None;
        self.document = None;
    }

    pub(super) fn got(&mut self, getting: Getting, end: FetchEnd, wake: &Wake) {
        if getting.origin.dropped != self.state.dropped {
            return;
        }
        let awaited = getting.number == self.gets;
        if awaited {
            self.state.getting = None;
        }
        match end {
            FetchEnd::Fetched(document) => {
                let origin = getting.origin;
                self.document = awaited.then_some(SlotDocument { origin, document });
            }
            FetchEnd::Moved(snapshot) => {
                if awaited && let Some(kind) = getting.moved(&snapshot) {
                    self.add_result(Some(getting.origin.slot), kind);
                }
                // 이미 새로 읽는 중이면 그 목록이 더 새것이다.
                if self.held.attempts.has_pending() {
                    // 되었는지 모르는 암호 변경의 키는 새로 읽을 때만 쓴다.
                    self.read_slots(wake);
                } else if self.state.slots != SlotsState::Loading {
                    self.reads += 1;
                    self.show_list(self.reads, snapshot, wake);
                }
            }
            FetchEnd::Failed(ReadError::Dropped) => {}
            FetchEnd::Failed(ReadError::Request(error)) if error.login_ended() => {
                return self.expire(wake);
            }
            FetchEnd::Failed(ReadError::KeyStore(error)) => {
                self.state.slots = SlotsState::KeyStore(error);
            }
            FetchEnd::Failed(error) => {
                let kind = HubResultKind::GetFailed(hub_reason(error.reason()));
                self.add_result(Some(getting.origin.slot), kind);
                self.events.push(HubEvent::GetFailed);
            }
        }
        self.settle(wake);
    }

    /// 받은 문서. 볼 화면이 없으면 받은 쪽이 버린다.
    pub(super) fn take_document(&mut self) -> Option<SlotDocument> {
        self.document.take()
    }

    fn import_started(&mut self) {
        self.drop_seen_results(Some(Direction::In));
    }

    /// 칸에서 가져온 결과를 페이지에 남긴다. 로그인이 바뀌었으면 칸은 말하지 않는다.
    pub(crate) fn import_ended(&mut self, origin: SlotOrigin, kind: HubResultKind) {
        self.events.push(match kind {
            HubResultKind::NotApplied(_) => HubEvent::NotApplied,
            _ => HubEvent::ImportFailed,
        });
        let same = origin.session == self.state.session;
        self.add_result(same.then_some(origin.slot), kind);
    }

    pub(super) fn add_result(&mut self, slot: Option<HubResultSlot>, kind: HubResultKind) {
        self.results += 1;
        let at = self
            .state
            .results
            .iter()
            .position(|result| direction(&result.kind) >= direction(&kind))
            .unwrap_or(self.state.results.len());
        let result = HubResult {
            id: self.results,
            slot,
            kind,
        };
        self.state.results.insert(at, result);
    }

    pub(super) fn close_result(&mut self, id: u64) {
        self.state.results.retain(|result| result.id != id);
    }

    /// 본 결과를 지운다. `only`가 있으면 그 방향만 지운다. 충돌은 칸을 바꾸다 만난 것이다.
    fn drop_seen_results(&mut self, only: Option<Direction>) {
        let seen = &self.seen.results;
        self.state.results.retain(|result| {
            let other = only.is_some_and(|only| only != direction(&result.kind));
            other || !seen.contains(&result.id)
        });
        if only != Some(Direction::In) {
            self.drop_seen_conflict();
        }
    }

    /// 칸을 바꾸는 새 일을 시작한다. 앞의 일에서 본 결과를 지운다.
    pub(super) fn start_out_work(&mut self) {
        self.drop_seen_results(Some(Direction::Out));
    }

    pub(super) fn drop_results_seen_in_the_window(&mut self) {
        self.drop_seen_results(None);
    }

    /// 이 컴퓨터에 적용한 가져오기의 결과는 칸을 말하지 않는다. 로그인이 만료됐거나 바뀌었다.
    pub(super) fn unname_imports(&mut self) {
        for result in &mut self.state.results {
            if !is_about_slots(&result.kind) {
                result.slot = None;
            }
        }
    }

    /// 로그인이 바뀌었다. 칸에서 한 일의 결과는 앞 로그인의 것이라 버린다. 이 컴퓨터에 적용한 가져오기의 결과는 남기고, 칸은
    /// 말하지 않는다.
    pub(super) fn leave_results(&mut self) {
        self.unname_imports();
        let results = &mut self.state.results;
        results.retain(|result| !is_about_slots(&result.kind));
    }
}
