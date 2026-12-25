//! 계정 하나의 로그인, 세션, 로그아웃.
//!
//! 기다리는 일은 이름 붙인 스레드에서 하고 결과를 `done`으로 준다. `done`은 대개 그 스레드에서 불리므로 결과를 채널에
//! 넣고 바로 돌아오게 한다. 기다리는 방향은 늘 이 스레드들에서 [`Local`]의 worker로만 간다.

use std::fmt;
use std::io;
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tasty_account_hub::{
    AccountProfile, AppClient, HubClient, HubUrl, Session, SetupError, TokenError, TokenSet, Uuid,
};

use crate::describe;
use crate::local::{
    ForgetRecords, KeyWork, LeftItems, Local, LoginMark, NotSignedIn, Opened, RecordWrite, Reply,
    SignOut, SignedIn, Stopped, Storage,
};
use crate::login::SignIn;
use crate::records::RecordsProblem;
use crate::shown::Shown;
use crate::vault::{KeyError, KeyStore};
use crate::work::{Dropped, Late, Work};

/// 로그아웃할 때 Hub의 답을 기다리는 시간. 그 뒤에 온 답은 버린다.
const REVOKE_LIMIT: Duration = Duration::from_secs(5);

/// Tasty 홈 하나와 Hub 하나의 계정. 사본은 같은 것을 가리킨다.
#[derive(Clone)]
pub struct Account {
    pub(crate) shared: Arc<Shared>,
}

pub(crate) struct Shared {
    pub(crate) local: Local,
    pub(crate) hub: HubUrl,
    /// 처음 쓸 때 만든다. 인증서를 읽을 수 있어 메인 루프에서 만들지 않는다.
    client: Mutex<Option<HubClient>>,
    /// 성립한 로그인. refresh token 하나에 세션이 둘이면 한쪽이 토큰을 바꾼 뒤 다른 쪽이 옛 토큰을 보내 Hub가 로그인을
    /// 폐기한다. 그래서 세션은 이 잠금을 쥔 채로만 만든다. 메인 루프에서 잡지 않는다.
    current: Mutex<Option<Login>>,
    /// 마지막 로그인 시도.
    pub(crate) attempt: Mutex<Option<SignIn>>,
}

/// [`Account::open`]의 결과.
#[derive(Debug, Clone)]
pub enum AccountOpened {
    SignedIn {
        login: Login,
        storage: Storage,
        /// 앞서 바뀐 기록이 파일에 있는지.
        record: RecordWrite,
    },
    /// 로그인되어 있지 않다. `key_store`가 있으면 키 저장소를 쓸 수 없다. 그래도 로그인은 된다.
    SignedOut {
        key_store: Option<KeyError>,
        /// 앞선 로그아웃이 남긴 항목을 지워 본 뒤에도 남았을 수 있는 것. 로그아웃이 남은 항목을 알렸을 때 그 알림을 고치거나
        /// 없애는 데 쓴다.
        left: LeftItems,
        /// 앞서 바뀐 기록이 파일에 있는지. 만료된 로그인을 지운 것도 여기서 알 수 있다.
        record: RecordWrite,
    },
    /// 키 저장소가 잠겼거나 거부했다. 다시 부르면 다시 읽는다.
    Locked(KeyError),
    /// 기록 파일을 쓸 수 없다.
    Unusable(RecordsProblem),
    /// 이 앱에서 Hub에 요청할 준비를 하지 못했다. 까닭은 시스템의 문구다.
    Failed(String),
}

/// Hub에 남은 이 앱의 연결.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubLink {
    /// 끊었거나, 이미 끝난 연결이었다.
    Ended,
    /// 끊지 못했거나 답을 제때 받지 못했다. Hub 웹의 연결된 앱 목록에서 끊을 수 있다.
    MayRemain,
}

/// 로그인한 계정의 비밀을 이 컴퓨터에 둔 곳. 하나만 저장하지 못했을 수 있으므로 따로 든다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAt {
    pub login: Storage,
    /// 가진 데이터 키가 없으면 없다.
    pub key: Option<Storage>,
}

/// [`Account::sign_out`]의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignOutEnd {
    /// 이 컴퓨터에서 로그아웃했다.
    SignedOut {
        /// 키 저장소가 없어져, 앞서 저장한 항목이 거기 남았을 수 있으면 무엇인지와 그 까닭.
        items_left: Option<(LeftItems, KeyError)>,
        /// 로그아웃한 것을 기록 파일에 적었는지. `items_left`와 별개이고 둘 다일 수 있다.
        record: RecordWrite,
        link: HubLink,
    },
    /// 데이터 키를 지우지 못했다. 바뀐 것이 없고 Hub에 알리지 않았다.
    KeyKept(KeyError),
    /// 토큰을 지우지 못했다. 로그인은 그대로고 저장 칸은 잠겼다. Hub에 알리지 않았다.
    LoginKept {
        error: KeyError,
        /// 지운 데이터 키를 기록 파일에 적었는지.
        record: RecordWrite,
    },
    /// 그 로그인은 이미 끝나 있었다.
    AlreadyOut,
}

/// [`Account::forget_records`]의 결과.
#[derive(Debug, Clone)]
pub enum ForgetEnd {
    /// 기록이 이제 손상되지 않았다. 지운 것이 없다. 다시 읽은 결과다.
    NotDamaged(AccountOpened),
    /// 키 저장소의 항목을 읽지 못했거나 지우지 못해 멈췄다. 파일은 그대로고 Hub에 알리지 않았다.
    ItemsKept(KeyError),
    Forgotten {
        /// 지운 로그인의 연결. 읽히는 로그인이 없어 Hub에 요청하지 않았으면 `None`이다. 그때는 앞서 끊지 못한 연결이 있었는지
        /// 알 수 없다.
        link: Option<HubLink>,
        /// 파일을 옮기지 못했으면 시스템의 문구.
        file_kept: Option<String>,
    },
}

impl Account {
    /// [`Local`]의 worker를 띄운다. 키 저장소와 파일은 아직 읽지 않고 Hub에 요청하지 않는다.
    pub fn start(home: &Path, hub: &HubUrl, store: Box<dyn KeyStore>) -> io::Result<Self> {
        Ok(Self {
            shared: Arc::new(Shared {
                local: Local::start(home, hub, store)?,
                hub: hub.clone(),
                client: Mutex::default(),
                current: Mutex::default(),
                attempt: Mutex::default(),
            }),
        })
    }

    /// 이 컴퓨터에 둔 기기 이름, 계정 기록, 데이터 키.
    pub fn local(&self) -> &Local {
        &self.shared.local
    }

    /// 저장된 로그인을 읽어 잇는다. Hub에는 아직 요청하지 않는다. 이미 로그인했으면 같은 로그인을 준다.
    ///
    /// 오류는 스레드를 띄우지 못한 것이고, 그때는 `done`을 부르지 않는다. 다른 함수도 같다.
    pub fn open(&self, done: impl FnOnce(AccountOpened) + Send + 'static) -> io::Result<()> {
        let shared = self.shared.clone();
        spawn("hub-open", move || {
            done(match shared.local.open().wait() {
                Ok(opened) => shared.adopt(opened),
                Err(stopped) => AccountOpened::Failed(stopped.to_string()),
            });
        })
    }

    /// 앞서 맡긴 일이 끝난 뒤, 바뀐 기록이 파일에 있는지와 `login`의 토큰과 데이터 키를 둔 곳을 읽는다. 그 로그인이 끝났으면
    /// 둔 곳은 `None`이다.
    ///
    /// 결과에 [`RecordWrite`]가 없는 일(저장 칸 읽기, 토큰 갱신과 만료) 뒤에 부른다. 기록을 다시 쓰는 데 성공한 일은 메모리에만
    /// 있던 토큰과 키를 키 저장소로 옮기므로 둔 곳도 달라질 수 있다. 파일을 쓰지 않고 키 저장소를 부르지 않는다.
    pub fn settled(
        &self,
        login: Option<&Login>,
        done: impl FnOnce(RecordWrite, Option<StoredAt>) + Send + 'static,
    ) -> io::Result<()> {
        let local = self.shared.local.clone();
        let mark = login.map(Login::mark);
        spawn("hub-settled", move || {
            let stored = mark.and_then(|mark| {
                Some(StoredAt {
                    login: local.storage(mark).wait().ok()?.ok()?,
                    key: local.key_storage(mark).wait().ok()?.ok()?,
                })
            });
            // 답이 없으면 worker가 끝났다. 앱을 끄는 중이라 알릴 것이 없다.
            if let Ok(record) = local.record().wait() {
                done(record, stored);
            }
        })
    }

    /// 이 컴퓨터에서 로그아웃하고, 되었을 때만 Hub에 알린다. 그 로그인의 요청이 끝나기를 기다리지 않는다. 늦게 온 요청의
    /// 결과는 버린다. Hub의 답은 5초까지만 기다린다.
    ///
    /// 돌아왔을 때는 이미 [`Local`]의 worker에 맡겼다. 그 뒤에 부른 [`Local::flush`]는 이 로그아웃 다음에 끝난다.
    pub fn sign_out(
        &self,
        login: &Login,
        done: impl FnOnce(SignOutEnd) + Send + 'static,
    ) -> io::Result<()> {
        let shared = self.shared.clone();
        let ask = || self.shared.local.sign_out(login.mark());
        spawn_after("hub-sign-out", ask, {
            let login = login.clone();
            move |result| done(shared.sign_out(login, result))
        })
    }

    /// 손상된 기록과 키 저장소의 항목을 지우고, 읽히는 로그인이 있었으면 Hub와의 연결을 끊는다. 사용자의 확인을 받고
    /// 부른다. [`sign_out`](Self::sign_out)처럼 돌아왔을 때는 이미 맡겼다.
    pub fn forget_records(&self, done: impl FnOnce(ForgetEnd) + Send + 'static) -> io::Result<()> {
        let shared = self.shared.clone();
        let ask = || self.shared.local.forget_records();
        spawn_after("hub-forget", ask, move |result| {
            done(shared.forget_records(result));
        })
    }
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Account")
            .field("hub", &self.shared.hub)
            .finish_non_exhaustive()
    }
}

impl Shared {
    pub(crate) fn client(&self) -> Result<HubClient, SetupError> {
        let mut client = lock(&self.client);
        if let Some(client) = &*client {
            return Ok(client.clone());
        }
        Ok(client.insert(HubClient::new(self.hub.clone())?).clone())
    }

    fn adopt(&self, opened: Opened) -> AccountOpened {
        let (signed_in, record) = match opened {
            Opened::SignedIn(signed_in, record) => (signed_in, record),
            Opened::SignedOut {
                key_store,
                left,
                record,
            } => {
                return AccountOpened::SignedOut {
                    key_store,
                    left,
                    record,
                };
            }
            Opened::Locked(error) => return AccountOpened::Locked(error),
            Opened::Unusable(problem) => return AccountOpened::Unusable(problem),
        };
        match self.resume(signed_in) {
            Ok(Some((login, storage))) => AccountOpened::SignedIn {
                login,
                storage,
                record,
            },
            Ok(None) => match self.local.left_items().wait() {
                Ok((left, record)) => AccountOpened::SignedOut {
                    key_store: None,
                    left,
                    record,
                },
                Err(stopped) => AccountOpened::Failed(stopped.to_string()),
            },
            Err(reason) => {
                tracing::warn!("could not resume the Tasty Hub login: {reason}");
                AccountOpened::Failed(reason)
            }
        }
    }

    /// 그사이 로그아웃했거나 로그인이 바뀌었으면 `None`이다.
    fn resume(&self, signed_in: SignedIn) -> Result<Option<(Login, Storage)>, String> {
        let mark = signed_in.mark;
        let mut current = lock(&self.current);
        // 잠금을 쥔 뒤에 다시 본다. 새 로그인이 먼저 성립했으면 그 세션을 앞 로그인의 것으로 바꾸면 안 된다.
        let Ok(Ok(storage)) = self.local.storage(mark).wait() else {
            return Ok(None);
        };
        if let Some(login) = current.as_ref().filter(|login| login.mark() == mark) {
            return Ok(Some((login.clone(), storage)));
        }
        let client = self.client().map_err(|error| error.to_string())?;
        let jobs = start_requests().map_err(|error| error.to_string())?;
        let session = Session::restore(
            client,
            AppClient::Desktop,
            signed_in.account,
            signed_in.refresh_token,
            Arc::new(self.local.login_store(mark)),
        );
        let login = current.insert(Login::new(self.local.clone(), mark, session, jobs));
        Ok(Some((login.clone(), storage)))
    }

    /// 받은 토큰으로 로그인을 성립시킨다. 실패하면 이 컴퓨터에 남는 것이 없다.
    ///
    /// 앞서 성립해 있던 로그인이 있으면 함께 준다. 앞 시도가 성립한 순간에 새 시도가 시작되면 그렇게 된다. 이 컴퓨터에서는
    /// 이미 바뀌었으므로 부른 쪽이 [`end_replaced`](Login::end_replaced)로 그 연결을 끊는다.
    pub(crate) fn establish(
        &self,
        mark: LoginMark,
        tokens: &TokenSet,
    ) -> Result<(Login, Option<Login>), String> {
        let mut current = lock(&self.current);
        let client = self.client().map_err(|error| error.to_string())?;
        // 성립한 뒤에는 실패할 것이 없게 요청 worker를 먼저 띄운다.
        let jobs = start_requests().map_err(|error| error.to_string())?;
        let store = Arc::new(self.local.login_store(mark));
        let session = Session::start(client, AppClient::Desktop, tokens, store)
            .map_err(|error| error.to_string())?;
        let login = Login::new(self.local.clone(), mark, session, jobs);
        let replaced = current.replace(login.clone());
        Ok((login, replaced))
    }

    /// worker가 로그아웃한 결과를 받아 마무리한다.
    fn sign_out(
        &self,
        login: Login,
        result: Result<Result<SignOut, NotSignedIn>, Stopped>,
    ) -> SignOutEnd {
        let (items_left, record) = match result {
            Ok(Ok(SignOut::Done(record))) => (None, record),
            Ok(Ok(SignOut::ItemsLeft(items, error, record))) => (Some((items, error)), record),
            Ok(Ok(SignOut::Expired(items_left, record))) => {
                lock(&self.current).take_if(|current| current.mark() == login.mark());
                // 연결은 Hub가 이미 끊었다.
                return SignOutEnd::SignedOut {
                    items_left,
                    record,
                    link: HubLink::Ended,
                };
            }
            Ok(Ok(SignOut::KeyKept(error))) => return SignOutEnd::KeyKept(error),
            Ok(Ok(SignOut::LoginKept(error, record))) => {
                return SignOutEnd::LoginKept { error, record };
            }
            Ok(Err(_)) => return SignOutEnd::AlreadyOut,
            Err(stopped) => {
                return SignOutEnd::KeyKept(KeyError::Unavailable(stopped.to_string()));
            }
        };
        lock(&self.current).take_if(|current| current.mark() == login.mark());
        let link = end_link(move || login.0.session.logout());
        SignOutEnd::SignedOut {
            items_left,
            record,
            link,
        }
    }

    /// worker가 기록을 지운 결과를 받아 마무리한다.
    fn forget_records(&self, result: Result<ForgetRecords, Stopped>) -> ForgetEnd {
        let (login, file_kept) = match result {
            Ok(ForgetRecords::Forgotten { login, file_kept }) => (login, file_kept),
            Ok(ForgetRecords::NotDamaged(opened)) => {
                return ForgetEnd::NotDamaged(self.adopt(opened));
            }
            Ok(ForgetRecords::ItemsKept(error)) => return ForgetEnd::ItemsKept(error),
            Err(stopped) => {
                return ForgetEnd::ItemsKept(KeyError::Unavailable(stopped.to_string()));
            }
        };
        let link = match (login, self.client()) {
            (None, _) => None,
            (Some(token), Ok(client)) => Some(end_link(move || {
                client.revoke(AppClient::Desktop, token.expose())
            })),
            (Some(_), Err(error)) => {
                tracing::warn!("could not disconnect from the Tasty Hub: {error}");
                Some(HubLink::MayRemain)
            }
        };
        ForgetEnd::Forgotten { link, file_kept }
    }
}

/// `ask`는 부른 스레드에서 worker에 맡기고 답은 새 스레드에서 기다린다. 그래서 바로 이어서 앱을 꺼도 맡긴 일이 끝내기보다
/// 앞선다. 스레드를 먼저 띄우므로 오류면 맡긴 것이 없다.
fn spawn_after<T: Send + 'static>(
    name: &str,
    ask: impl FnOnce() -> Reply<T>,
    finish: impl FnOnce(Result<T, Stopped>) + Send + 'static,
) -> io::Result<()> {
    let (give, given) = mpsc::channel::<Reply<T>>();
    spawn(name, move || {
        finish(given.recv().map_err(|_| Stopped).and_then(Reply::wait));
    })?;
    if give.send(ask()).is_err() {
        tracing::error!("the thread that waits for the login data has stopped");
    }
    Ok(())
}

/// 연결을 끊는 요청을 보내고 [`REVOKE_LIMIT`]까지만 기다린다. 요청은 그 뒤에도 끝까지 한다.
fn end_link(revoke: impl FnOnce() -> Result<(), TokenError> + Send + 'static) -> HubLink {
    let (answer, answered) = mpsc::channel();
    let spawned = spawn("hub-revoke", move || {
        let result = revoke();
        if let Err(error) = &result {
            let error = describe::token(error);
            tracing::warn!("could not disconnect from the Tasty Hub: {error}");
        }
        if answer.send(result.is_ok()).is_err() {
            tracing::debug!("the Tasty Hub answered the sign out too late");
        }
    });
    if let Err(error) = spawned {
        tracing::warn!("could not start disconnecting from the Tasty Hub: {error}");
        return HubLink::MayRemain;
    }
    match answered.recv_timeout(REVOKE_LIMIT) {
        Ok(true) => HubLink::Ended,
        Ok(false) | Err(_) => HubLink::MayRemain,
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// 성립한 로그인 하나. 사본은 같은 세션을 쓴다. 모두 사라지면 요청 worker는 받은 일을 마치고 끝난다.
///
/// 요청은 로그인마다 worker 하나가 한 번에 하나씩 보낸다. 그래서 요청이 다른 로그인의 세션으로 갈 수 없고, 앞
/// 로그인의 요청이 끝나기를 새 로그인이 기다리지 않는다.
#[derive(Clone)]
pub struct Login(Arc<LoginInner>);

struct LoginInner {
    local: Local,
    mark: LoginMark,
    session: Session,
    jobs: Sender<Job>,
    profile: Mutex<Option<AccountProfile>>,
    /// 요청의 답에서 본 계정의 마지막 상태.
    shown: Mutex<Shown>,
    /// 받기를 맡긴 횟수.
    fetches: AtomicU64,
}

impl Login {
    fn new(local: Local, mark: LoginMark, session: Session, jobs: Sender<Job>) -> Self {
        Self(Arc::new(LoginInner {
            local,
            mark,
            session,
            jobs,
            profile: Mutex::default(),
            shown: Mutex::default(),
            fetches: AtomicU64::new(0),
        }))
    }

    pub fn mark(&self) -> LoginMark {
        self.0.mark
    }

    /// 토큰을 받을 때 정해진 계정. 저장 칸 요청에는 이것이 아니라 Hub 상태를 읽은 응답의 계정을 쓴다.
    pub fn account(&self) -> Uuid {
        self.0.session.account_id()
    }

    /// 마지막으로 읽은 계정의 표시 이름과 로그인 서비스. 저장 칸을 한 번 읽기 전에는 `None`이다. 보이기만 하고 메모리에만
    /// 둔다. 같은 계정인지는 id로 본다.
    pub fn profile(&self) -> Option<AccountProfile> {
        lock(&self.0.profile).clone()
    }

    pub(crate) fn set_profile(&self, profile: AccountProfile) {
        *lock(&self.0.profile) = Some(profile);
    }

    pub(crate) fn shown(&self) -> MutexGuard<'_, Shown> {
        lock(&self.0.shown)
    }

    pub(crate) fn session(&self) -> &Session {
        &self.0.session
    }

    pub(crate) fn local(&self) -> &Local {
        &self.0.local
    }

    /// 새 받기의 번호. 앞의 번호로 줄 서 있는 받기는 시작하지 않는다.
    pub(crate) fn next_fetch(&self) -> u64 {
        self.0.fetches.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub(crate) fn is_last_fetch(&self, turn: u64) -> bool {
        self.0.fetches.load(Ordering::SeqCst) == turn
    }

    /// 작업을 요청 worker에 맡기고 바로 돌아온다. `done`은 꼭 한 번 부른다.
    ///
    /// `started`는 작업이 바탕으로 삼은 상태를 읽을 때의 번호다. 그 뒤에 로그아웃했거나 로그인이 바뀌었으면, 그리고 다른
    /// 로그인에서 온 것이면 요청하지 않고 버린다.
    pub(crate) fn submit<T: Dropped + 'static>(
        &self,
        started: KeyWork,
        done: impl FnOnce(T) + Send + 'static,
        run: impl FnOnce(&mut Work<'_>) -> Result<T, Late> + Send + 'static,
    ) {
        let login = self.clone();
        let done = Answer::new(done);
        let job: Job = Box::new(move || {
            let mut work = Work::new(&login, started);
            let result = work.check().and_then(|()| run(&mut work));
            let result = result.and_then(|end| work.check().map(|()| end));
            done.give(result.unwrap_or_else(|Late| T::dropped()));
        });
        if self.0.jobs.send(job).is_err() {
            tracing::error!("the worker for Tasty Hub requests has stopped");
        }
    }

    /// 새 로그인으로 바뀐 이 로그인의 연결을 Hub에서 끊는다. Hub의 답을 기다리므로 메인 루프에서 부르지 않는다. 이
    /// 컴퓨터의 항목은 이미 새 로그인의 것이라 건드리지 않는다.
    pub(crate) fn end_replaced(&self) {
        if let Err(error) = self.0.session.logout() {
            let error = describe::token(&error);
            tracing::warn!("could not disconnect a replaced login from the Tasty Hub: {error}");
        }
    }
}

/// 작업 하나의 답. 주지 않고 버려지면 버렸다고 알린다.
struct Answer<T: Dropped>(Option<Box<dyn FnOnce(T) + Send>>);

impl<T: Dropped> Answer<T> {
    fn new(done: impl FnOnce(T) + Send + 'static) -> Self {
        Self(Some(Box::new(done)))
    }

    fn give(mut self, result: T) {
        if let Some(done) = self.0.take() {
            done(result);
        }
    }
}

impl<T: Dropped> Drop for Answer<T> {
    fn drop(&mut self) {
        if let Some(done) = self.0.take() {
            done(T::dropped());
        }
    }
}

/// 세션을 빼고 표식과 계정만 낸다.
impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Login")
            .field("mark", &self.mark())
            .field("account", &self.account())
            .finish_non_exhaustive()
    }
}

/// 로그인 하나의 요청을 받은 순서대로 하나씩 하는 worker.
fn start_requests() -> io::Result<Sender<Job>> {
    let (jobs, inbox) = mpsc::channel::<Job>();
    spawn("hub-requests", move || {
        for job in inbox {
            // 앞 요청이나 그 `done`이 panic해도 뒤의 요청은 한다.
            if std::panic::catch_unwind(AssertUnwindSafe(job)).is_err() {
                tracing::error!("a Tasty Hub request panicked");
            }
        }
    })?;
    Ok(jobs)
}

pub(crate) fn spawn(name: &str, run: impl FnOnce() + Send + 'static) -> io::Result<()> {
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(run)
        .map(drop)
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slots::SaveEnd;

    /// 작업이 끝나기 전에 panic하거나 worker가 없어 버려져도 답은 한 번 온다.
    #[test]
    fn an_answer_is_given_once_even_when_it_is_dropped() {
        let (sender, answers) = mpsc::channel();
        let answer = || {
            let sender = sender.clone();
            Answer::new(move |end: SaveEnd| sender.send(end).expect("the test waits"))
        };
        drop(answer());
        assert_eq!(answers.try_recv(), Ok(SaveEnd::Dropped));
        let jobs = start_requests().expect("a worker");
        let broken = answer();
        let job: Job = Box::new(move || {
            let _held = &broken;
            panic!("injected");
        });
        jobs.send(job).expect("the worker");
        assert_eq!(answers.recv(), Ok(SaveEnd::Dropped));
        answer().give(SaveEnd::TooLarge);
        assert_eq!(answers.try_recv(), Ok(SaveEnd::TooLarge));
        assert!(answers.try_recv().is_err());
    }
}
