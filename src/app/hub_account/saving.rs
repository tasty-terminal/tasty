//! 저장 칸에 저장하는 일을 누른 때부터 끝까지 이끈다. 저장 화면과 창이 닫혀도 일은 이어지고, 알릴 곳만 달라진다.
//!
//! 사용자가 본 상태와 지금 상태가 같을 때만 보낸다. 거절됐거나 모르는 채 끝난 뒤에는 목록을 새로 읽기 전까지 보내지 않는다.

use std::sync::Arc;

use tasty_account_hub::SlotId;
use tasty_hub_account::{
    Document, Finished, Reason, SaveEnd, Slot, SlotChange, SlotShape, Snapshot, SnapshotMark,
};
use tasty_settings_share::doc::{OverwriteWarning, SectionKind, SectionState};
use tasty_settings_share::{current_platform, desktop_target};
use tasty_ui_widgets::{
    HubNotSaved, HubReason, HubResultKind, HubResultSlot, HubSaveForm, HubSaveMode, HubSaveMoved,
    HubSaveNotice, HubSlotDiff,
};

use super::event::SaveTitle;
use super::held::Change;
use super::save_end::{
    Ending, Place, Refusal, Screen, Sent, Toast, Told, Unread, settle as settle_save,
};
use super::slot_work::{hub_reason, slot_in};
use super::state::{HubAsks, Listed, SaveScreen, SignOutStep, SlotsState};
use super::{Answer, HubAccount, HubEvent, Wake};

/// 저장 화면에서 누른 저장.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SaveAsk {
    /// 저장 화면의 번호. 열 때마다 다르다.
    pub(crate) screen: u64,
    /// 그 화면이 보인 목록과 칸.
    pub(crate) listed: Listed,
    pub(crate) n: u8,
    pub(crate) form: HubSaveForm,
}

/// 저장 화면에 전할 말. 사라지는 값의 경로는 문서에서 온 글이라 `Debug`를 두지 않는다.
pub(crate) enum SaveNews {
    /// 고른 것과 함께 머문다. `id`는 본 뒤에 돌려줄 번호다.
    Told {
        id: u64,
        notice: HubSaveNotice,
        /// 이 목록의 칸으로 다시 그린다.
        listed: Box<Listed>,
    },
    /// 다른 플랫폼에서 저장한 섹션을 덮는다. 계속할지 묻는다.
    Loss(Vec<OverwriteWarning>),
    /// 이 컴퓨터가 내용을 보일 수 없는 칸이다. 모두 바꿀지 묻는다.
    Replace,
    /// 저장 칸의 키를 둔 키 저장소가 막혔다. 화면을 뒤에 두고 페이지의 안내를 보인다.
    KeyStore,
    /// 하지 않기로 했다. 알릴 말이 없다.
    Idle,
    Close,
}

/// 저장할 설정을 만드는 데 필요한 것.
pub(crate) struct SlotMake {
    pub(crate) number: u64,
    /// 칸에 지금 있는 문서. 읽을 수 있을 때만 있다.
    pub(crate) document: Option<Arc<Document>>,
    pub(crate) mode: HubSaveMode,
    pub(crate) sections: Vec<SectionKind>,
    pub(crate) device_name: Option<String>,
    pub(crate) slot_name: Option<String>,
}

/// 만든 결과.
pub(crate) enum Made {
    /// 고른 섹션이 모두 저장할 수 없는 것이다.
    Nothing,
    /// 시스템이 준 문구가 있을 수 있다.
    Failed(Option<String>),
    /// "새로 저장"이 칸에서 지울 섹션을 저장할 수 없다. 저장할 수 없는 섹션 모두다.
    LeftOut(Vec<String>),
    /// 저장 칸의 상한을 넘은 크기.
    TooLarge(usize),
    Ready(MadeSlot),
}

pub(crate) struct MadeSlot {
    pub(crate) bytes: Vec<u8>,
    pub(crate) left_out: Vec<String>,
    /// 빠진 섹션 가운데 칸에 전부터 있던 것이 있다.
    pub(crate) kept: bool,
    pub(crate) repaired: Vec<String>,
    pub(crate) losses: Vec<OverwriteWarning>,
}

enum Step {
    /// 최신 목록을 기다린다. `tried`면 이 저장이 이미 한 번 읽게 했다.
    Listing {
        tried: bool,
    },
    /// 키 저장소가 막혀 목록을 읽지 못했다. 사용자가 다시 시도하면 이어진다.
    Blocked,
    Making,
    /// 저장 화면에서 답할 때까지 기다린다.
    Asking,
    Sending,
    /// 거절됐다. 목록을 읽어 까닭을 정한다.
    Refused(Refusal),
}

struct SaveJob {
    number: u64,
    screen: u64,
    slot: SlotId,
    n: u8,
    form: HubSaveForm,
    /// 저장 화면이 보인 목록.
    listed: Listed,
    made: Option<MadeSlot>,
    /// 질문에 계속하기로 답했거나 물을 것이 없었다.
    agreed: bool,
    step: Step,
}

impl SaveJob {
    fn is_working(&self) -> bool {
        !matches!(self.step, Step::Blocked | Step::Asking)
    }

    /// 새로 보인 목록과 견준다. 계정이 다르면 없다.
    fn compared(&self, sent: Sent, now: &Snapshot) -> Option<Ending> {
        compared(self.listed.snapshot.mark(), sent, now, self.slot)
    }
}

fn compared(shown: SnapshotMark, sent: Sent, now: &Snapshot, slot: SlotId) -> Option<Ending> {
    let change = shown.change_to(now, slot)?;
    Some(Ending::Compared {
        sent,
        change,
        locked: change != SlotChange::Blocked && now.to_save(slot).is_none(),
    })
}

/// 보내기 전에 물을 것. 내용을 보일 수 없는 칸은 무엇이 사라지는지 알 수 없으므로 사라지는 값이 없어도 묻는다.
fn question(job: &SaveJob, made: &MadeSlot) -> Option<SaveNews> {
    let shape = slot_in(&job.listed.snapshot, job.slot).map(|slot| &slot.shape);
    if matches!(shape, Some(SlotShape::Newer | SlotShape::Damaged)) {
        return Some(SaveNews::Replace);
    }
    (!made.losses.is_empty()).then(|| SaveNews::Loss(made.losses.clone()))
}

/// 거절됐는데 목록을 읽지 못해, 목록이 오면 다시 정할 저장.
struct Later {
    refusal: Refusal,
    shown: SnapshotMark,
    slot: SlotId,
    n: u8,
    /// 지금 남긴 결과. 사용자가 닫았으면 되살리지 않는다.
    result: Option<u64>,
    /// 목록이 오기 전에 페이지를 떠나면 낼 토스트.
    toast: Option<SaveTitle>,
}

/// 저장 화면에 둔 알림. 보기 전에 창이 닫히면 페이지에 남긴다.
struct OnScreen {
    screen: u64,
    id: u64,
    slot: SlotId,
    n: u8,
    kind: HubResultKind,
}

#[derive(Default)]
pub(super) struct Saves {
    jobs: Vec<SaveJob>,
    /// 지금까지 받은 저장의 수.
    count: u64,
    /// 저장 화면이 지금 있는 곳.
    view: SaveScreen,
    later: Vec<Later>,
    on_screen: Option<OnScreen>,
    /// 로그아웃하는 동안 버려진 저장.
    dropped: Vec<SaveJob>,
    /// 지금 목록은 되었는지 모르는 쓰기보다 앞의 것일 수 있다.
    pub(super) stale: bool,
    news: Vec<(u64, SaveNews)>,
    makes: Vec<SlotMake>,
}

/// 문서의 크기. 상한을 넘었는데 상한과 같은 수로 보이지 않도록 올린다.
fn size_words(bytes: usize) -> String {
    let tenths = (bytes as u64 * 10).div_ceil(1024 * 1024);
    format!("{}.{} MiB", tenths / 10, tenths % 10)
}

/// 두 상태의 칸에서 달라진 섹션. 읽을 수 없는 것이 있으면 비어 있다.
fn differences(before: Option<&Slot>, now: Option<&Slot>) -> HubSlotDiff {
    let target = desktop_target(current_platform());
    let read = |slot: Option<&Slot>| match &slot?.shape {
        SlotShape::Empty => Some(Vec::new()),
        SlotShape::Open(document) => {
            let entries = document.list(&target).into_iter();
            Some(
                entries
                    .map(|entry| {
                        let from = entry.provenance.clone();
                        (entry.name.to_owned(), from, entry.state)
                    })
                    .collect(),
            )
        }
        _ => None,
    };
    let (Some(before), Some(now)) = (read(before), read(now)) else {
        return HubSlotDiff::default();
    };
    let mut diff = HubSlotDiff::default();
    for (name, from, state) in &now {
        match before.iter().find(|(own, _, _)| own == name) {
            None => diff.added.push(name.clone()),
            Some((_, old_from, old)) => {
                let same = match (old, state) {
                    (SectionState::Available(old), SectionState::Available(new)) => old == new,
                    // 이 플랫폼에서 읽지 않는 값은 저장한 때와 곳으로 가린다.
                    _ => old_from == from,
                };
                if !same {
                    diff.changed.push(name.clone());
                }
            }
        }
    }
    let gone = |name: &String| !now.iter().any(|(own, _, _)| own == name);
    let names = before.into_iter().map(|(name, _, _)| name);
    diff.removed = names.filter(gone).collect();
    diff
}

/// 저장 화면에 머물 때의 알림. 화면을 닫는 끝에는 없다.
fn notice(kind: &HubResultKind, diff: impl FnOnce() -> HubSlotDiff) -> Option<HubSaveNotice> {
    Some(match kind {
        HubResultKind::NotSaved(cause) => HubSaveNotice::NotSaved(cause.clone()),
        HubResultKind::SaveUnsure(reason) => HubSaveNotice::Unsure(*reason),
        HubResultKind::TooLarge(size) => HubSaveNotice::TooLarge(size.clone()),
        HubResultKind::SaveMoved(HubSaveMoved::Emptied) => HubSaveNotice::Emptied,
        HubResultKind::SaveMoved(HubSaveMoved::Changed) => HubSaveNotice::Conflict(diff()),
        _ => return None,
    })
}

impl HubAccount {
    /// 저장 화면에서 한 일을 접수한다. 화면이 있는 곳을 먼저 옮긴다.
    pub(super) fn serve_saves(&mut self, asks: &mut HubAsks, wake: &Wake) {
        if let Some(id) = asks.saw_save {
            self.saves.on_screen.take_if(|told| told.id == id);
        }
        if let Some(screen) = asks.leave_save {
            self.saves.on_screen.take_if(|told| told.screen == screen);
            self.saves.jobs.retain(|job| job.screen != screen);
        }
        if let Some(screen) = asks.cancel_save {
            let asking = |job: &SaveJob| matches!(job.step, Step::Asking);
            self.saves
                .jobs
                .retain(|job| job.screen != screen || !asking(job));
        }
        if let Some(screen) = asks.save_anyway {
            let asked = self.saves.jobs.iter_mut().find(|job| job.screen == screen);
            if let Some(job) = asked.filter(|job| matches!(job.step, Step::Asking)) {
                job.agreed = true;
                job.step = Step::Listing { tried: false };
            }
        }
        if let Some(ask) = asks.save.take() {
            self.start_save(ask);
        }
        self.advance_saves(wake);
    }

    pub(super) fn move_save_screen(&mut self, view: SaveScreen, wake: &Wake) {
        if self.saves.view == view {
            return;
        }
        self.saves.view = view;
        self.leave_blocked_saves(wake);
        if !self.saves.view.page {
            self.tell_later();
        }
    }

    /// 키 저장소를 기다리던 저장 가운데 화면을 떠난 것을 끝낸다.
    fn leave_blocked_saves(&mut self, wake: &Wake) {
        let left = |job: &SaveJob, view: &SaveScreen| {
            matches!(job.step, Step::Blocked) && view.place(job.screen) != Place::Seen
        };
        let view = self.saves.view;
        let gone: Vec<_> = self
            .saves
            .jobs
            .extract_if(.., |job| left(job, &view))
            .collect();
        for job in gone {
            self.conclude(&job, Ending::StoreLeft, None);
        }
        self.advance_saves(wake);
    }

    /// 페이지를 떠났다. 거기서 이미 본 말은 토스트로 되풀이하지 않는다.
    fn tell_later(&mut self) {
        let mut later = std::mem::take(&mut self.saves.later);
        for later in &mut later {
            let toast = later.toast.take().filter(|_| !self.was_told(later));
            let n = later.n;
            self.events
                .extend(toast.map(|title| HubEvent::SaveTold(title, n)));
        }
        self.saves.later = later;
    }

    /// 페이지에 남긴 결과를 사용자가 보았거나 닫았다. 아직 남기지 못했으면 거짓이다.
    fn was_told(&self, later: &Later) -> bool {
        later.result.is_some_and(|id| {
            let mut kept = self.state.results.iter();
            self.seen.results.contains(&id) || !kept.any(|result| result.id == id)
        })
    }

    fn start_save(&mut self, ask: SaveAsk) {
        let SaveAsk {
            screen,
            listed,
            n,
            form,
        } = ask;
        let slot = SlotId::new(n)
            .ok()
            .filter(|slot| listed.snapshot.to_save(*slot).is_some());
        let busy = self.saves.jobs.iter().any(|job| job.n == n) || self.state.clearing.contains(&n);
        let Some(slot) = slot.filter(|_| !busy && self.working_login().is_some()) else {
            self.saves.news.push((screen, SaveNews::Idle));
            return;
        };
        self.start_out_work();
        self.saves.on_screen = None;
        self.saves.count += 1;
        self.saves.jobs.push(SaveJob {
            number: self.saves.count,
            screen,
            slot,
            n,
            form,
            listed,
            made: None,
            agreed: false,
            step: Step::Listing { tried: false },
        });
    }

    /// 목록을 기다리는 저장을 할 수 있는 만큼 이어 간다.
    pub(super) fn advance_saves(&mut self, wake: &Wake) {
        let mut numbers: Vec<_> = self.saves.jobs.iter().map(|job| job.number).collect();
        numbers.retain(|number| self.is_listing(*number));
        for number in numbers {
            self.advance(number, wake);
        }
        self.show_saving();
    }

    fn is_listing(&self, number: u64) -> bool {
        let mut jobs = self.saves.jobs.iter();
        jobs.any(|job| job.number == number && matches!(job.step, Step::Listing { .. }))
    }

    fn advance(&mut self, number: u64, wake: &Wake) {
        // 로그아웃하는 동안에는 보내지 않는다. 로그아웃하지 못하면 이어 간다.
        if self.working_login().is_none() {
            return;
        }
        let Some(at) = self.saves.jobs.iter().position(|job| job.number == number) else {
            return;
        };
        let job = &mut self.saves.jobs[at];
        if self.state.slots == SlotsState::Loading {
            job.step = Step::Listing { tried: true };
            return;
        }
        let now = match &self.state.slots {
            SlotsState::Loaded(listed) if !self.saves.stale => listed.clone(),
            slots => {
                let Step::Listing { tried } = &mut job.step else {
                    return;
                };
                let tried = std::mem::replace(tried, true);
                match slots {
                    SlotsState::KeyStore(_) if tried => return self.block(at),
                    SlotsState::Failed(reason) if tried => {
                        let reason = hub_reason(*reason);
                        let job = self.saves.jobs.remove(at);
                        return self.conclude(&job, Ending::NotSaved(reason), None);
                    }
                    // 읽은 목록이 그사이 옛것이 됐으면 이미 한 번 읽었어도 다시 읽는다.
                    _ => return self.read_slots(wake),
                }
            }
        };
        self.go_on(at, now, wake);
    }

    fn block(&mut self, at: usize) {
        let job = &mut self.saves.jobs[at];
        if self.saves.view.place(job.screen) == Place::Seen {
            job.step = Step::Blocked;
            self.saves.news.push((job.screen, SaveNews::KeyStore));
        } else {
            let job = self.saves.jobs.remove(at);
            self.conclude(&job, Ending::StoreLeft, None);
        }
    }

    /// 화면이 보인 것과 같은 칸이면 만들거나 보낸다.
    fn go_on(&mut self, at: usize, now: Listed, wake: &Wake) {
        let mut job = self.saves.jobs.remove(at);
        let Some(ending) = job.compared(Sent::NotYet, &now.snapshot) else {
            return self.saves.news.push((job.screen, SaveNews::Close));
        };
        let target = now.snapshot.to_save(job.slot);
        let same = matches!(
            ending,
            Ending::Compared {
                change: SlotChange::Same,
                ..
            }
        );
        let (Some(target), true) = (target, same) else {
            return self.conclude(&job, ending, Some(&now));
        };
        job.listed = now;
        let Some(made) = job.made.as_mut().filter(|_| job.agreed) else {
            job.step = Step::Making;
            self.saves.makes.push(self.make(&job));
            self.saves.jobs.push(job);
            return;
        };
        let bytes = made.bytes.clone();
        job.step = Step::Sending;
        let (session, number) = (self.state.session, job.number);
        self.saves.jobs.push(job);
        if let Some(login) = self.working_login() {
            login.save(
                target,
                bytes,
                self.answer(wake, move |end| Answer::Saved(session, number, end)),
            );
        }
    }

    fn make(&self, job: &SaveJob) -> SlotMake {
        let document = match slot_in(&job.listed.snapshot, job.slot).map(|slot| &slot.shape) {
            Some(SlotShape::Open(document)) => Some(document.clone()),
            _ => None,
        };
        let some = |name: &str| (!name.trim().is_empty()).then(|| name.trim().to_owned());
        SlotMake {
            number: job.number,
            document,
            mode: job.form.mode,
            sections: SectionKind::ALL
                .iter()
                .copied()
                .filter(|kind| job.form.selected.contains(kind.name()))
                .collect(),
            device_name: some(&self.state.device_name),
            slot_name: some(&job.form.name),
        }
    }

    /// App이 다른 스레드에서 만들 것.
    pub(crate) fn take_makes(&mut self) -> Vec<SlotMake> {
        std::mem::take(&mut self.saves.makes)
    }

    pub(super) fn take_save_news(&mut self) -> Vec<(u64, SaveNews)> {
        std::mem::take(&mut self.saves.news)
    }

    /// 저장할 설정을 만드는 일이 끝났다. 그사이 버린 저장이면 결과도 버린다.
    pub(crate) fn slot_made(&mut self, number: u64, made: Made, wake: &Wake) {
        let making = |job: &SaveJob| job.number == number && matches!(job.step, Step::Making);
        let Some(at) = self.saves.jobs.iter().position(making) else {
            return;
        };
        let ending = match made {
            Made::Nothing => Ending::NotMade(HubNotSaved::Nothing),
            Made::Failed(words) => Ending::NotMade(HubNotSaved::NotMade(words)),
            Made::TooLarge(bytes) => Ending::TooLarge(size_words(bytes)),
            Made::LeftOut(ids) => {
                self.leave_out(at, ids);
                return self.show_saving();
            }
            Made::Ready(made) => {
                let job = &mut self.saves.jobs[at];
                let ask = question(job, &made);
                job.made = Some(made);
                let Some(ask) = ask else {
                    job.agreed = true;
                    job.step = Step::Listing { tried: false };
                    return self.advance_saves(wake);
                };
                if self.saves.view.place(job.screen) == Place::Gone {
                    let job = self.saves.jobs.remove(at);
                    self.conclude(&job, Ending::NotAsked, None);
                } else {
                    job.step = Step::Asking;
                    self.saves.news.push((job.screen, ask));
                }
                return self.advance_saves(wake);
            }
        };
        let job = self.saves.jobs.remove(at);
        self.conclude(&job, ending, None);
        self.show_saving();
    }

    /// 저장할 수 없는 섹션을 빼고 다시 확인하게 한다.
    fn leave_out(&mut self, at: usize, ids: Vec<String>) {
        let job = self.saves.jobs.remove(at);
        if self.saves.view.place(job.screen) == Place::Gone {
            return self.conclude(&job, Ending::NotAsked, None);
        }
        // 보기 전에 창이 닫히면 물을 것이 있었다고 말한다.
        let kind = HubResultKind::NotSaved(HubNotSaved::NotAsked);
        self.tell_screen(&job, kind, HubSaveNotice::LeftOut(ids), job.listed.clone());
    }

    fn tell_screen(
        &mut self,
        job: &SaveJob,
        kind: HubResultKind,
        notice: HubSaveNotice,
        listed: Listed,
    ) {
        self.results += 1;
        let id = self.results;
        self.saves.on_screen = Some(OnScreen {
            screen: job.screen,
            id,
            slot: job.slot,
            n: job.n,
            kind,
        });
        let news = SaveNews::Told {
            id,
            notice,
            listed: Box::new(listed),
        };
        self.saves.news.push((job.screen, news));
    }

    /// 끝난 저장을 화면이나 페이지에 알린다. `now`는 견준 목록이다.
    fn conclude(&mut self, job: &SaveJob, ending: Ending, now: Option<&Listed>) {
        let refusal = match &ending {
            Ending::Unread(refusal, _) => Some(*refusal),
            _ => None,
        };
        let place = self.saves.view.place(job.screen);
        let Told {
            screen,
            kind,
            toast,
            again,
        } = settle_save(ending, place, self.held.unknown_in(job.slot));
        let waits = match toast {
            Toast::None => None,
            Toast::Now(kind) => {
                let title = SaveTitle::of(&kind);
                self.events
                    .extend(title.map(|title| HubEvent::SaveTold(title, job.n)));
                None
            }
            Toast::WhenLeft(kind) => SaveTitle::of(&kind),
        };
        let mut result = None;
        if screen == Screen::Close {
            self.saves.news.push((job.screen, SaveNews::Close));
            if let Some(kind) = kind {
                result = Some(self.add_save_result(job.n, kind));
            }
        } else if let Some(kind) = kind {
            let listed = now.unwrap_or(&job.listed);
            let diff = || {
                differences(
                    slot_in(&job.listed.snapshot, job.slot),
                    slot_in(&listed.snapshot, job.slot),
                )
            };
            if let Some(notice) = notice(&kind, diff) {
                self.tell_screen(job, kind, notice, listed.clone());
            }
        }
        if let Some(refusal) = refusal.filter(|_| again) {
            self.saves.later.push(Later {
                refusal,
                shown: job.listed.snapshot.mark(),
                slot: job.slot,
                n: job.n,
                result,
                toast: waits,
            });
        }
    }

    fn add_save_result(&mut self, n: u8, kind: HubResultKind) -> u64 {
        self.add_result(Some(HubResultSlot { n, name: None }), kind);
        self.results
    }

    /// [`Login::save`](tasty_hub_account::Login::save)의 답.
    pub(super) fn saved(
        &mut self,
        session: u64,
        number: u64,
        finished: Finished<SaveEnd>,
        wake: &Wake,
    ) {
        if session != self.state.session {
            return;
        }
        let sent = |job: &SaveJob| job.number == number && matches!(job.step, Step::Sending);
        let Some(at) = self.saves.jobs.iter().position(sent) else {
            return;
        };
        let mut job = self.saves.jobs.remove(at);
        let Finished { end, read_again } = finished;
        // 저장하지 않은 것이 확실하고 바뀐 것도 보지 못했으면 지금 목록을 그대로 쓴다.
        if !matches!(end, SaveEnd::NotSaved(_) | SaveEnd::TooLarge) {
            self.saves.stale = true;
        }
        let refusal = Refusal::of(&end);
        // 까닭 없이 읽지 말라고 하는 것은 Hub가 기다리라고 했을 때뿐이다.
        let unread = match end {
            SaveEnd::Refused { reason, .. } => reason,
            _ => Reason::Busy,
        };
        let outdated = refusal.is_some() || matches!(end, SaveEnd::Saved { .. });
        match end {
            SaveEnd::Saved { record } => {
                for slot in self.touched(&job) {
                    self.held.changed(slot);
                }
                self.note_record(record);
                self.settle(wake);
                self.events.push(HubEvent::Saved(job.n));
                self.saves.news.push((job.screen, SaveNews::Close));
                if let Some(made) = job.made
                    && !(made.left_out.is_empty() && made.repaired.is_empty())
                {
                    let kind = HubResultKind::Saved {
                        left_out: made.left_out,
                        kept: made.kept,
                        repaired: made.repaired,
                    };
                    self.add_save_result(job.n, kind);
                }
            }
            SaveEnd::TooLarge => {
                let bytes = job.made.as_ref().map_or(0, |made| made.bytes.len());
                self.conclude(&job, Ending::TooLarge(size_words(bytes)), None);
            }
            SaveEnd::NotSaved(reason) => {
                self.conclude(&job, Ending::NotSaved(hub_reason(reason)), None);
            }
            SaveEnd::Unsure {
                reason,
                login_ended,
            } => {
                let reason = hub_reason(reason);
                if login_ended {
                    self.conclude(&job, Ending::UnsureExpired(reason), None);
                    self.save_not_known(&job);
                    return self.expire(wake);
                }
                self.conclude(&job, Ending::Unsure(reason), None);
                self.save_not_known(&job);
            }
            SaveEnd::LoginEnded => {
                self.conclude(&job, Ending::Expired, None);
                return self.expire(wake);
            }
            // 로그아웃하느라 버린 것일 수 있다. 로그아웃이 끝나면 어느 것인지 안다.
            SaveEnd::Dropped if self.state.sign_out == SignOutStep::Working => {
                self.saves.dropped.push(job);
            }
            SaveEnd::Dropped => self.save_dropped(&job),
            SaveEnd::Blocked
            | SaveEnd::KeysChanged { .. }
            | SaveEnd::Emptied
            | SaveEnd::Conflict
            | SaveEnd::NotSent
            | SaveEnd::Refused { .. } => {
                let login_ended = matches!(
                    end,
                    SaveEnd::KeysChanged { login_ended: true }
                        | SaveEnd::Refused {
                            login_ended: true,
                            ..
                        }
                );
                if !matches!(end, SaveEnd::NotSent | SaveEnd::Refused { .. }) {
                    self.save_not_known(&job);
                }
                if let Some(refusal) = refusal {
                    job.step = Step::Refused(refusal);
                    self.saves.jobs.push(job);
                }
                if login_ended {
                    return self.expire(wake);
                }
            }
        }
        self.settle(wake);
        if read_again {
            self.read_slots(wake);
        } else if outdated && self.state.slots != SlotsState::Loading {
            self.cannot_read_now(unread, wake);
        }
        self.advance_saves(wake);
    }

    /// 이 저장이 바꾸는 칸. 첫 저장은 모든 칸의 키를 정한다.
    fn touched(&self, job: &SaveJob) -> Vec<SlotId> {
        let first = job.listed.snapshot.sharing() == Some(tasty_hub_account::Sharing::Unused);
        if first {
            SlotId::ALL.to_vec()
        } else {
            vec![job.slot]
        }
    }

    fn save_not_known(&mut self, job: &SaveJob) {
        let sent = job.listed.snapshot.mark();
        for slot in self.touched(job) {
            self.held.not_known(Change::Save, slot, sent);
        }
    }

    /// 까닭 없이 끝난 저장.
    fn save_dropped(&mut self, job: &SaveJob) {
        self.conclude(job, Ending::Unsure(HubReason::Server), None);
        self.save_not_known(job);
    }

    /// 새 목록이 보인다.
    pub(super) fn saves_listed(&mut self, wake: &Wake) {
        self.saves.stale = false;
        let SlotsState::Loaded(now) = self.state.slots.clone() else {
            return;
        };
        self.decide_later(&now);
        let waiting = |job: &mut SaveJob| matches!(job.step, Step::Refused(_) | Step::Blocked);
        let jobs: Vec<_> = self.saves.jobs.extract_if(.., waiting).collect();
        for job in jobs {
            let sent = match job.step {
                Step::Refused(refusal) => refusal.sent(),
                _ => Sent::NotYet,
            };
            let Some(ending) = job.compared(sent, &now.snapshot) else {
                continue;
            };
            let same = matches!(
                ending,
                Ending::Compared {
                    change: SlotChange::Same,
                    locked: false,
                    ..
                }
            );
            // 키 저장소의 안내를 본 뒤다. 다시 누르기 전에는 보내지 않는다.
            let ending = if same && matches!(job.step, Step::Blocked) {
                Ending::NotMade(HubNotSaved::NotMade(None))
            } else {
                ending
            };
            self.conclude(&job, ending, Some(&now));
        }
        self.advance_saves(wake);
    }

    /// 거절된 뒤 읽지 못했던 저장의 말을 새 목록으로 다시 정한다. 토스트는 다시 내지 않는다.
    fn decide_later(&mut self, now: &Listed) {
        for later in std::mem::take(&mut self.saves.later) {
            let told = later.result;
            let mut kept = self.state.results.iter();
            if told.is_some_and(|id| !kept.any(|result| result.id == id)) {
                continue;
            }
            if let Some(id) = told {
                self.close_result(id);
            }
            let ending = compared(later.shown, later.refusal.sent(), &now.snapshot, later.slot);
            let unknown = self.held.unknown_in(later.slot);
            let kind = ending.and_then(|ending| settle_save(ending, Place::Gone, unknown).kind);
            if let Some(kind) = kind {
                self.add_save_result(later.n, kind);
            }
        }
    }

    /// 목록을 읽지 못했다.
    pub(super) fn saves_unread(&mut self, wake: &Wake) {
        let why = match self.state.slots {
            SlotsState::KeyStore(_) => Unread::KeyStore,
            _ => Unread::Other,
        };
        self.end_refused(why);
        if let SlotsState::Failed(reason) = self.state.slots {
            self.tell_untold();
            let blocked = |job: &mut SaveJob| matches!(job.step, Step::Blocked);
            let jobs: Vec<_> = self.saves.jobs.extract_if(.., blocked).collect();
            for job in jobs {
                self.conclude(&job, Ending::NotSaved(hub_reason(reason)), None);
            }
        }
        self.advance_saves(wake);
    }

    /// 키 저장소의 안내에 가려 두었던 말을 페이지에 남긴다.
    fn tell_untold(&mut self) {
        for mut later in std::mem::take(&mut self.saves.later) {
            if later.result.is_none() {
                let words = Ending::Unread(later.refusal, Unread::Other);
                let unknown = self.held.unknown_in(later.slot);
                let kind = settle_save(words, Place::Gone, unknown).kind;
                later.result = kind.map(|kind| self.add_save_result(later.n, kind));
            }
            self.saves.later.push(later);
        }
    }

    fn end_refused(&mut self, why: Unread) {
        let refused = |job: &mut SaveJob| matches!(job.step, Step::Refused(_));
        let jobs: Vec<_> = self.saves.jobs.extract_if(.., refused).collect();
        for job in jobs {
            if let Step::Refused(refusal) = job.step {
                self.conclude(&job, Ending::Unread(refusal, why), None);
            }
        }
    }

    /// 로그인이 만료됐다. 아직 답을 받지 못한 저장은 보내지 않은 것이다.
    pub(super) fn expire_saves(&mut self) {
        self.end_refused(Unread::Expired);
        for job in std::mem::take(&mut self.saves.jobs) {
            self.conclude(&job, Ending::Expired, None);
        }
        self.drop_unasked();
        self.leave_notice();
    }

    /// 다시 확인받지 못한 채 만료됐다. 창은 닫히지 않았으므로 답을 기다리던 저장처럼 끝낸다.
    fn drop_unasked(&mut self) {
        let not_asked = HubResultKind::NotSaved(HubNotSaved::NotAsked);
        let told = self.saves.on_screen.take_if(|told| told.kind == not_asked);
        let Some(told) = told else {
            return;
        };
        let place = self.saves.view.place(told.screen);
        let unknown = self.held.unknown_in(told.slot);
        if let Toast::Now(kind) = settle_save(Ending::Expired, place, unknown).toast {
            let title = SaveTitle::of(&kind);
            self.events
                .extend(title.map(|title| HubEvent::SaveTold(title, told.n)));
        }
    }

    /// 만료 페이지가 저장 칸이 그대로라고 하면 안 되는, 보지 않은 저장이 있다.
    pub(super) fn has_untold_saves(&self) -> bool {
        let seen = &self.seen.results;
        // 페이지에 남긴 것은 아래에서 결과로 센다.
        self.saves.later.iter().any(|later| later.result.is_none())
            || self.state.results.iter().any(|result| {
                let unsure = matches!(
                    result.kind,
                    HubResultKind::SaveMoved(_)
                        | HubResultKind::SaveUnsure(_)
                        | HubResultKind::NotSaved(HubNotSaved::Check)
                );
                unsure && !seen.contains(&result.id)
            })
    }

    /// 저장 화면의 알림을 보지 못한 채 화면이 사라졌다. 페이지에 남긴다.
    fn leave_notice(&mut self) {
        if let Some(told) = self.saves.on_screen.take() {
            self.add_save_result(told.n, told.kind);
        }
    }

    /// 설정 창이 닫혔다.
    pub(super) fn close_save_screen(&mut self) {
        self.saves.view = SaveScreen::default();
        self.saves.news.clear();
        self.tell_later();
        if let Some(told) = &self.saves.on_screen
            && told.kind == HubResultKind::NotSaved(HubNotSaved::NotAsked)
        {
            let ended = HubEvent::SaveTold(SaveTitle::NotSaved, told.n);
            self.events.push(ended);
        }
        self.leave_notice();
        let waits = |job: &mut SaveJob| !job.is_working();
        let jobs: Vec<_> = self.saves.jobs.extract_if(.., waits).collect();
        for job in jobs {
            let ending = match job.step {
                Step::Blocked => Ending::StoreLeft,
                _ => Ending::NotAsked,
            };
            self.conclude(&job, ending, None);
        }
        self.saves.news.clear();
        self.show_saving();
    }

    /// 앞 로그인의 저장을 버린다. 만든 문서와 고른 것도 함께 버린다.
    pub(super) fn drop_saves(&mut self) {
        self.saves.jobs.clear();
        self.saves.dropped.clear();
        self.saves.makes.clear();
        self.saves.news.clear();
        self.saves.on_screen = None;
        self.saves.stale = false;
        self.show_saving();
    }

    /// 다른 계정이거나 스스로 로그아웃했다.
    pub(super) fn forget_later_saves(&mut self) {
        self.saves.later.clear();
    }

    /// 로그아웃하지 못했다. 그동안 버려진 저장을 알리고 기다리던 저장을 잇는다.
    pub(super) fn resume_saves(&mut self, wake: &Wake) {
        for job in std::mem::take(&mut self.saves.dropped) {
            self.save_dropped(&job);
        }
        self.advance_saves(wake);
    }

    fn show_saving(&mut self) {
        let working = self.saves.jobs.iter().filter(|job| job.is_working());
        self.state.saving = working.map(|job| job.n).collect();
    }

    /// 지금 상태를 읽지 못한다. 옛 목록을 최신인 것처럼 두지 않는다.
    pub(super) fn cannot_read_now(&mut self, reason: Reason, wake: &Wake) {
        self.no_list_now(SlotsState::Failed(reason), wake);
    }

    /// 목록 자리에 `why`를 둔다. 맡겨 둔 읽기의 답은 버린다.
    pub(super) fn no_list_now(&mut self, why: SlotsState, wake: &Wake) {
        self.reads += 1;
        self.state.slots = why;
        self.tell_unsent();
        self.saves_unread(wake);
        self.keys_unread(wake);
    }
}

impl SaveScreen {
    fn place(self, screen: u64) -> Place {
        match (self.screen == Some(screen), self.page) {
            (true, true) => Place::Seen,
            (true, false) => Place::Away,
            (false, _) => Place::Gone,
        }
    }
}
