//! 공유 암호를 켜고, 바꾸고, 끄고, 되찾는다.
//!
//! 여섯 작업이 모두 키 상태와 세 칸을 한 요청으로 바꾼다. 확인을 마친 뒤에만 손상된 칸을 비우고, 모든 칸이 열릴 때만
//! 변경을 보낸다. 한 번 보낸 변경은 다시 보내지 않고, 결과를 모르면 읽어서 확인만 한다.
//!
//! 새 복구 키는 Hub가 변경을 확정했을 때만 [`ChangeEnd::Committed`]로 나간다. 그 밖의 결과에서는 꺼낼 수 없고, 버려질 때
//! 지워진다.

use std::fmt;
use std::sync::Arc;

use tasty_account_envelope::{
    AccountId, AccountSnapshot, DataKey, DeviceRecord, Error, KeyChange, KeyEpoch, Mode, NewMode,
    OsRandom, Password, RecoveryKey, SlotSnapshot, change_password, disable_password,
    enable_password, renew_recovery_key, start_over,
};
use tasty_account_hub::{AccountProfile, KeyStateChange, KeyStateOutcome, SlotId, Uuid};

use crate::account::Login;
use crate::local::{Kept, KeyStateHash, Reply};
use crate::request::{Failed, Reason, RequestError};
use crate::shown::{Outdated, Scope};
use crate::slots::{ClearEnd, clear, committed_generations, may_have_applied, to_request};
use crate::snapshot::{Access, Sealed, Sharing, Snapshot, load, unseal};
use crate::standing::{Block, Seen, generation, judge, raise};
use crate::work::{Dropped, Finished, Late, Work};

/// 새로 정할 공유 암호. 길이와 두 번 입력의 일치를 본 것이다.
#[derive(Debug)]
pub struct NewPassword(Password);

/// 새 공유 암호로 쓸 수 없는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewPasswordProblem {
    TooShort,
    Differ,
}

impl NewPassword {
    pub fn check(first: &str, second: &str) -> Result<Self, NewPasswordProblem> {
        let password = Password::new(first);
        if password.check_new().is_err() {
            Err(NewPasswordProblem::TooShort)
        } else if first != second {
            Err(NewPasswordProblem::Differ)
        } else {
            Ok(Self(password))
        }
    }
}

/// 공유 암호의 작업.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyTask {
    Enable,
    Change,
    /// 새 복구 키를 만든다. 암호는 그대로다.
    Renew,
    Disable,
    /// 복구 키로 열고 새 암호를 정한다.
    Recover,
    /// 풀지 않고 세 칸을 비우고 암호를 끈다.
    StartOver,
}

/// 작업과 그 입력.
enum Task {
    Enable(NewPassword),
    Change {
        current: Password,
        new: NewPassword,
    },
    Renew(Password),
    Disable(Password),
    Recover {
        recovery_key: RecoveryKey,
        new: NewPassword,
    },
    StartOver,
}

impl Task {
    fn kind(&self) -> KeyTask {
        match self {
            Self::Enable(_) => KeyTask::Enable,
            Self::Change { .. } => KeyTask::Change,
            Self::Renew(_) => KeyTask::Renew,
            Self::Disable(_) => KeyTask::Disable,
            Self::Recover { .. } => KeyTask::Recover,
            Self::StartOver => KeyTask::StartOver,
        }
    }
}

/// 보고 확인한 상태와 그것으로 할 작업. [`Snapshot`]이 준다.
pub struct KeyOperation {
    snapshot: Snapshot,
    task: Task,
}

/// 입력은 뺀다.
impl fmt::Debug for KeyOperation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyOperation")
            .field("task", &self.task.kind())
            .finish_non_exhaustive()
    }
}

impl Snapshot {
    /// 이 상태에서 할 수 있는 작업인지. 칸 하나라도 옛 내용이면 세 칸을 모두 바꾸는 작업은 할 수 없다.
    pub fn allows(&self, task: KeyTask) -> bool {
        if self.standing().blocks_any() {
            return task == KeyTask::StartOver && self.block() == Some(Block::KeyStateBad);
        }
        let encrypted = matches!(self.sharing(), Some(Sharing::Encrypted | Sharing::Locked));
        encrypted != (task == KeyTask::Enable)
    }

    fn operation(&self, task: Task) -> Option<KeyOperation> {
        self.allows(task.kind()).then(|| KeyOperation {
            snapshot: self.clone(),
            task,
        })
    }

    /// 할 수 없는 상태면 `None`이다. 아래의 함수도 같다.
    pub fn to_enable(&self, new: NewPassword) -> Option<KeyOperation> {
        self.operation(Task::Enable(new))
    }

    pub fn to_change(&self, current: Password, new: NewPassword) -> Option<KeyOperation> {
        self.operation(Task::Change { current, new })
    }

    pub fn to_renew(&self, current: Password) -> Option<KeyOperation> {
        self.operation(Task::Renew(current))
    }

    pub fn to_disable(&self, current: Password) -> Option<KeyOperation> {
        self.operation(Task::Disable(current))
    }

    pub fn to_recover(&self, recovery_key: RecoveryKey, new: NewPassword) -> Option<KeyOperation> {
        self.operation(Task::Recover { recovery_key, new })
    }

    /// 세 칸의 내용을 되찾을 수 없게 지운다. 사용자의 확인을 받고 부른다.
    pub fn to_start_over(&self) -> Option<KeyOperation> {
        self.operation(Task::StartOver)
    }
}

/// [`Login::run`], [`Login::clean`], [`Login::confirm`]의 결과.
///
/// `cleared`가 참이면 손상된 칸을 이미 비웠다. 되돌릴 수 없으므로 결과와 함께 알린다.
#[derive(Debug)]
pub enum ChangeEnd {
    /// Hub가 확정했다. 뒤에 이 컴퓨터에서 무엇이 실패해도 변경은 끝난 일이다.
    Committed {
        /// 새 복구 키. 끄기와 모두 비우기에는 없다. 다시 얻을 수 없으므로 사용자가 간직했다고 할 때까지 들고 있는다.
        recovery_key: Option<RecoveryKey>,
        /// 데이터 키와 기록을 이 컴퓨터에 둔 결과. 기다리지 않고 복구 키부터 보인다. 두기 전에 로그아웃했으면 `None`이다.
        kept: Reply<Option<Kept>>,
        /// 확정한 것보다 옛 상태인 칸을 함께 받았다. 저장 칸을 다시 읽으면 어느 것인지 나온다.
        blocked: bool,
    },
    /// 암호나 복구 키로 열리지 않는다. 아무것도 보내지 않았다.
    Wrong,
    /// 열리지 않는 칸이 있다. 비운다는 확인을 받고 [`Login::clean`]으로 이어 간다. 그만두면 버리고 저장 칸을 다시 읽는다.
    DamagedSlots(Cleanup),
    /// 봉투가 이 버전이 모르는 새 판인 칸이 있어 바꾸지 않았다. 손상된 것이 아니므로 비우자고 하지 않는다. `slots`는 그런 칸
    /// 모두이고 번호 순이다. 안의 문서만 더 새 형식인 칸은 그대로 옮길 수 있으므로 들지 않는다.
    NewerSlot { slots: Vec<SlotId>, cleared: bool },
    /// 확실히 바뀌지 않았다.
    Failed { reason: Reason, cleared: bool },
    /// 손상된 칸을 비운 뒤 상태를 다시 읽지 못했다. 변경은 보내지 않았다. `unsure`가 참이면 마지막 칸을 비웠는지 모른다.
    ClearFailed {
        reason: Reason,
        unsure: bool,
        login_ended: bool,
        cleared: bool,
    },
    /// Hub가 준 상태가 이 기기가 본 것보다 옛것이거나 읽을 수 없다. 저장 칸을 다시 읽으면 어느 것인지 나온다.
    Blocked { cleared: bool },
    /// 다른 기기가 먼저 바꿨다. `unsure`가 참이면 이 변경이 적용된 뒤에 바뀌었을 수도 있다.
    Conflict { cleared: bool, unsure: bool },
    /// 이 상태를 읽은 뒤 앞선 답에서 다른 상태를 보아 변경을 보내지 않았다. Hub가 거절한 것이 아니다. 다시 읽으면 처음과
    /// 같을 수도 있다.
    NotSent { cleared: bool },
    /// 변경을 확인하지 못했는데 상태는 보내기 전 그대로다.
    Unchanged { cleared: bool },
    /// 바뀌었는지 모른다. 확정되거나 아니라고 나올 때까지 들고 있다가 [`Login::confirm`]으로 확인한다.
    Unconfirmed(PendingChange),
    /// 로그인이 만료됐다. 변경은 보내지 않았거나 적용되지 않았다.
    LoginEnded { cleared: bool },
    /// 로그아웃했거나 로그인이 바뀌었거나 끝까지 하지 못해 버렸다. 확인하던 변경은 부른 쪽의 [`PendingChange`]에 남는다.
    Dropped,
}

impl Dropped for ChangeEnd {
    fn dropped() -> Self {
        Self::Dropped
    }
}

/// 손상된 칸을 비우고 이어서 할 작업. 비워도 되는 칸은 확인할 때 본 그 세대뿐이다.
pub struct Cleanup {
    snapshot: Snapshot,
    task: Task,
    access: Access,
    slots: Vec<SlotId>,
    cleared: bool,
    failure: Option<Reason>,
}

impl Cleanup {
    /// 비울 칸. 저장한 때는 [`Cleanup::snapshot`]에 있다.
    pub fn slots(&self) -> &[SlotId] {
        &self.slots
    }

    /// 칸을 살펴본 상태. 앞서 비운 칸이 있으면 작업을 시작할 때의 것보다 새것이다.
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// 이미 비운 칸이 있는지.
    pub fn cleared(&self) -> bool {
        self.cleared
    }

    /// 앞서 확인받은 칸을 비우지 못해 다시 묻는 것이면 그 까닭.
    pub fn failure(&self) -> Option<Reason> {
        self.failure
    }
}

impl fmt::Debug for Cleanup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cleanup")
            .field("task", &self.task.kind())
            .field("slots", &self.slots)
            .field("cleared", &self.cleared)
            .field("failure", &self.failure)
            .finish_non_exhaustive()
    }
}

/// 보냈지만 바뀌었는지 모르는 변경. 메모리에만 두고, 로그인이 만료돼도 남는다. 사본은 같은 변경을 가리킨다.
#[derive(Clone)]
pub struct PendingChange {
    sent: Arc<SentChange>,
    reason: Reason,
    login_ended: bool,
}

/// 보낸 것과 보낼 때 알던 것. 뒤의 확인이 바꾸지 않는다.
struct SentChange {
    task: KeyTask,
    change: KeyStateChange,
    mode: Mode,
    keys: Option<Keys>,
    /// 보내기 전의 계정 리비전.
    revision: u64,
    cleared: bool,
    /// 적용됐을 수 있는 전송이 있었다.
    lost: bool,
    profile: Option<AccountProfile>,
}

struct Keys {
    state: KeyStateHash,
    data_key: DataKey,
    recovery_key: RecoveryKey,
}

impl PendingChange {
    /// 변경한 계정. 이 계정의 로그인으로만 확인할 수 있다.
    pub fn account_id(&self) -> Uuid {
        self.sent.change.account_id()
    }

    /// 변경을 시작할 때 알던 표시 이름과 로그인 서비스.
    pub fn profile(&self) -> Option<&AccountProfile> {
        self.sent.profile.as_ref()
    }

    pub fn task(&self) -> KeyTask {
        self.sent.task
    }

    /// 확인하지 못한 까닭.
    pub fn reason(&self) -> Reason {
        self.reason
    }

    /// 로그인이 만료돼 다시 로그인해야 확인할 수 있다.
    pub fn login_ended(&self) -> bool {
        self.login_ended
    }

    /// 손상된 칸을 먼저 비웠는지.
    pub fn cleared(&self) -> bool {
        self.sent.cleared
    }

    /// 확인하지 않고 버려도 되는지. 새 복구 키가 있는 변경은 확정됐을 때 그 키를 잃으므로 버리지 않는다.
    pub fn can_be_dismissed(&self) -> bool {
        self.sent.keys.is_none()
    }
}

/// 키와 표시 이름은 뺀다.
impl fmt::Debug for PendingChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingChange")
            .field("account", &self.account_id())
            .field("task", &self.task())
            .field("reason", &self.reason)
            .field("login_ended", &self.login_ended)
            .field("cleared", &self.cleared())
            .finish_non_exhaustive()
    }
}

impl Login {
    /// 암호 작업을 한다. 암호 계산과 요청 모두 요청 worker에서 한다.
    pub fn run(
        &self,
        operation: KeyOperation,
        done: impl FnOnce(Finished<ChangeEnd>) + Send + 'static,
    ) {
        self.submit(operation.snapshot.work(), done, move |work| {
            let KeyOperation { snapshot, task } = operation;
            // 보내기 직전에도 보지만, 앞의 상태에 암호를 시험해 틀렸다고 하지 않게 먼저 본다.
            let end = if work.is_outdated(snapshot.basis(), Scope::Account) {
                ChangeEnd::NotSent { cleared: false }
            } else {
                match open_keys(&snapshot, &task) {
                    Ok(access) => change(work, snapshot, task, access, Cleared::default())?,
                    Err(end) => end,
                }
            };
            Ok(finish(work, end))
        });
    }

    /// 손상된 칸을 비우고 작업을 이어 간다. 비운 칸은 되돌릴 수 없으므로 사용자의 확인을 받고 부른다. 그사이 다른 기기가
    /// 저장한 칸은 비우지 않는다.
    pub fn clean(&self, cleanup: Cleanup, done: impl FnOnce(Finished<ChangeEnd>) + Send + 'static) {
        self.submit(cleanup.snapshot.work(), done, move |work| {
            let end = clean(work, cleanup)?;
            Ok(finish(work, end))
        });
    }

    /// 결과를 모르는 변경을 한 번 확인한다. 읽기만 하고 변경을 다시 보내지 않는다. 다른 계정의 로그인이면 요청하지 않고
    /// `pending` 그대로 [`ChangeEnd::Unconfirmed`]로 준다.
    pub fn confirm(
        &self,
        pending: &PendingChange,
        done: impl FnOnce(Finished<ChangeEnd>) + Send + 'static,
    ) {
        let pending = pending.clone();
        let same_account = self.account() == pending.account_id();
        self.submit(self.local().key_work(self.mark()), done, move |work| {
            if !same_account {
                return Ok(finish(work, ChangeEnd::Unconfirmed(pending)));
            }
            let sent = pending.sent;
            // 보낸 뒤로 상태가 바뀌었을 수 있다.
            work.note_changed();
            let record = work.device_record(sent.change.account_id())?;
            let result = confirm(work, &sent)?;
            let asked = Asked::Confirming;
            let end = settle(work, sent, result, asked, record.as_ref())?;
            Ok(finish(work, end))
        });
    }
}

/// 이어 갈 일이 남았으면 저장 칸을 다시 읽지 않는다.
fn finish(work: &Work<'_>, end: ChangeEnd) -> Finished<ChangeEnd> {
    let goes_on = matches!(
        end,
        ChangeEnd::Wrong | ChangeEnd::DamagedSlots(_) | ChangeEnd::Unconfirmed(_)
    );
    let mut finished = work.finish(end);
    finished.read_again &= !goes_on;
    finished
}

fn account_id(snapshot: &Snapshot) -> AccountId {
    AccountId::from_bytes(snapshot.account_id().into_bytes())
}

/// 사용자가 준 암호나 복구 키로 키 상태를 연다. 데이터 키가 이 기기에 있어도 확인한다.
fn open_keys(snapshot: &Snapshot, task: &Task) -> Result<Access, ChangeEnd> {
    let state = snapshot.key_state();
    let account = account_id(snapshot);
    let opened = match (task, state) {
        (Task::Enable(_) | Task::StartOver, _) => return Ok(Access::Plain),
        (Task::Change { current, .. } | Task::Renew(current) | Task::Disable(current), Some(s)) => {
            s.unlock_with_password(&account, current)
        }
        (Task::Recover { recovery_key, .. }, Some(state)) => {
            state.unlock_with_recovery_key(&account, recovery_key)
        }
        (_, None) => Err(Error::NoKeyState),
    };
    opened.map(Access::Encrypted).map_err(not_opened)
}

fn not_opened(error: Error) -> ChangeEnd {
    match error {
        Error::KdfFailed => failed(&error, false),
        _ => ChangeEnd::Wrong,
    }
}

fn failed(error: &Error, cleared: bool) -> ChangeEnd {
    let reason = match error {
        Error::KdfFailed => Reason::Memory,
        _ => Reason::Server,
    };
    ChangeEnd::Failed { reason, cleared }
}

/// 손상된 칸을 비운 결과.
#[derive(Debug, Clone, Copy, Default)]
struct Cleared {
    any: bool,
    /// 비우지 못한 칸과 그 까닭.
    failed: Option<(SlotId, Reason)>,
}

/// 칸이 모두 열리면 변경을 만들어 보낸다. 다시 읽은 뒤에도 여기서부터 다시 한다.
fn change(
    work: &mut Work<'_>,
    snapshot: Snapshot,
    task: Task,
    access: Access,
    earlier: Cleared,
) -> Result<ChangeEnd, Late> {
    let cleared = earlier.any;
    if !matches!(task, Task::StartOver) {
        let Unopened { newer, damaged } = unopened_slots(&snapshot, &access);
        if !newer.is_empty() {
            return Ok(ChangeEnd::NewerSlot {
                slots: newer,
                cleared,
            });
        }
        if !damaged.is_empty() {
            // 그사이 비워졌거나 고쳐진 칸의 까닭은 말하지 않는다.
            let failed = earlier.failed.filter(|(slot, _)| damaged.contains(slot));
            return Ok(ChangeEnd::DamagedSlots(Cleanup {
                failure: failed.map(|(_, reason)| reason),
                snapshot,
                task,
                access,
                slots: damaged,
                cleared,
            }));
        }
    }
    let made = match &task {
        Task::StartOver => match current_epoch(work, &snapshot)? {
            Ok(epoch) => empty_all(&snapshot, epoch),
            Err(end) => return Ok(end),
        },
        task => make(&snapshot, task, &access),
    };
    let made = match made {
        Ok(made) => made,
        Err(error) => {
            tracing::warn!("could not make new keys: {error}");
            return Ok(failed(&error, cleared));
        }
    };
    send(work, &snapshot, task.kind(), made, cleared)
}

/// 열리지 않는 칸. 둘 다 번호 순이다.
#[derive(Default)]
struct Unopened {
    newer: Vec<SlotId>,
    damaged: Vec<SlotId>,
}

/// 봉투까지만 열어 본다. 안의 문서는 바이트를 그대로 다시 잠그므로 보지 않는다. 문서만 더 새 형식인 칸은 열린 것이다.
fn unopened_slots(snapshot: &Snapshot, access: &Access) -> Unopened {
    let mut unopened = Unopened::default();
    for slot in SlotId::ALL {
        let content = snapshot.content(slot);
        let (Some(bytes), Some(context)) = (&content.payload, snapshot.context(slot)) else {
            continue;
        };
        match unseal(access, &context, bytes) {
            Ok(_) => {}
            Err(Sealed::Newer) => unopened.newer.push(slot),
            Err(Sealed::Damaged | Sealed::Locked) => unopened.damaged.push(slot),
        }
    }
    unopened
}

fn make(snapshot: &Snapshot, task: &Task, access: &Access) -> Result<KeyChange, Error> {
    let state = AccountSnapshot {
        account_id: account_id(snapshot),
        key_state: snapshot.key_state(),
        slots: snapshot.contents().each_ref().map(|slot| SlotSnapshot {
            generation: generation(slot.generation),
            payload: slot.payload.as_deref(),
        }),
    };
    let random = &mut OsRandom;
    match (task, access) {
        (Task::Enable(new), _) => enable_password(&state, &new.0, random),
        (Task::Change { new, .. } | Task::Recover { new, .. }, Access::Encrypted(key)) => {
            change_password(&state, key, &new.0, random)
        }
        (Task::Renew(current), _) => renew_recovery_key(&state, current, random),
        (Task::Disable(_), Access::Encrypted(key)) => disable_password(&state, key),
        _ => Err(Error::NoKeyState),
    }
}

fn empty_all(snapshot: &Snapshot, epoch: KeyEpoch) -> Result<KeyChange, Error> {
    let slots = snapshot.contents().each_ref();
    start_over(
        account_id(snapshot),
        epoch,
        slots.map(|slot| generation(slot.generation)),
        NewMode::Plain,
        &mut OsRandom,
    )
}

/// 지금 키 세대. 키 상태를 읽을 수 없으면 칸을 읽은 답에서 얻는다.
fn current_epoch(
    work: &mut Work<'_>,
    snapshot: &Snapshot,
) -> Result<Result<KeyEpoch, ChangeEnd>, Late> {
    if let Some(state) = snapshot.key_state() {
        return Ok(Ok(state.key_epoch()));
    }
    let read = snapshot.contents().iter().find(|c| c.payload.is_some());
    let epoch = match read {
        Some(content) => content.key_epoch,
        None => match work.read(|session| session.read_slot(SlotId::ALL[0]))? {
            Ok(content) => content.key_epoch,
            Err(error) => {
                return Ok(Err(match RequestError::from(&error).sort() {
                    Failed::LoginEnded => ChangeEnd::LoginEnded { cleared: false },
                    failed => ChangeEnd::Failed {
                        reason: failed.reason(),
                        cleared: false,
                    },
                }));
            }
        },
    };
    Ok(KeyEpoch::new(epoch).map_err(|error| failed(&error, false)))
}

fn send(
    work: &mut Work<'_>,
    snapshot: &Snapshot,
    task: KeyTask,
    made: KeyChange,
    cleared: bool,
) -> Result<ChangeEnd, Late> {
    let account = snapshot.account_id();
    let change = match to_request(account, snapshot.revision(), &made) {
        Ok(change) => change,
        Err(error) => {
            tracing::warn!("could not prepare new keys: {error}");
            let reason = Reason::Server;
            return Ok(ChangeEnd::Failed { reason, cleared });
        }
    };
    // 보낸 뒤에는 키 저장소의 창을 기다릴 수 있는 worker를 기다리지 않는다. 확정되면 복구 키를 바로 내야 한다.
    let record = work.device_record(account)?;
    let profile = work.profile();
    let result = match work.write(snapshot.basis(), Scope::Account, |session| {
        session.replace_key_state(&change)
    })? {
        Ok(result) => result,
        Err(Outdated) => return Ok(ChangeEnd::NotSent { cleared }),
    };
    let result = result.map_err(|error| RequestError::from(&error));
    let sent = Arc::new(SentChange {
        task,
        change,
        mode: made.key_state.mode(),
        keys: made.keys.map(|keys| Keys {
            state: KeyStateHash::of(&made.key_state),
            data_key: keys.data_key,
            recovery_key: keys.recovery_key,
        }),
        revision: snapshot.revision(),
        cleared,
        lost: may_have_applied(&result),
        profile,
    });
    let asked = Asked::Sending {
        may_confirm: work.may_confirm(),
    };
    settle(work, sent, result, asked, record.as_ref())
}

/// 결과를 준 호출.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Sending {
        may_confirm: bool,
    },
    /// 앞서 보낸 변경을 확인했다. 실패해도 변경이 적용되지 않았다는 뜻이 아니다.
    Confirming,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChangeStep {
    Committed,
    Confirm,
    Unconfirmed { reason: Reason, login_ended: bool },
    Failed(Reason),
    LoginEnded,
    Blocked,
    Unchanged,
    Conflict { unsure: bool },
}

/// 위에서부터 처음 맞는 것 하나다. `revision`은 보내기 전의 계정 리비전이고, `lost`는 적용됐을 수 있는 전송이 있었는지다.
fn sort_change(
    result: &Result<KeyStateOutcome, RequestError>,
    asked: Asked,
    revision: u64,
    lost: bool,
    record: Option<&DeviceRecord>,
) -> ChangeStep {
    match result {
        Ok(KeyStateOutcome::Committed { .. }) => ChangeStep::Committed,
        Ok(KeyStateOutcome::Superseded { current, .. }) => {
            if judge(record, &Seen::of(current)).blocks_any() {
                ChangeStep::Blocked
            } else if current.account_revision == revision {
                ChangeStep::Unchanged
            } else {
                ChangeStep::Conflict { unsure: lost }
            }
        }
        Err(error) => match (asked, error.sort()) {
            (Asked::Sending { .. }, Failed::LoginEnded) => ChangeStep::LoginEnded,
            (Asked::Sending { .. }, Failed::Nothing(reason)) => ChangeStep::Failed(reason),
            (Asked::Sending { may_confirm: true }, Failed::Unconfirmed { .. }) => {
                ChangeStep::Confirm
            }
            _ => ChangeStep::Unconfirmed {
                reason: error.reason(),
                login_ended: error.login_ended(),
            },
        },
    }
}

fn confirm(
    work: &mut Work<'_>,
    sent: &SentChange,
) -> Result<Result<KeyStateOutcome, RequestError>, Late> {
    let result = work.read(|session| session.confirm_key_state(&sent.change))?;
    Ok(result.map_err(|error| RequestError::from(&error)))
}

fn settle(
    work: &mut Work<'_>,
    sent: Arc<SentChange>,
    mut result: Result<KeyStateOutcome, RequestError>,
    mut asked: Asked,
    record: Option<&DeviceRecord>,
) -> Result<ChangeEnd, Late> {
    let cleared = sent.cleared;
    loop {
        let step = sort_change(&result, asked, sent.revision, sent.lost, record);
        return Ok(match step {
            ChangeStep::Confirm => {
                asked = Asked::Confirming;
                work.note_confirming();
                result = confirm(work, &sent)?;
                continue;
            }
            ChangeStep::Committed => commit(work, &sent, &result, record)?,
            ChangeStep::Unconfirmed {
                reason,
                login_ended,
            } => ChangeEnd::Unconfirmed(PendingChange {
                sent,
                reason,
                login_ended,
            }),
            ChangeStep::Failed(reason) => ChangeEnd::Failed { reason, cleared },
            ChangeStep::LoginEnded => ChangeEnd::LoginEnded { cleared },
            ChangeStep::Blocked => ChangeEnd::Blocked { cleared },
            ChangeStep::Unchanged => ChangeEnd::Unchanged { cleared },
            ChangeStep::Conflict { unsure } => ChangeEnd::Conflict { cleared, unsure },
        });
    }
}

/// 확정된 변경의 키와 기록을 두게 맡기고 기다리지 않는다.
fn commit(
    work: &Work<'_>,
    sent: &SentChange,
    result: &Result<KeyStateOutcome, RequestError>,
    record: Option<&DeviceRecord>,
) -> Result<ChangeEnd, Late> {
    let Ok(KeyStateOutcome::Committed { commit, observed }) = result else {
        return Err(Late);
    };
    let epoch = KeyEpoch::new(commit.key_epoch).map_err(|_| Late)?;
    let keys = (sent.mode, epoch);
    // 암호가 켜진 채 끝나면 라이브러리는 키 상태만 보고 확정으로 친다. 칸이 옛것인지는 확정한 세대와 비교해 본다.
    let made = commit.generations.map(|value| Some(generation(value)));
    let raised = raise(record, Some(keys), made);
    let blocked = observed
        .as_ref()
        .is_some_and(|current| judge(raised.as_ref(), &Seen::of(current)).blocks_any());
    let kept = work.local().keep(
        work.work,
        sent.change.account_id(),
        sent.keys.as_ref().map(|k| (k.state, k.data_key.clone())),
        keys,
        committed_generations(commit, observed.as_ref()),
    );
    Ok(ChangeEnd::Committed {
        recovery_key: sent.keys.as_ref().map(|keys| keys.recovery_key.clone()),
        kept,
        blocked,
    })
}

/// 확인받은 칸을 하나씩 비운다. 결과가 무엇이든 상태를 처음부터 다시 읽고, 읽은 것으로 칸을 다시 살펴본다.
fn clean(work: &mut Work<'_>, cleanup: Cleanup) -> Result<ChangeEnd, Late> {
    let Cleanup {
        snapshot,
        task,
        access,
        slots,
        mut cleared,
        failure: _,
    } = cleanup;
    let mut stopped = None;
    for slot in &slots {
        match clear(work, &snapshot, *slot)? {
            ClearEnd::Cleared { .. } => cleared = true,
            ClearEnd::LoginEnded => return Ok(ChangeEnd::LoginEnded { cleared }),
            end => {
                stopped = Some((*slot, end));
                break;
            }
        }
    }
    let (failed, unsure) = match stopped {
        Some((slot, ClearEnd::Failed { reason, unsure, .. })) => (Some((slot, reason)), unsure),
        Some((_, ClearEnd::ConflictUnsure)) => (None, true),
        _ => (None, false),
    };
    let reason = failed.map(|(_, reason)| reason);
    let not_read = |reason: Reason, login_ended| ChangeEnd::ClearFailed {
        reason,
        unsure,
        login_ended,
        cleared,
    };
    if !work.may_follow() {
        let reason = reason.unwrap_or(Reason::Server);
        return Ok(not_read(reason, work.login_ended()));
    }
    let fresh = match load(work)? {
        Ok(fresh) => fresh,
        Err(error) => {
            work.hold();
            let reason = reason.unwrap_or_else(|| error.reason());
            return Ok(not_read(reason, work.login_ended()));
        }
    };
    // 작업을 시작할 때의 상태는 이제 앞의 것이다.
    work.note_changed();
    // 비웠는지 모르던 칸도 다시 읽은 것으로 안다.
    cleared |= slots
        .iter()
        .any(|slot| was_cleared(&snapshot, &fresh, *slot));
    if fresh.standing().blocks_any() {
        return Ok(ChangeEnd::Blocked { cleared });
    }
    if fresh.key_value() != snapshot.key_value() {
        let unsure = false;
        return Ok(ChangeEnd::Conflict { cleared, unsure });
    }
    let earlier = Cleared {
        any: cleared,
        failed,
    };
    change(work, fresh, task, access, earlier)
}

fn was_cleared(before: &Snapshot, now: &Snapshot, slot: SlotId) -> bool {
    let content = now.content(slot);
    content.payload.is_none()
        && content.generation.checked_sub(1) == Some(before.content(slot).generation)
}

#[cfg(test)]
mod tests;
