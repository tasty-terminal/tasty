//! 한 번에 읽은 계정의 상태와 저장 칸 셋.
//!
//! 저장 칸의 모든 작업은 [`Snapshot`] 하나에서 시작한다. 요청의 기대 세대, 키 세대, 모드가 모두 여기서 나오므로, 사용자가
//! 보고 확인한 상태가 그사이 바뀌었으면 Hub가 거절한다. 보내기 전에 다시 읽지 않는다. 다시 읽은 것으로 보내면 사용자가 보지
//! 못한 내용을 덮는다.

use std::fmt;
use std::sync::Arc;

use serde_json::Value;
use tasty_account_doc::{Document, DocumentError};
use tasty_account_envelope::{
    AccountId, DATA_KEY_LEN, DataKey, Error, KeyEpoch, KeyState, Mode, Password, SlotContext,
    SlotKey, SlotNumber, open_slot,
};
use tasty_account_hub::{SessionError, SettingsOverview, SlotContent, SlotId, Uuid};

use crate::account::Login;
use crate::local::{Accepted, DataKeyRead, KeyStateHash, KeyWork, RecordWrite, Storage};
use crate::noted::KeysNow;
use crate::password::PendingChange;
use crate::request::{Reason, RequestError};
use crate::shown::Basis;
use crate::standing::{Block, Seen, SeenKeys, Standing, at, generation};
use crate::vault::KeyError;
use crate::work::{Dropped, Late, Work};

/// 저장 칸을 읽지 못한 까닭. 읽지 못한 칸을 빈 칸이나 손상된 칸으로 다루지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// 요청이 실패했다. 로그인이 만료된 것도 여기다([`RequestError::login_ended`]).
    Request(RequestError),
    /// 목록과 칸이 두 번 모두 어긋났다.
    Mismatch,
    /// 데이터 키를 둔 키 저장소가 잠겼거나 거부했다. 키가 없는 것이 아니다.
    KeyStore(KeyError),
    /// 로그아웃했거나 로그인이 바뀌었거나 끝까지 하지 못해 버렸다. 알릴 것이 없다.
    Dropped,
}

impl ReadError {
    /// 화면에 보일 이유. 키 저장소의 실패는 따로 다룬다.
    pub fn reason(&self) -> Reason {
        match self {
            Self::Request(error) => error.reason(),
            Self::Mismatch | Self::KeyStore(_) | Self::Dropped => Reason::Server,
        }
    }
}

impl Dropped for Result<Snapshot, ReadError> {
    fn dropped() -> Self {
        Err(ReadError::Dropped)
    }
}

/// 한 번에 읽은 계정의 상태. 만든 뒤 바뀌지 않고 사본은 같은 것을 가리킨다.
///
/// 확인 팝업과 저장 화면은 자기가 보여 준 것을 들고 있다가 작업을 그것으로 만든다. 쓰기가 끝나면 버리고 다시 읽는다. 바뀐
/// 것이 없음이 확실한 실패는 예외다. 다시 읽을지는 [`Finished::read_again`](crate::Finished::read_again)이 알린다.
#[derive(Clone)]
pub struct Snapshot(Arc<Inner>);

struct Inner {
    /// 읽기 시작한 때의 로그인과 작업 번호.
    work: KeyWork,
    state: State,
    standing: Standing,
    access: Access,
    slots: [Slot; 3],
    /// 이 키 상태를 만든 변경의 지문이 이 컴퓨터의 기록에 있다.
    noted: bool,
    /// 이 컴퓨터에 있는 데이터 키는 다른 키 상태의 것이다.
    other_key: bool,
    /// 이 상태를 읽었을 때까지 본 것. 같은 상태를 다시 연 것도 그대로 쓴다.
    basis: Basis,
}

/// Hub가 준 그대로.
#[derive(Clone)]
struct State {
    account: Uuid,
    revision: u64,
    key_value: Option<Value>,
    keys: Option<KeyState>,
    slots: [SlotContent; 3],
}

/// 칸을 열 키.
#[derive(Clone)]
pub(crate) enum Access {
    Plain,
    Encrypted(DataKey),
    Locked,
}

impl Access {
    pub(crate) fn key(&self) -> Option<SlotKey<'_>> {
        match self {
            Self::Plain => Some(SlotKey::Plain),
            Self::Encrypted(key) => Some(SlotKey::Encrypted(key)),
            Self::Locked => None,
        }
    }
}

/// 저장 칸 하나.
#[derive(Clone)]
pub struct Slot {
    pub id: SlotId,
    /// 마지막으로 저장한 때(RFC 3339, UTC). 빈 칸에는 없다.
    pub saved_at: Option<String>,
    pub shape: SlotShape,
}

/// 저장한 때는 서버가 보낸 글이라 뺀다.
impl fmt::Debug for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Slot")
            .field("id", &self.id)
            .field("shape", &self.shape)
            .finish_non_exhaustive()
    }
}

/// 저장 칸의 모양.
#[derive(Clone)]
pub enum SlotShape {
    /// 이 기기가 본 것보다 옛 내용이다. 쓰지 않는다.
    Older,
    Empty,
    /// 더 새 버전의 Tasty가 저장했다.
    Newer,
    Damaged,
    /// 공유 암호로 잠겼고 이 기기에 키가 없다.
    Locked,
    Open(Arc<Document>),
}

/// 설정의 내용은 뺀다.
impl fmt::Debug for SlotShape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Older => "Older",
            Self::Empty => "Empty",
            Self::Newer => "Newer",
            Self::Damaged => "Damaged",
            Self::Locked => "Locked",
            Self::Open(_) => "Open(..)",
        })
    }
}

/// 앞서 보인 상태에서 새로 읽은 상태로 칸 하나가 어떻게 달라졌는지. 위에서부터 처음 맞는 것이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotChange {
    /// 새 상태에서 저장 칸을 모두 쓸 수 없거나 그 칸이 이전 상태다.
    Blocked,
    /// 키 상태가 바뀌었다. 칸도 다시 만들어지지만 그 안의 설정은 같을 수 있다.
    Keys,
    /// 그 칸이 비워졌다.
    Emptied,
    /// 그 칸에 다른 내용이 있다.
    Changed,
    /// 그 칸은 그대로다. 다른 칸은 바뀌었을 수 있다.
    Same,
}

/// 보인 상태를 뒤에 읽은 상태와 비교하는 값. 설정과 키는 들지 않으므로 로그인이 끝난 뒤까지 들고 있어도 된다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotMark {
    account: Uuid,
    key_epoch: Option<KeyEpoch>,
    generations: [u64; 3],
}

impl SnapshotMark {
    /// 이 상태를 보인 뒤 `now`를 새로 읽었을 때 `slot`이 어떻게 달라졌는지. 다른 계정의 상태와는 비교할 수 없어 `None`이다.
    pub fn change_to(&self, now: &Snapshot, slot: SlotId) -> Option<SlotChange> {
        let content = now.content(slot);
        let now_mark = now.mark();
        if self.account != now_mark.account {
            return None;
        }
        Some(if now.standing().blocks(slot) {
            SlotChange::Blocked
        } else if self.key_epoch != now_mark.key_epoch {
            SlotChange::Keys
        } else if self.generations[at(slot)] == content.generation {
            SlotChange::Same
        } else if content.payload.is_none() {
            SlotChange::Emptied
        } else {
            SlotChange::Changed
        })
    }

    /// 이 상태에서 보낸 `slot`의 비우기가 `now`에서 적용된 것으로 보이는지. 칸이 비었고 세대가 하나만 올랐다. 누가
    /// 비웠는지는 가리지 않는다.
    pub fn is_cleared_in(&self, now: &Snapshot, slot: SlotId) -> bool {
        let content = now.content(slot);
        self.account == now.account_id()
            && !now.standing().blocks(slot)
            && content.payload.is_none()
            && content.generation == self.generations[at(slot)] + 1
    }
}

/// 계정 전체에서 암호의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sharing {
    /// 아직 아무것도 저장하지 않았다. 다음 저장이 첫 저장이다.
    Unused,
    /// 공유 암호가 꺼져 있다.
    Plain,
    /// 공유 암호가 켜져 있고 이 기기가 칸을 열 수 있다.
    Encrypted,
    /// 공유 암호가 켜져 있고 이 기기에 키가 없다.
    Locked,
}

impl Snapshot {
    /// 계정의 id. 같은 계정인지는 이것으로만 본다.
    pub fn account_id(&self) -> Uuid {
        self.0.state.account
    }

    /// 저장 칸을 모두 쓸 수 없으면 그 까닭.
    pub fn block(&self) -> Option<Block> {
        self.0.standing.block
    }

    /// 저장 칸 셋. 모두 막혔으면 `None`이다.
    pub fn slots(&self) -> Option<&[Slot; 3]> {
        self.block().is_none().then_some(&self.0.slots)
    }

    /// 뒤에 읽은 상태와 비교할 값.
    pub fn mark(&self) -> SnapshotMark {
        SnapshotMark {
            account: self.account_id(),
            key_epoch: self.key_state().map(KeyState::key_epoch),
            generations: self.contents().each_ref().map(|slot| slot.generation),
        }
    }

    /// 암호의 상태. 모두 막혔으면 `None`이다.
    pub fn sharing(&self) -> Option<Sharing> {
        if self.block().is_some() {
            return None;
        }
        Some(match (&self.0.state.keys, &self.0.access) {
            (None, _) => Sharing::Unused,
            (_, Access::Plain) => Sharing::Plain,
            (_, Access::Encrypted(_)) => Sharing::Encrypted,
            (_, Access::Locked) => Sharing::Locked,
        })
    }

    /// Hub가 말한 모드. 막혔어도 준다. 이 컴퓨터의 기록을 지우면 받아들이게 될 모드를 알리는 데 쓴다.
    pub fn reported_mode(&self) -> Option<Mode> {
        self.0.state.keys.as_ref().map(KeyState::mode)
    }

    /// 공유 암호를 받아 칸을 열 수 있는 상태면 그 일의 대상.
    pub fn to_unlock(&self) -> Option<UnlockTarget> {
        (self.sharing() == Some(Sharing::Locked)).then(|| UnlockTarget(self.clone()))
    }

    /// 이 컴퓨터가 기억하는 이 계정의 기록을 지워 다시 받아들일 수 있는 상태면 그 일의 대상.
    ///
    /// 같은 키 세대에서 평문이 된 계정, 읽을 수 없는 키 상태에는 없다.
    pub fn to_forget(&self) -> Option<ForgetTarget> {
        let allowed = match self.block() {
            Some(Block::KeyStateMissing | Block::Stale) => true,
            Some(Block::KeyStateNewer | Block::KeyStateBad | Block::Refused) => false,
            None => self.standing().blocks_any(),
        };
        allowed.then(|| ForgetTarget(self.clone()))
    }

    /// 이 키 상태를 이 컴퓨터가 만들었는데 사용자가 새 복구 키를 간직했다고 한 적이 없다. 그 키를 들고 있지 않으면 잃은 것이다.
    pub fn has_key_note(&self) -> bool {
        self.0.noted
    }

    /// 잠긴 까닭이 키가 없어서가 아니라, 이 컴퓨터가 칸을 열던 키가 그 뒤에 바뀌어서다. 암호가 바뀌었는지는 모른다.
    pub fn has_other_key(&self) -> bool {
        self.0.other_key
    }

    pub(crate) fn work(&self) -> KeyWork {
        self.0.work
    }

    /// 앞서 보낸 변경과 견줄 값.
    pub(crate) fn keys_now(&self) -> KeysNow {
        self.0.state.keys_now()
    }

    pub(crate) fn standing(&self) -> &Standing {
        &self.0.standing
    }

    pub(crate) fn access(&self) -> &Access {
        &self.0.access
    }

    pub(crate) fn revision(&self) -> u64 {
        self.0.state.revision
    }

    pub(crate) fn key_state(&self) -> Option<&KeyState> {
        self.0.state.keys.as_ref()
    }

    /// 이 상태로 만든 쓰기를 보내도 되는지 볼 때 쓰는 값.
    pub(crate) fn basis(&self) -> &Basis {
        &self.0.basis
    }

    /// Hub가 준 키 상태 그대로.
    pub(crate) fn key_value(&self) -> Option<&Value> {
        self.0.state.key_value.as_ref()
    }

    pub(crate) fn content(&self, slot: SlotId) -> &SlotContent {
        &self.0.state.slots[at(slot)]
    }

    pub(crate) fn contents(&self) -> &[SlotContent; 3] {
        &self.0.state.slots
    }

    /// 지금 내용을 여는 데 쓰는 값. 키 상태가 없으면 `None`이다.
    pub(crate) fn context(&self, slot: SlotId) -> Option<SlotContext> {
        self.0.state.context(slot)
    }

    fn build(
        work: KeyWork,
        state: State,
        standing: Standing,
        access: Access,
        noted: bool,
        other_key: bool,
        basis: Basis,
    ) -> Self {
        let slots = SlotId::ALL.map(|id| Slot {
            id,
            saved_at: state.slots[at(id)].saved_at.clone(),
            shape: if standing.block.is_some() {
                SlotShape::Older
            } else {
                shape(&state, id, standing.older[at(id)], &access)
            },
        });
        Self(Arc::new(Inner {
            work,
            state,
            standing,
            access,
            slots,
            noted,
            other_key,
            basis,
        }))
    }

    /// 같은 상태를 `key`로 다시 연다.
    fn opened_with(&self, key: DataKey) -> Self {
        let inner = &self.0;
        Self::build(
            inner.work,
            inner.state.clone(),
            inner.standing,
            Access::Encrypted(key),
            inner.noted,
            false,
            inner.basis,
        )
    }
}

/// 번호와 상태만 낸다. 칸의 내용, 키 상태, 키는 뺀다.
impl fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = &self.0.state;
        f.debug_struct("Snapshot")
            .field("account", &state.account)
            .field("revision", &state.revision)
            .field("generations", &state.slots.each_ref().map(|s| s.generation))
            .field("block", &self.block())
            .field("sharing", &self.sharing())
            .field("slots", &self.0.slots)
            .finish_non_exhaustive()
    }
}

impl State {
    fn keys_now(&self) -> KeysNow {
        KeysNow {
            state: self.keys.as_ref().map(KeyStateHash::of),
            key_epoch: self.keys.as_ref().map_or(0, |keys| keys.key_epoch().get()),
            revision: self.revision,
        }
    }

    fn context(&self, slot: SlotId) -> Option<SlotContext> {
        Some(SlotContext {
            account_id: AccountId::from_bytes(self.account.into_bytes()),
            slot: number(slot),
            key_epoch: self.keys.as_ref()?.key_epoch(),
            generation: generation(self.slots[at(slot)].generation),
        })
    }
}

pub(crate) fn number(slot: SlotId) -> SlotNumber {
    SlotNumber::ALL[at(slot)]
}

/// 위에서부터 처음 맞는 것 하나다.
fn shape(state: &State, slot: SlotId, older: bool, access: &Access) -> SlotShape {
    if older {
        return SlotShape::Older;
    }
    let (Some(bytes), Some(context)) = (&state.slots[at(slot)].payload, state.context(slot)) else {
        return SlotShape::Empty;
    };
    match unseal(access, &context, bytes) {
        Ok(document) => read_document(&document),
        Err(Sealed::Newer) => SlotShape::Newer,
        Err(Sealed::Damaged) => SlotShape::Damaged,
        Err(Sealed::Locked) => SlotShape::Locked,
    }
}

pub(crate) fn read_document(bytes: &[u8]) -> SlotShape {
    match Document::parse(bytes) {
        Ok(document) => SlotShape::Open(Arc::new(document)),
        Err(DocumentError::NewerVersion { .. }) => SlotShape::Newer,
        Err(_) => SlotShape::Damaged,
    }
}

/// 봉투를 열지 못한 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sealed {
    Newer,
    Damaged,
    Locked,
}

/// 봉투까지만 연다. 안의 문서는 보지 않는다.
///
/// 라이브러리는 모드를 판보다 먼저 본다. 그래서 모드가 다르다고 하면 다른 모드로 한 번 더 열어 판을 본다. 키가 없을 때도
/// 아무 키로나 열어 판과 형식을 본다. 그 키로 열리더라도 연 것으로 치지 않는다.
pub(crate) fn unseal(
    access: &Access,
    context: &SlotContext,
    bytes: &[u8],
) -> Result<Vec<u8>, Sealed> {
    let no_key = DataKey::from_bytes(&[0; DATA_KEY_LEN]);
    let key = access.key();
    match open_slot(key.unwrap_or(SlotKey::Encrypted(&no_key)), context, bytes) {
        Err(Error::UnsupportedEnvelopeVersion(_)) => Err(Sealed::Newer),
        Err(Error::SlotModeMismatch { expected }) => {
            let other = match expected {
                Mode::Encrypted => SlotKey::Plain,
                Mode::Plain => SlotKey::Encrypted(&no_key),
            };
            match open_slot(other, context, bytes) {
                Err(Error::UnsupportedEnvelopeVersion(_)) => Err(Sealed::Newer),
                _ => Err(Sealed::Damaged),
            }
        }
        Ok(_) | Err(Error::AuthenticationFailed) if key.is_none() => Err(Sealed::Locked),
        Ok(document) => Ok(document),
        Err(_) => Err(Sealed::Damaged),
    }
}

/// [`Snapshot::to_unlock`]이 준다.
#[derive(Debug, Clone)]
pub struct UnlockTarget(Snapshot);

/// [`Snapshot::to_forget`]이 준다.
#[derive(Debug, Clone)]
pub struct ForgetTarget(Snapshot);

/// [`Login::unlock`]의 결과.
#[derive(Debug)]
pub enum UnlockEnd {
    /// 같은 상태를 연 것이다. Hub에 요청하지 않았다. `storage`는 데이터 키를 둔 곳이다.
    Unlocked {
        snapshot: Snapshot,
        storage: Storage,
    },
    /// 암호가 틀렸거나 키 상태가 바뀌었다. 둘은 구별할 수 없다.
    Wrong,
    /// 메모리가 모자라 암호를 시험하지 못했다.
    NoMemory,
    Dropped,
}

impl Dropped for UnlockEnd {
    fn dropped() -> Self {
        Self::Dropped
    }
}

/// [`Login::forget_account`]의 결과.
#[derive(Debug)]
pub enum ForgetAccountEnd {
    /// 기록을 지우고 다시 읽었다.
    Forgotten {
        /// 지운 것을 기록 파일에 적었는지.
        record: RecordWrite,
        read: Result<Snapshot, ReadError>,
    },
    /// 데이터 키를 지우지 못해 기록도 지우지 않았다.
    KeyKept(KeyError),
    Dropped,
}

impl Dropped for ForgetAccountEnd {
    fn dropped() -> Self {
        Self::Dropped
    }
}

impl Login {
    /// 계정의 상태와 저장 칸을 읽는다. 기다리지 않고 맡긴다. `done`은 꼭 한 번 부른다.
    ///
    /// `held`는 되었는지 몰라 들고 있는 암호 변경이다. 읽은 키 상태가 그 가운데 하나가 보낸 것이면 그 데이터 키를 이 컴퓨터에
    /// 두고 칸을 연다. 어느 것이 되었는지는 [`PendingChange::fate_in`]으로 본다.
    ///
    /// 요청하는 동안이나 하기 전에 로그아웃했으면(토큰을 지우지 못해 로그인이 그대로인
    /// [`SignOutEnd::LoginKept`](crate::SignOutEnd::LoginKept)도) [`ReadError::Dropped`]를 준다. 요청하다 panic했을 때도
    /// 그렇다. 요청 worker를 쓸 수 없으면 `done`을 부른 스레드에서 바로 부른다. 이 형의 다른 함수도 같다.
    pub fn read(
        &self,
        held: Vec<PendingChange>,
        done: impl FnOnce(Result<Snapshot, ReadError>) + Send + 'static,
    ) {
        self.submit(self.local().key_work(self.mark()), done, move |work| {
            load(work, &held)
        });
    }

    /// 공유 암호로 데이터 키를 얻어 이 컴퓨터에 두고 칸을 연다. 키 상태를 바꾸지 않고 Hub에 요청하지 않는다.
    pub fn unlock(
        &self,
        target: UnlockTarget,
        password: Password,
        done: impl FnOnce(UnlockEnd) + Send + 'static,
    ) {
        let UnlockTarget(snapshot) = target;
        self.submit(snapshot.work(), done, move |work| {
            unlock(work, &snapshot, &password)
        });
    }

    /// 이 컴퓨터가 기억하는 이 계정의 기록과 데이터 키를 지우고 다시 읽는다. 옛 상태를 받아들이게 되므로 사용자의 확인을
    /// 받고 부른다. `held`는 [`Login::read`]와 같다.
    pub fn forget_account(
        &self,
        target: ForgetTarget,
        held: Vec<PendingChange>,
        done: impl FnOnce(ForgetAccountEnd) + Send + 'static,
    ) {
        let ForgetTarget(snapshot) = target;
        self.submit(snapshot.work(), done, move |work| {
            let account = snapshot.account_id();
            let now = snapshot.keys_now().state;
            let forgotten = work.local().forget_account(work.work, account, now).wait();
            Ok(match forgotten.map_err(|_| Late)?.map_err(|_| Late)? {
                Ok(record) => ForgetAccountEnd::Forgotten {
                    record,
                    read: load(work, &held)?,
                },
                Err(error) => ForgetAccountEnd::KeyKept(error),
            })
        });
    }
}

fn unlock(
    work: &mut Work<'_>,
    snapshot: &Snapshot,
    password: &Password,
) -> Result<UnlockEnd, Late> {
    let state = snapshot.key_state().ok_or(Late)?;
    let account = AccountId::from_bytes(snapshot.account_id().into_bytes());
    let key = match state.unlock_with_password(&account, password) {
        Ok(key) => key,
        Err(error) => return Ok(not_unlocked(&error)),
    };
    let hash = KeyStateHash::of(state);
    let stored = work.local().store_data_key(work.work, hash, key.clone());
    let storage = stored.wait().map_err(|_| Late)?.map_err(|_| Late)?;
    Ok(UnlockEnd::Unlocked {
        snapshot: snapshot.opened_with(key),
        storage,
    })
}

fn not_unlocked(error: &Error) -> UnlockEnd {
    match error {
        Error::KdfFailed => UnlockEnd::NoMemory,
        _ => UnlockEnd::Wrong,
    }
}

/// 목록과 칸이 어긋나면 처음부터 한 번 더 읽는다. 이 작업이 이미 다시 읽었으면 하지 않는다. 다시 읽을 때마다 판정도 처음부터 한다.
pub(crate) fn load(
    work: &mut Work<'_>,
    held: &[PendingChange],
) -> Result<Result<Snapshot, ReadError>, Late> {
    let mut read = read_state(work)?;
    if matches!(read, Err(ReadError::Mismatch)) && work.take_reread() {
        read = read_state(work)?;
    }
    match read {
        Ok(state) => accept(work, state, held),
        Err(error) => Ok(Err(error)),
    }
}

fn read_state(work: &mut Work<'_>) -> Result<Result<State, ReadError>, Late> {
    let failed = |error: SessionError| ReadError::Request(RequestError::from(&error));
    let overview = match work.overview()? {
        Ok(overview) => overview,
        Err(error) => return Ok(Err(failed(error))),
    };
    let mut slots = empty_slots(&overview);
    for summary in overview.slots.iter().filter(|summary| !summary.empty) {
        let content = match work.read(|session| session.read_slot(summary.slot))? {
            Ok(content) => content,
            Err(error) => return Ok(Err(failed(error))),
        };
        if !matches_overview(&overview, &content) {
            tracing::warn!("a slot of the Tasty Hub does not match the overview");
            return Ok(Err(ReadError::Mismatch));
        }
        slots[at(summary.slot)] = content;
    }
    Ok(Ok(State {
        account: overview.account_id,
        revision: overview.account_revision,
        keys: SeenKeys::read(overview.key_state.as_ref()).1,
        key_value: overview.key_state,
        slots,
    }))
}

fn empty_slots(overview: &SettingsOverview) -> [SlotContent; 3] {
    overview.slots.each_ref().map(|summary| SlotContent {
        slot: summary.slot,
        generation: summary.generation,
        key_epoch: overview.key_epoch(),
        saved_at: None,
        payload: None,
    })
}

/// 내용이 있는 칸을 빈 칸으로 알고 암호를 바꾸면 그 칸이 지워진다. 그래서 비었는지와 크기까지 본다.
fn matches_overview(overview: &SettingsOverview, content: &SlotContent) -> bool {
    let summary = overview.slot(content.slot);
    let size = content.payload.as_ref().map_or(0, Vec::len);
    content.slot == summary.slot
        && content.key_epoch == overview.key_epoch()
        && content.generation == summary.generation
        && content.payload.is_none() == summary.empty
        && u64::try_from(size) == Ok(summary.size)
}

/// 다시 읽은 칸이 앞서 읽은 칸과 같은 것인지. 내용은 비교하지 않는다. 열리는지는 부른 쪽이 본다.
pub(crate) fn matches_content(known: &SlotContent, content: &SlotContent) -> bool {
    let size = |content: &SlotContent| content.payload.as_ref().map(Vec::len);
    content.slot == known.slot
        && content.key_epoch == known.key_epoch
        && content.generation == known.generation
        && size(content) == size(known)
}

/// 되돌림을 판정하고, 받아들였으면 기록을 올리고, 데이터 키를 찾는다.
fn accept(
    work: &mut Work<'_>,
    state: State,
    held: &[PendingChange],
) -> Result<Result<Snapshot, ReadError>, Late> {
    let keys = SeenKeys::read(state.key_value.as_ref()).0;
    let now = state.keys_now();
    let made = held.iter().find(|held| held.made_keys(state.account, &now));
    if let Some(made) = made {
        // 보낸 것이 적용됐으므로 그때 만든 세대도 본 것이다. 먼저 올리지 않으면 칸 하나만 옛것이어도 키 상태까지 옛것이 된다.
        made.raise_record(work)?;
    }
    let seen = Seen {
        keys,
        generations: state.slots.each_ref().map(|s| generation(s.generation)),
    };
    let accepted = work
        .local()
        .accept(work.work, state.account, seen, now)
        .wait();
    let Accepted { standing, noted } = accepted.map_err(|_| Late)?.map_err(|_| Late)?;
    let made_key = made.and_then(PendingChange::data_key);
    let mut other_key = false;
    let access = match (&state.keys, made_key) {
        _ if standing.block.is_some() => Access::Locked,
        (None | Some(KeyState::Plain { .. }), _) => Access::Plain,
        (Some(keys), Some(key)) => {
            let hash = KeyStateHash::of(keys);
            let stored = work.local().store_data_key(work.work, hash, key.clone());
            stored.wait().map_err(|_| Late)?.map_err(|_| Late)?;
            Access::Encrypted(key)
        }
        (Some(keys), None) => {
            let read = work
                .local()
                .data_key(work.work.mark(), KeyStateHash::of(keys));
            match read.wait().map_err(|_| Late)?.map_err(|_| Late)? {
                DataKeyRead::Key(key) => Access::Encrypted(key),
                DataKeyRead::None => Access::Locked,
                DataKeyRead::Other => {
                    other_key = true;
                    Access::Locked
                }
                DataKeyRead::Locked(error) => return Ok(Err(ReadError::KeyStore(error))),
            }
        }
    };
    Ok(Ok(Snapshot::build(
        work.work,
        state,
        standing,
        access,
        noted,
        other_key,
        work.basis(),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 메모리가 모자라면 암호를 시험하지 못한 것이다.
    #[test]
    fn too_little_memory_is_not_a_wrong_password() {
        let sorted = |error| not_unlocked(&error);
        assert!(matches!(sorted(Error::KdfFailed), UnlockEnd::NoMemory));
        assert!(matches!(
            sorted(Error::AuthenticationFailed),
            UnlockEnd::Wrong
        ));
    }
}
