//! 이 컴퓨터의 Tasty Hub 로그인을 앱에서 하나만 든다. 설정 창은 누른 것([`HubAsks`])을 넣고 상태의 사본
//! ([`HubAccountState`])을 본다. 창이 닫혀도 일은 끝까지 하고, 그사이 온 결과는 다음에 볼 때까지 남는다.
//!
//! 메인 루프는 일을 맡기고, 취소를 표시하고, 끝난 결과를 거두기만 한다. 키 저장소, 기록 파일, Hub는 크레이트의 스레드가
//! 기다린다. 페이지를 처음 열 때까지 그 스레드도 만들지 않는다.

mod state;

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use tasty_account_hub::HubUrl;
use tasty_hub::HubAddress;
use tasty_hub_account::{
    Account, AccountOpened, CancelReason, ForgetEnd, HubLink, KeyError, Login, OsKeyStore,
    RecordWrite, RecordsProblem, Reply, SIGN_IN_LIMIT, SignIn, SignInFailure, SignInOptions,
    SignOutEnd, Storage,
};
use winit::window::WindowId;

use crate::app::App;
use crate::app::files::os_open::PrivateUri;
use crate::view::SettingsView;

pub(crate) use state::{
    ForgetStep, HubAccountState, HubAsks, HubNotices, LoginState, SignInState, SignOutStep,
};

type Wake = Arc<dyn Fn() + Send + Sync>;
type Connect = Box<dyn Fn() -> Result<Account, String>>;

/// 크레이트의 스레드가 끝낸 일.
enum Answer {
    Opened(AccountOpened),
    /// 몇 번째 시도의 결과인지 함께 온다.
    SignIn(u64, Result<Login, SignInFailure>),
    SignOut(SignOutEnd),
    Forgot(ForgetEnd),
}

/// 결과를 기다리는 로그인 시도.
struct Attempt {
    number: u64,
    sign_in: SignIn,
    /// 시작한 설정 창이 닫혔다. 실패해도 보이지 않는다.
    closed: bool,
}

pub(crate) struct HubAccount {
    connect: Connect,
    /// 페이지를 처음 열 때 만든다.
    account: Option<Account>,
    login: Option<Login>,
    attempt: Option<Attempt>,
    attempts: u64,
    answers_tx: Sender<Answer>,
    answers_rx: Receiver<Answer>,
    state: HubAccountState,
    /// 지금 있는 알림을 사용자가 보았다.
    seen: bool,
    /// 기록을 쓰지 못했다는 알림을 닫았다. 다시 쓸 때까지 보이지 않는다.
    record_closed: bool,
    stopping: bool,
    /// 종료가 기다리는, 이미 맡긴 일의 끝.
    flush: Option<Reply<()>>,
}

impl Default for HubAccount {
    fn default() -> Self {
        let (answers_tx, answers_rx) = channel();
        Self {
            connect: Box::new(connect),
            account: None,
            login: None,
            attempt: None,
            attempts: 0,
            answers_tx,
            answers_rx,
            state: HubAccountState::default(),
            seen: false,
            record_closed: false,
            stopping: false,
            flush: None,
        }
    }
}

/// 테마 목록과 같은 Hub, 이 Tasty 홈, OS의 키 저장소를 쓰는 계정.
fn connect() -> Result<Account, String> {
    let home = tasty_utils::path::tasty_home().ok_or("the Tasty home folder is unknown")?;
    let hub = hub_url()?;
    let store = OsKeyStore::new(&home, &hub);
    Account::start(&home, &hub, Box::new(store)).map_err(|error| error.to_string())
}

fn hub_url() -> Result<HubUrl, String> {
    HubUrl::parse(&HubAddress::official().origin()).map_err(|error| error.to_string())
}

impl HubAccount {
    pub(crate) fn state(&self) -> &HubAccountState {
        &self.state
    }

    /// 설정 창이 이 프레임에 누른 것을 접수한다. 로그인을 시작했으면 브라우저에서 열 주소를 시도의 번호와 함께 돌려준다.
    fn serve(&mut self, asks: HubAsks, wake: &Wake) -> Option<(u64, PrivateUri)> {
        if self.stopping {
            return None;
        }
        // 이미 온 결과가 받을 수 있는 일을 바꾼다.
        self.poll(wake);
        self.seen |= asks.saw_notices;
        if asks.close_link_notice {
            self.state.notices.link_left = false;
        }
        if asks.close_items_notice {
            self.state.notices.items_left = None;
        }
        if asks.close_record_notice {
            self.state.record_unsaved = None;
            self.record_closed = true;
        }
        if asks.close_sign_out_failure {
            self.state.sign_out.drop_failure();
        }
        if asks.close_forget_failure {
            self.state.forget.drop_failure();
        }
        if asks.cancel_sign_in
            && let Some(attempt) = &self.attempt
        {
            // 거짓이면 이미 성립했거나 끝났다. 그 결과가 온다.
            attempt.sign_in.cancel(CancelReason::User);
        }
        if asks.open {
            self.open(wake);
        }
        if asks.sign_out {
            self.sign_out(wake);
        }
        if asks.forget_records {
            self.forget_records(wake);
        }
        asks.sign_in.and_then(|pages| {
            let options = SignInOptions {
                pages,
                account: None,
                limit: SIGN_IN_LIMIT,
            };
            self.sign_in(options, wake)
        })
    }

    /// 저장된 로그인을 읽는다. 로그인했거나 다른 일을 하는 중이면 읽지 않는다. 로그아웃된 상태에서는 앞서 지우지 못한
    /// 항목을 크레이트가 다시 지운다.
    fn open(&mut self, wake: &Wake) {
        let busy = matches!(self.state.login, LoginState::Reading)
            || self.attempt.is_some()
            || self.state.forget == ForgetStep::Working;
        if busy || self.login.is_some() {
            return;
        }
        if self.account.is_none() {
            match (self.connect)() {
                Ok(account) => self.account = Some(account),
                Err(reason) => {
                    tracing::error!("could not prepare the Tasty Hub account: {reason}");
                    self.state.login = LoginState::Failed(reason);
                    return;
                }
            }
        }
        self.read_login(wake);
    }

    fn read_login(&mut self, wake: &Wake) {
        let done = self.answer(wake, Answer::Opened);
        let Some(account) = &self.account else {
            return;
        };
        self.state.login = match account.open(done) {
            Ok(()) => LoginState::Reading,
            Err(error) => LoginState::Failed(error.to_string()),
        };
    }

    /// 로그아웃된 상태에서만 시작한다. 앞 시도가 있으면 새 시도로 바꾼다.
    fn sign_in(&mut self, options: SignInOptions, wake: &Wake) -> Option<(u64, PrivateUri)> {
        if !matches!(self.state.login, LoginState::SignedOut { .. }) {
            tracing::debug!("a Tasty Hub sign in was asked for while it is not signed out");
            return None;
        }
        self.state.notices = HubNotices::default();
        self.attempts += 1;
        let number = self.attempts;
        let done = self.answer(wake, move |result| Answer::SignIn(number, result));
        match self.account.as_ref()?.sign_in(options, done) {
            Ok(sign_in) => {
                let address = PrivateUri::new(sign_in.url().expose());
                self.attempt = Some(Attempt {
                    number,
                    sign_in,
                    closed: false,
                });
                self.state.sign_in = SignInState::Waiting {
                    address: address.clone(),
                    browser_failed: false,
                };
                Some((number, address))
            }
            Err(failure) => {
                self.attempt = None;
                self.state.sign_in = SignInState::Ended(failure);
                None
            }
        }
    }

    fn sign_out(&mut self, wake: &Wake) {
        // 성립한 직후 어디에 두었는지 읽는 동안에는 받지 않는다. 늦게 온 그 답이 로그인을 되살린다.
        let signed_in = matches!(self.state.login, LoginState::SignedIn { .. });
        if !signed_in || self.state.sign_out == SignOutStep::Working {
            return;
        }
        let done = self.answer(wake, Answer::SignOut);
        let (Some(account), Some(login)) = (&self.account, &self.login) else {
            return;
        };
        self.state.sign_out = match account.sign_out(login, done) {
            Ok(()) => SignOutStep::Working,
            Err(error) => SignOutStep::KeyKept(KeyError::Unavailable(error.to_string())),
        };
        self.seen = false;
    }

    /// 손상된 기록에서만 한다. 읽지 못한 기록과 더 새 판의 기록은 지우지 않는다.
    fn forget_records(&mut self, wake: &Wake) {
        let damaged = matches!(
            self.state.login,
            LoginState::Unusable {
                problem: RecordsProblem::Damaged,
                ..
            }
        );
        if !damaged || self.state.forget == ForgetStep::Working {
            return;
        }
        let done = self.answer(wake, Answer::Forgot);
        let Some(account) = &self.account else {
            return;
        };
        self.state.forget = match account.forget_records(done) {
            Ok(()) => ForgetStep::Working,
            Err(error) => ForgetStep::ItemsKept(KeyError::Unavailable(error.to_string())),
        };
        self.seen = false;
    }

    /// 결과를 채널에 넣고 메인 루프를 깨우는 함수. 크레이트의 스레드에서 불리므로 다른 일을 하지 않는다.
    fn answer<T, W>(&self, wake: &Wake, wrap: W) -> impl FnOnce(T) + Send + 'static + use<T, W>
    where
        T: 'static,
        W: FnOnce(T) -> Answer + Send + 'static,
    {
        let (answers, wake) = (self.answers_tx.clone(), wake.clone());
        move |result| {
            if answers.send(wrap(result)).is_err() {
                tracing::debug!("a Tasty Hub account answer came after the app ended");
            }
            wake();
        }
    }

    /// 끝난 일을 상태에 옮긴다.
    fn poll(&mut self, wake: &Wake) {
        while let Ok(answer) = self.answers_rx.try_recv() {
            match answer {
                Answer::Opened(opened) => self.opened(opened),
                Answer::SignIn(number, result) => self.signed_in(number, result, wake),
                Answer::SignOut(end) => self.signed_out(end),
                Answer::Forgot(end) => self.forgot(end),
            }
        }
    }

    fn opened(&mut self, opened: AccountOpened) {
        self.login = None;
        self.state.login = match opened {
            AccountOpened::SignedIn {
                login,
                storage,
                record,
            } => {
                self.note_record(match &storage {
                    // 쓰지 못한 변경을 되돌려 기록은 파일과 같을 수 있다.
                    Storage::MemoryNoRecord(reason) => RecordWrite::InMemory(reason.clone()),
                    _ => record,
                });
                self.login = Some(login);
                LoginState::SignedIn { storage }
            }
            AccountOpened::SignedOut {
                key_store,
                left,
                record,
            } => {
                self.note_record(record);
                // 남은 항목을 지워 본 뒤의 값이다. 로그아웃이 알린 것만 고치고 새로 알리지는 않는다.
                self.state.notices.items_left.take_if(|(items, _)| {
                    *items = left;
                    !left.login && !left.key
                });
                LoginState::SignedOut { key_store }
            }
            AccountOpened::Locked(error) => LoginState::Locked(error),
            AccountOpened::Unusable(problem) => LoginState::Unusable {
                problem,
                file_kept: None,
            },
            AccountOpened::Failed(reason) => LoginState::Failed(reason),
        };
    }

    fn signed_in(&mut self, number: u64, result: Result<Login, SignInFailure>, wake: &Wake) {
        let current = self.attempt.take_if(|attempt| attempt.number == number);
        match result {
            Ok(login) => {
                // 앞 시도가 바꾸기 직전에 성립했으면 뒤 시도는 필요 없다.
                if let Some(later) = self.attempt.take() {
                    later.sign_in.cancel(CancelReason::Replaced);
                }
                self.state.sign_in = SignInState::Idle;
                self.login = Some(login);
                // 토큰을 어디에 두었는지는 다시 열어야 안다. 이미 성립했으므로 키 저장소를 부르지 않는다.
                self.read_login(wake);
            }
            Err(failure) => {
                if let Some(attempt) = current {
                    self.state.sign_in = if attempt.closed {
                        SignInState::Idle
                    } else {
                        SignInState::Ended(failure)
                    };
                }
            }
        }
    }

    fn note_record(&mut self, record: RecordWrite) {
        self.state.record_unsaved = match record {
            RecordWrite::Written => {
                self.record_closed = false;
                None
            }
            RecordWrite::InMemory(reason) => (!self.record_closed).then_some(reason),
        };
    }

    fn signed_out(&mut self, end: SignOutEnd) {
        self.seen = false;
        self.state.sign_out = SignOutStep::Idle;
        let items_left = match end {
            SignOutEnd::KeyKept(error) => {
                self.state.sign_out = SignOutStep::KeyKept(error);
                return;
            }
            SignOutEnd::LoginKept { error, record } => {
                self.note_record(record);
                self.state.sign_out = SignOutStep::LoginKept(error);
                return;
            }
            SignOutEnd::AlreadyOut => None,
            SignOutEnd::SignedOut {
                items_left,
                record,
                link,
            } => {
                self.note_record(record);
                self.state.notices.link_left = link == HubLink::MayRemain;
                items_left
            }
        };
        self.login = None;
        let key_store = match &self.state.login {
            LoginState::SignedIn {
                storage: Storage::MemoryNoKeyStore(error),
            } => Some(error.clone()),
            _ => items_left.as_ref().map(|(_, error)| error.clone()),
        };
        self.state.login = LoginState::SignedOut { key_store };
        self.state.notices.items_left = items_left;
    }

    fn forgot(&mut self, end: ForgetEnd) {
        self.seen = false;
        self.state.forget = ForgetStep::Idle;
        match end {
            ForgetEnd::NotDamaged(opened) => self.opened(opened),
            ForgetEnd::ItemsKept(error) => self.state.forget = ForgetStep::ItemsKept(error),
            ForgetEnd::Forgotten { link, file_kept } => {
                self.state.notices.link_left = link == HubLink::MayRemain;
                self.state.login = match file_kept {
                    None => LoginState::SignedOut { key_store: None },
                    file_kept => LoginState::Unusable {
                        problem: RecordsProblem::Damaged,
                        file_kept,
                    },
                };
            }
        }
    }

    /// 브라우저를 여는 일이 끝났다. 열지 못해도 로그인은 계속 기다린다.
    pub(crate) fn browser_answered(&mut self, number: u64, opened: bool) {
        let current = self.attempt.as_ref().is_some_and(|a| a.number == number);
        if let SignInState::Waiting { browser_failed, .. } = &mut self.state.sign_in
            && current
        {
            *browser_failed = !opened;
        }
    }

    /// 설정 창이 닫혔다. 로그인을 그만두고 본 알림을 지운다. 로그아웃과 기록 지우기는 계속한다.
    pub(crate) fn window_closed(&mut self) {
        if let Some(attempt) = &mut self.attempt {
            attempt.closed = true;
            attempt.sign_in.cancel(CancelReason::Closed);
        }
        if matches!(self.state.sign_in, SignInState::Ended(_)) {
            self.state.sign_in = SignInState::Idle;
        }
        if std::mem::take(&mut self.seen) {
            self.state.notices = HubNotices::default();
            self.state.sign_out.drop_failure();
            self.state.forget.drop_failure();
        }
    }

    /// 새 일을 받지 않고 로그인을 그만둔다. Hub의 답은 기다리지 않는다.
    pub(crate) fn begin_shutdown(&mut self) {
        self.stopping = true;
        if let Some(attempt) = self.attempt.take() {
            attempt.sign_in.cancel(CancelReason::Closed);
        }
    }

    /// 키 저장소와 기록 파일에 맡긴 일이 남았으면 1이다. 그 worker가 받은 순서대로 하므로 마지막에 맡긴 쓰기가 끝나면
    /// 앞의 일도 끝난 것이다.
    pub(crate) fn poll_shutdown(&mut self) -> usize {
        self.begin_shutdown();
        let Some(account) = &self.account else {
            return 0;
        };
        let flush = self.flush.get_or_insert_with(|| account.local().flush());
        usize::from(flush.poll().is_none())
    }
}

impl App {
    /// 설정 창이 이 프레임에 누른 것을 접수한다.
    pub(crate) fn process_hub_asks(&mut self, id: WindowId) {
        let Some(asks) = self.settings_view_mut(id).map(SettingsView::take_hub_asks) else {
            return;
        };
        let wake = self.services.reply_wake();
        if let Some((attempt, address)) = self.state.hub_account.serve(asks, &wake) {
            self.open_hub_sign_in(attempt, address);
        }
        self.show_hub_account();
    }

    /// 끝난 일을 거둬 설정 창에 보인다.
    pub(crate) fn poll_hub_account(&mut self) {
        let wake = self.services.reply_wake();
        self.state.hub_account.poll(&wake);
        self.show_hub_account();
    }

    /// 열린 설정 창에 지금 상태를 준다.
    pub(crate) fn show_hub_account(&mut self) {
        let Some(view) = self
            .view
            .active_modal_id()
            .and_then(|id| self.view.views.get_mut(&id))
            .and_then(|view| view.as_any_mut().downcast_mut::<SettingsView>())
        else {
            return;
        };
        view.show_hub_account(self.state.hub_account.state());
    }
}

#[cfg(test)]
pub(crate) mod tests;
