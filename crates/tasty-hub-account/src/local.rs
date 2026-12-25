//! 키 저장소와 기록 파일을 혼자 다루는 worker.
//!
//! 받은 일을 순서대로 하나씩 한다. 같은 키 저장소 항목을 여러 스레드가 다루면 순서가 보장되지 않고, 로그인을 바꾸는
//! 동안 앞 로그인의 늦은 저장과 삭제가 끼어들 수 있기 때문이다. `Session`을 부르지 않는다. 세션은 잠금을 쥔 채
//! [`LoginStore`]의 답을 기다리므로 부르면 교착한다.

mod worker;

use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tasty_account_envelope::{
    DataKey, DeviceRecord, Generation, KeyEpoch, KeyState, Mode, OsRandom, RandomSource,
};
use tasty_account_hub::{DeviceName, HubUrl, RefreshToken, StoreError, TokenSet, TokenStore, Uuid};

use crate::noted::{KeyNote, KeysNow};
use crate::password::NewKey;
use crate::records::RecordsProblem;
use crate::snapshot::Snapshot;
use crate::standing::{Seen, Standing};
use crate::vault::{KeyError, KeyStore};
use worker::Worker;

/// 로그인을 시도할 때마다 새로 만드는 무작위 값. 비밀이 아니다.
///
/// 키 저장소의 로그인 항목과 기록 파일에 같은 값이 있어야 성립한 로그인이다. 다시 쓰지 않으므로 앞 로그인의 늦은
/// 일을 구별하는 데도 쓴다.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct LoginMark(pub(crate) [u8; 16]);

impl LoginMark {
    fn new() -> Result<Self, StoreError> {
        let mut bytes = [0; 16];
        OsRandom
            .fill(&mut bytes)
            .map_err(|_| StoreError("the system gave no random numbers".to_owned()))?;
        Ok(Self(bytes))
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        let digits = text.len() == 32 && text.bytes().all(|c| c.is_ascii_hexdigit());
        let value = digits.then(|| u128::from_str_radix(text, 16).ok())??;
        Some(Self(value.to_be_bytes()))
    }
}

impl fmt::Display for LoginMark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", u128::from_be_bytes(self.0))
    }
}

impl fmt::Debug for LoginMark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LoginMark({self})")
    }
}

/// 키 상태의 SHA-256. 데이터 키가 어느 키 상태의 것인지 가린다.
///
/// 키 세대 번호로는 부족하다. Hub가 백업에서 되살아난 뒤 다른 변경으로 같은 세대에 이를 수 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct KeyStateHash(pub(crate) [u8; 32]);

impl KeyStateHash {
    pub(crate) fn of(state: &KeyState) -> Self {
        Self(Sha256::digest(state.to_json().as_bytes()).into())
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        let digits = text.len() == 64 && text.bytes().all(|c| c.is_ascii_hexdigit());
        let half = |text: &str| u128::from_str_radix(text, 16).ok();
        let (high, low) = digits.then(|| text.split_at(32))?;
        let mut bytes = [0; 32];
        bytes[..16].copy_from_slice(&half(high)?.to_be_bytes());
        bytes[16..].copy_from_slice(&half(low)?.to_be_bytes());
        Some(Self(bytes))
    }
}

impl fmt::Display for KeyStateHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// 비밀을 둔 곳.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Storage {
    /// OS의 키 저장소. Tasty를 다시 켜도 남는다.
    System,
    /// 키 저장소에 두지 못해 메모리에만 있다.
    MemoryNoKeyStore(KeyError),
    /// 기록 파일을 쓰지 못해 메모리에만 있다. 까닭은 시스템의 문구다. 다음에 기록을 쓰는 일이 성공하면 키 저장소로
    /// 옮기므로, 기록을 쓴 뒤에는 [`Local::storage`]를 다시 읽는다.
    MemoryNoRecord(String),
}

/// 이 기기에 성립해 있는 로그인.
#[derive(Debug, Clone)]
pub(crate) struct SignedIn {
    pub mark: LoginMark,
    pub account: Uuid,
    pub refresh_token: RefreshToken,
}

/// 로그아웃했는데 키 저장소에 남았을 수 있는 항목. 버린다고 기록 파일에 적었으므로 쓰이지 않는다. 적지 못했을 때만 다음
/// 실행에서 쓰일 수 있다. 키는 `key_unmarked`가 그것을 알리고, 로그인은 함께 오는 [`RecordWrite::InMemory`]일 때 그렇다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LeftItems {
    /// 전에 저장한 로그인. 그 연결은 Hub에도 남았을 수 있다. 새 로그인이 바뀔 때부터 로그아웃할 때까지 기록 파일을 한 번도
    /// 쓰지 못했고 끝내 쓰지 못한 채 꺼지면, 파일에 남은 표식 때문에 다음 실행이 이 로그인으로 시작한다.
    pub login: bool,
    /// 데이터 키. 만료된 로그인의 키는 다시 로그인하면 쓰므로 여기에 들지 않는다.
    pub key: bool,
    /// 그 데이터 키를 버린다고 기록 파일에 적지도 못했다. 이번 실행에서는 쓰지 않고, 다음에 기록을 쓸 때와 끝날 때 다시
    /// 적는다. 끝내 적지 못하고 꺼지면 다음 실행에서 같은 계정으로 로그인했을 때 그 키가 쓰일 수 있다. 다른 계정에서는
    /// 쓰이지 않는다.
    pub key_unmarked: bool,
}

/// [`Local::open`]의 결과.
#[derive(Debug, Clone)]
pub(crate) enum Opened {
    SignedIn(SignedIn, RecordWrite),
    /// 로그인되어 있지 않다. `key_store`가 있으면 키 저장소를 쓸 수 없다. 그래도 로그인은 된다.
    SignedOut {
        key_store: Option<KeyError>,
        /// 앞선 로그아웃이 남긴 항목을 지워 본 뒤에도 남았을 수 있는 것.
        left: LeftItems,
        record: RecordWrite,
    },
    /// 로그인한 기록은 있는데 키 저장소가 잠겼거나 거부했다. 아무것도 지우지 않았다. 다시 부르면 다시 읽는다.
    Locked(KeyError),
    /// 기록 파일을 쓸 수 없다. 로그인과 저장 칸 작업을 받지 않는다. 다시 부르면 다시 읽는다.
    Unusable(RecordsProblem),
}

/// [`Local::data_key`]의 결과.
#[derive(Debug, Clone)]
pub(crate) enum DataKeyRead {
    /// 계정과 키 상태가 모두 맞는 키.
    Key(DataKey),
    /// 쓸 수 있는 키가 없다. 암호화된 계정은 잠긴 상태다.
    None,
    /// 이 계정의 키가 있지만 다른 키 상태의 것이라 쓸 수 없다. 잠긴 상태다.
    Other,
    /// 키 저장소가 잠겼거나 거부했다. 아무것도 지우지 않았다.
    Locked(KeyError),
}

/// [`Local::sign_out`]의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SignOut {
    /// 데이터 키와 토큰을 모두 지웠다.
    Done(RecordWrite),
    /// 그사이 로그인이 만료돼 토큰은 이미 지워졌고 데이터 키를 지웠다. 지우지 못했으면 남은 것과 까닭이 있다. 그 키는 쓰지 않는다.
    Expired(Option<(LeftItems, KeyError)>, RecordWrite),
    /// 데이터 키를 지우지 못해 거기서 멈췄다. 바뀐 것이 없다.
    KeyKept(KeyError),
    /// 데이터 키는 지웠거나 쓰지 않게 했고, 토큰은 지우지 못했다. 로그인은 그대로다. 앞서 시작한 일의 데이터 키는 더 받지
    /// 않는다.
    LoginKept(KeyError, RecordWrite),
    /// 메모리에만 있던 로그인을 로그아웃했다. 키 저장소가 없어져, 앞서 저장한 토큰이나 데이터 키가 거기 남았을 수 있다.
    /// 남은 것은 쓰지 않고(기록도 쓰지 못했을 때의 예외는 [`LeftItems`]에 있다), 저장소를 다시 쓸 수 있을 때 [`Local::open`]과
    /// 다음 로그인이 지운다. 그 뒤에 무엇이 남았는지는 [`Opened::SignedOut`]이 알려 준다.
    ItemsLeft(LeftItems, KeyError, RecordWrite),
}

/// [`Local::forget_records`]의 결과.
#[derive(Debug, Clone)]
pub(crate) enum ForgetRecords {
    /// 기록이 이제 손상되지 않았다. 지운 것이 없다. 다시 읽은 결과다.
    NotDamaged(Opened),
    /// 키 저장소의 항목을 읽지 못했거나 지우지 못해 멈췄다. 파일은 그대로다.
    ItemsKept(KeyError),
    /// 항목을 지웠다.
    Forgotten {
        /// 지운 로그인의 토큰. Hub와의 연결을 끊는 데만 쓴다.
        login: Option<RefreshToken>,
        /// 파일을 옮기지 못했으면 시스템의 문구. 다시 부르면 파일만 옮긴다.
        file_kept: Option<String>,
    },
}

/// 바뀐 기록이 파일에 있는지. 어느 쪽이든 [`Local`]은 새 값을 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordWrite {
    Written,
    /// 파일에는 쓰지 못했다. 다음에 기록을 쓸 때와 끝날 때 다시 쓴다. 까닭은 시스템의 문구다.
    InMemory(String),
}

/// 그 표식의 로그인이 이 기기에 성립해 있지 않다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this login is not the one signed in on this device")]
pub struct NotSignedIn;

/// 데이터 키를 만들거나 읽는 일 하나가 시작한 때. [`Local::key_work`]가 준다.
///
/// 로그아웃이 데이터 키를 지우면 그 앞에 받은 값은 새로 받은 값과 달라진다. 그래서 늦게 끝난 일을 가려낼 수 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeyWork {
    mark: LoginMark,
    sign_outs: u64,
}

impl KeyWork {
    pub(crate) fn mark(self) -> LoginMark {
        self.mark
    }
}

/// [`Local::accept`]의 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Accepted {
    pub(crate) standing: Standing,
    /// 받아들인 키 상태와 같은 지문이 있다.
    pub(crate) noted: bool,
}

/// 데이터 키나 계정 기록을 받지 않았다. 그 일을 시작한 뒤에 로그아웃했거나 로그인이 바뀌었다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the data key belongs to work that began before the login ended")]
pub(crate) struct LateKey;

/// Hub가 확정한 암호 작업을 이 컴퓨터에 남긴 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// 새 데이터 키를 둔 곳. 암호를 끄는 작업에는 새 키가 없다.
    pub storage: Option<Storage>,
    pub record: RecordWrite,
}

/// worker가 끝나 답이 오지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the worker for the login data has stopped")]
pub struct Stopped;

/// worker에 맡긴 일의 답. 버려도 일은 한다.
#[must_use]
pub struct Reply<T>(Receiver<T>);

impl<T> fmt::Debug for Reply<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Reply(..)")
    }
}

impl<T> Reply<T> {
    /// 답이 올 때까지 막는다. 키 저장소의 잠금 해제 창을 기다릴 수 있으므로 메인 루프에서 부르지 않는다.
    pub fn wait(self) -> Result<T, Stopped> {
        self.0.recv().map_err(|_| Stopped)
    }

    /// `limit`까지만 기다린다. 아직 답이 없으면 `None`이다.
    pub fn wait_for(&self, limit: Duration) -> Option<Result<T, Stopped>> {
        match self.0.recv_timeout(limit) {
            Ok(value) => Some(Ok(value)),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Err(Stopped)),
        }
    }

    /// 기다리지 않고 본다.
    pub fn poll(&self) -> Option<Result<T, Stopped>> {
        match self.0.try_recv() {
            Ok(value) => Some(Ok(value)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(Stopped)),
        }
    }
}

type Job = Box<dyn FnOnce(&mut Worker) + Send>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 아직 성립하지 않은 시도의 표식. 메인 루프가 기다리지 않고 취소할 수 있게 worker 밖에 둔다. 잠금을 쥔 채 다른
/// 일을 하지 않는다.
#[derive(Default)]
struct Attempt(Mutex<Option<LoginMark>>);

impl Attempt {
    fn lock(&self) -> MutexGuard<'_, Option<LoginMark>> {
        lock(&self.0)
    }

    fn is(&self, mark: LoginMark) -> bool {
        *self.lock() == Some(mark)
    }

    /// `mark`가 아직 지금 시도이면 끝내고 참을 돌려준다.
    fn finish(&self, mark: LoginMark) -> bool {
        self.lock().take_if(|current| *current == mark).is_some()
    }
}

/// worker의 손잡이. 사본은 같은 worker를 쓴다. 모두 사라지면 worker는 받은 일을 마치고 끝난다.
///
/// [`Reply`]를 주는 함수는 일을 맡기기만 하고 바로 돌아온다. 한 Tasty 홈에는 하나만 둔다.
///
/// 로그인의 성립, 로그아웃, 기록 지우기는 Hub의 연결과 세션을 함께 다뤄야 하므로 여기서 공개하지 않는다.
/// [`Account`](crate::Account)가 한다.
#[derive(Clone)]
pub struct Local {
    jobs: Sender<Job>,
    attempt: Arc<Attempt>,
    /// 마지막으로 성립한 로그인. 만료돼도 남는다.
    established: Arc<Mutex<Option<LoginMark>>>,
    sign_outs: Arc<AtomicU64>,
}

impl Local {
    /// worker를 띄운다. 키 저장소와 파일은 아직 읽지 않는다.
    pub(crate) fn start(
        home: &Path,
        hub: &HubUrl,
        store: Box<dyn KeyStore>,
    ) -> std::io::Result<Self> {
        let (jobs, inbox) = mpsc::channel::<Job>();
        let attempt = Arc::new(Attempt::default());
        let sign_outs = Arc::new(AtomicU64::new(0));
        let established = Arc::<Mutex<_>>::default();
        let shared = worker::Shared {
            attempt: attempt.clone(),
            established: established.clone(),
            sign_outs: sign_outs.clone(),
        };
        let mut worker = Worker::new(home, hub, store, shared);
        std::thread::Builder::new()
            .name("hub-local".to_owned())
            .spawn(move || {
                for job in inbox {
                    job(&mut worker);
                }
                worker.flush();
            })?;
        Ok(Self {
            jobs,
            attempt,
            established,
            sign_outs,
        })
    }

    fn ask<T: Send + 'static>(
        &self,
        run: impl FnOnce(&mut Worker) -> T + Send + 'static,
    ) -> Reply<T> {
        let (answer, reply) = mpsc::sync_channel(1);
        let job: Job = Box::new(move |worker| {
            if answer.send(run(worker)).is_err() {
                tracing::debug!("nobody waits for this answer about the login data");
            }
        });
        if self.jobs.send(job).is_err() {
            tracing::error!("the worker for the login data has stopped");
        }
        Reply(reply)
    }

    /// 이 기기의 로그인을 읽는다. 로그인한 기록이나 남은 항목이 없으면 키 저장소를 부르지 않는다.
    ///
    /// 키 저장소가 잠겨 있으면 OS가 잠금 해제 창을 띄우므로 앱을 켤 때가 아니라 필요할 때 부른다.
    pub(crate) fn open(&self) -> Reply<Opened> {
        self.ask(Worker::open)
    }

    /// 로그아웃한 뒤 남았을 수 있는 항목과 기록의 상태. 키 저장소를 부르지 않는다.
    pub(crate) fn left_items(&self) -> Reply<(LeftItems, RecordWrite)> {
        self.ask(|worker| (worker.left_items(), worker.record_state()))
    }

    /// 앞의 일이 바꾼 기록이 파일에 있는지. 결과에 이것이 없는 일(로그인, 토큰 갱신과 만료, 데이터 키를 두거나 읽거나 지우기)
    /// 뒤에 읽어 쓰지 못한 기록을 사용자에게 알린다. 파일을 쓰지 않고 키 저장소를 부르지 않는다.
    pub fn record(&self) -> Reply<RecordWrite> {
        self.ask(|worker| worker.record_state())
    }

    /// 새 로그인 시도를 지금 시도로 둔다. 앞 시도는 더 성립할 수 없다. 기다리지 않는다.
    ///
    /// 토큰을 받으면 [`login_store`](Self::login_store)를 `Session::start`에 준다. 거기서 하는 첫 저장이 성공하면
    /// 로그인이 성립한 것이다.
    pub(crate) fn begin_attempt(&self) -> Result<LoginMark, StoreError> {
        let mark = LoginMark::new()?;
        *self.attempt.lock() = Some(mark);
        Ok(mark)
    }

    /// 아직 성립하지 않은 시도를 취소한다. 기다리지 않는다. 이미 성립했거나 지금 시도가 아니면 거짓이고 바뀌는 것이
    /// 없다.
    pub(crate) fn cancel_attempt(&self, mark: LoginMark) -> bool {
        self.attempt.finish(mark)
    }

    /// `mark` 로그인의 토큰을 받는 곳.
    pub(crate) fn login_store(&self, mark: LoginMark) -> LoginStore {
        LoginStore {
            local: self.clone(),
            mark,
        }
    }

    /// 로그인 `mark`의 토큰이 지금 어디에 있는지.
    pub fn storage(&self, mark: LoginMark) -> Reply<Result<Storage, NotSignedIn>> {
        self.ask(move |worker| worker.storage(mark))
    }

    /// 로그인 `mark`의 계정의 데이터 키가 지금 어디에 있는지. 가진 키가 없거나 아직 읽지 않았으면 `None`이다. 로그인의 토큰을 둔 곳과
    /// 다를 수 있다.
    pub fn key_storage(&self, mark: LoginMark) -> Reply<Result<Option<Storage>, NotSignedIn>> {
        self.ask(move |worker| worker.key_storage(mark))
    }

    /// 로그인한 계정의 데이터 키를 읽는다. `state`는 지금 Hub에 있는 키 상태의 해시다.
    pub(crate) fn data_key(
        &self,
        mark: LoginMark,
        state: KeyStateHash,
    ) -> Reply<Result<DataKeyRead, NotSignedIn>> {
        self.ask(move |worker| worker.data_key(mark, state))
    }

    /// 데이터 키를 만들거나 읽는 일을 시작할 때 받는다. 기다리지 않는다.
    ///
    /// 끝난 뒤에 받은 값과 다르면 그사이 로그아웃이 데이터 키를 지운 것이다. 그 일의 결과를 쓰지 않는다.
    pub(crate) fn key_work(&self, mark: LoginMark) -> KeyWork {
        KeyWork {
            mark,
            sign_outs: self.sign_outs.load(Ordering::SeqCst),
        }
    }

    /// 그 로그인 뒤에 다른 로그인이 성립했다. 기다리지 않는다.
    pub(crate) fn is_replaced(&self, mark: LoginMark) -> bool {
        let established = *lock(&self.established);
        established.is_some_and(|current| current != mark)
    }

    /// `work`에서 얻은 데이터 키를 둔다. 앞의 키는 바뀐다. 실행하는 순간 `work`를 대조하므로, 로그아웃보다 늦게 온 키가
    /// 방금 지운 키를 되살리지 못한다.
    pub(crate) fn store_data_key(
        &self,
        work: KeyWork,
        state: KeyStateHash,
        key: DataKey,
    ) -> Reply<Result<Storage, LateKey>> {
        self.ask(move |worker| worker.store_data_key(work, state, key))
    }

    /// Hub가 준 상태를 기록과 비교하고, 받아들였으면 기록을 올리고 지문을 견준다. 그사이에 다른 일이 끼지 않는다.
    pub(crate) fn accept(
        &self,
        work: KeyWork,
        account: Uuid,
        seen: Seen,
        now: KeysNow,
    ) -> Reply<Result<Accepted, LateKey>> {
        self.ask(move |worker| worker.accept(work, account, &seen, &now))
    }

    /// 새 복구 키를 만드는 변경의 지문을 적는다. 답이 온 뒤에 변경을 보낸다. 파일에 쓰지 못한 것은 메모리에 남는다.
    pub(crate) fn note_key(
        &self,
        work: KeyWork,
        account: Uuid,
        note: KeyNote,
    ) -> Reply<Result<RecordWrite, LateKey>> {
        self.ask(move |worker| worker.note_key(work, account, note))
    }

    /// 지문 하나를 지운다. 로그인하지 않았어도 한다.
    pub(crate) fn drop_note(&self, account: Uuid, state: KeyStateHash) -> Reply<RecordWrite> {
        self.ask(move |worker| worker.drop_note(account, state))
    }

    /// 사용자가 새 복구 키를 간직했다고 했다. 다음 실행이 그 키를 잃었다고 알리지 않는다.
    pub fn key_is_kept(&self, key: &NewKey) -> Reply<RecordWrite> {
        self.drop_note(key.account_id(), key.note().state)
    }

    /// `snapshot`의 키 상태를 만든 변경의 지문을 지운다. 사용자가 잃은 키의 알림을 닫았다. 다른 지문은 남는다.
    pub fn close_key_note(&self, snapshot: &Snapshot) -> Option<Reply<RecordWrite>> {
        let state = KeyStateHash::of(snapshot.key_state()?);
        Some(self.drop_note(snapshot.account_id(), state))
    }

    /// Hub가 확정한 것으로 기록을 올린다. 낮추지 않는다. `keys`가 평문이면 남은 데이터 키를 먼저 지운다.
    pub(crate) fn raise(
        &self,
        work: KeyWork,
        account: Uuid,
        keys: Option<(Mode, KeyEpoch)>,
        generations: [Option<Generation>; 3],
    ) -> Reply<Result<RecordWrite, LateKey>> {
        self.ask(move |worker| worker.raise(work, account, keys, generations))
    }

    /// Hub가 확정한 암호 작업을 남긴다. 새 데이터 키를 두고(평문이면 남은 키를 지우고) 그다음 기록을 올린다. `work` 뒤에
    /// 로그아웃했으면 아무것도 하지 않고 `None`을 준다.
    pub(crate) fn keep(
        &self,
        work: KeyWork,
        account: Uuid,
        key: Option<(KeyStateHash, DataKey)>,
        keys: (Mode, KeyEpoch),
        generations: [Option<Generation>; 3],
    ) -> Reply<Option<Kept>> {
        self.ask(move |worker| {
            let storage = key.map(|(state, key)| worker.store_data_key(work, state, key));
            Some(Kept {
                storage: storage.transpose().ok()?,
                record: worker.raise(work, account, Some(keys), generations).ok()?,
            })
        })
    }

    /// 데이터 키를 지우고, 그다음 `account`의 기록을 지운다. 키를 지우지 못하면 기록도 그대로다. `now`와 같은 지문만 남긴다.
    /// 잃은 복구 키의 알림이 기록을 지운 뒤에도 나와야 한다.
    pub(crate) fn forget_account(
        &self,
        work: KeyWork,
        account: Uuid,
        now: Option<KeyStateHash>,
    ) -> Reply<Result<Result<RecordWrite, KeyError>, LateKey>> {
        self.ask(move |worker| worker.forget_account(work, account, now))
    }

    /// 데이터 키를 지우고, 그다음 토큰을 지운다. Hub에는 알리지 않는다.
    pub(crate) fn sign_out(&self, mark: LoginMark) -> Reply<Result<SignOut, NotSignedIn>> {
        self.ask(move |worker| worker.sign_out(mark))
    }

    /// 손상된 기록([`RecordsProblem::Damaged`])과 키 저장소의 항목을 지운다. 파일은 `.bak`을 붙인 이름으로 옮긴다. 처음
    /// 쓰는 기기가 되므로 사용자의 확인을 받고 부른다. Hub에는 알리지 않는다.
    pub(crate) fn forget_records(&self) -> Reply<ForgetRecords> {
        self.ask(Worker::forget_records)
    }

    /// 저장된 기기 이름. 파일에 적힌 그대로이므로 `DeviceName`의 규칙에 맞지 않을 수 있다.
    pub fn device_name(&self) -> Reply<Result<Option<String>, RecordsProblem>> {
        self.ask(|worker| Ok(worker.records()?.device_name.clone()))
    }

    pub fn set_device_name(
        &self,
        name: Option<DeviceName>,
    ) -> Reply<Result<RecordWrite, RecordsProblem>> {
        self.ask(move |worker| {
            worker.records()?.device_name = name.map(|name| name.as_str().to_owned());
            let written = worker.write_records();
            worker.settle();
            Ok(written)
        })
    }

    /// 이 기기가 `account`에서 마지막으로 본 상태. 로그인하지 않았어도 읽는다.
    pub(crate) fn device_record(
        &self,
        account: Uuid,
    ) -> Reply<Result<Option<DeviceRecord>, RecordsProblem>> {
        self.ask(move |worker| {
            worker.records()?;
            Ok(worker.hub().accounts.get(&account).copied())
        })
    }

    /// 시험이 기록을 원하는 값으로 둔다. 앱은 비교하지 않고 바꾸지 않는다.
    #[cfg(test)]
    pub(crate) fn set_device_record(
        &self,
        account: Uuid,
        record: DeviceRecord,
    ) -> Reply<Result<RecordWrite, RecordsProblem>> {
        self.ask(move |worker| {
            worker.records()?;
            worker.hub().accounts.insert(account, record);
            let written = worker.write_records();
            worker.settle();
            Ok(written)
        })
    }

    /// 앞서 쓰지 못한 기록이 있으면 다시 쓴다. 앱을 끌 때 [`Reply::wait_for`]로 기다린다. 메모리에만 둔 비밀은 옮기지
    /// 않으므로 키 저장소를 부르지 않는다.
    pub fn flush(&self) -> Reply<()> {
        self.ask(Worker::flush)
    }
}

/// 로그인 하나의 토큰을 [`Local`]에 맡기는 `TokenStore`.
///
/// worker가 실행하는 순간 표식을 대조한다. 그래서 로그아웃했거나 바뀐 로그인의 늦은 저장과 삭제는 지금 로그인을
/// 건드리지 못한다.
///
/// `save`와 `clear`는 worker가 답할 때까지 기한 없이 막는다. worker는 OS의 잠금 해제 창이나 응답하지 않는 키 저장소를
/// 기다릴 수 있다. 그래서 이것을 쓰는 `Session`의 함수도 메인 루프에서 부르지 않는다.
///
/// 키 저장소나 기록 파일에 쓰지 못하고 메모리에만 둔 것은 실패가 아니다. [`Local::storage`]가 어디에 있는지 알려
/// 준다.
pub(crate) struct LoginStore {
    local: Local,
    mark: LoginMark,
}

impl TokenStore for LoginStore {
    fn save(&self, tokens: &TokenSet) -> Result<(), StoreError> {
        let (mark, account, token) = (self.mark, tokens.account_id, tokens.refresh_token.clone());
        self.local
            .ask(move |worker| worker.save(mark, account, token))
            .wait()
            .unwrap_or_else(|stopped| Err(StoreError(stopped.to_string())))
    }

    fn clear(&self) {
        let mark = self.mark;
        if self
            .local
            .ask(move |worker| worker.clear(mark))
            .wait()
            .is_err()
        {
            tracing::error!("could not delete the login: the worker has stopped");
        }
    }
}
