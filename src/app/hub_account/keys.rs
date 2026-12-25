//! 공유 암호의 작업을 누른 때부터 끝까지 이끈다. 설정 창이 닫혀도 이어진다.
//!
//! 사용자가 본 상태와 지금 상태가 같을 때만 보내고, 스스로 다시 보내지 않는다. 새 복구 키는 사용자가 간직했다고 할 때까지 들고
//! 있는다. 확정된 뒤 이 컴퓨터에 두지 못한 것은 변경의 실패가 아니므로 기록과 키 저장소의 알림만 말한다.

use tasty_account_hub::{SlotId, Uuid};
use tasty_hub_account::{
    ChangeEnd, Cleaned, Cleanup, Finished, KeyOperation, KeyTask, Moved, NewKey, OwnClears,
    PendingChange, Snapshot, SnapshotMark, Tried, UnknownClear, UnlockEnd,
};
use tasty_ui_widgets::HubReason;

use super::attempts::Attempt;
use super::held::Change;
use super::key_state::{
    DamagedSlot, KeyAsk, KeyInput, KeyPopupFate, KeyStep, KeyTold, KeyWork, KeysState, ShownKey,
    UnsureChange,
};
use super::slot_work::hub_reason;
use super::state::{HubAsks, Listed, LoginState, SignInState, SlotsState};
use super::{Answer, HubAccount, HubEvent, Wake};

/// 누른 작업.
struct Job {
    number: u64,
    work: KeyWork,
    /// 팝업을 연 때의 목록. 동의와 입력은 여기에만 묶인다.
    listed: Listed,
    stage: Stage,
}

enum Stage {
    /// 최신 목록을 기다린다. `tried`면 이 작업이 이미 한 번 읽게 했다.
    Listing {
        input: KeyInput,
        tried: bool,
    },
    Sending,
    /// 앞선 답에서 다른 상태를 보아 보내지 않고 멈췄다. 목록을 읽어 까닭을 정한다.
    Stopped {
        cleared: bool,
    },
    /// 손상된 칸을 비울지 묻는다. 비우고 이어 갈 작업을 들고 있는다.
    Damaged(Cleanup),
}

#[derive(Default)]
pub(super) struct Keys {
    job: Option<Job>,
    /// 지금까지 받은 작업의 수.
    count: u64,
    /// 확인을 맡긴 변경과 그 번호.
    confirming: Option<(u64, PendingChange)>,
    /// 잃은 키의 알림을 닫거나 새 키를 간직했다고 한 때까지 맡긴 읽기. 그 답은 닫기 전의 기록을 보았을 수 있다.
    closed_at: u64,
    /// 이 컴퓨터가 비웠거나 비웠을 수 있는 손상된 칸. 그 뒤의 목록이 보이면 비운다.
    cleaned: OwnClears,
    /// 지금 작업이 손상된 칸을 비우려 했지만 비웠는지 모르는 칸.
    doubtful: Vec<SlotId>,
    /// 키 저장소가 막혀 작업을 닫을 때 비웠는지 모르던 칸과 그 작업의 바탕. 비워진 것이 보이면 충돌로 알린다.
    left: Option<(Tried, Vec<SlotId>)>,
    /// 보낸 작업이 비우는 칸. 답이 버려지면 이 칸이 비워졌는지 목록으로 본다.
    cleaning: Option<Cleaning>,
}

struct Cleaning {
    slots: Vec<SlotId>,
    /// 물은 때의 상태.
    asked: SnapshotMark,
    /// 앞서 비운 칸이 있다.
    cleared: bool,
}

impl HubAccount {
    pub(super) fn serve_keys(&mut self, asks: &mut HubAsks, wake: &Wake) {
        if let Some(key) = asks.key_done.take() {
            self.key_is_kept(&key, wake);
        }
        if let Some(listed) = asks.close_key_gone.take() {
            self.close_key_gone(&listed, wake);
        }
        if asks.close_key_work {
            self.close_key_work(wake);
        }
        if let Some(now) = asks.keys_moved.take() {
            self.keys_moved(&now.snapshot);
        }
        if asks.clean_slots {
            self.clean_slots(wake);
        }
        if asks.confirm_change {
            self.confirm_change(wake);
        }
        self.key_files.extend(asks.save_key.take());
        if let Some(ask) = asks.key.take() {
            self.start_key_work(ask, wake);
        }
        self.show_key_gone();
    }

    fn key_is_kept(&mut self, key: &NewKey, wake: &Wake) {
        let shown = self.state.keys.new_key.take_if(|shown| shown.key == *key);
        if shown.is_none() {
            return;
        }
        if let Some(account) = &self.account {
            // 답은 `settle`이 함께 알아본다.
            drop(account.local().key_is_kept(key));
        }
        self.keys.closed_at = self.reads;
        self.settle(wake);
    }

    fn close_key_gone(&mut self, listed: &Listed, wake: &Wake) {
        if let Some(account) = &self.account {
            drop(account.local().close_key_note(&listed.snapshot));
        }
        self.keys.closed_at = self.reads;
        self.settle(wake);
    }

    /// 팝업을 닫았다. 처리하는 동안과, 새 복구 키를 든 변경을 확인하기 전에는 닫을 수 없다.
    fn close_key_work(&mut self, wake: &Wake) {
        let read = match &self.state.keys.step {
            KeyStep::Working { .. } => return,
            KeyStep::Unsure(unsure) => {
                let signing_in = matches!(self.state.sign_in, SignInState::Waiting { .. });
                if unsure.checking || unsure.held.is_some() || signing_in {
                    return;
                }
                // 팝업에 보이던 로그인의 끝도 지난 일이다.
                self.state.sign_in = SignInState::Idle;
                true
            }
            KeyStep::Damaged { .. } => true,
            // 칸을 비운 뒤 읽지 못했으면 보이는 목록은 비우기 전의 것이다.
            KeyStep::Told { .. } => {
                self.saves.stale && matches!(self.state.slots, SlotsState::Loaded(_))
            }
            KeyStep::Idle => false,
        };
        self.end_key_work(KeyStep::Idle);
        if read {
            self.read_slots(wake);
        }
    }

    /// 확인하려고 다시 로그인할 때 성립시킬 계정.
    pub(super) fn unsure_account(&self) -> Option<Uuid> {
        let unsure = self.state.keys.unsure()?;
        Some(unsure.change.account_id())
    }

    /// 되었는지 모르는 변경을 읽어서 확인한다. 변경은 다시 보내지 않는다.
    pub(super) fn confirm_change(&mut self, wake: &Wake) {
        let KeyStep::Unsure(unsure) = &mut self.state.keys.step else {
            return;
        };
        if unsure.checking {
            return;
        }
        let signed_in = matches!(self.state.login, LoginState::SignedIn { .. });
        let Some(login) = self.login.clone().filter(|_| signed_in) else {
            // 만료된 로그인은 사용자가 다시 로그인해야 한다. 읽지 못한 로그인은 다시 읽는다.
            return self.open(wake);
        };
        unsure.checking = true;
        let change = unsure.change.clone();
        self.keys.count += 1;
        let (session, number) = (self.state.session, self.keys.count);
        login.confirm(
            &change,
            self.answer(wake, move |end| {
                Answer::ChangeConfirmed(session, number, end)
            }),
        );
        self.keys.confirming = Some((number, change));
    }

    pub(super) fn change_confirmed(
        &mut self,
        session: u64,
        number: u64,
        finished: Finished<ChangeEnd>,
        wake: &Wake,
    ) {
        let own = |(own, _): &mut (u64, PendingChange)| *own == number;
        let asked = self.keys.confirming.take_if(own);
        let Some((_, change)) = asked.filter(|_| session == self.state.session) else {
            return;
        };
        let Finished { end, read_again } = finished;
        // 그사이 읽은 목록이 이 팝업을 닫았으면 지금의 팝업은 다른 작업의 것이다.
        let mut own_popup = false;
        if let KeyStep::Unsure(unsure) = &mut self.state.keys.step
            && unsure.change == change
        {
            unsure.checking = false;
            own_popup = true;
        }
        // 그사이 읽은 목록이 먼저 정했으면 그것이 답이다.
        if self.held.attempts.holds(&change) {
            let mut decided = true;
            match end {
                ChangeEnd::Committed { new_key, .. } => self.change_made(change.task(), new_key),
                ChangeEnd::Unconfirmed(now) => {
                    decided = false;
                    let expired = now.login_ended();
                    let attempt = Attempt::pending(now.clone());
                    self.held.attempts.replace(&change, attempt);
                    if own_popup && let KeyStep::Unsure(unsure) = &mut self.state.keys.step {
                        unsure.change = now;
                    }
                    if expired {
                        return self.expire(wake);
                    }
                }
                ChangeEnd::Blocked {
                    cleared, pending, ..
                }
                | ChangeEnd::Unchanged { cleared, pending } => {
                    let now = match pending {
                        Some(pending) => Attempt::pending(pending),
                        None => Attempt::refused(change.tried(), cleared),
                    };
                    self.change_decided(&change, now);
                }
                ChangeEnd::Conflict {
                    cleared,
                    unsure,
                    tried,
                } => {
                    let now = if unsure {
                        Attempt::unknown(tried, cleared)
                    } else {
                        Attempt::refused(tried, cleared)
                    };
                    self.change_decided(&change, now);
                }
                ChangeEnd::Refused { cleared, tried, .. } => {
                    self.change_decided(&change, Attempt::refused(tried, cleared));
                }
                // 확인하지 못하고 버렸다. 팝업에서 다시 누른다. 나머지는 확인에서 나오지 않는다.
                ChangeEnd::Dropped
                | ChangeEnd::Wrong
                | ChangeEnd::DamagedSlots(_)
                | ChangeEnd::NewerSlot { .. }
                | ChangeEnd::Failed { .. }
                | ChangeEnd::ClearFailed { .. }
                | ChangeEnd::KeyStore { .. }
                | ChangeEnd::NotSent { .. }
                | ChangeEnd::LoginEnded { .. } => decided = false,
            }
            if own_popup && decided {
                self.end_key_work(KeyStep::Idle);
            }
        }
        self.settle(wake);
        if read_again {
            self.read_slots(wake);
        }
    }

    /// 보낸 것 없이 다른 곳의 변경을 만났다. 보이던 충돌이 있으면 그것과 합친다.
    fn keys_moved(&mut self, now: &Snapshot) {
        // 그사이 목록 전체를 거절했으면 막힌 화면만 말한다.
        if matches!(&self.state.slots, SlotsState::Loaded(listed) if listed.snapshot.block().is_some())
        {
            return;
        }
        self.held.attempts.add(Attempt::untouched(now));
        self.keys_told();
    }

    /// 확인한 변경의 말은 이어서 읽는 목록이 정한다.
    fn change_decided(&mut self, change: &PendingChange, now: Attempt) {
        self.saves.stale = true;
        self.held.all_not_seen();
        self.held.attempts.replace(change, now);
    }

    /// 변경이 된 것으로 확정됐다.
    fn change_made(&mut self, task: KeyTask, new_key: Option<NewKey>) {
        for slot in SlotId::ALL {
            self.held.changed(slot);
        }
        // 이 변경이 되었으므로 앞서 모르던 것은 말할 것이 없다.
        self.held.attempts.clear();
        self.join_conflicts();
        self.show_new_key(new_key);
        self.tell_made(task);
        self.saves.stale = true;
    }

    /// 새 복구 키를 보이는 변경은 그 팝업이, 나머지는 페이지가 끝난 것을 말한다. 모두 비운 것만 따로 알린다.
    fn tell_made(&mut self, task: KeyTask) {
        if task == KeyTask::StartOver {
            self.events.push(HubEvent::AllCleared);
        }
    }

    fn end_key_work(&mut self, step: KeyStep) {
        self.keys.job = None;
        self.state.keys.step = step;
        self.seen.key_told = false;
    }

    fn start_key_work(&mut self, ask: KeyAsk, wake: &Wake) {
        let busy = self.state.keys.is_working() || self.state.keys.unsure().is_some();
        if busy || self.working_login().is_none() {
            return;
        }
        let KeyAsk { listed, input } = ask;
        let work = input.work();
        // 암호 입력은 Hub를 바꾸지 않는다. 앞의 충돌과 결과를 그대로 둔다.
        if work != KeyWork::Enter {
            self.start_out_work();
        }
        self.keys.count += 1;
        self.keys.doubtful.clear();
        self.keys.left = None;
        self.keys.cleaning = None;
        let number = self.keys.count;
        self.end_key_work(KeyStep::Working { number, work });
        self.keys.job = Some(Job {
            number,
            work,
            listed,
            stage: Stage::Listing {
                input,
                tried: false,
            },
        });
        self.advance_keys(wake);
    }

    /// 목록을 기다리는 작업을 할 수 있는 만큼 이어 간다.
    pub(super) fn advance_keys(&mut self, wake: &Wake) {
        if self.working_login().is_none() {
            return;
        }
        let stale = self.saves.stale;
        let Some(job) = &mut self.keys.job else {
            return;
        };
        let Stage::Listing { tried, .. } = &mut job.stage else {
            return;
        };
        let reason = match &self.state.slots {
            SlotsState::Loading => {
                *tried = true;
                return;
            }
            SlotsState::Loaded(now) if !stale => {
                let now = now.clone();
                return self.go_on_with_keys(now, wake);
            }
            SlotsState::Failed(reason) if *tried => Some(hub_reason(*reason)),
            // 페이지가 까닭을 말한다. 앞의 시도가 칸을 비웠으면 목록이 온 뒤에 그것을 말한다.
            SlotsState::KeyStore(_) if *tried => {
                let tried = Tried::on(&job.listed.snapshot);
                let cleared = self.keys.cleaned.any_done();
                return self.leave_key_work(tried, cleared);
            }
            _ => {
                *tried = true;
                return self.read_slots(wake);
            }
        };
        self.tell_keys(KeyTold::Failed {
            reason,
            cleared: false,
        });
    }

    /// 팝업에 까닭을 남긴다. 다음에 누르면 처음 본 목록을 바탕으로 한다.
    fn tell_keys(&mut self, told: KeyTold) {
        if let Some(job) = &self.keys.job {
            self.end_key_work(KeyStep::Told {
                number: job.number,
                work: job.work,
                told,
                listed: job.listed.clone(),
            });
        }
    }

    fn go_on_with_keys(&mut self, now: Listed, wake: &Wake) {
        let (Some(job), Some(login)) = (self.keys.job.take(), self.working_login()) else {
            return;
        };
        let Stage::Listing { input, .. } = job.stage else {
            return;
        };
        let shown = Tried::on(&job.listed.snapshot);
        // 그사이 달라진 것이 이 컴퓨터가 비운 칸뿐이면 이어 간다. 모두 비우기의 동의는 그래도 물은 때의 칸에만 묶인다.
        let cleaned = job.work != KeyWork::Task(KeyTask::StartOver)
            && self
                .keys
                .cleaned
                .explain(&job.listed.snapshot, &now.snapshot);
        let stands = cleaned || job.work.stands_on(&job.listed, &now);
        let (session, number) = (self.state.session, job.number);
        let operation = match input {
            KeyInput::Enter(password) => {
                // 암호는 키 상태에만 묶인다. 저장 칸만 바뀌었으면 그대로 연다.
                let Some(target) = now.snapshot.to_unlock() else {
                    let made_in = self.state.keys.made_in;
                    let fate = job.work.popup_fate(&job.listed, &now, made_in);
                    self.end_key_work(KeyStep::Idle);
                    if fate == KeyPopupFate::Moved {
                        self.keys_moved(&now.snapshot);
                    }
                    return;
                };
                if !stands {
                    self.keys.job = Some(Job {
                        listed: now,
                        stage: Stage::Sending,
                        ..job
                    });
                    return self.tell_keys(KeyTold::OtherKey);
                }
                login.unlock(
                    target,
                    password,
                    self.answer(wake, move |end| Answer::Unlocked(session, number, end)),
                );
                None
            }
            input => {
                if !stands {
                    self.end_key_work(KeyStep::Idle);
                    let cleared = self.keys.cleaned.any_done();
                    self.held.attempts.add(Attempt::refused(shown, cleared));
                    self.learn_keys(&now, self.held.has_unknown_slots());
                    return;
                }
                // 막혔거나 옛 내용인 칸이 있다. 새로 보이는 페이지가 까닭을 말한다.
                let Some(operation) = operation(&now.snapshot, input) else {
                    return self.end_key_work(KeyStep::Idle);
                };
                Some(operation)
            }
        };
        if let Some(operation) = operation {
            login.run(
                operation.after(self.held.attempts.pending()),
                self.answer(wake, move |end| {
                    Answer::KeysChanged(session, number, end, None, OwnClears::default())
                }),
            );
        }
        self.keys.job = Some(Job {
            listed: now,
            stage: Stage::Sending,
            ..job
        });
    }

    /// 보낸 작업의 답인지.
    fn is_sent(&self, session: u64, number: u64) -> bool {
        let sent = |job: &Job| job.number == number && matches!(job.stage, Stage::Sending);
        session == self.state.session && self.keys.job.as_ref().is_some_and(sent)
    }

    pub(super) fn unlocked(&mut self, session: u64, number: u64, end: UnlockEnd, wake: &Wake) {
        if !self.is_sent(session, number) {
            return;
        }
        let failed = |reason| KeyTold::Failed {
            reason: Some(reason),
            cleared: false,
        };
        match end {
            UnlockEnd::Unlocked { snapshot, storage } => {
                self.end_key_work(KeyStep::Idle);
                self.state.keys.storage = Some(storage);
                // 이미 새로 읽는 중이면 그 목록도 열려 있다.
                let current = matches!(self.state.slots, SlotsState::Loaded(_));
                if current && !self.saves.stale {
                    self.reads += 1;
                    // 기록은 다시 읽지 않았다. 닫은 알림이 되살아나지 않게 한다.
                    if self.keys.closed_at + 1 == self.reads {
                        self.keys.closed_at = self.reads;
                    }
                    self.show_list(self.reads, snapshot, wake);
                } else if self.state.slots != SlotsState::Loading {
                    self.read_slots(wake);
                }
            }
            UnlockEnd::Wrong => self.tell_keys(KeyTold::Wrong),
            UnlockEnd::NoMemory => self.tell_keys(failed(HubReason::Memory)),
            UnlockEnd::Dropped => self.tell_keys(failed(HubReason::Server)),
        }
        self.settle(wake);
    }

    /// 보낸 작업이 비웠거나 비웠을 수 있는 칸을 더한다. [`keys_changed`](Self::keys_changed) 앞에 부른다.
    pub(super) fn keys_cleaned(&mut self, session: u64, number: u64, own: OwnClears) {
        if self.is_sent(session, number) {
            self.keys.cleaned.add(own);
        }
    }

    pub(super) fn keys_changed(
        &mut self,
        session: u64,
        number: u64,
        finished: Finished<ChangeEnd>,
        unknown: Option<UnknownClear>,
        wake: &Wake,
    ) {
        if !self.is_sent(session, number) {
            return;
        }
        let Some((work, tried)) = self.keys.job.as_ref().map(|job| {
            // 까닭 없이 끝났으면 누를 때의 상태만 안다.
            (job.work, Tried::on(&job.listed.snapshot))
        }) else {
            return;
        };
        if let Some(UnknownClear { slot, sent }) = unknown {
            // 어떻게 끝났든 늦게 비워질 수 있다.
            self.held.not_known(Change::Clear, slot, sent);
            self.saves.stale = true;
            self.keys.doubtful.push(slot);
        }
        let cleaning = self.keys.cleaning.take();
        let Finished { end, read_again } = finished;
        let mut unread = None;
        let mut expired = false;
        match end {
            ChangeEnd::Committed { new_key, .. } => {
                if let KeyWork::Task(task) = work {
                    self.end_key_work(KeyStep::Idle);
                    self.change_made(task, new_key);
                }
            }
            ChangeEnd::Wrong => self.tell_keys(KeyTold::Wrong),
            ChangeEnd::DamagedSlots(cleanup) => {
                self.keys_cleared(cleanup.cleared());
                self.ask_to_clean(cleanup);
            }
            ChangeEnd::NewerSlot { slots, cleared } => {
                let slots = slots.into_iter().map(SlotId::get).collect();
                self.tell_keys(KeyTold::Newer { slots, cleared });
                self.keys_cleared(cleared);
            }
            ChangeEnd::Failed { reason, cleared } => {
                let reason = Some(hub_reason(reason));
                self.tell_keys(KeyTold::Failed { reason, cleared });
                self.keys_cleared(cleared);
            }
            ChangeEnd::ClearFailed {
                left,
                login_ended,
                cleared,
                ..
            } => {
                self.keys_cleared(cleared);
                self.ask_to_clean(left);
                expired = login_ended;
            }
            ChangeEnd::KeyStore { error, cleared } => {
                self.keys_cleared(cleared);
                if self.state.slots != SlotsState::Loading {
                    self.no_list_now(SlotsState::KeyStore(error), wake);
                }
                // 목록이 온 뒤에 말하도록 페이지가 까닭을 말한 다음에 남긴다.
                self.leave_key_work(tried, cleared);
            }
            ChangeEnd::Conflict {
                cleared,
                unsure: false,
                tried,
            } => self.keys_tried(Attempt::refused(tried, cleared)),
            ChangeEnd::Conflict { cleared, tried, .. } => {
                self.keys_tried(Attempt::unknown(tried, cleared));
            }
            ChangeEnd::Refused {
                reason,
                login_ended,
                cleared,
                tried,
            } => {
                self.keys_tried(Attempt::refused(tried, cleared));
                unread = Some(reason);
                expired = login_ended;
            }
            ChangeEnd::NotSent { cleared } => {
                if let Some(job) = &mut self.keys.job {
                    job.stage = Stage::Stopped { cleared };
                }
                self.saves.stale = true;
                self.keys_cleared(cleared);
                if !read_again {
                    self.read_slots(wake);
                }
            }
            // 이어서 읽는 목록에서 막힌 까닭을 페이지가 말한다. 하려던 변경은 보내지도 않았다.
            ChangeEnd::Blocked {
                sent: false,
                cleared,
                ..
            } => {
                self.end_key_work(KeyStep::Idle);
                self.saves.stale = true;
                if cleared {
                    self.keys_tried(Attempt::not_sent(tried, true));
                }
            }
            ChangeEnd::Blocked {
                cleared, pending, ..
            }
            | ChangeEnd::Unchanged { cleared, pending } => {
                self.keys_tried(match pending {
                    Some(pending) => Attempt::pending(pending),
                    None => Attempt::refused(tried, cleared),
                });
            }
            ChangeEnd::Unconfirmed(pending) => {
                expired = pending.login_ended();
                self.keys_tried(Attempt::pending(pending.clone()));
                self.state.keys.step = KeyStep::Unsure(UnsureChange {
                    change: pending,
                    held: self.held.attempts.held_key(),
                    checking: false,
                });
            }
            ChangeEnd::LoginEnded { cleared } => {
                self.keys_cleared(cleared);
                expired = true;
            }
            // 로그인은 그대로인데 요청하다 멈췄다. 칸을 비웠거나 변경이 됐을 수 있어 앞의 목록을 두지 않는다.
            ChangeEnd::Dropped => {
                self.dropped_cleaning(&tried, cleaning.as_ref());
                let cleared = cleaning.is_some_and(|cleaning| cleaning.cleared);
                self.keys_tried(Attempt::unknown(tried, cleared));
                self.read_slots(wake);
            }
        }
        if expired {
            return self.expire(wake);
        }
        self.settle(wake);
        if read_again {
            self.read_slots(wake);
        } else if let Some(reason) = unread
            && self.state.slots != SlotsState::Loading
        {
            self.cannot_read_now(reason, wake);
        }
    }

    /// 비우던 답이 버려져 어느 칸까지 비웠는지 모른다. 비워진 것이 목록에서 보이면 이 작업이 비웠다고 말한다.
    fn dropped_cleaning(&mut self, tried: &Tried, cleaning: Option<&Cleaning>) {
        let Some(Cleaning { slots, asked, .. }) = cleaning else {
            return;
        };
        for slot in slots {
            self.held.not_known(Change::Clear, *slot, *asked);
        }
        self.keys.left = Some((tried.clone(), slots.clone()));
    }

    /// 끝났고 페이지가 말할 변경. 목록이 오면 정한다.
    fn keys_tried(&mut self, attempt: Attempt) {
        self.end_key_work(KeyStep::Idle);
        self.saves.stale = true;
        if attempt.may_have_changed() {
            self.held.all_not_seen();
        }
        self.held.attempts.add(attempt);
    }

    /// 변경은 되지 않았지만 손상된 칸은 비웠다. 보기 전에 로그인이 끝나면 저장 칸이 그대로라고 할 수 없다.
    fn keys_cleared(&mut self, cleared: bool) {
        if cleared {
            self.saves.stale = true;
            self.held.all_not_seen();
        }
    }

    fn ask_to_clean(&mut self, cleanup: Cleanup) {
        let shown = cleanup.snapshot().slots().into_iter().flatten();
        let saved_at = |id: SlotId| {
            let slot = shown.clone().find(|slot| slot.id == id);
            slot.and_then(|slot| slot.saved_at.clone())
                .unwrap_or_default()
        };
        if let Some(job) = &mut self.keys.job {
            self.state.keys.step = KeyStep::Damaged {
                number: job.number,
                work: job.work,
                slots: cleanup
                    .slots()
                    .iter()
                    .map(|slot| DamagedSlot {
                        n: slot.get(),
                        saved_at: saved_at(*slot).into(),
                    })
                    .collect(),
                failure: cleanup.failure().map(hub_reason),
            };
            job.stage = Stage::Damaged(cleanup);
        }
    }

    /// 묻던 칸을 비우고 작업을 이어 간다.
    fn clean_slots(&mut self, wake: &Wake) {
        let Some(login) = self.working_login() else {
            return;
        };
        let asking = |job: &mut Job| matches!(job.stage, Stage::Damaged(_));
        let Some(job) = self.keys.job.take_if(asking) else {
            return;
        };
        let (number, work) = (job.number, job.work);
        self.end_key_work(KeyStep::Working { number, work });
        self.keys.job = Some(Job {
            stage: Stage::Sending,
            ..job
        });
        if let Stage::Damaged(cleanup) = job.stage {
            self.keys.cleaning = Some(Cleaning {
                slots: cleanup.slots().to_vec(),
                asked: cleanup.snapshot().mark(),
                cleared: cleanup.cleared(),
            });
            let session = self.state.session;
            login.clean(
                cleanup,
                self.answer(wake, move |cleaned: Cleaned| {
                    let Cleaned {
                        finished,
                        unknown,
                        own,
                    } = cleaned;
                    Answer::KeysChanged(session, number, finished, unknown, own)
                }),
            );
        }
    }

    /// 된 변경의 새 복구 키를 보인다. 키를 만들지 않는 변경이면 앞의 키는 쓸 수 없으므로 그것도 없앤다.
    fn show_new_key(&mut self, key: Option<NewKey>) {
        self.state.keys.new_key = key.map(|key| ShownKey {
            key,
            saving: false,
            save_failed: false,
        });
    }

    /// 받아들인 목록으로 암호의 작업을 정한다. `unsure`면 되었는지 모르는 저장이나 비우기가 있었다. 되었는지 모르는 암호 변경이
    /// 있었으면 참을 준다.
    fn learn_keys(&mut self, now: &Listed, unsure: bool) -> bool {
        let shown = &mut self.state.keys.new_key;
        shown.take_if(|shown| shown.key.is_replaced_in(&now.snapshot));
        let learned = self.held.attempts.learn(&now.snapshot, unsure);
        if let Some((task, key)) = learned.made {
            self.state.keys.made_in = now.number;
            if !learned.handed {
                self.show_new_key(key);
            }
            self.tell_made(task);
        }
        if learned.told {
            self.keys_told();
        }
        self.join_conflicts();
        if matches!(self.state.keys.step, KeyStep::Unsure(_)) {
            self.end_key_work(KeyStep::Idle);
        }
        learned.unsure
    }

    /// `now`로 이미 적용된 것이 확인된 변경의 새 복구 키를 바로 보인다. 칸을 다시 읽지 못하거나 로그인이 만료돼도 남는다.
    pub(super) fn hand_made_key(&mut self, now: &Snapshot) {
        let Some(key) = self.held.attempts.hand_key(now) else {
            return;
        };
        self.show_new_key(Some(key));
        self.join_conflicts();
        if matches!(self.state.keys.step, KeyStep::Unsure(_)) {
            self.end_key_work(KeyStep::Idle);
        }
    }

    /// 새 목록으로 앞의 암호 변경과, 보내지 않고 멈춘 작업의 까닭을 정한다. 값은 [`learn_keys`](Self::learn_keys)와 같다.
    pub(super) fn judge_keys(&mut self, now: &Listed, unsure: bool) -> bool {
        self.decide_stopped(now);
        self.learn_keys(now, unsure)
    }

    /// 새 목록이 보인다. 기다리던 작업을 잇는다.
    pub(super) fn keys_listed(&mut self, wake: &Wake) {
        self.show_key_gone();
        // 손상된 칸을 비우던 작업은 비우기 전의 목록을 바탕으로 한다. 끝날 때까지 무엇을 비웠는지 안다.
        let cleaning = |job: &Job| matches!(job.stage, Stage::Damaged(_) | Stage::Sending);
        let keeps = self.keys.job.as_ref().is_some_and(cleaning);
        self.advance_keys(wake);
        if !keeps {
            self.keys.cleaned = OwnClears::default();
        }
    }

    fn decide_stopped(&mut self, now: &Listed) {
        let Some((asked, cleared)) = self
            .stopped()
            .map(|(job, cleared)| (job.listed.snapshot.clone(), cleared))
        else {
            return;
        };
        let tried = Tried::on(&asked);
        // 달라진 것이 이 작업이 비운 칸뿐이면 그대로인 것과 같다.
        let same = tried.moved_in(&now.snapshot) == Some(Moved::Nothing)
            || cleared && self.keys.cleaned.explain(&asked, &now.snapshot);
        if same {
            if let Some(job) = &mut self.keys.job {
                job.listed = now.clone();
            }
            self.tell_keys(KeyTold::Failed {
                reason: None,
                cleared,
            });
        } else {
            self.keys_tried(Attempt::refused(tried, cleared));
        }
    }

    fn stopped(&mut self) -> Option<(&mut Job, bool)> {
        let job = self.keys.job.as_mut()?;
        match job.stage {
            Stage::Stopped { cleared } => Some((job, cleared)),
            _ => None,
        }
    }

    /// 목록을 읽지 못했다.
    pub(super) fn keys_unread(&mut self, wake: &Wake) {
        self.guess_keys();
        if matches!(self.state.slots, SlotsState::KeyStore(_)) {
            self.leave_to_the_key_store();
        } else if let Some((_, cleared)) = self.stopped() {
            let reason = match &self.state.slots {
                SlotsState::Failed(reason) => Some(hub_reason(*reason)),
                _ => None,
            };
            self.tell_keys(KeyTold::Failed { reason, cleared });
        }
        self.show_key_gone();
        self.advance_keys(wake);
    }

    /// 키 저장소가 막혔다. 까닭은 페이지가 말하고, 이미 비운 칸은 목록이 온 뒤에 말한다.
    fn leave_to_the_key_store(&mut self) {
        let left = match &self.state.keys.step {
            KeyStep::Told { told, listed, .. } => {
                Some((Tried::on(&listed.snapshot), told.cleared()))
            }
            _ => self.keys.job.as_ref().and_then(|job| {
                let cleared = match &job.stage {
                    Stage::Stopped { cleared } => *cleared,
                    Stage::Damaged(cleanup) => cleanup.cleared(),
                    Stage::Listing { .. } | Stage::Sending => return None,
                };
                Some((Tried::on(&job.listed.snapshot), cleared))
            }),
        };
        if let Some((tried, cleared)) = left {
            self.leave_key_work(tried, cleared);
        }
    }

    /// 하려던 변경을 보내지 않고 닫는다. 비운 칸은 목록이 온 뒤에 알리고, 비웠는지 모르는 칸은 비워진 것이 보일 때만 알린다.
    fn leave_key_work(&mut self, tried: Tried, cleared: bool) {
        self.end_key_work(KeyStep::Idle);
        let doubtful = std::mem::take(&mut self.keys.doubtful);
        if !doubtful.is_empty() {
            self.keys.left = Some((tried.clone(), doubtful));
        }
        if cleared {
            self.held.attempts.add(Attempt::not_sent(tried, true));
        }
    }

    /// 늦게 비워진 것이 보인 칸이 닫힌 작업의 것이면 참이고, 충돌의 말이 그것을 알린다.
    pub(super) fn is_cleared_by_left_work(&mut self, slot: SlotId) -> bool {
        let Some((tried, slots)) = &mut self.keys.left else {
            return false;
        };
        let Some(at) = slots.iter().position(|left| *left == slot) else {
            return false;
        };
        // 한 번 알린 칸은 지난 일이다. 뒤에 다시 비운 것은 이 작업의 것이 아니다.
        slots.remove(at);
        let attempt = Attempt::not_sent(tried.clone(), true);
        self.held.attempts.add(attempt);
        true
    }

    /// 로그인이 만료됐거나 바뀌었다. 입력하던 것과 이어 갈 작업을 버린다. 보이던 새 복구 키와, 되었는지 모르는 변경을 확인하는
    /// 일은 남는다.
    pub(super) fn drop_key_work(&mut self) {
        self.keys.confirming = None;
        self.keys.doubtful.clear();
        self.keys.left = None;
        if let KeyStep::Unsure(unsure) = &mut self.state.keys.step {
            unsure.checking = false;
        } else {
            self.end_key_work(KeyStep::Idle);
        }
        self.state.keys.gone = false;
        self.state.keys.storage = None;
    }

    pub(super) fn drop_keys(&mut self) {
        self.keys.job = None;
        self.keys.cleaned = OwnClears::default();
        self.keys.doubtful.clear();
        self.keys.left = None;
        self.keys.confirming = None;
        self.state.keys = KeysState::default();
    }

    /// 설정 창이 닫혔다. 본 실패는 지난 일이다.
    pub(super) fn close_key_told(&mut self, seen: bool) {
        if seen && matches!(self.state.keys.step, KeyStep::Told { .. }) {
            self.end_key_work(KeyStep::Idle);
        }
    }

    fn show_key_gone(&mut self) {
        self.state.keys.gone = match &self.state.slots {
            SlotsState::Loaded(listed) => {
                listed.snapshot.has_key_note()
                    && self.state.keys.new_key.is_none()
                    && listed.number > self.keys.closed_at
            }
            _ => false,
        };
    }
}

/// 이 상태에서 할 수 없는 작업이면 없다.
fn operation(now: &Snapshot, input: KeyInput) -> Option<KeyOperation> {
    match input {
        KeyInput::Enter(_) => None,
        KeyInput::Enable(new) => now.to_enable(new),
        KeyInput::Change { current, new } => now.to_change(current, new),
        KeyInput::Renew(current) => now.to_renew(current),
        KeyInput::Disable(current) => now.to_disable(current),
        KeyInput::Recover { recovery_key, new } => now.to_recover(recovery_key, new),
        KeyInput::StartOver => now.to_start_over(),
    }
}
