//! 저장 칸에 저장하고, 비우고, 받는다.
//!
//! 결과를 나누는 함수는 값만 본다. 어느 것이든 위에서부터 처음 맞는 갈래 하나다. 스스로 다시 보내는 쓰기는 첫 저장을 한 번
//! 다시 만드는 것뿐이고, 그때는 세 칸이 모두 쓴 적 없는 빈 칸이라 사용자가 보지 못한 내용을 덮을 수 없다.

use std::fmt;
use std::sync::Arc;

use tasty_account_doc::Document;
use tasty_account_envelope::{
    AccountId, AccountSnapshot, DeviceRecord, Error, Generation, KeyChange, KeyEpoch,
    MAX_DOCUMENT_LEN, Mode, NewMode, OsRandom, SlotSnapshot, first_write, seal_slot,
};
use tasty_account_hub::{
    ClearOutcome, KeyStateChange, KeyStateCommit, KeyStateOutcome, SaveOutcome, SettingsOverview,
    SetupError, SlotContent, SlotId, SlotReplacement, SlotSave, SlotSummary, UnconfirmedKind, Uuid,
    Value,
};

use crate::account::Login;
use crate::local::RecordWrite;
use crate::request::{Failed, Reason, RequestError};
use crate::shown::{Outdated, Scope};
use crate::snapshot::{
    ReadError, SlotShape, Snapshot, load, matches_content, number, read_document, unseal,
};
use crate::standing::{Seen, at, generation, judge, only, slot_is_older};
use crate::work::{Dropped, Finished, Late, Work};

/// 보고 확인한 상태와 저장할 칸. [`Snapshot::to_save`]가 준다.
#[derive(Debug, Clone)]
pub struct SaveTarget {
    snapshot: Snapshot,
    slot: SlotId,
}

/// 보고 확인한 상태와 비울 칸. [`Snapshot::to_clear`]가 준다.
#[derive(Debug, Clone)]
pub struct ClearTarget {
    snapshot: Snapshot,
    slot: SlotId,
}

/// 받을 칸. [`Snapshot::to_fetch`]가 준다.
#[derive(Debug, Clone)]
pub struct FetchTarget {
    snapshot: Snapshot,
    slot: SlotId,
}

impl Snapshot {
    /// 잠겼거나 막혔으면 `None`이다.
    pub fn to_save(&self, slot: SlotId) -> Option<SaveTarget> {
        let open = !self.standing().blocks(slot) && self.access().key().is_some();
        open.then(|| SaveTarget {
            snapshot: self.clone(),
            slot,
        })
    }

    /// 막혔거나 비울 것이 없으면 `None`이다. 잠긴 칸은 비울 수 있다.
    pub fn to_clear(&self, slot: SlotId) -> Option<ClearTarget> {
        let full = !self.standing().blocks(slot) && self.content(slot).payload.is_some();
        full.then(|| ClearTarget {
            snapshot: self.clone(),
            slot,
        })
    }

    /// 내용을 읽을 수 있는 칸에만 있다.
    pub fn to_fetch(&self, slot: SlotId) -> Option<FetchTarget> {
        let shape = &self.slots()?[at(slot)].shape;
        matches!(shape, SlotShape::Open(_)).then(|| FetchTarget {
            snapshot: self.clone(),
            slot,
        })
    }
}

/// [`Login::save`]의 결과.
///
/// `login_ended`가 참이면 로그인도 만료됐고, 저장했는지는 여전히 모른다. [`SaveEnd::LoginEnded`]는 바뀐 것이 없다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveEnd {
    /// `record`는 새 세대를 기록 파일에 적었는지다.
    Saved { record: RecordWrite },
    /// 문서가 4 MiB보다 크다. 보내지 않았다.
    TooLarge,
    /// 확실히 저장하지 않았다.
    NotSaved(Reason),
    /// 저장됐는지 모른다. 칸은 그대로거나 읽지 못했다.
    Unsure { reason: Reason, login_ended: bool },
    /// Hub가 준 상태가 이 기기가 본 것보다 옛것이거나 읽을 수 없다. 저장 칸을 다시 읽으면 어느 것인지 나온다.
    Blocked,
    /// 암호가 바뀌거나 켜지거나 꺼졌다. 앞선 시도가 칸에 닿았는지는 모른다. `login_ended`가 참이면 로그인도 만료됐다.
    KeysChanged { login_ended: bool },
    /// 다른 기기가 먼저 칸을 비웠다.
    Emptied,
    /// 다른 기기가 먼저 저장했다.
    Conflict,
    /// 이 상태를 읽은 뒤 앞선 답에서 다른 상태를 보아 보내지 않았다. Hub가 거절한 것이 아니다. 다시 읽으면 처음과 같을 수도
    /// 있다.
    NotSent,
    /// Hub가 거절했는데 다시 읽지 못했다. 응답을 잃은 적이 없으므로 저장하지 않은 것은 확실하지만, 무엇이 바뀌었는지는
    /// 말할 수 없다. `reason`은 거절된 까닭이 아니라 다시 읽지
    /// 못한 까닭이다. [`Reason::Busy`]는 Hub가 기다리라고 했을 때만이다.
    Refused { reason: Reason, login_ended: bool },
    /// 로그인이 만료됐다. 바뀐 것이 없다.
    LoginEnded,
    /// 로그아웃했거나 로그인이 바뀌었거나 끝까지 하지 못해 버렸다. 알릴 것이 없다.
    Dropped,
}

/// [`Login::clear`]의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClearEnd {
    Cleared {
        record: RecordWrite,
    },
    /// 비우지 못했다. `unsure`가 참이면 비웠는지 모른다. 응답을 잃은 뒤 읽은 칸이 그대로여도 요청이 늦게 적용될 수 있으므로
    /// 참이다. 그때 `login_ended`가 참이면 로그인도 만료됐다.
    Failed {
        reason: Reason,
        unsure: bool,
        login_ended: bool,
    },
    /// [`SaveEnd::Blocked`]와 같다.
    Blocked,
    /// 그사이 바뀌어 비우지 않았다.
    Conflict,
    /// [`SaveEnd::NotSent`]와 같다.
    NotSent,
    /// 그사이 바뀌었다. 비운 뒤에 바뀌었을 수도 있다.
    ConflictUnsure,
    /// [`SaveEnd::Refused`]와 같다.
    Refused {
        reason: Reason,
        login_ended: bool,
    },
    /// 로그인이 만료됐다. 바뀐 것이 없다.
    LoginEnded,
    /// 알릴 것이 없다.
    Dropped,
}

/// [`Login::fetch`]의 결과.
#[derive(Clone)]
pub enum FetchEnd {
    Fetched(Arc<Document>),
    /// 칸이 달라져 있어 처음부터 다시 읽었다. 누른 칸의 내용은 주지 않는다.
    Moved(Snapshot),
    Failed(ReadError),
}

/// 설정의 내용은 뺀다.
impl fmt::Debug for FetchEnd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fetched(_) => f.write_str("Fetched(..)"),
            Self::Moved(snapshot) => f.debug_tuple("Moved").field(snapshot).finish(),
            Self::Failed(error) => f.debug_tuple("Failed").field(error).finish(),
        }
    }
}

impl Dropped for SaveEnd {
    fn dropped() -> Self {
        Self::Dropped
    }
}

impl Dropped for ClearEnd {
    fn dropped() -> Self {
        Self::Dropped
    }
}

impl Dropped for FetchEnd {
    fn dropped() -> Self {
        Self::Failed(ReadError::Dropped)
    }
}

impl Login {
    /// `document`를 저장한다. 사용자가 본 상태에서 바뀌었으면 Hub가 거절하고, 다시 보내지 않는다.
    pub fn save(
        &self,
        target: SaveTarget,
        document: Vec<u8>,
        done: impl FnOnce(Finished<SaveEnd>) + Send + 'static,
    ) {
        self.submit(target.snapshot.work(), done, move |work| {
            let end = if document.len() > MAX_DOCUMENT_LEN {
                SaveEnd::TooLarge
            } else if target.snapshot.key_state().is_none() {
                save_first(work, &target, &document)?
            } else {
                save(work, &target, &document)?
            };
            let end = match end {
                SaveEnd::Refused {
                    reason,
                    login_ended,
                } => SaveEnd::Refused {
                    reason: work.unread(reason),
                    login_ended,
                },
                end => end,
            };
            Ok(work.finish(end))
        });
    }

    /// 칸을 비운다. 사용자의 확인을 받고 부른다.
    pub fn clear(
        &self,
        target: ClearTarget,
        done: impl FnOnce(Finished<ClearEnd>) + Send + 'static,
    ) {
        self.submit(target.snapshot.work(), done, move |work| {
            let end = match clear(work, &target.snapshot, target.slot)? {
                ClearEnd::Refused {
                    reason,
                    login_ended,
                } => ClearEnd::Refused {
                    reason: work.unread(reason),
                    login_ended,
                },
                end => end,
            };
            Ok(work.finish(end))
        });
    }

    /// 칸을 다시 읽어 문서를 받는다. 아직 시작하지 않은 앞의 받기는 버린다.
    pub fn fetch(&self, target: FetchTarget, done: impl FnOnce(FetchEnd) + Send + 'static) {
        let turn = self.next_fetch();
        let login = self.clone();
        self.submit(target.snapshot.work(), done, move |work| {
            if login.is_last_fetch(turn) {
                fetch(work, &target)
            } else {
                Err(Late)
            }
        });
    }
}

/// 칸 하나에 보낸 것.
#[derive(Debug, Clone, Copy)]
struct Sent {
    slot: SlotId,
    generation: u64,
    key_epoch: u64,
}

impl Sent {
    fn of(content: &SlotContent) -> Self {
        Self {
            slot: content.slot,
            generation: content.generation,
            key_epoch: content.key_epoch,
        }
    }
}

const CONTRADICTION: &str = "the Tasty Hub refused a request although nothing changed";

fn save(work: &mut Work<'_>, target: &SaveTarget, document: &[u8]) -> Result<SaveEnd, Late> {
    let snapshot = &target.snapshot;
    let sent = Sent::of(snapshot.content(target.slot));
    let save = match seal(snapshot, target.slot, document) {
        Ok(save) => save,
        Err(end) => return Ok(end),
    };
    let result = match work.write(snapshot.basis(), Scope::Slot(target.slot), |session| {
        session.save_slot(&save)
    })? {
        Ok(result) => result,
        Err(Outdated) => return Ok(SaveEnd::NotSent),
    };
    let result = result.map_err(|error| RequestError::from(&error));
    let record = work.device_record(snapshot.account_id())?;
    match sort_save(&result, sent, record.as_ref()) {
        Ok(generation) => Ok(SaveEnd::Saved {
            record: work.raise_slot(snapshot.account_id(), target.slot, generation)?,
        }),
        Err(end) => Ok(end),
    }
}

/// 요청의 모든 값이 `snapshot` 하나에서 나온다.
fn seal(snapshot: &Snapshot, slot: SlotId, document: &[u8]) -> Result<SlotSave, SaveEnd> {
    let not_saved = SaveEnd::NotSaved(Reason::Server);
    let (Some(key), Some(context)) = (snapshot.access().key(), snapshot.context(slot)) else {
        return Err(not_saved);
    };
    let content = snapshot.content(slot);
    let sealed = context
        .next_save()
        .and_then(|next| seal_slot(key, &next, document, &mut OsRandom));
    let payload = match sealed {
        Ok(payload) => payload,
        Err(Error::DocumentTooLarge) => return Err(SaveEnd::TooLarge),
        Err(error) => {
            tracing::warn!("could not seal a slot: {error}");
            return Err(not_saved);
        }
    };
    let account = snapshot.account_id();
    SlotSave::new(
        account,
        slot,
        content.generation,
        content.key_epoch,
        payload,
    )
    .map_err(|error| {
        tracing::warn!("could not prepare a save: {error}");
        not_saved
    })
}

/// 저장됐으면 칸의 세대.
fn sort_save(
    result: &Result<SaveOutcome, RequestError>,
    sent: Sent,
    record: Option<&DeviceRecord>,
) -> Result<u64, SaveEnd> {
    let older = |content: &SlotContent| {
        slot_is_older(record, sent.slot, content.key_epoch, content.generation)
    };
    let contradiction = || {
        tracing::warn!("{CONTRADICTION}");
        SaveEnd::Unsure {
            reason: Reason::Server,
            login_ended: false,
        }
    };
    match result {
        Err(error) => Err(failed_save(error.sort())),
        Ok(SaveOutcome::Saved {
            observed: Some(current),
            ..
        }) if older(current) => Err(SaveEnd::Blocked),
        Ok(SaveOutcome::Saved {
            generation,
            observed,
        }) => {
            let read = observed.as_ref().map_or(0, |current| current.generation);
            Ok(read.max(*generation))
        }
        Ok(SaveOutcome::SlotChanged { current }) => Err(if older(current) {
            SaveEnd::Blocked
        } else if current.key_epoch > sent.key_epoch {
            SaveEnd::KeysChanged { login_ended: false }
        } else if current.generation == sent.generation {
            contradiction()
        } else if current.payload.is_none() {
            SaveEnd::Emptied
        } else {
            SaveEnd::Conflict
        }),
        Ok(SaveOutcome::KeyStateChanged { current }) => {
            Err(if judge(record, &Seen::of(current)).blocks(sent.slot) {
                SaveEnd::Blocked
            } else if current.key_epoch() > sent.key_epoch {
                SaveEnd::KeysChanged { login_ended: false }
            } else {
                contradiction()
            })
        }
    }
}

/// 결과를 확인하지 못한 쓰기가 응답을 잃지 않고 거절된 것인지. 그러면 적용되지 않은 것은 확실하다.
fn is_refused(kind: UnconfirmedKind) -> bool {
    matches!(
        kind,
        UnconfirmedKind::AccountConflict | UnconfirmedKind::SlotConflict
    )
}

fn failed_save(failed: Failed) -> SaveEnd {
    match failed {
        Failed::LoginEnded => SaveEnd::LoginEnded,
        Failed::Nothing(reason) => SaveEnd::NotSaved(reason),
        Failed::Unconfirmed {
            kind,
            reason,
            login_ended,
        } if is_refused(kind) => SaveEnd::Refused {
            reason,
            login_ended,
        },
        Failed::Unconfirmed {
            reason,
            login_ended,
            ..
        } => SaveEnd::Unsure {
            reason,
            login_ended,
        },
    }
}

/// 첫 저장이 지금까지 겪은 것.
#[derive(Debug, Clone, Copy, Default)]
struct FirstSave {
    /// 이미 한 번 다시 만들었다.
    rebuilt: bool,
    /// 적용됐을 수 있는 전송이 있었다.
    lost: bool,
    /// 읽어서 확인해도 된다.
    may_confirm: bool,
    /// 마지막 실패의 까닭.
    reason: Option<Reason>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FirstStep {
    Saved,
    Rebuild,
    Confirm,
    End(SaveEnd),
}

/// 키 상태가 없는 계정의 첫 저장. 키 상태와 세 칸을 한 요청으로 만든다.
fn save_first(work: &mut Work<'_>, target: &SaveTarget, document: &[u8]) -> Result<SaveEnd, Late> {
    let snapshot = &target.snapshot;
    let account = snapshot.account_id();
    let generations = snapshot.contents().each_ref().map(|slot| slot.generation);
    let first = first_change(
        account,
        snapshot.revision(),
        generations,
        target.slot,
        document,
    );
    let mut change = match first {
        Ok(change) => change,
        Err(error) => {
            tracing::warn!("could not prepare the first save: {error}");
            return Ok(SaveEnd::NotSaved(Reason::Server));
        }
    };
    let mut so_far = FirstSave::default();
    let mut result = match work.write(snapshot.basis(), Scope::Account, |session| {
        session.replace_key_state(&change)
    })? {
        Ok(result) => result,
        Err(Outdated) => return Ok(SaveEnd::NotSent),
    };
    loop {
        let sorted = result.map_err(|error| RequestError::from(&error));
        so_far.note(&sorted);
        so_far.may_confirm = work.may_confirm();
        let next = match &sorted {
            Ok(KeyStateOutcome::Superseded { current, .. }) if current.key_state.is_none() => {
                rebuild(account, current, target.slot, document)
            }
            _ => None,
        };
        result = match (sort_first(&sorted, so_far, next.is_some()), next) {
            (FirstStep::Saved, _) => {
                return Ok(SaveEnd::Saved {
                    record: raise_committed(work, account, &sorted)?,
                });
            }
            (FirstStep::Rebuild, Some(next)) => {
                change = next;
                so_far.rebuilt = true;
                // 새로 만든 것의 바탕은 방금 받은 답이다.
                let basis = work.basis();
                match work.write(&basis, Scope::Account, |session| {
                    session.replace_key_state(&change)
                })? {
                    Ok(result) => result,
                    Err(Outdated) => return Ok(SaveEnd::NotSent),
                }
            }
            (FirstStep::Confirm, _) => {
                work.note_confirming();
                let read = work.read(|session| session.confirm_key_state(&change))?;
                if read.is_err() {
                    work.hold();
                }
                read
            }
            (FirstStep::End(end), _) => return Ok(end),
            (FirstStep::Rebuild, None) => return Ok(SaveEnd::NotSaved(Reason::Server)),
        };
    }
}

impl FirstSave {
    fn note(&mut self, result: &Result<KeyStateOutcome, RequestError>) {
        self.lost |= may_have_applied(result);
        if let Err(error) = result {
            self.reason = Some(error.reason());
        }
    }
}

/// 이 쓰기가 적용됐을 수 있는데 성공으로 끝나지 않았다. 한 번 보낸 것이 계정이 맞지 않아 거절됐으면 적용되지 않은 것이다.
pub(crate) fn may_have_applied(result: &Result<KeyStateOutcome, RequestError>) -> bool {
    match result {
        Ok(KeyStateOutcome::Committed { .. }) => false,
        Ok(KeyStateOutcome::Superseded { maybe_applied, .. }) => *maybe_applied,
        Err(error) => matches!(
            error.sort(),
            Failed::Unconfirmed { kind, .. } if kind != UnconfirmedKind::AccountConflict
        ),
    }
}

/// `accepts`는 새 상태로 첫 저장을 다시 만들 수 있는지다.
fn sort_first(
    result: &Result<KeyStateOutcome, RequestError>,
    so_far: FirstSave,
    accepts: bool,
) -> FirstStep {
    let unsure = |login_ended| {
        FirstStep::End(SaveEnd::Unsure {
            reason: so_far.reason.unwrap_or(Reason::Server),
            login_ended,
        })
    };
    let changed = |login_ended| FirstStep::End(SaveEnd::KeysChanged { login_ended });
    match result {
        Ok(KeyStateOutcome::Committed { .. }) => FirstStep::Saved,
        Ok(KeyStateOutcome::Superseded { current, .. }) => {
            if current.key_state.is_some() {
                changed(false)
            } else if so_far.lost {
                unsure(false)
            } else if so_far.rebuilt {
                changed(false)
            } else if accepts {
                FirstStep::Rebuild
            } else {
                FirstStep::End(SaveEnd::NotSaved(Reason::Server))
            }
        }
        Err(error) => match error.sort() {
            Failed::Unconfirmed {
                kind: UnconfirmedKind::AccountConflict,
                login_ended,
                ..
            } if so_far.rebuilt => changed(login_ended),
            Failed::Unconfirmed { kind, .. }
                if kind != UnconfirmedKind::AccountConflict && so_far.may_confirm =>
            {
                FirstStep::Confirm
            }
            failed => FirstStep::End(failed_save(failed)),
        },
    }
}

fn rebuild(
    account: Uuid,
    current: &SettingsOverview,
    slot: SlotId,
    document: &[u8],
) -> Option<KeyStateChange> {
    // 내용이 있는 칸은 라이브러리가 첫 저장으로 받아들이지 않는다. 목록에는 내용이 없으므로 여기서 거른다.
    let empty = |summary: &SlotSummary| summary.empty;
    let generations = current.slots.each_ref().map(|summary| summary.generation);
    current
        .slots
        .iter()
        .all(empty)
        .then(|| {
            first_change(
                account,
                current.account_revision,
                generations,
                slot,
                document,
            )
        })?
        .ok()
}

/// 저장하지 않은 계정의 상태에서 만든다. 쓴 적이 있는 칸이 있으면 라이브러리가 거절한다.
fn first_change(
    account: Uuid,
    revision: u64,
    generations: [u64; 3],
    slot: SlotId,
    document: &[u8],
) -> Result<KeyStateChange, PrepareError> {
    let state = AccountSnapshot {
        account_id: AccountId::from_bytes(account.into_bytes()),
        key_state: None,
        slots: generations.map(|value| SlotSnapshot {
            generation: generation(value),
            payload: None,
        }),
    };
    let slot = number(slot);
    let change = first_write(&state, NewMode::Plain, slot, document, &mut OsRandom)?;
    to_request(account, revision, &change)
}

/// 키 상태를 바꾸는 요청을 만들지 못한 까닭.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PrepareError {
    #[error(transparent)]
    Envelope(#[from] Error),
    #[error(transparent)]
    Setup(#[from] SetupError),
    #[error("the new key state is not JSON")]
    Json(#[from] serde_json::Error),
}

pub(crate) fn to_request(
    account: Uuid,
    revision: u64,
    change: &KeyChange,
) -> Result<KeyStateChange, PrepareError> {
    let state: Value = serde_json::from_str(&change.key_state.to_json())?;
    let slots = change.slots.each_ref().map(|slot| SlotReplacement {
        expected_generation: slot.expected_generation.get(),
        payload: slot.payload.clone(),
    });
    Ok(KeyStateChange::new(account, revision, state, slots)?)
}

/// 키 상태를 바꾼 뒤 기억할 칸의 세대. 다시 읽은 것이 있으면 큰 쪽을 쓴다.
pub(crate) fn committed_generations(
    commit: &KeyStateCommit,
    observed: Option<&SettingsOverview>,
) -> [Option<Generation>; 3] {
    let made = commit.generations.map(|value| Some(generation(value)));
    let Some(overview) = observed else {
        return made;
    };
    let read = Seen::of(overview).generations;
    std::array::from_fn(|at| made[at].max(Some(read[at])))
}

/// 첫 저장이 만든 세대로 기록을 올린다.
fn raise_committed(
    work: &Work<'_>,
    account: Uuid,
    result: &Result<KeyStateOutcome, RequestError>,
) -> Result<RecordWrite, Late> {
    let Ok(KeyStateOutcome::Committed { commit, observed }) = result else {
        return Err(Late);
    };
    let epoch = KeyEpoch::new(commit.key_epoch).map_err(|_| Late)?;
    let generations = committed_generations(commit, observed.as_ref());
    let raised = work
        .local()
        .raise(work.work, account, Some((Mode::Plain, epoch)), generations);
    raised.wait().map_err(|_| Late)?.map_err(|_| Late)
}

impl Work<'_> {
    pub(crate) fn device_record(&self, account: Uuid) -> Result<Option<DeviceRecord>, Late> {
        let read = self.local().device_record(account).wait();
        read.map_err(|_| Late)?.map_err(|_| Late)
    }

    fn raise_slot(&self, account: Uuid, slot: SlotId, value: u64) -> Result<RecordWrite, Late> {
        let generations = only(slot, generation(value));
        let raised = self.local().raise(self.work, account, None, generations);
        raised.wait().map_err(|_| Late)?.map_err(|_| Late)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ClearStep {
    /// 비운 칸의 세대.
    Cleared(u64),
    /// 목록을 읽어 비웠는지 본다.
    Read,
    End(ClearEnd),
}

/// 비우고, 비웠는지 모르면 한 번만 읽어 본다.
pub(crate) fn clear(
    work: &mut Work<'_>,
    snapshot: &Snapshot,
    slot: SlotId,
) -> Result<ClearEnd, Late> {
    let sent = Sent::of(snapshot.content(slot));
    let account = snapshot.account_id();
    let record = work.device_record(account)?;
    work.note_clearing(slot, sent.generation);
    let result = match work.write(snapshot.basis(), Scope::Slot(slot), |session| {
        session.clear_slot(slot, sent.generation)
    })? {
        Ok(result) => result,
        Err(Outdated) => return Ok(ClearEnd::NotSent),
    };
    let result = result.map_err(|error| RequestError::from(&error));
    let mut step = sort_clear(&result, sent, record.as_ref(), work.may_confirm());
    if step == ClearStep::Read {
        work.note_confirming();
        let failed = match &result {
            Err(error) => error.sort(),
            Ok(_) => Failed::Nothing(Reason::Server),
        };
        step = match work.overview()? {
            Ok(current) => sort_read_clear(&current, &failed, sent, record.as_ref()),
            // 이어서 읽는 것은 막지 않는다. 읽은 목록이나 읽지 못한 까닭이 화면을 정한다.
            Err(error) if matches!(failed, Failed::Unconfirmed { kind, .. } if is_refused(kind)) => {
                ClearStep::End(ClearEnd::Refused {
                    reason: RequestError::from(&error).reason(),
                    login_ended: work.login_ended(),
                })
            }
            Err(_) => {
                // 비웠는지는 여전히 모르므로 처음 까닭을 알린다.
                work.hold();
                ClearStep::End(ClearEnd::Failed {
                    reason: failed.reason(),
                    unsure: true,
                    login_ended: work.login_ended(),
                })
            }
        };
    }
    match step {
        ClearStep::Cleared(value) => Ok(ClearEnd::Cleared {
            record: work.raise_slot(account, slot, value)?,
        }),
        ClearStep::End(end) => Ok(end),
        ClearStep::Read => Err(Late),
    }
}

/// 비우려던 칸과 키 세대가 보낼 때와 같은지. 계정 리비전은 다른 칸만 바뀌어도 오르므로 보지 않는다.
fn is_untouched(current: &SettingsOverview, sent: Sent) -> bool {
    current.slot(sent.slot).generation == sent.generation && current.key_epoch() == sent.key_epoch
}

fn is_cleared(current: &SettingsOverview, sent: Sent) -> bool {
    let summary = current.slot(sent.slot);
    summary.empty && summary.generation.checked_sub(1) == Some(sent.generation)
}

fn not_cleared(reason: Reason, unsure: bool) -> ClearStep {
    ClearStep::End(ClearEnd::Failed {
        reason,
        unsure,
        login_ended: false,
    })
}

fn sort_clear(
    result: &Result<ClearOutcome, RequestError>,
    sent: Sent,
    record: Option<&DeviceRecord>,
    may_read: bool,
) -> ClearStep {
    let blocked = |current: &SettingsOverview| judge(record, &Seen::of(current)).blocks(sent.slot);
    match result {
        Ok(
            ClearOutcome::Cleared {
                observed: Some(current),
                ..
            }
            | ClearOutcome::Changed { current, .. },
        ) if blocked(current) => ClearStep::End(ClearEnd::Blocked),
        Ok(ClearOutcome::Cleared { generation, .. }) => ClearStep::Cleared(*generation),
        Ok(ClearOutcome::Changed {
            current,
            maybe_applied,
        }) => {
            if is_cleared(current, sent) {
                tracing::warn!("{CONTRADICTION}");
                not_cleared(Reason::Server, true)
            } else if is_untouched(current, sent) {
                not_cleared(Reason::Server, *maybe_applied)
            } else if *maybe_applied {
                ClearStep::End(ClearEnd::ConflictUnsure)
            } else {
                ClearStep::End(ClearEnd::Conflict)
            }
        }
        Err(error) => match error.sort() {
            Failed::LoginEnded => ClearStep::End(ClearEnd::LoginEnded),
            Failed::Nothing(reason) => not_cleared(reason, false),
            Failed::Unconfirmed { .. } if may_read => ClearStep::Read,
            Failed::Unconfirmed {
                kind,
                reason,
                login_ended,
            } if is_refused(kind) => ClearStep::End(ClearEnd::Refused {
                reason,
                login_ended,
            }),
            Failed::Unconfirmed {
                reason,
                login_ended,
                ..
            } => ClearStep::End(ClearEnd::Failed {
                reason,
                unsure: true,
                login_ended,
            }),
        },
    }
}

/// 비웠는지 몰라 목록을 읽은 뒤.
fn sort_read_clear(
    current: &SettingsOverview,
    failed: &Failed,
    sent: Sent,
    record: Option<&DeviceRecord>,
) -> ClearStep {
    let kind = match failed {
        Failed::Unconfirmed { kind, .. } => Some(*kind),
        _ => None,
    };
    if judge(record, &Seen::of(current)).blocks(sent.slot) {
        ClearStep::End(ClearEnd::Blocked)
    } else if kind == Some(UnconfirmedKind::AccountConflict) {
        // 키 상태가 있는 계정에서는 비우기가 이렇게 거절되지 않는다.
        tracing::warn!("{CONTRADICTION}");
        not_cleared(Reason::Server, true)
    } else if is_cleared(current, sent) {
        ClearStep::Cleared(current.slot(sent.slot).generation)
    } else if is_untouched(current, sent) {
        // 응답을 잃은 요청은 이 읽기 뒤에 적용될 수도 있다.
        not_cleared(failed.reason(), !kind.is_some_and(is_refused))
    } else if kind == Some(UnconfirmedKind::SlotConflict) {
        ClearStep::End(ClearEnd::Conflict)
    } else {
        ClearStep::End(ClearEnd::ConflictUnsure)
    }
}

/// 누른 칸을 다시 읽는다. 보여 준 것과 다르면 목록부터 새로 읽는다.
fn fetch(work: &mut Work<'_>, target: &FetchTarget) -> Result<FetchEnd, Late> {
    let snapshot = &target.snapshot;
    let content = match work.read(|session| session.read_slot(target.slot))? {
        Ok(content) => content,
        Err(error) => {
            let error = RequestError::from(&error);
            return Ok(FetchEnd::Failed(ReadError::Request(error)));
        }
    };
    let record = work.device_record(snapshot.account_id())?;
    let older = slot_is_older(
        record.as_ref(),
        target.slot,
        content.key_epoch,
        content.generation,
    );
    if !older
        && matches_content(snapshot.content(target.slot), &content)
        && let Some(document) = open(snapshot, target.slot, &content)
    {
        return Ok(FetchEnd::Fetched(document));
    }
    // 목록부터 다시 읽는 것이 이 작업의 한 번이다. 그 읽기가 또 어긋나면 거기서 끝낸다.
    work.take_reread();
    Ok(match load(work, &[])? {
        Ok(snapshot) => FetchEnd::Moved(snapshot),
        Err(error) => FetchEnd::Failed(error),
    })
}

fn open(snapshot: &Snapshot, slot: SlotId, content: &SlotContent) -> Option<Arc<Document>> {
    let context = snapshot.context(slot)?;
    let opened = unseal(snapshot.access(), &context, content.payload.as_deref()?);
    match read_document(&opened.ok()?) {
        SlotShape::Open(document) => Some(document),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
